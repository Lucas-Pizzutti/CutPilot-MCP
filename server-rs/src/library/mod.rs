pub mod config;
pub mod index;
pub mod local;
pub mod native_dirs;
pub mod providers;
pub mod staging;

use crate::effectcraft::list_builtin_effectcraft_templates;
use crate::effectcraft_lifecycle::NATIVE_TEXT_PRESETS;
use crate::effects::find_assets_dir;
use crate::error::{AppError, AppResult};
use crate::library::config::{
    libraries_config_path, load_config, parse_env_library_paths, resolved_download_dir,
    sanitize_library_id, save_config, validate_new_library_path, LibraryConfig, UserLibraryEntry,
};
use crate::library::index::{
    delete_cached_index, load_cached_index, now_ms, save_cached_index, search_entries, SearchQuery,
};
use crate::library::local::{scan_library_root, AssetCategory, AssetEntry};
use crate::library::native_dirs::discover_native_libraries;
use crate::library::staging::{diagnose_effectcraft_sandbox, stage_for_effectcraft};
use crate::mlt::norm_path;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

#[derive(Debug, Clone)]
pub struct ResolvedLibrary {
    pub id: String,
    pub name: String,
    pub kind: String, // "user" | "env" | "bundled" | "native" | "downloads"
    pub path: PathBuf,
    pub priority: i32,
    #[allow(dead_code)]
    pub enabled: bool,
    pub read_only: bool,
    pub default_category: Option<String>,
    pub tags: Vec<String>,
    pub scanned_at_ms: u64,
    pub entries: Vec<AssetEntry>,
}

#[derive(Default)]
struct RegistryState {
    initialized: bool,
    config_mtime_ms: u64,
    libraries: Vec<ResolvedLibrary>,
}

static REGISTRY: OnceLock<RwLock<RegistryState>> = OnceLock::new();

fn registry_lock() -> &'static RwLock<RegistryState> {
    REGISTRY.get_or_init(|| RwLock::new(RegistryState::default()))
}

fn config_file_mtime_ms() -> u64 {
    let p = libraries_config_path();
    fs::metadata(p)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn collect_library_definitions(cfg: &LibraryConfig, override_dir: Option<&str>) -> Vec<ResolvedLibrary> {
    let mut libs: Vec<ResolvedLibrary> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    let mut push_lib = |id: String,
                        name: String,
                        kind: &str,
                        path: PathBuf,
                        priority: i32,
                        enabled: bool,
                        read_only: bool,
                        default_category: Option<String>,
                        tags: Vec<String>| {
        if !enabled || !path.is_dir() {
            return;
        }
        let norm_p = norm_path(&path).to_lowercase();
        if !seen_paths.insert(norm_p) {
            return;
        }
        let mut final_id = sanitize_library_id(&id);
        let mut suffix = 2usize;
        while !seen_ids.insert(final_id.clone()) {
            final_id = format!("{}-{suffix}", sanitize_library_id(&id));
            suffix += 1;
        }
        libs.push(ResolvedLibrary {
            id: final_id,
            name,
            kind: kind.to_string(),
            path,
            priority,
            enabled,
            read_only,
            default_category,
            tags,
            scanned_at_ms: 0,
            entries: Vec::new(),
        });
    };

    // 1. Explicit per-call override_dir
    if let Some(raw) = override_dir.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_dir() {
            push_lib(
                "override".to_string(),
                "Override Assets Dir".to_string(),
                "override",
                p,
                300,
                true,
                true,
                None,
                vec!["override".to_string()],
            );
        }
    }

    // 2. KDENLIVE_LIBRARY_PATHS env var
    for env_lib in parse_env_library_paths() {
        push_lib(
            env_lib.id,
            env_lib.name,
            "env",
            PathBuf::from(env_lib.path),
            env_lib.priority,
            env_lib.enabled,
            env_lib.read_only,
            env_lib.default_category,
            env_lib.tags,
        );
    }

    // 3. User-configured libraries from ~/.kdenlive-mcp/libraries.json
    for ulib in &cfg.libraries {
        push_lib(
            ulib.id.clone(),
            if ulib.name.is_empty() {
                ulib.id.clone()
            } else {
                ulib.name.clone()
            },
            "user",
            PathBuf::from(&ulib.path),
            ulib.priority,
            ulib.enabled,
            ulib.read_only,
            ulib.default_category.clone(),
            ulib.tags.clone(),
        );
    }

    // 4. Downloads directory (external providers local cache) if it exists
    let dl_dir = resolved_download_dir(cfg);
    if dl_dir.is_dir() {
        push_lib(
            "downloads".to_string(),
            "External Downloads Cache".to_string(),
            "downloads",
            dl_dir,
            80,
            true,
            false,
            None,
            vec!["external".to_string(), "downloads".to_string()],
        );
    }

    // 5. Bundled plugin assets/ (and KDENLIVE_MCP_ASSETS)
    if let Some(bundled) = find_assets_dir(None) {
        push_lib(
            "bundled".to_string(),
            "Kdenlive-MCP Bundled Assets".to_string(),
            "bundled",
            bundled,
            60,
            true,
            true,
            None,
            vec!["bundled".to_string()],
        );
    }

    // 6. Auto-discovered native Kdenlive & EffectCraft folders
    if cfg.auto_discover_native {
        for nat in discover_native_libraries() {
            push_lib(
                nat.id,
                nat.name,
                "native",
                nat.path,
                nat.priority,
                true,
                true,
                nat.default_category,
                nat.tags,
            );
        }
    }

    libs.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
    libs
}

