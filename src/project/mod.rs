//! 项目层：一个有状态的材质工作台。
//!
//! 目录即真相源，`project.json` 是清单。候选只增不改，靠血缘（parent）串起迭代历史，
//! 回退 = 重新 accept 一个旧候选，不需要"撤销"语义。
//!
//! 这一层不碰像素、不调 API，纯文件与清单管理，因此骨架期就能真实可用。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MANIFEST_FILE: &str = "project.json";
pub const DIR_CANDIDATES: &str = "candidates";
pub const DIR_ACTIVE: &str = "active";
pub const DIR_DERIVED: &str = "derived";
pub const DIR_EXPORT: &str = "export";
/// 中间层：抠好的贴花、霉斑、花纹 —— 是原材料，不是候选。
pub const DIR_LAYERS: &str = "layers";

pub const TARGETS: &[&str] = &["blender", "unity", "unreal", "gltf", "generic"];

#[derive(Debug)]
pub enum ProjectError {
    InvalidName(String),
    InvalidTarget(String),
    InvalidResolution(u32),
    InvalidChannels(Vec<String>),
    InvalidId(String),
    Exists(String),
    NotFound(String),
    CandidateNotFound(String),
    MissingFile(String),
    Io { detail: String },
    Manifest { detail: String },
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProjectError::InvalidName(detail) => write!(f, "invalid project name: {detail}"),
            ProjectError::InvalidTarget(detail) => {
                write!(f, "invalid target engine `{detail}`; expected one of {TARGETS:?}")
            }
            ProjectError::InvalidResolution(res) => write!(
                f,
                "invalid resolution {res}; textures must be a power of two (256/512/1024/2048/4096)"
            ),
            ProjectError::InvalidChannels(bad) => {
                write!(f, "unknown channel(s): {bad:?}; see `list_texture_docs` id=pbr_channels")
            }
            ProjectError::InvalidId(detail) => write!(f, "invalid project id: {detail}"),
            ProjectError::Exists(id) => write!(f, "project `{id}` already exists"),
            ProjectError::NotFound(id) => write!(f, "project `{id}` not found"),
            ProjectError::CandidateNotFound(id) => write!(f, "candidate `{id}` not found"),
            ProjectError::MissingFile(path) => write!(f, "referenced file is missing: {path}"),
            ProjectError::Io { detail } => write!(f, "io error: {detail}"),
            ProjectError::Manifest { detail } => write!(f, "manifest error: {detail}"),
        }
    }
}

impl std::error::Error for ProjectError {}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 把项目名压成一个目录安全的 slug（保留 ASCII 字母数字，中文按拼音不可行，故回退 hash 片段）。
fn slugify(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch.is_ascii_whitespace() || ch == '-' || ch == '_') && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        format!("tex-{:08x}", fnv1a(name.as_bytes()))
    } else {
        trimmed.chars().take(28).collect()
    }
}

fn fnv1a(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for b in bytes {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub id: String,
    pub rel_path: String,
    pub created_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub rel_path: String,
    /// generation / refine / region_inpaint / overlay
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub created_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub at_unix: u64,
    pub op: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportRecord {
    pub at_unix: u64,
    pub target: String,
    pub formats: Vec<String>,
    pub dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectManifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
    /// blender / unity / unreal / gltf / generic
    pub target: String,
    pub resolution: u32,
    pub channels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<Asset>,
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    #[serde(default)]
    pub exports: Vec<ExportRecord>,
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
}

impl ProjectManifest {
    pub fn summary(&self) -> Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "target": self.target,
            "resolution": self.resolution,
            "channels": self.channels,
            "seed": self.seed,
            "model_alias": self.model_alias,
            "candidates": self.candidates.len(),
            "active": self.active,
            "exports": self.exports.len(),
            "updated_at_unix": self.updated_at_unix,
        })
    }

    /// 给 AI 的下一步建议 —— 让长流程任务不必靠猜。
    pub fn next_steps(&self) -> Vec<String> {
        let mut steps = Vec::new();
        if self.candidates.is_empty() {
            steps.push(format!(
                "还没有任何候选：调 generate_texture（project_id={}，n 建议 2-4）出第一批。",
                self.id
            ));
        }
        if self.active.is_none() && !self.candidates.is_empty() {
            steps.push("有候选但没定稿：先 inspect_texture / preview_texture 验收，再 accept_candidate 选定主资产。".to_owned());
        }
        if self.active.is_some() {
            let has_derived = self.history.iter().any(|h| h.op == "derive_texture_maps");
            if !has_derived {
                steps.push("主资产已定：先 repair_texture_seam（如需修缝），再 derive_texture_maps 派生通道。".to_owned());
            }
            if self.exports.is_empty() {
                steps.push(format!(
                    "通道就绪后调 export_texture_set，目标引擎为 {}。",
                    self.target
                ));
            }
        }
        steps.push("拿不准数值约定时读文档：read_texture_doc(id=\"pbr_channels\")。".to_owned());
        steps
    }
}

