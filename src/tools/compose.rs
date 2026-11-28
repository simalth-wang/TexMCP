//! 材质合成层（真实可用，纯本地）。
//!
//! 四个工具补齐"生成 → 抠图 → 叠加 → 织纹 → 球体验收"这条链：
//! - `matte_extract`   ：把生成图的主体抠出来（本地算法，出透明层）；
//! - `place_overlays`  ：把带 alpha 的层按位置/旋转/混合模式叠到主贴图上，坐标环绕；
//! - `fabric_weave`    ：织纹（平纹/斜纹/缎纹/人字），整数周期保证平铺无缝；
//! - `material_ball`   ：把贴图打到球上出材质球预览，带主光与凹凸。
//!
//! 前三个产出候选（记血缘），第四个只出预览、不改动材质。

use crate::imaging;
use crate::protocol::mcp::{image_block, tool_error, tool_result};
use crate::protocol::McpError;
use crate::project::ProjectStore;
use crate::registry::{ToolDescriptor, ToolHandler};
use crate::render::ball::{self, BallParams};
use crate::render::composite::{self, Blend, Placement};
use crate::render::matte::{self, MatteParams};
use crate::render::weave::{self, WeaveParams, WeavePattern};
use crate::runtime::Runtime;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn grow_only() -> Option<Value> {
    Some(json!({
        "readOnlyHint": false,
        "destructiveHint": false,
        "idempotentHint": false,
        "openWorldHint": false
    }))
}

fn read_only(open_world: bool) -> Option<Value> {
    Some(json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": open_world
    }))
}