fn scan_all_libraries(cfg: &LibraryConfig, override_dir: Option<&str>, force_full: bool) -> Vec<ResolvedLibrary> {
    let mut libs = collect_library_definitions(cfg, override_dir);
    for lib in &mut libs {
        let root_str = norm_path(&lib.path);
        let prev = if force_full {
            HashMap::new()
        } else {
            load_cached_index(&lib.id, &root_str)
        };
        let entries = scan_library_root(
            &lib.id,
            &lib.path,
            lib.default_category.as_deref(),
            &lib.tags,
            &prev,
        );
        save_cached_index(&lib.id, &root_str, &entries);
        lib.entries = entries;
        lib.scanned_at_ms = now_ms();
    }
    libs
}

pub fn invalidate_registry() {
    if let Ok(mut guard) = registry_lock().write() {
        guard.initialized = false;
        guard.libraries.clear();
    }
}

fn ensure_registry_loaded(refresh: bool) -> Vec<ResolvedLibrary> {
    let cur_mtime = config_file_mtime_ms();
    if !refresh {
        if let Ok(guard) = registry_lock().read() {
            if guard.initialized && guard.config_mtime_ms == cur_mtime {
                return guard.libraries.clone();
            }
        }
    }
    let cfg = load_config();
    let libs = scan_all_libraries(&cfg, None, refresh);
    if let Ok(mut guard) = registry_lock().write() {
        guard.initialized = true;
        guard.config_mtime_ms = cur_mtime;
        guard.libraries = libs.clone();
    }
    libs
}

pub fn get_libraries(override_dir: Option<&str>, refresh: bool) -> Vec<ResolvedLibrary> {
    if let Some(dir) = override_dir.filter(|s| !s.trim().is_empty()) {
        let cfg = load_config();
        return scan_all_libraries(&cfg, Some(dir), refresh);
    }
    ensure_registry_loaded(refresh)
}

