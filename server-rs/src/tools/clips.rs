use super::{opt_bool, opt_f64, opt_str, req_str, req_usize};
use crate::error::{AppError, AppResult};
use crate::media::{detect_silence, is_image_ext, probe_media};
use crate::mlt::{norm_path, MltProject, XmlElement, XmlNode};
use crate::phase2::{capture_entry_fingerprint, find_linked_targets};
use crate::timecode::{
    exclusive_end_to_inclusive_out, frames_to_seconds, parse_time_value, parse_xml_frame,
    seconds_to_frames, seconds_to_tc,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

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
            .unwrap_or(10.0)
    };

    let pid = match producer_id {
        Some(id) if !id.trim().is_empty() => id.to_string(),
        _ => proj.next_producer_id("producer"),
    };
    let frame_count = seconds_to_frames(dur_s, fps).max(1);
    let out_frame = frame_count.saturating_sub(1).to_string();
    let clipname = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&norm)
        .to_string();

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

pub(crate) fn append_clip_entry(
    proj: &mut MltProject,
    pl_id: &str,
    producer_id: &str,
    in_s: f64,
    out_s: f64,
    position_s: Option<f64>,
) -> AppResult<(usize, String, String, f64, bool)> {
    if out_s <= in_s {
        return Err(AppError::invalid_arg(format!(
            "out_tc ({out_s:.3}s) deve ser maior que in_tc ({in_s:.3}s)."
        )));
    }
    let fps = proj.fps();
    let in_f = seconds_to_frames(in_s, fps);
    let out_f = exclusive_end_to_inclusive_out(in_f, out_s, fps);
    let clip_len_f = out_f.saturating_sub(in_f) + 1;
    let _ = proj.ensure_image_producer_min_out(producer_id, out_f);
    let in_str = in_f.to_string();
    let out_str = out_f.to_string();

    // Walk existing playlist items with exact frame ranges so we can insert into free
    // internal <blank> gaps without shifting any existing <entry> or pushing to the end.
    let (items, cur_dur_f): (Vec<(usize, bool, u64, u64)>, u64) = {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
        let mut cursor = 0u64;
        let mut list = Vec::new();
        for raw_idx in pl.playlist_item_indices() {
            if let Some(XmlNode::Element(el)) = pl.children.get(raw_idx) {
                let len_f = if el.name == "blank" {
                    el.attr("length")
                        .map(|s| parse_xml_frame(s, fps))
                        .unwrap_or(0)
                } else {
                    let (i, o) = proj.entry_frame_range(el);
                    o.saturating_sub(i) + 1
                };
                list.push((raw_idx, el.name == "blank", cursor, cursor + len_f));
                cursor += len_f;
            }
        }
        (list, cursor)
    };

    let make_entry = || {
        XmlElement::with_attrs(
            "entry",
            vec![
                ("producer", producer_id.to_string()),
                ("in", in_str.clone()),
                ("out", out_str.clone()),
            ],
        )
    };

    if let Some(pos) = position_s {
        let req_start_f = seconds_to_frames(pos.max(0.0), fps);
        let req_end_f = req_start_f + clip_len_f;

        if req_start_f < cur_dur_f {
            let overlaps_entry = items
                .iter()
                .any(|&(_, is_blank, s, e)| !is_blank && s < req_end_f && e > req_start_f);

            if !overlaps_entry {
                // Collect every <blank> intersecting [req_start_f, req_end_f)
                let hit_blanks: Vec<(usize, u64, u64)> = items
                    .iter()
                    .filter_map(|&(raw_idx, is_blank, s, e)| {
                        (is_blank && s < req_end_f && e > req_start_f).then_some((raw_idx, s, e))
                    })
                    .collect();

                if let (Some(&(_, first_s, _)), Some(&(_, _, last_e))) =
                    (hit_blanks.first(), hit_blanks.last())
                {
                    let insert_at = hit_blanks[0].0;
                    let mut replacement: Vec<XmlNode> = Vec::with_capacity(3);
                    if req_start_f > first_s {
                        replacement.push(XmlNode::Element(XmlElement::with_attrs(
                            "blank",
                            vec![("length", (req_start_f - first_s).to_string())],
                        )));
                    }
                    let entry_offset = replacement.len();
                    replacement.push(XmlNode::Element(make_entry()));
                    if last_e > req_end_f {
                        replacement.push(XmlNode::Element(XmlElement::with_attrs(
                            "blank",
                            vec![("length", (last_e - req_end_f).to_string())],
                        )));
                    }

                    let pl = proj.playlist_mut(pl_id)?;
                    for &(raw_idx, _, _) in hit_blanks.iter().rev() {
                        pl.children.remove(raw_idx);
                    }
                    pl.children.splice(insert_at..insert_at, replacement);
                    let target_raw = insert_at + entry_offset;
                    let entry_index = pl
                        .playlist_item_indices()
                        .iter()
                        .position(|&r| r == target_raw)
                        .unwrap_or(0);
                    return Ok((
                        entry_index,
                        in_str,
                        out_str,
                        frames_to_seconds(req_start_f, fps),
                        false,
                    ));
                }
            }
        }
    }

    let cur_dur = frames_to_seconds(cur_dur_f, fps);
    let mut actual_start_s = cur_dur;
    let mut position_adjusted = false;
    {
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
        pl.push_child(make_entry());
    }
    let pl = proj.playlist_mut(pl_id)?;
    let entry_index = pl.playlist_item_indices().len().saturating_sub(1);
    Ok((
        entry_index,
        in_str,
        out_str,
        actual_start_s,
        position_adjusted,
    ))
}

