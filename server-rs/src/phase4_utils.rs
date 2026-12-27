//! Track A Phase 1 (v0.12.1) NLE quick wins & utilities:
//! - `kdenlive_close_gaps`: remove `<blank>` gaps on a track (+ optional linked A/V tracks)
//! - `kdenlive_copy_attributes`: copy filters from a source clip to target clips on a track
//! - `kdenlive_diff_project`: structured diff between two `.kdenlive` projects or against a snapshot
//! - `kdenlive_clean_cache`: unified cache inspection & cleanup (motion_cache, history, redo, proxies, vfx)
//! - `render_preview_compare_raw`: split-wipe before/after preview helper for `kdenlive_render_preview`

use crate::effects::render_exact_project_frame;
use crate::env::{default_timeout_s, find_binary, run_cmd_timeout};
use crate::error::{AppError, AppResult};
use crate::mlt::{norm_path, serialize_xml, MltProject, XmlElement, XmlNode};
use crate::timecode::{frames_to_seconds, parse_xml_frame, seconds_to_frames};
use crate::tools::{opt_bool, opt_f64, opt_str, opt_usize, req_str, req_usize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

pub type ProjectOpFn = fn(&mut MltProject, &Value) -> AppResult<Value>;

const CLOSE_GAPS: &str = "kdenlive_close_gaps";
const COPY_ATTRS: &str = "kdenlive_copy_attributes";
const DIFF_PROJ: &str = "kdenlive_diff_project";
const CLEAN_CACHE: &str = "kdenlive_clean_cache";

pub fn project_op(name: &str) -> Option<ProjectOpFn> {
    Some(match name {
        CLOSE_GAPS => close_gaps_op,
        COPY_ATTRS => copy_attributes_op,
        _ => return None,
    })
}

pub fn dispatch(name: &str, args: &Value) -> Option<AppResult<Value>> {
    Some(match name {
        DIFF_PROJ => diff_project_op(args),
        CLEAN_CACHE => clean_cache_op(args),
        _ => return None,
    })
}

pub fn tool_annotation_flags(name: &str) -> Option<(bool, bool, bool, bool)> {
    Some(match name {
        CLOSE_GAPS => (false, false, true, false),
        COPY_ATTRS => (false, false, false, false),
        DIFF_PROJ => (true, false, true, false),
        CLEAN_CACHE => (false, true, false, false),
        _ => return None,
    })
}

pub fn tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": CLOSE_GAPS,
            "description": "Remove todas as lacunas (<blank>) de uma faixa fechando o espaço entre clipes (ripple), com suporte opcional a linked_tracks / auto_link para manter sincronia A/V.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "min_gap_s": { "type": "number", "default": 0.0, "minimum": 0.0, "description": "Fecha apenas lacunas com duração >= min_gap_s (padrão: 0.0 = todas)." },
                    "auto_link": { "type": "boolean", "default": false, "description": "Se true, fecha lacunas também na faixa pareada de áudio/vídeo correspondente (ex.: V1 -> A1)." },
                    "linked_tracks": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Lista explícita de faixas adicionais nas quais fechar lacunas juntas."
                    }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": COPY_ATTRS,
            "description": "Copia filtros (cor, grade, transformação, efeitos) de um clipe referência para outros clipes da faixa destino (ou apenas clipes do mesmo producer_id).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "source_track": { "type": "string", "default": "V1" },
                    "source_entry_index": { "type": "integer", "minimum": 0 },
                    "target_track": { "type": "string", "description": "Faixa destino (padrão: mesma faixa de origem)." },
                    "target_entry_indices": {
                        "type": "array",
                        "items": { "type": "integer", "minimum": 0 },
                        "description": "Índices específicos na faixa destino (se omitido, aplica a todos os clipes da faixa destino exceto o de origem)."
                    },
                    "same_producer_only": { "type": "boolean", "default": false, "description": "Se true, copia apenas para clipes que usam o mesmo producer_id do clipe de origem." },
                    "services": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Lista opcional de mlt_service para copiar (se omitido, copia todos os filtros não-internos do clipe)."
                    },
                    "replace_existing": { "type": "boolean", "default": false, "description": "Se true, remove filtros existentes de mesmo mlt_service nos clipes destino antes de copiar." }
                },
                "required": ["project_path", "source_entry_index"]
            }
        }),
        json!({
            "name": DIFF_PROJ,
            "description": "Compara um projeto .kdenlive contra outro arquivo .kdenlive ou contra um snapshot automático em .<projeto>.kdenlive.history/, retornando delta de duração, faixas, clipes, filtros e marcadores.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Projeto atual (estado 'after')." },
                    "other_project_path": { "type": "string", "description": "Outro projeto .kdenlive para comparar como estado 'before' (alternativa a snapshot_id/steps_back)." },
                    "snapshot_id": { "type": "string", "description": "ID de snapshot de kdenlive_list_snapshots para usar como estado 'before'." },
                    "steps_back": { "type": "integer", "default": 1, "minimum": 1, "description": "Quantos snapshots voltar quando other_project_path e snapshot_id são omitidos (padrão: 1 = último snapshot)." }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": CLEAN_CACHE,
            "description": "Inspeciona e limpa caches associados a um projeto .kdenlive (motion_cache, history, redo, proxies, vfx_cache) com dry_run=true por padrão e relatório de MB liberáveis.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "categories": {
                        "type": "array",
                        "items": {
                            "type": "string",
                            "enum": ["all", "motion_cache", "history", "redo", "proxies", "vfx_cache"]
                        },
                        "description": "Categorias a limpar (padrão: ['all'])."
                    },
                    "keep_latest_snapshots": { "type": "integer", "default": 5, "minimum": 0, "description": "Quantos snapshots mais recentes preservar em .kdenlive.history/ (padrão: 5)." },
                    "dry_run": { "type": "boolean", "default": true, "description": "Se true (padrão), apenas calcula o espaço liberável sem apagar arquivos." }
                },
                "required": ["project_path"]
            }
        }),
    ]
}

