//! 视觉验收：本地纯 CPU 计算，不依赖生图后端。
//!
//! `inspect_texture` 把"这张图长什么样"变成可判断的数字；
//! `preview_texture` 直接把缩略图塞进 image content block，多模态模型能看见它。
//! 这两件事是整个工作流的眼睛：没有它们，AI 只能盲选。

use crate::imaging;
use crate::protocol::mcp::{image_block, tool_error, tool_result, tool_structured};
use crate::protocol::McpError;
use crate::registry::{ToolDescriptor, ToolHandler};
use crate::runtime::Runtime;
use serde_json::{json, Value};

fn read_only() -> Option<Value> {
    Some(json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    }))
}

/// 数值化验收：分辨率、色彩、亮度分布、接缝比值 + 人话结论。
pub struct InspectTexture;

impl ToolHandler for InspectTexture {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "inspect_texture",
            title: "验收贴图（数值）",
            description: "读取一张贴图的尺寸、格式、alpha、平均色、亮度分布与接缝比值，并给出可直接执行的结论。\
                          选图前先跑它，别靠缩略图肉眼看。判定阈值见文档 id=review。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "本地图片绝对路径。" },
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "与 project_id 搭配，指定项目内候选。" },
                        "check_seams": { "type": "boolean", "default": true, "description": "是否做接缝环绕梯度分析。" }
                    },
                    "additionalProperties": false,
                    "description": "`path` 与 `project_id`+`candidate_id` 二选一。"
                })
            },
            annotations: read_only(),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let path = super::resolve_target(ctx, &args).map_err(McpError::invalid_params)?;
        let check_seams = super::bool_arg(&args, "check_seams", true);

        let meta = match imaging::analyze(&path) {
            Ok(meta) => meta,
            Err(err) => return Ok(tool_error(format!("无法读取 {}：{err}", path.display()))),
        };

        let seam = if check_seams {
            match imaging::seam_report(&path) {
                Ok(report) => Some(report),
                Err(err) => return Ok(tool_error(format!("接缝分析失败：{err}"))),
            }
        } else {
            None
        };

        let mut findings: Vec<String> = Vec::new();

        if !meta.power_of_two {
            findings.push(format!(
                "{}x{} 不是 2 的幂，mipmap 会异常或闪烁（docs: tiling）",
                meta.width, meta.height
            ));
        }
        if meta.luma_mean < 0.15 {
            findings.push(format!(
                "整体过暗（亮度均值 {:.2}），进引擎后打光会发闷",
                meta.luma_mean
            ));
        } else if meta.luma_mean > 0.85 {
            findings.push(format!(
                "整体过亮（亮度均值 {:.2}），材质细节被吃掉，HDR 下易过曝",
                meta.luma_mean
            ));
        }
        if meta.luma_bright_ratio > 0.35 {
            findings.push("大面积高光/纯白，疑似把镜面反射烘进了 base color".to_owned());
        }
        if meta.luma_dark_ratio > 0.50 {
            findings.push("大面积死黑，疑似把阴影烘进了贴图".to_owned());
        }
        if let Some(seam) = &seam {
            match seam.verdict {
                "seam" => findings.push(format!(
                    "接缝明显（水平比值 {:.2} / 垂直比值 {:.2}），先 repair_texture_seam 再派生",
                    seam.horizontal_ratio, seam.vertical_ratio
                )),
                "acceptable" => findings.push("接缝轻微，高频材质可容忍；追求质量仍建议修".to_owned()),
                _ => {}
            }
        }

        // 有项目上下文时，顺带核对规格一致性 —— 这是最常见的翻车点。
        let mut project_ctx: Option<Value> = None;
        if let Some(project_id) = super::opt_str_arg(&args, "project_id") {
            let store = crate::project::ProjectStore::new(&ctx.config.project.root);
            if let Ok(manifest) = store.open(&project_id) {
                if manifest.resolution != meta.width || manifest.resolution != meta.height {
                    findings.push(format!(
                        "尺寸与项目规格不符：项目要求 {}，实际 {}x{}（通道会错位）",
                        manifest.resolution, meta.width, meta.height
                    ));
                }
                if manifest.channels.iter().any(|c| c == "opacity") && !meta.has_alpha {
                    findings.push("项目声明了 opacity 通道，但这张图没有 alpha".to_owned());
                }
                project_ctx = Some(json!({
                    "project_id": manifest.id,
                    "target": manifest.target,
                    "resolution": manifest.resolution,
                    "channels": manifest.channels,
                }));
            }
        }

        if findings.is_empty() {
            findings.push("未发现明显问题，可以作为候选进入下一步。".to_owned());
        }

        let summary = format!(
            "{}x{}｜{}｜alpha={}｜亮度均值 {:.2}（暗 {:.0}% / 亮 {:.0}%）｜接缝 {}｜{} 条提示：{}",
            meta.width,
            meta.height,
            meta.format,
            meta.has_alpha,
            meta.luma_mean,
            meta.luma_dark_ratio * 100.0,
            meta.luma_bright_ratio * 100.0,
            seam.as_ref().map(|s| s.verdict).unwrap_or("skipped"),
            findings.len(),
            findings.join("；")
        );

        Ok(tool_structured(
            summary,
            json!({
                "meta": meta,
                "seam": seam,
                "findings": findings,
                "project": project_ctx,
            }),
        ))
    }
}

/// 把缩略图作为 image content block 返回，让多模态模型直接看见。
pub struct PreviewTexture;

impl ToolHandler for PreviewTexture {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "preview_texture",
            title: "查看贴图（返回图片）",
            description: "返回一张贴图的缩略图（image 内容块，默认长边 512），多模态模型可直接看见画面。\
                          用于判断风格、缺陷、迭代效果。像素级判定仍用 inspect_texture。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "本地图片绝对路径。" },
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "与 project_id 搭配。" },
                        "max_dim": { "type": "integer", "minimum": 64, "maximum": 1024, "default": 512, "description": "缩略图长边上限。" }
                    },
                    "additionalProperties": false
                })
            },
            annotations: read_only(),
        }
    }

    fn call(&self, ctx: &Runtime, args: Value) -> Result<Value, McpError> {
        let path = super::resolve_target(ctx, &args).map_err(McpError::invalid_params)?;
        let max_dim = super::u32_arg(&args, "max_dim", 512);

        let thumb = match imaging::thumbnail_png(&path, max_dim) {
            Ok(thumb) => thumb,
            Err(err) => return Ok(tool_error(format!("无法生成预览 {}：{err}", path.display()))),
        };

        let b64 = imaging::to_base64(&thumb.png);
        let summary = format!(
            "{}（原图 {}x{}，缩略图 {}x{}，{}）",
            path.display(),
            thumb.original.0,
            thumb.original.1,
            thumb.width,
            thumb.height,
            if thumb.scaled { "已缩放" } else { "原尺寸" }
        );

        Ok(tool_result(
            summary,
            Some(json!({
                "path": path.display().to_string(),
                "original": { "width": thumb.original.0, "height": thumb.original.1 },
                "thumbnail": { "width": thumb.width, "height": thumb.height, "mime_type": "image/png" },
                "scaled": thumb.scaled,
                "png_bytes": thumb.png.len(),
            })),
            vec![image_block(&b64, "image/png")],
        ))
    }
}
