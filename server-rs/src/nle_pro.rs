use crate::effects::{escape_ffmpeg_filter_path, render_exact_project_frame};
use crate::env::{default_timeout_s, find_binary, run_cmd_timeout};
use crate::error::{AppError, AppResult};
use crate::library::{get_libraries, resolve_asset_across_libraries};
use crate::media::{paths_refer_to_same_file, probe_media};
use crate::mlt::{
    atomic_write_bytes, is_generative_service, norm_path, serialize_xml, split_timewarp_resource,
    MltProject, XmlElement, XmlNode,
};
use crate::phase2::{capture_entry_fingerprint, find_linked_targets};
use crate::timecode::{
    exclusive_end_to_inclusive_out, frames_to_seconds, parse_time_value, seconds_to_frames,
    seconds_to_tc,
};
use crate::tools::{
    append_clip_entry, opt_bool, opt_f64, opt_str, opt_usize, parse_blend_mode,
    push_filter_to_target, push_filter_to_target_frames, req_str,
};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

pub type ProjectOpFn = fn(&mut MltProject, &Value) -> AppResult<Value>;

// ---------------------------------------------------------------------------
// Public router contract
// ---------------------------------------------------------------------------

pub fn project_op(name: &str) -> Option<ProjectOpFn> {
    Some(match name {
        "kdenlive_add_speed_ramp" => add_speed_ramp_op,
        "kdenlive_add_freeze_frame" => add_freeze_frame_op,
        "kdenlive_add_lottie_animation" => add_lottie_animation_op,
        "kdenlive_censor_region" => censor_region_op,
        "kdenlive_color_grade" => color_grade_op,
        "kdenlive_enhance_voice" => enhance_voice_op,
        "kdenlive_add_audio_visualizer" => add_audio_visualizer_op,
        "kdenlive_smart_reframe" => smart_reframe_op,
        _ => return None,
    })
}

pub fn dispatch(name: &str, args: &Value) -> Option<AppResult<Value>> {
    Some(match name {
        "kdenlive_render_scopes" => render_scopes_op(args),
        "kdenlive_archive_project" => archive_project_op(args),
        "kdenlive_relink_media" => relink_media_op(args),
        _ => return None,
    })
}

/// Returns `(read_only, destructive, idempotent, open_world)` annotation flags.
pub fn tool_annotation_flags(name: &str) -> Option<(bool, bool, bool, bool)> {
    Some(match name {
        "kdenlive_add_speed_ramp"
        | "kdenlive_add_freeze_frame"
        | "kdenlive_add_lottie_animation"
        | "kdenlive_censor_region"
        | "kdenlive_color_grade"
        | "kdenlive_enhance_voice"
        | "kdenlive_add_audio_visualizer"
        | "kdenlive_smart_reframe" => (false, false, false, false),
        "kdenlive_render_scopes" => (false, true, false, false),
        "kdenlive_archive_project" => (false, false, false, false),
        "kdenlive_relink_media" => (false, false, true, false),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Resource: kdenlive://color-and-audio-specs
// ---------------------------------------------------------------------------

pub fn color_and_audio_specs_resource_json() -> Value {
    json!({
        "version": "1.0",
        "loudness_targets_lufs": {
            "youtube": -14.0,
            "reels_shorts_tiktok": -14.0,
            "podcast": -16.0,
            "broadcast_ebu_r128": -23.0,
            "broadcast_atsc_a85": -24.0
        },
        "loudness_targets": {
            "youtube": {
                "integrated_lufs": -14.0,
                "true_peak_dbtp": -1.0,
                "lra_lu_max": 11.0,
                "voice_preset": "youtube_crispy"
            },
            "reels_shorts_tiktok": {
                "integrated_lufs": -14.0,
                "true_peak_dbtp": -1.0,
                "lra_lu_max": 8.0,
                "voice_preset": "youtube_crispy"
            },
            "podcast": {
                "integrated_lufs": -16.0,
                "true_peak_dbtp": -1.5,
                "lra_lu_max": 7.0,
                "voice_preset": "podcast"
            },
            "broadcast_ebu_r128": {
                "integrated_lufs": -23.0,
                "true_peak_dbtp": -1.0,
                "lra_lu_max": 7.0,
                "voice_preset": "broadcast_ebu"
            }
        },
        "safe_zones": {
            "16:9": {
                "reference_resolution": "1920x1080",
                "action_safe_pct": { "left": 5.0, "right": 5.0, "top": 5.0, "bottom": 5.0 },
                "title_safe_pct": { "left": 10.0, "right": 10.0, "top": 10.0, "bottom": 10.0 },
                "youtube_player_clearance_bottom_pct": 12.0,
                "recommended_lower_third_rect_pct": "6% 74% 62% 16%"
            },
            "9:16": {
                "reference_resolution": "1080x1920",
                "reels_tiktok_shorts_ui_margins_pct": {
                    "top": 14.0,
                    "bottom": 24.0,
                    "left": 6.0,
                    "right": 16.0
                },
                "safe_content_box_pct": { "x": 6.0, "y": 14.0, "width": 78.0, "height": 62.0 },
                "recommended_caption_margin_bottom_pct": 22.0
            }
        },
        "video_scope_targets_rec709_8bit": {
            "legal_luma_min": 16,
            "legal_luma_max": 235,
            "mid_gray_luma": 126,
            "skin_tone_luma_range": [110, 175],
            "skin_tone_vectorscope_hue_deg": 123,
            "clipped_highlights_threshold": 235,
            "crushed_blacks_threshold": 16,
            "high_saturation_warning_threshold": 120
        },
        "validated_mlt_recipes": {
            "timeremap": {
                "element": "<chain><link mlt_service=\"timeremap\">...</link></chain>",
                "properties": ["time_map", "speed_map", "image_mode (nearest|blend)", "pitch (0|1)"],
                "example_time_map": "0=0.0000;30=1.5000;59=2.0000"
            },
            "freeze": {
                "service": "freeze",
                "properties": ["frame", "freeze_after (0|1)", "freeze_before (0|1)"]
            },
            "glaxnimate": {
                "element": "<producer> with mlt_service=glaxnimate",
                "image_format": "rgba",
                "properties": ["resource (.json/.lottie/.rawr)", "background", "eof (pause|loop)"]
            },
            "lift_gamma_gain": {
                "service": "lift_gamma_gain",
                "properties": ["lift_r", "lift_g", "lift_b", "gamma_r", "gamma_g", "gamma_b", "gain_r", "gain_g", "gain_b"],
                "defaults": { "lift": 0.0, "gamma": 1.0, "gain": 1.0 }
            },
            "hslprimaries": {
                "service": "hslprimaries",
                "properties": ["h_shift_{color} (0..360)", "s_scale_{color} (0..500)", "l_scale_{color} (0..500)", "overlap (0..100)"],
                "colors": ["red", "yellow", "green", "cyan", "blue", "magenta"]
            },
            "afftdn": {
                "service": "avfilter.afftdn",
                "properties": ["av.nr (0.01..97)", "av.nf (-80..-20)", "av.tn (0|1)"]
            },
            "pillar_echo": {
                "service": "pillar_echo",
                "properties": ["rect (X Y W H)", "blur (percent of image width, default 4.0)"]
            },
            "audiowaveform": {
                "service": "audiowaveform",
                "properties": ["color.1", "color.2", "bgcolor", "rect", "thickness (0..20)", "fill (0|1)", "gorient (vertical|horizontal)", "show_channel"]
            },
            "audiospectrum": {
                "service": "audiospectrum",
                "properties": ["type (line|bar)", "color.1", "bgcolor", "rect", "thickness", "bands", "fill", "mirror", "frequency_low", "frequency_high", "threshold"]
            },
            "audiolevelgraph": {
                "service": "audiolevelgraph",
                "properties": ["type (bar|segment)", "color.1", "bgcolor", "rect", "thickness", "mirror", "channels", "segments"]
            }
        }
    })
}

// ---------------------------------------------------------------------------
// Shared internal helpers
// ---------------------------------------------------------------------------

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn db_to_linear(db: f64) -> f64 {
    10.0f64.powf(db / 20.0)
}

fn parse_optional_tc_range_local(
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

fn resolve_entry_element<'a>(
    proj: &'a MltProject,
    pl_id: &str,
    entry_idx: usize,
) -> AppResult<(usize, &'a XmlElement)> {
    let pl = proj
        .root
        .find_child_with_attr("playlist", "id", pl_id)
        .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
    let indices = pl.playlist_item_indices();
    let &raw_idx = indices.get(entry_idx).ok_or_else(|| {
        AppError::invalid_arg(format!(
            "entry_index {entry_idx} fora do intervalo (0..{}).",
            indices.len().saturating_sub(1)
        ))
    })?;
    let Some(XmlNode::Element(el)) = pl.children.get(raw_idx) else {
        return Err(AppError::xml("Elemento inválido na playlist."));
    };
    if el.name != "entry" {
        return Err(AppError::invalid_arg(format!(
            "entry_index {entry_idx} é '{}', não um clipe ('entry').",
            el.name
        )));
    }
    Ok((raw_idx, el))
}

fn parse_rgb_triplet(args: &Value, key: &str) -> AppResult<Option<[f64; 3]>> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    if let Some(arr) = val.as_array() {
        if arr.len() == 3 {
            let r = arr[0].as_f64().ok_or_else(|| {
                AppError::invalid_arg(format!("'{key}[0]' deve ser numérico."))
            })?;
            let g = arr[1].as_f64().ok_or_else(|| {
                AppError::invalid_arg(format!("'{key}[1]' deve ser numérico."))
            })?;
            let b = arr[2].as_f64().ok_or_else(|| {
                AppError::invalid_arg(format!("'{key}[2]' deve ser numérico."))
            })?;
            return Ok(Some([r, g, b]));
        }
        return Err(AppError::invalid_arg(format!(
            "'{key}' deve ser um array [r, g, b] com 3 números."
        )));
    }
    if let Some(obj) = val.as_object() {
        let def = if key == "lift" { 0.0 } else { 1.0 };
        let r = obj.get("r").and_then(Value::as_f64).unwrap_or(def);
        let g = obj.get("g").and_then(Value::as_f64).unwrap_or(def);
        let b = obj.get("b").and_then(Value::as_f64).unwrap_or(def);
        return Ok(Some([r, g, b]));
    }
    Err(AppError::invalid_arg(format!(
        "'{key}' deve ser um array [r, g, b] ou objeto {{r, g, b}}."
    )))
}

fn aspect_ratio_from_str(s: &str) -> AppResult<(u32, u32, u32, u32)> {
    match s.trim() {
        "9:16" => Ok((9, 16, 1080, 1920)),
        "1:1" => Ok((1, 1, 1080, 1080)),
        "4:5" => Ok((4, 5, 1080, 1350)),
        "16:9" => Ok((16, 9, 1920, 1080)),
        other => Err(AppError::invalid_arg(format!(
            "target_aspect inválido: '{other}'."
        ))
        .with_hint("Use '9:16', '1:1', '4:5' ou '16:9'.")),
    }
}

fn coord_to_px(v: f64, dim: u32, normalized: bool) -> i64 {
    if normalized {
        (v * dim as f64).round() as i64
    } else {
        v.round() as i64
    }
}

fn infer_normalized(args: &Value, x: f64, y: f64, w: f64, h: f64) -> bool {
    if let Some(b) = args.get("normalized").and_then(Value::as_bool) {
        return b;
    }
    x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x <= 1.0 && y <= 1.0 && w <= 1.0 && h <= 1.0
}

fn tail_lines(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed[trimmed.len() - max_chars..].to_string()
    }
}

// ---------------------------------------------------------------------------
// 1. kdenlive_add_speed_ramp (MLT <chain> + <link mlt_service="timeremap">)
// ---------------------------------------------------------------------------

fn add_speed_ramp_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);

    // Resolve source media path and duration
    let (source_norm, orig_dur_s, replace_raw_idx) = if let Some(mp) = opt_str(args, "media_path") {
        let norm = norm_path(Path::new(mp));
        let dur = probe_media(mp)
            .ok()
            .and_then(|v| v.get("duration_seconds").and_then(Value::as_f64))
            .filter(|&d| d > 0.0)
            .unwrap_or(10.0);
        (norm, dur, None)
    } else if let Some(pid) = opt_str(args, "producer_id") {
        let prod = proj
            .find_producer(pid)
            .ok_or_else(|| AppError::not_found(format!("Producer '{pid}' não encontrado.")))?;
        let raw_res = prod
            .get_prop("resource")
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::invalid_arg(format!("Producer '{pid}' não possui resource.")))?;
        let resolved = proj.resolve_resource_path(&raw_res);
        let dur = proj.producer_duration_seconds(prod).max(0.1);
        (resolved, dur, None)
    } else if let Some(idx) = entry_idx_opt {
        let (raw_idx, entry_el) = resolve_entry_element(proj, &pl_id, idx)?;
        let pid = entry_el.attr("producer").unwrap_or("").to_string();
        let (in_f, out_f) = proj.entry_frame_range(entry_el);
        let prod = proj
            .find_producer(&pid)
            .ok_or_else(|| AppError::not_found(format!("Producer '{pid}' não encontrado.")))?;
        let raw_res = prod
            .get_prop("resource")
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::invalid_arg(format!("Producer '{pid}' não possui resource.")))?;
        let resolved = proj.resolve_resource_path(&raw_res);
        let dur = frames_to_seconds(out_f.saturating_sub(in_f) + 1, fps).max(0.1);
        (resolved, dur, Some(raw_idx))
    } else {
        return Err(AppError::invalid_arg(
            "Informe 'media_path', 'producer_id' ou ('track' + 'entry_index') para o speed ramp.",
        ));
    };

    let image_mode = opt_str(args, "image_mode").unwrap_or("blend").to_lowercase();
    if !matches!(image_mode.as_str(), "nearest" | "blend") {
        return Err(AppError::invalid_arg(format!(
            "image_mode inválido: '{image_mode}'. Use 'nearest' ou 'blend'."
        )));
    }
    let pitch = opt_bool(args, "pitch", true);
    let speed_before = args.get("speed_before").and_then(Value::as_f64);
    let speed_after = args.get("speed_after").and_then(Value::as_f64);

    // Build keyframes (timeline_s, source_s)
    let (keyframes, preset_used, out_dur_s): (Vec<(f64, f64)>, Option<String>, f64) =
        if let Some(kf_arr) = args.get("keyframes").and_then(Value::as_array) {
            if kf_arr.len() < 2 {
                return Err(AppError::invalid_arg(
                    "keyframes precisa de ao menos 2 pontos { timeline_s, source_s }.",
                ));
            }
            let mut pts: Vec<(f64, f64)> = Vec::with_capacity(kf_arr.len());
            for (i, item) in kf_arr.iter().enumerate() {
                let tl = item
                    .get("timeline_s")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| {
                        AppError::invalid_arg(format!(
                            "keyframes[{i}] sem campo numérico 'timeline_s'."
                        ))
                    })?;
                let src = item
                    .get("source_s")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| {
                        AppError::invalid_arg(format!(
                            "keyframes[{i}] sem campo numérico 'source_s'."
                        ))
                    })?;
                if tl < 0.0 || src < 0.0 {
                    return Err(AppError::invalid_arg(
                        "timeline_s e source_s devem ser >= 0.",
                    ));
                }
                pts.push((tl, src));
            }
            pts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let max_tl = pts.last().map(|p| p.0).unwrap_or(orig_dur_s);
            let out_dur = args
                .get("output_duration_s")
                .and_then(Value::as_f64)
                .filter(|&d| d > 0.0)
                .unwrap_or(max_tl)
                .max(2.0 / fps.max(1.0));
            (pts, None, out_dur)
        } else {
            let preset = opt_str(args, "preset").unwrap_or("ramp_in").to_lowercase();
            let src_in = opt_f64(args, "source_in_s", 0.0).max(0.0);
            let src_out = args
                .get("source_out_s")
                .and_then(Value::as_f64)
                .filter(|&v| v > src_in)
                .unwrap_or(orig_dur_s.max(src_in + 0.1));
            let span = (src_out - src_in).max(0.1);
            let out_dur = args
                .get("output_duration_s")
                .and_then(Value::as_f64)
                .filter(|&d| d > 0.0)
                .unwrap_or(span)
                .max(2.0 / fps.max(1.0));

            let pts = match preset.as_str() {
                "reverse" => vec![(0.0, src_out), (out_dur, src_in)],
                "ramp_in" => vec![
                    (0.0, src_in),
                    (out_dur * 0.25, src_in + span * 0.45),
                    (out_dur * 0.60, src_in + span * 0.75),
                    (out_dur, src_out),
                ],
                "ramp_out" => vec![
                    (0.0, src_in),
                    (out_dur * 0.40, src_in + span * 0.25),
                    (out_dur * 0.75, src_in + span * 0.55),
                    (out_dur, src_out),
                ],
                "pulse_fast" => vec![
                    (0.0, src_in),
                    (out_dur * 0.25, src_in + span * 0.18),
                    (out_dur * 0.55, src_in + span * 0.78),
                    (out_dur, src_out),
                ],
                "slow_mo_dip" => vec![
                    (0.0, src_in),
                    (out_dur * 0.25, src_in + span * 0.38),
                    (out_dur * 0.75, src_in + span * 0.62),
                    (out_dur, src_out),
                ],
                other => {
                    return Err(AppError::invalid_arg(format!(
                        "preset de speed ramp inválido: '{other}'."
                    ))
                    .with_hint(
                        "Use 'ramp_in', 'ramp_out', 'pulse_fast', 'slow_mo_dip' ou 'reverse'.",
                    ))
                }
            };
            (pts, Some(preset), out_dur)
        };

    let frame_count = seconds_to_frames(out_dur_s, fps).max(2);
    let out_f = frame_count - 1;

    // Build MLT time_map string (`frame=source_seconds;...`)
    let mut frame_pairs: Vec<(u64, f64)> = keyframes
        .iter()
        .map(|&(tl_s, src_s)| (seconds_to_frames(tl_s, fps).min(out_f), src_s))
        .collect();
    frame_pairs.sort_by_key(|(f, _)| *f);
    let mut dedup: Vec<(u64, f64)> = Vec::with_capacity(frame_pairs.len());
    for (f, src_s) in frame_pairs {
        if let Some(last) = dedup.last_mut() {
            if last.0 == f {
                last.1 = src_s;
                continue;
            }
        }
        dedup.push((f, src_s));
    }
    let time_map_expr = dedup
        .iter()
        .map(|(f, s)| format!("{f}={s:.4}"))
        .collect::<Vec<_>>()
        .join(";");

    let chain_id = proj.next_producer_id("chain_ramp");
    let link_id = format!("link_{}", &Uuid::new_v4().simple().to_string()[..8]);
    let clip_base = Path::new(&source_norm)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("clip");
    let label = preset_used.as_deref().unwrap_or("custom");

    let mut chain = XmlElement::with_attrs(
        "chain",
        vec![
            ("id", chain_id.clone()),
            ("in", "0".to_string()),
            ("out", out_f.to_string()),
        ],
    );
    chain.set_prop("length", frame_count.to_string());
    chain.set_prop("eof", "pause");
    chain.set_prop("resource", source_norm.clone());
    chain.set_prop("mlt_service", "avformat-novalidate");
    chain.set_prop("kdenlive:clipname", format!("{clip_base} ({label})"));

    let mut link = XmlElement::with_attrs(
        "link",
        vec![
            ("id", link_id.clone()),
            ("mlt_service", "timeremap".to_string()),
        ],
    );
    link.set_prop("time_map", time_map_expr.clone());
    link.set_prop("image_mode", image_mode.clone());
    link.set_prop("pitch", if pitch { "1" } else { "0" });
    if let Some(sb) = speed_before {
        link.set_prop("speed_before", format!("{sb:.4}"));
    }
    if let Some(sa) = speed_after {
        link.set_prop("speed_after", format!("{sa:.4}"));
    }
    chain.push_child(link);

    proj.insert_producer(chain);
    proj.append_to_main_bin(&chain_id, &out_f.to_string());

    let (entry_idx, actual_start_s, position_adjusted, replaced_existing) =
        if let Some(raw_idx) = replace_raw_idx {
            let pl = proj.playlist_mut(&pl_id)?;
            if let Some(XmlNode::Element(el)) = pl.children.get_mut(raw_idx) {
                el.set_attr("producer", chain_id.clone());
                el.set_attr("in", "0");
                el.set_attr("out", out_f.to_string());
            }
            (entry_idx_opt.unwrap_or(0), 0.0, false, true)
        } else {
            let pos_s = args
                .get("position_tc")
                .map(|v| parse_time_value(Some(v), fps));
            let (eidx, _, _, act_s, pos_adj) =
                append_clip_entry(proj, &pl_id, &chain_id, 0.0, out_dur_s, pos_s)?;
            (eidx, act_s, pos_adj, false)
        };

    Ok(json!({
        "status": "speed_ramp_added",
        "chain_id": chain_id,
        "link_id": link_id,
        "mlt_service": "timeremap",
        "track": pl_id,
        "entry_index": entry_idx,
        "replaced_existing": replaced_existing,
        "preset": preset_used,
        "time_map": time_map_expr,
        "image_mode": image_mode,
        "pitch": pitch,
        "output_duration_s": round3(out_dur_s),
        "actual_start_s": round3(actual_start_s),
        "position_adjusted": position_adjusted,
        "keyframes_count": dedup.len(),
    }))
}

