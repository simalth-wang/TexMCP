//! 精细编辑（真实可用，纯本地点算子 + 笔刷）。
//!
//! 五个工具构成"改一个材质"的手感：
//! - `adjust_regions`：区域蒙版调色（亮度/对比/饱和/色温/gamma/高光/暗部），环绕蒙版；
//! - `brush_paint`：沿折线画柔边笔，颜色/透明度/硬度/混合模式，环绕距离；
//! - `edit_alpha`：把 RGB 转成 alpha（亮度/颜色抠/反转/gamma/硬阈值）；
//! - `tune_response`：全局光感（曝光/对比/饱和/色温/高光/暗部/gamma）；
//! - `sample_texture`：区域数值采样（均值/亮度/标准差/直方图），调参前先量。
//!
//! 前四个产出候选并记血缘；`sample_texture` 只读。

use crate::imaging;
use crate::protocol::mcp::{tool_error, tool_result};
use crate::protocol::McpError;
use crate::project::ProjectStore;
use crate::registry::{ToolDescriptor, ToolHandler};
use crate::render::alpha::{self, AlphaParams, AlphaSource};
use crate::render::composite::Blend;
use crate::render::stroke::{self, Stroke};
use crate::render::tone::{self, GlobalTone, MaskShape, RegionAdjust};
use crate::runtime::Runtime;
use serde_json::{json, Value};
use std::path::PathBuf;

use super::compose::{candidate_path, epoch, parse_hex, preview_of, slug};

fn grow_only() -> Option<Value> {
    Some(json!({
        "readOnlyHint": false,
        "destructiveHint": false,
        "idempotentHint": false,
        "openWorldHint": false
    }))
}

fn read_only() -> Option<Value> {
    Some(json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    }))
}

fn parse_shape(input: Option<&str>) -> MaskShape {
    input.and_then(MaskShape::parse).unwrap_or(MaskShape::Ellipse)
}

type FinishOutcome = (
    crate::project::Candidate,
    PathBuf,
    Option<Value>,
    String,
    Option<Value>,
);

/// 统一收尾：读 staged 字节 → 登记候选 → 生成预览块。
fn finish_candidate(
    store: &ProjectStore,
    manifest: &mut crate::project::ProjectManifest,
    staged: &PathBuf,
    file_name: &str,
    source: &str,
    parent: &str,
    note: Option<String>,
) -> Result<FinishOutcome, String> {
    let bytes = std::fs::read(staged).map_err(|e| format!("读取产物失败：{e}"))?;
    let candidate = store
        .write_candidate(manifest, file_name, &bytes, source, Some(parent.to_owned()), note)
        .map_err(|e| e.to_string())?;
    let dir = store.dir(&manifest.id).map_err(|e| e.to_string())?;
    let path = dir.join(&candidate.rel_path);
    let meta = imaging::analyze(&path).ok().and_then(|m| serde_json::to_value(m).ok());
    let (preview, preview_note) = preview_of(&path, manifest.resolution);
    Ok((candidate, path, preview, preview_note, meta))
}

// ---------------------------------------------------------------- 区域调色

pub struct AdjustRegions;

