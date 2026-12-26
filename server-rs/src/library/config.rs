use crate::error::{AppError, AppResult};
use crate::mlt::norm_path;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserLibraryEntry {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub path: String,
    #[serde(default = "default_priority")]
    pub priority: i32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub read_only: bool,
    #[serde(default)]
    pub default_category: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

fn default_priority() -> i32 {
    100
}

fn default_true() -> bool {
    true
}

fn default_version() -> u32 {
    1
}

fn default_staging_mode() -> String {
    "auto".to_string()
}

fn default_max_cache_mb() -> u64 {
    2048
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderSourceConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvidersConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub download_dir: Option<String>,
    #[serde(default = "default_max_cache_mb")]
    pub max_cache_mb: u64,
    #[serde(default)]
    pub allow_non_commercial_default: bool,
    #[serde(default = "default_provider_sources")]
    pub sources: BTreeMap<String, ProviderSourceConfig>,
}

pub fn default_provider_sources() -> BTreeMap<String, ProviderSourceConfig> {
    let mut m = BTreeMap::new();
    for id in [
        "kde_store",
        "polyhaven",
        "ambientcg",
        "fontsource",
        "openverse",
        "noto_lottie",
        "pexels",
        "pixabay",
        "freesound",
    ] {
        m.insert(
            id.to_string(),
            ProviderSourceConfig {
                enabled: false,
                api_key_env: None,
            },
        );
    }
    m
}

impl Default for ProvidersConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            download_dir: None,
            max_cache_mb: default_max_cache_mb(),
            allow_non_commercial_default: false,
            sources: default_provider_sources(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_true")]
    pub auto_discover_native: bool,
    #[serde(default = "default_staging_mode")]
    pub staging_mode: String,
    #[serde(default)]
    pub libraries: Vec<UserLibraryEntry>,
    #[serde(default)]
    pub providers: ProvidersConfig,
}

impl Default for LibraryConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
            auto_discover_native: true,
            staging_mode: default_staging_mode(),
            libraries: Vec::new(),
            providers: ProvidersConfig::default(),
        }
    }
}

pub fn user_home_dir() -> PathBuf {
    if cfg!(windows) {
        if let Ok(p) = std::env::var("USERPROFILE") {
            if !p.trim().is_empty() {
                return PathBuf::from(p);
            }
        }
    }
    if let Ok(p) = std::env::var("HOME") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    std::env::temp_dir()
}

pub fn config_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("KDENLIVE_MCP_CONFIG_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    user_home_dir().join(".kdenlive-mcp")
}

pub fn libraries_config_path() -> PathBuf {
    config_dir().join("libraries.json")
}

pub fn index_cache_dir() -> PathBuf {
    config_dir().join("cache")
}

pub fn search_cache_dir() -> PathBuf {
    index_cache_dir().join("search")
}

pub fn resolved_download_dir(cfg: &LibraryConfig) -> PathBuf {
    if let Some(ref raw) = cfg.providers.download_dir {
        if !raw.trim().is_empty() {
            return PathBuf::from(raw);
        }
    }
    config_dir().join("downloads")
}

pub fn sanitize_library_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() || ch == '.' {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom-lib".to_string()
    } else {
        trimmed
    }
}

pub fn load_config() -> LibraryConfig {
    let path = libraries_config_path();
    if !path.is_file() {
        return LibraryConfig::default();
    }
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<LibraryConfig>(&raw) {
            Ok(mut cfg) => {
                for (k, v) in default_provider_sources() {
                    cfg.providers.sources.entry(k).or_insert(v);
                }
                cfg
            }
            Err(_) => LibraryConfig::default(),
        },
        Err(_) => LibraryConfig::default(),
    }
}

pub fn save_config(cfg: &LibraryConfig) -> AppResult<PathBuf> {
    let path = libraries_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(cfg)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, format!("{text}\n"))?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path).or_else(|_| {
        fs::write(&path, format!("{text}\n"))?;
        let _ = fs::remove_file(&tmp);
        Ok::<(), std::io::Error>(())
    })?;
    Ok(path)
}

/// Parses `KDENLIVE_LIBRARY_PATHS` (OS path-list: `;` on Windows, `:` on Unix).
/// Supports optional `id=path` prefix, e.g. `studio=D:\Assets;sfx=E:\Audio`.
pub fn parse_env_library_paths() -> Vec<UserLibraryEntry> {
    let mut out = Vec::new();
    let Some(raw_os) = std::env::var_os("KDENLIVE_LIBRARY_PATHS") else {
        return out;
    };
    for (idx, item) in std::env::split_paths(&raw_os).enumerate() {
        let s = item.to_string_lossy().trim().to_string();
        if s.is_empty() {
            continue;
        }
        // Only split `id=path` if the left side is a valid identifier (no path separators or `:`)
        let (id, path_str) = if let Some((lhs, rhs)) = s.split_once('=') {
            let lhs_clean = lhs.trim();
            let rhs_clean = rhs.trim();
            if !lhs_clean.is_empty()
                && !rhs_clean.is_empty()
                && !lhs_clean.contains('\\')
                && !lhs_clean.contains('/')
                && !lhs_clean.contains(':')
            {
                (sanitize_library_id(lhs_clean), rhs_clean.to_string())
            } else {
                (format!("env-{}", idx + 1), s)
            }
        } else {
            let derived = Path::new(&s)
                .file_name()
                .and_then(|n| n.to_str())
                .map(sanitize_library_id)
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| format!("env-{}", idx + 1));
            (format!("env-{derived}"), s)
        };

        let p = PathBuf::from(&path_str);
        if p.is_dir() {
            out.push(UserLibraryEntry {
                id: id.clone(),
                name: format!("Env ({id})"),
                path: norm_path(&p),
                priority: 150 - (idx as i32),
                enabled: true,
                read_only: true,
                default_category: None,
                categories: Vec::new(),
                tags: vec!["env".to_string()],
            });
        }
    }
    out
}

pub fn validate_new_library_path(raw: &str) -> AppResult<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::invalid_arg("Informe 'path' não vazio para a biblioteca."));
    }
    let p = PathBuf::from(trimmed);
    if !p.exists() {
        return Err(AppError::not_found(format!(
            "Diretório de biblioteca não encontrado: {}",
            norm_path(&p)
        )));
    }
    if !p.is_dir() {
        return Err(AppError::invalid_arg(format!(
            "O caminho informado não é um diretório: {}",
            norm_path(&p)
        )));
    }
    Ok(fs::canonicalize(&p).unwrap_or(p))
}