/// Resolves an asset by direct file path, `<lib_id>:<name_or_rel_path>`, or case-insensitive
/// stem/filename across all enabled libraries ordered by priority.
pub fn resolve_asset_across_libraries(
    sub_dir: &str,
    name_or_path: &str,
    allowed_exts: &[&str],
    override_dir: Option<&str>,
) -> AppResult<PathBuf> {
    let direct = PathBuf::from(name_or_path);
    if direct.is_file() {
        return Ok(direct);
    }

    // Optional qualified `<lib_id>:<needle>` syntax (avoid Windows drive letters like `C:\...`)
    let (target_lib, raw_needle) = if let Some((lhs, rhs)) = name_or_path.split_once(':') {
        if lhs.len() > 1 && !lhs.contains('\\') && !lhs.contains('/') {
            (Some(lhs.trim().to_ascii_lowercase()), rhs.trim())
        } else {
            (None, name_or_path.trim())
        }
    } else {
        (None, name_or_path.trim())
    };

    let needle_lower = raw_needle.to_ascii_lowercase();
    let needle_stem = Path::new(&needle_lower)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&needle_lower)
        .to_string();
    let wanted_cat = AssetCategory::from_alias(sub_dir);

    let libs = get_libraries(override_dir, false);
    for lib in &libs {
        if let Some(ref tl) = target_lib {
            if lib.id.to_ascii_lowercase() != *tl {
                continue;
            }
        }
        // Direct relative check `<lib>/<sub_dir>/<raw_needle>` or `<lib>/<raw_needle>`
        for cand in [lib.path.join(sub_dir).join(raw_needle), lib.path.join(raw_needle)] {
            if cand.is_file() {
                return Ok(cand);
            }
        }

        // Indexed recursive match
        for entry in &lib.entries {
            if let Some(cat) = wanted_cat {
                if entry.category != cat {
                    continue;
                }
            }
            if !allowed_exts.is_empty() && !allowed_exts.contains(&entry.ext.as_str()) {
                continue;
            }
            let rel_l = entry.rel_path.to_ascii_lowercase();
            let file_l = entry.file.to_ascii_lowercase();
            let name_l = entry.name.to_ascii_lowercase();
            if rel_l == needle_lower
                || file_l == needle_lower
                || name_l == needle_lower
                || name_l == needle_stem
            {
                let p = PathBuf::from(&entry.path);
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }

    // If not found in cached index, try one fresh refresh in case the user just dropped a file on disk
    let fresh_libs = get_libraries(override_dir, true);
    for lib in &fresh_libs {
        if let Some(ref tl) = target_lib {
            if lib.id.to_ascii_lowercase() != *tl {
                continue;
            }
        }
        for entry in &lib.entries {
            if let Some(cat) = wanted_cat {
                if entry.category != cat {
                    continue;
                }
            }
            if !allowed_exts.is_empty() && !allowed_exts.contains(&entry.ext.as_str()) {
                continue;
            }
            let rel_l = entry.rel_path.to_ascii_lowercase();
            let file_l = entry.file.to_ascii_lowercase();
            let name_l = entry.name.to_ascii_lowercase();
            if rel_l == needle_lower
                || file_l == needle_lower
                || name_l == needle_lower
                || name_l == needle_stem
            {
                let p = PathBuf::from(&entry.path);
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }

    Err(AppError::not_found(format!(
        "Asset '{name_or_path}' não encontrado na categoria '{sub_dir}' entre {} biblioteca(s) ativa(s).",
        fresh_libs.len()
    ))
    .with_hint("Use kdenlive_search_library ou kdenlive_list_libraries para verificar os assets disponíveis."))
}

pub fn load_merged_presets_json(override_dir: Option<&str>) -> AppResult<(PathBuf, Value)> {
    let libs = get_libraries(override_dir, false);
    let mut merged = Map::new();
    let mut primary_path: Option<PathBuf> = None;

    // Iterate lowest priority -> highest priority so higher-priority libraries override keys
    for lib in libs.iter().rev() {
        let p = lib.path.join("presets.json");
        if !p.is_file() {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = val.get("presets").and_then(Value::as_object) {
                    for (k, v) in obj {
                        merged.insert(k.clone(), v.clone());
                    }
                    primary_path = Some(p);
                }
            }
        }
    }

    let Some(path) = primary_path else {
        return Err(AppError::not_found(
            "presets.json não encontrado em nenhuma biblioteca ativa (defina KDENLIVE_MCP_ASSETS ou passe assets_dir).",
        ));
    };

    Ok((
        path,
        json!({
            "version": "1.0",
            "presets": merged,
        }),
    ))
}

fn entry_to_legacy_asset_json(e: &AssetEntry) -> Value {
    json!({
        "name": e.name,
        "file": e.file,
        "ext": e.ext,
        "path": e.path,
        "size_bytes": e.size_bytes,
        "library_id": e.library_id,
        "asset_ref": e.asset_ref,
        "rel_path": e.rel_path,
    })
}

pub fn list_assets_unified(override_dir: Option<&str>) -> AppResult<Value> {
    let libs = get_libraries(override_dir, false);
    if libs.is_empty() {
        return Err(AppError::not_found(
            "Nenhuma pasta de assets/biblioteca encontrada. Configure ~/.kdenlive-mcp/libraries.json ou KDENLIVE_MCP_ASSETS.",
        ));
    }

    let mut by_cat: HashMap<AssetCategory, Vec<Value>> = HashMap::new();
    let mut lib_summaries = Vec::new();
    for lib in &libs {
        lib_summaries.push(json!({
            "id": lib.id,
            "name": lib.name,
            "kind": lib.kind,
            "path": norm_path(&lib.path),
            "priority": lib.priority,
            "asset_count": lib.entries.len(),
        }));
        for e in &lib.entries {
            by_cat
                .entry(e.category)
                .or_default()
                .push(entry_to_legacy_asset_json(e));
        }
    }

    let luts = by_cat.remove(&AssetCategory::Lut).unwrap_or_default();
    let overlays = by_cat.remove(&AssetCategory::Overlay).unwrap_or_default();
    let lumas = by_cat.remove(&AssetCategory::Luma).unwrap_or_default();
    let sfx = by_cat.remove(&AssetCategory::Sfx).unwrap_or_default();
    let music = by_cat.remove(&AssetCategory::Music).unwrap_or_default();
    let motion_templates = by_cat.remove(&AssetCategory::Motion).unwrap_or_default();
    let models = by_cat.remove(&AssetCategory::Model).unwrap_or_default();
    let lottie = by_cat.remove(&AssetCategory::Lottie).unwrap_or_default();
    let aep = by_cat.remove(&AssetCategory::Aep).unwrap_or_default();
    let fonts = by_cat.remove(&AssetCategory::Font).unwrap_or_default();
    let footage = by_cat.remove(&AssetCategory::Footage).unwrap_or_default();
    let titles = by_cat.remove(&AssetCategory::Title).unwrap_or_default();

    let mut presets_summary = Vec::new();
    if let Ok((_, val)) = load_merged_presets_json(override_dir) {
        if let Some(map) = val.get("presets").and_then(Value::as_object) {
            for (name, def) in map {
                let filters: Vec<&str> = def
                    .get("filters")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|f| f.get("mlt_service").and_then(Value::as_str))
                            .collect()
                    })
                    .unwrap_or_default();
                presets_summary.push(json!({
                    "name": name,
                    "category": def.get("category"),
                    "description": def.get("description"),
                    "filter_count": filters.len(),
                    "filters": filters,
                }));
            }
        }
    }

    let primary_dir = find_assets_dir(override_dir)
        .map(|p| norm_path(&p))
        .unwrap_or_else(|| norm_path(&libs[0].path));

    Ok(json!({
        "assets_dir": primary_dir,
        "libraries": lib_summaries,
        "counts": {
            "presets": presets_summary.len(),
            "luts": luts.len(),
            "overlays": overlays.len(),
            "lumas": lumas.len(),
            "sfx": sfx.len(),
            "music": music.len(),
            "motion_templates": motion_templates.len(),
            "models": models.len(),
            "lottie": lottie.len(),
            "aep": aep.len(),
            "fonts": fonts.len(),
            "footage": footage.len(),
            "titles": titles.len(),
        },
        "presets": presets_summary,
        "luts": luts,
        "overlays": overlays,
        "lumas": lumas,
        "sfx": sfx,
        "music": music,
        "motion_templates": motion_templates,
        "models": models,
        "lottie": lottie,
        "aep": aep,
        "fonts": fonts,
        "footage": footage,
        "titles": titles,
    }))
}

