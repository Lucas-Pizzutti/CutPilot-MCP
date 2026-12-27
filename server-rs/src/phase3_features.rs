use crate::error::{AppError, AppResult};
use crate::mlt::{
    atomic_write_bytes, is_generative_service, norm_path, parse_srt, MltProject, SubtitleCue,
    XmlNode,
};
use crate::timecode::{exclusive_end_to_inclusive_out, parse_time_value, seconds_to_frames};
use crate::tools::{
    opt_bool, opt_f64, opt_i32, opt_str, opt_usize, push_filter_to_target,
    push_filter_to_target_frames, req_str,
};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// 1. kdenlive_undo & kdenlive_list_snapshots
// ---------------------------------------------------------------------------

pub fn undo_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let snapshot_id = opt_str(args, "snapshot_id");
    let steps = opt_usize(args, "steps", 1).max(1);
    MltProject::restore_snapshot(project_path, snapshot_id, steps)
}

pub fn redo_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let snapshot_id = opt_str(args, "snapshot_id");
    let steps = opt_usize(args, "steps", 1).max(1);
    MltProject::redo_snapshot(project_path, snapshot_id, steps)
}

pub fn list_snapshots_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let snapshots = MltProject::list_snapshots(project_path)?;
    let redo_snapshots = MltProject::list_redo_snapshots(project_path);
    let p = Path::new(project_path);
    Ok(json!({
        "project_path": norm_path(p),
        "history_dir": norm_path(&MltProject::history_dir(p)),
        "count": snapshots.len(),
        "snapshots": snapshots,
        "redo_count": redo_snapshots.len(),
        "redo_snapshots": redo_snapshots,
    }))
}

// ---------------------------------------------------------------------------
// 2. kdenlive_export_chapters
// ---------------------------------------------------------------------------

pub fn export_chapters_op(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let format = opt_str(args, "format").unwrap_or("youtube").trim().to_lowercase();
    if !matches!(format.as_str(), "youtube" | "ffmetadata" | "json") {
        return Err(AppError::invalid_arg(format!(
            "Formato inválido para exportação de capítulos: '{format}'."
        ))
        .with_hint("Use 'youtube', 'ffmetadata' ou 'json'."));
    }

    let proj = MltProject::load(project_path)?;
    let mut res = proj.export_chapters(&format);

    if let Some(out_raw) = opt_str(args, "output_path") {
        let out_p = PathBuf::from(out_raw);
        if crate::media::paths_refer_to_same_file(&out_p, Path::new(project_path)) {
            return Err(AppError::invalid_arg(
                "output_path não pode coincidir com project_path (recusado para não sobrescrever o arquivo .kdenlive).",
            )
            .with_hint("Informe um caminho separado (ex.: chapters.txt, chapters.ffmetadata ou chapters.json)."));
        }
        if let Some(parent) = out_p.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let content = res
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("");
        fs::write(&out_p, content)?;
        res["output_path"] = json!(norm_path(&out_p));
        res["written"] = json!(true);
    }

    Ok(res)
}

// ---------------------------------------------------------------------------
// 3. kdenlive_add_chroma_key (avfilter.chromakey + optional avfilter.despill)
// ---------------------------------------------------------------------------

fn normalize_chroma_color(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        format!("0x{}", hex.to_uppercase())
    } else if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        format!("0x{}", hex.to_uppercase())
    } else {
        trimmed.to_string()
    }
}

fn infer_despill_type(key_color: &str) -> &'static str {
    let lower = key_color.trim().to_lowercase();
    if lower.contains("blue") {
        return "blue";
    }
    if let Some(hex) = lower.strip_prefix("0x").or_else(|| lower.strip_prefix('#')) {
        if hex.len() == 6 {
            let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(0);
            let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(0);
            if b > g {
                return "blue";
            }
        }
    }
    "green"
}

pub fn add_chroma_key_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = opt_str(args, "track").unwrap_or("V2");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);

    let key_color_raw = opt_str(args, "key_color").unwrap_or("0x00FF00");
    let key_color = normalize_chroma_color(key_color_raw);
    let similarity = opt_f64(args, "similarity", 0.15).clamp(0.01, 1.0);
    let blend = opt_f64(args, "blend", 0.08).clamp(0.0, 1.0);
    let despill = opt_bool(args, "despill", true);
    let despill_type = match opt_str(args, "despill_type") {
        Some(t) => match t.trim().to_lowercase().as_str() {
            "green" => "green",
            "blue" => "blue",
            other => {
                return Err(AppError::invalid_arg(format!(
                    "despill_type inválido: '{other}'."
                ))
                .with_hint("Use 'green' ou 'blue'."))
            }
        },
        None => infer_despill_type(&key_color),
    };
    let despill_mix = opt_f64(args, "despill_mix", 0.5).clamp(0.0, 1.0);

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

    let in_f = in_s.map(|s| seconds_to_frames(s, fps));
    let out_f = out_s.map(|s| exclusive_end_to_inclusive_out(in_f.unwrap_or(0), s, fps));

    let mut ck_params = Map::new();
    ck_params.insert("av.color".to_string(), json!(key_color));
    ck_params.insert("av.similarity".to_string(), json!(format!("{similarity:.4}")));
    ck_params.insert("av.blend".to_string(), json!(format!("{blend:.4}")));

    let (resolved_pl, ck_filter_id) = push_filter_to_target_frames(
        proj,
        &pl_id,
        entry_idx_opt,
        "avfilter.chromakey",
        &ck_params,
        in_f,
        out_f,
    )?;

    let mut despill_filter_id: Option<String> = None;
    if despill {
        let mut ds_params = Map::new();
        ds_params.insert("av.type".to_string(), json!(despill_type));
        ds_params.insert("av.mix".to_string(), json!(format!("{despill_mix:.3}")));
        let (_, ds_id) = push_filter_to_target_frames(
            proj,
            &resolved_pl,
            entry_idx_opt,
            "avfilter.despill",
            &ds_params,
            in_f,
            out_f,
        )?;
        despill_filter_id = Some(ds_id);
    }

    Ok(json!({
        "status": "chroma_key_added",
        "track": resolved_pl,
        "entry_index": entry_idx_opt,
        "chromakey_filter_id": ck_filter_id,
        "despill_filter_id": despill_filter_id,
        "key_color": key_color,
        "similarity": similarity,
        "blend": blend,
        "despill": despill,
        "despill_type": if despill { Some(despill_type) } else { None },
    }))
}

// ---------------------------------------------------------------------------
// 4. kdenlive_add_styled_subtitles (SRT -> styled ASS v4+ -> avfilter.ass)
// ---------------------------------------------------------------------------

struct AssStyleConfig {
    font_name: String,
    font_size: i32,
    primary_color: String,
    secondary_color: String,
    outline_color: String,
    back_color: String,
    bold: bool,
    border_style: i32,
    outline: f64,
    shadow: f64,
    alignment: i32,
    margin_l: i32,
    margin_r: i32,
    margin_v: i32,
    karaoke: bool,
    uppercase: bool,
}

