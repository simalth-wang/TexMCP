//! 服务端主循环：读一行 -> 分发 -> 写一行。
//!
//! 骨架期单线程串行：简单、可预测。生成类任务长耗时，后续把 `dispatch` 换成
//! 任务队列 + worker，并让 `notifications/cancelled` 真正生效（协议层已留好入口）。

use crate::protocol::jsonrpc::{self, Parsed, RequestId};
use crate::protocol::mcp::Implementation;
use crate::protocol::McpError;
use crate::registry::Registry;
use crate::runtime::Runtime;
use crate::transport::StdioTransport;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::sync::Arc;

/// 会话状态机：MCP 要求先 `initialize`，之后的请求才合法。
#[derive(Default)]
pub(crate) struct SessionState {
    pub(crate) initialized: bool,
    pub(crate) protocol_version: Option<&'static str>,
    pub(crate) client_info: Option<Implementation>,
    pub(crate) requests_served: u64,
}

pub struct McpServer<R: BufRead, W: Write> {
    pub(crate) transport: StdioTransport<R, W>,
    pub(crate) registry: Registry,
    pub(crate) state: SessionState,
    pub(crate) runtime: Arc<Runtime>,
}

impl<R: BufRead, W: Write> McpServer<R, W> {
    pub fn new(reader: R, writer: W, config: crate::config::ResolvedConfig) -> Self {
        let runtime = Arc::new(Runtime::build(config));
        let registry = Registry::with_defaults();

        eprintln!(
            "[texmcp] {} | tools={} | docs={} | provider={} | projects={}",
            crate::protocol::SERVER_NAME,
            registry.len(),
            crate::docs::all().len(),
            if runtime.is_provider_ready() { "ready" } else { "not configured" },
            runtime.config.project.root
        );

        Self {
            transport: StdioTransport::new(reader, writer),
            registry,
            state: SessionState::default(),
            runtime,
        }
    }

    /// 阻塞式主循环；返回 `Ok(())` 表示输入流正常结束。
    pub fn run(mut self) -> io::Result<()> {
        loop {
            let line = match self.transport.read_line() {
                Ok(Some(line)) => line,
                Ok(None) => {
                    eprintln!("[texmcp] stdin closed, shutting down");
                    return Ok(());
                }
                Err(err) => {
                    eprintln!("[texmcp] read error: {err}");
                    return Err(err);
                }
            };

            // 空行不是报文，直接跳过。
            if line.trim().is_empty() {
                continue;
            }

            let raw: Value = match serde_json::from_str(&line) {
                Ok(value) => value,
                Err(err) => {
                    eprintln!("[texmcp] invalid JSON on stdin: {err}");
                    let response = jsonrpc::parse_failure(err);
                    self.transport.write_message(&response)?;
                    continue;
                }
            };

            if let Some(response) = self.handle_message(raw) {
                self.transport.write_message(&response)?;
            }
        }
    }

    fn handle_message(&mut self, raw: Value) -> Option<Value> {
        match jsonrpc::parse(&raw) {
            Err(err) => {
                let id_hint = raw.get("id").and_then(extract_id);
                eprintln!("[texmcp] invalid request envelope: {err}");
                Some(jsonrpc::failure(id_hint, &err))
            }
            Ok(Parsed::Request { id, method, params }) => {
                self.state.requests_served += 1;
                let outcome = self.dispatch(&method, params);
                Some(match outcome {
                    Ok(result) => jsonrpc::success(id, result),
                    Err(err) => {
                        eprintln!("[texmcp] `{method}` -> {err}");
                        jsonrpc::failure(Some(id), &err)
                    }
                })
            }
            Ok(Parsed::Notification { method, params }) => {
                self.on_notification(&method, params);
                None
            }
        }
    }

    fn on_notification(&mut self, method: &str, _params: Option<Value>) {
        match method {
            "notifications/initialized" => eprintln!("[texmcp] client completed handshake"),
            "notifications/cancelled" => {
                // TODO(impl): 接上任务队列后按 requestId 取消对应长任务。
                eprintln!("[texmcp] client cancelled a request");
            }
            "notifications/roots/list_changed" => eprintln!("[texmcp] roots changed"),
            other => eprintln!("[texmcp] ignored notification: {other}"),
        }
    }

    fn dispatch(&mut self, method: &str, params: Option<Value>) -> Result<Value, McpError> {
        match method {
            // ---- 握手前后都合法 ----
            "initialize" => self.handle_initialize(params),
            "ping" => Ok(json!({})),
            _ if !self.state.initialized => Err(McpError::invalid_request(format!(
                "session is not initialized; send `initialize` before `{method}`"
            ))),
            // ---- tools ----
            "tools/list" => Ok(self.registry.list_result()),
            "tools/call" => self.handle_tool_call(params),
            // ---- resources（文档语料以只读资源暴露）----
            "resources/list" => self.handle_resources_list(params),
            "resources/templates/list" => self.handle_resource_templates_list(params),
            "resources/read" => self.handle_resource_read(params),
            // ---- prompts（骨架期无内置提示词）----
            "prompts/list" => self.handle_prompts_list(params),
            "prompts/get" => self.handle_prompts_get(params),
            // ---- logging ----
            "logging/setLevel" => self.handle_logging_set_level(params),
            // ---- completion ----
            "completion/complete" => Ok(json!({ "completion": { "values": [], "hasMore": false } })),
            _ => Err(McpError::method_not_found(method)),
        }
    }
}

fn extract_id(value: &Value) -> Option<RequestId> {
    match value {
        Value::String(s) => Some(RequestId::String(s.clone())),
        Value::Number(n) => n.as_i64().map(RequestId::Number),
        _ => None,
    }
}
