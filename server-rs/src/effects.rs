use crate::env::{default_timeout_s, find_binary, run_cmd_timeout};
use crate::error::{AppError, AppResult};
use crate::mlt::{norm_path, MltProject};
use crate::timecode::seconds_to_tc;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

// ---------------------------------------------------------------------------
// Assets directory discovery & resolution
// ---------------------------------------------------------------------------

pub fn find_assets_dir(override_dir: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = override_dir.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(env_dir) = std::env::var("KDENLIVE_MCP_ASSETS") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(5) {
            let cand = ancestor.join("assets");
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(4) {
            let cand = ancestor.join("assets");
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn resolve_asset_file(
    sub_dir: &str,
    name_or_path: &str,
    allowed_exts: &[&str],
    override_dir: Option<&str>,
) -> AppResult<PathBuf> {
    let direct = PathBuf::from(name_or_path);
    if direct.is_file() {
        return Ok(direct);
    }

    let Some(assets_dir) = find_assets_dir(override_dir) else {
        return Err(AppError::not_found(format!(
            "Arquivo '{name_or_path}' não encontrado e pasta assets/ não localizada (defina KDENLIVE_MCP_ASSETS)."
        )));
    };
    let folder = assets_dir.join(sub_dir);
    let exact = folder.join(name_or_path);
    if exact.is_file() {
        return Ok(exact);
    }

    let needle = name_or_path.trim().to_lowercase();
    let needle_stem = Path::new(&needle)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&needle)
        .to_string();

    if folder.is_dir() {
        for entry in fs::read_dir(&folder)?.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if !allowed_exts.is_empty() && !allowed_exts.contains(&ext.as_str()) {
                continue;
            }
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
            let stem = p.file_stem().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
            if fname == needle || stem == needle || stem == needle_stem {
                return Ok(p);
            }
        }
    }

    Err(AppError::not_found(format!(
        "Asset '{name_or_path}' não encontrado em {}.",
        norm_path(&folder)
    )))
}

fn scan_folder(dir: &Path, exts: &[&str]) -> Vec<Value> {
    let mut items = Vec::new();
    if !dir.is_dir() {
        return items;
    }
    let Ok(rd) = fs::read_dir(dir) else { return items; };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    for p in paths {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if !exts.contains(&ext.as_str()) {
            continue;
        }
        let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        items.push(json!({
            "name": p.file_stem().and_then(|s| s.to_str()).unwrap_or(""),
            "file": p.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "ext": ext,
            "path": norm_path(&p),
            "size_bytes": size,
        }));
    }
    items
}

pub fn load_presets_json(override_dir: Option<&str>) -> AppResult<(PathBuf, Value)> {
    let Some(assets_dir) = find_assets_dir(override_dir) else {
        return Err(AppError::not_found(
            "Pasta assets/ não encontrada (defina KDENLIVE_MCP_ASSETS ou passe assets_dir).",
        ));
    };
    let preset_path = assets_dir.join("presets.json");
    if !preset_path.is_file() {
        return Err(AppError::not_found(format!(
            "presets.json não encontrado em {}",
            norm_path(&preset_path)
        )));
    }
    let content = fs::read_to_string(&preset_path)?;
    let parsed: Value = serde_json::from_str(&content)?;
    Ok((preset_path, parsed))
}

pub fn list_assets(override_dir: Option<&str>) -> AppResult<Value> {
    let Some(assets_dir) = find_assets_dir(override_dir) else {
        return Err(AppError::not_found(
            "Pasta assets/ não encontrada. Esperada ao lado de bin/ ou via KDENLIVE_MCP_ASSETS.",
        ));
    };
    let luts = scan_folder(&assets_dir.join("luts"), &["cube", "3dl"]);
    let overlays = scan_folder(&assets_dir.join("overlays"), &["mp4", "mov", "webm", "mkv", "png", "gif"]);
    let lumas = scan_folder(&assets_dir.join("lumas"), &["pgm", "png", "jpg", "jpeg"]);
    let sfx = scan_folder(&assets_dir.join("sfx"), &["wav", "mp3", "flac", "ogg", "m4a"]);

    let mut presets_summary = Vec::new();
    let presets_path = assets_dir.join("presets.json");
    if presets_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&presets_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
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
        }
    }

    Ok(json!({
        "assets_dir": norm_path(&assets_dir),
        "counts": {
            "presets": presets_summary.len(),
            "luts": luts.len(),
            "overlays": overlays.len(),
            "lumas": lumas.len(),
            "sfx": sfx.len(),
        },
        "presets": presets_summary,
        "luts": luts,
        "overlays": overlays,
        "lumas": lumas,
        "sfx": sfx,
    }))
}

