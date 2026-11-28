//! 运行时上下文：配置 + 已装配的生图后端 + 启动期诊断。
//!
//! 工具实现不直接碰 `ResolvedConfig`，而是拿 `&Runtime` —— 这样以后加缓存、
//! 任务队列、取消令牌都只需扩这个结构，工具签名不用变。

use crate::config::ResolvedConfig;
use crate::provider::openai_compat::OpenAiCompatBackend;
use crate::provider::{ImageBackend, ProviderError};
use serde_json::{json, Value};
use std::sync::Arc;

pub struct Runtime {
    pub config: ResolvedConfig,
    /// 配置完整才有后端；缺密钥时为 None，并把原因留在 `backend_error`。
    pub backend: Option<Arc<dyn ImageBackend>>,
    pub backend_error: Option<String>,
}

impl Runtime {
    pub fn build(config: ResolvedConfig) -> Self {
        let (backend, backend_error) = match config.provider.as_ref() {
            None => (None, Some("no [provider] section configured".to_owned())),
            Some(provider) => match OpenAiCompatBackend::from_config(provider) {
                Ok(backend) => (Some(Arc::new(backend) as Arc<dyn ImageBackend>), None),
                Err(err) => (None, Some(err.to_string())),
            },
        };

        Self { config, backend, backend_error }
    }

    pub fn is_provider_ready(&self) -> bool {
        self.backend.is_some()
    }

    /// 统一的后端状态视图，给 `provider_check` / `list_models` / 错误提示复用。
    pub fn provider_view(&self) -> Value {
        let mut view = json!({
            "configured": self.config.provider.is_some(),
            "ready": self.is_provider_ready(),
            "provider": self.config.provider.as_ref().map(|p| p.summary()),
        });
        if let Some(err) = &self.backend_error {
            view["error"] = json!(err);
        }
        if let Some(backend) = &self.backend {
            view["backend"] = json!(backend.info());
        }
        view
    }

    /// 后端未就绪时，给出"缺什么、怎么补"的一句话，避免 AI 反复试错。
    pub fn provider_requirement(&self) -> String {
        match &self.backend_error {
            Some(err) => format!(
                "生图后端不可用：{err}。请在 {}.toml 里配置 [provider]（base_url + api_key_env），并设置环境变量。",
                "texmcp"
            ),
            None => "生图后端已就绪".to_owned(),
        }
    }

    #[allow(dead_code)]
    pub fn backend_or_err(&self) -> Result<&Arc<dyn ImageBackend>, ProviderError> {
        self.backend
            .as_ref()
            .ok_or_else(|| ProviderError::not_configured(self.provider_requirement()))
    }
}
