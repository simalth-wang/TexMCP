//! 矢量绘制与细节增强（真实可用，纯本地）。
//!
//! 这两个工具是"不靠生图也能出专业素材"的那条路：
//! - `draw_texture`：AI 直接写 SVG（模型很擅长），工具栅格化并"按构造"做到平铺无缝；
//! - `detail_texture`：在已有候选上叠程序化颗粒/划痕/软斑，解决矢量"太干净、太草"的问题。
//!
//! 两者都会把产物写进项目 candidates/、记血缘，并把缩略图作为 image 内容返回。

use crate::imaging;
use crate::protocol::mcp::{image_block, tool_error, tool_result};
use crate::protocol::McpError;
use crate::project::ProjectStore;
use crate::registry::{ToolDescriptor, ToolHandler};
use crate::render::procedural::DetailParams;
use crate::render::svg::{render_svg, RenderOptions};
use crate::runtime::Runtime;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn grow_only() -> Option<Value> {
    Some(json!({
        "readOnlyHint": false,
        "destructiveHint": false,
        "idempotentHint": false,
        "openWorldHint": false
    }))
}

fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn slug(input: &str) -> String {
    let mut out = String::new();
    for ch in input.chars().take(24) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        "tex".to_owned()
    } else {
        trimmed
    }
}

/// 生成缩略图 image 块，供多模态模型直接观察产物。
fn preview_of(path: &std::path::Path, manifest_resolution: u32) -> (Option<Value>, String) {
    let max_dim = manifest_resolution.clamp(64, 1024).min(512);
    match imaging::thumbnail_png(path, max_dim) {
        Ok(thumb) => (
            Some(image_block(&imaging::to_base64(&thumb.png), "image/png")),
            format!("缩略图 {}x{}", thumb.width, thumb.height),
        ),
        Err(err) => (None, format!("缩略图生成失败：{err}")),
    }
}

/// AI 自己画：SVG → 贴图候选。
pub struct DrawTexture;

impl ToolHandler for DrawTexture {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "draw_texture",
            title: "绘制贴图（矢量 SVG）",
            description: "把 AI 自己写的 SVG 栅格化成贴图候选。相比生图，尺寸精确、任意分辨率锐利、可复现；\
                          tile_safe=true 时用 3×3 拼贴裁中心，跨边界的图形与描边自动接上，平铺无缝是构造性的。\
                          只允许内联 data: 图片，不加载外部资源。写完会返回缩略图，可直接看图再迭代。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "svg": {
                            "type": "string",
                            "minLength": 20,
                            "maxLength": 524288,
                            "description": "完整 SVG 文档。建议 viewBox=\"0 0 1024 1024\"，用绝对坐标画精确像素级结构。"
                        },
                        "resolution": super::resolution_enum(),
                        "tile_safe": { "type": "boolean", "default": true, "description": "3×3 拼贴裁中心，构造性无缝；上限 2048。" },
                        "name": { "type": "string", "description": "候选名（用于文件名与 id），默认 drawn。" },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id", "svg"],
                    "additionalProperties": false
                })
            },
            annotations: grow_only(),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let project_id = super::str_arg(&args, "project_id")?;
        let svg = super::str_arg(&args, "svg")?;
        let tile_safe = super::bool_arg(&args, "tile_safe", true);
        let name = super::opt_str_arg(&args, "name").unwrap_or_else(|| "drawn".to_owned());
        let note = super::opt_str_arg(&args, "note");

        let store = ProjectStore::new(&ctx.config.project.root);
        let mut manifest = match store.open(&project_id) {
            Ok(m) => m,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let resolution = super::u32_arg(&args, "resolution", manifest.resolution);
        if resolution > manifest.resolution {
            return Ok(tool_error(format!(
                "resolution {resolution} 超过项目规格 {}；通道无法对齐，请在项目内使用 ≤ 项目分辨率的尺寸",
                manifest.resolution
            )));
        }

        let options = RenderOptions { width: resolution, height: resolution, tile_safe };
        let rendered = match render_svg(&svg, &options) {
            Ok(rendered) => rendered,
            Err(err) => return Ok(tool_error(format!("栅格化失败：{err}"))),
        };

        let file_name = format!("{}-{}.png", slug(&name), epoch());
        let candidate = match store.write_candidate(
            &mut manifest,
            &file_name,
            &rendered.png,
            "draw",
            None,
            note.clone(),
        ) {
            Ok(candidate) => candidate,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let path: PathBuf = store.dir(&manifest.id).map(|d| d.join(&candidate.rel_path)).unwrap_or_default();
        let meta = imaging::analyze(&path).ok();
        let (preview, preview_note) = preview_of(&path, manifest.resolution);

        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "已绘制候选 `{}`（{}x{}，tile_safe={}，{}）。{}。下一步：preview 已附，满意就 accept_candidate；要更真实就 detail_texture。",
            candidate.id,
            rendered.width,
            rendered.height,
            rendered.tile_safe,
            preview_note,
            if tile_safe { "四边构造性无缝" } else { "未做拼贴" }
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "candidate_id": candidate.id,
                "path": path.display().to_string(),
                "render": {
                    "width": rendered.width,
                    "height": rendered.height,
                    "tile_safe": rendered.tile_safe,
                    "svg_size": { "width": rendered.svg_width, "height": rendered.svg_height },
                },
                "meta": meta,
                "project_id": manifest.id,
            })),
            images,
        ))
    }
}