// ---------------------------------------------------------------------------
// Preset parameter scaling
// ---------------------------------------------------------------------------

pub fn scale_preset_params(service: &str, raw_params: &Map<String, Value>, intensity: f64) -> Map<String, Value> {
    let k = intensity.clamp(0.0, 2.5);
    let mut out = Map::new();
    for (key, val) in raw_params {
        if (k - 1.0).abs() < 1e-4 {
            out.insert(key.clone(), val.clone());
            continue;
        }
        let Some(num) = val.as_f64() else {
            out.insert(key.clone(), val.clone());
            continue;
        };
        let scaled = match (service, key.as_str()) {
            // Parameters centered at 1.0
            ("avfilter.eq", "av.contrast" | "av.saturation" | "av.gamma") => {
                (1.0 + (num - 1.0) * k).max(0.0)
            }
            // Parameters centered at 0.0 (color offsets, sharpness, grain, dB gains incl. MLT volume.level, shifts)
            ("volume", "level")
            | ("avfilter.colorbalance", _)
            | ("avfilter.eq", "av.brightness")
            | ("avfilter.unsharp", "av.la" | "av.luma_amount")
            | ("avfilter.bass", "av.g" | "av.gain")
            | ("avfilter.treble", "av.g" | "av.gain")
            | ("avfilter.rgbashift", "av.rh" | "av.rv" | "av.gh" | "av.gv" | "av.bh" | "av.bv")
            | ("frei0r.filmgrain", "0")
            | ("frei0r.softglow", "0")
            | ("frei0r.glow", "0")
            | ("avfilter.aecho", "av.out_gain")
            | ("avfilter.vignette", "av.angle") => num * k,
            _ => num,
        };
        let rounded = if service == "avfilter.rgbashift" {
            json!(scaled.round() as i64)
        } else {
            json!((scaled * 10000.0).round() / 10000.0)
        };
        out.insert(key.clone(), rounded);
    }
    out
}

// ---------------------------------------------------------------------------
// Live melt filter catalog & parameter introspection
// ---------------------------------------------------------------------------

fn classify_filter(name: &str) -> &'static str {
    if name.starts_with("avfilter.") {
        "avfilter"
    } else if name.starts_with("frei0r.") {
        "frei0r"
    } else if name.starts_with("sox.") {
        "sox"
    } else if name.starts_with("ladspa.") {
        "ladspa"
    } else if name.starts_with("lv2.") {
        "lv2"
    } else if name.starts_with("movit.") {
        "movit"
    } else {
        "mlt"
    }
}

static FILTERS_CACHE: OnceLock<Mutex<Option<Vec<String>>>> = OnceLock::new();

fn query_installed_filters(refresh: bool) -> AppResult<Vec<String>> {
    let lock = FILTERS_CACHE.get_or_init(|| Mutex::new(None));
    if !refresh {
        if let Ok(guard) = lock.lock() {
            if let Some(ref cached) = *guard {
                return Ok(cached.clone());
            }
        }
    }
    let melt = find_binary("melt")
        .ok_or_else(|| AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let mut cmd = Command::new(melt);
    cmd.env("LC_ALL", "C").args(["-query", "filters"]);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_QUERY_TIMEOUT_S", 30),
        "melt -query filters",
    )?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let mut all_filters: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("- ") {
            let name = name.trim();
            if name.is_empty() || name.contains(' ') || name.starts_with("Plugin") {
                continue;
            }
            all_filters.push(name.to_string());
        }
    }
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(all_filters.clone());
    }
    Ok(all_filters)
}

pub fn installed_filter_set() -> AppResult<std::collections::HashSet<String>> {
    let list = query_installed_filters(false)?;
    Ok(list.into_iter().collect())
}