impl ToolHandler for AdjustRegions {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "adjust_regions",
            title: "区域调色（蒙版）",
            description: "在候选上按归一化区域做局部调色：亮度、对比、饱和度、色温、gamma、高光、暗部。\
                          蒙版支持 rect / ellipse 与羽化，中心越界会自动环绕 —— 压着边缘调色，另一侧同步生效。\
                          纯点算子，不破坏平铺；一次最多 8 个区域，重叠取权重最大的那个。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string" },
                        "regions": {
                            "type": "array", "minItems": 1, "maxItems": 8,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "shape": { "type": "string", "enum": ["rect", "ellipse"], "default": "ellipse" },
                                    "box": {
                                        "type": "object",
                                        "properties": {
                                            "x": { "type": "number", "description": "中心 x（归一化，可越界）" },
                                            "y": { "type": "number", "description": "中心 y" },
                                            "w": { "type": "number", "exclusiveMinimum": 0, "maximum": 2 },
                                            "h": { "type": "number", "exclusiveMinimum": 0, "maximum": 2 }
                                        },
                                        "required": ["x", "y", "w", "h"]
                                    },
                                    "rotation_deg": { "type": "number", "default": 0 },
                                    "feather": { "type": "number", "minimum": 0, "maximum": 0.9, "default": 0.4 },
                                    "brightness": { "type": "number", "minimum": -2, "maximum": 2, "default": 0, "description": "曝光档数，±0.5 已经明显。" },
                                    "contrast": { "type": "number", "minimum": -1, "maximum": 1, "default": 0 },
                                    "saturation": { "type": "number", "minimum": -1, "maximum": 1, "default": 0 },
                                    "temperature": { "type": "number", "minimum": -1, "maximum": 1, "default": 0, "description": "正=暖，负=冷。" },
                                    "gamma": { "type": "number", "minimum": 0.2, "maximum": 5, "default": 1 },
                                    "highlights": { "type": "number", "minimum": -1, "maximum": 1, "default": 0 },
                                    "shadows": { "type": "number", "minimum": -1, "maximum": 1, "default": 0 }
                                },
                                "required": ["box"]
                            }
                        },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id", "candidate_id", "regions"],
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

        let regions_json = args.get("regions").and_then(Value::as_array).cloned().unwrap_or_default();
        if regions_json.is_empty() {
            return Ok(tool_error("`regions` 至少给一项".to_owned()));
        }

        let mut regions = Vec::new();
        for (index, value) in regions_json.iter().enumerate() {
            let Some(bx) = value.pointer("/box/x").and_then(Value::as_f64) else {
                return Ok(tool_error(format!("region[{index}] 缺少 box.x")));
            };
            let Some(by) = value.pointer("/box/y").and_then(Value::as_f64) else {
                return Ok(tool_error(format!("region[{index}] 缺少 box.y")));
            };
            let Some(bw) = value.pointer("/box/w").and_then(Value::as_f64) else {
                return Ok(tool_error(format!("region[{index}] 缺少 box.w")));
            };
            let Some(bh) = value.pointer("/box/h").and_then(Value::as_f64) else {
                return Ok(tool_error(format!("region[{index}] 缺少 box.h")));
            };
            if bw <= 0.0 || bh <= 0.0 {
                return Ok(tool_error(format!("region[{index}] 尺寸必须为正")));
            }

            let mut region = RegionAdjust::neutral();
            region.shape = parse_shape(value.get("shape").and_then(Value::as_str));
            region.cx = bx as f32;
            region.cy = by as f32;
            region.w = bw as f32;
            region.h = bh as f32;
            region.rotation_deg = value.get("rotation_deg").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            region.feather = value.get("feather").and_then(Value::as_f64).unwrap_or(0.4) as f32;
            region.brightness = value.get("brightness").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            region.contrast = value.get("contrast").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            region.saturation = value.get("saturation").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            region.temperature = value.get("temperature").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            region.gamma = value.get("gamma").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            region.highlights = value.get("highlights").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            region.shadows = value.get("shadows").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            regions.push(region);
        }

        let file_name = format!("{}-adjust-{}.png", slug(&candidate_id), epoch());
        let staged = store.dir(&manifest.id).map(|d| d.join("candidates").join(&file_name)).unwrap_or_default();

        let report = match tone::adjust_regions(&base, &regions, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("区域调色失败：{err}"))),
        };

        let (candidate, path, preview, preview_note, meta) = match finish_candidate(
            &store,
            &mut manifest,
            &staged,
            &file_name,
            "adjust_regions",
            &candidate_id,
            super::opt_str_arg(&args, "note"),
        ) {
            Ok(tuple) => tuple,
            Err(err) => return Ok(tool_error(err)),
        };

        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "区域调色完成 → 候选 `{}`（{} 个区域，覆盖 {:.1}%，亮度 {:.2}→{:.2}，裁切 {:.1}%，{}）。",
            candidate.id,
            report.regions,
            report.covered_ratio * 100.0,
            report.luma_before,
            report.luma_after,
            report.clipped_ratio * 100.0,
            preview_note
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

