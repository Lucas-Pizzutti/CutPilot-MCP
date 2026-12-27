use crate::{
    craftsuite::{
        bad, cache_dir, extract, ffmpeg, input, output, place, positive, run, schema, source_hash,
        track, Scratch,
    },
    effectcraft::{
        add_motion_graphic_in_project, compute_motion_cache_hash, require_effectcraft_cli,
        run_ec_commands_batch,
    },
    error::AppResult,
    mlt::{norm_path, serialize_xml, MltProject, XmlElement},
    timecode::{parse_time_value, parse_xml_frame, seconds_to_frames},
    tools::*,
};
use serde_json::{json, Value};
use std::{fmt::Write, fs, path::Path, process::Command};

pub type ProjectOpFn = fn(&mut MltProject, &Value) -> AppResult<Value>;
const N: [&str; 7] = [
    "kdenlive_vfx_roto_isolate",
    "kdenlive_vfx_remove_object",
    "kdenlive_vfx_track_and_pin",
    "kdenlive_vfx_warp_stabilize",
    "kdenlive_add_audio_reactive_graphic",
    "kdenlive_import_aep_motion",
    "kdenlive_interchange_timeline",
];
pub fn project_op(name: &str) -> Option<ProjectOpFn> {
    let ops: [ProjectOpFn; 6] = [vfx::<0>, vfx::<1>, vfx::<2>, vfx::<3>, vfx::<4>, aep];
    ops.get(N.iter().position(|n| *n == name)?).copied()
}
pub fn dispatch(name: &str, args: &Value) -> Option<AppResult<Value>> {
    (name == N[6]).then(|| interchange(args))
}
pub fn tool_annotation_flags(name: &str) -> Option<(bool, bool, bool, bool)> {
    N.contains(&name).then_some((false, true, false, false))
}
pub fn tool_schemas() -> Vec<Value> {
    let fx = |i, desc, extra| {
        schema(
            N[i],
            desc,
            "project_path",
            &format!(
                "in_tc:tc out_tc:tc track entry_index:integer output_track dry_run:boolean {extra}"
            ),
        )
    };
    vec![
 fx(0,"Isola o sujeito em ProRes 4444 na V3. Informe pontos em pixels ou traços. dry_run consulta modelos.","points:points strokes:objects model"),
 fx(1,"Preenche uma máscara retangular [x,y,largura,altura] ou poligonal e recompõe o vídeo.","mask_rect:numbers mask_points:points method:object|surface|edgeBlend alpha_expansion:number lighting_correction:none|subtle|moderate|strong replace_clip:boolean"),
 fx(2,"Rastreia ponto, rosto ou câmera e vincula texto, mídia ou desfoque.","mode:2d_point|face|3d_camera point:numbers mask_rect:numbers callout_text pin_asset_path blur_region:numbers"),
 fx(3,"Estabiliza o trecho mantendo duração e áudio original.","smoothness:number crop_mode:none|crop|auto|synthesize rolling_shutter:boolean replace_clip:boolean"),
 fx(4,"Converte a amplitude da faixa de áudio em animação transparente na faixa de vídeo indicada.","audio_track style:pulse_ring|bars_spectrum|logo_bounce|glow_beat accent_color logo_path title_text"),
 schema(N[5],"Importa uma composição After Effects, aplica ajustes e mantém metadados para reedição.","project_path aep_path","track position_tc:tc comp_name text_overrides:object property_overrides:objects quality:draft|best resolution:half|full fit_mode:auto|none allow_losses:boolean"),
 schema(N[6],"Exporta projeto para output_path ou cria project_path de input_path OTIO ou EDL. FPS e dimensões opcionais para EDL.","project_path direction format","direction:export|import format:otio|edl|xml|fcpxml input_path output_path width:integer height:integer fps:number send_to_effectcraft:boolean")
 ]
}
#[derive(Clone, Debug, Default)]
struct Cut {
    path: String,
    start: u64,
    len: u64,
}
#[derive(Clone, Debug, Default)]
struct Lane {
    name: String,
    audio: bool,
    items: Vec<Cut>,
}
#[derive(Debug, Default)]
struct Timeline {
    w: u32,
    h: u32,
    num: u32,
    den: u32,
    lanes: Vec<Lane>,
    markers: Vec<(u64, String)>,
}
fn rate(f: f64) -> (u32, u32) {
    let n = (f * 1001.).round() as u32;
    if n.is_multiple_of(1000) {
        (n, 1001)
    } else {
        let num = (f * 1000.).round() as u32;
        let g = crate::mlt::gcd(num, 1000);
        (num / g, 1000 / g)
    }
}
fn uri(s: &str) -> String {
    let mut out = String::from("file://");
    if !s.starts_with('/') {
        out.push('/')
    }
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/.-_:~".contains(&b) {
            out.push(b as char)
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
fn local(s: &str) -> AppResult<String> {
    let Some(mut raw) = s.strip_prefix("file://") else {
        return Ok(s.into());
    };
    if raw.as_bytes().get(2) == Some(&b':') && raw.starts_with('/') {
        raw = &raw[1..]
    }
    let mut bytes = vec![];
    let mut it = raw.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let mut digit = || {
                it.next()
                    .and_then(|x| (x as char).to_digit(16))
                    .ok_or_else(|| bad("URL inválida"))
            };
            bytes.push((digit()? * 16 + digit()?) as u8)
        } else {
            bytes.push(b)
        }
    }
    String::from_utf8(bytes).map_err(|_| bad("URL inválida"))
}
impl Timeline {
    fn fps(&self) -> f64 {
        self.num as f64 / self.den as f64
    }
    fn read(p: &MltProject) -> AppResult<Self> {
        let attr = |k| p.root.find_child("profile")?.attr(k)?.parse::<u32>().ok();
        let mut tl = Self {
            w: p.width(),
            h: p.height(),
            num: attr("frame_rate_num").unwrap_or(30),
            den: attr("frame_rate_den").unwrap_or(1),
            ..Default::default()
        };
        for pl in p.root.child_elements().filter(|e| e.name == "playlist") {
            let Some(id) = pl.attr("id") else { continue };
            if id == "main_bin"
                || p.is_internal_secondary_playlist(id)
                || p.track_tractor_index(id).is_none()
            {
                continue;
            }
            let mut lane = Lane {
                name: p.track_display_name(id),
                audio: p.is_track_audio(id),
                items: vec![],
            };
            for e in pl.child_elements() {
                match e.name.as_str() {
                    "blank" => lane.items.push(Cut {
                        len: parse_xml_frame(e.attr("length").unwrap_or("0"), p.fps()),
                        ..Default::default()
                    }),
                    "entry" => {
                        let (start, last) = p.entry_frame_range(e);
                        let resource = p
                            .find_producer(e.attr("producer").unwrap_or(""))
                            .and_then(|x| x.get_prop("resource"))
                            .ok_or_else(|| bad("Clipe sem mídia externa"))?;
                        lane.items.push(Cut {
                            path: p.resolve_resource_path(&resource),
                            start,
                            len: last - start + 1,
                        });
                    }
                    _ => (),
                }
            }
            tl.lanes.push(lane);
        }
        if let Some(s) = p
            .root
            .find_child_with_attr("playlist", "id", "main_bin")
            .and_then(|e| e.get_prop("kdenlive:docproperties.guides"))
        {
            for g in serde_json::from_str::<Vec<Value>>(&s)? {
                tl.markers.push((
                    g["pos"].as_u64().unwrap_or(0),
                    g["comment"].as_str().unwrap_or("").into(),
                ))
            }
        }
        Ok(tl)
    }
    fn otio(&self) -> Value {
        let time = |n: u64| json!({"OTIO_SCHEMA":"RationalTime.1","rate":self.fps(),"value":n});
        let range =
            |s, d| json!({"OTIO_SCHEMA":"TimeRange.1","start_time":time(s),"duration":time(d)});
        let markers:Vec<_>=self.markers.iter().map(|(f,name)|json!({"OTIO_SCHEMA":"Marker.1","name":name,"color":"RED","marked_range":range(*f,0)})).collect();
        let tracks:Vec<_>=self.lanes.iter().map(|l|{
 let items:Vec<_>=l.items.iter().map(|c|if c.path.is_empty(){json!({"OTIO_SCHEMA":"Gap.1","source_range":range(0,c.len)})}else{
 json!({"OTIO_SCHEMA":"Clip.1","name":filename(&c.path),"source_range":range(c.start,c.len),"media_reference":{"OTIO_SCHEMA":"ExternalReference.1","target_url":uri(&c.path)}})}).collect();
 json!({"OTIO_SCHEMA":"Track.1","name":l.name,"kind":if l.audio{"Audio"}else{"Video"},"children":items})
 }).collect();
        json!({"OTIO_SCHEMA":"Timeline.1","name":"Kdenlive","global_start_time":time(0),"metadata":{"width":self.w,"height":self.h,"fps_num":self.num,"fps_den":self.den},"tracks":{"OTIO_SCHEMA":"Stack.1","children":tracks,"markers":markers}})
    }
    fn parse_otio(&mut self, v: &Value) -> AppResult<()> {
        let tracks = &v["tracks"];
        let list = tracks["children"]
            .as_array()
            .ok_or_else(|| bad("OTIO sem faixas"))?;
        let m = &v["metadata"];
        self.w = opt_u32(m, "width", self.w);
        self.h = opt_u32(m, "height", self.h);
        let fps = v["global_start_time"]["rate"]
            .as_f64()
            .or_else(|| {
                list.iter()
                    .find_map(|l| l["children"][0]["source_range"]["duration"]["rate"].as_f64())
            })
            .unwrap_or(self.fps());
        let (n, d) = rate(fps);
        self.num = opt_u32(m, "fps_num", n);
        self.den = opt_u32(m, "fps_den", d);
        self.validate()?;
        let fps = self.fps();
        let frames = |t: &Value| -> AppResult<u64> {
            let x = t["value"]
                .as_f64()
                .ok_or_else(|| bad("Tempo OTIO ausente"))?;
            if x < 0. || x > 1e10 {
                return Err(bad("Tempo OTIO fora do intervalo"));
            }
            Ok(seconds_to_frames(x / positive(t, "rate", fps)?, fps))
        };
        for l in list {
            let mut lane = Lane {
                name: opt_str(l, "name").unwrap_or("").into(),
                audio: l["kind"] == "Audio",
                items: vec![],
            };
            for item in l["children"]
                .as_array()
                .ok_or_else(|| bad("Faixa inválida"))?
            {
                let r = &item["source_range"];
                let mut cut = Cut {
                    start: frames(&r["start_time"])?,
                    len: frames(&r["duration"])?,
                    path: String::new(),
                };
                if !req_str(item, "OTIO_SCHEMA")?.starts_with("Gap.") {
                    let key =
                        opt_str(item, "active_media_reference_key").unwrap_or("DEFAULT_MEDIA");
                    cut.path = local(
                        opt_str(&item["media_reference"], "target_url")
                            .or_else(|| opt_str(&item["media_references"][key], "target_url"))
                            .ok_or_else(|| bad("Referência de mídia OTIO ausente"))?,
                    )?;
                }
                lane.items.push(cut);
            }
            self.lanes.push(lane);
        }
        if let Some(ms) = tracks["markers"].as_array() {
            for m in ms {
                self.markers.push((
                    frames(&m["marked_range"]["start_time"])?,
                    opt_str(m, "name").unwrap_or("Marco").into(),
                ))
            }
        }
        Ok(())
    }
    fn validate(&self) -> AppResult<()> {
        if self.w == 0
            || self.h == 0
            || self.w > 65536
            || self.h > 65536
            || self.den == 0
            || !(1.0..=1000.).contains(&self.fps())
        {
            return Err(bad("Perfil inválido"));
        }
        Ok(())
    }
    fn save(&self, path: &Path, base: &Path) -> AppResult<()> {
        self.validate()?;
        let ac = self.lanes.iter().filter(|l| l.audio).count();
        let mut p = MltProject::create_new(
            path.into(),
            self.w,
            self.h,
            self.num,
            self.den,
            709,
            None,
            (self.lanes.len() - ac).max(1),
            ac,
        );
        let mut counts = [0, 0];
        let fps = self.fps();
        for l in &self.lanes {
            let n = &mut counts[l.audio as usize];
            *n += 1;
            let id = format!("track_{}{n}", if l.audio { "a" } else { "v" });
            if !l.name.is_empty() {
                p.set_track_state(&id, Some(&l.name), None, None, None)?;
            }
            for c in &l.items {
                if c.len == 0 {
                    continue;
                }
                let el = if c.path.is_empty() {
                    XmlElement::with_attrs("blank", vec![("length", c.len.to_string())])
                } else {
                    let end = c
                        .start
                        .checked_add(c.len)
                        .ok_or_else(|| bad("Duração inválida"))?;
                    let file = norm_path(&base.join(&c.path));
                    let (pid, _, _) =
                        import_media_internal(&mut p, &file, Some(end as f64 / fps), None)?;
                    if let Some(prod) = p.find_producer_mut(&pid) {
                        if end > parse_xml_frame(prod.attr("out").unwrap_or("0"), fps) + 1 {
                            prod.set_attr("out", (end - 1).to_string());
                            prod.set_prop("length", end.to_string());
                        }
                    }
                    XmlElement::with_attrs(
                        "entry",
                        vec![
                            ("producer", pid),
                            ("in", c.start.to_string()),
                            ("out", (end - 1).to_string()),
                        ],
                    )
                };
                p.playlist_mut(&id)?.push_child(el);
            }
        }
        for (f, title) in &self.markers {
            p.add_marker(*f as f64 / fps, title, 0)?;
        }
        p.save()?;
        Ok(())
    }
    fn edl(&self) -> String {
        let fps = self.fps().round() as u64;
        let tc = |f: u64| {
            format!(
                "{:02}:{:02}:{:02}:{:02}",
                f / fps / 3600,
                f / fps / 60 % 60,
                f / fps % 60,
                f % fps
            )
        };
        let mut out = format!(
            "TITLE: Kdenlive\nFCM: NON-DROP FRAME\n* PROFILE {} {} {} {}\n",
            self.w, self.h, self.num, self.den
        );
        let mut event = 0;
        for l in &self.lanes {
            let ch = if l.audio { "A" } else { "V" };
            let mut offset = 0;
            let _ = writeln!(out, "* TRACK {ch} {}", clean(&l.name));
            for c in &l.items {
                if !c.path.is_empty() {
                    event += 1;
                    let _=writeln!(out,"{event:03}  AX       {ch}     C        {} {} {} {}\n* FROM CLIP NAME: {}\n* SOURCE FILE: {}",tc(c.start),tc(c.start+c.len),tc(offset),tc(offset+c.len),clean(filename(&c.path)),clean(&c.path));
                }
                offset += c.len;
            }
        }
        for (f, s) in &self.markers {
            let _ = writeln!(out, "* MARKER {} {}", tc(*f), clean(s));
        }
        out
    }
    fn parse_edl(&mut self, s: &str) -> AppResult<()> {
        let mut index = None;
        let mut events = 0;
        for line in s.lines().map(str::trim) {
            let parts: Vec<_> = line.split_whitespace().collect();
            if let Some(rest) = line.strip_prefix("* PROFILE ") {
                let v: Vec<_> = rest
                    .split_whitespace()
                    .filter_map(|x| x.parse::<u32>().ok())
                    .collect();
                if let [w, h, n, d] = v[..] {
                    self.w = w;
                    self.h = h;
                    self.num = n;
                    self.den = d;
                }
                self.validate()?;
                continue;
            }
            let fps = self.fps().round() as u64;
            let parse = |s: &str| -> AppResult<u64> {
                let v = s
                    .split([':', ';'])
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| bad("Timecode CMX inválido"))?;
                if let [h, m, s, f] = v[..] {
                    Ok(((h as u64 * 60 + m as u64) * 60 + s as u64) * fps + f as u64)
                } else {
                    Err(bad("Timecode CMX inválido"))
                }
            };
            if let Some(rest) = line.strip_prefix("* TRACK ") {
                let (ch, name) = rest.split_once(' ').unwrap_or((rest, ""));
                index = Some(self.lanes.len());
                self.lanes.push(Lane {
                    name: name.into(),
                    audio: ch == "A",
                    items: vec![],
                });
            } else if let Some((tc, title)) = line
                .strip_prefix("* MARKER ")
                .and_then(|x| x.split_once(' '))
            {
                self.markers.push((parse(tc)?, title.into()))
            } else if let Some(file) = line
                .strip_prefix("* SOURCE FILE: ")
                .or_else(|| line.strip_prefix("* FROM CLIP NAME: "))
            {
                if let Some(c) = index.and_then(|i: usize| self.lanes[i].items.last_mut()) {
                    c.path = file.into()
                }
            } else if parts.len() >= 8 && parts[0].parse::<u32>().is_ok() {
                let audio = parts[2].starts_with('A');
                if index.is_none_or(|i| self.lanes[i].audio != audio) {
                    index = self
                        .lanes
                        .iter()
                        .position(|l| l.audio == audio)
                        .or_else(|| {
                            self.lanes.push(Lane {
                                audio,
                                ..Default::default()
                            });
                            Some(self.lanes.len() - 1)
                        });
                }
                let items = &mut self.lanes[index.unwrap()].items;
                let times = &parts[parts.len() - 4..];
                let start = parse(times[0])?;
                let pos = parse(times[2])?;
                let end = parse(times[3])?;
                let cursor = items.iter().map(|c| c.len).sum::<u64>();
                if pos < cursor || end <= pos {
                    return Err(bad("Eventos CMX sobrepostos ou vazios"));
                }
                if pos > cursor {
                    items.push(Cut {
                        len: pos - cursor,
                        ..Default::default()
                    })
                }
                items.push(Cut {
                    path: if parts[1] == "BL" {
                        String::new()
                    } else {
                        parts[1].into()
                    },
                    start,
                    len: end - pos,
                });
                events += 1;
            }
        }
        if events == 0 {
            return Err(bad("EDL sem eventos"));
        }
        Ok(())
    }

    fn xml(&self, legacy: bool) -> String {
        let mut media = String::new();
        let mut assets = String::new();
        let mut audio = String::new();
        let mut video = String::new();
        let duration = self
            .lanes
            .iter()
            .map(|l| l.items.iter().map(|c| c.len).sum::<u64>())
            .max()
            .unwrap_or_default();
        let time = |f: u64| format!("{}/{}s", f * self.den as u64, self.num);
        let rate = format!(
            "<rate><timebase>{}</timebase><ntsc>{}</ntsc></rate>",
            self.fps().round(),
            if self.den == 1001 { "TRUE" } else { "FALSE" }
        );
        let mut id = 1;
        for (i, l) in self.lanes.iter().enumerate() {
            let lane = if l.audio {
                -(i as i64 + 1)
            } else {
                i as i64 + 1
            };
            let mut pos = 0;
            let target = if l.audio { &mut audio } else { &mut video };
            target.push_str("<track>");
            for c in &l.items {
                let end = pos + c.len;
                if !c.path.is_empty() {
                    id += 1;
                    let name = quick_xml::escape::escape(filename(&c.path));
                    let url = uri(&c.path);
                    let kind = if l.audio {
                        "hasAudio=\"1\" audioSources=\"1\" audioChannels=\"2\""
                    } else {
                        "hasVideo=\"1\" format=\"r1\""
                    };
                    let _=write!(assets,"<asset id=\"r{id}\" name=\"{name}\" start=\"0s\" duration=\"{}\" {kind}><media-rep kind=\"original-media\" src=\"{url}\"/></asset>",time(c.start+c.len));
                    let _=write!(media,"<asset-clip ref=\"r{id}\" name=\"{name}\" lane=\"{lane}\" offset=\"{}\" start=\"{}\" duration=\"{}\"/>",time(pos),time(c.start),time(c.len));
                    let _=write!(target,"<clipitem id=\"clip{id}\"><name>{name}</name>{rate}<start>{pos}</start><end>{end}</end><in>{}</in><out>{}</out><file id=\"file{id}\"><name>{name}</name><pathurl>{url}</pathurl>{rate}</file></clipitem>",c.start,c.start+c.len);
                }
                pos = end;
            }
            target.push_str("</track>");
        }
        let mut markers = String::new();
        for (f, s) in &self.markers {
            let title = quick_xml::escape::escape(s);
            if legacy {
                let _ = write!(
                    markers,
                    "<marker><name>{title}</name><in>{f}</in><out>-1</out></marker>"
                );
            } else {
                let _ = write!(
                    markers,
                    "<marker start=\"{}\" duration=\"{}\" value=\"{title}\"/>",
                    time(*f),
                    time(1)
                );
            }
        }
        let (w, h) = (self.w, self.h);
        if legacy {
            return format!("<?xml version=\"1.0\"?><!DOCTYPE xmeml><xmeml version=\"5\"><sequence><name>Kdenlive</name><duration>{duration}</duration>{rate}<media><video><format><samplecharacteristics>{rate}<width>{w}</width><height>{h}</height></samplecharacteristics></format>{video}</video><audio>{audio}</audio></media>{markers}</sequence></xmeml>");
        }
        let d = time(duration);
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE fcpxml><fcpxml version=\"1.10\"><resources><format id=\"r1\" frameDuration=\"{}\" width=\"{w}\" height=\"{h}\"/>{assets}</resources><library><event name=\"Kdenlive\"><project name=\"Kdenlive\"><sequence format=\"r1\" duration=\"{d}\" tcStart=\"0s\" tcFormat=\"NDF\"><spine><gap name=\"Timeline\" offset=\"0s\" start=\"0s\" duration=\"{d}\">{media}{markers}</gap></spine></sequence></project></event></library></fcpxml>",time(1))
    }
}
fn filename(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}
fn clean(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}
fn step(id: &str, params: Value) -> Value {
    json!({"command":id,"params":params})
}
fn interchange(a: &Value) -> AppResult<Value> {
    let project = req_str(a, "project_path")?;
    let fmt = req_str(a, "format")?;
    match req_str(a, "direction")? {
        "export" => {
            let tl = Timeline::read(&MltProject::load(project)?)?;
            tl.validate()?;
            let data = match fmt {
                "otio" => serde_json::to_string_pretty(&tl.otio())?,
                "edl" => tl.edl(),
                "fcpxml" | "xml" => tl.xml(fmt == "xml"),
                _ => return Err(bad("Formato inválido")),
            };
            let out = output(a)?;
            fs::write(&out, data)?;
            let mut result = json!({"output_path":out,"format":fmt,"tracks":tl.lanes.len()});
            if opt_bool(a, "send_to_effectcraft", false) {
                let ec = out.with_extension("ecproj");
                run_ec_commands_batch(
                    &require_effectcraft_cli()?,
                    None,
                    &[step(
                        "file.importTimeline",
                        json!({"path":out,"format":fmt,"edlFrameRate":tl.fps()}),
                    )],
                    false,
                    Some(&ec),
                    false,
                )?;
                result["ecproj_path"] = json!(ec);
            }
            Ok(result)
        }
        "import" => {
            let src = input(a, "input_path")?;
            if Path::new(project).exists() {
                return Err(bad(
                    "Escolha um novo project_path para preservar o projeto existente",
                ));
            }
            let (n, d) = rate(positive(a, "fps", 30.)?);
            let mut tl = Timeline {
                w: opt_u32(a, "width", 1920),
                h: opt_u32(a, "height", 1080),
                num: n,
                den: d,
                ..Default::default()
            };
            tl.validate()?;
            let data = fs::read_to_string(&src)?;
            match fmt {
                "otio" => tl.parse_otio(&serde_json::from_str(&data)?)?,
                "edl" => tl.parse_edl(&data)?,
                _ => return Err(bad("A importação aceita OTIO ou EDL")),
            }
            tl.save(Path::new(project), src.parent().unwrap_or(Path::new(".")))?;
            Ok(
                json!({"project_path":project,"tracks":tl.lanes.len(),"markers":tl.markers.len(),"fps":tl.fps()}),
            )
        }
        _ => Err(bad("Direção inválida")),
    }
}

