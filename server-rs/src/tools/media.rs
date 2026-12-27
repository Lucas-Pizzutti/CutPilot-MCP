use super::{opt_bool, opt_f64, opt_str, opt_u32, opt_usize, req_str, select_video_fps};
use crate::error::{AppError, AppResult};
use crate::media::probe_media;
use crate::mlt::MltProject;
use crate::timecode::parse_time_value;
use serde_json::Value;

pub(super) fn probe_batch(args: &Value) -> AppResult<Value> {
    let arr = args
        .get("media_paths")
        .and_then(Value::as_array)
        .ok_or_else(|| AppError::invalid_arg("Informe 'media_paths' como array de caminhos."))?;
    let paths: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    Ok(crate::media::probe_batch(&paths))
}

pub(super) fn detect_silence(args: &Value) -> AppResult<Value> {
    crate::media::detect_silence(
        req_str(args, "media_path")?,
        opt_f64(args, "noise_db", -35.0),
        opt_f64(args, "min_duration", 0.5),
        opt_f64(args, "padding_s", 0.08),
    )
}

pub(super) fn detect_scenes(args: &Value) -> AppResult<Value> {
    crate::media::detect_scenes(
        req_str(args, "media_path")?,
        opt_f64(args, "threshold", 0.3),
    )
}

pub(super) fn generate_proxy(args: &Value) -> AppResult<Value> {
    crate::media::generate_proxy(
        req_str(args, "media_path")?,
        req_str(args, "output_path")?,
        opt_u32(args, "width", 960),
        opt_str(args, "hw_accel").unwrap_or("auto"),
    )
}

pub(super) fn list_effects(args: &Value) -> AppResult<Value> {
    crate::effects::list_effects(
        opt_str(args, "query"),
        opt_str(args, "category").unwrap_or("all"),
        opt_usize(args, "limit", 100),
        opt_bool(args, "refresh", false),
    )
}

pub(super) fn lossless_cut(args: &Value) -> AppResult<Value> {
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
    let end_s = args
        .get("end_tc")
        .map(|v| parse_time_value(Some(v), cut_fps));
    crate::media::lossless_cut(media_path, req_str(args, "output_path")?, start_s, end_s)
}

pub(super) fn stabilize_video(args: &Value) -> AppResult<Value> {
    let media_path = opt_str(args, "media_path")
        .or_else(|| opt_str(args, "input_path"))
        .ok_or_else(|| {
            AppError::invalid_arg("Parâmetro obrigatório ausente ou vazio: 'media_path'")
        })?;
    crate::media::stabilize_video(
        media_path,
        req_str(args, "output_path")?,
        opt_u32(args, "shakiness", 5),
        opt_u32(args, "accuracy", 15),
        opt_u32(args, "smoothing", 10),
        opt_f64(args, "zoom", 0.0),
        opt_str(args, "hw_accel").unwrap_or("auto"),
    )
}

pub(super) fn extract_audio(args: &Value) -> AppResult<Value> {
    crate::media::extract_audio(
        req_str(args, "media_path")?,
        req_str(args, "output_path")?,
        opt_str(args, "format").unwrap_or("wav"),
        opt_u32(args, "sample_rate", 16000),
        opt_bool(args, "mono", true),
    )
}

pub(super) fn render_preview(args: &Value) -> AppResult<Value> {
    let proj_path = req_str(args, "project_path")?;
    let proj = MltProject::load(proj_path)?;
    let fps = proj.fps();
    let time_s = parse_time_value(args.get("time_tc"), fps);
    let out_path = req_str(args, "output_path")?;
    if opt_bool(args, "compare_raw", false) {
        let split = opt_f64(args, "split_position", 0.5);
        return crate::phase4_utils::render_preview_compare_raw(
            &proj, proj_path, out_path, time_s, fps, split,
        );
    }
    crate::media::render_preview(proj_path, out_path, time_s, fps)
}

pub(super) fn generate_filmstrip(args: &Value) -> AppResult<Value> {
    crate::media::generate_filmstrip(
        req_str(args, "media_path")?,
        req_str(args, "output_path")?,
        opt_u32(args, "cols", 4),
        opt_u32(args, "rows", 3),
        opt_u32(args, "thumb_width", 320),
    )
}

pub(super) fn export_video(args: &Value) -> AppResult<Value> {
    let proj_path = req_str(args, "project_path")?;
    let proj = MltProject::load(proj_path)?;
    let fps = proj.fps();
    let total_dur = proj.total_duration_seconds();
    let crf_opt = args.get("crf").and_then(Value::as_i64).map(|v| v as i32);
    let in_s = args.get("in_tc").map(|v| parse_time_value(Some(v), fps));
    let out_s = args.get("out_tc").map(|v| parse_time_value(Some(v), fps));
    crate::media::export_video(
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
        opt_str(args,"soft_sub_track"),
    )
}

pub(super) fn analyze_audio(args: &Value) -> AppResult<Value> {
    crate::effects::analyze_audio(
        req_str(args, "media_path")?,
        opt_f64(args, "target_lufs", -16.0),
    )
}

pub(super) fn detect_beats(args: &Value) -> AppResult<Value> {
    crate::effects::detect_beats(
        req_str(args, "media_path")?,
        opt_f64(args, "sensitivity", 1.45),
        opt_f64(args, "min_gap_s", 0.35),
    )
}

pub(super) fn render_contact_sheet(args: &Value) -> AppResult<Value> {
    crate::effects::render_contact_sheet(
        req_str(args, "project_path")?,
        req_str(args, "output_path")?,
        opt_u32(args, "cols", 3),
        opt_u32(args, "rows", 2),
        opt_u32(args, "thumb_width", 640),
    )
}