pub(crate) fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn slug(input: &str) -> String {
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

pub(crate) fn preview_of(path: &Path, project_resolution: u32) -> (Option<Value>, String) {
    let max_dim = project_resolution.clamp(64, 1024).min(512);
    match imaging::thumbnail_png(path, max_dim) {
        Ok(thumb) => (
            Some(image_block(&imaging::to_base64(&thumb.png), "image/png")),
            format!("缩略图 {}x{}", thumb.width, thumb.height),
        ),
        Err(err) => (None, format!("缩略图生成失败：{err}")),
    }
}

pub(crate) fn parse_hex(input: &str) -> Option<[u8; 3]> {
    let hex = input.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

pub(crate) fn candidate_path(
    store: &ProjectStore,
    manifest: &crate::project::ProjectManifest,
    candidate_id: &str,
) -> Result<PathBuf, String> {
    let dir = store.dir(&manifest.id).map_err(|e| e.to_string())?;
    manifest
        .candidates
        .iter()
        .find(|c| c.id == candidate_id)
        .map(|c| dir.join(&c.rel_path))
        .or_else(|| {
            manifest
                .active
                .as_ref()
                .filter(|a| a.id == candidate_id)
                .map(|a| dir.join(&a.rel_path))
        })
        .ok_or_else(|| format!("候选 `{candidate_id}` 不存在于项目 `{}`", manifest.id))
}

// ---------------------------------------------------------------- 抠图

pub struct MatteExtract;

impl ToolHandler for MatteExtract {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "matte_extract",
            title: "抠图 / 去背景（生成透明层）",
            description: "把一张生成图（霉斑、贴花、印花、logo）的主体抠出来，写出带 alpha 的 PNG 中间层。\
                          算法在本地跑：估计背景色 → 颜色距离软边 → 腐蚀收边 → 去背景色溢出。\
                          背景干净的图效果最好；复杂场景请直接让生图模型给透明底。\
                          产物写进项目 layers/，返回相对路径供 place_overlays 引用。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "source": { "type": "string", "description": "源图：绝对路径，或项目内相对路径（candidates/xxx.png、layers/xxx.png）。" },
                        "background": { "type": "string", "description": "背景色 #RRGGBB；省略则自动从四边估计。" },
                        "tolerance_low": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.12, "description": "低于此距离全透明；背景越不均匀越要调高。" },
                        "tolerance_high": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.35, "description": "高于此距离全不透明。" },
                        "erode_px": { "type": "integer", "minimum": 0, "maximum": 8, "default": 1, "description": "alpha 腐蚀半径，吃掉背景色毛边。" },
                        "despill": { "type": "boolean", "default": true, "description": "半透明边缘减去背景色，防止发灰。" },
                        "name": { "type": "string", "description": "输出层名，默认 matte。" },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id", "source"],
                    "additionalProperties": false
                })
            },
            annotations: grow_only(),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let project_id = super::str_arg(&args, "project_id")?;
        let source_arg = super::str_arg(&args, "source")?;
        let name = super::opt_str_arg(&args, "name").unwrap_or_else(|| "matte".to_owned());

        let store = ProjectStore::new(&ctx.config.project.root);
        let mut manifest = match store.open(&project_id) {
            Ok(m) => m,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };
        let dir = match store.dir(&manifest.id) {
            Ok(dir) => dir,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let source = match store.resolve_input(&manifest.id, &source_arg) {
            Ok(path) => path,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let params = MatteParams {
            background: match super::opt_str_arg(&args, "background") {
                Some(hex) => match parse_hex(&hex) {
                    Some(rgb) => Some(rgb),
                    None => return Ok(tool_error(format!("background `{hex}` 不是合法 #RRGGBB"))),
                },
                None => None,
            },
            tolerance_low: super::f32_arg(&args, "tolerance_low", 0.12),
            tolerance_high: super::f32_arg(&args, "tolerance_high", 0.35),
            erode_px: super::u32_arg(&args, "erode_px", 1),
            despill: super::bool_arg(&args, "despill", true),
        };

        let file_name = format!("{}-{}-{}.png", slug(&name), epoch(), "alpha");
        let staged = dir.join("layers").join(&file_name);
        let report = match matte::extract(&source, &params, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("抠图失败：{err}"))),
        };

        let bytes = match std::fs::read(&staged) {
            Ok(bytes) => bytes,
            Err(err) => return Ok(tool_error(format!("读取产物失败：{err}"))),
        };
        let rel = match store.write_layer(
            &mut manifest,
            &file_name,
            &bytes,
            "matte_extract",
            &format!("bg={:?} coverage={:.3}", report.background, report.alpha_coverage),
        ) {
            Ok(rel) => rel,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let out_path = dir.join(&rel);
        let (preview, preview_note) = preview_of(&out_path, manifest.resolution);
        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let mut warnings = Vec::new();
        if report.alpha_coverage > 0.85 {
            warnings.push("主体占比过高（>0.85）：背景可能没抠干净，调高 tolerance_high 或指定 background。");
        }
        if report.alpha_coverage < 0.02 {
            warnings.push("几乎全透明：背景估计可能有偏，显式传 background，或降低 tolerance_low。");
        }

        let summary = format!(
            "抠图完成 → `{}`（背景 {:?}[{}]，不透明占比 {:.1}%，软边 {:.1}%，{}）。{}",
            rel,
            report.background,
            report.background_source,
            report.alpha_coverage * 100.0,
            report.soft_edge_ratio * 100.0,
            preview_note,
            if warnings.is_empty() { "可以直接拿去 place_overlays。".to_owned() } else { warnings.join(" ") }
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "project_id": manifest.id,
                "layer": rel,
                "path": out_path.display().to_string(),
                "report": report,
                "warnings": warnings,
            })),
            images,
        ))
    }
}

// ---------------------------------------------------------------- 叠加

pub struct PlaceOverlays;

