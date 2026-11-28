//! 文档工具（真实可用）。领域知识随二进制分发，AI 不必靠猜约定。

use crate::docs;
use crate::protocol::mcp::{tool_error, tool_result, tool_structured};
use crate::protocol::McpError;
use crate::registry::{ToolDescriptor, ToolHandler};
use crate::runtime::Runtime;
use serde_json::{json, Value};

pub struct ListTextureDocs;

impl ToolHandler for ListTextureDocs {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "list_texture_docs",
            title: "列出随附文档",
            description: "列出内置材质知识库（prompt 写法、PBR 通道、平铺、引擎打包、视觉验收、工作流、API 配置）。\
                          支持关键词与 tag 过滤。做新材质或拿不准通道约定时，先查再用。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "关键词，多词为 AND，如 `normal 打包`。" },
                        "tag": { "type": "string", "description": "按标签过滤，如 pbr / packing / workflow。" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 20 }
                    },
                    "additionalProperties": false
                })
            },
            annotations: Some(json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })),
        }
    }

    fn call(&self, _ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let query = super::opt_str_arg(&args, "query").unwrap_or_default();
        let tag = super::opt_str_arg(&args, "tag");
        let limit = super::u32_arg(&args, "limit", 20).clamp(1, 50) as usize;

        let mut hits: Vec<&docs::DocEntry> = docs::search(&query);
        if let Some(tag) = &tag {
            hits.retain(|d| d.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)));
        }
        let total = hits.len();
        hits.truncate(limit);

        let entries: Vec<Value> = hits.iter().map(|d| docs::list_entry_json(d)).collect();
        let summary = if entries.is_empty() {
            format!("没有匹配 `{query}` 的文档；试试 list_texture_docs 不带参数看全部 {total} 篇。")
        } else {
            entries
                .iter()
                .map(|e| {
                    format!(
                        "- {}：{}（{} 字）",
                        e["id"].as_str().unwrap_or("?"),
                        e["title"].as_str().unwrap_or("?"),
                        e["chars"].as_u64().unwrap_or(0)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        Ok(tool_structured(
            summary,
            json!({ "docs": entries, "total": total, "index": docs::index_json() }),
        ))
    }
}

pub struct ReadTextureDoc;

impl ToolHandler for ReadTextureDoc {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "read_texture_doc",
            title: "阅读随附文档",
            description: "按 id 读取一篇文档全文（Markdown）。也可用 query 模糊定位；命中多篇时会返回候选 id。\
                          推荐先用 `pbr_channels`（通道与色彩空间）与 `workflow`（流程顺序）。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "文档 id，如 pbr_channels / workflow / review。" },
                        "query": { "type": "string", "description": "没有 id 时按关键词定位。" }
                    },
                    "additionalProperties": false
                })
            },
            annotations: Some(json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })),
        }
    }

    fn call(&self, _ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let id = super::opt_str_arg(&args, "id");
        let query = super::opt_str_arg(&args, "query");

        let doc = match (id, query) {
            (Some(id), _) => match docs::get(&id) {
                Some(doc) => doc,
                None => {
                    let ids: Vec<&str> = docs::all().iter().map(|d| d.id).collect();
                    return Ok(tool_error(format!(
                        "没有文档 `{id}`。可用 id：{ids:?}"
                    )));
                }
            },
            (None, Some(query)) => {
                let hits = docs::search(&query);
                match hits.as_slice() {
                    [one] => *one,
                    [] => return Ok(tool_error(format!("`{query}` 没有匹配任何文档"))),
                    many => {
                        let ids: Vec<&str> = many.iter().map(|d| d.id).collect();
                        return Ok(tool_error(format!(
                            "`{query}` 命中 {} 篇，请指定 id 之一：{ids:?}",
                            many.len()
                        )));
                    }
                }
            }
            (None, None) => {
                return Ok(tool_error(
                    "需要 `id` 或 `query`；可以先 list_texture_docs 看清单",
                ))
            }
        };

        Ok(tool_result(
            doc.body,
            Some(json!({
                "id": doc.id,
                "title": doc.title,
                "tags": doc.tags,
                "uri": format!("texture://docs/{}", doc.id),
                "chars": doc.body.chars().count(),
            })),
            Vec::new(),
        ))
    }
}
