//! 后端与模型状态工具（真实可用）。
//!
//! 目的：让 AI 在调生成类工具之前就知道"后端通不通、有哪些模型别名"，
//! 而不是撞到一个失败再去猜原因。

use crate::protocol::mcp::{tool_structured, tool_result};
use crate::protocol::McpError;
use crate::registry::{ToolDescriptor, ToolHandler};
use crate::runtime::Runtime;
use serde_json::{json, Value};

pub struct ListModels;

impl ToolHandler for ListModels {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "list_models",
            title: "列出生图模型与别名",
            description: "返回已配置的模型别名表与默认模型，逐个给出会解析成什么真实模型名。\
                          调用 generate_texture 的 `model` 参数前先看它，避免把别名写错。",
            input_schema: || {
                json!({ "type": "object", "properties": {}, "additionalProperties": false })
            },
            annotations: Some(json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })),
        }
    }

    fn call(&self, ctx: &Runtime, _args: Value) -> Result<Value, McpError> {
        let models: Vec<Value> = ctx
            .config
            .models
            .iter()
            .map(|m| {
                json!({
                    "alias": m.alias,
                    "resolves_to": m.model,
                    "note": m.note,
                    "is_default": ctx
                        .config
                        .provider
                        .as_ref()
                        .map(|p| p.default_model == m.model)
                        .unwrap_or(false),
                })
            })
            .collect();

        let default_model = ctx.config.resolve_model(None);
        let summary = if models.is_empty() {
            format!(
                "没有配置模型别名；当前默认模型：{}（来自 provider.default_model 或内置默认）。",
                if default_model.is_empty() { "<未配置>" } else { &default_model }
            )
        } else {
            format!(
                "{} 个模型别名，默认 {}。",
                models.len(),
                if default_model.is_empty() { "<未配置>" } else { &default_model }
            )
        };

        Ok(tool_result(
            summary,
            Some(json!({
                "default_model": default_model,
                "models": models,
                "provider": ctx.provider_view(),
            })),
            Vec::new(),
        ))
    }
}

pub struct ProviderCheck;

impl ToolHandler for ProviderCheck {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "provider_check",
            title: "检查生图后端配置",
            description: "不发起真实生图请求，只检查配置是否齐全：base_url、密钥来源、默认模型、超时、别名表。\
                          生图失败时先跑它排障（清单见文档 id=openai_compat）。",
            input_schema: || {
                json!({ "type": "object", "properties": {}, "additionalProperties": false })
            },
            annotations: Some(json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })),
        }
    }

    fn call(&self, ctx: &Runtime, _args: Value) -> Result<Value, McpError> {
        let view = ctx.provider_view();
        let mut checks: Vec<Value> = Vec::new();

        match ctx.config.provider.as_ref() {
            None => checks.push(json!({
                "check": "provider section",
                "status": "fail",
                "detail": "配置里没有 [provider]，生图类工具无法执行。",
            })),
            Some(provider) => {
                checks.push(json!({
                    "check": "base_url",
                    "status": if provider.base_url.starts_with("http") { "pass" } else { "fail" },
                    "detail": provider.base_url,
                }));
                checks.push(json!({
                    "check": "api key",
                    "status": if provider.api_key.is_some() { "pass" } else { "fail" },
                    "detail": format!(
                        "source={} env={}{}",
                        provider.api_key_source.as_str(),
                        provider.api_key_env,
                        if provider.api_key.is_some() { "" } else { "（环境变量为空，且配置里没有明文密钥）" }
                    ),
                }));
                checks.push(json!({
                    "check": "default model",
                    "status": if provider.default_model.is_empty() { "warn" } else { "pass" },
                    "detail": provider.default_model,
                }));
                checks.push(json!({
                    "check": "timeout",
                    "status": "pass",
                    "detail": format!("{}s（生图通常 30-120s）", provider.timeout.as_secs()),
                }));
            }
        }

        checks.push(json!({
            "check": "model aliases",
            "status": if ctx.config.models.is_empty() { "warn" } else { "pass" },
            "detail": format!("{} 个别名", ctx.config.models.len()),
        }));

        if ctx.config.provider.is_some() {
            checks.push(json!({
                "check": "live reachability",
                "status": "skip",
                "detail": "探活请求在骨架版未接入；需要时用 curl 直接打 /images/generations。",
            }));
        }

        let fatal = checks.iter().any(|c| c["status"] == "fail");
        let summary = if fatal {
            "后端未就绪：修完 fail 项再生图。".to_owned()
        } else {
            "配置检查通过，可以尝试生图（探活仍需真实请求验证）。".to_owned()
        };

        Ok(tool_structured(
            summary,
            json!({
                "ready": ctx.is_provider_ready(),
                "checks": checks,
                "provider": view,
            }),
        ))
    }
}
