//! 矢量渲染层：让 AI 直接"画"贴图，而不是求模型生成。
//!
//! 为什么需要这一层：生图模型不保证 8px 的砖缝就是 8px，也不保证左右边缘能接上。
//! 矢量路线正好相反 —— 尺寸精确、任意分辨率都锐利、平铺可"按构造"保证。
//!
//! 平铺技巧（`tile_safe`）：把同一份 SVG 按 3×3 画到 3 倍画布上，裁中间那张。
//! 跨边界的描边、渐变、图形会在四周重复出现，于是接缝天然消失。

pub mod alpha;
pub mod ball;
pub mod composite;
pub mod matte;
pub mod procedural;
pub mod stroke;
pub mod svg;
pub mod tone;
pub mod weave;

use std::fmt;

pub const MAX_SVG_BYTES: usize = 512 * 1024;
/// 3×3 平铺渲染的内存上限（像素数），2048² 刚好在界内。
pub const MAX_TILE_SAFE_PIXELS: u32 = 2048 * 2048;

#[derive(Debug)]
pub enum RenderError {
    SvgParse { detail: String },
    SvgTooLarge { bytes: usize },
    ExternalRef { detail: String },
    InvalidResolution { width: u32, height: u32 },
    TooLarge { detail: String },
    Io { detail: String },
    Encode { detail: String },
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::SvgParse { detail } => write!(f, "invalid SVG: {detail}"),
            RenderError::SvgTooLarge { bytes } => {
                write!(f, "SVG too large: {bytes} bytes (limit {MAX_SVG_BYTES})")
            }
            RenderError::ExternalRef { detail } => write!(f, "external resource rejected: {detail}"),
            RenderError::InvalidResolution { width, height } => write!(
                f,
                "resolution must be a power of two and square, got {width}x{height}"
            ),
            RenderError::TooLarge { detail } => write!(f, "{detail}"),
            RenderError::Io { detail } => write!(f, "io error: {detail}"),
            RenderError::Encode { detail } => write!(f, "encode failed: {detail}"),
        }
    }
}

impl std::error::Error for RenderError {}

#[cfg(test)]
mod tests {
    use super::svg::{render_svg, RenderOptions};

    fn simple_svg() -> &'static str {
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
             <rect width="1024" height="1024" fill="#8b4513"/>
             <rect x="0" y="0" width="1024" height="8" fill="#555"/>
             <circle cx="10" cy="10" r="40" fill="#ff0000"/>
           </svg>"##
    }

    #[test]
    fn renders_requested_size() {
        let out = render_svg(simple_svg(), &RenderOptions::plain(64)).unwrap();
        assert_eq!((out.width, out.height), (64, 64));
        assert!(!out.png.is_empty());
    }

    #[test]
    fn tile_safe_keeps_edges_continuous() {
        // 左侧画一块红色，跨越了 x=0 边界 -> 3×3 拼贴后右侧应出现同样的红
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
            <rect width="512" height="512" fill="#000"/>
            <rect x="-40" y="200" width="80" height="80" fill="#ff0000"/>
          </svg>"##;
        let out = render_svg(svg, &RenderOptions::tile_safe(128)).unwrap();
        let img = image::load_from_memory(&out.png).unwrap().to_rgb8();
        // 左边缘与右边缘在该高度附近都应为红
        let left = img.get_pixel(2, 64).0;
        let right = img.get_pixel(125, 64).0;
        assert!(left[0] > 120 && left[1] < 60, "left edge should be red, got {left:?}");
        assert!(right[0] > 120 && right[1] < 60, "right edge should wrap red, got {right:?}");
    }

    #[test]
    fn rejects_external_href() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><image href="/etc/passwd"/></svg>"##;
        let err = render_svg(svg, &RenderOptions::plain(32)).unwrap_err();
        assert!(matches!(err, super::RenderError::ExternalRef { .. }));
    }

    #[test]
    fn rejects_oversized_tile_render() {
        let err = render_svg(simple_svg(), &RenderOptions::tile_safe(4096)).unwrap_err();
        assert!(matches!(err, super::RenderError::TooLarge { .. }));
    }
}
