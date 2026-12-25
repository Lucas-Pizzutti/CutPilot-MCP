use crate::effectcraft::{
    add_motion_graphic_in_project, clean_effectcraft_leftovers,
    list_builtin_effectcraft_templates, motion_assets_dir, render_effectcraft_op,
    require_effectcraft_cli, run_ec_commands_batch,
};
use crate::effects::{detect_beats, find_assets_dir, resolve_asset_file};
use crate::env::{default_timeout_s, run_cmd_timeout};
use crate::error::{AppError, AppResult};
use crate::media::probe_media;
use crate::mlt::{norm_path, parse_srt, parse_xml_time, MltProject, SubtitleCue, XmlElement, XmlNode};
use crate::timecode::{
    exclusive_end_to_inclusive_out, frames_to_seconds, parse_time_value, parse_xml_frame,
    parse_xml_out_exclusive_s, seconds_to_frames,
};
use crate::tools::{
    append_clip_entry, import_media_internal, opt_bool, opt_f64, opt_str, opt_usize,
    push_filter_to_target, req_str,
};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Constants & Native EffectCraft Text Presets Catalog
// ---------------------------------------------------------------------------

pub const NATIVE_TEXT_PRESETS: &[(&str, &str, &str)] = &[
    (
        "typewriter",
        "Typewriter",
        "Characters appear one at a time, hard-edged.",
    ),
    (
        "fadeUpCharacters",
        "Fade Up Characters",
        "Characters fade in while rising into place, left to right.",
    ),
    (
        "bounceInWords",
        "Bounce In Words",
        "Words scale up from nothing with an overshoot, one after another.",
    ),
    (
        "trackingIn",
        "Tracking In",
        "Widely spaced text tightens up while fading in.",
    ),
    (
        "scramble",
        "Scramble",
        "Letters cycle through random characters before settling, left to right.",
    ),
    (
        "blurIn",
        "Blur In",
        "Characters come into focus and fade in, left to right.",
    ),
    (
        "jitter",
        "Jitter",
        "Characters wobble randomly in position and rotation, continuously.",
    ),
    (
        "dropInLines",
        "Drop In Lines",
        "Lines drop from above with a slight rotation, one after another.",
    ),
];

fn normalize_text_preset_id(raw: &str) -> AppResult<&'static str> {
    let needle = raw.trim().to_lowercase();
    for &(id, name, _) in NATIVE_TEXT_PRESETS {
        if id.to_lowercase() == needle || name.to_lowercase() == needle {
            return Ok(id);
        }
    }
    let valid_ids: Vec<&str> = NATIVE_TEXT_PRESETS.iter().map(|(id, _, _)| *id).collect();
    Err(AppError::invalid_arg(format!(
        "text_preset inválido: '{raw}'."
    ))
    .with_hint(format!("Presets válidos: {}.", valid_ids.join(", "))))
}

// ---------------------------------------------------------------------------
// Internal RAII temp workspace & path/metadata helpers
// ---------------------------------------------------------------------------

struct LifecycleTempDir {
    path: PathBuf,
}

impl LifecycleTempDir {
    fn new(prefix: &str) -> AppResult<Self> {
        let path = std::env::temp_dir().join(format!(
            "kdenlive_ec_lc_{prefix}_{}",
            &Uuid::new_v4().simple().to_string()[..10]
        ));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for LifecycleTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn motion_cache_dir(project_path: &Path) -> PathBuf {
    let parent = project_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = project_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("project");
    parent.join(format!(".{stem}.motion_cache"))
}

fn canonical_path_key(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let stripped = replaced.strip_prefix("//?/").unwrap_or(&replaced);
    #[cfg(windows)]
    {
        stripped.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped.to_string()
    }
}

fn sanitize_token(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "motion".to_string()
    } else {
        trimmed.chars().take(36).collect()
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn parse_json_prop(el: &XmlElement, prop_name: &str) -> Value {
    el.get_prop(prop_name)
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null)
}

fn file_mtime_ms_and_size(path: &Path) -> Option<(u128, u64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    Some((mtime_ms, meta.len()))
}

fn entry_size_recursive(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if meta.is_dir() {
        let mut total = 0u64;
        if let Ok(rd) = fs::read_dir(path) {
            for e in rd.flatten() {
                total = total.saturating_add(entry_size_recursive(&e.path()));
            }
        }
        return total;
    }
    0
}

fn resolve_ec_source_file(source: &Value, assets_dir: Option<&str>) -> Option<PathBuf> {
    let src_type = source
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let src_val = source
        .get("value")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;

    match src_type.as_str() {
        "ecproj" | "ectemplate" | "template" | "jsx" => {
            let direct = PathBuf::from(src_val);
            if direct.is_file() {
                return Some(direct);
            }
            resolve_asset_file(
                "motion",
                src_val,
                &["ecproj", "ecprojx", "ectemplate", "jsx"],
                assets_dir,
            )
            .ok()
        }
        _ => None,
    }
}

fn infer_tier(render_opts: &Value) -> &'static str {
    let quality = render_opts
        .get("quality")
        .and_then(Value::as_str)
        .unwrap_or("best")
        .trim()
        .to_lowercase();
    let resolution = render_opts
        .get("resolution")
        .and_then(Value::as_str)
        .unwrap_or("full")
        .trim()
        .to_lowercase();
    if quality == "draft" || matches!(resolution.as_str(), "half" | "third" | "quarter") {
        "draft"
    } else {
        "master"
    }
}

fn format_to_ext(fmt: &str) -> &'static str {
    match fmt.trim().to_lowercase().as_str() {
        "prores" => "mov",
        "webm" => "webm",
        "gif" => "gif",
        "png" => "png",
        _ => "mp4",
    }
}

/// Partial merge of `kdenlive:ec_overrides` (`text_overrides`, `property_overrides`, `template_values`).
fn merge_ec_overrides(existing: &Value, args: &Value) -> Value {
    let mut text_map: Map<String, Value> = existing
        .get("text_overrides")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if let Some(new_texts) = args.get("text_overrides").and_then(Value::as_object) {
        for (k, v) in new_texts {
            if v.is_null() {
                text_map.remove(k);
            } else if let Some(s) = v.as_str() {
                text_map.insert(k.clone(), Value::String(s.to_string()));
            } else {
                text_map.insert(k.clone(), Value::String(v.to_string()));
            }
        }
    }

    let replace_props = opt_bool(args, "replace_property_overrides", false);
    let mut prop_list: Vec<Value> = if replace_props {
        Vec::new()
    } else {
        existing
            .get("property_overrides")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };

    if let Some(new_props) = args.get("property_overrides").and_then(Value::as_array) {
        for item in new_props {
            let key_layer = item.get("layer").and_then(Value::as_str);
            let key_path = item.get("path").and_then(Value::as_str);
            let key_time = item.get("time").and_then(Value::as_f64);
            let existing_pos = if let (Some(l), Some(p)) = (key_layer, key_path) {
                prop_list.iter().position(|old| {
                    old.get("layer").and_then(Value::as_str) == Some(l)
                        && old.get("path").and_then(Value::as_str) == Some(p)
                        && match (old.get("time").and_then(Value::as_f64), key_time) {
                            (Some(a), Some(b)) => (a - b).abs() < 1e-6,
                            (None, None) => true,
                            _ => false,
                        }
                })
            } else {
                None
            };
            if let Some(pos) = existing_pos {
                prop_list[pos] = item.clone();
            } else {
                prop_list.push(item.clone());
            }
        }
    }

    let mut tpl_map: Map<String, Value> = existing
        .get("template_values")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if let Some(new_vals) = args.get("template_values").and_then(Value::as_object) {
        for (k, v) in new_vals {
            if v.is_null() {
                tpl_map.remove(k);
            } else {
                tpl_map.insert(k.clone(), v.clone());
            }
        }
    }

    json!({
        "text_overrides": if text_map.is_empty() { Value::Null } else { Value::Object(text_map) },
        "property_overrides": if prop_list.is_empty() { Value::Null } else { Value::Array(prop_list) },
        "template_values": if tpl_map.is_empty() { Value::Null } else { Value::Object(tpl_map) },
    })
}

/// Partial merge of `kdenlive:ec_render_opts`.
fn merge_ec_render_opts(existing: &Value, args: &Value, proj_fps: f64) -> (Value, Option<f64>) {
    let mut map: Map<String, Value> = existing.as_object().cloned().unwrap_or_default();

    // Ensure baseline defaults exist
    let transparent = args
        .get("transparent")
        .and_then(Value::as_bool)
        .or_else(|| map.get("transparent").and_then(Value::as_bool))
        .unwrap_or(true);
    map.insert("transparent".to_string(), json!(transparent));

    let default_fmt = if transparent { "prores" } else { "h264" };
    let format = opt_str(args, "format")
        .map(|s| s.trim().to_lowercase())
        .or_else(|| {
            map.get("format")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
        })
        .unwrap_or_else(|| default_fmt.to_string());
    map.insert("format".to_string(), json!(format));

    let prores_profile = opt_str(args, "prores_profile")
        .map(|s| s.trim().to_lowercase())
        .or_else(|| {
            map.get("prores_profile")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
        })
        .unwrap_or_else(|| {
            if transparent {
                "4444".to_string()
            } else {
                "standard".to_string()
            }
        });
    map.insert("prores_profile".to_string(), json!(prores_profile));

    if let Some(q) = opt_str(args, "quality") {
        map.insert("quality".to_string(), json!(q.trim().to_lowercase()));
    } else if !map.contains_key("quality") {
        map.insert("quality".to_string(), json!("best"));
    }

    if let Some(res) = opt_str(args, "resolution") {
        map.insert("resolution".to_string(), json!(res.trim().to_lowercase()));
    } else if !map.contains_key("resolution") {
        map.insert("resolution".to_string(), json!("full"));
    }

    if let Some(fit) = opt_str(args, "fit_mode") {
        map.insert("fit_mode".to_string(), json!(fit.trim().to_lowercase()));
    }

    let fps_val = args
        .get("fps")
        .and_then(Value::as_f64)
        .filter(|&f| f > 0.0 && f.is_finite())
        .or_else(|| {
            map.get("fps")
                .and_then(Value::as_f64)
                .filter(|&f| f > 0.0 && f.is_finite())
        })
        .unwrap_or(proj_fps);
    map.insert("fps".to_string(), json!(fps_val));

    if let Some(s) = args.get("start_s").and_then(Value::as_f64) {
        map.insert("start_s".to_string(), json!(s.max(0.0)));
    }

    let requested_dur = args
        .get("duration")
        .filter(|v| !v.is_null())
        .map(|v| parse_time_value(Some(v), proj_fps))
        .filter(|&d| d > 0.04);

    if let Some(e) = args.get("end_s").and_then(Value::as_f64) {
        map.insert("end_s".to_string(), json!(e.max(0.04)));
    } else if let Some(dur) = requested_dur {
        let start_s = map.get("start_s").and_then(Value::as_f64).unwrap_or(0.0);
        map.insert("end_s".to_string(), json!(start_s + dur));
    }

    (Value::Object(map), requested_dur)
}

#[derive(Debug, Clone)]
struct TimelinePlacement {
    track_id: String,
    track_name: String,
    entry_index: usize,
    start_s: f64,
    duration_s: f64,
    in_frame: u64,
    out_frame: u64,
}

fn collect_producer_placements(proj: &MltProject) -> HashMap<String, Vec<TimelinePlacement>> {
    let fps = proj.fps();
    let mut map: HashMap<String, Vec<TimelinePlacement>> = HashMap::new();

    for pl in proj.root.child_elements() {
        if pl.name != "playlist" {
            continue;
        }
        let pl_id = pl.attr("id").unwrap_or("").to_string();
        if pl_id == "main_bin" || proj.is_internal_secondary_playlist(&pl_id) {
            continue;
        }
        let track_name = proj.track_display_name(&pl_id);
        let mut cursor = 0.0f64;
        let mut item_idx = 0usize;

        for child in pl.child_elements() {
            match child.name.as_str() {
                "blank" => {
                    let len_str = child.attr("length").unwrap_or("0");
                    cursor += parse_xml_time(len_str, fps);
                    item_idx += 1;
                }
                "entry" => {
                    let pid = child.attr("producer").unwrap_or("").to_string();
                    let prod = proj.find_producer(&pid);
                    let (in_f, out_f) = proj.entry_frame_range(child);
                    let in_s = child
                        .attr("in")
                        .map(|s| parse_xml_time(s, fps))
                        .unwrap_or(0.0);
                    let out_excl_s = child
                        .attr("out")
                        .map(|s| parse_xml_out_exclusive_s(s, fps))
                        .or_else(|| prod.map(|p| proj.producer_duration_seconds(p)))
                        .unwrap_or(in_s);
                    let dur_s = (out_excl_s - in_s).max(0.0);

                    map.entry(pid).or_default().push(TimelinePlacement {
                        track_id: pl_id.clone(),
                        track_name: track_name.clone(),
                        entry_index: item_idx,
                        start_s: cursor,
                        duration_s: dur_s,
                        in_frame: in_f,
                        out_frame: out_f,
                    });

                    cursor += dur_s;
                    item_idx += 1;
                }
                _ => {}
            }
        }
    }

    map
}

