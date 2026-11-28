//! 精细调色：区域蒙版调整 + 全局光感 + 区域数值采样。
//!
//! 三件事的共同点：**都是点算子**（每个像素独立计算），所以不会引入新的接缝，
//! 平铺贴图随便调都还是无缝的。这和叠加/模糊那类邻域算子不同。
//!
//! 蒙版用环绕坐标计算：区域压到右边缘时，左边缘同时生效，和 `place_overlays` 同一套语义。

use super::RenderError;
use crate::imaging;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MaskShape {
    Rect,
    Ellipse,
}

impl MaskShape {
    pub fn parse(input: &str) -> Option<Self> {
        match input.to_ascii_lowercase().as_str() {
            "rect" => Some(MaskShape::Rect),
            "ellipse" => Some(MaskShape::Ellipse),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RegionAdjust {
    pub shape: MaskShape,
    /// 中心与尺寸，归一化；中心可越界（自动环绕）
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
    pub rotation_deg: f32,
    /// 羽化占区域半宽的比例 0..0.9
    pub feather: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub gamma: f32,
    pub highlights: f32,
    pub shadows: f32,
}

impl RegionAdjust {
    pub fn neutral() -> Self {
        Self {
            shape: MaskShape::Ellipse,
            cx: 0.5,
            cy: 0.5,
            w: 0.4,
            h: 0.4,
            rotation_deg: 0.0,
            feather: 0.4,
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            gamma: 1.0,
            highlights: 0.0,
            shadows: 0.0,
        }
    }

    fn is_noop(&self) -> bool {
        (self.brightness).abs() < 1e-4
            && (self.contrast).abs() < 1e-4
            && (self.saturation).abs() < 1e-4
            && (self.temperature).abs() < 1e-4
            && (self.gamma - 1.0).abs() < 1e-4
            && (self.highlights).abs() < 1e-4
            && (self.shadows).abs() < 1e-4
    }

    /// 环绕蒙版权重：0 完全不影响，1 完全生效。
    pub(crate) fn weight(&self, x: f32, y: f32) -> f32 {
        // 归一化后按环绕取最近副本
        let dx_n = wrap_delta(x - self.cx);
        let dy_n = wrap_delta(y - self.cy);
        let angle = self.rotation_deg.to_radians();
        let (s, c) = (angle.sin(), angle.cos());
        let lx = dx_n * c + dy_n * s;
        let ly = -dx_n * s + dy_n * c;

        let hw = (self.w * 0.5).max(1e-4);
        let hh = (self.h * 0.5).max(1e-4);
        let f = self.feather.clamp(0.0, 0.9);

        let shape = match self.shape {
            MaskShape::Ellipse => {
                let d = ((lx / hw).powi(2) + (ly / hh).powi(2)).sqrt();
                1.0 - smoothstep(1.0 - f, 1.0, d)
            }
            MaskShape::Rect => {
                let wx = 1.0 - smoothstep(1.0 - f, 1.0, (lx.abs() / hw).min(1.0));
                let wy = 1.0 - smoothstep(1.0 - f, 1.0, (ly.abs() / hh).min(1.0));
                wx.min(wy)
            }
        };
        shape.clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct GlobalTone {
    pub exposure: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub highlights: f32,
    pub shadows: f32,
    /// 1.0 = 不变
    pub gamma: f32,
}

impl GlobalTone {
    #[allow(dead_code)]
    pub fn identity() -> Self {
        Self { exposure: 0.0, contrast: 0.0, saturation: 0.0, temperature: 0.0, highlights: 0.0, shadows: 0.0, gamma: 1.0 }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ToneReport {
    pub width: u32,
    pub height: u32,
    pub regions: usize,
    /// 权重 > 0.05 的像素比例
    pub covered_ratio: f32,
    pub luma_before: f32,
    pub luma_after: f32,
    pub clipped_ratio: f32,
}

pub fn adjust_regions(
    src: &Path,
    regions: &[RegionAdjust],
    dest: &Path,
) -> Result<ToneReport, RenderError> {
    let img = imaging::load(src).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let mut luma_before = 0.0f64;
    let mut luma_after = 0.0f64;
    let mut covered = 0u64;
    let mut clipped = 0u64;

    for y in 0..h {
        let yn = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let xn = (x as f32 + 0.5) / w as f32;
            let px = *rgba.get_pixel(x, y);
            let before_luma = luma_of([px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0]);
            luma_before += before_luma as f64;

            let mut weight = 0.0f32;
            let mut params = RegionAdjust::neutral();
            for region in regions {
                if region.is_noop() {
                    continue;
                }
                let wgt = region.weight(xn, yn);
                if wgt > weight {
                    weight = wgt;
                    params = region.clone();
                }
            }
            if weight <= 0.001 {
                luma_after += before_luma as f64;
                continue;
            }

            covered += 1;
            let adjusted = apply_tone(
                [srgb_to_linear(px[0] as f32 / 255.0), srgb_to_linear(px[1] as f32 / 255.0), srgb_to_linear(px[2] as f32 / 255.0)],
                params.brightness,
                params.contrast,
                params.saturation,
                params.temperature,
                params.highlights,
                params.shadows,
                params.gamma,
            );

            let mut out = px;
            for channel in 0..3 {
                let original = srgb_to_linear(px[channel] as f32 / 255.0);
                let blended = original + (adjusted[channel] - original) * weight;
                let value = linear_to_srgb(blended);
                if value <= 0.001 || value >= 0.999 {
                    clipped += 1;
                }
                out[channel] = (value * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            rgba.put_pixel(x, y, out);
            luma_after += luma_of([out[0] as f32 / 255.0, out[1] as f32 / 255.0, out[2] as f32 / 255.0]) as f64;
        }
    }

    save(rgba, dest)?;
    let total = (w as u64 * h as u64).max(1);
    Ok(ToneReport {
        width: w,
        height: h,
        regions: regions.len(),
        covered_ratio: covered as f32 / total as f32,
        luma_before: (luma_before / total as f64) as f32,
        luma_after: (luma_after / total as f64) as f32,
        clipped_ratio: clipped as f32 / (total as f32 * 3.0),
    })
}

pub fn tune(src: &Path, tone: &GlobalTone, dest: &Path) -> Result<ToneReport, RenderError> {
    let img = imaging::load(src).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let mut before_sum = 0.0f64;
    let mut after_sum = 0.0f64;
    let mut clipped = 0u64;

    for pixel in rgba.pixels_mut() {
        let mut linear = [
            srgb_to_linear(pixel[0] as f32 / 255.0),
            srgb_to_linear(pixel[1] as f32 / 255.0),
            srgb_to_linear(pixel[2] as f32 / 255.0),
        ];
        before_sum += luma_of([
            pixel[0] as f32 / 255.0,
            pixel[1] as f32 / 255.0,
            pixel[2] as f32 / 255.0,
        ]) as f64;
        linear = apply_tone(
            linear,
            tone.exposure,
            tone.contrast,
            tone.saturation,
            tone.temperature,
            tone.highlights,
            tone.shadows,
            tone.gamma,
        );
        for channel in 0..3 {
            let value = linear_to_srgb(linear[channel]);
            if value <= 0.001 || value >= 0.999 {
                clipped += 1;
            }
            pixel[channel] = (value * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        after_sum += luma_of([
            pixel[0] as f32 / 255.0,
            pixel[1] as f32 / 255.0,
            pixel[2] as f32 / 255.0,
        ]) as f64;
    }

    save(rgba, dest)?;
    let total = (w as u64 * h as u64).max(1);
    Ok(ToneReport {
        width: w,
        height: h,
        regions: 0,
        covered_ratio: 1.0,
        luma_before: (before_sum / total as f64) as f32,
        luma_after: (after_sum / total as f64) as f32,
        clipped_ratio: clipped as f32 / (total as f32 * 3.0),
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_tone(
    mut rgb: [f32; 3],
    exposure: f32,
    contrast: f32,
    saturation: f32,
    temperature: f32,
    highlights: f32,
    shadows: f32,
    gamma: f32,
) -> [f32; 3] {
    // 曝光：线性空间乘 2^stops
    if exposure.abs() > 1e-4 {
        let factor = 2.0f32.powf(exposure);
        for value in rgb.iter_mut() {
            *value *= factor;
        }
    }
    // 对比度：绕 0.5 中灰
    if contrast.abs() > 1e-4 {
        for value in rgb.iter_mut() {
            *value = (*value - 0.5) * (1.0 + contrast) + 0.5;
        }
    }
    // 色温：暖 +R -B，冷反之
    if temperature.abs() > 1e-4 {
        rgb[0] += temperature * 0.10;
        rgb[2] -= temperature * 0.10;
    }
    // 饱和度
    if saturation.abs() > 1e-4 {
        let luma = luma_of(rgb);
        for value in rgb.iter_mut() {
            *value = luma + (*value - luma) * (1.0 + saturation);
        }
    }
    // 高光 / 暗部：只抬被子区域，避免整体发灰
    if highlights.abs() > 1e-4 || shadows.abs() > 1e-4 {
        let luma = luma_of(rgb).clamp(0.0, 1.0);
        let lift = highlights * luma * luma * 0.45 + shadows * (1.0 - luma) * (1.0 - luma) * 0.45;
        for value in rgb.iter_mut() {
            *value += lift;
        }
    }
    // gamma：>1 提亮中间调
    if (gamma - 1.0).abs() > 1e-4 {
        let g = gamma.clamp(0.1, 10.0);
        for value in rgb.iter_mut() {
            *value = value.max(0.0).powf(1.0 / g);
        }
    }
    [
        rgb[0].clamp(0.0, 1.0),
        rgb[1].clamp(0.0, 1.0),
        rgb[2].clamp(0.0, 1.0),
    ]
}

pub fn wrap_delta(delta: f32) -> f32 {
    let mut d = delta.rem_euclid(1.0);
    if d > 0.5 {
        d -= 1.0;
    }
    d
}

fn luma_of(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    if edge1 <= edge0 {
        return if value >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn save(img: image::RgbaImage, dest: &Path) -> Result<(), RenderError> {
    // 全不透明就输出 RGB —— 避免下游把"没有透明信息"误判成需要 opacity 通道
    let fully_opaque = img.pixels().all(|p| p[3] == 255);
    let bytes = if fully_opaque {
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .to_rgb8()
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
        buf
    } else {
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
        buf
    };
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RenderError::Io {
            detail: format!("create {}: {e}", parent.display()),
        })?;
    }
    std::fs::write(dest, bytes).map_err(|e| RenderError::Io {
        detail: format!("write {}: {e}", dest.display()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("texmcp-tone-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn gray(size: u32, value: u8, name: &str, d: &Path) -> std::path::PathBuf {
        let path = d.join(name);
        let img = image::RgbaImage::from_pixel(size, size, image::Rgba([value, value, value, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn region_only_touches_its_area() {
        let d = dir("region");
        let src = gray(64, 128, "flat.png", &d);
        let out = d.join("out.png");

        let mut region = RegionAdjust::neutral();
        region.cx = 0.5;
        region.cy = 0.5;
        region.w = 0.4;
        region.h = 0.4;
        region.feather = 0.2;
        region.brightness = 0.6;

        let report = adjust_regions(&src, &[region], &out).unwrap();
        assert!(report.covered_ratio > 0.10 && report.covered_ratio < 0.20, "{}", report.covered_ratio);

        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgba8();
        assert!(img.get_pixel(32, 32)[0] > 150, "center must brighten");
        assert_eq!(img.get_pixel(1, 1)[0], 128, "corner must stay untouched");

        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn region_mask_wraps_at_edge() {
        let d = dir("wrap");
        let src = gray(64, 100, "flat.png", &d);
        let out = d.join("out.png");

        let mut region = RegionAdjust::neutral();
        region.shape = MaskShape::Rect;
        region.cx = 1.0;
        region.cy = 0.5;
        region.w = 0.4;
        region.h = 0.6;
        region.feather = 0.1;
        region.brightness = 0.8;

        adjust_regions(&src, &[region], &out).unwrap();
        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgba8();
        assert!(img.get_pixel(63, 32)[0] > 120, "right edge brightened");
        assert!(img.get_pixel(0, 32)[0] > 120, "left edge must wrap");

        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn global_tune_changes_mean_and_reports() {
        let d = dir("global");
        let src = gray(48, 120, "flat.png", &d);
        let out = d.join("out.png");

        let tone = GlobalTone { exposure: 0.5, gamma: 1.2, ..GlobalTone::identity() };
        let report = tune(&src, &tone, &out).unwrap();
        assert!(report.luma_after > report.luma_before, "{} -> {}", report.luma_before, report.luma_after);

        std::fs::remove_dir_all(&d).ok();
    }
}
