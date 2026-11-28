//! 统一的错误类型，既能当 Rust `Result` 的错误，也能直接落成 JSON-RPC error 对象。

use serde_json::{json, Value};
use std::fmt;

/// JSON-RPC 2.0 保留错误码。
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
#[allow(dead_code)] // 留给后续实现抛内部错误
pub const INTERNAL_ERROR: i64 = -32603;

/// 实现自定义区（-32000 ~ -32099）。MCP 沿用了这一段。
#[allow(dead_code)] // 留给后续实现抛上层错误
pub const SERVER_ERROR: i64 = -32000;
pub const RESOURCE_NOT_FOUND: i64 = -32002;
/// 工具已注册、但实现还没接上（骨架期专用）。
pub const NOT_IMPLEMENTED: i64 = -32004;

#[derive(Debug, Clone)]
pub struct McpError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl McpError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: None }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(INVALID_REQUEST, message)
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("method not supported: {method}"))
    }

    pub fn resource_not_found(uri: &str) -> Self {
        Self::new(RESOURCE_NOT_FOUND, format!("resource not found: {uri}"))
            .with_data(json!({ "uri": uri }))
    }

    pub fn not_implemented(message: impl Into<String>) -> Self {
        Self::new(NOT_IMPLEMENTED, message)
    }

    #[allow(dead_code)]
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, message)
    }

    /// 落成 JSON-RPC 的 `error` 成员。
    pub fn to_json(&self) -> Value {
        let mut obj = json!({ "code": self.code, "message": self.message });
        if let Some(data) = &self.data {
            obj["data"] = data.clone();
        }
        obj
    }
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for McpError {}

impl From<serde_json::Error> for McpError {
    fn from(err: serde_json::Error) -> Self {
        McpError::new(INVALID_PARAMS, format!("malformed params: {err}"))
    }
}
