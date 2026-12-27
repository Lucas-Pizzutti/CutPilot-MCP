use crate::effects::render_exact_project_frame;
use crate::env::{
    default_timeout_s, detect_environment, find_binary, find_export_preset, run_cmd_cancellable,
    run_cmd_timeout,
};
use crate::error::{AppError, AppResult};
use crate::mlt::{is_generative_service, norm_path, MltProject};
use crate::timecode::{exclusive_end_to_inclusive_out, seconds_to_frames, seconds_to_tc};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

fn resolve_comparable_path(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    if let Ok(canon) = fs::canonicalize(&abs) {
        return canon;
    }
    let mut cleaned = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                cleaned.pop();
            }
            other => cleaned.push(other.as_os_str()),
        }
    }
    if let Ok(canon) = fs::canonicalize(&cleaned) {
        return canon;
    }
    let mut tail: Vec<OsString> = Vec::new();
    let mut cur: &Path = &cleaned;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        if let Ok(canon_parent) = fs::canonicalize(parent) {
            let mut result = canon_parent;
            for seg in tail.into_iter().rev() {
                result.push(seg);
            }
            return result;
        }
        cur = parent;
    }
    cleaned
}

pub fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    let pa = resolve_comparable_path(a);
    let pb = resolve_comparable_path(b);
    #[cfg(windows)]
    {
        let norm_win = |p: &Path| -> String {
            let s = p.to_string_lossy().replace('\\', "/");
            if let Some(rest) = s.strip_prefix("//?/UNC/") {
                format!("//{rest}")
            } else if let Some(rest) = s.strip_prefix("//?/") {
                rest.to_string()
            } else {
                s
            }
        };
        norm_win(&pa).eq_ignore_ascii_case(&norm_win(&pb))
    }
    #[cfg(not(windows))]
    {
        pa == pb
    }
}

pub fn is_image_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" | "gif"
    )
}

pub fn probe_media(media_path: &str) -> AppResult<Value> {
    let p = PathBuf::from(media_path);
    if !p.is_file() {
        return Err(AppError::not_found(format!("Arquivo de mídia não encontrado: {}", p.display())));
    }
    let meta = fs::metadata(&p)?;
    let norm = norm_path(&p);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();

    let Some(ffprobe) = find_binary("ffprobe") else {
        return Ok(json!({
            "path": norm,
            "name": name,
            "size_bytes": meta.len(),
            "extension": ext,
            "is_image": is_image_ext(&p),
            "ffprobe_available": false,
            "note": "ffprobe não encontrado. Instale o Kdenlive (winget install KDE.Kdenlive) para metadados completos."
        }));
    };

    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v", "error",
        "-print_format", "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(&p);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_PROBE_TIMEOUT_S", 60),
        "ffprobe",
    )?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("ffprobe falhou: {}", stderr.trim())));
    }

    let parsed: Value = serde_json::from_slice(&out.stdout)?;
    let fmt = parsed.get("format").cloned().unwrap_or(json!({}));
    let dur_s: f64 = fmt
        .get("duration")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);

    let mut video_streams = Vec::new();
    let mut audio_streams = Vec::new();
    if let Some(streams) = parsed.get("streams").and_then(Value::as_array) {
        for st in streams {
            match st.get("codec_type").and_then(Value::as_str) {
                Some("video") => {
                    let raw_w = st.get("width").and_then(Value::as_u64);
                    let raw_h = st.get("height").and_then(Value::as_u64);
                    let rotation = extract_stream_rotation(st);
                    let swapped = rotation.abs() % 180 == 90;
                    let (eff_w, eff_h) = if swapped { (raw_h, raw_w) } else { (raw_w, raw_h) };
                    let st_dur_s: Option<f64> = st
                        .get("duration")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|&d| d > 0.0 && d.is_finite());
                    video_streams.push(json!({
                        "codec": st.get("codec_name"),
                        "width": raw_w,
                        "height": raw_h,
                        "effective_width": eff_w,
                        "effective_height": eff_h,
                        "rotation": rotation,
                        "r_frame_rate": st.get("r_frame_rate"),
                        "avg_frame_rate": st.get("avg_frame_rate"),
                        "pix_fmt": st.get("pix_fmt"),
                        "display_aspect_ratio": st.get("display_aspect_ratio"),
                        "duration_seconds": st_dur_s.map(|d| (d * 10000.0).round() / 10000.0),
                        "nb_frames": st.get("nb_frames"),
                    }));
                }
                Some("audio") => audio_streams.push(json!({
                    "codec": st.get("codec_name"),
                    "channels": st.get("channels"),
                    "sample_rate": st.get("sample_rate"),
                    "channel_layout": st.get("channel_layout"),
                })),
                _ => {}
            }
        }
    }

    let video_dur_s = video_streams
        .first()
        .and_then(|vs| vs.get("duration_seconds"))
        .and_then(Value::as_f64);

    Ok(json!({
        "path": norm,
        "name": name,
        "size_bytes": meta.len(),
        "extension": ext,
        "is_image": is_image_ext(&p),
        "ffprobe_available": true,
        "duration_seconds": (dur_s * 10000.0).round() / 10000.0,
        "video_duration_seconds": video_dur_s,
        "duration_tc": seconds_to_tc(dur_s),
        "format_name": fmt.get("format_name"),
        "bit_rate": fmt.get("bit_rate"),
        "has_video": !video_streams.is_empty(),
        "has_audio": !audio_streams.is_empty(),
        "video_streams": video_streams,
        "audio_streams": audio_streams,
    }))
}

/// Parallel multi-threaded media probing via `std::thread::scope` (capped at 8 concurrent workers).
pub fn probe_batch(paths: &[String]) -> Value {
    let mut results: Vec<Value> = Vec::with_capacity(paths.len());
    for chunk in paths.chunks(8) {
        if crate::is_cancelled() {
            for p in chunk {
                results.push(json!({ "path": p, "error": "Operação cancelada pelo cliente." }));
            }
            continue;
        }
        let chunk_results: Vec<Value> = std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|p| {
                    let path = p.clone();
                    s.spawn(move || match probe_media(&path) {
                        Ok(v) => v,
                        Err(e) => json!({ "path": path, "error": e.to_string() }),
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| json!({ "error": "thread panic" })))
                .collect()
        });
        results.extend(chunk_results);
    }
    json!({
        "count": results.len(),
        "results": results,
    })
}