// ---------------------------------------------------------------------------
// 1. kdenlive_close_gaps
// ---------------------------------------------------------------------------

fn close_gaps_on_playlist(proj: &mut MltProject, pl_id: &str, min_gap_f: u64) -> AppResult<(usize, u64)> {
    let fps = proj.fps();
    let pl = proj.playlist_mut(pl_id)?;
    let mut removed_count = 0usize;
    let mut removed_frames = 0u64;
    pl.children.retain(|node| {
        if let XmlNode::Element(el) = node {
            if el.name == "blank" {
                let len_f = el
                    .attr("length")
                    .map(|s| parse_xml_frame(s, fps))
                    .unwrap_or(0);
                if len_f >= min_gap_f {
                    removed_count += 1;
                    removed_frames += len_f;
                    return false;
                }
            }
        }
        true
    });
    Ok((removed_count, removed_frames))
}

fn paired_track_name(track_label: &str) -> Option<String> {
    let upper = track_label.trim().to_uppercase();
    if let Some(num) = upper.strip_prefix('V') {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            return Some(format!("A{num}"));
        }
    }
    if let Some(num) = upper.strip_prefix('A') {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            return Some(format!("V{num}"));
        }
    }
    None
}

pub fn close_gaps_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track_raw = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track_raw)?;
    let min_gap_s = opt_f64(args, "min_gap_s", 0.0).max(0.0);
    let min_gap_f = seconds_to_frames(min_gap_s, fps);
    let auto_link = opt_bool(args, "auto_link", false);

    let mut targets: Vec<String> = vec![pl_id.clone()];
    let mut seen: HashSet<String> = HashSet::from([pl_id.clone()]);

    if let Some(arr) = args.get("linked_tracks").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                let lid = proj.resolve_track_id(s)?;
                if seen.insert(lid.clone()) {
                    targets.push(lid);
                }
            }
        }
    } else if auto_link {
        let disp = proj.track_display_name(&pl_id);
        if let Some(paired) = paired_track_name(&disp).or_else(|| paired_track_name(track_raw)) {
            if let Ok(lid) = proj.resolve_track_id(&paired) {
                if seen.insert(lid.clone()) {
                    targets.push(lid);
                }
            }
        }
    }

    let (primary_removed, primary_frames) = close_gaps_on_playlist(proj, &pl_id, min_gap_f)?;
    let mut linked_results = Vec::new();
    for lid in targets.iter().skip(1) {
        let (cnt, frames) = close_gaps_on_playlist(proj, lid, min_gap_f)?;
        linked_results.push(json!({
            "track": lid,
            "gaps_removed": cnt,
            "removed_duration_s": (frames_to_seconds(frames, fps) * 1000.0).round() / 1000.0,
        }));
    }

    Ok(json!({
        "status": "gaps_closed",
        "track": pl_id,
        "gaps_removed": primary_removed,
        "removed_frames": primary_frames,
        "removed_duration_s": (frames_to_seconds(primary_frames, fps) * 1000.0).round() / 1000.0,
        "linked_results": linked_results,
    }))
}

// ---------------------------------------------------------------------------
// 2. kdenlive_copy_attributes
// ---------------------------------------------------------------------------

