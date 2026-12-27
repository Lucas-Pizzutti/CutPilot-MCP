//! Para kits, consulte dispatch antes de project_op (somente apply usa o projeto).
//! Edição local da Onda 5. Intervalos em frames com fim exclusivo.
use crate::{
    craftsuite::{bad, ffmpeg, input, run, schema},
    error::{AppError, AppResult},
    mlt::{atomic_write_bytes, norm_path, MltProject, XmlElement as El, XmlNode},
    phase2::{capture_entry_fingerprint, find_linked_targets, EntryFingerprint},
    timecode::{parse_xml_frame, seconds_to_frames as frames},
    tools::*,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
const NAMES: [&str; 7] = [
    "kdenlive_edit_by_transcript",
    "kdenlive_auto_switch_multicam",
    "kdenlive_add_jl_cut",
    "kdenlive_match_color",
    "kdenlive_assemble_on_beats",
    "kdenlive_add_mask",
    "kdenlive_manage_brand_kit",
];
pub type ProjectOpFn = fn(&mut MltProject, &Value) -> AppResult<Value>;
pub fn project_op(name: &str) -> Option<ProjectOpFn> {
    let ops: [ProjectOpFn; 7] = [edit, multicam, jl, color, assemble, mask, apply_brand];
    Some(ops[NAMES.iter().position(|n| *n == name)?])
}
pub fn dispatch(name: &str, args: &Value) -> Option<AppResult<Value>> {
    (name == NAMES[6] && args["action"] != "apply").then(|| brand(&brand_dir(), args))
}
pub fn tool_annotation_flags(name: &str) -> Option<(bool, bool, bool, bool)> {
    NAMES.contains(&name).then_some((false, true, false, false))
}
pub fn tool_schemas() -> Vec<Value> {
    let mut tools=vec![
 schema(NAMES[0],"Remove palavras e intervalos em sincronia, com fades de áudio.","project_path transcript_json_path","track linked_tracks:strings auto_link:boolean remove_fillers:boolean filler_words:strings micro_fade_ms:number dry_run:boolean"),
 schema(NAMES[1],"Alterna câmeras por energia de fala nas faixas pareadas.","project_path audio_tracks video_tracks","audio_tracks:strings video_tracks:strings wide_track both_speaking_wide:boolean min_hold_s:number l_cut_s:number dry_run:boolean"),
 schema(NAMES[2],"Estende o áudio antes (J) ou depois (L) do vídeo.","project_path kind offset_s track audio_track entry_index","kind:j_cut|l_cut offset_s:number entry_index:integer"),
 schema(NAMES[3],"Aproxima luminância, temperatura e saturação de um quadro.","project_path reference_path entry_index","reference_s:number track entry_index:integer strength:number dry_run:boolean"),
 schema(NAMES[4],"Monta mídia entre batidas consecutivas com fades nas pontas.","project_path media_paths","media_paths:strings beat_times_s:numbers audio_path min_clip_s:number track transition_s:number"),
 schema(NAMES[5],"Spotlight em coordenadas normalizadas de centro e tamanho.","project_path shape","track entry_index:integer shape:circle|rect|vignette invert:boolean"),
 schema(NAMES[6],"Gerencia kits locais e aplica padrões ao projeto e LUT à faixa.","action","action:list|get|save|delete|apply id project_path track")];
    let num = json!({"type":"number","minimum":0});
    let unit = json!({"type":"number","minimum":0,"maximum":1});
    for t in &mut tools {
        let s = &mut t["inputSchema"];
        s["additionalProperties"] = json!(false);
        for (k, v) in s["properties"].as_object_mut().unwrap() {
            if v["type"] == "array" {
                v["minItems"] = json!(1);
                v["items"] = if k == "beat_times_s" {
                    num.clone()
                } else {
                    json!({"type":"string","minLength":1})
                };
            }
            if v["type"] == "number" || v["type"] == "integer" {
                v["minimum"] = json!(0);
            }
            if k == "track" {
                v["default"] = json!("V1");
            }
        }
    }
    let prop = |i: usize, k: &str, v: Value, tools: &mut Vec<Value>| {
        tools[i]["inputSchema"]["properties"][k] = v
    };
    prop(
        0,
        "remove_ranges",
        json!({"type":"array","items":{"type":"object","additionalProperties":false,"required":["start_s","end_s"],"properties":{"start_s":num,"end_s":num}}}),
        &mut tools,
    );
    for (i, k, d) in [
        (0, "micro_fade_ms", 25.),
        (1, "min_hold_s", 2.5),
        (1, "l_cut_s", 0.3),
    ] {
        tools[i]["inputSchema"]["properties"][k]["default"] = json!(d);
    }
    tools[0]["inputSchema"]["properties"]["auto_link"]["default"] = json!(true);
    prop(3, "strength", unit.clone(), &mut tools);
    tools[4]["inputSchema"]["oneOf"] =
        json!([{"required":["beat_times_s"]},{"required":["audio_path"]}]);
    for k in ["x", "y", "width", "height", "softness", "dim_background"] {
        prop(5, k, unit.clone(), &mut tools);
    }
    let string = json!({"type":"string","minLength":1});
    prop(
        6,
        "id",
        json!({"type":"string","pattern":"^[A-Za-z0-9_-]{1,64}$"}),
        &mut tools,
    );
    prop(
        6,
        "kit",
        json!({"type":"object","minProperties":1,"additionalProperties":false,"properties":{"palette":{"type":"array","items":{"type":"string","pattern":"^#[a-fA-F0-9]{6}$"}},"font":string,"default_lut":string,"lower_third":string,"target_lufs":{"type":"number","minimum":-70,"maximum":0},"ass_style":string}}),
        &mut tools,
    );
    tools[6]["inputSchema"]["oneOf"] = json!([{"properties":{"action":{"const":"list"}}},{"properties":{"action":{"enum":["get","delete"]}},"required":["id"]},{"properties":{"action":{"const":"save"}},"required":["id","kit"]},{"properties":{"action":{"const":"apply"}},"required":["id","project_path"]}]);
    tools
}
fn number(a: &Value, k: &str) -> AppResult<f64> {
    a[k].as_f64().filter(|n| *n >= 0.).ok_or_else(|| bad(k))
}
fn track(p: &MltProject, t: &str, audio: bool) -> AppResult<String> {
    let id = p.resolve_track_id(t)?;
    if p.is_track_audio(&id) != audio {
        return Err(bad("Tipo de faixa incompatível"));
    }
    Ok(id)
}
fn video(p: &MltProject, a: &Value) -> AppResult<String> {
    track(p, opt_str(a, "track").unwrap_or("V1"), false)
}
fn clip(p: &MltProject, id: &str, i: usize) -> AppResult<EntryFingerprint> {
    capture_entry_fingerprint(p, id, i)
        .filter(|f| f.is_entry)
        .ok_or_else(|| bad("entry_index inválido"))
}
fn items(p: &MltProject, id: &str) -> AppResult<Vec<El>> {
    Ok(p.root
        .find_child_with_attr("playlist", "id", id)
        .ok_or_else(|| bad("playlist"))?
        .child_elements()
        .filter(|e| matches!(e.name.as_str(), "blank" | "entry"))
        .cloned()
        .collect())
}
fn replace(p: &mut MltProject, id: &str, entries: Vec<El>) -> AppResult<()> {
    let pl = p.playlist_mut(id)?;
    let ix = pl.playlist_item_indices();
    let at = ix.first().copied().unwrap_or(pl.children.len());
    for i in ix.into_iter().rev() {
        pl.children.remove(i);
    }
    pl.children
        .splice(at..at, entries.into_iter().map(XmlNode::Element));
    Ok(())
}
fn blank(n: u64) -> El {
    El::with_attrs("blank", vec![("length", n.to_string())])
}
fn len(p: &MltProject, e: &El) -> u64 {
    if e.name == "blank" {
        parse_xml_frame(e.attr("length").unwrap_or("0"), p.fps())
    } else {
        let (i, o) = p.entry_frame_range(e);
        o - i + 1
    }
}
fn fade(e: &mut El, service: &str, start: u64, end: u64, up: bool) {
    let mut f = El::with_attrs(
        "filter",
        vec![("in", start.to_string()), ("out", end.to_string())],
    );
    f.set_prop("mlt_service", service);
    if service == "volume" {
        f.set_prop(
            "level",
            format!(
                "0={};{}={}",
                if up { -60 } else { 0 },
                end - start,
                if up { 0 } else { -60 }
            ),
        );
    } else {
        f.set_prop("start", if up { "0" } else { "1" });
        f.set_prop("end", if up { "1" } else { "0" });
    }
    e.push_child(f)
}
// Conserva os trechos indicados. Na multicâmera, preenche o restante com lacunas.
fn retain(
    p: &mut MltProject,
    id: &str,
    keep: &[(u64, u64)],
    ripple: bool,
    fade_frames: u64,
) -> AppResult<()> {
    let mut out = vec![];
    let mut pos = 0;
    let mut cursor = 0;
    for e in items(p, id)? {
        let end = pos + len(p, &e);
        for &(a, b) in keep
            .iter()
            .skip_while(|(_, b)| *b <= pos)
            .take_while(|(a, _)| *a < end)
        {
            let l = a.max(pos);
            let r = b.min(end);
            if r <= l {
                continue;
            }
            if !ripple && l > cursor {
                out.push(blank(l - cursor))
            }
            cursor = r;
            if e.name == "blank" {
                out.push(blank(r - l));
                continue;
            }
            let mut part = e.clone();
            let first = p.entry_frame_range(&e).0 + l - pos;
            let last = first + r - l - 1;
            part.set_attr("in", first.to_string());
            part.set_attr("out", last.to_string());
            let n = fade_frames.min((r - l) / 2);
            if n > 0 {
                if l == a && a > 0 {
                    fade(&mut part, "volume", first, first + n, true)
                }
                if r == b && b < u64::MAX {
                    fade(&mut part, "volume", last - n, last, false)
                }
            }
            out.push(part)
        }
        pos = end;
    }
    if !ripple && pos > cursor {
        out.push(blank(pos - cursor))
    }
    replace(p, id, out)
}
fn edit(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let id = video(p, a)?;
    let fps = p.fps();
    let raw = fs::read(input(a, "transcript_json_path")?)?;
    let raw = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
    let doc: Value = serde_json::from_slice(raw)?;
    let mut cuts = vec![];
    let mut add = |v: &Value, s: &str, e: &str| -> AppResult<()> {
        let pair = (frames(number(v, s)?, fps), frames(number(v, e)?, fps));
        if pair.0 >= pair.1 {
            return Err(bad("Intervalo vazio ou invertido"));
        }
        cuts.push(pair);
        Ok(())
    };
    for v in a["remove_ranges"].as_array().into_iter().flatten() {
        add(v, "start_s", "end_s")?
    }
    if opt_bool(a, "remove_fillers", false) {
        let words: Vec<String> =
            serde_json::from_value(a.get("filler_words").cloned().unwrap_or(json!([
                "éé", "ééé", "hum", "hmm", "tipo", "uh", "um", "uhm"
            ])))?;
        for seg in doc["segments"].as_array().ok_or_else(|| bad("segments"))? {
            for w in seg["words"]
                .as_array()
                .filter(|l| !l.is_empty())
                .ok_or_else(|| bad("Transcrição sem palavras"))?
            {
                let token = req_str(w, "word")?
                    .trim_matches(|c: char| !c.is_alphabetic())
                    .to_lowercase();
                if words.iter().any(|s| s.to_lowercase() == token) {
                    add(w, "start", "end")?
                }
            }
        }
    }
    cuts.sort_unstable();
    let mut merged: Vec<(u64, u64)> = vec![];
    let duration = frames(p.playlist_duration(&id), fps);
    for (l, r) in cuts {
        if l >= duration {
            return Err(bad("Corte fora da faixa"));
        }
        let r = r.min(duration);
        if let Some(last) = merged.last_mut().filter(|x| x.1 >= l) {
            last.1 = last.1.max(r)
        } else {
            merged.push((l, r))
        }
    }
    let mut ids = BTreeSet::from([id.clone()]);
    if let Some(list) = a["linked_tracks"].as_array() {
        for t in list {
            ids.insert(p.resolve_track_id(t.as_str().ok_or_else(|| bad("linked_tracks"))?)?);
        }
    } else if opt_bool(a, "auto_link", true) {
        for (i, e) in items(p, &id)?.iter().enumerate() {
            if e.name == "entry" {
                let fp = clip(p, &id, i)?;
                for (t, _) in find_linked_targets(p, &id, i, &fp, &json!({"auto_link":true}))? {
                    ids.insert(t);
                }
            }
        }
    }
    let mut keep = vec![];
    let mut cursor = 0;
    for &(l, r) in &merged {
        if l > cursor {
            keep.push((cursor, l))
        }
        cursor = r
    }
    keep.push((cursor, u64::MAX));
    let dry = opt_bool(a, "dry_run", false);
    let ms = opt_f64(a, "micro_fade_ms", 25.);
    if ms < 0. {
        return Err(bad("micro_fade_ms"));
    }
    if !dry && !merged.is_empty() {
        for t in &ids {
            let n = if p.is_track_audio(t) && ms > 0. {
                frames(ms / 1000., fps).max(1)
            } else {
                0
            };
            retain(p, t, &keep, true, n)?
        }
    }
    Ok(json!({"dry_run":dry,"removed_frames":merged,"tracks":ids}))
}

fn jl(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let v = video(p, a)?;
    let id = track(p, req_str(a, "audio_track")?, true)?;
    let i = req_usize(a, "entry_index")?;
    let vf = clip(p, &v, i)?;
    let mut entries = items(p, &id)?;
    let j = (0..entries.len())
        .find(|&j| clip(p, &id, j).is_ok_and(|f| f.start_f == vf.start_f))
        .ok_or_else(|| bad("Áudio desalinhado"))?;
    let f = clip(p, &id, j)?;
    let n = frames(number(a, "offset_s")?, p.fps());
    if n == 0 {
        return Err(bad("offset_s"));
    }
    let before = match req_str(a, "kind")? {
        "j_cut" => true,
        "l_cut" => false,
        _ => return Err(bad("kind")),
    };
    let neighbor = if before {
        let start = f
            .in_f
            .checked_sub(n)
            .ok_or_else(|| bad("Pré-roll insuficiente"))?;
        entries[j].set_attr("in", start.to_string());
        j.checked_sub(1)
            .ok_or_else(|| bad("Antes do início da timeline"))?
    } else {
        let prod = p
            .find_producer(&f.producer)
            .ok_or_else(|| bad("producer"))?;
        let end = f.out_f.checked_add(n).ok_or_else(|| bad("offset_s"))?;
        if end >= frames(p.producer_duration_seconds(prod), p.fps()) {
            return Err(bad("Pós-roll insuficiente"));
        }
        entries[j].set_attr("out", end.to_string());
        j + 1
    };
    if let Some(e) = entries.get_mut(neighbor) {
        let size = len(p, e);
        if n > size || n == size && e.name == "entry" {
            return Err(bad("O deslocamento eliminaria o clipe vizinho"));
        }
        if n == size {
            entries.remove(neighbor);
        } else if e.name == "blank" {
            *e = blank(size - n)
        } else {
            let (l, r) = p.entry_frame_range(e);
            if before {
                e.set_attr("out", (r - n).to_string())
            } else {
                e.set_attr("in", (l + n).to_string())
            }
        }
    }
    replace(p, &id, entries)?;
    Ok(json!({"audio_track":id,"offset_frames":n,"kind":a["kind"]}))
}
// RMS de PCM mono em janelas de 100 ms. Decodificação separada da decisão de fala.
// WAV PCM16 não requer decodificador externo. Lê em blocos e aceita chunks
// opcionais antes dos dados, inclusive LIST/JUNK com alinhamento de 16 bits.
fn wav_energy(
    path: &str,
    start: f64,
    position: f64,
    duration: f64,
    energy: &mut [f64],
) -> AppResult<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(path)?;
    let mut header = [0; 12];
    if file.read_exact(&mut header).is_err() || &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Ok(false);
    }
    let mut format = None;
    let length = file.metadata()?.len();
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)?;
        let size = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as u64;
        let offset = file.stream_position()?;
        if offset + size > length {
            return Err(bad("WAV truncado"));
        }
        match &chunk[..4] {
            b"fmt " if size >= 16 => {
                let mut fmt = [0; 16];
                file.read_exact(&mut fmt)?;
                let channels = u16::from_le_bytes([fmt[2], fmt[3]]) as usize;
                let hz = u32::from_le_bytes(fmt[4..8].try_into().unwrap()) as u64;
                if fmt[..2] != [1, 0]
                    || fmt[14..] != [16, 0]
                    || !(1..=32).contains(&channels)
                    || !(1000..=384000).contains(&hz)
                {
                    return Ok(false);
                }
                format = Some((channels, hz));
            }
            b"data" => {
                let Some((channels, hz)) = format else {
                    return Ok(false);
                };
                let stride = 2 * channels;
                let first = (start * hz as f64).round() as u64;
                let mut count = (size / stride as u64)
                    .saturating_sub(first)
                    .min((duration * hz as f64).round() as u64);
                if count == 0 {
                    return Err(bad("WAV sem amostras no intervalo"));
                }
                file.seek(SeekFrom::Start(offset + first * stride as u64))?;
                let mut frame = (position * hz as f64).round() as u64;
                let mut buf = vec![0; 4096 * stride];
                while count > 0 {
                    let n = count.min(4096);
                    let block = &mut buf[..n as usize * stride];
                    file.read_exact(block)?;
                    for sample in block.chunks_exact(stride) {
                        if let Some(sum) = energy.get_mut((frame * 10 / hz) as usize) {
                            let power: f64 = sample
                                .chunks_exact(2)
                                .map(|b| (i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.).powi(2))
                                .sum();
                            *sum += power * 10. / (channels as f64 * hz as f64);
                        }
                        frame += 1;
                    }
                    count -= n;
                }
                return Ok(true);
            }
            _ => {}
        }
        file.seek(SeekFrom::Start(offset + size + size % 2))?;
    }
}