pub fn list_effects(query: Option<&str>, category: &str, limit: usize, refresh: bool) -> AppResult<Value> {
    let all_filters = query_installed_filters(refresh)?;
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut has_lut3d = false;
    let mut has_lv2 = false;
    let mut has_movit = false;

    for name in &all_filters {
        let cat = classify_filter(name);
        *counts.entry(cat).or_insert(0) += 1;
        if name == "avfilter.lut3d" { has_lut3d = true; }
        if cat == "lv2" { has_lv2 = true; }
        if cat == "movit" { has_movit = true; }
    }

    let q_lower = query.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
    let cat_lower = category.trim().to_lowercase();
    let max_items = limit.clamp(1, 1000);

    let mut matched: Vec<Value> = Vec::new();
    let mut total_matched = 0usize;
    for f in &all_filters {
        let cat = classify_filter(f);
        if cat_lower != "all" && !cat_lower.is_empty() && cat != cat_lower {
            continue;
        }
        if let Some(ref q) = q_lower {
            if !f.to_lowercase().contains(q) {
                continue;
            }
        }
        total_matched += 1;
        if matched.len() < max_items {
            matched.push(json!({ "name": f, "category": cat }));
        }
    }

    Ok(json!({
        "total_installed": all_filters.len(),
        "total_matched": total_matched,
        "returned": matched.len(),
        "category_counts": counts,
        "capabilities": {
            "lut3d": has_lut3d,
            "lv2": has_lv2,
            "movit": has_movit,
        },
        "effects": matched,
    }))
}

pub fn inspect_effect(mlt_service: &str) -> AppResult<Value> {
    let melt = find_binary("melt")
        .ok_or_else(|| AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let mut cmd = Command::new(melt);
    cmd.env("LC_ALL", "C")
        .arg("-query")
        .arg(format!("filter={mlt_service}"));
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_QUERY_TIMEOUT_S", 30),
        &format!("melt -query filter={mlt_service}"),
    )?;
    let text = String::from_utf8_lossy(&out.stdout);
    if text.trim().is_empty() || !text.contains("identifier:") {
        return Err(AppError::not_found(format!(
            "Filtro '{mlt_service}' não encontrado no melt instalado."
        )));
    }

    let mut title = String::new();
    let mut description = String::new();
    let mut params: Vec<Value> = Vec::new();
    let mut cur: Option<Map<String, Value>> = None;
    let mut in_params = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed == "..." {
            continue;
        }
        if !in_params {
            if trimmed == "parameters:" {
                in_params = true;
                continue;
            }
            if let Some(v) = trimmed.strip_prefix("title:") {
                title = clean_yaml_scalar(v);
            } else if let Some(v) = trimmed.strip_prefix("description:") {
                description = clean_yaml_scalar(v);
            }
        } else if let Some(rest) = trimmed.strip_prefix("- ") {
            if let Some(prev) = cur.take() {
                params.push(Value::Object(prev));
            }
            let mut m = Map::new();
            if let Some((k, v)) = rest.split_once(':') {
                m.insert(k.trim().to_string(), json!(clean_yaml_scalar(v)));
            }
            cur = Some(m);
        } else if let Some(ref mut m) = cur {
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim();
                if matches!(key, "identifier" | "title" | "type" | "default" | "minimum" | "maximum" | "widget" | "description" | "mutable" | "animation") {
                    m.insert(key.to_string(), json!(clean_yaml_scalar(v)));
                }
            }
        }
    }
    if let Some(prev) = cur.take() {
        params.push(Value::Object(prev));
    }

    Ok(json!({
        "mlt_service": mlt_service,
        "category": classify_filter(mlt_service),
        "title": title,
        "description": description,
        "parameter_count": params.len(),
        "parameters": params,
    }))
}

