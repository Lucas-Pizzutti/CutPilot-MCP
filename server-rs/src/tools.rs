use crate::effectcraft::{
    add_motion_graphic_in_project, effectcraft_tool_schemas, inspect_effectcraft_op,
    render_effectcraft_op,
};
use crate::effectcraft_lifecycle::{
    add_stinger_transition_in_project, clean_motion_cache_op, create_effectcraft_template_op,
    effectcraft_lifecycle_tool_schemas, list_motion_graphics_op, sync_motion_graphics_in_project,
    update_motion_graphic_in_project,
};
use crate::effects::{
    analyze_audio, detect_beats, escape_ffmpeg_filter_path, inspect_effect, list_assets,
    list_effects, load_presets_json, render_contact_sheet, resolve_asset_file, scale_preset_params,
};
use crate::env::{detect_environment_cached, find_project_preset, list_presets_json};
use crate::error::{AppError, AppResult};
use crate::media::{
    detect_scenes, detect_silence, export_video, extract_audio, generate_filmstrip, generate_proxy,
    is_image_ext, lossless_cut, open_in_app, probe_batch, probe_media, render_preview,
    stabilize_video,
};
use crate::mlt::{norm_path, parse_srt, MltProject, XmlElement, XmlNode};
use crate::phase2::{
    add_fade_op, capture_entry_fingerprint, create_kdenlivetitle_producer, duck_audio_op,
    find_linked_targets, parse_optional_nullable_frame, phase2_tool_schemas, transform_clip_op,
    update_title_op, validate_project_op,
};
use crate::phase3_features::{
    add_chroma_key_op, add_styled_subtitles_op, export_chapters_op, list_snapshots_op,
    phase3_tool_schemas, swap_proxy_op, undo_op,
};
use crate::timecode::{
    exclusive_end_to_inclusive_out, frames_to_seconds, linear_to_db, parse_time_value,
    seconds_to_frames, seconds_to_tc,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Argument extraction helpers
// ---------------------------------------------------------------------------

pub(crate) fn req_str<'a>(args: &'a Value, key: &str) -> AppResult<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::invalid_arg(format!("Parâmetro obrigatório ausente ou vazio: '{key}'")))
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

pub(crate) fn opt_f64(args: &Value, key: &str, default: f64) -> f64 {
    args.get(key).and_then(Value::as_f64).unwrap_or(default)
}

pub(crate) fn opt_u32(args: &Value, key: &str, default: u32) -> u32 {
    args.get(key).and_then(Value::as_u64).map(|v| v as u32).unwrap_or(default)
}

pub(crate) fn opt_usize(args: &Value, key: &str, default: usize) -> usize {
    args.get(key).and_then(Value::as_u64).map(|v| v as usize).unwrap_or(default)
}

pub(crate) fn opt_i32(args: &Value, key: &str, default: i32) -> i32 {
    args.get(key).and_then(Value::as_i64).map(|v| v as i32).unwrap_or(default)
}

pub(crate) fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub(crate) fn req_usize(args: &Value, key: &str) -> AppResult<usize> {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .ok_or_else(|| AppError::invalid_arg(format!("Parâmetro inteiro obrigatório ausente: '{key}'")))
}

// ---------------------------------------------------------------------------
// Internal project helpers
// ---------------------------------------------------------------------------

pub fn parse_fps_ratio(raw: &str) -> Option<(u32, u32)> {
    let s = raw.trim();
    if let Some((n, d)) = s.split_once('/') {
        let num: u32 = n.trim().parse().ok()?;
        let den: u32 = d.trim().parse().ok()?;
        if num > 0 && den > 0 {
            return Some((num, den));
        }
    } else if let Ok(f) = s.parse::<f64>() {
        if f > 0.0 && f.is_finite() {
            return Some(((f * 1000.0).round() as u32, 1000));
        }
    }
    None
}

/// Selects a sane video FPS ratio from ffprobe stream metadata.
/// Prefers `avg_frame_rate` over `r_frame_rate` to avoid bogus VFR timebases like `90000/1` or `1000/1`.
pub fn select_video_fps(vs: &Value) -> Option<(u32, u32)> {
    let is_sane = |(n, d): (u32, u32)| -> bool {
        let fps = n as f64 / d.max(1) as f64;
        fps >= 1.0 && fps <= 240.0
    };
    let avg = vs
        .get("avg_frame_rate")
        .and_then(Value::as_str)
        .and_then(parse_fps_ratio);
    if let Some(r) = avg.filter(|&r| is_sane(r)) {
        return Some(r);
    }
    let raw = vs
        .get("r_frame_rate")
        .and_then(Value::as_str)
        .and_then(parse_fps_ratio);
    if let Some(r) = raw.filter(|&r| is_sane(r)) {
        return Some(r);
    }
    avg.or(raw)
}

/// Extracts effective display dimensions (accounting for 90°/270° smartphone rotation metadata).
pub fn select_video_dimensions(vs: &Value) -> (Option<u32>, Option<u32>) {
    let w = vs
        .get("effective_width")
        .or_else(|| vs.get("width"))
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let h = vs
        .get("effective_height")
        .or_else(|| vs.get("height"))
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    (w, h)
}

pub(crate) fn parse_blend_mode(mode: &str) -> i32 {
    match mode.trim().to_lowercase().as_str() {
        "normal" | "sourceover" | "over" => 0,
        "plus" | "add" | "additive" => 12,
        "multiply" => 13,
        "screen" => 14,
        "overlay" => 15,
        "darken" => 16,
        "lighten" => 17,
        "softlight" => 21,
        "hardlight" => 20,
        other => other.parse::<i32>().unwrap_or(14),
    }
}

pub(crate) fn push_filter_to_target_frames(
    proj: &mut MltProject,
    track: &str,
    entry_idx_opt: Option<usize>,
    service: &str,
    params: &serde_json::Map<String, Value>,
    in_f: Option<u64>,
    out_f: Option<u64>,
) -> AppResult<(String, String)> {
    let pl_id = proj.resolve_track_id(track)?;
    let flt_id = format!("filter_{}", &Uuid::new_v4().simple().to_string()[..8]);
    let mut flt = XmlElement::with_attrs("filter", vec![("id", flt_id.clone())]);
    flt.set_prop("mlt_service", service);
    for (k, v) in params {
        let s = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        flt.set_prop(k.as_str(), s);
    }
    if let Some(i_f) = in_f {
        flt.set_attr("in", i_f.to_string());
    }
    if let Some(o_f) = out_f {
        flt.set_attr("out", o_f.to_string());
    }
    let pl = proj.playlist_mut(&pl_id)?;
    if let Some(idx) = entry_idx_opt {
        let indices = pl.playlist_item_indices();
        let &raw_idx = indices.get(idx).ok_or_else(|| {
            AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
        })?;
        let Some(XmlNode::Element(target)) = pl.children.get_mut(raw_idx) else {
            return Err(AppError::xml("Elemento inválido na playlist"));
        };
        if target.name != "entry" {
            return Err(AppError::invalid_arg(format!("entry_index {idx} não é um clipe ('entry').")));
        }
        target.push_child(flt);
    } else {
        pl.push_child(flt);
    }
    Ok((pl_id, flt_id))
}

pub(crate) fn parse_optional_tc_range(args: &Value, fps: f64) -> AppResult<(Option<f64>, Option<f64>)> {
    let in_s = args
        .get("in_tc")
        .filter(|v| !v.is_null())
        .map(|v| parse_time_value(Some(v), fps));
    let out_s = args
        .get("out_tc")
        .filter(|v| !v.is_null())
        .map(|v| parse_time_value(Some(v), fps));
    if let (Some(i), Some(o)) = (in_s, out_s) {
        if o < i {
            return Err(AppError::invalid_arg(format!(
                "out_tc ({o:.3}s) não pode ser menor que in_tc ({i:.3}s)."
            )));
        }
    }
    Ok((in_s, out_s))
}

pub(crate) fn push_filter_to_target(
    proj: &mut MltProject,
    track: &str,
    entry_idx_opt: Option<usize>,
    service: &str,
    params: &serde_json::Map<String, Value>,
    in_s: Option<f64>,
    out_s: Option<f64>,
) -> AppResult<(String, String)> {
    let fps = proj.fps();
    let in_f = in_s.map(|s| seconds_to_frames(s, fps));
    let out_f = out_s.map(|s| exclusive_end_to_inclusive_out(in_f.unwrap_or(0), s, fps));
    push_filter_to_target_frames(proj, track, entry_idx_opt, service, params, in_f, out_f)
}

fn resolve_tractor_index_arg(proj: &MltProject, args: &Value, key: &str) -> AppResult<Option<usize>> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    if let Some(n) = val.as_u64() {
        return Ok(Some(n as usize));
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        if let Ok(n) = trimmed.parse::<usize>() {
            return Ok(Some(n));
        }
        let pl_id = proj.resolve_track_id(trimmed)?;
        let idx = proj.track_tractor_index(&pl_id).ok_or_else(|| {
            AppError::not_found(format!("Faixa '{trimmed}' ('{pl_id}') não está no tractor principal."))
        })?;
        return Ok(Some(idx));
    }
    Err(AppError::invalid_arg(format!(
        "Parâmetro '{key}' deve ser um índice inteiro do tractor ou nome da faixa (ex.: 'V1', 'V2')."
    )))
}

pub(crate) fn import_media_internal(
    proj: &mut MltProject,
    media_path: &str,
    duration_override: Option<f64>,
    producer_id: Option<&str>,
) -> AppResult<(String, f64, bool)> {
    let p = PathBuf::from(media_path);
    let norm = norm_path(&p);
    if let Some((existing_id, existing_dur)) = proj.find_producer_by_resource(&norm) {
        return Ok((existing_id, existing_dur, false));
    }

    let fps = proj.fps();
    let is_img = is_image_ext(&p);
    let dur_s = if let Some(d) = duration_override {
        d.max(0.04)
    } else if is_img {
        5.0
    } else {
        probe_media(media_path)
            .ok()
            .and_then(|v| {
                let fmt_d = v.get("duration_seconds").and_then(Value::as_f64).filter(|&d| d > 0.0);
                let vid_d = v.get("video_duration_seconds").and_then(Value::as_f64).filter(|&d| d > 0.0);
                match (fmt_d, vid_d) {
                    (Some(f), Some(vd)) => Some(f.min(vd)),
                    (Some(f), None) => Some(f),
                    (None, Some(vd)) => Some(vd),
                    (None, None) => None,
                }
            })
            .unwrap_or(10.0)
    };

    let pid = match producer_id {
        Some(id) if !id.trim().is_empty() => id.to_string(),
        _ => proj.next_producer_id("producer"),
    };
    let frame_count = seconds_to_frames(dur_s, fps).max(1);
    let out_frame = frame_count.saturating_sub(1).to_string();
    let clipname = p.file_name().and_then(|n| n.to_str()).unwrap_or(&norm).to_string();

    let mut prod = XmlElement::with_attrs(
        "producer",
        vec![
            ("id", pid.clone()),
            ("in", "0".to_string()),
            ("out", out_frame.clone()),
        ],
    );
    prod.set_prop("length", frame_count.to_string());
    prod.set_prop("resource", norm);
    if is_img {
        prod.set_prop("mlt_service", "qimage");
        prod.set_prop("eof", "pause");
    } else {
        prod.set_prop("mlt_service", "avformat-novalidate");
    }
    prod.set_prop("kdenlive:clipname", clipname);

    proj.insert_producer(prod);
    proj.append_to_main_bin(&pid, &out_frame);
    Ok((pid, dur_s, true))
}

fn add_title_internal(
    proj: &mut MltProject,
    text: &str,
    track: &str,
    position_s: Option<f64>,
    duration_s: f64,
    font_size: i32,
    font_family: &str,
    color: &str,
    bg_color: &str,
    outline: i32,
    outline_color: &str,
    halign: &str,
    valign: &str,
    title_engine: &str,
) -> AppResult<Value> {
    let fps = proj.fps();
    let pid = proj.next_producer_id("title");
    let dur = duration_s.max(1.0 / fps.max(1.0));
    let frame_count = seconds_to_frames(dur, fps).max(1);
    let out_f = frame_count.saturating_sub(1).to_string();
    let engine = title_engine.trim().to_lowercase();

    let prod = if engine == "kdenlivetitle" {
        create_kdenlivetitle_producer(
            proj,
            &pid,
            frame_count,
            text,
            font_family,
            font_size,
            color,
            bg_color,
            outline,
            outline_color,
            halign,
            valign,
        )
    } else {
        let preview_name: String = text.chars().take(24).collect();
        let mut p = XmlElement::with_attrs(
            "producer",
            vec![
                ("id", pid.clone()),
                ("in", "0".to_string()),
                ("out", out_f.clone()),
            ],
        );
        p.set_prop("length", frame_count.to_string());
        p.set_prop("mlt_service", "qtext");
        p.set_prop("text", text);
        p.set_prop("family", font_family);
        p.set_prop("size", font_size.to_string());
        p.set_prop("fgcolour", color);
        p.set_prop("bgcolour", bg_color);
        p.set_prop("olcolour", outline_color);
        p.set_prop("outline", outline.to_string());
        p.set_prop("halign", halign);
        p.set_prop("valign", valign);
        p.set_prop("pad", "16");
        p.set_prop("kdenlive:clipname", format!("Texto: {preview_name}"));
        p
    };
    proj.insert_producer(prod);
    proj.append_to_main_bin(&pid, &out_f);

    let pl_id = proj.resolve_track_id(track)?;
    let cur_dur = proj.playlist_duration(&pl_id);
    let mut actual_start_s = cur_dur;
    let mut position_adjusted = false;
    let pl = proj.playlist_mut(&pl_id)?;
    if let Some(pos) = position_s {
        if pos > cur_dur + 0.001 {
            let blank_frames = seconds_to_frames(pos - cur_dur, fps).max(1);
            pl.push_child(XmlElement::with_attrs(
                "blank",
                vec![("length", blank_frames.to_string())],
            ));
            actual_start_s = cur_dur + frames_to_seconds(blank_frames, fps);
        } else if pos + 0.001 < cur_dur {
            position_adjusted = true;
        }
    }
    pl.push_child(XmlElement::with_attrs(
        "entry",
        vec![
            ("producer", pid.clone()),
            ("in", "0".to_string()),
            ("out", out_f),
        ],
    ));

    let mut resp = json!({
        "status": "title_added",
        "producer_id": pid,
        "title_engine": if engine == "kdenlivetitle" { "kdenlivetitle" } else { "qtext" },
        "track": pl_id,
        "text": text,
        "actual_start_s": (actual_start_s * 1000.0).round() / 1000.0,
        "position_adjusted": position_adjusted,
        "duration_s": (frames_to_seconds(frame_count, fps) * 1000.0).round() / 1000.0,
    });
    if position_adjusted {
        resp["warning"] = json!(format!(
            "position_tc solicitado era anterior ao fim atual da faixa ({cur_dur:.3}s); título inserido em {actual_start_s:.3}s."
        ));
    }
    Ok(resp)
}

pub(crate) fn append_clip_entry(
    proj: &mut MltProject,
    pl_id: &str,
    producer_id: &str,
    in_s: f64,
    out_s: f64,
    position_s: Option<f64>,
) -> AppResult<(usize, String, String, f64, bool)> {
    if out_s <= in_s {
        return Err(AppError::invalid_arg(format!("out_tc ({out_s:.3}s) deve ser maior que in_tc ({in_s:.3}s).")));
    }
    let fps = proj.fps();
    let cur_dur = proj.playlist_duration(pl_id);
    let mut actual_start_s = cur_dur;
    let mut position_adjusted = false;
    let pl = proj.playlist_mut(pl_id)?;
    if let Some(pos) = position_s {
        if pos > cur_dur + 0.001 {
            let blank_frames = seconds_to_frames(pos - cur_dur, fps).max(1);
            pl.push_child(XmlElement::with_attrs(
                "blank",
                vec![("length", blank_frames.to_string())],
            ));
            actual_start_s = cur_dur + frames_to_seconds(blank_frames, fps);
        } else if pos + 0.001 < cur_dur {
            position_adjusted = true;
        }
    }
    let in_f = seconds_to_frames(in_s, fps);
    let out_f = exclusive_end_to_inclusive_out(in_f, out_s, fps);
    let in_str = in_f.to_string();
    let out_str = out_f.to_string();
    pl.push_child(XmlElement::with_attrs(
        "entry",
        vec![
            ("producer", producer_id.to_string()),
            ("in", in_str.clone()),
            ("out", out_str.clone()),
        ],
    ));
    let entry_index = pl.playlist_item_indices().len().saturating_sub(1);
    Ok((entry_index, in_str, out_str, actual_start_s, position_adjusted))
}

