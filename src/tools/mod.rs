//! 工具清单与公共 schema 片段。
//!
//! 分两类：
//! - **真实可用**（不依赖外部 API）：项目生命周期、文档、视觉验收、缩略图、模型/后端状态。
//! - **骨架占位**（需要生图后端或像素算子）：生成、迭代、区域重绘、叠加、光感、派生、修缝、导出。
//!
//! 占位工具统一返回 NOT_IMPLEMENTED，绝不假装成功。

use crate::protocol::McpError;
use crate::registry::Registry;
use serde_json::{json, Value};

pub mod compose;
pub mod docs_tools;
pub mod draw;
pub mod generate;
pub mod inspect;
pub mod maps;
pub mod project;
pub mod provider_tools;
pub mod refine;

pub const MAP_KINDS: &[&str] = &[
    "base_color",
    "normal",
    "roughness",
    "metallic",
    "height",
    "ao",
    "opacity",
    "emissive",
];

pub const RESOLUTIONS: &[u32] = &[256, 512, 1024, 2048, 4096];

pub fn register_all(registry: &mut Registry) {
    // ---- 项目生命周期 ----
    registry.register(project::ProjectCreate);
    registry.register(project::ProjectList);
    registry.register(project::ProjectStatus);
    registry.register(project::AcceptCandidate);

    // ---- 生成与编辑（占位）----
    registry.register(generate::GenerateTexture);
    registry.register(generate::RefineTexture);
    registry.register(generate::InpaintRegions);

    // ---- 矢量绘制与细节增强（真实，本地渲染）----
    registry.register(draw::DrawTexture);
    registry.register(draw::DetailTexture);

    // ---- 精细编辑（真实，本地点算子）----
    registry.register(refine::AdjustRegions);
    registry.register(refine::BrushPaint);
    registry.register(refine::EditAlpha);
    registry.register(refine::TuneResponse);
    registry.register(refine::SampleTexture);

    // ---- 材质合成（真实，本地像素算子）----
    registry.register(compose::MatteExtract);
    registry.register(compose::PlaceOverlays);
    registry.register(compose::FabricWeave);
    registry.register(compose::MaterialBall);

    // ---- 通道派生与交付（占位）----
    registry.register(maps::DeriveTextureMaps);
    registry.register(maps::RepairTextureSeam);
    registry.register(maps::ExportTextureSet);

    // ---- 视觉验收（真实，本地计算）----
    registry.register(inspect::InspectTexture);
    registry.register(inspect::PreviewTexture);

    // ---- 文档 ----
    registry.register(docs_tools::ListTextureDocs);
    registry.register(docs_tools::ReadTextureDoc);

    // ---- 后端状态 ----
    registry.register(provider_tools::ListModels);
    registry.register(provider_tools::ProviderCheck);
}

// ---------- 复用 schema 片段 ----------

pub fn map_kind_enum() -> Value {
    json!({ "type": "string", "enum": MAP_KINDS })
}

pub fn resolution_enum() -> Value {
    json!({ "type": "integer", "enum": RESOLUTIONS })
}

pub fn project_id_schema() -> Value {
    json!({
        "type": "string",
        "pattern": "^[a-z0-9-]+$",
        "description": "project_create 返回的项目 id。"
    })
}

// ---------- 参数读取 ----------

pub fn str_arg(args: &Value, key: &str) -> Result<String, McpError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| McpError::invalid_params(format!("`{key}` is required and must be a non-empty string")))
}

pub fn opt_str_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

pub fn u32_arg(args: &Value, key: &str, default: u32) -> u32 {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(default)
}

#[allow(dead_code)] // 编辑类工具接实现时使用
pub fn f32_arg(args: &Value, key: &str, default: f32) -> f32 {
    args.get(key)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(default)
}

pub fn bool_arg(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// 解析"要操作哪张图"：优先 `path`，其次 `project_id` + `candidate_id`。
/// 返回绝对路径，越界与不存在都在调用方处理。
pub fn resolve_target(
    ctx: &crate::runtime::Runtime,
    args: &Value,
) -> Result<std::path::PathBuf, String> {
    if let Some(path) = opt_str_arg(args, "path") {
        return Ok(std::path::PathBuf::from(path));
    }

    let project_id = opt_str_arg(args, "project_id")
        .ok_or_else(|| "需要 `path`，或 `project_id` + `candidate_id`".to_owned())?;
    let candidate_id = opt_str_arg(args, "candidate_id")
        .ok_or_else(|| "提供 `project_id` 时必须同时给 `candidate_id`（或用 `path`）".to_owned())?;

    let store = crate::project::ProjectStore::new(&ctx.config.project.root);
    let manifest = store.open(&project_id).map_err(|e| e.to_string())?;
    let dir = store.dir(&manifest.id).map_err(|e| e.to_string())?;

    let rel = manifest
        .candidates
        .iter()
        .find(|c| c.id == candidate_id)
        .map(|c| c.rel_path.clone())
        .or_else(|| {
            manifest
                .active
                .as_ref()
                .filter(|a| a.id == candidate_id)
                .map(|a| a.rel_path.clone())
        })
        .ok_or_else(|| format!("候选 `{candidate_id}` 不存在于项目 `{project_id}`"))?;

    Ok(dir.join(rel))
}