pub fn motion_catalog_unified() -> Value {
    let libs = get_libraries(None, false);
    let mut catalog_templates: Vec<Value> = Vec::new();
    let mut catalog_meta: Value = Value::Null;
    let mut local_templates: Vec<Value> = Vec::new();
    let mut seen_cat_ids: HashSet<String> = HashSet::new();

    for lib in &libs {
        let cat_path = lib.path.join("motion").join("catalog.json");
        if cat_path.is_file() {
            if let Ok(raw) = fs::read_to_string(&cat_path) {
                if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
                    if catalog_meta.is_null() {
                        catalog_meta = doc.clone();
                    }
                    if let Some(arr) = doc.get("templates").and_then(Value::as_array) {
                        for item in arr {
                            let id = item
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let key = format!("{}:{}", lib.id, id);
                            if seen_cat_ids.insert(key) {
                                let mut obj = item.clone();
                                if let Some(m) = obj.as_object_mut() {
                                    m.insert("library_id".to_string(), json!(lib.id));
                                }
                                catalog_templates.push(obj);
                            }
                        }
                    }
                }
            }
        }
        for e in &lib.entries {
            if e.category == AssetCategory::Motion {
                local_templates.push(json!({
                    "name": e.name,
                    "file": e.file,
                    "ext": e.ext,
                    "path": e.path,
                    "size_bytes": e.size_bytes,
                    "library_id": e.library_id,
                    "asset_ref": e.asset_ref,
                }));
            }
        }
    }

    if let Some(m) = catalog_meta.as_object_mut() {
        m.insert("templates".to_string(), Value::Array(catalog_templates));
    }

    let builtin_templates = list_builtin_effectcraft_templates();
    let text_presets: Vec<Value> = NATIVE_TEXT_PRESETS
        .iter()
        .map(|(id, name, desc)| json!({ "id": id, "name": name, "description": desc }))
        .collect();

    let dir_opt = find_assets_dir(None).map(|d| norm_path(&d.join("motion")));

    json!({
        "motion_assets_dir": dir_opt,
        "catalog": catalog_meta,
        "local_templates": local_templates,
        "builtin_templates": builtin_templates,
        "text_presets": text_presets,
        "counts": {
            "local_templates": local_templates.len(),
            "builtin_templates": builtin_templates.len(),
            "text_presets": text_presets.len(),
        }
    })
}

// ---------------------------------------------------------------------------
// MCP Tool Handlers
// ---------------------------------------------------------------------------

