//! 工具注册表：业务实现与协议分发的唯一接缝。
//!
//! 加一个新工具只需要：
//! 1. 在 `tools/` 下写 `descriptor()`（名字、描述、inputSchema）；
//! 2. 用 `impl ToolHandler for XxxTool` 把 `call()` 填上（骨架期默认返回 NOT_IMPLEMENTED）。
//!
//! 协议层、服务端、传输层都不用动。

use crate::protocol::McpError;
use crate::runtime::Runtime;
use serde_json::{json, Value};

/// 工具对客户端暴露的元数据（`tools/list` 里返回的东西）。
#[derive(Clone)]
pub struct ToolDescriptor {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// 生成 inputSchema 的函数指针：每次调用现算，避免全局可变状态。
    pub input_schema: fn() -> Value,
    /// 给客户端看的只读提示（readOnlyHint / destructiveHint 等）。
    pub annotations: Option<Value>,
}

impl ToolDescriptor {
    pub fn to_json(&self) -> Value {
        let mut obj = json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": (self.input_schema)(),
        });
        if let Some(annotations) = &self.annotations {
            obj["annotations"] = annotations.clone();
        }
        obj
    }
}

/// 工具实现。默认实现直接返回"未实现"，因此骨架期注册进来就能跑。
pub trait ToolHandler: Send + Sync {
    fn descriptor(&self) -> ToolDescriptor;

    /// 真正的业务入口。参数已按 MCP 约定从 `arguments` 取出，`ctx` 提供配置与后端。
    fn call(&self, _ctx: &Runtime, _arguments: Value) -> Result<Value, McpError> {
        let d = self.descriptor();
        Err(McpError::not_implemented(format!(
            "tool `{}` is registered but not implemented yet",
            d.name
        )))
    }
}

#[derive(Default)]
pub struct Registry {
    tools: Vec<Box<dyn ToolHandler>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 装上本仓库规划的全部工具。
    pub fn with_defaults() -> Self {
        let mut registry = Self::new();
        crate::tools::register_all(&mut registry);
        registry
    }

    pub fn register<T: ToolHandler + 'static>(&mut self, tool: T) {
        self.tools.push(Box::new(tool));
    }

    pub fn get(&self, name: &str) -> Option<&dyn ToolHandler> {
        self.tools
            .iter()
            .map(|t| t.as_ref())
            .find(|t| t.descriptor().name == name)
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.tools.iter().map(|t| t.descriptor().name).collect()
    }

    /// `tools/list` 的返回体。骨架期一次返回全部，`nextCursor` 固定为 null。
    pub fn list_result(&self) -> Value {
        let tools: Vec<Value> = self.tools.iter().map(|t| t.descriptor().to_json()).collect();
        json!({ "tools": tools, "nextCursor": Value::Null })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ResolvedConfig;

    #[test]
    fn defaults_are_registered_and_stubs_left_open() {
        let registry = Registry::with_defaults();
        assert_eq!(registry.len(), 27, "27 tools expected");

        let ctx = Runtime::build(ResolvedConfig::default());
        let stub = registry.get("generate_texture").expect("registered");
        let err = stub.call(&ctx, json!({})).unwrap_err();
        assert_eq!(err.code, crate::protocol::error::NOT_IMPLEMENTED);
    }

    #[test]
    fn real_tools_are_implemented() {
        let registry = Registry::with_defaults();
        let ctx = Runtime::build(ResolvedConfig::default());
        for name in ["list_texture_docs", "read_texture_doc", "list_models", "provider_check"] {
            let tool = registry.get(name).unwrap_or_else(|| panic!("{name} registered"));
            let result = tool.call(&ctx, json!({})).expect("implemented tool must not error");
            assert!(result.get("content").is_some(), "{name} must return CallToolResult");
        }
    }

    #[test]
    fn unknown_tool_is_none() {
        let registry = Registry::with_defaults();
        assert!(registry.get("nope").is_none());
    }
}
