//! 合成：把带 alpha 的小层按位置/尺寸/旋转/混合模式叠到主贴图上。
//!
//! 关键约束：**placement 的坐标按贴图周期取模**。一个横跨右边缘的贴花，会在左边缘同时出现，
//! 于是合成之后平铺依然是无缝的 —— 这是"贴图工作台"和"图像编辑器"的区别。

use super::RenderError;
use crate::imaging;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Add,
}

impl Blend {
    pub fn parse(input: &str) -> Option<Self> {
        match input.to_ascii_lowercase().as_str() {
            "normal" => Some(Blend::Normal),
            "multiply" => Some(Blend::Multiply),
            "screen" => Some(Blend::Screen),
            "overlay" => Some(Blend::Overlay),
            "add" => Some(Blend::Add),
            _ => None,
        }
    }

    pub fn apply(self, dst: f32, src: f32) -> f32 {
        match self {
            Blend::Normal => src,
            Blend::Multiply => dst * src,
            Blend::Screen => 1.0 - (1.0 - dst) * (1.0 - src),
            Blend::Overlay => {
                if dst < 0.5 {
                    2.0 * dst * src
                } else {
                    1.0 - 2.0 * (1.0 - dst) * (1.0 - src)
                }
            }
            Blend::Add => dst + src,
        }
        .clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct Placement {
    pub asset: PathBuf,
    /// 中心点归一化坐标；超界会自动环绕。
    pub cx: f32,
    pub cy: f32,
    /// 归一化尺寸（占贴图边长比例）。
    pub width: f32,
    pub height: f32,
    pub rotation_deg: f32,
    pub opacity: f32,
    pub blend: Blend,
    pub tint: Option<[u8; 3]>,
}

impl Placement {
    pub fn new(asset: PathBuf, cx: f32, cy: f32, width: f32, height: f32) -> Self {
        Self {
            asset,
            cx,
            cy,
            width,
            height,
            rotation_deg: 0.0,
            opacity: 1.0,
            blend: Blend::Normal,
            tint: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CompositeReport {
    pub width: u32,
    pub height: u32,
    pub placements: usize,
    /// 至少被一层覆盖到的像素比例
    pub covered_ratio: f32,
    pub wrapped: bool,
}

pub fn composite(
    base: &Path,
    placements: &[Placement],
    dest: &Path,
) -> Result<CompositeReport, RenderError> {
    let base_img = imaging::load(base).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut canvas = base_img.to_rgba8();
    let (w, h) = (canvas.width(), canvas.height());

    let mut covered = vec![false; (w as usize) * (h as usize)];
    let mut wrapped = false;

    for placement in placements {
        let overlay = imaging::load(&placement.asset)
            .map_err(|e| RenderError::Io {
                detail: format!("overlay {}: {e}", placement.asset.display()),
            })?
            .to_rgba8();
        let (ow, oh) = (overlay.width() as f32, overlay.height() as f32);

        let size_x = (placement.width * w as f32).max(1.0);
        let size_y = (placement.height * h as f32).max(1.0);
        let angle = placement.rotation_deg.to_radians();
        let (sin_a, cos_a) = (angle.sin(), angle.cos());

        // 旋转后的外接半径，用来限定遍历范围
        let radius = 0.5 * (size_x.hypot(size_y)) + 2.0;
        let cx = placement.cx * w as f32;
        let cy = placement.cy * h as f32;

        // 只有真的越界，才算发生了环绕（用于给调用方报告）
        let half_x = 0.5 * (size_x * cos_a.abs() + size_y * sin_a.abs());
        let half_y = 0.5 * (size_x * sin_a.abs() + size_y * cos_a.abs());
        if cx - half_x < 0.0 || cx + half_x > w as f32 || cy - half_y < 0.0 || cy + half_y > h as f32 {
            wrapped = true;
        }

        for ty in -1i32..=1 {
            for tx in -1i32..=1 {
                let offset_x = cx + tx as f32 * w as f32;
                let offset_y = cy + ty as f32 * h as f32;

                let x0 = ((offset_x - radius).floor().max(0.0)) as u32;
                let x1 = ((offset_x + radius).ceil().min(w as f32)) as u32;
                let y0 = ((offset_y - radius).floor().max(0.0)) as u32;
                let y1 = ((offset_y + radius).ceil().min(h as f32)) as u32;
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }

                for y in y0..y1 {
                    for x in x0..x1 {
                        let px = x as f32 + 0.5 - offset_x;
                        let py = y as f32 + 0.5 - offset_y;
                        // 反向旋转回贴花本地坐标
                        let lx = px * cos_a + py * sin_a;
                        let ly = -px * sin_a + py * cos_a;
                        let u = lx / size_x + 0.5;
                        let v = ly / size_y + 0.5;
                        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                            continue;
                        }

                        let sample = bilinear(&overlay, u * (ow - 1.0), v * (oh - 1.0));
                        let alpha = sample[3] as f32 / 255.0 * placement.opacity;
                        if alpha <= 0.0 {
                            continue;
                        }

                        let src = match placement.tint {
                            Some(tint) => [
                                (sample[0] as f32 * tint[0] as f32 / 255.0) as u8,
                                (sample[1] as f32 * tint[1] as f32 / 255.0) as u8,
                                (sample[2] as f32 * tint[2] as f32 / 255.0) as u8,
                            ],
                            None => [sample[0], sample[1], sample[2]],
                        };

                        let mut dst = *canvas.get_pixel(x, y);
                        for channel in 0..3 {
                            let d = dst[channel] as f32 / 255.0;
                            let s = src[channel] as f32 / 255.0;
                            let blended = placement.blend.apply(d, s);
                            let out = d * (1.0 - alpha) + blended * alpha;
                            dst[channel] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                        // 贴花本身带透明度时，也要把 alpha 并进底图
                        if sample[3] > 0 {
                            let da = dst[3] as f32 / 255.0;
                            dst[3] = ((da * (1.0 - alpha) + alpha) * 255.0).round() as u8;
                        }
                        canvas.put_pixel(x, y, dst);
                        covered[(y * w + x) as usize] = true;
                    }
                }
            }
        }
    }

    // 全部不透明时输出 RGB，避免下游把"不需要 opacity"误判成带 alpha
    let fully_opaque = canvas.pixels().all(|p| p[3] == 255);
    let bytes = if fully_opaque {
        encode_png_rgb(image::DynamicImage::ImageRgba8(canvas).to_rgb8())?
    } else {
        encode_png(canvas)?
    };
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RenderError::Io {
            detail: format!("create {}: {e}", parent.display()),
        })?;
    }
    std::fs::write(dest, bytes).map_err(|e| RenderError::Io {
        detail: format!("write {}: {e}", dest.display()),
    })?;

    let covered_count = covered.iter().filter(|c| **c).count();

    Ok(CompositeReport {
        width: w,
        height: h,
        placements: placements.len(),
        covered_ratio: covered_count as f32 / covered.len().max(1) as f32,
        wrapped,
    })
}

fn bilinear(img: &image::RgbaImage, x: f32, y: f32) -> [u8; 4] {    let (w, h) = (img.width() as i32, img.height() as i32);
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);

    let p00 = img.get_pixel(x0 as u32, y0 as u32);
    let p10 = img.get_pixel(x1 as u32, y0 as u32);
    let p01 = img.get_pixel(x0 as u32, y1 as u32);
    let p11 = img.get_pixel(x1 as u32, y1 as u32);

    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = p00[c] as f32 * (1.0 - fx) + p10[c] as f32 * fx;
        let bottom = p01[c] as f32 * (1.0 - fx) + p11[c] as f32 * fx;
        out[c] = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// 供材质球等模块复用的双线性采样。
pub fn bilinear_public(img: &image::RgbaImage, x: f32, y: f32) -> [u8; 4] {
    bilinear(img, x, y)
}

fn encode_png_rgb(img: image::RgbImage) -> Result<Vec<u8>, RenderError> {
    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
    Ok(buf)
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

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("texmcp-comp-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn solid(size: u32, color: image::Rgba<u8>, name: &str, d: &Path) -> PathBuf {
        let img = image::RgbaImage::from_pixel(size, size, color);
        let path = d.join(name);
        std::fs::write(&path, encode_png(img).unwrap()).unwrap();
        path
    }

    #[test]
    fn overlay_changes_pixels_and_reports_coverage() {
        let d = dir("coverage");
        let base = solid(64, image::Rgba([200, 200, 200, 255]), "base.png", &d);
        let decal = solid(32, image::Rgba([180, 40, 40, 255]), "decal.png", &d);
        let out = d.join("out.png");

        let placement = Placement::new(decal, 0.5, 0.5, 0.5, 0.5);
        let report = composite(&base, &[placement], &out).unwrap();

        assert!(!report.wrapped);
        assert!(report.covered_ratio > 0.15 && report.covered_ratio < 0.30);
        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgb8();
        assert!(img.get_pixel(32, 32)[0] > 150, "center must be red-ish");
        assert!(img.get_pixel(0, 0)[0] >= 195, "corner must stay base color");

        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn edge_placement_wraps_to_opposite_side() {
        let d = dir("coverage");
        let base = solid(64, image::Rgba([0, 0, 0, 255]), "base2.png", &d);
        let decal = solid(16, image::Rgba([0, 200, 0, 255]), "decal2.png", &d);
        let out = d.join("out2.png");

        // 中心放在 x=1.0（右边界），应同时出现在左右两侧
        let placement = Placement::new(decal, 1.0, 0.5, 0.4, 0.4);
        let report = composite(&base, &[placement], &out).unwrap();
        assert!(report.wrapped);

        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgb8();
        assert!(img.get_pixel(63, 32)[1] > 120, "right edge covered");
        assert!(img.get_pixel(0, 32)[1] > 120, "left edge must show the wrapped copy");

        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn blend_modes_differ() {
        let d = dir("blend");
        let base = solid(16, image::Rgba([120, 120, 120, 255]), "b3.png", &d);
        let decal = solid(16, image::Rgba([120, 120, 120, 255]), "d3.png", &d);

        let mut multiply = Placement::new(decal.clone(), 0.5, 0.5, 1.0, 1.0);
        multiply.blend = Blend::Multiply;
        let out = d.join("mul.png");
        composite(&base, &[multiply], &out).unwrap();
        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgb8();
        // 0.47 * 0.47 ≈ 0.22 -> 约 56
        assert!(img.get_pixel(8, 8)[0] < 80);

        std::fs::remove_dir_all(&d).ok();
    }
}