/// Converts `#RGB`, `#RGBA`, `#RRGGBB`, `#AARRGGBB`, named colors or existing `&HAABBGGRR` into ASS color `&HAABBGGRR`.
/// Note: ASS alpha is inverted (`00` = opaque, `FF` = fully transparent).
pub fn hex_to_ass_color(raw: &str) -> String {
    let s = raw.trim();
    if s.starts_with("&H") || s.starts_with("&h") {
        return format!("&H{}", s[2..].to_uppercase());
    }
    if let Some(hex) = s
        .strip_prefix('#')
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))
    {
        let h = hex.trim();
        if h.is_ascii() {
            let pb = |slice: &str| u8::from_str_radix(slice, 16).ok();
            let expand = |slice: &str| u8::from_str_radix(slice, 16).ok().map(|v| v * 17);
            match h.len() {
                3 => {
                    // Shorthand #RGB -> #RRGGBB (opaque)
                    if let (Some(r), Some(g), Some(b)) =
                        (expand(&h[0..1]), expand(&h[1..2]), expand(&h[2..3]))
                    {
                        return format!("&H00{b:02X}{g:02X}{r:02X}");
                    }
                }
                4 => {
                    // Shorthand #RGBA -> #RRGGBBAA (F=opaque) -> ASS alpha (255 - a)
                    if let (Some(r), Some(g), Some(b), Some(a)) = (
                        expand(&h[0..1]),
                        expand(&h[1..2]),
                        expand(&h[2..3]),
                        expand(&h[3..4]),
                    ) {
                        let ass_a = 255u8.saturating_sub(a);
                        return format!("&H{ass_a:02X}{b:02X}{g:02X}{r:02X}");
                    }
                }
                6 => {
                    if let (Some(r), Some(g), Some(b)) = (pb(&h[0..2]), pb(&h[2..4]), pb(&h[4..6])) {
                        return format!("&H00{b:02X}{g:02X}{r:02X}");
                    }
                }
                8 => {
                    // Standard #AARRGGBB (FF=opaque) -> ASS alpha (255 - a)
                    if let (Some(a), Some(r), Some(g), Some(b)) =
                        (pb(&h[0..2]), pb(&h[2..4]), pb(&h[4..6]), pb(&h[6..8]))
                    {
                        let ass_a = 255u8.saturating_sub(a);
                        return format!("&H{ass_a:02X}{b:02X}{g:02X}{r:02X}");
                    }
                }
                _ => {}
            }
        }
    }
    match s.to_lowercase().as_str() {
        "black" => "&H00000000".to_string(),
        "yellow" => "&H0000FFFF".to_string(),
        "red" => "&H000000FF".to_string(),
        "green" => "&H0000FF00".to_string(),
        "blue" => "&H00FF0000".to_string(),
        "cyan" => "&H00FFFF00".to_string(),
        "transparent" | "none" => "&HFF000000".to_string(),
        _ => "&H00FFFFFF".to_string(),
    }
}