pub fn detect_silence(media_path: &str, noise_db: f64, min_duration: f64, padding_s: f64) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let p = PathBuf::from(media_path);
    if !p.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", p.display())));
    }

    let probe_info = probe_media(media_path).ok();
    if let Some(ref info) = probe_info {
        if info.get("ffprobe_available").and_then(Value::as_bool) == Some(true)
            && info.get("has_audio").and_then(Value::as_bool) == Some(false)
        {
            return Err(AppError::invalid_arg(
                "O arquivo não possui faixa de áudio para detecção de silêncios.",
            ));
        }
    }

    let filter = format!("silencedetect=noise={noise_db}dB:d={min_duration}");
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-i"])
        .arg(&p)
        .args(["-af", &filter, "-f", "null", "-"]);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_ANALYZE_TIMEOUT_S", 180),
        "ffmpeg detect_silence",
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!(
            "ffmpeg silencedetect falhou: {}",
            tail_str(&stderr, 1000)
        )));
    }

    let log = String::from_utf8_lossy(&out.stderr);
    let mut silences: Vec<(f64, f64, f64)> = Vec::new();
    let mut current_start: Option<f64> = None;

    for line in log.lines() {
        if let Some(val) = extract_number_after(line, "silence_start:") {
            current_start = Some(val);
            continue;
        }
        if let Some(end_s) = extract_number_after(line, "silence_end:") {
            if let Some(start_s) = current_start.take() {
                let dur_s = extract_number_after(line, "silence_duration:").unwrap_or((end_s - start_s).max(0.0));
                silences.push((start_s, end_s, dur_s));
            }
        }
    }

    let total_dur = probe_info
        .as_ref()
        .and_then(|v| v.get("duration_seconds").and_then(Value::as_f64))
        .unwrap_or(0.0);

    // Close trailing silence reaching EOF if ffmpeg did not emit a final silence_end
    if let Some(start_s) = current_start.take() {
        if total_dur > start_s + 0.01 {
            silences.push((start_s, total_dur, (total_dur - start_s).max(0.0)));
        }
    }

    // Build speech segments with optional padding merged so adjacent speech doesn't overlap
    let mut raw_speech: Vec<(f64, f64)> = Vec::new();
    let mut cursor = 0.0f64;
    for &(s_start, s_end, _) in &silences {
        if s_start > cursor + 0.05 {
            raw_speech.push(((cursor - padding_s).max(0.0), (s_start + padding_s).min(if total_dur > 0.0 { total_dur } else { f64::MAX })));
        }
        cursor = s_end;
    }
    if total_dur > cursor + 0.05 {
        raw_speech.push(((cursor - padding_s).max(0.0), total_dur));
    }

    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (st, en) in raw_speech {
        if let Some(last) = merged.last_mut() {
            if st <= last.1 + 0.02 {
                last.1 = last.1.max(en);
                continue;
            }
        }
        if en > st + 0.05 {
            merged.push((st, en));
        }
    }

    let silences_json: Vec<Value> = silences
        .iter()
        .map(|(s, e, d)| json!({
            "start_s": (s * 1000.0).round() / 1000.0,
            "end_s": (e * 1000.0).round() / 1000.0,
            "duration_s": (d * 1000.0).round() / 1000.0,
        }))
        .collect();
    let speech_json: Vec<Value> = merged
        .iter()
        .map(|(s, e)| json!({
            "start_s": (s * 1000.0).round() / 1000.0,
            "end_s": (e * 1000.0).round() / 1000.0,
            "duration_s": ((e - s) * 1000.0).round() / 1000.0,
        }))
        .collect();
    let kept_s: f64 = merged.iter().map(|(s, e)| e - s).sum();

    Ok(json!({
        "media_path": norm_path(&p),
        "noise_db": noise_db,
        "min_duration": min_duration,
        "padding_s": padding_s,
        "total_duration_s": (total_dur * 1000.0).round() / 1000.0,
        "kept_speech_duration_s": (kept_s * 1000.0).round() / 1000.0,
        "removed_duration_s": ((total_dur - kept_s).max(0.0) * 1000.0).round() / 1000.0,
        "silences": silences_json,
        "speech_segments": speech_json,
    }))
}

pub fn detect_scenes(media_path: &str, threshold: f64) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let p = PathBuf::from(media_path);
    if !p.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", p.display())));
    }
    let filter = format!("select='gt(scene,{threshold})',showinfo");
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-i"])
        .arg(&p)
        .args(["-filter:v", &filter, "-f", "null", "-"]);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_ANALYZE_TIMEOUT_S", 180),
        "ffmpeg detect_scenes",
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!(
            "ffmpeg detect_scenes falhou: {}",
            tail_str(&stderr, 1000)
        )));
    }

    let log = String::from_utf8_lossy(&out.stderr);
    let mut cuts = Vec::new();
    for line in log.lines() {
        if line.contains("pts_time:") {
            if let Some(ts) = extract_number_after(line, "pts_time:") {
                cuts.push(json!({
                    "time_s": (ts * 1000.0).round() / 1000.0,
                    "time_tc": seconds_to_tc(ts),
                }));
            }
        }
    }
    Ok(json!({
        "media_path": norm_path(&p),
        "threshold": threshold,
        "scene_count": cuts.len(),
        "scenes": cuts,
    }))
}

pub fn generate_proxy(media_path: &str, output_path: &str, width: u32, hw_accel: &str) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let src = PathBuf::from(media_path);
    if !src.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", src.display())));
    }
    let total_dur_s = probe_media(media_path)
        .ok()
        .and_then(|info| info.get("duration_seconds").and_then(Value::as_f64))
        .unwrap_or(0.0);
    let dst = PathBuf::from(output_path);
    if paths_refer_to_same_file(&src, &dst) {
        return Err(AppError::invalid_arg(
            "output_path não pode ser igual a media_path (proteção contra sobrescrita do arquivo original).",
        ));
    }
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let (encoder, backend) = resolve_video_encoder(hw_accel, "libx264");
    let scale = format!("scale={width}:-2");
    let timeout_s = default_timeout_s("KDENLIVE_MCP_EXPORT_TIMEOUT_S", 600);
    let cancel_flag = crate::current_cancel_flag();

    crate::emit_progress(
        0.0,
        Some(100.0),
        Some(&format!("Gerando proxy ({encoder})...")),
    );

    let run = |enc: &str| -> AppResult<std::process::Output> {
        let mut cmd = Command::new(&ffmpeg);
        let is_vaapi = enc.contains("vaapi");
        cmd.args(["-y", "-hide_banner", "-stats_period", "0.5"]);
        if is_vaapi {
            let vaapi_dev = std::env::var("KDENLIVE_VAAPI_DEVICE")
                .unwrap_or_else(|_| "/dev/dri/renderD128".to_string());
            cmd.args(["-vaapi_device", &vaapi_dev]);
        }
        cmd.arg("-i").arg(&src);
        let vf = if is_vaapi {
            format!("{scale},format=nv12,hwupload")
        } else {
            scale.clone()
        };
        cmd.args(["-vf", &vf, "-c:v", enc]);
        if enc == "libx264" {
            cmd.args(["-preset", "ultrafast", "-crf", "26"]);
        } else if enc.contains("qsv") {
            cmd.args(["-global_quality", "26", "-preset", "veryfast"]);
        } else if enc.contains("nvenc") {
            cmd.args(["-cq", "26", "-preset", "p2"]);
        } else if enc.contains("amf") {
            cmd.args(["-quality", "speed", "-qp_i", "26", "-qp_p", "26"]);
        } else if enc.contains("videotoolbox") {
            cmd.args(["-q:v", "60"]);
        } else if is_vaapi {
            cmd.args(["-qp", "26"]);
        }
        cmd.args(["-c:a", "aac", "-b:a", "96k"]);
        if !is_vaapi {
            cmd.args(["-pix_fmt", "yuv420p"]);
        }
        cmd.args(["-movflags", "+faststart"]);
        cmd.arg(&dst);

        let enc_label = enc.to_string();
        let mut last_pct: f64 = -5.0;
        run_cmd_cancellable(
            &mut cmd,
            timeout_s,
            &format!("ffmpeg generate_proxy ({enc})"),
            cancel_flag.as_deref(),
            Some(move |line: &str| {
                if total_dur_s > 0.05 {
                    if let Some(t_s) = parse_ffmpeg_time_s(line) {
                        let pct = ((t_s / total_dur_s) * 100.0).clamp(0.0, 99.0);
                        if pct >= last_pct + 5.0 {
                            last_pct = pct;
                            let rounded = pct.round();
                            crate::emit_progress(
                                rounded,
                                Some(100.0),
                                Some(&format!("Gerando proxy ({enc_label}): {rounded:.0}%")),
                            );
                        }
                    }
                }
            }),
        )
    };

    let mut used_enc = encoder.clone();
    let mut used_backend = backend.clone();
    let mut out = run(&encoder)?;
    if !out.status.success() && encoder != "libx264" && !crate::is_cancelled() {
        crate::emit_progress(
            5.0,
            Some(100.0),
            Some("Fallback para libx264 (CPU) ao gerar proxy..."),
        );
        out = run("libx264")?;
        used_enc = "libx264".to_string();
        used_backend = "cpu-fallback".to_string();
    }
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("Falha ao gerar proxy: {}", tail_str(&stderr, 1200))));
    }

    crate::emit_progress(100.0, Some(100.0), Some("Proxy concluído"));

    Ok(json!({
        "status": "proxy_created",
        "source": norm_path(&src),
        "proxy_path": norm_path(&dst),
        "width": width,
        "encoder": used_enc,
        "backend": used_backend,
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    }))
}

