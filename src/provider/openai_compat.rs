//! OpenAI 协议兼容后端。
//!
//! 只做三件事：校验配置、拼 `/images/generations` 请求体、解析 `data[]`。
//! 真正的 HTTP 调用留空（骨架期不联网），但请求/响应类型已经定死，
//! 接实现时只填 `generate()` 里那两个 TODO。

use crate::config::ResolvedProvider;
use crate::provider::{
    BackendInfo, GenerateOutcome, GenerateRequest, GeneratedImage, ImageBackend, ProviderError,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct OpenAiCompatBackend {
    provider: ResolvedProvider,
}

impl OpenAiCompatBackend {
    /// 配置不完整时直接失败，让启动期就暴露问题。
    pub fn from_config(provider: &ResolvedProvider) -> Result<Self, ProviderError> {
        if provider.api_key.is_none() {
            return Err(ProviderError::not_configured(format!(
                "api key missing: set env `{}` or provider.api_key",
                provider.api_key_env
            )));
        }
        Ok(Self { provider: provider.clone() })
    }

    pub fn endpoint(&self) -> String {
        format!("{}/images/generations", self.provider.base_url)
    }

    /// 组装请求体。私有字段从 `passthrough` 原样并入，不校验、不猜测。
    pub fn build_payload(&self, request: &GenerateRequest) -> Value {
        let mut payload = json!({
            "model": request.model,
            "prompt": request.prompt,
            "n": request.n,
        });

        if let Some(size) = &request.size {
            payload["size"] = json!(size);
        }
        if let Some(seed) = request.seed {
            payload["seed"] = json!(seed);
        }
        // 多数兼容网关不认 negative_prompt，这里显式放在扩展字段里，
        // 避免污染 prompt 文本；不支持的网关会忽略。
        if let Some(negative) = &request.negative_prompt {
            payload["negative_prompt"] = json!(negative);
        }
        if !request.reference_images.is_empty() {
            // TODO(impl): 参考图转 data URI 或走 /images/edits，按后端能力决定。
            payload["reference_images"] =
                json!(request.reference_images.iter().collect::<Vec<_>>());
        }

        if let (Some(dst), Some(src)) = (payload.as_object_mut(), request.passthrough.as_object()) {
            for (key, value) in src {
                dst.insert(key.clone(), value.clone());
            }
        }

        payload
    }
}

impl ImageBackend for OpenAiCompatBackend {
    fn info(&self) -> BackendInfo {
        BackendInfo {
            kind: "openai_compatible".to_owned(),
            base_url: self.provider.base_url.clone(),
            default_model: self.provider.default_model.clone(),
            api_key_present: self.provider.api_key.is_some(),
            supports_multiple_images: true,
            supports_transparent_background: true,
        }
    }

    fn generate(&self, request: &GenerateRequest) -> Result<GenerateOutcome, ProviderError> {
        if request.prompt.trim().is_empty() {
            return Err(ProviderError::InvalidRequest {
                detail: "prompt must not be empty".to_owned(),
            });
        }

        // TODO(impl)：POST {endpoint}，带 Authorization: Bearer <key>，超时取 provider.timeout。
        // 请求体直接用 self.build_payload(request)。
        // 拿到响应后：
        //   1. 解析 OpenAiImageResponse；
        //   2. url 形态要下载落盘（链接有效期很短，不能外传）；
        //   3. b64_json 形态直接解码写盘；
        //   4. 返回 GenerateOutcome { requested_n, images, model, provider_raw }。
        // 注意 requested_n 与实际张数不一致时不要伪造，让上层如实回报。
        let _ = self.build_payload(request);
        Err(ProviderError::not_implemented(format!(
            "POST {} (model={}, n={})",
            self.endpoint(),
            request.model,
            request.n
        )))
    }
}

/// OpenAI `POST /images/generations` 的响应体（兼容层通常同构）。
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OpenAiImageResponse {
    #[serde(default)]
    pub created: Option<u64>,
    #[serde(default)]
    pub data: Vec<OpenAiImageDatum>,
    #[serde(default)]
    pub error: Option<OpenAiApiError>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct OpenAiImageDatum {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub b64_json: Option<String>,
    #[serde(default)]
    pub revised_prompt: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OpenAiApiError {
    pub message: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub param: Option<String>,
}

impl OpenAiImageResponse {
    /// 把响应摊平成统一的 `GeneratedImage` 列表（尚未落盘）。
    pub fn images(&self) -> Vec<GeneratedImage> {
        self.data
            .iter()
            .filter_map(|datum| {
                let provider_ref = datum.url.clone().or_else(|| datum.b64_json.clone())?;
                Some(GeneratedImage {
                    provider_ref,
                    revised_prompt: datum.revised_prompt.clone(),
                    local_path: None::<PathBuf>,
                })
            })
            .collect()
    }
}
