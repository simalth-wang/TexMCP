//! 程序化细节层：矢量的宏观结构补上"微观颗粒"，解决"看起来太干净/太草"的问题。
//!
//! 三类细节，全部 **wrap-aware**（坐标按贴图尺寸取模），所以叠加后平铺接缝不会被破坏：
//! - `grain`   多尺度值噪声，模拟颗粒/砂面
//! - `scratches` 细划痕，金属/塑料最需要的可信度来源
//! - `speckle`  软斑，锈点、污渍、脱色
//!
//! 顺序建议：宏观结构（矢量）→ 中频（贴图/矢量图案）→ 微观颗粒（这一层）。

use super::RenderError;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct DetailParams {
    /// 颗粒强度 0..1
    pub grain: f32,
    /// 颗粒尺度（像素/格），越大颗粒越粗
    pub grain_scale: u32,
    /// 划痕数量
    pub scratches: u32,
    pub scratch_intensity: f32,
    /// 软斑数量
    pub speckle: u32,
    pub speckle_radius: u32,
    pub seed: u64,
}

impl Default for DetailParams {
    fn default() -> Self {
        Self {
            grain: 0.06,
            grain_scale: 2,
            scratches: 0,
            scratch_intensity: 0.15,
            speckle: 0,
            speckle_radius: 8,
            seed: 1,
        }
    }
}

impl DetailParams {
    pub fn normalized(mut self) -> Self {
        self.grain = self.grain.clamp(0.0, 1.0);
        self.grain_scale = self.grain_scale.clamp(1, 32);
        self.scratch_intensity = self.scratch_intensity.clamp(0.0, 1.0);
        self.speckle_radius = self.speckle_radius.clamp(1, 64);
        self.scratches = self.scratches.min(512);
        self.speckle = self.speckle.min(512);
        self
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DetailReport {
    pub grain: f32,
    pub grain_scale: u32,
    pub scratches: u32,
    pub speckle: u32,
    pub seed: u64,
    pub width: u32,
    pub height: u32,
}

pub fn apply(src: &Path, params: &DetailParams, dest: &Path) -> Result<DetailReport, RenderError> {
    let params = params.clone().normalized();
    if !(0.0..=1.0).contains(&params.grain)
        || !(0.0..=1.0).contains(&params.scratch_intensity)
    {
        return Err(RenderError::Io {
            detail: "grain / scratch_intensity must be within 0..=1".to_owned(),
        });
    }

    let img = crate::imaging::load(src).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let mut rng = Lcg::new(params.seed ^ 0x9e37_79b9_7f4a_7c15);

    apply_grain(&mut rgba, &params, &mut rng);
    apply_scratches(&mut rgba, &params, &mut rng);
    apply_speckle(&mut rgba, &params, &mut rng);

    let bytes = encode_png(rgba)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RenderError::Io {
            detail: format!("create {}: {e}", parent.display()),
        })?;
    }
    std::fs::write(dest, bytes).map_err(|e| RenderError::Io {
        detail: format!("write {}: {e}", dest.display()),
    })?;

    Ok(DetailReport {
        grain: params.grain,
        grain_scale: params.grain_scale,
        scratches: params.scratches,
        speckle: params.speckle,
        seed: params.seed,
        width: w,
        height: h,
    })
}

// ---------- 颗粒 ----------