struct TempDirCleanup(PathBuf);

impl Drop for TempDirCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 2-pass FFmpeg video stabilization (`vidstabdetect` + `vidstabtransform` + light `unsharp`).
pub fn stabilize_video(
    media_path: &str,
    output_path: &str,
    shakiness: u32,
    accuracy: u32,
    smoothing: u32,
    zoom: f64,
    hw_accel: &str,
) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let src = PathBuf::from(media_path);
    if !src.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", src.display())));
    }
    let dst = PathBuf::from(output_path);
    if paths_refer_to_same_file(&src, &dst) {
        return Err(AppError::invalid_arg(
            "output_path não pode ser igual a media_path (proteção contra sobrescrita do arquivo original).",
        ));
    }
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let cwd = std::env::current_dir().ok();
    let src_abs = if src.is_absolute() {
        src.clone()
    } else {
        cwd.as_ref().map(|c| c.join(&src)).unwrap_or_else(|| src.clone())
    };
    let dst_abs = if dst.is_absolute() {
        dst.clone()
    } else {
        cwd.as_ref().map(|c| c.join(&dst)).unwrap_or_else(|| dst.clone())
    };

    let shakiness = shakiness.clamp(1, 10);
    let accuracy = accuracy.clamp(1, 15);
    let smoothing = smoothing.clamp(0, 100);
    let zoom = zoom.clamp(-100.0, 100.0);

    let total_dur_s = probe_media(media_path)
        .ok()
        .and_then(|info| info.get("duration_seconds").and_then(Value::as_f64))
        .unwrap_or(0.0);
    let timeout_s = default_timeout_s("KDENLIVE_MCP_EXPORT_TIMEOUT_S", 600);
    let cancel_flag = crate::current_cancel_flag();

    let tmp_dir = std::env::temp_dir().join(format!(
        "kdenlive_stab_{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&tmp_dir)?;
    let _tmp_guard = TempDirCleanup(tmp_dir.clone());

    crate::emit_progress(
        0.0,
        Some(100.0),
        Some("Estabilizando vídeo (Pass 1/2: análise de movimento)..."),
    );

    // Pass 1 (0..50%): try FFmpeg `vidstabdetect` first
    let detect_vf = format!(
        "vidstabdetect=shakiness={shakiness}:accuracy={accuracy}:result=transforms.trf"
    );
    let mut cmd1 = Command::new(&ffmpeg);
    cmd1.current_dir(&tmp_dir)
        .args(["-y", "-hide_banner", "-stats_period", "0.5", "-i"])
        .arg(&src_abs)
        .args(["-vf", &detect_vf, "-f", "null", "-"]);
    let mut last_pct1: f64 = -5.0;
    let out1 = run_cmd_cancellable(
        &mut cmd1,
        timeout_s,
        "ffmpeg stabilize_video pass 1 (vidstabdetect)",
        cancel_flag.as_deref(),
        Some(move |line: &str| {
            if total_dur_s > 0.05 {
                if let Some(t_s) = parse_ffmpeg_time_s(line) {
                    let pct = ((t_s / total_dur_s) * 50.0).clamp(0.0, 49.0);
                    if pct >= last_pct1 + 5.0 {
                        last_pct1 = pct;
                        let rounded = pct.round();
                        crate::emit_progress(
                            rounded,
                            Some(100.0),
                            Some(&format!("Estabilizando vídeo (Pass 1/2): {rounded:.0}%")),
                        );
                    }
                }
            }
        }),
    )?;

    let (encoder, backend) = resolve_video_encoder(hw_accel, "libx264");
    let ext = dst_abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let supports_faststart = matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "3gp");

    if !out1.status.success() {
        let stderr1 = String::from_utf8_lossy(&out1.stderr);
        let missing_ffmpeg_vidstab = stderr1.contains("No such filter")
            && stderr1.contains("vidstabdetect");
        if !missing_ffmpeg_vidstab {
            return Err(AppError::process(format!(
                "ffmpeg vidstabdetect (Pass 1) falhou: {}",
                tail_str(&stderr1, 1200)
            )));
        }

        // Fallback 1: MLT native 2-pass `vidstab` via `melt` (ships with Kdenlive Windows/Linux/macOS!)
        if let Some(melt) = find_binary("melt") {
            let stab_mlt = tmp_dir.join("stab_pass1.mlt");
            let trf_path = tmp_dir.join("transforms.trf");
            let probe_fps = probe_media(media_path)
                .ok()
                .and_then(|info| {
                    info.get("video_streams")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(crate::tools::select_video_fps)
                        .map(|(n, d)| n as f64 / d.max(1) as f64)
                })
                .filter(|&f| f > 0.0 && f.is_finite())
                .unwrap_or(30.0);
            let expected_frames = (total_dur_s * probe_fps).max(1.0);

            crate::emit_progress(
                5.0,
                Some(100.0),
                Some("FFmpeg sem libvidstab — usando MLT vidstab (Pass 1/2: análise)..."),
            );
            let mut m1 = Command::new(&melt);
            m1.current_dir(&tmp_dir)
                .arg(&src_abs)
                .args([
                    "-attach",
                    "vidstab",
                    &format!("filename={}", norm_path(&trf_path)),
                    &format!("shakiness={shakiness}"),
                    &format!("accuracy={accuracy}"),
                    &format!("smoothing={smoothing}"),
                    &format!("zoom={}", zoom.round() as i32),
                    "optzoom=1",
                    "-consumer",
                    &format!("xml:{}", norm_path(&stab_mlt)),
                    "all=1",
                    "real_time=-1",
                ]);
            let mut last_m1: f64 = 0.0;
            let mout1 = run_cmd_cancellable(
                &mut m1,
                timeout_s,
                "melt vidstab pass 1",
                cancel_flag.as_deref(),
                Some(move |line: &str| {
                    if let Some(p) = parse_melt_progress_pct(line, expected_frames) {
                        let scaled = (p * 0.5).clamp(5.0, 49.0);
                        if scaled >= last_m1 + 5.0 {
                            last_m1 = scaled;
                            let r = scaled.round();
                            crate::emit_progress(
                                r,
                                Some(100.0),
                                Some(&format!("MLT vidstab (Pass 1/2): {r:.0}%")),
                            );
                        }
                    }
                }),
            )?;

            if mout1.status.success() && stab_mlt.is_file() {
                crate::emit_progress(
                    50.0,
                    Some(100.0),
                    Some("MLT vidstab (Pass 2/2: renderizando vídeo estabilizado)..."),
                );
                let run_melt_pass2 = |enc: &str| -> AppResult<std::process::Output> {
                    let mut m2 = Command::new(&melt);
                    m2.current_dir(&tmp_dir)
                        .arg(&stab_mlt)
                        .arg("-consumer")
                        .arg(format!("avformat:{}", dst_abs.display()))
                        .arg(format!("vcodec={enc}"))
                        .arg("acodec=aac")
                        .arg("ab=192k")
                        .arg("real_time=-1")
                        .arg("threads=0");
                    if enc == "libx264" {
                        m2.args(["crf=18", "preset=medium", "pix_fmt=yuv420p"]);
                    } else if enc.contains("qsv") {
                        m2.args(["global_quality=20", "preset=fast", "pix_fmt=yuv420p"]);
                    } else if enc.contains("nvenc") {
                        m2.args(["cq=20", "preset=p4", "pix_fmt=yuv420p"]);
                    } else if enc.contains("amf") {
                        m2.args(["quality=balanced", "qp_i=20", "qp_p=20", "pix_fmt=yuv420p"]);
                    } else if enc.contains("videotoolbox") {
                        m2.args(["q:v=65", "pix_fmt=yuv420p"]);
                    } else if enc.contains("vaapi") {
                        let vaapi_dev = std::env::var("KDENLIVE_VAAPI_DEVICE")
                            .unwrap_or_else(|_| "/dev/dri/renderD128".to_string());
                        m2.arg(format!("vaapi_device={vaapi_dev}"))
                            .arg("hwaccel=vaapi")
                            .arg("qp=20");
                    }
                    if supports_faststart {
                        m2.arg("movflags=+faststart");
                    }
                    let enc_label = enc.to_string();
                    let mut last_m2: f64 = 45.0;
                    run_cmd_cancellable(
                        &mut m2,
                        timeout_s,
                        &format!("melt vidstab pass 2 ({enc})"),
                        cancel_flag.as_deref(),
                        Some(move |line: &str| {
                            if let Some(p) = parse_melt_progress_pct(line, expected_frames) {
                                let scaled = (50.0 + p * 0.5).clamp(50.0, 99.0);
                                if scaled >= last_m2 + 5.0 {
                                    last_m2 = scaled;
                                    let r = scaled.round();
                                    crate::emit_progress(
                                        r,
                                        Some(100.0),
                                        Some(&format!("MLT vidstab (Pass 2/2, {enc_label}): {r:.0}%")),
                                    );
                                }
                            }
                        }),
                    )
                };

                let mut used_enc = encoder.clone();
                let mut used_backend = backend.clone();
                let mut mout2 = run_melt_pass2(&encoder)?;
                if !mout2.status.success() && encoder != "libx264" && !crate::is_cancelled() {
                    crate::emit_progress(
                        55.0,
                        Some(100.0),
                        Some("Fallback para libx264 (CPU) no MLT vidstab (Pass 2/2)..."),
                    );
                    mout2 = run_melt_pass2("libx264")?;
                    used_enc = "libx264".to_string();
                    used_backend = "cpu-fallback".to_string();
                }
                if mout2.status.success() && dst_abs.is_file() {
                    crate::emit_progress(100.0, Some(100.0), Some("Estabilização concluída (MLT vidstab)"));
                    return Ok(json!({
                        "status": "stabilized",
                        "engine": "melt_vidstab",
                        "source": norm_path(&src),
                        "output_path": norm_path(&dst),
                        "shakiness": shakiness,
                        "accuracy": accuracy,
                        "smoothing": smoothing,
                        "zoom": zoom,
                        "encoder": used_enc,
                        "backend": used_backend,
                        "size_bytes": fs::metadata(&dst_abs).map(|m| m.len()).unwrap_or(0),
                    }));
                }
            }
        }

        // Fallback 2: FFmpeg built-in single-pass `deshake` filter (universal fallback)
        crate::emit_progress(
            15.0,
            Some(100.0),
            Some("Usando fallback FFmpeg deshake para estabilização..."),
        );
        let run_deshake = |enc: &str| -> AppResult<std::process::Output> {
            let mut cmd_d = Command::new(&ffmpeg);
            let is_vaapi = enc.contains("vaapi");
            cmd_d.args(["-y", "-hide_banner", "-stats_period", "0.5"]);
            if is_vaapi {
                let vaapi_dev = std::env::var("KDENLIVE_VAAPI_DEVICE")
                    .unwrap_or_else(|_| "/dev/dri/renderD128".to_string());
                cmd_d.args(["-vaapi_device", &vaapi_dev]);
            }
            cmd_d.arg("-i").arg(&src_abs);
            let vf = if is_vaapi {
                "deshake,format=nv12,hwupload"
            } else {
                "deshake"
            };
            cmd_d.args(["-vf", vf, "-c:v", enc]);
            if enc == "libx264" {
                cmd_d.args(["-preset", "medium", "-crf", "18"]);
            } else if enc.contains("qsv") {
                cmd_d.args(["-global_quality", "20", "-preset", "fast"]);
            } else if enc.contains("nvenc") {
                cmd_d.args(["-cq", "20", "-preset", "p4"]);
            } else if enc.contains("amf") {
                cmd_d.args(["-quality", "balanced", "-qp_i", "20", "-qp_p", "20"]);
            } else if enc.contains("videotoolbox") {
                cmd_d.args(["-q:v", "65"]);
            } else if is_vaapi {
                cmd_d.args(["-qp", "20"]);
            }
            cmd_d.args(["-c:a", "copy"]);
            if !is_vaapi {
                cmd_d.args(["-pix_fmt", "yuv420p"]);
            }
            if supports_faststart {
                cmd_d.args(["-movflags", "+faststart"]);
            }
            cmd_d.arg(&dst_abs);
            let mut last_d: f64 = 10.0;
            run_cmd_cancellable(
                &mut cmd_d,
                timeout_s,
                &format!("ffmpeg deshake ({enc})"),
                cancel_flag.as_deref(),
                Some(move |line: &str| {
                    if total_dur_s > 0.05 {
                        if let Some(t_s) = parse_ffmpeg_time_s(line) {
                            let pct = ((t_s / total_dur_s) * 95.0).clamp(15.0, 99.0);
                            if pct >= last_d + 5.0 {
                                last_d = pct;
                                crate::emit_progress(
                                    pct.round(),
                                    Some(100.0),
                                    Some(&format!("Estabilizando vídeo (deshake): {:.0}%", pct.round())),
                                );
                            }
                        }
                    }
                }),
            )
        };
        let mut used_enc = encoder.clone();
        let mut used_backend = backend;
        let mut out_d = run_deshake(&encoder)?;
        if !out_d.status.success() && encoder != "libx264" && !crate::is_cancelled() {
            out_d = run_deshake("libx264")?;
            used_enc = "libx264".to_string();
            used_backend = "cpu-fallback".to_string();
        }
        if !out_d.status.success() {
            let stderr_d = String::from_utf8_lossy(&out_d.stderr);
            return Err(AppError::process(format!(
                "Estabilização falhou (ffmpeg sem vidstabdetect e fallback deshake falhou): {}",
                tail_str(&stderr_d, 1200)
            )));
        }
        crate::emit_progress(100.0, Some(100.0), Some("Estabilização concluída (deshake)"));
        return Ok(json!({
            "status": "stabilized",
            "engine": "ffmpeg_deshake",
            "source": norm_path(&src),
            "output_path": norm_path(&dst),
            "shakiness": shakiness,
            "accuracy": accuracy,
            "smoothing": smoothing,
            "zoom": zoom,
            "encoder": used_enc,
            "backend": used_backend,
            "warning": "Fallback para o filtro FFmpeg 'deshake' utilizado (libvidstab/MLT vidstab indisponíveis): os parâmetros shakiness, accuracy, smoothing e zoom não são aplicados pelo filtro deshake.",
            "size_bytes": fs::metadata(&dst_abs).map(|m| m.len()).unwrap_or(0),
        }));
    }

    crate::emit_progress(
        50.0,
        Some(100.0),
        Some("Estabilizando vídeo (Pass 2/2: aplicando estabilização)..."),
    );

    // Pass 2 (50..100%): apply transform + unsharp, with automatic GPU->CPU fallback
    let base_vf = format!(
        "vidstabtransform=input=transforms.trf:smoothing={smoothing}:zoom={zoom}:interpol=bicubic,unsharp=5:5:0.8:3:3:0.4"
    );

    let run_pass2 = |enc: &str| -> AppResult<std::process::Output> {
        let mut cmd2 = Command::new(&ffmpeg);
        let is_vaapi = enc.contains("vaapi");
        cmd2.current_dir(&tmp_dir)
            .args(["-y", "-hide_banner", "-stats_period", "0.5"]);
        if is_vaapi {
            let vaapi_dev = std::env::var("KDENLIVE_VAAPI_DEVICE")
                .unwrap_or_else(|_| "/dev/dri/renderD128".to_string());
            cmd2.args(["-vaapi_device", &vaapi_dev]);
        }
        cmd2.arg("-i").arg(&src_abs);
        let vf = if is_vaapi {
            format!("{base_vf},format=nv12,hwupload")
        } else {
            base_vf.clone()
        };
        cmd2.args(["-vf", &vf, "-c:v", enc]);
        if enc == "libx264" {
            cmd2.args(["-preset", "medium", "-crf", "18"]);
        } else if enc.contains("qsv") {
            cmd2.args(["-global_quality", "20", "-preset", "fast"]);
        } else if enc.contains("nvenc") {
            cmd2.args(["-cq", "20", "-preset", "p4"]);
        } else if enc.contains("amf") {
            cmd2.args(["-quality", "balanced", "-qp_i", "20", "-qp_p", "20"]);
        } else if enc.contains("videotoolbox") {
            cmd2.args(["-q:v", "65"]);
        } else if is_vaapi {
            cmd2.args(["-qp", "20"]);
        }
        cmd2.args(["-c:a", "copy"]);
        if !is_vaapi {
            cmd2.args(["-pix_fmt", "yuv420p"]);
        }
        if supports_faststart {
            cmd2.args(["-movflags", "+faststart"]);
        }
        cmd2.arg(&dst_abs);

        let enc_label = enc.to_string();
        let mut last_pct2: f64 = 45.0;
        run_cmd_cancellable(
            &mut cmd2,
            timeout_s,
            &format!("ffmpeg stabilize_video pass 2 ({enc})"),
            cancel_flag.as_deref(),
            Some(move |line: &str| {
                if total_dur_s > 0.05 {
                    if let Some(t_s) = parse_ffmpeg_time_s(line) {
                        let pct = (50.0 + (t_s / total_dur_s) * 50.0).clamp(50.0, 99.0);
                        if pct >= last_pct2 + 5.0 {
                            last_pct2 = pct;
                            let rounded = pct.round();
                            crate::emit_progress(
                                rounded,
                                Some(100.0),
                                Some(&format!(
                                    "Estabilizando vídeo (Pass 2/2, {enc_label}): {rounded:.0}%"
                                )),
                            );
                        }
                    }
                }
            }),
        )
    };

    let mut used_enc = encoder.clone();
    let mut used_backend = backend;
    let mut out2 = run_pass2(&encoder)?;
    if !out2.status.success() && encoder != "libx264" && !crate::is_cancelled() {
        crate::emit_progress(
            55.0,
            Some(100.0),
            Some("Fallback para libx264 (CPU) na estabilização (Pass 2/2)..."),
        );
        out2 = run_pass2("libx264")?;
        used_enc = "libx264".to_string();
        used_backend = "cpu-fallback".to_string();
    }
    if !out2.status.success() {
        let stderr = String::from_utf8_lossy(&out2.stderr);
        return Err(AppError::process(format!(
            "ffmpeg vidstabtransform (Pass 2) falhou: {}",
            tail_str(&stderr, 1200)
        )));
    }

    crate::emit_progress(100.0, Some(100.0), Some("Estabilização concluída"));

    Ok(json!({
        "status": "stabilized",
        "engine": "ffmpeg_vidstab",
        "source": norm_path(&src),
        "output_path": norm_path(&dst),
        "shakiness": shakiness,
        "accuracy": accuracy,
        "smoothing": smoothing,
        "zoom": zoom,
        "encoder": used_enc,
        "backend": used_backend,
        "size_bytes": fs::metadata(&dst_abs).map(|m| m.len()).unwrap_or(0),
    }))
}