// ---------------------------------------------------------------------------
// 2. kdenlive_add_freeze_frame (insert split + frozen clip OR freeze filter)
// ---------------------------------------------------------------------------

fn find_entry_at_timeline_frame(
    proj: &MltProject,
    pl_id: &str,
    target_f: u64,
) -> AppResult<(usize, usize, u64, u64, u64)> {
    let fps = proj.fps();
    let pl = proj
        .root
        .find_child_with_attr("playlist", "id", pl_id)
        .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
    let mut cursor_f = 0u64;
    let mut item_idx = 0usize;
    let mut last_entry: Option<(usize, usize, u64, u64, u64)> = None;

    for (raw_idx, node) in pl.children.iter().enumerate() {
        let XmlNode::Element(el) = node else {
            continue;
        };
        match el.name.as_str() {
            "blank" => {
                let len_f = el
                    .attr("length")
                    .map(|s| seconds_to_frames(crate::mlt::parse_xml_time(s, fps), fps))
                    .unwrap_or(0);
                cursor_f += len_f;
                item_idx += 1;
            }
            "entry" => {
                let (in_f, out_f) = proj.entry_frame_range(el);
                let dur_f = out_f.saturating_sub(in_f) + 1;
                let end_f = cursor_f + dur_f;
                last_entry = Some((item_idx, raw_idx, cursor_f, in_f, out_f));
                if target_f >= cursor_f && target_f < end_f {
                    return Ok((item_idx, raw_idx, cursor_f, in_f, out_f));
                }
                cursor_f = end_f;
                item_idx += 1;
            }
            _ => {}
        }
    }

    if let Some(last) = last_entry {
        if target_f == cursor_f {
            return Ok(last);
        }
    }
    Err(AppError::invalid_arg(format!(
        "Nenhum clipe encontrado em '{pl_id}' no instante frame {target_f} ({:.3}s).",
        frames_to_seconds(target_f, fps)
    )))
}

fn add_freeze_frame_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let at_s = parse_time_value(args.get("at_tc"), fps);
    let at_f = seconds_to_frames(at_s, fps);
    let duration_s = opt_f64(args, "duration_s", 2.0);
    if duration_s <= 0.01 {
        return Err(AppError::invalid_arg("duration_s deve ser maior que 0.01."));
    }
    let freeze_frames = seconds_to_frames(duration_s, fps).max(1);
    let mode = opt_str(args, "mode").unwrap_or("insert").to_lowercase();
    if !matches!(mode.as_str(), "insert" | "filter") {
        return Err(AppError::invalid_arg(format!(
            "mode inválido: '{mode}'. Use 'insert' ou 'filter'."
        )));
    }

    let (entry_idx, raw_idx, entry_start_f, in_f, out_f) =
        if let Some(idx) = args.get("entry_index").and_then(Value::as_u64) {
            let idx = idx as usize;
            let (raw_idx, el) = resolve_entry_element(proj, &pl_id, idx)?;
            let (inf, outf) = proj.entry_frame_range(el);
            let fp = capture_entry_fingerprint(proj, &pl_id, idx);
            let start_f = fp.map(|f| f.start_f).unwrap_or(0);
            (idx, raw_idx, start_f, inf, outf)
        } else {
            find_entry_at_timeline_frame(proj, &pl_id, at_f)?
        };

    let clip_dur_f = out_f.saturating_sub(in_f) + 1;
    let offset_f = at_f
        .saturating_sub(entry_start_f)
        .min(clip_dur_f.saturating_sub(1));
    let freeze_src_f = in_f.saturating_add(offset_f).min(out_f);

    if mode == "filter" {
        let freeze_after = opt_bool(args, "freeze_after", true);
        let freeze_before = opt_bool(args, "freeze_before", false);
        let mut params = Map::new();
        params.insert("frame".to_string(), json!(freeze_src_f));
        params.insert(
            "freeze_after".to_string(),
            json!(if freeze_after { 1 } else { 0 }),
        );
        params.insert(
            "freeze_before".to_string(),
            json!(if freeze_before { 1 } else { 0 }),
        );
        let filter_out_f = freeze_src_f.saturating_add(freeze_frames - 1).min(out_f);
        let (_, flt_id) = push_filter_to_target_frames(
            proj,
            &pl_id,
            Some(entry_idx),
            "freeze",
            &params,
            Some(freeze_src_f),
            Some(filter_out_f),
        )?;
        return Ok(json!({
            "status": "freeze_filter_added",
            "mode": "filter",
            "filter_id": flt_id,
            "track": pl_id,
            "entry_index": entry_idx,
            "freeze_source_frame": freeze_src_f,
            "at_tc": seconds_to_tc(frames_to_seconds(at_f, fps)),
            "duration_s": round3(frames_to_seconds(filter_out_f.saturating_sub(freeze_src_f) + 1, fps)),
        }));
    }

    // Mode "insert": capture linked audio entries before modifying playlist
    let linked = if let Some(fp) = capture_entry_fingerprint(proj, &pl_id, entry_idx) {
        find_linked_targets(proj, &pl_id, entry_idx, &fp, args)?
    } else {
        Vec::new()
    };

    let orig_entry = {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", &pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
        match pl.children.get(raw_idx).cloned() {
            Some(XmlNode::Element(el)) if el.name == "entry" => el,
            _ => return Err(AppError::xml("Clipe alvo inválido na playlist.")),
        }
    };
    let orig_pid = orig_entry.attr("producer").unwrap_or("").to_string();

    // Create a dedicated producer clone with sufficient length & eof=pause so long freezes near EOF never truncate
    let freeze_pid = proj.next_producer_id("freeze");
    let needed_len = freeze_src_f.saturating_add(freeze_frames).max(freeze_frames);
    let mut freeze_prod = proj
        .find_producer(&orig_pid)
        .cloned()
        .ok_or_else(|| AppError::not_found(format!("Producer '{orig_pid}' não encontrado.")))?;
    freeze_prod.set_attr("id", freeze_pid.clone());
    freeze_prod.set_attr("in", "0");
    freeze_prod.set_attr("out", needed_len.saturating_sub(1).to_string());
    freeze_prod.set_prop("length", needed_len.to_string());
    freeze_prod.set_prop("eof", "pause");
    let base_name = freeze_prod
        .get_prop("kdenlive:clipname")
        .unwrap_or_else(|| orig_pid.clone());
    freeze_prod.set_prop("kdenlive:clipname", format!("{base_name} (freeze)"));
    proj.insert_producer(freeze_prod);
    proj.append_to_main_bin(&freeze_pid, &needed_len.saturating_sub(1).to_string());

    // Build frozen entry with freeze filter pinned to `freeze_src_f`
    let flt_id = format!("filter_{}", &Uuid::new_v4().simple().to_string()[..8]);
    let mut freeze_flt = XmlElement::with_attrs("filter", vec![("id", flt_id.clone())]);
    freeze_flt.set_prop("mlt_service", "freeze");
    freeze_flt.set_prop("frame", freeze_src_f.to_string());
    freeze_flt.set_prop("freeze_after", "0");
    freeze_flt.set_prop("freeze_before", "0");

    let mut frozen_entry = XmlElement::with_attrs(
        "entry",
        vec![
            ("producer", freeze_pid.clone()),
            ("in", "0".to_string()),
            ("out", freeze_frames.saturating_sub(1).to_string()),
        ],
    );
    // Preserve non-freeze filters from original clip on the frozen segment
    for child in orig_entry.child_elements().filter(|e| e.name == "filter") {
        if child.get_prop("mlt_service").as_deref() != Some("freeze") {
            frozen_entry.push_child(child.clone());
        }
    }
    frozen_entry.push_child(freeze_flt);

    let mut replacement: Vec<XmlNode> = Vec::with_capacity(3);
    if freeze_src_f > in_f {
        let mut before = orig_entry.clone();
        before.set_attr("in", in_f.to_string());
        before.set_attr("out", (freeze_src_f - 1).to_string());
        replacement.push(XmlNode::Element(before));
    }
    let frozen_entry_index = entry_idx + replacement.len();
    replacement.push(XmlNode::Element(frozen_entry));
    if freeze_src_f <= out_f {
        let mut after = orig_entry;
        after.set_attr("in", freeze_src_f.to_string());
        after.set_attr("out", out_f.to_string());
        replacement.push(XmlNode::Element(after));
    }

    {
        let pl = proj.playlist_mut(&pl_id)?;
        pl.children.splice(raw_idx..=raw_idx, replacement);
    }

    // Sync linked audio tracks by splitting and inserting a matching silence <blank>
    let mut linked_synced = Vec::new();
    for (l_pl, l_idx) in linked {
        if let Ok((l_raw, l_orig_ref)) = resolve_entry_element(proj, &l_pl, l_idx) {
            let l_orig = l_orig_ref.clone();
            let (l_in, l_out) = proj.entry_frame_range(&l_orig);
            let l_split = l_in.saturating_add(offset_f).min(l_out);
            let mut l_rep: Vec<XmlNode> = Vec::with_capacity(3);
            if l_split > l_in {
                let mut lb = l_orig.clone();
                lb.set_attr("in", l_in.to_string());
                lb.set_attr("out", (l_split - 1).to_string());
                l_rep.push(XmlNode::Element(lb));
            }
            l_rep.push(XmlNode::Element(XmlElement::with_attrs(
                "blank",
                vec![("length", freeze_frames.to_string())],
            )));
            if l_split <= l_out {
                let mut la = l_orig;
                la.set_attr("in", l_split.to_string());
                la.set_attr("out", l_out.to_string());
                l_rep.push(XmlNode::Element(la));
            }
            if let Ok(pl_mut) = proj.playlist_mut(&l_pl) {
                pl_mut.children.splice(l_raw..=l_raw, l_rep);
                linked_synced.push(json!({
                    "track": l_pl,
                    "entry_index": l_idx,
                    "silence_gap_frames": freeze_frames,
                }));
            }
        }
    }

    Ok(json!({
        "status": "freeze_frame_inserted",
        "mode": "insert",
        "track": pl_id,
        "producer_id": freeze_pid,
        "filter_id": flt_id,
        "frozen_entry_index": frozen_entry_index,
        "freeze_source_frame": freeze_src_f,
        "freeze_frames": freeze_frames,
        "duration_s": round3(frames_to_seconds(freeze_frames, fps)),
        "at_tc": seconds_to_tc(frames_to_seconds(entry_start_f + offset_f, fps)),
        "linked_audio_synced": linked_synced,
    }))
}

// ---------------------------------------------------------------------------
// 3. kdenlive_add_lottie_animation (native MLT glaxnimate RGBA producer)
// ---------------------------------------------------------------------------

