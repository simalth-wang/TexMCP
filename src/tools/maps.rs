//! 通道派生、修缝、交付导出（骨架占位）。
//!
//! 这三个是把"能看的图"变成"能进引擎的资产"的关键步骤，需要像素算子与编码器，
//! 骨架期只定契约。参数区间都写进了 schema，接实现时直接当校验依据。

use crate::registry::{ToolDescriptor, ToolHandler};
use serde_json::{json, Value};

fn annotations(destructive: bool) -> Option<Value> {
    Some(json!({
        "readOnlyHint": false,
        "destructiveHint": destructive,
        "idempotentHint": false,
        "openWorldHint": false
    }))
}

/// 从主资产派生全部 PBR 通道。
pub struct DeriveTextureMaps;

impl ToolHandler for DeriveTextureMaps {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "derive_texture_maps",
            title: "派生 PBR 通道",
            description: "从主资产（或指定候选）派生 normal / roughness / metallic / height / ao / opacity / emissive，\
                          支持逐通道参数与多通道打包。数值约定见文档 id=pbr_channels，打包约定见 id=engine_packing。\
                          Blender/glTF/Unity 不翻转法线 Y，UE 需要 y_flip。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "source": { "type": "string", "description": "源候选 id；省略则用项目的 active 资产。" },
                        "channels": {
                            "type": "array", "minItems": 1,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "kind": super::map_kind_enum(),
                                    "strength": { "type": "number", "minimum": 0, "maximum": 10, "default": 1, "description": "派生强度/增益。" },
                                    "blur_px": { "type": "integer", "minimum": 0, "maximum": 256, "default": 0 },
                                    "invert": { "type": "boolean", "default": false },
                                    "contrast": { "type": "number", "minimum": 0, "maximum": 5, "default": 1 },
                                    "resolution": super::resolution_enum(),
                                    "format": { "type": "string", "enum": ["png", "jpg", "tga"], "default": "png" },
                                    "bit_depth": { "type": "integer", "enum": [8, 16], "default": 8 }
                                },
                                "required": ["kind"]
                            },
                            "description": "至少要有一个通道；height 建议 16 bit。"
                        },
                        "pack": {
                            "type": "string",
                            "enum": ["separate", "orm", "rma", "gltf_metallic_roughness", "unity_mask_map"],
                            "default": "separate",
                            "description": "打包方式，按目标引擎选。"
                        },
                        "y_flip": { "type": "boolean", "default": false, "description": "法线 Y 轴翻转（UE 需要）。" },
                        "name_prefix": { "type": "string", "description": "输出文件名前缀，默认用项目 id。" }
                    },
                    "required": ["project_id", "channels"],
                    "additionalProperties": false
                })
            },
            annotations: annotations(false),
        }
    }
}

/// 修接缝（必须在派生之前做）。
pub struct RepairTextureSeam;

impl ToolHandler for RepairTextureSeam {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "repair_texture_seam",
            title: "修复平铺接缝",
            description: "对候选做接缝修复：offset 半幅偏移拼接+中央重绘（最标准）、seam 边缘带融合（快）、\
                          inpaint 蒙版重绘（质量最高）。必须排在 derive_texture_maps 之前，否则缝会被通道放大。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "candidate_id": { "type": "string", "description": "要修的候选；省略用 active。" },
                        "mode": { "type": "string", "enum": ["offset", "seam", "inpaint"], "default": "offset" },
                        "mask": { "type": "string", "description": "mode=inpaint 时的蒙版图路径。" },
                        "bleed": { "type": "integer", "minimum": 0, "maximum": 128, "default": 16, "description": "融合带宽（像素）。" },
                        "note": { "type": "string" }
                    },
                    "required": ["project_id"],
                    "additionalProperties": false
                })
            },
            annotations: annotations(true),
        }
    }
}

/// 最终二进制交付。
pub struct ExportTextureSet;

impl ToolHandler for ExportTextureSet {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "export_texture_set",
            title: "导出二进制贴图交付",
            description: "把通道与打包结果输出为可交付的二进制格式：Blender 用 EXR（16/32 bit 浮点，高度图首选）或 TGA；\
                          引擎用 DDS（BC7 颜色 / BC5 法线）或 KTX2（ASTC）。输出写到项目 export/，并记录导出清单。",
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "project_id": super::project_id_schema(),
                        "formats": {
                            "type": "array", "minItems": 1,
                            "items": {
                                "type": "string",
                                "enum": ["blender_exr", "blender_tga", "png8", "png16", "dds_bc7", "dds_bc5", "ktx2_astc"]
                            },
                            "description": "可多选。颜色通道用 BC7/EXR，法线用 BC5。"
                        },
                        "channels": {
                            "type": "array", "items": super::map_kind_enum(),
                            "description": "只导出指定通道；省略则导出全部已派生通道。"
                        },
                        "pack": {
                            "type": "string",
                            "enum": ["as_derived", "orm", "rma", "gltf_metallic_roughness", "unity_mask_map"],
                            "default": "as_derived"
                        },
                        "prefix": { "type": "string", "description": "交付文件名前缀。" },
                        "note": { "type": "string", "description": "写进导出清单的备注。" }
                    },
                    "required": ["project_id", "formats"],
                    "additionalProperties": false
                })
            },
            annotations: annotations(false),
        }
    }
}