pub fn copy_attributes_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let src_track_raw = opt_str(args, "source_track").unwrap_or("V1");
    let src_pl_id = proj.resolve_track_id(src_track_raw)?;
    let src_idx = req_usize(args, "source_entry_index")?;
    let dst_pl_id = match opt_str(args, "target_track") {
        Some(t) => proj.resolve_track_id(t)?,
        None => src_pl_id.clone(),
    };
    let same_producer_only = opt_bool(args, "same_producer_only", false);
    let replace_existing = opt_bool(args, "replace_existing", false);
    let service_filter: Option<HashSet<String>> = args
        .get("services")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        });
    let explicit_targets: Option<HashSet<usize>> = args
        .get("target_entry_indices")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_u64)
                .map(|v| v as usize)
                .collect()
        });

    let (src_producer_id, filters_to_copy): (String, Vec<XmlElement>) = {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", &src_pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{src_pl_id}' não encontrada.")))?;
        let indices = pl.playlist_item_indices();
        let &raw_idx = indices.get(src_idx).ok_or_else(|| {
            AppError::invalid_arg(format!("source_entry_index {src_idx} fora do intervalo."))
        })?;
        let Some(XmlNode::Element(entry)) = pl.children.get(raw_idx) else {
            return Err(AppError::xml("Elemento inválido na playlist de origem."));
        };
        if entry.name != "entry" {
            return Err(AppError::invalid_arg(format!(
                "source_entry_index {src_idx} é '{}', não 'entry'.",
                entry.name
            )));
        }
        let pid = entry.attr("producer").unwrap_or("").to_string();
        let flts: Vec<XmlElement> = entry
            .child_elements()
            .filter(|f| {
                if f.name != "filter" {
                    return false;
                }
                if f.get_prop("internal_added").as_deref() == Some("237") {
                    return false;
                }
                if let Some(ref allowed) = service_filter {
                    let svc = f
                        .get_prop("mlt_service")
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    return allowed.contains(&svc);
                }
                true
            })
            .cloned()
            .collect();
        (pid, flts)
    };

    if filters_to_copy.is_empty() {
        return Err(AppError::invalid_arg(format!(
            "Nenhum filtro copiável encontrado em {src_pl_id}[{src_idx}]."
        ))
        .with_hint("Verifique os filtros do clipe com kdenlive_inspect_project ou ajuste o parâmetro services."));
    }

    let copied_services: Vec<String> = filters_to_copy
        .iter()
        .filter_map(|f| f.get_prop("mlt_service"))
        .collect();
    let copied_service_set: HashSet<String> = copied_services
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    let dst_pl = proj.playlist_mut(&dst_pl_id)?;
    let item_indices = dst_pl.playlist_item_indices();
    let mut updated_indices = Vec::new();
    let mut total_filters_added = 0usize;

    for (item_idx, raw_idx) in item_indices.into_iter().enumerate() {
        if dst_pl_id == src_pl_id && item_idx == src_idx {
            continue;
        }
        if let Some(ref wanted) = explicit_targets {
            if !wanted.contains(&item_idx) {
                continue;
            }
        }
        let Some(XmlNode::Element(entry)) = dst_pl.children.get_mut(raw_idx) else {
            continue;
        };
        if entry.name != "entry" {
            continue;
        }
        if same_producer_only && entry.attr("producer").unwrap_or("") != src_producer_id {
            continue;
        }

        if replace_existing {
            entry.children.retain(|n| {
                if let XmlNode::Element(f) = n {
                    if f.name == "filter"
                        && f.get_prop("internal_added").as_deref() != Some("237")
                    {
                        let svc = f
                            .get_prop("mlt_service")
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        return !copied_service_set.contains(&svc);
                    }
                }
                true
            });
        }

        for tmpl in &filters_to_copy {
            let mut cloned = tmpl.clone();
            let new_id = format!("filter_{}", &Uuid::new_v4().simple().to_string()[..8]);
            cloned.set_attr("id", new_id);
            entry.push_child(cloned);
            total_filters_added += 1;
        }
        updated_indices.push(item_idx);
    }

    Ok(json!({
        "status": "attributes_copied",
        "source_track": src_pl_id,
        "source_entry_index": src_idx,
        "target_track": dst_pl_id,
        "same_producer_only": same_producer_only,
        "replace_existing": replace_existing,
        "services_copied": copied_services,
        "clips_updated": updated_indices.len(),
        "target_entry_indices": updated_indices,
        "total_filters_added": total_filters_added,
    }))
}

// ---------------------------------------------------------------------------
// 3. kdenlive_diff_project
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct TrackSummary {
    clip_count: usize,
    filter_count: usize,
    duration_s: f64,
    clip_signatures: Vec<String>,
}

fn summarize_project_tracks(proj: &MltProject) -> BTreeMap<String, TrackSummary> {
    let inspect = proj.inspect_json_filtered(false, None, true);
    let mut map = BTreeMap::new();
    if let Some(tracks) = inspect.get("tracks").and_then(Value::as_array) {
        for tr in tracks {
            let name = tr
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| tr.get("id").and_then(Value::as_str))
                .unwrap_or("unknown")
                .to_string();
            let duration_s = tr
                .get("duration_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let mut filter_count = tr
                .get("track_filters")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            let mut clip_count = 0usize;
            let mut sigs = Vec::new();
            if let Some(entries) = tr.get("entries").and_then(Value::as_array) {
                for e in entries {
                    let kind = e.get("type").and_then(Value::as_str).unwrap_or("");
                    if kind == "clip" || kind == "entry" {
                        clip_count += 1;
                        let e_flts = e
                            .get("filters")
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0);
                        filter_count += e_flts;
                        let prod = e
                            .get("clipname")
                            .and_then(Value::as_str)
                            .or_else(|| e.get("producer").and_then(Value::as_str))
                            .unwrap_or("?");
                        let in_s = e.get("in").and_then(Value::as_str).unwrap_or("0");
                        let out_s = e.get("out").and_then(Value::as_str).unwrap_or("0");
                        sigs.push(format!("{prod}[{in_s}..{out_s}|fx:{e_flts}]"));
                    }
                }
            }
            map.insert(
                name,
                TrackSummary {
                    clip_count,
                    filter_count,
                    duration_s,
                    clip_signatures: sigs,
                },
            );
        }
    }
    map
}