fn add_lottie_animation_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let lottie_input = req_str(args, "lottie_path")?;
    let resolved_path = {
        let direct = PathBuf::from(lottie_input);
        if direct.is_file() {
            direct
        } else {
            resolve_asset_across_libraries(
                "lottie",
                lottie_input,
                &["json", "lottie", "rawr"],
                opt_str(args, "assets_dir"),
            )?
        }
    };
    let norm_lottie = norm_path(&resolved_path);

    let track = opt_str(args, "track").unwrap_or("V2");
    let base_track = opt_str(args, "base_track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let base_pl_id = proj.resolve_track_id(base_track)?;

    let duration_s = opt_f64(args, "duration_s", 5.0).max(0.04);
    let pos_s = args
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), fps));
    let loop_anim = opt_bool(args, "loop", false);
    let blend_mode = opt_str(args, "blend_mode").unwrap_or("normal");
    let compositing = parse_blend_mode(blend_mode);
    let background = opt_str(args, "background").unwrap_or("#00000000");

    let frame_count = seconds_to_frames(duration_s, fps).max(1);
    let out_f = frame_count.saturating_sub(1).to_string();
    let pid = proj.next_producer_id("lottie");
    let clipname = resolved_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("lottie")
        .to_string();

    let mut prod = XmlElement::with_attrs(
        "producer",
        vec![
            ("id", pid.clone()),
            ("in", "0".to_string()),
            ("out", out_f.clone()),
        ],
    );
    prod.set_prop("length", frame_count.to_string());
    prod.set_prop("eof", if loop_anim { "loop" } else { "pause" });
    prod.set_prop("resource", norm_lottie.clone());
    prod.set_prop("mlt_service", "glaxnimate");
    prod.set_prop("background", background);
    prod.set_prop("kdenlive:clipname", clipname);

    proj.insert_producer(prod);
    proj.append_to_main_bin(&pid, &out_f);

    let (entry_idx, in_str, out_str, actual_start_s, position_adjusted) =
        append_clip_entry(proj, &pl_id, &pid, 0.0, duration_s, pos_s)?;

    let (a_idx, b_idx) = proj.set_track_blend_mode(&pl_id, Some(&base_pl_id), compositing)?;

    // Optional spatial transform / opacity via qtblend filter on entry
    let has_transform = args.get("x").is_some()
        || args.get("y").is_some()
        || args.get("width").is_some()
        || args.get("height").is_some()
        || args.get("scale").is_some()
        || args.get("opacity").is_some();

    let mut transform_filter_id: Option<String> = None;
    let mut rect_applied: Option<String> = None;
    if has_transform {
        let cw = proj.width();
        let ch = proj.height();
        let scale = opt_f64(args, "scale", 1.0).clamp(0.02, 10.0);
        let opacity = opt_f64(args, "opacity", 1.0).clamp(0.0, 1.0);
        let raw_w = args.get("width").and_then(Value::as_f64);
        let raw_h = args.get("height").and_then(Value::as_f64);
        let raw_x = args.get("x").and_then(Value::as_f64);
        let raw_y = args.get("y").and_then(Value::as_f64);

        let w_px = match raw_w {
            Some(v) if v <= 1.0 && v > 0.0 => (v * cw as f64).round() as i64,
            Some(v) => v.round() as i64,
            None => (cw as f64 * scale).round() as i64,
        }
        .max(1);
        let h_px = match raw_h {
            Some(v) if v <= 1.0 && v > 0.0 => (v * ch as f64).round() as i64,
            Some(v) => v.round() as i64,
            None => (ch as f64 * scale).round() as i64,
        }
        .max(1);
        let x_px = match raw_x {
            Some(v) if (-1.0..=1.0).contains(&v) && raw_x.is_some() && args.get("normalized").and_then(Value::as_bool).unwrap_or(v.abs() <= 1.0 && v != 0.0) => {
                (v * cw as f64).round() as i64
            }
            Some(v) => v.round() as i64,
            None => (cw as i64 - w_px) / 2,
        };
        let y_px = match raw_y {
            Some(v) if (-1.0..=1.0).contains(&v) && args.get("normalized").and_then(Value::as_bool).unwrap_or(v.abs() <= 1.0 && v != 0.0) => {
                (v * ch as f64).round() as i64
            }
            Some(v) => v.round() as i64,
            None => (ch as i64 - h_px) / 2,
        };

        let rect = format!("{x_px} {y_px} {w_px} {h_px} {opacity:.3}");
        let mut params = Map::new();
        params.insert("rect".to_string(), json!(rect));
        params.insert("compositing".to_string(), json!(0));
        params.insert("distort".to_string(), json!(0));
        params.insert("rotate_center".to_string(), json!(1));
        let (_, flt_id) = push_filter_to_target(
            proj,
            &pl_id,
            Some(entry_idx),
            "qtblend",
            &params,
            None,
            None,
        )?;
        transform_filter_id = Some(flt_id);
        rect_applied = Some(rect);
    }

    Ok(json!({
        "status": "lottie_animation_added",
        "producer_id": pid,
        "mlt_service": "glaxnimate",
        "lottie_path": norm_lottie,
        "track": pl_id,
        "base_track": base_pl_id,
        "a_track": a_idx,
        "b_track": b_idx,
        "blend_mode": blend_mode,
        "compositing": compositing,
        "entry_index": entry_idx,
        "in": in_str,
        "out": out_str,
        "actual_start_s": round3(actual_start_s),
        "position_adjusted": position_adjusted,
        "duration_s": round3(duration_s),
        "loop": loop_anim,
        "transform_filter_id": transform_filter_id,
        "rect": rect_applied,
    }))
}

// ---------------------------------------------------------------------------
// 4. kdenlive_censor_region (obscure | pixelize | spot_remover | delogo)
// ---------------------------------------------------------------------------

fn censor_region_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let cw = proj.width();
    let ch = proj.height();
    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let mode = opt_str(args, "mode").unwrap_or("obscure").to_lowercase();
    if !matches!(
        mode.as_str(),
        "obscure" | "pixelize" | "spot_remover" | "delogo"
    ) {
        return Err(AppError::invalid_arg(format!(
            "mode inválido para censura: '{mode}'."
        ))
        .with_hint("Use 'obscure', 'pixelize', 'spot_remover' ou 'delogo'."));
    }

    let strength = opt_f64(args, "strength", 0.5).clamp(0.05, 1.0);
    let (in_s, out_s) = parse_optional_tc_range_local(args, fps)?;
    let in_f = in_s.map(|s| seconds_to_frames(s, fps));
    let out_f = out_s.map(|s| exclusive_end_to_inclusive_out(in_f.unwrap_or(0), s, fps));

    // Base frame offset when targeting a specific clip entry
    let base_f = if let Some(idx) = entry_idx_opt {
        let (_, el) = resolve_entry_element(proj, &pl_id, idx)?;
        proj.entry_frame_range(el).0
    } else {
        0
    };

    // Parse optional keyframes: [{time_tc, x, y, width, height}]
    let mut kfs: Vec<(u64, i64, i64, i64, i64)> = Vec::new();
    if let Some(arr) = args.get("keyframes").and_then(Value::as_array) {
        for (i, item) in arr.iter().enumerate() {
            let t_s = parse_time_value(item.get("time_tc"), fps);
            let f = base_f.saturating_add(seconds_to_frames(t_s, fps));
            let kx = item.get("x").and_then(Value::as_f64).ok_or_else(|| {
                AppError::invalid_arg(format!("keyframes[{i}] sem campo numérico 'x'."))
            })?;
            let ky = item.get("y").and_then(Value::as_f64).ok_or_else(|| {
                AppError::invalid_arg(format!("keyframes[{i}] sem campo numérico 'y'."))
            })?;
            let kw = item.get("width").and_then(Value::as_f64).ok_or_else(|| {
                AppError::invalid_arg(format!("keyframes[{i}] sem campo numérico 'width'."))
            })?;
            let kh = item.get("height").and_then(Value::as_f64).ok_or_else(|| {
                AppError::invalid_arg(format!("keyframes[{i}] sem campo numérico 'height'."))
            })?;
            let is_norm = infer_normalized(args, kx, ky, kw, kh);
            let px = coord_to_px(kx, cw, is_norm).clamp(0, cw as i64 - 2);
            let py = coord_to_px(ky, ch, is_norm).clamp(0, ch as i64 - 2);
            let pw = coord_to_px(kw, cw, is_norm).clamp(2, cw as i64 - px);
            let ph = coord_to_px(kh, ch, is_norm).clamp(2, ch as i64 - py);
            kfs.push((f, px, py, pw, ph));
        }
        kfs.sort_by_key(|k| k.0);
    }

    let (px, py, pw, ph) = if let Some(&(_, fx, fy, fw, fh)) = kfs.first() {
        (fx, fy, fw, fh)
    } else {
        let rx = args.get("x").and_then(Value::as_f64).ok_or_else(|| {
            AppError::invalid_arg("Informe 'x', 'y', 'width', 'height' ou 'keyframes'.")
        })?;
        let ry = args
            .get("y")
            .and_then(Value::as_f64)
            .ok_or_else(|| AppError::invalid_arg("Parâmetro numérico obrigatório ausente: 'y'."))?;
        let rw = args.get("width").and_then(Value::as_f64).ok_or_else(|| {
            AppError::invalid_arg("Parâmetro numérico obrigatório ausente: 'width'.")
        })?;
        let rh = args.get("height").and_then(Value::as_f64).ok_or_else(|| {
            AppError::invalid_arg("Parâmetro numérico obrigatório ausente: 'height'.")
        })?;
        if rw <= 0.0 || rh <= 0.0 {
            return Err(AppError::invalid_arg(
                "width e height devem ser maiores que 0.",
            ));
        }
        let is_norm = infer_normalized(args, rx, ry, rw, rh);
        let px = coord_to_px(rx, cw, is_norm).clamp(0, cw as i64 - 2);
        let py = coord_to_px(ry, ch, is_norm).clamp(0, ch as i64 - 2);
        let pw = coord_to_px(rw, cw, is_norm).clamp(2, cw as i64 - px);
        let ph = coord_to_px(rh, ch, is_norm).clamp(2, ch as i64 - py);
        (px, py, pw, ph)
    };

    let mut applied = Vec::new();
    match mode.as_str() {
        "obscure" => {
            // MLT obscure format: X/Y:WxH:PWxPY
            let block = ((strength * 36.0).round() as i64).clamp(6, 48);
            let start_str = format!("{px}/{py}:{pw}x{ph}:{block}x{block}");
            let end_str = if let Some(&(_, ex, ey, ew, eh)) = kfs.last() {
                format!("{ex}/{ey}:{ew}x{eh}:{block}x{block}")
            } else {
                start_str.clone()
            };
            let mut params = Map::new();
            params.insert("start".to_string(), json!(start_str));
            params.insert("end".to_string(), json!(end_str));
            let (_, fid) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "obscure",
                &params,
                in_f,
                out_f,
            )?;
            applied.push(json!({ "filter_id": fid, "mlt_service": "obscure", "params": params }));
        }
        "spot_remover" => {
            let rect_val = if kfs.len() >= 2 {
                kfs.iter()
                    .map(|(f, x, y, w, h)| format!("{f}={x} {y} {w} {h}"))
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                format!("{px} {py} {pw} {ph}")
            };
            let mut params = Map::new();
            params.insert("rect".to_string(), json!(rect_val));
            let (_, fid) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "spot_remover",
                &params,
                in_f,
                out_f,
            )?;
            applied.push(
                json!({ "filter_id": fid, "mlt_service": "spot_remover", "params": params }),
            );
        }
        "delogo" => {
            // FFmpeg delogo requires 1px interior margin from frame edges
            let dx = px.clamp(1, (cw as i64 - 3).max(1));
            let dy = py.clamp(1, (ch as i64 - 3).max(1));
            let dw = pw.clamp(2, (cw as i64 - 1 - dx).max(2));
            let dh = ph.clamp(2, (ch as i64 - 1 - dy).max(2));
            let mut params = Map::new();
            params.insert("av.x".to_string(), json!(dx));
            params.insert("av.y".to_string(), json!(dy));
            params.insert("av.w".to_string(), json!(dw));
            params.insert("av.h".to_string(), json!(dh));
            params.insert("av.show".to_string(), json!(0));
            let (_, fid) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "avfilter.delogo",
                &params,
                in_f,
                out_f,
            )?;
            applied.push(
                json!({ "filter_id": fid, "mlt_service": "avfilter.delogo", "params": params }),
            );
        }
        "pixelize" => {
            // Region-masked pixelization: mask_start(frei0r.alphaspot) -> avfilter.pixelize -> mask_apply
            let block = ((strength * 44.0).round() as i64).clamp(6, 64);
            let mut ms_params = Map::new();
            ms_params.insert("filter".to_string(), json!("frei0r.alphaspot"));
            ms_params.insert("filter.0".to_string(), json!("0")); // Rectangle
            if kfs.len() >= 2 {
                let cx_expr = kfs
                    .iter()
                    .map(|(f, x, _, w, _)| {
                        let cx = ((*x as f64 + *w as f64 * 0.5) / cw as f64).clamp(0.0, 1.0);
                        format!("{f}={cx:.4}")
                    })
                    .collect::<Vec<_>>()
                    .join(";");
                let cy_expr = kfs
                    .iter()
                    .map(|(f, _, y, _, h)| {
                        let cy = ((*y as f64 + *h as f64 * 0.5) / ch as f64).clamp(0.0, 1.0);
                        format!("{f}={cy:.4}")
                    })
                    .collect::<Vec<_>>()
                    .join(";");
                let sx_expr = kfs
                    .iter()
                    .map(|(f, _, _, w, _)| {
                        let sx = ((*w as f64 * 0.5) / cw as f64).clamp(0.005, 0.5);
                        format!("{f}={sx:.4}")
                    })
                    .collect::<Vec<_>>()
                    .join(";");
                let sy_expr = kfs
                    .iter()
                    .map(|(f, _, _, _, h)| {
                        let sy = ((*h as f64 * 0.5) / ch as f64).clamp(0.005, 0.5);
                        format!("{f}={sy:.4}")
                    })
                    .collect::<Vec<_>>()
                    .join(";");
                ms_params.insert("filter.1".to_string(), json!(cx_expr));
                ms_params.insert("filter.2".to_string(), json!(cy_expr));
                ms_params.insert("filter.3".to_string(), json!(sx_expr));
                ms_params.insert("filter.4".to_string(), json!(sy_expr));
            } else {
                let cx = ((px as f64 + pw as f64 * 0.5) / cw as f64).clamp(0.0, 1.0);
                let cy = ((py as f64 + ph as f64 * 0.5) / ch as f64).clamp(0.0, 1.0);
                let sx = ((pw as f64 * 0.5) / cw as f64).clamp(0.005, 0.5);
                let sy = ((ph as f64 * 0.5) / ch as f64).clamp(0.005, 0.5);
                ms_params.insert("filter.1".to_string(), json!(format!("{cx:.4}")));
                ms_params.insert("filter.2".to_string(), json!(format!("{cy:.4}")));
                ms_params.insert("filter.3".to_string(), json!(format!("{sx:.4}")));
                ms_params.insert("filter.4".to_string(), json!(format!("{sy:.4}")));
            }
            ms_params.insert("filter.6".to_string(), json!("0")); // hard edge
            ms_params.insert("filter.9".to_string(), json!("0")); // write on clear
            let (_, ms_id) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "mask_start",
                &ms_params,
                in_f,
                out_f,
            )?;
            applied.push(
                json!({ "filter_id": ms_id, "mlt_service": "mask_start", "params": ms_params }),
            );

            let mut px_params = Map::new();
            px_params.insert("av.width".to_string(), json!(block));
            px_params.insert("av.height".to_string(), json!(block));
            px_params.insert("av.mode".to_string(), json!("avg"));
            let (_, px_id) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "avfilter.pixelize",
                &px_params,
                in_f,
                out_f,
            )?;
            applied.push(json!({ "filter_id": px_id, "mlt_service": "avfilter.pixelize", "params": px_params }));

            let mut ma_params = Map::new();
            ma_params.insert("transition".to_string(), json!("qtblend"));
            ma_params.insert("mlt_image_format".to_string(), json!("rgba"));
            let (_, ma_id) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "mask_apply",
                &ma_params,
                in_f,
                out_f,
            )?;
            applied.push(
                json!({ "filter_id": ma_id, "mlt_service": "mask_apply", "params": ma_params }),
            );
        }
        _ => unreachable!(),
    }

    Ok(json!({
        "status": "censor_region_applied",
        "mode": mode,
        "track": pl_id,
        "entry_index": entry_idx_opt,
        "region_px": { "x": px, "y": py, "width": pw, "height": ph },
        "keyframes_count": kfs.len(),
        "strength": strength,
        "filters_applied": applied,
    }))
}

// ---------------------------------------------------------------------------
// 5. kdenlive_color_grade (lift_gamma_gain, colortemperature, eq, vibrance, hslprimaries, curves)
// ---------------------------------------------------------------------------

struct GradeParams {
    lift: Option<[f64; 3]>,
    gamma: Option<[f64; 3]>,
    gain: Option<[f64; 3]>,
    temperature_k: Option<f64>,
    exposure: Option<f64>,
    contrast: Option<f64>,
    saturation: Option<f64>,
    eq_gamma: Option<f64>,
    vibrance: Option<f64>,
    shadows: Option<f64>,
    highlights: Option<f64>,
}

fn color_grade_preset(name: &str) -> AppResult<GradeParams> {
    let mut g = GradeParams {
        lift: None,
        gamma: None,
        gain: None,
        temperature_k: None,
        exposure: None,
        contrast: None,
        saturation: None,
        eq_gamma: None,
        vibrance: None,
        shadows: None,
        highlights: None,
    };
    match name {
        "neutral" => {}
        "cinematic_warm" => {
            g.lift = Some([0.0, 0.01, 0.025]);
            g.gamma = Some([1.02, 1.0, 0.97]);
            g.gain = Some([1.06, 1.02, 0.94]);
            g.temperature_k = Some(5900.0);
            g.contrast = Some(1.08);
            g.vibrance = Some(0.12);
            g.shadows = Some(-0.04);
            g.highlights = Some(0.03);
        }
        "teal_orange" => {
            g.lift = Some([0.0, 0.025, 0.055]);
            g.gamma = Some([1.03, 1.0, 0.96]);
            g.gain = Some([1.10, 1.03, 0.90]);
            g.contrast = Some(1.10);
            g.vibrance = Some(0.18);
        }
        "film_matte" => {
            g.lift = Some([0.045, 0.045, 0.05]);
            g.gamma = Some([1.02, 1.01, 0.98]);
            g.gain = Some([0.96, 0.95, 0.92]);
            g.temperature_k = Some(6100.0);
            g.saturation = Some(0.90);
            g.shadows = Some(0.05);
            g.highlights = Some(-0.04);
        }
        "vibrant_youtube" => {
            g.contrast = Some(1.07);
            g.saturation = Some(1.08);
            g.vibrance = Some(0.16);
            g.highlights = Some(0.03);
        }
        "moody_dark" => {
            g.lift = Some([0.0, 0.01, 0.02]);
            g.gamma = Some([0.92, 0.94, 0.98]);
            g.gain = Some([0.96, 0.98, 1.02]);
            g.temperature_k = Some(7200.0);
            g.exposure = Some(-0.05);
            g.contrast = Some(1.14);
            g.saturation = Some(0.84);
        }
        "clean_commercial" => {
            g.gamma = Some([1.03, 1.03, 1.03]);
            g.contrast = Some(1.05);
            g.vibrance = Some(0.10);
        }
        "bw_high_contrast" => {
            g.contrast = Some(1.25);
            g.saturation = Some(0.0);
            g.shadows = Some(-0.06);
            g.highlights = Some(0.06);
        }
        other => {
            return Err(AppError::invalid_arg(format!(
                "Preset de cor desconhecido: '{other}'."
            ))
            .with_hint("Use 'neutral', 'cinematic_warm', 'teal_orange', 'film_matte', 'vibrant_youtube', 'moody_dark', 'clean_commercial' ou 'bw_high_contrast'."))
        }
    }
    Ok(g)
}