fn check_motion_stale(
    ec_source: &Value,
    resolved_resource: &str,
    assets_dir: Option<&str>,
) -> (bool, Option<String>, Option<String>) {
    let rendered_path = Path::new(resolved_resource);
    let rendered_meta = if !resolved_resource.is_empty() {
        file_mtime_ms_and_size(rendered_path)
    } else {
        None
    };

    let src_type = ec_source
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();

    let resolved_src = resolve_ec_source_file(ec_source, assets_dir);
    let resolved_src_str = resolved_src.as_ref().map(|p| norm_path(p));

    let Some((rendered_mtime, _)) = rendered_meta else {
        return (
            true,
            Some("rendered_file_missing".to_string()),
            resolved_src_str,
        );
    };

    if matches!(
        src_type.as_str(),
        "ecproj" | "ectemplate" | "template" | "jsx"
    ) {
        if let Some(ref src_p) = resolved_src {
            if let Some((src_mtime, _)) = file_mtime_ms_and_size(src_p) {
                if src_mtime > rendered_mtime.saturating_add(1000) {
                    return (
                        true,
                        Some("source_modified_after_render".to_string()),
                        resolved_src_str,
                    );
                }
            }
        } else if src_type != "template" {
            return (
                true,
                Some("source_file_missing".to_string()),
                resolved_src_str,
            );
        } else {
            // For "template", verify whether it is a known builtin before marking missing
            let val = ec_source.get("value").and_then(Value::as_str).unwrap_or("");
            let builtins = list_builtin_effectcraft_templates();
            let is_builtin = builtins.iter().any(|b| {
                b.get("id")
                    .and_then(Value::as_str)
                    .map(|s| s.eq_ignore_ascii_case(val))
                    .unwrap_or(false)
                    || b.get("name")
                        .and_then(Value::as_str)
                        .map(|s| s.eq_ignore_ascii_case(val))
                        .unwrap_or(false)
            });
            if !is_builtin {
                return (
                    true,
                    Some("template_source_missing".to_string()),
                    resolved_src_str,
                );
            }
        }
    }

    (false, None, resolved_src_str)
}

// ---------------------------------------------------------------------------
// 1. kdenlive_list_motion_graphics
// ---------------------------------------------------------------------------

pub fn list_motion_graphics_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let check_stale = opt_bool(args, "check_stale", true);
    let assets_dir = opt_str(args, "assets_dir");

    let proj = MltProject::load(project_path)?;
    let placements_map = collect_producer_placements(&proj);

    let mut items: Vec<Value> = Vec::new();
    let mut stale_count = 0usize;
    let mut draft_count = 0usize;

    for el in proj.root.child_elements() {
        if el.name != "producer" && el.name != "chain" {
            continue;
        }
        let ec_id = el.get_prop("kdenlive:ec_id");
        let raw_source = el.get_prop("kdenlive:ec_source");
        if ec_id.is_none() && raw_source.is_none() {
            continue;
        }

        let producer_id = el.attr("id").unwrap_or("").to_string();
        let ec_source = parse_json_prop(el, "kdenlive:ec_source");
        let ec_comp = el
            .get_prop("kdenlive:ec_comp")
            .unwrap_or_else(|| "-".to_string());
        let ec_overrides = parse_json_prop(el, "kdenlive:ec_overrides");
        let ec_render_opts = parse_json_prop(el, "kdenlive:ec_render_opts");
        let ec_source_hash = el.get_prop("kdenlive:ec_source_hash");
        let ec_tier = el
            .get_prop("kdenlive:ec_tier")
            .unwrap_or_else(|| infer_tier(&ec_render_opts).to_string());

        let resource = el.get_prop("resource").unwrap_or_default();
        let resolved_resource = proj.resolve_resource_path(&resource);
        let rendered_exists = !resolved_resource.is_empty() && Path::new(&resolved_resource).is_file();

        let needs_conform = ec_tier.eq_ignore_ascii_case("draft");
        if needs_conform {
            draft_count += 1;
        }

        let (is_stale, stale_reason, resolved_source_path) = if check_stale {
            check_motion_stale(&ec_source, &resolved_resource, assets_dir)
        } else {
            (false, None, None)
        };
        if is_stale {
            stale_count += 1;
        }

        let prod_placements = placements_map
            .get(&producer_id)
            .cloned()
            .unwrap_or_default();
        let primary = prod_placements.first();

        let placements_json: Vec<Value> = prod_placements
            .iter()
            .map(|p| {
                json!({
                    "track": p.track_id,
                    "track_name": p.track_name,
                    "entry_index": p.entry_index,
                    "start_s": round3(p.start_s),
                    "duration_s": round3(p.duration_s),
                    "in_frame": p.in_frame,
                    "out_frame": p.out_frame,
                })
            })
            .collect();

        items.push(json!({
            "motion_id": ec_id,
            "producer_id": producer_id,
            "clipname": el.get_prop("kdenlive:clipname"),
            "resource": resource,
            "resolved_resource": resolved_resource,
            "rendered_exists": rendered_exists,
            "source": ec_source,
            "resolved_source_path": resolved_source_path,
            "comp": ec_comp,
            "overrides": ec_overrides,
            "render_opts": ec_render_opts,
            "source_hash": ec_source_hash,
            "tier": ec_tier,
            "needs_conform": needs_conform,
            "stale": is_stale,
            "stale_reason": stale_reason,
            "track": primary.map(|p| p.track_id.as_str()),
            "track_name": primary.map(|p| p.track_name.as_str()),
            "entry_index": primary.map(|p| p.entry_index),
            "start_s": primary.map(|p| round3(p.start_s)),
            "duration_s": primary.map(|p| round3(p.duration_s)).unwrap_or_else(|| round3(proj.producer_duration_seconds(el))),
            "in_frame": primary.map(|p| p.in_frame),
            "out_frame": primary.map(|p| p.out_frame),
            "placement_count": placements_json.len(),
            "placements": placements_json,
        }));
    }

    Ok(json!({
        "project_path": norm_path(Path::new(project_path)),
        "check_stale": check_stale,
        "count": items.len(),
        "stale_count": stale_count,
        "draft_count": draft_count,
        "motion_graphics": items,
    }))
}

// ---------------------------------------------------------------------------
// 2. kdenlive_update_motion_graphic (in-place Dynamic Link re-render)
// ---------------------------------------------------------------------------

fn resolve_target_motion_producer(
    proj: &MltProject,
    args: &Value,
) -> AppResult<(String, Option<(String, usize)>)> {
    if let Some(motion_id) = opt_str(args, "motion_id") {
        for el in proj.root.child_elements() {
            if (el.name == "producer" || el.name == "chain")
                && el.get_prop("kdenlive:ec_id").as_deref() == Some(motion_id)
            {
                if let Some(pid) = el.attr("id") {
                    return Ok((pid.to_string(), None));
                }
            }
        }
        return Err(AppError::not_found(format!(
            "Motion graphic com motion_id '{motion_id}' não encontrado no projeto."
        ))
        .with_hint("Use kdenlive_list_motion_graphics para listar os motion_id disponíveis."));
    }

    if let Some(producer_id) = opt_str(args, "producer_id") {
        if proj.find_producer(producer_id).is_some() {
            return Ok((producer_id.to_string(), None));
        }
        return Err(AppError::not_found(format!(
            "Producer '{producer_id}' não encontrado no projeto."
        )));
    }

    if let (Some(track), Some(entry_idx)) = (
        opt_str(args, "track"),
        args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize),
    ) {
        let pl_id = proj.resolve_track_id(track)?;
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", &pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
        let indices = pl.playlist_item_indices();
        let &raw_idx = indices.get(entry_idx).ok_or_else(|| {
            AppError::invalid_arg(format!("entry_index {entry_idx} fora do intervalo em '{pl_id}'."))
        })?;
        let Some(XmlNode::Element(el)) = pl.children.get(raw_idx) else {
            return Err(AppError::xml("Elemento inválido na playlist."));
        };
        if el.name != "entry" {
            return Err(AppError::invalid_arg(format!(
                "entry_index {entry_idx} em '{pl_id}' é '{}', não um clipe ('entry').",
                el.name
            )));
        }
        let pid = el
            .attr("producer")
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::xml("Clipe sem atributo producer."))?;
        return Ok((pid.to_string(), Some((pl_id, entry_idx))));
    }

    Err(AppError::invalid_arg(
        "Informe 'motion_id', 'producer_id' ou ('track' + 'entry_index') para localizar o motion graphic.",
    )
    .with_hint("Use kdenlive_list_motion_graphics para inspecionar os motion graphics do projeto."))
}

pub fn update_motion_graphic_in_project(
    proj: &mut MltProject,
    project_path: &str,
    args: &Value,
) -> AppResult<Value> {
    let fps = proj.fps();
    let proj_w = proj.width();
    let proj_h = proj.height();
    let assets_dir = opt_str(args, "assets_dir");

    let (producer_id, explicit_target_entry) = resolve_target_motion_producer(proj, args)?;

    let (ec_id, ec_source, existing_comp, existing_overrides, existing_render_opts, old_resource, old_dur_s) = {
        let prod = proj.find_producer(&producer_id).ok_or_else(|| {
            AppError::not_found(format!("Producer '{producer_id}' não encontrado."))
        })?;
        let ec_source = parse_json_prop(prod, "kdenlive:ec_source");
        if ec_source.is_null() {
            return Err(AppError::invalid_arg(format!(
                "Producer '{producer_id}' não possui metadados Dynamic Link 'kdenlive:ec_source'."
            ))
            .with_hint("Apenas motion graphics criados por kdenlive_add_motion_graphic (v0.9+) podem ser atualizados in-place."));
        }
        let ec_id = prod
            .get_prop("kdenlive:ec_id")
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let comp = prod
            .get_prop("kdenlive:ec_comp")
            .unwrap_or_else(|| "-".to_string());
        let overrides = parse_json_prop(prod, "kdenlive:ec_overrides");
        let render_opts = parse_json_prop(prod, "kdenlive:ec_render_opts");
        let old_res = prod.get_prop("resource").unwrap_or_default();
        let old_dur = proj.producer_duration_seconds(prod);
        (ec_id, ec_source, comp, overrides, render_opts, old_res, old_dur)
    };

    let comp = opt_str(args, "comp")
        .map(String::from)
        .unwrap_or(existing_comp);
    let merged_overrides = merge_ec_overrides(&existing_overrides, args);
    let (merged_render_opts, requested_dur) = merge_ec_render_opts(&existing_render_opts, args, fps);
    let tier = infer_tier(&merged_render_opts);

    let format = merged_render_opts
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("prores")
        .to_string();
    let ext = format_to_ext(&format);

    let src_file_sig = resolve_ec_source_file(&ec_source, assets_dir)
        .and_then(|p| {
            file_mtime_ms_and_size(&p).map(|(mt, sz)| format!("{}:{sz}:{mt}", norm_path(&p)))
        })
        .unwrap_or_else(|| "-".to_string());

    let mut r_args = Map::new();
    let src_type = ec_source
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let src_val = ec_source.get("value").and_then(Value::as_str).unwrap_or("");
    match src_type.as_str() {
        "template" | "builtin" => {
            r_args.insert("template".to_string(), json!(src_val));
        }
        "ecproj" | "ectemplate" | "jsx" => {
            r_args.insert("ecproj_path".to_string(), json!(src_val));
        }
        "script" => {
            r_args.insert("script".to_string(), json!(src_val));
        }
        "demo" => {
            r_args.insert("use_demo".to_string(), json!(true));
        }
        other => {
            return Err(AppError::invalid_arg(format!(
                "Tipo de fonte EffectCraft desconhecido em kdenlive:ec_source: '{other}'."
            )));
        }
    }

    if comp != "-" && !comp.trim().is_empty() {
        r_args.insert("comp".to_string(), json!(comp));
    }
    r_args.insert("width".to_string(), json!(proj_w));
    r_args.insert("height".to_string(), json!(proj_h));
    r_args.insert("gpu".to_string(), json!(opt_bool(args, "gpu", true)));
    if let Some(ad) = assets_dir {
        r_args.insert("assets_dir".to_string(), json!(ad));
    }

    if let Some(to) = merged_overrides.get("text_overrides").filter(|v| v.is_object()) {
        r_args.insert("text_overrides".to_string(), to.clone());
    }
    if let Some(po) = merged_overrides
        .get("property_overrides")
        .filter(|v| v.is_array())
    {
        r_args.insert("property_overrides".to_string(), po.clone());
    }
    if let Some(tv) = merged_overrides
        .get("template_values")
        .filter(|v| v.is_object())
    {
        r_args.insert("template_values".to_string(), tv.clone());
    }

    if let Some(opts_obj) = merged_render_opts.as_object() {
        for (k, v) in opts_obj {
            if !v.is_null() {
                r_args.insert(k.clone(), v.clone());
            }
        }
    }

    let _ = src_file_sig;
    let _ = ext;
    let (cache_hash, cache_filename) = crate::effectcraft::compute_motion_cache_key_and_filename(
        &Value::Object(r_args.clone()),
        proj_w,
        proj_h,
        fps,
    )?;

    let cache_dir = motion_cache_dir(Path::new(project_path));
    fs::create_dir_all(&cache_dir)?;
    let output_path = cache_dir.join(&cache_filename);
    r_args.insert("output_path".to_string(), json!(norm_path(&output_path)));

    let force_rerender = opt_bool(args, "force_rerender", false);
    let cache_hit = !force_rerender
        && output_path.is_file()
        && fs::metadata(&output_path)
            .map(|m| m.len() > 0)
            .unwrap_or(false);

    let mut render_res: Option<Value> = None;
    if !cache_hit {
        render_res = Some(render_effectcraft_op(&Value::Object(r_args))?);
        clean_effectcraft_leftovers(&cache_dir);
    }

    let norm_out = norm_path(&output_path);
    let new_dur_s = probe_media(&norm_out)
        .ok()
        .and_then(|v| {
            let fmt_d = v
                .get("duration_seconds")
                .and_then(Value::as_f64)
                .filter(|&d| d > 0.0);
            let vid_d = v
                .get("video_duration_seconds")
                .and_then(Value::as_f64)
                .filter(|&d| d > 0.0);
            match (fmt_d, vid_d) {
                (Some(f), Some(vd)) => Some(f.min(vd)),
                (Some(f), None) => Some(f),
                (None, Some(vd)) => Some(vd),
                (None, None) => None,
            }
        })
        .or(requested_dur)
        .unwrap_or_else(|| old_dur_s.max(0.04));

    let new_frames = seconds_to_frames(new_dur_s, fps).max(1);
    let new_out_frame = new_frames.saturating_sub(1);
    let new_out_str = new_out_frame.to_string();

    let overrides_json = serde_json::to_string(&merged_overrides)?;
    let render_opts_json = serde_json::to_string(&merged_render_opts)?;

    // In-place update on <producer> (preserving filters, clipname, and all other XML properties)
    {
        let prod = proj.find_producer_mut(&producer_id).ok_or_else(|| {
            AppError::not_found(format!("Producer '{producer_id}' não encontrado."))
        })?;
        prod.set_attr("out", new_out_str.clone());
        prod.set_prop("length", new_frames.to_string());
        prod.set_prop("resource", norm_out.clone());
        prod.set_prop("kdenlive:ec_id", ec_id.clone());
        prod.set_prop("kdenlive:ec_comp", comp.clone());
        prod.set_prop("kdenlive:ec_overrides", overrides_json);
        prod.set_prop("kdenlive:ec_render_opts", render_opts_json);
        prod.set_prop("kdenlive:ec_source_hash", cache_hash.clone());
        prod.set_prop("kdenlive:ec_tier", tier);
    }

    // Update main_bin entry out attribute
    if let Some(bin) = proj
        .root
        .child_elements_mut()
        .find(|e| e.name == "playlist" && e.attr("id") == Some("main_bin"))
    {
        for entry in bin.child_elements_mut() {
            if entry.name == "entry" && entry.attr("producer") == Some(producer_id.as_str()) {
                entry.set_attr("out", new_out_str.clone());
            }
        }
    }

    // Safely update timeline <entry> out frames when duration explicitly changed or would exceed new media
    let mut updated_entries = 0usize;
    let duration_changed = requested_dur.is_some()
        || args.get("start_s").is_some()
        || args.get("end_s").is_some();

    for pl in proj.root.child_elements_mut() {
        if pl.name != "playlist" {
            continue;
        }
        let pl_id = pl.attr("id").unwrap_or("").to_string();
        if pl_id == "main_bin" {
            continue;
        }
        let mut item_idx = 0usize;
        for child in pl.child_elements_mut() {
            if child.name == "blank" {
                item_idx += 1;
                continue;
            }
            if child.name != "entry" {
                continue;
            }
            let cur_idx = item_idx;
            item_idx += 1;

            if child.attr("producer") != Some(producer_id.as_str()) {
                continue;
            }
            let is_explicit_target = match &explicit_target_entry {
                Some((t_pl, t_idx)) => t_pl == &pl_id && *t_idx == cur_idx,
                None => true,
            };
            let cur_in_f = child
                .attr("in")
                .map(|s| parse_xml_frame(s, fps))
                .unwrap_or(0);
            let cur_out_f = child
                .attr("out")
                .map(|s| parse_xml_frame(s, fps))
                .unwrap_or(new_out_frame);

            let clamped_in_f = cur_in_f.min(new_out_frame);
            if clamped_in_f != cur_in_f {
                child.set_attr("in", clamped_in_f.to_string());
            }

            if duration_changed && is_explicit_target {
                let target_dur_s = requested_dur
                    .map(|d| d.min(new_dur_s).max(0.04))
                    .unwrap_or(new_dur_s);
                let target_out_f = exclusive_end_to_inclusive_out(
                    clamped_in_f,
                    frames_to_seconds(clamped_in_f, fps) + target_dur_s,
                    fps,
                )
                .min(new_out_frame);
                child.set_attr("out", target_out_f.to_string());
                updated_entries += 1;
            } else if cur_out_f > new_out_frame {
                child.set_attr("out", new_out_frame.max(clamped_in_f).to_string());
                updated_entries += 1;
            }
        }
    }

    Ok(json!({
        "status": "motion_graphic_updated",
        "project_path": norm_path(Path::new(project_path)),
        "motion_id": ec_id,
        "producer_id": producer_id,
        "previous_resource": old_resource,
        "rendered_path": norm_out,
        "cache_hit": cache_hit,
        "force_rerender": force_rerender,
        "source_hash": cache_hash,
        "tier": tier,
        "comp": comp,
        "duration_s": round3(new_dur_s),
        "length_frames": new_frames,
        "out_frame": new_out_frame,
        "updated_entries": updated_entries,
        "overrides": merged_overrides,
        "render_opts": merged_render_opts,
        "render": render_res,
    }))
}