fn trim_single_entry(
    proj: &mut MltProject,
    pl_id: &str,
    idx: usize,
    args: &Value,
) -> AppResult<Value> {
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

    let prod_id_for_expand = {
        let pl = proj.playlist_mut(pl_id)?;
        let mut pid = None;
        if let Some(XmlNode::Element(el)) = pl.children.get_mut(raw_idx) {
            pid = el.attr("producer").map(String::from);
            el.set_attr("in", in_f.to_string());
            el.set_attr("out", out_f.to_string());
        }
        pid
    };
    if let Some(ref pid) = prod_id_for_expand {
        let _ = proj.ensure_image_producer_min_out(pid, out_f);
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
        let &raw_idx = indices.get(idx).ok_or_else(|| {
            AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
        })?;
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
    let split_source_s = if relative {
        in_s + split_offset
    } else {
        split_offset
    };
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
        let &raw_idx = indices.get(idx).ok_or_else(|| {
            AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
        })?;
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

pub(super) fn import_media(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let media_path = req_str(args, "media_path")?;
    let dur_override = args.get("duration_seconds").and_then(Value::as_f64);
    let pid_override = opt_str(args, "producer_id");
    let (pid, dur_s, created) =
        import_media_internal(proj, media_path, dur_override, pid_override)?;
    Ok(json!({
        "status": if created { "imported" } else { "already_exists" },
        "producer_id": pid,
        "media_path": norm_path(Path::new(media_path)),
        "duration_seconds": (dur_s * 10000.0).round() / 10000.0,
    }))
}

pub(super) fn add_clip(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let pl_id = proj.resolve_track_id(opt_str(args, "track").unwrap_or("V1"))?;

    let (pid, prod_dur) = if let Some(pid_arg) = opt_str(args, "producer_id") {
        let prod = proj.find_producer(pid_arg).ok_or_else(|| {
            AppError::not_found(format!("producer_id '{pid_arg}' não existe no projeto."))
        })?;
        let d = proj.producer_duration_seconds(prod);
        (pid_arg.to_string(), d)
    } else if let Some(media) = opt_str(args, "media_path") {
        let (id, d, _) = import_media_internal(proj, media, None, None)?;
        (id, d)
    } else {
        return Err(AppError::invalid_arg(
            "Informe 'producer_id' ou 'media_path'.",
        ));
    };

    let in_s = parse_time_value(args.get("in_tc"), fps);
    let out_s = if args.get("out_tc").is_some() {
        parse_time_value(args.get("out_tc"), fps)
    } else if args.get("duration").is_some() {
        in_s + parse_time_value(args.get("duration"), fps)
    } else {
        prod_dur
    };
    let pos_s = args
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), fps));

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