fn color_grade_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let (in_s, out_s) = parse_optional_tc_range_local(args, fps)?;
    let in_f = in_s.map(|s| seconds_to_frames(s, fps));
    let out_f = out_s.map(|s| exclusive_end_to_inclusive_out(in_f.unwrap_or(0), s, fps));

    let preset_name = opt_str(args, "preset").map(|s| s.to_lowercase());
    let mut grade = if let Some(ref p) = preset_name {
        color_grade_preset(p)?
    } else {
        color_grade_preset("neutral")?
    };

    if let Some(v) = parse_rgb_triplet(args, "lift")? {
        grade.lift = Some(v);
    }
    if let Some(v) = parse_rgb_triplet(args, "gamma")? {
        grade.gamma = Some(v);
    }
    if let Some(v) = parse_rgb_triplet(args, "gain")? {
        grade.gain = Some(v);
    }
    if let Some(t) = args.get("temperature_k").and_then(Value::as_f64) {
        grade.temperature_k = Some(t.clamp(1000.0, 40000.0));
    }
    if let Some(e) = args.get("exposure").and_then(Value::as_f64) {
        grade.exposure = Some(e.clamp(-1.0, 1.0));
    }
    if let Some(c) = args.get("contrast").and_then(Value::as_f64) {
        grade.contrast = Some(c.clamp(0.0, 3.0));
    }
    if let Some(s) = args.get("saturation").and_then(Value::as_f64) {
        grade.saturation = Some(s.clamp(0.0, 3.0));
    }
    if let Some(v) = args.get("vibrance").and_then(Value::as_f64) {
        grade.vibrance = Some(v.clamp(-2.0, 2.0));
    }
    if let Some(sh) = args.get("shadows").and_then(Value::as_f64) {
        grade.shadows = Some(sh.clamp(-0.5, 0.5));
    }
    if let Some(hi) = args.get("highlights").and_then(Value::as_f64) {
        grade.highlights = Some(hi.clamp(-0.5, 0.5));
    }

    let hsl_obj = args.get("hsl_primaries").and_then(Value::as_object);
    let mut applied = Vec::new();

    // 1. lift_gamma_gain
    if grade.lift.is_some() || grade.gamma.is_some() || grade.gain.is_some() {
        let lift = grade.lift.unwrap_or([0.0, 0.0, 0.0]);
        let gamma = grade.gamma.unwrap_or([1.0, 1.0, 1.0]);
        let gain = grade.gain.unwrap_or([1.0, 1.0, 1.0]);
        let mut params = Map::new();
        params.insert("lift_r".to_string(), json!(round3(lift[0].max(0.0))));
        params.insert("lift_g".to_string(), json!(round3(lift[1].max(0.0))));
        params.insert("lift_b".to_string(), json!(round3(lift[2].max(0.0))));
        params.insert("gamma_r".to_string(), json!(round3(gamma[0].max(0.05))));
        params.insert("gamma_g".to_string(), json!(round3(gamma[1].max(0.05))));
        params.insert("gamma_b".to_string(), json!(round3(gamma[2].max(0.05))));
        params.insert("gain_r".to_string(), json!(round3(gain[0].max(0.0))));
        params.insert("gain_g".to_string(), json!(round3(gain[1].max(0.0))));
        params.insert("gain_b".to_string(), json!(round3(gain[2].max(0.0))));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "lift_gamma_gain",
            &params,
            in_f,
            out_f,
        )?;
        applied.push(
            json!({ "filter_id": fid, "mlt_service": "lift_gamma_gain", "params": params }),
        );
    }

    // 2. avfilter.colortemperature
    if let Some(temp_k) = grade.temperature_k {
        if (temp_k - 6500.0).abs() > 1.0 {
            let mut params = Map::new();
            params.insert("av.temperature".to_string(), json!(temp_k.round()));
            params.insert("av.mix".to_string(), json!(1.0));
            params.insert("av.pl".to_string(), json!(0.2));
            let (_, fid) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "avfilter.colortemperature",
                &params,
                in_f,
                out_f,
            )?;
            applied.push(json!({ "filter_id": fid, "mlt_service": "avfilter.colortemperature", "params": params }));
        }
    }

    // 3. avfilter.eq (exposure -> brightness, contrast, saturation, gamma)
    if grade.exposure.is_some()
        || grade.contrast.is_some()
        || grade.saturation.is_some()
        || grade.eq_gamma.is_some()
    {
        let mut params = Map::new();
        params.insert(
            "av.brightness".to_string(),
            json!(format!("{:.4}", grade.exposure.unwrap_or(0.0))),
        );
        params.insert(
            "av.contrast".to_string(),
            json!(format!("{:.4}", grade.contrast.unwrap_or(1.0))),
        );
        params.insert(
            "av.saturation".to_string(),
            json!(format!("{:.4}", grade.saturation.unwrap_or(1.0))),
        );
        params.insert(
            "av.gamma".to_string(),
            json!(format!("{:.4}", grade.eq_gamma.unwrap_or(1.0))),
        );
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.eq",
            &params,
            in_f,
            out_f,
        )?;
        applied.push(json!({ "filter_id": fid, "mlt_service": "avfilter.eq", "params": params }));
    }

    // 4. avfilter.vibrance
    if let Some(vib) = grade.vibrance {
        if vib.abs() > 1e-4 {
            let mut params = Map::new();
            params.insert("av.intensity".to_string(), json!(round3(vib)));
            let (_, fid) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "avfilter.vibrance",
                &params,
                in_f,
                out_f,
            )?;
            applied.push(
                json!({ "filter_id": fid, "mlt_service": "avfilter.vibrance", "params": params }),
            );
        }
    }

    // 5. avfilter.curves (shadows / highlights tone curve)
    if grade.shadows.is_some() || grade.highlights.is_some() {
        let sh = (0.25 + grade.shadows.unwrap_or(0.0) * 0.4).clamp(0.02, 0.48);
        let hi = (0.75 + grade.highlights.unwrap_or(0.0) * 0.4).clamp(0.52, 0.98);
        let master = format!("0/0 0.25/{sh:.3} 0.75/{hi:.3} 1/1");
        let mut params = Map::new();
        params.insert("av.master".to_string(), json!(master));
        params.insert("av.interp".to_string(), json!("pchip"));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.curves",
            &params,
            in_f,
            out_f,
        )?;
        applied
            .push(json!({ "filter_id": fid, "mlt_service": "avfilter.curves", "params": params }));
    }

    // 6. hslprimaries (optional selective 6-vector HSL)
    if let Some(hsl) = hsl_obj {
        let mut params = Map::new();
        for color in ["red", "yellow", "green", "cyan", "blue", "magenta"] {
            if let Some(c_obj) = hsl.get(color).and_then(Value::as_object) {
                if let Some(h) = c_obj.get("hue").and_then(Value::as_f64) {
                    params.insert(
                        format!("h_shift_{color}"),
                        json!(round3(h.rem_euclid(360.0))),
                    );
                }
                if let Some(s) = c_obj.get("saturation").and_then(Value::as_f64) {
                    params.insert(
                        format!("s_scale_{color}"),
                        json!(round3(s.clamp(0.0, 500.0))),
                    );
                }
                if let Some(l) = c_obj.get("lightness").and_then(Value::as_f64) {
                    params.insert(
                        format!("l_scale_{color}"),
                        json!(round3(l.clamp(0.0, 500.0))),
                    );
                }
            }
        }
        if let Some(ov) = hsl.get("overlap").and_then(Value::as_f64) {
            params.insert("overlap".to_string(), json!(round3(ov.clamp(0.0, 100.0))));
        }
        if !params.is_empty() {
            let (_, fid) = push_filter_to_target_frames(
                proj,
                &pl_id,
                entry_idx_opt,
                "hslprimaries",
                &params,
                in_f,
                out_f,
            )?;
            applied.push(
                json!({ "filter_id": fid, "mlt_service": "hslprimaries", "params": params }),
            );
        }
    }

    if applied.is_empty() {
        return Err(AppError::invalid_arg(
            "Nenhum ajuste de cor especificado. Informe 'preset' ou parâmetros (lift, gamma, gain, temperature_k, exposure, contrast, saturation, vibrance, shadows, highlights, hsl_primaries).",
        ));
    }

    Ok(json!({
        "status": "color_grade_applied",
        "preset": preset_name,
        "track": pl_id,
        "entry_index": entry_idx_opt,
        "filters_count": applied.len(),
        "filters_applied": applied,
    }))
}

// ---------------------------------------------------------------------------
// 6. kdenlive_enhance_voice (modular voice cleanup & broadcast chain)
// ---------------------------------------------------------------------------

struct VoiceChainConfig {
    highpass_hz: f64,
    denoise_nr: f64,
    denoise_nf: f64,
    enable_gate: bool,
    gate_thresh_db: f64,
    gate_ratio: f64,
    comp_thresh_db: f64,
    comp_ratio: f64,
    comp_attack_ms: f64,
    comp_release_ms: f64,
    comp_makeup: f64,
    deesser_amount: f64,
    dialogue_enhance: f64,
    limiter_db: f64,
}

fn voice_preset_config(preset: &str) -> AppResult<VoiceChainConfig> {
    Ok(match preset {
        "podcast" => VoiceChainConfig {
            highpass_hz: 80.0,
            denoise_nr: 10.0,
            denoise_nf: -48.0,
            enable_gate: true,
            gate_thresh_db: -42.0,
            gate_ratio: 2.5,
            comp_thresh_db: -18.0,
            comp_ratio: 3.5,
            comp_attack_ms: 10.0,
            comp_release_ms: 150.0,
            comp_makeup: 1.8,
            deesser_amount: 0.35,
            dialogue_enhance: 0.0,
            limiter_db: -1.0,
        },
        "youtube_crispy" => VoiceChainConfig {
            highpass_hz: 85.0,
            denoise_nr: 8.0,
            denoise_nf: -50.0,
            enable_gate: false,
            gate_thresh_db: -44.0,
            gate_ratio: 2.0,
            comp_thresh_db: -16.0,
            comp_ratio: 4.0,
            comp_attack_ms: 8.0,
            comp_release_ms: 120.0,
            comp_makeup: 2.0,
            deesser_amount: 0.40,
            dialogue_enhance: 1.2,
            limiter_db: -1.0,
        },
        "noisy_room" => VoiceChainConfig {
            highpass_hz: 100.0,
            denoise_nr: 18.0,
            denoise_nf: -40.0,
            enable_gate: true,
            gate_thresh_db: -36.0,
            gate_ratio: 4.0,
            comp_thresh_db: -20.0,
            comp_ratio: 3.5,
            comp_attack_ms: 10.0,
            comp_release_ms: 160.0,
            comp_makeup: 1.9,
            deesser_amount: 0.30,
            dialogue_enhance: 1.4,
            limiter_db: -1.5,
        },
        "broadcast_ebu" => VoiceChainConfig {
            highpass_hz: 80.0,
            denoise_nr: 6.0,
            denoise_nf: -52.0,
            enable_gate: false,
            gate_thresh_db: -46.0,
            gate_ratio: 2.0,
            comp_thresh_db: -22.0,
            comp_ratio: 2.5,
            comp_attack_ms: 15.0,
            comp_release_ms: 200.0,
            comp_makeup: 1.4,
            deesser_amount: 0.25,
            dialogue_enhance: 0.0,
            limiter_db: -1.0,
        },
        other => {
            return Err(AppError::invalid_arg(format!(
                "Preset de voz inválido: '{other}'."
            ))
            .with_hint("Use 'podcast', 'youtube_crispy', 'noisy_room' ou 'broadcast_ebu'."))
        }
    })
}

fn enhance_voice_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = opt_str(args, "track").unwrap_or("A1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let (in_s, out_s) = parse_optional_tc_range_local(args, fps)?;
    let in_f = in_s.map(|s| seconds_to_frames(s, fps));
    let out_f = out_s.map(|s| exclusive_end_to_inclusive_out(in_f.unwrap_or(0), s, fps));

    let preset = opt_str(args, "preset").unwrap_or("podcast").to_lowercase();
    let mut cfg = voice_preset_config(&preset)?;

    if let Some(v) = args.get("highpass_hz").and_then(Value::as_f64) {
        cfg.highpass_hz = v.clamp(0.0, 500.0);
    }
    if let Some(v) = args.get("denoise_nr").and_then(Value::as_f64) {
        cfg.denoise_nr = v.clamp(0.0, 97.0);
    }
    if let Some(v) = args.get("enable_gate").and_then(Value::as_bool) {
        cfg.enable_gate = v;
    }
    if let Some(v) = args.get("compressor_ratio").and_then(Value::as_f64) {
        cfg.comp_ratio = v.clamp(1.0, 20.0);
    }
    if let Some(v) = args.get("deesser_amount").and_then(Value::as_f64) {
        cfg.deesser_amount = v.clamp(0.0, 1.0);
    }
    if let Some(v) = args.get("dialogue_enhance").and_then(Value::as_f64) {
        cfg.dialogue_enhance = v.clamp(0.0, 3.0);
    }
    if let Some(v) = args.get("limiter_db").and_then(Value::as_f64) {
        cfg.limiter_db = v.clamp(-24.0, 0.0);
    }

    let mut applied = Vec::new();

    // 1. High-pass filter (removes rumble / mic plosives)
    if cfg.highpass_hz >= 20.0 {
        let mut p = Map::new();
        p.insert("av.f".to_string(), json!(cfg.highpass_hz.round()));
        p.insert("av.poles".to_string(), json!(2));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.highpass",
            &p,
            in_f,
            out_f,
        )?;
        applied.push(json!({ "filter_id": fid, "mlt_service": "avfilter.highpass", "params": p }));
    }

    // 2. FFT Denoise
    if cfg.denoise_nr >= 0.01 {
        let mut p = Map::new();
        p.insert("av.nr".to_string(), json!(round3(cfg.denoise_nr)));
        p.insert("av.nf".to_string(), json!(round3(cfg.denoise_nf)));
        p.insert("av.tn".to_string(), json!(1));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.afftdn",
            &p,
            in_f,
            out_f,
        )?;
        applied.push(json!({ "filter_id": fid, "mlt_service": "avfilter.afftdn", "params": p }));
    }

    // 3. Noise Gate
    if cfg.enable_gate {
        let mut p = Map::new();
        let thresh_lin = db_to_linear(cfg.gate_thresh_db).clamp(0.001, 1.0);
        p.insert("av.threshold".to_string(), json!(format!("{thresh_lin:.5}")));
        p.insert("av.ratio".to_string(), json!(round3(cfg.gate_ratio)));
        p.insert("av.attack".to_string(), json!(15.0));
        p.insert("av.release".to_string(), json!(180.0));
        p.insert("av.range".to_string(), json!(0.12));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.agate",
            &p,
            in_f,
            out_f,
        )?;
        applied.push(json!({ "filter_id": fid, "mlt_service": "avfilter.agate", "params": p }));
    }

    // 4. Dialogue enhance (optional)
    if cfg.dialogue_enhance > 0.01 {
        let mut p = Map::new();
        p.insert("av.original".to_string(), json!(1.0));
        p.insert("av.enhance".to_string(), json!(round3(cfg.dialogue_enhance)));
        p.insert("av.voice".to_string(), json!(2.0));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.dialoguenhance",
            &p,
            in_f,
            out_f,
        )?;
        applied.push(
            json!({ "filter_id": fid, "mlt_service": "avfilter.dialoguenhance", "params": p }),
        );
    }

    // 5. Compressor
    if cfg.comp_ratio > 1.01 {
        let mut p = Map::new();
        let thresh_lin = db_to_linear(cfg.comp_thresh_db).clamp(0.001, 1.0);
        p.insert("av.threshold".to_string(), json!(format!("{thresh_lin:.5}")));
        p.insert("av.ratio".to_string(), json!(round3(cfg.comp_ratio)));
        p.insert("av.attack".to_string(), json!(cfg.comp_attack_ms));
        p.insert("av.release".to_string(), json!(cfg.comp_release_ms));
        p.insert("av.makeup".to_string(), json!(round3(cfg.comp_makeup)));
        p.insert("av.knee".to_string(), json!(3.0));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.acompressor",
            &p,
            in_f,
            out_f,
        )?;
        applied
            .push(json!({ "filter_id": fid, "mlt_service": "avfilter.acompressor", "params": p }));
    }

    // 6. De-esser
    if cfg.deesser_amount > 0.01 {
        let mut p = Map::new();
        p.insert("av.i".to_string(), json!(round3(cfg.deesser_amount)));
        p.insert("av.m".to_string(), json!(0.5));
        p.insert("av.f".to_string(), json!(0.5));
        let (_, fid) = push_filter_to_target_frames(
            proj,
            &pl_id,
            entry_idx_opt,
            "avfilter.deesser",
            &p,
            in_f,
            out_f,
        )?;
        applied.push(json!({ "filter_id": fid, "mlt_service": "avfilter.deesser", "params": p }));
    }

    // 7. Brickwall Lookahead Limiter
    let limit_lin = db_to_linear(cfg.limiter_db).clamp(0.0625, 1.0);
    let mut lp = Map::new();
    lp.insert("av.limit".to_string(), json!(format!("{limit_lin:.4}")));
    lp.insert("av.attack".to_string(), json!(5.0));
    lp.insert("av.release".to_string(), json!(50.0));
    lp.insert("av.level".to_string(), json!("disabled"));
    let (_, lim_id) = push_filter_to_target_frames(
        proj,
        &pl_id,
        entry_idx_opt,
        "avfilter.alimiter",
        &lp,
        in_f,
        out_f,
    )?;
    applied.push(json!({ "filter_id": lim_id, "mlt_service": "avfilter.alimiter", "params": lp }));

    Ok(json!({
        "status": "voice_chain_applied",
        "preset": preset,
        "track": pl_id,
        "entry_index": entry_idx_opt,
        "filters_count": applied.len(),
        "filters_applied": applied,
    }))
}

