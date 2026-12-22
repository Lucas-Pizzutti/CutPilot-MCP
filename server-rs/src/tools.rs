use crate::effects::{
    analyze_audio, detect_beats, escape_ffmpeg_filter_path, inspect_effect, list_assets,
    list_effects, load_presets_json, render_contact_sheet, resolve_asset_file, scale_preset_params,
};
use crate::env::{detect_environment, find_project_preset, list_presets_json};
use crate::error::{AppError, AppResult};
use crate::media::{
    detect_scenes, detect_silence, export_video, extract_audio, generate_filmstrip, generate_proxy,
    is_image_ext, lossless_cut, open_in_app, probe_batch, probe_media, render_preview,
};
use crate::mlt::{norm_path, parse_srt, parse_xml_time, MltProject, XmlElement, XmlNode};
use crate::timecode::{parse_time_value, seconds_to_frames, seconds_to_tc};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Argument extraction helpers
// ---------------------------------------------------------------------------

fn req_str<'a>(args: &'a Value, key: &str) -> AppResult<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::invalid_arg(format!("Parâmetro obrigatório ausente ou vazio: '{key}'")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

fn opt_f64(args: &Value, key: &str, default: f64) -> f64 {
    args.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn opt_u32(args: &Value, key: &str, default: u32) -> u32 {
    args.get(key).and_then(Value::as_u64).map(|v| v as u32).unwrap_or(default)
}

fn opt_usize(args: &Value, key: &str, default: usize) -> usize {
    args.get(key).and_then(Value::as_u64).map(|v| v as usize).unwrap_or(default)
}

fn opt_i32(args: &Value, key: &str, default: i32) -> i32 {
    args.get(key).and_then(Value::as_i64).map(|v| v as i32).unwrap_or(default)
}

fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn req_usize(args: &Value, key: &str) -> AppResult<usize> {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .ok_or_else(|| AppError::invalid_arg(format!("Parâmetro inteiro obrigatório ausente: '{key}'")))
}

// ---------------------------------------------------------------------------
// Internal project helpers
// ---------------------------------------------------------------------------

fn parse_fps_ratio(raw: &str) -> Option<(u32, u32)> {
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

fn parse_blend_mode(mode: &str) -> i32 {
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

fn push_filter_to_target(
    proj: &mut MltProject,
    track: &str,
    entry_idx_opt: Option<usize>,
    service: &str,
    params: &serde_json::Map<String, Value>,
    in_s: Option<f64>,
    out_s: Option<f64>,
) -> AppResult<(String, String)> {
    let fps = proj.fps();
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
    if let Some(i_s) = in_s {
        flt.set_attr("in", seconds_to_frames(i_s, fps).to_string());
    }
    if let Some(o_s) = out_s {
        flt.set_attr("out", seconds_to_frames(o_s, fps).to_string());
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

fn import_media_internal(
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
            .and_then(|v| v.get("duration_seconds").and_then(Value::as_f64))
            .filter(|&d| d > 0.0)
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
) -> AppResult<Value> {
    let pid = proj.next_producer_id("title");
    let dur = duration_s.max(0.04);
    let out_tc = seconds_to_tc(dur);
    let preview_name: String = text.chars().take(24).collect();

    let mut prod = XmlElement::with_attrs(
        "producer",
        vec![
            ("id", pid.clone()),
            ("in", "00:00:00.000".to_string()),
            ("out", out_tc.clone()),
        ],
    );
    prod.set_prop("mlt_service", "qtext");
    prod.set_prop("text", text);
    prod.set_prop("family", font_family);
    prod.set_prop("size", font_size.to_string());
    prod.set_prop("fgcolour", color);
    prod.set_prop("bgcolour", bg_color);
    prod.set_prop("olcolour", outline_color);
    prod.set_prop("outline", outline.to_string());
    prod.set_prop("halign", halign);
    prod.set_prop("valign", valign);
    prod.set_prop("pad", "16");
    prod.set_prop("kdenlive:clipname", format!("Texto: {preview_name}"));
    proj.insert_producer(prod);

    let pl_id = proj.resolve_track_id(track)?;
    let cur_dur = proj.playlist_duration(&pl_id);
    let pl = proj.playlist_mut(&pl_id)?;
    if let Some(pos) = position_s {
        if pos > cur_dur + 0.001 {
            pl.push_child(XmlElement::with_attrs(
                "blank",
                vec![("length", seconds_to_tc(pos - cur_dur))],
            ));
        }
    }
    pl.push_child(XmlElement::with_attrs(
        "entry",
        vec![
            ("producer", pid.clone()),
            ("in", "00:00:00.000".to_string()),
            ("out", out_tc.clone()),
        ],
    ));

    Ok(json!({
        "status": "title_added",
        "producer_id": pid,
        "track": pl_id,
        "text": text,
        "duration_s": (dur * 1000.0).round() / 1000.0,
    }))
}

fn append_clip_entry(
    proj: &mut MltProject,
    pl_id: &str,
    producer_id: &str,
    in_s: f64,
    out_s: f64,
    position_s: Option<f64>,
) -> AppResult<(usize, String, String)> {
    if out_s <= in_s {
        return Err(AppError::invalid_arg(format!("out_tc ({out_s:.3}s) deve ser maior que in_tc ({in_s:.3}s).")));
    }
    let fps = proj.fps();
    let cur_dur = proj.playlist_duration(pl_id);
    let pl = proj.playlist_mut(pl_id)?;
    if let Some(pos) = position_s {
        if pos > cur_dur + 0.001 {
            let blank_frames = seconds_to_frames(pos - cur_dur, fps).max(1);
            pl.push_child(XmlElement::with_attrs(
                "blank",
                vec![("length", blank_frames.to_string())],
            ));
        }
    }
    let in_f = seconds_to_frames(in_s, fps);
    let out_f = seconds_to_frames(out_s, fps).saturating_sub(1).max(in_f);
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
    Ok((entry_index, in_str, out_str))
}

// ---------------------------------------------------------------------------
// Dispatcher for all 29 MCP tools
// ---------------------------------------------------------------------------

pub fn dispatch(name: &str, args: &Value) -> AppResult<Value> {
    match name {
        // 1. Environment & Presets
        "kdenlive_check_environment" => Ok(serde_json::to_value(detect_environment())?),
        "kdenlive_list_presets" => Ok(list_presets_json()),

        // 2. Project & Tracks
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
            let matched_fps = matched_video
                .and_then(|vs| vs.get("r_frame_rate").or_else(|| vs.get("avg_frame_rate")))
                .and_then(Value::as_str)
                .and_then(parse_fps_ratio);

            let width = args.get("width").and_then(Value::as_u64).map(|v| v as u32)
                .or_else(|| matched_video.and_then(|vs| vs.get("width")).and_then(Value::as_u64).map(|v| v as u32))
                .or_else(|| preset.map(|p| p.width))
                .unwrap_or(1920);
            let height = args.get("height").and_then(Value::as_u64).map(|v| v as u32)
                .or_else(|| matched_video.and_then(|vs| vs.get("height")).and_then(Value::as_u64).map(|v| v as u32))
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
            let width = vs.get("width").and_then(Value::as_u64).unwrap_or(1920) as u32;
            let height = vs.get("height").and_then(Value::as_u64).unwrap_or(1080) as u32;
            let fps_ratio = vs
                .get("r_frame_rate")
                .or_else(|| vs.get("avg_frame_rate"))
                .and_then(Value::as_str)
                .and_then(parse_fps_ratio)
                .unwrap_or((30, 1));
            let has_audio = info.get("has_audio").and_then(Value::as_bool).unwrap_or(false);
            let dur_s = info.get("duration_seconds").and_then(Value::as_f64).unwrap_or(10.0);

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
            Ok(proj.inspect_json())
        }

        "kdenlive_add_track" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let track_name = req_str(args, "name")?;
            let is_audio = opt_bool(args, "is_audio", false);
            let (tid, tractor_index) = proj.add_track(track_name, is_audio)?;
            proj.save()?;
            Ok(json!({
                "status": "track_added",
                "track_id": tid,
                "name": track_name,
                "is_audio": is_audio,
                "tractor_index": tractor_index,
            }))
        }

        "kdenlive_add_marker" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let time_s = parse_time_value(args.get("time_tc"), fps);
            let comment = req_str(args, "comment")?;
            let category = opt_i32(args, "category", 0);
            let marker = proj.add_marker(time_s, comment, category)?;
            proj.save()?;
            Ok(json!({
                "status": "marker_added",
                "marker": marker,
                "time_s": (time_s * 1000.0).round() / 1000.0,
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

        "kdenlive_import_media" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let media_path = req_str(args, "media_path")?;
            let dur_override = args.get("duration_seconds").and_then(Value::as_f64);
            let pid_override = opt_str(args, "producer_id");
            let (pid, dur_s, created) = import_media_internal(&mut proj, media_path, dur_override, pid_override)?;
            proj.save()?;
            Ok(json!({
                "status": if created { "imported" } else { "already_exists" },
                "producer_id": pid,
                "media_path": norm_path(Path::new(media_path)),
                "duration_seconds": (dur_s * 10000.0).round() / 10000.0,
            }))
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

        // 4. Timeline Editing
        "kdenlive_add_clip" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(opt_str(args, "track").unwrap_or("V1"))?;

            let (pid, prod_dur) = if let Some(pid_arg) = opt_str(args, "producer_id") {
                let prod = proj
                    .find_producer(pid_arg)
                    .ok_or_else(|| AppError::not_found(format!("producer_id '{pid_arg}' não existe no projeto.")))?;
                let d = prod.attr("out").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                (pid_arg.to_string(), d)
            } else if let Some(media) = opt_str(args, "media_path") {
                let (id, d, _) = import_media_internal(&mut proj, media, None, None)?;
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

            let (entry_index, in_tc, out_tc) = append_clip_entry(&mut proj, &pl_id, &pid, in_s, out_s, pos_s)?;
            proj.save()?;
            Ok(json!({
                "status": "clip_added",
                "track": pl_id,
                "producer_id": pid,
                "in": in_tc,
                "out": out_tc,
                "duration_s": ((out_s - in_s) * 1000.0).round() / 1000.0,
                "entry_index": entry_index,
            }))
        }

        "kdenlive_trim_clip" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let idx = req_usize(args, "entry_index")?;
            let pl = proj.playlist_mut(&pl_id)?;
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo (0..{}).", indices.len().saturating_sub(1)))
            })?;
            let Some(XmlNode::Element(el)) = pl.children.get_mut(raw_idx) else {
                return Err(AppError::xml("Elemento inválido na playlist"));
            };
            if el.name != "entry" {
                return Err(AppError::invalid_arg(format!("entry_index {idx} é '{}', não 'entry'.", el.name)));
            }

            let cur_in = el.attr("in").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
            let cur_out = el.attr("out").map(|s| parse_xml_time(s, fps)).unwrap_or(cur_in);
            let new_in = if args.get("in_tc").is_some() { parse_time_value(args.get("in_tc"), fps) } else { cur_in };
            let new_out = if args.get("out_tc").is_some() { parse_time_value(args.get("out_tc"), fps) } else { cur_out };
            if new_out <= new_in {
                return Err(AppError::invalid_arg(format!("out_tc ({new_out:.3}s) deve ser maior que in_tc ({new_in:.3}s).")));
            }
            let in_f = seconds_to_frames(new_in, fps);
            let out_f = seconds_to_frames(new_out, fps).saturating_sub(1).max(in_f);
            el.set_attr("in", in_f.to_string());
            el.set_attr("out", out_f.to_string());
            proj.save()?;
            Ok(json!({
                "status": "trimmed",
                "track": pl_id,
                "entry_index": idx,
                "in": in_f.to_string(),
                "out": out_f.to_string(),
                "duration_s": ((new_out - new_in) * 1000.0).round() / 1000.0,
            }))
        }

        "kdenlive_split_clip" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let idx = req_usize(args, "entry_index")?;
            let split_offset = parse_time_value(args.get("split_at"), fps);
            let relative = opt_bool(args, "relative_to_clip", true);

            let pl = proj.playlist_mut(&pl_id)?;
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
            })?;
            let Some(XmlNode::Element(orig)) = pl.children.get(raw_idx).cloned() else {
                return Err(AppError::xml("Elemento inválido na playlist"));
            };
            if orig.name != "entry" {
                return Err(AppError::invalid_arg(format!("entry_index {idx} não é um clipe ('entry').")));
            }
            let in_s = orig.attr("in").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
            let out_s = orig.attr("out").map(|s| parse_xml_time(s, fps)).unwrap_or(in_s);
            let split_source_s = if relative { in_s + split_offset } else { split_offset };
            if split_source_s <= in_s + 0.02 || split_source_s >= out_s - 0.02 {
                return Err(AppError::invalid_arg(format!(
                    "Ponto de corte ({split_source_s:.3}s) precisa estar dentro de ({in_s:.3}s .. {out_s:.3}s)."
                )));
            }

            let split_f = seconds_to_frames(split_source_s, fps);
            let first_out = split_f.saturating_sub(1).max(seconds_to_frames(in_s, fps));
            let mut first = orig.clone();
            first.set_attr("out", first_out.to_string());
            let mut second = orig;
            second.set_attr("in", split_f.to_string());

            pl.children[raw_idx] = XmlNode::Element(first);
            pl.children.insert(raw_idx + 1, XmlNode::Element(second));
            proj.save()?;

            Ok(json!({
                "status": "split",
                "track": pl_id,
                "first_index": idx,
                "second_index": idx + 1,
                "split_tc": seconds_to_tc(split_source_s),
                "split_frame": split_f,
                "first_duration_s": ((split_source_s - in_s) * 1000.0).round() / 1000.0,
                "second_duration_s": ((out_s - split_source_s) * 1000.0).round() / 1000.0,
            }))
        }

        "kdenlive_move_clip" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let from_id = proj.resolve_track_id(req_str(args, "from_track")?)?;
            let to_id = proj.resolve_track_id(opt_str(args, "to_track").unwrap_or(&from_id))?;
            let from_idx = req_usize(args, "entry_index")?;
            let to_idx_opt = args.get("to_index").and_then(Value::as_u64).map(|v| v as usize);

            let node = {
                let from_pl = proj.playlist_mut(&from_id)?;
                let indices = from_pl.playlist_item_indices();
                let &raw_idx = indices.get(from_idx).ok_or_else(|| {
                    AppError::invalid_arg(format!("entry_index {from_idx} fora do intervalo."))
                })?;
                from_pl.children.remove(raw_idx)
            };

            let target_index = {
                let to_pl = proj.playlist_mut(&to_id)?;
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
            proj.save()?;
            Ok(json!({
                "status": "moved",
                "from_track": from_id,
                "to_track": to_id,
                "new_entry_index": target_index,
            }))
        }

        "kdenlive_remove_clip" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let idx = req_usize(args, "entry_index")?;
            let ripple = opt_bool(args, "ripple", true);

            let pl = proj.playlist_mut(&pl_id)?;
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
            })?;
            let action = match pl.children.get(raw_idx) {
                Some(XmlNode::Element(el)) if el.name == "entry" && !ripple => {
                    let in_s = el.attr("in").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                    let out_s = el.attr("out").map(|s| parse_xml_time(s, fps)).unwrap_or(in_s);
                    let dur = (out_s - in_s).max(0.0);
                    pl.children[raw_idx] = XmlNode::Element(XmlElement::with_attrs(
                        "blank",
                        vec![("length", seconds_to_tc(dur))],
                    ));
                    "replaced_with_blank"
                }
                _ => {
                    pl.children.remove(raw_idx);
                    "removed_ripple"
                }
            };
            proj.save()?;
            Ok(json!({
                "status": action,
                "track": pl_id,
                "entry_index": idx,
            }))
        }

        "kdenlive_add_gap" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let dur_s = parse_time_value(args.get("duration"), fps);
            if dur_s <= 0.0 {
                return Err(AppError::invalid_arg("duration deve ser maior que 0."));
            }
            let at_idx = args.get("at_index").and_then(Value::as_u64).map(|v| v as usize);
            let pl = proj.playlist_mut(&pl_id)?;
            let blank = XmlNode::Element(XmlElement::with_attrs(
                "blank",
                vec![("length", seconds_to_tc(dur_s))],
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
            proj.save()?;
            Ok(json!({
                "status": "gap_added",
                "track": pl_id,
                "duration_s": (dur_s * 1000.0).round() / 1000.0,
            }))
        }

        "kdenlive_auto_cut_silence" => {
            let proj_path = req_str(args, "project_path")?;
            let media_path = req_str(args, "media_path")?;
            let track = opt_str(args, "track").unwrap_or("V1");
            let noise_db = opt_f64(args, "noise_db", -35.0);
            let min_duration = opt_f64(args, "min_duration", 0.5);
            let padding_s = opt_f64(args, "padding_s", 0.08);
            let also_audio_track = opt_str(args, "also_audio_track");

            let analysis = detect_silence(media_path, noise_db, min_duration, padding_s)?;
            let segments = analysis
                .get("speech_segments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if segments.is_empty() {
                return Err(AppError::process("Nenhum segmento de fala encontrado com os limiares informados."));
            }

            let mut proj = MltProject::load(proj_path)?;
            let (pid, _, _) = import_media_internal(&mut proj, media_path, None, None)?;
            let pl_id = proj.resolve_track_id(track)?;
            let a_pl_id = match also_audio_track {
                Some(t) => Some(proj.resolve_track_id(t)?),
                None => None,
            };

            let mut added = 0usize;
            for seg in &segments {
                let st = seg.get("start_s").and_then(Value::as_f64).unwrap_or(0.0);
                let en = seg.get("end_s").and_then(Value::as_f64).unwrap_or(0.0);
                if en <= st + 0.05 {
                    continue;
                }
                append_clip_entry(&mut proj, &pl_id, &pid, st, en, None)?;
                if let Some(ref aid) = a_pl_id {
                    append_clip_entry(&mut proj, aid, &pid, st, en, None)?;
                }
                added += 1;
            }
            let total_dur = proj.save()?;
            Ok(json!({
                "status": "auto_cut_complete",
                "producer_id": pid,
                "track": pl_id,
                "also_audio_track": a_pl_id,
                "clips_added": added,
                "original_duration_s": analysis.get("total_duration_s"),
                "kept_speech_duration_s": analysis.get("kept_speech_duration_s"),
                "removed_duration_s": analysis.get("removed_duration_s"),
                "timeline_duration_s": (total_dur * 1000.0).round() / 1000.0,
            }))
        }

        // 5. Titles, Subtitles, Filters, Speed & Transitions
        "kdenlive_add_title" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let pos_s = args.get("position_tc").map(|v| parse_time_value(Some(v), fps));
            let dur_s = if args.get("duration").is_some() {
                parse_time_value(args.get("duration"), fps)
            } else {
                4.0
            };
            let res = add_title_internal(
                &mut proj,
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
            )?;
            proj.save()?;
            Ok(res)
        }

        "kdenlive_import_subtitles" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let srt_path = req_str(args, "srt_path")?;
            let content = fs::read_to_string(srt_path)?;
            let cues = parse_srt(&content);
            if cues.is_empty() {
                return Err(AppError::invalid_arg("Nenhuma legenda válida encontrada no arquivo SRT."));
            }
            let track = opt_str(args, "track").unwrap_or("V2");
            let font_size = opt_i32(args, "font_size", 48);
            let font_family = opt_str(args, "font_family").unwrap_or("Sans");
            let color = opt_str(args, "color").unwrap_or("#FFFFFFFF");
            let bg_color = opt_str(args, "bg_color").unwrap_or("#80000000");
            let outline = opt_i32(args, "outline", 2);
            let outline_color = opt_str(args, "outline_color").unwrap_or("#FF000000");

            for cue in &cues {
                add_title_internal(
                    &mut proj,
                    &cue.text,
                    track,
                    Some(cue.start_s),
                    (cue.end_s - cue.start_s).max(0.1),
                    font_size,
                    font_family,
                    color,
                    bg_color,
                    outline,
                    outline_color,
                    "center",
                    "bottom",
                )?;
            }
            proj.save()?;
            Ok(json!({
                "status": "subtitles_imported",
                "srt_path": norm_path(Path::new(srt_path)),
                "track": track,
                "cues_imported": cues.len(),
            }))
        }

        "kdenlive_add_filter" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let track = req_str(args, "track")?;
            let service = req_str(args, "mlt_service")?;
            let allow_letterbox = opt_bool(args, "allow_letterbox", false);
            let empty_map = serde_json::Map::new();
            let params = args.get("params").and_then(Value::as_object).unwrap_or(&empty_map);
            let in_s = args.get("in_tc").map(|v| parse_time_value(Some(v), fps));
            let out_s = args.get("out_tc").map(|v| parse_time_value(Some(v), fps));
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);

            let (pl_id, flt_id) = push_filter_to_target(&mut proj, track, entry_idx_opt, service, params, in_s, out_s)?;
            proj.save()?;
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

        "kdenlive_remove_filter" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let filter_id = opt_str(args, "filter_id");
            let mlt_service = opt_str(args, "mlt_service");
            if filter_id.is_none() && mlt_service.is_none() {
                return Err(AppError::invalid_arg("Informe 'filter_id' ou 'mlt_service' para remover."));
            }
            let removed = proj.remove_filter(&pl_id, entry_idx_opt, filter_id, mlt_service)?;
            proj.save()?;
            Ok(json!({
                "status": "filter_removed",
                "track": pl_id,
                "entry_index": entry_idx_opt,
                "removed_count": removed,
            }))
        }

        // 5b. Effect Library, Assets, Presets, LUTs, Overlays, SFX & Keyframes
        "kdenlive_list_effects" => {
            list_effects(
                opt_str(args, "query"),
                opt_str(args, "category").unwrap_or("all"),
                opt_usize(args, "limit", 100),
            )
        }

        "kdenlive_inspect_effect" => inspect_effect(req_str(args, "mlt_service")?),

        "kdenlive_list_assets" => list_assets(opt_str(args, "assets_dir")),

        "kdenlive_apply_effect_preset" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let preset_name = req_str(args, "preset_name")?;
            let track = opt_str(args, "track").unwrap_or("V1");
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let intensity = opt_f64(args, "intensity", 1.0);
            let in_s = args.get("in_tc").map(|v| parse_time_value(Some(v), fps));
            let out_s = args.get("out_tc").map(|v| parse_time_value(Some(v), fps));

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
                let (_, flt_id) = push_filter_to_target(&mut proj, track, entry_idx_opt, svc, &scaled, in_s, out_s)?;
                applied.push(json!({ "filter_id": flt_id, "mlt_service": svc, "params": scaled }));
            }
            proj.save()?;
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
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let lut_input = req_str(args, "lut")?;
            let lut_path = resolve_asset_file("luts", lut_input, &["cube", "3dl"], opt_str(args, "assets_dir"))?;
            let interp = opt_str(args, "interp").unwrap_or("tetrahedral");
            let track = opt_str(args, "track").unwrap_or("V1");
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let in_s = args.get("in_tc").map(|v| parse_time_value(Some(v), fps));
            let out_s = args.get("out_tc").map(|v| parse_time_value(Some(v), fps));

            let mut params = serde_json::Map::new();
            params.insert("av.file".to_string(), json!(escape_ffmpeg_filter_path(&lut_path)));
            params.insert("av.interp".to_string(), json!(interp));
            let (pl_id, flt_id) = push_filter_to_target(&mut proj, track, entry_idx_opt, "avfilter.lut3d", &params, in_s, out_s)?;
            proj.save()?;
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
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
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

            let (pid, dur_s, _) = import_media_internal(&mut proj, &ov_path_str, None, None)?;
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
            let (entry_idx, in_f, out_f) = append_clip_entry(&mut proj, &pl_id, &pid, 0.0, clip_dur, pos_s)?;
            if opacity < 0.999 {
                let mut params = serde_json::Map::new();
                params.insert("level".to_string(), json!(opacity));
                params.insert("alpha".to_string(), json!(opacity));
                let _ = push_filter_to_target(&mut proj, &pl_id, Some(entry_idx), "brightness", &params, None, None)?;
            }
            let (a_idx, b_idx) = proj.set_track_blend_mode(&pl_id, Some(&base_pl_id), compositing)?;
            proj.save()?;
            Ok(json!({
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
                "duration_s": (clip_dur * 1000.0).round() / 1000.0,
                "clamped_to_video": clamped_to_video,
                "entry_index": entry_idx,
                "in": in_f,
                "out": out_f,
            }))
        }

        "kdenlive_add_sfx" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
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

            let (pid, dur_s, _) = import_media_internal(&mut proj, &sfx_path_str, None, None)?;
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
            let (entry_idx, in_f, out_f) = append_clip_entry(&mut proj, &pl_id, &pid, 0.0, clip_dur, pos_s)?;

            let mut params = serde_json::Map::new();
            if fade_in_s > 0.005 || fade_out_s > 0.005 {
                let end_f = seconds_to_frames(clip_dur, fps).saturating_sub(1);
                let fi_f = seconds_to_frames(fade_in_s, fps).min(end_f);
                let fo_f = end_f.saturating_sub(seconds_to_frames(fade_out_s, fps));
                let mut parts: Vec<String> = Vec::new();
                if fi_f > 0 {
                    parts.push("0=0".to_string());
                    parts.push(format!("{fi_f}={vol:.3}"));
                } else {
                    parts.push(format!("0={vol:.3}"));
                }
                if fade_out_s > 0.005 && fo_f > fi_f && fo_f < end_f {
                    parts.push(format!("{fo_f}={vol:.3}"));
                    parts.push(format!("{end_f}=0"));
                } else if fade_out_s > 0.005 && end_f > fi_f {
                    parts.push(format!("{end_f}=0"));
                }
                params.insert("level".to_string(), json!(parts.join(";")));
            } else {
                params.insert("level".to_string(), json!(vol));
            }
            let _ = push_filter_to_target(&mut proj, &pl_id, Some(entry_idx), "volume", &params, None, None)?;
            proj.save()?;
            Ok(json!({
                "status": "sfx_added",
                "sfx_path": sfx_path_str,
                "producer_id": pid,
                "track": pl_id,
                "entry_index": entry_idx,
                "volume": vol,
                "duration_s": (clip_dur * 1000.0).round() / 1000.0,
                "clamped_to_video": clamped_to_video,
                "in": in_f,
                "out": out_f,
            }))
        }

        "kdenlive_add_keyframes" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let track = req_str(args, "track")?;
            let service = req_str(args, "mlt_service")?;
            let property = req_str(args, "property")?;
            let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
            let kfs = args
                .get("keyframes")
                .and_then(Value::as_array)
                .ok_or_else(|| AppError::invalid_arg("Informe 'keyframes' como lista de objetos { time_tc, value }."))?;
            if kfs.is_empty() {
                return Err(AppError::invalid_arg("Lista 'keyframes' vazia."));
            }

            let mut pairs: Vec<(u64, String)> = Vec::with_capacity(kfs.len());
            for kf in kfs {
                let t_s = parse_time_value(kf.get("time_tc"), fps);
                let f = seconds_to_frames(t_s, fps);
                let val_str = match kf.get("value") {
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                    None => return Err(AppError::invalid_arg("Cada keyframe precisa do campo 'value'.")),
                };
                pairs.push((f, val_str));
            }
            pairs.sort_by_key(|(f, _)| *f);
            let expr = pairs.iter().map(|(f, v)| format!("{f}={v}")).collect::<Vec<_>>().join(";");
            let min_f = pairs.first().map(|(f, _)| *f as f64 / fps);
            let max_f = pairs.last().map(|(f, _)| *f as f64 / fps);

            let mut params = serde_json::Map::new();
            params.insert(property.to_string(), json!(expr));
            if let Some(extra) = args.get("extra_params").and_then(Value::as_object) {
                for (k, v) in extra {
                    params.insert(k.clone(), v.clone());
                }
            }
            let (pl_id, flt_id) = push_filter_to_target(&mut proj, track, entry_idx_opt, service, &params, min_f, max_f)?;
            proj.save()?;
            Ok(json!({
                "status": "keyframes_added",
                "filter_id": flt_id,
                "mlt_service": service,
                "property": property,
                "expression": expr,
                "track": pl_id,
                "entry_index": entry_idx_opt,
            }))
        }

        "kdenlive_apply_ken_burns" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let w = proj.width() as f64;
            let h = proj.height() as f64;
            let track = opt_str(args, "track").unwrap_or("V1");
            let entry_idx = req_usize(args, "entry_index")?;
            let pl_id = proj.resolve_track_id(track)?;

            let (in_f, out_f) = {
                let pl = proj.playlist_mut(&pl_id)?;
                let indices = pl.playlist_item_indices();
                let &raw_idx = indices.get(entry_idx).ok_or_else(|| {
                    AppError::invalid_arg(format!("entry_index {entry_idx} fora do intervalo."))
                })?;
                let Some(XmlNode::Element(el)) = pl.children.get(raw_idx) else {
                    return Err(AppError::xml("Elemento inválido na playlist"));
                };
                let ins = el.attr("in").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                let outs = el.attr("out").map(|s| parse_xml_time(s, fps)).unwrap_or(ins + 3.0);
                (seconds_to_frames(ins, fps), seconds_to_frames(outs, fps))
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
                // Clamp x/y so video ALWAYS fills the entire canvas with zero black edges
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
            let (_, flt_id) = push_filter_to_target(
                &mut proj,
                &pl_id,
                Some(entry_idx),
                "qtblend",
                &params,
                Some(in_f as f64 / fps),
                Some(out_f as f64 / fps),
            )?;
            proj.save()?;
            Ok(json!({
                "status": "ken_burns_applied",
                "filter_id": flt_id,
                "preset": preset,
                "track": pl_id,
                "entry_index": entry_idx,
                "rect": rect_expr,
            }))
        }

        "kdenlive_add_speed" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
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
            let new_dur = (orig_dur / speed).max(0.04);
            let pid = proj.next_producer_id("speed");
            let out_tc = seconds_to_tc(new_dur);
            let speed_res = format!("timewarp:{speed:.4}:{norm}");

            let mut prod = XmlElement::with_attrs(
                "producer",
                vec![
                    ("id", pid.clone()),
                    ("in", "00:00:00.000".to_string()),
                    ("out", out_tc.clone()),
                ],
            );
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
            proj.append_to_main_bin(&pid, &out_tc);

            let track = opt_str(args, "track").unwrap_or("V1");
            let pl_id = proj.resolve_track_id(track)?;
            let pos_s = args.get("position_tc").map(|v| parse_time_value(Some(v), fps));
            let (entry_idx, in_tc, out_tc_res) = append_clip_entry(&mut proj, &pl_id, &pid, 0.0, new_dur, pos_s)?;
            proj.save()?;
            Ok(json!({
                "status": "speed_clip_added",
                "producer_id": pid,
                "track": pl_id,
                "entry_index": entry_idx,
                "speed": speed,
                "original_duration_s": (orig_dur * 1000.0).round() / 1000.0,
                "new_duration_s": (new_dur * 1000.0).round() / 1000.0,
                "in": in_tc,
                "out": out_tc_res,
            }))
        }

        "kdenlive_add_transition" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
            let fps = proj.fps();
            let service = opt_str(args, "mlt_service").unwrap_or("luma");
            let a_track = req_usize(args, "a_track")?;
            let b_track = req_usize(args, "b_track")?;
            let in_f = seconds_to_frames(parse_time_value(args.get("in_tc"), fps), fps);
            let out_f = seconds_to_frames(parse_time_value(args.get("out_tc"), fps), fps).max(in_f);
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
            proj.save()?;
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

        // 6. Fast FFmpeg Ops, Preview & Export
        "kdenlive_lossless_cut" => {
            let start_s = parse_time_value(args.get("start_tc"), 30.0);
            let end_s = args.get("end_tc").map(|v| parse_time_value(Some(v), 30.0));
            lossless_cut(
                req_str(args, "media_path")?,
                req_str(args, "output_path")?,
                start_s,
                end_s,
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
            // Validate project XML before invoking melt
            let _ = MltProject::load(proj_path)?;
            let crf_opt = args.get("crf").and_then(Value::as_i64).map(|v| v as i32);
            export_video(
                proj_path,
                req_str(args, "output_path")?,
                opt_str(args, "preset"),
                opt_str(args, "vcodec"),
                opt_str(args, "acodec"),
                crf_opt,
                opt_str(args, "encoder_preset"),
                opt_str(args, "audio_bitrate"),
                opt_str(args, "hw_accel").unwrap_or("auto"),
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

        "kdenlive_normalize_audio" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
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
                prod.get_prop("resource")
                    .ok_or_else(|| AppError::not_found("Producer sem atributo 'resource'."))?
            };
            let analysis = analyze_audio(&media_path, target_lufs)?;
            let gain = analysis.get("recommended_linear_gain").and_then(Value::as_f64).unwrap_or(1.0);
            let mut params = serde_json::Map::new();
            params.insert("level".to_string(), json!(gain));
            let (pl_id, flt_id) = push_filter_to_target(&mut proj, track, entry_idx_opt, "volume", &params, None, None)?;
            proj.save()?;
            Ok(json!({
                "status": "audio_normalized",
                "filter_id": flt_id,
                "track": pl_id,
                "entry_index": entry_idx_opt,
                "media_path": media_path,
                "applied_linear_gain": gain,
                "analysis": analysis,
            }))
        }

        "kdenlive_add_cross_transition" => {
            let mut proj = MltProject::load(req_str(args, "project_path")?)?;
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
            let (pid, dur_s, _) = import_media_internal(&mut proj, &norm_media, None, None)?;
            let in_s = parse_time_value(args.get("in_tc"), fps);
            let out_s = if args.get("out_tc").is_some() {
                parse_time_value(args.get("out_tc"), fps)
            } else {
                dur_s
            };
            let (entry_idx, in_f_str, out_f_str) = append_clip_entry(&mut proj, &to_pl_id, &pid, in_s, out_s, Some(start_s))?;

            let a_idx = proj.track_tractor_index(&from_pl_id)
                .ok_or_else(|| AppError::not_found(format!("Faixa '{from_pl_id}' não está no tractor.")))?;
            let b_idx = proj.track_tractor_index(&to_pl_id)
                .ok_or_else(|| AppError::not_found(format!("Faixa '{to_pl_id}' não está no tractor.")))?;
            let tr_in_f = seconds_to_frames(start_s, fps);
            let tr_out_f = seconds_to_frames(from_end_s, fps).saturating_sub(1).max(tr_in_f);
            let tr_id = format!("xtrans_{}", &Uuid::new_v4().simple().to_string()[..8]);

            let mut tr = XmlElement::with_attrs(
                "transition",
                vec![
                    ("id", tr_id.clone()),
                    ("in", tr_in_f.to_string()),
                    ("out", tr_out_f.to_string()),
                ],
            );
            tr.set_prop("mlt_service", service);
            tr.set_prop("a_track", a_idx.to_string());
            tr.set_prop("b_track", b_idx.to_string());
            if service == "luma" {
                tr.set_prop("softness", format!("{softness:.3}"));
                tr.set_prop("reverse", if reverse { "1" } else { "0" });
                if let Some(luma_name) = opt_str(args, "luma_name") {
                    let luma_path = resolve_asset_file("lumas", luma_name, &["pgm", "png", "jpg", "jpeg"], opt_str(args, "assets_dir"))?;
                    tr.set_prop("resource", norm_path(&luma_path));
                }
            }
            let main_idx = proj.main_tractor_index().ok_or_else(|| AppError::xml("Tractor principal não encontrado."))?;
            if let Some(XmlNode::Element(main_tr)) = proj.root.children.get_mut(main_idx) {
                main_tr.push_child(tr);
            }
            proj.save()?;
            Ok(json!({
                "status": "cross_transition_added",
                "transition_id": tr_id,
                "mlt_service": service,
                "luma_name": opt_str(args, "luma_name"),
                "from_track": from_pl_id,
                "to_track": to_pl_id,
                "a_track": a_idx,
                "b_track": b_idx,
                "entry_index": entry_idx,
                "clip_in": in_f_str,
                "clip_out": out_f_str,
                "overlap_start_s": (start_s * 1000.0).round() / 1000.0,
                "overlap_end_s": (from_end_s * 1000.0).round() / 1000.0,
                "transition_in_frame": tr_in_f,
                "transition_out_frame": tr_out_f,
            }))
        }

        other => Err(AppError::invalid_arg(format!("Ferramenta desconhecida: {other}"))),
    }
}