pub fn tool_add_library(args: &Value) -> AppResult<Value> {
    let raw_path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::invalid_arg("Parâmetro obrigatório ausente: 'path'"))?;
    let canon = validate_new_library_path(raw_path)?;
    let norm_p = norm_path(&canon);

    let derived_id = canon
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("custom-lib");
    let id = sanitize_library_id(
        args.get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(derived_id),
    );
    if matches!(id.as_str(), "bundled" | "override" | "downloads") {
        return Err(AppError::invalid_arg(format!(
            "ID reservado '{id}'. Escolha outro identificador para sua biblioteca."
        )));
    }
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&id)
        .to_string();
    let priority = args.get("priority").and_then(Value::as_i64).unwrap_or(100) as i32;
    let read_only = args
        .get("read_only")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let default_category = args
        .get("default_category")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(String::from);
    if let Some(ref dc) = default_category {
        if AssetCategory::from_alias(dc).is_none() {
            return Err(AppError::invalid_arg(format!(
                "default_category inválida: '{dc}'. Use: lut, luma, overlay, sfx, music, motion, lottie, aep, model, font, footage, title, preset."
            )));
        }
    }
    let tags: Vec<String> = args
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let mut cfg = load_config();
    let entry = UserLibraryEntry {
        id: id.clone(),
        name: name.clone(),
        path: norm_p.clone(),
        priority,
        enabled: true,
        read_only,
        default_category: default_category.clone(),
        categories: Vec::new(),
        tags: tags.clone(),
    };
    let replaced = if let Some(existing) = cfg.libraries.iter_mut().find(|l| l.id == id) {
        *existing = entry;
        true
    } else {
        cfg.libraries.push(entry);
        false
    };
    let cfg_path = save_config(&cfg)?;
    invalidate_registry();

    let libs = get_libraries(None, true);
    let (asset_count, counts_by_cat) = libs
        .iter()
        .find(|l| l.id == id)
        .map(|l| {
            let mut map: BTreeMap<String, usize> = BTreeMap::new();
            for e in &l.entries {
                *map.entry(e.category.as_str().to_string()).or_default() += 1;
            }
            (l.entries.len(), map)
        })
        .unwrap_or_default();

    Ok(json!({
        "status": if replaced { "library_updated" } else { "library_added" },
        "id": id,
        "name": name,
        "path": norm_p,
        "priority": priority,
        "read_only": read_only,
        "default_category": default_category,
        "config_path": norm_path(&cfg_path),
        "asset_count": asset_count,
        "counts_by_category": counts_by_cat,
        "sandbox": diagnose_effectcraft_sandbox(&canon),
    }))
}

pub fn tool_remove_library(args: &Value) -> AppResult<Value> {
    let raw_id = args
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::invalid_arg("Parâmetro obrigatório ausente: 'id'"))?;
    let id = sanitize_library_id(raw_id);
    let delete_cache = args
        .get("delete_cache")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let mut cfg = load_config();
    let before = cfg.libraries.len();
    cfg.libraries.retain(|l| l.id != id);
    if cfg.libraries.len() == before {
        return Err(AppError::not_found(format!(
            "Biblioteca do usuário '{id}' não encontrada em {}.",
            norm_path(&libraries_config_path())
        )));
    }
    let cfg_path = save_config(&cfg)?;
    if delete_cache {
        delete_cached_index(&id);
    }
    invalidate_registry();

    Ok(json!({
        "status": "library_removed",
        "id": id,
        "config_path": norm_path(&cfg_path),
        "cache_deleted": delete_cache,
        "note": "Os arquivos locais do usuário no disco não foram alterados.",
    }))
}

pub fn tool_list_libraries(args: &Value) -> AppResult<Value> {
    let refresh = args
        .get("refresh")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cfg = load_config();
    let libs = get_libraries(None, refresh);

    let mut total_assets = 0usize;
    let mut lib_list = Vec::new();
    for lib in &libs {
        let mut by_cat: BTreeMap<String, usize> = BTreeMap::new();
        for e in &lib.entries {
            *by_cat.entry(e.category.as_str().to_string()).or_default() += 1;
        }
        total_assets += lib.entries.len();
        lib_list.push(json!({
            "id": lib.id,
            "name": lib.name,
            "kind": lib.kind,
            "path": norm_path(&lib.path),
            "priority": lib.priority,
            "read_only": lib.read_only,
            "default_category": lib.default_category,
            "tags": lib.tags,
            "asset_count": lib.entries.len(),
            "counts_by_category": by_cat,
            "scanned_at_ms": lib.scanned_at_ms,
            "sandbox": diagnose_effectcraft_sandbox(&lib.path),
        }));
    }

    Ok(json!({
        "config_path": norm_path(&libraries_config_path()),
        "config_exists": libraries_config_path().is_file(),
        "auto_discover_native": cfg.auto_discover_native,
        "library_count": lib_list.len(),
        "total_assets": total_assets,
        "libraries": lib_list,
        "external_providers": providers::providers_status_json(&cfg),
    }))
}

pub fn tool_search_library(args: &Value) -> AppResult<Value> {
    let refresh = args
        .get("refresh")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let category = match args.get("category").and_then(Value::as_str) {
        Some(raw) if !raw.trim().is_empty() && !raw.eq_ignore_ascii_case("all") => {
            Some(AssetCategory::from_alias(raw).ok_or_else(|| {
                AppError::invalid_arg(format!(
                    "Categoria inválida '{raw}'. Use: all, lut, luma, overlay, sfx, music, motion, lottie, aep, model, font, footage, title, preset."
                ))
            })?)
        }
        _ => None,
    };

    let tags: Vec<String> = args
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let query = SearchQuery {
        query: args.get("query").and_then(Value::as_str).map(String::from),
        category,
        library: args.get("library").and_then(Value::as_str).map(String::from),
        tags,
        ext: args.get("ext").and_then(Value::as_str).map(String::from),
        aspect_ratio: args
            .get("aspect_ratio")
            .and_then(Value::as_str)
            .map(String::from),
        limit: args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize,
        offset: args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
    };

    let libs = get_libraries(None, refresh);
    let mut all_entries: Vec<AssetEntry> = Vec::new();
    let mut priorities: HashMap<String, i32> = HashMap::new();
    for lib in libs {
        priorities.insert(lib.id.clone(), lib.priority);
        all_entries.extend(lib.entries);
    }

    let res = search_entries(&all_entries, &priorities, &query);
    Ok(serde_json::to_value(res)?)
}