// ---------------------------------------------------------------------------
// 7. kdenlive_add_audio_visualizer (audiowaveform | audiospectrum | audiolevelgraph)
// ---------------------------------------------------------------------------

fn add_audio_visualizer_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let (in_s, out_s) = parse_optional_tc_range_local(args, fps)?;
    let in_f = in_s.map(|s| seconds_to_frames(s, fps));
    let out_f = out_s.map(|s| exclusive_end_to_inclusive_out(in_f.unwrap_or(0), s, fps));

    let style = opt_str(args, "style").unwrap_or("waveform").to_lowercase();
    let service = match style.as_str() {
        "waveform" => "audiowaveform",
        "spectrum" => "audiospectrum",
        "levelgraph" => "audiolevelgraph",
        other => {
            return Err(AppError::invalid_arg(format!(
                "style inválido para visualizador de áudio: '{other}'."
            ))
            .with_hint("Use 'waveform', 'spectrum' ou 'levelgraph'."))
        }
    };

    let color = opt_str(args, "color").unwrap_or("#FF00E5FF");
    let color_end = opt_str(args, "color_end");
    let bgcolor = opt_str(args, "bgcolor").unwrap_or("#00000000");
    let rect = opt_str(args, "rect").unwrap_or("5% 78% 90% 18%");
    let thickness = args
        .get("thickness")
        .and_then(Value::as_u64)
        .map(|v| v.clamp(0, 20))
        .unwrap_or(3);
    let fill = opt_bool(args, "fill", false);
    let mirror = opt_bool(args, "mirror", false);
    let gorient = opt_str(args, "gorient").unwrap_or("vertical");

    let mut params = Map::new();
    params.insert("color.1".to_string(), json!(color));
    if let Some(c2) = color_end {
        params.insert("color.2".to_string(), json!(c2));
    }
    params.insert("bgcolor".to_string(), json!(bgcolor));
    params.insert("rect".to_string(), json!(rect));
    params.insert("thickness".to_string(), json!(thickness));
    params.insert("gorient".to_string(), json!(gorient));

    match service {
        "audiowaveform" => {
            params.insert("fill".to_string(), json!(if fill { 1 } else { 0 }));
            params.insert("show_channel".to_string(), json!(0));
        }
        "audiospectrum" => {
            let graph_type = opt_str(args, "graph_type").unwrap_or("bar");
            let bands = args
                .get("bands")
                .and_then(Value::as_u64)
                .map(|v| v.clamp(4, 256))
                .unwrap_or(31);
            params.insert("type".to_string(), json!(graph_type));
            params.insert("bands".to_string(), json!(bands));
            params.insert("fill".to_string(), json!(if fill { 1 } else { 0 }));
            params.insert("mirror".to_string(), json!(if mirror { 1 } else { 0 }));
            params.insert("frequency_low".to_string(), json!(60));
            params.insert("frequency_high".to_string(), json!(16000));
            params.insert("threshold".to_string(), json!(-35));
        }
        "audiolevelgraph" => {
            let graph_type = opt_str(args, "graph_type").unwrap_or("bar");
            params.insert("type".to_string(), json!(graph_type));
            params.insert("mirror".to_string(), json!(if mirror { 1 } else { 0 }));
            params.insert("channels".to_string(), json!(2));
            params.insert("segments".to_string(), json!(12));
        }
        _ => unreachable!(),
    }

    let (_, fid) = push_filter_to_target_frames(
        proj,
        &pl_id,
        entry_idx_opt,
        service,
        &params,
        in_f,
        out_f,
    )?;

    Ok(json!({
        "status": "audio_visualizer_added",
        "filter_id": fid,
        "style": style,
        "mlt_service": service,
        "track": pl_id,
        "entry_index": entry_idx_opt,
        "params": params,
    }))
}

// ---------------------------------------------------------------------------
// 8. kdenlive_smart_reframe (pillar_echo blur_bg OR qtblend crop_pan)
// ---------------------------------------------------------------------------

fn tracking_rect(
    args: &Value,
    fps: f64,
    base: u64,
    w: f64,
    h: f64,
    scale: f64,
    aspect: f64,
) -> AppResult<String> {
    let err = || {
        AppError::invalid_arg(
            "Informe uma única trajetória não vazia, tempo >= 0 e x, y, smoothing em 0..1.",
        )
    };
    let data: Value = match (args.get("keyframes_xy"), args.get("tracking_json_path")) {
        (Some(v), None) => v.clone(),
        (None, Some(_)) => {
            serde_json::from_slice(&std::fs::read(req_str(args, "tracking_json_path")?)?)?
        }
        _ => return Err(err()),
    };
    let source = data.get("result").unwrap_or(&data);
    let trajectory = source
        .pointer("/tracks/0")
        .or_else(|| source.get("track").filter(|v| v.is_object()))
        .unwrap_or(source);
    let list = trajectory
        .as_array()
        .or_else(|| {
            [
                "keyframes_xy",
                "keyframes",
                "frames",
                "points",
                "samples",
                "track",
            ]
            .iter()
            .find_map(|k| trajectory[*k].as_array())
        })
        .filter(|v| !v.is_empty())
        .ok_or_else(err)?;
    let d = args
        .get("smoothing")
        .map_or(Some(0.65), Value::as_f64)
        .filter(|v| (0.0..=1.0).contains(v))
        .ok_or_else(err)?;
    let mut samples = std::collections::BTreeMap::new();
    for p in list {
        let t = p["time_s"]
            .as_f64()
            .or_else(|| p["time"].as_f64())
            .or_else(|| p["frame"].as_f64().map(|f| f / opt_f64(&data, "fps", fps)))
            .filter(|v| v.is_finite() && *v >= 0.)
            .ok_or_else(err)?;
        let face = p.pointer("/faces/0").or_else(|| p.get("face")).unwrap_or(p);
        let point = ["center", "position", "point", "value"]
            .iter()
            .find_map(|k| face.get(*k))
            .unwrap_or(face);
        let coord = |key: &str, i: usize| {
            let mut value = point[key]
                .as_f64()
                .or_else(|| point[i].as_f64())
                .ok_or_else(err)?;
            if args.get("tracking_json_path").is_some()
                && (data["normalized"] == false || data["units"] == "pixels")
            {
                let dimension = if i == 0 { "width" } else { "height" };
                value /= data[dimension]
                    .as_f64()
                    .filter(|v| *v > 0.)
                    .ok_or_else(err)?;
            }
            if (0.0..=1.0).contains(&value) {
                Ok(value)
            } else {
                Err(err())
            }
        };
        samples.insert(
            base.checked_add(seconds_to_frames(t, fps))
                .ok_or_else(err)?,
            (coord("x", 0)?, coord("y", 1)?),
        );
    }
    // Scale the fitted canvas including symmetric padding. Keep padding outside the viewport.
    let z = scale * opt_f64(args, "zoom", 1.).clamp(1., 100.);
    let (sw, sh) = ((w * z).ceil(), (h * z).ceil());
    let offset = |v: f64, canvas: f64, full: f64, content: f64| {
        let pad = (full - content) / 2.;
        (canvas / 2. - pad - v * content)
            .max(canvas - full + pad)
            .min(-pad)
            .round() as i64
    };
    let mut state = None;
    let mut keys = Vec::new();
    for (f, (x, y)) in samples {
        let (px, py) = state.unwrap_or((x, y));
        let (x, y) = (px * d + x * (1. - d), py * d + y * (1. - d));
        state = Some((x, y));
        let rect = format!(
            "{} {} {} {} 1",
            offset(x, w, sw, sw.min(sh * aspect)),
            offset(y, h, sh, sh.min(sw / aspect)),
            sw as u64,
            sh as u64
        );
        if keys.is_empty() && f > base {
            keys.push(format!("{base}={rect}"));
        }
        keys.push(format!("{f}={rect}"));
    }
    Ok(keys.join(";"))
}

fn smart_reframe_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let target_aspect = req_str(args, "target_aspect")?;
    let (dar_num, dar_den, target_w, target_h) = aspect_ratio_from_str(target_aspect)?;
    let mode = opt_str(args, "mode").unwrap_or("crop_pan").to_lowercase();
    if !matches!(
        mode.as_str(),
        "blur_bg" | "pillar_echo" | "crop_pan" | "track_subject"
    ) {
        return Err(
            AppError::invalid_arg(format!("mode inválido para smart_reframe: '{mode}'."))
                .with_hint("Use pillar_echo, blur_bg, crop_pan ou track_subject."),
        );
    }

    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let update_profile = opt_bool(args, "update_project_profile", false);

    let orig_w = proj.width();
    let orig_h = proj.height();
    let orig_aspect = orig_w as f64 / orig_h.max(1) as f64;
    let tgt_aspect = dar_num as f64 / dar_den as f64;

    if update_profile {
        if let Some(prof) = proj.root.child_elements_mut().find(|e| e.name == "profile") {
            prof.set_attr("width", target_w.to_string());
            prof.set_attr("height", target_h.to_string());
            prof.set_attr("display_aspect_num", dar_num.to_string());
            prof.set_attr("display_aspect_den", dar_den.to_string());
            prof.set_attr(
                "description",
                format!("{target_w}x{target_h} {target_aspect}"),
            );
        }
    }

    let canvas_w = proj.width() as f64;
    let canvas_h = proj.height() as f64;
    let canvas_aspect = canvas_w / canvas_h.max(1.0);

    if matches!(mode.as_str(), "blur_bg" | "pillar_echo") {
        let blur = opt_f64(args, "blur", 4.0).clamp(0.5, 25.0);
        // Compute inner area-of-interest rectangle that pillar_echo keeps sharp while echoing & blurring the outside
        let content_aspect = if update_profile {
            orig_aspect
        } else {
            tgt_aspect
        };
        let (rx, ry, rw, rh) = if (content_aspect - canvas_aspect).abs() < 0.02 {
            // Same aspect: preserve central 75% band as subtle echo framing
            let rw = (canvas_w * 0.78).round() as i64;
            let rh = (canvas_h * 0.78).round() as i64;
            let rx = ((canvas_w as i64 - rw) / 2).max(0);
            let ry = ((canvas_h as i64 - rh) / 2).max(0);
            (rx, ry, rw, rh)
        } else if content_aspect > canvas_aspect {
            // Wider content inside taller canvas (e.g. 16:9 inside 9:16): letterbox band
            let rw = canvas_w.round() as i64;
            let rh = (canvas_w / content_aspect).round().clamp(16.0, canvas_h) as i64;
            let ry = ((canvas_h as i64 - rh) / 2).max(0);
            (0, ry, rw, rh)
        } else {
            // Taller content inside wider canvas (e.g. 9:16 inside 16:9): vertical pillar
            let rh = canvas_h.round() as i64;
            let rw = (canvas_h * content_aspect).round().clamp(16.0, canvas_w) as i64;
            let rx = ((canvas_w as i64 - rw) / 2).max(0);
            (rx, 0, rw, rh)
        };
        let rect = format!("{rx} {ry} {rw} {rh}");
        let mut params = Map::new();
        params.insert("rect".to_string(), json!(rect));
        params.insert("blur".to_string(), json!(round3(blur)));
        let (_, fid) = push_filter_to_target(
            proj,
            &pl_id,
            entry_idx_opt,
            "pillar_echo",
            &params,
            None,
            None,
        )?;
        return Ok(json!({
            "status": "smart_reframe_applied",
            "mode": "blur_bg",
            "mlt_service": "pillar_echo",
            "filter_id": fid,
            "target_aspect": target_aspect,
            "profile_updated": update_profile,
            "canvas": { "width": canvas_w as u32, "height": canvas_h as u32 },
            "rect": rect,
            "blur": blur,
            "track": pl_id,
            "entry_index": entry_idx_opt,
        }));
    }

    // Mode "crop_pan": scale-to-fill via qtblend rect with optional focus_points keyframes
    let base_scale = if orig_aspect > tgt_aspect {
        (orig_aspect / tgt_aspect).max(1.0)
    } else if tgt_aspect > orig_aspect {
        (tgt_aspect / orig_aspect).max(1.0)
    } else {
        1.0
    };

    let base_f = if let Some(idx) = entry_idx_opt {
        let (_, el) = resolve_entry_element(proj, &pl_id, idx)?;
        proj.entry_frame_range(el).0
    } else {
        0
    };

    let calc_rect = |fx: f64, fy: f64, extra_zoom: f64| -> String {
        let z = (base_scale * extra_zoom.max(1.0)).max(1.0);
        let sw = (canvas_w * z).round();
        let sh = (canvas_h * z).round();
        let x = (-(sw - canvas_w) * fx.clamp(0.0, 1.0))
            .round()
            .clamp(-(sw - canvas_w), 0.0) as i64;
        let y = (-(sh - canvas_h) * fy.clamp(0.0, 1.0))
            .round()
            .clamp(-(sh - canvas_h), 0.0) as i64;
        format!("{x} {y} {} {} 1", sw as i64, sh as i64)
    };

    let rect_expr = if mode == "track_subject" {
        tracking_rect(
            args,
            fps,
            base_f,
            canvas_w,
            canvas_h,
            base_scale,
            orig_aspect,
        )?
    } else if let Some(pts) = args.get("focus_points").and_then(Value::as_array) {
        if pts.is_empty() {
            calc_rect(
                opt_f64(args, "focus_x", 0.5),
                opt_f64(args, "focus_y", 0.5),
                opt_f64(args, "zoom", 1.0),
            )
        } else {
            let mut kfs: Vec<(u64, String)> = Vec::with_capacity(pts.len());
            for pt in pts {
                let ts = pt.get("time_s").and_then(Value::as_f64).unwrap_or(0.0);
                let fx = pt.get("focus_x").and_then(Value::as_f64).unwrap_or(0.5);
                let fy = pt.get("focus_y").and_then(Value::as_f64).unwrap_or(0.5);
                let zm = pt.get("zoom").and_then(Value::as_f64).unwrap_or(1.0);
                let f = base_f.saturating_add(seconds_to_frames(ts, fps));
                kfs.push((f, calc_rect(fx, fy, zm)));
            }
            kfs.sort_by_key(|(f, _)| *f);
            if kfs.len() == 1 {
                kfs[0].1.clone()
            } else {
                kfs.iter()
                    .map(|(f, r)| format!("{f}={r}"))
                    .collect::<Vec<_>>()
                    .join(";")
            }
        }
    } else {
        calc_rect(
            opt_f64(args, "focus_x", 0.5),
            opt_f64(args, "focus_y", 0.5),
            opt_f64(args, "zoom", 1.0),
        )
    };

    let mut params = Map::new();
    params.insert("rect".to_string(), json!(rect_expr));
    params.insert("compositing".to_string(), json!(0));
    params.insert("distort".to_string(), json!(0));
    params.insert("rotate_center".to_string(), json!(1));
    let (_, fid) =
        push_filter_to_target(proj, &pl_id, entry_idx_opt, "qtblend", &params, None, None)?;

    Ok(json!({
        "status": "smart_reframe_applied",
        "mode": mode,
        "mlt_service": "qtblend",
        "filter_id": fid,
        "target_aspect": target_aspect,
        "profile_updated": update_profile,
        "base_scale": round3(base_scale),
        "canvas": { "width": canvas_w as u32, "height": canvas_h as u32 },
        "rect": rect_expr,
        "track": pl_id,
        "entry_index": entry_idx_opt,
    }))
}

// ---------------------------------------------------------------------------
// 9. kdenlive_render_scopes (3-panel Waveform + Vectorscope + Histogram + signalstats)
// ---------------------------------------------------------------------------

fn parse_signalstats_output(log: &str) -> HashMap<String, f64> {
    let mut map = HashMap::new();
    for line in log.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("lavfi.signalstats.") {
            if let Some((k, v)) = rest.split_once('=') {
                if let Ok(num) = v.trim().parse::<f64>() {
                    if num.is_finite() {
                        map.insert(k.trim().to_string(), num);
                    }
                }
            }
        }
    }
    map
}

