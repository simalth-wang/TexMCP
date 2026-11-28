//! JSON-RPC 2.0 信封的解析与构造。
//!
//! MCP 在 stdio 上用"一行一条 JSON"分帧，所以这里只处理单条报文，
//! 不做 batch（MCP 明确不支持 JSON-RPC batch）。

use crate::protocol::error::{INVALID_REQUEST, PARSE_ERROR};
use crate::protocol::McpError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 请求 id：规范允许数字或字符串。通知没有 id。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    String(String),
}

/// 解析后的一条入站报文。
#[derive(Debug)]
pub enum Parsed {
    /// 需要回包的请求。
    Request {
        id: RequestId,
        method: String,
        params: Option<Value>,
    },
    /// 不需要回包的通知（`notifications/initialized`、`notifications/cancelled` …）。
    Notification { method: String, params: Option<Value> },
}

/// 把任意 JSON 值解析成 [`Parsed`]，不合法时返回 -32600。
pub fn parse(raw: &Value) -> Result<Parsed, McpError> {
    let obj = raw
        .as_object()
        .ok_or_else(|| McpError::new(INVALID_REQUEST, "JSON-RPC envelope must be an object"))?;

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(McpError::new(INVALID_REQUEST, "`jsonrpc` must be the string \"2.0\""));
    }

    let method = obj
        .get("method")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| McpError::new(INVALID_REQUEST, "`method` must be a non-empty string"))?
        .to_owned();

    let params = match obj.get("params") {
        None | Some(Value::Null) => None,
        Some(Value::Object(_)) | Some(Value::Array(_)) => obj.get("params").cloned(),
        Some(_) => {
            return Err(McpError::new(
                INVALID_REQUEST,
                "`params` must be an object, an array, or omitted",
            ))
        }
    };

    match obj.get("id") {
        None => Ok(Parsed::Notification { method, params }),
        Some(Value::Number(n)) => {
            let id = n.as_i64().ok_or_else(|| {
                McpError::new(INVALID_REQUEST, "numeric `id` must fit in a signed 64-bit integer")
            })?;
            Ok(Parsed::Request { id: RequestId::Number(id), method, params })
        }
        Some(Value::String(s)) => Ok(Parsed::Request {
            id: RequestId::String(s.clone()),
            method,
            params,
        }),
        Some(Value::Null) => Err(McpError::new(
            INVALID_REQUEST,
            "`id` must not be null — omit it entirely for a notification",
        )),
        Some(_) => Err(McpError::new(INVALID_REQUEST, "`id` must be a string or an integer")),
    }
}

/// 构造成功响应。
pub fn success(id: RequestId, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// 构造错误响应（`id` 为 None 时输出 `null`，用于无法确定 id 的场景）。
pub fn failure(id: Option<RequestId>, error: &McpError) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": error.to_json() })
}

/// 构造解析失败响应（-32700）。
pub fn parse_failure(detail: impl std::fmt::Display) -> Value {
    let err = McpError::new(PARSE_ERROR, format!("failed to parse JSON: {detail}"));
    json!({ "jsonrpc": "2.0", "id": Value::Null, "error": err.to_json() })
}

/// 构造一条出站通知（例如 `notifications/tools/list_changed`），骨架期尚未主动推送。
#[allow(dead_code)]
pub fn notification(method: &str, params: Option<Value>) -> Value {
    match params {
        Some(p) => json!({ "jsonrpc": "2.0", "method": method, "params": p }),
        None => json!({ "jsonrpc": "2.0", "method": method }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_with_numeric_id() {
        let raw = json!({"jsonrpc":"2.0","id":7,"method":"ping"});
        match parse(&raw).unwrap() {
            Parsed::Request { id, method, .. } => {
                assert_eq!(id, RequestId::Number(7));
                assert_eq!(method, "ping");
            }
            other => panic!("expected request, got {other:?}"),
        }
    }

    #[test]
    fn notification_has_no_id() {
        let raw = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        assert!(matches!(parse(&raw).unwrap(), Parsed::Notification { .. }));
    }

    #[test]
    fn wrong_jsonrpc_version_is_rejected() {
        let raw = json!({"jsonrpc":"1.0","id":1,"method":"ping"});
        assert_eq!(parse(&raw).unwrap_err().code, INVALID_REQUEST);
    }

    #[test]
    fn null_id_is_rejected() {
        let raw = json!({"jsonrpc":"2.0","id":null,"method":"ping"});
        assert_eq!(parse(&raw).unwrap_err().code, INVALID_REQUEST);
    }

    #[test]
    fn scalar_params_are_rejected() {
        let raw = json!({"jsonrpc":"2.0","id":1,"method":"ping","params":"nope"});
        assert_eq!(parse(&raw).unwrap_err().code, INVALID_REQUEST);
    }
}