pub struct ProjectStore {
    root: PathBuf,
}

impl ProjectStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self, id: &str) -> Result<PathBuf, ProjectError> {
        validate_id(id)?;
        Ok(self.root.join(id))
    }

    /// 建项目：落目录布局 + 清单。不要求生图后端可用。
    pub fn create(
        &self,
        name: &str,
        target: &str,
        resolution: u32,
        channels: &[String],
        seed: Option<u64>,
        model_alias: Option<String>,
    ) -> Result<ProjectManifest, ProjectError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ProjectError::InvalidName("name must not be empty".to_owned()));
        }
        if !TARGETS.contains(&target) {
            return Err(ProjectError::InvalidTarget(target.to_owned()));
        }
        if !resolution.is_power_of_two() || !(256..=4096).contains(&resolution) {
            return Err(ProjectError::InvalidResolution(resolution));
        }
        let bad: Vec<String> = channels
            .iter()
            .filter(|c| !crate::pipeline::MapKind::all().iter().any(|k| k.as_str() == c.as_str()))
            .cloned()
            .collect();
        if !bad.is_empty() {
            return Err(ProjectError::InvalidChannels(bad));
        }
        if channels.is_empty() {
            return Err(ProjectError::InvalidChannels(vec!["<empty>".to_owned()]));
        }

        let now = now_unix();
        let id = format!("{}-{:04x}", slugify(name), fnv1a(format!("{name}:{now}").as_bytes()) & 0xffff);

        let dir = self.root.join(&id);
        if dir.exists() {
            return Err(ProjectError::Exists(id));
        }

        for sub in [DIR_CANDIDATES, DIR_ACTIVE, DIR_DERIVED, DIR_EXPORT, DIR_LAYERS] {
            std::fs::create_dir_all(dir.join(sub)).map_err(|e| ProjectError::Io {
                detail: format!("create {}: {e}", dir.join(sub).display()),
            })?;
        }

        let manifest = ProjectManifest {
            schema_version: 1,
            id,
            name: name.to_owned(),
            created_at_unix: now,
            updated_at_unix: now,
            target: target.to_owned(),
            resolution,
            channels: channels.to_vec(),
            seed,
            model_alias,
            active: None,
            candidates: Vec::new(),
            exports: Vec::new(),
            history: vec![HistoryEntry {
                at_unix: now,
                op: "project_create".to_owned(),
                detail: format!("target={target} resolution={resolution} channels={channels:?}"),
            }],
        };

        self.save(&manifest)?;
        Ok(manifest)
    }

    pub fn open(&self, id: &str) -> Result<ProjectManifest, ProjectError> {
        let path = self.dir(id)?.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ProjectError::NotFound(id.to_owned()),
            _ => ProjectError::Io { detail: format!("read {}: {e}", path.display()) },
        })?;
        serde_json::from_str(&text).map_err(|e| ProjectError::Manifest {
            detail: format!("parse {}: {e}", path.display()),
        })
    }

    pub fn save(&self, manifest: &ProjectManifest) -> Result<(), ProjectError> {
        let dir = self.dir(&manifest.id)?;
        std::fs::create_dir_all(&dir).map_err(|e| ProjectError::Io {
            detail: format!("create {}: {e}", dir.display()),
        })?;
        let path = dir.join(MANIFEST_FILE);
        let text = serde_json::to_string_pretty(manifest)
            .map_err(|e| ProjectError::Manifest { detail: e.to_string() })?;
        std::fs::write(&path, text).map_err(|e| ProjectError::Io {
            detail: format!("write {}: {e}", path.display()),
        })
    }

    /// 列出所有项目；坏清单跳过不报错，避免一个损坏项目拖垮整个列表。
    pub fn list(&self, limit: usize) -> Vec<ProjectManifest> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return out;
        };
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let manifest_path = entry.path().join(MANIFEST_FILE);
            if let Ok(text) = std::fs::read_to_string(&manifest_path) {
                if let Ok(manifest) = serde_json::from_str::<ProjectManifest>(&text) {
                    out.push(manifest);
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.updated_at_unix));
        out.truncate(limit);
        out
    }

    /// 定稿：把候选提升为主资产。复制而非移动，保证候选历史永远完整。
    pub fn accept(&self, manifest: &mut ProjectManifest, candidate_id: &str) -> Result<Asset, ProjectError> {
        let dir = self.dir(&manifest.id)?;
        let candidate = manifest
            .candidates
            .iter()
            .find(|c| c.id == candidate_id)
            .ok_or_else(|| ProjectError::CandidateNotFound(candidate_id.to_owned()))?
            .clone();

        let src = dir.join(&candidate.rel_path);
        if !src.is_file() {
            return Err(ProjectError::MissingFile(src.display().to_string()));
        }

        let file_name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{}.png", candidate.id));
        let dest_rel = format!("{DIR_ACTIVE}/{file_name}");
        let dest = dir.join(&dest_rel);

        std::fs::copy(&src, &dest).map_err(|e| ProjectError::Io {
            detail: format!("copy {} -> {}: {e}", src.display(), dest.display()),
        })?;

        let now = now_unix();
        let asset = Asset {
            id: candidate.id.clone(),
            rel_path: dest_rel,
            created_at_unix: now,
        };
        manifest.active = Some(asset.clone());
        manifest.updated_at_unix = now;
        manifest.history.push(HistoryEntry {
            at_unix: now,
            op: "accept_candidate".to_owned(),
            detail: format!("{candidate_id} -> {}", asset.rel_path),
        });
        self.save(manifest)?;
        Ok(asset)
    }

    /// 把一份新素材直接写成候选（矢量绘制、细节增强等本地产出走这里）。
    /// 文件名必须是不含路径分隔符的裸文件名；id 冲突时自动追加序号。
    pub fn write_candidate(
        &self,
        manifest: &mut ProjectManifest,
        file_name: &str,
        bytes: &[u8],
        source: &str,
        parent: Option<String>,
        note: Option<String>,
    ) -> Result<Candidate, ProjectError> {
        if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
            return Err(ProjectError::InvalidName(format!(
                "candidate file name `{file_name}` must not contain path separators"
            )));
        }

        let dir = self.dir(&manifest.id)?;
        let rel_path = format!("{DIR_CANDIDATES}/{file_name}");
        let path = dir.join(&rel_path);
        std::fs::write(&path, bytes).map_err(|e| ProjectError::Io {
            detail: format!("write {}: {e}", path.display()),
        })?;

        let stem = Path::new(file_name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "candidate".to_owned());

        let mut id = stem.clone();
        let mut suffix = 1;
        while manifest.candidates.iter().any(|c| c.id == id)
            || manifest.active.as_ref().map(|a| a.id == id).unwrap_or(false)
        {
            suffix += 1;
            id = format!("{stem}-{suffix}");
        }

        let now = now_unix();
        let candidate = Candidate {
            id: id.clone(),
            rel_path: rel_path.clone(),
            source: source.to_owned(),
            prompt: None,
            seed: None,
            parent,
            note,
            created_at_unix: now,
        };

        manifest.candidates.push(candidate.clone());
        manifest.updated_at_unix = now;
        manifest.history.push(HistoryEntry {
            at_unix: now,
            op: source.to_owned(),
            detail: format!("{id} -> {rel_path}"),
        });
        self.save(manifest)?;
        Ok(candidate)
    }

    /// 写一张中间层（抠图结果、贴花、花纹），不登记为候选。
    /// 返回相对项目根的路径，后续 place_overlays 直接引用它。
    pub fn write_layer(
        &self,
        manifest: &mut ProjectManifest,
        file_name: &str,
        bytes: &[u8],
        op: &str,
        note: &str,
    ) -> Result<String, ProjectError> {
        if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
            return Err(ProjectError::InvalidName(format!(
                "layer file name `{file_name}` must not contain path separators"
            )));
        }
        let dir = self.dir(&manifest.id)?;
        let rel = format!("{DIR_LAYERS}/{file_name}");
        let path = dir.join(&rel);
        std::fs::create_dir_all(dir.join(DIR_LAYERS)).map_err(|e| ProjectError::Io {
            detail: format!("create layers dir: {e}"),
        })?;
        std::fs::write(&path, bytes).map_err(|e| ProjectError::Io {
            detail: format!("write {}: {e}", path.display()),
        })?;

        let now = now_unix();
        manifest.updated_at_unix = now;
        manifest.history.push(HistoryEntry {
            at_unix: now,
            op: op.to_owned(),
            detail: format!("{rel} {note}"),
        });
        self.save(manifest)?;
        Ok(rel)
    }

    /// 把项目内的相对路径或外部绝对路径解析成可读文件路径。
    pub fn resolve_input(&self, project_id: &str, input: &str) -> Result<PathBuf, ProjectError> {
        let candidate = Path::new(input);
        if candidate.is_absolute() {
            return Ok(candidate.to_path_buf());
        }
        let dir = self.dir(project_id)?;
        let joined = dir.join(candidate);
        if joined.is_file() {
            return Ok(joined);
        }
        if candidate.is_file() {
            return Ok(candidate.to_path_buf());
        }
        Err(ProjectError::MissingFile(joined.display().to_string()))
    }

    /// 记录一个候选（由生成类工具在落盘后调用）。
    #[allow(dead_code)]
    pub fn add_candidate(
        &self,
        manifest: &mut ProjectManifest,
        candidate: Candidate,
    ) -> Result<(), ProjectError> {
        manifest.candidates.push(candidate);
        manifest.updated_at_unix = now_unix();
        self.save(manifest)
    }
}