fn trim_single_entry(proj: &mut MltProject, pl_id: &str, idx: usize, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let (raw_idx, cur_in_f, cur_out_f) = {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
        let indices = pl.playlist_item_indices();
        let &raw_idx = indices.get(idx).ok_or_else(|| {
            AppError::invalid_arg(format!(
                "entry_index {idx} fora do intervalo (0..{}).",
                indices.len().saturating_sub(1)
            ))
        })?;
        let Some(XmlNode::Element(el)) = pl.children.get(raw_idx) else {
            return Err(AppError::xml("Elemento inválido na playlist"));
        };
        if el.name != "entry" {
            return Err(AppError::invalid_arg(format!(
                "entry_index {idx} é '{}', não 'entry'.",
                el.name
            )));
        }
        let (in_f, out_f) = proj.entry_frame_range(el);
        (raw_idx, in_f, out_f)
    };

    let in_f = if args.get("in_tc").is_some() {
        seconds_to_frames(parse_time_value(args.get("in_tc"), fps), fps)
    } else {
        cur_in_f
    };
    let out_f = if args.get("out_tc").is_some() {
        let new_out = parse_time_value(args.get("out_tc"), fps);
        let new_in_s = frames_to_seconds(in_f, fps);
        if new_out <= new_in_s {
            return Err(AppError::invalid_arg(format!(
                "out_tc ({new_out:.3}s) deve ser maior que in_tc ({new_in_s:.3}s)."
            )));
        }
        exclusive_end_to_inclusive_out(in_f, new_out, fps)
    } else {
        if cur_out_f < in_f {
            return Err(AppError::invalid_arg(format!(
                "in_tc (frame {in_f}) ultrapassa o out atual do clipe (frame {cur_out_f})."
            )));
        }
        cur_out_f
    };

    let pl = proj.playlist_mut(pl_id)?;
    if let Some(XmlNode::Element(el)) = pl.children.get_mut(raw_idx) {
        el.set_attr("in", in_f.to_string());
        el.set_attr("out", out_f.to_string());
    }
    let dur_s = frames_to_seconds(out_f.saturating_sub(in_f) + 1, fps);
    Ok(json!({
        "status": "trimmed",
        "track": pl_id,
        "entry_index": idx,
        "in": in_f.to_string(),
        "out": out_f.to_string(),
        "duration_s": (dur_s * 1000.0).round() / 1000.0,
    }))
}

fn split_single_entry(
    proj: &mut MltProject,
    pl_id: &str,
    idx: usize,
    split_offset: f64,
    relative: bool,
) -> AppResult<Value> {
    let fps = proj.fps();
    let (raw_idx, orig, in_f, out_f) = {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
        let indices = pl.playlist_item_indices();
        let &raw_idx = indices
            .get(idx)
            .ok_or_else(|| AppError::invalid_arg(format!("entry_index {idx} fora do intervalo.")))?;
        let Some(XmlNode::Element(orig)) = pl.children.get(raw_idx).cloned() else {
            return Err(AppError::xml("Elemento inválido na playlist"));
        };
        if orig.name != "entry" {
            return Err(AppError::invalid_arg(format!(
                "entry_index {idx} não é um clipe ('entry')."
            )));
        }
        let (in_f, out_f) = proj.entry_frame_range(&orig);
        (raw_idx, orig, in_f, out_f)
    };

    let in_s = frames_to_seconds(in_f, fps);
    let out_excl_s = frames_to_seconds(out_f.saturating_add(1), fps);
    let split_source_s = if relative { in_s + split_offset } else { split_offset };
    let split_f = seconds_to_frames(split_source_s, fps);
    if split_f <= in_f || split_f > out_f {
        return Err(AppError::invalid_arg(format!(
            "Ponto de corte ({split_source_s:.3}s / frame {split_f}) precisa estar dentro de ({in_s:.3}s .. {out_excl_s:.3}s / frames {in_f}..={out_f})."
        )));
    }

    let first_out = split_f - 1;
    let mut first = orig.clone();
    first.set_attr("in", in_f.to_string());
    first.set_attr("out", first_out.to_string());
    let mut second = orig;
    second.set_attr("in", split_f.to_string());
    second.set_attr("out", out_f.to_string());

    let pl = proj.playlist_mut(pl_id)?;
    pl.children[raw_idx] = XmlNode::Element(first);
    pl.children.insert(raw_idx + 1, XmlNode::Element(second));

    let first_dur_s = frames_to_seconds(split_f - in_f, fps);
    let second_dur_s = frames_to_seconds(out_f - split_f + 1, fps);
    Ok(json!({
        "status": "split",
        "track": pl_id,
        "first_index": idx,
        "second_index": idx + 1,
        "split_tc": seconds_to_tc(frames_to_seconds(split_f, fps)),
        "split_frame": split_f,
        "first_duration_s": (first_dur_s * 1000.0).round() / 1000.0,
        "second_duration_s": (second_dur_s * 1000.0).round() / 1000.0,
    }))
}

fn move_single_entry(
    proj: &mut MltProject,
    from_id: &str,
    to_id: &str,
    from_idx: usize,
    to_idx_opt: Option<usize>,
) -> AppResult<Value> {
    let node = {
        let from_pl = proj.playlist_mut(from_id)?;
        let indices = from_pl.playlist_item_indices();
        let &raw_idx = indices.get(from_idx).ok_or_else(|| {
            AppError::invalid_arg(format!("entry_index {from_idx} fora do intervalo."))
        })?;
        from_pl.children.remove(raw_idx)
    };

    let target_index = {
        let to_pl = proj.playlist_mut(to_id)?;
        let indices = to_pl.playlist_item_indices();
        if let Some(ti) = to_idx_opt {
            if ti < indices.len() {
                to_pl.children.insert(indices[ti], node);
                ti
            } else {
                to_pl.children.push(node);
                indices.len()
            }
        } else {
            to_pl.children.push(node);
            indices.len()
        }
    };
    Ok(json!({
        "status": "moved",
        "from_track": from_id,
        "to_track": to_id,
        "new_entry_index": target_index,
    }))
}

fn remove_single_entry(
    proj: &mut MltProject,
    pl_id: &str,
    idx: usize,
    ripple: bool,
) -> AppResult<Value> {
    let (raw_idx, blank_frames_opt) = {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
        let indices = pl.playlist_item_indices();
        let &raw_idx = indices
            .get(idx)
            .ok_or_else(|| AppError::invalid_arg(format!("entry_index {idx} fora do intervalo.")))?;
        let bf = match pl.children.get(raw_idx) {
            Some(XmlNode::Element(el)) if el.name == "entry" && !ripple => {
                let (in_f, out_f) = proj.entry_frame_range(el);
                Some(out_f.saturating_sub(in_f) + 1)
            }
            _ => None,
        };
        (raw_idx, bf)
    };

    let pl = proj.playlist_mut(pl_id)?;
    let action = if let Some(blank_frames) = blank_frames_opt {
        pl.children[raw_idx] = XmlNode::Element(XmlElement::with_attrs(
            "blank",
            vec![("length", blank_frames.to_string())],
        ));
        "replaced_with_blank"
    } else {
        pl.children.remove(raw_idx);
        "removed_ripple"
    };
    Ok(json!({
        "status": action,
        "track": pl_id,
        "entry_index": idx,
    }))
}

fn is_project_mutation_tool(name: &str) -> bool {
    matches!(
        name,
        "kdenlive_add_track"
            | "kdenlive_remove_track"
            | "kdenlive_set_track_state"
            | "kdenlive_add_marker"
            | "kdenlive_remove_marker"
            | "kdenlive_import_media"
            | "kdenlive_add_clip"
            | "kdenlive_trim_clip"
            | "kdenlive_split_clip"
            | "kdenlive_move_clip"
            | "kdenlive_remove_clip"
            | "kdenlive_add_gap"
            | "kdenlive_auto_cut_silence"
            | "kdenlive_add_title"
            | "kdenlive_update_title"
            | "kdenlive_import_subtitles"
            | "kdenlive_add_filter"
            | "kdenlive_update_filter"
            | "kdenlive_remove_filter"
            | "kdenlive_apply_effect_preset"
            | "kdenlive_apply_lut"
            | "kdenlive_add_overlay"
            | "kdenlive_add_sfx"
            | "kdenlive_add_keyframes"
            | "kdenlive_apply_ken_burns"
            | "kdenlive_add_fade"
            | "kdenlive_transform_clip"
            | "kdenlive_duck_audio"
            | "kdenlive_add_speed"
            | "kdenlive_add_transition"
            | "kdenlive_remove_transition"
            | "kdenlive_add_cross_transition"
            | "kdenlive_normalize_audio"
            | "kdenlive_add_chroma_key"
            | "kdenlive_add_styled_subtitles"
            | "kdenlive_swap_proxy"
            | "kdenlive_add_motion_graphic"
            | "kdenlive_update_motion_graphic"
            | "kdenlive_add_stinger_transition"
            | "kdenlive_sync_motion_graphics"
    )
}

