//! MCP 报文类型与结果构造器。
//!
//! 视觉能力的关键落在 [`image_block`]：MCP 允许工具结果里直接塞 image content block，
//! 多模态客户端拿到 base64 后能"看见"这张贴图，再据此决定下一步。
//! 只返回文件路径的服务器做不到这件事。

use crate::protocol::{SERVER_NAME, SERVER_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// `initialize` 的入参。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    #[serde(default = "default_protocol_version")]
    pub protocol_version: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub capabilities: Value,
    #[serde(default)]
    pub client_info: Option<Implementation>,
}

fn default_protocol_version() -> String {
    crate::protocol::version::LATEST.to_owned()
}

/// serverInfo / clientInfo 的公共结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Implementation {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// `tools/call` 的入参。
#[derive(Debug, Clone, Deserialize)]
pub struct CallToolParams {
    pub name: String,
    #[serde(default)]
    pub arguments: Option<Value>,
}

impl CallToolParams {
    /// 协议要求：没有 `arguments` 时按空对象处理，而不是报错。
    pub fn arguments_or_empty(&self) -> Value {
        self.arguments.clone().unwrap_or_else(|| json!({}))
    }
}

/// 一个 image content block。
pub fn image_block(base64_data: &str, mime_type: &str) -> Value {
    json!({ "type": "image", "data": base64_data, "mimeType": mime_type })
}

/// 成功结果：一段给模型读的文本 + 可选的结构化数据 + 可选的图片。
pub fn tool_result(summary: impl Into<String>, structured: Option<Value>, images: Vec<Value>) -> Value {
    let mut content = vec![json!({ "type": "text", "text": summary.into() })];
    content.extend(images);

    let mut out = json!({ "content": content, "isError": false });
    if let Some(structured) = structured {
        out["structuredContent"] = structured;
    }
    out
}

/// 带结构化数据的成功结果。
pub fn tool_structured(summary: impl Into<String>, structured: Value) -> Value {
    tool_result(summary, Some(structured), Vec::new())
}

/// 业务失败：走成功响应 + `isError: true`，让模型看到错误文本并自行修正，
/// 而不是用 JSON-RPC error 直接中断整轮对话。
pub fn tool_error(text: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": text.into() }],
        "isError": true,
    })
}

/// `initialize` 的返回值。`tools` / `docs` 数量写进去，让客户端一开始就知道边界。
pub fn initialize_result(protocol_version: &str, tool_count: usize, doc_count: usize) -> Value {
    json!({
        "protocolVersion": protocol_version,
        "capabilities": {
            "tools": { "listChanged": true },
            // 文档以资源形式暴露，只读、不订阅
            "resources": { "subscribe": false, "listChanged": false },
            "prompts": { "listChanged": false },
            "logging": {}
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "version": SERVER_VERSION,
            "title": "TexMCP"
        },
        "instructions": format!(
            "TexMCP {SERVER_VERSION}：本地材质工作台，{tool_count} 个工具 / {doc_count} 篇随附文档。\
             工作流：project_create → (generate_texture 或 draw_texture) → inspect/preview → refine/detail \
             → accept_candidate → repair_texture_seam → derive_texture_maps → export_texture_set。\
             需要精确结构时走矢量：draw_texture 写 SVG，tile_safe 构造性无缝；再用 detail_texture 叠颗粒。\
             生图后端为用户自带的 OpenAI 兼容 API；未配置时生图类工具会明确报缺什么。\
             preview_texture 会把缩略图作为 image 内容返回，可直接看图判断。"
        ),
    })
}
