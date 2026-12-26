use super::{
    append_clip_entry, import_media_internal, opt_bool, opt_f64, opt_str, req_str, req_usize,
};
use crate::effects::{
    analyze_audio, escape_ffmpeg_filter_path, load_presets_json, resolve_asset_file,
    scale_preset_params,
};
use crate::error::{AppError, AppResult};
use crate::media::probe_media;
use crate::mlt::{norm_path, MltProject, XmlElement, XmlNode};
use crate::phase2::parse_optional_nullable_frame;
use crate::timecode::{
    exclusive_end_to_inclusive_out, frames_to_seconds, linear_to_db, parse_time_value,
    seconds_to_frames,
};
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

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
            return Err(AppError::invalid_arg(format!(
                "entry_index {idx} não é um clipe ('entry')."
            )));
        }
        target.push_child(flt);
    } else {
        pl.push_child(flt);
    }
    Ok((pl_id, flt_id))
}

pub(crate) fn parse_optional_tc_range(
    args: &Value,
    fps: f64,
) -> AppResult<(Option<f64>, Option<f64>)> {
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

pub(super) fn add_filter(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = req_str(args, "track")?;
    let service = req_str(args, "mlt_service")?;
    let allow_letterbox = opt_bool(args, "allow_letterbox", false);
    let empty_map = serde_json::Map::new();
    let params = args
        .get("params")
        .and_then(Value::as_object)
        .unwrap_or(&empty_map);
    let (in_s, out_s) = parse_optional_tc_range(args, fps)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);

    let (pl_id, flt_id) =
        push_filter_to_target(proj, track, entry_idx_opt, service, params, in_s, out_s)?;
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

pub(super) fn update_filter(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let filter_id = opt_str(args, "filter_id");
    let mlt_service = opt_str(args, "mlt_service");
    if filter_id.is_none() && mlt_service.is_none() {
        return Err(AppError::invalid_arg(
            "Informe 'filter_id' ou 'mlt_service' para atualizar.",
        ));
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

pub(super) fn remove_filter(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let filter_id = opt_str(args, "filter_id");
    let mlt_service = opt_str(args, "mlt_service");
    if filter_id.is_none() && mlt_service.is_none() {
        return Err(AppError::invalid_arg(
            "Informe 'filter_id' ou 'mlt_service' para remover.",
        ));
    }
    let removed = proj.remove_filter(&pl_id, entry_idx_opt, filter_id, mlt_service)?;
    Ok(json!({
        "status": "filter_removed",
        "track": pl_id,
        "entry_index": entry_idx_opt,
        "removed_count": removed,
    }))
}

pub(super) fn apply_effect_preset(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let preset_name = req_str(args, "preset_name")?;
    let track = opt_str(args, "track").unwrap_or("V1");
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let intensity = opt_f64(args, "intensity", 1.0);
    let (in_s, out_s) = parse_optional_tc_range(args, fps)?;

    let (_, presets_doc) = load_presets_json(opt_str(args, "assets_dir"))?;
    let preset_def = presets_doc
        .get("presets")
        .and_then(|m| m.get(preset_name))
        .ok_or_else(|| {
            AppError::not_found(format!(
                "Preset '{preset_name}' não encontrado em presets.json."
            ))
        })?;
    let filters_arr = preset_def
        .get("filters")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::invalid_arg(format!("Preset '{preset_name}' sem lista 'filters'."))
        })?;

    let mut applied = Vec::new();
    for f in filters_arr {
        let svc = f.get("mlt_service").and_then(Value::as_str).unwrap_or("");
        if svc.is_empty() {
            continue;
        }
        let empty_map = serde_json::Map::new();
        let raw_params = f
            .get("params")
            .and_then(Value::as_object)
            .unwrap_or(&empty_map);
        let scaled = scale_preset_params(svc, raw_params, intensity);
        let (_, flt_id) =
            push_filter_to_target(proj, track, entry_idx_opt, svc, &scaled, in_s, out_s)?;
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

pub(super) fn apply_lut(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let lut_input = req_str(args, "lut")?;
    let lut_path = resolve_asset_file(
        "luts",
        lut_input,
        &["cube", "3dl"],
        opt_str(args, "assets_dir"),
    )?;
    let interp = opt_str(args, "interp").unwrap_or("tetrahedral");
    let track = opt_str(args, "track").unwrap_or("V1");
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let (in_s, out_s) = parse_optional_tc_range(args, fps)?;

    let mut params = serde_json::Map::new();
    params.insert(
        "av.file".to_string(),
        json!(escape_ffmpeg_filter_path(&lut_path)),
    );
    params.insert("av.interp".to_string(), json!(interp));
    let (pl_id, flt_id) = push_filter_to_target(
        proj,
        track,
        entry_idx_opt,
        "avfilter.lut3d",
        &params,
        in_s,
        out_s,
    )?;
    Ok(json!({
        "status": "lut_applied",
        "filter_id": flt_id,
        "lut_path": norm_path(&lut_path),
        "interp": interp,
        "track": pl_id,
        "entry_index": entry_idx_opt,
    }))
}

pub(super) fn add_overlay(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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
    let pos_s = args
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), fps));

    let (pid, dur_s, _) = import_media_internal(proj, &ov_path_str, None, None)?;
    let mut clip_dur = if args.get("duration").is_some() {
        parse_time_value(args.get("duration"), fps)
            .min(dur_s)
            .max(0.04)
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
        params.insert(
            "level".to_string(),
            json!(if is_additive { opacity } else { 1.0 }),
        );
        params.insert("alpha".to_string(), json!(opacity));
        let _ = push_filter_to_target(
            proj,
            &pl_id,
            Some(entry_idx),
            "brightness",
            &params,
            None,
            None,
        )?;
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

pub(super) fn add_sfx(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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
    let pos_s = args
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), fps));
    let vol = opt_f64(args, "volume", 0.75).clamp(0.0, 10.0);
    let fade_in_s = opt_f64(args, "fade_in_s", 0.0).max(0.0);
    let fade_out_s = opt_f64(args, "fade_out_s", 0.0).max(0.0);

    let (pid, dur_s, _) = import_media_internal(proj, &sfx_path_str, None, None)?;
    let mut clip_dur = if args.get("duration").is_some() {
        parse_time_value(args.get("duration"), fps)
            .min(dur_s)
            .max(0.04)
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

pub(super) fn add_keyframes(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = req_str(args, "track")?;
    let service = req_str(args, "mlt_service")?;
    let property = req_str(args, "property")?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let relative_to_clip = opt_bool(args, "relative_to_clip", entry_idx_opt.is_some());
    let clip_to_keyframes = opt_bool(args, "clip_to_keyframes", false);
    let kfs = args
        .get("keyframes")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::invalid_arg("Informe 'keyframes' como lista de objetos { time_tc, value }.")
        })?;
    if kfs.is_empty() {
        return Err(AppError::invalid_arg("Lista 'keyframes' vazia."));
    }

    let base_frame = if relative_to_clip {
        if let Some(idx) = entry_idx_opt {
            let pl_id = proj.resolve_track_id(track)?;
            let pl = proj
                .root
                .find_child_with_attr("playlist", "id", &pl_id)
                .ok_or_else(|| {
                    AppError::not_found(format!("Playlist '{pl_id}' não encontrada."))
                })?;
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
            })?;
            match pl.children.get(raw_idx) {
                Some(XmlNode::Element(el)) if el.name == "entry" => proj.entry_frame_range(el).0,
                _ => {
                    return Err(AppError::invalid_arg(format!(
                        "entry_index {idx} não é um clipe ('entry')."
                    )))
                }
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
            None => {
                return Err(AppError::invalid_arg(
                    "Cada keyframe precisa do campo 'value'.",
                ))
            }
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
    let expr = dedup_pairs
        .iter()
        .map(|(f, v)| format!("{f}={v}"))
        .collect::<Vec<_>>()
        .join(";");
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

pub(super) fn apply_ken_burns(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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
            return Err(AppError::invalid_arg(format!(
                "entry_index {entry_idx} não é um clipe ('entry')."
            )));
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
    let rect_expr = format!(
        "{in_f}={};{out_f}={}",
        calc_rect(z0, cx0, cy0),
        calc_rect(z1, cx1, cy1)
    );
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

pub(super) fn add_speed(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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
            Path::new(&norm)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("clip"),
            format!("{speed:.2}")
                .trim_end_matches('0')
                .trim_end_matches('.')
        ),
    );
    proj.insert_producer(prod);
    proj.append_to_main_bin(&pid, &out_f);

    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let pos_s = args
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), fps));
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