#[allow(dead_code)]
pub fn update_motion_graphic_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let mut proj = MltProject::load(project_path)?;
    let res = update_motion_graphic_in_project(&mut proj, project_path, args)?;
    proj.save()?;
    Ok(res)
}

// ---------------------------------------------------------------------------
// 3. kdenlive_clean_motion_cache
// ---------------------------------------------------------------------------

fn collect_project_resources(proj: &MltProject, fallback_parent: &Path, out: &mut HashSet<String>) {
    for el in proj.root.child_elements() {
        if el.name != "producer" && el.name != "chain" {
            continue;
        }
        let Some(raw) = el.get_prop("resource") else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resolved = proj.resolve_resource_path(trimmed);
        if !resolved.is_empty() {
            out.insert(canonical_path_key(&resolved));
        }
        out.insert(canonical_path_key(trimmed));

        let p = Path::new(trimmed);
        if !p.is_absolute() {
            let joined = fallback_parent.join(p);
            out.insert(canonical_path_key(&norm_path(&joined)));
        }
    }
}

pub fn clean_motion_cache_op(args: &Value) -> AppResult<Value> {
    let project_path_str = req_str(args, "project_path")?;
    let dry_run = opt_bool(args, "dry_run", true);
    let keep_referenced_by_snapshots = opt_bool(args, "keep_referenced_by_snapshots", true);

    let proj_path = Path::new(project_path_str);
    let proj_parent = proj_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let cache_dir = motion_cache_dir(proj_path);

    if !cache_dir.is_dir() {
        return Ok(json!({
            "status": if dry_run { "dry_run" } else { "cleaned" },
            "project_path": norm_path(proj_path),
            "cache_dir": norm_path(&cache_dir),
            "cache_exists": false,
            "dry_run": dry_run,
            "keep_referenced_by_snapshots": keep_referenced_by_snapshots,
            "snapshots_scanned": 0,
            "referenced_count": 0,
            "orphan_count": 0,
            "leftover_count": 0,
            "removed_count": 0,
            "freed_bytes": 0,
            "freed_mb": 0.0,
            "orphans": [],
            "kept": [],
        }));
    }

    let proj = MltProject::load(project_path_str)?;
    let mut referenced: HashSet<String> = HashSet::new();
    collect_project_resources(&proj, proj_parent, &mut referenced);

    let mut snapshots_scanned = 0usize;
    if keep_referenced_by_snapshots {
        let hdir = MltProject::history_dir(proj_path);
        if hdir.is_dir() {
            if let Ok(rd) = fs::read_dir(&hdir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if !p.is_file() {
                        continue;
                    }
                    let is_kdenlive = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("kdenlive"))
                        .unwrap_or(false);
                    if !is_kdenlive {
                        continue;
                    }
                    if let Ok(snap) = MltProject::load(&p.to_string_lossy()) {
                        collect_project_resources(&snap, proj_parent, &mut referenced);
                        snapshots_scanned += 1;
                    }
                }
            }
        }
    }

    let mut entries: Vec<PathBuf> = fs::read_dir(&cache_dir)?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();

    let mut orphans: Vec<Value> = Vec::new();
    let mut kept: Vec<Value> = Vec::new();
    let mut leftover_count = 0usize;
    let mut freed_bytes = 0u64;
    let mut removed_count = 0usize;
    let mut remove_errors: Vec<String> = Vec::new();

    for p in entries {
        let fname = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let norm_p = norm_path(&p);
        let key = canonical_path_key(&norm_p);
        let size = entry_size_recursive(&p);

        let is_leftover = fname.starts_with(".effectcraft-cleanup-");
        let is_referenced = !is_leftover && referenced.contains(&key);

        if is_referenced {
            kept.push(json!({
                "file": fname,
                "path": norm_p,
                "size_bytes": size,
            }));
            continue;
        }

        if is_leftover {
            leftover_count += 1;
        }
        let reason = if is_leftover {
            "effectcraft_leftover"
        } else {
            "unreferenced_cache_file"
        };

        let mut removed = false;
        if !dry_run {
            let rm_res = if p.is_dir() {
                fs::remove_dir_all(&p)
            } else {
                fs::remove_file(&p)
            };
            match rm_res {
                Ok(()) => {
                    removed = true;
                    removed_count += 1;
                }
                Err(e) => {
                    remove_errors.push(format!("{fname}: {e}"));
                }
            }
        }

        freed_bytes = freed_bytes.saturating_add(size);
        orphans.push(json!({
            "file": fname,
            "path": norm_p,
            "size_bytes": size,
            "reason": reason,
            "removed": removed,
        }));
    }

    if !dry_run {
        clean_effectcraft_leftovers(&cache_dir);
    }

    let freed_mb = round3(freed_bytes as f64 / (1024.0 * 1024.0));

    Ok(json!({
        "status": if dry_run { "dry_run" } else { "cleaned" },
        "project_path": norm_path(proj_path),
        "cache_dir": norm_path(&cache_dir),
        "cache_exists": true,
        "dry_run": dry_run,
        "keep_referenced_by_snapshots": keep_referenced_by_snapshots,
        "snapshots_scanned": snapshots_scanned,
        "referenced_count": kept.len(),
        "orphan_count": orphans.len(),
        "leftover_count": leftover_count,
        "removed_count": removed_count,
        "freed_bytes": freed_bytes,
        "freed_mb": freed_mb,
        "orphans": orphans,
        "kept": kept,
        "errors": remove_errors,
    }))
}

// ---------------------------------------------------------------------------
// 4. kdenlive_add_stinger_transition
// ---------------------------------------------------------------------------

fn lookup_catalog_duration(template_name: &str) -> Option<f64> {
    let cat = motion_catalog_resource_json();
    let needle = template_name.trim().to_lowercase();
    if let Some(arr) = cat
        .get("catalog")
        .and_then(|c| c.get("templates"))
        .and_then(Value::as_array)
    {
        for item in arr {
            let matches_name = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase() == needle)
                .unwrap_or(false);
            if matches_name {
                if let Some(d) = item
                    .get("duration_s")
                    .or_else(|| item.get("duration"))
                    .and_then(Value::as_f64)
                    .filter(|&d| d > 0.04)
                {
                    return Some(d);
                }
            }
        }
    }
    if let Some(arr) = cat.get("builtin_templates").and_then(Value::as_array) {
        for item in arr {
            let matches_name = item
                .get("id")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase() == needle)
                .unwrap_or(false)
                || item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase() == needle)
                    .unwrap_or(false);
            if matches_name {
                if let Some(d) = item
                    .get("duration")
                    .or_else(|| item.get("duration_s"))
                    .and_then(Value::as_f64)
                    .filter(|&d| d > 0.04)
                {
                    return Some(d);
                }
            }
        }
    }
    None
}

/// Adjusts the blank immediately preceding the last entry on `pl_id` so the entry starts at `target_pos_s`.
/// Only modifies/removes a preceding blank when `inserted_new_blank == true` (so pre-existing blanks are never altered).
fn realign_trailing_entry_start(
    proj: &mut MltProject,
    pl_id: &str,
    entry_index: usize,
    cur_dur_before_insert: f64,
    target_pos_s: f64,
    inserted_new_blank: bool,
) -> AppResult<f64> {
    let fps = proj.fps();
    let desired_pos = target_pos_s.max(cur_dur_before_insert);
    let gap_s = (desired_pos - cur_dur_before_insert).max(0.0);
    let desired_blank_frames = seconds_to_frames(gap_s, fps);

    let pl = proj.playlist_mut(pl_id)?;
    let indices = pl.playlist_item_indices();
    if indices.last().copied().is_none() || entry_index != indices.len().saturating_sub(1) {
        return Ok(desired_pos);
    }

    let entry_raw_idx = indices[entry_index];
    let has_our_blank = inserted_new_blank && entry_index > 0 && {
        let prev_raw_idx = indices[entry_index - 1];
        matches!(pl.children.get(prev_raw_idx), Some(XmlNode::Element(el)) if el.name == "blank")
    };

    if desired_blank_frames == 0 {
        if has_our_blank {
            let prev_raw_idx = indices[entry_index - 1];
            pl.children.remove(prev_raw_idx);
        }
        Ok(cur_dur_before_insert)
    } else if has_our_blank {
        let prev_raw_idx = indices[entry_index - 1];
        if let Some(XmlNode::Element(blank_el)) = pl.children.get_mut(prev_raw_idx) {
            blank_el.set_attr("length", desired_blank_frames.to_string());
        }
        Ok(cur_dur_before_insert + frames_to_seconds(desired_blank_frames, fps))
    } else {
        pl.children.insert(
            entry_raw_idx,
            XmlNode::Element(XmlElement::with_attrs(
                "blank",
                vec![("length", desired_blank_frames.to_string())],
            )),
        );
        Ok(cur_dur_before_insert + frames_to_seconds(desired_blank_frames, fps))
    }
}

