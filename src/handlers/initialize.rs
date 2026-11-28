//! `initialize`：唯一的握手入口，负责版本协商与能力声明。

use crate::protocol::mcp::InitializeParams;
use crate::protocol::{version, McpError};
use crate::server::McpServer;
use serde_json::Value;
use std::io::{BufRead, Write};

impl<R: BufRead, W: Write> McpServer<R, W> {
    pub(crate) fn handle_initialize(&mut self, params: Option<Value>) -> Result<Value, McpError> {
        let params = params
            .ok_or_else(|| McpError::invalid_params("`initialize` requires params"))?;

        // 未知字段一律忽略（客户端能力五花八门），只要 protocolVersion 能解析。
        let parsed: InitializeParams = serde_json::from_value(params)
            .map_err(|e| McpError::invalid_params(format!("invalid `initialize` params: {e}")))?;

        let requested = parsed.protocol_version.clone();
        let negotiated = version::negotiate(&requested);

        if self.state.initialized {
            eprintln!("[texmcp] re-initialize received, keeping existing session");
        }

        self.state.initialized = true;
        self.state.protocol_version = Some(negotiated);
        self.state.client_info = parsed.client_info.clone();

        eprintln!(
            "[texmcp] initialize: requested={requested} negotiated={negotiated} client={} provider={}",
            parsed
                .client_info
                .map(|c| format!("{}@{}", c.name, c.version))
                .unwrap_or_else(|| "<unspecified>".to_owned()),
            if self.runtime.is_provider_ready() { "ready" } else { "not configured" }
        );

        Ok(crate::protocol::mcp::initialize_result(
            negotiated,
            self.registry.len(),
            crate::docs::all().len(),
        ))
    }
}
