//! Transcript-driven analysis. No project write until an explicit B-roll apply succeeds.
use crate::{
    craftsuite::{bad, ffmpeg, input, run, schema},
    error::AppResult,
    library, media,
    mlt::MltProject,
    tools::*,
    wave4::{decode, Segment},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
pub const H: &str = "kdenlive_detect_highlights";
pub const B: &str = "kdenlive_suggest_broll";
pub fn schemas() -> Vec<Value> {
    let mut tools=vec![
schema(H,"Ranqueia trechos sem sobreposição por fala, RMS e cortes. Padrões de 8 a 45 segundos.","transcript_json_path media_path","min_s:number max_s:number top_n:integer"),
schema(B,"Pesquisa footage local por segmento. provider envia termos ao serviço habilitado. apply exige project_path e insere apenas arquivos locais sem áudio em V2.","transcript_json_path","project_path provider:pexels|pixabay apply:boolean top_n:integer library")];
    for t in &mut tools {
        t["inputSchema"]["properties"]["top_n"] =
            json!({"type":"integer","minimum":1,"maximum":100,"default":5});
    }
    for (field, default) in [("min_s", 8), ("max_s", 45)] {
        tools[0]["inputSchema"]["properties"][field] =
            json!({"type":"number","exclusiveMinimum":0,"default":default});
    }
    tools[1]["inputSchema"]["properties"]["apply"]["default"] = json!(false);
    tools[1]["inputSchema"]["if"] =
        json!({"required":["apply"],"properties":{"apply":{"const":true}}});
    tools[1]["inputSchema"]["then"] = json!({"required":["project_path"]});
    tools
}
pub fn dispatch(name: &str, a: &Value) -> Option<AppResult<Value>> {
    matches!(name, H | B).then(|| {
        let raw = std::fs::read(input(a, "transcript_json_path")?)?;
        let raw = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
        let data: Value = serde_json::from_slice(raw)?;
        let mut s = decode(&data, false)?;
        s.sort_by(|x, y| x.start.total_cmp(&y.start));
        if s.is_empty() || s.iter().any(|x| x.end <= x.start) {
            return Err(bad("Segmentos ausentes ou sem duração"));
        }
        let n = a
            .get("top_n")
            .map_or(Some(5), Value::as_u64)
            .filter(|n| (1..=100).contains(n))
            .ok_or_else(|| bad("top_n"))? as usize;
        if name == H {
            highlights(a, &s, n)
        } else {
            broll(a, &s, n)
        }
    })
}
fn highlights(a: &Value, s: &[Segment], n: usize) -> AppResult<Value> {
    let min = opt_f64(a, "min_s", 8.);
    let max = opt_f64(a, "max_s", 45.);
    if min <= 0. || max < min {
        return Err(bad("0 < min_s <= max_s"));
    }
    let media_path = input(a, "media_path")?;
    let path = media_path.to_str().ok_or_else(|| bad("media_path"))?;
    // 250 ms windows. Ask FFmpeg to print only one scalar per block.
    let log=run(ffmpeg()?.args(["-i",path,"-vn","-af","aresample=8000,asetnsamples=n=2000:p=0,astats=metadata=1:reset=1,ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-","-f","null","-"]))?;
    let power: Vec<_> = log
        .lines()
        .filter_map(|l| {
            l.strip_prefix("lavfi.astats.Overall.RMS_level=")?
                .parse::<f64>()
                .ok()
        })
        .map(|db| 10f64.powf(db / 10.))
        .collect();
    if power.is_empty() {
        return Err(bad("Áudio sem amostras RMS"));
    }
    let scenes = media::detect_scenes(path, 0.35)?;
    let cuts: Vec<_> = scenes["scenes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["time_s"].as_f64())
        .collect();
    let duration = media::probe_media(path)?["duration_seconds"]
        .as_f64()
        .unwrap_or(power.len() as f64 / 4.);
    let mut ranked = vec![];
    for (i, first) in s.iter().enumerate() {
        let start = first.start;
        let mut text = String::new();
        for seg in &s[i..] {
            if seg.start >= start + max {
                break;
            }
            let end = seg.end.min(start + max).min(duration);
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&seg.text);
            let len = end - start;
            if len < min {
                continue;
            }
            let lo = ((start * 4.) as usize).min(power.len());
            let hi = ((end * 4.).ceil() as usize).min(power.len());
            let db = 10.
                * (power[lo..hi].iter().sum::<f64>() / ((hi - lo).max(1) as f64))
                    .max(1e-10)
                    .log10();
            let changes = cuts.iter().filter(|&&t| t >= start && t < end).count();
            let speech = (text.split_whitespace().count() as f64 / len / 3.).min(1.);
            let score = 0.45 * speech
                + 0.4 * ((db + 55.) / 50.).clamp(0., 1.)
                + 0.15 * (changes as f64 / 3.).min(1.);
            ranked.push((score,start,end,json!({"start_s":start,"end_s":end,"text":text,"rms_db":db,"scene_changes":changes,"score":score})));
            break;
        }
    }
    ranked.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut chosen = Vec::new();
    let mut used = Vec::new();
    for (_, start, end, item) in ranked {
        if used.iter().any(|&(l, r)| start < r && end > l) {
            continue;
        }
        used.push((start, end));
        chosen.push(item);
        if chosen.len() == n {
            break;
        }
    }
    Ok(json!({"highlights":chosen,"count":chosen.len()}))
}
fn broll(a: &Value, s: &[Segment], n: usize) -> AppResult<Value> {
    let apply = opt_bool(a, "apply", false);
    let provider = opt_str(a, "provider");
    if !matches!(provider, None | Some("pexels" | "pixabay")) {
        return Err(bad("provider"));
    }
    let mut cache = HashMap::new();
    let mut ranked = vec![];
    for (i, seg) in s.iter().enumerate() {
        let mut terms = BTreeMap::new();
        for word in seg
            .text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
        {
            if word.chars().count()<4||"para como mais está isso esse essa pelo pela sobre você muito aqui então agora porque quando vamos também pessoas with this that from have what your about they there".split_whitespace().any(|w|w==word){continue;}
            *terms.entry(word.to_owned()).or_insert(0usize) += 1;
        }
        let mut terms: Vec<_> = terms.into_iter().collect();
        terms.sort_by_key(|(w, f)| std::cmp::Reverse((*f, w.chars().count())));
        let mut seen = std::collections::HashSet::new();
        for (word, f) in terms.into_iter().take(3) {
            if crate::is_cancelled() {
                return Err(bad("Busca cancelada"));
            }
            if !cache.contains_key(&word) {
                let local = library::tool_search_library(
                    &json!({"query":word,"library":a["library"],"category":"footage","limit":5}),
                )?;
                let mut hits: Vec<_> = local["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| (true, v.clone()))
                    .collect();
                if let Some(p) = provider {
                    let remote = library::providers::tool_fetch_asset(
                        &json!({"action":"search","provider":p,"category":"footage","query":word,"limit":3}),
                    )?;
                    hits.extend(
                        remote["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|v| (false, v.clone())),
                    );
                }
                cache.insert(word.clone(), hits);
            }
            for (rank, (local, asset)) in cache[&word].iter().enumerate() {
                if !seen.insert(asset.to_string()) {
                    continue;
                }
                let score = (f as f64 + word.chars().count() as f64 / 10.) / (rank + 1) as f64;
                ranked.push((score,i,*local,json!({"start_s":seg.start,"end_s":seg.end,"keyword":word,"asset":asset,"local":local,"score":score})));
            }
        }
    }
    ranked.sort_by(|x, y| y.0.total_cmp(&x.0));
    ranked.truncate(n);
    let mut applied = vec![];
    if apply {
        let mut p = MltProject::load(req_str(a, "project_path")?)?;
        let mut picks = BTreeMap::new();
        for (_, i, local, v) in &ranked {
            if *local {
                picks.entry(*i).or_insert(v);
            }
            if picks.len() >= n {
                break;
            }
        }
        if !picks.is_empty() {
            let id = match p.resolve_track_id("V2") {
                Ok(id) => id,
                Err(_) => p.add_track("V2", false)?.0,
            };
            for (i, v) in picks {
                let seg = &s[i];
                if p.playlist_duration(&id) > seg.start + 0.5 / p.fps() {
                    continue;
                }
                let path = req_str(&v["asset"], "path")?;
                let (pid, dur, new) = import_media_internal(&mut p, path, None, None)?;
                // Never mute a producer already referenced by another clip.
                let mut prod = p
                    .find_producer(&pid)
                    .ok_or_else(|| bad("producer"))?
                    .clone();
                let key = if new {
                    pid
                } else {
                    p.next_producer_id("broll")
                };
                prod.set_attr("id", key.clone());
                prod.set_prop("audio_index", "-1");
                prod.set_prop("astream", "-1");
                if new {
                    *p.find_producer_mut(&key).unwrap() = prod;
                } else {
                    p.insert_producer(prod);
                }
                let len = dur.min(seg.end - seg.start);
                let (idx, _, _, at, moved) =
                    append_clip_entry(&mut p, &id, &key, 0., len, Some(seg.start))?;
                if moved {
                    return Err(bad("V2 ocupada"));
                }
                applied.push(json!({"track":"V2","entry_index":idx,"start_s":at,"duration_s":len,"path":path}));
            }
            if !applied.is_empty() {
                p.set_track_blend_mode(&id, None, parse_blend_mode("normal"))?;
                p.save()?;
            }
        }
    }
    let suggestions: Vec<_> = ranked.into_iter().map(|x| x.3).collect();
    Ok(json!({"suggestions":suggestions,"applied":applied}))
}
