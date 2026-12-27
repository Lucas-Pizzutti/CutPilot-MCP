//! Ferramentas locais da Onda 4.
use crate::{
    env::{default_timeout_s, find_binary, run_cmd_timeout},
    error::{AppError, AppResult},
    media::{self, probe_media},
    mlt::{norm_path, serialize_xml, MltProject, XmlElement as El, XmlNode as Node},
    timecode::{parse_time_value, parse_xml_frame, seconds_to_frames},
    tools::{
        append_clip_entry, import_media_internal, opt_bool, opt_f64, opt_str, opt_usize, req_str,
    },
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

const STT: &str = "kdenlive_transcribe_audio";
const SYNC: &str = "kdenlive_sync_multicam_audio";
const SEQ: &str = "kdenlive_manage_sequences";
const QUEUE: &str = "kdenlive_batch_export";
pub type ProjectOpFn = fn(&mut MltProject, &Value) -> AppResult<Value>;
pub fn project_op(name: &str) -> Option<ProjectOpFn> {
    (name == SEQ).then_some(sequences)
}
pub fn dispatch(name: &str, args: &Value) -> Option<AppResult<Value>> {
    Some(match name {
        STT => transcribe(args),
        SYNC => sync(args),
        QUEUE => queue(args),
        _ => return None,
    })
}
pub fn tool_annotation_flags(name: &str) -> Option<(bool, bool, bool, bool)> {
    matches!(name, STT | SYNC | SEQ | QUEUE).then_some((false, name != SEQ, false, false))
}
pub fn tool_schemas() -> Vec<Value> {
    let s = json!({"type":"string","minLength":1});
    let b = json!({"type":"boolean","default":false});
    let yes = json!({"type":"boolean","default":true});
    let tc = json!({"oneOf":[{"type":"number","minimum":0},s],"description":"Segundos ou HH:MM:SS.mmm. Fim exclusivo."});
    let tracks = json!({"type":"array","items":s});
    let count = json!({"type":"integer","minimum":0,"maximum":64});
    let choice = |opts: &str| json!({"type":"string","enum":opts.split('|').collect::<Vec<_>>()});
    let tool = |name: &str, desc: &str, required: &[&str], props: Value| {
        json!({
            "name":name, "description":desc,
            "inputSchema":{"type":"object","properties":props,"required":required}
        })
    };
    let speech = json!({
        "media_path":s, "project_path":s, "track":s,
        "output_srt_path":s, "output_json_path":s,
        "language":{"type":"string","default":"auto"},
        "model":{"type":"string","description":"Nome ou caminho do modelo local (.bin, .gguf, .pt ou pasta)."},
        "word_timestamps":yes, "engine":choice("auto|whisper_cpp|faster_whisper|whisper|vosk"),
        "apply_styled_subtitles":b, "style_preset":choice("karaoke_highlight|cinema_clean|box_caption|reels_bold"),
        "detect_filler_words":b, "dry_run":b
    });
    let multicam = json!({
        "project_path":s, "reference_media_path":s, "reference_track":s,
        "media_paths":{"type":"array","minItems":1,"items":s},
        "max_offset_s":{"type":"number","minimum":0,"default":30},
        "analysis_window_s":{"type":"number","minimum":0.1,"maximum":600,"default":60},
        "apply_to_project":b, "video_tracks":tracks, "audio_tracks":tracks
    });
    let sequences = json!({
        "project_path":s, "action":choice("list|create|nest|unnest|delete"), "name":s,
        "sequence_id":s, "from_track":s, "target_track":s,
        "video_tracks":count,"audio_tracks":count,
        "in_tc":tc,"out_tc":tc,"position_tc":tc,
        "entry_indices":{"type":"array","items":{"type":"integer","minimum":0}},
        "entry_index":{"type":"integer","minimum":0},"force":b
    });
    let item = json!({
        "type":"object","required":["kind"],"properties":{
            "kind":choice("master_video|vertical_reels|square_social|audio_podcast|thumbnail|chapters|otio|credits"),
            "soft_sub_track":s,"preset":s,"filename":s,"in_tc":tc,"out_tc":tc,"time_tc":tc,
            "reframe_mode":choice("blur_bg|crop_pan"),
            "audio_format":choice("mp3|wav|flac"),
            "chapter_format":choice("youtube|ffmetadata|json")
        }
    });
    let queue = json!({
        "soft_sub_track":s,"project_path":s,"output_dir":s,"base_name":s,
        "hw_accel":choice("auto|qsv|nvenc|amf|vaapi|videotoolbox|cpu"),
        "stop_on_error":b,"validate_first":yes,
        "deliverables":{"type":"array","minItems":1,"items":item}
    });
    vec![
        tool(STT,"Transcreve mídia ou faixa A1 com motor local. dry_run lista motores e modelos. Gera SRT, JSON e legendas ASS sincronizadas por palavra.",&[],speech),
        tool(SYNC,"Alinha câmeras por correlação de áudio com arquivo ou faixa A1. Offset positivo atrasa a câmera. Informe destinos vazios por mídia ou deixe criar faixas.",&["media_paths"],multicam),
        tool(SEQ,"Lista, cria, aninha, expande ou exclui sequências. create copia a seleção da faixa de origem. Índices começam em zero e incluem lacunas. nest insere na posição indicada.",&["project_path","action"],sequences),
        tool(QUEUE,"Renderiza vídeos, áudio, miniaturas e arquivos editoriais com validação e relatório por entrega. filename deve ser um nome simples. Para vários vídeos longos ou pesados, divida em chamadas separadas para evitar timeout do cliente MCP.",&["project_path","output_dir","deliverables"],queue)
    ]
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> AppResult<Self> {
        let dir = std::env::temp_dir().join(format!("wave4-{}", Uuid::new_v4()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn command(name: &str) -> AppResult<Command> {
    Ok(Command::new(
        find_binary(name).ok_or_else(|| AppError::missing_tool(name))?,
    ))
}
fn run(cmd: &mut Command, label: &str) -> AppResult<Vec<u8>> {
    let out = run_cmd_timeout(
        cmd,
        default_timeout_s("KDENLIVE_WAVE4_TIMEOUT_S", 3600),
        label,
    )?;
    if !out.status.success() {
        return Err(AppError::process(format!(
            "{label}: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok(out.stdout)
}
fn main_id(p: &MltProject) -> AppResult<String> {
    match p.main_tractor_index().and_then(|i| p.root.children.get(i)) {
        Some(Node::Element(t)) => Ok(t.attr("id").unwrap_or("").into()),
        _ => Err(AppError::xml("Sem tractor principal")),
    }
}
fn element<'a>(p: &'a MltProject, id: &str) -> AppResult<&'a El> {
    p.root
        .child_elements()
        .find(|e| e.attr("id") == Some(id))
        .ok_or_else(|| AppError::not_found(format!("Elemento ausente: {id}")))
}
fn audio_source(
    a: &Value,
    media: &str,
    track: &str,
    tmp: &Scratch,
    window: Option<f64>,
) -> AppResult<String> {
    if let Some(path) = opt_str(a, media) {
        return Ok(path.into());
    }
    let mut p = MltProject::load(req_str(a, "project_path")?)?;
    let id = p.resolve_track_id(opt_str(a, track).unwrap_or("A1"))?;
    let n = seconds_to_frames(
        p.playlist_duration(&id).min(window.unwrap_or(f64::MAX)),
        p.fps(),
    );
    if n == 0 {
        return Err(AppError::invalid_arg("Faixa de referência vazia"));
    }
    let i = p
        .main_tractor_index()
        .ok_or_else(|| AppError::xml("Sem tractor"))?;
    let mut t = El::with_attrs(
        "tractor",
        vec![("id", "audio_mix".into()), ("out", (n - 1).to_string())],
    );
    t.push_child(El::with_attrs("track", vec![("producer", id)]));
    p.root.children[i] = Node::Element(t);
    p.root.set_attr("producer", "audio_mix");
    let xml = tmp.0.join("track.kdenlive");
    let wav = tmp.0.join("track.wav");
    write_project_copy(&p, &xml)?;
    run(
        command("melt")?.arg(xml).args([
            "-consumer",
            &format!("avformat:{}", norm_path(&wav)),
            "vn=1",
            "acodec=pcm_s16le",
            "ar=16000",
            "ac=1",
            "real_time=-1",
        ]),
        "melt",
    )?;
    Ok(norm_path(&wav))
}
fn absolute_resources(p: &MltProject) -> El {
    let mut root = p.root.clone();
    for e in root
        .child_elements_mut()
        .filter(|e| matches!(e.name.as_str(), "producer" | "chain"))
    {
        if let Some(raw) = e.get_prop("resource") {
            let (prefix, path) = crate::mlt::split_timewarp_resource(&raw);
            if Path::new(&path).is_absolute() {
                continue;
            }
            let full = p.resolve_resource_path(&raw);
            if Path::new(&full).is_file() {
                e.set_prop("resource", format!("{}{full}", prefix.unwrap_or_default()))
            }
        }
    }
    root
}
fn write_project_copy(p: &MltProject, path: &Path) -> AppResult<()> {
    let root = absolute_resources(p);
    fs::write(path, serialize_xml(&root)?)?;
    Ok(())
}

// O sinal do atraso indica onde colocar a mídia secundária na referência.
fn pcm(path: &str, window: f64) -> AppResult<Vec<f32>> {
    let data = run(
        command("ffmpeg")?.args([
            "-nostdin",
            "-v",
            "error",
            "-i",
            path,
            "-t",
            &window.to_string(),
            "-vn",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-f",
            "f32le",
            "pipe:1",
        ]),
        "ffmpeg PCM",
    )?;
    Ok(data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&x| f32::from_le_bytes(x))
        .collect())
}
fn envelope(samples: &[f32], size: usize) -> Vec<f64> {
    samples
        .chunks_exact(size)
        .map(|chunk| {
            (chunk.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / size as f64).sqrt()
        })
        .collect()
}
fn correlation(x: &[f64], y: &[f64], lag: i32) -> f64 {
    let x = &x[lag.max(0) as usize..];
    let y = &y[(-lag).max(0) as usize..];
    let n = x.len().min(y.len()) as f64;
    let (mut sx, mut sy, mut xx, mut yy, mut xy) = (0., 0., 0., 0., 0.);
    for (&a, &b) in x.iter().zip(y) {
        sx += a;
        sy += b;
        xx += a * a;
        yy += b * b;
        xy += a * b
    }
    let denom = ((xx - sx * sx / n).max(0.) * (yy - sy * sy / n).max(0.)).sqrt();
    if denom < 1e-10 {
        return 0.;
    }
    ((xy - sx * sy / n) / denom).clamp(-1., 1.)
}
fn align(reference: &[f32], cam: &[f32], limit: f64) -> AppResult<(f64, f64)> {
    let x = envelope(reference, 80);
    let y = envelope(cam, 80);
    let len = x.len().min(y.len());
    if len < 10 {
        return Err(AppError::invalid_arg("Áudio insuficiente para sincronizar"));
    }
    let min = (len / 4).max(5) as i32;
    let bound = ((limit * 1000.).floor() as i32).min(600000);
    let max = (bound + 9) / 10;
    let mut peak = 0.;
    let mut best: i32 = 0;
    let mut total = 0.;
    let mut count = 0;
    for lag in (-max).max(min - y.len() as i32)..=max.min(x.len() as i32 - min) {
        if lag % 128 == 0 && crate::is_cancelled() {
            return Err(AppError::process("Sincronização cancelada"));
        }
        let score = correlation(&x, &y, lag);
        total += score.abs();
        count += 1;
        if score > peak || (score == peak && lag.abs() < best.abs()) {
            peak = score;
            best = lag
        }
    }
    if peak <= 0. {
        return Ok((0., 0.));
    }
    let mean = total / count as f64;
    let x = envelope(reference, 8);
    let y = envelope(cam, 8);
    let mut ms = best * 10;
    let mut fine = -1.;
    for lag in (ms - 10).max(-bound)..=(ms + 10).min(bound) {
        let score = correlation(&x, &y, lag);
        if score > fine + 1e-8
            || ((score - fine).abs() < 1e-8 && (lag - best * 10).abs() < (ms - best * 10).abs())
        {
            fine = score;
            ms = lag
        }
    }
    let contrast = if count == 1 { 1. } else { 1. - mean / peak };
    Ok((ms as f64 / 1000., (peak.max(fine) * contrast).clamp(0., 1.)))
}
fn place(
    p: &mut MltProject,
    pid: &str,
    duration: f64,
    frames: i64,
    target: Option<&str>,
    audio: bool,
    i: usize,
) -> AppResult<String> {
    let label = target
        .map(String::from)
        .unwrap_or_else(|| format!("{} {}", if audio { "Mic" } else { "Cam" }, i + 1));
    let id = match target.and_then(|t| p.resolve_track_id(t).ok()) {
        Some(id) => id,
        None => p.add_track(&label, audio)?.0,
    };
    if p.is_track_audio(&id) != audio || p.playlist_duration(&id) > 0. {
        return Err(AppError::invalid_arg(format!(
            "Destino ocupado ou incompatível: {label}"
        )));
    }
    let offset = frames as f64 / p.fps();
    append_clip_entry(
        p,
        &id,
        pid,
        (-offset).max(0.),
        duration,
        Some(offset.max(0.)),
    )?;
    Ok(id)
}
fn sync(a: &Value) -> AppResult<Value> {
    let paths = a["media_paths"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| AppError::invalid_arg("Informe media_paths"))?;
    let window = opt_f64(a, "analysis_window_s", 60.);
    let max = opt_f64(a, "max_offset_s", 30.);
    if !(0.1..=600.).contains(&window) || max < 0. {
        return Err(AppError::invalid_arg("Janela ou deslocamento inválido"));
    }
    let apply = opt_bool(a, "apply_to_project", false);
    let mut project = opt_str(a, "project_path")
        .map(MltProject::load)
        .transpose()?;
    if apply && project.is_none() {
        return Err(AppError::invalid_arg("Informe project_path para aplicar"));
    }
    let fps = project.as_ref().map_or(30., MltProject::fps);
    let tmp = Scratch::new()?;
    let src = audio_source(
        a,
        "reference_media_path",
        "reference_track",
        &tmp,
        Some(window),
    )?;
    let reference = pcm(&src, window)?;
    let mut results = vec![];
    let mut changed = false;
    for (i, file) in paths.iter().enumerate() {
        let path = file
            .as_str()
            .ok_or_else(|| AppError::invalid_arg("Caminho inválido"))?;
        let (offset, confidence) = align(&reference, &pcm(path, window)?, max)?;
        let frames = (offset * fps).round() as i64;
        let synced = confidence >= 0.25;
        let mut tracks = vec![];
        if let Some(p) = project.as_mut().filter(|_| apply && synced) {
            let info = probe_media(path)?;
            let (pid, duration, _) = import_media_internal(p, path, None, None)?;
            for (audio, key, stream) in [
                (false, "video_tracks", "has_video"),
                (true, "audio_tracks", "has_audio"),
            ] {
                if info[stream] == true {
                    tracks.push(place(
                        p,
                        &pid,
                        duration,
                        frames,
                        a[key][i].as_str(),
                        audio,
                        i,
                    )?)
                }
            }
            changed |= !tracks.is_empty();
        }
        results.push(json!({"media_path":path,"offset_s":offset,"offset_frames":frames,"confidence":confidence,"synced":synced,"applied_track":tracks.first(),"applied_tracks":tracks}));
    }
    if let Some(p) = project.as_mut().filter(|_| changed) {
        p.save()?;
    }
    Ok(json!({"fps":fps,"applied":changed,"results":results}))
}

// Recortes em frames com limite final exclusivo, inclusive para lacunas.
fn blank(len: u64) -> El {
    El::with_attrs("blank", vec![("length", len.to_string())])
}
fn items(pl: &El) -> impl Iterator<Item = &El> {
    pl.child_elements()
        .filter(|e| matches!(e.name.as_str(), "entry" | "blank"))
}
fn sequence_has_audio(p: &MltProject, t: &El) -> bool {
    let mut seen = HashSet::new();
    sequence_tracks(t).any(|tid| {
        let id = p
            .primary_playlist_of_tractor(tid)
            .unwrap_or_else(|| tid.to_string());
        let Ok(pl) = element(p, &id) else {
            return false;
        };
        items(pl).filter_map(|e| e.attr("producer")).any(|pid| {
            if p.is_track_audio(&id) {
                return true;
            }
            if !seen.insert(pid) {
                return false;
            }
            let Some(prod) = p.find_producer(pid) else {
                return false;
            };
            if matches!(
                prod.get_prop("mlt_service").as_deref(),
                Some("tone" | "xml-string")
            ) {
                return true;
            }
            prod.get_prop("resource")
                .map(|r| p.resolve_resource_path(&r))
                .filter(|r| Path::new(r).is_file())
                .is_some_and(|r| probe_media(&r).is_ok_and(|info| info["has_audio"] == true))
        })
    })
}
fn item_len(p: &MltProject, e: &El) -> u64 {
    if e.name == "blank" {
        parse_xml_frame(e.attr("length").unwrap_or("0"), p.fps())
    } else {
        let (first, last) = p.entry_frame_range(e);
        last - first + 1
    }
}
fn slice(p: &MltProject, pl: &El, start: u64, end: u64, indices: Option<&Vec<Value>>) -> Vec<El> {
    let mut pos = 0u64;
    let mut result = vec![];
    for (i, e) in items(pl).enumerate() {
        let first = p.entry_frame_range(e).0;
        let len = item_len(p, e);
        let left = start.max(pos);
        let right = end.min(pos + len);
        if left < right && indices.is_none_or(|v| v.contains(&json!(i))) {
            if e.name == "blank" {
                result.push(blank(right - left))
            } else {
                let mut clip = e.clone();
                clip.set_attr("in", (first + left - pos).to_string());
                clip.set_attr("out", (first + right - pos - 1).to_string());
                result.push(clip)
            }
        }
        pos += len;
    }
    result
}
fn sequence_tracks(t: &El) -> impl Iterator<Item = &str> {
    t.child_elements()
        .filter(|e| e.name == "track")
        .filter_map(|e| e.attr("producer"))
        .filter(|id| *id != "black_track")
}
fn seq_info(p: &MltProject, t: &El) -> Value {
    let id = t.attr("id").unwrap_or("");
    let mut clips = 0;
    let mut duration = 0f64;
    for tid in sequence_tracks(t) {
        let pl = p
            .primary_playlist_of_tractor(tid)
            .unwrap_or_else(|| tid.into());
        duration = duration.max(p.playlist_duration(&pl));
        if let Ok(e) = element(p, &pl) {
            clips += items(e).filter(|e| e.name == "entry").count()
        }
    }
    let uuid = t
        .get_prop("kdenlive:uuid")
        .or_else(|| t.get_prop("kdenlive:sequenceuuid"))
        .or_else(|| {
            p.root
                .find_child_with_attr("playlist", "id", "main_bin")
                .and_then(|b| b.get_prop("kdenlive:docproperties.documentid"))
        });
    json!({
        "sequence_id":id, "uuid":uuid,
        "name":t.get_prop("kdenlive:clipname").unwrap_or_else(||id.into()),
        "width":p.width(),"height":p.height(),"duration_s":duration,
        "track_count":sequence_tracks(t).count(),"clip_count":clips
    })
}
fn create_seq(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let name = req_str(a, "name")?;
    let v = opt_usize(a, "video_tracks", 1);
    let au = opt_usize(a, "audio_tracks", 1);
    if v > 64 || au > 64 || v + au == 0 {
        return Err(AppError::invalid_arg("Número de faixas inválido"));
    }
    let uuid = Uuid::new_v4();
    let id = format!("seq_{}", uuid.simple());
    let mut t = El::with_attrs("tractor", vec![("id", id.clone()), ("in", "0".into())]);
    t.set_prop("kdenlive:clipname", name);
    t.set_prop("kdenlive:uuid", uuid.to_string());
    t.set_prop("kdenlive:sequenceuuid", uuid.to_string());
    let mut selected = vec![];
    let mut dest = 0;
    if let Some(src) = opt_str(a, "from_track") {
        let tid = p.resolve_track_id(src)?;
        if p.is_track_audio(&tid) {
            dest = v
        } else if v == 0 {
            return Err(AppError::invalid_arg("Falta faixa de vídeo"));
        }
        let start = seconds_to_frames(parse_time_value(a.get("in_tc"), p.fps()), p.fps());
        let end = a.get("out_tc").map_or(u64::MAX, |x| {
            seconds_to_frames(parse_time_value(Some(x), p.fps()), p.fps())
        });
        selected = slice(
            p,
            element(p, &tid)?,
            start,
            end,
            a["entry_indices"].as_array(),
        );
        if dest >= v + au || selected.is_empty() {
            return Err(AppError::invalid_arg(
                "Seleção vazia ou sem faixa compatível",
            ));
        }
    }
    let mut layers = vec![];
    for n in 0..v + au {
        let pid = format!("{id}_pl{n}");
        let mut pl = El::with_attrs("playlist", vec![("id", pid.clone())]);
        pl.set_prop("kdenlive:track_name", format!("{name} {}", n + 1));
        if n >= v {
            pl.set_prop("kdenlive:audio_track", "1")
        }
        if n == dest {
            for e in selected.drain(..) {
                pl.push_child(e)
            }
        }
        layers.push(Node::Element(pl));
        let mut track = El::with_attrs("track", vec![("producer", pid)]);
        if n >= v {
            track.set_attr("hide", "video")
        }
        t.push_child(track);
        if n > 0 && n != v {
            let audio = n >= v;
            let mut transition = El::new("transition");
            transition.set_prop("mlt_service", if audio { "mix" } else { "qtblend" });
            transition.set_prop("a_track", if audio { v.to_string() } else { "0".into() });
            transition.set_prop("b_track", n.to_string());
            transition.set_prop("always_active", "1");
            if audio {
                transition.set_prop("sum", "1")
            }
            t.push_child(transition);
        }
    }
    // Coloca a sequência antes das playlists que podem consumi-la.
    let at = p
        .root
        .children
        .iter()
        .position(|n| matches!(n,Node::Element(e) if e.name=="playlist"||e.name=="tractor"))
        .ok_or_else(|| AppError::xml("Sem timeline"))?;
    p.root.children.splice(at..at, layers);
    let report = seq_info(p, &t);
    t.set_attr(
        "out",
        seconds_to_frames(report["duration_s"].as_f64().unwrap_or_default(), p.fps())
            .saturating_sub(1)
            .to_string(),
    );
    p.root.children.insert(at + v + au, Node::Element(t));
    p.append_to_main_bin(
        &id,
        &seconds_to_frames(opt_f64(&report, "duration_s", 0.), p.fps())
            .saturating_sub(1)
            .to_string(),
    );
    Ok(report)
}

// O validador do servidor exige producer/chain em cada entry. xml-string
// encapsula o grafo MLT da sequência, sem criar arquivos auxiliares.
fn sequence_producer(p: &mut MltProject, t: &El) -> AppResult<String> {
    let id = t.attr("id").unwrap();
    let pid = format!("nested_{id}");
    let mut graph = El::new("mlt");
    graph.set_attr("producer", id);
    if let Some(profile) = p.root.find_child("profile") {
        graph.push_child(profile.clone())
    }
    let mut deps = HashSet::new();
    let mut pending = vec![id.to_owned()];
    while let Some(next) = pending.pop() {
        if !deps.insert(next.clone()) {
            continue;
        }
        let el = element(p, &next)?;
        for child in el.child_elements() {
            if let Some(refid) = child.attr("producer") {
                if refid == pid {
                    return Err(AppError::invalid_arg("Sequência circular"));
                }
                pending.push(refid.into())
            }
        }
    }
    // O carregador XML do MLT prefixa resource com root até para xml-string.
    // Torna os caminhos relativos explícitos antes de desligar esse prefixo.
    if p.root.attr("root") != Some("") {
        let mut root = absolute_resources(p);
        root.set_attr("root", "");
        p.root = root;
    }
    for e in p
        .root
        .child_elements()
        .filter(|e| e.attr("id").is_some_and(|name| deps.contains(name)))
    {
        graph.push_child(e.clone())
    }
    if p.find_producer(&pid)
        .is_some_and(|e| e.get_prop("kdenlive:sequenceid").as_deref() != Some(id))
    {
        return Err(AppError::invalid_arg("Identificador de clipe já utilizado"));
    }
    let mut wrapper = El::with_attrs(
        "producer",
        vec![("id", pid.clone()), ("resource", serialize_xml(&graph)?)],
    );
    wrapper.set_prop("mlt_service", "xml-string");
    wrapper.set_prop("kdenlive:sequenceid", id);
    wrapper.set_prop(
        "kdenlive:clipname",
        t.get_prop("kdenlive:clipname").unwrap_or_else(|| id.into()),
    );
    if let Some(old) = p.find_producer_mut(&pid) {
        *old = wrapper
    } else {
        p.insert_producer(wrapper)
    }
    Ok(pid)
}
fn sequences(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let action = req_str(a, "action")?;
    let main = main_id(p)?;
    let track_tractors: HashSet<String> = p
        .root
        .child_elements()
        .filter(|e| e.name == "tractor")
        .flat_map(sequence_tracks)
        .map(str::to_owned)
        .collect();
    let is_seq = |t: &El| {
        t.name == "tractor"
            && (t.attr("id").is_some_and(|id| {
                id.starts_with("seq_") || id == main || !track_tractors.contains(id)
            }) || t.get_prop("kdenlive:sequenceuuid").is_some()
                || t.get_prop("kdenlive:uuid").is_some()
                || t.get_prop("kdenlive:clipname").is_some())
    };
    match action {
        "list" => {
            let mut list = p
                .root
                .child_elements()
                .filter(|e| is_seq(e))
                .map(|t| seq_info(p, t))
                .collect::<Vec<_>>();
            list.sort_by_key(|x| x["sequence_id"] != main);
            return Ok(json!({"sequences":list,"main_sequence_id":main}));
        }
        "create" => return create_seq(p, a),
        "unnest" => {
            let target = p.resolve_track_id(opt_str(a, "target_track").unwrap_or("V1"))?;
            let pl = element(p, &target)?;
            let (idx, e) = items(pl)
                .enumerate()
                .find(|(i, e)| {
                    let Some(pid) = e.attr("producer") else {
                        return false;
                    };
                    let seq = pid.strip_prefix("nested_").unwrap_or(pid);
                    a.get("entry_index")
                        .is_none_or(|x| x.as_u64() == Some(*i as u64))
                        && opt_str(a, "sequence_id").is_none_or(|id| id == seq)
                        && element(p, seq).is_ok_and(is_seq)
                })
                .ok_or_else(|| AppError::not_found("Clipe aninhado não encontrado"))?;
            let pid = e.attr("producer").unwrap();
            let id = pid.strip_prefix("nested_").unwrap_or(pid).to_string();
            let (start, end) = p.entry_frame_range(e);
            let sources: Vec<_> = sequence_tracks(element(p, &id)?)
                .map(|s| p.primary_playlist_of_tractor(s).unwrap_or_else(|| s.into()))
                .filter(|s| p.playlist_duration(s) > 0.)
                .collect();
            if sources.is_empty() {
                return Err(AppError::invalid_arg("Sequência vazia"));
            }
            let linked = e.get_prop("kdenlive:wave4_audio");
            let pos = pl.playlist_item_indices()[idx];
            let offset = items(pl)
                .take(idx)
                .map(|item| item_len(p, item))
                .sum::<u64>();
            let target_audio = p.is_track_audio(&target);
            let mut layers = Vec::new();
            for source in &sources {
                let mut clips = slice(p, element(p, source)?, start, end + 1, None);
                let length = clips.iter().map(|item| item_len(p, item)).sum::<u64>();
                if length < end + 1 - start {
                    clips.push(blank(end + 1 - start - length))
                }
                layers.push((p.is_track_audio(source), clips));
            }
            let base = layers
                .iter()
                .position(|(audio, _)| *audio == target_audio)
                .unwrap_or(0);
            let (_, clips) = layers.remove(base);
            if let Some(link) = linked {
                // Só expande o par originalmente criado por nest.
                let pl = element(p, &link)?;
                let pair = items(pl)
                    .enumerate()
                    .find(|(_, x)| x.attr("producer") == Some(pid))
                    .ok_or_else(|| AppError::invalid_arg("Áudio vinculado não encontrado"))?
                    .0;
                let audio_pos = pl.playlist_item_indices()[pair];
                let audio_clips = if let Some(i) = layers.iter().position(|(audio, _)| *audio) {
                    layers.remove(i).1
                } else {
                    clips.clone()
                };
                p.playlist_mut(&link)?.children.splice(
                    audio_pos..=audio_pos,
                    audio_clips.into_iter().map(Node::Element),
                );
            }
            p.playlist_mut(&target)?
                .children
                .splice(pos..=pos, clips.into_iter().map(Node::Element));
            for (audio, clips) in layers {
                let (layer, _) = p.add_track("Camada expandida", audio)?;
                let pl = p.playlist_mut(&layer)?;
                if offset > 0 {
                    pl.push_child(blank(offset))
                }
                for clip in clips {
                    pl.push_child(clip)
                }
            }
            return Ok(json!({"sequence_id":id,"entry_index":idx,"action":action}));
        }
        "nest" | "delete" => {}
        _ => return Err(AppError::invalid_arg("Ação desconhecida")),
    }
    let id = req_str(a, "sequence_id")?;
    let t = element(p, id)?.clone();
    if id == main || !is_seq(&t) {
        return Err(AppError::invalid_arg("Escolha uma subsequência"));
    }
    if action == "delete" {
        let pid = format!("nested_{id}");
        let wrapper = p
            .find_producer(&pid)
            .is_some_and(|e| e.get_prop("kdenlive:sequenceid").as_deref() == Some(id));
        let refers = |e: &El| {
            e.attr("producer")
                .is_some_and(|s| s == id || (wrapper && s == pid))
        };
        let used = p
            .root
            .child_elements()
            .filter(|e| e.attr("id") != Some("main_bin"))
            .any(|e| e.child_elements().any(refers));
        if used && !opt_bool(a, "force", false) {
            return Err(AppError::invalid_arg(
                "Sequência em uso. Use force para remover as referências.",
            ));
        }
        let mut remove = HashSet::from([id]);
        if wrapper {
            remove.insert(&pid);
        }
        for tid in sequence_tracks(&t).filter(|x| x.starts_with(&format!("{id}_pl"))) {
            remove.insert(tid);
        }
        p.root.children.retain(
            |n| !matches!(n,Node::Element(e) if e.attr("id").is_some_and(|s|remove.contains(s))),
        );
        for e in p.root.child_elements_mut() {
            e.children
                .retain(|n| !matches!(n,Node::Element(c) if refers(c)))
        }
        return Ok(json!({"deleted":true,"sequence_id":id}));
    }
    let target = p.resolve_track_id(opt_str(a, "target_track").unwrap_or("V1"))?;
    if sequence_tracks(&t).any(|s| s == target) {
        return Err(AppError::invalid_arg("Referência circular"));
    }
    let fps = p.fps();
    let total = seconds_to_frames(p.playlist_duration(&target), fps);
    let len = seconds_to_frames(opt_f64(&seq_info(p, &t), "duration_s", 0.), fps);
    let frame = |key: &str, default: u64| {
        a.get(key).map_or(default, |x| {
            seconds_to_frames(parse_time_value(Some(x), fps), fps)
        })
    };
    let (pos, start, end) = (
        frame("position_tc", total),
        frame("in_tc", 0),
        frame("out_tc", len),
    );
    if start >= end || end > len {
        return Err(AppError::invalid_arg(
            "Intervalo fora da sequência ou sequência vazia",
        ));
    }
    let pid = sequence_producer(p, &t)?;
    let pl = element(p, &target)?;
    let mut before = slice(p, pl, 0, pos, None);
    if pos > total {
        before.push(blank(pos - total))
    }
    let idx = before.len();
    let mut nested = El::with_attrs(
        "entry",
        vec![
            ("producer", pid),
            ("in", start.to_string()),
            ("out", (end - 1).to_string()),
        ],
    );
    before.extend(slice(p, pl, pos, total, None));
    // As faixas V do servidor têm hide=audio. Mantém o som em uma faixa
    // separada para não alterar o mute dos demais clipes da faixa alvo.
    let muted = element(p, &main)?.child_elements().any(|e| {
        e.name == "track" && e.attr("producer") == Some(&target) && e.attr("hide") == Some("audio")
    });
    if muted && sequence_has_audio(p, &t) {
        let (audio, _) = p.add_track("Áudio da sequência", true)?;
        let lane = p.playlist_mut(&audio)?;
        if pos > 0 {
            lane.push_child(blank(pos))
        }
        lane.push_child(nested.clone());
        nested.set_prop("kdenlive:wave4_audio", audio);
    }
    before.insert(idx, nested);
    p.clear_playlist_items(&target)?;
    let pl = p.playlist_mut(&target)?;
    for e in before {
        pl.push_child(e)
    }
    Ok(json!({"sequence_id":id,"entry_index":idx,"target_track":target,"position_frames":pos}))
}

fn ensure_output(path: &Path, p: &MltProject) -> AppResult<()> {
    if media::paths_refer_to_same_file(path, &p.path)
        || p.root
            .child_elements()
            .filter_map(|e| e.get_prop("resource"))
            .any(|r| media::paths_refer_to_same_file(path, Path::new(&p.resolve_resource_path(&r))))
    {
        return Err(AppError::invalid_arg(
            "Saída coincide com projeto ou mídia de origem",
        ));
    }
    Ok(())
}
// O exportador também emite 0..100. Oculta só o token durante a entrega
// para manter a contagem da fila monotônica, inclusive nas threads do melt.
struct QueueProgress(Option<Value>, Option<Value>);
impl QueueProgress {
    fn pause_inner() -> Self {
        let local = crate::REQUEST_CTX.with(|ctx| ctx.borrow_mut().progress_token.take());
        let global = crate::ACTIVE_TOOL_CTX
            .get()
            .and_then(|c| c.lock().ok())
            .and_then(|mut ctx| ctx.progress_token.take());
        Self(local, global)
    }
}
impl Drop for QueueProgress {
    fn drop(&mut self) {
        crate::REQUEST_CTX.with(|ctx| ctx.borrow_mut().progress_token = self.0.take());
        if let Some(mut ctx) = crate::ACTIVE_TOOL_CTX.get().and_then(|c| c.lock().ok()) {
            ctx.progress_token = self.1.take()
        }
    }
}
fn deliver(
    p: &MltProject,
    a: &Value,
    d: &Value,
    dir: &Path,
    used: &mut HashSet<String>,
) -> AppResult<Value> {
    let kind = req_str(d, "kind")?;
    let base = opt_str(a, "base_name").unwrap_or_else(|| {
        p.path
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("projeto")
    });
    let chapters = opt_str(d, "chapter_format").unwrap_or("youtube");
    let ext = match kind {
        "master_video" | "vertical_reels" | "square_social" => "mp4",
        "thumbnail" => "png",
        "credits" => "md",
        "otio" => "otio",
        "audio_podcast" => opt_str(d, "audio_format").unwrap_or("mp3"),
        "chapters" => {
            if chapters == "json" {
                "json"
            } else {
                "txt"
            }
        }
        _ => return Err(AppError::invalid_arg("Entrega desconhecida")),
    };
    let default = format!("{base}_{kind}.{ext}");
    let filename = opt_str(d, "filename").unwrap_or(&default);
    if filename.contains(['/', '\\', ':'])
        || Path::new(filename).file_name() != Some(filename.as_ref())
        || !used.insert(filename.to_lowercase())
    {
        return Err(AppError::invalid_arg(
            "Nome de arquivo inválido ou duplicado",
        ));
    }
    let dst = dir.join(filename);
    ensure_output(&dst, p)?;
    let tmp = Scratch::new()?;
    let path = tmp.0.join(filename);
    let out = norm_path(&path);
    let project = norm_path(&p.path);
    let fps = p.fps();
    let duration = p.total_duration_seconds();
    let time = |key: &str| d.get(key).map(|v| parse_time_value(Some(v), fps));
    let (start, end) = (time("in_tc"), time("out_tc"));
    if (start.is_some() || end.is_some())
        && (start.unwrap_or(0.) >= end.unwrap_or(duration)
            || end.unwrap_or(duration) > duration + 0.001)
    {
        return Err(AppError::invalid_arg("Intervalo de exportação inválido"));
    }
    let mut metadata = match kind {
        "chapters" => {
            let mut report = p.export_chapters(chapters);
            if report["chapter_count"] == 0 && chapters == "youtube" {
                report["content"] = json!("00:00 Início")
            }
            fs::write(&path, report["content"].as_str().unwrap_or(""))?;
            report
        }
        "credits" => {
            let r = crate::tools::dispatch(
                "kdenlive_export_credits",
                &json!({"project_path":project,"include_downloads":false,"write_files":false}),
            )?;
            fs::write(&path, req_str(&r, "markdown")?)?;
            json!({"total_assets":r["total_assets"]})
        }
        "otio" => crate::tools::dispatch(
            "kdenlive_interchange_timeline",
            &json!({"project_path":project,"direction":"export","format":"otio","output_path":out}),
        )?,
        "thumbnail" => media::render_preview(&project, &out, time("time_tc").unwrap_or(0.), fps)?,
        "audio_podcast" => {
            let codec = match ext {
                "mp3" => "libmp3lame",
                "wav" => "pcm_s16le",
                "flac" => "flac",
                _ => return Err(AppError::invalid_arg("Formato de áudio inválido")),
            };
            let first = seconds_to_frames(start.unwrap_or(0.), fps);
            let last = seconds_to_frames(end.unwrap_or(duration), fps).saturating_sub(1);
            run(
                command("melt")?.args([
                    &project,
                    &format!("in={first}"),
                    &format!("out={last}"),
                    "-consumer",
                    &format!("avformat:{out}"),
                    "vn=1",
                    &format!("acodec={codec}"),
                    "ar=48000",
                    "ab=192k",
                    "real_time=-1",
                ]),
                "melt áudio",
            )?;
            json!({"codec":codec})
        }
        _ => {
            let mut input = project.clone();
            if kind != "master_video" {
                let mut copy = MltProject {
                    path: p.path.clone(),
                    root: p.root.clone(),
                };
                let aspect = if kind == "vertical_reels" {
                    "9:16"
                } else {
                    "1:1"
                };
                let op = crate::nle_pro::project_op("kdenlive_smart_reframe")
                    .ok_or_else(|| AppError::missing_tool("smart_reframe"))?;
                op(
                    &mut copy,
                    &json!({"target_aspect":aspect,"mode":opt_str(d,"reframe_mode").unwrap_or("blur_bg"),"update_project_profile":true}),
                )?;
                // Aplica o reenquadramento depois da composição de todas as faixas.
                let track = copy.resolve_track_id("V1")?;
                let pl = copy.playlist_mut(&track)?;
                if let Some(i) = pl
                    .children
                    .iter()
                    .rposition(|n| matches!(n,Node::Element(e) if e.name=="filter"))
                {
                    let filter = pl.children.remove(i);
                    if let Some(Node::Element(main)) = copy
                        .main_tractor_index()
                        .and_then(|idx| copy.root.children.get_mut(idx))
                    {
                        main.children.push(filter);
                    }
                }
                let temp = tmp.0.join("reframe.kdenlive");
                write_project_copy(&copy, &temp)?;
                input = norm_path(&temp);
            }
            let _progress = QueueProgress::pause_inner();
            media::export_video(
                &input,
                &out,
                opt_str(d, "preset"),
                None,
                None,
                None,
                None,
                None,
                None,
                opt_str(a, "hw_accel").unwrap_or("auto"),
                start,
                end,
                fps,
                duration,
                opt_str(d,"soft_sub_track").or_else(||opt_str(a,"soft_sub_track")),
            )?
        }
    };
    let bytes = fs::metadata(&path)?.len();
    if bytes == 0 {
        return Err(AppError::process("Arquivo vazio"));
    }
    let mut seconds = duration;
    if matches!(
        kind,
        "audio_podcast" | "master_video" | "square_social" | "vertical_reels" | "thumbnail"
    ) {
        let mut probe = probe_media(&out)?;
        seconds = opt_f64(&probe, "duration_seconds", 0.);
        probe["media_path"] = json!(norm_path(&dst));
        metadata["probe"] = probe;
    }
    metadata["project_path"] = json!(project);
    metadata["output_path"] = json!(norm_path(&dst));
    if crate::is_cancelled() {
        return Err(AppError::process("Entrega cancelada"));
    }
    fs::copy(path, &dst)?;
    Ok(
        json!({"kind":kind,"success":true,"output_path":norm_path(&dst),"size_bytes":bytes,"duration_s":seconds,"metadata":metadata}),
    )
}
fn queue(a: &Value) -> AppResult<Value> {
    let p = MltProject::load(req_str(a, "project_path")?)?;
    if opt_bool(a, "validate_first", true) {
        let report = p.validate(None);
        if report["valid"] != true {
            return Err(AppError::invalid_arg(format!(
                "Projeto inválido: {}",
                report["errors"]
            )));
        }
    }
    let jobs = a["deliverables"]
        .as_array()
        .filter(|x| !x.is_empty())
        .ok_or_else(|| AppError::invalid_arg("Fila vazia"))?;
    let dir = Path::new(req_str(a, "output_dir")?);
    fs::create_dir_all(dir)?;
    let mut used = HashSet::new();
    let mut results = vec![];
    let mut failed = 0;
    for (i, d) in jobs.iter().enumerate() {
        if crate::is_cancelled() {
            break;
        }
        crate::emit_progress(i as f64, Some(jobs.len() as f64), d["kind"].as_str());
        match deliver(&p, a, d, dir, &mut used) {
            Ok(r) => results.push(r),
            Err(e) => {
                failed += 1;
                results.push(
                    json!({"kind":d["kind"],"success":false,"error":e.to_string(),"hint":e.hint}),
                );
                if opt_bool(a, "stop_on_error", false) {
                    break;
                }
            }
        }
    }
    crate::emit_progress(
        results.len() as f64,
        Some(jobs.len() as f64),
        Some("Fila encerrada"),
    );
    Ok(
        json!({"succeeded":results.len()-failed,"failed":failed,"results":results,"cancelled":crate::is_cancelled(),"skipped":jobs.len()-results.len()}),
    )
}

#[derive(Clone, serde::Serialize, Debug)]
struct Word {
    word: String,
    start: f64,
    end: f64,
}
#[derive(serde::Serialize, Debug)]
pub(crate) struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    words: Vec<Word>,
}
pub(crate) fn timestamp(s: f64, ass: bool) -> String {
    let scale = if ass { 100 } else { 1000 };
    let ticks = (s * scale as f64).round() as u64;
    let t = ticks / scale;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    if ass {
        format!("{h}:{m:02}:{s:02}.{:02}", ticks % 100)
    } else {
        format!("{h:02}:{m:02}:{s:02},{:03}", ticks % 1000)
    }
}
fn srt(segments: &[Segment]) -> String {
    segments
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                "{}\n{} --> {}\n{}\n\n",
                i + 1,
                timestamp(s.start, false),
                timestamp(s.end, false),
                s.text.trim()
            )
        })
        .collect()
}
fn karaoke(segments: &[Segment], header: &str) -> AppResult<String> {
    let mut result = header.split("Dialogue:").next().unwrap_or("").to_string();
    for seg in segments {
        if seg.words.is_empty() {
            return Err(AppError::invalid_arg(
                "Karaokê exige timestamps por palavra do motor",
            ));
        }
        let cs = |s: f64| (s * 100.).round() as i64;
        let mut cursor = cs(seg.start);
        let mut text = String::new();
        for w in &seg.words {
            let start = cs(w.start);
            let end = cs(w.end);
            if start > cursor {
                text.push_str(&format!("{{\\k{}}}", start - cursor))
            }
            let token = w.word.replace(['{', '}', '\\', '\r', '\n'], " ");
            text.push_str(&format!(
                "{{\\kf{}}}{} ",
                (end - start).max(0),
                token.trim()
            ));
            cursor = end;
        }
        result.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            timestamp(seg.start, true),
            timestamp(seg.end, true),
            text.trim_end()
        ))
    }
    Ok(result)
}
fn fillers(segments: &[Segment]) -> Vec<Value> {
    segments.iter().flat_map(|s|&s.words).filter_map(|w|{
 let token=w.word.trim_matches(|c:char|!c.is_alphabetic()).to_lowercase();
 matches!(token.as_str(),"éé"|"ééé"|"hum"|"hmm"|"tipo"|"uh"|"um"|"uhm").then(||json!({"word":token,"in_tc":w.start,"out_tc":w.end,"start_s":w.start,"end_s":w.end}))
 }).collect()
}
fn timing(v: &Value) -> Option<(f64, f64)> {
    let (start, end) = if let Some(start) = v["start_s"].as_f64() {
        (start, v["end_s"].as_f64()?)
    } else if let Some(start) = v["start"].as_f64() {
        (start, v["end"].as_f64()?)
    } else {
        (
            v["offsets"]["from"].as_f64()? / 1000.,
            v["offsets"]["to"].as_f64()? / 1000.,
        )
    };
    (start >= 0. && end >= start).then_some((start, end))
}
pub(crate) fn decode(data: &Value, words: bool) -> AppResult<Vec<Segment>> {
    let list = data["segments"]
        .as_array()
        .or_else(|| data["transcription"].as_array())
        .or_else(|| data.as_array())
        .ok_or_else(|| AppError::process("JSON de transcrição inválido"))?;
    let mut result = Vec::new();
    for s in list {
        let text = opt_str(s, "text").unwrap_or("").trim().to_string();
        if text.is_empty() {
            continue;
        }
        let (start, end) =
            timing(s).ok_or_else(|| AppError::process("Segmento sem tempos válidos"))?;
        let mut tokens: Vec<Word> = vec![];
        if words {
            for token in s["words"]
                .as_array()
                .or_else(|| s["tokens"].as_array())
                .into_iter()
                .flatten()
            {
                let Some((from, to)) = timing(token) else {
                    continue;
                };
                let raw = opt_str(token, "word")
                    .or_else(|| opt_str(token, "text"))
                    .unwrap_or("");
                if raw.trim().is_empty() || raw.trim().starts_with("[_") {
                    continue;
                }
                if token.get("word").is_none() && !raw.starts_with(char::is_whitespace) {
                    if let Some(prev) = tokens.last_mut() {
                        prev.word.push_str(raw);
                        prev.end = to;
                        continue;
                    }
                }
                tokens.push(Word {
                    word: raw.trim().into(),
                    start: from,
                    end: to,
                });
            }
        }
        result.push(Segment {
            start,
            end,
            text,
            words: tokens,
        })
    }
    Ok(result)
}

