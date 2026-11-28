//! 项目生命周期工具（真实可用，纯文件操作）。
//!
//! 这四个工具是所有生成/编辑操作的前置与收尾：建项目、列项目、查状态、定稿。
//! 即使生图后端还没配好，项目也能建、能查、能定稿 —— 先把规格定下来再谈出图。

use crate::project::{ProjectError, ProjectStore, TARGETS};
use crate::protocol::mcp::{tool_error, tool_result, tool_structured};
use crate::protocol::McpError;
use crate::registry::{ToolDescriptor, ToolHandler};
use crate::runtime::Runtime;
use serde_json::{json, Value};

fn store(ctx: &Runtime) -> ProjectStore {
    ProjectStore::new(&ctx.config.project.root)
}

fn fail(err: ProjectError) -> Value {
    tool_error(format!("{err}"))
}

/// 建项目：锁定引擎目标、分辨率、通道集合。
pub struct ProjectCreate;

impl ToolHandler for ProjectCreate {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "project_create",
            title: "新建材质项目",
            description: "创建一个材质项目目录并写清单，锁定目标引擎、分辨率与通道集合。\
                          后续所有生成/派生/导出都在该项目内进行，规格不一致会直接报错。\
                          不要求生图后端已配置。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "minLength": 1, "description": "项目名，如 `Rusty Steel Panel`。" },
                        "target": {
                            "type": "string", "enum": super::super::project::TARGETS,
                            "default": "blender",
                            "description": "目标引擎，决定打包与导出格式。"
                        },
                        "resolution": super::resolution_enum(),
                        "channels": {
                            "type": "array", "minItems": 1, "items": super::map_kind_enum(),
                            "description": "规划产出的通道集合；省略用配置默认值。"
                        },
                        "seed": { "type": "integer", "description": "项目级种子，便于复现。" },
                        "model_alias": { "type": "string", "description": "生图模型别名（见 list_models）。" }
                    },
                    "required": ["name"],
                    "additionalProperties": false
                })
            },
            annotations: Some(json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            })),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let name = super::str_arg(&args, "name")?;
        let target = super::opt_str_arg(&args, "target").unwrap_or_else(|| "blender".to_owned());
        let resolution = super::u32_arg(&args, "resolution", ctx.config.defaults.resolution);
        let channels: Vec<String> = args
            .get("channels")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| ctx.config.defaults.maps.clone());
        let seed = args.get("seed").and_then(Value::as_u64);
        let model_alias = super::opt_str_arg(&args, "model_alias");

        let store = store(ctx);
        let manifest = match store.create(&name, &target, resolution, &channels, seed, model_alias) {
            Ok(manifest) => manifest,
            Err(err) => return Ok(fail(err)),
        };

        let mut notes = manifest.next_steps();
        if !ctx.is_provider_ready() {
            notes.insert(0, ctx.provider_requirement());
        }

        let summary = format!(
            "项目 `{}` 已创建（{}，{}px，通道 {:?}）。目录：{}",
            manifest.id,
            manifest.target,
            manifest.resolution,
            manifest.channels,
            store.dir(&manifest.id).map(|d| d.display().to_string()).unwrap_or_default()
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "project": manifest.summary(),
                "dir": store.dir(&manifest.id).map(|d| d.display().to_string()).unwrap_or_default(),
                "next_steps": notes,
                "docs_hint": ["workflow", "prompting"],
            })),
            Vec::new(),
        ))
    }
}

/// 列出工作区里的项目。
pub struct ProjectList;

impl ToolHandler for ProjectList {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "project_list",
            title: "列出材质项目",
            description: "按最近更新时间列出工作区内的项目摘要。找不到之前建的项目时先跑它，不要凭 id 猜。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 10 }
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

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let limit = super::u32_arg(&args, "limit", 10).clamp(1, 100) as usize;
        let store = store(ctx);
        let projects: Vec<Value> = store.list(limit).iter().map(|m| m.summary()).collect();
        let root = store.root().display().to_string();