fn clean_yaml_scalar(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

/// Normalize a Windows/POSIX file path for MLT's `avfilter.lut3d` (`av.file` property).
/// Note: MLT passes `av.*` properties directly to `av_opt_set()` (NOT FFmpeg's CLI `-vf` parser),
/// so backslash-escaping `:` (`C\:/...`) breaks `fopen()` on Windows and causes `lut3d` to silently fail.
pub fn escape_ffmpeg_filter_path(path: &Path) -> String {
    norm_path(path)
}

// ---------------------------------------------------------------------------
// Audio loudness analysis & beat detection
// ---------------------------------------------------------------------------

pub fn analyze_audio(media_path: &str, target_lufs: f64) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let p = PathBuf::from(media_path);
    if !p.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", p.display())));
    }
    let mut cmd = Command::new(ffmpeg);
    cmd.env("LC_ALL", "C")
        .args(["-hide_banner", "-i"])
        .arg(&p)
        .args(["-af", "volumedetect,ebur128=peak=true", "-f", "null", "-"]);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_ANALYZE_TIMEOUT_S", 180),
        "ffmpeg analyze_audio",
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!(
            "ffmpeg falhou ao analisar áudio (verifique se o arquivo tem faixa de áudio válida): {}",
            stderr.trim()
        )));
    }
    let log = String::from_utf8_lossy(&out.stderr);

    let mean_db = find_last_num_after(&log, "mean_volume:");
    let max_db = find_last_num_after(&log, "max_volume:");
    let integrated_lufs = find_last_num_after(&log, "I:");
    let lra_lu = find_last_num_after(&log, "LRA:");
    let true_peak_db = find_last_num_after(&log, "Peak:");

    let current_lufs = integrated_lufs.or(mean_db).unwrap_or(-24.0);
    let desired_gain_db = target_lufs - current_lufs;
    // Clamp so true peak never clips past -1.0 dBTP
    let safe_ceiling_db = match true_peak_db.or(max_db) {
        Some(pk) => (-1.0 - pk).max(-12.0),
        None => 18.0,
    };
    let rec_gain_db = desired_gain_db.min(safe_ceiling_db).clamp(-20.0, 24.0);
    let rec_linear = 10.0_f64.powf(rec_gain_db / 20.0);

    Ok(json!({
        "media_path": norm_path(&p),
        "target_lufs": target_lufs,
        "mean_volume_db": mean_db.map(round2),
        "max_volume_db": max_db.map(round2),
        "integrated_lufs": integrated_lufs.map(round2),
        "loudness_range_lu": lra_lu.map(round2),
        "true_peak_dbtp": true_peak_db.map(round2),
        "recommended_gain_db": round2(rec_gain_db),
        "recommended_linear_gain": (rec_linear * 1000.0).round() / 1000.0,
        "note": "Aplique recommended_gain_db em kdenlive_add_filter (mlt_service='volume', params={'level': ...} em dB) ou use kdenlive_normalize_audio diretamente.",
    }))
}