/// Executes any project-mutating tool in memory against `proj` (without saving to disk).
/// Used both by single-tool `dispatch` and atomically by `kdenlive_batch_edit`.
fn dispatch_project_op(proj: &mut MltProject, name: &str, args: &Value) -> AppResult<Value> {
    match name {
        "kdenlive_add_track" => {
            let track_name = req_str(args, "name")?;
            let is_audio = opt_bool(args, "is_audio", false);
            let (tid, tractor_index) = proj.add_track(track_name, is_audio)?;
            Ok(json!({
                "status": "track_added",
                "track_id": tid,
                "name": track_name,
                "is_audio": is_audio,
                "tractor_index": tractor_index,
            }))
        }

        "kdenlive_remove_track" => {
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let (removed_idx, removed_transitions) = proj.remove_track(&pl_id)?;
            Ok(json!({
                "status": "track_removed",
                "track_id": pl_id,
                "removed_tractor_index": removed_idx,
                "removed_transitions": removed_transitions,
            }))
        }

        "kdenlive_set_track_state" => {
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let new_name = opt_str(args, "name");
            let muted = args.get("muted").and_then(Value::as_bool);
            let hidden = args.get("hidden").and_then(Value::as_bool);
            let locked = args.get("locked").and_then(Value::as_bool);
            proj.set_track_state(&pl_id, new_name, muted, hidden, locked)
        }

        "kdenlive_add_marker" => {
            let fps = proj.fps();
            let time_s = parse_time_value(args.get("time_tc"), fps);
            let comment = req_str(args, "comment")?;
            let category = opt_i32(args, "category", 0);
            let marker = proj.add_marker(time_s, comment, category)?;
            Ok(json!({
                "status": "marker_added",
                "marker": marker,
                "time_s": (time_s * 1000.0).round() / 1000.0,
            }))
        }

        "kdenlive_remove_marker" => {
            let fps = proj.fps();
            let index = args.get("index").and_then(Value::as_u64).map(|v| v as usize);
            let comment = opt_str(args, "comment");
            let time_s = args.get("time_tc").map(|v| parse_time_value(Some(v), fps));
            let clear_all = opt_bool(args, "clear_all", false);
            if !clear_all && index.is_none() && comment.is_none() && time_s.is_none() {
                return Err(AppError::invalid_arg(
                    "Informe 'index', 'comment', 'time_tc' ou clear_all=true para remover marcadores.",
                ));
            }
            let removed = proj.remove_marker(index, comment, time_s, clear_all)?;
            Ok(json!({
                "status": "marker_removed",
                "removed_count": removed,
            }))
        }

        "kdenlive_import_media" => {
            let media_path = req_str(args, "media_path")?;
            let dur_override = args.get("duration_seconds").and_then(Value::as_f64);
            let pid_override = opt_str(args, "producer_id");
            let (pid, dur_s, created) = import_media_internal(proj, media_path, dur_override, pid_override)?;
            Ok(json!({
                "status": if created { "imported" } else { "already_exists" },
                "producer_id": pid,
                "media_path": norm_path(Path::new(media_path)),
                "duration_seconds": (dur_s * 10000.0).round() / 10000.0,
            }))
        }

        "kdenlive_add_clip" => {
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(opt_str(args, "track").unwrap_or("V1"))?;

            let (pid, prod_dur) = if let Some(pid_arg) = opt_str(args, "producer_id") {
                let prod = proj
                    .find_producer(pid_arg)
                    .ok_or_else(|| AppError::not_found(format!("producer_id '{pid_arg}' não existe no projeto.")))?;
                let d = proj.producer_duration_seconds(prod);
                (pid_arg.to_string(), d)
            } else if let Some(media) = opt_str(args, "media_path") {
                let (id, d, _) = import_media_internal(proj, media, None, None)?;
                (id, d)
            } else {
                return Err(AppError::invalid_arg("Informe 'producer_id' ou 'media_path'."));
            };

            let in_s = parse_time_value(args.get("in_tc"), fps);
            let out_s = if args.get("out_tc").is_some() {
                parse_time_value(args.get("out_tc"), fps)
            } else if args.get("duration").is_some() {
                in_s + parse_time_value(args.get("duration"), fps)
            } else {
                prod_dur
            };
            let pos_s = args.get("position_tc").map(|v| parse_time_value(Some(v), fps));

            let (entry_index, in_tc, out_tc, actual_start_s, position_adjusted) =
                append_clip_entry(proj, &pl_id, &pid, in_s, out_s, pos_s)?;
            let mut resp = json!({
                "status": "clip_added",
                "track": pl_id,
                "producer_id": pid,
                "in": in_tc,
                "out": out_tc,
                "actual_start_s": (actual_start_s * 1000.0).round() / 1000.0,
                "position_adjusted": position_adjusted,
                "duration_s": ((out_s - in_s) * 1000.0).round() / 1000.0,
                "entry_index": entry_index,
            });
            if position_adjusted {
                resp["warning"] = json!(format!(
                    "position_tc solicitado sobrepunha conteúdo existente na faixa; clipe inserido em {actual_start_s:.3}s."
                ));
            }
            Ok(resp)
        }

        "kdenlive_trim_clip" => {
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let idx = req_usize(args, "entry_index")?;
            let linked = if let Some(fp) = capture_entry_fingerprint(proj, &pl_id, idx) {
                find_linked_targets(proj, &pl_id, idx, &fp, args)?
            } else {
                Vec::new()
            };
            let mut res = trim_single_entry(proj, &pl_id, idx, args)?;
            if !linked.is_empty() {
                let mut linked_results = Vec::new();
                for (l_pl, l_idx) in linked {
                    if let Ok(lr) = trim_single_entry(proj, &l_pl, l_idx, args) {
                        linked_results.push(lr);
                    }
                }
                res["linked_results"] = json!(linked_results);
            }
            Ok(res)
        }

        "kdenlive_split_clip" => {
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let idx = req_usize(args, "entry_index")?;
            let split_offset = parse_time_value(args.get("split_at"), fps);
            let relative = opt_bool(args, "relative_to_clip", true);
            let linked = if let Some(fp) = capture_entry_fingerprint(proj, &pl_id, idx) {
                find_linked_targets(proj, &pl_id, idx, &fp, args)?
            } else {
                Vec::new()
            };
            let mut res = split_single_entry(proj, &pl_id, idx, split_offset, relative)?;
            if !linked.is_empty() {
                let mut linked_results = Vec::new();
                for (l_pl, l_idx) in linked {
                    if let Ok(lr) = split_single_entry(proj, &l_pl, l_idx, split_offset, relative) {
                        linked_results.push(lr);
                    }
                }
                res["linked_results"] = json!(linked_results);
            }
            Ok(res)
        }

        "kdenlive_move_clip" => {
            let from_id = proj.resolve_track_id(req_str(args, "from_track")?)?;
            let to_id = proj.resolve_track_id(opt_str(args, "to_track").unwrap_or(&from_id))?;
            let from_idx = req_usize(args, "entry_index")?;
            let to_idx_opt = args.get("to_index").and_then(Value::as_u64).map(|v| v as usize);
            let linked = if from_id == to_id {
                if let Some(fp) = capture_entry_fingerprint(proj, &from_id, from_idx) {
                    find_linked_targets(proj, &from_id, from_idx, &fp, args)?
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            let mut res = move_single_entry(proj, &from_id, &to_id, from_idx, to_idx_opt)?;
            if !linked.is_empty() {
                let mut linked_results = Vec::new();
                for (l_pl, l_idx) in linked {
                    if let Ok(lr) = move_single_entry(proj, &l_pl, &l_pl, l_idx, to_idx_opt) {
                        linked_results.push(lr);
                    }
                }
                res["linked_results"] = json!(linked_results);
            }
            Ok(res)
        }

        "kdenlive_remove_clip" => {
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let idx = req_usize(args, "entry_index")?;
            let ripple = opt_bool(args, "ripple", true);
            let linked = if let Some(fp) = capture_entry_fingerprint(proj, &pl_id, idx) {
                find_linked_targets(proj, &pl_id, idx, &fp, args)?
            } else {
                Vec::new()
            };
            let mut res = remove_single_entry(proj, &pl_id, idx, ripple)?;
            if !linked.is_empty() {
                let mut linked_results = Vec::new();
                for (l_pl, l_idx) in linked {
                    if let Ok(lr) = remove_single_entry(proj, &l_pl, l_idx, ripple) {
                        linked_results.push(lr);
                    }
                }
                res["linked_results"] = json!(linked_results);
            }
            Ok(res)
        }

        "kdenlive_add_gap" => {
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let dur_s = parse_time_value(args.get("duration"), fps);
            if dur_s <= 0.0 {
                return Err(AppError::invalid_arg("duration deve ser maior que 0."));
            }
            let blank_frames = seconds_to_frames(dur_s, fps).max(1);
            let at_idx = args.get("at_index").and_then(Value::as_u64).map(|v| v as usize);
            let pl = proj.playlist_mut(&pl_id)?;
            let blank = XmlNode::Element(XmlElement::with_attrs(
                "blank",
                vec![("length", blank_frames.to_string())],
            ));
            if let Some(idx) = at_idx {
                let indices = pl.playlist_item_indices();
                if idx < indices.len() {
                    pl.children.insert(indices[idx], blank);
                } else {
                    pl.children.push(blank);
                }
            } else {
                pl.children.push(blank);
            }
            Ok(json!({
                "status": "gap_added",
                "track": pl_id,
                "frames": blank_frames,
                "duration_s": (frames_to_seconds(blank_frames, fps) * 1000.0).round() / 1000.0,
            }))
        }

        "kdenlive_auto_cut_silence" => {
            let media_path = req_str(args, "media_path")?;
            let track = opt_str(args, "track").unwrap_or("V1");
            let noise_db = opt_f64(args, "noise_db", -35.0);
            let min_duration = opt_f64(args, "min_duration", 0.5);
            let padding_s = opt_f64(args, "padding_s", 0.08);
            let also_audio_track = opt_str(args, "also_audio_track");
            let replace_track = opt_bool(args, "replace_track", true);

            let analysis = detect_silence(media_path, noise_db, min_duration, padding_s)?;
            let segments = analysis
                .get("speech_segments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if segments.is_empty() {
                return Err(AppError::process("Nenhum segmento de fala encontrado com os limiares informados."));
            }

            let (pid, _, _) = import_media_internal(proj, media_path, None, None)?;
            let pl_id = proj.resolve_track_id(track)?;
            let a_pl_id = match also_audio_track {
                Some(t) => Some(proj.resolve_track_id(t)?),
                None => None,
            };

            let mut cleared_items = 0usize;
            if replace_track {
                cleared_items += proj.clear_playlist_items(&pl_id)?;
                if let Some(ref aid) = a_pl_id {
                    cleared_items += proj.clear_playlist_items(aid)?;
                }
            }

            let mut added = 0usize;
            for seg in &segments {
                let st = seg.get("start_s").and_then(Value::as_f64).unwrap_or(0.0);
                let en = seg.get("end_s").and_then(Value::as_f64).unwrap_or(0.0);
                if en <= st + 0.05 {
                    continue;
                }
                append_clip_entry(proj, &pl_id, &pid, st, en, None)?;
                if let Some(ref aid) = a_pl_id {
                    append_clip_entry(proj, aid, &pid, st, en, None)?;
                }
                added += 1;
            }
            let total_dur = proj.total_duration_seconds();
            Ok(json!({
                "status": "auto_cut_complete",
                "producer_id": pid,
                "track": pl_id,
                "also_audio_track": a_pl_id,
                "replace_track": replace_track,
                "cleared_items": cleared_items,
                "clips_added": added,
                "original_duration_s": analysis.get("total_duration_s"),
                "kept_speech_duration_s": analysis.get("kept_speech_duration_s"),
                "removed_duration_s": analysis.get("removed_duration_s"),
                "timeline_duration_s": (total_dur * 1000.0).round() / 1000.0,
            }))
        }

        "kdenlive_add_title" => {
            let fps = proj.fps();
            let pos_s = args.get("position_tc").map(|v| parse_time_value(Some(v), fps));
            let dur_s = if args.get("duration").is_some() {
                parse_time_value(args.get("duration"), fps)
            } else {
                4.0
            };
            add_title_internal(
                proj,
                req_str(args, "text")?,
                opt_str(args, "track").unwrap_or("V2"),
                pos_s,
                dur_s,
                opt_i32(args, "font_size", 64),
                opt_str(args, "font_family").unwrap_or("Sans"),
                opt_str(args, "color").unwrap_or("#FFFFFFFF"),
                opt_str(args, "bg_color").unwrap_or("#00000000"),
                opt_i32(args, "outline", 3),
                opt_str(args, "outline_color").unwrap_or("#FF000000"),
                opt_str(args, "halign").unwrap_or("center"),
                opt_str(args, "valign").unwrap_or("bottom"),
                opt_str(args, "title_engine").unwrap_or("qtext"),
            )
        }

        "kdenlive_update_title" => update_title_op(proj, args),

        "kdenlive_import_subtitles" => {
            let srt_path = req_str(args, "srt_path")?;
            let content = fs::read_to_string(srt_path)?;
            let mut cues = parse_srt(&content);
            if cues.is_empty() {
                return Err(AppError::invalid_arg("Nenhuma legenda válida encontrada no arquivo SRT."));
            }
            cues.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
            let track = opt_str(args, "track").unwrap_or("V2");
            let pl_id = proj.resolve_track_id(track)?;
            let font_size = opt_i32(args, "font_size", 48);
            let font_family = opt_str(args, "font_family").unwrap_or("Sans");
            let color = opt_str(args, "color").unwrap_or("#FFFFFFFF");
            let bg_color = opt_str(args, "bg_color").unwrap_or("#80000000");
            let outline = opt_i32(args, "outline", 2);
            let outline_color = opt_str(args, "outline_color").unwrap_or("#FF000000");
            let title_engine = opt_str(args, "title_engine").unwrap_or("qtext");

            let mut imported = 0usize;
            let mut adjusted_cues = 0usize;
            let mut skipped_overlaps = 0usize;
            let min_frame_s = (1.0 / proj.fps().max(1.0)).max(0.02);

            for cue in &cues {
                let cur_dur = proj.playlist_duration(&pl_id);
                let eff_start = if cue.start_s < cur_dur {
                    adjusted_cues += 1;
                    cur_dur
                } else {
                    cue.start_s
                };
                let eff_dur = cue.end_s - eff_start;
                if eff_dur < min_frame_s {
                    skipped_overlaps += 1;
                    continue;
                }
                add_title_internal(
                    proj,
                    &cue.text,
                    &pl_id,
                    Some(eff_start),
                    eff_dur,
                    font_size,
                    font_family,
                    color,
                    bg_color,
                    outline,
                    outline_color,
                    "center",
                    "bottom",
                    title_engine,
                )?;
                imported += 1;
            }
            Ok(json!({
                "status": "subtitles_imported",
                "srt_path": norm_path(Path::new(srt_path)),
                "track": pl_id,
                "cues_imported": imported,
                "adjusted_overlaps": adjusted_cues,
                "skipped_overlaps": skipped_overlaps,
            }))
        }

        "kdenlive_add_filter" => {
            let fps = proj.fps();
            let track = req_str(args, "track")?;
            let service = req_str(args, "mlt_service")?;
            let allow_letterbox = opt_bool(args, "allow_letterbox", false);
            let empty_map = serde_json::Map::new();
            let params = args.get("params").and_then(Value::as_object).unwrap_or(&empty_map);
            let (in_s, out_s) = parse_optional_tc_range(args, fps)?;
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);

            let (pl_id, flt_id) = push_filter_to_target(proj, track, entry_idx_opt, service, params, in_s, out_s)?;
            let mut resp = json!({
                "status": "filter_added",
                "filter_id": flt_id,
                "mlt_service": service,
                "track": pl_id,
                "entry_index": entry_idx_opt,
            });
            if service.eq_ignore_ascii_case("frei0r.letterb0xed") && !allow_letterbox {
                resp["warning"] = json!("Regra padrão: evite bordas pretas/letterbox salvo pedido explícito do usuário (remova com kdenlive_remove_filter se não foi solicitado).");
            }
            Ok(resp)
        }

        "kdenlive_update_filter" => {
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let filter_id = opt_str(args, "filter_id");
            let mlt_service = opt_str(args, "mlt_service");
            if filter_id.is_none() && mlt_service.is_none() {
                return Err(AppError::invalid_arg("Informe 'filter_id' ou 'mlt_service' para atualizar."));
            }
            let params = args.get("params").and_then(Value::as_object);
            let in_frame = parse_optional_nullable_frame(args, "in_tc", fps);
            let out_frame = parse_optional_nullable_frame(args, "out_tc", fps);
            let (updated_id, svc) = proj.update_filter(
                &pl_id,
                entry_idx_opt,
                filter_id,
                mlt_service,
                params,
                in_frame,
                out_frame,
            )?;
            Ok(json!({
                "status": "filter_updated",
                "filter_id": updated_id,
                "mlt_service": svc,
                "track": pl_id,
                "entry_index": entry_idx_opt,
            }))
        }

        "kdenlive_remove_filter" => {
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let filter_id = opt_str(args, "filter_id");
            let mlt_service = opt_str(args, "mlt_service");
            if filter_id.is_none() && mlt_service.is_none() {
                return Err(AppError::invalid_arg("Informe 'filter_id' ou 'mlt_service' para remover."));
            }
            let removed = proj.remove_filter(&pl_id, entry_idx_opt, filter_id, mlt_service)?;
            Ok(json!({
                "status": "filter_removed",
                "track": pl_id,
                "entry_index": entry_idx_opt,
                "removed_count": removed,
            }))
        }

        "kdenlive_apply_effect_preset" => {
            let fps = proj.fps();
            let preset_name = req_str(args, "preset_name")?;
            let track = opt_str(args, "track").unwrap_or("V1");
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let intensity = opt_f64(args, "intensity", 1.0);
            let (in_s, out_s) = parse_optional_tc_range(args, fps)?;

            let (_, presets_doc) = load_presets_json(opt_str(args, "assets_dir"))?;
            let preset_def = presets_doc
                .get("presets")
                .and_then(|m| m.get(preset_name))
                .ok_or_else(|| AppError::not_found(format!("Preset '{preset_name}' não encontrado em presets.json.")))?;
            let filters_arr = preset_def
                .get("filters")
                .and_then(Value::as_array)
                .ok_or_else(|| AppError::invalid_arg(format!("Preset '{preset_name}' sem lista 'filters'.")))?;

            let mut applied = Vec::new();
            for f in filters_arr {
                let svc = f.get("mlt_service").and_then(Value::as_str).unwrap_or("");
                if svc.is_empty() {
                    continue;
                }
                let empty_map = serde_json::Map::new();
                let raw_params = f.get("params").and_then(Value::as_object).unwrap_or(&empty_map);
                let scaled = scale_preset_params(svc, raw_params, intensity);
                let (_, flt_id) = push_filter_to_target(proj, track, entry_idx_opt, svc, &scaled, in_s, out_s)?;
                applied.push(json!({ "filter_id": flt_id, "mlt_service": svc, "params": scaled }));
            }
            Ok(json!({
                "status": "preset_applied",
                "preset_name": preset_name,
                "category": preset_def.get("category"),
                "intensity": intensity,
                "track": track,
                "entry_index": entry_idx_opt,
                "filters_applied": applied,
            }))
        }

        "kdenlive_apply_lut" => {
            let fps = proj.fps();
            let lut_input = req_str(args, "lut")?;
            let lut_path = resolve_asset_file("luts", lut_input, &["cube", "3dl"], opt_str(args, "assets_dir"))?;
            let interp = opt_str(args, "interp").unwrap_or("tetrahedral");
            let track = opt_str(args, "track").unwrap_or("V1");
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let (in_s, out_s) = parse_optional_tc_range(args, fps)?;

            let mut params = serde_json::Map::new();
            params.insert("av.file".to_string(), json!(escape_ffmpeg_filter_path(&lut_path)));
            params.insert("av.interp".to_string(), json!(interp));
            let (pl_id, flt_id) = push_filter_to_target(proj, track, entry_idx_opt, "avfilter.lut3d", &params, in_s, out_s)?;
            Ok(json!({
                "status": "lut_applied",
                "filter_id": flt_id,
                "lut_path": norm_path(&lut_path),
                "interp": interp,
                "track": pl_id,
                "entry_index": entry_idx_opt,
            }))
        }

        "kdenlive_add_overlay" => {
            let fps = proj.fps();
            let overlay_input = req_str(args, "overlay")?;
            let ov_path = resolve_asset_file(
                "overlays",
                overlay_input,
                &["mp4", "mov", "webm", "mkv", "png", "gif"],
                opt_str(args, "assets_dir"),
            )?;
            let ov_path_str = norm_path(&ov_path);
            let track = opt_str(args, "track").unwrap_or("V2");
            let base_track = opt_str(args, "base_track").unwrap_or("V1");
            let blend_name = opt_str(args, "blend_mode").unwrap_or("screen");
            let compositing = parse_blend_mode(blend_name);
            let opacity = opt_f64(args, "opacity", 1.0).clamp(0.0, 1.0);
            let pos_s = args.get("position_tc").map(|v| parse_time_value(Some(v), fps));

            let (pid, dur_s, _) = import_media_internal(proj, &ov_path_str, None, None)?;
            let mut clip_dur = if args.get("duration").is_some() {
                parse_time_value(args.get("duration"), fps).min(dur_s).max(0.04)
            } else {
                dur_s
            };
            let clamp_to_video = opt_bool(args, "clamp_to_video", true);
            let mut clamped_to_video = false;
            let pl_id = proj.resolve_track_id(track)?;
            let base_pl_id = proj.resolve_track_id(base_track)?;
            if clamp_to_video {
                let v_dur = proj.playlist_duration(&base_pl_id);
                let start_s = pos_s.unwrap_or_else(|| proj.playlist_duration(&pl_id));
                if v_dur > 0.0 && start_s < v_dur && start_s + clip_dur > v_dur {
                    clip_dur = (v_dur - start_s).max(0.04);
                    clamped_to_video = true;
                }
            }
            let (entry_idx, in_f, out_f, actual_start_s, position_adjusted) =
                append_clip_entry(proj, &pl_id, &pid, 0.0, clip_dur, pos_s)?;
            if opacity < 0.999 {
                let mut params = serde_json::Map::new();
                let is_additive = matches!(compositing, 12 | 14 | 17);
                params.insert("level".to_string(), json!(if is_additive { opacity } else { 1.0 }));
                params.insert("alpha".to_string(), json!(opacity));
                let _ = push_filter_to_target(proj, &pl_id, Some(entry_idx), "brightness", &params, None, None)?;
            }
            let (a_idx, b_idx) = proj.set_track_blend_mode(&pl_id, Some(&base_pl_id), compositing)?;
            let mut resp = json!({
                "status": "overlay_added",
                "overlay_path": ov_path_str,
                "producer_id": pid,
                "track": pl_id,
                "base_track": base_pl_id,
                "a_track": a_idx,
                "b_track": b_idx,
                "blend_mode": blend_name,
                "compositing": compositing,
                "opacity": opacity,
                "actual_start_s": (actual_start_s * 1000.0).round() / 1000.0,
                "position_adjusted": position_adjusted,
                "duration_s": (clip_dur * 1000.0).round() / 1000.0,
                "clamped_to_video": clamped_to_video,
                "entry_index": entry_idx,
                "in": in_f,
                "out": out_f,
            });
            if position_adjusted {
                resp["warning"] = json!(format!(
                    "position_tc sobrepunha conteúdo existente em '{pl_id}'; overlay inserido em {actual_start_s:.3}s."
                ));
            }
            Ok(resp)
        }

        "kdenlive_add_sfx" => {
            let fps = proj.fps();
            let sfx_input = req_str(args, "sfx")?;
            let sfx_path = resolve_asset_file(
                "sfx",
                sfx_input,
                &["wav", "mp3", "flac", "ogg", "m4a"],
                opt_str(args, "assets_dir"),
            )?;
            let sfx_path_str = norm_path(&sfx_path);
            let track = opt_str(args, "track").unwrap_or("A2");
            let pos_s = args.get("position_tc").map(|v| parse_time_value(Some(v), fps));
            let vol = opt_f64(args, "volume", 0.75).clamp(0.0, 10.0);
            let fade_in_s = opt_f64(args, "fade_in_s", 0.0).max(0.0);
            let fade_out_s = opt_f64(args, "fade_out_s", 0.0).max(0.0);

            let (pid, dur_s, _) = import_media_internal(proj, &sfx_path_str, None, None)?;
            let mut clip_dur = if args.get("duration").is_some() {
                parse_time_value(args.get("duration"), fps).min(dur_s).max(0.04)
            } else {
                dur_s
            };
            let clamp_to_video = opt_bool(args, "clamp_to_video", true);
            let mut clamped_to_video = false;
            let pl_id = proj.resolve_track_id(track)?;
            if clamp_to_video {
                let v_dur = proj.video_duration_seconds();
                let start_s = pos_s.unwrap_or_else(|| proj.playlist_duration(&pl_id));
                if v_dur > 0.0 && start_s < v_dur && start_s + clip_dur > v_dur {
                    clip_dur = (v_dur - start_s).max(0.04);
                    clamped_to_video = true;
                }
            }
            let (entry_idx, in_f, out_f, actual_start_s, position_adjusted) =
                append_clip_entry(proj, &pl_id, &pid, 0.0, clip_dur, pos_s)?;

            let mut params = serde_json::Map::new();
            let vol_db = linear_to_db(vol);
            if fade_in_s > 0.005 || fade_out_s > 0.005 {
                let end_f = seconds_to_frames(clip_dur, fps).saturating_sub(1);
                let fi_f = seconds_to_frames(fade_in_s, fps).min(end_f);
                let fo_f = end_f.saturating_sub(seconds_to_frames(fade_out_s, fps));
                let mut parts: Vec<String> = Vec::new();
                if fi_f > 0 {
                    parts.push("0=-70.00".to_string());
                    parts.push(format!("{fi_f}={vol_db:.2}"));
                } else {
                    parts.push(format!("0={vol_db:.2}"));
                }
                if fade_out_s > 0.005 && fo_f > fi_f && fo_f < end_f {
                    parts.push(format!("{fo_f}={vol_db:.2}"));
                    parts.push(format!("{end_f}=-70.00"));
                } else if fade_out_s > 0.005 && end_f > fi_f {
                    parts.push(format!("{end_f}=-70.00"));
                }
                params.insert("level".to_string(), json!(parts.join(";")));
            } else {
                params.insert("level".to_string(), json!((vol_db * 100.0).round() / 100.0));
            }
            let _ = push_filter_to_target(proj, &pl_id, Some(entry_idx), "volume", &params, None, None)?;
            let mut resp = json!({
                "status": "sfx_added",
                "sfx_path": sfx_path_str,
                "producer_id": pid,
                "track": pl_id,
                "entry_index": entry_idx,
                "volume": vol,
                "actual_start_s": (actual_start_s * 1000.0).round() / 1000.0,
                "position_adjusted": position_adjusted,
                "duration_s": (clip_dur * 1000.0).round() / 1000.0,
                "clamped_to_video": clamped_to_video,
                "in": in_f,
                "out": out_f,
            });
            if position_adjusted {
                resp["warning"] = json!(format!(
                    "position_tc sobrepunha conteúdo existente em '{pl_id}'; SFX inserido em {actual_start_s:.3}s."
                ));
            }
            Ok(resp)
        }

        "kdenlive_add_keyframes" => {
            let fps = proj.fps();
            let track = req_str(args, "track")?;
            let service = req_str(args, "mlt_service")?;
            let property = req_str(args, "property")?;
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let relative_to_clip = opt_bool(args, "relative_to_clip", entry_idx_opt.is_some());
            let clip_to_keyframes = opt_bool(args, "clip_to_keyframes", false);
            let kfs = args
                .get("keyframes")
                .and_then(Value::as_array)
                .ok_or_else(|| AppError::invalid_arg("Informe 'keyframes' como lista de objetos { time_tc, value }."))?;
            if kfs.is_empty() {
                return Err(AppError::invalid_arg("Lista 'keyframes' vazia."));
            }

            let base_frame = if relative_to_clip {
                if let Some(idx) = entry_idx_opt {
                    let pl_id = proj.resolve_track_id(track)?;
                    let pl = proj
                        .root
                        .find_child_with_attr("playlist", "id", &pl_id)
                        .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
                    let indices = pl.playlist_item_indices();
                    let &raw_idx = indices.get(idx).ok_or_else(|| {
                        AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
                    })?;
                    match pl.children.get(raw_idx) {
                        Some(XmlNode::Element(el)) if el.name == "entry" => proj.entry_frame_range(el).0,
                        _ => return Err(AppError::invalid_arg(format!("entry_index {idx} não é um clipe ('entry')."))),
                    }
                } else {
                    0
                }
            } else {
                0
            };

            let mut pairs: Vec<(u64, String)> = Vec::with_capacity(kfs.len());
            for kf in kfs {
                let t_s = parse_time_value(kf.get("time_tc"), fps);
                let f = base_frame.saturating_add(seconds_to_frames(t_s, fps));
                let val_str = match kf.get("value") {
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                    None => return Err(AppError::invalid_arg("Cada keyframe precisa do campo 'value'.")),
                };
                pairs.push((f, val_str));
            }
            pairs.sort_by_key(|(f, _)| *f);
            let mut dedup_pairs: Vec<(u64, String)> = Vec::with_capacity(pairs.len());
            for (f, v) in pairs {
                if let Some(last) = dedup_pairs.last_mut() {
                    if last.0 == f {
                        last.1 = v;
                        continue;
                    }
                }
                dedup_pairs.push((f, v));
            }
            let expr = dedup_pairs.iter().map(|(f, v)| format!("{f}={v}")).collect::<Vec<_>>().join(";");
            let min_s = dedup_pairs.first().map(|(f, _)| frames_to_seconds(*f, fps));
            let max_s = dedup_pairs.last().map(|(f, _)| frames_to_seconds(*f, fps));

            let base_s = frames_to_seconds(base_frame, fps);
            let (raw_in_s, raw_out_s) = parse_optional_tc_range(args, fps)?;
            let filter_in_s = if let Some(v) = raw_in_s {
                Some(base_s + v)
            } else if clip_to_keyframes {
                min_s
            } else {
                None
            };
            let filter_out_s = if let Some(v) = raw_out_s {
                Some(base_s + v)
            } else if clip_to_keyframes {
                max_s
            } else {
                None
            };

            let mut params = serde_json::Map::new();
            params.insert(property.to_string(), json!(expr));
            if let Some(extra) = args.get("extra_params").and_then(Value::as_object) {
                for (k, v) in extra {
                    params.insert(k.clone(), v.clone());
                }
            }
            let (pl_id, flt_id) = push_filter_to_target(
                proj,
                track,
                entry_idx_opt,
                service,
                &params,
                filter_in_s,
                filter_out_s,
            )?;
            Ok(json!({
                "status": "keyframes_added",
                "filter_id": flt_id,
                "mlt_service": service,
                "property": property,
                "base_frame_offset": base_frame,
                "relative_to_clip": relative_to_clip,
                "clip_to_keyframes": clip_to_keyframes,
                "expression": expr,
                "track": pl_id,
                "entry_index": entry_idx_opt,
            }))
        }

        "kdenlive_apply_ken_burns" => {
            let w = proj.width() as f64;
            let h = proj.height() as f64;
            let track = opt_str(args, "track").unwrap_or("V1");
            let entry_idx = req_usize(args, "entry_index")?;
            let pl_id = proj.resolve_track_id(track)?;

            let (in_f, out_f) = {
                let pl = proj
                    .root
                    .find_child_with_attr("playlist", "id", &pl_id)
                    .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
                let indices = pl.playlist_item_indices();
                let &raw_idx = indices.get(entry_idx).ok_or_else(|| {
                    AppError::invalid_arg(format!("entry_index {entry_idx} fora do intervalo."))
                })?;
                let Some(XmlNode::Element(el)) = pl.children.get(raw_idx) else {
                    return Err(AppError::xml("Elemento inválido na playlist"));
                };
                if el.name != "entry" {
                    return Err(AppError::invalid_arg(format!("entry_index {entry_idx} não é um clipe ('entry').")));
                }
                proj.entry_frame_range(el)
            };

            let preset = opt_str(args, "preset").unwrap_or("push_in").to_lowercase();
            let (z0_def, z1_def, cx0_def, cy0_def, cx1_def, cy1_def) = match preset.as_str() {
                "pull_out" => (1.14, 1.00, 0.50, 0.50, 0.50, 0.50),
                "pan_left" => (1.12, 1.12, 0.85, 0.50, 0.15, 0.50),
                "pan_right" => (1.12, 1.12, 0.15, 0.50, 0.85, 0.50),
                "hero_focus_right" => (1.14, 1.20, 0.72, 0.45, 0.76, 0.44),
                "hero_focus_left" => (1.14, 1.20, 0.28, 0.45, 0.24, 0.44),
                _ => (1.00, 1.10, 0.50, 0.50, 0.50, 0.50),
            };
            let z0 = opt_f64(args, "zoom_start", z0_def).max(1.0);
            let z1 = opt_f64(args, "zoom_end", z1_def).max(1.0);
            let cx0 = opt_f64(args, "center_x_start", opt_f64(args, "center_x", cx0_def)).clamp(0.0, 1.0);
            let cy0 = opt_f64(args, "center_y_start", opt_f64(args, "center_y", cy0_def)).clamp(0.0, 1.0);
            let cx1 = opt_f64(args, "center_x_end", opt_f64(args, "center_x", cx1_def)).clamp(0.0, 1.0);
            let cy1 = opt_f64(args, "center_y_end", opt_f64(args, "center_y", cy1_def)).clamp(0.0, 1.0);

            let calc_rect = |zoom: f64, cx: f64, cy: f64| -> String {
                let sw = (w * zoom).round();
                let sh = (h * zoom).round();
                let x = (-(sw - w) * cx).round().clamp(-(sw - w), 0.0) as i64;
                let y = (-(sh - h) * cy).round().clamp(-(sh - h), 0.0) as i64;
                format!("{x} {y} {} {} 1", sw as i64, sh as i64)
            };
            let rect_expr = format!("{in_f}={};{out_f}={}", calc_rect(z0, cx0, cy0), calc_rect(z1, cx1, cy1));
            let mut params = serde_json::Map::new();
            params.insert("rect".to_string(), json!(rect_expr));
            params.insert("compositing".to_string(), json!(0));
            params.insert("distort".to_string(), json!(0));
            params.insert("rotate_center".to_string(), json!(1));
            let (_, flt_id) = push_filter_to_target_frames(
                proj,
                &pl_id,
                Some(entry_idx),
                "qtblend",
                &params,
                Some(in_f),
                Some(out_f),
            )?;
            Ok(json!({
                "status": "ken_burns_applied",
                "filter_id": flt_id,
                "preset": preset,
                "track": pl_id,
                "entry_index": entry_idx,
                "rect": rect_expr,
            }))
        }

        "kdenlive_add_fade" => add_fade_op(proj, args),
        "kdenlive_transform_clip" => transform_clip_op(proj, args),
        "kdenlive_duck_audio" => duck_audio_op(proj, args),
        "kdenlive_add_chroma_key" => add_chroma_key_op(proj, args),
        "kdenlive_add_styled_subtitles" => add_styled_subtitles_op(proj, args),
        "kdenlive_swap_proxy" => swap_proxy_op(proj, args),

        "kdenlive_add_speed" => {
            let fps = proj.fps();
            let media_path = req_str(args, "media_path")?;
            let speed = opt_f64(args, "speed", 1.5);
            if speed <= 0.05 || speed > 20.0 {
                return Err(AppError::invalid_arg("speed deve estar entre 0.05 e 20.0."));
            }
            let norm = norm_path(Path::new(media_path));
            let orig_dur = probe_media(media_path)
                .ok()
                .and_then(|v| v.get("duration_seconds").and_then(Value::as_f64))
                .filter(|&d| d > 0.0)
                .unwrap_or(10.0);
            let new_dur = (orig_dur / speed).max(1.0 / fps.max(1.0));
            let pid = proj.next_producer_id("speed");
            let frame_count = seconds_to_frames(new_dur, fps).max(1);
            let out_f = frame_count.saturating_sub(1).to_string();
            // MLT timewarp producer expects `[speed:resource]` (without repeating `timewarp:`).
            let speed_res = format!("{speed:.4}:{norm}");

            let mut prod = XmlElement::with_attrs(
                "producer",
                vec![
                    ("id", pid.clone()),
                    ("in", "0".to_string()),
                    ("out", out_f.clone()),
                ],
            );
            prod.set_prop("length", frame_count.to_string());
            prod.set_prop("resource", speed_res.clone());
            prod.set_prop("mlt_service", "timewarp");
            prod.set_prop("warp_speed", format!("{speed:.4}"));
            prod.set_prop("warp_resource", norm.clone());
            prod.set_prop("warp_pitch", "0");
            prod.set_prop(
                "kdenlive:clipname",
                format!(
                    "{} ({}x)",
                    Path::new(&norm).file_name().and_then(|n| n.to_str()).unwrap_or("clip"),
                    format!("{speed:.2}").trim_end_matches('0').trim_end_matches('.')
                ),
            );
            proj.insert_producer(prod);
            proj.append_to_main_bin(&pid, &out_f);

            let track = opt_str(args, "track").unwrap_or("V1");
            let pl_id = proj.resolve_track_id(track)?;
            let pos_s = args.get("position_tc").map(|v| parse_time_value(Some(v), fps));
            let (entry_idx, in_tc, out_tc_res, actual_start_s, position_adjusted) =
                append_clip_entry(proj, &pl_id, &pid, 0.0, new_dur, pos_s)?;
            Ok(json!({
                "status": "speed_clip_added",
                "producer_id": pid,
                "track": pl_id,
                "entry_index": entry_idx,
                "speed": speed,
                "actual_start_s": (actual_start_s * 1000.0).round() / 1000.0,
                "position_adjusted": position_adjusted,
                "original_duration_s": (orig_dur * 1000.0).round() / 1000.0,
                "new_duration_s": (new_dur * 1000.0).round() / 1000.0,
                "in": in_tc,
                "out": out_tc_res,
            }))
        }

        "kdenlive_add_transition" => {
            let fps = proj.fps();
            let service = opt_str(args, "mlt_service").unwrap_or("luma");
            let a_track = resolve_tractor_index_arg(proj, args, "a_track")?.ok_or_else(|| {
                AppError::invalid_arg("Parâmetro obrigatório ausente: 'a_track' (índice inteiro ou nome da faixa).")
            })?;
            let b_track = resolve_tractor_index_arg(proj, args, "b_track")?.ok_or_else(|| {
                AppError::invalid_arg("Parâmetro obrigatório ausente: 'b_track' (índice inteiro ou nome da faixa).")
            })?;
            let in_s = parse_time_value(args.get("in_tc"), fps);
            let out_s = parse_time_value(args.get("out_tc"), fps);
            if out_s < in_s {
                return Err(AppError::invalid_arg(format!(
                    "out_tc ({out_s:.3}s) não pode ser menor que in_tc ({in_s:.3}s)."
                )));
            }
            let in_f = seconds_to_frames(in_s, fps);
            let out_f = exclusive_end_to_inclusive_out(in_f, out_s, fps);
            let tr_id = format!("transition_{}", &Uuid::new_v4().simple().to_string()[..8]);

            let mut tr = XmlElement::with_attrs(
                "transition",
                vec![
                    ("id", tr_id.clone()),
                    ("in", in_f.to_string()),
                    ("out", out_f.to_string()),
                ],
            );
            tr.set_prop("mlt_service", service);
            tr.set_prop("a_track", a_track.to_string());
            tr.set_prop("b_track", b_track.to_string());
            if let Some(luma_name) = opt_str(args, "luma_name") {
                let luma_path = resolve_asset_file("lumas", luma_name, &["pgm", "png", "jpg", "jpeg"], opt_str(args, "assets_dir"))?;
                tr.set_prop("resource", norm_path(&luma_path));
            }
            if let Some(params) = args.get("params").and_then(Value::as_object) {
                for (k, v) in params {
                    let s = match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    tr.set_prop(k.as_str(), s);
                }
            }
            let main_idx = proj.main_tractor_index().ok_or_else(|| AppError::xml("Tractor principal não encontrado."))?;
            if let Some(XmlNode::Element(main_tr)) = proj.root.children.get_mut(main_idx) {
                main_tr.push_child(tr);
            }
            proj.sort_tractor_transitions();
            Ok(json!({
                "status": "transition_added",
                "transition_id": tr_id,
                "mlt_service": service,
                "a_track": a_track,
                "b_track": b_track,
                "in": in_f.to_string(),
                "out": out_f.to_string(),
            }))
        }

        "kdenlive_remove_transition" => {
            let transition_id = opt_str(args, "transition_id");
            let mlt_service = opt_str(args, "mlt_service");
            let a_track = resolve_tractor_index_arg(proj, args, "a_track")?;
            let b_track = resolve_tractor_index_arg(proj, args, "b_track")?;
            let include_internal = opt_bool(args, "include_internal", false);
            if transition_id.is_none() && mlt_service.is_none() && a_track.is_none() && b_track.is_none() {
                return Err(AppError::invalid_arg(
                    "Informe 'transition_id', 'mlt_service', 'a_track' ou 'b_track' para remover.",
                ));
            }
            let removed = proj.remove_transition(transition_id, mlt_service, a_track, b_track, include_internal)?;
            Ok(json!({
                "status": "transition_removed",
                "removed_count": removed,
            }))
        }

        "kdenlive_normalize_audio" => {
            let track = opt_str(args, "track").unwrap_or("A1");
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let target_lufs = opt_f64(args, "target_lufs", -14.0);
            let media_path = if let Some(mp) = opt_str(args, "media_path") {
                mp.to_string()
            } else {
                let pl_id = proj.resolve_track_id(track)?;
                let pl = proj.root.find_child_with_attr("playlist", "id", &pl_id)
                    .ok_or_else(|| AppError::not_found(format!("Faixa '{track}' não encontrada.")))?;
                let first_entry = if let Some(idx) = entry_idx_opt {
                    pl.playlist_item_indices().get(idx).and_then(|&ri| match pl.children.get(ri) {
                        Some(XmlNode::Element(el)) if el.name == "entry" => Some(el),
                        _ => None,
                    })
                } else {
                    pl.child_elements().find(|e| e.name == "entry")
                }.ok_or_else(|| AppError::not_found("Nenhum clipe de áudio encontrado na faixa para medir."))?;
                let pid = first_entry.attr("producer").unwrap_or("");
                let prod = proj.find_producer(pid)
                    .ok_or_else(|| AppError::not_found(format!("Producer '{pid}' não encontrado.")))?;
                let raw_res = prod.get_prop("resource")
                    .ok_or_else(|| AppError::not_found("Producer sem atributo 'resource'."))?;
                proj.resolve_resource_path(&raw_res)
            };
            let analysis = analyze_audio(&media_path, target_lufs)?;
            let gain_db = analysis.get("recommended_gain_db").and_then(Value::as_f64).unwrap_or(0.0);
            let gain_linear = analysis.get("recommended_linear_gain").and_then(Value::as_f64).unwrap_or(1.0);
            let mut params = serde_json::Map::new();
            params.insert("level".to_string(), json!(gain_db));
            let (pl_id, flt_id) = push_filter_to_target(proj, track, entry_idx_opt, "volume", &params, None, None)?;
            Ok(json!({
                "status": "audio_normalized",
                "filter_id": flt_id,
                "track": pl_id,
                "entry_index": entry_idx_opt,
                "media_path": media_path,
                "applied_gain_db": gain_db,
                "applied_linear_gain": gain_linear,
                "analysis": analysis,
            }))
        }

        "kdenlive_add_cross_transition" => {
            let fps = proj.fps();
            let from_track = opt_str(args, "from_track").unwrap_or("V1");
            let to_track = opt_str(args, "to_track").unwrap_or("V2");
            let overlap_s = opt_f64(args, "overlap_s", 0.5).max(0.08);
            let service = opt_str(args, "mlt_service").unwrap_or("luma");
            let softness = opt_f64(args, "softness", 0.15).clamp(0.0, 1.0);
            let reverse = opt_bool(args, "reverse", false);
            let media_path = req_str(args, "media_path")?;
            let norm_media = norm_path(Path::new(media_path));

            let from_pl_id = proj.resolve_track_id(from_track)?;
            let to_pl_id = proj.resolve_track_id(to_track)?;
            let from_end_s = proj.playlist_duration(&from_pl_id);
            let start_s = (from_end_s - overlap_s).max(0.0);
            let to_cur_dur = proj.playlist_duration(&to_pl_id);
            if to_cur_dur > start_s + 0.001 {
                return Err(AppError::invalid_arg(format!(
                    "A faixa de destino '{to_pl_id}' já possui conteúdo até {to_cur_dur:.3}s, sobrepondo o início da transição ({start_s:.3}s). Use outra faixa de vídeo."
                )));
            }
            let (pid, dur_s, _) = import_media_internal(proj, &norm_media, None, None)?;
            let in_s = parse_time_value(args.get("in_tc"), fps);
            let out_s = if args.get("out_tc").is_some() {
                parse_time_value(args.get("out_tc"), fps)
            } else {
                dur_s
            };
            let (entry_idx, in_f_str, out_f_str, _, _) =
                append_clip_entry(proj, &to_pl_id, &pid, in_s, out_s, Some(start_s))?;

            let a_idx = proj.track_tractor_index(&from_pl_id)
                .ok_or_else(|| AppError::not_found(format!("Faixa '{from_pl_id}' não está no tractor.")))?;
            let b_idx = proj.track_tractor_index(&to_pl_id)
                .ok_or_else(|| AppError::not_found(format!("Faixa '{to_pl_id}' não está no tractor.")))?;
            let tr_in_f = seconds_to_frames(start_s, fps);
            let tr_out_f = seconds_to_frames(from_end_s, fps).saturating_sub(1).max(tr_in_f);
            let tr_id = format!("xtrans_{}", &Uuid::new_v4().simple().to_string()[..8]);

            let (low_idx, high_idx, eff_reverse) = if a_idx > b_idx {
                (b_idx, a_idx, !reverse)
            } else {
                (a_idx, b_idx, reverse)
            };

            if service == "luma" {
                proj.scope_auto_blend_around(low_idx, high_idx, tr_in_f, tr_out_f)?;
            }

            let mut tr = XmlElement::with_attrs(
                "transition",
                vec![
                    ("id", tr_id.clone()),
                    ("in", tr_in_f.to_string()),
                    ("out", tr_out_f.to_string()),
                ],
            );
            tr.set_prop("mlt_service", service);
            tr.set_prop("a_track", low_idx.to_string());
            tr.set_prop("b_track", high_idx.to_string());
            if service == "luma" {
                tr.set_prop("softness", format!("{softness:.3}"));
                tr.set_prop("reverse", if eff_reverse { "1" } else { "0" });
                if let Some(luma_name) = opt_str(args, "luma_name") {
                    let luma_path = resolve_asset_file("lumas", luma_name, &["pgm", "png", "jpg", "jpeg"], opt_str(args, "assets_dir"))?;
                    tr.set_prop("resource", norm_path(&luma_path));
                }
            }
            let main_idx = proj.main_tractor_index().ok_or_else(|| AppError::xml("Tractor principal não encontrado."))?;
            if let Some(XmlNode::Element(main_tr)) = proj.root.children.get_mut(main_idx) {
                main_tr.push_child(tr);
            }
            proj.sort_tractor_transitions();

            let include_audio = opt_bool(args, "include_audio", true);
            let mut audio_added = false;
            let mut audio_track_used: Option<String> = None;
            if include_audio {
                let has_audio = probe_media(media_path)
                    .ok()
                    .and_then(|v| v.get("has_audio").and_then(Value::as_bool))
                    .unwrap_or(false);
                if has_audio {
                    let audio_to = opt_str(args, "audio_to_track").unwrap_or("A2");
                    if let Ok(a_to_pl_id) = proj.resolve_track_id(audio_to) {
                        if proj.playlist_duration(&a_to_pl_id) <= start_s + 0.001 {
                            if let Ok((a_entry_idx, _, _, _, _)) =
                                append_clip_entry(proj, &a_to_pl_id, &pid, in_s, out_s, Some(start_s))
                            {
                                let fi_frames = seconds_to_frames(overlap_s, fps).max(1);
                                let a_in_f = seconds_to_frames(in_s, fps);
                                let mut fade_params = serde_json::Map::new();
                                fade_params.insert(
                                    "level".to_string(),
                                    json!(format!("{a_in_f}=-70.00;{}=0.00", a_in_f + fi_frames)),
                                );
                                let _ = push_filter_to_target(
                                    proj,
                                    &a_to_pl_id,
                                    Some(a_entry_idx),
                                    "volume",
                                    &fade_params,
                                    None,
                                    None,
                                );
                                audio_added = true;
                                audio_track_used = Some(a_to_pl_id);
                            }
                        }
                    }
                }
            }

            Ok(json!({
                "status": "cross_transition_added",
                "transition_id": tr_id,
                "mlt_service": service,
                "luma_name": opt_str(args, "luma_name"),
                "from_track": from_pl_id,
                "to_track": to_pl_id,
                "a_track": low_idx,
                "b_track": high_idx,
                "reverse": eff_reverse,
                "entry_index": entry_idx,
                "clip_in": in_f_str,
                "clip_out": out_f_str,
                "overlap_start_s": (start_s * 1000.0).round() / 1000.0,
                "overlap_end_s": (from_end_s * 1000.0).round() / 1000.0,
                "transition_in_frame": tr_in_f,
                "transition_out_frame": tr_out_f,
                "audio_added": audio_added,
                "audio_track": audio_track_used,
            }))
        }

        "kdenlive_add_motion_graphic" => {
            let proj_path = norm_path(&proj.path);
            add_motion_graphic_in_project(proj, &proj_path, args)
        }
        "kdenlive_update_motion_graphic" => {
            let proj_path = norm_path(&proj.path);
            update_motion_graphic_in_project(proj, &proj_path, args)
        }
        "kdenlive_add_stinger_transition" => {
            let proj_path = norm_path(&proj.path);
            add_stinger_transition_in_project(proj, &proj_path, args)
        }
        "kdenlive_sync_motion_graphics" => {
            let proj_path = norm_path(&proj.path);
            sync_motion_graphics_in_project(proj, &proj_path, args)
        }

        other => Err(AppError::invalid_arg(format!(
            "Operação '{other}' não é suportada para mutação direta em projeto."
        ))),
    }
}

// ---------------------------------------------------------------------------
// Dispatcher for all 73 MCP tools
// ---------------------------------------------------------------------------

pub fn dispatch(name: &str, args: &Value) -> AppResult<Value> {
    if is_project_mutation_tool(name) {
        let mut proj = MltProject::load(req_str(args, "project_path")?)?;
        let res = dispatch_project_op(&mut proj, name, args)?;
        proj.save()?;
        return Ok(res);
    }

    match name {
        // 1. Environment & Presets
        "kdenlive_check_environment" => {
            let refresh = opt_bool(args, "refresh", false);
            let mut val = serde_json::to_value(detect_environment_cached(refresh))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "libraries".to_string(),
                    crate::library::environment_libraries_summary(),
                );
            }
            Ok(val)
        }
        "kdenlive_list_presets" => Ok(list_presets_json()),

        // 2. Project Creation, Inspection, Validation & Batch Transaction
        "kdenlive_create_project" => {
            let mut out_path = PathBuf::from(req_str(args, "project_path")?);
            if out_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("kdenlive"))
                != Some(true)
            {
                out_path.set_extension("kdenlive");
            }
            if out_path.exists() && !opt_bool(args, "overwrite", false) {
                return Err(AppError::invalid_arg(format!(
                    "Arquivo já existe: {}. Passe overwrite=true para substituir.",
                    out_path.display()
                )));
            }

            let preset = opt_str(args, "preset").and_then(find_project_preset);
            let matched_probe = opt_str(args, "match_media")
                .map(probe_media)
                .transpose()?;
            let matched_video = matched_probe
                .as_ref()
                .and_then(|v| v.get("video_streams"))
                .and_then(Value::as_array)
                .and_then(|arr| arr.first());
            let matched_fps = matched_video.and_then(select_video_fps);
            let (matched_w, matched_h) = matched_video
                .map(select_video_dimensions)
                .unwrap_or((None, None));

            let width = args.get("width").and_then(Value::as_u64).map(|v| v as u32)
                .or(matched_w)
                .or_else(|| preset.map(|p| p.width))
                .unwrap_or(1920);
            let height = args.get("height").and_then(Value::as_u64).map(|v| v as u32)
                .or(matched_h)
                .or_else(|| preset.map(|p| p.height))
                .unwrap_or(1080);
            let fps_num = args.get("fps_num").and_then(Value::as_u64).map(|v| v as u32)
                .or_else(|| matched_fps.map(|(n, _)| n))
                .or_else(|| preset.map(|p| p.fps_num))
                .unwrap_or(30);
            let fps_den = args.get("fps_den").and_then(Value::as_u64).map(|v| v as u32)
                .or_else(|| matched_fps.map(|(_, d)| d))
                .or_else(|| preset.map(|p| p.fps_den))
                .unwrap_or(1);
            let colorspace = args.get("colorspace").and_then(Value::as_u64).map(|v| v as u32)
                .or_else(|| preset.map(|p| p.colorspace))
                .unwrap_or(709);
            let desc = opt_str(args, "profile_description")
                .map(String::from)
                .or_else(|| preset.map(|p| p.description.to_string()));
            let video_tracks = opt_usize(args, "video_tracks", 2);
            let audio_tracks = opt_usize(args, "audio_tracks", 2);

            let mut proj = MltProject::create_new(
                out_path.clone(),
                width,
                height,
                fps_num,
                fps_den,
                colorspace,
                desc,
                video_tracks,
                audio_tracks,
            );
            proj.save()?;
            Ok(json!({
                "status": "created",
                "project_path": norm_path(&out_path),
                "preset": opt_str(args, "preset"),
                "matched_media": opt_str(args, "match_media"),
                "resolution": format!("{width}x{height}"),
                "fps": format!("{fps_num}/{fps_den}"),
                "video_tracks": video_tracks,
                "audio_tracks": audio_tracks,
            }))
        }

        "kdenlive_auto_project_from_media" => {
            let media_path = req_str(args, "media_path")?;
            let info = probe_media(media_path)?;
            let vs = info
                .get("video_streams")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .ok_or_else(|| AppError::invalid_arg("A mídia não possui stream de vídeo."))?;
            let (eff_w, eff_h) = select_video_dimensions(vs);
            let width = eff_w.unwrap_or(1920);
            let height = eff_h.unwrap_or(1080);
            let fps_ratio = select_video_fps(vs).unwrap_or((30, 1));
            let has_audio = info.get("has_audio").and_then(Value::as_bool).unwrap_or(false);
            let fmt_dur = info.get("duration_seconds").and_then(Value::as_f64).filter(|&d| d > 0.0);
            let vid_dur = info.get("video_duration_seconds").and_then(Value::as_f64).filter(|&d| d > 0.0);
            let dur_s = match (fmt_dur, vid_dur) {
                (Some(f), Some(vd)) => f.min(vd),
                (Some(f), None) => f,
                (None, Some(vd)) => vd,
                (None, None) => 10.0,
            };

            let mut out_path = PathBuf::from(req_str(args, "project_path")?);
            if out_path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("kdenlive")) != Some(true) {
                out_path.set_extension("kdenlive");
            }
            if out_path.exists() && !opt_bool(args, "overwrite", false) {
                return Err(AppError::invalid_arg(format!(
                    "Arquivo já existe: {}. Passe overwrite=true para substituir.",
                    out_path.display()
                )));
            }
            let video_tracks = opt_usize(args, "video_tracks", 2);
            let audio_tracks = opt_usize(args, "audio_tracks", 2);
            let mut proj = MltProject::create_new(
                out_path.clone(),
                width,
                height,
                fps_ratio.0,
                fps_ratio.1,
                709,
                None,
                video_tracks,
                audio_tracks,
            );
            let (pid, _, _) = import_media_internal(&mut proj, media_path, Some(dur_s), None)?;
            let _ = append_clip_entry(&mut proj, "track_v1", &pid, 0.0, dur_s, None)?;
            if has_audio {
                let _ = append_clip_entry(&mut proj, "track_a1", &pid, 0.0, dur_s, None)?;
            }
            let total = proj.save()?;
            Ok(json!({
                "status": "auto_project_created",
                "project_path": norm_path(&out_path),
                "media_path": norm_path(Path::new(media_path)),
                "producer_id": pid,
                "resolution": format!("{width}x{height}"),
                "fps": format!("{}/{}", fps_ratio.0, fps_ratio.1),
                "has_audio": has_audio,
                "duration_s": (total * 1000.0).round() / 1000.0,
                "video_tracks": video_tracks,
                "audio_tracks": audio_tracks,
            }))
        }

        "kdenlive_inspect_project" => {
            let proj = MltProject::load(req_str(args, "project_path")?)?;
            let summary_only = opt_bool(args, "summary_only", false);
            let track_filter = opt_str(args, "track");
            let include_entries = opt_bool(args, "include_entries", !summary_only);
            Ok(proj.inspect_json_filtered(summary_only, track_filter, include_entries))
        }

        "kdenlive_validate_project" => validate_project_op(args),
        "kdenlive_undo" => undo_op(args),
        "kdenlive_list_snapshots" => list_snapshots_op(args),
        "kdenlive_export_chapters" => export_chapters_op(args),

        "kdenlive_batch_edit" => {
            let proj_path = req_str(args, "project_path")?;
            let ops = args
                .get("operations")
                .and_then(Value::as_array)
                .ok_or_else(|| AppError::invalid_arg("Informe 'operations' como array de { tool, arguments }."))?;
            if ops.is_empty() {
                return Err(AppError::invalid_arg("Lista 'operations' vazia."));
            }
            let stop_on_error = opt_bool(args, "stop_on_error", true);
            let mut proj = MltProject::load(proj_path)?;
            let mut results: Vec<Value> = Vec::with_capacity(ops.len());
            let mut failed_count = 0usize;

            for (idx, op) in ops.iter().enumerate() {
                let op_name = op
                    .get("tool")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| AppError::invalid_arg(format!("Operação #{idx} sem campo 'tool'.")))?;
                if !is_project_mutation_tool(op_name) {
                    let msg = format!(
                        "Operação #{idx} ('{op_name}') não é suportada dentro de kdenlive_batch_edit."
                    );
                    if stop_on_error {
                        return Err(AppError::invalid_arg(format!(
                            "{msg} Rollback efetuado (nenhuma alteração salva)."
                        )));
                    }
                    failed_count += 1;
                    results.push(json!({ "index": idx, "tool": op_name, "error": msg }));
                    continue;
                }
                let op_args = op.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match dispatch_project_op(&mut proj, op_name, &op_args) {
                    Ok(val) => results.push(json!({
                        "index": idx,
                        "tool": op_name,
                        "result": val,
                    })),
                    Err(e) => {
                        if stop_on_error {
                            return Err(AppError::process(format!(
                                "Batch abortado na operação #{idx} ({op_name}) — rollback efetuado (nada foi salvo): {e}"
                            )));
                        }
                        failed_count += 1;
                        results.push(json!({
                            "index": idx,
                            "tool": op_name,
                            "error": e.to_string(),
                        }));
                    }
                }
            }

            let total_dur = proj.save()?;
            Ok(json!({
                "status": "batch_complete",
                "project_path": norm_path(Path::new(proj_path)),
                "operations_total": ops.len(),
                "operations_succeeded": ops.len() - failed_count,
                "operations_failed": failed_count,
                "timeline_duration_s": (total_dur * 1000.0).round() / 1000.0,
                "results": results,
            }))
        }

        // 3. Media Analysis & Batch
        "kdenlive_probe_media" => probe_media(req_str(args, "media_path")?),

        "kdenlive_probe_batch" => {
            let arr = args
                .get("media_paths")
                .and_then(Value::as_array)
                .ok_or_else(|| AppError::invalid_arg("Informe 'media_paths' como array de caminhos."))?;
            let paths: Vec<String> = arr.iter().filter_map(Value::as_str).map(String::from).collect();
            Ok(probe_batch(&paths))
        }

        "kdenlive_detect_silence" => {
            detect_silence(
                req_str(args, "media_path")?,
                opt_f64(args, "noise_db", -35.0),
                opt_f64(args, "min_duration", 0.5),
                opt_f64(args, "padding_s", 0.08),
            )
        }

        "kdenlive_detect_scenes" => {
            detect_scenes(req_str(args, "media_path")?, opt_f64(args, "threshold", 0.3))
        }

        "kdenlive_generate_proxy" => {
            generate_proxy(
                req_str(args, "media_path")?,
                req_str(args, "output_path")?,
                opt_u32(args, "width", 960),
                opt_str(args, "hw_accel").unwrap_or("auto"),
            )
        }

        // 4. Effect Library & Assets Discovery
        "kdenlive_list_effects" => {
            list_effects(
                opt_str(args, "query"),
                opt_str(args, "category").unwrap_or("all"),
                opt_usize(args, "limit", 100),
                opt_bool(args, "refresh", false),
            )
        }

        "kdenlive_inspect_effect" => inspect_effect(req_str(args, "mlt_service")?),

        "kdenlive_list_assets" => list_assets(opt_str(args, "assets_dir")),

        // 5. Fast FFmpeg Ops, Preview & Export
        "kdenlive_lossless_cut" => {
            let media_path = req_str(args, "media_path")?;
            let is_frame_tc = |v: Option<&Value>| -> bool {
                v.and_then(Value::as_str)
                    .map(|s| {
                        let t = s.trim();
                        t.ends_with('f') || t.ends_with('F')
                    })
                    .unwrap_or(false)
            };
            let cut_fps = if is_frame_tc(args.get("start_tc")) || is_frame_tc(args.get("end_tc")) {
                probe_media(media_path)
                    .ok()
                    .and_then(|info| {
                        info.get("video_streams")
                            .and_then(Value::as_array)
                            .and_then(|arr| arr.first())
                            .and_then(select_video_fps)
                            .map(|(n, d)| n as f64 / d.max(1) as f64)
                    })
                    .filter(|&f| f > 0.0 && f.is_finite())
                    .unwrap_or(30.0)
            } else {
                30.0
            };
            let start_s = parse_time_value(args.get("start_tc"), cut_fps);
            let end_s = args.get("end_tc").map(|v| parse_time_value(Some(v), cut_fps));
            lossless_cut(
                media_path,
                req_str(args, "output_path")?,
                start_s,
                end_s,
            )
        }

        "kdenlive_stabilize_video" => {
            let media_path = opt_str(args, "media_path")
                .or_else(|| opt_str(args, "input_path"))
                .ok_or_else(|| AppError::invalid_arg("Parâmetro obrigatório ausente ou vazio: 'media_path'"))?;
            stabilize_video(
                media_path,
                req_str(args, "output_path")?,
                opt_u32(args, "shakiness", 5),
                opt_u32(args, "accuracy", 15),
                opt_u32(args, "smoothing", 10),
                opt_f64(args, "zoom", 0.0),
                opt_str(args, "hw_accel").unwrap_or("auto"),
            )
        }

        "kdenlive_extract_audio" => {
            extract_audio(
                req_str(args, "media_path")?,
                req_str(args, "output_path")?,
                opt_str(args, "format").unwrap_or("wav"),
                opt_u32(args, "sample_rate", 16000),
                opt_bool(args, "mono", true),
            )
        }

        "kdenlive_render_preview" => {
            let proj_path = req_str(args, "project_path")?;
            let proj = MltProject::load(proj_path)?;
            let fps = proj.fps();
            let time_s = parse_time_value(args.get("time_tc"), fps);
            render_preview(proj_path, req_str(args, "output_path")?, time_s, fps)
        }

        "kdenlive_generate_filmstrip" => {
            generate_filmstrip(
                req_str(args, "media_path")?,
                req_str(args, "output_path")?,
                opt_u32(args, "cols", 4),
                opt_u32(args, "rows", 3),
                opt_u32(args, "thumb_width", 320),
            )
        }

        "kdenlive_export_video" => {
            let proj_path = req_str(args, "project_path")?;
            let proj = MltProject::load(proj_path)?;
            let fps = proj.fps();
            let total_dur = proj.total_duration_seconds();
            let crf_opt = args.get("crf").and_then(Value::as_i64).map(|v| v as i32);
            let in_s = args.get("in_tc").map(|v| parse_time_value(Some(v), fps));
            let out_s = args.get("out_tc").map(|v| parse_time_value(Some(v), fps));
            export_video(
                proj_path,
                req_str(args, "output_path")?,
                opt_str(args, "preset"),
                opt_str(args, "vcodec"),
                opt_str(args, "acodec"),
                crf_opt,
                opt_str(args, "encoder_preset"),
                opt_str(args, "audio_bitrate"),
                opt_str(args, "pix_fmt"),
                opt_str(args, "hw_accel").unwrap_or("auto"),
                in_s,
                out_s,
                fps,
                total_dur,
            )
        }

        "kdenlive_open_in_app" => open_in_app(req_str(args, "project_path")?),

        "kdenlive_analyze_audio" => {
            analyze_audio(
                req_str(args, "media_path")?,
                opt_f64(args, "target_lufs", -16.0),
            )
        }

        "kdenlive_detect_beats" => {
            detect_beats(
                req_str(args, "media_path")?,
                opt_f64(args, "sensitivity", 1.45),
                opt_f64(args, "min_gap_s", 0.35),
            )
        }

        "kdenlive_render_contact_sheet" => {
            render_contact_sheet(
                req_str(args, "project_path")?,
                req_str(args, "output_path")?,
                opt_u32(args, "cols", 3),
                opt_u32(args, "rows", 2),
                opt_u32(args, "thumb_width", 640),
            )
        }

        // 6. EffectCraft Motion Graphics Bridge & Dynamic Link Lifecycle
        "kdenlive_inspect_effectcraft" => inspect_effectcraft_op(args),
        "kdenlive_render_effectcraft" => render_effectcraft_op(args),
        "kdenlive_list_motion_graphics" => list_motion_graphics_op(args),
        "kdenlive_clean_motion_cache" => clean_motion_cache_op(args),
        "kdenlive_create_effectcraft_template" => create_effectcraft_template_op(args),

        // 7. Local & Optional External Asset Libraries
        "kdenlive_add_library" => crate::library::tool_add_library(args),
        "kdenlive_remove_library" => crate::library::tool_remove_library(args),
        "kdenlive_list_libraries" => crate::library::tool_list_libraries(args),
        "kdenlive_search_library" => crate::library::tool_search_library(args),
        "kdenlive_sync_library" => crate::library::tool_sync_library(args),
        "kdenlive_stage_asset" => crate::library::tool_stage_asset(args),
        "kdenlive_fetch_asset" => crate::library::providers::tool_fetch_asset(args),
        "kdenlive_export_credits" => crate::library::providers::tool_export_credits(args),

        other => Err(AppError::invalid_arg(format!("Ferramenta desconhecida: {other}"))),
    }
}