fn levels(p: &MltProject, id: &str, total: u64) -> AppResult<Vec<f64>> {
    let mut energy = vec![0.; (total as f64 * 10. / p.fps()).ceil() as usize];
    let mut pos = 0;
    for (index, e) in items(p, id)?.iter().enumerate() {
        let n = len(p, e);
        if e.name == "entry" && pos < total {
            let (path, start) = source(p, &clip(p, id, index)?)?;
            let duration = n.min(total - pos) as f64 / p.fps();
            if wav_energy(&path, start, pos as f64 / p.fps(), duration, &mut energy)? {
                pos += n;
                continue;
            }
            let mut cmd = ffmpeg()?;
            cmd.args([
                "-ss",
                &start.to_string(),
                "-i",
                &path,
                "-t",
                &duration.to_string(),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "8000",
                "-f",
                "s16le",
                "pipe:1",
            ]);
            let o = crate::env::run_cmd_timeout(&mut cmd, 600, "RMS")?;
            if !o.status.success() || o.stdout.is_empty() {
                return Err(AppError::process("Falha ao decodificar áudio"));
            }
            let base = (pos as f64 * 8000. / p.fps()).round() as usize;
            for (i, b) in o.stdout.chunks_exact(2).enumerate() {
                if let Some(v) = energy.get_mut((base + i) / 800) {
                    *v += (i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.).powi(2) / 800.;
                }
            }
        }
        pos += n;
    }
    Ok(energy.into_iter().map(f64::sqrt).collect())
}
fn source(p: &MltProject, f: &EntryFingerprint) -> AppResult<(String, f64)> {
    let raw = p
        .find_producer(&f.producer)
        .and_then(|e| e.get_prop("resource"))
        .ok_or_else(|| bad("resource"))?;
    let path = p.resolve_resource_path(&raw);
    if !Path::new(&path).is_file() {
        return Err(bad("Mídia local ausente"));
    }
    Ok((path, f.in_f as f64 / p.fps()))
}
pub(super) fn decisions(
    rms: &[Vec<f64>],
    wide: bool,
    hold: usize,
    delay: usize,
) -> Vec<(usize, usize)> {
    let mut cuts = vec![];
    let mut candidate = None;
    for i in 0..rms[0].len() {
        let mut active = 0;
        let mut best = 0;
        let mut peak = 0.01;
        for (j, row) in rms.iter().enumerate() {
            if row[i] > 0.01 {
                active += 1;
                if row[i] > peak {
                    peak = row[i];
                    best = j
                }
            }
        }
        let current = cuts.last().copied().unwrap_or((0, 0));
        let next = if active == 0 {
            current.1
        } else if wide && active > 1 {
            rms.len()
        } else {
            best
        };
        if i == 0 {
            cuts.push((0, next));
            continue;
        }
        if next == current.1 {
            candidate = None;
            continue;
        }
        if candidate.is_none_or(|(who, _)| who != next) {
            candidate = Some((next, i))
        }
        if i - current.0 >= hold && i - candidate.unwrap().1 >= delay {
            cuts.push((i, next));
            candidate = None;
        }
    }
    cuts
}
fn multicam(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let resolve = |k: &str, audio| -> AppResult<Vec<String>> {
        a[k].as_array()
            .filter(|l| !l.is_empty())
            .ok_or_else(|| bad(k))?
            .iter()
            .map(|v| track(p, v.as_str().ok_or_else(|| bad(k))?, audio))
            .collect()
    };
    let audio = resolve("audio_tracks", true)?;
    let mut video = resolve("video_tracks", false)?;
    if audio.len() != video.len() || audio.len() < 2 {
        return Err(bad("Informe ao menos dois pares A/V"));
    }
    if let Some(w) = opt_str(a, "wide_track") {
        video.push(track(p, w, false)?)
    }
    let wide = opt_bool(a, "both_speaking_wide", false);
    if wide && video.len() == audio.len() {
        return Err(bad("wide_track"));
    }
    let total = frames(p.playlist_duration(&video[0]), p.fps());
    if total == 0
        || video
            .iter()
            .any(|t| frames(p.playlist_duration(t), p.fps()) != total)
        || video.iter().collect::<BTreeSet<_>>().len() != video.len()
        || audio.iter().collect::<BTreeSet<_>>().len() != audio.len()
    {
        return Err(bad(
            "Use câmeras distintas, sincronizadas e de mesma duração",
        ));
    }
    let rms = audio
        .iter()
        .map(|t| levels(p, t, total))
        .collect::<AppResult<Vec<_>>>()?;
    let hold = opt_f64(a, "min_hold_s", 2.5);
    let delay = opt_f64(a, "l_cut_s", 0.3);
    if hold < 0. || delay < 0. {
        return Err(bad("Tempos negativos"));
    }
    let cuts = decisions(
        &rms,
        wide,
        (hold * 10.).ceil() as usize,
        (delay * 10.).ceil() as usize,
    );
    let mut ranges = vec![vec![]; video.len()];
    let mut plan = vec![];
    for (i, &(ts, cam)) in cuts.iter().enumerate() {
        let l = frames(ts as f64 / 10., p.fps());
        let r = cuts
            .get(i + 1)
            .map_or(total, |c| frames(c.0 as f64 / 10., p.fps()));
        ranges[cam].push((l, r));
        plan.push(json!({"track":video[cam],"start_frame":l,"end_frame":r}));
    }
    let dry = opt_bool(a, "dry_run", false);
    if !dry {
        for (t, k) in video.iter().zip(ranges) {
            retain(p, t, &k, false, 0)?
        }
    }
    Ok(json!({"dry_run":dry,"cuts":plan}))
}
fn stats(path: &str, s: f64) -> AppResult<[f64; 4]> {
    let text = run(ffmpeg()?.args([
        "-ss",
        &s.to_string(),
        "-i",
        path,
        "-frames:v",
        "1",
        "-vf",
        "signalstats,metadata=mode=print:file=-",
        "-an",
        "-f",
        "null",
        "-",
    ]))?;
    let get = |k: &str| {
        text.lines()
            .find_map(|l| {
                l.strip_prefix(&format!("lavfi.signalstats.{k}="))?
                    .trim()
                    .parse::<f64>()
                    .ok()
            })
            .ok_or_else(|| bad("signalstats sem quadro"))
    };
    Ok([get("YAVG")?, get("UAVG")?, get("VAVG")?, get("SATAVG")?])
}
fn filters(
    p: &mut MltProject,
    id: &str,
    i: Option<usize>,
    list: &[(&str, Value)],
) -> AppResult<()> {
    for (s, params) in list {
        push_filter_to_target_frames(p, id, i, s, params.as_object().unwrap(), None, None)?;
    }
    Ok(())
}
fn color(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let t = video(p, a)?;
    let i = req_usize(a, "entry_index")?;
    let (path, s) = source(p, &clip(p, &t, i)?)?;
    let k = opt_f64(a, "strength", 1.);
    if !(0.0..=1.).contains(&k) {
        return Err(bad("strength"));
    }
    let r = stats(
        &norm_path(&input(a, "reference_path")?),
        opt_f64(a, "reference_s", 0.),
    )?;
    let x = stats(&path, s)?;
    let gain = 1. + k * ((r[0] / x[0].max(1.)).clamp(0.5, 2.) - 1.);
    let temp = (6500. + k * 30. * (r[2] - x[2] - r[1] + x[1])).clamp(1000., 40000.);
    let sat = 1. + k * (((r[3] + 1.) / (x[3] + 1.)).clamp(0., 3.) - 1.);
    let list = [
        (
            "lift_gamma_gain",
            json!({"gain_r":gain,"gain_g":gain,"gain_b":gain}),
        ),
        (
            "avfilter.colortemperature",
            json!({"av.temperature":temp.round()}),
        ),
        ("avfilter.eq", json!({"av.saturation":sat})),
    ];
    let dry = opt_bool(a, "dry_run", false);
    if !dry && k > 0. {
        filters(p, &t, Some(i), &list)?
    }
    Ok(json!({"dry_run":dry,"reference":r,"target":x,"filters":list}))
}
fn assemble(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let t = video(p, a)?;
    let fps = p.fps();
    let paths: Vec<String> = serde_json::from_value(a["media_paths"].clone())?;
    if paths.is_empty() || paths.iter().any(|s| !Path::new(s).is_file()) {
        return Err(bad("media_paths"));
    }
    let times: Vec<f64> = match (a.get("beat_times_s"), opt_str(a, "audio_path")) {
        (Some(v), None) => serde_json::from_value(v.clone())?,
        (None, Some(path)) => crate::effects::detect_beats(path, 1.45, 0.35)?["beats"]
            .as_array()
            .ok_or_else(|| bad("beats"))?
            .iter()
            .map(|b| number(b, "time_s"))
            .collect::<AppResult<_>>()?,
        _ => return Err(bad("Escolha beat_times_s ou audio_path")),
    };
    let min = opt_f64(a, "min_clip_s", 0.35);
    let fade_s = opt_f64(a, "transition_s", 0.);
    if min < 0.
        || fade_s < 0.
        || times.iter().any(|s| *s < 0.)
        || times.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(bad("Tempos inválidos"));
    }
    let mut start = frames(p.playlist_duration(&t), fps);
    let mut result = vec![];
    for s in times {
        let end = frames(s, fps);
        if end <= start || end - start < frames(min, fps) {
            continue;
        }
        let path = &paths[result.len() % paths.len()];
        let duration = (end - start) as f64 / fps;
        let (pid, dur, _) = import_media_internal(p, path, None, None)?;
        if frames(dur, fps) < end - start {
            return Err(bad("Mídia curta para o intervalo"));
        }
        let (idx, ..) = append_clip_entry(p, &t, &pid, 0., duration, None)?;
        let n = frames(fade_s, fps).min((end - start - 1) / 2);
        if n > 0 {
            let pl = p.playlist_mut(&t)?;
            let raw = pl.playlist_item_indices()[idx];
            if let XmlNode::Element(e) = &mut pl.children[raw] {
                fade(e, "brightness", 0, n, true);
                fade(e, "brightness", end - start - 1 - n, end - start - 1, false)
            }
        }
        result.push(json!({"entry_index":idx,"start_frame":start,"end_frame":end}));
        start = end;
    }
    if result.is_empty() {
        return Err(bad("Nenhum intervalo utilizável"));
    }
    Ok(json!({"clips":result}))
}

