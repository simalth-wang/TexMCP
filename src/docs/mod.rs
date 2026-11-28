//! 文档语料：编译进二进制的领域知识，供 `list_texture_docs` / `read_texture_doc`
//! 以及 `texture://docs/<id>` 资源读取。
//!
//! 设计取舍：文档随二进制走（`include_str!`），不是运行时从磁盘扫目录。
//! 好处是单文件分发即自带知识、不存在"文档丢了 AI 就开始瞎猜"；代价是改文档要重编译，
//! 对 MCP 服务器这种低频更新的组件完全可接受。
//!
//! 之后要支持用户自定义语料时，在这里加一个"磁盘目录 overlay"，优先级高于内置。

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy)]
pub struct DocEntry {
    /// 资源 uri 里用的稳定 id，改内容不要改 id。
    pub id: &'static str,
    pub title: &'static str,
    /// 一句话摘要，给 AI 决定"要不要展开读"。
    pub summary: &'static str,
    pub tags: &'static [&'static str],
    /// Markdown 正文。
    pub body: &'static str,
}

pub const DOCS: &[DocEntry] = &[
    DocEntry {
        id: "prompting",
        title: "材质 prompt 写法",
        summary: "如何写出模型能听懂、且能直接当贴图用的 prompt：结构、负向约束、尺度词、常见错误。",
        tags: &["prompt", "generation", "basics"],
        body: include_str!("../../docs/prompting.md"),
    },
    DocEntry {
        id: "pbr_channels",
        title: "PBR 通道语义与数值约定",
        summary: "各通道含义、色彩空间（哪些是 sRGB）、normal 的 Y 轴约定、派生顺序与调参区间。",
        tags: &["pbr", "channels", "color-space"],
        body: include_str!("../../docs/pbr_channels.md"),
    },
    DocEntry {
        id: "tiling",
        title: "接缝与平铺",
        summary: "接缝来源、三种修法、3×3 验收方式、texel density 与 2 的幂约束。",
        tags: &["seam", "tiling", "resolution"],
        body: include_str!("../../docs/tiling.md"),
    },
    DocEntry {
        id: "engine_packing",
        title: "引擎通道打包约定",
        summary: "ORM / RMA / glTF / Unity URP / HDRP MaskMap 的通道对照，命名与位深、sRGB 标记。",
        tags: &["packing", "engine", "unity", "unreal", "gltf"],
        body: include_str!("../../docs/engine_packing.md"),
    },
    DocEntry {
        id: "vector_drawing",
        title: "自己画：矢量绘制贴图",
        summary: "SVG 写精确结构、tile_safe 构造性无缝、各材质画法、渐变/噪声陷阱、三层细节顺序。",
        tags: &["vector", "svg", "drawing", "tiling", "detail"],
        body: include_str!("../../docs/vector_drawing.md"),
    },
    DocEntry {
        id: "fine_edit",
        title: "精细编辑：区域、笔刷、alpha、光感",
        summary: "局部蒙版调色、折线笔刷、alpha 生成、全局光感的参数与判读；含采样指标与修复顺序。",
        tags: &["edit", "region", "brush", "alpha", "tone"],
        body: include_str!("../../docs/fine_edit.md"),
    },
    DocEntry {
        id: "compositing",
        title: "合成层：抠图、叠加、织纹、材质球",
        summary: "把底图变成材质的四步：本地抠图出透明层、周期环绕叠加、织纹参数、球体验收；含老床单完整链路。",
        tags: &["matte", "composite", "overlay", "weave", "material-ball"],
        body: include_str!("../../docs/compositing.md"),
    },
    DocEntry {
        id: "review",
        title: "视觉验收：一张贴图能不能用",
        summary: "多模态复查清单：一眼毙掉的缺陷、需要量的指标（接缝/亮度/频率）、多候选排序、迭代对比。",
        tags: &["review", "vision", "quality", "preview"],
        body: include_str!("../../docs/review.md"),
    },
    DocEntry {
        id: "workflow",
        title: "项目化工作流",
        summary: "建项目 → 出候选 → 验收 → 迭代 → 定稿 → 修缝 → 派生 → 导出的完整流程与目录布局。",
        tags: &["workflow", "project", "pipeline", "orchestration"],
        body: include_str!("../../docs/workflow.md"),
    },
    DocEntry {
        id: "openai_compat",
        title: "配置 OpenAI 兼容生图 API",
        summary: "base_url / 密钥 / 模型别名的配置方式，各家兼容层差异，参数透传与排障顺序。",
        tags: &["config", "provider", "openai", "troubleshooting"],
        body: include_str!("../../docs/openai_compat.md"),
    },
];

pub fn all() -> &'static [DocEntry] {
    DOCS
}

pub fn get(id: &str) -> Option<&'static DocEntry> {
    DOCS.iter().find(|d| d.id.eq_ignore_ascii_case(id))
}

/// 按关键词在标题/摘要/标签/正文里做大小写不敏感匹配。
/// 多关键词按 AND 处理，避免搜"normal 打包"时被单个词带偏。
pub fn search(query: &str) -> Vec<&'static DocEntry> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if terms.is_empty() {
        return all().iter().collect();
    }
    DOCS.iter()
        .filter(|doc| {
            let haystack = format!(
                "{} {} {} {}",
                doc.id,
                doc.title,
                doc.summary,
                doc.body
            )
            .to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        })
        .collect()
}

/// 列表视图：不带正文，控制上下文开销。
pub fn list_entry_json(doc: &DocEntry) -> Value {
    json!({
        "id": doc.id,
        "title": doc.title,
        "summary": doc.summary,
        "tags": doc.tags,
        "uri": format!("texture://docs/{}", doc.id),
        "chars": doc.body.chars().count(),
    })
}

pub fn index_json() -> Value {
    json!({
        "docs": all().iter().map(list_entry_json).collect::<Vec<_>>(),
        "note": "用 read_texture_doc 展开任意一篇；不要再猜通道约定。",
    })
}

/// 资源列表里的一项。
pub fn resource_json(doc: &DocEntry) -> Value {
    json!({
        "uri": format!("texture://docs/{}", doc.id),
        "name": doc.id,
        "title": doc.title,
        "description": doc.summary,
        "mimeType": "text/markdown",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_non_empty() {
        assert!(!DOCS.is_empty());
        let mut ids: Vec<&str> = DOCS.iter().map(|d| d.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), DOCS.len());
        assert!(DOCS.iter().all(|d| !d.body.trim().is_empty()));
    }

    #[test]
    fn search_is_case_insensitive_and_and_joined() {
        assert!(search("NORMAL").iter().any(|d| d.id == "pbr_channels"));
        let strict = search("gltf packing");
        assert!(
            strict.iter().any(|d| d.id == "engine_packing"),
            "gltf+packing must surface engine_packing, got {:?}",
            strict.iter().map(|d| d.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn unknown_doc_is_none() {
        assert!(get("nope").is_none());
    }
}