fn extract_marker_set(proj: &MltProject) -> Vec<String> {
    let inspect = proj.inspect_json_filtered(true, None, false);
    inspect
        .get("markers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|m| {
                    let pos = m.get("pos").and_then(Value::as_i64).unwrap_or(0);
                    let comment = m.get("comment").and_then(Value::as_str).unwrap_or("");
                    format!("{pos}:{comment}")
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn diff_project_op(args: &Value) -> AppResult<Value> {
    let after_path = req_str(args, "project_path")?;
    let (before_path, before_label) = if let Some(other) = opt_str(args, "other_project_path") {
        (other.to_string(), norm_path(Path::new(other)))
    } else {
        let snaps = MltProject::list_snapshots(after_path)?;
        if snaps.is_empty() {
            return Err(AppError::not_found(format!(
                "Nenhum snapshot disponível para comparar com '{after_path}'."
            ))
            .with_hint("Informe other_project_path ou faça ao menos uma edição salva para gerar histórico."));
        }
        let target = if let Some(sid) = opt_str(args, "snapshot_id") {
            let clean = sid.strip_suffix(".kdenlive").unwrap_or(sid);
            snaps
                .iter()
                .find(|s| s.get("id").and_then(Value::as_str) == Some(clean))
                .ok_or_else(|| AppError::not_found(format!("Snapshot '{sid}' não encontrado.")))?
        } else {
            let steps = opt_usize(args, "steps_back", 1).max(1);
            snaps.get(steps - 1).ok_or_else(|| {
                AppError::invalid_arg(format!(
                    "steps_back={steps} excede os {} snapshot(s) disponíveis.",
                    snaps.len()
                ))
            })?
        };
        let sp = target
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::xml("Snapshot sem caminho válido."))?;
        let sid = target
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("snapshot");
        (sp.to_string(), format!("snapshot:{sid}"))
    };

    let before = MltProject::load(&before_path)?;
    let after = MltProject::load(after_path)?;

    let before_dur = before.total_duration_seconds();
    let after_dur = after.total_duration_seconds();
    let delta_dur = after_dur - before_dur;

    let before_tracks = summarize_project_tracks(&before);
    let after_tracks = summarize_project_tracks(&after);

    let mut tracks_added = Vec::new();
    let mut tracks_removed = Vec::new();
    let mut track_diffs = Vec::new();

    for name in after_tracks.keys() {
        if !before_tracks.contains_key(name) {
            tracks_added.push(name.clone());
        }
    }
    for name in before_tracks.keys() {
        if !after_tracks.contains_key(name) {
            tracks_removed.push(name.clone());
        }
    }
    for (name, after_t) in &after_tracks {
        if let Some(before_t) = before_tracks.get(name) {
            let clips_changed = before_t.clip_signatures != after_t.clip_signatures;
            let dur_changed = (after_t.duration_s - before_t.duration_s).abs() > 0.002;
            let flt_changed = before_t.filter_count != after_t.filter_count;
            if clips_changed || dur_changed || flt_changed {
                track_diffs.push(json!({
                    "track": name,
                    "clips_before": before_t.clip_count,
                    "clips_after": after_t.clip_count,
                    "filters_before": before_t.filter_count,
                    "filters_after": after_t.filter_count,
                    "duration_before_s": (before_t.duration_s * 1000.0).round() / 1000.0,
                    "duration_after_s": (after_t.duration_s * 1000.0).round() / 1000.0,
                    "delta_duration_s": ((after_t.duration_s - before_t.duration_s) * 1000.0).round() / 1000.0,
                }));
            }
        }
    }

    let b_markers: HashSet<String> = extract_marker_set(&before).into_iter().collect();
    let a_markers: HashSet<String> = extract_marker_set(&after).into_iter().collect();
    let mut markers_added: Vec<String> = a_markers.difference(&b_markers).cloned().collect();
    let mut markers_removed: Vec<String> = b_markers.difference(&a_markers).cloned().collect();
    markers_added.sort();
    markers_removed.sort();

    let changed = !tracks_added.is_empty()
        || !tracks_removed.is_empty()
        || !track_diffs.is_empty()
        || !markers_added.is_empty()
        || !markers_removed.is_empty()
        || delta_dur.abs() > 0.002;

    Ok(json!({
        "status": "diff_complete",
        "before": before_label,
        "after": norm_path(Path::new(after_path)),
        "changed": changed,
        "before_duration_s": (before_dur * 1000.0).round() / 1000.0,
        "after_duration_s": (after_dur * 1000.0).round() / 1000.0,
        "delta_duration_s": (delta_dur * 1000.0).round() / 1000.0,
        "tracks_added": tracks_added,
        "tracks_removed": tracks_removed,
        "track_diffs": track_diffs,
        "markers_added": markers_added,
        "markers_removed": markers_removed,
    }))
}

// ---------------------------------------------------------------------------
// 4. kdenlive_clean_cache
// ---------------------------------------------------------------------------

fn collect_files_recursive(dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for ent in entries.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect_files_recursive(&p, out);
        } else if let Ok(meta) = ent.metadata() {
            out.push((p, meta.len()));
        }
    }
}

