//! 图像分析层：把"图片长什么样"变成模型能读的数据，以及能直接看见的缩略图。
//!
//! 这一层是本地纯 CPU 计算，不依赖任何生图后端 —— 即使 API 没配好，
//! `inspect_texture` / `preview_texture` 也能工作，AI 至少能判断已有素材能不能用。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use image::{DynamicImage, ImageFormat, ImageReader};
use std::fmt;
use std::path::Path;

/// 单张图最大读取体积，防止误读巨图把内存打爆。
pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub enum ImagingError {
    Unsupported { detail: String },
    NotFound { path: String },
    Io { detail: String },
    Decode { detail: String },
}

impl fmt::Display for ImagingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImagingError::Unsupported { detail } => write!(f, "unsupported image: {detail}"),
            ImagingError::NotFound { path } => write!(f, "image not found: {path}"),
            ImagingError::Io { detail } => write!(f, "io error: {detail}"),
            ImagingError::Decode { detail } => write!(f, "decode failed: {detail}"),
        }
    }
}

impl std::error::Error for ImagingError {}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ImageMeta {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub color_type: String,
    pub has_alpha: bool,
    pub bytes: u64,
    /// 是否 2 的幂 —— 贴图/引擎 mipmap 的硬约束。
    pub power_of_two: bool,
    /// 像素数是否为完全平方之外的正方形。
    pub is_square: bool,
    pub mean_rgb: [u8; 3],
    /// 亮度均值（0–1），决定"进引擎后会不会发闷/过曝"。
    pub luma_mean: f32,
    pub luma_std: f32,
    pub luma_dark_ratio: f32,
    pub luma_bright_ratio: f32,
}

/// 接缝评估：边缘环绕梯度 vs 内部平均梯度。
#[derive(Debug, Clone, serde::Serialize)]
pub struct SeamReport {
    pub horizontal_ratio: f32,
    pub vertical_ratio: f32,
    pub interior_gradient: f32,
    /// good / acceptable / seam
    pub verdict: &'static str,
}

pub fn load(path: &Path) -> Result<DynamicImage, ImagingError> {
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ImagingError::NotFound {
            path: path.display().to_string(),
        },
        _ => ImagingError::Io { detail: e.to_string() },
    })?;

    if meta.len() > MAX_INPUT_BYTES {
        return Err(ImagingError::Unsupported {
            detail: format!(
                "{} is {} bytes, exceeds {} MB limit",
                path.display(),
                meta.len(),
                MAX_INPUT_BYTES / 1024 / 1024
            ),
        });
    }

    let reader = ImageReader::open(path)
        .map_err(|e| ImagingError::Io { detail: e.to_string() })?
        .with_guessed_format()
        .map_err(|e| ImagingError::Decode { detail: e.to_string() })?;

    reader.decode().map_err(|e| ImagingError::Decode { detail: e.to_string() })
}

pub fn format_name(img: &DynamicImage) -> &'static str {
    match img {
        DynamicImage::ImageLuma8(_) | DynamicImage::ImageLumaA8(_) => "luma",
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => "rgb",
        _ => "other",
    }
}

fn luma(rgb: [u8; 3]) -> f32 {
    // Rec.709 亮度权重，比简单平均更接近视觉感知
    (0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32) / 255.0
}

