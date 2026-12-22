use crate::error::{AppError, AppResult};
use crate::timecode::{parse_srt_tc, parse_time_str, seconds_to_frames, seconds_to_tc};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Minimal lossless XML DOM preserving element order, attributes & text
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum XmlNode {
    Element(XmlElement),
    Text(String),
    Comment(String),
}

#[derive(Debug, Clone)]
pub struct XmlElement {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XmlNode>,
}

impl XmlElement {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), attrs: Vec::new(), children: Vec::new() }
    }

    pub fn with_attrs(name: impl Into<String>, attrs: Vec<(&str, String)>) -> Self {
        Self {
            name: name.into(),
            attrs: attrs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            children: Vec::new(),
        }
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn set_attr(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let k = key.into();
        let v = value.into();
        if let Some((_, existing)) = self.attrs.iter_mut().find(|(ek, _)| ek == &k) {
            *existing = v;
        } else {
            self.attrs.push((k, v));
        }
    }

    pub fn text_content(&self) -> String {
        let mut s = String::new();
        for c in &self.children {
            if let XmlNode::Text(t) = c {
                s.push_str(t);
            }
        }
        s
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.children.retain(|n| !matches!(n, XmlNode::Text(_)));
        self.children.push(XmlNode::Text(text.into()));
    }

    pub fn child_elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|n| match n {
            XmlNode::Element(el) => Some(el),
            _ => None,
        })
    }

    pub fn child_elements_mut(&mut self) -> impl Iterator<Item = &mut XmlElement> {
        self.children.iter_mut().filter_map(|n| match n {
            XmlNode::Element(el) => Some(el),
            _ => None,
        })
    }

    pub fn find_child(&self, name: &str) -> Option<&XmlElement> {
        self.child_elements().find(|e| e.name == name)
    }

    pub fn find_child_with_attr(&self, name: &str, attr_key: &str, attr_val: &str) -> Option<&XmlElement> {
        self.child_elements().find(|e| e.name == name && e.attr(attr_key) == Some(attr_val))
    }

    pub fn get_prop(&self, prop_name: &str) -> Option<String> {
        self.child_elements()
            .find(|e| e.name == "property" && e.attr("name") == Some(prop_name))
            .map(|e| e.text_content())
    }

    pub fn set_prop(&mut self, prop_name: impl Into<String>, value: impl Into<String>) {
        let pname = prop_name.into();
        let val = value.into();
        if let Some(existing) = self
            .child_elements_mut()
            .find(|e| e.name == "property" && e.attr("name") == Some(pname.as_str()))
        {
            existing.set_text(val);
            return;
        }
        let mut prop = XmlElement::with_attrs("property", vec![("name", pname)]);
        prop.set_text(val);
        // Insert before first entry/blank/filter/transition/track if playlist/tractor
        let insert_idx = self.children.iter().position(|n| {
            matches!(n, XmlNode::Element(e) if matches!(e.name.as_str(), "entry" | "blank" | "track" | "transition" | "filter"))
        });
        if let Some(idx) = insert_idx {
            self.children.insert(idx, XmlNode::Element(prop));
        } else {
            self.children.push(XmlNode::Element(prop));
        }
    }

    pub fn push_child(&mut self, el: XmlElement) {
        self.children.push(XmlNode::Element(el));
    }

    /// Indices in `self.children` of playlist items (`entry` or `blank`).
    pub fn playlist_item_indices(&self) -> Vec<usize> {
        self.children
            .iter()
            .enumerate()
            .filter_map(|(i, n)| match n {
                XmlNode::Element(e) if e.name == "entry" || e.name == "blank" => Some(i),
                _ => None,
            })
            .collect()
    }
}

pub fn parse_xml(xml: &str) -> AppResult<XmlElement> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;

    loop {
        match reader.read_event()? {
            Event::Start(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let mut el = XmlElement::new(name);
                for attr in e.attributes().flatten() {
                    let k = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
                    let v = attr.unescape_value()?.into_owned();
                    el.attrs.push((k, v));
                }
                stack.push(el);
            }
            Event::Empty(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let mut el = XmlElement::new(name);
                for attr in e.attributes().flatten() {
                    let k = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
                    let v = attr.unescape_value()?.into_owned();
                    el.attrs.push((k, v));
                }
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Element(el));
                } else {
                    root = Some(el);
                }
            }
            Event::End(_) => {
                let finished = stack.pop().ok_or_else(|| AppError::xml("Tag de fechamento inesperada"))?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Element(finished));
                } else {
                    root = Some(finished);
                }
            }
            Event::Text(t) => {
                let text = t.unescape()?.into_owned();
                if !text.trim().is_empty() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(XmlNode::Text(text));
                    }
                }
            }
            Event::CData(c) => {
                let text = String::from_utf8_lossy(c.as_ref()).into_owned();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Text(text));
                }
            }
            Event::Comment(c) => {
                let text = String::from_utf8_lossy(c.as_ref()).into_owned();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Comment(text));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    root.ok_or_else(|| AppError::xml("Documento XML vazio"))
}