/// 叠程序化细节：颗粒 / 划痕 / 软斑。
pub struct DetailTexture;

impl ToolHandler for DetailTexture {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "detail_texture",
            title: "叠加程序化细节",
            description: "在候选上叠微观细节：多尺度颗粒（grain）、细划痕（scratches）、软斑/锈点（speckle）。\
                          全部 wrap-aware，叠加后平铺接缝不受破坏。矢量图看着太干净、太假时用这一步补可信度；\
                          顺序是 宏观结构 → 中频纹理 → 微观颗粒。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "要叠加的候选（或 active）。" },
                        "grain": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.06, "description": "颗粒强度，0.03-0.12 比较自然。" },
                        "grain_scale": { "type": "integer", "minimum": 1, "maximum": 32, "default": 2, "description": "颗粒尺度（像素/格）。" },
                        "scratches": { "type": "integer", "minimum": 0, "maximum": 512, "default": 0, "description": "划痕数量，金属 8-40 条足够。" },
                        "scratch_intensity": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.15 },
                        "speckle": { "type": "integer", "minimum": 0, "maximum": 512, "default": 0, "description": "软斑数量，锈/污渍 10-60。" },
                        "speckle_radius": { "type": "integer", "minimum": 1, "maximum": 64, "default": 8 },
                        "seed": { "type": "integer", "description": "固定种子可复现；同种子同参数输出完全一致。" },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id", "candidate_id"],
                    "additionalProperties": false
                })
            },
            annotations: grow_only(),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let project_id = super::str_arg(&args, "project_id")?;
        let candidate_id = super::str_arg(&args, "candidate_id")?;

        let store = ProjectStore::new(&ctx.config.project.root);
        let mut manifest = match store.open(&project_id) {
            Ok(m) => m,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let dir = match store.dir(&manifest.id) {
            Ok(dir) => dir,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let source_rel = manifest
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
            });
        let source_rel = match source_rel {
            Some(rel) => rel,
            None => {
                return Ok(tool_error(format!(
                    "候选 `{candidate_id}` 不存在于项目 `{project_id}`"
                )))
            }
        };
        let source_path = dir.join(&source_rel);

        let params = DetailParams {
            grain: super::f32_arg(&args, "grain", 0.06),
            grain_scale: super::u32_arg(&args, "grain_scale", 2),
            scratches: super::u32_arg(&args, "scratches", 0),
            scratch_intensity: super::f32_arg(&args, "scratch_intensity", 0.15),
            speckle: super::u32_arg(&args, "speckle", 0),
            speckle_radius: super::u32_arg(&args, "speckle_radius", 8),
            seed: args
                .get("seed")
                .and_then(Value::as_u64)
                .unwrap_or_else(epoch),
        };

        let file_name = format!("{}-detail-{}.png", slug(&candidate_id), epoch());
        let staged = dir.join("candidates").join(&file_name);

        let report = match crate::render::procedural::apply(&source_path, &params, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("细节叠加失败：{err}"))),
        };

        // 先渲染到 candidates/ 再登记，避免清单指向不存在的文件。
        let bytes = match std::fs::read(&staged) {
            Ok(bytes) => bytes,
            Err(err) => return Ok(tool_error(format!("读取产物失败：{err}"))),
        };

        let candidate = match store.write_candidate(
            &mut manifest,
            &file_name,
            &bytes,
            "detail",
            Some(candidate_id.clone()),
            super::opt_str_arg(&args, "note"),
        ) {
            Ok(candidate) => candidate,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let path = dir.join(&candidate.rel_path);
        let meta = imaging::analyze(&path).ok();
        let (preview, preview_note) = preview_of(&path, manifest.resolution);
        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "已叠加细节 → 候选 `{}`（颗粒 {:.2}@{}px，划痕 {}，软斑 {}，seed {}；{}）。父候选 `{}`。",
            candidate.id,
            report.grain,
            report.grain_scale,
            report.scratches,
            report.speckle,
            report.seed,
            preview_note,
            candidate_id
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "candidate_id": candidate.id,
                "parent": candidate_id,
                "path": path.display().to_string(),
                "params": report,
                "meta": meta,
                "project_id": manifest.id,
            })),
            images,
        ))
    }
}
