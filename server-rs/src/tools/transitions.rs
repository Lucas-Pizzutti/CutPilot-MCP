use super::{
    append_clip_entry, import_media_internal, opt_bool, opt_f64, opt_str, push_filter_to_target,
    req_str,
};
use crate::effects::resolve_asset_file;
use crate::error::{AppError, AppResult};
use crate::media::probe_media;
use crate::mlt::{norm_path, MltProject, XmlElement, XmlNode};
use crate::timecode::{exclusive_end_to_inclusive_out, parse_time_value, seconds_to_frames};
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

fn resolve_tractor_index_arg(
    proj: &MltProject,
    args: &Value,
    key: &str,
) -> AppResult<Option<usize>> {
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
            AppError::not_found(format!(
                "Faixa '{trimmed}' ('{pl_id}') não está no tractor principal."
            ))
        })?;
        return Ok(Some(idx));
    }
    Err(AppError::invalid_arg(format!(
        "Parâmetro '{key}' deve ser um índice inteiro do tractor ou nome da faixa (ex.: 'V1', 'V2')."
    )))
}

pub(super) fn add_transition(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let service = opt_str(args, "mlt_service").unwrap_or("luma");
    let a_track = resolve_tractor_index_arg(proj, args, "a_track")?.ok_or_else(|| {
        AppError::invalid_arg(
            "Parâmetro obrigatório ausente: 'a_track' (índice inteiro ou nome da faixa).",
        )
    })?;
    let b_track = resolve_tractor_index_arg(proj, args, "b_track")?.ok_or_else(|| {
        AppError::invalid_arg(
            "Parâmetro obrigatório ausente: 'b_track' (índice inteiro ou nome da faixa).",
        )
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
        let luma_path = resolve_asset_file(
            "lumas",
            luma_name,
            &["pgm", "png", "jpg", "jpeg"],
            opt_str(args, "assets_dir"),
        )?;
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
    let main_idx = proj
        .main_tractor_index()
        .ok_or_else(|| AppError::xml("Tractor principal não encontrado."))?;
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

pub(super) fn remove_transition(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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
    let removed = proj.remove_transition(
        transition_id,
        mlt_service,
        a_track,
        b_track,
        include_internal,
    )?;
    Ok(json!({
        "status": "transition_removed",
        "removed_count": removed,
    }))
}

pub(super) fn add_cross_transition(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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

    let a_idx = proj
        .track_tractor_index(&from_pl_id)
        .ok_or_else(|| AppError::not_found(format!("Faixa '{from_pl_id}' não está no tractor.")))?;
    let b_idx = proj
        .track_tractor_index(&to_pl_id)
        .ok_or_else(|| AppError::not_found(format!("Faixa '{to_pl_id}' não está no tractor.")))?;
    let tr_in_f = seconds_to_frames(start_s, fps);
    let tr_out_f = seconds_to_frames(from_end_s, fps)
        .saturating_sub(1)
        .max(tr_in_f);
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
            let luma_path = resolve_asset_file(
                "lumas",
                luma_name,
                &["pgm", "png", "jpg", "jpeg"],
                opt_str(args, "assets_dir"),
            )?;
            tr.set_prop("resource", norm_path(&luma_path));
        }
    }
    let main_idx = proj
        .main_tractor_index()
        .ok_or_else(|| AppError::xml("Tractor principal não encontrado."))?;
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