pub fn add_stinger_transition_in_project(
    proj: &mut MltProject,
    project_path: &str,
    args: &Value,
) -> AppResult<Value> {
    let fps = proj.fps();
    let cut_val = args
        .get("cut_tc")
        .filter(|v| !v.is_null())
        .ok_or_else(|| {
            AppError::invalid_arg("Parâmetro obrigatório ausente: 'cut_tc' (instante do corte).")
        })?;
    let cut_s = parse_time_value(Some(cut_val), fps);
    let cover_frame_ratio = opt_f64(args, "cover_frame_ratio", 0.5).clamp(0.05, 0.95);
    let track = opt_str(args, "track").unwrap_or("V2");
    let base_track = opt_str(args, "base_track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;

    let has_explicit_source = opt_str(args, "ecproj_path").is_some()
        || opt_str(args, "script").is_some()
        || opt_bool(args, "use_demo", false);
    let template_opt = opt_str(args, "template").or_else(|| {
        if has_explicit_source {
            None
        } else {
            Some("stinger_wipe_modern")
        }
    });

    // Estimate duration before inserting to minimize adjustment; realigned precisely after render
    let explicit_dur = args
        .get("duration")
        .filter(|v| !v.is_null())
        .map(|v| parse_time_value(Some(v), fps))
        .filter(|&d| d > 0.04);
    let est_dur_s = explicit_dur
        .or_else(|| {
            let s = args.get("start_s").and_then(Value::as_f64);
            let e = args.get("end_s").and_then(Value::as_f64);
            match (s, e) {
                (Some(st), Some(en)) if en > st + 0.04 => Some(en - st),
                _ => None,
            }
        })
        .or_else(|| template_opt.and_then(lookup_catalog_duration))
        .unwrap_or(1.2);

    let est_pos_s = (cut_s - est_dur_s * cover_frame_ratio).max(0.0);
    let cur_dur_before = proj.playlist_duration(&pl_id);
    let item_count_before = proj
        .root
        .find_child_with_attr("playlist", "id", &pl_id)
        .map(|pl| pl.playlist_item_indices().len())
        .unwrap_or(0);

    let mut mg_args = Map::new();
    mg_args.insert("project_path".to_string(), json!(project_path));
    mg_args.insert("track".to_string(), json!(track));
    mg_args.insert("base_track".to_string(), json!(base_track));
    mg_args.insert("position_tc".to_string(), json!(est_pos_s));
    mg_args.insert("blend_mode".to_string(), json!("normal"));
    mg_args.insert("transparent".to_string(), json!(true));
    mg_args.insert(
        "clamp_to_video".to_string(),
        json!(opt_bool(args, "clamp_to_video", true)),
    );

    if let Some(t) = template_opt {
        mg_args.insert("template".to_string(), json!(t));
    }
    for key in [
        "ecproj_path",
        "script",
        "use_demo",
        "comp",
        "text_overrides",
        "property_overrides",
        "template_values",
        "quality",
        "resolution",
        "fit_mode",
        "format",
        "prores_profile",
        "gpu",
        "duration",
        "start_s",
        "end_s",
        "assets_dir",
    ] {
        if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
            mg_args.insert(key.to_string(), v.clone());
        }
    }

    let mut mg_res = add_motion_graphic_in_project(proj, project_path, &Value::Object(mg_args))?;

    let actual_dur_s = mg_res
        .get("duration_s")
        .and_then(Value::as_f64)
        .filter(|&d| d > 0.04)
        .or_else(|| {
            mg_res
                .get("rendered_path")
                .and_then(Value::as_str)
                .and_then(|p| probe_media(p).ok())
                .and_then(|info| info.get("duration_seconds").and_then(Value::as_f64))
                .filter(|&d| d > 0.04)
        })
        .unwrap_or(est_dur_s);

    let exact_pos_s = (cut_s - actual_dur_s * cover_frame_ratio).max(0.0);
    let mut final_start_s = mg_res
        .get("actual_start_s")
        .and_then(Value::as_f64)
        .unwrap_or(exact_pos_s);

    let item_count_after = proj
        .root
        .find_child_with_attr("playlist", "id", &pl_id)
        .map(|pl| pl.playlist_item_indices().len())
        .unwrap_or(item_count_before);
    let inserted_new_blank = item_count_after >= item_count_before + 2;

    if (exact_pos_s - final_start_s).abs() > (0.5 / fps.max(1.0)) && exact_pos_s >= cur_dur_before {
        if let Some(entry_idx) = mg_res.get("entry_index").and_then(Value::as_u64) {
            if let Ok(realigned_s) = realign_trailing_entry_start(
                proj,
                &pl_id,
                entry_idx as usize,
                cur_dur_before,
                exact_pos_s,
                inserted_new_blank,
            ) {
                final_start_s = realigned_s;
                mg_res["actual_start_s"] = json!(round3(final_start_s));
            }
        }
    }

    // Optional SFX aligned with stinger start
    let mut sfx_res: Option<Value> = None;
    if let Some(sfx_input) = opt_str(args, "sfx") {
        let sfx_path = resolve_asset_file(
            "sfx",
            sfx_input,
            &["wav", "mp3", "flac", "ogg", "m4a"],
            opt_str(args, "assets_dir"),
        )?;
        let sfx_path_str = norm_path(&sfx_path);
        let sfx_track = opt_str(args, "sfx_track").unwrap_or("A2");
        let sfx_pl_id = proj.resolve_track_id(sfx_track)?;
        let sfx_volume_db = opt_f64(args, "sfx_volume_db", -6.0).clamp(-70.0, 24.0);

        let (sfx_pid, sfx_full_dur, _) = import_media_internal(proj, &sfx_path_str, None, None)?;
        let mut sfx_dur = sfx_full_dur.max(0.04);
        let v_dur = proj.video_duration_seconds();
        if v_dur > 0.0 && final_start_s < v_dur && final_start_s + sfx_dur > v_dur {
            sfx_dur = (v_dur - final_start_s).max(0.04);
        }

        let (sfx_entry_idx, sfx_in_f, sfx_out_f, sfx_actual_start, sfx_pos_adj) =
            append_clip_entry(proj, &sfx_pl_id, &sfx_pid, 0.0, sfx_dur, Some(final_start_s))?;

        let mut vol_params = Map::new();
        vol_params.insert("level".to_string(), json!((sfx_volume_db * 100.0).round() / 100.0));
        let (_, vol_flt_id) = push_filter_to_target(
            proj,
            &sfx_pl_id,
            Some(sfx_entry_idx),
            "volume",
            &vol_params,
            None,
            None,
        )?;

        sfx_res = Some(json!({
            "sfx_path": sfx_path_str,
            "producer_id": sfx_pid,
            "track": sfx_pl_id,
            "entry_index": sfx_entry_idx,
            "actual_start_s": round3(sfx_actual_start),
            "position_adjusted": sfx_pos_adj,
            "duration_s": round3(sfx_dur),
            "volume_db": sfx_volume_db,
            "volume_filter_id": vol_flt_id,
            "in": sfx_in_f,
            "out": sfx_out_f,
        }));
    }

    Ok(json!({
        "status": "stinger_transition_added",
        "project_path": norm_path(Path::new(project_path)),
        "cut_s": round3(cut_s),
        "cover_frame_ratio": cover_frame_ratio,
        "stinger_duration_s": round3(actual_dur_s),
        "position_s": round3(final_start_s),
        "cover_time_s": round3(final_start_s + actual_dur_s * cover_frame_ratio),
        "track": pl_id,
        "motion_graphic": mg_res,
        "sfx": sfx_res,
    }))
}

#[allow(dead_code)]
pub fn add_stinger_transition_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let mut proj = MltProject::load(project_path)?;
    let res = add_stinger_transition_in_project(&mut proj, project_path, args)?;
    proj.save()?;
    Ok(res)
}

// ---------------------------------------------------------------------------
// 5. kdenlive_sync_motion_graphics (markers | beats | subtitles)
// ---------------------------------------------------------------------------

fn extract_batch_steps(val: &Value) -> Option<&[Value]> {
    val.as_array()
        .map(Vec::as_slice)
        .or_else(|| val.get("results").and_then(Value::as_array).map(Vec::as_slice))
        .or_else(|| val.get("steps").and_then(Value::as_array).map(Vec::as_slice))
        .or_else(|| val.get("output").and_then(Value::as_array).map(Vec::as_slice))
}

/// Discovers text layer names for a template from catalog.json or `effectcraft-cli info`.
fn discover_template_text_layers(template_name: &str, assets_dir: Option<&str>) -> Vec<String> {
    let needle = template_name.trim().to_lowercase();
    let cat = motion_catalog_resource_json();

    if let Some(arr) = cat
        .get("catalog")
        .and_then(|c| c.get("templates"))
        .and_then(Value::as_array)
    {
        for item in arr {
            let matches_id = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase() == needle)
                .unwrap_or(false);
            if matches_id {
                if let Some(layers) = item
                    .get("text_layers")
                    .or_else(|| item.get("editable_text_layers"))
                    .and_then(Value::as_array)
                {
                    let names: Vec<String> = layers
                        .iter()
                        .filter_map(|v| {
                            v.as_str()
                                .map(String::from)
                                .or_else(|| v.get("layer").and_then(Value::as_str).map(String::from))
                                .or_else(|| v.get("name").and_then(Value::as_str).map(String::from))
                        })
                        .collect();
                    if !names.is_empty() {
                        return names;
                    }
                }
                if let Some(controls) = item.get("controls").and_then(Value::as_array) {
                    let names: Vec<String> = controls
                        .iter()
                        .filter(|c| {
                            c.get("path")
                                .and_then(Value::as_str)
                                .map(|p| p.contains("sourceText"))
                                .unwrap_or(false)
                        })
                        .filter_map(|c| c.get("layer").and_then(Value::as_str).map(String::from))
                        .collect();
                    if !names.is_empty() {
                        return names;
                    }
                }
            }
        }
    }

    // Fallback: inspect .ecproj directly via effectcraft-cli info
    if let Ok(path) = resolve_asset_file(
        "motion",
        template_name,
        &["ecproj", "ecprojx"],
        assets_dir,
    ) {
        if let Ok(cli) = require_effectcraft_cli() {
            if let Ok(batch) = run_ec_commands_batch(
                &cli,
                Some(&path),
                &[json!({ "command": "comp.info", "params": {} })],
                false,
                None,
                false,
            ) {
                if let Some(layers) = extract_batch_steps(&batch)
                    .and_then(|a| a.first())
                    .and_then(|step| step.get("result"))
                    .and_then(|r| r.get("layers"))
                    .and_then(Value::as_array)
                {
                    let names: Vec<String> = layers
                        .iter()
                        .filter(|l| {
                            l.get("type")
                                .and_then(Value::as_str)
                                .map(|t| t.eq_ignore_ascii_case("text"))
                                .unwrap_or(false)
                        })
                        .filter_map(|l| l.get("name").and_then(Value::as_str).map(String::from))
                        .collect();
                    if !names.is_empty() {
                        return names;
                    }
                }
            }
        }
    }

    Vec::new()
}

fn build_marker_text_overrides(
    discovered_layers: &[String],
    title_text: &str,
    chapter_num: usize,
    style_overrides: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    let mut map = Map::new();

    if let Some(so) = style_overrides {
        if let Some(tl) = so.get("title_layer").and_then(Value::as_str) {
            map.insert(tl.to_string(), json!(title_text));
        }
        if let Some(sl) = so.get("subtitle_layer").and_then(Value::as_str) {
            let sub_val = if sl.to_lowercase().contains("num") {
                format!("{chapter_num:02}")
            } else {
                format!("Capítulo {chapter_num:02}")
            };
            map.insert(sl.to_string(), json!(sub_val));
        }
        if !map.is_empty() {
            return map;
        }
    }

    if !discovered_layers.is_empty() {
        let primary = discovered_layers
            .iter()
            .find(|l| {
                let low = l.to_lowercase();
                low.contains("title") || low.contains("headline") || low.contains("main")
            })
            .or_else(|| discovered_layers.first());

        if let Some(p) = primary {
            map.insert(p.clone(), json!(title_text));
        }

        let secondary = discovered_layers.iter().find(|l| {
            if Some(*l) == primary {
                return false;
            }
            let low = l.to_lowercase();
            low.contains("sub") || low.contains("num") || low.contains("tag") || low.contains("label")
        });
        if let Some(s) = secondary {
            let low = s.to_lowercase();
            let val = if low.contains("num") {
                format!("{chapter_num:02}")
            } else {
                format!("Capítulo {chapter_num:02}")
            };
            map.insert(s.clone(), json!(val));
        }
        return map;
    }

    // Safe fallback when template could not be introspected
    map.insert("Title".to_string(), json!(title_text));
    map
}

fn parse_hex_rgb_01(raw: &str, fallback: [f64; 3]) -> [f64; 3] {
    let s = raw.trim();
    let hex = s
        .strip_prefix('#')
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    let h = if hex.len() == 8 { &hex[2..8] } else { hex };
    if h.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        ) {
            return [r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0];
        }
    }
    fallback
}

fn escape_js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' => {}
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