pub fn analyze(path: &Path) -> Result<ImageMeta, ImagingError> {
    let img = load(path)?;
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let (width, height) = (img.width(), img.height());
    let rgba = img.to_rgba8();

    // 大图降采样统计，避免逐像素遍历 4K 图太慢。步长保证至少采 64×64 个点。
    let step = ((width.min(height) / 128).max(1)) as usize;

    let mut sum = [0u64; 3];
    let mut luma_sum = 0f64;
    let mut luma_sq_sum = 0f64;
    let mut dark = 0u64;
    let mut bright = 0u64;
    let mut count = 0u64;

    for y in (0..height).step_by(step) {
        for x in (0..width).step_by(step) {
            let px = rgba.get_pixel(x, y).0;
            let rgb = [px[0], px[1], px[2]];
            sum[0] += px[0] as u64;
            sum[1] += px[1] as u64;
            sum[2] += px[2] as u64;
            let l = luma(rgb) as f64;
            luma_sum += l;
            luma_sq_sum += l * l;
            if l < 0.15 {
                dark += 1;
            }
            if l > 0.85 {
                bright += 1;
            }
            count += 1;
        }
    }

    // count 由采样循环累计，至少为 1（宽高均 >= 1），这里用 saturating 兜底而不做分支。
    let divisor = count.max(1);
    let mean_rgb = [
        (sum[0] / divisor) as u8,
        (sum[1] / divisor) as u8,
        (sum[2] / divisor) as u8,
    ];

    let (luma_mean, luma_std) = if count == 0 {
        (0.0, 0.0)
    } else {
        let mean = luma_sum / count as f64;
        let variance = (luma_sq_sum / count as f64 - mean * mean).max(0.0);
        (mean as f32, variance.sqrt() as f32)
    };

    Ok(ImageMeta {
        path: path.display().to_string(),
        width,
        height,
        format: format_name(&img).to_owned(),
        color_type: format!("{:?}", img.color()),
        has_alpha: img.color().has_alpha(),
        bytes,
        power_of_two: width.is_power_of_two() && height.is_power_of_two(),
        is_square: width == height,
        mean_rgb,
        luma_mean,
        luma_std,
        luma_dark_ratio: if count == 0 { 0.0 } else { dark as f32 / count as f32 },
        luma_bright_ratio: if count == 0 { 0.0 } else { bright as f32 / count as f32 },
    })
}

/// 接缝评估。
///
/// 关键：不能只比"最左列 vs 最右列"。砖墙、瓷砖这类图案，边界上本来就有硬边
/// （灰缝与砖面相邻），单列比较必然误判。
///
/// 正确做法是把环绕差与**内部列/行梯度分布**比：取内部相邻列梯度的 90 分位作为基准，
/// 环绕差若与该基准同量级，说明"这条边看起来和内部任意一条边一样"，即平铺无缝。
pub fn seam_report(path: &Path) -> Result<SeamReport, ImagingError> {
    let img = load(path)?;
    let rgb = img.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    if w < 4 || h < 4 {
        return Err(ImagingError::Unsupported {
            detail: "image too small for seam analysis (min 4x4)".to_owned(),
        });
    }

    let step_y = (h / 256).max(1);
    let step_x = (w / 256).max(1);

    // 内部列梯度：对每个 x 求 (x, x+1) 的平均差
    let mut col_gradients: Vec<f32> = Vec::with_capacity(w as usize);
    for x in 0..w - 1 {
        let mut sum = 0f64;
        let mut n = 0u64;
        for y in (0..h).step_by(step_y as usize) {
            let a = luma(rgb.get_pixel(x, y).0);
            let b = luma(rgb.get_pixel(x + 1, y).0);
            sum += (a - b).abs() as f64;
            n += 1;
        }
        col_gradients.push(if n == 0 { 0.0 } else { (sum / n as f64) as f32 });
    }

    // 内部行梯度：对每个 y 求 (y, y+1) 的平均差
    let mut row_gradients: Vec<f32> = Vec::with_capacity(h as usize);
    for y in 0..h - 1 {
        let mut sum = 0f64;
        let mut n = 0u64;
        for x in (0..w).step_by(step_x as usize) {
            let a = luma(rgb.get_pixel(x, y).0);
            let b = luma(rgb.get_pixel(x, y + 1).0);
            sum += (a - b).abs() as f64;
            n += 1;
        }
        row_gradients.push(if n == 0 { 0.0 } else { (sum / n as f64) as f32 });
    }

    // 环绕差：平铺时最右列与最左列相邻
    let mut wrap_h = 0f64;
    let mut rows = 0u64;
    for y in (0..h).step_by(step_y as usize) {
        let left = luma(rgb.get_pixel(0, y).0);
        let right = luma(rgb.get_pixel(w - 1, y).0);
        wrap_h += (left - right).abs() as f64;
        rows += 1;
    }
    let wrap_h = if rows == 0 { 0.0 } else { (wrap_h / rows as f64) as f32 };

    let mut wrap_v = 0f64;
    let mut cols = 0u64;
    for x in (0..w).step_by(step_x as usize) {
        let top = luma(rgb.get_pixel(x, 0).0);
        let bottom = luma(rgb.get_pixel(x, h - 1).0);
        wrap_v += (top - bottom).abs() as f64;
        cols += 1;
    }
    let wrap_v = if cols == 0 { 0.0 } else { (wrap_v / cols as f64) as f32 };

    let baseline_h = percentile(&mut col_gradients, 0.90).max(1e-4);
    let baseline_v = percentile(&mut row_gradients, 0.90).max(1e-4);

    let horizontal_ratio = wrap_h / baseline_h;
    let vertical_ratio = wrap_v / baseline_v;
    let worst = horizontal_ratio.max(vertical_ratio);

    // 绝对值下限：边界差 < 2%（约 5/255）时，比值再大也是视觉不可见。
    // 否则一张接近纯色的布面会因为"内部梯度 90 分位≈0"被误判成断层。
    let absolute_floor = wrap_h < 0.02 && wrap_v < 0.02;

    let verdict = if absolute_floor || worst < 1.2 {
        "good"
    } else if worst < 2.0 {
        "acceptable"
    } else {
        "seam"
    };

    Ok(SeamReport {
        horizontal_ratio,
        vertical_ratio,
        interior_gradient: (baseline_h + baseline_v) / 2.0,
        verdict,
    })
}