pub fn tool_sync_library(args: &Value) -> AppResult<Value> {
    let target_lib = args
        .get("library")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(sanitize_library_id);
    let deep_probe = args
        .get("deep_probe")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    invalidate_registry();
    let libs = get_libraries(None, true);
    let mut synced = Vec::new();
    for lib in &libs {
        if let Some(ref tl) = target_lib {
            if lib.id != *tl {
                continue;
            }
        }
        synced.push(json!({
            "id": lib.id,
            "path": norm_path(&lib.path),
            "asset_count": lib.entries.len(),
            "scanned_at_ms": lib.scanned_at_ms,
        }));
    }
    if let Some(ref tl) = target_lib {
        if synced.is_empty() {
            return Err(AppError::not_found(format!(
                "Biblioteca '{tl}' não encontrada entre as bibliotecas ativas."
            )));
        }
    }

    Ok(json!({
        "status": "libraries_synced",
        "deep_probe": deep_probe,
        "synced_count": synced.len(),
        "libraries": synced,
    }))
}

pub fn tool_stage_asset(args: &Value) -> AppResult<Value> {
    let raw_asset = args
        .get("asset")
        .or_else(|| args.get("asset_path"))
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::invalid_arg("Informe 'asset' (caminho ou '<lib_id>:<nome>')."))?;
    let target = args
        .get("project_path")
        .or_else(|| args.get("target_dir"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            AppError::invalid_arg("Informe 'project_path' (.kdenlive) ou 'target_dir'.")
        })?;
    let persistent = args
        .get("persistent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let category = args.get("category").and_then(Value::as_str).unwrap_or("");

    let asset_path = resolve_asset_across_libraries(category, raw_asset, &[], None)?;
    stage_for_effectcraft(&asset_path, Path::new(target), persistent)
}

pub fn libraries_resource_json() -> Value {
    tool_list_libraries(&json!({})).unwrap_or_else(|e| json!({ "error": e.message }))
}