fn models() -> Vec<PathBuf> {
    let mut found = vec![];
    for (var, sub) in [
        ("LOCALAPPDATA", "kdenlive/whisper"),
        ("HOME", ".cache/whisper"),
        ("USERPROFILE", ".cache/whisper"),
        ("HOME", ".local/share/kdenlive/speechmodels"),
        ("USERPROFILE", ".local/share/kdenlive/speechmodels"),
    ] {
        if let Some(dir) = std::env::var_os(var) {
            for entry in fs::read_dir(PathBuf::from(dir).join(sub))
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = entry.path();
                if path.is_dir()
                    || matches!(
                        path.extension().and_then(|s| s.to_str()),
                        Some("bin" | "gguf" | "pt")
                    )
                {
                    found.push(path)
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}
fn engines() -> Vec<(&'static str, PathBuf)> {
    let mut found = vec![];
    let cpp = ["KDENLIVE_WHISPER_CLI", "WHISPER_CLI"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .or_else(|| {
            ["whisper-cli", "whisper-cpp", "main"]
                .into_iter()
                .find_map(find_binary)
        });
    if let Some(path) = cpp {
        found.push(("whisper_cpp", path))
    }
    if let Some(py) = find_binary("python")
        .or_else(|| find_binary("python3"))
        .filter(|p| !norm_path(p).contains("WindowsApps/"))
    {
        for module in ["faster_whisper", "vosk"] {
            let check =
                "import importlib.util,sys;sys.exit(importlib.util.find_spec(sys.argv[1]) is None)";
            if run_cmd_timeout(
                Command::new(&py).args(["-I", "-c", check, module]),
                5,
                "Python",
            )
            .is_ok_and(|r| r.status.success())
            {
                found.push((module, py.clone()));
            }
        }
    }
    for (engine, name) in [
        ("faster_whisper", "faster-whisper"),
        ("whisper", "whisper"),
        ("vosk", "vosk-transcriber"),
    ] {
        if let Some(path) = find_binary(name) {
            found.push((engine, path))
        }
    }
    found
}
// O CLI vosk-transcriber em SRT perde os tempos individuais. A API
// Python produz palavras com os limites reais do reconhecedor.
const VOSK: &str = r#"
from vosk import Model, KaldiRecognizer
import sys, wave, json
model,wav,language,words,dst=sys.argv[1:]
segments=[]
def append(raw):
    result=json.loads(raw)
    tokens=result.get("result",[])
    if tokens:
        segments.append(dict(start=tokens[0]["start"],end=tokens[-1]["end"],
                             text=result["text"],words=tokens))
with wave.open(wav,"rb") as f:
    recognizer=KaldiRecognizer(Model(model),f.getframerate())
    recognizer.SetWords(True)
    while True:
        chunk=f.readframes(4000)
        if not chunk: break
        if recognizer.AcceptWaveform(chunk):
            append(recognizer.Result())
    append(recognizer.FinalResult())
with open(dst,"w",encoding="utf-8") as f:
    json.dump({"segments":segments},f)
"#;
const FASTER: &str = r#"
from faster_whisper import WhisperModel
import sys,json
model,wav,language,words,dst=sys.argv[1:]
engine=WhisperModel(model,device="cpu",compute_type="int8",local_files_only=True)
segments,_=engine.transcribe(wav,language=None if language=="auto" else language,word_timestamps=words=="True")
with open(dst,"w",encoding="utf-8") as f:
 json.dump({"segments":[dict(start=s.start,end=s.end,text=s.text,words=[dict(start=w.start,end=w.end,word=w.word) for w in s.words or []]) for s in segments]},f)
"#;
fn recognize(
    engine: &str,
    exe: &Path,
    model: &str,
    lang: &str,
    words: bool,
    tmp: &Scratch,
) -> AppResult<Vec<Segment>> {
    let wav = tmp.0.join("speech.wav");
    let output = tmp.0.join("speech.json");
    let mut cmd = Command::new(exe);
    cmd.env("HF_HUB_OFFLINE", "1");
    let flag = if words { "True" } else { "False" };
    match engine {
        "whisper_cpp" => {
            if !Path::new(model).is_file() {
                return Err(AppError::not_found("Modelo whisper.cpp ausente")
                    .with_hint("Informe model com o caminho local do modelo .bin ou .gguf"));
            }
            cmd.args(["-m", model, "-l", lang, "-f"])
                .arg(wav)
                .arg("-of")
                .arg(tmp.0.join("speech"))
                .arg(if words { "-ojf" } else { "-oj" });
            if words {
                cmd.args(["-ml", "48", "-sow"]);
            }
        }
        "vosk"
            if exe
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .starts_with("python") =>
        {
            if !Path::new(model).is_dir() {
                return Err(AppError::not_found(
                    "Informe model com a pasta do modelo Vosk local",
                ));
            }
            cmd.args(["-I", "-c", VOSK, model])
                .arg(wav)
                .args([lang, flag])
                .arg(&output);
        }
        "vosk" => {
            let sub = tmp.0.join("speech.srt");
            cmd.arg("-i")
                .arg(wav)
                .arg("-o")
                .arg(&sub)
                .args(["-t", "srt"]);
            if Path::new(model).is_dir() {
                cmd.arg("-m").arg(model);
            } else if lang != "auto" {
                cmd.arg("-l").arg(lang);
            }
            run(&mut cmd, engine)?;
            return Ok(crate::mlt::parse_srt(&fs::read_to_string(sub)?)
                .into_iter()
                .map(|s| Segment {
                    start: s.start_s,
                    end: s.end_s,
                    text: s.text,
                    words: vec![],
                })
                .collect());
        }
        "faster_whisper"
            if exe
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .starts_with("python") =>
        {
            cmd.args(["-I", "-c", FASTER, model])
                .arg(wav)
                .args([lang, flag])
                .arg(&output);
        }
        _ => {
            cmd.arg(wav)
                .args([
                    "--model",
                    model,
                    "--word_timestamps",
                    flag,
                    "--output_format",
                    "json",
                    "--output_dir",
                ])
                .arg(&tmp.0);
            if lang != "auto" {
                cmd.args(["--language", lang]);
            }
        }
    }
    run(&mut cmd, engine)?;
    decode(&serde_json::from_slice(&fs::read(output)?)?, words)
}
fn transcribe(a: &Value) -> AppResult<Value> {
    let available = engines();
    let local = models();
    let requested = opt_str(a, "engine").unwrap_or("auto");
    let model_arg = opt_str(a, "model");
    let compatible = |engine: &str, path: &Path| {
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        match engine {
            "whisper_cpp" => matches!(ext, "bin" | "gguf"),
            "whisper" => ext == "pt",
            "vosk" => path.join("am").is_dir() || path.join("final.mdl").is_file(),
            "faster_whisper" => path.join("model.bin").is_file(),
            _ => false,
        }
    };
    let model_for = |engine: &str| {
        if let Some(path) = model_arg.map(Path::new).filter(|p| p.exists()) {
            return compatible(engine, path).then(|| norm_path(path));
        }
        local
            .iter()
            .filter(|p| compatible(engine, p))
            .filter(|p| {
                model_arg.is_none_or(|m| {
                    p.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .contains(m)
                })
            })
            .min_by_key(|p| {
                !p.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .contains(model_arg.unwrap_or("base"))
            })
            .map(|p| norm_path(p))
    };
    let selected = available
        .iter()
        .filter(|(engine, _)| requested == "auto" || requested == *engine)
        .min_by_key(|(engine, _)| model_for(engine).is_none());
    let engine = selected.map_or(requested, |(engine, _)| *engine);
    let model = model_for(engine).unwrap_or_else(|| model_arg.unwrap_or("base").into());
    let lang = opt_str(a, "language").unwrap_or("auto");
    let styled = opt_bool(a, "apply_styled_subtitles", false);
    let detect = opt_bool(a, "detect_filler_words", false);
    let preset = opt_str(a, "style_preset").unwrap_or("karaoke_highlight");
    let needs_words = detect || (styled && preset == "karaoke_highlight");
    let words = opt_bool(a, "word_timestamps", true) || needs_words;
    if opt_bool(a, "dry_run", false) {
        return Ok(
            json!({"dry_run":true,"available_engines":available.iter().map(|(engine,path)|json!({"engine":engine,"path":path})).collect::<Vec<_>>(),"models":local,"engine":engine,"model":model,"language":lang,"word_timestamps":words,"plan":a}),
        );
    }
    let (_,exe)=selected.ok_or_else(||{
        AppError::missing_tool("Nenhum motor de transcrição local compatível encontrado")
        .with_hint("Execute pip install faster-whisper e instale um modelo local ou configure KDENLIVE_WHISPER_CLI com whisper-cli do whisper.cpp.")
    })?;
    let tmp = Scratch::new()?;
    let source = audio_source(a, "media_path", "track", &tmp, None)?;
    let mut project = opt_str(a, "project_path")
        .map(MltProject::load)
        .transpose()?;
    let ass = if styled {
        Some(
            project
                .as_ref()
                .ok_or_else(|| AppError::invalid_arg("Legendas exigem project_path"))?
                .path
                .with_extension("transcript.ass"),
        )
    } else {
        None
    };
    let srt_path = opt_str(a, "output_srt_path")
        .map(PathBuf::from)
        .unwrap_or_else(|| tmp.0.join("speech.srt"));
    let json_path = opt_str(a, "output_json_path").map(PathBuf::from);
    let mut seen = HashSet::new();
    for path in [Some(&srt_path), json_path.as_ref(), ass.as_ref()]
        .into_iter()
        .flatten()
    {
        if media::paths_refer_to_same_file(path, Path::new(&source))
            || !seen.insert(norm_path(path).to_lowercase())
        {
            return Err(AppError::invalid_arg(
                "Caminhos de entrada e saída devem ser distintos",
            ));
        }
        if let Some(p) = &project {
            ensure_output(path, p)?
        }
    }
    media::extract_audio(
        &source,
        &norm_path(&tmp.0.join("speech.wav")),
        "wav",
        16000,
        true,
    )?;
    let segments = recognize(engine, exe, &model, lang, words, &tmp)?;
    if needs_words && segments.iter().any(|s| s.words.is_empty()) {
        return Err(
            AppError::process("Motor sem tempos de palavra para detecção ou karaokê")
                .with_hint("Use faster-whisper ou Vosk Python com modelo local."),
        );
    }
    let mut report = json!({"engine":engine,"model":model,"language":lang,"segments":segments,"output_srt_path":a["output_srt_path"],"output_json_path":json_path,"output_ass_path":ass});
    if detect {
        report["filler_segments"] = json!(fillers(&segments))
    }
    crate::mlt::atomic_write_bytes(&srt_path, srt(&segments).as_bytes())?;
    if let (Some(p), Some(path)) = (&mut project, ass) {
        crate::phase3_features::add_styled_subtitles_op(
            p,
            &json!({"srt_path":srt_path,"ass_output_path":path,"style_preset":preset}),
        )?;
        if preset == "karaoke_highlight" {
            let doc = karaoke(&segments, &fs::read_to_string(&path)?)?;
            crate::mlt::atomic_write_bytes(&path, doc.as_bytes())?;
        }
        p.save()?;
    }
    if let Some(path) = json_path {
        crate::mlt::atomic_write_bytes(&path, &serde_json::to_vec_pretty(&report)?)?
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn strict(v: &Value) {
        match v {
            Value::Object(obj) => {
                assert!(!obj.is_empty());
                if let Some(map) = v["properties"].as_object() {
                    for s in map.values() {
                        assert!(s.get("type").is_some() || s.get("oneOf").is_some())
                    }
                }
                for val in obj.values() {
                    strict(val)
                }
            }
            Value::Array(arr) => arr.iter().for_each(strict),
            _ => {}
        }
    }
    #[test]
    fn wave4_schemas() {
        let schemas = tool_schemas();
        assert_eq!(schemas.len(), 4);
        for s in schemas {
            strict(&s);
            assert_eq!(s["inputSchema"]["type"], "object");
            let n = s["name"].as_str().unwrap();
            assert_eq!(
                tool_annotation_flags(n),
                Some((false, n != SEQ, false, false))
            );
        }
    }
    #[test]
    fn wave4_words() {
        let segs=decode(&json!({"segments":[{"text":"Hum, sim","start":1.125,"end":2.0,"words":[{"word":"Hum,","start":1.13,"end":1.45},{"word":"sim","start":1.6,"end":2.0}]}]}),true).unwrap();
        assert_eq!(srt(&segs), "1\n00:00:01,125 --> 00:00:02,000\nHum, sim\n\n");
        assert!(karaoke(&segs, "[Events]\n")
            .unwrap()
            .contains(r"{\kf32}Hum, {\k15}{\kf40}sim"));
        assert_eq!(fillers(&segs)[0]["out_tc"], 1.45);
        assert_eq!(json!(segs)[0]["words"][1]["word"], "sim");
        assert_eq!(
            transcribe(&json!({"dry_run":true})).unwrap()["dry_run"],
            true
        );
    }
    #[test]
    fn wave4_offsets() {
        let mut seed = 27u32;
        let mut pcm = vec![0f32; 48000];
        for chunk in pcm.chunks_mut(80) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            chunk.fill((seed >> 16) as f32 / 65536.);
        }
        for ms in [1250, -750, 1234] {
            let mut r = pcm.clone();
            let mut c = pcm.clone();
            if ms > 0 {
                r.splice(..0, vec![0.; ms as usize * 8]);
            } else {
                c.splice(..0, vec![0.; (-ms) as usize * 8]);
            }
            let (offset, confidence) = align(&r, &c, 3.).unwrap();
            assert!(
                (offset - ms as f64 / 1000.).abs() < 0.02 && confidence > 0.8,
                "{offset} {confidence}"
            )
        }
        assert_eq!(align(&[0.; 8000], &[0.; 8000], 2.).unwrap().1, 0.);
    }
    #[test]
    fn wave4_sequence_lifecycle() {
        let mut p =
            MltProject::create_new("test.kdenlive".into(), 320, 180, 30, 1, 709, None, 1, 1);
        let mut red = El::with_attrs("producer", vec![("id", "red".into())]);
        red.set_prop("mlt_service", "color");
        red.set_prop("resource", "red");
        p.insert_producer(red);
        append_clip_entry(&mut p, "track_v1", "red", 0., 2., None).unwrap();
        let seq = sequences(
            &mut p,
            &json!({"action":"create","name":"Trecho","from_track":"V1","in_tc":0.5,"out_tc":1.5}),
        )
        .unwrap();
        let id = &seq["sequence_id"];
        assert_eq!(seq["duration_s"], 1.);
        assert_eq!(
            sequences(&mut p, &json!({"action":"list"})).unwrap()["sequences"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let nest = sequences(
            &mut p,
            &json!({"action":"nest","sequence_id":id,"position_tc":1.}),
        )
        .unwrap();
        assert_eq!(nest["entry_index"], 1);
        assert_eq!(p.validate(None)["valid"], true);
        let delete = json!({"action":"delete","sequence_id":id});
        assert!(sequences(&mut p, &delete).is_err());
        sequences(&mut p, &json!({"action":"unnest","entry_index":1})).unwrap();
        assert_eq!(p.playlist_duration("track_v1"), 3.);
        sequences(&mut p, &delete).unwrap();
        assert_eq!(p.validate(None)["valid"], true);
    }
}