fn percentile(values: &mut [f32], p: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((values.len() - 1) as f32 * p).round() as usize;
    values[idx.min(values.len() - 1)]
}

pub struct Thumbnail {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub scaled: bool,
    pub original: (u32, u32),
}

/// 生成缩略图，返回 PNG 字节。控制在 `max_dim` 以内，用于直接塞进 image content block。
pub fn thumbnail_png(path: &Path, max_dim: u32) -> Result<Thumbnail, ImagingError> {
    let img = load(path)?;
    let (ow, oh) = (img.width(), img.height());
    let max_dim = max_dim.clamp(64, 4096);
    let scaled = ow > max_dim || oh > max_dim;

    let thumb = if scaled { img.thumbnail(max_dim, max_dim) } else { img };
    let (tw, th) = (thumb.width(), thumb.height());

    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    thumb
        .write_to(&mut cursor, ImageFormat::Png)
        .map_err(|e| ImagingError::Decode { detail: format!("encode thumbnail: {e}") })?;

    Ok(Thumbnail { png: buf, width: tw, height: th, scaled, original: (ow, oh) })
}

pub fn to_base64(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn write_test_png(dir: &std::path::Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
        let img = image::RgbImage::from_fn(w, h, |x, _y| {
            // 水平渐变：左右边缘必然不连续，用来验证接缝检测
            image::Rgb([(x % 256) as u8, 40, 40])
        });
        let path = dir.join(name);
        let mut buf = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        std::fs::write(&path, buf).unwrap();
        path
    }

    #[test]
    fn analyze_reports_dimensions_and_luma() {
        let dir = std::env::temp_dir().join(format!("texmcp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_test_png(&dir, "grad.png", 64, 32);

        let meta = analyze(&path).unwrap();
        assert_eq!((meta.width, meta.height), (64, 32));
        assert!(meta.luma_mean > 0.0);
        assert!(meta.power_of_two, "64x32 is 2^n x 2^n");
        assert!(!meta.is_square);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn seam_detects_discontinuity() {
        let dir = std::env::temp_dir().join(format!("texmcp-seam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_test_png(&dir, "ramp.png", 128, 128);

        let report = seam_report(&path).unwrap();
        // 渐变左暗右亮，环绕缝必然很大
        assert_eq!(report.verdict, "seam");
        assert!(report.horizontal_ratio > 0.3);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn thumbnail_respects_max_dim() {
        let dir = std::env::temp_dir().join(format!("texmcp-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_test_png(&dir, "big.png", 256, 128);

        let thumb = thumbnail_png(&path, 64).unwrap();
        assert!(thumb.scaled);
        assert!(thumb.width <= 64 && thumb.height <= 64);
        assert!(!thumb.png.is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_is_reported() {
        let err = analyze(Path::new("/nonexistent/none.png")).unwrap_err();
        assert!(matches!(err, ImagingError::NotFound { .. }));
    }
}