fn render_scopes_op(args: &Value) -> AppResult<Value> {
    let proj_path = opt_str(args, "project_path");
    let media_path = opt_str(args, "media_path");
    if proj_path.is_none() && media_path.is_none() {
        return Err(AppError::invalid_arg(
            "Informe 'project_path' ou 'media_path' para gerar os video scopes.",
        ));
    }

    let ffmpeg = find_binary("ffmpeg").ok_or_else(|| {
        AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive")
    })?;

    let (source_label, fps) = if let Some(pp) = proj_path {
        let proj = MltProject::load(pp)?;
        (norm_path(Path::new(pp)), proj.fps())
    } else {
        let mp = media_path.unwrap();
        if !Path::new(mp).is_file() {
            return Err(AppError::not_found(format!(
                "Arquivo de mídia não encontrado: {mp}"
            )));
        }
        (norm_path(Path::new(mp)), 30.0)
    };

    let time_s = parse_time_value(args.get("time_tc"), fps);
    let out_path = if let Some(op) = opt_str(args, "output_path") {
        let p = PathBuf::from(op);
        if let Some(pp) = proj_path {
            if paths_refer_to_same_file(&p, Path::new(pp)) {
                return Err(AppError::invalid_arg(
                    "output_path não pode sobrescrever project_path.",
                ));
            }
        }
        if let Some(mp) = media_path {
            if paths_refer_to_same_file(&p, Path::new(mp)) {
                return Err(AppError::invalid_arg(
                    "output_path não pode sobrescrever media_path.",
                ));
            }
        }
        p
    } else {
        std::env::temp_dir().join(format!("kdenlive_scopes_{}.png", Uuid::new_v4().simple()))
    };

    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let tmp_frame =
        std::env::temp_dir().join(format!("kdenlive_scope_src_{}.png", Uuid::new_v4().simple()));

    // Step 1: extract exact frame PNG
    if let Some(pp) = proj_path {
        let melt = find_binary("melt").ok_or_else(|| {
            AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive")
        })?;
        let frame = seconds_to_frames(time_s, fps);
        render_exact_project_frame(&melt, pp, &tmp_frame, frame)?;
    } else {
        let mp = media_path.unwrap();
        let mut cmd = Command::new(&ffmpeg);
        cmd.env("LC_ALL", "C")
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &format!("{time_s:.3}"),
                "-i",
            ])
            .arg(mp)
            .args(["-frames:v", "1"])
            .arg(&tmp_frame);
        let out = run_cmd_timeout(
            &mut cmd,
            default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 120),
            "ffmpeg extract scope frame",
        )?;
        if !out.status.success() || !tmp_frame.is_file() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let _ = fs::remove_file(&tmp_frame);
            return Err(AppError::process(format!(
                "Falha ao extrair frame para scopes: {}",
                tail_lines(&stderr, 600)
            )));
        }
    }

    // Step 2: render 3-panel scopes PNG (Waveform | Vectorscope | Histogram)
    let total_w = args
        .get("width")
        .and_then(Value::as_u64)
        .map(|v| v.clamp(640, 2560) as u32)
        .unwrap_or(1212);
    let panel_h = ((total_w as f64 * 0.30).round() as u32).clamp(240, 720);
    let vs_w = panel_h;
    let side_w = ((total_w.saturating_sub(vs_w)) / 2).max(200);
    let filter_complex = format!(
        "format=yuv444p,split=3[s1][s2][s3];\
         [s1]waveform=mode=column:display=overlay:components=7:graticule=green:scale=ire,scale={side_w}:{panel_h}[wf];\
         [s2]vectorscope=mode=color4:graticule=green,scale={vs_w}:{panel_h}[vs];\
         [s3]histogram=display_mode=overlay:level_height=300:levels_mode=linear,scale={side_w}:{panel_h}[hs];\
         [wf][vs][hs]hstack=inputs=3"
    );

    let mut scope_cmd = Command::new(&ffmpeg);
    scope_cmd
        .env("LC_ALL", "C")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(&tmp_frame)
        .args(["-filter_complex", &filter_complex, "-frames:v", "1"])
        .arg(&out_path);
    let scope_out = run_cmd_timeout(
        &mut scope_cmd,
        default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 120),
        "ffmpeg render scopes",
    );
    let scope_out = match scope_out {
        Ok(o) => o,
        Err(e) => {
            let _ = fs::remove_file(&tmp_frame);
            return Err(e);
        }
    };
    if !scope_out.status.success() || !out_path.is_file() {
        let stderr = String::from_utf8_lossy(&scope_out.stderr);
        let _ = fs::remove_file(&tmp_frame);
        return Err(AppError::process(format!(
            "ffmpeg scopes falhou: {}",
            tail_lines(&stderr, 600)
        )));
    }

    // Step 3: measure numeric signalstats
    let mut stat_cmd = Command::new(&ffmpeg);
    stat_cmd
        .env("LC_ALL", "C")
        .args(["-hide_banner", "-i"])
        .arg(&tmp_frame)
        .args(["-vf", "signalstats,metadata=print:file=-", "-f", "null", "-"]);
    let stat_out = run_cmd_timeout(
        &mut stat_cmd,
        default_timeout_s("KDENLIVE_MCP_ANALYZE_TIMEOUT_S", 60),
        "ffmpeg signalstats",
    );
    let _ = fs::remove_file(&tmp_frame);

    let stats_map = match stat_out {
        Ok(o) => {
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            parse_signalstats_output(&combined)
        }
        Err(_) => HashMap::new(),
    };

    let y_min = stats_map.get("YMIN").copied().unwrap_or(0.0);
    let y_low = stats_map.get("YLOW").copied().unwrap_or(y_min);
    let y_avg = stats_map.get("YAVG").copied().unwrap_or(0.0);
    let y_high = stats_map.get("YHIGH").copied().unwrap_or(y_avg);
    let y_max = stats_map.get("YMAX").copied().unwrap_or(0.0);
    let sat_avg = stats_map.get("SATAVG").copied().unwrap_or(0.0);
    let sat_max = stats_map.get("SATMAX").copied().unwrap_or(0.0);
    let hue_avg = stats_map.get("HUEAVG").copied().unwrap_or(0.0);

    let clipped_highlights = y_max >= 235.0;
    let crushed_blacks = y_min <= 16.0 && y_low <= 20.0;
    let mut warnings: Vec<String> = Vec::new();
    if clipped_highlights {
        warnings.push(format!(
            "Highlights próximos ou acima de 100 IRE (YMAX={y_max:.1} >= 235)."
        ));
    }
    if crushed_blacks {
        warnings.push(format!(
            "Pretos esmagados no limite inferior legal Rec.709 (YMIN={y_min:.1}, YLOW={y_low:.1})."
        ));
    }
    if sat_max >= 120.0 {
        warnings.push(format!(
            "Saturação máxima elevada (SATMAX={sat_max:.1}); verifique clipping de chroma no Vectorscope."
        ));
    }

    Ok(json!({
        "status": "scopes_rendered",
        "source": source_label,
        "time_s": round3(time_s),
        "time_tc": seconds_to_tc(time_s),
        "output_path": norm_path(&out_path),
        "panels": ["waveform_rgb_ire", "vectorscope_color4", "histogram_rgb"],
        "size_bytes": fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0),
        "y_min": round3(y_min),
        "y_low": round3(y_low),
        "y_avg": round3(y_avg),
        "y_high": round3(y_high),
        "y_max": round3(y_max),
        "sat_avg": round3(sat_avg),
        "sat_max": round3(sat_max),
        "hue_avg": round3(hue_avg),
        "clipped_highlights": clipped_highlights,
        "crushed_blacks": crushed_blacks,
        "warnings": warnings,
    }))
}

// ---------------------------------------------------------------------------
// 10. kdenlive_archive_project (self-contained portable project bundler)
// ---------------------------------------------------------------------------

fn collect_used_producer_ids(proj: &MltProject) -> HashSet<String> {
    let mut used = HashSet::new();
    used.insert("black_track".to_string());
    for el in proj.root.child_elements() {
        match el.name.as_str() {
            "playlist" if el.attr("id") != Some("main_bin") => {
                for entry in el.child_elements().filter(|c| c.name == "entry") {
                    if let Some(pid) = entry.attr("producer") {
                        used.insert(pid.to_string());
                    }
                }
            }
            "tractor" => {
                for trk in el.child_elements().filter(|c| c.name == "track") {
                    if let Some(pid) = trk.attr("producer") {
                        used.insert(pid.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    used
}

fn allocate_archive_filename(src: &Path, used_names: &mut HashSet<String>) -> String {
    let fname = src
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("asset.bin");
    let key = fname.to_ascii_lowercase();
    if used_names.insert(key) {
        return fname.to_string();
    }
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("asset");
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("");
    let mut idx = 2usize;
    loop {
        let cand = if ext.is_empty() {
            format!("{stem}_{idx}")
        } else {
            format!("{stem}_{idx}.{ext}")
        };
        if used_names.insert(cand.to_ascii_lowercase()) {
            return cand;
        }
        idx += 1;
    }
}

fn archive_project_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let output_dir_raw = req_str(args, "output_dir")?;
    let prune_unused = opt_bool(args, "prune_unused", false);
    let overwrite = opt_bool(args, "overwrite", false);

    let src_proj_path = PathBuf::from(project_path);
    let out_dir = PathBuf::from(output_dir_raw);
    let proj_fname = src_proj_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project.kdenlive");
    let archived_proj_path = out_dir.join(proj_fname);

    if paths_refer_to_same_file(&archived_proj_path, &src_proj_path) {
        return Err(AppError::invalid_arg(
            "output_dir não pode coincidir com a pasta do projeto original (recusado para não sobrescrever o .kdenlive fonte).",
        ));
    }
    if archived_proj_path.exists() && !overwrite {
        return Err(AppError::invalid_arg(format!(
            "Arquivo arquivado já existe: {} (passe overwrite=true para substituir).",
            archived_proj_path.display()
        )));
    }

    let mut proj = MltProject::load(project_path)?;
    let media_dir = out_dir.join("media");
    fs::create_dir_all(&media_dir)?;

    // Optional pruning of unused producers/chains
    let mut pruned_producers: Vec<String> = Vec::new();
    if prune_unused {
        let used = collect_used_producer_ids(&proj);
        proj.root.children.retain(|node| {
            let XmlNode::Element(el) = node else {
                return true;
            };
            if el.name == "producer" || el.name == "chain" {
                let id = el.attr("id").unwrap_or("");
                if !id.is_empty() && !used.contains(id) {
                    pruned_producers.push(id.to_string());
                    return false;
                }
            }
            true
        });
        if !pruned_producers.is_empty() {
            let pruned_set: HashSet<&str> = pruned_producers.iter().map(String::as_str).collect();
            if let Some(bin) = proj
                .root
                .child_elements_mut()
                .find(|e| e.name == "playlist" && e.attr("id") == Some("main_bin"))
            {
                bin.children.retain(|node| {
                    !matches!(node, XmlNode::Element(e) if e.name == "entry" && e.attr("producer").is_some_and(|p| pruned_set.contains(p)))
                });
            }
        }
    }

    let mut used_basenames: HashSet<String> = HashSet::new();
    let mut copied_map: HashMap<String, (String, PathBuf, u64)> = HashMap::new();
    let mut copied_files: Vec<Value> = Vec::new();
    let mut missing_files: Vec<Value> = Vec::new();
    let mut total_bytes: u64 = 0;

    let mut copy_once = |resolved_src: &str,
                         owner_id: &str,
                         prop_name: &str|
     -> AppResult<Option<(String, PathBuf)>> {
        let src_p = Path::new(resolved_src);
        if !src_p.is_file() {
            missing_files.push(json!({
                "owner_id": owner_id,
                "property": prop_name,
                "path": resolved_src,
            }));
            return Ok(None);
        }
        let key = norm_path(src_p).to_ascii_lowercase();
        if let Some((rel, dst, _)) = copied_map.get(&key) {
            return Ok(Some((rel.clone(), dst.clone())));
        }
        let unique_name = allocate_archive_filename(src_p, &mut used_basenames);
        let dest_p = media_dir.join(&unique_name);
        if paths_refer_to_same_file(src_p, &dest_p) {
            return Err(AppError::invalid_arg(format!(
                "Arquivo de destino coincide com mídia fonte: {}",
                dest_p.display()
            )));
        }
        let bytes = fs::copy(src_p, &dest_p)?;
        let rel = format!("media/{unique_name}");
        total_bytes = total_bytes.saturating_add(bytes);
        copied_files.push(json!({
            "source": norm_path(src_p),
            "archived": norm_path(&dest_p),
            "relative_path": rel,
            "bytes": bytes,
        }));
        copied_map.insert(key, (rel.clone(), dest_p.clone(), bytes));
        Ok(Some((rel, dest_p)))
    };

    // Snapshot path resolutions before mutating XML elements
    let producer_targets: Vec<(usize, String, String, Option<String>, String)> = proj
        .root
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let XmlNode::Element(el) = n else {
                return None;
            };
            if el.name != "producer" && el.name != "chain" {
                return None;
            }
            let id = el.attr("id").unwrap_or("").to_string();
            if id == "black_track" {
                return None;
            }
            let svc = el.get_prop("mlt_service").unwrap_or_default();
            let raw_res = el.get_prop("resource").unwrap_or_default();
            if is_generative_service(&svc) || raw_res.trim().is_empty() {
                return None;
            }
            let (tw_prefix, _) = split_timewarp_resource(&raw_res);
            let resolved = proj.resolve_resource_path(&raw_res);
            if resolved.is_empty() {
                return None;
            }
            Some((i, id, raw_res, tw_prefix, resolved))
        })
        .collect();

    for (idx, pid, _raw, tw_prefix, resolved) in producer_targets {
        if let Some((rel, _dst)) = copy_once(&resolved, &pid, "resource")? {
            if let Some(XmlNode::Element(el)) = proj.root.children.get_mut(idx) {
                let new_res = match tw_prefix {
                    Some(pre) => {
                        el.set_prop("warp_resource", rel.clone());
                        format!("{pre}{rel}")
                    }
                    None => rel,
                };
                el.set_prop("resource", new_res);
            }
        }
    }

    // Also archive LUTs (av.file), subtitle files (av.filename), and local luma masks (resource on transitions/filters)
    fn archive_nested_assets<F>(
        el: &mut XmlElement,
        resolve_fn: &dyn Fn(&str) -> String,
        copy_fn: &mut F,
    ) -> AppResult<()>
    where
        F: FnMut(&str, &str, &str) -> AppResult<Option<(String, PathBuf)>>,
    {
        if el.name == "filter" || el.name == "transition" {
            let owner = el.attr("id").unwrap_or(&el.name).to_string();
            for prop_key in ["av.file", "av.filename", "resource"] {
                if let Some(raw_val) = el.get_prop(prop_key) {
                    let trimmed = raw_val.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    // Only treat `resource` on transitions/filters as a file if it looks like a file path or exists
                    let resolved = resolve_fn(trimmed);
                    let looks_like_file = prop_key != "resource"
                        || Path::new(&resolved).is_file()
                        || trimmed.contains('/')
                        || trimmed.contains('\\');
                    if !looks_like_file {
                        continue;
                    }
                    if let Some((rel, dst_p)) = copy_fn(&resolved, &owner, prop_key)? {
                        if prop_key == "resource" {
                            el.set_prop(prop_key, rel);
                        } else {
                            // FFmpeg filters resolve relative paths from CWD, not <mlt root>, so store archived path
                            el.set_prop(prop_key, escape_ffmpeg_filter_path(&dst_p));
                        }
                    }
                }
            }
        }
        for child in el.child_elements_mut() {
            archive_nested_assets(child, resolve_fn, copy_fn)?;
        }
        Ok(())
    }

    let orig_proj_dir = src_proj_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);
    let orig_mlt_root = proj.root.attr("root").map(String::from);
    let resolve_helper = |raw: &str| -> String {
        let p = Path::new(raw);
        if p.is_absolute() {
            return norm_path(p);
        }
        if let Some(ref r) = orig_mlt_root {
            let cand = Path::new(r).join(raw);
            if cand.is_file() {
                return norm_path(&cand);
            }
        }
        if let Some(ref d) = orig_proj_dir {
            let cand = d.join(raw);
            if cand.is_file() {
                return norm_path(&cand);
            }
        }
        raw.to_string()
    };

    for child in proj.root.child_elements_mut() {
        if child.name == "playlist" || child.name == "tractor" {
            archive_nested_assets(child, &resolve_helper, &mut copy_once)?;
        }
    }

    // Set <mlt root> to output_dir and write archived project atomically
    proj.root.set_attr("root", norm_path(&out_dir));
    proj.update_timeline_length();
    let xml = serialize_xml(&proj.root)?;
    atomic_write_bytes(&archived_proj_path, xml.as_bytes())?;

    Ok(json!({
        "status": "project_archived",
        "source_project_path": norm_path(&src_proj_path),
        "archived_project_path": norm_path(&archived_proj_path),
        "output_dir": norm_path(&out_dir),
        "copied_count": copied_files.len(),
        "missing_count": missing_files.len(),
        "pruned_count": pruned_producers.len(),
        "total_bytes": total_bytes,
        "copied_files": copied_files,
        "missing_files": missing_files,
        "pruned_producers": pruned_producers,
    }))
}

// ---------------------------------------------------------------------------
// 11. kdenlive_relink_media (recursive media relinker with dry_run & libraries)
// ---------------------------------------------------------------------------

struct RelinkIndex {
    exact_name: HashMap<String, PathBuf>,
    ci_name: HashMap<String, PathBuf>,
    ci_stem: HashMap<String, PathBuf>,
}

impl RelinkIndex {
    fn new() -> Self {
        Self {
            exact_name: HashMap::new(),
            ci_name: HashMap::new(),
            ci_stem: HashMap::new(),
        }
    }

    fn scan_dir(&mut self, dir: &Path, depth: usize, max_depth: usize) {
        if depth > max_depth || !dir.is_dir() {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        let mut subdirs: Vec<PathBuf> = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                if depth < max_depth {
                    subdirs.push(path);
                }
            } else if ft.is_file() {
                if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
                    self.exact_name
                        .entry(fname.to_string())
                        .or_insert_with(|| path.clone());
                    self.ci_name
                        .entry(fname.to_ascii_lowercase())
                        .or_insert_with(|| path.clone());
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    self.ci_stem
                        .entry(stem.to_ascii_lowercase())
                        .or_insert_with(|| path.clone());
                }
            }
        }
        subdirs.sort();
        for sub in subdirs {
            self.scan_dir(&sub, depth + 1, max_depth);
        }
    }

    fn find(&self, missing_path: &Path) -> Option<(PathBuf, &'static str)> {
        if let Some(fname) = missing_path.file_name().and_then(|n| n.to_str()) {
            if let Some(p) = self.exact_name.get(fname) {
                return Some((p.clone(), "exact_filename"));
            }
            if let Some(p) = self.ci_name.get(&fname.to_ascii_lowercase()) {
                return Some((p.clone(), "case_insensitive_filename"));
            }
        }
        if let Some(stem) = missing_path.file_stem().and_then(|s| s.to_str()) {
            if let Some(p) = self.ci_stem.get(&stem.to_ascii_lowercase()) {
                return Some((p.clone(), "stem_match"));
            }
        }
        None
    }
}