/// Builds a verified EffectCraft ExtendScript (JSX) that creates a transparent kinetic subtitle comp.
fn build_subtitles_jsx(
    cues: &[SubtitleCue],
    text_preset: &str,
    style_overrides: Option<&Map<String, Value>>,
    proj_h: u32,
) -> String {
    let total_dur = cues
        .iter()
        .map(|c| c.end_s)
        .fold(0.5f64, f64::max)
        + 0.25;

    let default_font_size = ((proj_h as f64) * 0.052).round().clamp(28.0, 120.0);
    let font_size = style_overrides
        .and_then(|m| m.get("font_size").and_then(Value::as_f64))
        .unwrap_or(default_font_size)
        .clamp(12.0, 240.0);
    let y_ratio = style_overrides
        .and_then(|m| m.get("y_ratio").and_then(Value::as_f64))
        .unwrap_or(0.84)
        .clamp(0.08, 0.96);
    let stroke_width = style_overrides
        .and_then(|m| m.get("stroke_width").and_then(Value::as_f64))
        .unwrap_or((font_size * 0.08).clamp(2.0, 10.0));
    let fill_rgb = style_overrides
        .and_then(|m| m.get("color").and_then(Value::as_str))
        .map(|c| parse_hex_rgb_01(c, [1.0, 1.0, 1.0]))
        .unwrap_or([1.0, 1.0, 1.0]);
    let stroke_rgb = style_overrides
        .and_then(|m| m.get("stroke_color").and_then(Value::as_str))
        .map(|c| parse_hex_rgb_01(c, [0.0, 0.0, 0.0]))
        .unwrap_or([0.0, 0.0, 0.0]);
    let uppercase = style_overrides
        .and_then(|m| m.get("uppercase").and_then(Value::as_bool))
        .unwrap_or(false);

    // Preset-specific smooth animation expressions verified in EffectCraft JS engine
    let (scale_expr, pos_expr, rot_expr) = match text_preset {
        "bounceInWords" => (
            "var d = Math.max(0, time - inPoint); var t = Math.min(1, d / 0.22); var c1 = 1.70158; var c3 = c1 + 1; var k = 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2); var s = 68 + 32 * k; [s, s];",
            "value",
            "0",
        ),
        "fadeUpCharacters" => (
            "[100, 100]",
            "var d = Math.max(0, time - inPoint); var t = Math.min(1, d / 0.25); var ease = 1 - Math.pow(1 - t, 3); [value[0], value[1] + (1 - ease) * 34];",
            "0",
        ),
        "dropInLines" => (
            "[100, 100]",
            "var d = Math.max(0, time - inPoint); var t = Math.min(1, d / 0.24); var ease = 1 - Math.pow(1 - t, 3); [value[0], value[1] - (1 - ease) * 42];",
            "var d = Math.max(0, time - inPoint); var t = Math.min(1, d / 0.24); (1 - (1 - Math.pow(1 - t, 3))) * -3.5;",
        ),
        "jitter" => (
            "[100, 100]",
            "[value[0] + Math.sin(time * 24) * 3.0, value[1] + Math.cos(time * 29) * 2.5]",
            "Math.sin(time * 19) * 1.2",
        ),
        "trackingIn" | "blurIn" => (
            "var d = Math.max(0, time - inPoint); var t = Math.min(1, d / 0.28); var ease = 1 - Math.pow(1 - t, 3); var s = 112 - 12 * ease; [s, s];",
            "value",
            "0",
        ),
        // typewriter, scramble & fallback: crisp pop-in + clean hold
        _ => (
            "var d = Math.max(0, time - inPoint); var t = Math.min(1, d / 0.14); var ease = 1 - Math.pow(1 - t, 3); var s = 92 + 8 * ease; [s, s];",
            "value",
            "0",
        ),
    };

    let mut js = String::new();
    js.push_str("app.beginUndoGroup(\"Kdenlive Kinetic Subtitles\");\n");
    js.push_str("var w = typeof KDENLIVE_WIDTH !== \"undefined\" ? KDENLIVE_WIDTH : 1920;\n");
    js.push_str("var h = typeof KDENLIVE_HEIGHT !== \"undefined\" ? KDENLIVE_HEIGHT : 1080;\n");
    js.push_str("var fps = typeof KDENLIVE_FPS !== \"undefined\" ? KDENLIVE_FPS : 30;\n");
    js.push_str(&format!(
        "var comp = app.project.items.addComp(\"Kinetic_Subtitles\", w, h, 1.0, {total_dur:.3}, fps);\n"
    ));
    js.push_str(&format!(
        "var baseY = Math.round(h * {y_ratio:.4});\n\
         var baseX = Math.round(w * 0.5);\n"
    ));

    js.push_str("var cues = [\n");
    for cue in cues {
        let text = if uppercase {
            cue.text.to_uppercase()
        } else {
            cue.text.clone()
        };
        js.push_str(&format!(
            "  {{ s: {:.3}, e: {:.3}, t: \"{}\" }},\n",
            cue.start_s.max(0.0),
            cue.end_s.max(cue.start_s + 0.08),
            escape_js_string(&text)
        ));
    }
    js.push_str("];\n\n");

    js.push_str(&format!(
        "for (var i = 0; i < cues.length; i++) {{\n\
           var c = cues[i];\n\
           var layer = comp.layers.addText(c.t);\n\
           layer.name = \"Sub_\" + (i + 1);\n\
           var doc = layer.property(\"Source Text\").value;\n\
           doc.fontSize = {font_size:.1};\n\
           doc.fillColor = [{:.4}, {:.4}, {:.4}];\n\
           doc.strokeColor = [{:.4}, {:.4}, {:.4}];\n\
           doc.strokeWidth = {stroke_width:.2};\n\
           doc.applyStroke = true;\n\
           doc.justification = ParagraphJustification.CENTER_JUSTIFY;\n\
           layer.property(\"Source Text\").setValue(doc);\n\
           layer.inPoint = c.s;\n\
           layer.outPoint = c.e;\n\
           layer.transform.position.setValue([baseX, baseY]);\n\
           var dur = Math.max(0.08, c.e - c.s);\n\
           var fadeIn = Math.min(0.14, dur * 0.25);\n\
           var fadeOut = Math.min(0.12, dur * 0.2);\n\
           layer.transform.opacity.setValueAtTime(c.s, 0);\n\
           layer.transform.opacity.setValueAtTime(c.s + fadeIn, 100);\n\
           layer.transform.opacity.setValueAtTime(Math.max(c.s + fadeIn, c.e - fadeOut), 100);\n\
           layer.transform.opacity.setValueAtTime(c.e, 0);\n\
           layer.transform.scale.expression = \"{}\";\n\
           layer.transform.position.expression = \"{}\";\n\
           layer.transform.rotation.expression = \"{}\";\n\
         }}\n\
         app.endUndoGroup();\n",
        fill_rgb[0],
        fill_rgb[1],
        fill_rgb[2],
        stroke_rgb[0],
        stroke_rgb[1],
        stroke_rgb[2],
        escape_js_string(scale_expr),
        escape_js_string(pos_expr),
        escape_js_string(rot_expr),
    ));

    js
}

fn find_first_media_file_in_project(proj: &MltProject) -> Option<String> {
    for el in proj.root.child_elements() {
        if el.name != "producer" && el.name != "chain" {
            continue;
        }
        if el.attr("id") == Some("black_track") {
            continue;
        }
        let Some(res) = el.get_prop("resource") else {
            continue;
        };
        let resolved = proj.resolve_resource_path(&res);
        if !resolved.is_empty() && Path::new(&resolved).is_file() {
            return Some(resolved);
        }
    }
    None
}

pub fn sync_motion_graphics_in_project(
    proj: &mut MltProject,
    project_path: &str,
    args: &Value,
) -> AppResult<Value> {
    let mode = req_str(args, "mode")?.trim().to_lowercase();
    let track = opt_str(args, "track").unwrap_or("V2");
    let base_track = opt_str(args, "base_track").unwrap_or("V1");
    let max_items = opt_usize(args, "max_items", 20).clamp(1, 50);
    let duration = opt_f64(args, "duration", 3.0).clamp(0.1, 60.0);
    let assets_dir = opt_str(args, "assets_dir");
    let style_overrides = args.get("style_overrides").and_then(Value::as_object);
    let fps = proj.fps();

    match mode.as_str() {
        "markers" => {
            let template = opt_str(args, "template").unwrap_or("chapter_title_card");
            let guides: Vec<Value> = proj
                .root
                .find_child_with_attr("playlist", "id", "main_bin")
                .and_then(|b| b.get_prop("kdenlive:docproperties.guides"))
                .and_then(|g| serde_json::from_str(&g).ok())
                .unwrap_or_default();

            if guides.is_empty() {
                return Err(AppError::invalid_arg(
                    "Nenhum marcador/guia encontrado em kdenlive:docproperties.guides.",
                )
                .with_hint("Adicione marcadores com kdenlive_add_marker antes de sincronizar motion graphics."));
            }

            let mut markers: Vec<(f64, String)> = guides
                .iter()
                .enumerate()
                .map(|(i, g)| {
                    let pos_f = g.get("pos").and_then(Value::as_u64).unwrap_or(0);
                    let t_s = frames_to_seconds(pos_f, fps);
                    let comment = g
                        .get("comment")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .unwrap_or_else(|| format!("Capítulo {}", i + 1));
                    (t_s, comment)
                })
                .collect();
            markers.sort_by(|a, b| a.0.total_cmp(&b.0));

            let discovered_layers = discover_template_text_layers(template, assets_dir);
            let mut inserted: Vec<Value> = Vec::new();
            let mut skipped_overlaps = 0usize;
            let mut last_end_s = -1.0f64;

            for (idx, (t_s, comment)) in markers.iter().enumerate() {
                if inserted.len() >= max_items {
                    break;
                }
                if *t_s < last_end_s - 0.01 {
                    skipped_overlaps += 1;
                    continue;
                }
                let max_slot_dur = if idx + 1 < markers.len() {
                    let gap_to_next = markers[idx + 1].0 - *t_s;
                    if gap_to_next > 0.25 {
                        duration.min((gap_to_next - 0.04).max(0.25))
                    } else {
                        duration
                    }
                } else {
                    duration
                };

                let text_overrides = build_marker_text_overrides(
                    &discovered_layers,
                    comment,
                    inserted.len() + 1,
                    style_overrides,
                );

                let mut mg_args = Map::new();
                mg_args.insert("project_path".to_string(), json!(project_path));
                mg_args.insert("template".to_string(), json!(template));
                mg_args.insert("track".to_string(), json!(track));
                mg_args.insert("base_track".to_string(), json!(base_track));
                mg_args.insert("position_tc".to_string(), json!(*t_s));
                mg_args.insert("duration".to_string(), json!(max_slot_dur));
                mg_args.insert("blend_mode".to_string(), json!("normal"));
                mg_args.insert("text_overrides".to_string(), Value::Object(text_overrides));

                for key in ["quality", "resolution", "format", "prores_profile", "gpu", "assets_dir"]
                {
                    if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
                        mg_args.insert(key.to_string(), v.clone());
                    }
                }

                let res = add_motion_graphic_in_project(proj, project_path, &Value::Object(mg_args))?;
                let actual_start = res
                    .get("actual_start_s")
                    .and_then(Value::as_f64)
                    .unwrap_or(*t_s);
                let actual_dur = res
                    .get("duration_s")
                    .and_then(Value::as_f64)
                    .unwrap_or(max_slot_dur);
                last_end_s = actual_start + actual_dur;

                inserted.push(json!({
                    "marker_time_s": round3(*t_s),
                    "comment": comment,
                    "actual_start_s": round3(actual_start),
                    "duration_s": round3(actual_dur),
                    "producer_id": res.get("producer_id"),
                    "motion_id": res.get("motion_id"),
                    "entry_index": res.get("entry_index"),
                }));
            }

            Ok(json!({
                "status": "motion_graphics_synced",
                "mode": "markers",
                "project_path": norm_path(Path::new(project_path)),
                "template": template,
                "track": track,
                "total_markers": markers.len(),
                "inserted_count": inserted.len(),
                "skipped_overlaps": skipped_overlaps,
                "items": inserted,
            }))
        }

        "beats" => {
            let template = opt_str(args, "template").unwrap_or("callout_badge");
            let min_beat_strength = opt_f64(args, "min_beat_strength", 0.65).clamp(0.0, 1.0);
            let sensitivity = opt_f64(args, "sensitivity", 1.35).clamp(1.05, 4.0);

            let media_path = opt_str(args, "beats_source_media")
                .map(String::from)
                .or_else(|| find_first_media_file_in_project(proj))
                .ok_or_else(|| {
                    AppError::invalid_arg(
                        "Parâmetro 'beats_source_media' ausente e nenhuma mídia encontrada no projeto.",
                    )
                    .with_hint("Informe beats_source_media apontando para o arquivo de áudio/vídeo.")
                })?;

            let beats_doc = detect_beats(&media_path, sensitivity, 0.25)?;
            let raw_beats = beats_doc
                .get("beats")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            let mut strong_beats: Vec<(f64, f64)> = raw_beats
                .iter()
                .filter_map(|b| {
                    let t = b.get("time_s").and_then(Value::as_f64)?;
                    let st = b.get("strength").and_then(Value::as_f64).unwrap_or(0.0);
                    if st >= min_beat_strength {
                        Some((t, st))
                    } else {
                        None
                    }
                })
                .collect();
            strong_beats.sort_by(|a, b| a.0.total_cmp(&b.0));

            let discovered_layers = discover_template_text_layers(template, assets_dir);
            let custom_labels: Option<Vec<String>> = style_overrides
                .and_then(|m| m.get("labels").and_then(Value::as_array))
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                });

            let mut inserted: Vec<Value> = Vec::new();
            let mut skipped_spacing = 0usize;
            let mut last_end_s = -1.0f64;

            for (t_s, strength) in &strong_beats {
                if inserted.len() >= max_items {
                    break;
                }
                if *t_s < last_end_s - 0.005 {
                    skipped_spacing += 1;
                    continue;
                }

                let mut mg_args = Map::new();
                mg_args.insert("project_path".to_string(), json!(project_path));
                mg_args.insert("template".to_string(), json!(template));
                mg_args.insert("track".to_string(), json!(track));
                mg_args.insert("base_track".to_string(), json!(base_track));
                mg_args.insert("position_tc".to_string(), json!(*t_s));
                mg_args.insert("duration".to_string(), json!(duration));
                mg_args.insert("blend_mode".to_string(), json!("normal"));

                if let Some(ref labels) = custom_labels {
                    if let Some(lbl) = labels.get(inserted.len()) {
                        if let Some(first_layer) = discovered_layers.first() {
                            let mut to = Map::new();
                            to.insert(first_layer.clone(), json!(lbl));
                            mg_args.insert("text_overrides".to_string(), Value::Object(to));
                        }
                    }
                }

                for key in ["quality", "resolution", "format", "prores_profile", "gpu", "assets_dir"]
                {
                    if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
                        mg_args.insert(key.to_string(), v.clone());
                    }
                }

                let res = add_motion_graphic_in_project(proj, project_path, &Value::Object(mg_args))?;
                let actual_start = res
                    .get("actual_start_s")
                    .and_then(Value::as_f64)
                    .unwrap_or(*t_s);
                let actual_dur = res
                    .get("duration_s")
                    .and_then(Value::as_f64)
                    .unwrap_or(duration);
                last_end_s = actual_start + actual_dur.max(duration);

                inserted.push(json!({
                    "beat_time_s": round3(*t_s),
                    "strength": round3(*strength),
                    "actual_start_s": round3(actual_start),
                    "duration_s": round3(actual_dur),
                    "producer_id": res.get("producer_id"),
                    "motion_id": res.get("motion_id"),
                    "entry_index": res.get("entry_index"),
                }));
            }

            Ok(json!({
                "status": "motion_graphics_synced",
                "mode": "beats",
                "project_path": norm_path(Path::new(project_path)),
                "beats_source_media": norm_path(Path::new(&media_path)),
                "template": template,
                "track": track,
                "min_beat_strength": min_beat_strength,
                "total_beats_detected": raw_beats.len(),
                "matching_beats": strong_beats.len(),
                "inserted_count": inserted.len(),
                "skipped_spacing": skipped_spacing,
                "items": inserted,
            }))
        }

        "subtitles" => {
            let srt_raw = req_str(args, "srt_path")?;
            let srt_path = PathBuf::from(srt_raw);
            if !srt_path.is_file() {
                return Err(AppError::not_found(format!(
                    "Arquivo SRT não encontrado: {}",
                    srt_path.display()
                )));
            }
            let content = fs::read_to_string(&srt_path)?;
            let mut cues = parse_srt(&content);
            if cues.is_empty() {
                return Err(AppError::invalid_arg(format!(
                    "Nenhuma legenda válida encontrada em '{}'.",
                    srt_path.display()
                )));
            }
            cues.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
            let total_cues = cues.len();
            let capped_cues: Vec<SubtitleCue> = cues.into_iter().take(max_items).collect();

            let raw_preset = opt_str(args, "text_preset").unwrap_or("bounceInWords");
            let text_preset = normalize_text_preset_id(raw_preset)?;

            let jsx_script = build_subtitles_jsx(&capped_cues, text_preset, style_overrides, proj.height());

            let mut mg_args = Map::new();
            mg_args.insert("project_path".to_string(), json!(project_path));
            mg_args.insert("script".to_string(), json!(jsx_script));
            mg_args.insert("track".to_string(), json!(track));
            mg_args.insert("base_track".to_string(), json!(base_track));
            mg_args.insert("position_tc".to_string(), json!(0.0));
            mg_args.insert("blend_mode".to_string(), json!("normal"));
            mg_args.insert("transparent".to_string(), json!(true));

            for key in ["quality", "resolution", "format", "prores_profile", "gpu", "assets_dir"] {
                if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
                    mg_args.insert(key.to_string(), v.clone());
                }
            }

            let mg_res =
                add_motion_graphic_in_project(proj, project_path, &Value::Object(mg_args))?;

            Ok(json!({
                "status": "motion_graphics_synced",
                "mode": "subtitles",
                "project_path": norm_path(Path::new(project_path)),
                "srt_path": norm_path(&srt_path),
                "text_preset": text_preset,
                "track": track,
                "total_cues": total_cues,
                "rendered_cues": capped_cues.len(),
                "motion_graphic": mg_res,
            }))
        }

        other => Err(AppError::invalid_arg(format!(
            "mode inválido para kdenlive_sync_motion_graphics: '{other}'."
        ))
        .with_hint("Use 'markers', 'beats' ou 'subtitles'.")),
    }
}

