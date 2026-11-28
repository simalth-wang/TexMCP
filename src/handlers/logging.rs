//! `logging/setLevel`：骨架期只校验参数并记录，日志仍然只往 stderr 写。

use crate::protocol::McpError;
use crate::server::McpServer;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const LEVELS: &[&str] = &["debug", "info", "notice", "warning", "error", "critical", "alert", "emergency"];

impl<R: BufRead, W: Write> McpServer<R, W> {
    pub(crate) fn handle_logging_set_level(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, McpError> {
        let level = params
            .as_ref()
            .and_then(|p| p.get("level"))
            .and_then(Value::as_str)
            .ok_or_else(|| McpError::invalid_params("`logging/setLevel` requires a string `level`"))?;

        if !LEVELS.contains(&level) {
            return Err(McpError::invalid_params(format!(
                "unsupported log level `{level}`"
            )));
        }

        eprintln!("[texmcp] client set log level to {level}");
        Ok(json!({}))
    }
}