pub fn serialize_xml(root: &XmlElement) -> AppResult<String> {
    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))?;
    write_element(&mut writer, root)?;
    let bytes = writer.into_inner().into_inner();
    let mut s = String::from_utf8(bytes).map_err(|e| AppError::xml(e.to_string()))?;
    if !s.ends_with('\n') {
        s.push('\n');
    }
    Ok(s)
}

fn write_element(writer: &mut Writer<Cursor<Vec<u8>>>, el: &XmlElement) -> AppResult<()> {
    let mut start = BytesStart::new(&el.name);
    for (k, v) in &el.attrs {
        start.push_attribute((k.as_str(), v.as_str()));
    }
    let has_element_or_comment = el
        .children
        .iter()
        .any(|c| matches!(c, XmlNode::Element(_) | XmlNode::Comment(_)));
    let text_only: String = el
        .children
        .iter()
        .filter_map(|c| match c {
            XmlNode::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();

    if el.children.is_empty() {
        writer.write_event(Event::Empty(start))?;
    } else if !has_element_or_comment {
        writer.write_event(Event::Start(start))?;
        writer.write_event(Event::Text(BytesText::new(&text_only)))?;
        writer.write_event(Event::End(BytesEnd::new(&el.name)))?;
    } else {
        writer.write_event(Event::Start(start))?;
        for child in &el.children {
            match child {
                XmlNode::Element(sub) => write_element(writer, sub)?,
                XmlNode::Text(t) => {
                    if !t.trim().is_empty() {
                        writer.write_event(Event::Text(BytesText::new(t)))?;
                    }
                }
                XmlNode::Comment(c) => {
                    writer.write_event(Event::Comment(BytesText::new(c)))?;
                }
            }
        }
        writer.write_event(Event::End(BytesEnd::new(&el.name)))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Path & math helpers
// ---------------------------------------------------------------------------

pub fn norm_path(p: &Path) -> String {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let canonical = fs::canonicalize(&abs).unwrap_or(abs);
    let s = canonical.to_string_lossy().replace('\\', "/");
    // Strip Windows extended-length prefix \\?\ -> //?/
    s.strip_prefix("//?/").unwrap_or(&s).to_string()
}

pub fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

/// Parses an XML `in`/`out`/`length` attribute: all-digit values are treated as MLT integer frames.
pub fn parse_xml_time(raw: &str, fps: f64) -> f64 {
    let s = raw.trim();
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(frames) = s.parse::<f64>() {
            let safe_fps = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
            return (frames / safe_fps).max(0.0);
        }
    }
    parse_time_str(s, fps)
}

// ---------------------------------------------------------------------------
// MltProject high-level API
// ---------------------------------------------------------------------------

pub struct MltProject {
    pub path: PathBuf,
    pub root: XmlElement,
}

impl MltProject {
    pub fn create_new(
        path: PathBuf,
        width: u32,
        height: u32,
        fps_num: u32,
        fps_den: u32,
        colorspace: u32,
        description: Option<String>,
        video_tracks: usize,
        audio_tracks: usize,
    ) -> Self {
        let g = gcd(width, height);
        let dar_num = width / g;
        let dar_den = height / g;
        let fps_f = fps_num as f64 / fps_den.max(1) as f64;
        let desc = description.unwrap_or_else(|| format!("{width}x{height} {fps_f:.3}fps").replace(".000fps", "fps"));
        let root_dir = path.parent().map(norm_path).unwrap_or_default();

        let mut root = XmlElement::with_attrs(
            "mlt",
            vec![
                ("LC_NUMERIC", "C".to_string()),
                ("producer", "main_tractor".to_string()),
                ("version", "7.43.0".to_string()),
                ("root", root_dir),
            ],
        );

        root.push_child(XmlElement::with_attrs(
            "profile",
            vec![
                ("description", desc.clone()),
                ("width", width.to_string()),
                ("height", height.to_string()),
                ("progressive", "1".to_string()),
                ("sample_aspect_num", "1".to_string()),
                ("sample_aspect_den", "1".to_string()),
                ("display_aspect_num", dar_num.to_string()),
                ("display_aspect_den", dar_den.to_string()),
                ("frame_rate_num", fps_num.to_string()),
                ("frame_rate_den", fps_den.to_string()),
                ("colorspace", colorspace.to_string()),
            ],
        ));

        let mut main_bin = XmlElement::with_attrs("playlist", vec![("id", "main_bin".to_string())]);
        main_bin.set_prop("kdenlive:docproperties.decimalPoint", ".");
        main_bin.set_prop("kdenlive:docproperties.documentid", Uuid::new_v4().simple().to_string());
        main_bin.set_prop("kdenlive:docproperties.kdenliveversion", "26.12.0");
        main_bin.set_prop("kdenlive:docproperties.profile", desc);
        main_bin.set_prop("kdenlive:docproperties.version", "1.1");
        main_bin.set_prop("kdenlive:docproperties.guides", "[]");
        main_bin.set_prop("xml_retain", "1");
        root.push_child(main_bin);

        let a_count = audio_tracks.max(1);
        let v_count = video_tracks.max(1);

        // Video tracks first (V1 at index 0 is the opaque base video — avoids opaque black_track bugs in melt 7.43)
        let mut track_defs: Vec<(String, String, bool)> = Vec::new();
        for i in 1..=v_count {
            track_defs.push((format!("track_v{i}"), format!("V{i}"), false));
        }
        for i in 1..=a_count {
            track_defs.push((format!("track_a{i}"), format!("A{i}"), true));
        }

        for (tid, name, is_audio) in &track_defs {
            let mut pl = XmlElement::with_attrs("playlist", vec![("id", tid.clone())]);
            pl.set_prop("kdenlive:track_name", name.clone());
            if *is_audio {
                pl.set_prop("kdenlive:audio_track", "1");
            }
            root.push_child(pl);
        }

        let mut tractor = XmlElement::with_attrs(
            "tractor",
            vec![
                ("id", "main_tractor".to_string()),
                ("in", "0".to_string()),
                ("out", "0".to_string()),
            ],
        );
        tractor.set_prop("kdenlive:projectTractor", "1");

        let first_audio_idx = v_count;
        for (idx, (tid, _, is_audio)) in track_defs.iter().enumerate() {
            let hide = if *is_audio { "video" } else { "audio" };
            tractor.push_child(XmlElement::with_attrs(
                "track",
                vec![("hide", hide.to_string()), ("producer", tid.clone())],
            ));
            if !*is_audio && idx > 0 {
                let mut tr = XmlElement::with_attrs("transition", vec![("id", format!("auto_blend_{idx}"))]);
                tr.set_prop("a_track", "0");
                tr.set_prop("b_track", idx.to_string());
                tr.set_prop("mlt_service", "qtblend");
                tr.set_prop("always_active", "1");
                tr.set_prop("compositing", "0");
                tr.set_prop("distort", "0");
                tr.set_prop("rotate_center", "0");
                tr.set_prop("internal_added", "237");
                tractor.push_child(tr);
            } else if *is_audio && idx > first_audio_idx {
                let mut tr = XmlElement::with_attrs("transition", vec![("id", format!("auto_mix_{idx}"))]);
                tr.set_prop("a_track", first_audio_idx.to_string());
                tr.set_prop("b_track", idx.to_string());
                tr.set_prop("mlt_service", "mix");
                tr.set_prop("always_active", "1");
                tr.set_prop("sum", "1");
                tr.set_prop("internal_added", "237");
                tractor.push_child(tr);
            }
        }

        root.push_child(tractor);
        Self { path, root }
    }

    pub fn load(path: &str) -> AppResult<Self> {
        let p = PathBuf::from(path);
        if !p.is_file() {
            return Err(AppError::not_found(format!("Projeto não encontrado: {}", p.display())));
        }
        let xml = fs::read_to_string(&p)?;
        let root = parse_xml(&xml)?;
        if root.name != "mlt" {
            return Err(AppError::xml(format!("Arquivo não é um projeto MLT/Kdenlive válido (root={})", root.name)));
        }
        Ok(Self { path: p, root })
    }

    pub fn save(&mut self) -> AppResult<f64> {
        let total = self.update_timeline_length();
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let xml = serialize_xml(&self.root)?;
        fs::write(&self.path, xml)?;
        Ok(total)
    }

    pub fn fps(&self) -> f64 {
        let Some(prof) = self.root.find_child("profile") else {
            return 30.0;
        };
        let num: f64 = prof.attr("frame_rate_num").and_then(|s| s.parse().ok()).unwrap_or(30.0);
        let den: f64 = prof.attr("frame_rate_den").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        if den <= 0.0 { 30.0 } else { num / den }
    }

    pub fn width(&self) -> u32 {
        self.root.find_child("profile").and_then(|p| p.attr("width")).and_then(|s| s.parse().ok()).unwrap_or(1920)
    }

    pub fn height(&self) -> u32 {
        self.root.find_child("profile").and_then(|p| p.attr("height")).and_then(|s| s.parse().ok()).unwrap_or(1080)
    }

    pub fn video_duration_seconds(&self) -> f64 {
        let pl_ids: Vec<String> = self
            .root
            .child_elements()
            .filter(|e| {
                e.name == "playlist"
                    && e.attr("id") != Some("main_bin")
                    && e.get_prop("kdenlive:audio_track").as_deref() != Some("1")
            })
            .filter_map(|e| e.attr("id").map(String::from))
            .collect();
        let mut max_dur = 0.0f64;
        for id in pl_ids {
            max_dur = max_dur.max(self.playlist_duration(&id));
        }
        max_dur
    }

    pub fn total_duration_seconds(&self) -> f64 {
        let v_dur = self.video_duration_seconds();
        if v_dur > 0.0 {
            return v_dur;
        }
        let pl_ids: Vec<String> = self
            .root
            .child_elements()
            .filter(|e| e.name == "playlist" && e.attr("id") != Some("main_bin"))
            .filter_map(|e| e.attr("id").map(String::from))
            .collect();
        let mut max_dur = 0.0f64;
        for id in pl_ids {
            max_dur = max_dur.max(self.playlist_duration(&id));
        }
        max_dur
    }

    pub fn track_tractor_index(&self, playlist_id: &str) -> Option<usize> {
        let tr_idx = self.main_tractor_index()?;
        let XmlNode::Element(tr) = self.root.children.get(tr_idx)? else { return None; };
        tr.child_elements()
            .filter(|e| e.name == "track")
            .position(|t| t.attr("producer") == Some(playlist_id))
    }

    pub fn set_track_blend_mode(&mut self, b_playlist_id: &str, a_playlist_id: Option<&str>, compositing: i32) -> AppResult<(usize, usize)> {
        let b_idx = self.track_tractor_index(b_playlist_id)
            .ok_or_else(|| AppError::not_found(format!("Faixa '{b_playlist_id}' não está conectada ao tractor.")))?;
        let a_idx = if let Some(aid) = a_playlist_id {
            self.track_tractor_index(aid)
                .ok_or_else(|| AppError::not_found(format!("Faixa base '{aid}' não está conectada ao tractor.")))?
        } else {
            0
        };
        let tr_idx = self.main_tractor_index().ok_or_else(|| AppError::xml("Tractor principal não encontrado"))?;
        if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) {
            if let Some(existing) = tr.child_elements_mut().find(|e| {
                e.name == "transition"
                    && e.get_prop("mlt_service").as_deref() == Some("qtblend")
                    && e.get_prop("b_track").as_deref() == Some(&b_idx.to_string())
            }) {
                existing.set_prop("a_track", a_idx.to_string());
                existing.set_prop("compositing", compositing.to_string());
                existing.set_prop("always_active", "1");
                return Ok((a_idx, b_idx));
            }
            let mut blend = XmlElement::with_attrs("transition", vec![("id", format!("blend_{b_idx}_{compositing}"))]);
            blend.set_prop("a_track", a_idx.to_string());
            blend.set_prop("b_track", b_idx.to_string());
            blend.set_prop("mlt_service", "qtblend");
            blend.set_prop("always_active", "1");
            blend.set_prop("compositing", compositing.to_string());
            blend.set_prop("distort", "0");
            blend.set_prop("rotate_center", "0");
            tr.push_child(blend);
        }
        Ok((a_idx, b_idx))
    }

    pub fn remove_filter(&mut self, playlist_id: &str, entry_idx: Option<usize>, filter_id: Option<&str>, mlt_service: Option<&str>) -> AppResult<usize> {
        let pl = self.playlist_mut(playlist_id)?;
        let matches_filter = |el: &XmlElement| -> bool {
            if el.name != "filter" {
                return false;
            }
            if let Some(fid) = filter_id {
                if el.attr("id") != Some(fid) {
                    return false;
                }
            }
            if let Some(svc) = mlt_service {
                if el.get_prop("mlt_service").as_deref() != Some(svc) {
                    return false;
                }
            }
            true
        };
        let target_children: &mut Vec<XmlNode> = if let Some(idx) = entry_idx {
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
            })?;
            match pl.children.get_mut(raw_idx) {
                Some(XmlNode::Element(el)) if el.name == "entry" => &mut el.children,
                _ => return Err(AppError::invalid_arg(format!("entry_index {idx} não é um clipe ('entry')."))),
            }
        } else {
            &mut pl.children
        };
        let before = target_children.len();
        target_children.retain(|n| match n {
            XmlNode::Element(el) => !matches_filter(el),
            _ => true,
        });
        Ok(before - target_children.len())
    }

    pub fn producer_ids(&self) -> HashSet<String> {
        self.root
            .child_elements()
            .filter(|e| e.name == "producer" || e.name == "chain")
            .filter_map(|e| e.attr("id").map(String::from))
            .collect()
    }

    pub fn find_producer(&self, id: &str) -> Option<&XmlElement> {
        self.root
            .child_elements()
            .find(|e| (e.name == "producer" || e.name == "chain") && e.attr("id") == Some(id))
    }

    pub fn next_producer_id(&self, prefix: &str) -> String {
        let ids = self.producer_ids();
        let mut idx = 1usize;
        loop {
            let cand = format!("{prefix}{idx}");
            if !ids.contains(&cand) {
                return cand;
            }
            idx += 1;
        }
    }

    pub fn find_producer_by_resource(&self, resource: &str) -> Option<(String, f64)> {
        let fps = self.fps();
        for el in self.root.child_elements() {
            if el.name == "producer" || el.name == "chain" {
                if el.get_prop("resource").as_deref() == Some(resource) {
                    let id = el.attr("id")?.to_string();
                    let out_s = el.attr("out").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                    return Some((id, out_s));
                }
            }
        }
        None
    }

    pub fn insert_producer(&mut self, producer: XmlElement) {
        let mut insert_at = 0usize;
        for (i, node) in self.root.children.iter().enumerate() {
            if let XmlNode::Element(el) = node {
                if matches!(el.name.as_str(), "profile" | "producer" | "chain") {
                    insert_at = i + 1;
                }
            }
        }
        self.root.children.insert(insert_at, XmlNode::Element(producer));
    }

    pub fn append_to_main_bin(&mut self, producer_id: &str, out_tc: &str) {
        if let Some(bin) = self
            .root
            .child_elements_mut()
            .find(|e| e.name == "playlist" && e.attr("id") == Some("main_bin"))
        {
            bin.push_child(XmlElement::with_attrs(
                "entry",
                vec![
                    ("producer", producer_id.to_string()),
                    ("in", "0".to_string()),
                    ("out", out_tc.to_string()),
                ],
            ));
        }
    }

    pub fn resolve_track_id(&self, track: &str) -> AppResult<String> {
        let raw = track.trim();
        let lower = raw.to_lowercase();
        let alias = match raw.to_uppercase().as_str() {
            "A1" => Some("track_a1"),
            "A2" => Some("track_a2"),
            "A3" => Some("track_a3"),
            "V1" => Some("track_v1"),
            "V2" => Some("track_v2"),
            "V3" => Some("track_v3"),
            _ => None,
        };

        for el in self.root.child_elements() {
            if el.name != "playlist" {
                continue;
            }
            let Some(id) = el.attr("id") else { continue; };
            if id == "main_bin" {
                continue;
            }
            if id.eq_ignore_ascii_case(raw) || alias == Some(id) {
                return Ok(id.to_string());
            }
            if let Some(tname) = el.get_prop("kdenlive:track_name") {
                if tname.to_lowercase() == lower {
                    return Ok(id.to_string());
                }
            }
        }

        let avail: Vec<String> = self
            .root
            .child_elements()
            .filter(|e| e.name == "playlist" && e.attr("id") != Some("main_bin"))
            .map(|e| {
                let id = e.attr("id").unwrap_or("");
                let name = e.get_prop("kdenlive:track_name").unwrap_or_default();
                format!("{name} ({id})")
            })
            .collect();
        Err(AppError::not_found(format!(
            "Faixa '{track}' não encontrada. Disponíveis: {}",
            avail.join(", ")
        )))
    }

    pub fn playlist_mut(&mut self, playlist_id: &str) -> AppResult<&mut XmlElement> {
        self.root
            .child_elements_mut()
            .find(|e| e.name == "playlist" && e.attr("id") == Some(playlist_id))
            .ok_or_else(|| AppError::not_found(format!("Playlist '{playlist_id}' não encontrada.")))
    }

    pub fn playlist_duration(&self, playlist_id: &str) -> f64 {
        let fps = self.fps();
        let Some(pl) = self.root.find_child_with_attr("playlist", "id", playlist_id) else {
            return 0.0;
        };
        let mut total = 0.0;
        for child in pl.child_elements() {
            match child.name.as_str() {
                "blank" => {
                    total += child.attr("length").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                }
                "entry" => {
                    let in_s = child.attr("in").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                    let out_s = if let Some(o) = child.attr("out") {
                        parse_xml_time(o, fps)
                    } else if let Some(pid) = child.attr("producer") {
                        self.find_producer(pid)
                            .and_then(|p| p.attr("out"))
                            .map(|s| parse_xml_time(s, fps))
                            .unwrap_or(in_s)
                    } else {
                        in_s
                    };
                    let inclusive_bonus = if child.attr("out").map(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).unwrap_or(false) {
                        1.0 / fps.max(1.0)
                    } else {
                        0.0
                    };
                    total += (out_s - in_s + inclusive_bonus).max(0.0);
                }
                _ => {}
            }
        }
        total
    }

    pub fn main_tractor_index(&self) -> Option<usize> {
        let mut last_tractor = None;
        for (i, n) in self.root.children.iter().enumerate() {
            if let XmlNode::Element(el) = n {
                if el.name == "tractor" {
                    if el.attr("id") == Some("main_tractor")
                        || el.get_prop("kdenlive:projectTractor").as_deref() == Some("1")
                    {
                        return Some(i);
                    }
                    last_tractor = Some(i);
                }
            }
        }
        last_tractor
    }

    pub fn update_timeline_length(&mut self) -> f64 {
        let fps = self.fps();
        let max_dur = self.total_duration_seconds();
        let total_frames = seconds_to_frames(max_dur, fps);
        let out_frame = total_frames.saturating_sub(1);
        let black_tc = seconds_to_tc(max_dur.max(0.04));

        if let Some(tr_idx) = self.main_tractor_index() {
            if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) {
                tr.set_attr("in", "0");
                tr.set_attr("out", out_frame.to_string());
            }
        }
        if let Some(black) = self
            .root
            .child_elements_mut()
            .find(|e| e.name == "producer" && e.attr("id") == Some("black_track"))
        {
            black.set_attr("in", "00:00:00.000");
            black.set_attr("out", black_tc);
        }
        max_dur
    }

    pub fn add_track(&mut self, name: &str, is_audio: bool) -> AppResult<(String, usize)> {
        let slug: String = name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let mut tid = format!("track_{slug}");
        let existing_ids: HashSet<String> = self
            .root
            .child_elements()
            .filter(|e| e.name == "playlist")
            .filter_map(|e| e.attr("id").map(String::from))
            .collect();
        if existing_ids.contains(&tid) {
            let mut n = 2usize;
            while existing_ids.contains(&format!("{tid}_{n}")) {
                n += 1;
            }
            tid = format!("{tid}_{n}");
        }

        let mut pl = XmlElement::with_attrs("playlist", vec![("id", tid.clone())]);
        pl.set_prop("kdenlive:track_name", name.to_string());
        if is_audio {
            pl.set_prop("kdenlive:audio_track", "1");
        }

        let tr_idx = self.main_tractor_index().ok_or_else(|| AppError::xml("Tractor principal não encontrado"))?;
        self.root.children.insert(tr_idx, XmlNode::Element(pl));

        // Update tractor index (shifted by +1 after insert)
        let new_tr_idx = tr_idx + 1;
        let b_track_idx = if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(new_tr_idx) {
            let track_count = tr.child_elements().filter(|e| e.name == "track").count();
            let hide = if is_audio { "video" } else { "audio" };
            let insert_track_at = tr
                .children
                .iter()
                .position(|n| matches!(n, XmlNode::Element(e) if e.name == "transition"))
                .unwrap_or(tr.children.len());
            tr.children.insert(
                insert_track_at,
                XmlNode::Element(XmlElement::with_attrs(
                    "track",
                    vec![("hide", hide.to_string()), ("producer", tid.clone())],
                )),
            );
            if is_audio {
                let first_audio = tr.child_elements().filter(|e| e.name == "track").position(|t| t.attr("hide") == Some("video")).unwrap_or(track_count);
                if first_audio != track_count {
                    let mut auto_tr = XmlElement::with_attrs("transition", vec![("id", format!("auto_mix_{track_count}"))]);
                    auto_tr.set_prop("a_track", first_audio.to_string());
                    auto_tr.set_prop("b_track", track_count.to_string());
                    auto_tr.set_prop("mlt_service", "mix");
                    auto_tr.set_prop("always_active", "1");
                    auto_tr.set_prop("sum", "1");
                    auto_tr.set_prop("internal_added", "237");
                    tr.push_child(auto_tr);
                }
            } else if track_count > 0 {
                let mut auto_tr = XmlElement::with_attrs("transition", vec![("id", format!("auto_blend_{track_count}"))]);
                auto_tr.set_prop("a_track", "0");
                auto_tr.set_prop("b_track", track_count.to_string());
                auto_tr.set_prop("mlt_service", "qtblend");
                auto_tr.set_prop("always_active", "1");
                auto_tr.set_prop("compositing", "0");
                auto_tr.set_prop("distort", "0");
                auto_tr.set_prop("rotate_center", "0");
                auto_tr.set_prop("internal_added", "237");
                tr.push_child(auto_tr);
            }
            track_count
        } else {
            return Err(AppError::xml("Falha ao atualizar tractor"));
        };

        Ok((tid, b_track_idx))
    }

    pub fn add_marker(&mut self, time_s: f64, comment: &str, category_type: i32) -> AppResult<Value> {
        let fps = self.fps();
        let frame = (time_s * fps).round() as u64;
        let bin = self
            .root
            .child_elements_mut()
            .find(|e| e.name == "playlist" && e.attr("id") == Some("main_bin"))
            .ok_or_else(|| AppError::xml("Playlist main_bin não encontrada"))?;

        let existing = bin.get_prop("kdenlive:docproperties.guides").unwrap_or_else(|| "[]".to_string());
        let mut guides: Vec<Value> = serde_json::from_str(&existing).unwrap_or_default();
        let marker = json!({
            "comment": comment,
            "pos": frame,
            "type": category_type,
        });
        guides.push(marker.clone());
        guides.sort_by_key(|g| g.get("pos").and_then(Value::as_u64).unwrap_or(0));
        bin.set_prop("kdenlive:docproperties.guides", serde_json::to_string(&guides)?);
        Ok(marker)
    }

    pub fn inspect_json(&self) -> Value {
        let fps = self.fps();
        let profile = self.root.find_child("profile").map(|p| {
            let mut m = serde_json::Map::new();
            for (k, v) in &p.attrs {
                m.insert(k.clone(), Value::String(v.clone()));
            }
            Value::Object(m)
        }).unwrap_or(json!({}));

        let mut media_bin = Vec::new();
        let mut missing_media = Vec::new();
        for el in self.root.child_elements() {
            if el.name == "producer" || el.name == "chain" {
                let id = el.attr("id").unwrap_or("").to_string();
                if id == "black_track" {
                    continue;
                }
                let resource = el.get_prop("resource").unwrap_or_default();
                let service = el.get_prop("mlt_service").unwrap_or_default();
                let is_file = !resource.is_empty()
                    && service != "qtext"
                    && service != "color"
                    && !resource.starts_with("timewarp:");
                let exists = if is_file { Path::new(&resource).is_file() } else { true };
                if is_file && !exists {
                    missing_media.push(json!({ "id": id, "resource": resource }));
                }
                media_bin.push(json!({
                    "id": id,
                    "tag": el.name,
                    "name": el.get_prop("kdenlive:clipname").unwrap_or_default(),
                    "resource": resource,
                    "mlt_service": service,
                    "in": el.attr("in"),
                    "out": el.attr("out"),
                    "exists_on_disk": exists,
                }));
            }
        }

        let mut tracks = Vec::new();
        let mut max_dur = 0.0f64;
        for pl in self.root.child_elements() {
            if pl.name != "playlist" {
                continue;
            }
            let pl_id = pl.attr("id").unwrap_or("").to_string();
            if pl_id == "main_bin" {
                continue;
            }
            let mut entries = Vec::new();
            let mut cursor = 0.0f64;
            let mut item_idx = 0usize;
            for child in pl.child_elements() {
                match child.name.as_str() {
                    "blank" => {
                        let len_str = child.attr("length").unwrap_or("0");
                        let len_s = parse_xml_time(len_str, fps);
                        entries.push(json!({
                            "index": item_idx,
                            "type": "blank",
                            "start_s": (cursor * 1000.0).round() / 1000.0,
                            "duration_s": (len_s * 1000.0).round() / 1000.0,
                            "length": len_str,
                        }));
                        cursor += len_s;
                        item_idx += 1;
                    }
                    "entry" => {
                        let prod_id = child.attr("producer").unwrap_or("").to_string();
                        let prod = self.find_producer(&prod_id);
                        let in_s = child.attr("in").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                        let out_s = child
                            .attr("out")
                            .map(|s| parse_xml_time(s, fps))
                            .or_else(|| prod.and_then(|p| p.attr("out")).map(|s| parse_xml_time(s, fps)))
                            .unwrap_or(in_s);
                        let is_int_out = child.attr("out").map(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).unwrap_or(false);
                        let dur_s = (out_s - in_s + if is_int_out { 1.0 / fps.max(1.0) } else { 0.0 }).max(0.0);
                        let filters: Vec<String> = child
                            .child_elements()
                            .filter(|e| e.name == "filter")
                            .filter_map(|e| e.get_prop("mlt_service"))
                            .collect();
                        let filter_details: Vec<Value> = child
                            .child_elements()
                            .filter(|e| e.name == "filter")
                            .map(|e| json!({
                                "id": e.attr("id"),
                                "service": e.get_prop("mlt_service"),
                                "in": e.attr("in"),
                                "out": e.attr("out"),
                            }))
                            .collect();
                        entries.push(json!({
                            "index": item_idx,
                            "type": "entry",
                            "producer": prod_id,
                            "resource": prod.and_then(|p| p.get_prop("resource")).unwrap_or_default(),
                            "start_s": (cursor * 1000.0).round() / 1000.0,
                            "end_s": ((cursor + dur_s) * 1000.0).round() / 1000.0,
                            "in_s": (in_s * 1000.0).round() / 1000.0,
                            "out_s": (out_s * 1000.0).round() / 1000.0,
                            "duration_s": (dur_s * 1000.0).round() / 1000.0,
                            "filters": filters,
                            "filter_details": filter_details,
                        }));
                        cursor += dur_s;
                        item_idx += 1;
                    }
                    _ => {}
                }
            }
            let track_filters: Vec<String> = pl
                .child_elements()
                .filter(|e| e.name == "filter")
                .filter_map(|e| e.get_prop("mlt_service"))
                .collect();
            let track_filter_details: Vec<Value> = pl
                .child_elements()
                .filter(|e| e.name == "filter")
                .map(|e| json!({
                    "id": e.attr("id"),
                    "service": e.get_prop("mlt_service"),
                    "in": e.attr("in"),
                    "out": e.attr("out"),
                }))
                .collect();
            max_dur = max_dur.max(cursor);
            tracks.push(json!({
                "id": pl_id,
                "name": pl.get_prop("kdenlive:track_name").unwrap_or_else(|| pl_id.clone()),
                "is_audio": pl.get_prop("kdenlive:audio_track").as_deref() == Some("1"),
                "duration_s": (cursor * 1000.0).round() / 1000.0,
                "filters": track_filters,
                "filter_details": track_filter_details,
                "entries": entries,
            }));
        }

        let mut custom_transitions = Vec::new();
        let mut track_order = Vec::new();
        if let Some(tr_idx) = self.main_tractor_index() {
            if let Some(XmlNode::Element(tr)) = self.root.children.get(tr_idx) {
                for (i, t) in tr.child_elements().filter(|e| e.name == "track").enumerate() {
                    track_order.push(json!({
                        "tractor_index": i,
                        "producer": t.attr("producer"),
                        "hide": t.attr("hide"),
                    }));
                }
                for t in tr.child_elements().filter(|e| e.name == "transition") {
                    if t.get_prop("internal_added").as_deref() == Some("237") {
                        continue;
                    }
                    custom_transitions.push(json!({
                        "id": t.attr("id"),
                        "service": t.get_prop("mlt_service"),
                        "a_track": t.get_prop("a_track"),
                        "b_track": t.get_prop("b_track"),
                        "in": t.attr("in"),
                        "out": t.attr("out"),
                    }));
                }
            }
        }

        let guides: Value = self
            .root
            .find_child_with_attr("playlist", "id", "main_bin")
            .and_then(|b| b.get_prop("kdenlive:docproperties.guides"))
            .and_then(|g| serde_json::from_str(&g).ok())
            .unwrap_or(json!([]));

        json!({
            "project_path": norm_path(&self.path),
            "fps": (fps * 10000.0).round() / 10000.0,
            "total_duration_s": (max_dur * 1000.0).round() / 1000.0,
            "total_duration_tc": seconds_to_tc(max_dur),
            "profile": profile,
            "media_bin": media_bin,
            "missing_media": missing_media,
            "tracks": tracks,
            "tractor_track_order": track_order,
            "custom_transitions": custom_transitions,
            "markers": guides,
        })
    }
}