fn parse_placement(
    store: &ProjectStore,
    project_id: &str,
    value: &Value,
) -> Result<Placement, String> {
    let asset = value
        .get("asset")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "overlay 缺少 `asset`".to_owned())?;
    let path = store
        .resolve_input(project_id, asset)
        .map_err(|e| e.to_string())?;

    let x = value
        .pointer("/position/x")
        .and_then(Value::as_f64)
        .ok_or_else(|| "overlay 缺少 position.x".to_owned())? as f32;
    let y = value
        .pointer("/position/y")
        .and_then(Value::as_f64)
        .ok_or_else(|| "overlay 缺少 position.y".to_owned())? as f32;
    let w = value
        .pointer("/size/w")
        .and_then(Value::as_f64)
        .ok_or_else(|| "overlay 缺少 size.w".to_owned())? as f32;
    let h = value
        .pointer("/size/h")
        .and_then(Value::as_f64)
        .ok_or_else(|| "overlay 缺少 size.h".to_owned())? as f32;

    if !(0.0..=8.0).contains(&w) || !(0.0..=8.0).contains(&h) || w <= 0.0 || h <= 0.0 {
        return Err(format!("overlay 尺寸非法：w={w} h={h}"));
    }

    let mut placement = Placement::new(path, x, y, w, h);
    placement.rotation_deg = value
        .get("rotation_deg")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    placement.opacity = value
        .get("opacity")
        .and_then(Value::as_f64)
        .unwrap_or(1.0) as f32;
    placement.blend = match value.get("blend").and_then(Value::as_str) {
        Some(raw) => Blend::parse(raw).ok_or_else(|| format!("未知 blend `{raw}`"))?,
        None => Blend::Normal,
    };
    placement.tint = match value.get("color").and_then(Value::as_str) {
        Some(hex) => Some(parse_hex(hex).ok_or_else(|| format!("color `{hex}` 不是合法 #RRGGBB"))?),
        None => None,
    };
    Ok(placement)
}

impl ToolHandler for PlaceOverlays {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "place_overlays",
            title: "叠加小贴图（decal / 布花 / 污渍）",
            description: "把带 alpha 的小层按位置、尺寸、旋转、透明度、混合模式叠到主贴图上，一次最多 12 处。\
                          坐标归一化且**按贴图周期取模**：跨右边缘的贴花会同时出现在左边缘，合成后平铺仍无缝。\
                          参数：normal / multiply / screen / overlay / add，配 color 可给贴花统一染色。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "底图候选（或 active）。" },
                        "overlays": {
                            "type": "array", "minItems": 1, "maxItems": 12,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "asset": { "type": "string", "description": "小层：项目内相对路径（matte_extract 的 layer）或绝对路径。" },
                                    "position": {
                                        "type": "object",
                                        "properties": {
                                            "x": { "type": "number", "description": "中心归一化 x，0.95 这种也可以（自动环绕）。" },
                                            "y": { "type": "number", "description": "中心归一化 y。" }
                                        },
                                        "required": ["x", "y"]
                                    },
                                    "size": {
                                        "type": "object",
                                        "properties": {
                                            "w": { "type": "number", "description": "归一化宽度。" },
                                            "h": { "type": "number", "description": "归一化高度。" }
                                        },
                                        "required": ["w", "h"]
                                    },
                                    "rotation_deg": { "type": "number", "default": 0 },
                                    "opacity": { "type": "number", "minimum": 0, "maximum": 1, "default": 1 },
                                    "blend": {
                                        "type": "string",
                                        "enum": ["normal", "multiply", "screen", "overlay", "add"],
                                        "default": "normal"
                                    },
                                    "color": { "type": "string", "description": "可选着色 #RRGGBB，如 #6f7d58。" }
                                },
                                "required": ["asset", "position", "size"]
                            }
                        },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id", "candidate_id", "overlays"],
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
        let base = match candidate_path(&store, &manifest, &candidate_id) {
            Ok(path) => path,
            Err(err) => return Ok(tool_error(err)),
        };

        let overlays = args.get("overlays").and_then(Value::as_array).cloned().unwrap_or_default();
        if overlays.is_empty() {
            return Ok(tool_error("`overlays` 至少给一项".to_owned()));
        }

        let mut placements = Vec::new();
        for (index, overlay) in overlays.iter().enumerate() {
            match parse_placement(&store, &manifest.id, overlay) {
                Ok(placement) => placements.push(placement),
                Err(err) => return Ok(tool_error(format!("overlay[{index}]: {err}"))),
            }
        }

        let file_name = format!("{}-overlay-{}.png", slug(&candidate_id), epoch());
        let staged = store
            .dir(&manifest.id)
            .map(|d| d.join("candidates").join(&file_name))
            .unwrap_or_default();

        let report = match composite::composite(&base, &placements, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("合成失败：{err}"))),
        };
        let bytes = match std::fs::read(&staged) {
            Ok(bytes) => bytes,
            Err(err) => return Ok(tool_error(format!("读取产物失败：{err}"))),
        };

        let candidate = match store.write_candidate(
            &mut manifest,
            &file_name,
            &bytes,
            "overlay",
            Some(candidate_id.clone()),
            super::opt_str_arg(&args, "note"),
        ) {
            Ok(candidate) => candidate,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let path = store.dir(&manifest.id).map(|d| d.join(&candidate.rel_path)).unwrap_or_default();
        let (preview, preview_note) = preview_of(&path, manifest.resolution);
        let meta = imaging::analyze(&path).ok();
        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "已叠加 {} 层 → 候选 `{}`（覆盖 {:.1}%，环绕合成={}，{}）。父候选 `{}`。",
            report.placements,
            candidate.id,
            report.covered_ratio * 100.0,
            if report.wrapped { "是" } else { "否" },
            preview_note,
            candidate_id
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "candidate_id": candidate.id,
                "parent": candidate_id,
                "path": path.display().to_string(),
                "report": report,
                "meta": meta,
                "project_id": manifest.id,
            })),
            images,
        ))
    }
}