pub fn environment_libraries_summary() -> Value {
    let cfg = load_config();
    let libs = get_libraries(None, false);
    let total_assets: usize = libs.iter().map(|l| l.entries.len()).sum();
    let external_needs_staging: Vec<String> = libs
        .iter()
        .filter(|l| {
            diagnose_effectcraft_sandbox(&l.path)
                .get("needs_staging_for_effectcraft_mcp")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .map(|l| l.id.clone())
        .collect();

    json!({
        "config_path": norm_path(&libraries_config_path()),
        "active_libraries": libs.len(),
        "total_indexed_assets": total_assets,
        "external_providers_compiled": cfg!(feature = "external-providers"),
        "external_providers_enabled": cfg.providers.enabled,
        "libraries_needing_effectcraft_staging": external_needs_staging,
    })
}

pub fn library_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "kdenlive_add_library",
            "description": "Registra uma pasta local de assets (LUTs, lumas, overlays, SFX, música, templates EffectCraft, Lottie, AEP, modelos 3D, fontes, footage, títulos) em ~/.kdenlive-mcp/libraries.json, indexa imediatamente e verifica acessibilidade no sandbox do EffectCraft.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Caminho absoluto do diretório local da biblioteca." },
                    "id": { "type": "string", "description": "Identificador curto opcional (ex.: 'studio-main', 'models-3d'). Derivado do nome da pasta se omitido." },
                    "name": { "type": "string", "description": "Nome amigável da biblioteca." },
                    "priority": { "type": "integer", "default": 100, "description": "Prioridade na resolução de nomes ambíguos (maior vence; bundled = 60)." },
                    "read_only": { "type": "boolean", "default": true, "description": "Se true (padrão), impede escritas/downloads dentro desta pasta." },
                    "default_category": {
                        "type": "string",
                        "enum": ["lut", "luma", "overlay", "sfx", "music", "motion", "lottie", "aep", "model", "font", "footage", "title", "preset"],
                        "description": "Categoria padrão para arquivos colocados diretamente na raiz da pasta."
                    },
                    "tags": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "kdenlive_remove_library",
            "description": "Remove uma biblioteca local registrada em ~/.kdenlive-mcp/libraries.json (nunca apaga os arquivos do usuário no disco).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "ID da biblioteca registrada." },
                    "delete_cache": { "type": "boolean", "default": true }
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "kdenlive_list_libraries",
            "description": "Lista todas as bibliotecas ativas (usuário, KDENLIVE_LIBRARY_PATHS, downloads externos, bundled e pastas nativas do Kdenlive/EffectCraft) com contagem por categoria, diagnóstico do sandbox EffectCraft e status dos provedores externos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "refresh": { "type": "boolean", "default": false }
                }
            }
        }),
        json!({
            "name": "kdenlive_search_library",
            "description": "Busca rápida e paginada em todas as bibliotecas locais ativas por texto, categoria (model, motion, lottie, aep, lut, luma, overlay, sfx, music, font, footage, title, preset), biblioteca, tags, extensão ou proporção.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "category": {
                        "type": "string",
                        "enum": ["all", "lut", "luma", "overlay", "sfx", "music", "motion", "lottie", "aep", "model", "font", "footage", "title", "preset"],
                        "default": "all"
                    },
                    "library": { "type": "string", "description": "Filtra por ID específico de biblioteca (ex.: 'bundled', 'studio-main')." },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "ext": { "type": "string", "description": "Filtra por extensão (ex.: 'glb', 'cube', 'wav', 'ectemplate')." },
                    "aspect_ratio": { "type": "string", "description": "Filtra por proporção (ex.: '16:9', '9:16')." },
                    "limit": { "type": "integer", "default": 50, "minimum": 1, "maximum": 500 },
                    "offset": { "type": "integer", "default": 0, "minimum": 0 },
                    "refresh": { "type": "boolean", "default": false }
                }
            }
        }),
        json!({
            "name": "kdenlive_sync_library",
            "description": "Reindexa uma ou todas as bibliotecas locais atualizando o cache incremental em ~/.kdenlive-mcp/cache/.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "library": { "type": "string", "description": "ID opcional de uma biblioteca específica; omite para reindexar todas." },
                    "deep_probe": { "type": "boolean", "default": false }
                }
            }
        }),
        json!({
            "name": "kdenlive_stage_asset",
            "description": "Faz staging seguro (hardlink no mesmo volume ou cópia deduplicada por hash, preservando texturas/buffers de .gltf) de um asset externo para dentro do diretório do projeto, permitindo acesso pelo servidor MCP sandboxed do EffectCraft.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset": { "type": "string", "description": "Caminho absoluto, nome ou referência qualificada '<lib_id>:<caminho>'." },
                    "project_path": { "type": "string", "description": "Caminho do .kdenlive alvo (staging em .<projeto>.motion_cache/staged/ ou imports/)." },
                    "target_dir": { "type": "string", "description": "Diretório alternativo de destino caso não passe project_path." },
                    "category": { "type": "string", "description": "Categoria opcional para desambiguar a busca por nome." },
                    "persistent": { "type": "boolean", "default": false, "description": "Se true, salva em <projeto>/imports/ em vez do cache temporário." }
                },
                "required": ["asset"]
            }
        }),
        json!({
            "name": "kdenlive_fetch_asset",
            "description": "Busca ou baixa assets de provedores externos OFICIAIS e OPCIONAIS (desligados por padrão; requer opt-in em ~/.kdenlive-mcp/libraries.json). Onda 1 zero-auth: kde_store, polyhaven, ambientcg, fontsource, openverse, noto_lottie. BYOK: pexels (photo/video), pixabay (video ou sfx com PIXABAY_AUDIO_CATALOG), freesound (prévias SFX). Repita category no download. Salva cache local + sidecar .meta.json de licença/créditos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": {
                        "type": "string",
                        "enum": ["kde_store", "polyhaven", "ambientcg", "fontsource", "openverse", "noto_lottie", "pexels", "pixabay", "freesound"]
                    },
                    "action": { "type": "string", "enum": ["search", "download"], "default": "search" },
                    "query": { "type": "string", "description": "Termo de busca (quando action='search')." },
                    "asset_id": { "type": "string", "description": "ID do asset retornado pela busca (obrigatório em action='download')." },
                    "category": { "type": "string", "description": "Subcategoria opcional (ex.: 'model', 'hdri', 'lut', 'luma', 'sfx', 'music', 'image')." },
                    "variant": { "type": "string", "description": "Resolução/variante opcional (ex.: '1k'/'2k' no Poly Haven/ambientCG, peso '400'/'700' no Fontsource)." },
                    "limit": { "type": "integer", "default": 15, "minimum": 1, "maximum": 50 },
                    "allow_non_commercial": { "type": "boolean", "default": false, "description": "Por padrão filtra apenas licenças comerciais (CC0, CC-BY, OFL, Apache)." },
                    "target_library": { "type": "string", "description": "ID opcional de uma biblioteca local gravável (read_only=false) onde salvar o download." },
                    "stage_to_project": { "type": "string", "description": "Caminho opcional de .kdenlive/diretório para já fazer staging após o download." }
                },
                "required": ["provider"]
            }
        }),
        json!({
            "name": "kdenlive_export_credits",
            "description": "Gera CREDITS.md e credits.json automaticamente a partir dos sidecars .meta.json dos assets externos baixados, separando atribuições obrigatórias (CC-BY / API credits) de domínio público (CC0 / OFL).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Projeto .kdenlive opcional (varre sua pasta e grava CREDITS.md/credits.json ao lado)." },
                    "source_dir": { "type": "string", "description": "Diretório adicional para coletar sidecars .meta.json." },
                    "output_dir": { "type": "string", "description": "Diretório de saída alternativo para CREDITS.md e credits.json." },
                    "include_downloads": { "type": "boolean", "default": true },
                    "write_files": { "type": "boolean", "default": true }
                }
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "kdenlive_lib_test_{}_{}",
            tag,
            Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn recursive_scan_classifies_categories_tags_and_manifests() {
        let root = temp_dir("scan");
        fs::create_dir_all(root.join("luts").join("Sony")).unwrap();
        fs::create_dir_all(root.join("models").join("mech")).unwrap();
        fs::create_dir_all(root.join("sfx").join("whooshes")).unwrap();
        fs::create_dir_all(root.join("lottie")).unwrap();
        fs::create_dir_all(root.join("motion")).unwrap();

        fs::write(root.join("luts/Sony/slog3_warm.cube"), "LUT_3D_SIZE 2\n").unwrap();
        fs::write(root.join("models/mech/drone.glb"), b"glTF\x02\x00\x00\x00").unwrap();
        fs::write(root.join("models/mech/albedo.png"), b"\x89PNG").unwrap(); // companion ignored
        fs::write(root.join("sfx/whooshes/fast_hit.wav"), b"RIFF0000WAVE").unwrap();
        fs::write(root.join("lottie/spark.json"), r#"{"v":"5.7","fr":30,"ip":0,"op":30,"layers":[]}"#).unwrap();
        fs::write(
            root.join("motion/hero.ecproj"),
            r#"{"project":{"items":[{"type":"comp","width":1920,"height":1080,"frameRate":30,"duration":4.0,"layers":[{"type":"text","name":"Title"}]}]}}"#,
        )
        .unwrap();
        fs::write(
            root.join("library.json"),
            r#"{"author":"Studio","license":"CC0-1.0","tags":["custom-pack"]}"#,
        )
        .unwrap();

        let entries = scan_library_root("pack1", &root, None, &["local".into()], &HashMap::new());
        assert_eq!(entries.len(), 5, "unexpected entries: {:?}", entries);
        assert!(entries.iter().any(|e| e.category == AssetCategory::Lut && e.name == "slog3_warm"));
        assert!(entries.iter().any(|e| e.category == AssetCategory::Model && e.name == "drone"));
        assert!(entries.iter().any(|e| e.category == AssetCategory::Sfx && e.tags.contains(&"whooshes".to_string())));
        assert!(entries.iter().any(|e| e.category == AssetCategory::Lottie && e.name == "spark"));
        let motion = entries.iter().find(|e| e.category == AssetCategory::Motion).unwrap();
        assert_eq!(motion.license.as_deref(), Some("CC0-1.0"));
        assert_eq!(motion.metadata.as_ref().unwrap()["width"], 1920);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_for_effectcraft_copies_gltf_companions_and_blocks_traversal() {
        let root = temp_dir("stage");
        let src_dir = root.join("src_models");
        let tex_dir = src_dir.join("textures");
        let proj_dir = root.join("proj");
        fs::create_dir_all(&tex_dir).unwrap();
        fs::create_dir_all(&proj_dir).unwrap();

        fs::write(tex_dir.join("diffuse.png"), b"\x89PNGdata").unwrap();
        fs::write(src_dir.join("scene.bin"), b"BIN_DATA").unwrap();
        fs::write(root.join("secret.txt"), b"DO_NOT_COPY").unwrap();
        let gltf_path = src_dir.join("ship.gltf");
        fs::write(
            &gltf_path,
            r#"{
              "asset": {"version": "2.0"},
              "buffers": [{"uri": "scene.bin"}, {"uri": "../secret.txt"}],
              "images": [{"uri": "textures/diffuse.png"}]
            }"#,
        )
        .unwrap();

        let proj = proj_dir.join("demo.kdenlive");
        let staged = stage_for_effectcraft(&gltf_path, &proj, false).unwrap();
        assert_eq!(staged["status"], "asset_staged");
        assert_eq!(staged["companions_count"], 2);
        let staged_gltf = PathBuf::from(staged["staged_path"].as_str().unwrap());
        assert!(staged_gltf.is_file());
        let bundle_dir = staged_gltf.parent().unwrap();
        assert!(bundle_dir.join("scene.bin").is_file());
        assert!(bundle_dir.join("textures/diffuse.png").is_file());
        assert!(!bundle_dir.join("secret.txt").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