pub(super) fn trim_clip(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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

pub(super) fn split_clip(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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

pub(super) fn move_clip(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let from_id = proj.resolve_track_id(req_str(args, "from_track")?)?;
    let to_id = proj.resolve_track_id(opt_str(args, "to_track").unwrap_or(&from_id))?;
    let from_idx = req_usize(args, "entry_index")?;
    let to_idx_opt = args
        .get("to_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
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

pub(super) fn remove_clip(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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

pub(super) fn add_gap(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
    let dur_s = parse_time_value(args.get("duration"), fps);
    if dur_s <= 0.0 {
        return Err(AppError::invalid_arg("duration deve ser maior que 0."));
    }
    let blank_frames = seconds_to_frames(dur_s, fps).max(1);
    let at_idx = args
        .get("at_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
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

pub(super) fn auto_cut_silence(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let media_path = req_str(args, "media_path")?;
    let track = opt_str(args, "track").unwrap_or("V1");
    let noise_db = opt_f64(args, "noise_db", -35.0);
    let min_duration = opt_f64(args, "min_duration", 0.5);
    let padding_s = opt_f64(args, "padding_s", 0.08);
    let also_audio_track = opt_str(args, "also_audio_track");
    let replace_track = opt_bool(args, "replace_track", true);
    let micro_fade_ms = opt_f64(args, "micro_fade_ms", 0.0).clamp(0.0, 500.0);

    let analysis = detect_silence(media_path, noise_db, min_duration, padding_s)?;
    let segments = analysis
        .get("speech_segments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if segments.is_empty() {
        return Err(AppError::process(
            "Nenhum segmento de fala encontrado com os limiares informados.",
        ));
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

    let fade_s = micro_fade_ms / 1000.0;
    let primary_is_audio = proj.is_track_audio(&pl_id);
    let mut added = 0usize;
    let mut micro_fades_applied = 0usize;
    for seg in &segments {
        let st = seg.get("start_s").and_then(Value::as_f64).unwrap_or(0.0);
        let en = seg.get("end_s").and_then(Value::as_f64).unwrap_or(0.0);
        if en <= st + 0.05 {
            continue;
        }
        let (v_idx, _, _, _, _) = append_clip_entry(proj, &pl_id, &pid, st, en, None)?;
        if fade_s > 0.001 && primary_is_audio {
            let f_args = json!({
                "track": pl_id,
                "entry_index": v_idx,
                "kind": "audio",
                "fade_in_s": fade_s,
                "fade_out_s": fade_s,
            });
            if crate::phase2::add_fade_op(proj, &f_args).is_ok() {
                micro_fades_applied += 1;
            }
        }
        if let Some(ref aid) = a_pl_id {
            let (a_idx, _, _, _, _) = append_clip_entry(proj, aid, &pid, st, en, None)?;
            if fade_s > 0.001 {
                let f_args = json!({
                    "track": aid,
                    "entry_index": a_idx,
                    "kind": "audio",
                    "fade_in_s": fade_s,
                    "fade_out_s": fade_s,
                });
                if crate::phase2::add_fade_op(proj, &f_args).is_ok() {
                    micro_fades_applied += 1;
                }
            }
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
        "micro_fade_ms": micro_fade_ms,
        "micro_fades_applied": micro_fades_applied,
        "original_duration_s": analysis.get("total_duration_s"),
        "kept_speech_duration_s": analysis.get("kept_speech_duration_s"),
        "removed_duration_s": analysis.get("removed_duration_s"),
        "timeline_duration_s": (total_dur * 1000.0).round() / 1000.0,
    }))
}
