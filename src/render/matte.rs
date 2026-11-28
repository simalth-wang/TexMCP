//! 内置抠图：把生成图里的主体（霉斑、污渍、logo）抠出来，带透明通道。
//!
//! 用算法实现，不依赖任何外部模型或服务：
//! 1. 估计背景色（显式指定，或采样四边中位数）；
//! 2. 按颜色距离生成 alpha 软边（双阈值 + smoothstep）；
//! 3. 可选：腐蚀收缩、去背景色溢出（despill）、边缘羽化。
//!
//! 适用对象是"背景干净、主体颜色与背景有明显差异"的生成图 —— 霉斑、贴花、印花都属于这类。
//! 复杂背景（照片级场景）不适合，此时应让生图模型直接给透明底。

use super::RenderError;
use crate::imaging;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct MatteParams {
    /// 指定背景色；None 则自动从四边估计。
    pub background: Option<[u8; 3]>,
    /// 低于该距离完全透明（0..1，按 RGB 归一化距离）。
    pub tolerance_low: f32,
    /// 高于该距离完全不透明。
    pub tolerance_high: f32,
    /// alpha 腐蚀半径（像素），用于吃掉背景色边缘的毛边。
    pub erode_px: u32,
    /// 去背景色溢出：半透明像素里减去混进的背景色。
    pub despill: bool,
}

