//! 生图后端抽象层。
//!
//! 产品定位决定了这里必须是一个"接口"而不是"某个厂商的客户端"：
//! 用户自带任意 OpenAI 协议兼容的生图 API，TexMCP 只负责按协议拼请求、收结果、落盘。
//!
//! 实现状态：请求/响应结构与后端注册已完成，真正的 HTTP 调用留空（骨架期不联网）。

pub mod openai_compat;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::path::PathBuf;

/// 一个后端能提供什么 —— 让 AI 在调用前就知道边界。
#[derive(Debug, Clone, Serialize)]
pub struct BackendInfo {
    pub kind: String,
    pub base_url: String,
    pub default_model: String,
    pub api_key_present: bool,
    /// 该协议下"一次能出几张图"等能力，由实现如实声明。
    pub supports_multiple_images: bool,
    pub supports_transparent_background: bool,
}

/// 一次生图请求。字段名对齐 OpenAI `images/generations`。
#[derive(Debug, Clone)]
pub struct GenerateRequest {
    /// 真实模型名（别名已在配置层解析掉）。
    pub model: String,
    pub prompt: String,
    pub negative_prompt: Option<String>,
    pub n: u32,
    /// 例如 `1024x1024`；None 表示由服务端默认决定。
    pub size: Option<String>,
    pub seed: Option<u64>,
    /// 参考图（本地路径），实现负责转成 data URI 或上传。
    pub reference_images: Vec<PathBuf>,
    /// 透传给服务端的私有字段（quality / style / background / steps …）。
    pub passthrough: Value,
}

impl GenerateRequest {
    pub fn new(model: impl Into<String>, prompt: impl Into<String>, n: u32) -> Self {
        Self {
            model: model.into(),
            prompt: prompt.into(),
            negative_prompt: None,
            n,
            size: None,
            seed: None,
            reference_images: Vec::new(),
            passthrough: Value::Object(Default::default()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GeneratedImage {
    /// 服务端给的 url 或 b64（临时值，不作为交付物）。
    pub provider_ref: String,
    pub revised_prompt: Option<String>,
    /// 落盘后的本地绝对路径 —— 后续所有工具只认这个。
    pub local_path: Option<PathBuf>,
}

/// 生图结果。`requested_n` 与实际 `images.len()` 可能不一致（网关吞参数），必须如实回报。
#[derive(Debug, Clone, Serialize)]
pub struct GenerateOutcome {
    pub requested_n: u32,
    pub images: Vec<GeneratedImage>,
    pub model: String,
    pub provider_raw: Value,
}

impl GenerateOutcome {
    pub fn returned(&self) -> usize {
        self.images.len()
    }

    pub fn is_short(&self) -> bool {
        (self.images.len() as u32) < self.requested_n
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderError {
    /// 配置缺失（没密钥、没 base_url）。
    NotConfigured { detail: String },
    /// 骨架期：真正发请求的那一步还没接。
    NotImplemented { detail: String },
    Transport { detail: String },
    Api { status: u16, message: String },
    InvalidRequest { detail: String },
}

impl ProviderError {
    pub fn not_configured(detail: impl Into<String>) -> Self {
        Self::NotConfigured { detail: detail.into() }
    }

    pub fn not_implemented(detail: impl Into<String>) -> Self {
        Self::NotImplemented { detail: detail.into() }
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::NotConfigured { detail } => write!(f, "provider not configured: {detail}"),
            ProviderError::NotImplemented { detail } => write!(f, "provider call not implemented: {detail}"),
            ProviderError::Transport { detail } => write!(f, "transport error: {detail}"),
            ProviderError::Api { status, message } => write!(f, "provider API {status}: {message}"),
            ProviderError::InvalidRequest { detail } => write!(f, "invalid provider request: {detail}"),
        }
    }
}

impl std::error::Error for ProviderError {}

/// 后端接口。加新协议 = 新增一个 impl，其余代码不动。
pub trait ImageBackend: Send + Sync {
    fn info(&self) -> BackendInfo;

    fn generate(&self, request: &GenerateRequest) -> Result<GenerateOutcome, ProviderError>;

    /// 轻量探活：不真正生成图，只验证配置与连通性。
    fn probe(&self) -> Result<Value, ProviderError> {
        let info = self.info();
        Ok(serde_json::json!({
            "reachable": null,
            "note": "probe not implemented in skeleton",
            "backend": info,
        }))
    }
}
