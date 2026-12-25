use crate::mlt::norm_path;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const MAX_SCAN_DEPTH: usize = 8;
const MAX_ECPROJ_PEEK_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetCategory {
    Lut,
    Luma,
    Overlay,
    Sfx,
    Music,
    Motion,
    Lottie,
    Aep,
    Model,
    Font,
    Footage,
    Title,
    Preset,
}

impl AssetCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Lut => "lut",
            Self::Luma => "luma",
            Self::Overlay => "overlay",
            Self::Sfx => "sfx",
            Self::Music => "music",
            Self::Motion => "motion",
            Self::Lottie => "lottie",
            Self::Aep => "aep",
            Self::Model => "model",
            Self::Font => "font",
            Self::Footage => "footage",
            Self::Title => "title",
            Self::Preset => "preset",
        }
    }

    pub fn from_alias(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lut" | "luts" | "color_lut" | "color_luts" => Some(Self::Lut),
            "luma" | "lumas" | "wipe" | "wipes" => Some(Self::Luma),
            "overlay" | "overlays" => Some(Self::Overlay),
            "sfx" | "sound" | "sounds" | "audio" => Some(Self::Sfx),
            "music" | "tracks" | "soundtrack" => Some(Self::Music),
            "motion" | "motion_templates" | "template" | "templates" | "effectcraft" => {
                Some(Self::Motion)
            }
            "lottie" | "lotties" => Some(Self::Lottie),
            "aep" | "ae" | "after_effects" => Some(Self::Aep),
            "model" | "models" | "3d" | "3d_models" | "models3d" => Some(Self::Model),
            "font" | "fonts" => Some(Self::Font),
            "footage" | "video" | "videos" | "stock" | "image" | "images" | "broll" => {
                Some(Self::Footage)
            }
            "title" | "titles" => Some(Self::Title),
            "preset" | "presets" | "effect" | "effects" | "effect-templates" => Some(Self::Preset),
            _ => None,
        }
    }

    pub fn allowed_exts(&self) -> &'static [&'static str] {
        match self {
            Self::Lut => &["cube", "3dl"],
            Self::Luma => &["pgm", "png", "jpg", "jpeg"],
            Self::Overlay => &["mp4", "mov", "webm", "mkv", "png", "gif", "apng"],
            Self::Sfx => &["wav", "mp3", "flac", "ogg", "m4a", "aiff"],
            Self::Music => &["wav", "mp3", "flac", "ogg", "m4a", "opus"],
            Self::Motion => &["ecproj", "ecprojx", "ectemplate", "jsx"],
            Self::Lottie => &["json", "lottie"],
            Self::Aep => &["aep", "aepx"],
            Self::Model => &["glb", "gltf", "obj", "fbx", "stl", "usdz"],
            Self::Font => &["ttf", "otf", "woff2", "woff", "ttc"],
            Self::Footage => &[
                "mp4", "mov", "mkv", "webm", "png", "jpg", "jpeg", "webp", "exr", "svg", "psd",
                "ai", "pdf", "eps", "hdr",
            ],
            Self::Title => &["kdenlivetitle"],
            Self::Preset => &["json", "xml"],
        }
    }

    pub fn classify_by_ext(ext: &str) -> Option<Self> {
        match ext {
            "cube" | "3dl" => Some(Self::Lut),
            "pgm" => Some(Self::Luma),
            "ecproj" | "ecprojx" | "ectemplate" | "jsx" => Some(Self::Motion),
            "lottie" => Some(Self::Lottie),
            "aep" | "aepx" => Some(Self::Aep),
            "glb" | "gltf" | "obj" | "fbx" | "stl" | "usdz" => Some(Self::Model),
            "ttf" | "otf" | "woff2" | "woff" | "ttc" => Some(Self::Font),
            "kdenlivetitle" => Some(Self::Title),
            "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aiff" | "opus" => Some(Self::Sfx),
            "mp4" | "mov" | "mkv" | "webm" | "png" | "jpg" | "jpeg" | "webp" | "exr" | "svg"
            | "psd" | "ai" | "hdr" | "gif" => Some(Self::Footage),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetEntry {
    pub asset_ref: String,
    pub library_id: String,
    pub category: AssetCategory,
    pub name: String,
    pub file: String,
    pub rel_path: String,
    pub path: String,
    pub ext: String,
    pub size_bytes: u64,
    pub mtime_ms: u64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aspect_ratios: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default)]
    pub attribution_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PackLibraryManifest {
    #[serde(default)]
    default_category: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    items: HashMap<String, PackItemOverride>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PackItemOverride {
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    aspect_ratios: Vec<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    metadata: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct SidecarMeta {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    attribution_required: Option<bool>,
    #[serde(default)]
    metadata: Option<Value>,
}

fn should_skip_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with('.')
        || lower == "node_modules"
        || lower == "target"
        || lower.ends_with(".motion_cache")
        || lower.ends_with(".kdenlive.history")
        || lower == "resourceproviders"
        || lower == "knewstuff3"
        || lower == "profiles"
        || lower == "encodingprofiles"
        || lower == "export"
}

fn should_skip_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with('.')
        || lower.starts_with("..kdenlive_working_")
        || lower.ends_with(".lock")
        || lower.ends_with(".meta.json")
        || lower.ends_with(".tmp")
        || lower == "library.json"
        || lower == "catalog.json"
        || lower == "presets.json"
        || lower == "credits.json"
        || lower == "credits.md"
        || lower == "thumbs.db"
        || lower == "desktop.ini"
}

fn file_mtime_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn extract_auto_tags(rel_path: &str, cat: AssetCategory, extra_tags: &[String]) -> Vec<String> {
    let mut set = HashSet::new();
    let mut out = Vec::new();
    let mut add = |tok: &str| {
        let t = tok.trim().to_ascii_lowercase();
        if t.len() >= 2 && set.insert(t.clone()) {
            out.push(t);
        }
    };
    add(cat.as_str());
    for t in extra_tags {
        add(t);
    }
    for seg in rel_path.split(['/', '\\']) {
        let stem = Path::new(seg)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(seg);
        for tok in stem.split(|c: char| !c.is_ascii_alphanumeric()) {
            if tok.len() >= 2 && !tok.chars().all(|c| c.is_ascii_digit()) {
                add(tok);
            }
        }
    }
    out
}

fn load_pack_manifest(root: &Path) -> PackLibraryManifest {
    let p = root.join("library.json");
    if !p.is_file() {
        return PackLibraryManifest::default();
    }
    fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<PackLibraryManifest>(&s).ok())
        .unwrap_or_default()
}