// ---------------------------------------------------------------- 笔刷

pub struct BrushPaint;

impl ToolHandler for BrushPaint {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "brush_paint",
            title: "笔刷绘制（补裂纹/高光/花纹）",
            description: "在候选上沿折线画柔边圆笔。一个 stroke 是若干归一化点，width 是笔刷直径（占短边比例），\
                          可设颜色、透明度、硬度、混合模式。距离按环绕计算，跨边缘的笔触两侧连续。\
                          适合补几道划痕、一条高光、手绘小纹样；要画整张结构还是用 draw_texture。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string" },
                        "strokes": {
                            "type": "array", "minItems": 1, "maxItems": 24,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "points": {
                                        "type": "array", "minItems": 1, "maxItems": 64,
                                        "items": { "type": "array", "minItems": 2, "maxItems": 2, "items": { "type": "number" } },
                                        "description": "归一化折线点 [[x,y],...]；单点即圆点。"
                                    },
                                    "width": { "type": "number", "exclusiveMinimum": 0, "maximum": 2, "description": "笔刷直径（短边比例）。" },
                                    "color": { "type": "string", "description": "#RRGGBB。" },
                                    "opacity": { "type": "number", "minimum": 0, "maximum": 1, "default": 1 },
                                    "hardness": { "type": "number", "minimum": 0, "maximum": 0.95, "default": 0.5 },
                                    "blend": { "type": "string", "enum": ["normal", "multiply", "screen", "overlay", "add"], "default": "normal" }
                                },
                                "required": ["points", "width", "color"]
                            }
                        },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id", "candidate_id", "strokes"],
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

        let strokes_json = args.get("strokes").and_then(Value::as_array).cloned().unwrap_or_default();
        if strokes_json.is_empty() {
            return Ok(tool_error("`strokes` 至少给一项".to_owned()));
        }

        let mut strokes = Vec::new();
        for (index, value) in strokes_json.iter().enumerate() {
            let Some(points_json) = value.get("points").and_then(Value::as_array) else {
                return Ok(tool_error(format!("stroke[{index}] 缺少 points")));
            };
            let mut points = Vec::new();
            for point in points_json {
                let Some(coords) = point.as_array() else {
                    return Ok(tool_error(format!("stroke[{index}] 的 point 必须是 [x,y]")));
                };
                if coords.len() != 2 {
                    return Ok(tool_error(format!("stroke[{index}] 的 point 必须是 [x,y]")));
                }
                let x = coords[0].as_f64().unwrap_or(0.0) as f32;
                let y = coords[1].as_f64().unwrap_or(0.0) as f32;
                points.push([x, y]);
            }
            if points.is_empty() {
                return Ok(tool_error(format!("stroke[{index}] points 为空")));
            }

            let Some(width) = value.get("width").and_then(Value::as_f64) else {
                return Ok(tool_error(format!("stroke[{index}] 缺少 width")));
            };
            let color_hex = value.get("color").and_then(Value::as_str).unwrap_or("#ffffff");
            let Some(color) = parse_hex(color_hex) else {
                return Ok(tool_error(format!("stroke[{index}] color `{color_hex}` 不合法")));
            };

            strokes.push(Stroke {
                points,
                width: width as f32,
                color,
                opacity: value.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                hardness: value.get("hardness").and_then(Value::as_f64).unwrap_or(0.5) as f32,
                blend: value
                    .get("blend")
                    .and_then(Value::as_str)
                    .and_then(Blend::parse)
                    .unwrap_or(Blend::Normal),
            });
        }

        let file_name = format!("{}-brush-{}.png", slug(&candidate_id), epoch());
        let staged = store.dir(&manifest.id).map(|d| d.join("candidates").join(&file_name)).unwrap_or_default();

        let report = match stroke::paint(&base, &strokes, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("笔刷绘制失败：{err}"))),
        };

        let (candidate, path, preview, preview_note, meta) = match finish_candidate(
            &store,
            &mut manifest,
            &staged,
            &file_name,
            "brush_paint",
            &candidate_id,
            super::opt_str_arg(&args, "note"),
        ) {
            Ok(tuple) => tuple,
            Err(err) => return Ok(tool_error(err)),
        };

        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "笔刷完成 → 候选 `{}`（{} 笔，覆盖 {:.1}%，{}）。",
            candidate.id,
            report.strokes,
            report.covered_ratio * 100.0,
            preview_note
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

