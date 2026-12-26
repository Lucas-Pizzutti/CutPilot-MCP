use super::{opt_bool, opt_i32, opt_str, req_str};
use crate::error::{AppError, AppResult};
use crate::mlt::MltProject;
use crate::timecode::parse_time_value;
use serde_json::{json, Value};

pub(super) fn add_track(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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

pub(super) fn remove_track(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
    let (removed_idx, removed_transitions) = proj.remove_track(&pl_id)?;
    Ok(json!({
        "status": "track_removed",
        "track_id": pl_id,
        "removed_tractor_index": removed_idx,
        "removed_transitions": removed_transitions,
    }))
}

pub(super) fn set_track_state(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let pl_id = proj.resolve_track_id(req_str(args, "track")?)?;
    let new_name = opt_str(args, "name");
    let muted = args.get("muted").and_then(Value::as_bool);
    let hidden = args.get("hidden").and_then(Value::as_bool);
    let locked = args.get("locked").and_then(Value::as_bool);
    proj.set_track_state(&pl_id, new_name, muted, hidden, locked)
}

pub(super) fn add_marker(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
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

pub(super) fn remove_marker(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let index = args
        .get("index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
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
