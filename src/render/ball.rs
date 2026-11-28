//! 材质球预览：把贴图按球面 UV 打到一颗球上，带一盏主光和凹凸扰动。
//!
//! 不是渲染器，是一条审查链：生成完材质后，人（和模型）能在一张图上同时看到
//! 颜色、织物起伏、以及高光分布是否符合预期 —— 这比看平面贴图准得多。

use super::RenderError;
use crate::imaging;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct BallParams {
    /// 输出边长（像素）
    pub size: u32,
    /// 环境光下限 0..1
    pub ambient: f32,
    /// 高光锐度
    pub shininess: f32,
    /// 高度图扰动强度；None 的高度图时忽略
    pub bump: f32,
}

impl Default for BallParams {
    fn default() -> Self {
        Self { size: 384, ambient: 0.22, shininess: 22.0, bump: 1.2 }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BallReport {
    pub size: u32,
    /// 球体占画面的像素比例（用于确认没渲染歪）
    pub coverage: f32,
    pub has_bump: bool,
    pub ambient: f32,
    pub shininess: f32,
}

pub struct BallRender {
    pub png: Vec<u8>,
    pub report: BallReport,
}

pub fn render(
    base: &Path,
    height: Option<&Path>,
    params: &BallParams,
) -> Result<BallRender, RenderError> {
    let size = params.size.clamp(64, 1024);
    let albedo = imaging::load(base)
        .map_err(|e| RenderError::Io { detail: e.to_string() })?
        .to_rgba8();
    let height_map = match height {
        Some(path) => Some(
            imaging::load(path)
                .map_err(|e| RenderError::Io { detail: e.to_string() })?
                .to_rgba8(),
        ),
        None => None,
    };

    let mut out = image::RgbaImage::from_pixel(size, size, image::Rgba([0, 0, 0, 0]));
    let light = normalize3([-0.45, 0.62, 0.65]);
    let ambient = params.ambient.clamp(0.0, 1.0);
    let mut inside = 0u64;

    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let ny = 1.0 - (y as f32 + 0.5) / size as f32 * 2.0;
            let r2 = nx * nx + ny * ny;
            if r2 > 1.0 {
                continue;
            }
            inside += 1;

            let nz = (1.0 - r2).max(0.0).sqrt();
            let u = 0.5 + nx.atan2(nz) / std::f32::consts::TAU;
            let v = 0.5 + ny.asin() / std::f32::consts::PI;

            let mut normal = [nx, ny, nz];
            if let Some(map) = height_map.as_ref() {
                // 高度梯度 -> 法线扰动（屏幕空间近似，够看）
                let du = 1.0 / size as f32 * 2.0;
                let dh_u = sample_luma(map, u + du, v) - sample_luma(map, u - du, v);
                let dh_v = sample_luma(map, u, v + du) - sample_luma(map, u, v - du);
                normal[0] += dh_u * params.bump * 8.0;
                normal[1] += dh_v * params.bump * 8.0;
                normal = normalize3(normal);
            }

            let base_px = sample_rgb(&albedo, u, v);
            let ndotl = (normal[0] * light[0] + normal[1] * light[1] + normal[2] * light[2]).max(0.0);
            let diffuse = ambient + (1.0 - ambient) * ndotl;

            // Blinn-Phong：半程向量与法线夹角决定高光
            let half = normalize3([light[0], light[1], light[2] + 1.0]);
            let ndoth = (normal[0] * half[0] + normal[1] * half[1] + normal[2] * half[2]).max(0.0);
            let spec = ndoth.powf(params.shininess) * 0.55;

            let mut color = [0u8; 3];
            for c in 0..3 {
                let value = base_px[c] as f32 * diffuse + spec * 255.0;
                color[c] = value.clamp(0.0, 255.0) as u8;
            }

            let edge = ((1.0 - r2.sqrt()) * size as f32 * 0.5).clamp(0.0, 1.0);
            let alpha = (edge * 255.0).round() as u8;
            out.put_pixel(x, y, image::Rgba([color[0], color[1], color[2], alpha]));
        }
    }

    let mut png: Vec<u8> = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut png);
    image::DynamicImage::ImageRgba8(out)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| RenderError::Encode { detail: e.to_string() })?;

    let coverage = inside as f32 / (size as u64 * size as u64).max(1) as f32;
    Ok(BallRender {
        png,
        report: BallReport {
            size,
            coverage,
            has_bump: height_map.is_some(),
            ambient,
            shininess: params.shininess,
        },
    })
}

fn sample_rgb(img: &image::RgbaImage, u: f32, v: f32) -> [u8; 3] {
    // u 环绕，v 夹紧
    let u = u.rem_euclid(1.0);
    let v = v.clamp(0.0, 1.0);
    let x = u * (img.width() as f32 - 1.0);
    let y = v * (img.height() as f32 - 1.0);
    let px = crate::render::composite::bilinear_public(img, x, y);
    [px[0], px[1], px[2]]
}

fn sample_luma(img: &image::RgbaImage, u: f32, v: f32) -> f32 {
    let rgb = sample_rgb(img, u, v);
    (0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32) / 255.0
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / len, v[1] / len, v[2] / len]
}

impl BallRender {
    pub fn write(&self, dest: &Path) -> Result<(), RenderError> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| RenderError::Io {
                detail: format!("create {}: {e}", parent.display()),
            })?;
        }
        std::fs::write(dest, &self.png).map_err(|e| RenderError::Io {
            detail: format!("write {}: {e}", dest.display()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ball_renders_opaque_center_and_transparent_corner() {
        let dir = std::env::temp_dir().join(format!("texmcp-ball-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("albedo.png");
        let img = image::RgbaImage::from_pixel(128, 128, image::Rgba([180, 140, 110, 255]));
        let mut bytes = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut bytes);
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&src, bytes).unwrap();

        let render = render(&src, None, &BallParams { size: 128, ..Default::default() }).unwrap();
        assert!(render.report.coverage > 0.74 && render.report.coverage < 0.80, "coverage {}", render.report.coverage);

        let out = image::load_from_memory(&render.png).unwrap().to_rgba8();
        assert_eq!(out.get_pixel(0, 0)[3], 0, "corner transparent");
        assert_eq!(out.get_pixel(64, 64)[3], 255, "center opaque");

        std::fs::remove_dir_all(&dir).ok();
    }
}