fn format_ass_ts(seconds: f64) -> String {
    let clamped = if seconds.is_finite() && seconds > 0.0 {
        seconds
    } else {
        0.0
    };
    let total_cs = (clamped * 100.0).round() as u64;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn escape_ass_text(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\\N")
}

fn wrap_cues(cues: &mut [SubtitleCue], args: &Value) -> AppResult<()> {
    let limit = |k: &str| {
        args.get(k)
            .map_or(Some(u64::MAX), Value::as_u64)
            .filter(|n| *n > 0)
            .ok_or_else(|| AppError::invalid_arg(k.to_owned()))
    };
    let chars = limit("max_chars_per_line")? as usize;
    let words = limit("max_words_per_line")? as usize;
    if chars == usize::MAX && words == usize::MAX {
        return Ok(());
    }
    for cue in cues {
        let mut lines = Vec::new();
        for line in cue.text.lines() {
            let mut row = String::new();
            let (mut n, mut len) = (0, 0);
            for word in line.split_whitespace() {
                let size = word.chars().count();
                if n > 0 && (n >= words || len + 1 + size > chars) {
                    lines.push(std::mem::take(&mut row));
                    n = 0;
                    len = 0;
                }
                if n > 0 {
                    row.push(' ');
                    len += 1;
                }
                row.push_str(word);
                n += 1;
                len += size;
            }
            lines.push(row);
        }
        cue.text = lines.join("\n");
    }
    Ok(())
}

fn format_karaoke_line(raw: &str, duration_s: f64, pop: f64) -> String {
    let total_cs = ((duration_s.max(0.05)) * 100.0).round() as u64;
    let lines: Vec<&str> = raw.split('\n').collect();
    let words: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .flat_map(|(li, line)| line.split_whitespace().map(move |w| (li, w)))
        .collect();
    if words.is_empty() {
        return escape_ass_text(raw);
    }
    let total_weight: usize = words.iter().map(|(_, w)| w.chars().count().max(1)).sum();
    let mut out = String::new();
    let mut consumed_cs = 0u64;
    let mut prev_line = words[0].0;

    for (idx, &(line_i, word)) in words.iter().enumerate() {
        if idx > 0 {
            if line_i != prev_line {
                out.push_str("\\N");
            } else {
                out.push(' ');
            }
        }
        prev_line = line_i;
        let weight = word.chars().count().max(1);
        let word_cs = if idx + 1 == words.len() {
            total_cs.saturating_sub(consumed_cs).max(1)
        } else {
            ((total_cs as f64) * (weight as f64 / total_weight.max(1) as f64))
                .round()
                .max(1.0) as u64
        };
        consumed_cs = consumed_cs.saturating_add(word_cs);
        let safe_w = word
            .replace('\\', "\\\\")
            .replace('{', "\\{")
            .replace('}', "\\}");
        out.push_str(&format!("{{\\kf{word_cs}}}"));
        if pop > 1. {
            let end = consumed_cs * 10;
            let start = end - word_cs * 10;
            let peak = (start + end) / 2;
            let scale = (pop * 100.).round() as u32;
            out.push_str(&format!("{{\\t({start},{peak},\\fscx{scale}\\fscy{scale})\\t({peak},{end},\\fscx100\\fscy100)}}"));
        }
        out.push_str(&safe_w);
        if pop > 1. {
            out.push_str("{\\rDefault}");
        }
    }
    out
}

fn preset_ass_style(preset: &str, width: u32, height: u32) -> AppResult<AssStyleConfig> {
    let h = height.max(240) as f64;
    let w = width.max(240) as f64;
    let margin_lr = (w * 0.06).round() as i32;
    match preset {
        "reels_bold" => Ok(AssStyleConfig {
            font_name: "Arial".to_string(),
            font_size: (h * 0.056).round().clamp(24.0, 140.0) as i32,
            primary_color: "&H00FFFFFF".to_string(),
            secondary_color: "&H0000FFFF".to_string(),
            outline_color: "&H00000000".to_string(),
            back_color: "&H80000000".to_string(),
            bold: true,
            border_style: 1,
            outline: (h * 0.0045).clamp(2.5, 8.0),
            shadow: (h * 0.002).clamp(1.0, 4.0),
            alignment: 2,
            margin_l: margin_lr,
            margin_r: margin_lr,
            margin_v: (h * 0.12).round() as i32,
            karaoke: false,
            uppercase: false,
        }),
        "cinema_clean" => Ok(AssStyleConfig {
            font_name: "Arial".to_string(),
            font_size: (h * 0.038).round().clamp(18.0, 96.0) as i32,
            primary_color: "&H00F2F5F8".to_string(),
            secondary_color: "&H00FFFFFF".to_string(),
            outline_color: "&H20000000".to_string(),
            back_color: "&H80000000".to_string(),
            bold: false,
            border_style: 1,
            outline: (h * 0.0018).clamp(1.0, 3.5),
            shadow: (h * 0.0015).clamp(1.0, 3.0),
            alignment: 2,
            margin_l: margin_lr,
            margin_r: margin_lr,
            margin_v: (h * 0.06).round() as i32,
            karaoke: false,
            uppercase: false,
        }),
        "box_caption" => Ok(AssStyleConfig {
            font_name: "Arial".to_string(),
            font_size: (h * 0.044).round().clamp(20.0, 110.0) as i32,
            primary_color: "&H00FFFFFF".to_string(),
            secondary_color: "&H00FFFFFF".to_string(),
            outline_color: "&H55000000".to_string(),
            back_color: "&H55000000".to_string(),
            bold: true,
            border_style: 3,
            outline: (h * 0.009).clamp(4.0, 16.0),
            shadow: 0.0,
            alignment: 2,
            margin_l: margin_lr,
            margin_r: margin_lr,
            margin_v: (h * 0.08).round() as i32,
            karaoke: false,
            uppercase: false,
        }),
        "karaoke_highlight" => Ok(AssStyleConfig {
            font_name: "Arial".to_string(),
            font_size: (h * 0.052).round().clamp(24.0, 130.0) as i32,
            primary_color: "&H0000FFFF".to_string(),
            secondary_color: "&H00FFFFFF".to_string(),
            outline_color: "&H00000000".to_string(),
            back_color: "&H80000000".to_string(),
            bold: true,
            border_style: 1,
            outline: (h * 0.0042).clamp(2.5, 8.0),
            shadow: (h * 0.002).clamp(1.0, 4.0),
            alignment: 2,
            margin_l: margin_lr,
            margin_r: margin_lr,
            margin_v: (h * 0.12).round() as i32,
            karaoke: true,
            uppercase: false,
        }),
        other => Err(AppError::invalid_arg(format!(
            "style_preset inválido: '{other}'."
        ))
        .with_hint("Use 'reels_bold', 'cinema_clean', 'box_caption' ou 'karaoke_highlight'.")),
    }
}

fn build_ass_document(
    width: u32,
    height: u32,
    tracks: &[(&str, &AssStyleConfig, &[SubtitleCue])],
    pop: f64,
) -> String {
    let mut out = String::new();
    out.push_str("[Script Info]\n");
    out.push_str("Title: Kdenlive MCP Styled Subtitles\n");
    out.push_str("ScriptType: v4.00+\n");
    out.push_str("WrapStyle: 0\n");
    out.push_str("ScaledBorderAndShadow: yes\n");
    out.push_str("YCbCr Matrix: TV.709\n");
    out.push_str(&format!("PlayResX: {width}\n"));
    out.push_str(&format!("PlayResY: {height}\n\n"));

    out.push_str("[V4+ Styles]\n");
    out.push_str("Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n");
    for &(name, style, _) in tracks {
        let bold_flag = if style.bold { -1 } else { 0 };
        out.push_str(&format!(
            "Style: {name},{},{},{},{},{},{},{},0,0,0,100,100,0,0,{},{:.2},{:.2},{},{},{},{},1\n\n",
            style.font_name.replace(',', " "),
            style.font_size.max(8),
            style.primary_color,
            style.secondary_color,
            style.outline_color,
            style.back_color,
            bold_flag,
            style.border_style,
            style.outline.max(0.0),
            style.shadow.max(0.0),
            style.alignment.clamp(1, 9),
            style.margin_l.max(0),
            style.margin_r.max(0),
            style.margin_v.max(0),
        ));
    }
    out.push_str("[Events]\n");
    out.push_str(
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for &(name, style, cues) in tracks {
        for cue in cues {
            let text = &cue.text;
            let rendered = if style.karaoke {
                format_karaoke_line(text, (cue.end_s - cue.start_s).max(0.05), pop)
            } else {
                escape_ass_text(text)
            };
            out.push_str(&format!(
                "Dialogue: 0,{},{},{name},,0,0,0,,{}\n",
                format_ass_ts(cue.start_s),
                format_ass_ts(cue.end_s),
                rendered
            ));
        }
    }
    out
}

pub fn add_styled_subtitles_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let srt_raw = req_str(args, "srt_path")?;
    let srt_path = PathBuf::from(srt_raw);
    if !srt_path.is_file() {
        return Err(AppError::not_found(format!(
            "Arquivo SRT não encontrado: {}",
            srt_path.display()
        ))
        .with_hint("Verifique o caminho do arquivo .srt informado em srt_path."));
    }
    let srt_content = fs::read_to_string(&srt_path)?;
    let cues = parse_srt(&srt_content);
    if cues.is_empty() {
        return Err(AppError::invalid_arg(format!(
            "Nenhuma legenda válida encontrada em '{}'.",
            srt_path.display()
        ))
        .with_hint("Verifique se o arquivo .srt usa timestamps 'HH:MM:SS,mmm --> HH:MM:SS,mmm'."));
    }

    let preset_name = opt_str(args, "style_preset")
        .unwrap_or("reels_bold")
        .trim()
        .to_lowercase();
    let width = proj.width();
    let height = proj.height();
    let mut style = preset_ass_style(&preset_name, width, height)?;

    if let Some(font) = opt_str(args, "font_name").or_else(|| opt_str(args, "font_family")) {
        style.font_name = font.to_string();
    }
    if args.get("font_size").is_some() {
        style.font_size = opt_i32(args, "font_size", style.font_size).max(8);
    }
    if let Some(c) = opt_str(args, "primary_color") {
        style.primary_color = hex_to_ass_color(c);
    }
    if let Some(c) = opt_str(args, "secondary_color") {
        style.secondary_color = hex_to_ass_color(c);
    }
    if let Some(c) = opt_str(args, "outline_color") {
        style.outline_color = hex_to_ass_color(c);
    }
    if let Some(c) = opt_str(args, "back_color") {
        style.back_color = hex_to_ass_color(c);
    }
    if let Some(b) = args.get("bold").and_then(Value::as_bool) {
        style.bold = b;
    }
    if let Some(bs) = args.get("border_style").and_then(Value::as_i64) {
        style.border_style = if bs == 3 { 3 } else { 1 };
    }
    if args.get("outline").is_some() {
        style.outline = opt_f64(args, "outline", style.outline).max(0.0);
    }
    if args.get("shadow").is_some() {
        style.shadow = opt_f64(args, "shadow", style.shadow).max(0.0);
    }
    if args.get("alignment").is_some() {
        let a = opt_i32(args, "alignment", style.alignment);
        if !(1..=9).contains(&a) {
            return Err(AppError::invalid_arg(format!(
                "alignment ASS inválido: {a}. Deve estar entre 1 e 9."
            ))
            .with_hint("Use 2 (inferior centro), 5 (meio centro) ou 8 (topo centro)."));
        }
        style.alignment = a;
    }
    if args.get("margin_v").is_some() {
        style.margin_v = opt_i32(args, "margin_v", style.margin_v).max(0);
    }
    if args.get("margin_l").is_some() {
        style.margin_l = opt_i32(args, "margin_l", style.margin_l).max(0);
    }
    if args.get("margin_r").is_some() {
        style.margin_r = opt_i32(args, "margin_r", style.margin_r).max(0);
    }
    if let Some(up) = args.get("uppercase").and_then(Value::as_bool) {
        style.uppercase = up;
    }

    // Validate track and entry_index BEFORE writing the .ass file to disk
    let track = opt_str(args, "track").unwrap_or("V1");
    let entry_idx_opt = args
        .get("entry_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let resolved_pl_id = proj.resolve_track_id(track)?;
    {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", &resolved_pl_id)
            .ok_or_else(|| {
                AppError::not_found(format!("Playlist '{resolved_pl_id}' não encontrada."))
            })?;
        if let Some(idx) = entry_idx_opt {
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
            })?;
            match pl.children.get(raw_idx) {
                Some(XmlNode::Element(el)) if el.name == "entry" => {}
                _ => {
                    return Err(AppError::invalid_arg(format!(
                        "entry_index {idx} não é um clipe ('entry')."
                    )));
                }
            }
        }
    }

    let ass_path: PathBuf = if let Some(out_raw) = opt_str(args, "ass_output_path") {
        PathBuf::from(out_raw)
    } else {
        let stem = proj
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("project");
        let base_dir = proj
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| srt_path.parent().filter(|p| !p.as_os_str().is_empty()))
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        base_dir.join(format!("{stem}_subtitles.ass"))
    };

    if crate::media::paths_refer_to_same_file(&ass_path, &proj.path) {
        return Err(AppError::invalid_arg(
            "ass_output_path não pode coincidir com project_path (recusado para não sobrescrever o arquivo .kdenlive).",
        )
        .with_hint("Informe um caminho .ass separado."));
    }

    let pop = args
        .get("word_pop_scale")
        .map_or(Some(1.), Value::as_f64)
        .filter(|n| (1.0..=3.0).contains(n))
        .ok_or_else(|| AppError::invalid_arg("word_pop_scale: 1..3"))?;
    let mut cues = cues;
    if style.uppercase {
        for c in &mut cues {
            c.text = c.text.to_uppercase();
        }
    }
    wrap_cues(&mut cues, args)?;
    let mut translation = None;
    let secondary = opt_str(args, "secondary_srt_path");
    if let Some(path) = secondary {
        let mut other = parse_srt(&fs::read_to_string(path)?);
        if other.is_empty() {
            return Err(AppError::invalid_arg(
                "secondary_srt_path sem legendas válidas",
            ));
        }
        wrap_cues(&mut other, args)?;
        let mut alt = preset_ass_style("cinema_clean", width, height)?;
        alt.font_size = (style.font_size.saturating_mul(4) / 5).max(8);
        alt.alignment = match opt_str(args, "secondary_position").unwrap_or("above") {
            "above" => 8,
            "below" => 2,
            _ => return Err(AppError::invalid_arg("secondary_position")),
        };
        if alt.alignment == 2 && style.alignment <= 3 || alt.alignment == 8 && style.alignment >= 7
        {
            style.alignment = 10 - alt.alignment;
        }
        translation = Some((alt, other));
    }
    let mut tracks = vec![("Default", &style, cues.as_slice())];
    if let Some((alt, other)) = &translation {
        tracks.push(("Secondary", alt, other.as_slice()));
    }
    let ass_doc = build_ass_document(width, height, &tracks, pop);
    if [Some(srt_raw), secondary]
        .into_iter()
        .flatten()
        .any(|p| crate::media::paths_refer_to_same_file(&ass_path, Path::new(p)))
    {
        return Err(AppError::invalid_arg(
            "ASS não pode substituir SRT de entrada",
        ));
    }
    if let Some(dst) = opt_str(args, "srt_output_path") {
        let path = Path::new(dst);
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("srt"))
            || [Some(srt_raw), secondary]
                .into_iter()
                .flatten()
                .map(Path::new)
                .chain([&proj.path, &ass_path].map(PathBuf::as_path))
                .any(|p| crate::media::paths_refer_to_same_file(path, p))
        {
            return Err(AppError::invalid_arg(
                "srt_output_path exige .srt separado das entradas, do projeto e do ASS",
            ));
        }
        let mut content = String::new();
        for (i, cue) in cues.iter().enumerate() {
            content.push_str(&format!(
                "{}\n{} --> {}\n{}\n\n",
                i + 1,
                crate::wave4::timestamp(cue.start_s, false),
                crate::wave4::timestamp(cue.end_s, false),
                cue.text
            ));
        }
        atomic_write_bytes(path, content.as_bytes())?;
    }
    atomic_write_bytes(&ass_path, ass_doc.as_bytes())?;
    if opt_bool(args, "soft_sub_track", false) {
        return Ok(
            json!({"status":"soft_sub_ready","ass_path":norm_path(&ass_path),"srt_path":norm_path(Path::new(opt_str(args,"srt_output_path").unwrap_or(srt_raw))),"soft_sub_track":norm_path(&ass_path),"cue_count":cues.len()}),
        );
    }

    let norm_ass = norm_path(&ass_path);

    let mut params = Map::new();
    params.insert("av.filename".to_string(), json!(norm_ass));
    let (resolved_pl, flt_id) = push_filter_to_target(
        proj,
        &resolved_pl_id,
        entry_idx_opt,
        "avfilter.ass",
        &params,
        None,
        None,
    )?;

    Ok(json!({
        "status": "styled_subtitles_added",
        "filter_id": flt_id,
        "mlt_service": "avfilter.ass",
        "track": resolved_pl,
        "entry_index": entry_idx_opt,
        "style_preset": preset_name,
        "ass_path": norm_ass,
        "cues_count": cues.len(),
        "play_res_x": width,
        "play_res_y": height,
        "font_name": style.font_name,
        "font_size": style.font_size,
        "alignment": style.alignment,
    }))
}

