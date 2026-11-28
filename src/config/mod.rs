//! 配置层：把用户手写的 TOML / 环境变量，收敛成一份已校验的运行时配置。
//!
//! 三条原则：
//! 1. 密钥只认环境变量优先，配置文件里的明文密钥仅作为本地调试兜底，且对外一律打码。
//! 2. 找不到配置文件不是错误 —— 用内置默认值启动，只是"没有生图后端"，工具会明确说缺什么。
//! 3. 配置错误在启动时就报，不要等 AI 调用工具时才炸。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CONFIG_FILE_NAME: &str = "texmcp.toml";
pub const ENV_CONFIG_PATH: &str = "TEXMCP_CONFIG";
pub const DEFAULT_API_KEY_ENV: &str = "TEXMCP_API_KEY";

#[derive(Debug)]
pub enum ConfigError {
    Io { path: PathBuf, source: std::io::Error },
    Parse { path: PathBuf, message: String },
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io { path, source } => {
                write!(f, "cannot read config {}: {source}", path.display())
            }
            ConfigError::Parse { path, message } => {
                write!(f, "invalid config {}: {message}", path.display())
            }
            ConfigError::Invalid(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// 配置文件原样结构（字段全部可选，缺省走默认）。
#[derive(Debug, Default, Deserialize)]
pub struct FileConfig {
    pub provider: Option<ProviderFile>,
    #[serde(default)]
    pub models: Vec<ModelEntry>,
    pub defaults: Option<Defaults>,
    pub limits: Option<Limits>,
    pub project: Option<ProjectSettings>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ProviderFile {
    #[serde(default)]
    pub kind: Option<String>,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub default_model: Option<String>,
    pub timeout_secs: Option<u64>,
}

/// 模型别名：AI 只记 `hq` / `fast`，真实模型名藏在这里。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ModelEntry {
    pub alias: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Defaults {
    #[serde(default = "default_resolution")]
    pub resolution: u32,
    #[serde(default = "default_maps")]
    pub maps: Vec<String>,
    #[serde(default = "default_output_dir")]
    pub output_dir: String,
    #[serde(default = "default_format")]
    pub format: String,
}

fn default_resolution() -> u32 {
    1024
}
fn default_maps() -> Vec<String> {
    vec!["base_color".to_owned()]
}
fn default_output_dir() -> String {
    "./output".to_owned()
}
fn default_format() -> String {
    "png".to_owned()
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            resolution: default_resolution(),
            maps: default_maps(),
            output_dir: default_output_dir(),
            format: default_format(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Limits {
    #[serde(default = "default_max_images")]
    pub max_images: u32,
    #[serde(default = "default_max_resolution")]
    pub max_resolution: u32,
}

fn default_max_images() -> u32 {
    4
}
fn default_max_resolution() -> u32 {
    4096
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_images: default_max_images(), max_resolution: default_max_resolution() }
    }
}

/// 项目工作区设置：所有材质项目落在 `root` 下，一个项目一个目录。
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProjectSettings {
    #[serde(default = "default_project_root")]
    pub root: String,
}

fn default_project_root() -> String {
    "./projects".to_owned()
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self { root: default_project_root() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    OpenAiCompatible,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProviderKind::OpenAiCompatible => "openai_compatible",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiKeySource {
    Environment,
    Literal,
    Missing,
}

impl ApiKeySource {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApiKeySource::Environment => "env",
            ApiKeySource::Literal => "literal",
            ApiKeySource::Missing => "missing",
        }
    }
}

/// 已解析、已校验的生图后端配置。
#[derive(Debug, Clone)]
pub struct ResolvedProvider {
    pub kind: ProviderKind,
    pub base_url: String,
    /// 真实密钥，只在内存里，永远不进日志。
    pub api_key: Option<String>,
    pub api_key_source: ApiKeySource,
    /// 密钥来自哪个环境变量（用于排障提示）。
    pub api_key_env: String,
    pub default_model: String,
    pub timeout: Duration,
}

impl ResolvedProvider {
    /// 用于日志/工具输出的脱敏视图。
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "kind": self.kind.as_str(),
            "base_url": self.base_url,
            "default_model": self.default_model,
            "api_key_source": self.api_key_source.as_str(),
            "api_key_env": self.api_key_env,
            "api_key_present": self.api_key.is_some(),
            "timeout_secs": self.timeout.as_secs(),
        })
    }
}

