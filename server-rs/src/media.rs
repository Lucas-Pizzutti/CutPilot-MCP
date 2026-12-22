use crate::effects::render_exact_project_frame;
use crate::env::{detect_environment, find_binary, find_export_preset};
use crate::error::{AppError, AppResult};
use crate::mlt::norm_path;
use crate::timecode::seconds_to_tc;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

    let out = Command::new(ffprobe)
        .args([
            "-v", "error",
            "-print_format", "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(&p)
        .output()?;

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
                Some("video") => video_streams.push(json!({
                    "codec": st.get("codec_name"),
                    "width": st.get("width"),
                    "height": st.get("height"),
                    "r_frame_rate": st.get("r_frame_rate"),
                    "avg_frame_rate": st.get("avg_frame_rate"),
                    "pix_fmt": st.get("pix_fmt"),
                    "display_aspect_ratio": st.get("display_aspect_ratio"),
                })),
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

    Ok(json!({
        "path": norm,
        "name": name,
        "size_bytes": meta.len(),
        "extension": ext,
        "is_image": is_image_ext(&p),
        "ffprobe_available": true,
        "duration_seconds": (dur_s * 10000.0).round() / 10000.0,
        "duration_tc": seconds_to_tc(dur_s),
        "format_name": fmt.get("format_name"),
        "bit_rate": fmt.get("bit_rate"),
        "has_video": !video_streams.is_empty(),
        "has_audio": !audio_streams.is_empty(),
        "video_streams": video_streams,
        "audio_streams": audio_streams,
    }))
}

/// Parallel multi-threaded media probing via `std::thread::scope`.
pub fn probe_batch(paths: &[String]) -> Value {
    let results: Vec<Value> = std::thread::scope(|s| {
        let handles: Vec<_> = paths
            .iter()
            .map(|p| {
                let path = p.clone();
                s.spawn(move || match probe_media(&path) {
                    Ok(v) => v,
                    Err(e) => json!({ "path": path, "error": e.to_string() }),
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| json!({ "error": "thread panic" }))).collect()
    });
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

    let filter = format!("silencedetect=noise={noise_db}dB:d={min_duration}");
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(&p)
        .args(["-af", &filter, "-f", "null", "-"])
        .output()?;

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

    let total_dur = probe_media(media_path)
        .ok()
        .and_then(|v| v.get("duration_seconds").and_then(Value::as_f64))
        .unwrap_or(0.0);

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
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(&p)
        .args(["-filter:v", &filter, "-f", "null", "-"])
        .output()?;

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
    let dst = PathBuf::from(output_path);
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let (encoder, backend) = resolve_video_encoder(hw_accel, "libx264");
    let scale = format!("scale={width}:-2");

    let run = |enc: &str| -> AppResult<std::process::Output> {
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-y", "-hide_banner", "-i"]).arg(&src);
        cmd.args(["-vf", &scale, "-c:v", enc]);
        if enc == "libx264" {
            cmd.args(["-preset", "ultrafast", "-crf", "26"]);
        } else if enc.contains("qsv") {
            cmd.args(["-global_quality", "26", "-preset", "veryfast"]);
        } else if enc.contains("nvenc") {
            cmd.args(["-cq", "26", "-preset", "p2"]);
        } else if enc.contains("amf") {
            cmd.args(["-quality", "speed", "-qp_i", "26", "-qp_p", "26"]);
        }
        cmd.args(["-c:a", "aac", "-b:a", "96k", "-pix_fmt", "yuv420p", "-movflags", "+faststart"]);
        cmd.arg(&dst);
        Ok(cmd.output()?)
    };

    let mut used_enc = encoder.clone();
    let mut used_backend = backend.clone();
    let mut out = run(&encoder)?;
    if !out.status.success() && encoder != "libx264" {
        out = run("libx264")?;
        used_enc = "libx264".to_string();
        used_backend = "cpu-fallback".to_string();
    }
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("Falha ao gerar proxy: {}", tail_str(&stderr, 1200))));
    }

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

/// Instant lossless stream-copy cut (`ffmpeg -c copy`). Zero re-encoding.
pub fn lossless_cut(media_path: &str, output_path: &str, start_s: f64, end_s: Option<f64>) -> AppResult<Value> {
    let ffmpeg = find_binary("ffmpeg")
        .ok_or_else(|| AppError::missing_tool("ffmpeg não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let src = PathBuf::from(media_path);
    if !src.is_file() {
        return Err(AppError::not_found(format!("Arquivo não encontrado: {}", src.display())));
    }
    let dst = PathBuf::from(output_path);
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

    let out = cmd.output()?;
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
    let dst = PathBuf::from(output_path);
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

    let out = cmd.output()?;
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
    let total_frames = (cols * rows).max(1);
    let fps_rate = (total_frames as f64 / total_dur).max(0.05);
    let vf = format!("fps={fps_rate:.4},scale={thumb_width}:-1,tile={cols}x{rows}");

    let out = Command::new(ffmpeg)
        .args(["-y", "-hide_banner", "-i"])
        .arg(&src)
        .args(["-vf", &vf, "-frames:v", "1"])
        .arg(&dst)
        .output()?;
    if !out.status.success() || !dst.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("filmstrip falhou: {}", tail_str(&stderr, 1200))));
    }
    Ok(json!({
        "status": "filmstrip_created",
        "source": norm_path(&src),
        "output_path": norm_path(&dst),
        "grid": format!("{cols}x{rows}"),
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    }))
}