#[allow(dead_code)]
pub fn sync_motion_graphics_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let mut proj = MltProject::load(project_path)?;
    let res = sync_motion_graphics_in_project(&mut proj, project_path, args)?;
    proj.save()?;
    Ok(res)
}

// ---------------------------------------------------------------------------
// 6. kdenlive_create_effectcraft_template
// ---------------------------------------------------------------------------

fn resolve_template_output_path(
    template_name: &str,
    output_path_arg: Option<&str>,
    assets_dir: Option<&str>,
) -> AppResult<PathBuf> {
    let default_motion_dir = || -> AppResult<PathBuf> {
        if let Some(ad) = assets_dir {
            if let Some(d) = find_assets_dir(Some(ad)) {
                return Ok(d.join("motion"));
            }
        }
        if let Some(md) = motion_assets_dir() {
            return Ok(md);
        }
        if let Some(d) = find_assets_dir(None) {
            return Ok(d.join("motion"));
        }
        Err(AppError::not_found(
            "Pasta assets/motion/ não localizada para salvar o template .ectemplate.",
        )
        .with_hint("Informe um caminho completo em 'output_path' ou defina KDENLIVE_MCP_ASSETS."))
    };

    let ensure_ectemplate_ext = |mut p: PathBuf| -> PathBuf {
        let has_ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("ectemplate"))
            .unwrap_or(false);
        if !has_ext {
            p.set_extension("ectemplate");
        }
        p
    };

    if let Some(raw_out) = output_path_arg.map(str::trim).filter(|s| !s.is_empty()) {
        let has_sep = raw_out.contains('/') || raw_out.contains('\\');
        if has_sep || Path::new(raw_out).is_absolute() {
            return Ok(ensure_ectemplate_ext(PathBuf::from(raw_out)));
        }
        let dir = default_motion_dir()?;
        return Ok(ensure_ectemplate_ext(dir.join(raw_out)));
    }

    let safe_stem = sanitize_token(
        template_name
            .trim()
            .strip_suffix(".ectemplate")
            .unwrap_or(template_name.trim()),
    );
    let dir = default_motion_dir()?;
    Ok(dir.join(format!("{safe_stem}.ectemplate")))
}

pub fn create_effectcraft_template_op(args: &Value) -> AppResult<Value> {
    let template_name = req_str(args, "template_name")?.trim();
    let source_ecproj_opt = opt_str(args, "source_ecproj");
    let script_opt = opt_str(args, "script");
    let assets_dir = opt_str(args, "assets_dir");

    if source_ecproj_opt.is_none() && script_opt.is_none() {
        return Err(AppError::invalid_arg(
            "Informe 'source_ecproj' ou 'script' para criar o template .ectemplate.",
        )
        .with_hint("Passe o caminho de um projeto .ecproj existente ou um código JSX em 'script'."));
    }

    let comp = opt_str(args, "comp").unwrap_or("-");
    let output_path = resolve_template_output_path(template_name, opt_str(args, "output_path"), assets_dir)?;
    if let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let cli = require_effectcraft_cli()?;
    let work = LifecycleTempDir::new("tpl")?;
    let working_ecproj = work.join("working.ecproj");

    if let Some(src_raw) = source_ecproj_opt {
        let direct = PathBuf::from(src_raw);
        let src_path = if direct.is_file() {
            direct
        } else {
            resolve_asset_file("motion", src_raw, &["ecproj", "ecprojx"], assets_dir)?
        };
        fs::copy(&src_path, &working_ecproj)?;
    } else if let Some(code) = script_opt {
        let jsx_path = work.join("template_src.jsx");
        fs::write(&jsx_path, code)?;
        let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 120);
        let mut cmd = Command::new(&cli);
        cmd.args(["script"])
            .arg(&jsx_path)
            .args(["--empty", "--save-as"])
            .arg(&working_ecproj)
            .arg("--json");
        let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli script (template)")?;
        if !out.status.success() || !working_ecproj.is_file() {
            let err_txt = format!(
                "{} {}",
                String::from_utf8_lossy(&out.stdout).trim(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
            return Err(AppError::process(format!(
                "effectcraft-cli script falhou ao gerar projeto base do template: {}",
                err_txt.trim()
            )));
        }
    }

    let mut commands: Vec<Value> = Vec::new();
    let has_explicit_comp = comp != "-" && !comp.trim().is_empty();
    if has_explicit_comp {
        commands.push(json!({
            "command": "comp.open",
            "params": { "comp": comp }
        }));
        commands.push(json!({
            "command": "essential.setPrimary",
            "params": { "comp": comp }
        }));
    }

    {
        let mut p = Map::new();
        p.insert("name".to_string(), json!(template_name));
        if has_explicit_comp {
            p.insert("comp".to_string(), json!(comp));
        }
        commands.push(json!({
            "command": "essential.setName",
            "params": Value::Object(p),
        }));
    }

    let mut exposed_count = 0usize;
    if let Some(controls) = args.get("exposed_controls").and_then(Value::as_array) {
        for (idx, ctrl) in controls.iter().enumerate() {
            let layer = ctrl
                .get("layer")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    AppError::invalid_arg(format!(
                        "exposed_controls[{idx}] precisa do campo 'layer'."
                    ))
                })?;
            let path = ctrl
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    AppError::invalid_arg(format!(
                        "exposed_controls[{idx}] precisa do campo 'path'."
                    ))
                })?;

            let mut p = Map::new();
            if has_explicit_comp {
                p.insert("comp".to_string(), json!(comp));
            }
            p.insert("layer".to_string(), json!(layer));
            p.insert("path".to_string(), json!(path));
            if let Some(name) = ctrl.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                p.insert("name".to_string(), json!(name));
            }
            if let Some(as_kind) = ctrl.get("as").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                p.insert("as".to_string(), json!(as_kind));
            }
            if let Some(group) = ctrl.get("group").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                p.insert("group".to_string(), json!(group));
            }
            commands.push(json!({
                "command": "essential.addProperty",
                "params": Value::Object(p),
            }));
            exposed_count += 1;
        }
    }

    let mut media_count = 0usize;
    if let Some(medias) = args.get("media_replacements").and_then(Value::as_array) {
        for (idx, m) in medias.iter().enumerate() {
            let layer = m
                .get("layer")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    AppError::invalid_arg(format!(
                        "media_replacements[{idx}] precisa do campo 'layer'."
                    ))
                })?;
            let mut p = Map::new();
            p.insert("layer".to_string(), json!(layer));
            if let Some(name) = m.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                p.insert("name".to_string(), json!(name));
            }
            if let Some(group) = m.get("group").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                p.insert("group".to_string(), json!(group));
            }
            commands.push(json!({
                "command": "essential.addMedia",
                "params": Value::Object(p),
            }));
            media_count += 1;
        }
    }

    let mut applied_responsive: Option<Value> = None;
    if let Some(rt) = args.get("responsive_time").and_then(Value::as_object) {
        let intro_s = rt
            .get("intro_s")
            .and_then(Value::as_f64)
            .filter(|&v| v > 0.0 && v.is_finite());
        let outro_s = rt
            .get("outro_s")
            .and_then(Value::as_f64)
            .filter(|&v| v > 0.0 && v.is_finite());

        if let Some(intro) = intro_s {
            commands.push(json!({
                "command": "time.set",
                "params": { "time": intro }
            }));
            commands.push(json!({
                "command": "comp.responsiveTime",
                "params": { "op": "intro" }
            }));
        }

        if let Some(outro) = outro_s {
            let mut info_cmds = Vec::new();
            if has_explicit_comp {
                info_cmds.push(json!({
                    "command": "comp.open",
                    "params": { "comp": comp }
                }));
            }
            info_cmds.push(json!({
                "command": "comp.info",
                "params": {}
            }));
            let info_res =
                run_ec_commands_batch(&cli, Some(&working_ecproj), &info_cmds, false, None, false)?;
            let comp_dur = extract_batch_steps(&info_res)
                .and_then(|arr| arr.last())
                .and_then(|step| step.get("result"))
                .and_then(|r| r.get("duration"))
                .and_then(Value::as_f64)
                .filter(|&d| d > 0.0)
                .unwrap_or(5.0);
            let outro_start = (comp_dur - outro).max(0.0);
            commands.push(json!({
                "command": "time.set",
                "params": { "time": outro_start }
            }));
            commands.push(json!({
                "command": "comp.responsiveTime",
                "params": { "op": "outro" }
            }));
        }

        if intro_s.is_some() || outro_s.is_some() {
            applied_responsive = Some(json!({
                "intro_s": intro_s,
                "outro_s": outro_s,
            }));
        }
    }

    let norm_out = norm_path(&output_path);
    {
        let mut exp_p = Map::new();
        exp_p.insert("path".to_string(), json!(norm_out));
        exp_p.insert("name".to_string(), json!(template_name));
        if has_explicit_comp {
            exp_p.insert("comp".to_string(), json!(comp));
        }
        commands.push(json!({
            "command": "essential.exportTemplate",
            "params": Value::Object(exp_p),
        }));
    }

    let batch_result =
        run_ec_commands_batch(&cli, Some(&working_ecproj), &commands, false, None, false)?;

    if !output_path.is_file() {
        return Err(AppError::process(format!(
            "essential.exportTemplate concluiu sem gerar o arquivo '{}'.",
            norm_out
        )));
    }

    if let Some(parent) = output_path.parent() {
        clean_effectcraft_leftovers(parent);
    }

    let size_bytes = fs::metadata(&output_path).map(|m| m.len()).unwrap_or(0);

    Ok(json!({
        "status": "template_created",
        "template_name": template_name,
        "output_path": norm_out,
        "size_bytes": size_bytes,
        "comp": comp,
        "exposed_controls_count": exposed_count,
        "media_replacements_count": media_count,
        "responsive_time": applied_responsive,
        "commands_executed": commands.len(),
        "batch_result": batch_result,
    }))
}

// ---------------------------------------------------------------------------
// 7. MCP Tool Schemas (6 Dynamic Link Lifecycle Tools)
// ---------------------------------------------------------------------------

