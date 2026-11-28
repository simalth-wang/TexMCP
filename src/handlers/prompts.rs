//! 提示词能力：骨架期空列表，`prompts/get` 直接判未知。

use crate::protocol::McpError;
use crate::server::McpServer;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

impl<R: BufRead, W: Write> McpServer<R, W> {
    pub(crate) fn handle_prompts_list(&mut self, _params: Option<Value>) -> Result<Value, McpError> {
        Ok(json!({ "prompts": [], "nextCursor": Value::Null }))
    }

    pub(crate) fn handle_prompts_get(&mut self, params: Option<Value>) -> Result<Value, McpError> {
        let name = params
            .as_ref()
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("<unnamed>");
        Err(McpError::invalid_params(format!("unknown prompt: {name}")))
    }
}