        let summary = if projects.is_empty() {
            format!("工作区 `{root}` 里还没有项目，先用 project_create 建一个。")
        } else {
            format!("共 {} 个项目（工作区 {root}）。", projects.len())
        };

        Ok(tool_result(
            summary,
            Some(json!({ "root": root, "projects": projects })),
            Vec::new(),
        ))
    }
}

/// 项目详细状态 + 下一步建议。
pub struct ProjectStatus;

impl ToolHandler for ProjectStatus {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "project_status",
            title: "查看项目状态",
            description: "返回项目的规格、候选清单、主资产、导出记录、最近操作历史，并给出下一步该做什么。\
                          长任务中断后先查状态再继续，不要假设上一步成功。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema()
                    },
                    "required": ["project_id"],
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

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let project_id = super::str_arg(&args, "project_id")?;
        let store = store(ctx);

        let manifest = match store.open(&project_id) {
            Ok(manifest) => manifest,
            Err(err) => return Ok(fail(err)),
        };

        let dir = store.dir(&manifest.id).map(|d| d.display().to_string()).unwrap_or_default();
        let candidates: Vec<Value> = manifest
            .candidates
            .iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "source": c.source,
                    "parent": c.parent,
                    "prompt": c.prompt,
                    "created_at_unix": c.created_at_unix,
                    "rel_path": c.rel_path,
                    "note": c.note,
                })
            })
            .collect();

        let history: Vec<Value> = manifest
            .history
            .iter()
            .rev()
            .take(10)
            .map(|h| json!({ "at_unix": h.at_unix, "op": h.op, "detail": h.detail }))
            .collect();

        let summary = format!(
            "项目 `{}`｜{}｜{}px｜候选 {} 张｜主资产 {}｜导出 {} 次。下一步：{}",
            manifest.id,
            manifest.target,
            manifest.resolution,
            manifest.candidates.len(),
            manifest
                .active
                .as_ref()
                .map(|a| a.rel_path.clone())
                .unwrap_or_else(|| "未定稿".to_owned()),
            manifest.exports.len(),
            manifest.next_steps().first().cloned().unwrap_or_default()
        );

        Ok(tool_structured(
            summary,
            json!({
                "project": manifest.summary(),
                "dir": dir,
                "candidates": candidates,
                "active": manifest.active,
                "exports": manifest.exports,
                "history": history,
                "next_steps": manifest.next_steps(),
                "provider": ctx.provider_view(),
            }),
        ))
    }
}

/// 定稿：候选 → 主资产。
pub struct AcceptCandidate;

impl ToolHandler for AcceptCandidate {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "accept_candidate",
            title: "定稿主资产",
            description: "把某个候选提升为主资产（复制到 active/，候选本身保留）。定稿后才能派生通道与导出。\
                          想回退？再 accept 一个旧候选即可，历史不会丢。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "要定稿的候选 id（见 project_status）。" }
                    },
                    "required": ["project_id", "candidate_id"],
                    "additionalProperties": false
                })
            },
            annotations: Some(json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let project_id = super::str_arg(&args, "project_id")?;
        let candidate_id = super::str_arg(&args, "candidate_id")?;
        let store = store(ctx);

        let mut manifest = match store.open(&project_id) {
            Ok(manifest) => manifest,
            Err(err) => return Ok(fail(err)),
        };

        let asset = match store.accept(&mut manifest, &candidate_id) {
            Ok(asset) => asset,
            Err(err) => return Ok(fail(err)),
        };

        let summary = format!(
            "已定稿 `{}` → `{}`。下一步：{}",
            candidate_id,
            asset.rel_path,
            manifest.next_steps().first().cloned().unwrap_or_default()
        );

        Ok(tool_structured(
            summary,
            json!({
                "project_id": manifest.id,
                "active": asset,
                "next_steps": manifest.next_steps(),
            }),
        ))
    }
}

/// 让 `TARGETS` 在 schema 里的引用不影响编译期检查。
#[allow(dead_code)]
pub const TARGET_LIST: &[&str] = TARGETS;
