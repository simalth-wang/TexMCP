//! 织纹（weave）：床单、麻布、牛仔这类材质，结构就是"经纬交错"。
//!
//! 用正弦网格调制亮度，参数只有图案、密度、强度。**周期数取整数**，因此四个方向都严格循环，
//! 叠加后平铺依旧无缝 —— 这也是必须程序化而不能靠生图的原因。

use super::RenderError;
use crate::imaging;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeavePattern {
    /// 平纹：经纬一上一下，格状
    Plain,
    /// 斜纹：45° 斜向脊线（牛仔布）
    Twill,
    /// 缎纹：长浮线，纵向为主，光泽强
    Satin,
    /// 人字纹：斜向交替
    Herringbone,
}

impl WeavePattern {
    pub fn parse(input: &str) -> Option<Self> {
        match input.to_ascii_lowercase().as_str() {
            "plain" => Some(WeavePattern::Plain),
            "twill" => Some(WeavePattern::Twill),
            "satin" => Some(WeavePattern::Satin),
            "herringbone" => Some(WeavePattern::Herringbone),
            _ => None,
        }
    }

    fn modulation(self, u: f32, v: f32) -> f32 {
        let tau = std::f32::consts::TAU;
        let su = (tau * u).sin();
        let sv = (tau * v).sin();
        match self {
            WeavePattern::Plain => su * sv,
            WeavePattern::Twill => (tau * (u + v) * 0.5).sin(),
            WeavePattern::Satin => su * 0.75 + sv * 0.35,
            WeavePattern::Herringbone => {
                // 按行翻转斜向，形成人字
                let flip = if (v * 2.0).floor() as i64 % 2 == 0 { 1.0 } else { -1.0 };
                (tau * (u + flip * v) * 0.5).sin()
            }
        }
        .clamp(-1.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct WeaveParams {
    pub pattern: WeavePattern,
    /// 一个方向上的周期数（整数），越大线越密
    pub threads: u32,
    /// 明暗强度 0..1
    pub strength: f32,
    /// 高光抬升（缎纹用大一点）
    pub sheen: f32,
}

impl Default for WeaveParams {
    fn default() -> Self {
        Self { pattern: WeavePattern::Plain, threads: 64, strength: 0.12, sheen: 0.2 }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WeaveReport {
    pub pattern: &'static str,
    pub threads: u32,
    pub strength: f32,
    pub sheen: f32,
    pub width: u32,
    pub height: u32,
}

pub fn apply(src: &Path, params: &WeaveParams, dest: &Path) -> Result<WeaveReport, RenderError> {
    if !(2..=512).contains(&params.threads) {
        return Err(RenderError::Io {
            detail: format!("threads must be within 2..=512, got {}", params.threads),
        });
    }

    let img = imaging::load(src).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let strength = params.strength.clamp(0.0, 1.0);
    let sheen = params.sheen.clamp(0.0, 1.0);

    for y in 0..h {
        for x in 0..w {
            let u = params.threads as f32 * x as f32 / w as f32;
            let v = params.threads as f32 * y as f32 / h as f32;
            let m = params.pattern.modulation(u, v);

            let factor = 1.0 + strength * m * 0.5;
            let lift = sheen * strength * m.max(0.0) * 22.0;

            let mut px = *rgba.get_pixel(x, y);
            for channel in 0..3 {
                let value = px[channel] as f32 * factor + lift;
                px[channel] = value.clamp(0.0, 255.0) as u8;
            }
            rgba.put_pixel(x, y, px);
        }
    }

    let bytes = encode_png(rgba)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RenderError::Io {
            detail: format!("create {}: {e}", parent.display()),
        })?;
    }
    std::fs::write(dest, bytes).map_err(|e| RenderError::Io {
        detail: format!("write {}: {e}", dest.display()),
    })?;

    Ok(WeaveReport {
        pattern: match params.pattern {
            WeavePattern::Plain => "plain",
            WeavePattern::Twill => "twill",
            WeavePattern::Satin => "satin",
            WeavePattern::Herringbone => "herringbone",
        },
        threads: params.threads,
        strength,
        sheen,
        width: w,
        height: h,
    })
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

    #[test]
    fn weave_is_periodic_across_edges() {
        let dir = std::env::temp_dir().join(format!("texmcp-weave-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("flat.png");
        let img = image::RgbaImage::from_pixel(128, 128, image::Rgba([160, 160, 160, 255]));
        std::fs::write(&src, encode_png(img).unwrap()).unwrap();

        let out = dir.join("woven.png");
        let report = apply(
            &src,
            &WeaveParams { pattern: WeavePattern::Plain, threads: 16, strength: 0.4, sheen: 0.2 },
            &out,
        )
        .unwrap();
        assert_eq!(report.threads, 16);

        // 整数周期 -> 平铺后应无硬缝
        let seam = crate::imaging::seam_report(&out).unwrap();
        assert_ne!(seam.verdict, "seam", "integer thread count must stay seamless");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn patterns_differ() {
        let dir = std::env::temp_dir().join(format!("texmcp-weave2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("flat2.png");
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([120, 120, 120, 255]));
        std::fs::write(&src, encode_png(img).unwrap()).unwrap();

        let mut hashes = std::collections::HashSet::new();
        for pattern in [
            WeavePattern::Plain,
            WeavePattern::Twill,
            WeavePattern::Satin,
            WeavePattern::Herringbone,
        ] {
            let out = dir.join(format!("{:?}.png", pattern));
            apply(
                &src,
                &WeaveParams { pattern, threads: 8, strength: 0.5, sheen: 0.1 },
                &out,
            )
            .unwrap();
            let bytes = std::fs::read(&out).unwrap();
            hashes.insert(bytes.len() + bytes[1000] as usize);
        }
        assert_eq!(hashes.len(), 4, "each pattern must produce distinct output");

        std::fs::remove_dir_all(&dir).ok();
    }
}