pub(super) fn normalize_audio(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let track = opt_str(args, "track").unwrap_or("A1");
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let target_lufs = opt_f64(args, "target_lufs", -14.0);
    let media_path = if let Some(mp) = opt_str(args, "media_path") {
        mp.to_string()
    } else {
        let pl_id = proj.resolve_track_id(track)?;
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", &pl_id)
            .ok_or_else(|| AppError::not_found(format!("Faixa '{track}' não encontrada.")))?;
        let first_entry = if let Some(idx) = entry_idx_opt {
            pl.playlist_item_indices()
                .get(idx)
                .and_then(|&ri| match pl.children.get(ri) {
                    Some(XmlNode::Element(el)) if el.name == "entry" => Some(el),
                    _ => None,
                })
        } else {
            pl.child_elements().find(|e| e.name == "entry")
        }
        .ok_or_else(|| {
            AppError::not_found("Nenhum clipe de áudio encontrado na faixa para medir.")
        })?;
        let pid = first_entry.attr("producer").unwrap_or("");
        let prod = proj
            .find_producer(pid)
            .ok_or_else(|| AppError::not_found(format!("Producer '{pid}' não encontrado.")))?;
        let raw_res = prod
            .get_prop("resource")
            .ok_or_else(|| AppError::not_found("Producer sem atributo 'resource'."))?;
        proj.resolve_resource_path(&raw_res)
    };
    let analysis = analyze_audio(&media_path, target_lufs)?;
    let gain_db = analysis
        .get("recommended_gain_db")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let gain_linear = analysis
        .get("recommended_linear_gain")
        .and_then(Value::as_f64)
        .unwrap_or(1.0);
    let mut params = serde_json::Map::new();
    params.insert("level".to_string(), json!(gain_db));
    let (pl_id, flt_id) =
        push_filter_to_target(proj, track, entry_idx_opt, "volume", &params, None, None)?;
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