pub fn detect_beats(media_path: &str, sensitivity: f64, min_gap_s: f64) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let p = PathBuf::from(media_path);
    if !p.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", p.display())));
    }
    if let Ok(info) = crate::media::probe_media(media_path) {
        if info.get("ffprobe_available").and_then(Value::as_bool) == Some(true)
            && info.get("has_audio").and_then(Value::as_bool) == Some(false)
        {
            return Err(AppError::invalid_arg(
                "O arquivo não possui faixa de áudio para detecção de batidas.",
            ));
        }
    }
    let sr: usize = 11025;
    let mut cmd = Command::new(ffmpeg);
    cmd.env("LC_ALL", "C")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(&p)
        .args(["-vn", "-ac", "1", "-ar", &sr.to_string(), "-f", "s16le", "pipe:1"]);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_ANALYZE_TIMEOUT_S", 180),
        "ffmpeg detect_beats",
    )?;
    if !out.status.success() || out.stdout.len() < 4 {
        return Err(AppError::process("Falha ao extrair áudio PCM para detecção de batidas."));
    }

    let win = sr / 20; // 50 ms windows
    let mut energies: Vec<f64> = Vec::with_capacity(out.stdout.len() / (2 * win) + 1);
    let mut idx = 0usize;
    while idx + 2 <= out.stdout.len() {
        let mut sum_sq = 0.0f64;
        let mut count = 0usize;
        let end = (idx + win * 2).min(out.stdout.len() - 1);
        while idx + 1 <= end {
            let sample = i16::from_le_bytes([out.stdout[idx], out.stdout[idx + 1]]) as f64 / 32768.0;
            sum_sq += sample * sample;
            count += 1;
            idx += 2;
        }
        let rms = if count > 0 { (sum_sq / count as f64).sqrt() } else { 0.0 };
        energies.push(rms);
    }

    let sens = sensitivity.clamp(1.05, 4.0);
    let min_gap = min_gap_s.max(0.12);
    let mut beats = Vec::new();
    let mut last_beat_s = -min_gap;
    let half_avg = 10usize; // 0.5 s each side

    let global_max = energies.iter().cloned().fold(0.0f64, f64::max).max(1e-6);
    for i in 1..energies.len().saturating_sub(1) {
        let e = energies[i];
        if e < global_max * 0.12 {
            continue;
        }
        if e < energies[i - 1] || e < energies[i + 1] {
            continue;
        }
        let lo = i.saturating_sub(half_avg);
        let hi = (i + half_avg + 1).min(energies.len());
        let local_avg = energies[lo..hi].iter().sum::<f64>() / (hi - lo) as f64;
        let onset = e - energies[i - 1];
        if e >= local_avg * sens && onset >= local_avg * 0.15 {
            let t_s = i as f64 * 0.05;
            if t_s - last_beat_s >= min_gap {
                last_beat_s = t_s;
                beats.push(json!({
                    "time_s": round2(t_s),
                    "time_tc": seconds_to_tc(t_s),
                    "strength": round2(e / global_max),
                }));
            }
        }
    }

    Ok(json!({
        "media_path": norm_path(&p),
        "sensitivity": sens,
        "min_gap_s": min_gap,
        "duration_s": round2(energies.len() as f64 * 0.05),
        "beat_count": beats.len(),
        "beats": beats,
    }))
}

// ---------------------------------------------------------------------------
// Project timeline contact sheet (accurate multi-frame visual QA)
// ---------------------------------------------------------------------------

pub fn render_contact_sheet(
    project_path: &str,
    output_path: &str,
    cols: u32,
    rows: u32,
    thumb_width: u32,
) -> AppResult<Value> {
    let melt = find_binary("melt")
        .ok_or_else(|| AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let proj = MltProject::load(project_path)?;
    let fps = proj.fps();
    let total_dur = proj.total_duration_seconds().max(0.1);
    let total_frames = ((total_dur * fps).round() as u64).max(1);

    let dst = PathBuf::from(output_path);
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let c = cols.clamp(1, 10);
    let r = rows.clamp(1, 10);
    let count = (c * r) as usize;
    let tmp_dir = std::env::temp_dir().join(format!("kdenlive_sheet_{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&tmp_dir)?;

    let mut frame_list = Vec::with_capacity(count);
    for i in 0..count {
        let frac = if count == 1 { 0.5 } else { (i as f64 + 0.5) / count as f64 };
        let frame_idx = ((frac * total_frames as f64).floor() as u64).min(total_frames.saturating_sub(1));
        frame_list.push(frame_idx);
    }

    let total_steps = (count + 1) as f64;
    crate::emit_progress(
        0.0,
        Some(total_steps),
        Some(&format!("Renderizando contact sheet {c}x{r} ({count} frames)...")),
    );

    // Render tiles in parallel chunks (up to 4 concurrent melt workers) with per-frame progress & cancellation.
    let completed = std::sync::atomic::AtomicUsize::new(0);
    let workers = 4usize.min(count.max(1));
    let mut render_err: Option<AppError> = None;
    for chunk_start in (0..count).step_by(workers) {
        if crate::is_cancelled() {
            render_err = Some(AppError::process(
                "Operação 'render_contact_sheet' cancelada pelo cliente.",
            ));
            break;
        }
        let chunk_end = (chunk_start + workers).min(count);
        let results: Vec<AppResult<()>> = std::thread::scope(|s| {
            let handles: Vec<_> = (chunk_start..chunk_end)
                .map(|i| {
                    let melt_ref = &melt;
                    let completed_ref = &completed;
                    let frame_idx = frame_list[i];
                    let frame_png = tmp_dir.join(format!("f_{i:03}.png"));
                    s.spawn(move || {
                        if crate::is_cancelled() {
                            return Err(AppError::process(
                                "Operação 'render_contact_sheet' cancelada pelo cliente.",
                            ));
                        }
                        render_exact_project_frame(melt_ref, project_path, &frame_png, frame_idx)?;
                        let done =
                            completed_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        crate::emit_progress(
                            done as f64,
                            Some(total_steps),
                            Some(&format!("Renderizado frame {done}/{count} do contact sheet")),
                        );
                        Ok(())
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(AppError::process("Worker thread panic no contact sheet.")))
                })
                .collect()
        });
        if let Some(err) = results.into_iter().find_map(Result::err) {
            render_err = Some(err);
            break;
        }
    }
    if let Some(e) = render_err {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }
    if crate::is_cancelled() {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(AppError::process(
            "Operação 'render_contact_sheet' cancelada pelo cliente.",
        ));
    }

    let pattern = tmp_dir.join("f_%03d.png");
    let vf = format!("scale={thumb_width}:-1,tile={c}x{r}");
    let mut cmd = Command::new(ffmpeg);
    cmd.env("LC_ALL", "C")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(&pattern)
        .args(["-vf", &vf, "-frames:v", "1"])
        .arg(&dst);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 120),
        "ffmpeg contact_sheet tile",
    );
    let _ = fs::remove_dir_all(&tmp_dir);
    let out = out?;

    if !out.status.success() || !dst.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("contact_sheet falhou: {}", stderr.trim())));
    }

    crate::emit_progress(total_steps, Some(total_steps), Some("Contact sheet concluído"));

    Ok(json!({
        "status": "contact_sheet_created",
        "project_path": norm_path(Path::new(project_path)),
        "output_path": norm_path(&dst),
        "grid": format!("{c}x{r}"),
        "frames_sampled": frame_list,
        "times_s": frame_list.iter().map(|&f| round2(f as f64 / fps)).collect::<Vec<_>>(),
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    }))
}