/// Instant lossless stream-copy cut (`ffmpeg -c copy`). Zero re-encoding.
pub fn lossless_cut(media_path: &str, output_path: &str, start_s: f64, end_s: Option<f64>) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let src = PathBuf::from(media_path);
    if !src.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", src.display())));
    }
    let dst = PathBuf::from(output_path);
    if paths_refer_to_same_file(&src, &dst) {
        return Err(AppError::invalid_arg(
            "output_path não pode ser igual a media_path (proteção contra sobrescrita do arquivo original).",
        ));
    }
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner"]);
    if start_s > 0.0 {
        cmd.args(["-ss", &format!("{start_s:.3}")]);
    }
    cmd.arg("-i").arg(&src);
    if let Some(en) = end_s {
        if en <= start_s {
            return Err(AppError::invalid_arg("end_tc deve ser maior que start_tc."));
        }
        let dur = en - start_s;
        cmd.args(["-t", &format!("{dur:.3}")]);
    }
    cmd.args(["-c", "copy", "-avoid_negative_ts", "make_zero"]);
    cmd.arg(&dst);

    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 120),
        "ffmpeg lossless_cut",
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("lossless_cut falhou: {}", tail_str(&stderr, 1200))));
    }

    Ok(json!({
        "status": "lossless_cut_done",
        "source": norm_path(&src),
        "output_path": norm_path(&dst),
        "start_s": (start_s * 1000.0).round() / 1000.0,
        "end_s": end_s.map(|e| (e * 1000.0).round() / 1000.0),
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    }))
}