// ---------------------------------------------------------------------------
// Native SRT subtitle parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct SubtitleCue {
    pub index: usize,
    pub start_s: f64,
    pub end_s: f64,
    pub text: String,
}

pub fn parse_srt(content: &str) -> Vec<SubtitleCue> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();
    let mut idx = 1usize;

    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
        if lines.len() < 2 {
            continue;
        }
        let arrow_pos = lines.iter().position(|l| l.contains("-->"));
        let Some(ap) = arrow_pos else { continue; };
        let time_line = lines[ap];
        let mut parts = time_line.split("-->");
        let (Some(start_raw), Some(end_raw)) = (parts.next(), parts.next()) else { continue; };
        let (Some(start_s), Some(end_s)) = (parse_srt_tc(start_raw), parse_srt_tc(end_raw.split_whitespace().next().unwrap_or(end_raw))) else {
            continue;
        };
        if end_s <= start_s {
            continue;
        }
        let text = lines[ap + 1..].join("\n").trim().to_string();
        if text.is_empty() {
            continue;
        }
        cues.push(SubtitleCue {
            index: idx,
            start_s,
            end_s,
            text,
        });
        idx += 1;
    }

    cues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_parser_works() {
        let sample = "1\n00:00:01,000 --> 00:00:03,500\nOla mundo!\n\n2\n00:00:04,000 --> 00:00:06,250\nSegunda linha\ncom quebra\n";
        let cues = parse_srt(sample);
        assert_eq!(cues.len(), 2);
        assert!((cues[0].start_s - 1.0).abs() < 1e-6);
        assert!((cues[0].end_s - 3.5).abs() < 1e-6);
        assert_eq!(cues[1].text, "Segunda linha\ncom quebra");
    }

    #[test]
    fn project_xml_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("kdenlive_rs_unit_{}.kdenlive", Uuid::new_v4().simple()));
        let mut proj = MltProject::create_new(tmp.clone(), 1920, 1080, 30, 1, 709, None, 2, 2);
        let total = proj.save().unwrap();
        assert_eq!(total, 0.0);
        let loaded = MltProject::load(&tmp.to_string_lossy()).unwrap();
        assert_eq!(loaded.fps(), 30.0);
        let _ = fs::remove_file(tmp);
    }
}