fn aep(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let file = input(a, "aep_path")?;
    let cli = require_effectcraft_cli()?;
    let dir = cache_dir(p, "vfx");
    fs::create_dir_all(&dir)?;
    let key = source_hash(&file, &json!([a, p.width(), p.height(), p.fps()]))?;
    let project = dir.join(format!("{key}.ecproj"));
    if !project.exists() {
        let tmp = Scratch::new(&dir)?;
        let staged = tmp.0.join("import.ecproj");
        run_ec_commands_batch(
            &cli,
            None,
            &[step(
                "file.importAep",
                json!({"path":file,"allowLosses":opt_bool(a,"allow_losses",false)}),
            )],
            false,
            Some(&staged),
            false,
        )?;
        fs::rename(staged, &project)?;
    }
    let name = opt_str(a, "comp_name").unwrap_or("-");
    let info = run_ec_commands_batch(
        &cli,
        Some(&project),
        &[step("comp.info", json!({"comp":name}))],
        false,
        None,
        false,
    )?;
    let t = opt_str(a, "track").unwrap_or("V2");
    track(p, t, false)?;
    let mut args = json!({"ecproj_path":project,"comp":name,"track":t,"position_tc":a["position_tc"],"format":"prores","prores_profile":"4444","audio":"off","transparent":true,"output_path":dir.join(format!("{key}.mov")),"quality":opt_str(a,"quality").unwrap_or("best"),"resolution":opt_str(a,"resolution").unwrap_or("full"),"fit_mode":opt_str(a,"fit_mode").unwrap_or("auto")});
    for k in ["text_overrides", "property_overrides"] {
        args[k] = a[k].clone();
    }
    let mut res = add_motion_graphic_in_project(p, &norm_path(&p.path), &args)?;
    if let Some(prod) = p.find_producer_mut(req_str(&res, "producer_id")?) {
        prod.set_prop("kdenlive:aep_path", norm_path(&file));
    }
    res["comp_info"] = info;
    Ok(res)
}