pub fn extract_audio(media_path: &str, output_path: &str, format: &str, sample_rate: u32, mono: bool) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let src = PathBuf::from(media_path);
    if !src.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", src.display())));
    }
    if let Ok(info) = probe_media(media_path) {
        if info.get("ffprobe_available").and_then(Value::as_bool) == Some(true)
            && info.get("has_audio").and_then(Value::as_bool) == Some(false)
        {
            return Err(AppError::invalid_arg(
                "O arquivo não possui faixa de áudio para extração.",
            ));
        }
    }
    let dst = PathBuf::from(output_path);
    if paths_refer_to_same_file(&src, &dst) {
        return Err(AppError::invalid_arg(
            "output_path não pode ser igual a media_path (proteção contra sobrescrita do arquivo original).",
        ));
    }
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner", "-i"]).arg(&src).arg("-vn");
    match format.to_lowercase().as_str() {
        "wav" => { cmd.args(["-c:a", "pcm_s16le"]); }
        "flac" => { cmd.args(["-c:a", "flac"]); }
        "mp3" => { cmd.args(["-c:a", "libmp3lame", "-q:a", "2"]); }
        "aac" | "m4a" => { cmd.args(["-c:a", "aac", "-b:a", "192k"]); }
        other => { return Err(AppError::invalid_arg(format!("Formato de áudio não suportado: {other}"))); }
    }
    cmd.args(["-ar", &sample_rate.to_string()]);
    if mono {
        cmd.args(["-ac", "1"]);
    }
    cmd.arg(&dst);

    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 120),
        "ffmpeg extract_audio",
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("extract_audio falhou: {}", tail_str(&stderr, 1200))));
    }

    Ok(json!({
        "status": "audio_extracted",
        "source": norm_path(&src),
        "output_path": norm_path(&dst),
        "format": format,
        "sample_rate": sample_rate,
        "mono": mono,
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    }))
}