fn mask(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let t = video(p, a)?;
    let idx = a
        .get("entry_index")
        .map(|_| req_usize(a, "entry_index"))
        .transpose()?;
    if let Some(i) = idx {
        clip(p, &t, i)?;
    }
    let shape = req_str(a, "shape")?;
    if !matches!(shape, "circle" | "rect" | "vignette") {
        return Err(bad("shape"));
    }
    let x = opt_f64(a, "x", 0.5);
    let y = opt_f64(a, "y", 0.5);
    let w = opt_f64(a, "width", 0.5);
    let h = opt_f64(a, "height", 0.5);
    let soft = opt_f64(a, "softness", 0.1);
    let dim = opt_f64(a, "dim_background", 0.5);
    if w <= 0.
        || h <= 0.
        || [x, y, w, h, soft, dim]
            .iter()
            .any(|n| !(0.0..=1.).contains(n))
    {
        return Err(bad("Valores normalizados inválidos"));
    }
    let invert = opt_bool(a, "invert", false);
    let mut pgm = b"P5\n512 512\n255\n".to_vec();
    for row in 0..512 {
        for col in 0..512 {
            let dx = ((col as f64 + 0.5) / 512. - x).abs() * 2. / w;
            let dy = ((row as f64 + 0.5) / 512. - y).abs() * 2. / h;
            let dist = if shape == "rect" {
                dx.max(dy)
            } else {
                dx.hypot(dy)
            };
            let alpha = ((dist - 1.) / soft.max(0.001) + 0.5).clamp(0., 1.);
            pgm.push((255. * if invert { 1. - alpha } else { alpha }) as u8);
        }
    }
    let dir = crate::craftsuite::cache_dir(p, "masks");
    fs::create_dir_all(&dir)?;
    let file = std::path::absolute(dir.join(format!("{}.pgm", uuid::Uuid::new_v4())))?;
    atomic_write_bytes(&file, &pgm)?;
    let mut list = vec![(
        "mask_start",
        json!({"filter":"shape","filter.resource":norm_path(&file),"filter.use_luminance":1,"filter.use_mix":0,"filter.audio_match":0}),
    )];
    if shape == "vignette" {
        list.push(("frei0r.vignette", json!({"0":dim,"1":soft,"2":w})))
    } else {
        list.push(("brightness", json!({"level":1.-dim})))
    }
    list.push(("mask_apply", json!({"transition":"qtblend"})));
    filters(p, &t, idx, &list)?;
    Ok(json!({"shape":shape,"mask_path":file,"filters":list}))
}
fn brand_dir() -> PathBuf {
    crate::library::config::config_dir().join("brands")
}
fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}
pub(super) fn brand(dir: &Path, a: &Value) -> AppResult<Value> {
    let action = req_str(a, "action")?;
    if action == "list" {
        let mut ids = vec![];
        if dir.exists() {
            for e in fs::read_dir(dir)? {
                let e = e?;
                if e.file_type()?.is_file() {
                    if let Some(id) = e
                        .file_name()
                        .to_str()
                        .and_then(|s| s.strip_suffix(".json"))
                        .filter(|s| valid_id(s))
                    {
                        ids.push(id.to_owned())
                    }
                }
            }
        }
        ids.sort();
        return Ok(json!({"ids":ids}));
    }
    let id = req_str(a, "id")?;
    if !valid_id(id) {
        return Err(bad("id"));
    }
    let file = dir.join(format!("{id}.json"));
    if file.is_symlink() {
        return Err(bad("Link simbólico"));
    }
    let kit = match action {
        "save" => {
            let kit = &a["kit"];
            let obj = kit
                .as_object()
                .filter(|o| !o.is_empty())
                .ok_or_else(|| bad("kit"))?;
            for (k, v) in obj {
                let ok = match k.as_str() {
                    "palette" => v.as_array().is_some_and(|l| {
                        l.iter().all(|c| {
                            c.as_str().is_some_and(|s| {
                                s.len() == 7
                                    && s.starts_with('#')
                                    && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
                            })
                        })
                    }),
                    "target_lufs" => v.as_f64().is_some_and(|x| (-70.0..=0.).contains(&x)),
                    "font" | "default_lut" | "lower_third" | "ass_style" => {
                        v.as_str().is_some_and(|s| !s.trim().is_empty())
                    }
                    _ => false,
                };
                if !ok {
                    return Err(bad(k));
                }
            }
            fs::create_dir_all(dir)?;
            atomic_write_bytes(&file, &serde_json::to_vec_pretty(kit)?)?;
            kit.clone()
        }
        "get" | "apply" => serde_json::from_slice(&fs::read(file)?)?,
        "delete" => {
            fs::remove_file(file)?;
            Value::Null
        }
        _ => return Err(bad("action")),
    };
    Ok(json!({"id":id,"kit":kit,"action":action}))
}
fn apply_brand(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    if a["action"] != "apply" {
        return Err(bad("action"));
    }
    let report = brand(&brand_dir(), a)?;
    let kit = &report["kit"];
    if let Some(lut) = kit["default_lut"].as_str() {
        if !Path::new(lut).is_file() {
            return Err(bad("default_lut"));
        }
        let t = video(p, a)?;
        filters(p, &t, None, &[("avfilter.lut3d", json!({"av.file":lut}))])?;
    }
    let bin = p.playlist_mut("main_bin")?;
    bin.set_prop("kdenlive:docproperties.brand_kit", report.to_string());
    Ok(report)
}