/// 运行时配置。
#[derive(Debug, Clone, Default)]
pub struct ResolvedConfig {
    pub provider: Option<ResolvedProvider>,
    pub models: Vec<ModelEntry>,
    pub defaults: Defaults,
    pub limits: Limits,
    pub project: ProjectSettings,
    pub source: Option<PathBuf>,
}

impl ResolvedConfig {
    /// 按别名解析模型名；找不到别名就当成真实模型名直传。
    pub fn resolve_model(&self, requested: Option<&str>) -> String {
        let requested = match requested {
            Some(name) if !name.trim().is_empty() => name.trim(),
            _ => {
                return self
                    .provider
                    .as_ref()
                    .map(|p| p.default_model.clone())
                    .unwrap_or_default()
            }
        };
        self.models
            .iter()
            .find(|m| m.alias == requested)
            .map(|m| m.model.clone())
            .unwrap_or_else(|| requested.to_owned())
    }

    pub fn to_redacted_json(&self) -> serde_json::Value {
        serde_json::json!({
            "source": self.source.as_ref().map(|p| p.display().to_string()),
            "provider": self.provider.as_ref().map(|p| p.summary()),
            "models": self.models,
            "defaults": self.defaults,
            "limits": self.limits,
            "project": self.project,
        })
    }

    /// 加载顺序：显式路径 → `TEXMCP_CONFIG` → 当前目录 → `~/.config/texmcp/`。
    /// 全都没有就用默认值，不报错。
    pub fn load(explicit: Option<&Path>) -> Result<Self, ConfigError> {
        let path = match explicit {
            Some(path) => Some(path.to_path_buf()),
            None => discover_path(),
        };

        let (file, source) = match path {
            Some(path) => {
                let text = std::fs::read_to_string(&path).map_err(|source| ConfigError::Io {
                    path: path.clone(),
                    source,
                })?;
                let parsed: FileConfig =
                    toml::from_str(&text).map_err(|e| ConfigError::Parse {
                        path: path.clone(),
                        message: e.to_string(),
                    })?;
                (parsed, Some(path))
            }
            None => (FileConfig::default(), None),
        };

        Self::from_file(file, source)
    }

    fn from_file(file: FileConfig, source: Option<PathBuf>) -> Result<Self, ConfigError> {
        let defaults = file.defaults.unwrap_or_default();
        let limits = file.limits.unwrap_or_default();
        let project = file.project.unwrap_or_default();

        if limits.max_images == 0 {
            return Err(ConfigError::Invalid("limits.max_images must be >= 1".to_owned()));
        }
        if !limits.max_resolution.is_power_of_two() {
            return Err(ConfigError::Invalid(format!(
                "limits.max_resolution must be a power of two, got {}",
                limits.max_resolution
            )));
        }
        if !defaults.resolution.is_power_of_two() {
            return Err(ConfigError::Invalid(format!(
                "defaults.resolution must be a power of two, got {}",
                defaults.resolution
            )));
        }

        let provider = match file.provider {
            None => None,
            Some(provider) => {
                let kind = match provider.kind.as_deref().unwrap_or("openai_compatible") {
                    "openai_compatible" => ProviderKind::OpenAiCompatible,
                    other => {
                        return Err(ConfigError::Invalid(format!(
                            "unsupported provider.kind `{other}`; only `openai_compatible` is implemented"
                        )))
                    }
                };

                // base_url 允许被环境变量覆盖，便于同一份配置在多机使用。
                let base_url = std::env::var("TEXMCP_BASE_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .or(provider.base_url)
                    .ok_or_else(|| {
                        ConfigError::Invalid("provider.base_url is required".to_owned())
                    })?;

                if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
                    return Err(ConfigError::Invalid(format!(
                        "provider.base_url must start with http:// or https://, got `{base_url}`"
                    )));
                }

                let api_key_env = provider
                    .api_key_env
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| DEFAULT_API_KEY_ENV.to_owned());

                // 环境变量优先；配置文件明文密钥只作兜底。
                let from_env = std::env::var(&api_key_env).ok().filter(|s| !s.trim().is_empty());
                let (api_key, api_key_source) = match (from_env, provider.api_key) {
                    (Some(key), _) => (Some(key), ApiKeySource::Environment),
                    (None, Some(key)) if !key.trim().is_empty() => {
                        (Some(key), ApiKeySource::Literal)
                    }
                    _ => (None, ApiKeySource::Missing),
                };

                let default_model = std::env::var("TEXMCP_MODEL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .or(provider.default_model)
                    .unwrap_or_else(|| "gpt-image-1".to_owned());

                Some(ResolvedProvider {
                    kind,
                    base_url: base_url.trim_end_matches('/').to_owned(),
                    api_key,
                    api_key_source,
                    api_key_env,
                    default_model,
                    timeout: Duration::from_secs(provider.timeout_secs.unwrap_or(120)),
                })
            }
        };

        Ok(Self { provider, models: file.models, defaults, limits, project, source })
    }
}

