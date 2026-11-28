//! 笔刷绘制：沿折线画柔边圆笔，用于裂纹、划痕、高光、手绘花纹。
//!
//! 和矢量绘制的区别：`draw_texture` 是"整张重画"，这里是"在已有材质上补几笔"，
//! 位置能精确到像素，笔刷带硬度/透明度/混合模式，代价是必须自己控形。
//!
//! 所有距离都按环绕（toroidal）算，跨边缘的笔触会在两侧连续出现。

use super::RenderError;
use super::composite::Blend;
use crate::imaging;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Stroke {
    /// 归一化折线点；单点即一个圆点
    pub points: Vec<[f32; 2]>,
    /// 笔刷直径，占贴图短边的比例
    pub width: f32,
    pub color: [u8; 3],
    pub opacity: f32,
    /// 0..1，越大边缘越硬
    pub hardness: f32,
    pub blend: Blend,
}

#[derive(Debug, Clone, Serialize)]
pub struct StrokeReport {
    pub width: u32,
    pub height: u32,
    pub strokes: usize,
    pub covered_ratio: f32,
}

pub fn paint(base: &Path, strokes: &[Stroke], dest: &Path) -> Result<StrokeReport, RenderError> {
    let img = imaging::load(base).map_err(|e| RenderError::Io { detail: e.to_string() })?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let short = w.min(h) as f32;
    let mut covered = vec![false; (w as usize) * (h as usize)];

    for stroke in strokes {
        if stroke.points.is_empty() {
            continue;
        }
        let radius = (stroke.width * short * 0.5).max(0.5);
        let hardness = stroke.hardness.clamp(0.0, 0.95);

        for y in 0..h {
            let yn = (y as f32 + 0.5) / h as f32;
            for x in 0..w {
                let xn = (x as f32 + 0.5) / w as f32;
                let distance = distance_to_polyline(xn, yn, &stroke.points) * short;
                if distance > radius {
                    continue;
                }
                let t = (distance / radius).clamp(0.0, 1.0);
                let weight = 1.0 - smoothstep(hardness, 1.0, t);
                let alpha = weight * stroke.opacity;
                if alpha <= 0.003 {
                    continue;
                }

                let mut dst = *rgba.get_pixel(x, y);
                for channel in 0..3 {
                    let d = dst[channel] as f32 / 255.0;
                    let s = stroke.color[channel] as f32 / 255.0;
                    let blended = stroke.blend.apply(d, s);
                    let out = d * (1.0 - alpha) + blended * alpha;
                    dst[channel] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
                }
                let da = dst[3] as f32 / 255.0;
                dst[3] = ((da * (1.0 - alpha) + alpha) * 255.0).round() as u8;
                rgba.put_pixel(x, y, dst);
                covered[(y * w + x) as usize] = true;
            }
        }
    }

    let fully_opaque = rgba.pixels().all(|p| p[3] == 255);
    let bytes = if fully_opaque {
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(rgba)
            .to_rgb8()
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
        buf
    } else {
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(rgba)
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
    })?;

    let covered_count = covered.iter().filter(|c| **c).count();
    Ok(StrokeReport {
        width: w,
        height: h,
        strokes: strokes.len(),
        covered_ratio: covered_count as f32 / covered.len().max(1) as f32,
    })
}

/// 归一化坐标下到折线的最短环绕距离（返回归一化长度）。
fn distance_to_polyline(x: f32, y: f32, points: &[[f32; 2]]) -> f32 {
    if points.len() == 1 {
        return toroidal_distance(x, y, points[0][0], points[0][1]);
    }
    let mut best = f32::MAX;
    for pair in points.windows(2) {
        best = best.min(distance_to_segment(x, y, pair[0], pair[1]));
    }
    best
}

fn distance_to_segment(x: f32, y: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    // 在环绕空间里取 b 相对 a 的最近副本
    let bx = a[0] + super::tone::wrap_delta(b[0] - a[0]);
    let by = a[1] + super::tone::wrap_delta(b[1] - a[1]);
    let px = a[0] + super::tone::wrap_delta(x - a[0]);
    let py = a[1] + super::tone::wrap_delta(y - a[1]);

    let vx = bx - a[0];
    let vy = by - a[1];
    let len2 = vx * vx + vy * vy;
    let t = if len2 <= 1e-9 {
        0.0
    } else {
        (((px - a[0]) * vx + (py - a[1]) * vy) / len2).clamp(0.0, 1.0)
    };
    let cx = a[0] + vx * t;
    let cy = a[1] + vy * t;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

fn toroidal_distance(x: f32, y: f32, cx: f32, cy: f32) -> f32 {
    let dx = super::tone::wrap_delta(x - cx);
    let dy = super::tone::wrap_delta(y - cy);
    (dx * dx + dy * dy).sqrt()
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    if edge1 <= edge0 {
        return if value >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("texmcp-stroke-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn black(size: u32, name: &str, d: &Path) -> std::path::PathBuf {
        let path = d.join(name);
        let img = image::RgbaImage::from_pixel(size, size, image::Rgba([20, 20, 20, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn dot_paints_center_only() {
        let d = dir("dot");
        let src = black(64, "flat.png", &d);
        let out = d.join("out.png");

        let stroke = Stroke {
            points: vec![[0.5, 0.5]],
            width: 0.3,
            color: [230, 210, 160],
            opacity: 1.0,
            hardness: 0.6,
            blend: Blend::Normal,
        };
        let report = paint(&src, &[stroke], &out).unwrap();
        assert!(report.covered_ratio > 0.04 && report.covered_ratio < 0.12, "{}", report.covered_ratio);

        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgba8();
        assert!(img.get_pixel(32, 32)[0] > 150, "center painted");
        assert!(img.get_pixel(1, 1)[0] < 40, "corner untouched");

        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn stroke_wraps_across_edge() {
        let d = dir("wrap");
        let src = black(64, "flat.png", &d);
        let out = d.join("out.png");

        let stroke = Stroke {
            points: vec![[0.01, 0.5], [0.01, 0.6]],
            width: 0.25,
            color: [200, 60, 60],
            opacity: 1.0,
            hardness: 0.5,
            blend: Blend::Normal,
        };
        paint(&src, &[stroke], &out).unwrap();
        let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap().to_rgba8();
        assert!(img.get_pixel(63, 35)[0] > 100, "right edge must catch the wrapped stroke");
        assert!(img.get_pixel(0, 35)[0] > 100, "left edge painted too");

        std::fs::remove_dir_all(&d).ok();
    }
}
