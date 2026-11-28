//! 生成与编辑类技能（骨架占位）。
//!
//! 这一组全部需要生图后端才能真正执行，因此统一走 `ToolHandler` 默认实现，
//! 返回 -32004，并在错误信息里写清"缺什么、下一步该做什么"。

use crate::registry::{ToolDescriptor, ToolHandler};
use serde_json::{json, Value};

fn annotations(destructive: bool, open_world: bool) -> Option<Value> {
    Some(json!({
        "readOnlyHint": false,
        "destructiveHint": destructive,
        "idempotentHint": false,
        "openWorldHint": open_world
    }))
}

/// 文生材质，一次多张，落进项目候选区。
pub struct GenerateTexture;

impl ToolHandler for GenerateTexture {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "generate_texture",
            title: "生成材质贴图（多候选）",
            description: "按 prompt 让用户配置的 OpenAI 兼容生图 API 出 n 张候选，全部写入项目 candidates/，\
                          并记录血缘。prompt 写法见文档 id=prompting；n 建议 2-4，选图比调词快。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "prompt": { "type": "string", "minLength": 1, "description": "材质本体+表面状态+光照条件+拍摄约束。" },
                        "negative_prompt": { "type": "string", "description": "负向约束，兼容网关可能忽略。" },
                        "n": { "type": "integer", "minimum": 1, "maximum": 8, "default": 2, "description": "候选张数。" },
                        "model": { "type": "string", "description": "模型别名（见 list_models），省略用配置的默认模型。" },
                        "size": { "type": "string", "description": "如 1024x1024；与项目 resolution 一致最稳。" },
                        "seed": { "type": "integer", "description": "固定种子便于对比；省略则随机。" },
                        "reference_images": {
                            "type": "array", "maxItems": 3, "items": { "type": "string" },
                            "description": "参考图绝对路径（风格/纹理参考）。"
                        },
                        "tileable": { "type": "boolean", "default": true, "description": "要求无缝平铺；失败可后续 repair。" },
                        "derive_maps": {
                            "type": "array", "items": super::map_kind_enum(),
                            "description": "生成成功后立即在同一项目内派生这些通道，省一次调用。"
                        },
                        "provider_params": {
                            "type": "object",
                            "description": "透传给服务端的私有字段（quality/style/background/…），原样合并。"
                        }
                    },
                    "required": ["project_id", "prompt"],
                    "additionalProperties": false
                })
            },
            annotations: annotations(false, true),
        }
    }
}

/// 资产级迭代（图生图）。注意：这是图像微调，不是模型权重微调。
pub struct RefineTexture;

impl ToolHandler for RefineTexture {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "refine_texture",
            title: "迭代候选（图生图 / 资产级微调）",
            description: "以项目内某个候选为源做图生图迭代，产出新候选并记录 parent 血缘。\
                          这里说的是素材微调，不是模型权重微调。strength 0.3-0.5 保结构改质感，0.6-0.8 换风格但可能丢细节；\
                          每轮只改一个变量（strength/seed/prompt 中一个词）。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "作为源的候选 id（或 active 资产）。" },
                        "prompt": { "type": "string", "description": "想要的变化方向，例如“更深的锈迹、保留划痕走向”。" },
                        "strength": { "type": "number", "minimum": 0.05, "maximum": 0.95, "default": 0.45, "description": "改动强度。" },
                        "seed": { "type": "integer", "description": "固定种子做 A/B 对比。" },
                        "n": { "type": "integer", "minimum": 1, "maximum": 4, "default": 1, "description": "每次产出张数。" },
                        "mask": { "type": "string", "description": "蒙版图路径（白色为重绘区）；给了就只改该区域。" },
                        "note": { "type": "string", "description": "本轮意图备注，写进候选记录便于回溯。" }
                    },
                    "required": ["project_id", "candidate_id"],
                    "additionalProperties": false
                })
            },
            annotations: annotations(false, true),
        }
    }
}

/// 同一主贴图不同位置分别重绘。
pub struct InpaintRegions;

impl ToolHandler for InpaintRegions {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "inpaint_regions",
            title: "多区域分别重绘",
            description: "在一张主贴图上按多个归一化矩形区域各写各的 prompt，分别重绘后合成一张新候选。\
                          适合“右下角补一块锈斑、左上角去一条划痕”这类局部手术。区域不能重叠过多，feather 控制边界融合。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "被编辑的源候选。" },
                        "regions": {
                            "type": "array", "minItems": 1, "maxItems": 8,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "label": { "type": "string", "description": "区域标识，写进结果与记录。" },
                                    "box": {
                                        "type": "object",
                                        "properties": {
                                            "x": { "type": "number", "minimum": 0, "maximum": 1 },
                                            "y": { "type": "number", "minimum": 0, "maximum": 1 },
                                            "w": { "type": "number", "exclusiveMinimum": 0, "maximum": 1 },
                                            "h": { "type": "number", "exclusiveMinimum": 0, "maximum": 1 }
                                        },
                                        "required": ["x", "y", "w", "h"],
                                        "description": "归一化坐标，左上角为原点。"
                                    },
                                    "prompt": { "type": "string", "description": "该区域要画成什么。" },
                                    "strength": { "type": "number", "minimum": 0.05, "maximum": 1.0, "default": 0.6 },
                                    "feather_px": { "type": "integer", "minimum": 0, "maximum": 128, "default": 16 }
                                },
                                "required": ["box", "prompt"]
                            }
                        },
                        "n": { "type": "integer", "minimum": 1, "maximum": 3, "default": 1, "description": "每个区域出几张备选。" },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id", "candidate_id", "regions"],
                    "additionalProperties": false
                })
            },
            annotations: annotations(false, true),
        }
    }
}