pub fn clean_cache_op(args: &Value) -> AppResult<Value> {
    let proj_path_str = req_str(args, "project_path")?;
    let proj_path = Path::new(proj_path_str);
    let stem = proj_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("project");
    let parent = proj_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let dry_run = opt_bool(args, "dry_run", true);
    let keep_latest = opt_usize(args, "keep_latest_snapshots", 5);

    let raw_cats: HashSet<String> = args
        .get("categories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_else(|| HashSet::from(["all".to_string()]));
    let include = |cat: &str| raw_cats.contains("all") || raw_cats.contains(cat);

    let mut report = serde_json::Map::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;

    // 1. motion_cache: .<stem>.motion_cache/
    if include("motion_cache") {
        let dir = parent.join(format!(".{stem}.motion_cache"));
        let mut files = Vec::new();
        if dir.is_dir() {
            collect_files_recursive(&dir, &mut files);
        }
        let bytes: u64 = files.iter().map(|(_, sz)| *sz).sum();
        let count = files.len();
        if !dry_run && dir.is_dir() {
            let _ = fs::remove_dir_all(&dir);
        }
        total_files += count;
        total_bytes += bytes;
        report.insert(
            "motion_cache".to_string(),
            json!({ "dir": norm_path(&dir), "files": count, "bytes": bytes }),
        );
    }

    // 2. history: .<stem>.kdenlive.history/ (preserving keep_latest_snapshots newest)
    let hdir = MltProject::history_dir(proj_path);
    if include("history") {
        let mut snap_files: Vec<(PathBuf, u64)> = fs::read_dir(&hdir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_file() && p.extension().and_then(|x| x.to_str()) == Some("kdenlive") {
                    let sz = e.metadata().map(|m| m.len()).unwrap_or(0);
                    Some((p, sz))
                } else {
                    None
                }
            })
            .collect();
        snap_files.sort_by(|a, b| b.0.file_name().cmp(&a.0.file_name()));
        let to_remove = if keep_latest < snap_files.len() {
            &snap_files[keep_latest..]
        } else {
            &[][..]
        };
        let bytes: u64 = to_remove.iter().map(|(_, sz)| *sz).sum();
        let count = to_remove.len();
        if !dry_run {
            for (p, _) in to_remove {
                let _ = fs::remove_file(p);
            }
        }
        total_files += count;
        total_bytes += bytes;
        report.insert(
            "history".to_string(),
            json!({
                "dir": norm_path(&hdir),
                "total_snapshots": snap_files.len(),
                "kept_snapshots": snap_files.len().saturating_sub(count),
                "files": count,
                "bytes": bytes,
            }),
        );
    }

    // 3. redo: .<stem>.kdenlive.history/.redo/
    if include("redo") {
        let rdir = hdir.join(".redo");
        let mut files = Vec::new();
        if rdir.is_dir() {
            collect_files_recursive(&rdir, &mut files);
        }
        let bytes: u64 = files.iter().map(|(_, sz)| *sz).sum();
        let count = files.len();
        if !dry_run && rdir.is_dir() {
            let _ = fs::remove_dir_all(&rdir);
        }
        total_files += count;
        total_bytes += bytes;
        report.insert(
            "redo".to_string(),
            json!({ "dir": norm_path(&rdir), "files": count, "bytes": bytes }),
        );
    }

    // 4. proxies: sibling proxies/ or .<stem>.proxies/
    if include("proxies") {
        let candidates = [parent.join(format!(".{stem}.proxies")), parent.join("proxies")];
        let mut count = 0usize;
        let mut bytes = 0u64;
        let mut dirs_checked = Vec::new();
        for dir in candidates {
            if dir.is_dir() {
                let mut files = Vec::new();
                collect_files_recursive(&dir, &mut files);
                bytes += files.iter().map(|(_, sz)| *sz).sum::<u64>();
                count += files.len();
                dirs_checked.push(norm_path(&dir));
                if !dry_run {
                    let _ = fs::remove_dir_all(&dir);
                }
            }
        }
        total_files += count;
        total_bytes += bytes;
        report.insert(
            "proxies".to_string(),
            json!({ "dirs": dirs_checked, "files": count, "bytes": bytes }),
        );
    }

    // 5. vfx_cache: .<stem>.vfx_cache/ or .<stem>.craft_cache/
    if include("vfx_cache") {
        let candidates = [
            parent.join(format!(".{stem}.vfx_cache")),
            parent.join(format!(".{stem}.craft_cache")),
        ];
        let mut count = 0usize;
        let mut bytes = 0u64;
        let mut dirs_checked = Vec::new();
        for dir in candidates {
            if dir.is_dir() {
                let mut files = Vec::new();
                collect_files_recursive(&dir, &mut files);
                bytes += files.iter().map(|(_, sz)| *sz).sum::<u64>();
                count += files.len();
                dirs_checked.push(norm_path(&dir));
                if !dry_run {
                    let _ = fs::remove_dir_all(&dir);
                }
            }
        }
        total_files += count;
        total_bytes += bytes;
        report.insert(
            "vfx_cache".to_string(),
            json!({ "dirs": dirs_checked, "files": count, "bytes": bytes }),
        );
    }

    let reclaimed_mb = (total_bytes as f64 / (1024.0 * 1024.0) * 100.0).round() / 100.0;
    Ok(json!({
        "status": if dry_run { "cache_dry_run" } else { "cache_cleaned" },
        "dry_run": dry_run,
        "project_path": norm_path(proj_path),
        "total_files": total_files,
        "reclaimed_bytes": total_bytes,
        "reclaimed_mb": reclaimed_mb,
        "categories": Value::Object(report),
    }))
}

// ---------------------------------------------------------------------------
// 5. Before/After Split-Wipe Preview Helper
// ---------------------------------------------------------------------------