// ---------------------------------------------------------------------------
// 5. kdenlive_swap_proxy (to_proxy / to_original with single or all=true)
// ---------------------------------------------------------------------------

fn split_timewarp_prefix(raw: &str) -> (Option<String>, String) {
    let (prefix, path) = crate::mlt::split_timewarp_resource(raw);
    (prefix, path.to_string())
}

pub fn swap_proxy_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let mode = req_str(args, "mode")?.trim().to_lowercase();
    match mode.as_str() {
        "to_proxy" => {
            let pid = req_str(args, "producer_id")?;
            let proxy_raw = req_str(args, "proxy_path")?;
            let proxy_p = Path::new(proxy_raw);
            if !proxy_p.is_file() {
                return Err(AppError::not_found(format!(
                    "Arquivo proxy não encontrado no disco: {}",
                    proxy_p.display()
                ))
                .with_hint("Gere o arquivo proxy antes usando kdenlive_generate_proxy."));
            }
            let norm_proxy = norm_path(proxy_p);

            let prod = proj.find_producer_mut(pid).ok_or_else(|| {
                AppError::not_found(format!("Producer '{pid}' não encontrado no projeto."))
                    .with_hint("Use kdenlive_inspect_project para verificar os IDs em media_bin.")
            })?;

            let mlt_service = prod.get_prop("mlt_service").unwrap_or_default();
            if is_generative_service(&mlt_service) {
                return Err(AppError::invalid_arg(format!(
                    "Producer '{pid}' usa serviço generativo '{mlt_service}' e não suporta troca para proxy."
                ))
                .with_hint("Use kdenlive_swap_proxy apenas em producers de mídia (vídeo, áudio ou imagem)."));
            }

            let current_res = prod.get_prop("resource").unwrap_or_default();
            if current_res.trim().is_empty() {
                return Err(AppError::invalid_arg(format!(
                    "Producer '{pid}' não possui propriedade 'resource' de mídia."
                )));
            }

            let original_res = match prod
                .get_prop("kdenlive:original_resource")
                .filter(|s| !s.trim().is_empty())
            {
                Some(existing_orig) => existing_orig,
                None => {
                    prod.set_prop("kdenlive:original_resource", current_res.clone());
                    current_res.clone()
                }
            };

            let (tw_prefix, _) = split_timewarp_prefix(&original_res);
            let final_proxy_res = match tw_prefix {
                Some(prefix) => format!("{prefix}{norm_proxy}"),
                None => norm_proxy,
            };
            prod.set_prop("resource", final_proxy_res.clone());
            prod.set_prop("kdenlive:proxy_active", "1");

            Ok(json!({
                "status": "swapped_to_proxy",
                "mode": "to_proxy",
                "producer_id": pid,
                "original_resource": original_res,
                "proxy_resource": final_proxy_res,
            }))
        }
        "to_original" => {
            let restore_all = opt_bool(args, "all", false);
            if restore_all {
                let mut restored: Vec<Value> = Vec::new();
                for el in proj.root.child_elements_mut() {
                    if el.name != "producer" && el.name != "chain" {
                        continue;
                    }
                    let Some(orig) = el
                        .get_prop("kdenlive:original_resource")
                        .filter(|s| !s.trim().is_empty())
                    else {
                        continue;
                    };
                    let pid = el.attr("id").unwrap_or("").to_string();
                    let prev_proxy = el.get_prop("resource").unwrap_or_default();
                    el.set_prop("resource", orig.clone());
                    el.remove_prop("kdenlive:original_resource");
                    el.remove_prop("kdenlive:proxy_active");
                    restored.push(json!({
                        "producer_id": pid,
                        "restored_resource": orig,
                        "previous_proxy": prev_proxy,
                    }));
                }

                Ok(json!({
                    "status": "swapped_to_original",
                    "mode": "to_original",
                    "all": true,
                    "restored_count": restored.len(),
                    "restored": restored,
                }))
            } else {
                let pid = req_str(args, "producer_id").map_err(|e| {
                    e.with_hint("Informe producer_id ou passe all=true para restaurar todos os proxies.")
                })?;
                let prod = proj.find_producer_mut(pid).ok_or_else(|| {
                    AppError::not_found(format!("Producer '{pid}' não encontrado no projeto."))
                })?;
                let orig = prod
                    .get_prop("kdenlive:original_resource")
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        AppError::invalid_arg(format!(
                            "Producer '{pid}' não possui 'kdenlive:original_resource' salvo (proxy não está ativo)."
                        ))
                        .with_hint("Use mode='to_proxy' primeiro ou verifique o producer_id.")
                    })?;
                let prev_proxy = prod.get_prop("resource").unwrap_or_default();
                prod.set_prop("resource", orig.clone());
                prod.remove_prop("kdenlive:original_resource");
                prod.remove_prop("kdenlive:proxy_active");

                Ok(json!({
                    "status": "swapped_to_original",
                    "mode": "to_original",
                    "all": false,
                    "producer_id": pid,
                    "restored_resource": orig,
                    "previous_proxy": prev_proxy,
                }))
            }
        }
        other => Err(AppError::invalid_arg(format!(
            "mode inválido para kdenlive_swap_proxy: '{other}'."
        ))
        .with_hint("Use 'to_proxy' ou 'to_original'.")),
    }
}

