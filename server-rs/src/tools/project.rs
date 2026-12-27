use super::{
    append_clip_entry, import_media_internal, opt_bool, opt_str, opt_usize, project_op, req_str,
};
use crate::env::{detect_environment_cached, find_project_preset};
use crate::error::{AppError, AppResult};
use crate::media::probe_media;
use crate::mlt::{norm_path, MltProject};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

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
        (1.0..=240.0).contains(&fps)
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

pub(super) fn check_environment(args: &Value) -> AppResult<Value> {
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

pub(super) fn create_project(args: &Value) -> AppResult<Value> {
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
    let matched_probe = opt_str(args, "match_media").map(probe_media).transpose()?;
    let matched_video = matched_probe
        .as_ref()
        .and_then(|v| v.get("video_streams"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.first());
    let matched_fps = matched_video.and_then(select_video_fps);
    let (matched_w, matched_h) = matched_video
        .map(select_video_dimensions)
        .unwrap_or((None, None));

    let width = args
        .get("width")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .or(matched_w)
        .or_else(|| preset.map(|p| p.width))
        .unwrap_or(1920);
    let height = args
        .get("height")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .or(matched_h)
        .or_else(|| preset.map(|p| p.height))
        .unwrap_or(1080);
    let fps_num = args
        .get("fps_num")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .or_else(|| matched_fps.map(|(n, _)| n))
        .or_else(|| preset.map(|p| p.fps_num))
        .unwrap_or(30);
    let fps_den = args
        .get("fps_den")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .or_else(|| matched_fps.map(|(_, d)| d))
        .or_else(|| preset.map(|p| p.fps_den))
        .unwrap_or(1);
    let colorspace = args
        .get("colorspace")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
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

pub(super) fn auto_project_from_media(args: &Value) -> AppResult<Value> {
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
    let has_audio = info
        .get("has_audio")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let fmt_dur = info
        .get("duration_seconds")
        .and_then(Value::as_f64)
        .filter(|&d| d > 0.0);
    let vid_dur = info
        .get("video_duration_seconds")
        .and_then(Value::as_f64)
        .filter(|&d| d > 0.0);
    let dur_s = match (fmt_dur, vid_dur) {
        (Some(f), Some(vd)) => f.min(vd),
        (Some(f), None) => f,
        (None, Some(vd)) => vd,
        (None, None) => 10.0,
    };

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

pub(super) fn inspect_project(args: &Value) -> AppResult<Value> {
    let proj = MltProject::load(req_str(args, "project_path")?)?;
    let summary_only = opt_bool(args, "summary_only", false);
    let track_filter = opt_str(args, "track");
    let include_entries = opt_bool(args, "include_entries", !summary_only);
    Ok(proj.inspect_json_filtered(summary_only, track_filter, include_entries))
}

pub(super) fn batch_edit(args: &Value) -> AppResult<Value> {
    let proj_path = req_str(args, "project_path")?;
    let ops = args
        .get("operations")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::invalid_arg("Informe 'operations' como array de { tool, arguments }.")
        })?;
    if ops.is_empty() {
        return Err(AppError::invalid_arg("Lista 'operations' vazia."));
    }
    let stop_on_error = opt_bool(args, "stop_on_error", true);
    let dry_run = opt_bool(args, "dry_run", false);
    if let Some(expected_mtime) = args.get("expected_mtime_ms").and_then(Value::as_u64) {
        if let Some(actual_mtime) = MltProject::file_mtime_ms(Path::new(proj_path)) {
            if actual_mtime != expected_mtime as u128 {
                return Err(AppError::process(format!(
                    "Conflito de concorrência: '{proj_path}' foi modificado externamente (expected_mtime_ms={expected_mtime}, atual={actual_mtime})."
                ))
                .with_hint("Reinspecione o projeto com kdenlive_inspect_project (verifique se o Kdenlive GUI salvou alterações) antes de reaplicar o lote."));
            }
        }
    }
    let mut proj = MltProject::load(proj_path)?;
    let before_duration_s = proj.total_duration_seconds();
    let mut results: Vec<Value> = Vec::with_capacity(ops.len());
    let mut failed_count = 0usize;

    for (idx, op) in ops.iter().enumerate() {
        let op_name = op
            .get("tool")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::invalid_arg(format!("Operação #{idx} sem campo 'tool'.")))?;
        let Some(operation) = project_op(op_name) else {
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
        };
        let op_args = op.get("arguments").cloned().unwrap_or_else(|| json!({}));
        match operation(&mut proj, &op_args) {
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

    if dry_run {
        let after_duration_s = proj.update_timeline_length();
        let delta_s = after_duration_s - before_duration_s;
        return Ok(json!({
            "status": "batch_dry_run",
            "dry_run": true,
            "saved": false,
            "project_path": norm_path(Path::new(proj_path)),
            "operations_total": ops.len(),
            "operations_succeeded": ops.len() - failed_count,
            "operations_failed": failed_count,
            "before_duration_s": (before_duration_s * 1000.0).round() / 1000.0,
            "after_duration_s": (after_duration_s * 1000.0).round() / 1000.0,
            "delta_duration_s": (delta_s * 1000.0).round() / 1000.0,
            "timeline_duration_s": (after_duration_s * 1000.0).round() / 1000.0,
            "results": results,
        }));
    }

    let total_dur = proj.save()?;
    Ok(json!({
        "status": "batch_complete",
        "dry_run": false,
        "saved": true,
        "project_path": norm_path(Path::new(proj_path)),
        "operations_total": ops.len(),
        "operations_succeeded": ops.len() - failed_count,
        "operations_failed": failed_count,
        "before_duration_s": (before_duration_s * 1000.0).round() / 1000.0,
        "timeline_duration_s": (total_dur * 1000.0).round() / 1000.0,
        "delta_duration_s": ((total_dur - before_duration_s) * 1000.0).round() / 1000.0,
        "file_mtime_ms": MltProject::file_mtime_ms(Path::new(proj_path)),
        "results": results,
    }))
}