pub fn render_preview(project_path: &str, output_path: &str, time_s: f64, fps: f64) -> AppResult<Value> {
    let melt = find_binary("melt")
        .ok_or_else(|| AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let dst = PathBuf::from(output_path);
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let frame = (time_s.max(0.0) * fps).round() as u64;
    render_exact_project_frame(&melt, project_path, &dst, frame)?;
    Ok(json!({
        "status": "preview_rendered",
        "output_path": norm_path(&dst),
        "time_s": (time_s * 1000.0).round() / 1000.0,
        "frame": frame,
    }))
}

pub fn generate_filmstrip(media_path: &str, output_path: &str, cols: u32, rows: u32, thumb_width: u32) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let src = PathBuf::from(media_path);
    if !src.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", src.display())));
    }
    let dst = PathBuf::from(output_path);
    if paths_refer_to_same_file(&src, &dst) {
        return Err(AppError::invalid_arg(
            "output_path não pode ser igual a media_path (proteção contra sobrescrita do arquivo original).",
        ));
    }
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let total_dur = probe_media(media_path)?
        .get("duration_seconds")
        .and_then(Value::as_f64)
        .unwrap_or(10.0)
        .max(0.5);
    let c = cols.clamp(1, 10);
    let r = rows.clamp(1, 10);
    let thumb_width = thumb_width.clamp(32, 3840);
    let total_frames = (c * r).max(1);
    let fps_rate = (total_frames as f64 / total_dur).max(0.05);
    let vf = format!("fps={fps_rate:.4},scale={thumb_width}:-1,tile={c}x{r}");

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner", "-i"])
        .arg(&src)
        .args(["-vf", &vf, "-frames:v", "1"])
        .arg(&dst);
    let out = run_cmd_timeout(
        &mut cmd,
        default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 120),
        "ffmpeg generate_filmstrip",
    )?;
    if !out.status.success() || !dst.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("filmstrip falhou: {}", tail_str(&stderr, 1200))));
    }
    Ok(json!({
        "status": "filmstrip_created",
        "source": norm_path(&src),
        "output_path": norm_path(&dst),
        "grid": format!("{c}x{r}"),
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    }))
}