pub fn validate_id(id: &str) -> Result<(), ProjectError> {
    if id.is_empty()
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(ProjectError::InvalidId(format!("`{id}` must match [a-z0-9-]+")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> ProjectStore {
        let root = std::env::temp_dir().join(format!(
            "texmcp-project-{tag}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        ProjectStore::new(root)
    }

    #[test]
    fn create_writes_layout_and_manifest() {
        let store = temp_store("create");
        let manifest = store
            .create(
                "Rusty Steel",
                "blender",
                1024,
                &["base_color".to_owned(), "normal".to_owned()],
                Some(42),
                Some("hq".to_owned()),
            )
            .unwrap();

        let dir = store.dir(&manifest.id).unwrap();
        assert!(dir.join(MANIFEST_FILE).is_file());
        for sub in [DIR_CANDIDATES, DIR_ACTIVE, DIR_DERIVED, DIR_EXPORT] {
            assert!(dir.join(sub).is_dir());
        }
        assert_eq!(manifest.resolution, 1024);
        assert!(!manifest.next_steps().is_empty());

        std::fs::remove_dir_all(store.root()).ok();
    }

    #[test]
    fn rejects_bad_inputs() {
        let store = temp_store("bad");
        assert!(store.create("", "blender", 1024, &["base_color".to_owned()], None, None).is_err());
        assert!(store.create("x", "photoshop", 1024, &["base_color".to_owned()], None, None).is_err());
        assert!(store.create("x", "blender", 1000, &["base_color".to_owned()], None, None).is_err());
        assert!(store.create("x", "blender", 1024, &["albedo".to_owned()], None, None).is_err());
        std::fs::remove_dir_all(store.root()).ok();
    }

    #[test]
    fn accept_promotes_candidate_and_keeps_history() {
        let store = temp_store("accept");
        let mut manifest = store
            .create("Tiles", "unity", 512, &["base_color".to_owned()], None, None)
            .unwrap();

        let dir = store.dir(&manifest.id).unwrap();
        let rel = format!("{DIR_CANDIDATES}/c1.png");
        std::fs::write(dir.join(&rel), b"not-really-a-png").unwrap();
        store
            .add_candidate(
                &mut manifest,
                Candidate {
                    id: "c1".to_owned(),
                    rel_path: rel,
                    source: "generation".to_owned(),
                    prompt: Some("brick".to_owned()),
                    seed: None,
                    parent: None,
                    note: None,
                    created_at_unix: now_unix(),
                },
            )
            .unwrap();

        let asset = store.accept(&mut manifest, "c1").unwrap();
        assert_eq!(asset.rel_path, "active/c1.png");
        assert!(dir.join("active/c1.png").is_file());
        assert!(dir.join("candidates/c1.png").is_file(), "candidate must survive accept");
        assert_eq!(manifest.history.last().unwrap().op, "accept_candidate");

        std::fs::remove_dir_all(store.root()).ok();
    }

    #[test]
    fn id_validation_blocks_traversal() {
        assert!(validate_id("../etc").is_err());
        assert!(validate_id("Upper").is_err());
        assert!(validate_id("good-id-123").is_ok());
    }

    #[test]
    fn list_skips_corrupt_manifests() {
        let store = temp_store("list");
        store.create("One", "blender", 256, &["base_color".to_owned()], None, None).unwrap();
        let junk = store.root().join("junk");
        std::fs::create_dir_all(&junk).unwrap();
        std::fs::write(junk.join(MANIFEST_FILE), "{not json").unwrap();

        let list = store.list(10);
        assert_eq!(list.len(), 1);
        std::fs::remove_dir_all(store.root()).ok();
    }
}
