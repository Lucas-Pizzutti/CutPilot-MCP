use super::{opt_i32, opt_str, req_str};
use crate::error::{AppError, AppResult};
use crate::mlt::{norm_path, parse_srt, MltProject, XmlElement};
use crate::phase2::create_kdenlivetitle_producer;
use crate::timecode::{frames_to_seconds, parse_time_value, seconds_to_frames};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

#[allow(clippy::too_many_arguments)]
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

pub(super) fn add_title(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let pos_s = args
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), fps));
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

pub(super) fn import_subtitles(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let srt_path = req_str(args, "srt_path")?;
    let content = fs::read_to_string(srt_path)?;
    let mut cues = parse_srt(&content);
    if cues.is_empty() {
        return Err(AppError::invalid_arg(
            "Nenhuma legenda válida encontrada no arquivo SRT.",
        ));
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