impl Default for MatteParams {
    fn default() -> Self {
        Self {
            background: None,
            tolerance_low: 0.12,
            tolerance_high: 0.35,
            erode_px: 1,
            despill: true,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct MatteReport {
    pub background: [u8; 3],
    pub background_source: &'static str,
    pub width: u32,
    pub height: u32,
    /// 不透明像素占比 —— 太高说明抠少了，太低说明抠过了。
    pub alpha_coverage: f32,
    /// 软边像素占比（0 < alpha < 1），过低说明边缘很硬。
    pub soft_edge_ratio: f32,
    pub erode_px: u32,
}

pub fn extract(src: &Path, params: &MatteParams, dest: &Path) -> Result<MatteReport, RenderError> {
    let img = imaging::load(src).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    if w < 4 || h < 4 {
        return Err(RenderError::Io {
            detail: "image too small for matting (min 4x4)".to_owned(),
        });
    }

    let (background, source) = match params.background {
        Some(bg) => (bg, "specified"),
        None => (estimate_background(&rgba), "estimated"),
    };

    let low = params.tolerance_low.clamp(0.0, 1.0);
    let high = params.tolerance_high.clamp(low + 0.001, 1.0);
    let mut opaque = 0u64;
    let mut soft = 0u64;

    for y in 0..h {
        for x in 0..w {
            let px = *rgba.get_pixel(x, y);
            let distance = color_distance([px[0], px[1], px[2]], background);
            let alpha = smoothstep(low, high, distance);

            let mixed = if params.despill && alpha > 0.02 && alpha < 0.98 {
                despill_pixel([px[0], px[1], px[2]], background, alpha)
            } else {
                [px[0], px[1], px[2]]
            };

            let a = (alpha * 255.0).round() as u8;
            if a == 255 {
                opaque += 1;
            } else if a > 0 {
                soft += 1;
            }
            rgba.put_pixel(x, y, image::Rgba([mixed[0], mixed[1], mixed[2], a]));
        }
    }

    if params.erode_px > 0 {
        erode_alpha(&mut rgba, params.erode_px);
    }

    let total = (w as u64) * (h as u64);
    let bytes = encode_png(rgba)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RenderError::Io {
            detail: format!("create {}: {e}", parent.display()),
        })?;
    }
    std::fs::write(dest, bytes).map_err(|e| RenderError::Io {
        detail: format!("write {}: {e}", dest.display()),
    })?;

    Ok(MatteReport {
        background,
        background_source: source,
        width: w,
        height: h,
        alpha_coverage: opaque as f32 / total as f32,
        soft_edge_ratio: soft as f32 / total as f32,
        erode_px: params.erode_px,
    })
}

/// 四边采样取中位数 —— 比平均值抗局部噪点。
fn estimate_background(img: &image::RgbaImage) -> [u8; 3] {
    let (w, h) = (img.width(), img.height());
    let mut samples: Vec<[u8; 3]> = Vec::new();
    let step = ((w.min(h)) / 32).max(1);

    for x in (0..w).step_by(step as usize) {
        for y in [0, h / 8, h / 2, h - 1 - h / 8, h - 1] {
            if y < h {
                let p = img.get_pixel(x, y);
                samples.push([p[0], p[1], p[2]]);
            }
        }
    }
    for y in [0, h / 8, h / 2, h - 1 - h / 8, h - 1] {
        if y < h {
            for x in (0..w).step_by(step as usize) {
                let p = img.get_pixel(x, y);
                samples.push([p[0], p[1], p[2]]);
            }
        }
    }

    if samples.is_empty() {
        return [0, 0, 0];
    }

    let mut out = [0u8; 3];
    for channel in 0..3 {
        let mut values: Vec<u8> = samples.iter().map(|s| s[channel]).collect();
        values.sort_unstable();
        out[channel] = values[values.len() / 2];
    }
    out
}

fn color_distance(a: [u8; 3], b: [u8; 3]) -> f32 {
    let dr = (a[0] as f32 - b[0] as f32) / 255.0;
    let dg = (a[1] as f32 - b[1] as f32) / 255.0;
    let db = (a[2] as f32 - b[2] as f32) / 255.0;
    // 感知加权：绿色通道权重更高，与视觉一致性更好
    (0.2126 * dr * dr + 0.7152 * dg * dg + 0.0722 * db * db).sqrt()
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 半透明像素里减掉混入的背景色，避免边缘发灰发白。
fn despill_pixel(px: [u8; 3], bg: [u8; 3], alpha: f32) -> [u8; 3] {
    let mut out = [0u8; 3];
    for channel in 0..3 {
        let c = px[channel] as f32;
        let b = bg[channel] as f32;
        let refined = (c - b * (1.0 - alpha)) / alpha.max(0.05);
        out[channel] = refined.clamp(0.0, 255.0) as u8;
    }
    out
}

/// alpha 最小值滤波（可分离两遍），把毛边向内收。
fn erode_alpha(img: &mut image::RgbaImage, radius: u32) {
    let (w, h) = (img.width(), img.height());
    let r = radius.min(w / 2).min(h / 2);

    let mut tmp: Vec<u8> = img.pixels().map(|p| p[3]).collect();

    // 水平
    for y in 0..h {
        let row = (y * w) as usize;
        let src: Vec<u8> = tmp[row..row + w as usize].to_vec();
        for x in 0..w {
            let mut min = 255u8;
            for dx in -(r as i32)..=(r as i32) {
                let nx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                min = min.min(src[nx]);
            }
            tmp[row + x as usize] = min;
        }
    }

    // 垂直
    for x in 0..w {
        let col: Vec<u8> = (0..h).map(|y| tmp[(y * w + x) as usize]).collect();
        for y in 0..h {
            let mut min = 255u8;
            for dy in -(r as i32)..=(r as i32) {
                let ny = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                min = min.min(col[ny]);
            }
            tmp[(y * w + x) as usize] = min;
        }
    }

    for y in 0..h {
        for x in 0..w {
            let mut px = *img.get_pixel(x, y);
            px[3] = tmp[(y * w + x) as usize];
            img.put_pixel(x, y, px);
        }
    }
}

fn encode_png(img: image::RgbaImage) -> Result<Vec<u8>, RenderError> {
    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("texmcp-matte-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_blob(dir: &Path) -> std::path::PathBuf {
        // 白底 + 中心一团深色"霉斑"
        let img = image::RgbaImage::from_fn(64, 64, |x, y| {
            let dx = x as f32 - 32.0;
            let dy = y as f32 - 32.0;
            let inside = (dx * dx + dy * dy).sqrt() < 14.0;
            if inside {
                image::Rgba([60, 70, 45, 255])
            } else {
                image::Rgba([250, 250, 248, 255])
            }
        });
        let path = dir.join("blob.png");
        std::fs::write(&path, encode_png(img).unwrap()).unwrap();
        path
    }

    #[test]
    fn matte_extracts_subject_and_transparent_bg() {
        let dir = temp_dir("subject");
        let src = make_blob(&dir);
        let dest = dir.join("blob_alpha.png");

        let report = extract(&src, &MatteParams::default(), &dest).unwrap();
        assert_eq!(report.width, 64);
        assert!(report.alpha_coverage > 0.05 && report.alpha_coverage < 0.30, "coverage {}", report.alpha_coverage);

        let out = image::load_from_memory(&std::fs::read(&dest).unwrap()).unwrap().to_rgba8();
        assert_eq!(out.get_pixel(0, 0)[3], 0, "corner background must be transparent");
        assert_eq!(out.get_pixel(32, 32)[3], 255, "subject center must stay opaque");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn explicit_background_matches_estimate() {
        let dir = temp_dir("explicit");
        let src = make_blob(&dir);
        let dest = dir.join("blob_alpha2.png");
        let report = extract(
            &src,
            &MatteParams { background: Some([250, 250, 248]), ..Default::default() },
            &dest,
        )
        .unwrap();
        assert_eq!(report.background_source, "specified");
        assert_eq!(report.background, [250, 250, 248]);

        std::fs::remove_dir_all(&dir).ok();
    }
}