#[allow(clippy::too_many_arguments)]
pub fn export_video(
    project_path: &str,
    output_path: &str,
    preset_name: Option<&str>,
    vcodec_override: Option<&str>,
    acodec_override: Option<&str>,
    crf_override: Option<i32>,
    preset_override: Option<&str>,
    audio_bitrate_override: Option<&str>,
    pix_fmt_override: Option<&str>,
    hw_accel: &str,
    in_s: Option<f64>,
    out_s: Option<f64>,
    fps: f64,
    total_duration_s: f64,
    soft_sub_track: Option<&str>,
) -> AppResult<Value> {
    let dst = PathBuf::from(output_path);
    let proj_p = Path::new(project_path);
    if paths_refer_to_same_file(proj_p, &dst) {
        return Err(AppError::invalid_arg(
            "output_path não pode sobrescrever project_path (proteção contra sobrescrita do arquivo de projeto).",
        ));
    }
    if let Ok(proj) = MltProject::load(project_path) {
        for el in proj.root.child_elements() {
            if el.name != "producer" && el.name != "chain" {
                continue;
            }
            if el.attr("id") == Some("black_track") {
                continue;
            }
            let service = el.get_prop("mlt_service").unwrap_or_default();
            if is_generative_service(&service) {
                continue;
            }
            if let Some(raw_res) = el.get_prop("resource") {
                let resolved = proj.resolve_resource_path(&raw_res);
                if !resolved.is_empty() && paths_refer_to_same_file(Path::new(&resolved), &dst) {
                    return Err(AppError::invalid_arg(format!(
                        "output_path não pode sobrescrever uma mídia de entrada do projeto ('{resolved}')."
                    )));
                }
            }
            if let Some(raw_warp) = el.get_prop("warp_resource") {
                let resolved = proj.resolve_resource_path(&raw_warp);
                if !resolved.is_empty() && paths_refer_to_same_file(Path::new(&resolved), &dst) {
                    return Err(AppError::invalid_arg(format!(
                        "output_path não pode sobrescrever uma mídia de entrada do projeto ('{resolved}')."
                    )));
                }
            }
        }
    }

    let melt = find_binary("melt").ok_or_else(|| {
        AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive")
    })?;
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    // Optional partial-range export via temporary wrapper MLT XML (never mutates original project).
    let mut temp_wrapper: Option<PathBuf> = None;
    let mut range_info: Option<Value> = None;
    let render_target: PathBuf = if in_s.is_some() || out_s.is_some() {
        let start = in_s.unwrap_or(0.0).max(0.0);
        let end = out_s.unwrap_or(total_duration_s.max(start + 0.04));
        if end <= start {
            return Err(AppError::invalid_arg(format!(
                "out_tc ({end:.3}s) deve ser maior que in_tc ({start:.3}s)."
            )));
        }
        let in_f = seconds_to_frames(start, fps);
        let out_f = exclusive_end_to_inclusive_out(in_f, end, fps);
        let proj_norm = norm_path(Path::new(project_path));
        let escaped = proj_norm
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;");
        let wrapper_path = std::env::temp_dir().join(format!(
            "kdenlive_range_{}.mlt",
            uuid::Uuid::new_v4().simple()
        ));
        let wrapper_xml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
             <mlt LC_NUMERIC=\"C\">\n\
               <producer id=\"src\">\n\
                 <property name=\"resource\">{escaped}</property>\n\
                 <property name=\"mlt_service\">xml</property>\n\
               </producer>\n\
               <playlist id=\"pl\">\n\
                 <entry producer=\"src\" in=\"{in_f}\" out=\"{out_f}\"/>\n\
               </playlist>\n\
             </mlt>\n"
        );
        fs::write(&wrapper_path, wrapper_xml)?;
        range_info = Some(json!({
            "in_s": (start * 1000.0).round() / 1000.0,
            "out_s": (end * 1000.0).round() / 1000.0,
            "in_frame": in_f,
            "out_frame": out_f,
        }));
        temp_wrapper = Some(wrapper_path.clone());
        wrapper_path
    } else {
        PathBuf::from(project_path)
    };

    let exp = preset_name.and_then(find_export_preset);
    let base_vcodec = vcodec_override
        .or_else(|| exp.map(|p| p.vcodec_cpu))
        .unwrap_or("libx264");
    let acodec = acodec_override
        .or_else(|| exp.map(|p| p.acodec))
        .unwrap_or("aac");
    let crf = crf_override.or_else(|| exp.map(|p| p.crf)).unwrap_or(20);
    let enc_preset = preset_override
        .or_else(|| exp.map(|p| p.preset))
        .unwrap_or("medium");
    let ab = audio_bitrate_override
        .or_else(|| exp.map(|p| p.audio_bitrate))
        .unwrap_or("192k");
    let pix_fmt = pix_fmt_override.unwrap_or("yuv420p");
    let ext = dst
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let supports_faststart = matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "3gp");

    let (chosen_vcodec, backend) = if vcodec_override.is_some() {
        (base_vcodec.to_string(), "explicit".to_string())
    } else {
        resolve_video_encoder(hw_accel, base_vcodec)
    };

    let expected_dur_s = match (in_s, out_s) {
        (Some(s), Some(e)) => (e - s).max(0.04),
        (Some(s), None) => (total_duration_s - s).max(0.04),
        (None, Some(e)) => e.max(0.04),
        (None, None) => total_duration_s.max(0.0),
    };
    let expected_frames = (expected_dur_s * fps.max(1.0)).round().max(0.0);

    let timeout_s = default_timeout_s("KDENLIVE_MCP_EXPORT_TIMEOUT_S", 600);
    let cancel_flag = crate::current_cancel_flag();
    crate::emit_progress(
        0.0,
        Some(100.0),
        Some(&format!("Exportando vídeo ({chosen_vcodec})...")),
    );

    // Clamp full-project export to the exact video timeline out frame so any slightly longer
    // audio track never produces trailing MLT checkerboard transparency frames.
    let full_clamp_out_f: Option<u64> =
        if in_s.is_none() && out_s.is_none() && total_duration_s > 0.0 {
            let frames = seconds_to_frames(total_duration_s, fps);
            if frames > 0 {
                Some(frames - 1)
            } else {
                None
            }
        } else {
            None
        };

    struct TempVideo(PathBuf);
    impl Drop for TempVideo {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let mut render_tmp = None;
    let mut mux = None;
    if let Some(sub) = soft_sub_track {
        let path = Path::new(sub);
        if !path.is_file()
            || paths_refer_to_same_file(path, &dst)
            || !matches!(
                path.extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "srt" | "ass"
            )
        {
            return Err(AppError::invalid_arg(
                "soft_sub_track requer arquivo .srt ou .ass separado",
            ));
        }
        let codec = match ext.as_str() {
            "mp4" | "mov" | "m4v" => "mov_text",
            "mkv" => "copy",
            "webm" => "webvtt",
            _ => {
                return Err(AppError::invalid_arg(
                    "Contêiner incompatível com soft_sub_track",
                ))
            }
        };
        let temporary =
            || TempVideo(dst.with_file_name(format!("{}.{}", uuid::Uuid::new_v4(), ext)));
        render_tmp = Some(temporary());
        mux = Some((
            temporary(),
            path,
            codec,
            find_binary("ffmpeg").ok_or_else(|| AppError::missing_tool("ffmpeg"))?,
        ));
    }
    let render_dst = render_tmp.as_ref().map_or(&dst, |tmp| &tmp.0);
    let run_melt = |vc: &str| -> AppResult<std::process::Output> {
        let mut cmd = Command::new(&melt);
        cmd.env("LC_ALL", "C").arg(&render_target);
        if let Some(out_f) = full_clamp_out_f {
            cmd.arg("in=0").arg(format!("out={out_f}"));
        }
        cmd.arg("-consumer")
            .arg(format!("avformat:{}", render_dst.display()))
            .arg(format!("vcodec={vc}"))
            .arg(format!("acodec={acodec}"))
            .arg(format!("ab={ab}"))
            .arg("real_time=-1")
            .arg("threads=0");

        let is_vaapi = vc.contains("vaapi");
        if !pix_fmt.is_empty() && !is_vaapi {
            cmd.arg(format!("pix_fmt={pix_fmt}"));
        }
        if supports_faststart {
            cmd.arg("movflags=+faststart");
        }

        if vc.contains("qsv") {
            cmd.arg(format!("global_quality={crf}")).arg("preset=fast");
        } else if vc.contains("nvenc") {
            cmd.arg(format!("cq={crf}")).arg("preset=p4");
        } else if vc.contains("amf") {
            cmd.arg(format!("qp_i={crf}"))
                .arg(format!("qp_p={crf}"))
                .arg("quality=balanced");
        } else if vc.contains("videotoolbox") {
            let qv = (100 - crf * 2).clamp(35, 85);
            cmd.arg(format!("q:v={qv}"));
        } else if is_vaapi {
            let vaapi_dev = std::env::var("KDENLIVE_VAAPI_DEVICE")
                .unwrap_or_else(|_| "/dev/dri/renderD128".to_string());
            cmd.arg(format!("vaapi_device={vaapi_dev}"))
                .arg("hwaccel=vaapi")
                .arg(format!("qp={crf}"));
        } else if vc == "libvpx-vp9" {
            cmd.arg(format!("crf={crf}")).arg("b=0");
        } else {
            cmd.arg(format!("crf={crf}"))
                .arg(format!("preset={enc_preset}"));
        }

        let vc_label = vc.to_string();
        let mut last_pct: f64 = -5.0;
        run_cmd_cancellable(
            &mut cmd,
            timeout_s,
            &format!("melt export_video ({vc})"),
            cancel_flag.as_deref(),
            Some(move |line: &str| {
                if let Some(pct) = parse_melt_progress_pct(line, expected_frames) {
                    if pct >= last_pct + 5.0 {
                        last_pct = pct;
                        let rounded = pct.round();
                        crate::emit_progress(
                            rounded,
                            Some(100.0),
                            Some(&format!("Exportando vídeo ({vc_label}): {rounded:.0}%")),
                        );
                    }
                }
            }),
        )
    };

    let mut used_vc = chosen_vcodec.clone();
    let mut used_backend = backend;
    let mut out = run_melt(&chosen_vcodec);

    if let Ok(ref o) = out {
        if !o.status.success() && chosen_vcodec != base_vcodec && !crate::is_cancelled() {
            crate::emit_progress(
                5.0,
                Some(100.0),
                Some(&format!("Fallback para {base_vcodec} (CPU) ao exportar...")),
            );
            // Automatic fallback to CPU encoder if HW encoder isn't compiled into melt's avformat
            out = run_melt(base_vcodec);
            used_vc = base_vcodec.to_string();
            used_backend = "cpu-fallback".to_string();
        }
    }

    if let Some(ref w) = temp_wrapper {
        let _ = fs::remove_file(w);
    }

    let out = out?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!(
            "melt falhou ao exportar: {}",
            tail_str(&stderr, 1500)
        )));
    }

    if let Some((tmp, sub, codec, ffmpeg)) = mux {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-nostdin", "-v", "error", "-i"])
            .arg(render_dst)
            .arg("-itsoffset")
            .arg((-in_s.unwrap_or(0.)).to_string())
            .arg("-i")
            .arg(sub)
            .args([
                "-map", "0:v", "-map", "0:a?", "-map", "1:s:0", "-c", "copy", "-c:s", codec,
            ]);
        let length = out_s.unwrap_or(total_duration_s) - in_s.unwrap_or(0.);
        if length > 0. {
            cmd.arg("-t").arg(length.to_string());
        }
        cmd.arg(&tmp.0);
        let o = run_cmd_timeout(&mut cmd, 600, "ffmpeg soft-sub")?;
        if !o.status.success() {
            return Err(AppError::process(
                String::from_utf8_lossy(&o.stderr).to_string(),
            ));
        }
        fs::rename(&tmp.0, &dst)?;
    }
    crate::emit_progress(100.0, Some(100.0), Some("Exportação concluída"));

    let mut resp = json!({
        "status": "exported",
        "project_path": norm_path(Path::new(project_path)),
        "output_path": norm_path(&dst),
        "vcodec": used_vc,
        "acodec": acodec,
        "backend": used_backend,
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    });
    if let Some(sub) = soft_sub_track {
        resp["soft_sub_track"] = json!(sub);
    }
    if let Some(r) = range_info {
        resp["range"] = r;
    }
    Ok(resp)
}

