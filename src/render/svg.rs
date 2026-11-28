//! SVG → 贴图 PNG。
//!
//! 安全边界：拒绝任何外部资源引用（`href` 只允许 `data:`），避免 SVG 变成
//! 本地文件读取/外传通道。字体也不加载系统字体（贴图不该依赖本机字体）。

use super::{RenderError, MAX_SVG_BYTES, MAX_TILE_SAFE_PIXELS};
use resvg::tiny_skia::{IntSize, Pixmap, Transform};
use resvg::usvg;

pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    pub tile_safe: bool,
}

impl RenderOptions {
    #[cfg(test)]
    pub fn plain(size: u32) -> Self {
        Self { width: size, height: size, tile_safe: false }
    }

    #[cfg(test)]
    pub fn tile_safe(size: u32) -> Self {
        Self { width: size, height: size, tile_safe: true }
    }
}

#[derive(Debug)]
pub struct Rendered {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub tile_safe: bool,
    pub svg_width: f32,
    pub svg_height: f32,
}

pub fn render_svg(svg: &str, options: &RenderOptions) -> Result<Rendered, RenderError> {
    if svg.len() > MAX_SVG_BYTES {
        return Err(RenderError::SvgTooLarge { bytes: svg.len() });
    }
    if !svg.contains("<svg") {
        return Err(RenderError::SvgParse {
            detail: "markup must contain an <svg> root element".to_owned(),
        });
    }
    reject_external_refs(svg)?;

    let (width, height) = (options.width, options.height);
    if width == 0 || height == 0 || !width.is_power_of_two() || !height.is_power_of_two() {
        return Err(RenderError::InvalidResolution { width, height });
    }
    if options.tile_safe && width.saturating_mul(height) > MAX_TILE_SAFE_PIXELS {
        return Err(RenderError::TooLarge {
            detail: format!(
                "tile-safe rendering is limited to 2048² ({MAX_TILE_SAFE_PIXELS} px); \
                 request a smaller resolution or set tile_safe=false"
            ),
        });
    }

    let tree = usvg::Tree::from_str(svg, &usvg::Options::default())
        .map_err(|e| RenderError::SvgParse { detail: e.to_string() })?;
    let svg_size = tree.size();
    if svg_size.width() <= 0.0 || svg_size.height() <= 0.0 {
        return Err(RenderError::SvgParse {
            detail: "SVG has zero width or height".to_owned(),
        });
    }

    let sx = width as f32 / svg_size.width();
    let sy = height as f32 / svg_size.height();

    let png = if options.tile_safe {
        render_tiled(&tree, sx, sy, width, height)?
    } else {
        let mut pixmap = new_pixmap(width, height)?;
        resvg::render(&tree, Transform::from_scale(sx, sy), &mut pixmap.as_mut());
        encode_png(pixmap.data(), width, height)?
    };

    Ok(Rendered {
        png,
        width,
        height,
        tile_safe: options.tile_safe,
        svg_width: svg_size.width(),
        svg_height: svg_size.height(),
    })
}

fn render_tiled(
    tree: &usvg::Tree,
    sx: f32,
    sy: f32,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, RenderError> {
    let (bw, bh) = (width * 3, height * 3);
    let mut big = new_pixmap(bw, bh)?;

    for ty in 0..3u32 {
        for tx in 0..3u32 {
            let transform = Transform::from_scale(sx, sy)
                .post_translate(tx as f32 * width as f32, ty as f32 * height as f32);
            resvg::render(tree, transform, &mut big.as_mut());
        }
    }

    // 裁中间一格：跨边界元素已经在四周重复，于是四边天然相接。
    let src = data_stride(big.data(), bw);
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        let start = ((row + height) * src) as usize + (width * 4) as usize;
        out.extend_from_slice(&big.data()[start..start + (width * 4) as usize]);
    }

    encode_png(&out, width, height)
}

fn data_stride(_data: &[u8], width: u32) -> u32 {
    width * 4
}

fn new_pixmap(width: u32, height: u32) -> Result<Pixmap, RenderError> {
    let size = IntSize::from_wh(width, height).ok_or_else(|| RenderError::Encode {
        detail: format!("invalid pixmap size {width}x{height}"),
    })?;
    Pixmap::new(size.width(), size.height()).ok_or_else(|| RenderError::TooLarge {
        detail: format!("cannot allocate {width}x{height} pixmap"),
    })
}

/// tiny-skia 输出是预乘 alpha 的 RGBA；转 PNG 前要还原，否则半透明边缘会发暗。
fn encode_png(data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    let mut rgba = Vec::with_capacity(data.len());
    for px in data.chunks_exact(4) {
        let a = px[3];
        if a == 255 {
            rgba.extend_from_slice(px);
        } else if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            let scale = |c: u8| ((c as f32 * 255.0) / a as f32).round().min(255.0) as u8;
            rgba.extend_from_slice(&[scale(px[0]), scale(px[1]), scale(px[2]), a]);
        }
    }

    let image =
        image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| RenderError::Encode {
            detail: "pixmap buffer does not match dimensions".to_owned(),
        })?;

    // 完全不透明时丢掉 alpha：base color 不该莫名其妙"带透明"，
    // 否则下游会误判需要 opacity 通道，文件也更大。
    let dynamic = if image.pixels().all(|p| p[3] == 255) {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(image).to_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(image)
    };

    let mut buf: Vec<u8> = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    dynamic
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| RenderError::Encode { detail: e.to_string() })?;
    Ok(buf)
}

/// 只允许内联 data URI。外部路径/URL 一律拒绝。
fn reject_external_refs(svg: &str) -> Result<(), RenderError> {
    let lower = svg.to_ascii_lowercase();
    let mut idx = 0usize;
    while let Some(pos) = lower[idx..].find("href=") {
        let at = idx + pos + "href=".len();
        let rest = &svg[at..];
        let trimmed = rest.trim_start_matches(['"', '\'']);
        if !trimmed.starts_with("data:") {
            return Err(RenderError::ExternalRef {
                detail: format!(
                    "`href` must be a data: URI, got `{}`",
                    trimmed.chars().take(40).collect::<String>()
                ),
            });
        }
        idx = at;
    }
    Ok(())
}