// ---------------------------------------------------------------------------
// Phase 3 MCP tool schemas (7 new tools)
// ---------------------------------------------------------------------------

pub fn phase3_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "kdenlive_undo",
            "description": "Desfaz uma ou mais edições restaurando um snapshot automático salvo em .<projeto>.kdenlive.history/ (consumindo o snapshot restaurado para que chamadas consecutivas voltem múltiplos passos).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "snapshot_id": { "type": "string", "description": "ID específico de um snapshot retornado por kdenlive_list_snapshots (opcional; se omitido, usa steps)." },
                    "steps": { "type": "integer", "default": 1, "minimum": 1, "description": "Quantas edições voltar atrás (padrão: 1)." }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_redo",
            "description": "Refaz uma ou mais edições desfeitas por kdenlive_undo restaurando o backup salvo em .<projeto>.kdenlive.history/.redo/ (empilhando o estado atual de volta em .history/ para permitir desfazer novamente).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "snapshot_id": { "type": "string", "description": "ID específico de redo_snapshots retornado por kdenlive_list_snapshots (opcional; se omitido, usa steps)." },
                    "steps": { "type": "integer", "default": 1, "minimum": 1, "description": "Quantas edições refazer (padrão: 1)." }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_list_snapshots",
            "description": "Lista os snapshots automáticos de histórico (.kdenlive.history/) disponíveis para um projeto, ordenados do mais recente para o mais antigo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_export_chapters",
            "description": "Exporta os marcadores/guias do projeto como capítulos formatados para YouTube (MM:SS / HH:MM:SS), FFmpeg ffmetadata (;FFMETADATA1) ou JSON estruturado.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "format": {
                        "type": "string",
                        "enum": ["youtube", "ffmetadata", "json"],
                        "default": "youtube",
                        "description": "Formato de saída: 'youtube', 'ffmetadata' ou 'json'."
                    },
                    "output_path": { "type": "string", "description": "Caminho opcional de arquivo para salvar o texto gerado." }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_add_chroma_key",
            "description": "Aplica recorte de fundo chroma key (avfilter.chromakey) com remoção de vazamento de cor (avfilter.despill) em uma faixa ou clipe.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V2" },
                    "entry_index": { "type": "integer" },
                    "key_color": { "type": "string", "default": "0x00FF00", "description": "Cor chave em hex (ex.: '0x00FF00', '#00FF00', '0x0000FF')." },
                    "similarity": { "type": "number", "default": 0.15, "minimum": 0.01, "maximum": 1.0, "description": "Tolerância de cor (0.01 a 1.0)." },
                    "blend": { "type": "number", "default": 0.08, "minimum": 0.0, "maximum": 1.0, "description": "Suavização da borda (0.0 a 1.0)." },
                    "despill": { "type": "boolean", "default": true, "description": "Se true (padrão), adiciona avfilter.despill para remover reflexo verde/azul nas bordas." },
                    "despill_type": { "type": "string", "enum": ["green", "blue"], "description": "Canal de despill ('green' ou 'blue'; auto-inferido de key_color se omitido)." },
                    "despill_mix": { "type": "number", "default": 0.5, "minimum": 0.0, "maximum": 1.0 },
                    "in_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }] },
                    "out_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }] }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_add_styled_subtitles",
            "description": "Converte um arquivo .srt em legendas .ass estilizadas (estilo Reels/Shorts/Cinema/Karaoke) com PlayResX/PlayResY do projeto e aplica avfilter.ass ou gera faixa separada com soft_sub_track=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "srt_path": { "type": "string", "description": "Caminho do arquivo de legendas .srt." },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "style_preset": {
                        "type": "string",
                        "enum": ["reels_bold", "cinema_clean", "box_caption", "karaoke_highlight"],
                        "default": "reels_bold"
                    },
                    "font_name": { "type": "string" },
                    "font_size": { "type": "integer" },
                    "primary_color": { "type": "string", "description": "Cor principal (#RRGGBB, #AARRGGBB ou ASS &HAABBGGRR)." },
                    "secondary_color": { "type": "string", "description": "Cor secundária (usada no preset karaoke_highlight)." },
                    "outline_color": { "type": "string" },
                    "back_color": { "type": "string" },
                    "bold": { "type": "boolean" },
                    "border_style": { "type": "integer", "enum": [1, 3], "description": "1 = contorno + sombra, 3 = caixa opaca/translúcida." },
                    "outline": { "type": "number" },
                    "shadow": { "type": "number" },
                    "alignment": { "type": "integer", "minimum": 1, "maximum": 9, "description": "Alinhamento numpad ASS (2 = inferior centro, 5 = centro, 8 = topo centro)." },
                    "margin_v": { "type": "integer" },
                    "margin_l": { "type": "integer" },
                    "margin_r": { "type": "integer" },
                    "uppercase": { "type": "boolean", "default": false },
                    "srt_output_path":{"type":"string","description":"Exporta o texto primário com as quebras solicitadas em outro SRT."},
                    "max_chars_per_line":{"type":"integer","minimum":1},
                    "max_words_per_line":{"type":"integer","minimum":1},
                    "word_pop_scale":{"type":"number","minimum":1,"maximum":3,"default":1},
                    "secondary_srt_path":{"type":"string"},
                    "secondary_position":{"type":"string","enum":["above","below"],"default":"above"},
                    "soft_sub_track":{"type":"boolean","description":"Gera ASS separado sem aplicar filtro. Passe o caminho retornado ao exportador."},
                    "ass_output_path": { "type": "string", "description": "Caminho opcional para salvar o .ass gerado (padrão: ao lado do projeto)." }
                },
                "required": ["project_path", "srt_path"]
            }
        }),
        json!({
            "name": "kdenlive_swap_proxy",
            "description": "Alterna a mídia de um producer entre o arquivo proxy leve (mode='to_proxy', salvando o caminho original em kdenlive:original_resource) e o arquivo original de alta resolução (mode='to_original', individual ou all=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "mode": {
                        "type": "string",
                        "enum": ["to_proxy", "to_original"],
                        "description": "'to_proxy' troca o producer para o proxy; 'to_original' restaura o original."
                    },
                    "producer_id": { "type": "string", "description": "ID do producer alvo (obrigatório em 'to_proxy' e em 'to_original' quando all=false)." },
                    "proxy_path": { "type": "string", "description": "Caminho do arquivo proxy (obrigatório em mode='to_proxy')." },
                    "all": { "type": "boolean", "default": false, "description": "Em mode='to_original', restaura todos os producers com proxy ativo." }
                },
                "required": ["project_path", "mode"]
            }
        }),
        json!({
            "name": "kdenlive_stabilize_video",
            "description": "Estabiliza um vídeo tremido em 2 passos usando FFmpeg vidstabdetect + vidstabtransform com codificação acelerada opcional e progresso em tempo real.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_path": { "type": "string", "description": "Caminho do vídeo original a estabilizar." },
                    "output_path": { "type": "string", "description": "Caminho do vídeo estabilizado de saída." },
                    "shakiness": { "type": "integer", "default": 5, "minimum": 1, "maximum": 10, "description": "Intensidade esperada de tremor (1..10)." },
                    "accuracy": { "type": "integer", "default": 15, "minimum": 1, "maximum": 15, "description": "Precisão da análise de movimento (1..15)." },
                    "smoothing": { "type": "integer", "default": 10, "minimum": 0, "maximum": 100, "description": "Número de frames de suavização da trajetória." },
                    "zoom": { "type": "number", "default": 0.0, "description": "Zoom percentual extra para ocultar bordas (-100..100)." },
                    "hw_accel": {
                        "type": "string",
                        "enum": ["auto", "cpu", "qsv", "nvenc", "amf", "vaapi", "videotoolbox"],
                        "default": "auto"
                    }
                },
                "required": ["media_path", "output_path"]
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
    use crate::mlt::XmlElement;
    use uuid::Uuid;

    #[test]
    fn hex_to_ass_color_conversions() {
        assert_eq!(hex_to_ass_color("#FFFFFF"), "&H00FFFFFF");
        assert_eq!(hex_to_ass_color("#FF0000"), "&H000000FF");
        assert_eq!(hex_to_ass_color("#00FF00"), "&H0000FF00");
        assert_eq!(hex_to_ass_color("#80112233"), "&H7F332211");
        assert_eq!(hex_to_ass_color("&H00112233"), "&H00112233");
        // 3-digit (#RGB) and 4-digit (#RGBA) shorthand hex
        assert_eq!(hex_to_ass_color("#F00"), "&H000000FF");
        assert_eq!(hex_to_ass_color("#0F8"), "&H0088FF00");
        assert_eq!(hex_to_ass_color("#F00F"), "&H000000FF");
        assert_eq!(hex_to_ass_color("#F000"), "&HFF0000FF");
        assert_eq!(hex_to_ass_color("#0F08"), "&H7700FF00");
    }

    #[test]
    fn add_chroma_key_applies_chromakey_and_despill() {
        let mut proj = MltProject::create_new(
            PathBuf::from("ck_test.kdenlive"),
            1920,
            1080,
            30,
            1,
            709,
            None,
            2,
            1,
        );
        let res = add_chroma_key_op(
            &mut proj,
            &json!({
                "track": "V2",
                "key_color": "#0000ff",
                "similarity": 0.22,
                "blend": 0.1,
                "despill": true,
                "in_tc": 1.0,
                "out_tc": 4.0
            }),
        )
        .unwrap();

        assert_eq!(res["status"], json!("chroma_key_added"));
        assert_eq!(res["key_color"], json!("0x0000FF"));
        assert_eq!(res["despill_type"], json!("blue"));
        assert!(res["despill_filter_id"].is_string());

        let pl = proj.root.find_child_with_attr("playlist", "id", "track_v2").unwrap();
        let filters: Vec<&XmlElement> = pl.child_elements().filter(|e| e.name == "filter").collect();
        assert_eq!(filters.len(), 2);
        assert_eq!(filters[0].get_prop("mlt_service").as_deref(), Some("avfilter.chromakey"));
        assert_eq!(filters[0].get_prop("av.color").as_deref(), Some("0x0000FF"));
        assert_eq!(filters[0].attr("in"), Some("30"));
        assert_eq!(filters[0].attr("out"), Some("119"));
        assert_eq!(filters[1].get_prop("mlt_service").as_deref(), Some("avfilter.despill"));
        assert_eq!(filters[1].get_prop("av.type").as_deref(), Some("blue"));
        assert_eq!(filters[1].attr("in"), Some("30"));
        assert_eq!(filters[1].attr("out"), Some("119"));
    }

    #[test]
    fn add_styled_subtitles_generates_ass_and_applies_filter() {
        let base = std::env::temp_dir().join(format!("kdenlive_ass_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let srt_path = base.join("captions.srt");
        fs::write(
            &srt_path,
            "1\n00:00:00,500 --> 00:00:02,500\nOlá Mundo Reels\n\n2\n00:00:03,000 --> 00:00:05,250\nLinha 1\nLinha 2\n",
        )
        .unwrap();

        let proj_path = base.join("reels.kdenlive");
        let mut proj = MltProject::create_new(proj_path, 1080, 1920, 30, 1, 709, None, 2, 1);

        let res = add_styled_subtitles_op(
            &mut proj,
            &json!({
                "srt_path": srt_path.to_string_lossy(),
                "track": "V1",
                "style_preset": "karaoke_highlight",
                "font_name": "Montserrat",
                "uppercase": true
            }),
        )
        .unwrap();

        assert_eq!(res["status"], json!("styled_subtitles_added"));
        assert_eq!(res["cues_count"], json!(2));
        assert_eq!(res["play_res_x"], json!(1080));
        assert_eq!(res["play_res_y"], json!(1920));

        let ass_path = PathBuf::from(res["ass_path"].as_str().unwrap());
        assert!(ass_path.is_file());
        let ass_text = fs::read_to_string(&ass_path).unwrap();
        assert!(ass_text.contains("PlayResX: 1080"));
        assert!(ass_text.contains("PlayResY: 1920"));
        assert!(ass_text.contains("Style: Default,Montserrat,"));
        assert!(ass_text.contains("{\\kf"));
        assert!(ass_text.contains("OLÁ"));
        assert!(ass_text.contains("\\N"));

        let pl = proj.root.find_child_with_attr("playlist", "id", "track_v1").unwrap();
        let flt = pl
            .child_elements()
            .find(|e| e.name == "filter" && e.get_prop("mlt_service").as_deref() == Some("avfilter.ass"))
            .expect("avfilter.ass filter must be attached");
        assert_eq!(flt.get_prop("av.filename").as_deref(), Some(norm_path(&ass_path).as_str()));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn swap_proxy_roundtrip_single_and_all() {
        let base = std::env::temp_dir().join(format!("kdenlive_proxy_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let orig_a = base.join("cam_a_4k.mp4");
        let proxy_a = base.join("cam_a_proxy.mp4");
        let orig_b = base.join("cam_b_4k.mp4");
        let proxy_b = base.join("cam_b_proxy.mp4");
        fs::write(&orig_a, b"4k_a").unwrap();
        fs::write(&proxy_a, b"proxy_a").unwrap();
        fs::write(&orig_b, b"4k_b").unwrap();
        fs::write(&proxy_b, b"proxy_b").unwrap();

        let mut proj = MltProject::create_new(base.join("p.kdenlive"), 1920, 1080, 30, 1, 709, None, 2, 1);
        let mut p1 = XmlElement::with_attrs("producer", vec![("id", "producer1".to_string()), ("in", "0".to_string()), ("out", "89".to_string())]);
        p1.set_prop("resource", norm_path(&orig_a));
        p1.set_prop("mlt_service", "avformat-novalidate");
        proj.insert_producer(p1);

        let mut p2 = XmlElement::with_attrs("producer", vec![("id", "producer2".to_string()), ("in", "0".to_string()), ("out", "89".to_string())]);
        p2.set_prop("resource", format!("2.0000:{}", norm_path(&orig_b)));
        p2.set_prop("mlt_service", "timewarp");
        proj.insert_producer(p2);

        // Swap both to proxy
        let r1 = swap_proxy_op(&mut proj, &json!({
            "mode": "to_proxy",
            "producer_id": "producer1",
            "proxy_path": proxy_a.to_string_lossy()
        }))
        .unwrap();
        assert_eq!(r1["status"], json!("swapped_to_proxy"));
        assert_eq!(proj.find_producer("producer1").unwrap().get_prop("resource").as_deref(), Some(norm_path(&proxy_a).as_str()));
        assert_eq!(proj.find_producer("producer1").unwrap().get_prop("kdenlive:original_resource").as_deref(), Some(norm_path(&orig_a).as_str()));

        let r2 = swap_proxy_op(&mut proj, &json!({
            "mode": "to_proxy",
            "producer_id": "producer2",
            "proxy_path": proxy_b.to_string_lossy()
        }))
        .unwrap();
        assert_eq!(
            r2["proxy_resource"].as_str(),
            Some(format!("2.0000:{}", norm_path(&proxy_b)).as_str())
        );

        // Restore producer1 individually
        let b1 = swap_proxy_op(&mut proj, &json!({
            "mode": "to_original",
            "producer_id": "producer1"
        }))
        .unwrap();
        assert_eq!(b1["restored_resource"], json!(norm_path(&orig_a)));
        assert!(proj.find_producer("producer1").unwrap().get_prop("kdenlive:original_resource").is_none());

        // Restore remaining with all=true
        let b_all = swap_proxy_op(&mut proj, &json!({
            "mode": "to_original",
            "all": true
        }))
        .unwrap();
        assert_eq!(b_all["restored_count"], json!(1));
        assert_eq!(
            proj.find_producer("producer2").unwrap().get_prop("resource").as_deref(),
            Some(format!("2.0000:{}", norm_path(&orig_b)).as_str())
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn undo_list_and_export_chapters_ops_work_end_to_end() {
        let base = std::env::temp_dir().join(format!("kdenlive_p3ops_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let proj_path = base.join("ops.kdenlive");
        let p_str = proj_path.to_string_lossy().to_string();

        let mut proj = MltProject::create_new(proj_path.clone(), 1920, 1080, 30, 1, 709, None, 1, 1);
        proj.add_marker(0.0, "Início", 0).unwrap();
        proj.save().unwrap();

        proj.add_marker(65.0, "Parte 2", 0).unwrap();
        proj.save().unwrap();

        let out_txt = base.join("chapters.txt");
        let ch = export_chapters_op(&json!({
            "project_path": p_str,
            "format": "youtube",
            "output_path": out_txt.to_string_lossy()
        }))
        .unwrap();
        assert_eq!(ch["written"], json!(true));
        assert_eq!(fs::read_to_string(&out_txt).unwrap(), "00:00 Início\n01:05 Parte 2");

        let listed = list_snapshots_op(&json!({ "project_path": p_str })).unwrap();
        assert_eq!(listed["count"], json!(1));

        let undone = undo_op(&json!({ "project_path": p_str, "steps": 1 })).unwrap();
        assert_eq!(undone["status"], json!("restored"));

        let ch_after = export_chapters_op(&json!({
            "project_path": p_str,
            "format": "youtube"
        }))
        .unwrap();
        assert_eq!(ch_after["chapter_count"], json!(1));
        assert_eq!(ch_after["content"], json!("00:00 Início"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn phase3_schemas_have_seven_tools_with_strict_enums_and_oneof() {
        let schemas = phase3_tool_schemas();
        assert_eq!(schemas.len(), 8);
        let names: Vec<&str> = schemas.iter().filter_map(|s| s["name"].as_str()).collect();
        for expected in [
            "kdenlive_undo",
            "kdenlive_redo",
            "kdenlive_list_snapshots",
            "kdenlive_export_chapters",
            "kdenlive_add_chroma_key",
            "kdenlive_add_styled_subtitles",
            "kdenlive_swap_proxy",
            "kdenlive_stabilize_video",
        ] {
            assert!(names.contains(&expected), "missing schema for {expected}");
        }
        let ck = schemas.iter().find(|s| s["name"] == "kdenlive_add_chroma_key").unwrap();
        assert!(ck["inputSchema"]["properties"]["in_tc"]["oneOf"].is_array());
        assert!(ck["inputSchema"]["properties"]["out_tc"]["oneOf"].is_array());
    }

    #[test]
    fn add_styled_subtitles_validates_target_before_writing_ass() {
        let base = std::env::temp_dir().join(format!("kdenlive_ass_atomic_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let srt_path = base.join("captions.srt");
        fs::write(&srt_path, "1\n00:00:00,500 --> 00:00:02,000\nOi\n").unwrap();
        let ass_out = base.join("should_not_exist.ass");
        let mut proj = MltProject::create_new(base.join("p.kdenlive"), 1920, 1080, 30, 1, 709, None, 1, 1);

        // Invalid track
        let err1 = add_styled_subtitles_op(
            &mut proj,
            &json!({
                "srt_path": srt_path.to_string_lossy(),
                "track": "V99",
                "ass_output_path": ass_out.to_string_lossy()
            }),
        );
        assert!(err1.is_err());
        assert!(!ass_out.exists(), ".ass file must not be written when track is invalid");

        // Invalid entry_index
        let err2 = add_styled_subtitles_op(
            &mut proj,
            &json!({
                "srt_path": srt_path.to_string_lossy(),
                "track": "V1",
                "entry_index": 5,
                "ass_output_path": ass_out.to_string_lossy()
            }),
        );
        assert!(err2.is_err());
        assert!(!ass_out.exists(), ".ass file must not be written when entry_index is out of bounds");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn export_chapters_refuses_to_overwrite_project_file() {
        let base = std::env::temp_dir().join(format!("kdenlive_chap_safe_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let proj_path = base.join("safe.kdenlive");
        let p_str = proj_path.to_string_lossy().to_string();
        let mut proj = MltProject::create_new(proj_path.clone(), 1920, 1080, 30, 1, 709, None, 1, 1);
        proj.add_marker(0.0, "Intro", 0).unwrap();
        proj.save().unwrap();
        let before = fs::read_to_string(&proj_path).unwrap();

        let err = export_chapters_op(&json!({
            "project_path": p_str,
            "format": "youtube",
            "output_path": p_str
        }));
        assert!(err.is_err(), "export_chapters_op must refuse overwriting project_path");
        assert_eq!(fs::read_to_string(&proj_path).unwrap(), before);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn swap_proxy_rejects_generative_producers() {
        let base = std::env::temp_dir().join(format!("kdenlive_proxy_gen_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let proxy_file = base.join("proxy.mp4");
        fs::write(&proxy_file, b"proxy").unwrap();

        let mut proj = MltProject::create_new(base.join("p.kdenlive"), 1920, 1080, 30, 1, 709, None, 1, 1);
        let mut color = XmlElement::with_attrs(
            "producer",
            vec![("id", "col1".to_string()), ("in", "0".to_string()), ("out", "89".to_string())],
        );
        color.set_prop("mlt_service", "color");
        color.set_prop("resource", "0x000000ff");
        proj.insert_producer(color);

        let err = swap_proxy_op(
            &mut proj,
            &json!({
                "mode": "to_proxy",
                "producer_id": "col1",
                "proxy_path": proxy_file.to_string_lossy()
            }),
        );
        assert!(err.is_err(), "swap_proxy_op must reject generative producers");
        let _ = fs::remove_dir_all(&base);
    }
}