// ---------------------------------------------------------------------------
// MCP tool schemas (46 tools)
// ---------------------------------------------------------------------------

pub fn list_tools() -> Value {
    json!([
        {
            "name": "kdenlive_check_environment",
            "description": "Detecta Kdenlive, melt, ffmpeg, ffprobe, GPUs e encoders de hardware (Intel QSV / NVIDIA NVENC / AMD AMF) no sistema.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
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
            "description": "Inspeciona um projeto .kdenlive: profile, bin, mídias faltando no disco, faixas, clipes, filtros, transições e marcadores.",
            "inputSchema": {
                "type": "object",
                "properties": { "project_path": { "type": "string" } },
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
                    "time_tc": { "description": "Timestamp (segundos, 'HH:MM:SS.mmm' ou '120f')." },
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
                    "hw_accel": { "type": "string", "default": "auto", "description": "auto | qsv | nvenc | amf | cpu" }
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
                    "in_tc": { "default": 0 },
                    "out_tc": {},
                    "duration": {},
                    "position_tc": {}
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "kdenlive_trim_clip",
            "description": "Altera os pontos in/out de um clipe existente em uma faixa.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "in_tc": {},
                    "out_tc": {},
                    "allow_letterbox": { "type": "boolean", "default": false, "description": "Defina true somente quando o usuário pedir bordas pretas explicitamente." }
                },
                "required": ["project_path", "track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_split_clip",
            "description": "Divide um clipe em dois num timestamp específico preservando os filtros nos dois lados.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "split_at": { "description": "Timestamp de corte (relativo ao clipe por padrão)." },
                    "relative_to_clip": { "type": "boolean", "default": true }
                },
                "required": ["project_path", "track", "entry_index", "split_at"]
            }
        },
        {
            "name": "kdenlive_move_clip",
            "description": "Move um clipe para outra posição ou outra faixa.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "from_track": { "type": "string" },
                    "to_track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "to_index": { "type": "integer" }
                },
                "required": ["project_path", "from_track", "entry_index"]
            }
        },
        {
            "name": "kdenlive_remove_clip",
            "description": "Remove um clipe ou blank de uma faixa (ripple=true puxa os seguintes; ripple=false deixa blank).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "ripple": { "type": "boolean", "default": true }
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
                    "duration": {},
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
                    "noise_db": { "type": "number", "default": -35.0 },
                    "min_duration": { "type": "number", "default": 0.5 },
                    "padding_s": { "type": "number", "default": 0.08 }
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_add_title",
            "description": "Cria um clipe de texto/título (MLT qtext) e insere em uma faixa (padrão V2).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "text": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "position_tc": {},
                    "duration": { "default": 4.0 },
                    "font_size": { "type": "integer", "default": 64 },
                    "font_family": { "type": "string", "default": "Sans" },
                    "color": { "type": "string", "default": "#FFFFFFFF" },
                    "bg_color": { "type": "string", "default": "#00000000" },
                    "outline": { "type": "integer", "default": 3 },
                    "outline_color": { "type": "string", "default": "#FF000000" },
                    "halign": { "type": "string", "default": "center" },
                    "valign": { "type": "string", "default": "bottom" }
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
                    "outline_color": { "type": "string", "default": "#FF000000" }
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
                    "in_tc": {},
                    "out_tc": {},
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
                    "position_tc": {}
                },
                "required": ["project_path", "media_path"]
            }
        },
        {
            "name": "kdenlive_add_transition",
            "description": "Adiciona uma transição MLT (luma, mix, qtblend) entre duas faixas do tractor principal (suporta luma_name de assets/lumas/).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "mlt_service": { "type": "string", "default": "luma" },
                    "a_track": { "type": "integer" },
                    "b_track": { "type": "integer" },
                    "in_tc": {},
                    "out_tc": {},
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
                    "start_tc": { "default": 0 },
                    "end_tc": {}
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
                    "format": { "type": "string", "default": "wav" },
                    "sample_rate": { "type": "integer", "default": 16000 },
                    "mono": { "type": "boolean", "default": true }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_render_preview",
            "description": "Renderiza um frame PNG de pré-visualização da timeline do projeto usando melt.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "time_tc": { "default": 0 }
                },
                "required": ["project_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_generate_filmstrip",
            "description": "Gera um mosaico (contact sheet) de frames distribuídos ao longo de um vídeo via ffmpeg.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "cols": { "type": "integer", "default": 4 },
                    "rows": { "type": "integer", "default": 3 },
                    "thumb_width": { "type": "integer", "default": 320 }
                },
                "required": ["media_path", "output_path"]
            }
        },
        {
            "name": "kdenlive_export_video",
            "description": "Exporta o projeto .kdenlive via melt com preset e aceleração automática de GPU (Intel QSV / NVENC / AMF) + fallback CPU.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "preset": { "type": "string", "description": "youtube_1080p, youtube_4k, reels_vertical, fast_preview, high_quality, hevc_compact, webm_vp9." },
                    "hw_accel": { "type": "string", "default": "auto", "description": "auto | qsv | nvenc | amf | cpu" },
                    "vcodec": { "type": "string" },
                    "acodec": { "type": "string" },
                    "crf": { "type": "integer" },
                    "encoder_preset": { "type": "string" },
                    "audio_bitrate": { "type": "string" }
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
            "description": "Lista e busca entre os 600+ filtros reais instalados no melt (avfilter, frei0r, mlt, sox, ladspa, lv2) e relata suporte a lut3d/lv2/movit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Filtro por substring (ex.: glow, blur, shift, echo, color)." },
                    "category": { "type": "string", "default": "all", "description": "all | avfilter | frei0r | mlt | sox | ladspa | lv2 | movit" },
                    "limit": { "type": "integer", "default": 100 }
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
                    "in_tc": {},
                    "out_tc": {},
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "preset_name"]
            }
        },
        {
            "name": "kdenlive_apply_lut",
            "description": "Aplica um LUT 3D (.cube/.3dl) de assets/luts/ ou caminho externo via avfilter.lut3d, escapando caminhos Windows automaticamente.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "lut": { "type": "string", "description": "Nome curto (ex.: teal_and_gold) ou caminho completo .cube/.3dl." },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "interp": { "type": "string", "default": "tetrahedral" },
                    "in_tc": {},
                    "out_tc": {},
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
                    "blend_mode": { "type": "string", "default": "screen" },
                    "opacity": { "type": "number", "default": 1.0 },
                    "position_tc": {},
                    "duration": {},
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
                    "position_tc": {},
                    "duration": {},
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
            "description": "Adiciona um filtro MLT com keyframes animados exatos em frames (ex.: brightness flash/fade, volume ducking, qtblend rect).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "mlt_service": { "type": "string" },
                    "property": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "keyframes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "time_tc": {},
                                "value": {}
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
                    "preset": { "type": "string", "default": "push_in" },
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
            "description": "Renderiza em paralelo (até 4 workers) um mosaico da timeline editada do projeto .kdenlive (com efeitos, zooms e overlays aplicados) via melt + ffmpeg.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "cols": { "type": "integer", "default": 3 },
                    "rows": { "type": "integer", "default": 2 },
                    "thumb_width": { "type": "integer", "default": 640 }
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
            "description": "Atalho 1-chamada para transição A/B real com sobreposição: insere o próximo clipe em V2 (to_track) sobrepondo o final de V1 (from_track) e adiciona transição luma (dissolve/wipe/iris) ou qtblend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string" },
                    "from_track": { "type": "string", "default": "V1" },
                    "to_track": { "type": "string", "default": "V2" },
                    "in_tc": {},
                    "out_tc": {},
                    "overlap_s": { "type": "number", "default": 0.5 },
                    "mlt_service": { "type": "string", "default": "luma" },
                    "luma_name": { "type": "string", "description": "Máscara wipe opcional de assets/lumas/ (sem luma_name = dissolve suave)." },
                    "softness": { "type": "number", "default": 0.15 },
                    "reverse": { "type": "boolean", "default": false },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "media_path"]
            }
        }
    ])
}