fn strip_non_internal_filters_recursive(el: &mut XmlElement) {
    el.children.retain(|node| {
        if let XmlNode::Element(child) = node {
            if child.name == "filter" && child.get_prop("internal_added").as_deref() != Some("237")
            {
                let svc = child.get_prop("mlt_service").unwrap_or_default();
                // Preserve geometric compositing (PiP/transforms) and explicit alpha-only
                // overlay opacity so upper tracks don't turn into full-screen opaque black
                // blocks hiding the unfiltered base video on the "Before" side.
                if svc == "qtblend" {
                    return true;
                }
                if svc == "brightness" && child.get_prop("alpha").is_some() {
                    return true;
                }
                return false;
            }
        }
        true
    });
    for child in el.child_elements_mut() {
        strip_non_internal_filters_recursive(child);
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn render_preview_compare_raw(
    proj: &MltProject,
    project_path: &str,
    output_path: &str,
    time_s: f64,
    fps: f64,
    split_position: f64,
) -> AppResult<Value> {
    let melt = find_binary("melt").ok_or_else(|| {
        AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive")
    })?;
    let ffmpeg = find_binary("ffmpeg").ok_or_else(|| {
        AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive")
    })?;

    let split = split_position.clamp(0.1, 0.9);
    let frame = (time_s.max(0.0) * fps).round() as u64;
    let dst = PathBuf::from(output_path);
    if let Some(parent) = dst.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let tmp_dir = std::env::temp_dir().join(format!("kdenlive_cmp_{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&tmp_dir)?;
    let _guard = TempDirGuard(tmp_dir.clone());

    let raw_proj_path = tmp_dir.join("raw.kdenlive");
    let raw_png = tmp_dir.join("raw.png");
    let graded_png = tmp_dir.join("graded.png");

    let mut raw_root = proj.root.clone();
    strip_non_internal_filters_recursive(&mut raw_root);
    let raw_xml = serialize_xml(&raw_root)?;
    fs::write(&raw_proj_path, raw_xml.as_bytes())?;

    render_exact_project_frame(&melt, &norm_path(&raw_proj_path), &raw_png, frame)?;
    render_exact_project_frame(&melt, project_path, &graded_png, frame)?;

    let fc = format!(
        "[0:v]crop=trunc(iw*{split:.4}/2)*2:ih:0:0[left];\
         [1:v][left]overlay=0:0[comp];\
         [comp]drawbox=x=trunc(iw*{split:.4}/2)*2-1:y=0:w=3:h=ih:color=0x38BDF8@0.95:t=fill[out]"
    );
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner", "-i"])
        .arg(&raw_png)
        .arg("-i")
        .arg(&graded_png)
        .args(["-filter_complex", &fc, "-map", "[out]", "-frames:v", "1"])
        .arg(&dst);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 60),
        "ffmpeg compare_raw split preview",
    )?;
    if !out.status.success() || !dst.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!(
            "Falha ao compor preview antes/depois: {stderr}"
        )));
    }

    Ok(json!({
        "status": "preview_compare_rendered",
        "compare_raw": true,
        "split_position": split,
        "left": "raw_unfiltered",
        "right": "graded_filtered",
        "output_path": norm_path(&dst),
        "time_s": (time_s * 1000.0).round() / 1000.0,
        "frame": frame,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{dispatch, filter_tools, list_tools, ToolsetFilter};

    fn tmp_proj_dir(tag: &str) -> (TempDirGuard, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "kdenlive_p4_{}_{}",
            tag,
            Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let proj = dir.join("test.kdenlive");
        (TempDirGuard(dir), proj)
    }

    #[test]
    fn qimage_producer_expands_beyond_five_seconds_on_add_and_trim() {
        let (_g, proj_path) = tmp_proj_dir("qimage");
        let img = proj_path.parent().unwrap().join("slide.png");
        fs::write(&img, b"fake_png").unwrap();

        dispatch(
            "kdenlive_create_project",
            &json!({ "project_path": proj_path.to_str().unwrap(), "preset": "youtube_1080p30" }),
        )
        .unwrap();

        let add = dispatch(
            "kdenlive_add_clip",
            &json!({
                "project_path": proj_path.to_str().unwrap(),
                "media_path": img.to_str().unwrap(),
                "track": "V1",
                "duration": 18.0
            }),
        )
        .unwrap();
        let pid = add["producer_id"].as_str().unwrap();
        let proj = MltProject::load(proj_path.to_str().unwrap()).unwrap();
        let prod = proj.find_producer(pid).unwrap();
        assert_eq!(prod.get_prop("mlt_service").as_deref(), Some("qimage"));
        let out_f: u64 = prod.attr("out").unwrap().parse().unwrap();
        assert!(out_f >= 539, "expected producer out >= 539, got {out_f}");
        let len_f: u64 = prod.get_prop("length").unwrap().parse().unwrap();
        assert!(len_f >= 540, "expected producer length >= 540, got {len_f}");

        // Extend even further with trim_clip
        dispatch(
            "kdenlive_trim_clip",
            &json!({
                "project_path": proj_path.to_str().unwrap(),
                "track": "V1",
                "entry_index": 0,
                "out_tc": 30.0
            }),
        )
        .unwrap();
        let proj2 = MltProject::load(proj_path.to_str().unwrap()).unwrap();
        let out_f2: u64 = proj2.find_producer(pid).unwrap().attr("out").unwrap().parse().unwrap();
        assert!(out_f2 >= 899, "expected producer out >= 899 after trim, got {out_f2}");
    }

    #[test]
    fn undo_and_redo_roundtrip_preserves_state() {
        let (_g, proj_path) = tmp_proj_dir("redo");
        let pstr = proj_path.to_str().unwrap();
        dispatch(
            "kdenlive_create_project",
            &json!({ "project_path": pstr, "preset": "youtube_1080p30" }),
        )
        .unwrap();
        dispatch(
            "kdenlive_add_marker",
            &json!({ "project_path": pstr, "time_tc": 2.0, "comment": "Cap 1" }),
        )
        .unwrap();
        dispatch(
            "kdenlive_undo",
            &json!({ "project_path": pstr, "steps": 1 }),
        )
        .unwrap();

        let snaps = dispatch("kdenlive_list_snapshots", &json!({ "project_path": pstr })).unwrap();
        assert_eq!(snaps["redo_count"].as_u64(), Some(1));

        let redone = dispatch("kdenlive_redo", &json!({ "project_path": pstr })).unwrap();
        assert_eq!(redone["status"], json!("redone"));

        let insp = dispatch("kdenlive_inspect_project", &json!({ "project_path": pstr })).unwrap();
        assert_eq!(insp["markers"].as_array().map(|a| a.len()), Some(1));
        assert!(insp["file_mtime_ms"].as_u64().is_some());
        assert_eq!(insp["kdenlive_lock_detected"], json!(false));
    }

    #[test]
    fn batch_edit_dry_run_and_mtime_conflict_guard() {
        let (_g, proj_path) = tmp_proj_dir("batch_dry");
        let pstr = proj_path.to_str().unwrap();
        dispatch(
            "kdenlive_create_project",
            &json!({ "project_path": pstr, "preset": "youtube_1080p30" }),
        )
        .unwrap();
        let before_bytes = fs::read(&proj_path).unwrap();

        let dry = dispatch(
            "kdenlive_batch_edit",
            &json!({
                "project_path": pstr,
                "dry_run": true,
                "operations": [
                    { "tool": "kdenlive_add_gap", "arguments": { "track": "V1", "duration": 3.0 } },
                    { "tool": "kdenlive_add_marker", "arguments": { "time_tc": 1.0, "comment": "Sim" } }
                ]
            }),
        )
        .unwrap();
        assert_eq!(dry["status"], json!("batch_dry_run"));
        assert_eq!(dry["saved"], json!(false));
        assert!((dry["delta_duration_s"].as_f64().unwrap() - 3.0).abs() < 0.05);
        assert_eq!(fs::read(&proj_path).unwrap(), before_bytes);

        let conflict = dispatch(
            "kdenlive_batch_edit",
            &json!({
                "project_path": pstr,
                "expected_mtime_ms": 1,
                "operations": [
                    { "tool": "kdenlive_add_gap", "arguments": { "track": "V1", "duration": 1.0 } }
                ]
            }),
        );
        assert!(conflict.is_err());
    }

    #[test]
    fn close_gaps_copy_attributes_diff_fades_and_clean_cache() {
        let (_g, proj_path) = tmp_proj_dir("quickwins");
        let pstr = proj_path.to_str().unwrap();
        let img = proj_path.parent().unwrap().join("card.png");
        fs::write(&img, b"png").unwrap();

        dispatch(
            "kdenlive_create_project",
            &json!({ "project_path": pstr, "preset": "youtube_1080p30" }),
        )
        .unwrap();

        dispatch(
            "kdenlive_batch_edit",
            &json!({
                "project_path": pstr,
                "operations": [
                    { "tool": "kdenlive_add_clip", "arguments": { "media_path": img.to_str().unwrap(), "track": "V1", "duration": 2.0 } },
                    { "tool": "kdenlive_add_gap", "arguments": { "track": "V1", "duration": 1.5 } },
                    { "tool": "kdenlive_add_clip", "arguments": { "media_path": img.to_str().unwrap(), "track": "V1", "duration": 2.0 } },
                    { "tool": "kdenlive_add_gap", "arguments": { "track": "A1", "duration": 1.5 } },
                    { "tool": "kdenlive_add_filter", "arguments": { "track": "V1", "entry_index": 0, "mlt_service": "brightness", "params": { "level": "1.1" } } }
                ]
            }),
        )
        .unwrap();

        // Copy attributes from clip 0 to clip 2 on V1
        let cp = dispatch(
            "kdenlive_copy_attributes",
            &json!({
                "project_path": pstr,
                "source_track": "V1",
                "source_entry_index": 0,
                "same_producer_only": true
            }),
        )
        .unwrap();
        assert_eq!(cp["clips_updated"], json!(1));

        // Close gaps on V1 + auto_link A1
        let cg = dispatch(
            "kdenlive_close_gaps",
            &json!({ "project_path": pstr, "track": "V1", "auto_link": true }),
        )
        .unwrap();
        assert_eq!(cg["gaps_removed"], json!(1));
        assert_eq!(cg["linked_results"][0]["gaps_removed"], json!(1));

        // Apply fades to all clips on V1
        let af = dispatch(
            "kdenlive_add_fade",
            &json!({ "project_path": pstr, "track": "V1", "all_clips": true, "fade_in_s": 0.2 }),
        )
        .unwrap();
        assert_eq!(af["clips_updated"], json!(2));

        // Diff against previous snapshot
        let diff = dispatch(
            "kdenlive_diff_project",
            &json!({ "project_path": pstr, "steps_back": 1 }),
        )
        .unwrap();
        assert_eq!(diff["changed"], json!(true));

        // Clean cache dry_run then real
        let mcache = proj_path.parent().unwrap().join(".test.motion_cache");
        fs::create_dir_all(&mcache).unwrap();
        fs::write(mcache.join("dummy.mov"), vec![0u8; 4096]).unwrap();

        let cc_dry = dispatch(
            "kdenlive_clean_cache",
            &json!({ "project_path": pstr, "keep_latest_snapshots": 1, "dry_run": true }),
        )
        .unwrap();
        assert!(cc_dry["reclaimed_bytes"].as_u64().unwrap() >= 4096);
        assert!(mcache.exists());

        let cc_real = dispatch(
            "kdenlive_clean_cache",
            &json!({ "project_path": pstr, "keep_latest_snapshots": 1, "dry_run": false }),
        )
        .unwrap();
        assert_eq!(cc_real["status"], json!("cache_cleaned"));
        assert!(!mcache.exists());
    }

    #[test]
    fn toolset_filter_reduces_tools_cleanly() {
        let full = list_tools();
        let full_count = full.as_array().unwrap().len();
        let minimal = filter_tools(
            full.clone(),
            &ToolsetFilter::from_profile_and_list(Some("minimal"), None),
        );
        let creator = filter_tools(
            full.clone(),
            &ToolsetFilter::from_profile_and_list(Some("creator"), None),
        );
        let min_count = minimal.as_array().unwrap().len();
        let cre_count = creator.as_array().unwrap().len();
        assert!(min_count > 30 && min_count < cre_count && cre_count < full_count);
        assert!(crate::library::providers::USER_AGENT.contains("Lucas-Pizzutti/Kdenlive-MCP"));
    }

    #[test]
    fn upgrade_to_gui_1_1_produces_valid_multi_tractor_project_with_uuid_and_remapped_transitions() {
        let (_g, proj_path) = tmp_proj_dir("gui11");
        let pstr = proj_path.to_str().unwrap();
        let img = proj_path.parent().unwrap().join("frame.png");
        fs::write(&img, b"png").unwrap();

        dispatch(
            "kdenlive_create_project",
            &json!({ "project_path": pstr, "preset": "youtube_1080p30", "video_tracks": 2, "audio_tracks": 2 }),
        )
        .unwrap();
        dispatch(
            "kdenlive_batch_edit",
            &json!({
                "project_path": pstr,
                "operations": [
                    { "tool": "kdenlive_add_clip", "arguments": { "media_path": img.to_str().unwrap(), "track": "V1", "duration": 6.0 } },
                    { "tool": "kdenlive_add_clip", "arguments": { "media_path": img.to_str().unwrap(), "track": "V2", "duration": 2.0, "position_tc": 1.0 } },
                    { "tool": "kdenlive_add_transition", "arguments": { "mlt_service": "luma", "a_track": "V1", "b_track": "V2", "in_tc": 1.0, "out_tc": 2.0 } }
                ]
            }),
        )
        .unwrap();

        let mut proj = MltProject::load(pstr).unwrap();
        assert!(proj.upgrade_to_gui_1_1(), "first upgrade should return true");
        assert!(!proj.upgrade_to_gui_1_1(), "second upgrade must be idempotent no-op");
        proj.save().unwrap();

        let xml = fs::read_to_string(&proj_path).unwrap();
        assert!(xml.contains("kdenlive:uuid"));
        assert!(xml.contains("kdenlive:docproperties.activetimeline"));
        assert!(xml.contains("kdenlive:docproperties.opensequences"));
        assert!(xml.contains("producer=\"black_track\""));
        assert!(xml.contains("kdenlive:projectTractor"));

        // Re-load and validate through MCP validator + inspector
        let val = dispatch("kdenlive_validate_project", &json!({ "project_path": pstr })).unwrap();
        assert_eq!(val["valid"], json!(true), "validation failed: {val}");
        assert_eq!(val["error_count"], json!(0));

        // Verify custom luma transition a_track/b_track were remapped to V1=3, V2=4 (0=black, 1=A2, 2=A1, 3=V1, 4=V2)
        let insp = dispatch("kdenlive_inspect_project", &json!({ "project_path": pstr })).unwrap();
        let ctr = &insp["custom_transitions"][0];
        assert_eq!(ctr["a_track"], json!("3"));
        assert_eq!(ctr["b_track"], json!("4"));
    }

    #[test]
    fn strip_non_internal_filters_preserves_layout_qtblend_and_overlay_alpha() {
        let mut root = XmlElement::new("mlt");
        let mut entry = XmlElement::with_attrs("entry", vec![("producer", "p1".into())]);

        let mut lut = XmlElement::with_attrs("filter", vec![("id", "f_lut".into())]);
        lut.set_prop("mlt_service", "avfilter.lut3d");
        entry.push_child(lut);

        let mut grade = XmlElement::with_attrs("filter", vec![("id", "f_grade".into())]);
        grade.set_prop("mlt_service", "lift_gamma_gain");
        entry.push_child(grade);

        let mut fade = XmlElement::with_attrs("filter", vec![("id", "f_fade".into())]);
        fade.set_prop("mlt_service", "brightness");
        fade.set_prop("level", "0=1;30=0");
        entry.push_child(fade);

        let mut overlay_alpha = XmlElement::with_attrs("filter", vec![("id", "f_alpha".into())]);
        overlay_alpha.set_prop("mlt_service", "brightness");
        overlay_alpha.set_prop("alpha", "0.45");
        overlay_alpha.set_prop("level", "0.45");
        entry.push_child(overlay_alpha);

        let mut pip = XmlElement::with_attrs("filter", vec![("id", "f_pip".into())]);
        pip.set_prop("mlt_service", "qtblend");
        pip.set_prop("rect", "100 100 400 225 1");
        entry.push_child(pip);

        root.push_child(entry);
        strip_non_internal_filters_recursive(&mut root);

        let remaining: Vec<String> = root
            .child_elements()
            .next()
            .unwrap()
            .child_elements()
            .filter_map(|e| e.attr("id").map(str::to_string))
            .collect();
        assert_eq!(remaining, vec!["f_alpha", "f_pip"]);
    }
}