fn segment(p: &MltProject, a: &Value, id: &str) -> AppResult<(u64, u64)> {
    let fps = p.fps();
    if a.get("entry_index").is_some() {
        let index = req_usize(a, "entry_index")?;
        let pl = p
            .root
            .find_child_with_attr("playlist", "id", id)
            .ok_or_else(|| bad("Faixa ausente"))?;
        let mut cursor = 0;
        for (i, e) in pl
            .child_elements()
            .filter(|e| matches!(e.name.as_str(), "blank" | "entry"))
            .enumerate()
        {
            if e.name == "blank" {
                cursor += parse_xml_frame(e.attr("length").unwrap_or("0"), fps);
                continue;
            }
            let (s, last) = p.entry_frame_range(e);
            let len = last - s + 1;
            if i == index {
                return Ok((cursor, len));
            }
            cursor += len;
        }
        return Err(bad("entry_index não aponta para um clipe"));
    }
    let start = seconds_to_frames(parse_time_value(a.get("in_tc"), fps), fps);
    let end = seconds_to_frames(parse_time_value(a.get("out_tc"), fps), fps);
    if end <= start {
        return Err(bad("Informe in_tc < out_tc ou entry_index"));
    }
    Ok((start, end - start))
}
fn rect(raw: &Value) -> AppResult<Value> {
    let [x, y, w, h]: [f64; 4] =
        serde_json::from_value(raw.clone()).map_err(|_| bad("Use [x,y,largura,altura]"))?;
    if w <= 0. || h <= 0. {
        return Err(bad("Máscara vazia"));
    }
    Ok(json!([[x, y], [x + w, y], [x + w, y + h], [x, y + h]]))
}
fn points(raw: &Value, min: usize) -> AppResult<Vec<[f64; 2]>> {
    let pts: Vec<[f64; 2]> =
        serde_json::from_value(raw.clone()).map_err(|_| bad("Use pares [x,y] em pixels"))?;
    if pts.len() < min {
        return Err(bad("Pontos insuficientes"));
    }
    Ok(pts)
}
fn steps(
    kind: usize,
    a: &Value,
    p: &MltProject,
    len: u64,
    src: &Path,
    dir: &Path,
) -> AppResult<Vec<Value>> {
    let (w, h) = (p.width() as f64, p.height() as f64);
    let mut cmds = vec![
        step(
            "comp.new",
            json!({"name":"Kdenlive VFX","width":p.width(),"height":p.height(),"frameRate":p.fps(),"duration":len as f64/p.fps()}),
        ),
        step("file.import", json!({"paths":[src],"addToComp":true})),
        step("layer.rename", json!({"layer":"#1","name":"Source"})),
    ];
    let mut add = |id: &str, v: Value| cmds.push(step(id, v));
    match kind {
        0 => {
            let model = match opt_str(a, "model").unwrap_or("classical") {
                "sam2" | "SAM2" => "sam2.1-hiera-tiny",
                "MobileSAM" => "mobilesam",
                s => s,
            };
            add("roto.model.select", json!({"id":model,"wait":true}));
            if let Some(strokes) = a["strokes"].as_array() {
                if strokes.is_empty() {
                    return Err(bad("strokes vazio"));
                }
                for s in strokes {
                    points(&s["points"], 1)?;
                    let mut stroke = s.clone();
                    stroke["layer"] = json!("Source");
                    add("roto.stroke", stroke);
                }
            } else {
                let pts = points(&a["points"], 1)?;
                if pts
                    .iter()
                    .any(|[x, y]| *x < 0. || *y < 0. || *x >= w || *y >= h)
                {
                    return Err(bad("Ponto fora do quadro"));
                }
                if pts.len() == 1 && model != "classical" {
                    add(
                        "objectMatte.apply",
                        json!({"layer":"Source","point":pts[0],"after":len.min(600)}),
                    );
                    add(
                        "objectMatte.propagate",
                        json!({"layer":"Source","wait":true}),
                    );
                    return Ok(cmds);
                }
                add(
                    "roto.stroke",
                    json!({"layer":"Source","kind":"fg","points":pts}),
                );
            }
            add(
                "roto.propagate",
                json!({"layer":"Source","direction":"both","to":len-1,"wait":true}),
            );
        }
        1 => {
            let vertices = if a.get("mask_rect").is_some() {
                rect(&a["mask_rect"])?
            } else {
                json!(points(&a["mask_points"], 3)?)
            };
            add(
                "mask.new",
                json!({"layer":"Source","vertices":vertices,"closed":true,"mode":"subtract"}),
            );
            add(
                "contentFill.set",
                json!({"method":opt_str(a,"method").unwrap_or("object"),"alphaExpansion":opt_f64(a,"alpha_expansion",0.),"lightingCorrection":opt_str(a,"lighting_correction").unwrap_or("none"),"range":"entire"}),
            );
            add(
                "contentFill.generate",
                json!({"layer":"Source","wait":true,"outputDir":dir}),
            );
        }
        2 => {
            let mode = opt_str(a, "mode").unwrap_or("2d_point");
            let blur = a.get("blur_region").is_some();
            let region = a
                .get("blur_region")
                .or(a.get("mask_rect"))
                .cloned()
                .unwrap_or(json!([w * 0.25, h * 0.25, w * 0.5, h * 0.5]));
            let vertices = rect(&region)?;
            let [x, y, rw, rh]: [f64; 4] = serde_json::from_value(region)?;
            let center = a
                .get("point")
                .cloned()
                .unwrap_or(json!([x + rw / 2., y + rh / 2.]));
            if mode == "face" {
                add("face.models", json!({}));
                add(
                    "mask.new",
                    json!({"layer":"Source","vertices":vertices,"mode":"none","closed":true}),
                );
                add(
                    "track.mask",
                    json!({"layer":"Source","method":"faceDetailed","wait":true}),
                );
                add("track.extractFaceMeasurements", json!({"layer":"Source"}));
            }
            if blur {
                add("layer.newAdjustment", json!({"name":"Pin"}));
                add(
                    "mask.new",
                    json!({"layer":"Pin","vertices":vertices,"closed":true}),
                );
                add(
                    "effect.apply",
                    json!({"layers":["Pin"],"effect":"Gaussian Blur"}),
                );
                add(
                    "prop.set",
                    json!({"layer":"Pin","path":"effects/Gaussian Blur/Blurriness","value":45}),
                );
            } else if let Some(path) =
                opt_str(a, "pin_asset_path").filter(|s| *s != "callout_badge")
            {
                input(a, "pin_asset_path")?;
                if path.to_lowercase().ends_with(".glb") {
                    add("layer.newModel", json!({"path":path,"name":"Pin"}));
                } else {
                    add("file.import", json!({"paths":[path],"addToComp":true}));
                    add("layer.rename", json!({"layer":"#1","name":"Pin"}));
                }
            } else {
                let text = opt_str(a, "callout_text")
                    .or_else(|| (a["pin_asset_path"] == "callout_badge").then_some("●"))
                    .ok_or_else(|| bad("Informe texto, mídia ou região de desfoque"))?;
                add(
                    "layer.newText",
                    json!({"text":text,"name":"Pin","position":center}),
                );
            }
            match mode {
                "3d_camera" => {
                    add("track.camera", json!({"layer":"Source","wait":true}));
                    add("camera.analyze", json!({"layer":"Source","wait":true}));
                    add(
                        "camera.createFromSolve",
                        json!({"layer":"Source","kind":"camera"}),
                    );
                    add(
                        "layer.setSwitch",
                        json!({"layers":["Pin"],"switch":"threeD","value":true}),
                    );
                }
                "2d_point" | "face" => {
                    add(
                        "track.new",
                        json!({"layer":"Source","target":"Pin","position":true}),
                    );
                    add(
                        "track.setPoint",
                        json!({"layer":"Source","point":1,"center":center,"attachOffset":if blur{json!([w/2.-x-rw/2.,h/2.-y-rh/2.])}else{json!([0,0])}}),
                    );
                    add("track.analyze", json!({"layer":"Source","wait":true}));
                    add("track.apply", json!({"layer":"Source","dimensions":"xy"}));
                }
                _ => return Err(bad("Modo de rastreamento inválido")),
            }
            if !blur {
                add(
                    "layer.setSwitch",
                    json!({"layers":["Source"],"switch":"video","value":false}),
                );
            }
        }
        3 => {
            add(
                "track.warpStabilizer",
                json!({"layer":"Source","wait":true}),
            );
            let crop = match opt_str(a, "crop_mode").unwrap_or("auto") {
                "none" => 0,
                "crop" => 1,
                "auto" => 2,
                "synthesize" => 3,
                _ => return Err(bad("crop_mode inválido")),
            };
            for (key, value) in [
                (
                    "stabilization/smoothness",
                    json!(opt_f64(a, "smoothness", 50.)),
                ),
                ("borders/framing", json!(crop)),
                (
                    "advanced/rollingShutterRipple",
                    json!(opt_bool(a, "rolling_shutter", false) as u8),
                ),
            ] {
                add(
                    "prop.set",
                    json!({"layer":"Source","path":format!("effects/Warp Stabilizer/{key}"),"value":value}),
                );
            }
            add("warp.analyze", json!({"layer":"Source","wait":true}));
        }
        4 => {
            add("layer.select", json!({"layers":["Source"]}));
            add("keys.audioToKeyframes", json!({}));
            let color = opt_str(a, "accent_color").unwrap_or("#42E6D0");
            let style = opt_str(a, "style").unwrap_or("pulse_ring");
            let count = if style == "bars_spectrum" { 16 } else { 1 };
            for i in 0..count {
                match style {
                    "logo_bounce" if a.get("logo_path").is_some() => add(
                        "file.import",
                        json!({"paths":[input(a,"logo_path")?],"addToComp":true}),
                    ),
                    "logo_bounce" => add(
                        "layer.newText",
                        json!({"text":req_str(a,"title_text")?,"fill":color}),
                    ),
                    "bars_spectrum" => add(
                        "layer.newShape",
                        json!({"kind":"rect","size":[w/40.,h/8.],"position":[w*(0.2+i as f64*0.04),h/2.],"fill":color}),
                    ),
                    "pulse_ring" | "glow_beat" => {
                        add(
                            "layer.newShape",
                            json!({"kind":"ellipse","size":[h/3.,h/3.],"stroke":color,"strokeWidth":10,"fillOpacity":0}),
                        );
                        if style == "glow_beat" {
                            add("effect.apply", json!({"effect":"Glow"}));
                        }
                    }
                    _ => return Err(bad("Estilo inválido")),
                }
                let amp=format!("thisComp.layer('Audio Amplitude').effect('Both Channels')('Slider').valueAtTime(Math.max(0,time-{}))",i as f64*0.025);
                let expr = match style {
                    "bars_spectrum" => format!("[100,20+{amp}*4]"),
                    "logo_bounce" => format!("[{},{}-{amp}*2]", w / 2., h / 2.),
                    _ => format!("var s=90+{amp};[s,s]"),
                };
                add(
                    "prop.setExpression",
                    json!({"layer":"#1","path":if style=="logo_bounce"{"transform/position"}else{"transform/scale"},"expression":expr}),
                );
            }
        }
        _ => unreachable!(),
    }
    Ok(cmds)
}
// Replace just the selected frames, leaving adjoining trims and all audio playlists intact.
fn replace_range(
    p: &mut MltProject,
    id: &str,
    pid: &str,
    start: u64,
    len: u64,
) -> AppResult<usize> {
    use crate::mlt::XmlNode;
    let end = start + len;
    let mut rebuilt = Vec::new();
    let mut cursor = 0;
    let mut index = None;
    let mut item_count = 0;
    let pl = p
        .root
        .find_child_with_attr("playlist", "id", id)
        .ok_or_else(|| bad("Faixa ausente"))?;
    for node in &pl.children {
        let XmlNode::Element(e) = node else {
            rebuilt.push(node.clone());
            continue;
        };
        let blank = e.name == "blank";
        if !blank && e.name != "entry" {
            rebuilt.push(node.clone());
            continue;
        }
        let (source, frames) = if blank {
            (0, parse_xml_frame(e.attr("length").unwrap_or("0"), p.fps()))
        } else {
            let (s, last) = p.entry_frame_range(e);
            (s, last - s + 1)
        };
        let next = cursor + frames;
        let piece = |offset: u64, size: u64| {
            let mut part = e.clone();
            if blank {
                part.set_attr("length", size.to_string())
            } else {
                part.set_attr("in", (source + offset).to_string());
                part.set_attr("out", (source + offset + size - 1).to_string())
            }
            XmlNode::Element(part)
        };
        if next <= start || cursor >= end {
            rebuilt.push(node.clone());
            item_count += 1;
        } else {
            if cursor < start {
                rebuilt.push(piece(0, start - cursor));
                item_count += 1;
            }
            if index.is_none() {
                index = Some(item_count);
                rebuilt.push(XmlNode::Element(XmlElement::with_attrs(
                    "entry",
                    vec![
                        ("producer", pid.into()),
                        ("in", "0".into()),
                        ("out", (len - 1).to_string()),
                    ],
                )));
            }
            if next > end {
                rebuilt.push(piece(end - cursor, next - end));
            }
        }
        cursor = next;
    }
    if cursor < end {
        return Err(bad("Trecho excede a duração da faixa"));
    }
    let idx = index.ok_or_else(|| bad("Trecho ausente"))?;
    p.playlist_mut(id)?.children = rebuilt;
    Ok(idx)
}
fn vfx<const K: usize>(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let source = if K == 4 {
        opt_str(a, "audio_track").unwrap_or("A1")
    } else {
        opt_str(a, "track").unwrap_or("V1")
    };
    let id = p.resolve_track_id(source)?;
    let (start, len) = segment(p, a, &id)?;
    let replace = matches!(K, 1 | 3) && opt_bool(a, "replace_clip", false);
    if p.is_track_audio(&id) != (K == 4) {
        return Err(bad("Tipo de faixa incompatível"));
    }
    if replace && start + len > seconds_to_frames(p.playlist_duration(&id), p.fps()) {
        return Err(bad("Trecho excede a duração da faixa"));
    }
    let target = if K == 4 {
        opt_str(a, "output_track")
            .or_else(|| opt_str(a, "track"))
            .unwrap_or("V2")
    } else {
        opt_str(a, "output_track").unwrap_or(if K == 0 { "V3" } else { "V2" })
    };
    let dir = cache_dir(p, "vfx");
    let plan = steps(
        K,
        a,
        p,
        len,
        Path::new(if K == 4 { "audio.wav" } else { "source.mov" }),
        &dir,
    )?;
    let cli = require_effectcraft_cli()?;
    if opt_bool(a, "dry_run", false) {
        let models = if K == 0 {
            serde_json::from_str::<Value>(&run(Command::new(cli).args([
                "exec",
                "roto.models",
                "--json",
            ]))?)?
        } else {
            Value::Null
        };
        let selected = &plan[3]["params"]["id"];
        if K == 0
            && !models["models"]
                .as_array()
                .is_some_and(|ms| ms.iter().any(|m| m["id"] == *selected))
        {
            return Err(bad("Modelo desconhecido. Consulte roto.models."));
        }
        let ready = models["models"].as_array().is_some_and(|ms| {
            ms.iter()
                .any(|m| m["id"] == *selected && m["installed"] == true)
        });
        return Ok(
            json!({"dry_run":true,"models":models,"model_installed":ready,"plan":plan,"start_frame":start,"frames":len,"output_track":target}),
        );
    }
    let mut fingerprint = format!("{}:{a}:{}", N[K], serialize_xml(&p.root)?);
    for prop in p
        .root
        .child_elements()
        .filter_map(|e| e.get_prop("resource"))
    {
        if let Ok(hash) = source_hash(Path::new(&p.resolve_resource_path(&prop)), &Value::Null) {
            fingerprint.push_str(&hash)
        }
    }
    for k in ["pin_asset_path", "logo_path"] {
        if let Some(s) = opt_str(a, k).filter(|s| *s != "callout_badge") {
            fingerprint.push_str(&source_hash(Path::new(s), &Value::Null)?)
        }
    }
    let out = dir.join(format!("{}.mov", compute_motion_cache_hash(&fingerprint)));
    let hit = out.is_file();
    if !hit {
        let tmp = Scratch::new(&dir)?;
        let raw = tmp.0.join(if K == 4 { "raw.wav" } else { "raw.mkv" });
        let src = tmp.0.join(if K == 4 { "audio.wav" } else { "source.mov" });
        extract(
            p,
            &tmp.0,
            &raw,
            start,
            len,
            if K == 4 || replace || a.get("entry_index").is_some() {
                Some(&id)
            } else {
                None
            },
            K == 4,
        )?;
        let mut f = ffmpeg()?;
        f.arg("-i").arg(raw);
        if K == 4 {
            f.args(["-ar", "48000", "-c:a", "pcm_s24le"]);
        } else {
            f.args([
                "-c:v",
                "prores_ks",
                "-profile:v",
                "3",
                "-pix_fmt",
                "yuv422p10le",
            ]);
        }
        run(f.arg(&src))?;
        let ec = tmp.0.join("shot.ecproj");
        let mut commands = steps(K, a, p, len, &src, &tmp.0)?;
        if K == 4 {
            commands.push(step("expr.errors", json!({})))
        }
        let reports = run_ec_commands_batch(&cli, None, &commands, false, Some(&ec), false)?;
        if K == 4 {
            if let Some(report) = reports.as_array().and_then(|r| r.last()) {
                if report["result"]["count"].as_u64().unwrap_or_default() > 0 {
                    return Err(bad(&format!(
                        "Expressão de áudio inválida: {}",
                        report["result"]["text"]
                    )));
                }
            }
        }
        let render = tmp.0.join("render.mov");
        run(Command::new(cli)
            .arg("render")
            .arg("--project")
            .arg(ec)
            .args([
                "--format",
                "prores",
                "--prores",
                "4444",
                "--channels",
                "rgba",
                "--audio",
                "off",
                "--out",
            ])
            .arg(&render))?;
        fs::rename(render, &out)?;
    }
    let duration = len as f64 / p.fps();
    let mut res = if replace {
        let (pid, _, _) = import_media_internal(p, &norm_path(&out), Some(duration), None)?;
        let idx = replace_range(p, &id, &pid, start, len)?;
        json!({"producer_id":pid,"output_path":out,"entry_index":idx,"track":id,"duration_s":duration})
    } else {
        place(
            p,
            &out,
            target,
            Some(duration),
            Some(start as f64 / p.fps()),
            false,
        )?
    };
    res["cache_hit"] = json!(hit);
    Ok(res)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_subrange_keeps_trims() {
        let mut p =
            MltProject::create_new("test.kdenlive".into(), 1280, 720, 30, 1, 709, None, 1, 1);
        append_clip_entry(&mut p, "track_v1", "old", 1., 5., None).unwrap();
        assert_eq!(replace_range(&mut p, "track_v1", "new", 30, 60).unwrap(), 1);
        let ranges: Vec<_> = p
            .root
            .find_child_with_attr("playlist", "id", "track_v1")
            .unwrap()
            .child_elements()
            .filter(|e| e.name == "entry")
            .map(|e| p.entry_frame_range(e))
            .collect();
        assert_eq!(ranges, [(30, 59), (0, 59), (120, 149)]);
    }
    #[test]
    fn fractional_rate() {
        let mut tl = Timeline {
            num: 30000,
            den: 1001,
            w: 1280,
            h: 720,
            ..Default::default()
        };
        tl.markers.push((1801, "X".into()));
        let mut imported = Timeline {
            num: 30,
            den: 1,
            ..Default::default()
        };
        imported.parse_otio(&tl.otio()).unwrap();
        assert_eq!((imported.num, imported.den), (30000, 1001));
        assert_eq!(imported.markers, tl.markers);
    }
    #[test]
    fn url_unicode() {
        let path = "C:/vídeo #1/100%.mov";
        assert_eq!(local(&uri(path)).unwrap(), path)
    }
    #[test]
    fn plans_validate() {
        let p = MltProject::create_new("test.kdenlive".into(), 1280, 720, 30, 1, 709, None, 2, 1);
        for (i, a) in [
            json!({"points":[[1,2]]}),
            json!({"mask_rect":[1,2,3,4]}),
            json!({"mode":"face","callout_text":"Oi"}),
            json!({}),
            json!({}),
        ]
        .iter()
        .enumerate()
        {
            assert!(
                steps(i, a, &p, 30, Path::new("clip"), Path::new("."))
                    .unwrap()
                    .len()
                    > 4
            )
        }
        assert!(
            steps(0, &json!({}), &p, 30, Path::new("clip"), Path::new("."))
                .unwrap_err()
                .hint
                .is_some()
        );
    }
}