fn relink_media_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let include_libraries = opt_bool(args, "include_libraries", true);
    let max_depth = opt_usize(args, "max_depth", 4).clamp(1, 12);
    let dry_run = opt_bool(args, "dry_run", false);

    let mut search_roots: Vec<PathBuf> = Vec::new();
    let mut seen_roots: HashSet<String> = HashSet::new();
    if let Some(arr) = args.get("search_dirs").and_then(Value::as_array) {
        for v in arr {
            if let Some(s) = v.as_str().filter(|s| !s.trim().is_empty()) {
                let p = PathBuf::from(s);
                if p.is_dir() && seen_roots.insert(norm_path(&p).to_ascii_lowercase()) {
                    search_roots.push(p);
                }
            }
        }
    }
    if include_libraries {
        for lib in get_libraries(None, false) {
            if lib.path.is_dir() && seen_roots.insert(norm_path(&lib.path).to_ascii_lowercase()) {
                search_roots.push(lib.path);
            }
        }
    }

    let mut index = RelinkIndex::new();
    for root in &search_roots {
        index.scan_dir(root, 0, max_depth);
    }

    let mut proj = MltProject::load(project_path)?;
    let mut checked_count = 0usize;
    let mut already_ok_count = 0usize;
    let mut relinked: Vec<Value> = Vec::new();
    let mut still_missing: Vec<Value> = Vec::new();

    // Collect producer/chain checks
    let targets: Vec<(usize, String, String, Option<String>, String)> = proj
        .root
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let XmlNode::Element(el) = n else {
                return None;
            };
            if el.name != "producer" && el.name != "chain" {
                return None;
            }
            let id = el.attr("id").unwrap_or("").to_string();
            if id == "black_track" {
                return None;
            }
            let svc = el.get_prop("mlt_service").unwrap_or_default();
            let raw_res = el.get_prop("resource").unwrap_or_default();
            if is_generative_service(&svc) || raw_res.trim().is_empty() {
                return None;
            }
            let (tw_prefix, _) = split_timewarp_resource(&raw_res);
            let resolved = proj.resolve_resource_path(&raw_res);
            if resolved.is_empty() {
                return None;
            }
            Some((i, id, raw_res, tw_prefix, resolved))
        })
        .collect();

    for (idx, pid, _raw, tw_prefix, resolved) in targets {
        checked_count += 1;
        if Path::new(&resolved).is_file() {
            already_ok_count += 1;
            continue;
        }
        if let Some((found_path, match_type)) = index.find(Path::new(&resolved)) {
            let new_norm = norm_path(&found_path);
            if !dry_run {
                if let Some(XmlNode::Element(el)) = proj.root.children.get_mut(idx) {
                    let updated_res = match tw_prefix {
                        Some(pre) => {
                            el.set_prop("warp_resource", new_norm.clone());
                            format!("{pre}{new_norm}")
                        }
                        None => new_norm.clone(),
                    };
                    el.set_prop("resource", updated_res);
                }
            }
            relinked.push(json!({
                "producer_id": pid,
                "old_path": resolved,
                "new_path": new_norm,
                "match_type": match_type,
            }));
        } else {
            still_missing.push(json!({
                "producer_id": pid,
                "missing_path": resolved,
            }));
        }
    }

    let saved = if !dry_run && !relinked.is_empty() {
        proj.save()?;
        true
    } else {
        false
    };

    Ok(json!({
        "status": if dry_run { "relink_dry_run" } else { "relink_complete" },
        "project_path": norm_path(Path::new(project_path)),
        "dry_run": dry_run,
        "saved": saved,
        "checked_count": checked_count,
        "already_ok_count": already_ok_count,
        "relinked_count": relinked.len(),
        "still_missing_count": still_missing.len(),
        "relinked": relinked,
        "still_missing": still_missing,
        "searched_dirs": search_roots.iter().map(|p| norm_path(p)).collect::<Vec<_>>(),
    }))
}

// ---------------------------------------------------------------------------
// MCP Tool Schemas (zero empty `{}` property objects!)
// ---------------------------------------------------------------------------