pub fn export_video(
    project_path: &str,
    output_path: &str,
    preset_name: Option<&str>,
    vcodec_override: Option<&str>,
    acodec_override: Option<&str>,
    crf_override: Option<i32>,
    preset_override: Option<&str>,
    audio_bitrate_override: Option<&str>,
    hw_accel: &str,
) -> AppResult<Value> {
    let melt = find_binary("melt")
        .ok_or_else(|| AppError::missing_tool("melt não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let dst = PathBuf::from(output_path);
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let exp = preset_name.and_then(find_export_preset);
    let base_vcodec = vcodec_override
        .or_else(|| exp.map(|p| p.vcodec_cpu))
        .unwrap_or("libx264");
    let acodec = acodec_override
        .or_else(|| exp.map(|p| p.acodec))
        .unwrap_or("aac");
    let crf = crf_override
        .or_else(|| exp.map(|p| p.crf))
        .unwrap_or(20);
    let enc_preset = preset_override
        .or_else(|| exp.map(|p| p.preset))
        .unwrap_or("medium");
    let ab = audio_bitrate_override
        .or_else(|| exp.map(|p| p.audio_bitrate))
        .unwrap_or("192k");

    let (chosen_vcodec, backend) = if vcodec_override.is_some() {
        (base_vcodec.to_string(), "explicit".to_string())
    } else {
        resolve_video_encoder(hw_accel, base_vcodec)
    };

    let run_melt = |vc: &str| -> AppResult<std::process::Output> {
        let mut cmd = Command::new(&melt);
        cmd.env("LC_ALL", "C")
            .arg(project_path)
            .arg("-consumer")
            .arg(format!("avformat:{}", dst.display()))
            .arg(format!("vcodec={vc}"))
            .arg(format!("acodec={acodec}"))
            .arg(format!("ab={ab}"))
            .arg("pix_fmt=yuv420p")
            .arg("movflags=+faststart")
            .arg("real_time=-1")
            .arg("threads=0");

        if vc.contains("qsv") {
            cmd.arg(format!("global_quality={crf}")).arg("preset=fast");
        } else if vc.contains("nvenc") {
            cmd.arg(format!("cq={crf}")).arg("preset=p4");
        } else if vc.contains("amf") {
            cmd.arg(format!("qp_i={crf}")).arg(format!("qp_p={crf}")).arg("quality=balanced");
        } else if vc == "libvpx-vp9" {
            cmd.arg(format!("crf={crf}")).arg("b=0");
        } else {
            cmd.arg(format!("crf={crf}")).arg(format!("preset={enc_preset}"));
        }
        Ok(cmd.output()?)
    };

    let mut used_vc = chosen_vcodec.clone();
    let mut used_backend = backend;
    let mut out = run_melt(&chosen_vcodec)?;

    if !out.status.success() && chosen_vcodec != base_vcodec {
        // Automatic fallback to CPU encoder if HW encoder isn't compiled into melt's avformat
        out = run_melt(base_vcodec)?;
        used_vc = base_vcodec.to_string();
        used_backend = "cpu-fallback".to_string();
    }

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::process(format!("melt falhou ao exportar: {}", tail_str(&stderr, 1500))));
    }

    Ok(json!({
        "status": "exported",
        "project_path": norm_path(Path::new(project_path)),
        "output_path": norm_path(&dst),
        "vcodec": used_vc,
        "acodec": acodec,
        "backend": used_backend,
        "size_bytes": fs::metadata(&dst).map(|m| m.len()).unwrap_or(0),
    }))
}

pub fn open_in_app(project_path: &str) -> AppResult<Value> {
    let kdenlive = find_binary("kdenlive")
        .ok_or_else(|| AppError::missing_tool("Kdenlive não encontrado. Instale com: winget install KDE.Kdenlive"))?;
    let p = PathBuf::from(project_path);
    if !p.is_file() {
        return Err(AppError::not_found(format!("Projeto não encontrado: {}", p.display())));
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
        _ => {
            if cpu_fallback != "libx264" && cpu_fallback != "libx265" {
                return (cpu_fallback.to_string(), "cpu".to_string());
            }
            let env = detect_environment();
            if is_hevc {
                if env.hw_encoders_in_ffmpeg.hevc_qsv { return ("hevc_qsv".to_string(), "qsv".to_string()); }
                if env.hw_encoders_in_ffmpeg.hevc_nvenc { return ("hevc_nvenc".to_string(), "nvenc".to_string()); }
                if env.hw_encoders_in_ffmpeg.hevc_amf { return ("hevc_amf".to_string(), "amf".to_string()); }
                (cpu_fallback.to_string(), "cpu".to_string())
            } else {
                (env.recommended_encoder, env.recommended_backend)
            }
        }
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
