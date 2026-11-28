//! 材质管线层：通道类型、派生参数、打包模式。
//!
//! 这一层是"专业"与"普通文生图"的分界线：生成只是第一步，
//! 真正让产物进得了引擎的是后面这套通道派生 + 打包 + 色彩空间处理。
//!
//! 实现状态：类型与契约已定，算子未接入（骨架期不碰像素）。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapKind {
    BaseColor,
    Normal,
    Roughness,
    Metallic,
    Height,
    Ao,
    Opacity,
    Emissive,
}

impl MapKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            MapKind::BaseColor => "base_color",
            MapKind::Normal => "normal",
            MapKind::Roughness => "roughness",
            MapKind::Metallic => "metallic",
            MapKind::Height => "height",
            MapKind::Ao => "ao",
            MapKind::Opacity => "opacity",
            MapKind::Emissive => "emissive",
        }
    }

    /// 哪些通道必须 linear 存储 —— 用于导出时决定色彩空间标记。
    pub fn color_space(&self) -> ColorSpace {
        match self {
            MapKind::BaseColor | MapKind::Emissive => ColorSpace::Srgb,
            _ => ColorSpace::Linear,
        }
    }

    pub fn all() -> [MapKind; 8] {
        [
            MapKind::BaseColor,
            MapKind::Normal,
            MapKind::Roughness,
            MapKind::Metallic,
            MapKind::Height,
            MapKind::Ao,
            MapKind::Opacity,
            MapKind::Emissive,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorSpace {
    Srgb,
    Linear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    #[serde(rename = "jpg")]
    Jpeg,
    Tga,
}

impl ImageFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Tga => "tga",
        }
    }
}

/// 单个通道的派生参数。默认值取的是"不会出错"的中间档。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelParams {
    /// normal 强度 / 派生增益，1.0 为中性。
    #[serde(default = "one")]
    pub strength: f32,
    #[serde(default)]
    pub blur_px: u32,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "one")]
    pub contrast: f32,
    /// 覆盖输出分辨率；None 跟随源图。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<u32>,
    #[serde(default = "default_format")]
    pub format: ImageFormat,
    /// height 等需要平滑梯度的通道用 16 bit。
    #[serde(default = "default_bit_depth")]
    pub bit_depth: u8,
}

fn one() -> f32 {
    1.0
}
fn default_format() -> ImageFormat {
    ImageFormat::Png
}
fn default_bit_depth() -> u8 {
    8
}

impl Default for ChannelParams {
    fn default() -> Self {
        Self {
            strength: 1.0,
            blur_px: 0,
            invert: false,
            contrast: 1.0,
            resolution: None,
            format: ImageFormat::Png,
            bit_depth: 8,
        }
    }
}

impl ChannelParams {
    pub fn validate(&self) -> Result<(), PipelineError> {
        if !(0.0..=10.0).contains(&self.strength) {
            return Err(PipelineError::invalid_params(format!(
                "strength must be within 0.0..=10.0, got {}",
                self.strength
            )));
        }
        if !(0.0..=5.0).contains(&self.contrast) {
            return Err(PipelineError::invalid_params(format!(
                "contrast must be within 0.0..=5.0, got {}",
                self.contrast
            )));
        }
        if self.blur_px > 256 {
            return Err(PipelineError::invalid_params(format!(
                "blur_px must be <= 256, got {}",
                self.blur_px
            )));
        }
        if let Some(res) = self.resolution {
            if !res.is_power_of_two() {
                return Err(PipelineError::invalid_params(format!(
                    "resolution must be a power of two, got {res}"
                )));
            }
        }
        if !matches!(self.bit_depth, 8 | 16) {
            return Err(PipelineError::invalid_params(format!(
                "bit_depth must be 8 or 16, got {}",
                self.bit_depth
            )));
        }
        Ok(())
    }
}

/// 多通道打包方式。直接对应引擎侧约定，别自己发明。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackMode {
    /// 一个通道一个文件。
    Separate,
    /// R=AO, G=Roughness, B=Metallic（UE 常用）。
    Orm,
    /// R=Roughness, G=Metallic, B=AO（部分老管线）。
    Rma,
    /// G=Roughness, B=Metallic（glTF metallicRoughness）。
    GltfMetallicRoughness,
    /// R=Metallic, G=AO, B=Detail, A=Smoothness（Unity HDRP）。
    UnityMaskMap,
}

impl PackMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PackMode::Separate => "separate",
            PackMode::Orm => "orm",
            PackMode::Rma => "rma",
            PackMode::GltfMetallicRoughness => "gltf_metallic_roughness",
            PackMode::UnityMaskMap => "unity_mask_map",
        }
    }
}

/// 一次派生请求。
#[derive(Debug, Clone)]
pub struct DeriveRequest {
    pub source: PathBuf,
    pub channels: Vec<(MapKind, ChannelParams)>,
    pub pack: PackMode,
    /// normal 的 Y 轴翻转：OpenGL(+Y) 与 DirectX(-Y) 之间。
    pub y_flip: bool,
    pub output_dir: PathBuf,
    pub name_prefix: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MapArtifact {
    pub kind: MapKind,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub color_space: ColorSpace,
    /// 打包模式下占用的通道 R/G/B/A。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<char>,
    pub format: ImageFormat,
    pub bit_depth: u8,
}

#[derive(Debug)]
pub enum PipelineError {
    NotImplemented { detail: String },
    InvalidParams { detail: String },
    InvalidSource { detail: String },
    Io { detail: String },
}

impl PipelineError {
    pub fn not_implemented(detail: impl Into<String>) -> Self {
        Self::NotImplemented { detail: detail.into() }
    }
    pub fn invalid_params(detail: impl Into<String>) -> Self {
        Self::InvalidParams { detail: detail.into() }
    }
}

impl fmt::Display for PipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PipelineError::NotImplemented { detail } => write!(f, "pipeline step not implemented: {detail}"),
            PipelineError::InvalidParams { detail } => write!(f, "invalid params: {detail}"),
            PipelineError::InvalidSource { detail } => write!(f, "invalid source image: {detail}"),
            PipelineError::Io { detail } => write!(f, "io error: {detail}"),
        }
    }
}

impl std::error::Error for PipelineError {}

/// 单个通道算子。加一个通道 = 加一个 impl，派生规划不用改。
pub trait MapOperator: Send + Sync {
    fn supports(&self, kind: MapKind) -> bool;
    fn apply(
        &self,
        source: &Path,
        params: &ChannelParams,
        output: &Path,
    ) -> Result<MapArtifact, PipelineError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_space_matches_convention() {
        assert_eq!(MapKind::BaseColor.color_space(), ColorSpace::Srgb);
        assert_eq!(MapKind::Emissive.color_space(), ColorSpace::Srgb);
        assert_eq!(MapKind::Normal.color_space(), ColorSpace::Linear);
        assert_eq!(MapKind::Roughness.color_space(), ColorSpace::Linear);
    }

    #[test]
    fn channel_params_reject_out_of_range() {
        let mut params = ChannelParams::default();
        params.validate().unwrap();
        params.strength = 12.0;
        assert!(matches!(params.validate(), Err(PipelineError::InvalidParams { .. })));
    }

    #[test]
    fn channel_params_reject_non_power_of_two() {
        let params = ChannelParams { resolution: Some(1000), ..ChannelParams::default() };
        assert!(params.validate().is_err());
    }
}