// ---------------------------------------------------------------------------
// MCP tool schemas (81 tools)
// ---------------------------------------------------------------------------

pub fn list_tools() -> Value {
    let tc_schema = json!({ "oneOf": [{ "type": "number" }, { "type": "string" }] });
    let hw_enum = json!(["auto", "qsv", "nvenc", "amf", "vaapi", "videotoolbox", "cpu"]);
    let mut tools = match json!([
        {
            "name": "kdenlive_check_environment",
            "description": "Detecta Kdenlive, melt, ffmpeg, ffprobe, GPUs e encoders de hardware (Intel QSV / NVIDIA NVENC / AMD AMF / VAAPI / VideoToolbox) no sistema (resultado em cache; passe refresh=true para revalidar).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "refresh": { "type": "boolean", "default": false }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "kdenlive_list_presets",
            "description": "Lista presets prontos de projeto (1080p, 4K, Reels 9:16, 1:1, Cinema) e de exportação.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "kdenlive_create_project",
            "description": "Cria um novo projeto .kdenlive (MLT XML) com preset ou perfil customizado, faixas V/A e composições automáticas. Regra padrão: mantenha resolução, aspect ratio e FPS originais do vídeo (obtidos via kdenlive_probe_media), salvo pedido explícito do usuário.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "preset": { "type": "string", "description": "Ex.: youtube_1080p30, youtube_4k60, reels_1080x1920_30, cinema_1080p24." },
                    "match_media": { "type": "string", "description": "Caminho de um vídeo para copiar automaticamente resolução, aspect ratio e FPS originais." },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "fps_num": { "type": "integer" },
                    "fps_den": { "type": "integer" },
                    "colorspace": { "type": "integer", "default": 709 },
                    "profile_description": { "type": "string" },
                    "video_tracks": { "type": "integer", "default": 2 },
                    "audio_tracks": { "type": "integer", "default": 2 },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_inspect_project",
            "description": "Inspeciona um projeto .kdenlive: profile, bin, mídias faltando no disco, faixas, clipes, filtros, transições e marcadores. Use summary_only=true ou track='V1' para economizar tokens em projetos longos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "summary_only": { "type": "boolean", "default": false, "description": "Quando true, retorna visão compacta (contagens por faixa/bin/transições sem listar cada entrada)." },
                    "track": { "type": "string", "description": "Filtra a inspeção para apenas uma faixa (ex.: 'V1', 'A1', 'track_v1')." },
                    "include_entries": { "type": "boolean", "description": "Controla se o array de clipes/entradas de cada faixa é retornado (padrão: !summary_only)." }
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_add_track",
            "description": "Adiciona uma nova faixa de vídeo ou áudio ao projeto e conecta automaticamente ao tractor principal.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "name": { "type": "string" },
                    "is_audio": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "name"]
            }
        },
        {
            "name": "kdenlive_add_marker",
            "description": "Adiciona um marcador/guia (capítulo ou anotação) na timeline do projeto .kdenlive.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "time_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Timestamp (segundos, 'HH:MM:SS.mmm' ou '120f')." },
                    "comment": { "type": "string" },
                    "category": { "type": "integer", "default": 0 }
                },
                "required": ["project_path", "time_tc", "comment"]
            }
        },
        {
            "name": "kdenlive_probe_media",
            "description": "Lê metadados completos (duração, resolução, fps, codecs, áudio) de um arquivo via ffprobe.",
            "inputSchema": {
                "type": "object",
                "properties": { "media_path": { "type": "string" } },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_probe_batch",
            "description": "Analisa vários arquivos de mídia em paralelo usando threads nativas em Rust.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_paths": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["media_paths"]
            }
        },
        {
            "name": "kdenlive_import_media",
            "description": "Importa vídeo, áudio ou imagem para o bin do projeto .kdenlive.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "duration_seconds": { "type": "number" },
                    "producer_id": { "type": "string" }
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_detect_silence",
            "description": "Detecta silêncios e segmentos de fala (com padding configurável) via ffmpeg silencedetect.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "noise_db": { "type": "number", "default": -35.0 },
                    "min_duration": { "type": "number", "default": 0.5 },
                    "padding_s": { "type": "number", "default": 0.08 }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_detect_scenes",
            "description": "Detecta cortes/mudanças de cena automaticamente em um vídeo via ffmpeg.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "threshold": { "type": "number", "default": 0.3 }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_generate_proxy",
            "description": "Gera um proxy leve em resolução reduzida (com aceleração por GPU quando disponível).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "width": { "type": "integer", "default": 960 },
                    "hw_accel": { "type": "string", "enum": hw_enum, "default": "auto", "description": "auto | qsv | nvenc | amf | vaapi | videotoolbox | cpu" }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_add_clip",
            "description": "Insere um clipe numa faixa (V1, V2, A1, A2...), importando a mídia automaticamente se necessário.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "producer_id": { "type": "string" },
                    "media_path": { "type": "string" },
                    "in_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "out_tc": tc_schema,
                    "duration": tc_schema,
                    "position_tc": tc_schema
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_trim_clip",
            "description": "Altera os pontos in/out de um clipe existente em uma faixa (preserva contagem exata de frames; suporta sincronia A/V via linked_tracks ou auto_link).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "linked_tracks": { "type": "array", "items": { "type": "string" }, "description": "Faixas vinculadas para aplicar o mesmo trim (ex.: ['A1'])." },
                    "auto_link": { "type": "boolean", "default": false, "description": "Se true, detecta automaticamente o par A/V correspondente e aplica o mesmo trim." }
                },
                "required": ["project_path", "track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_split_clip",
            "description": "Divide um clipe em dois num timestamp específico preservando os filtros nos dois lados (suporta sincronia A/V via linked_tracks ou auto_link).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "split_at": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Timestamp de corte (relativo ao clipe por padrão)." },
                    "relative_to_clip": { "type": "boolean", "default": true },
                    "linked_tracks": { "type": "array", "items": { "type": "string" } },
                    "auto_link": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "track", "entry_index", "split_at"]
            }
        },
        {
            "name": "kdenlive_move_clip",
            "description": "Move um clipe para outra posição ou outra faixa (suporta linked_tracks/auto_link ao reordenar na mesma faixa).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "from_track": { "type": "string" },
                    "to_track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "to_index": { "type": "integer" },
                    "linked_tracks": { "type": "array", "items": { "type": "string" } },
                    "auto_link": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "from_track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_remove_clip",
            "description": "Remove um clipe ou blank de uma faixa (ripple=true puxa os seguintes; ripple=false deixa blank; suporta linked_tracks/auto_link).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "ripple": { "type": "boolean", "default": true },
                    "linked_tracks": { "type": "array", "items": { "type": "string" } },
                    "auto_link": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_add_gap",
            "description": "Insere um espaço vazio (<blank>) em uma faixa.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "duration": tc_schema,
                    "at_index": { "type": "integer" }
                },
                "required": ["project_path", "track", "duration"]
            }
        },
        {
            "name": "kdenlive_auto_cut_silence",
            "description": "Detecta silêncios no vídeo e monta automaticamente a timeline já cortada apenas com os segmentos de fala.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "also_audio_track": { "type": "string" },
                    "replace_track": { "type": "boolean", "default": true, "description": "Limpa clipes existentes na(s) faixa(s) antes de inserir os trechos cortados (evita duplicação após auto_project_from_media)." },
                    "noise_db": { "type": "number", "default": -35.0 },
                    "min_duration": { "type": "number", "default": 0.5 },
                    "padding_s": { "type": "number", "default": 0.08 }
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_add_title",
            "description": "Cria um clipe de texto/título (MLT qtext ou kdenlivetitle nativo editável na GUI) e insere em uma faixa (padrão V2).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "text": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "position_tc": tc_schema,
                    "duration": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 4.0 },
                    "font_size": { "type": "integer", "default": 64 },
                    "font_family": { "type": "string", "default": "Sans" },
                    "color": { "type": "string", "default": "#FFFFFFFF" },
                    "bg_color": { "type": "string", "default": "#00000000" },
                    "outline": { "type": "integer", "default": 3 },
                    "outline_color": { "type": "string", "default": "#FF000000" },
                    "halign": { "type": "string", "enum": ["left", "center", "right"], "default": "center" },
                    "valign": { "type": "string", "enum": ["top", "middle", "center", "bottom"], "default": "bottom" },
                    "title_engine": { "type": "string", "enum": ["qtext", "kdenlivetitle"], "default": "qtext", "description": "qtext (rápido/universal) ou kdenlivetitle (editável no editor de títulos do Kdenlive GUI)." }
                },
                "required": ["project_path", "text"]
            }
        },
        {
            "name": "kdenlive_import_subtitles",
            "description": "Importa um arquivo .srt (parser nativo em Rust) e cria legendas sincronizadas numa faixa de vídeo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "srt_path": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "font_size": { "type": "integer", "default": 48 },
                    "font_family": { "type": "string", "default": "Sans" },
                    "color": { "type": "string", "default": "#FFFFFFFF" },
                    "bg_color": { "type": "string", "default": "#80000000" },
                    "outline": { "type": "integer", "default": 2 },
                    "outline_color": { "type": "string", "default": "#FF000000" },
                    "title_engine": { "type": "string", "enum": ["qtext", "kdenlivetitle"], "default": "qtext", "description": "qtext ou kdenlivetitle." }
                },
                "required": ["project_path", "srt_path"]
            }
        },
        {
            "name": "kdenlive_add_filter",
            "description": "Adiciona um filtro/efeito MLT (volume, brightness, fadein, fadeout, avfilter.*) a um clipe ou faixa inteira. Regra padrão: não adicione bordas pretas/letterbox (ex.: frei0r.letterb0xed, pad/crop com barras), salvo pedido explícito do usuário.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "mlt_service": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "params": { "type": "object" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "allow_letterbox": { "type": "boolean", "default": false, "description": "Defina true somente quando o usuário pedir bordas pretas explicitamente." }
                },
                "required": ["project_path", "track", "mlt_service"]
            }
        },
        {
            "name": "kdenlive_add_speed",
            "description": "Adiciona um clipe com velocidade alterada (timewarp) — ex.: 2.0x acelerado ou 0.5x câmera lenta.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "speed": { "type": "number", "default": 1.5 },
                    "track": { "type": "string", "default": "V1" },
                    "position_tc": tc_schema
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_add_transition",
            "description": "Adiciona uma transição MLT (luma, mix, qtblend) entre duas faixas do tractor principal (aceita índice inteiro ou nome da faixa como 'V1'/'V2', e suporta luma_name de assets/lumas/).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "mlt_service": { "type": "string", "default": "luma" },
                    "a_track": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 0 ou 'V1')." },
                    "b_track": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 1 ou 'V2')." },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "luma_name": { "type": "string", "description": "Máscara wipe de assets/lumas/ (ex.: iris_circle_soft, wipe_diagonal_soft)." },
                    "assets_dir": { "type": "string" },
                    "params": { "type": "object" }
                },
                "required": ["project_path", "a_track", "b_track", "in_tc", "out_tc"]
            }
        },
        {
            "name": "kdenlive_lossless_cut",
            "description": "Corte instantâneo sem reencodar (ffmpeg -c copy) e sem perda de qualidade.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "start_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "end_tc": tc_schema
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_extract_audio",
            "description": "Extrai áudio de um vídeo (ex.: WAV 16kHz mono para transcrição/Whisper, FLAC, MP3 ou AAC).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "format": { "type": "string", "enum": ["wav", "flac", "mp3", "aac", "m4a"], "default": "wav" },
                    "sample_rate": { "type": "integer", "default": 16000 },
                    "mono": { "type": "boolean", "default": true }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_render_preview",
            "description": "Renderiza um frame PNG de pré-visualização da timeline do projeto usando melt (opcionalmente retornando imagem inline em base64 com return_image=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "time_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP." }
                },
                "required": ["project_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_generate_filmstrip",
            "description": "Gera um mosaico (contact sheet) de frames distribuídos ao longo de um vídeo via ffmpeg (opcionalmente retornando imagem inline em base64 com return_image=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "cols": { "type": "integer", "default": 4 },
                    "rows": { "type": "integer", "default": 3 },
                    "thumb_width": { "type": "integer", "default": 320 },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP." }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_export_video",
            "description": "Exporta o projeto .kdenlive via melt com preset e aceleração automática de GPU (Intel QSV / NVENC / AMF / Linux VAAPI / macOS VideoToolbox) + fallback CPU, progresso em tempo real e suporte a intervalo parcial (in_tc/out_tc).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "preset": { "type": "string", "description": "youtube_1080p, youtube_4k, reels_vertical, fast_preview, high_quality, hevc_compact, webm_vp9." },
                    "hw_accel": { "type": "string", "enum": hw_enum, "default": "auto", "description": "auto | qsv | nvenc | amf | vaapi | videotoolbox | cpu" },
                    "vcodec": { "type": "string" },
                    "acodec": { "type": "string" },
                    "crf": { "type": "integer" },
                    "encoder_preset": { "type": "string" },
                    "audio_bitrate": { "type": "string" },
                    "pix_fmt": { "type": "string", "description": "Pixel format opcional (padrão yuv420p; ex.: yuv420p10le para 10-bit)." },
                    "in_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Opcional: início do trecho a exportar (exportação parcial sem alterar o projeto)." },
                    "out_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Opcional: fim do trecho a exportar." }
                },
                "required": ["project_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_open_in_app",
            "description": "Abre o projeto .kdenlive diretamente no app gráfico do Kdenlive.",
            "inputSchema": {
                "type": "object",
                "properties": { "project_path": { "type": "string" } },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_auto_project_from_media",
            "description": "Cria um projeto .kdenlive já espelhando exatamente resolução, aspect ratio e FPS do vídeo original e insere o clipe em V1 (e A1 se tiver áudio).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "video_tracks": { "type": "integer", "default": 2 },
                    "audio_tracks": { "type": "integer", "default": 2 },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_list_effects",
            "description": "Lista e busca entre os 600+ filtros reais instalados no melt (em cache; passe refresh=true para recarregar) e relata suporte a lut3d/lv2/movit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Filtro por substring (ex.: glow, blur, shift, echo, color)." },
                    "category": { "type": "string", "enum": ["all", "avfilter", "frei0r", "mlt", "sox", "ladspa", "lv2", "movit"], "default": "all", "description": "all | avfilter | frei0r | mlt | sox | ladspa | lv2 | movit" },
                    "limit": { "type": "integer", "default": 100 },
                    "refresh": { "type": "boolean", "default": false }
                }
            }
        },
        {
            "name": "kdenlive_inspect_effect",
            "description": "Inspeciona os parâmetros exatos (identifier, type, default, min, max) de qualquer filtro MLT/Frei0r/avfilter diretamente no melt.",
            "inputSchema": {
                "type": "object",
                "properties": { "mlt_service": { "type": "string" } },
                "required": ["mlt_service"]
            }
        },
        {
            "name": "kdenlive_list_assets",
            "description": "Lista a biblioteca local assets/ do MCP: presets de efeitos (presets.json), LUTs .cube/.3dl, overlays, máscaras luma (.pgm/.png) e SFX.",
            "inputSchema": {
                "type": "object",
                "properties": { "assets_dir": { "type": "string" } }
            }
        },
        {
            "name": "kdenlive_apply_effect_preset",
            "description": "Aplica um preset curado de múltiplos filtros de assets/presets.json (sem bordas pretas) a um clipe ou faixa inteira, com intensidade ajustável.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "preset_name": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "intensity": { "type": "number", "default": 1.0 },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "preset_name"]
            }
        },
        {
            "name": "kdenlive_apply_lut",
            "description": "Aplica um LUT 3D (.cube/.3dl) de assets/luts/ ou caminho externo via avfilter.lut3d, formatando caminhos Windows automaticamente.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "lut": { "type": "string", "description": "Nome curto (ex.: teal_and_gold) ou caminho completo .cube/.3dl." },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "interp": { "type": "string", "enum": ["nearest", "trilinear", "tetrahedral", "pyramid", "prism"], "default": "tetrahedral" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "lut"]
            }
        },
        {
            "name": "kdenlive_add_overlay",
            "description": "Adiciona um overlay de assets/overlays/ ou arquivo externo em V2 (ou outra faixa) configurando automaticamente blend mode (screen, plus/add, overlay, multiply, lighten) e opacidade.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "overlay": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "base_track": { "type": "string", "default": "V1" },
                    "blend_mode": { "type": "string", "enum": ["normal", "sourceover", "over", "plus", "add", "additive", "multiply", "screen", "overlay", "darken", "lighten", "softlight", "hardlight"], "default": "screen" },
                    "opacity": { "type": "number", "default": 1.0 },
                    "position_tc": tc_schema,
                    "duration": tc_schema,
                    "clamp_to_video": { "type": "boolean", "default": true, "description": "Corta automaticamente o overlay no fim da faixa base para evitar sobra/frames vazios." },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "overlay"]
            }
        },
        {
            "name": "kdenlive_add_sfx",
            "description": "Insere um efeito sonoro de assets/sfx/ ou arquivo externo em A2 (ou outra faixa de áudio) com volume e fade-in/fade-out automáticos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "sfx": { "type": "string" },
                    "track": { "type": "string", "default": "A2" },
                    "position_tc": tc_schema,
                    "duration": tc_schema,
                    "volume": { "type": "number", "default": 0.75 },
                    "fade_in_s": { "type": "number", "default": 0.0 },
                    "fade_out_s": { "type": "number", "default": 0.0 },
                    "clamp_to_video": { "type": "boolean", "default": true, "description": "Corta automaticamente o SFX no fim da faixa de vídeo para evitar frames quadriculados/vazios." },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "sfx"]
            }
        },
        {
            "name": "kdenlive_add_keyframes",
            "description": "Adiciona um filtro MLT com keyframes animados exatos em frames (relativos ao início do clipe quando entry_index é passado, sem desligar o filtro após o último keyframe).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "mlt_service": { "type": "string" },
                    "property": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "relative_to_clip": { "type": "boolean", "default": true, "description": "Quando entry_index é informado, soma o frame inicial (in) do clipe aos timestamps." },
                    "clip_to_keyframes": { "type": "boolean", "default": false, "description": "Se true, limita o filtro in/out ao intervalo [primeiro..último] keyframe." },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "keyframes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "time_tc": tc_schema,
                                "value": { "oneOf": [{ "type": "number" }, { "type": "string" }, { "type": "boolean" }] }
                            },
                            "required": ["time_tc", "value"]
                        }
                    },
                    "extra_params": { "type": "object" }
                },
                "required": ["project_path", "track", "mlt_service", "property", "keyframes"]
            }
        },
        {
            "name": "kdenlive_apply_ken_burns",
            "description": "Aplica movimento suave de câmera/zoom (push_in, pull_out, pan_left, pan_right, hero_focus_right, hero_focus_left ou zoom/centro custom) sem bordas pretas.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "preset": { "type": "string", "enum": ["push_in", "pull_out", "pan_left", "pan_right", "hero_focus_right", "hero_focus_left"], "default": "push_in" },
                    "zoom_start": { "type": "number" },
                    "zoom_end": { "type": "number" },
                    "center_x": { "type": "number" },
                    "center_y": { "type": "number" },
                    "center_x_start": { "type": "number" },
                    "center_y_start": { "type": "number" },
                    "center_x_end": { "type": "number" },
                    "center_y_end": { "type": "number" }
                },
                "required": ["project_path", "entry_index"]
            }
        },
        {
            "name": "kdenlive_remove_filter",
            "description": "Remove filtro(s) de uma faixa ou clipe por filter_id ou mlt_service (ex.: remover frei0r.letterb0xed).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "filter_id": { "type": "string" },
                    "mlt_service": { "type": "string" }
                },
                "required": ["project_path", "track"]
            }
        },
        {
            "name": "kdenlive_analyze_audio",
            "description": "Mede volume médio/pico (volumedetect) e loudness integrado EBU R128 (LUFS/LRA/True Peak) e sugere ganho seguro sem clipping.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "target_lufs": { "type": "number", "default": -16.0 }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_detect_beats",
            "description": "Detecta picos rítmicos / batidas do áudio em Rust nativo (RMS em janelas de 50 ms) para sincronizar cortes, flashes e SFX.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "sensitivity": { "type": "number", "default": 1.45 },
                    "min_gap_s": { "type": "number", "default": 0.35 }
                },
                "required": ["media_path"]
            }
        },
        {
            "name": "kdenlive_render_contact_sheet",
            "description": "Renderiza em paralelo (até 4 workers) um mosaico da timeline editada do projeto .kdenlive via melt + ffmpeg (com progresso MCP por frame e return_image=true opcional).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "cols": { "type": "integer", "default": 3 },
                    "rows": { "type": "integer", "default": 2 },
                    "thumb_width": { "type": "integer", "default": 640 },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando true, inclui também a imagem renderizada inline em base64 (type='image', até 4 MB) na resposta MCP." }
                },
                "required": ["project_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_normalize_audio",
            "description": "Mede o áudio via EBU R128/volumedetect e aplica automaticamente o filtro volume seguro sem clipping nem avisos do buffer sink.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "A1" },
                    "entry_index": { "type": "integer" },
                    "media_path": { "type": "string" },
                    "target_lufs": { "type": "number", "default": -14.0 }
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_add_cross_transition",
            "description": "Atalho 1-chamada para transição A/B real com sobreposição (suporta V1->V2 e ping-pong V2->V1): insere o próximo clipe em to_track sobrepondo o final de from_track e adiciona transição luma (dissolve/wipe/iris) ou qtblend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "from_track": { "type": "string", "default": "V1" },
                    "to_track": { "type": "string", "default": "V2" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema,
                    "overlap_s": { "type": "number", "default": 0.5 },
                    "mlt_service": { "type": "string", "default": "luma" },
                    "luma_name": { "type": "string", "description": "Máscara wipe opcional de assets/lumas/ (sem luma_name = dissolve suave)." },
                    "softness": { "type": "number", "default": 0.15 },
                    "reverse": { "type": "boolean", "default": false },
                    "include_audio": { "type": "boolean", "default": true, "description": "Se a mídia tiver áudio, adiciona também o áudio em audio_to_track com fade-in durante o overlap." },
                    "audio_to_track": { "type": "string", "default": "A2" },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "media_path"]
            }
        }
    ]) {
        Value::Array(arr) => arr,
        _ => Vec::new(),
    };
    tools.extend(phase2_tool_schemas());
    tools.extend(phase3_tool_schemas());
    tools.extend(effectcraft_tool_schemas());
    tools.extend(effectcraft_lifecycle_tool_schemas());
    tools.extend(crate::library::library_tool_schemas());
    Value::Array(tools)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_proj_path(tag: &str) -> String {
        std::env::temp_dir()
            .join(format!("kdenlive_test_{tag}_{}.kdenlive", Uuid::new_v4().simple()))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn frame_exact_add_trim_split_remove_workflow() {
        let proj_path = temp_proj_path("frames");
        let dummy_media = std::env::temp_dir()
            .join(format!("kdenlive_dummy_{}.mp4", Uuid::new_v4().simple()));
        fs::write(&dummy_media, b"").unwrap();
        let dummy_str = dummy_media.to_string_lossy().into_owned();

        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path,
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "overwrite": true
        })).unwrap();

        let imp = dispatch("kdenlive_import_media", &json!({
            "project_path": proj_path,
            "media_path": dummy_str,
            "duration_seconds": 10.0
        })).unwrap();
        let pid = imp["producer_id"].as_str().unwrap().to_string();

        // Add full 10s clip -> frames 0..=299 (300 frames)
        let added = dispatch("kdenlive_add_clip", &json!({
            "project_path": proj_path,
            "track": "V1",
            "producer_id": pid
        })).unwrap();
        assert_eq!(added["in"], "0");
        assert_eq!(added["out"], "299");
        assert_eq!(added["duration_s"], 10.0);

        // Trim only in_tc to 2.0s -> out must remain 299 (exact 240 frames = 8.0s)
        let trimmed = dispatch("kdenlive_trim_clip", &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "in_tc": 2.0
        })).unwrap();
        assert_eq!(trimmed["in"], "60");
        assert_eq!(trimmed["out"], "299");
        assert_eq!(trimmed["duration_s"], 8.0);

        // Split 3.0s into the trimmed clip -> first: 60..=149 (3.0s), second: 150..=299 (5.0s)
        let split = dispatch("kdenlive_split_clip", &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "split_at": 3.0,
            "relative_to_clip": true
        })).unwrap();
        assert_eq!(split["split_frame"], 150);
        assert_eq!(split["first_duration_s"], 3.0);
        assert_eq!(split["second_duration_s"], 5.0);

        // Remove first clip with ripple=false -> replaced with exact 90-frame blank, total stays 8.0s
        let rem = dispatch("kdenlive_remove_clip", &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "ripple": false
        })).unwrap();
        assert_eq!(rem["status"], "replaced_with_blank");

        let insp = dispatch("kdenlive_inspect_project", &json!({ "project_path": proj_path })).unwrap();
        assert_eq!(insp["total_duration_s"], 8.0);
        assert_eq!(insp["tracks"][0]["entries"][0]["length"], "90");
        assert_eq!(insp["tracks"][0]["entries"][1]["in_frame"], 150);
        assert_eq!(insp["tracks"][0]["entries"][1]["out_frame"], 299);

        let _ = fs::remove_file(&proj_path);
        let _ = fs::remove_file(&dummy_media);
    }

    #[test]
    fn keyframes_offset_by_clip_in_frame_and_unclipped_by_default() {
        let proj_path = temp_proj_path("kf");
        let dummy_media = std::env::temp_dir()
            .join(format!("kdenlive_kf_dummy_{}.mp4", Uuid::new_v4().simple()));
        fs::write(&dummy_media, b"").unwrap();
        let dummy_str = dummy_media.to_string_lossy().into_owned();

        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        })).unwrap();
        let imp = dispatch("kdenlive_import_media", &json!({
            "project_path": proj_path, "media_path": dummy_str, "duration_seconds": 10.0
        })).unwrap();
        let pid = imp["producer_id"].as_str().unwrap().to_string();
        dispatch("kdenlive_add_clip", &json!({
            "project_path": proj_path, "track": "V1", "producer_id": pid, "in_tc": 5.0, "out_tc": 9.0
        })).unwrap();

        let kf = dispatch("kdenlive_add_keyframes", &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "mlt_service": "brightness",
            "property": "level",
            "keyframes": [
                { "time_tc": 0.0, "value": 0.0 },
                { "time_tc": 1.0, "value": 1.0 }
            ]
        })).unwrap();
        assert_eq!(kf["base_frame_offset"], 150);
        assert_eq!(kf["expression"], "150=0.0;180=1.0");

        let insp = dispatch("kdenlive_inspect_project", &json!({ "project_path": proj_path })).unwrap();
        let fd = &insp["tracks"][0]["entries"][0]["filter_details"][0];
        assert!(fd["in"].is_null());
        assert!(fd["out"].is_null());

        let _ = fs::remove_file(&proj_path);
        let _ = fs::remove_file(&dummy_media);
    }

    #[test]
    fn subtitles_overlapping_do_not_accumulate_drift() {
        let proj_path = temp_proj_path("srt");
        let srt_path = std::env::temp_dir()
            .join(format!("kdenlive_test_{}.srt", Uuid::new_v4().simple()));
        let srt_content = "1\n00:00:01,000 --> 00:00:04,000\nPrimeira\n\n\
                           2\n00:00:03,500 --> 00:00:06,000\nSegunda sobreposta\n\n\
                           3\n00:00:07,000 --> 00:00:09,000\nTerceira no tempo certo\n";
        fs::write(&srt_path, srt_content).unwrap();

        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        })).unwrap();

        let res = dispatch("kdenlive_import_subtitles", &json!({
            "project_path": proj_path,
            "srt_path": srt_path.to_string_lossy(),
            "track": "V2"
        })).unwrap();
        assert_eq!(res["cues_imported"], 3);
        assert_eq!(res["adjusted_overlaps"], 1);

        let insp = dispatch("kdenlive_inspect_project", &json!({ "project_path": proj_path })).unwrap();
        let v2_entries = insp["tracks"][1]["entries"].as_array().unwrap();
        let third_entry = v2_entries.iter().filter(|e| e["type"] == "entry").nth(2).unwrap();
        assert!((third_entry["start_s"].as_f64().unwrap() - 7.0).abs() < 0.05);
        assert!((third_entry["end_s"].as_f64().unwrap() - 9.0).abs() < 0.05);

        let _ = fs::remove_file(&proj_path);
        let _ = fs::remove_file(&srt_path);
    }

    #[test]
    fn vfr_fps_and_rotation_helpers_prefer_sane_values() {
        let vfr_stream = json!({
            "r_frame_rate": "90000/1",
            "avg_frame_rate": "30000/1001",
            "width": 1920,
            "height": 1080,
            "effective_width": 1080,
            "effective_height": 1920
        });
        assert_eq!(select_video_fps(&vfr_stream), Some((30000, 1001)));
        assert_eq!(select_video_dimensions(&vfr_stream), (Some(1080), Some(1920)));
    }

    #[test]
    fn overlap_position_sets_adjusted_flag() {
        let proj_path = temp_proj_path("overlap");
        let dummy_media = std::env::temp_dir()
            .join(format!("kdenlive_ov_dummy_{}.mp4", Uuid::new_v4().simple()));
        fs::write(&dummy_media, b"").unwrap();
        let dummy_str = dummy_media.to_string_lossy().into_owned();

        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        })).unwrap();
        let imp = dispatch("kdenlive_import_media", &json!({
            "project_path": proj_path, "media_path": dummy_str, "duration_seconds": 5.0
        })).unwrap();
        let pid = imp["producer_id"].as_str().unwrap().to_string();

        dispatch("kdenlive_add_clip", &json!({
            "project_path": proj_path, "track": "V1", "producer_id": pid
        })).unwrap();

        let second = dispatch("kdenlive_add_clip", &json!({
            "project_path": proj_path, "track": "V1", "producer_id": pid, "position_tc": 1.0
        })).unwrap();
        assert_eq!(second["position_adjusted"], true);
        assert_eq!(second["actual_start_s"], 5.0);
        assert!(second.get("warning").is_some());

        let _ = fs::remove_file(&proj_path);
        let _ = fs::remove_file(&dummy_media);
    }

    #[test]
    fn batch_edit_commits_atomically_and_rolls_back_on_error() {
        let proj_path = temp_proj_path("batch");
        let dummy_media = std::env::temp_dir()
            .join(format!("kdenlive_batch_dummy_{}.mp4", Uuid::new_v4().simple()));
        fs::write(&dummy_media, b"").unwrap();
        let dummy_str = dummy_media.to_string_lossy().into_owned();

        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        })).unwrap();

        // Successful multi-op batch
        let ok = dispatch("kdenlive_batch_edit", &json!({
            "project_path": proj_path,
            "operations": [
                { "tool": "kdenlive_import_media", "arguments": { "media_path": dummy_str, "duration_seconds": 10.0 } },
                { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "producer_id": "producer1" } },
                { "tool": "kdenlive_add_clip", "arguments": { "track": "A1", "producer_id": "producer1" } },
                { "tool": "kdenlive_add_fade", "arguments": { "track": "V1", "entry_index": 0, "fade_in_s": 0.5, "fade_out_s": 0.5 } },
                { "tool": "kdenlive_add_marker", "arguments": { "time_tc": 5.0, "comment": "Metade" } }
            ]
        })).unwrap();
        assert_eq!(ok["operations_succeeded"], 5);
        assert_eq!(ok["operations_failed"], 0);
        assert_eq!(ok["timeline_duration_s"], 10.0);

        // Failing batch must rollback completely (marker "NaoSalvo" must NOT persist)
        let before_xml = fs::read_to_string(&proj_path).unwrap();
        let err = dispatch("kdenlive_batch_edit", &json!({
            "project_path": proj_path,
            "operations": [
                { "tool": "kdenlive_add_marker", "arguments": { "time_tc": 2.0, "comment": "NaoSalvo" } },
                { "tool": "kdenlive_split_clip", "arguments": { "track": "V1", "entry_index": 99, "split_at": 1.0 } }
            ]
        }));
        assert!(err.is_err());
        let after_xml = fs::read_to_string(&proj_path).unwrap();
        assert_eq!(before_xml, after_xml);

        let _ = fs::remove_file(&proj_path);
        let _ = fs::remove_file(&dummy_media);
    }

    #[test]
    fn linked_av_operations_keep_video_and_audio_in_sync() {
        let proj_path = temp_proj_path("linked");
        let dummy_media = std::env::temp_dir()
            .join(format!("kdenlive_link_dummy_{}.mp4", Uuid::new_v4().simple()));
        fs::write(&dummy_media, b"").unwrap();
        let dummy_str = dummy_media.to_string_lossy().into_owned();

        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        })).unwrap();
        dispatch("kdenlive_batch_edit", &json!({
            "project_path": proj_path,
            "operations": [
                { "tool": "kdenlive_import_media", "arguments": { "media_path": dummy_str, "duration_seconds": 10.0 } },
                { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "producer_id": "producer1" } },
                { "tool": "kdenlive_add_clip", "arguments": { "track": "A1", "producer_id": "producer1" } }
            ]
        })).unwrap();

        // Split V1 with auto_link=true -> A1 splits at the exact same frame
        let sp = dispatch("kdenlive_split_clip", &json!({
            "project_path": proj_path, "track": "V1", "entry_index": 0, "split_at": 4.0, "auto_link": true
        })).unwrap();
        assert_eq!(sp["linked_results"].as_array().unwrap().len(), 1);
        assert_eq!(sp["linked_results"][0]["track"], "track_a1");

        // Trim V1 entry 0 with auto_link=true -> A1 entry 0 trims too
        let tr = dispatch("kdenlive_trim_clip", &json!({
            "project_path": proj_path, "track": "V1", "entry_index": 0, "in_tc": 1.0, "auto_link": true
        })).unwrap();
        assert_eq!(tr["linked_results"][0]["in"], "30");
        assert_eq!(tr["linked_results"][0]["out"], "119");

        // Remove V1 entry 0 with ripple=true & auto_link=true -> both V1 and A1 end up with 1 clip (6.0s)
        let rm = dispatch("kdenlive_remove_clip", &json!({
            "project_path": proj_path, "track": "V1", "entry_index": 0, "ripple": true, "auto_link": true
        })).unwrap();
        assert_eq!(rm["linked_results"][0]["status"], "removed_ripple");

        let insp = dispatch("kdenlive_inspect_project", &json!({ "project_path": proj_path })).unwrap();
        assert_eq!(insp["tracks"][0]["duration_s"], 6.0);
        assert_eq!(insp["tracks"][2]["duration_s"], 6.0);

        let _ = fs::remove_file(&proj_path);
        let _ = fs::remove_file(&dummy_media);
    }

    #[test]
    fn crud_tracks_filters_transitions_markers_and_titles() {
        let proj_path = temp_proj_path("crud");
        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "video_tracks": 2, "audio_tracks": 2, "overwrite": true
        })).unwrap();

        // Add track V3, set state (rename + hide + lock), add custom transition referencing V3, then remove V2 and verify reindexing!
        let t3 = dispatch("kdenlive_add_track", &json!({ "project_path": proj_path, "name": "Overlay3", "is_audio": false })).unwrap();
        let t3_id = t3["track_id"].as_str().unwrap().to_string();
        let st = dispatch("kdenlive_set_track_state", &json!({
            "project_path": proj_path, "track": t3_id, "name": "V3_Top", "hidden": true, "locked": true
        })).unwrap();
        assert_eq!(st["hidden"], true);
        assert_eq!(st["locked"], true);

        // Add & remove transition
        let tr = dispatch("kdenlive_add_transition", &json!({
            "project_path": proj_path, "mlt_service": "luma", "a_track": 0, "b_track": 1, "in_tc": 0.0, "out_tc": 1.0
        })).unwrap();
        let tr_id = tr["transition_id"].as_str().unwrap().to_string();
        let tr_rm = dispatch("kdenlive_remove_transition", &json!({
            "project_path": proj_path, "transition_id": tr_id
        })).unwrap();
        assert_eq!(tr_rm["removed_count"], 1);

        // Remove V2 (tractor index 1): remaining tracks re-index cleanly & validate passes with 0 errors
        let rm_t = dispatch("kdenlive_remove_track", &json!({ "project_path": proj_path, "track": "V2" })).unwrap();
        assert_eq!(rm_t["removed_tractor_index"], 1);

        // Add & update filter preserving position
        let f1 = dispatch("kdenlive_add_filter", &json!({
            "project_path": proj_path, "track": "V1", "mlt_service": "brightness", "params": { "level": 1.1 }
        })).unwrap();
        let f1_id = f1["filter_id"].as_str().unwrap().to_string();
        dispatch("kdenlive_add_filter", &json!({
            "project_path": proj_path, "track": "V1", "mlt_service": "avfilter.eq", "params": { "av.contrast": 1.2 }
        })).unwrap();
        let upd = dispatch("kdenlive_update_filter", &json!({
            "project_path": proj_path, "track": "V1", "filter_id": f1_id, "params": { "level": 1.35 }, "in_tc": 1.0
        })).unwrap();
        assert_eq!(upd["status"], "filter_updated");

        // Add & update title
        let title = dispatch("kdenlive_add_title", &json!({
            "project_path": proj_path, "track": "V1", "text": "Titulo Inicial", "duration": 2.0
        })).unwrap();
        let t_pid = title["producer_id"].as_str().unwrap().to_string();
        let t_upd = dispatch("kdenlive_update_title", &json!({
            "project_path": proj_path, "producer_id": t_pid, "text": "Titulo Editado", "font_size": 80
        })).unwrap();
        assert_eq!(t_upd["text"], "Titulo Editado");

        // Add & remove marker
        dispatch("kdenlive_add_marker", &json!({ "project_path": proj_path, "time_tc": 1.0, "comment": "Intro" })).unwrap();
        dispatch("kdenlive_add_marker", &json!({ "project_path": proj_path, "time_tc": 2.0, "comment": "Fim" })).unwrap();
        let m_rm = dispatch("kdenlive_remove_marker", &json!({ "project_path": proj_path, "comment": "Intro" })).unwrap();
        assert_eq!(m_rm["removed_count"], 1);

        let val = dispatch("kdenlive_validate_project", &json!({ "project_path": proj_path })).unwrap();
        assert_eq!(val["valid"], true);
        assert_eq!(val["error_count"], 0);

        let _ = fs::remove_file(&proj_path);
    }

    #[test]
    fn fade_transform_duck_audio_and_validator_work() {
        let proj_path = temp_proj_path("vfx2");
        let dummy_media = std::env::temp_dir()
            .join(format!("kdenlive_vfx2_dummy_{}.mp4", Uuid::new_v4().simple()));
        fs::write(&dummy_media, b"").unwrap();
        let dummy_str = dummy_media.to_string_lossy().into_owned();

        dispatch("kdenlive_create_project", &json!({
            "project_path": proj_path, "width": 1920, "height": 1080, "fps_num": 30, "fps_den": 1, "overwrite": true
        })).unwrap();
        dispatch("kdenlive_batch_edit", &json!({
            "project_path": proj_path,
            "operations": [
                { "tool": "kdenlive_import_media", "arguments": { "media_path": dummy_str, "duration_seconds": 10.0 } },
                { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "producer_id": "producer1" } },
                { "tool": "kdenlive_add_clip", "arguments": { "track": "A2", "producer_id": "producer1" } }
            ]
        })).unwrap();

        // Video fade
        let fade = dispatch("kdenlive_add_fade", &json!({
            "project_path": proj_path, "track": "V1", "entry_index": 0, "fade_in_s": 1.0, "fade_out_s": 1.0
        })).unwrap();
        assert_eq!(fade["mlt_service"], "brightness");
        assert_eq!(fade["expression"], "0=0;30=1.000;269=1.000;299=0");

        // PiP bottom_right transform
        let pip = dispatch("kdenlive_transform_clip", &json!({
            "project_path": proj_path, "track": "V1", "entry_index": 0, "scale": 0.25, "anchor": "bottom_right", "margin": 40.0
        })).unwrap();
        assert_eq!(pip["width"], 480);
        assert_eq!(pip["height"], 270);
        assert_eq!(pip["x"], 1400);
        assert_eq!(pip["y"], 770);

        // Duck audio with explicit speech segments (MLT volume.level uses dB: 1.0 -> 0.00 dB, 0.2 -> -13.98 dB)
        let duck = dispatch("kdenlive_duck_audio", &json!({
            "project_path": proj_path,
            "music_track": "A2",
            "entry_index": 0,
            "speech_segments": [
                { "start_s": 2.0, "end_s": 5.0 },
                { "start_s": 7.0, "end_s": 9.0 }
            ],
            "normal_volume": 1.0,
            "duck_volume": 0.2
        })).unwrap();
        assert_eq!(duck["speech_windows_count"], 2);
        assert!(duck["expression"].as_str().unwrap().contains("=-13.98"));
        assert_eq!(duck["normal_db"], 0.0);
        assert_eq!(duck["duck_db"], -13.98);

        // Audio fade uses dB (-70.00 dB silence -> 0.00 dB unity -> -70.00 dB silence)
        let afade = dispatch("kdenlive_add_fade", &json!({
            "project_path": proj_path, "track": "A2", "entry_index": 0, "fade_in_s": 1.0, "fade_out_s": 1.0
        })).unwrap();
        assert_eq!(afade["mlt_service"], "volume");
        assert_eq!(afade["expression"], "0=-70.00;30=0.00;269=0.00;299=-70.00");

        // Validator detects unsafe loudnorm warning + missing media error after removing dummy file
        dispatch("kdenlive_add_filter", &json!({
            "project_path": proj_path, "track": "A2", "mlt_service": "avfilter.loudnorm"
        })).unwrap();
        let _ = fs::remove_file(&dummy_media);
        let val = dispatch("kdenlive_validate_project", &json!({ "project_path": proj_path })).unwrap();
        assert_eq!(val["valid"], false);
        assert!(val["error_count"].as_u64().unwrap() >= 1);
        assert!(val["warning_count"].as_u64().unwrap() >= 1);

        let _ = fs::remove_file(&proj_path);
    }
}