// ---------------------------------------------------------------- alpha

pub struct EditAlpha;

impl ToolHandler for EditAlpha {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "edit_alpha",
            title: "生成 / 编辑 alpha 通道",
            description: "把 RGB 变成不透明度：luma 亮度抠、color 颜色抠（自动去背景）、existing 基于现有 alpha 再加工。\
                          支持反转、gamma 收边、硬阈值。产出带 alpha 的候选，可直接当 opacity 贴图或前景层。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string" },
                        "source": { "type": "string", "enum": ["luma", "color", "existing"], "default": "luma" },
                        "key": { "type": "string", "description": "color 模式的目标色 #RRGGBB，默认白。" },
                        "low": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.15 },
                        "high": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.75 },
                        "invert": { "type": "boolean", "default": false },
                        "gamma": { "type": "number", "minimum": 0.2, "maximum": 5, "default": 1, "description": ">1 边缘更硬。" },
                        "threshold": { "type": "number", "minimum": 0, "maximum": 1, "description": "给值则二值化。" },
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

        let source_raw = super::opt_str_arg(&args, "source").unwrap_or_else(|| "luma".to_owned());
        let Some(source) = AlphaSource::parse(&source_raw) else {
            return Ok(tool_error(format!("未知 source `{source_raw}`")));
        };
        let key = match super::opt_str_arg(&args, "key") {
            Some(hex) => match parse_hex(&hex) {
                Some(rgb) => Some(rgb),
                None => return Ok(tool_error(format!("key `{hex}` 不合法"))),
            },
            None => None,
        };

        let params = AlphaParams {
            source,
            key,
            low: super::f32_arg(&args, "low", 0.15),
            high: super::f32_arg(&args, "high", 0.75),
            invert: super::bool_arg(&args, "invert", false),
            gamma: super::f32_arg(&args, "gamma", 1.0),
            threshold: args.get("threshold").and_then(Value::as_f64).map(|v| v as f32),
        };

        let file_name = format!("{}-alpha-{}.png", slug(&candidate_id), epoch());
        let staged = store.dir(&manifest.id).map(|d| d.join("candidates").join(&file_name)).unwrap_or_default();

        let report = match alpha::edit(&base, &params, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("alpha 生成失败：{err}"))),
        };

        let (candidate, path, preview, preview_note, meta) = match finish_candidate(
            &store,
            &mut manifest,
            &staged,
            &file_name,
            "edit_alpha",
            &candidate_id,
            super::opt_str_arg(&args, "note"),
        ) {
            Ok(tuple) => tuple,
            Err(err) => return Ok(tool_error(err)),
        };

        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "alpha 已生成 → 候选 `{}`（来源 {}，反转 {}，不透明 {:.1}%，软边 {:.1}%，{}）。",
            candidate.id,
            report.source,
            report.inverted,
            report.coverage * 100.0,
            report.soft_edge_ratio * 100.0,
            preview_note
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

// ---------------------------------------------------------------- 全局光感

pub struct TuneResponse;

