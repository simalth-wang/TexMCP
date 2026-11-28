//! alpha 通道编辑：把 RGB 转成可用的不透明度。
//!
//! 常见需求：亮度当遮罩（深色污渍 → 半透明）、按颜色抠、反转、gamma 收边、
//! 硬阈值做剪纸感。全部是点算子，不影响平铺。

use super::RenderError;
use crate::imaging;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlphaSource {
    /// 用亮度：亮处不透明（low/high 是亮度区间）
    Luma,
    /// 用指定颜色的距离：接近 key 的地方透明
    Color,
    /// 基于已有 alpha 再加工
    Existing,
}

impl AlphaSource {
    pub fn parse(input: &str) -> Option<Self> {
        match input.to_ascii_lowercase().as_str() {
            "luma" => Some(AlphaSource::Luma),
            "color" => Some(AlphaSource::Color),
            "existing" => Some(AlphaSource::Existing),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AlphaParams {
    pub source: AlphaSource,
    /// Color 模式的目标色
    pub key: Option<[u8; 3]>,
    /// 起始阈值（Luma 用亮度 0..1；Color 用距离 0..1）
    pub low: f32,
    pub high: f32,
    pub invert: bool,
    /// >1 收边更硬，<1 更软
    pub gamma: f32,
    /// 硬阈值：给值就二值化
    pub threshold: Option<f32>,
}

impl Default for AlphaParams {
    fn default() -> Self {
        Self {
            source: AlphaSource::Luma,
            key: None,
            low: 0.15,
            high: 0.75,
            invert: false,
            gamma: 1.0,
            threshold: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AlphaReport {
    pub width: u32,
    pub height: u32,
    pub source: &'static str,
    pub coverage: f32,
    pub soft_edge_ratio: f32,
    pub inverted: bool,
    pub threshold: Option<f32>,
}

pub fn edit(src: &Path, params: &AlphaParams, dest: &Path) -> Result<AlphaReport, RenderError> {
    let img = imaging::load(src).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let low = params.low.clamp(0.0, 1.0);
    let high = params.high.clamp(low + 0.001, 1.0);
    let mut opaque = 0u64;
    let mut soft = 0u64;

    for pixel in rgba.pixels_mut() {
        let base = match params.source {
            AlphaSource::Luma => {
                let luma = 0.2126 * pixel[0] as f32 + 0.7152 * pixel[1] as f32 + 0.0722 * pixel[2] as f32;
                smoothstep(low, high, luma / 255.0)
            }
            AlphaSource::Color => {
                let key = params.key.unwrap_or([255, 255, 255]);
                let distance = color_distance([pixel[0], pixel[1], pixel[2]], key);
                smoothstep(low, high, distance)
            }
            AlphaSource::Existing => pixel[3] as f32 / 255.0,
        };

        let mut alpha = if params.invert { 1.0 - base } else { base };
        alpha = alpha.clamp(0.0, 1.0).powf(1.0 / params.gamma.clamp(0.1, 10.0));
        if let Some(threshold) = params.threshold {
            alpha = if alpha >= threshold { 1.0 } else { 0.0 };
        }

        let value = (alpha * 255.0).round() as u8;
        if value == 255 {
            opaque += 1;
        } else if value > 0 {
            soft += 1;
        }
        pixel[3] = value;
    }

    let mut buf = Vec::new();
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RenderError::Io {
            detail: format!("create {}: {e}", parent.display()),
        })?;
    }
    std::fs::write(dest, buf).map_err(|e| RenderError::Io {
        detail: format!("write {}: {e}", dest.display()),
    })?;

    let total = (w as u64 * h as u64).max(1);
    Ok(AlphaReport {
        width: w,
        height: h,
        source: match params.source {
            AlphaSource::Luma => "luma",
            AlphaSource::Color => "color",
            AlphaSource::Existing => "existing",
        },
        coverage: opaque as f32 / total as f32,
        soft_edge_ratio: soft as f32 / total as f32,
        inverted: params.invert,
        threshold: params.threshold,
    })
}

fn color_distance(a: [u8; 3], b: [u8; 3]) -> f32 {
    let dr = (a[0] as f32 - b[0] as f32) / 255.0;
    let dg = (a[1] as f32 - b[1] as f32) / 255.0;
    let db = (a[2] as f32 - b[2] as f32) / 255.0;
    (0.2126 * dr * dr + 0.7152 * dg * dg + 0.0722 * db * db).sqrt()
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luma_alpha_and_invert() {
        let d = std::env::temp_dir().join(format!("texmcp-alpha-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("in.png");
        let img = image::RgbaImage::from_fn(32, 32, |x, _| {
            let v = if x < 16 { 20 } else { 240 };
            image::Rgba([v, v, v, 255])
        });
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&src, bytes).unwrap();

        let out = d.join("out.png");
        let report = edit(&src, &AlphaParams::default(), &out).unwrap();
        assert!(report.coverage > 0.4 && report.coverage < 0.6, "{}", report.coverage);

        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(2, 16)[3], 0, "dark side transparent");
        assert_eq!(img.get_pixel(30, 16)[3], 255, "light side opaque");

        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn color_key_removes_white() {
        let d = std::env::temp_dir().join(format!("texmcp-alpha2-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("in.png");
        let img = image::RgbaImage::from_fn(32, 32, |x, y| {
            if x > 8 && x < 24 && y > 8 && y < 24 {
                image::Rgba([60, 80, 40, 255])
            } else {
                image::Rgba([252, 252, 252, 255])
            }
        });
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&src, bytes).unwrap();

        let out = d.join("out.png");
        let params = AlphaParams { source: AlphaSource::Color, key: Some([252, 252, 252]), low: 0.05, high: 0.2, ..Default::default() };
        let report = edit(&src, &params, &out).unwrap();
        assert!(report.coverage > 0.15 && report.coverage < 0.35, "{}", report.coverage);

        std::fs::remove_dir_all(&d).ok();
    }
}