pub fn tool_schemas() -> Vec<Value> {
    let tc_schema = json!({ "oneOf": [{ "type": "number" }, { "type": "string" }] });
    let rgb_wheel_schema = json!({
        "type": "array",
        "items": { "type": "number" },
        "minItems": 3,
        "maxItems": 3,
        "description": "Vetor [R, G, B] para a roda de cor."
    });
    let hsl_channel_schema = json!({
        "type": "object",
        "properties": {
            "hue": { "type": "number", "description": "Deslocamento de matiz em graus (0..360)." },
            "saturation": { "type": "number", "description": "Escala de saturação em % (0..500, padrão 100)." },
            "lightness": { "type": "number", "description": "Escala de luminosidade em % (0..500, padrão 100)." }
        },
        "additionalProperties": false
    });

    vec![
        json!({
            "name": "kdenlive_add_speed_ramp",
            "description": "Aplica speed ramp (curva de velocidade variável) ou reprodução reversa usando MLT <chain> com link nativo 'timeremap', por keyframes explícitos ou presets (ramp_in, ramp_out, pulse_fast, slow_mo_dip, reverse).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "media_path": { "type": "string", "description": "Caminho do vídeo para criar o clipe com speed ramp." },
                    "producer_id": { "type": "string", "description": "Alternativa a media_path: ID de producer já importado no projeto." },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer", "description": "Quando informado sem media_path/producer_id, substitui o clipe existente na faixa pelo <chain> com speed ramp." },
                    "preset": {
                        "type": "string",
                        "enum": ["ramp_in", "ramp_out", "pulse_fast", "slow_mo_dip", "reverse"],
                        "default": "ramp_in",
                        "description": "Curva pré-configurada (usada quando keyframes não é informado)."
                    },
                    "keyframes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "timeline_s": { "type": "number", "description": "Tempo na timeline de saída (segundos)." },
                                "source_s": { "type": "number", "description": "Tempo correspondente no vídeo fonte (segundos)." }
                            },
                            "required": ["timeline_s", "source_s"]
                        },
                        "description": "Lista explícita de pontos { timeline_s, source_s } para o time_map."
                    },
                    "source_in_s": { "type": "number", "default": 0.0 },
                    "source_out_s": { "type": "number" },
                    "output_duration_s": { "type": "number", "description": "Duração final desejada na timeline (segundos)." },
                    "image_mode": { "type": "string", "enum": ["nearest", "blend"], "default": "blend" },
                    "pitch": { "type": "boolean", "default": true, "description": "Compensação de pitch no áudio." },
                    "speed_before": { "type": "number" },
                    "speed_after": { "type": "number" },
                    "position_tc": tc_schema
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_add_freeze_frame",
            "description": "Congela um frame no instante at_tc por duration_s segundos (modo 'insert' divide o clipe e insere o segmento congelado sincronizando áudio via auto_link/linked_tracks; modo 'filter' aplica o filtro MLT 'freeze' no local).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer", "description": "Opcional: índice do clipe alvo (se omitido, detecta automaticamente pelo at_tc)." },
                    "at_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Instante da timeline a congelar (segundos, 'HH:MM:SS.mmm' ou '120f')." },
                    "duration_s": { "type": "number", "default": 2.0, "description": "Duração do congelamento em segundos." },
                    "mode": { "type": "string", "enum": ["insert", "filter"], "default": "insert" },
                    "freeze_after": { "type": "boolean", "default": true, "description": "Apenas no modo 'filter': congela frames após at_tc." },
                    "freeze_before": { "type": "boolean", "default": false, "description": "Apenas no modo 'filter': congela frames antes de at_tc." },
                    "auto_link": { "type": "boolean", "default": false, "description": "No modo 'insert', sincroniza automaticamente faixas de áudio vinculadas inserindo silêncio equivalente." },
                    "linked_tracks": { "type": "array", "items": { "type": "string" }, "description": "Lista explícita de faixas de áudio a manter em sincronia." }
                },
                "required": ["project_path", "at_tc"]
            }
        }),
        json!({
            "name": "kdenlive_add_lottie_animation",
            "description": "Insere animação vetorial Lottie/Glaxnimate (.json, .lottie, .rawr) diretamente via producer nativo RGBA 'glaxnimate' com alpha-over (qtblend), sem precisar renderizar ProRes intermediário.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "lottie_path": { "type": "string", "description": "Caminho do arquivo .json/.lottie/.rawr ou nome/ref em biblioteca (categoria 'lottie')." },
                    "track": { "type": "string", "default": "V2" },
                    "base_track": { "type": "string", "default": "V1" },
                    "position_tc": tc_schema,
                    "duration_s": { "type": "number", "default": 5.0 },
                    "loop": { "type": "boolean", "default": false },
                    "background": { "type": "string", "default": "#00000000", "description": "Cor de fundo RGBA (padrão transparente)." },
                    "blend_mode": { "type": "string", "default": "normal" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "width": { "type": "number" },
                    "height": { "type": "number" },
                    "scale": { "type": "number", "default": 1.0 },
                    "opacity": { "type": "number", "default": 1.0 },
                    "normalized": { "type": "boolean", "description": "Define se x/y/width/height estão em coordenadas normalizadas 0..1 (true) ou pixels (false)." },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path", "lottie_path"]
            }
        }),
        json!({
            "name": "kdenlive_censor_region",
            "description": "Aplica censura/privacidade ou remoção de marca/logo em uma região retangular (suporta coordenadas normalizadas 0..1 ou pixels, e keyframes para alvos em movimento).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "mode": {
                        "type": "string",
                        "enum": ["obscure", "pixelize", "spot_remover", "delogo"],
                        "default": "obscure"
                    },
                    "x": { "type": "number", "description": "Posição X (0..1 normalizado ou pixels)." },
                    "y": { "type": "number", "description": "Posição Y (0..1 normalizado ou pixels)." },
                    "width": { "type": "number", "description": "Largura (0..1 normalizado ou pixels)." },
                    "height": { "type": "number", "description": "Altura (0..1 normalizado ou pixels)." },
                    "normalized": { "type": "boolean", "description": "Força interpretação normalizada (true) ou pixels (false); detectado automaticamente se omitido." },
                    "strength": { "type": "number", "default": 0.5, "description": "Intensidade do borramento/mosaico (0.05..1.0)." },
                    "keyframes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "time_tc": tc_schema,
                                "x": { "type": "number" },
                                "y": { "type": "number" },
                                "width": { "type": "number" },
                                "height": { "type": "number" }
                            },
                            "required": ["time_tc", "x", "y", "width", "height"]
                        }
                    },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_color_grade",
            "description": "Aplica color grading semântico com filtros MLT calibrados (lift_gamma_gain, avfilter.colortemperature, avfilter.eq, avfilter.vibrance, hslprimaries e avfilter.curves) por preset e/ou ajustes finos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "preset": {
                        "type": "string",
                        "enum": ["neutral", "cinematic_warm", "teal_orange", "film_matte", "vibrant_youtube", "moody_dark", "clean_commercial", "bw_high_contrast"]
                    },
                    "lift": rgb_wheel_schema,
                    "gamma": rgb_wheel_schema,
                    "gain": rgb_wheel_schema,
                    "temperature_k": { "type": "number", "description": "Temperatura de cor em Kelvin (1000..40000; neutro 6500)." },
                    "exposure": { "type": "number", "description": "Ajuste de brilho/exposição (-1.0..1.0)." },
                    "contrast": { "type": "number", "description": "Contraste (0.0..3.0; neutro 1.0)." },
                    "saturation": { "type": "number", "description": "Saturação (0.0..3.0; neutro 1.0)." },
                    "vibrance": { "type": "number", "description": "Vibrance seletiva (-2.0..2.0; neutro 0.0)." },
                    "shadows": { "type": "number", "description": "Ajuste de sombras na curva (-0.5..0.5)." },
                    "highlights": { "type": "number", "description": "Ajuste de altas luzes na curva (-0.5..0.5)." },
                    "hsl_primaries": {
                        "type": "object",
                        "properties": {
                            "red": hsl_channel_schema,
                            "yellow": hsl_channel_schema,
                            "green": hsl_channel_schema,
                            "cyan": hsl_channel_schema,
                            "blue": hsl_channel_schema,
                            "magenta": hsl_channel_schema,
                            "overlap": { "type": "number" }
                        },
                        "additionalProperties": false
                    },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_enhance_voice",
            "description": "Aplica cadeia modular de limpeza e masterização vocal (highpass, afftdn, agate, dialoguenhance, acompressor, deesser e alimiter) com presets prontos para podcast, YouTube, sala ruidosa e broadcast EBU.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "A1" },
                    "entry_index": { "type": "integer" },
                    "preset": {
                        "type": "string",
                        "enum": ["podcast", "youtube_crispy", "noisy_room", "broadcast_ebu"],
                        "default": "podcast"
                    },
                    "highpass_hz": { "type": "number", "description": "Frequência de corte passa-alta em Hz (0 desativa)." },
                    "denoise_nr": { "type": "number", "description": "Redução de ruído FFT em dB (0..97; 0 desativa)." },
                    "enable_gate": { "type": "boolean", "description": "Ativa ou desativa o noise gate (avfilter.agate)." },
                    "compressor_ratio": { "type": "number", "description": "Razão do compressor (1..20)." },
                    "deesser_amount": { "type": "number", "description": "Intensidade do de-esser (0..1; 0 desativa)." },
                    "dialogue_enhance": { "type": "number", "description": "Fator de realce de diálogo (0..3; 0 desativa)." },
                    "limiter_db": { "type": "number", "description": "Teto do limiter em dB (-24..0; padrão -1.0)." },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_add_audio_visualizer",
            "description": "Adiciona visualizador nativo de áudio MLT (audiowaveform, audiospectrum ou audiolevelgraph) sobre uma faixa ou clipe de vídeo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "style": {
                        "type": "string",
                        "enum": ["waveform", "spectrum", "levelgraph"],
                        "default": "waveform"
                    },
                    "graph_type": { "type": "string", "enum": ["bar", "line", "segment"], "description": "Subtipo visual para spectrum (bar|line) ou levelgraph (bar|segment)." },
                    "color": { "type": "string", "default": "#FF00E5FF", "description": "Cor principal (#RRGGBB, #AARRGGBB, 0xRRGGBBAA ou nome)." },
                    "color_end": { "type": "string", "description": "Segunda cor opcional para gradiente (color.2)." },
                    "bgcolor": { "type": "string", "default": "#00000000" },
                    "rect": { "type": "string", "default": "5% 78% 90% 18%", "description": "Retângulo 'X Y W H' em pixels ou porcentagens." },
                    "thickness": { "type": "integer", "default": 3 },
                    "bands": { "type": "integer", "default": 31, "description": "Número de bandas para style='spectrum'." },
                    "fill": { "type": "boolean", "default": false },
                    "mirror": { "type": "boolean", "default": false },
                    "gorient": { "type": "string", "enum": ["vertical", "horizontal"], "default": "vertical" },
                    "in_tc": tc_schema,
                    "out_tc": tc_schema
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_smart_reframe",
            "description": "Reenquadra vídeo para 9:16, 1:1, 4:5 ou 16:9 sem barras pretas, usando fundo desfocado (mode='blur_bg' via pillar_echo) ou corte/pan com foco animável (mode='crop_pan' via qtblend). Use track_subject com keyframes_xy ou tracking_json_path e update_project_profile=true para converter o projeto.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "target_aspect": { "type": "string", "enum": ["9:16", "1:1", "4:5", "16:9"] },
                    "mode": { "type": "string", "enum": ["blur_bg","pillar_echo","crop_pan","track_subject"], "default": "crop_pan" },
                    "smoothing":{"type":"number","minimum":0,"maximum":1,"default":0.65,"description":"Peso da posição anterior por amostra. 0 segue diretamente, 1 fixa a primeira posição."},
                    "tracking_json_path":{"type":"string","description":"JSON do tracker, tempo em segundos ou frame com fps e centro normalizado."},
                    "keyframes_xy":{"type":"array","minItems":1,"items":{"type":"object","required":["time_s","x","y"],"properties":{"time_s":{"type":"number","minimum":0},"x":{"type":"number","minimum":0,"maximum":1},"y":{"type":"number","minimum":0,"maximum":1}}}},
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "update_project_profile": { "type": "boolean", "default": false, "description": "Quando true, atualiza a resolução e DAR do <profile> do projeto para o target_aspect." },
                    "blur": { "type": "number", "default": 4.0, "description": "Raio de desfoque em % da largura (usado em mode='blur_bg')." },
                    "focus_x": { "type": "number", "default": 0.5 },
                    "focus_y": { "type": "number", "default": 0.5 },
                    "zoom": { "type": "number", "default": 1.0 },
                    "focus_points": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "time_s": { "type": "number" },
                                "focus_x": { "type": "number", "default": 0.5 },
                                "focus_y": { "type": "number", "default": 0.5 },
                                "zoom": { "type": "number", "default": 1.0 }
                            },
                            "required": ["time_s"]
                        },
                        "description": "Pontos de rastreamento/foco ao longo do tempo para mode='crop_pan'."
                    }
                },
                "required": ["project_path", "target_aspect"],
                "if":{"required":["mode"],"properties":{"mode":{"const":"track_subject"}}},
                "then":{"oneOf":[{"required":["keyframes_xy"]},{"required":["tracking_json_path"]}]}
            }
        }),
        json!({
            "name": "kdenlive_render_scopes",
            "description": "Renderiza painel técnico de 3 escopos de vídeo (Waveform RGB/IRE + Vectorscope + Histogram) em PNG e calcula métricas reais de luminância/saturação/clipping via ffmpeg signalstats. Use return_image=true para exibir o PNG inline.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Projeto .kdenlive fonte (alternativa a media_path)." },
                    "media_path": { "type": "string", "description": "Arquivo de vídeo/imagem fonte (alternativa a project_path)." },
                    "time_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "output_path": { "type": "string", "description": "Caminho do PNG de saída (opcional; gera temporário se omitido)." },
                    "width": { "type": "integer", "default": 1212 },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando true, anexa o PNG dos scopes inline na resposta MCP." }
                }
            }
        }),
        json!({
            "name": "kdenlive_archive_project",
            "description": "Empacota o projeto .kdenlive e todas as mídias/LUTs/legendas/lumas referenciadas em um diretório portátil autossuficiente (output_dir/media/...), reescrevendo caminhos relativos com <mlt root> e podendo podar clipes não usados do bin.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "output_dir": { "type": "string", "description": "Diretório de destino do pacote arquivado (diferente da pasta original)." },
                    "prune_unused": { "type": "boolean", "default": false, "description": "Remove do projeto arquivado produtores do bin que não estão na timeline." },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["project_path", "output_dir"]
            }
        }),
        json!({
            "name": "kdenlive_relink_media",
            "description": "Localiza mídias faltando em um projeto .kdenlive pesquisando recursivamente em search_dirs e bibliotecas locais configuradas, religando por nome exato, case-insensitive ou stem com suporte a dry_run e salvamento atômico com snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "search_dirs": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Pastas onde buscar os arquivos perdidos."
                    },
                    "include_libraries": { "type": "boolean", "default": true, "description": "Inclui as bibliotecas locais configuradas na busca." },
                    "max_depth": { "type": "integer", "default": 4, "description": "Profundidade máxima de busca recursiva (1..12)." },
                    "dry_run": { "type": "boolean", "default": false, "description": "Quando true, apenas simula e relata correspondências sem modificar o projeto." }
                },
                "required": ["project_path"]
            }
        }),
    ]
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn walk_schema_no_empty_objects(v: &Value, path: &str) {
        if let Some(obj) = v.as_object() {
            assert!(
                !obj.is_empty(),
                "Empty JSON schema object found at {path}"
            );
            for (k, child) in obj {
                // `properties` of a zero-arg tool would be empty, none of our 11 tools have zero args
                walk_schema_no_empty_objects(child, &format!("{path}.{k}"));
            }
        } else if let Some(arr) = v.as_array() {
            for (i, item) in arr.iter().enumerate() {
                walk_schema_no_empty_objects(item, &format!("{path}[{i}]"));
            }
        }
    }

    fn make_temp_project(dir: &Path, name: &str) -> MltProject {
        MltProject::create_new(
            dir.join(name),
            1920,
            1080,
            30,
            1,
            709,
            None,
            2,
            2,
        )
    }

    fn attach_dummy_clip(proj: &mut MltProject, media_file: &Path, track: &str, dur_s: f64) -> String {
        let pid = proj.next_producer_id("producer");
        let frames = seconds_to_frames(dur_s, proj.fps()).max(1);
        let out_f = frames.saturating_sub(1).to_string();
        let mut prod = XmlElement::with_attrs(
            "producer",
            vec![
                ("id", pid.clone()),
                ("in", "0".to_string()),
                ("out", out_f.clone()),
            ],
        );
        prod.set_prop("length", frames.to_string());
        prod.set_prop("resource", norm_path(media_file));
        prod.set_prop("mlt_service", "avformat-novalidate");
        prod.set_prop("kdenlive:clipname", "sample.mp4");
        proj.insert_producer(prod);
        proj.append_to_main_bin(&pid, &out_f);
        let pl_id = proj.resolve_track_id(track).unwrap();
        append_clip_entry(proj, &pl_id, &pid, 0.0, dur_s, None).unwrap();
        pid
    }

    #[test]
    fn schemas_and_annotations_are_valid_and_complete() {
        let schemas = tool_schemas();
        assert_eq!(schemas.len(), 11);
        let mut names = HashSet::new();
        for s in &schemas {
            let name = s["name"].as_str().expect("tool name");
            assert!(names.insert(name.to_string()), "duplicate tool {name}");
            assert!(
                !s["description"].as_str().unwrap_or("").trim().is_empty(),
                "empty description for {name}"
            );
            assert_eq!(s["inputSchema"]["type"], json!("object"));
            walk_schema_no_empty_objects(&s["inputSchema"], name);
            assert!(
                tool_annotation_flags(name).is_some(),
                "missing annotation flags for {name}"
            );
            assert!(
                project_op(name).is_some()
                    || matches!(
                        name,
                        "kdenlive_render_scopes"
                            | "kdenlive_archive_project"
                            | "kdenlive_relink_media"
                    ),
                "tool {name} not routed"
            );
        }
    }

    #[test]
    fn color_and_audio_specs_resource_has_required_sections() {
        let spec = color_and_audio_specs_resource_json();
        assert_eq!(spec["loudness_targets_lufs"]["youtube"], json!(-14.0));
        assert_eq!(spec["loudness_targets_lufs"]["podcast"], json!(-16.0));
        assert_eq!(
            spec["loudness_targets_lufs"]["broadcast_ebu_r128"],
            json!(-23.0)
        );
        assert!(spec["safe_zones"]["16:9"].is_object());
        assert!(spec["safe_zones"]["9:16"].is_object());
        for key in [
            "timeremap",
            "glaxnimate",
            "lift_gamma_gain",
            "afftdn",
            "pillar_echo",
            "audiowaveform",
        ] {
            assert!(
                spec["validated_mlt_recipes"][key].is_object(),
                "missing recipe {key}"
            );
        }
    }

    #[test]
    fn speed_ramp_creates_valid_chain_with_timeremap_link() {
        let dir = std::env::temp_dir().join(format!("nle_u_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let media = dir.join("clip.mp4");
        fs::write(&media, b"fake").unwrap();

        let mut proj = make_temp_project(&dir, "p.kdenlive");
        let res = add_speed_ramp_op(
            &mut proj,
            &json!({
                "media_path": media.to_string_lossy(),
                "keyframes": [
                    { "timeline_s": 0.0, "source_s": 0.0 },
                    { "timeline_s": 1.0, "source_s": 2.5 },
                    { "timeline_s": 2.0, "source_s": 3.0 }
                ],
                "image_mode": "blend",
                "pitch": true
            }),
        )
        .unwrap();
        assert_eq!(res["status"], json!("speed_ramp_added"));
        let chain_id = res["chain_id"].as_str().unwrap();
        let chain = proj.find_producer(chain_id).expect("chain inserted");
        assert_eq!(chain.name, "chain");
        let link = chain.find_child("link").expect("timeremap link");
        assert_eq!(link.attr("mlt_service"), Some("timeremap"));
        assert!(link.get_prop("time_map").unwrap().contains("30=2.5000"));
        assert_eq!(link.get_prop("image_mode").as_deref(), Some("blend"));
        assert_eq!(link.get_prop("pitch").as_deref(), Some("1"));

        // Reverse preset test
        let rev = add_speed_ramp_op(
            &mut proj,
            &json!({
                "media_path": media.to_string_lossy(),
                "preset": "reverse",
                "source_in_s": 0.0,
                "source_out_s": 4.0,
                "output_duration_s": 4.0
            }),
        )
        .unwrap();
        assert_eq!(rev["preset"], json!("reverse"));
        assert!(rev["time_map"].as_str().unwrap().starts_with("0=4.0000;"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn freeze_frame_insert_splits_video_and_syncs_linked_audio() {
        let dir = std::env::temp_dir().join(format!("nle_u_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let media = dir.join("clip.mp4");
        fs::write(&media, b"fake").unwrap();

        let mut proj = make_temp_project(&dir, "p.kdenlive");
        let pid = attach_dummy_clip(&mut proj, &media, "V1", 4.0);
        append_clip_entry(&mut proj, "track_a1", &pid, 0.0, 4.0, None).unwrap();

        let res = add_freeze_frame_op(
            &mut proj,
            &json!({
                "track": "V1",
                "at_tc": 1.5,
                "duration_s": 2.0,
                "mode": "insert",
                "auto_link": true
            }),
        )
        .unwrap();
        assert_eq!(res["status"], json!("freeze_frame_inserted"));
        assert_eq!(res["freeze_frames"], json!(60));
        assert_eq!(res["linked_audio_synced"].as_array().unwrap().len(), 1);
        // V1 should now be 6.0s (4s original + 2s freeze) and A1 should also be 6.0s
        assert!((proj.playlist_duration("track_v1") - 6.0).abs() < 0.05);
        assert!((proj.playlist_duration("track_a1") - 6.0).abs() < 0.05);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lottie_animation_adds_glaxnimate_producer_and_transform() {
        let dir = std::env::temp_dir().join(format!("nle_u_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let lottie = dir.join("badge.json");
        fs::write(&lottie, b"{\"v\":\"5.7.4\",\"fr\":30,\"ip\":0,\"op\":60,\"w\":200,\"h\":200,\"layers\":[]}").unwrap();

        let mut proj = make_temp_project(&dir, "p.kdenlive");
        let res = add_lottie_animation_op(
            &mut proj,
            &json!({
                "lottie_path": lottie.to_string_lossy(),
                "track": "V2",
                "duration_s": 3.0,
                "scale": 0.4,
                "opacity": 0.9
            }),
        )
        .unwrap();
        assert_eq!(res["status"], json!("lottie_animation_added"));
        let pid = res["producer_id"].as_str().unwrap();
        let prod = proj.find_producer(pid).unwrap();
        assert_eq!(prod.get_prop("mlt_service").as_deref(), Some("glaxnimate"));
        assert!(res["transform_filter_id"].is_string());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn censor_color_voice_visualizer_and_reframe_emit_verified_filters() {
        let dir = std::env::temp_dir().join(format!("nle_u_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let media = dir.join("clip.mp4");
        fs::write(&media, b"fake").unwrap();

        let mut proj = make_temp_project(&dir, "p.kdenlive");
        let pid = attach_dummy_clip(&mut proj, &media, "V1", 5.0);
        append_clip_entry(&mut proj, "track_a1", &pid, 0.0, 5.0, None).unwrap();

        // Censor (obscure + pixelize + delogo + spot_remover)
        for mode in ["obscure", "pixelize", "delogo", "spot_remover"] {
            let r = censor_region_op(
                &mut proj,
                &json!({
                    "track": "V1",
                    "entry_index": 0,
                    "mode": mode,
                    "x": 0.2, "y": 0.2, "width": 0.25, "height": 0.2
                }),
            )
            .unwrap();
            assert_eq!(r["status"], json!("censor_region_applied"));
        }

        // Color grade
        let cg = color_grade_op(
            &mut proj,
            &json!({
                "track": "V1",
                "entry_index": 0,
                "preset": "cinematic_warm",
                "vibrance": 0.2
            }),
        )
        .unwrap();
        assert_eq!(cg["status"], json!("color_grade_applied"));
        assert!(cg["filters_count"].as_u64().unwrap() >= 4);

        // Enhance voice
        let ev = enhance_voice_op(
            &mut proj,
            &json!({
                "track": "A1",
                "preset": "podcast",
                "denoise_nr": 12.0
            }),
        )
        .unwrap();
        assert_eq!(ev["status"], json!("voice_chain_applied"));
        assert!(ev["filters_count"].as_u64().unwrap() >= 5);

        // Audio visualizer
        let av = add_audio_visualizer_op(
            &mut proj,
            &json!({
                "track": "V1",
                "style": "spectrum",
                "bands": 24,
                "mirror": true
            }),
        )
        .unwrap();
        assert_eq!(av["mlt_service"], json!("audiospectrum"));

        // Smart reframe (blur_bg + crop_pan)
        let sr1 = smart_reframe_op(
            &mut proj,
            &json!({
                "target_aspect": "9:16",
                "mode": "blur_bg",
                "blur": 6.0
            }),
        )
        .unwrap();
        assert_eq!(sr1["mlt_service"], json!("pillar_echo"));

        let sr2 = smart_reframe_op(
            &mut proj,
            &json!({
                "target_aspect": "9:16",
                "mode": "crop_pan",
                "focus_points": [
                    { "time_s": 0.0, "focus_x": 0.3, "focus_y": 0.5, "zoom": 1.0 },
                    { "time_s": 2.0, "focus_x": 0.7, "focus_y": 0.5, "zoom": 1.1 }
                ]
            }),
        )
        .unwrap();
        assert_eq!(sr2["mlt_service"], json!("qtblend"));
        assert!(sr2["rect"].as_str().unwrap().contains(';'));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_and_relink_roundtrip_on_temp_files() {
        let dir = std::env::temp_dir().join(format!("nle_u_{}", Uuid::new_v4().simple()));
        let src_dir = dir.join("src");
        let alt_dir = dir.join("alt");
        let arch_dir = dir.join("archive_out");
        let moved_dir = dir.join("relocated_media");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&alt_dir).unwrap();
        fs::create_dir_all(&moved_dir).unwrap();

        // Two different files sharing the same basename to test collision handling
        let m1 = src_dir.join("shot.mp4");
        let m2 = alt_dir.join("shot.mp4");
        let unused = src_dir.join("unused.mp4");
        fs::write(&m1, b"video_one_bytes").unwrap();
        fs::write(&m2, b"video_two_bytes_longer").unwrap();
        fs::write(&unused, b"unused_bytes").unwrap();

        let proj_path = src_dir.join("demo.kdenlive");
        let mut proj = make_temp_project(&src_dir, "demo.kdenlive");
        attach_dummy_clip(&mut proj, &m1, "V1", 2.0);
        attach_dummy_clip(&mut proj, &m2, "V1", 2.0);
        // Add an unused producer only in bin
        let mut up = XmlElement::with_attrs("producer", vec![("id", "unused1".into()), ("in", "0".into()), ("out", "29".into())]);
        up.set_prop("length", "30");
        up.set_prop("resource", norm_path(&unused));
        up.set_prop("mlt_service", "avformat-novalidate");
        proj.insert_producer(up);
        proj.append_to_main_bin("unused1", "29");
        proj.save().unwrap();

        // Archive with prune_unused=true
        let arch = archive_project_op(&json!({
            "project_path": proj_path.to_string_lossy(),
            "output_dir": arch_dir.to_string_lossy(),
            "prune_unused": true
        }))
        .unwrap();
        assert_eq!(arch["status"], json!("project_archived"));
        assert_eq!(arch["copied_count"], json!(2));
        assert_eq!(arch["pruned_count"], json!(1));
        assert!(arch_dir.join("media").join("shot.mp4").is_file());
        assert!(arch_dir.join("media").join("shot_2.mp4").is_file());

        // Now break original project's media by moving m1 into moved_dir and relinking
        let m1_moved = moved_dir.join("shot.mp4");
        fs::rename(&m1, &m1_moved).unwrap();
        let dry = relink_media_op(&json!({
            "project_path": proj_path.to_string_lossy(),
            "search_dirs": [moved_dir.to_string_lossy()],
            "include_libraries": false,
            "dry_run": true
        }))
        .unwrap();
        assert_eq!(dry["relinked_count"], json!(1));
        assert_eq!(dry["saved"], json!(false));

        let real = relink_media_op(&json!({
            "project_path": proj_path.to_string_lossy(),
            "search_dirs": [moved_dir.to_string_lossy()],
            "include_libraries": false,
            "dry_run": false
        }))
        .unwrap();
        assert_eq!(real["relinked_count"], json!(1));
        assert_eq!(real["saved"], json!(true));

        let reloaded = MltProject::load(proj_path.to_str().unwrap()).unwrap();
        let val = reloaded.validate(None);
        assert_eq!(val["valid"], json!(true), "validation after relink: {val}");
        let _ = fs::remove_dir_all(&dir);
    }
}