pub fn effectcraft_lifecycle_tool_schemas() -> Vec<Value> {
    let time_one_of = json!({
        "oneOf": [
            { "type": "number" },
            { "type": "string" }
        ]
    });

    let scalar_or_vec_value = json!({
        "oneOf": [
            { "type": "string" },
            { "type": "number" },
            { "type": "boolean" },
            { "type": "array", "items": { "type": "number" } }
        ]
    });

    let property_override_item = json!({
        "type": "object",
        "properties": {
            "layer": { "type": "string", "description": "Nome, índice ('#1') ou ID da camada." },
            "path": { "type": "string", "description": "Caminho da propriedade (ex.: 'transform/position', 'text/sourceText')." },
            "value": scalar_or_vec_value.clone(),
            "time": { "type": "number", "description": "Instante em segundos para keyframe opcional." },
            "expression": { "type": "string", "description": "Expressão JS opcional para a propriedade." }
        },
        "required": ["layer", "path"]
    });

    let text_preset_enum: Vec<Value> = NATIVE_TEXT_PRESETS
        .iter()
        .map(|(id, _, _)| json!(id))
        .collect();

    vec![
        json!({
            "name": "kdenlive_list_motion_graphics",
            "description": "Lista todos os motion graphics EffectCraft (Dynamic Link) presentes no projeto .kdenlive, cruzando metadados lossless kdenlive:ec_* com posições na timeline e verificando arquivos obsoletos (stale) ou em tier 'draft' que precisam de conform.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Caminho do projeto .kdenlive." },
                    "check_stale": { "type": "boolean", "default": true, "description": "Se true (padrão), verifica se a fonte mudou desde o último render ou se o vídeo renderizado está ausente." },
                    "assets_dir": { "type": "string", "description": "Pasta opcional sobrescrevendo assets/." }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_update_motion_graphic",
            "description": "Atualiza um motion graphic EffectCraft existente in-place (mesclando text_overrides, property_overrides, template_values ou opções de render/qualidade), re-renderizando com cache content-addressed em .<projeto>.motion_cache/ e preservando posição, filtros MLT, blend e transições na timeline.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Caminho do projeto .kdenlive." },
                    "motion_id": { "type": "string", "description": "UUID lossless (kdenlive:ec_id) retornado por kdenlive_list_motion_graphics." },
                    "producer_id": { "type": "string", "description": "ID do <producer> no MLT (alternativa a motion_id)." },
                    "track": { "type": "string", "description": "Faixa do clipe (usado junto com entry_index como alternativa a motion_id)." },
                    "entry_index": { "type": "integer", "minimum": 0, "description": "Índice do clipe na faixa (usado junto com track)." },
                    "comp": { "type": "string", "description": "Sobrescreve o nome/ID da composição EffectCraft." },
                    "text_overrides": {
                        "type": "object",
                        "additionalProperties": { "oneOf": [{ "type": "string" }, { "type": "null" }] },
                        "description": "Merge parcial de textos { \"Camada\": \"Novo texto\" } (passe null para remover um override)."
                    },
                    "property_overrides": {
                        "type": "array",
                        "items": property_override_item.clone(),
                        "description": "Overrides de propriedades/keyframes/expressões a mesclar por (layer, path, time)."
                    },
                    "replace_property_overrides": {
                        "type": "boolean",
                        "default": false,
                        "description": "Se true, substitui completamente a lista anterior de property_overrides em vez de mesclar."
                    },
                    "template_values": {
                        "type": "object",
                        "additionalProperties": {
                            "oneOf": [
                                { "type": "string" },
                                { "type": "number" },
                                { "type": "boolean" },
                                { "type": "null" },
                                { "type": "array", "items": { "type": "number" } }
                            ]
                        },
                        "description": "Merge parcial de valores para templates .ectemplate."
                    },
                    "quality": { "type": "string", "enum": ["best", "draft"], "description": "Qualidade de render ('draft' marca tier='draft', 'best' promove a 'master')." },
                    "resolution": { "type": "string", "enum": ["full", "half", "third", "quarter"], "description": "Resolução de render." },
                    "fit_mode": { "type": "string", "enum": ["auto", "contain", "cover", "stretch", "none"], "description": "Modo de adaptação de resolução ao projeto." },
                    "format": { "type": "string", "enum": ["prores", "webm", "h264", "hevc", "av1"] },
                    "prores_profile": { "type": "string", "enum": ["proxy", "lt", "standard", "hq", "4444", "4444xq"] },
                    "transparent": { "type": "boolean" },
                    "duration": time_one_of.clone(),
                    "start_s": { "type": "number", "minimum": 0.0 },
                    "end_s": { "type": "number", "minimum": 0.04 },
                    "fps": { "type": "number", "minimum": 1.0 },
                    "gpu": { "type": "boolean", "default": true },
                    "force_rerender": { "type": "boolean", "default": false, "description": "Ignora cache content-addressed e força nova renderização." },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_clean_motion_cache",
            "description": "Audita e limpa arquivos órfãos e sobras temporárias (.effectcraft-cleanup-*) em .<projeto>.motion_cache/, preservando tudo que está referenciado no .kdenlive atual e (opcionalmente) nos snapshots de histórico.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Caminho do projeto .kdenlive." },
                    "dry_run": { "type": "boolean", "default": true, "description": "Se true (padrão), apenas calcula bytes liberáveis e lista órfãos sem remover nada." },
                    "keep_referenced_by_snapshots": { "type": "boolean", "default": true, "description": "Se true (padrão), preserva arquivos referenciados pelos snapshots em .<projeto>.kdenlive.history/." }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_add_stinger_transition",
            "description": "Insere uma transição stinger animada com transparência RGBA (EffectCraft) alinhada exatamente ao instante do corte (cut_tc - duration * cover_frame_ratio) em V2+, com SFX sincronizado opcional em A2+.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Caminho do projeto .kdenlive." },
                    "cut_tc": {
                        "oneOf": [{ "type": "number" }, { "type": "string" }],
                        "description": "Instante exato do corte na timeline (segundos ou timecode HH:MM:SS.mmm)."
                    },
                    "template": { "type": "string", "default": "stinger_wipe_modern", "description": "Nome do template stinger em assets/motion/." },
                    "ecproj_path": { "type": "string", "description": "Caminho alternativo de um projeto .ecproj/.ectemplate/.jsx customizado." },
                    "script": { "type": "string", "description": "Script JSX alternativo para gerar o stinger dinamicamente." },
                    "comp": { "type": "string" },
                    "cover_frame_ratio": { "type": "number", "default": 0.5, "minimum": 0.05, "maximum": 0.95, "description": "Fração (0.05 a 0.95) onde o stinger cobre 100% da tela (padrão 0.5 = metade)." },
                    "track": { "type": "string", "default": "V2" },
                    "base_track": { "type": "string", "default": "V1" },
                    "sfx": { "type": "string", "description": "Nome do SFX em assets/sfx/ ou caminho de áudio (ex.: 'cinematic_whoosh')." },
                    "sfx_track": { "type": "string", "default": "A2" },
                    "sfx_volume_db": { "type": "number", "default": -6.0, "minimum": -70.0, "maximum": 24.0, "description": "Volume do SFX em dB (padrão -6.0 dB)." },
                    "text_overrides": {
                        "type": "object",
                        "additionalProperties": { "type": "string" }
                    },
                    "property_overrides": {
                        "type": "array",
                        "items": property_override_item
                    },
                    "template_values": {
                        "type": "object",
                        "additionalProperties": scalar_or_vec_value
                    },
                    "quality": { "type": "string", "enum": ["best", "draft"] },
                    "resolution": { "type": "string", "enum": ["full", "half", "third", "quarter"] },
                    "format": { "type": "string", "enum": ["prores", "webm", "h264", "hevc", "av1"] },
                    "prores_profile": { "type": "string", "enum": ["proxy", "lt", "standard", "hq", "4444", "4444xq"] },
                    "duration": time_one_of,
                    "gpu": { "type": "boolean", "default": true },
                    "clamp_to_video": { "type": "boolean", "default": true },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "cut_tc"]
            }
        }),
        json!({
            "name": "kdenlive_sync_motion_graphics",
            "description": "Gera e posiciona motion graphics EffectCraft sincronizados automaticamente com marcadores/capítulos do projeto ('markers'), batidas detectadas no áudio ('beats') ou legendas cinéticas a partir de um arquivo .srt ('subtitles').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Caminho do projeto .kdenlive." },
                    "mode": {
                        "type": "string",
                        "enum": ["markers", "beats", "subtitles"],
                        "description": "Modo de sincronização: 'markers', 'beats' ou 'subtitles'."
                    },
                    "template": { "type": "string", "description": "Template de assets/motion/ (padrão: 'chapter_title_card' para markers, 'callout_badge' para beats)." },
                    "srt_path": { "type": "string", "description": "Caminho do arquivo .srt (obrigatório quando mode='subtitles')." },
                    "beats_source_media": { "type": "string", "description": "Arquivo de áudio/vídeo para detectar batidas (quando mode='beats'; tenta primeira mídia do projeto se omitido)." },
                    "min_beat_strength": { "type": "number", "default": 0.65, "minimum": 0.0, "maximum": 1.0, "description": "Força mínima (0.0 a 1.0) das batidas usadas no modo 'beats'." },
                    "sensitivity": { "type": "number", "default": 1.35, "minimum": 1.05, "maximum": 4.0, "description": "Sensibilidade do detector de batidas." },
                    "text_preset": {
                        "type": "string",
                        "enum": text_preset_enum,
                        "default": "bounceInWords",
                        "description": "Preset de animação de texto para legendas cinéticas (mode='subtitles')."
                    },
                    "track": { "type": "string", "default": "V2" },
                    "base_track": { "type": "string", "default": "V1" },
                    "max_items": { "type": "integer", "default": 20, "minimum": 1, "maximum": 50, "description": "Limite máximo de itens inseridos (1 a 50)." },
                    "duration": { "type": "number", "default": 3.0, "minimum": 0.1, "maximum": 60.0, "description": "Duração alvo em segundos de cada gráfico (markers/beats)." },
                    "quality": { "type": "string", "enum": ["best", "draft"] },
                    "resolution": { "type": "string", "enum": ["full", "half", "third", "quarter"] },
                    "format": { "type": "string", "enum": ["prores", "webm", "h264", "hevc", "av1"] },
                    "prores_profile": { "type": "string", "enum": ["proxy", "lt", "standard", "hq", "4444", "4444xq"] },
                    "gpu": { "type": "boolean", "default": true },
                    "style_overrides": {
                        "type": "object",
                        "properties": {
                            "font_size": { "type": "number" },
                            "color": { "type": "string" },
                            "stroke_color": { "type": "string" },
                            "stroke_width": { "type": "number" },
                            "y_ratio": { "type": "number" },
                            "uppercase": { "type": "boolean" },
                            "title_layer": { "type": "string" },
                            "subtitle_layer": { "type": "string" },
                            "labels": { "type": "array", "items": { "type": "string" } }
                        },
                        "description": "Ajustes opcionais de tipografia, camadas ou rótulos."
                    },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "mode"]
            }
        }),
        json!({
            "name": "kdenlive_create_effectcraft_template",
            "description": "Empacota um projeto .ecproj ou script JSX em um Essential Graphics Template reutilizável (.ectemplate) com controles expostos (essential.addProperty), substituições de mídia (essential.addMedia) e regiões de tempo responsivo (comp.responsiveTime intro/outro).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "template_name": { "type": "string", "description": "Nome do template a criar (ex.: 'brand_lower_third')." },
                    "source_ecproj": { "type": "string", "description": "Caminho de um .ecproj existente ou nome de template em assets/motion/." },
                    "script": { "type": "string", "description": "Script JSX alternativo para gerar a composição antes de exportar o template." },
                    "comp": { "type": "string", "default": "-", "description": "Nome ou ID da composição primária (padrão '-' = composição ativa)." },
                    "output_path": { "type": "string", "description": "Caminho de saída do .ectemplate (se omitido ou sem separador, salva em assets/motion/<template_name>.ectemplate)." },
                    "exposed_controls": {
                        "type": "array",
                        "description": "Propriedades expostas no painel Essential Graphics via essential.addProperty.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string", "description": "Rótulo amigável do controle." },
                                "layer": { "type": "string", "description": "Nome, '#n' ou ID da camada." },
                                "path": { "type": "string", "description": "Caminho da propriedade (ex.: 'text/sourceText', 'transform/opacity')." },
                                "as": { "type": "string", "enum": ["font", "scale"], "description": "Modo opcional de exposição ('font' ou 'scale')." },
                                "group": { "type": "string", "description": "ID opcional do grupo de controles." }
                            },
                            "required": ["layer", "path"]
                        }
                    },
                    "media_replacements": {
                        "type": "array",
                        "description": "Camadas expostas como Media Replacement via essential.addMedia.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string", "description": "Rótulo amigável do slot de mídia." },
                                "layer": { "type": "string", "description": "Nome, '#n' ou ID da camada de mídia/precomp." },
                                "group": { "type": "string" }
                            },
                            "required": ["layer"]
                        }
                    },
                    "responsive_time": {
                        "type": "object",
                        "description": "Regiões protegidas de Responsive Design — Time (intro/outro em segundos).",
                        "properties": {
                            "intro_s": { "type": "number", "minimum": 0.01, "description": "Duração da região protegida de entrada (0 até intro_s)." },
                            "outro_s": { "type": "number", "minimum": 0.01, "description": "Duração da região protegida de saída (final - outro_s até o final)." }
                        }
                    },
                    "assets_dir": { "type": "string" }
                },
                "required": ["template_name"]
            }
        }),
    ]
}

// ---------------------------------------------------------------------------
// 7b. MCP Resources: Motion Catalog & EffectCraft JSX Cookbook
// ---------------------------------------------------------------------------

pub fn motion_catalog_resource_json() -> Value {
    crate::library::motion_catalog_unified()
}

pub fn effectcraft_jsx_cookbook_text() -> &'static str {
    r#"# EffectCraft JSX Cookbook (Kdenlive MCP Dynamic Link)

Receitas ExtendScript (`.jsx`) verificadas no motor `effectcraft-cli script` para gerar motion graphics transparentes (RGBA) direto na timeline do Kdenlive.

## 1. Variáveis de Contexto Injetadas Automaticamente
Quando usado via `kdenlive_add_motion_graphic` ou `kdenlive_render_effectcraft`, o servidor injeta:
```javascript
app.beginUndoGroup("My Motion Graphic");
var w   = typeof KDENLIVE_WIDTH  !== "undefined" ? KDENLIVE_WIDTH  : 1920;
var h   = typeof KDENLIVE_HEIGHT !== "undefined" ? KDENLIVE_HEIGHT : 1080;
var fps = typeof KDENLIVE_FPS    !== "undefined" ? KDENLIVE_FPS    : 30;
var comp = app.project.items.addComp("Main", w, h, 1.0, 4.0, fps);
// ... camadas ...
app.endUndoGroup();
```

