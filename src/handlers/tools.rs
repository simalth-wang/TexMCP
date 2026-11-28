//! `tools/list` 走注册表；`tools/call` 查表后把 `Runtime` 交给工具实现。

use crate::protocol::mcp::CallToolParams;
use crate::protocol::McpError;
use crate::server::McpServer;
use serde_json::Value;
use std::io::{BufRead, Write};

impl<R: BufRead, W: Write> McpServer<R, W> {
    pub(crate) fn handle_tool_call(&mut self, params: Option<Value>) -> Result<Value, McpError> {
        let params = params
            .ok_or_else(|| McpError::invalid_params("`tools/call` requires params"))?;
        let params: CallToolParams = serde_json::from_value(params)
            .map_err(|e| McpError::invalid_params(format!("invalid `tools/call` params: {e}")))?;

        // 未知工具按 -32602 返回（协议归为 invalid params）。
        let tool = match self.registry.get(&params.name) {
            Some(tool) => tool,
            None => {
                let available = self.registry.names();
                return Err(McpError::invalid_params(format!(
                    "unknown tool: {}",
                    params.name
                ))
                .with_data(serde_json::json!({
                    "tool": params.name,
                    "available": available,
                })));
            }
        };

        let runtime = self.runtime.clone();
        tool.call(runtime.as_ref(), params.arguments_or_empty())
    }
}