// ---------------------------------------------------------------- 织纹

pub struct FabricWeave;

impl ToolHandler for FabricWeave {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "fabric_weave",
            title: "织纹（经纬交错）",
            description: "用程序化正弦网格给布料加经纬结构：plain 平纹（床单/棉布）、twill 斜纹（牛仔）、\
                          satin 缎纹（长浮线强光泽）、herringbone 人字纹。\
                          周期数取正整数，四个方向严格循环，叠加后平铺仍无缝。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "底图候选。" },
                        "pattern": { "type": "string", "enum": ["plain", "twill", "satin", "herringbone"], "default": "plain" },
                        "threads": { "type": "integer", "minimum": 2, "maximum": 512, "default": 64, "description": "单方向周期数：256px 贴图 64-96 比较像织物。" },
                        "strength": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.12 },
                        "sheen": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.2, "description": "丝光抬升，缎纹给 0.35+。" },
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
        let base = match candidate_path(&store, &manifest, &candidate_id) {
            Ok(path) => path,
            Err(err) => return Ok(tool_error(err)),
        };

        let pattern_raw = super::opt_str_arg(&args, "pattern").unwrap_or_else(|| "plain".to_owned());
        let pattern = match WeavePattern::parse(&pattern_raw) {
            Some(pattern) => pattern,
            None => return Ok(tool_error(format!("未知 pattern `{pattern_raw}`"))),
        };
        let params = WeaveParams {
            pattern,
            threads: super::u32_arg(&args, "threads", 64),
            strength: super::f32_arg(&args, "strength", 0.12),
            sheen: super::f32_arg(&args, "sheen", 0.2),
        };

        let file_name = format!("{}-weave-{}.png", slug(&candidate_id), epoch());
        let staged = store
            .dir(&manifest.id)
            .map(|d| d.join("candidates").join(&file_name))
            .unwrap_or_default();

        let report = match weave::apply(&base, &params, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("织纹失败：{err}"))),
        };
        let bytes = match std::fs::read(&staged) {
            Ok(bytes) => bytes,
            Err(err) => return Ok(tool_error(format!("读取产物失败：{err}"))),
        };

        let candidate = match store.write_candidate(
            &mut manifest,
            &file_name,
            &bytes,
            "fabric_weave",
            Some(candidate_id.clone()),
            super::opt_str_arg(&args, "note"),
        ) {
            Ok(candidate) => candidate,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let path = store.dir(&manifest.id).map(|d| d.join(&candidate.rel_path)).unwrap_or_default();
        let meta = imaging::analyze(&path).ok();
        let (preview, preview_note) = preview_of(&path, manifest.resolution);
        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "已加织纹 {}（周期 {}，强度 {:.2}，丝光 {:.2}）→ 候选 `{}`（{}）。",
            report.pattern, report.threads, report.strength, report.sheen, candidate.id, preview_note
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "candidate_id": candidate.id,
                "parent": candidate_id,
                "path": path.display().to_string(),
                "report": report,
                "meta": meta,
                "project_id": manifest.id,
            })),
            images,
        ))
    }
}