fn discover_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var(ENV_CONFIG_PATH) {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }

    let cwd = PathBuf::from(CONFIG_FILE_NAME);
    if cwd.is_file() {
        return Some(cwd);
    }

    if let Some(dir) = user_config_dir() {
        let user_config = dir.join(CONFIG_FILE_NAME);
        if user_config.is_file() {
            return Some(user_config);
        }
    }

    None
}

/// 用户级配置目录：
/// - Linux / macOS：`$HOME/.config/texmcp`
/// - Windows：`%APPDATA%\texmcp`
fn user_config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return Some(PathBuf::from(appdata).join("texmcp"));
        }
    }

    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config").join("texmcp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<ResolvedConfig, ConfigError> {
        let file: FileConfig = toml::from_str(text).expect("toml parses");
        ResolvedConfig::from_file(file, None)
    }

    #[test]
    fn missing_config_uses_defaults() {
        let config = ResolvedConfig::default();
        assert!(config.provider.is_none());
        assert_eq!(config.defaults.resolution, 1024);
        assert_eq!(config.limits.max_images, 4);
    }

    #[test]
    fn parses_provider_and_aliases() {
        let config = parse(
            r#"
            [provider]
            base_url = "https://example.test/v1/"
            api_key = "sk-test"
            api_key_env = "TEXMCP_TEST_UNSET_KEY"
            default_model = "gpt-image-1"

            [[models]]
            alias = "hq"
            model = "gpt-image-1"

            [[models]]
            alias = "fast"
            model = "dall-e-3"
            "#,
        )
        .unwrap();

        let provider = config.provider.as_ref().unwrap();
        assert_eq!(provider.base_url, "https://example.test/v1");
        assert_eq!(provider.api_key_source, ApiKeySource::Literal);
        assert_eq!(config.resolve_model(Some("fast")), "dall-e-3");
        assert_eq!(config.resolve_model(Some("unknown-model")), "unknown-model");
        assert_eq!(config.resolve_model(None), "gpt-image-1");
    }

    #[test]
    fn rejects_non_http_base_url() {
        let err = parse(
            r#"
            [provider]
            base_url = "example.test/v1"
            "#,
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
    }

    #[test]
    fn rejects_non_power_of_two_resolution() {
        let err = parse(
            r#"
            [defaults]
            resolution = 1000
            "#,
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
    }

    #[test]
    fn redacted_view_hides_secret() {
        let config = parse(
            r#"
            [provider]
            base_url = "https://example.test/v1"
            api_key = "sk-super-secret"
            "#,
        )
        .unwrap();
        let json = config.to_redacted_json().to_string();
        assert!(!json.contains("sk-super-secret"));
        assert!(json.contains("\"api_key_present\":true"));
    }
}