fn load_motion_catalog_map(root: &Path) -> HashMap<String, Value> {
    let mut map = HashMap::new();
    let p = root.join("motion").join("catalog.json");
    if !p.is_file() {
        return map;
    }
    let Ok(raw) = fs::read_to_string(&p) else {
        return map;
    };
    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
        return map;
    };
    if let Some(arr) = doc.get("templates").and_then(Value::as_array) {
        for item in arr {
            if let Some(f) = item.get("file").and_then(Value::as_str) {
                map.insert(f.to_ascii_lowercase(), item.clone());
            }
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                map.insert(id.to_ascii_lowercase(), item.clone());
            }
        }
    }
    map
}

fn load_sidecar_meta(file_path: &Path) -> Option<SidecarMeta> {
    let fname = file_path.file_name()?.to_str()?;
    let sidecar = file_path.parent()?.join(format!("{fname}.meta.json"));
    if !sidecar.is_file() {
        return None;
    }
    let raw = fs::read_to_string(&sidecar).ok()?;
    serde_json::from_str::<SidecarMeta>(&raw).ok()
}

/// Fast JSON peek into `.ecproj` to extract comp dimensions, FPS, duration, and text layer names
/// without spawning `effectcraft-cli`.
fn peek_ecproj_metadata(path: &Path, size_bytes: u64) -> Option<Value> {
    if size_bytes == 0 || size_bytes > MAX_ECPROJ_PEEK_BYTES {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let doc: Value = serde_json::from_str(&raw).ok()?;
    let items = doc
        .get("project")
        .and_then(|p| p.get("items"))
        .or_else(|| doc.get("items"))
        .and_then(Value::as_array)?;
    for item in items {
        let is_comp = item
            .get("type")
            .and_then(Value::as_str)
            .map(|t| t.eq_ignore_ascii_case("comp") || t.eq_ignore_ascii_case("composition"))
            .unwrap_or(false)
            || (item.get("width").is_some() && item.get("height").is_some() && item.get("layers").is_some());
        if !is_comp {
            continue;
        }
        let width = item.get("width").and_then(Value::as_u64);
        let height = item.get("height").and_then(Value::as_u64);
        let fps = item
            .get("frameRate")
            .or_else(|| item.get("fps"))
            .and_then(Value::as_f64);
        let duration = item.get("duration").and_then(Value::as_f64);
        let text_layers: Vec<String> = item
            .get("layers")
            .and_then(Value::as_array)
            .map(|layers| {
                layers
                    .iter()
                    .filter(|l| {
                        l.get("type")
                            .and_then(Value::as_str)
                            .map(|t| t.eq_ignore_ascii_case("text"))
                            .unwrap_or(false)
                    })
                    .filter_map(|l| l.get("name").and_then(Value::as_str).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        return Some(json!({
            "width": width,
            "height": height,
            "fps": fps,
            "duration_s": duration,
            "text_layers": text_layers,
        }));
    }
    None
}

fn infer_category_from_rel_path(
    rel_path: &str,
    ext: &str,
    default_category: Option<AssetCategory>,
    manifest_default: Option<AssetCategory>,
) -> Option<AssetCategory> {
    // 1. Check first subfolder name
    let mut parts = rel_path.split(['/', '\\']);
    let first = parts.next().unwrap_or("");
    let has_subdir = parts.next().is_some();

    if has_subdir {
        if let Some(sub_cat) = AssetCategory::from_alias(first) {
            if sub_cat.allowed_exts().contains(&ext) {
                return Some(sub_cat);
            }
            // Also allow nested assets inside e.g. models/textures/foo.png only if explicitly footage?
            // Skip companion textures inside `models/` so they don't pollute Footage results.
            if sub_cat == AssetCategory::Model {
                return None;
            }
        }
    }

    // 2. If default_category is set for the library or manifest, respect it when ext matches
    if let Some(dc) = default_category.or(manifest_default) {
        if dc.allowed_exts().contains(&ext) {
            return Some(dc);
        }
    }

    // 3. Fallback to extension-based classification (skipping ambiguous .json/.xml unless in proper subfolder)
    if ext == "json" || ext == "xml" {
        return None;
    }
    AssetCategory::classify_by_ext(ext)
}

pub fn scan_library_root(
    library_id: &str,
    root: &Path,
    default_category: Option<&str>,
    lib_tags: &[String],
    previous_entries: &HashMap<String, AssetEntry>,
) -> Vec<AssetEntry> {
    if !root.is_dir() {
        return Vec::new();
    }

    let manifest = load_pack_manifest(root);
    let motion_catalog = load_motion_catalog_map(root);
    let default_cat = default_category.and_then(AssetCategory::from_alias);
    let manifest_default_cat = manifest
        .default_category
        .as_deref()
        .and_then(AssetCategory::from_alias);

    let mut base_tags = lib_tags.to_vec();
    base_tags.extend(manifest.tags.iter().cloned());

    let mut entries = Vec::new();
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    visited_dirs.insert(canonical_root);

    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        children.sort();
        for path in children {
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if path.is_dir() {
                if should_skip_dir(fname) {
                    continue;
                }
                let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if visited_dirs.insert(canon) {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !path.is_file() || should_skip_file(fname) {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext.is_empty() {
                continue;
            }

            let rel_path = path
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| fname.to_string());

            let item_override = manifest
                .items
                .get(&rel_path)
                .or_else(|| manifest.items.get(fname));

            let cat_opt = item_override
                .and_then(|o| o.category.as_deref())
                .and_then(AssetCategory::from_alias)
                .or_else(|| {
                    infer_category_from_rel_path(&rel_path, &ext, default_cat, manifest_default_cat)
                });
            let Some(category) = cat_opt else {
                continue;
            };

            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let size_bytes = meta.len();
            let mtime_ms = file_mtime_ms(&meta);
            let norm_abs = norm_path(&path);

            // Fast incremental cache hit when file unchanged and no sidecar change check needed
            if let Some(prev) = previous_entries.get(&norm_abs) {
                if prev.size_bytes == size_bytes
                    && prev.mtime_ms == mtime_ms
                    && prev.category == category
                    && prev.library_id == library_id
                {
                    entries.push(prev.clone());
                    continue;
                }
            }

            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(fname)
                .to_string();

            let mut tags = extract_auto_tags(&rel_path, category, &base_tags);
            let mut description = item_override.and_then(|o| o.description.clone());
            let mut aspect_ratios = item_override
                .map(|o| o.aspect_ratios.clone())
                .unwrap_or_default();
            let mut license = item_override
                .and_then(|o| o.license.clone())
                .or_else(|| manifest.license.clone());
            let mut author = item_override
                .and_then(|o| o.author.clone())
                .or_else(|| manifest.author.clone());
            let mut source_url = None;
            let mut provider = None;
            let mut attribution_required = false;
            let mut extra_meta = item_override.and_then(|o| o.metadata.clone());

            if let Some(ov) = item_override {
                for t in &ov.tags {
                    let tl = t.to_ascii_lowercase();
                    if !tags.contains(&tl) {
                        tags.push(tl);
                    }
                }
            }

            // Enrich from motion/catalog.json if present
            if category == AssetCategory::Motion {
                if let Some(cat_item) = motion_catalog
                    .get(&fname.to_ascii_lowercase())
                    .or_else(|| motion_catalog.get(&stem.to_ascii_lowercase()))
                {
                    if description.is_none() {
                        description = cat_item
                            .get("description")
                            .and_then(Value::as_str)
                            .map(String::from);
                    }
                    if aspect_ratios.is_empty() {
                        if let Some(arr) = cat_item.get("aspect_ratios").and_then(Value::as_array) {
                            aspect_ratios = arr
                                .iter()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect();
                        }
                    }
                    if let Some(arr) = cat_item.get("tags").and_then(Value::as_array) {
                        for t in arr.iter().filter_map(Value::as_str) {
                            let tl = t.to_ascii_lowercase();
                            if !tags.contains(&tl) {
                                tags.push(tl);
                            }
                        }
                    }
                    if extra_meta.is_none() {
                        extra_meta = Some(cat_item.clone());
                    }
                } else if ext == "ecproj" && extra_meta.is_none() {
                    extra_meta = peek_ecproj_metadata(&path, size_bytes);
                }
            }

            // Enrich from .meta.json sidecar (external provider downloads)
            if let Some(sc) = load_sidecar_meta(&path) {
                if sc.description.is_some() {
                    description = sc.description;
                }
                if sc.license.is_some() {
                    license = sc.license;
                }
                if sc.author.is_some() {
                    author = sc.author;
                }
                if sc.source_url.is_some() {
                    source_url = sc.source_url;
                }
                if sc.provider.is_some() {
                    provider = sc.provider;
                }
                if let Some(req) = sc.attribution_required {
                    attribution_required = req;
                }
                if sc.metadata.is_some() {
                    extra_meta = sc.metadata;
                }
                for t in sc.tags {
                    let tl = t.to_ascii_lowercase();
                    if !tags.contains(&tl) {
                        tags.push(tl);
                    }
                }
            }

            entries.push(AssetEntry {
                asset_ref: format!("{library_id}:{rel_path}"),
                library_id: library_id.to_string(),
                category,
                name: stem,
                file: fname.to_string(),
                rel_path,
                path: norm_abs,
                ext,
                size_bytes,
                mtime_ms,
                tags,
                description,
                aspect_ratios,
                license,
                author,
                source_url,
                provider,
                attribution_required,
                metadata: extra_meta,
            });
        }
    }

    entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    entries
}