// ---------------------------------------------------------------- 材质球

pub struct MaterialBall;

impl ToolHandler for MaterialBall {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "material_ball",
            title: "材质球预览",
            description: "把候选按球面 UV 打到一颗球上，带一盏主光 + Blinn-Phong 高光；\
                          同时给一张高度候选时，用其梯度做凹凸扰动。\
                          用来判断颜色、织物起伏、光泽分布是否成立 —— 这是平面贴图看不出来的。\
                          只出预览，不修改材质，文件落在项目 preview/。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "贴图候选；省略用当前 active。" },
                        "height_candidate_id": { "type": "string", "description": "可选：高度图候选，用于凹凸。" },
                        "size": { "type": "integer", "minimum": 64, "maximum": 1024, "default": 384 },
                        "ambient": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.22 },
                        "shininess": { "type": "number", "minimum": 4, "maximum": 128, "default": 22, "description": "高光锐度：布料 16-28，金属 40+。" },
                        "bump": { "type": "number", "minimum": 0, "maximum": 4, "default": 1.2 }
                    },
                    "required": ["project_id"],
                    "additionalProperties": false
                })
            },
            annotations: read_only(false),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let project_id = super::str_arg(&args, "project_id")?;

        let store = ProjectStore::new(&ctx.config.project.root);
        let manifest = match store.open(&project_id) {
            Ok(m) => m,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };
        let dir = match store.dir(&manifest.id) {
            Ok(dir) => dir,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };

        let candidate_id = match super::opt_str_arg(&args, "candidate_id") {
            Some(id) => id,
            None => match manifest.active.as_ref() {
                Some(active) => active.id.clone(),
                None => return Ok(tool_error("项目还没有 active 资产：先 accept_candidate，或显式传 candidate_id。".to_owned())),
            },
        };
        let base = match candidate_path(&store, &manifest, &candidate_id) {
            Ok(path) => path,
            Err(err) => return Ok(tool_error(err)),
        };

        let height_path = match super::opt_str_arg(&args, "height_candidate_id") {
            Some(id) => match candidate_path(&store, &manifest, &id) {
                Ok(path) => Some(path),
                Err(err) => return Ok(tool_error(err)),
            },
            None => None,
        };

        let params = BallParams {
            size: super::u32_arg(&args, "size", 384),
            ambient: super::f32_arg(&args, "ambient", 0.22),
            shininess: super::f32_arg(&args, "shininess", 22.0),
            bump: super::f32_arg(&args, "bump", 1.2),
        };

        let render = match ball::render(&base, height_path.as_deref(), &params) {
            Ok(render) => render,
            Err(err) => return Ok(tool_error(format!("材质球渲染失败：{err}"))),
        };

        let rel = format!("preview/ball-{}-{}.png", slug(&candidate_id), epoch());
        let out_path = dir.join(&rel);
        if let Err(err) = render.write(&out_path) {
            return Ok(tool_error(format!("写入预览失败：{err}")));
        }

        let block = image_block(&imaging::to_base64(&render.png), "image/png");
        let summary = format!(
            "材质球已出（{}x{}，球面覆盖 {:.1}%，凹凸={}，高光锐度 {:.0}）。看高光位置与织物起伏是否可信；不满意就回去调颜色/织纹/凹凸。",
            render.report.size,
            render.report.size,
            render.report.coverage * 100.0,
            if render.report.has_bump { "开" } else { "关" },
            render.report.shininess
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "project_id": manifest.id,
                "candidate_id": candidate_id,
                "path": out_path.display().to_string(),
                "report": render.report,
            })),
            vec![block],
        ))
    }
}