## 2. Camada de Texto Estilizada + Medição com `sourceRectAtTime()`
```javascript
var title = comp.layers.addText("TÍTULO DINÂMICO");
var doc = title.property("Source Text").value;
doc.fontSize = Math.round(h * 0.06);
doc.fillColor = [1, 1, 1];
doc.strokeColor = [0, 0, 0];
doc.strokeWidth = 3;
doc.applyStroke = true;
doc.justification = ParagraphJustification.CENTER_JUSTIFY;
title.property("Source Text").setValue(doc);
title.transform.position.setValue([w * 0.5, h * 0.82]);

// Medir caixa real do texto para centralizar ou dimensionar um fundo:
var rect = title.sourceRectAtTime(1.0, false);
var padX = 36, padY = 18;
var boxW = Math.max(120, Math.round(rect.width + padX * 2));
var boxH = Math.max(48,  Math.round(rect.height + padY * 2));
var bg = comp.layers.addSolid([0.08, 0.10, 0.16], "PillBG", boxW, boxH, 1.0, 4.0);
bg.transform.position.setValue([w * 0.5, h * 0.82 + rect.top + rect.height * 0.5]);
bg.moveAfter(title);
```

## 3. Easing Suave por Expressão (Entrada + Saída)
```javascript
// Cubic Ease-Out na entrada (0.35s) e saída (0.25s) em Position:
title.transform.position.expression =
  "var durIn = 0.35, durOut = 0.25;" +
  "var tIn = Math.min(1, Math.max(0, (time - inPoint) / durIn));" +
  "var tOut = Math.min(1, Math.max(0, (outPoint - time) / durOut));" +
  "var eIn = 1 - Math.pow(1 - tIn, 3);" +
  "var eOut = 1 - Math.pow(1 - tOut, 3);" +
  "var offset = (1 - eIn) * 60 + (1 - eOut) * 40;" +
  "[value[0], value[1] + offset];";

// Overshoot (Back-Out) em Scale:
title.transform.scale.expression =
  "var d = Math.max(0, time - inPoint);" +
  "var t = Math.min(1, d / 0.25);" +
  "var c1 = 1.70158, c3 = c1 + 1;" +
  "var k = 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2);" +
  "var s = 70 + 30 * k; [s, s];";
```

## 4. Texto Cinético Multi-Cue (Legendas Cronometradas)
```javascript
var cues = [
  { s: 0.2, e: 1.8, t: "PRIMEIRA FRASE" },
  { s: 1.9, e: 3.6, t: "SEGUNDA FRASE" }
];
for (var i = 0; i < cues.length; i++) {
  var c = cues[i];
  var l = comp.layers.addText(c.t);
  l.inPoint = c.s;
  l.outPoint = c.e;
  l.transform.position.setValue([w * 0.5, h * 0.84]);
  l.transform.opacity.setValueAtTime(c.s, 0);
  l.transform.opacity.setValueAtTime(c.s + 0.12, 100);
  l.transform.opacity.setValueAtTime(c.e - 0.12, 100);
  l.transform.opacity.setValueAtTime(c.e, 0);
}
```

## 5. Presets Nativos de Animação de Texto (`layer.applyTextPreset`)
IDs suportados em `kdenlive_sync_motion_graphics` (`mode="subtitles"`) e no EffectCraft:
- `typewriter` — caracteres aparecem um a um com corte seco
- `fadeUpCharacters` — caracteres surgem subindo da esquerda para a direita
- `bounceInWords` — palavras escalam com overshoot em sequência
- `trackingIn` — espaçamento largo fecha enquanto faz fade-in
- `scramble` — caracteres ciclam aleatoriamente antes de estabilizar
- `blurIn` — caracteres entram em foco com fade-in
- `jitter` — leve tremor contínuo em posição e rotação
- `dropInLines` — linhas caem de cima com leve rotação
"#
}

// ---------------------------------------------------------------------------
// 8. Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_strict_schema_node(val: &Value, ctx: &str) {
        let obj = val
            .as_object()
            .unwrap_or_else(|| panic!("Schema node must be an object at {ctx}"));
        let has_type = obj.get("type").is_some()
            || obj.get("oneOf").is_some()
            || obj.get("enum").is_some();
        assert!(has_type, "Empty or untyped schema object at {ctx}: {val}");

        if let Some(props) = obj.get("properties").and_then(Value::as_object) {
            for (k, v) in props {
                assert_strict_schema_node(v, &format!("{ctx}.properties.{k}"));
            }
        }
        if let Some(items) = obj.get("items") {
            assert_strict_schema_node(items, &format!("{ctx}.items"));
        }
        if let Some(add_props) = obj.get("additionalProperties").filter(|v| v.is_object()) {
            assert_strict_schema_node(add_props, &format!("{ctx}.additionalProperties"));
        }
        if let Some(one_of) = obj.get("oneOf").and_then(Value::as_array) {
            for (i, sub) in one_of.iter().enumerate() {
                assert_strict_schema_node(sub, &format!("{ctx}.oneOf[{i}]"));
            }
        }
    }

    #[test]
    fn lifecycle_tool_schemas_are_strict_and_complete() {
        let schemas = effectcraft_lifecycle_tool_schemas();
        assert_eq!(schemas.len(), 6);
        let names: Vec<&str> = schemas.iter().filter_map(|s| s["name"].as_str()).collect();
        assert_eq!(
            names,
            vec![
                "kdenlive_list_motion_graphics",
                "kdenlive_update_motion_graphic",
                "kdenlive_clean_motion_cache",
                "kdenlive_add_stinger_transition",
                "kdenlive_sync_motion_graphics",
                "kdenlive_create_effectcraft_template",
            ]
        );
        for s in &schemas {
            let name = s["name"].as_str().unwrap();
            assert_strict_schema_node(&s["inputSchema"], name);
        }
    }

    #[test]
    fn motion_catalog_resource_has_all_8_text_presets() {
        let cat = motion_catalog_resource_json();
        let presets = cat["text_presets"].as_array().expect("text_presets array");
        assert_eq!(presets.len(), 8);
        assert_eq!(cat["counts"]["text_presets"], json!(8));
        assert!(cat["local_templates"].is_array());
        assert!(cat["builtin_templates"].is_array());
        assert_eq!(normalize_text_preset_id("bounceinwords").unwrap(), "bounceInWords");
        assert_eq!(normalize_text_preset_id("Typewriter").unwrap(), "typewriter");
        assert!(normalize_text_preset_id("nonexistent_preset").is_err());
    }

    #[test]
    fn cookbook_contains_verified_effectcraft_apis() {
        let md = effectcraft_jsx_cookbook_text();
        assert!(md.contains("KDENLIVE_WIDTH"));
        assert!(md.contains("KDENLIVE_HEIGHT"));
        assert!(md.contains("KDENLIVE_FPS"));
        assert!(md.contains("sourceRectAtTime"));
        assert!(md.contains("app.beginUndoGroup"));
        assert!(md.contains("bounceInWords"));
    }

    #[test]
    fn merge_ec_overrides_merges_and_deletes_keys_cleanly() {
        let existing = json!({
            "text_overrides": { "Title": "Old Title", "Subtitle": "Old Sub" },
            "property_overrides": [
                { "layer": "Title", "path": "transform/opacity", "value": 80 }
            ],
            "template_values": { "Color": "#FF0000", "Speed": 1.0 }
        });
        let patch = json!({
            "text_overrides": { "Title": "New Title", "Subtitle": null, "Badge": "LIVE" },
            "property_overrides": [
                { "layer": "Title", "path": "transform/opacity", "value": 100 },
                { "layer": "BG", "path": "transform/scale", "value": [110, 110] }
            ],
            "template_values": { "Speed": 2.0, "Color": null }
        });
        let merged = merge_ec_overrides(&existing, &patch);
        assert_eq!(merged["text_overrides"]["Title"], json!("New Title"));
        assert!(merged["text_overrides"].get("Subtitle").is_none());
        assert_eq!(merged["text_overrides"]["Badge"], json!("LIVE"));
        let props = merged["property_overrides"].as_array().unwrap();
        assert_eq!(props.len(), 2);
        assert_eq!(props[0]["value"], json!(100));
        assert_eq!(props[1]["layer"], json!("BG"));
        assert_eq!(merged["template_values"]["Speed"], json!(2.0));
        assert!(merged["template_values"].get("Color").is_none());
    }

    #[test]
    fn merge_ec_render_opts_derives_draft_and_master_tiers() {
        let existing = json!({
            "format": "prores",
            "prores_profile": "4444",
            "transparent": true,
            "quality": "draft",
            "resolution": "half"
        });
        assert_eq!(infer_tier(&existing), "draft");

        let (promoted, dur) = merge_ec_render_opts(
            &existing,
            &json!({ "quality": "best", "resolution": "full", "duration": 4.5 }),
            30.0,
        );
        assert_eq!(infer_tier(&promoted), "master");
        assert_eq!(dur, Some(4.5));
        assert_eq!(promoted["end_s"], json!(4.5));
        assert_eq!(promoted["fps"], json!(30.0));
    }

    #[test]
    fn list_motion_graphics_and_clean_cache_work_end_to_end() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "kdenlive_ec_lc_test_{}",
            &Uuid::new_v4().simple().to_string()[..10]
        ));
        fs::create_dir_all(&tmp_dir).unwrap();
        let proj_path = tmp_dir.join("demo.kdenlive");
        let cache_dir = motion_cache_dir(&proj_path);
        fs::create_dir_all(&cache_dir).unwrap();

        let active_mov = cache_dir.join("lower_third_abc123.mov");
        let orphan_mov = cache_dir.join("unused_old_render.mov");
        let leftover_file = cache_dir.join(".effectcraft-cleanup-999");
        fs::write(&active_mov, vec![1u8; 1024]).unwrap();
        fs::write(&orphan_mov, vec![2u8; 2048]).unwrap();
        fs::write(&leftover_file, vec![3u8; 512]).unwrap();

        let mut proj = MltProject::create_new(proj_path.clone(), 1920, 1080, 30, 1, 709, None, 2, 2);
        let ec_uuid = Uuid::new_v4().to_string();
        let mut prod = XmlElement::with_attrs(
            "producer",
            vec![
                ("id", "mg1".to_string()),
                ("in", "0".to_string()),
                ("out", "89".to_string()),
            ],
        );
        prod.set_prop("length", "90");
        prod.set_prop("resource", norm_path(&active_mov));
        prod.set_prop("mlt_service", "avformat-novalidate");
        prod.set_prop("kdenlive:ec_id", ec_uuid.clone());
        prod.set_prop("kdenlive:ec_source", r#"{"type":"script","value":"// demo"}"#);
        prod.set_prop("kdenlive:ec_comp", "-");
        prod.set_prop("kdenlive:ec_overrides", r#"{"text_overrides":{"Title":"Hello"}}"#);
        prod.set_prop("kdenlive:ec_render_opts", r#"{"format":"prores","quality":"draft","resolution":"half"}"#);
        prod.set_prop("kdenlive:ec_source_hash", "abc123");
        prod.set_prop("kdenlive:ec_tier", "draft");
        proj.insert_producer(prod);
        append_clip_entry(&mut proj, "track_v2", "mg1", 0.0, 3.0, Some(1.0)).unwrap();
        proj.save().unwrap();

        let listed = list_motion_graphics_op(&json!({
            "project_path": proj_path.to_string_lossy(),
            "check_stale": true
        }))
        .unwrap();
        assert_eq!(listed["count"], json!(1));
        assert_eq!(listed["draft_count"], json!(1));
        assert_eq!(listed["stale_count"], json!(0));
        let mg0 = &listed["motion_graphics"][0];
        assert_eq!(mg0["motion_id"], json!(ec_uuid));
        assert_eq!(mg0["track"], json!("track_v2"));
        assert_eq!(mg0["needs_conform"], json!(true));
        assert_eq!(mg0["start_s"], json!(1.0));
        assert_eq!(mg0["duration_s"], json!(3.0));

        // Dry run keeps everything on disk
        let dry = clean_motion_cache_op(&json!({
            "project_path": proj_path.to_string_lossy(),
            "dry_run": true
        }))
        .unwrap();
        assert_eq!(dry["referenced_count"], json!(1));
        assert_eq!(dry["orphan_count"], json!(2));
        assert_eq!(dry["leftover_count"], json!(1));
        assert_eq!(dry["freed_bytes"], json!(2560));
        assert_eq!(dry["removed_count"], json!(0));
        assert!(orphan_mov.is_file());

        // Actual clean removes orphan + leftover, keeps active_mov
        let cleaned = clean_motion_cache_op(&json!({
            "project_path": proj_path.to_string_lossy(),
            "dry_run": false
        }))
        .unwrap();
        assert_eq!(cleaned["removed_count"], json!(2));
        assert!(active_mov.is_file());
        assert!(!orphan_mov.exists());
        assert!(!leftover_file.exists());

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn build_subtitles_jsx_escapes_quotes_and_newlines() {
        let cues = vec![
            SubtitleCue {
                index: 1,
                start_s: 0.5,
                end_s: 2.0,
                text: "Say \"Hello\"\nWorld".to_string(),
            },
        ];
        let jsx = build_subtitles_jsx(&cues, "bounceInWords", None, 1080);
        assert!(jsx.contains("KDENLIVE_WIDTH"));
        assert!(jsx.contains("Say \\\"Hello\\\"\\nWorld"));
        assert!(jsx.contains("ParagraphJustification.CENTER_JUSTIFY"));
    }

    #[test]
    fn argument_validation_rejects_missing_or_invalid_inputs() {
        assert!(list_motion_graphics_op(&json!({})).is_err());
        assert!(clean_motion_cache_op(&json!({})).is_err());
        assert!(create_effectcraft_template_op(&json!({ "template_name": "x" })).is_err());

        let tmp = std::env::temp_dir().join(format!(
            "kdenlive_ec_lc_val_{}.kdenlive",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        let mut proj = MltProject::create_new(tmp.clone(), 1920, 1080, 30, 1, 709, None, 2, 2);
        assert!(
            add_stinger_transition_in_project(&mut proj, &tmp.to_string_lossy(), &json!({})).is_err()
        );
        assert!(
            sync_motion_graphics_in_project(
                &mut proj,
                &tmp.to_string_lossy(),
                &json!({ "mode": "invalid_mode" })
            )
            .is_err()
        );
        assert!(
            update_motion_graphic_in_project(&mut proj, &tmp.to_string_lossy(), &json!({})).is_err()
        );
    }
}