pub fn open_in_app(project_path: &str) -> AppResult<Value> {
    let kdenlive = find_binary("kdenlive")
        .ok_or_else(|| AppError::missing_tool("Kdenlive não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let p = PathBuf::from(project_path);
    if !p.is_file() {
        return Err(AppError::not_found(format!("Projeto não encontrado: {}", p.display())));
    }
    let mut upgraded_to_gui_1_1 = false;
    let mut gui_warnings: Vec<String> = Vec::new();
    if let Ok(mut proj) = crate::mlt::MltProject::load(project_path) {
        if proj.upgrade_to_gui_1_1() {
            proj.save()?;
            upgraded_to_gui_1_1 = true;
        }
        let unsupported = proj.gui_unsupported_filter_services();
        if !unsupported.is_empty() {
            gui_warnings.push(format!(
                "O projeto usa filtro(s) {} (renderizados via melt, mas a GUI do Kdenlive pode oferecer remover ao abrir).",
                unsupported.join(", ")
            ));
        }
    }
    Command::new(&kdenlive)
        .arg(&p)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(json!({
        "status": "launched",
        "kdenlive": kdenlive.to_string_lossy().replace('\\', "/"),
        "project_path": norm_path(&p),
        "upgraded_to_gui_1_1": upgraded_to_gui_1_1,
        "gui_warnings": gui_warnings,
    }))
}

fn resolve_video_encoder(hw_accel: &str, cpu_fallback: &str) -> (String, String) {
    let mode = hw_accel.trim().to_lowercase();
    let is_hevc = cpu_fallback == "libx265";
    match mode.as_str() {
        "cpu" | "none" | "software" => (cpu_fallback.to_string(), "cpu".to_string()),
        "qsv" => (if is_hevc { "hevc_qsv" } else { "h264_qsv" }.to_string(), "qsv".to_string()),
        "nvenc" => (if is_hevc { "hevc_nvenc" } else { "h264_nvenc" }.to_string(), "nvenc".to_string()),
        "amf" => (if is_hevc { "hevc_amf" } else { "h264_amf" }.to_string(), "amf".to_string()),
        "vaapi" => (if is_hevc { "hevc_vaapi" } else { "h264_vaapi" }.to_string(), "vaapi".to_string()),
        "videotoolbox" | "vt" => (
            if is_hevc { "hevc_videotoolbox" } else { "h264_videotoolbox" }.to_string(),
            "videotoolbox".to_string(),
        ),
        _ => {
            if cpu_fallback != "libx264" && cpu_fallback != "libx265" {
                return (cpu_fallback.to_string(), "cpu".to_string());
            }
            let env = detect_environment();
            if is_hevc {
                if let Some(enc) = env.hw_encoders_in_ffmpeg.recommended_hevc(&env.gpus) {
                    let backend = match enc {
                        "hevc_videotoolbox" => "videotoolbox",
                        "hevc_nvenc" => "nvenc",
                        "hevc_amf" => "amf",
                        "hevc_qsv" => "qsv",
                        "hevc_vaapi" => "vaapi",
                        _ => "hw",
                    };
                    (enc.to_string(), backend.to_string())
                } else {
                    (cpu_fallback.to_string(), "cpu".to_string())
                }
            } else {
                (env.recommended_encoder, env.recommended_backend)
            }
        }
    }
}

pub fn extract_stream_rotation(stream: &Value) -> i32 {
    if let Some(rot_tag) = stream.get("tags").and_then(|t| t.get("rotate")) {
        if let Some(n) = rot_tag.as_i64() {
            return n as i32;
        }
        if let Some(s) = rot_tag.as_str() {
            if let Ok(n) = s.trim().parse::<i32>() {
                return n;
            }
        }
    }
    if let Some(side_data) = stream.get("side_data_list").and_then(Value::as_array) {
        for item in side_data {
            if let Some(rot) = item.get("rotation") {
                if let Some(n) = rot.as_i64() {
                    return n as i32;
                }
                if let Some(f) = rot.as_f64() {
                    return f.round() as i32;
                }
                if let Some(s) = rot.as_str() {
                    if let Ok(f) = s.trim().parse::<f64>() {
                        return f.round() as i32;
                    }
                }
            }
        }
    }
    0
}

fn parse_melt_progress_pct(line: &str, expected_frames: f64) -> Option<f64> {
    if let Some(pct) = extract_number_after(line, "percentage:") {
        if pct.is_finite() {
            return Some(pct.clamp(0.0, 99.0));
        }
    }
    if expected_frames > 0.0 {
        if let Some(frame) = extract_number_after(line, "Current Frame:") {
            if frame.is_finite() && frame >= 0.0 {
                return Some(((frame / expected_frames) * 100.0).clamp(0.0, 99.0));
            }
        }
    }
    None
}

fn parse_ffmpeg_time_s(line: &str) -> Option<f64> {
    let idx = line.find("time=")?;
    let rest = line[idx + 5..].trim_start();
    let token = rest.split_whitespace().next()?;
    let mut parts = token.split(':');
    let hh: f64 = parts.next()?.parse().ok()?;
    let mm: f64 = parts.next()?.parse().ok()?;
    let ss: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || hh < 0.0 || mm < 0.0 || ss < 0.0 {
        return None;
    }
    let total = hh * 3600.0 + mm * 60.0 + ss;
    if total.is_finite() {
        Some(total)
    } else {
        None
    }
}

fn extract_number_after(line: &str, marker: &str) -> Option<f64> {
    let idx = line.find(marker)?;
    let rest = line[idx + marker.len()..].trim_start();
    let num_str: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    num_str.parse::<f64>().ok()
}

fn tail_str(s: &str, max_chars: usize) -> &str {
    let trimmed = s.trim();
    if trimmed.len() <= max_chars {
        trimmed
    } else {
        let mut start = trimmed.len() - max_chars;
        while !trimmed.is_char_boundary(start) {
            start += 1;
        }
        &trimmed[start..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_rotation_from_tags_and_side_data() {
        let tagged = json!({ "tags": { "rotate": "90" } });
        assert_eq!(extract_stream_rotation(&tagged), 90);

        let side = json!({ "side_data_list": [{ "side_data_type": "Display Matrix", "rotation": -90 }] });
        assert_eq!(extract_stream_rotation(&side), -90);

        let plain = json!({ "width": 1920, "height": 1080 });
        assert_eq!(extract_stream_rotation(&plain), 0);
    }

    #[test]
    fn parse_melt_and_ffmpeg_progress_lines() {
        assert_eq!(
            parse_melt_progress_pct("Current Position: 120, percentage: 42", 300.0),
            Some(42.0)
        );
        assert_eq!(
            parse_melt_progress_pct("Current Frame: 150, percentage:   50", 300.0),
            Some(50.0)
        );
        assert_eq!(
            parse_melt_progress_pct("Current Frame: 150", 300.0),
            Some(50.0)
        );
        assert_eq!(parse_melt_progress_pct("unrelated log line", 300.0), None);

        let t = parse_ffmpeg_time_s("frame=  120 fps= 60 q=26.0 size= 256kB time=00:01:23.50 bitrate=1024kbits/s")
            .expect("parsed ffmpeg time");
        assert!((t - 83.5).abs() < 1e-6);
        assert_eq!(parse_ffmpeg_time_s("frame=0 time=N/A"), None);
    }

    #[test]
    fn paths_refer_to_same_file_handles_lexical_and_nonexistent() {
        let base = std::env::temp_dir().join(format!(
            "kdenlive_same_path_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let a = base.join("clip.mp4");
        let b = base.join("sub").join("..").join("clip.mp4");
        let c = base.join("other.mp4");
        assert!(paths_refer_to_same_file(&a, &b));
        assert!(!paths_refer_to_same_file(&a, &c));

        let upper = base.join("CLIP.MP4");
        #[cfg(windows)]
        assert!(paths_refer_to_same_file(&a, &upper));
        #[cfg(not(windows))]
        assert!(!paths_refer_to_same_file(&a, &upper));
    }
}