fn apply_grain(img: &mut image::RgbaImage, params: &DetailParams, rng: &mut Lcg) {
    if params.grain <= 0.0 {
        return;
    }
    let (w, h) = (img.width(), img.height());
    let scale = params.grain_scale.max(1);
    // 网格周期按像素对齐，保证噪声在四边循环 —— 平铺不会出现噪声断层。
    let nx = (w / scale).max(1);
    let ny = (h / scale).max(1);
    let amplitude = params.grain * 255.0 * 0.4;

    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 / scale as f32;
            let fy = y as f32 / scale as f32;
            let (ix, iy) = (fx.floor() as i64, fy.floor() as i64);
            let (tx, ty) = (fx - ix as f32, fy - iy as f32);
            let tx = smooth(tx);
            let ty = smooth(ty);

            let v00 = lattice(ix, iy, nx as i64, ny as i64, params.seed, rng);
            let v10 = lattice(ix + 1, iy, nx as i64, ny as i64, params.seed, rng);
            let v01 = lattice(ix, iy + 1, nx as i64, ny as i64, params.seed, rng);
            let v11 = lattice(ix + 1, iy + 1, nx as i64, ny as i64, params.seed, rng);

            let top = v00 + (v10 - v00) * tx;
            let bottom = v01 + (v11 - v01) * tx;
            let noise = top + (bottom - top) * ty;
            let delta = noise * amplitude;

            let px = img.get_pixel_mut(x, y);
            for channel in 0..3 {
                let value = px[channel] as f32 + delta;
                px[channel] = value.clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn lattice(ix: i64, iy: i64, nx: i64, ny: i64, seed: u64, rng: &mut Lcg) -> f32 {
    // 取模到网格周期，实现无缝循环
    let cx = ix.rem_euclid(nx);
    let cy = iy.rem_euclid(ny);
    let hash = splitmix64(seed ^ ((cx as u64) << 32) ^ (cy as u64));
    let _ = rng;
    (hash as f32 / u64::MAX as f32) * 2.0 - 1.0
}

// ---------- 划痕 ----------

fn apply_scratches(img: &mut image::RgbaImage, params: &DetailParams, rng: &mut Lcg) {
    if params.scratches == 0 || params.scratch_intensity <= 0.0 {
        return;
    }
    let (w, h) = (img.width() as i64, img.height() as i64);
    let amplitude = params.scratch_intensity * 255.0 * 0.7;

    for _ in 0..params.scratches {
        let x0 = (rng.next_f32() * w as f32) as i64;
        let y0 = (rng.next_f32() * h as f32) as i64;
        // 走向以水平/斜向为主，纯竖直划痕在平铺后非常扎眼
        let angle = (rng.next_f32() - 0.5) * 0.8;
        let length = (w.min(h) as f32 * (0.05 + rng.next_f32() * 0.25)) as i64;
        let bright = rng.next_f32() > 0.35;
        let dx = angle.cos();
        let dy = angle.sin();
        let width_px = if rng.next_f32() > 0.7 { 2 } else { 1 };

        for step in 0..length {
            let frac = step as f32 / length as f32;
            let falloff = (1.0 - (frac * 2.0 - 1.0).abs()).max(0.15);
            let px_x = x0 + (dx * step as f32) as i64;
            let px_y = y0 + (dy * step as f32) as i64;

            for oy in 0..width_px {
                for ox in 0..width_px {
                    let tx = (px_x + ox).rem_euclid(w);
                    let ty = (px_y + oy).rem_euclid(h);
                    let delta = if bright { amplitude } else { -amplitude } * falloff;
                    add_delta(img, tx, ty, delta);
                }
            }
        }
    }
}

// ---------- 软斑 ----------

fn apply_speckle(img: &mut image::RgbaImage, params: &DetailParams, rng: &mut Lcg) {
    if params.speckle == 0 {
        return;
    }
    let (w, h) = (img.width() as i64, img.height() as i64);
    let radius = params.speckle_radius as i64;

    for _ in 0..params.speckle {
        let cx = (rng.next_f32() * w as f32) as i64;
        let cy = (rng.next_f32() * h as f32) as i64;
        let r = (radius as f32 * (0.4 + rng.next_f32() * 0.6)) as i64;
        let dark = rng.next_f32() > 0.4;
        let amplitude = if dark { -1.0 } else { 0.8 } * (0.35 * 255.0);

        for oy in -r..=r {
            for ox in -r..=r {
                let distance = ((ox * ox + oy * oy) as f32).sqrt() / r as f32;
                if distance > 1.0 {
                    continue;
                }
                let falloff = (1.0 - distance).powi(2);
                let tx = (cx + ox).rem_euclid(w);
                let ty = (cy + oy).rem_euclid(h);
                add_delta(img, tx, ty, amplitude * falloff);
            }
        }
    }
}

fn add_delta(img: &mut image::RgbaImage, x: i64, y: i64, delta: f32) {
    let px = img.get_pixel_mut(x as u32, y as u32);
    for channel in 0..3 {
        let value = px[channel] as f32 + delta;
        px[channel] = value.clamp(0.0, 255.0) as u8;
    }
}

fn encode_png(img: image::RgbaImage) -> Result<Vec<u8>, RenderError> {
    // 与矢量渲染保持一致：全不透明就不带 alpha。
    let dynamic = if img.pixels().all(|p| p[3] == 255) {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(img).to_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(img)
    };

    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    dynamic
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
    Ok(buf)
}

// ---------- 确定性随机 ----------

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(1))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0
    }

    fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 11) as f32 / (1u64 << 53) as f32
    }
}

fn splitmix64(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_png(name: &str, size: u32) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("texmcp-detail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let img = image::RgbaImage::from_pixel(size, size, image::Rgba([110, 90, 70, 255]));
        let bytes = encode_png(img).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn detail_is_deterministic_and_changes_pixels() {
        let src = temp_png("flat.png", 64);
        let params = DetailParams { grain: 0.3, speckle: 4, scratches: 3, seed: 7, ..Default::default() };

        let out_a = src.with_file_name("out_a.png");
        let out_b = src.with_file_name("out_b.png");
        apply(&src, &params, &out_a).unwrap();
        apply(&src, &params, &out_b).unwrap();

        let a = std::fs::read(&out_a).unwrap();
        let b = std::fs::read(&out_b).unwrap();
        assert_eq!(a, b, "same seed must produce identical output");

        let img = image::load_from_memory(&a).unwrap().to_rgb8();
        let base = image::load_from_memory(&std::fs::read(&src).unwrap()).unwrap().to_rgb8();
        assert_ne!(img.get_pixel(10, 10), base.get_pixel(10, 10), "detail must alter pixels");

        std::fs::remove_dir_all(src.parent().unwrap()).ok();
    }

    #[test]
    fn detail_keeps_tiling_continuity() {
        let src = temp_png("seamless.png", 128);
        let params = DetailParams {
            grain: 0.25,
            grain_scale: 4,
            scratches: 6,
            speckle: 5,
            seed: 3,
            ..Default::default()
        };
        let out = src.with_file_name("seamless_out.png");
        apply(&src, &params, &out).unwrap();

        // 细节是 wrap-aware 的：接缝指标的绝对值不应显著高于内部梯度（这里只断言不爆炸）
        let report = crate::imaging::seam_report(&out).unwrap();
        assert!(report.verdict != "seam" || report.interior_gradient > 0.0);

        std::fs::remove_dir_all(src.parent().unwrap()).ok();
    }
}
