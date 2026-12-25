use crate::effectcraft::compute_motion_cache_hash;
use crate::error::{AppError, AppResult};
use crate::library::config::user_home_dir;
use crate::mlt::norm_path;
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

fn safe_relative_subpath(raw_uri: &str) -> Option<PathBuf> {
    if raw_uri.is_empty()
        || raw_uri.starts_with("data:")
        || raw_uri.starts_with("http://")
        || raw_uri.starts_with("https://")
    {
        return None;
    }
    let decoded = raw_uri.replace("%20", " ");
    let rel = PathBuf::from(&decoded);
    if rel.is_absolute() {
        return None;
    }
    for comp in rel.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            _ => {}
        }
    }
    Some(rel)
}

fn link_or_copy(src: &Path, dst: &Path) -> AppResult<&'static str> {
    if dst.is_file() {
        return Ok("cache_hit");
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::hard_link(src, dst).is_ok() {
        return Ok("hard_link");
    }
    fs::copy(src, dst)?;
    Ok("copy")
}

/// Stages an external local asset into a project's writable cache (`<project>.motion_cache/staged/`
/// or `<project_dir>/imports/`) so the sandboxed `effectcraft` MCP server can read it safely.
/// Automatically stages relative `.bin`/texture companions for `.gltf` files.
pub fn stage_for_effectcraft(
    asset_path: &Path,
    project_path_or_dir: &Path,
    persistent: bool,
) -> AppResult<Value> {
    if !asset_path.is_file() {
        return Err(AppError::not_found(format!(
            "Asset não encontrado para staging: {}",
            norm_path(asset_path)
        )));
    }
    let meta = fs::metadata(asset_path)?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let canon_src = fs::canonicalize(asset_path).unwrap_or_else(|_| asset_path.to_path_buf());
    let hash12 = &compute_motion_cache_hash(&format!(
        "{}|{}|{}",
        norm_path(&canon_src),
        size,
        mtime
    ))[..12];

    let staging_root = if project_path_or_dir
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("kdenlive"))
        .unwrap_or(false)
    {
        let parent = project_path_or_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if persistent {
            parent.join("imports")
        } else {
            let stem = project_path_or_dir
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("project");
            parent.join(format!(".{stem}.motion_cache")).join("staged")
        }
    } else if persistent {
        project_path_or_dir.join("imports")
    } else {
        project_path_or_dir.join("staged")
    };

    fs::create_dir_all(&staging_root)?;

    let fname = asset_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| AppError::invalid_arg("Nome de arquivo inválido para staging."))?;
    let ext = asset_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut companions_staged: Vec<String> = Vec::new();
    let (staged_path, method) = if ext == "gltf" {
        let stem = asset_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("model");
        let bundle_dir = staging_root.join(format!("{stem}_{hash12}"));
        fs::create_dir_all(&bundle_dir)?;
        let dst_gltf = bundle_dir.join(fname);
        let m = link_or_copy(&canon_src, &dst_gltf)?;

        // Copy/link referenced buffers and images preserving relative paths
        if let (Some(src_dir), Ok(raw)) = (canon_src.parent(), fs::read_to_string(&canon_src)) {
            if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
                for key in ["buffers", "images"] {
                    if let Some(arr) = doc.get(key).and_then(Value::as_array) {
                        for item in arr {
                            if let Some(uri) = item.get("uri").and_then(Value::as_str) {
                                if let Some(rel) = safe_relative_subpath(uri) {
                                    let comp_src = src_dir.join(&rel);
                                    if comp_src.is_file() {
                                        let comp_dst = bundle_dir.join(&rel);
                                        if link_or_copy(&comp_src, &comp_dst).is_ok() {
                                            companions_staged.push(norm_path(&comp_dst));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        (dst_gltf, m)
    } else {
        let dst = staging_root.join(format!("{hash12}_{fname}"));
        let m = link_or_copy(&canon_src, &dst)?;
        (dst, m)
    };

    Ok(json!({
        "status": "asset_staged",
        "source_path": norm_path(&canon_src),
        "staged_path": norm_path(&staged_path),
        "method": method,
        "persistent": persistent,
        "size_bytes": size,
        "companions_staged": companions_staged,
        "companions_count": companions_staged.len(),
    }))
}

/// Checks if a local library directory is likely readable directly by the parallel EffectCraft MCP
/// sandbox (`--automation-read-root` / `--automation-write-root`) or requires staging/sync.
pub fn diagnose_effectcraft_sandbox(lib_path: &Path) -> Value {
    let norm_lib = norm_path(lib_path).to_lowercase();
    let home = norm_path(&user_home_dir()).to_lowercase();

    let mut configured_roots: Vec<String> = Vec::new();
    let plugin_mcp_cfg = user_home_dir()
        .join(".gemini")
        .join("config")
        .join("plugins")
        .join("kdenlive")
        .join("mcp_config.json");

    if let Ok(raw) = fs::read_to_string(&plugin_mcp_cfg) {
        if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
            if let Some(args) = doc
                .pointer("/mcpServers/effectcraft/args")
                .and_then(Value::as_array)
            {
                let mut iter = args.iter();
                while let Some(arg) = iter.next() {
                    let s = arg.as_str().unwrap_or("");
                    if s == "--automation-read-root" || s == "--automation-write-root" {
                        if let Some(val) = iter.next().and_then(Value::as_str) {
                            configured_roots.push(norm_path(Path::new(val)).to_lowercase());
                        }
                    }
                }
            }
        }
    }

    let in_configured_root = configured_roots
        .iter()
        .any(|r| !r.is_empty() && (norm_lib == *r || norm_lib.starts_with(&format!("{r}/"))));
    let in_home = !home.is_empty() && (norm_lib == home || norm_lib.starts_with(&format!("{home}/")));
    let direct_read = if configured_roots.is_empty() {
        in_home
    } else {
        in_configured_root
    };

    json!({
        "kdenlive_mcp_direct_read": true,
        "effectcraft_mcp_direct_read": direct_read,
        "needs_staging_for_effectcraft_mcp": !direct_read,
        "hint": if direct_read {
            Value::Null
        } else {
            json!("Use kdenlive_stage_asset para copiar/linkar para o projeto atual, ou execute scripts/build-and-sync.ps1 -ConfigureEffectCraft para adicionar esta biblioteca como --automation-read-root.")
        }
    })
}