/// Renders an exact single frame from a `.kdenlive`/MLT project via a tiny frame-range wrapper XML.
pub fn render_exact_project_frame(melt: &Path, project_path: &str, out_png: &Path, frame: u64) -> AppResult<()> {
    let proj_norm = norm_path(Path::new(project_path));
    let wrapper_path = std::env::temp_dir().join(format!("kdenlive_wrap_{}.mlt", uuid::Uuid::new_v4().simple()));
    let wrapper_xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <mlt LC_NUMERIC=\"C\">\n\
           <producer id=\"src\">\n\
             <property name=\"resource\">{}</property>\n\
             <property name=\"mlt_service\">xml</property>\n\
           </producer>\n\
           <playlist id=\"pl\">\n\
             <entry producer=\"src\" in=\"{frame}\" out=\"{frame}\"/>\n\
           </playlist>\n\
         </mlt>\n",
        xml_escape(&proj_norm)
    );
    fs::write(&wrapper_path, wrapper_xml)?;

    let mut cmd = Command::new(melt);
    cmd.env("LC_ALL", "C")
        .arg(&wrapper_path)
        .arg("-consumer")
        .arg(format!("avformat:{}", out_png.display()))
        .args(["vcodec=png", "an=1", "vframes=1", "update=1"]);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_PREVIEW_TIMEOUT_S", 120),
        &format!("melt render frame {frame}"),
    );
    let _ = fs::remove_file(&wrapper_path);
    let out = out?;
    if !out.status.success() || !out_png.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("melt falhou ao renderizar frame {frame}: {}", stderr.trim())));
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn find_last_num_after(text: &str, marker: &str) -> Option<f64> {
    let mut found = None;
    for line in text.lines() {
        if let Some(pos) = line.find(marker) {
            let rest = line[pos + marker.len()..].trim_start();
            let num_str: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+')
                .collect();
            if let Ok(v) = num_str.parse::<f64>() {
                found = Some(v);
            }
        }
    }
    found
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_ffmpeg_filter_path_normalizes_for_mlt_av_opt_set() {
        let p = Path::new(r"C:\LUTs\teal_and_gold.cube");
        let normalized = escape_ffmpeg_filter_path(p);
        assert!(normalized.contains("C:/LUTs/teal_and_gold.cube"));
        assert!(!normalized.contains("\\:"));
    }
}