impl ToolHandler for TuneResponse {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "tune_response",
            title: "全局光感调节",
            description: "整张调光：曝光（档）、对比、饱和、色温、高光、暗部、gamma。线性空间计算，渐变不偏色。\
                          纯点算子，平铺不受影响。用于统一一批裁片的光感，或把过曝/发灰的底图拉回来。\
                          要局部调就用 adjust_regions。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string" },
                        "exposure": { "type": "number", "minimum": -3, "maximum": 3, "default": 0, "description": "曝光档数，+0.3 一档。" },
                        "contrast": { "type": "number", "minimum": -1, "maximum": 1, "default": 0 },
                        "saturation": { "type": "number", "minimum": -1, "maximum": 1, "default": 0 },
                        "temperature": { "type": "number", "minimum": -1, "maximum": 1, "default": 0 },
                        "highlights": { "type": "number", "minimum": -1, "maximum": 1, "default": 0, "description": "负值压高光，恢复细节。" },
                        "shadows": { "type": "number", "minimum": -1, "maximum": 1, "default": 0, "description": "正值提暗部。" },
                        "gamma": { "type": "number", "minimum": 0.2, "maximum": 5, "default": 1 },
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

        let tone_params = GlobalTone {
            exposure: super::f32_arg(&args, "exposure", 0.0),
            contrast: super::f32_arg(&args, "contrast", 0.0),
            saturation: super::f32_arg(&args, "saturation", 0.0),
            temperature: super::f32_arg(&args, "temperature", 0.0),
            highlights: super::f32_arg(&args, "highlights", 0.0),
            shadows: super::f32_arg(&args, "shadows", 0.0),
            gamma: super::f32_arg(&args, "gamma", 1.0),
        };

        let file_name = format!("{}-tune-{}.png", slug(&candidate_id), epoch());
        let staged = store.dir(&manifest.id).map(|d| d.join("candidates").join(&file_name)).unwrap_or_default();

        let report = match tone::tune(&base, &tone_params, &staged) {
            Ok(report) => report,
            Err(err) => return Ok(tool_error(format!("光感调节失败：{err}"))),
        };

        let (candidate, path, preview, preview_note, meta) = match finish_candidate(
            &store,
            &mut manifest,
            &staged,
            &file_name,
            "tune_response",
            &candidate_id,
            super::opt_str_arg(&args, "note"),
        ) {
            Ok(tuple) => tuple,
            Err(err) => return Ok(tool_error(err)),
        };

        let mut images = Vec::new();
        if let Some(block) = preview {
            images.push(block);
        }

        let summary = format!(
            "光感调节完成 → 候选 `{}`（亮度 {:.2}→{:.2}，裁切 {:.1}%，{}）。",
            candidate.id,
            report.luma_before,
            report.luma_after,
            report.clipped_ratio * 100.0,
            preview_note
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

// ---------------------------------------------------------------- 数值采样

pub struct SampleTexture;

impl ToolHandler for SampleTexture {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "sample_texture",
            title: "区域数值采样",
            description: "只读：给出若干归一化区域的均值色、亮度均值/标准差/极值，以及全图 16 桶亮度直方图。\
                          调参前先量 —— 判断哪块偏亮、哪块过饱和、整张是否过曝，比看缩略图可靠。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string" },
                        "regions": {
                            "type": "array", "maxItems": 16,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "label": { "type": "string" },
                                    "box": {
                                        "type": "object",
                                        "properties": {
                                            "x": { "type": "number" },
                                            "y": { "type": "number" },
                                            "w": { "type": "number" },
                                            "h": { "type": "number" }
                                        },
                                        "required": ["x", "y", "w", "h"]
                                    }
                                },
                                "required": ["box"]
                            },
                            "description": "省略则只出全图统计。"
                        }
                    },
                    "required": ["project_id", "candidate_id"],
                    "additionalProperties": false
                })
            },
            annotations: read_only(),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let project_id = super::str_arg(&args, "project_id")?;
        let candidate_id = super::str_arg(&args, "candidate_id")?;

        let store = ProjectStore::new(&ctx.config.project.root);
        let manifest = match store.open(&project_id) {
            Ok(m) => m,
            Err(err) => return Ok(tool_error(format!("{err}"))),
        };
        let path = match candidate_path(&store, &manifest, &candidate_id) {
            Ok(path) => path,
            Err(err) => return Ok(tool_error(err)),
        };

        let img = match imaging::load(&path) {
            Ok(img) => img.to_rgba8(),
            Err(err) => return Ok(tool_error(format!("读图失败：{err}"))),
        };
        let (w, h) = (img.width(), img.height());

        let mut histogram = [0u64; 16];
        let mut sum_luma = 0.0f64;
        let mut sum_sq = 0.0f64;
        for pixel in img.pixels() {
            let luma = (0.2126 * pixel[0] as f32 + 0.7152 * pixel[1] as f32 + 0.0722 * pixel[2] as f32) / 255.0;
            histogram[(luma * 16.0).min(15.999) as usize] += 1;
            sum_luma += luma as f64;
            sum_sq += (luma * luma) as f64;
        }
        let total = (w as u64 * h as u64).max(1) as f64;
        let mean = sum_luma / total;
        let std = (sum_sq / total - mean * mean).max(0.0).sqrt();

        let mut region_stats = Vec::new();
        if let Some(regions) = args.get("regions").and_then(Value::as_array) {
            for (index, value) in regions.iter().enumerate() {
                let x = value.pointer("/box/x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let y = value.pointer("/box/y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let rw = value.pointer("/box/w").and_then(Value::as_f64).unwrap_or(0.2) as f32;
                let rh = value.pointer("/box/h").and_then(Value::as_f64).unwrap_or(0.2) as f32;

                let mut region = RegionAdjust::neutral();
                region.shape = MaskShape::Rect;
                region.cx = x;
                region.cy = y;
                region.w = rw;
                region.h = rh;
                region.feather = 0.0;

                let mut count = 0u64;
                let mut rgb_sum = [0u64; 3];
                let mut luma_sum = 0.0f64;
                let mut luma_sq = 0.0f64;
                let (mut min_luma, mut max_luma) = (1.0f64, 0.0f64);

                for py in 0..h {
                    let yn = (py as f32 + 0.5) / h as f32;
                    for px in 0..w {
                        let xn = (px as f32 + 0.5) / w as f32;
                        if region.weight(xn, yn) < 0.999 {
                            continue;
                        }
                        let pixel = img.get_pixel(px, py);
                        count += 1;
                        for c in 0..3 {
                            rgb_sum[c] += pixel[c] as u64;
                        }
                        let luma = (0.2126 * pixel[0] as f32 + 0.7152 * pixel[1] as f32 + 0.0722 * pixel[2] as f32) / 255.0;
                        let luma = luma as f64;
                        luma_sum += luma;
                        luma_sq += luma * luma;
                        min_luma = min_luma.min(luma);
                        max_luma = max_luma.max(luma);
                    }
                }

                if count == 0 {
                    region_stats.push(json!({
                        "label": value.get("label").and_then(Value::as_str).unwrap_or(&format!("region-{index}")),
                        "empty": true,
                    }));
                    continue;
                }

                let mean_luma = luma_sum / count as f64;
                let std_luma = (luma_sq / count as f64 - mean_luma * mean_luma).max(0.0).sqrt();
                region_stats.push(json!({
                    "label": value.get("label").and_then(Value::as_str).unwrap_or(&format!("region-{index}")),
                    "pixels": count,
                    "mean_rgb": [rgb_sum[0] as f32 / count as f32, rgb_sum[1] as f32 / count as f32, rgb_sum[2] as f32 / count as f32],
                    "mean_luma": mean_luma,
                    "std_luma": std_luma,
                    "min_luma": min_luma,
                    "max_luma": max_luma,
                }));
            }
        }

        let mut summary = format!(
            "采样 `{}`：全图亮度 {:.2}（±{:.2}）；直方图峰值在 {}/16 桶。",
            candidate_id,
            mean,
            std,
            histogram.iter().enumerate().max_by_key(|(_, c)| **c).map(|(i, _)| i).unwrap_or(0)
        );
        if !region_stats.is_empty() {
            summary.push_str(&format!(" 区域 {} 个，明细见 structuredContent。", region_stats.len()));
        }

        Ok(tool_result(
            summary,
            Some(json!({
                "project_id": manifest.id,
                "candidate_id": candidate_id,
                "width": w,
                "height": h,
                "mean_luma": mean,
                "std_luma": std,
                "histogram_16": histogram,
                "regions": region_stats,
            })),
            vec![],
        ))
    }
}