#[cfg(test)]
mod runtime {
    use super::*;
    #[test]
    fn render_short_shot_when_installed() {
        let Some(ff) = crate::env::find_binary("ffmpeg") else {
            return;
        };
        let tmp = Scratch::new(&std::env::temp_dir()).unwrap();
        let src = tmp.0.join("shot.mp4");
        run(Command::new(ff)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000",
                "-t",
                "0.4",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .arg(&src))
        .unwrap();
        let mut p = MltProject::create_new(
            tmp.0.join("shot.kdenlive"),
            320,
            180,
            25,
            1,
            709,
            None,
            3,
            1,
        );
        for (t, audio) in [("V1", false), ("A1", true)] {
            place(&mut p, &src, t, Some(0.4), None, audio).unwrap();
        }
        p.save().unwrap();
        if crate::env::find_binary("melt").is_none() {
            return;
        }
        let thumb = tmp.0.join("cover.png");
        crate::craftsuite::dispatch("kdenlive_create_thumbnail",&json!({"project_path":p.path,"time_tc":0.12,"output_path":thumb,"width":320,"height":180,"title":"Título"})).unwrap().unwrap();
        assert!(fs::metadata(thumb).unwrap().len() > 0);
        if require_effectcraft_cli().is_err() {
            return;
        }
        let otio = tmp.0.join("shot.otio");
        let response=interchange(&json!({"project_path":p.path,"direction":"export","format":"otio","output_path":otio,"send_to_effectcraft":true})).unwrap();
        assert!(Path::new(response["ecproj_path"].as_str().unwrap()).exists());
        let dry = vfx::<0>(
            &mut p,
            &json!({"entry_index":0,"points":[[50,50]],"dry_run":true}),
        )
        .unwrap();
        assert_eq!(dry["frames"], 10);
        let dry_ar = vfx::<4>(
            &mut p,
            &json!({"entry_index":0,"output_track":"V4","dry_run":true}),
        )
        .unwrap();
        assert_eq!(dry_ar["output_track"], "V4");
        let r = vfx::<4>(&mut p, &json!({"entry_index":0,"track":"V2"})).unwrap();
        assert_eq!(r["start_s"], 0.0);
        let r = vfx::<0>(
            &mut p,
            &json!({"entry_index":0,"points":[[30,30],[40,40]],"output_track":"V3"}),
        )
        .unwrap();
        assert_eq!(r["duration_s"], 0.4);
        for (op, opts) in [
            (
                vfx::<2> as ProjectOpFn,
                json!({"entry_index":0,"callout_text":"Texto","point":[40,40],"output_track":"V4"}),
            ),
            (
                vfx::<3>,
                json!({"entry_index":0,"output_track":"V5","smoothness":35}),
            ),
            (
                vfx::<1>,
                json!({"entry_index":0,"mask_rect":[35,40,20,20],"replace_clip":true}),
            ),
        ] {
            let res = op(&mut p, &opts).unwrap();
            assert_eq!(res["duration_s"], 0.4);
        }
        assert_eq!(p.playlist_duration("track_a1"), 0.4);
    }
}
