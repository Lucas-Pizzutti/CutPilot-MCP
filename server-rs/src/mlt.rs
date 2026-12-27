use crate::error::{AppError, AppResult};
use crate::timecode::{
    frames_to_seconds, is_int_frame_str, parse_srt_tc, parse_time_str, parse_xml_frame,
    parse_xml_out_exclusive_s, seconds_to_frames, seconds_to_tc,
};
use quick_xml::events::{BytesCData, BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const MAX_HISTORY_SNAPSHOTS: usize = 20;
static SNAPSHOT_SEQ: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// Minimal lossless XML DOM preserving element order, attributes & text
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum XmlNode {
    Element(XmlElement),
    Text(String),
    CData(String),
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

    pub fn remove_attr(&mut self, key: &str) {
        self.attrs.retain(|(k, _)| k != key);
    }

    pub fn text_content(&self) -> String {
        let mut s = String::new();
        for c in &self.children {
            match c {
                XmlNode::Text(t) | XmlNode::CData(t) => s.push_str(t),
                _ => {}
            }
        }
        s
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.children.retain(|n| !matches!(n, XmlNode::Text(_) | XmlNode::CData(_)));
        self.children.push(XmlNode::Text(text.into()));
    }

    pub fn set_cdata(&mut self, cdata: impl Into<String>) {
        self.children.retain(|n| !matches!(n, XmlNode::Text(_) | XmlNode::CData(_)));
        self.children.push(XmlNode::CData(cdata.into()));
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

    pub fn set_prop_cdata(&mut self, prop_name: impl Into<String>, cdata: impl Into<String>) {
        let pname = prop_name.into();
        let val = cdata.into();
        if let Some(existing) = self
            .child_elements_mut()
            .find(|e| e.name == "property" && e.attr("name") == Some(pname.as_str()))
        {
            existing.set_cdata(val);
            return;
        }
        let mut prop = XmlElement::with_attrs("property", vec![("name", pname)]);
        prop.set_cdata(val);
        let insert_idx = self.children.iter().position(|n| {
            matches!(n, XmlNode::Element(e) if matches!(e.name.as_str(), "entry" | "blank" | "track" | "transition" | "filter"))
        });
        if let Some(idx) = insert_idx {
            self.children.insert(idx, XmlNode::Element(prop));
        } else {
            self.children.push(XmlNode::Element(prop));
        }
    }

    pub fn remove_prop(&mut self, prop_name: &str) -> bool {
        let before = self.children.len();
        self.children.retain(|n| {
            !matches!(n, XmlNode::Element(e) if e.name == "property" && e.attr("name") == Some(prop_name))
        });
        self.children.len() < before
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
                let mut finished = stack.pop().ok_or_else(|| AppError::xml("Tag de fechamento inesperada"))?;
                if finished.name == "property"
                    && finished.children.iter().any(|n| matches!(n, XmlNode::CData(_)))
                {
                    finished
                        .children
                        .retain(|n| !matches!(n, XmlNode::Text(t) if t.trim().is_empty()));
                }
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Element(finished));
                } else {
                    root = Some(finished);
                }
            }
            Event::Text(t) => {
                let text = t.unescape()?.into_owned();
                if let Some(parent) = stack.last_mut() {
                    if !text.trim().is_empty() || parent.name == "property" {
                        parent.children.push(XmlNode::Text(text));
                    }
                }
            }
            Event::CData(c) => {
                let text = String::from_utf8_lossy(c.as_ref()).into_owned();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::CData(text));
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

pub fn serialize_xml_fragment(root: &XmlElement) -> AppResult<String> {
    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 1);
    write_element(&mut writer, root)?;
    let bytes = writer.into_inner().into_inner();
    String::from_utf8(bytes).map_err(|e| AppError::xml(e.to_string()))
}

fn write_safe_cdata(writer: &mut Writer<Cursor<Vec<u8>>>, raw: &str) -> AppResult<()> {
    // Split any literal `]]>` sequence across adjacent CDATA sections so XML stays strictly well-formed.
    let mut rest = raw;
    while let Some(pos) = rest.find("]]>") {
        let prefix = &rest[..pos + 2];
        writer.write_event(Event::CData(BytesCData::new(prefix)))?;
        rest = &rest[pos + 2..];
    }
    writer.write_event(Event::CData(BytesCData::new(rest)))?;
    Ok(())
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
    let has_cdata = el.children.iter().any(|c| matches!(c, XmlNode::CData(_)));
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
    } else if !has_element_or_comment && !has_cdata {
        writer.write_event(Event::Start(start))?;
        writer.write_event(Event::Text(BytesText::new(&text_only)))?;
        writer.write_event(Event::End(BytesEnd::new(&el.name)))?;
    } else if !has_element_or_comment && has_cdata {
        writer.write_event(Event::Start(start))?;
        for child in &el.children {
            match child {
                XmlNode::CData(c) => write_safe_cdata(writer, c.as_str())?,
                XmlNode::Text(t) if !t.is_empty() => {
                    writer.write_event(Event::Text(BytesText::new(t)))?;
                }
                _ => {}
            }
        }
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
                XmlNode::CData(c) => {
                    write_safe_cdata(writer, c.as_str())?;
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

fn normalize_lexical_path(p: &Path) -> String {
    let mut stack: Vec<String> = Vec::new();
    let mut prefix_str = String::new();
    let mut has_root = false;
    for comp in p.components() {
        match comp {
            Component::Prefix(pre) => {
                prefix_str = pre.as_os_str().to_string_lossy().replace('\\', "/");
            }
            Component::RootDir => {
                has_root = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if let Some(last) = stack.last() {
                    if last != ".." {
                        stack.pop();
                    } else if !has_root {
                        stack.push("..".to_string());
                    }
                } else if !has_root {
                    stack.push("..".to_string());
                }
            }
            Component::Normal(s) => {
                stack.push(s.to_string_lossy().into_owned());
            }
        }
    }
    let mut out = String::new();
    if !prefix_str.is_empty() {
        out.push_str(&prefix_str);
    }
    if has_root {
        out.push('/');
    }
    out.push_str(&stack.join("/"));
    let clean = out.replace('\\', "/");
    clean.strip_prefix("//?/").unwrap_or(&clean).to_string()
}

fn canonical_resource_key(s: &str) -> String {
    let replaced = s.trim().replace('\\', "/");
    let stripped = replaced.strip_prefix("//?/").unwrap_or(&replaced);
    #[cfg(windows)]
    {
        stripped.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped.to_string()
    }
}

pub fn is_generative_service(service: &str) -> bool {
    let s = service.trim().to_lowercase();
    matches!(
        s.as_str(),
        "tone" | "noise" | "count" | "colour" | "color" | "qtext" | "kdenlivetitle"
    ) || s.starts_with("frei0r.")
}

#[derive(Debug, Clone)]
struct SnapshotEntry {
    id: String,
    path: PathBuf,
    size_bytes: u64,
    timestamp_ms: u64,
    seq: u64,
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_snapshot_meta(path: &Path) -> Option<SnapshotEntry> {
    if !path.is_file() {
        return None;
    }
    let ext = path.extension().and_then(|e| e.to_str())?;
    if !ext.eq_ignore_ascii_case("kdenlive") {
        return None;
    }
    let id = path.file_stem()?.to_str()?.to_string();
    let meta = fs::metadata(path).ok()?;
    let size_bytes = meta.len();
    let (timestamp_ms, seq) = if let Some((ts_s, seq_s)) = id.split_once('_') {
        let ts = ts_s.parse::<u64>().unwrap_or(0);
        let sq = seq_s.parse::<u64>().unwrap_or(0);
        (ts, sq)
    } else {
        let ts = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        (ts, 0)
    };
    Some(SnapshotEntry {
        id,
        path: path.to_path_buf(),
        size_bytes,
        timestamp_ms,
        seq,
    })
}

fn collect_snapshots_sorted(hdir: &Path) -> Vec<SnapshotEntry> {
    let Ok(rd) = fs::read_dir(hdir) else {
        return Vec::new();
    };
    let mut list: Vec<SnapshotEntry> = rd
        .flatten()
        .filter_map(|e| parse_snapshot_meta(&e.path()))
        .collect();
    list.sort_by(|a, b| {
        b.timestamp_ms
            .cmp(&a.timestamp_ms)
            .then_with(|| b.seq.cmp(&a.seq))
            .then_with(|| b.id.cmp(&a.id))
    });
    list
}

pub(crate) fn atomic_write_bytes(dest: &Path, bytes: &[u8]) -> AppResult<()> {
    let parent_dir = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);
    if let Some(ref parent) = parent_dir {
        fs::create_dir_all(parent)?;
    }
    let fname = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project.kdenlive");
    let tmp_name = format!(".{fname}.{}.tmp", Uuid::new_v4().simple());
    let tmp_path = match parent_dir {
        Some(ref dir) => dir.join(&tmp_name),
        None => PathBuf::from(&tmp_name),
    };
    fs::write(&tmp_path, bytes)?;
    if let Err(first_err) = fs::rename(&tmp_path, dest) {
        // Brief retry for Windows antivirus / file watcher transient lock
        std::thread::sleep(std::time::Duration::from_millis(30));
        if let Err(_second_err) = fs::rename(&tmp_path, dest) {
            let _ = fs::remove_file(&tmp_path);
            return Err(AppError::io(format!(
                "Falha ao salvar projeto de forma atômica em {}: {first_err}",
                dest.display()
            )));
        }
    }
    Ok(())
}

fn format_youtube_ts(seconds: f64, use_hours: bool) -> String {
    let total_s = seconds.max(0.0).round() as u64;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    if use_hours || h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn escape_ffmetadata_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '=' | ';' | '#' => {
                out.push('\\');
                out.push(ch);
            }
            '\r' | '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    out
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

/// Splits an MLT timewarp resource prefix (`"0.5500:C:/clip.mp4"` or legacy `"timewarp:2.0:C:/clip.mp4"`).
/// Windows drive letters (`"C:/..."`) never parse as `f64`, so normal paths return `(None, trimmed)`.
pub(crate) fn split_timewarp_resource(raw: &str) -> (Option<String>, &str) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("timewarp:") {
        if let Some((speed, path)) = rest.split_once(':') {
            return (Some(format!("timewarp:{speed}:")), path);
        }
    }
    if let Some((speed, path)) = trimmed.split_once(':') {
        if !speed.is_empty() && !path.is_empty() {
            if let Ok(val) = speed.parse::<f64>() {
                if val.is_finite() && val != 0.0 {
                    return (Some(format!("{speed}:")), path);
                }
            }
        }
    }
    (None, trimmed)
}

impl MltProject {
    #[allow(clippy::too_many_arguments)]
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

    pub fn history_dir(project_path: &Path) -> PathBuf {
        let stem = project_path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("project");
        let dir_name = format!(".{stem}.kdenlive.history");
        match project_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(parent) => parent.join(dir_name),
            None => PathBuf::from(dir_name),
        }
    }

    fn create_auto_snapshot(&self) {
        if !self.path.is_file() {
            return;
        }
        let hdir = Self::history_dir(&self.path);
        if fs::create_dir_all(&hdir).is_err() {
            return;
        }
        let ts = now_unix_ms();
        let seq = SNAPSHOT_SEQ.fetch_add(1, Ordering::Relaxed);
        let snap_path = hdir.join(format!("{ts:013}_{seq:06}.kdenlive"));
        if fs::copy(&self.path, &snap_path).is_err() {
            return;
        }
        let snaps = collect_snapshots_sorted(&hdir);
        for old in snaps.iter().skip(MAX_HISTORY_SNAPSHOTS) {
            let _ = fs::remove_file(&old.path);
        }
    }

    pub fn list_snapshots(project_path: &str) -> AppResult<Vec<Value>> {
        let p = Path::new(project_path);
        let hdir = Self::history_dir(p);
        if !hdir.is_dir() {
            if !p.is_file() {
                return Err(AppError::not_found(format!(
                    "Projeto não encontrado: {}",
                    p.display()
                ))
                .with_hint("Verifique o caminho informado em project_path."));
            }
            return Ok(Vec::new());
        }
        let snaps = collect_snapshots_sorted(&hdir);
        Ok(snaps
            .into_iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "path": norm_path(&s.path),
                    "size_bytes": s.size_bytes,
                    "timestamp_ms": s.timestamp_ms,
                })
            })
            .collect())
    }

    pub fn list_redo_snapshots(project_path: &str) -> Vec<Value> {
        let redo_dir = Self::history_dir(Path::new(project_path)).join(".redo");
        if !redo_dir.is_dir() {
            return Vec::new();
        }
        collect_snapshots_sorted(&redo_dir)
            .into_iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "path": norm_path(&s.path),
                    "size_bytes": s.size_bytes,
                    "timestamp_ms": s.timestamp_ms,
                })
            })
            .collect()
    }

    pub fn file_mtime_ms(project_path: &Path) -> Option<u128> {
        fs::metadata(project_path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
    }

    pub fn detect_gui_locks(project_path: &Path) -> Vec<String> {
        let mut locks = Vec::new();
        let Some(fname) = project_path.file_name().and_then(|n| n.to_str()) else {
            return locks;
        };
        let parent = project_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let candidates = [
            parent.join(format!("{fname}.lock")),
            parent.join(format!(".{fname}.lock")),
            parent.join(format!(".~lock.{fname}#")),
            parent.join(format!("{fname}~")),
        ];
        for cand in candidates {
            if cand.exists() {
                locks.push(norm_path(&cand));
            }
        }
        locks
    }

    pub fn redo_snapshot(
        project_path: &str,
        snapshot_id: Option<&str>,
        steps_forward: usize,
    ) -> AppResult<Value> {
        let proj_path = Path::new(project_path);
        let hdir = Self::history_dir(proj_path);
        let redo_dir = hdir.join(".redo");
        let snaps = collect_snapshots_sorted(&redo_dir);
        if snaps.is_empty() {
            return Err(AppError::not_found(format!(
                "Nenhum backup de redo disponível para '{}'.",
                proj_path.display()
            ))
            .with_hint("Execute kdenlive_undo antes ou consulte kdenlive_list_snapshots."));
        }

        let target_idx = if let Some(req_id) = snapshot_id.map(str::trim).filter(|s| !s.is_empty()) {
            let clean_id = req_id.strip_suffix(".kdenlive").unwrap_or(req_id);
            snaps
                .iter()
                .position(|s| s.id == clean_id)
                .ok_or_else(|| {
                    AppError::not_found(format!("Backup de redo '{req_id}' não encontrado."))
                        .with_hint("Use kdenlive_list_snapshots para listar os redo_snapshots disponíveis.")
                })?
        } else {
            let steps = steps_forward.max(1);
            let idx = steps - 1;
            if idx >= snaps.len() {
                return Err(AppError::invalid_arg(format!(
                    "steps={steps} excede os {} backup(s) de redo disponíveis.",
                    snaps.len()
                ))
                .with_hint("Informe um valor menor para steps ou consulte kdenlive_list_snapshots."));
            }
            idx
        };

        let target = snaps[target_idx].clone();
        let redo_bytes = fs::read(&target.path)?;

        // Push current state back onto the undo stack so redo itself can be undone
        let mut undo_backup_path: Option<String> = None;
        if proj_path.is_file() && fs::create_dir_all(&hdir).is_ok() {
            let ts = now_unix_ms();
            let seq = SNAPSHOT_SEQ.fetch_add(1, Ordering::Relaxed);
            let undo_file = hdir.join(format!("{ts:013}_{seq:06}.kdenlive"));
            if fs::copy(proj_path, &undo_file).is_ok() {
                undo_backup_path = Some(norm_path(&undo_file));
                let undo_snaps = collect_snapshots_sorted(&hdir);
                for old in undo_snaps.iter().skip(MAX_HISTORY_SNAPSHOTS) {
                    let _ = fs::remove_file(&old.path);
                }
            }
        }

        atomic_write_bytes(proj_path, &redo_bytes)?;

        for consumed in &snaps[..=target_idx] {
            let _ = fs::remove_file(&consumed.path);
        }
        let remaining = snaps.len().saturating_sub(target_idx + 1);

        Ok(json!({
            "status": "redone",
            "project_path": norm_path(proj_path),
            "restored_redo_id": target.id,
            "restored_timestamp_ms": target.timestamp_ms,
            "steps_redone": target_idx + 1,
            "remaining_redo_snapshots": remaining,
            "undo_backup_path": undo_backup_path,
        }))
    }

    pub fn restore_snapshot(
        project_path: &str,
        snapshot_id: Option<&str>,
        steps_back: usize,
    ) -> AppResult<Value> {
        let proj_path = Path::new(project_path);
        let hdir = Self::history_dir(proj_path);
        let snaps = collect_snapshots_sorted(&hdir);
        if snaps.is_empty() {
            return Err(AppError::not_found(format!(
                "Nenhum snapshot de histórico disponível para '{}'.",
                proj_path.display()
            ))
            .with_hint("Snapshots automáticos são criados antes de cada salvamento sobre um projeto existente."));
        }

        let target_idx = if let Some(req_id) = snapshot_id.map(str::trim).filter(|s| !s.is_empty()) {
            let clean_id = req_id.strip_suffix(".kdenlive").unwrap_or(req_id);
            snaps
                .iter()
                .position(|s| s.id == clean_id)
                .ok_or_else(|| {
                    AppError::not_found(format!("Snapshot '{req_id}' não encontrado no histórico."))
                        .with_hint("Use kdenlive_list_snapshots para listar os IDs disponíveis.")
                })?
        } else {
            let steps = steps_back.max(1);
            let idx = steps - 1;
            if idx >= snaps.len() {
                return Err(AppError::invalid_arg(format!(
                    "steps={steps} excede os {} snapshot(s) disponíveis no histórico.",
                    snaps.len()
                ))
                .with_hint("Informe um valor menor para steps ou consulte kdenlive_list_snapshots."));
            }
            idx
        };

        let target = snaps[target_idx].clone();
        let snap_bytes = fs::read(&target.path)?;

        // Save current state as a redo backup in .redo subdirectory (outside undo stack)
        let mut redo_backup_path: Option<String> = None;
        if proj_path.is_file() {
            let redo_dir = hdir.join(".redo");
            if fs::create_dir_all(&redo_dir).is_ok() {
                let ts = now_unix_ms();
                let seq = SNAPSHOT_SEQ.fetch_add(1, Ordering::Relaxed);
                let redo_file = redo_dir.join(format!("{ts:013}_{seq:06}.kdenlive"));
                if fs::copy(proj_path, &redo_file).is_ok() {
                    redo_backup_path = Some(norm_path(&redo_file));
                    let redo_snaps = collect_snapshots_sorted(&redo_dir);
                    for old in redo_snaps.iter().skip(MAX_HISTORY_SNAPSHOTS) {
                        let _ = fs::remove_file(&old.path);
                    }
                }
            }
        }

        // Atomically overwrite project_path with the restored snapshot
        atomic_write_bytes(proj_path, &snap_bytes)?;

        // Consume restored snapshot and any newer snapshots so repeated undo walks backwards
        for consumed in &snaps[..=target_idx] {
            let _ = fs::remove_file(&consumed.path);
        }
        let remaining = snaps.len().saturating_sub(target_idx + 1);

        Ok(json!({
            "status": "restored",
            "project_path": norm_path(proj_path),
            "restored_snapshot_id": target.id,
            "restored_timestamp_ms": target.timestamp_ms,
            "steps_reverted": target_idx + 1,
            "remaining_snapshots": remaining,
            "redo_backup_path": redo_backup_path,
        }))
    }

    pub fn resolve_resource_path(&self, raw_resource: &str) -> String {
        let (_, stripped) = split_timewarp_resource(raw_resource);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let raw_p = Path::new(trimmed);
        if raw_p.is_absolute() {
            return if raw_p.exists() {
                norm_path(raw_p)
            } else {
                normalize_lexical_path(raw_p)
            };
        }

        let proj_parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);

        let mlt_root_dir = self
            .root
            .attr("root")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|r| {
                let rp = PathBuf::from(r);
                if rp.is_absolute() {
                    rp
                } else if let Some(ref parent) = proj_parent {
                    parent.join(rp)
                } else {
                    rp
                }
            });

        if let Some(ref root_dir) = mlt_root_dir {
            let cand = root_dir.join(trimmed);
            if cand.exists() {
                return norm_path(&cand);
            }
        }
        if let Some(ref parent) = proj_parent {
            let cand = parent.join(trimmed);
            if cand.exists() {
                return norm_path(&cand);
            }
        }

        if let Some(root_dir) = mlt_root_dir {
            normalize_lexical_path(&root_dir.join(trimmed))
        } else if let Some(parent) = proj_parent {
            normalize_lexical_path(&parent.join(trimmed))
        } else {
            normalize_lexical_path(raw_p)
        }
    }

    pub fn save(&mut self) -> AppResult<f64> {
        let total = self.update_timeline_length();
        // Save automatic undo snapshot before overwriting an existing file (gracefully ignoring errors)
        self.create_auto_snapshot();
        let xml = serialize_xml(&self.root)?;
        atomic_write_bytes(&self.path, xml.as_bytes())?;
        Ok(total)
    }

    /// Exact duration of a producer in seconds, honoring MLT `length` property or inclusive `out` frame.
    pub fn producer_duration_seconds(&self, prod: &XmlElement) -> f64 {
        let fps = self.fps();
        if let Some(len_prop) = prod.get_prop("length") {
            let trimmed = len_prop.trim();
            if is_int_frame_str(trimmed) {
                if let Ok(frames) = trimmed.parse::<u64>() {
                    if frames > 0 {
                        return frames_to_seconds(frames, fps);
                    }
                }
            } else if !trimmed.is_empty() {
                let s = parse_time_str(trimmed, fps);
                if s > 0.0 {
                    return s;
                }
            }
        }
        if let Some(out_attr) = prod.attr("out") {
            return parse_xml_out_exclusive_s(out_attr, fps);
        }
        0.0
    }

    /// Returns `(in_frame, out_frame_inclusive)` for a playlist `<entry>` element.
    pub fn entry_frame_range(&self, entry: &XmlElement) -> (u64, u64) {
        let fps = self.fps();
        let in_f = entry
            .attr("in")
            .map(|s| parse_xml_frame(s, fps))
            .unwrap_or(0);
        let out_f = if let Some(out_attr) = entry.attr("out") {
            if is_int_frame_str(out_attr) {
                parse_xml_frame(out_attr, fps)
            } else {
                seconds_to_frames(parse_time_str(out_attr, fps), fps)
                    .saturating_sub(1)
                    .max(in_f)
            }
        } else if let Some(pid) = entry.attr("producer") {
            if let Some(prod) = self.find_producer(pid) {
                let dur_f = seconds_to_frames(self.producer_duration_seconds(prod), fps);
                dur_f.saturating_sub(1).max(in_f)
            } else {
                in_f
            }
        } else {
            in_f
        };
        (in_f, out_f.max(in_f))
    }

    /// Clears all `<entry>` and `<blank>` items from a playlist, preserving track properties and filters.
    pub fn clear_playlist_items(&mut self, playlist_id: &str) -> AppResult<usize> {
        let pl = self.playlist_mut(playlist_id)?;
        let before = pl.children.len();
        pl.children.retain(|n| {
            !matches!(n, XmlNode::Element(e) if e.name == "entry" || e.name == "blank")
        });
        Ok(before - pl.children.len())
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

    // -----------------------------------------------------------------------
    // Multi-tractor hierarchy helpers (Kdenlive GUI 23.08+ / 24.x / 26.x)
    // -----------------------------------------------------------------------

    /// Returns all `<tractor>` elements in root other than the main project tractor.
    pub fn sub_tractors(&self) -> Vec<&XmlElement> {
        let main_idx = self.main_tractor_index();
        self.root
            .children
            .iter()
            .enumerate()
            .filter_map(|(i, node)| {
                if Some(i) == main_idx {
                    return None;
                }
                match node {
                    XmlNode::Element(el) if el.name == "tractor" => Some(el),
                    _ => None,
                }
            })
            .collect()
    }

    /// Finds the sub-tractor `<tractor>` (not `main_tractor`) that contains `<track producer="playlist_id"/>`.
    pub fn find_sub_tractor_for_playlist(&self, playlist_id: &str) -> Option<&XmlElement> {
        self.sub_tractors().into_iter().find(|st| {
            st.child_elements()
                .any(|c| c.name == "track" && c.attr("producer") == Some(playlist_id))
        })
    }

    fn find_sub_tractor_index_for_playlist(&self, playlist_id: &str) -> Option<usize> {
        let main_idx = self.main_tractor_index();
        self.root.children.iter().enumerate().find_map(|(i, node)| {
            if Some(i) == main_idx {
                return None;
            }
            match node {
                XmlNode::Element(el)
                    if el.name == "tractor"
                        && el
                            .child_elements()
                            .any(|c| c.name == "track" && c.attr("producer") == Some(playlist_id)) =>
                {
                    Some(i)
                }
                _ => None,
            }
        })
    }

    /// Returns the `producer` attribute of the first `<track>` inside `<tractor id="tractor_id">`
    /// that points to an existing `<playlist>` in the document.
    pub fn primary_playlist_of_tractor(&self, tractor_id: &str) -> Option<String> {
        let st = self
            .sub_tractors()
            .into_iter()
            .find(|t| t.attr("id") == Some(tractor_id))?;
        st.child_elements()
            .filter(|c| c.name == "track")
            .filter_map(|t| t.attr("producer"))
            .find(|&prod| {
                prod != "main_bin"
                    && self
                        .root
                        .find_child_with_attr("playlist", "id", prod)
                        .is_some()
            })
            .map(String::from)
    }

    /// Returns `true` if `playlist_id` is an audio track, checking `kdenlive:audio_track == "1"`
    /// on the `<playlist>` itself OR on its parent sub-tractor.
    pub fn is_track_audio(&self, playlist_id: &str) -> bool {
        if let Some(pl) = self.root.find_child_with_attr("playlist", "id", playlist_id) {
            if pl.get_prop("kdenlive:audio_track").as_deref() == Some("1") {
                return true;
            }
        }
        if let Some(st) = self.find_sub_tractor_for_playlist(playlist_id) {
            if st.get_prop("kdenlive:audio_track").as_deref() == Some("1") {
                return true;
            }
        }
        false
    }

    /// Returns the display name of a track, checking non-empty `kdenlive:track_name` on the parent
    /// sub-tractor or on the `<playlist>` itself, falling back to `playlist_id`.
    pub fn track_display_name(&self, playlist_id: &str) -> String {
        if let Some(st) = self.find_sub_tractor_for_playlist(playlist_id) {
            if let Some(name) = st
                .get_prop("kdenlive:track_name")
                .filter(|s| !s.trim().is_empty())
            {
                return name;
            }
        }
        if let Some(pl) = self.root.find_child_with_attr("playlist", "id", playlist_id) {
            if let Some(name) = pl
                .get_prop("kdenlive:track_name")
                .filter(|s| !s.trim().is_empty())
            {
                return name;
            }
        }
        playlist_id.to_string()
    }

    /// Returns `true` if `playlist_id` is a secondary (index >= 1) playlist inside a sub-tractor
    /// (used by Kdenlive GUI for same-track mix) and currently contains no entries or blanks.
    pub fn is_internal_secondary_playlist(&self, playlist_id: &str) -> bool {
        let Some(st) = self.find_sub_tractor_for_playlist(playlist_id) else {
            return false;
        };
        let primary = st
            .child_elements()
            .filter(|c| c.name == "track")
            .filter_map(|t| t.attr("producer"))
            .find(|&prod| {
                prod != "main_bin"
                    && self
                        .root
                        .find_child_with_attr("playlist", "id", prod)
                        .is_some()
            });
        if primary == Some(playlist_id) {
            return false;
        }
        match self.root.find_child_with_attr("playlist", "id", playlist_id) {
            Some(pl) => pl.playlist_item_indices().is_empty(),
            None => false,
        }
    }

    /// Returns `(primary_playlist_id, is_audio)` for every track in `main_tractor` order,
    /// skipping `black_track` and unresolvable entries.
    fn ordered_primary_tracks(&self) -> Vec<(String, bool)> {
        let Some(tr_idx) = self.main_tractor_index() else {
            return Vec::new();
        };
        let Some(XmlNode::Element(tr)) = self.root.children.get(tr_idx) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for t in tr.child_elements().filter(|e| e.name == "track") {
            let Some(prod) = t.attr("producer") else { continue; };
            if prod == "black_track" || prod == "main_bin" {
                continue;
            }
            if self
                .root
                .find_child_with_attr("playlist", "id", prod)
                .is_some()
            {
                out.push((prod.to_string(), self.is_track_audio(prod)));
            } else if let Some(primary) = self.primary_playlist_of_tractor(prod) {
                let is_aud = self.is_track_audio(&primary);
                out.push((primary, is_aud));
            }
        }
        out
    }

    pub fn video_duration_seconds(&self) -> f64 {
        if self.gui_sequence().is_some() {
            return self
                .ordered_primary_tracks()
                .into_iter()
                .filter(|(_, audio)| !audio)
                .map(|(id, _)| self.playlist_duration(&id))
                .fold(0., f64::max);
        }
        let pl_ids: Vec<String> = self
            .root
            .child_elements()
            .filter(|e| e.name == "playlist")
            .filter_map(|e| e.attr("id"))
            .filter(|&id| id != "main_bin" && !self.is_track_audio(id))
            .map(String::from)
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
        if let Some(pos) = tr
            .child_elements()
            .filter(|e| e.name == "track")
            .position(|t| t.attr("producer") == Some(playlist_id))
        {
            return Some(pos);
        }
        let st_id = self.find_sub_tractor_for_playlist(playlist_id)?.attr("id")?;
        tr.child_elements()
            .filter(|e| e.name == "track")
            .position(|t| t.attr("producer") == Some(st_id))
    }

    /// Scopes any overlapping `qtblend` transition on `b_idx` (including `always_active="1"`,
    /// GUI `a_track="0"`, or previously split `_post_` segments) out of `[tr_in_f..=tr_out_f]`
    /// so that `luma` cross-transitions (including 2nd+ transitions and GUI projects) render visibly.
    pub fn scope_auto_blend_around(&mut self, a_idx: usize, b_idx: usize, tr_in_f: u64, tr_out_f: u64) -> AppResult<()> {
        let fps = self.fps();
        let tr_idx = self
            .main_tractor_index()
            .ok_or_else(|| AppError::xml("Tractor principal não encontrado"))?;
        let a_str = a_idx.to_string();
        let b_str = b_idx.to_string();
        if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) {
            let mut to_split: Vec<XmlElement> = Vec::new();
            tr.children.retain(|node| {
                if let XmlNode::Element(el) = node {
                    let is_qtblend_on_b = el.name == "transition"
                        && el.get_prop("mlt_service").as_deref() == Some("qtblend")
                        && el.get_prop("b_track").as_deref() == Some(b_str.as_str())
                        && matches!(el.get_prop("a_track").as_deref(), Some(x) if x == a_str || x == "0");
                    if is_qtblend_on_b {
                        let is_always = el.get_prop("always_active").as_deref() == Some("1");
                        let is_open = el.get_prop("kdenlive:open_ended").as_deref() == Some("1");
                        let seg_in = if is_always {
                            0
                        } else {
                            el.attr("in").map(|s| parse_xml_frame(s, fps)).unwrap_or(0)
                        };
                        let seg_out = if is_always || is_open {
                            u64::MAX
                        } else {
                            el.attr("out").map(|s| parse_xml_frame(s, fps)).unwrap_or(u64::MAX)
                        };
                        let overlaps = seg_in <= tr_out_f && seg_out >= tr_in_f;
                        if overlaps {
                            to_split.push(el.clone());
                            return false;
                        }
                    }
                }
                true
            });

            for tpl in to_split {
                let is_always = tpl.get_prop("always_active").as_deref() == Some("1");
                let is_open = is_always || tpl.get_prop("kdenlive:open_ended").as_deref() == Some("1");
                let seg_in = if is_always {
                    0
                } else {
                    tpl.attr("in").map(|s| parse_xml_frame(s, fps)).unwrap_or(0)
                };
                let seg_out = if is_open {
                    u64::MAX
                } else {
                    tpl.attr("out").map(|s| parse_xml_frame(s, fps)).unwrap_or(u64::MAX)
                };
                let orig_a = tpl.get_prop("a_track").unwrap_or_else(|| a_str.clone());
                let comp = tpl.get_prop("compositing").unwrap_or_else(|| "0".to_string());
                let make_scoped = |id: String, in_f: u64, out_f: u64, open_ended: bool| {
                    let mut seg = XmlElement::with_attrs(
                        "transition",
                        vec![
                            ("id", id),
                            ("in", in_f.to_string()),
                            ("out", out_f.to_string()),
                        ],
                    );
                    seg.set_prop("a_track", orig_a.clone());
                    seg.set_prop("b_track", b_str.clone());
                    seg.set_prop("mlt_service", "qtblend");
                    seg.set_prop("compositing", comp.clone());
                    seg.set_prop("distort", "0");
                    seg.set_prop("rotate_center", "0");
                    seg.set_prop("internal_added", "237");
                    if open_ended {
                        seg.set_prop("kdenlive:open_ended", "1");
                    }
                    seg
                };
                if tr_in_f > seg_in {
                    tr.push_child(make_scoped(
                        format!("auto_blend_{b_idx}_pre_{}", &Uuid::new_v4().simple().to_string()[..6]),
                        seg_in,
                        tr_in_f - 1,
                        false,
                    ));
                }
                let after_in = tr_out_f.saturating_add(1);
                if is_open {
                    tr.push_child(make_scoped(
                        format!("auto_blend_{b_idx}_post_{}", &Uuid::new_v4().simple().to_string()[..6]),
                        after_in,
                        after_in.max(9_999_999),
                        true,
                    ));
                } else if after_in <= seg_out {
                    tr.push_child(make_scoped(
                        format!("auto_blend_{b_idx}_post_{}", &Uuid::new_v4().simple().to_string()[..6]),
                        after_in,
                        seg_out,
                        false,
                    ));
                }
            }
        }
        self.sort_tractor_transitions();
        Ok(())
    }

    /// Ensures `<transition>` elements in the main `<tractor>` stay ordered by
    /// `(is_audio_mix, b_track, in_frame)` so lower-track blends/lumas (`b_track=1`)
    /// never execute after upper video overlays/motion graphics (`b_track>=2`).
    pub fn sort_tractor_transitions(&mut self) {
        let fps = self.fps();
        let Some(tr_idx) = self.main_tractor_index() else {
            return;
        };
        let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) else {
            return;
        };
        let mut non_transitions: Vec<XmlNode> = Vec::with_capacity(tr.children.len());
        let mut transitions: Vec<XmlNode> = Vec::new();
        for node in std::mem::take(&mut tr.children) {
            if matches!(&node, XmlNode::Element(el) if el.name == "transition") {
                transitions.push(node);
            } else {
                non_transitions.push(node);
            }
        }
        transitions.sort_by_key(|node| {
            if let XmlNode::Element(el) = node {
                let svc = el.get_prop("mlt_service").unwrap_or_default();
                let is_audio = if svc == "mix" || svc.contains("audio") { 1u8 } else { 0u8 };
                let b_track = el
                    .get_prop("b_track")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(usize::MAX);
                let in_f = el.attr("in").map(|s| parse_xml_frame(s, fps)).unwrap_or(0);
                (is_audio, b_track, in_f)
            } else {
                (2, usize::MAX, u64::MAX)
            }
        });
        non_transitions.extend(transitions);
        tr.children = non_transitions;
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
            let b_str = b_idx.to_string();
            let a_str = a_idx.to_string();
            let comp_str = compositing.to_string();
            let mut updated_any = false;
            for el in tr.child_elements_mut() {
                if el.name == "transition"
                    && el.get_prop("mlt_service").as_deref() == Some("qtblend")
                    && el.get_prop("b_track").as_deref() == Some(b_str.as_str())
                {
                    el.set_prop("a_track", a_str.clone());
                    el.set_prop("compositing", comp_str.clone());
                    if el.attr("in").is_none() && el.attr("out").is_none() {
                        el.set_prop("always_active", "1");
                    }
                    updated_any = true;
                }
            }
            if updated_any {
                return Ok((a_idx, b_idx));
            }
            let existing_ids: HashSet<String> = tr
                .child_elements()
                .filter(|e| e.name == "transition")
                .filter_map(|e| e.attr("id").map(String::from))
                .collect();
            let mut tid = format!("blend_{b_idx}_{compositing}");
            let mut n = 2usize;
            while existing_ids.contains(&tid) {
                tid = format!("blend_{b_idx}_{compositing}_{n}");
                n += 1;
            }
            let mut blend = XmlElement::with_attrs("transition", vec![("id", tid)]);
            blend.set_prop("a_track", a_str);
            blend.set_prop("b_track", b_str);
            blend.set_prop("mlt_service", "qtblend");
            blend.set_prop("always_active", "1");
            blend.set_prop("compositing", comp_str);
            blend.set_prop("distort", "0");
            blend.set_prop("rotate_center", "0");
            blend.set_prop("internal_added", "237");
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

    pub fn find_producer_mut(&mut self, id: &str) -> Option<&mut XmlElement> {
        self.root
            .child_elements_mut()
            .find(|e| (e.name == "producer" || e.name == "chain") && e.attr("id") == Some(id))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_filter(
        &mut self,
        playlist_id: &str,
        entry_idx: Option<usize>,
        filter_id: Option<&str>,
        mlt_service: Option<&str>,
        params: Option<&serde_json::Map<String, Value>>,
        in_frame: Option<Option<u64>>,
        out_frame: Option<Option<u64>>,
    ) -> AppResult<(String, String)> {
        let pl = self.playlist_mut(playlist_id)?;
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

        let target_filter = target_children
            .iter_mut()
            .filter_map(|n| match n {
                XmlNode::Element(el) if el.name == "filter" => Some(el),
                _ => None,
            })
            .find(|el| {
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
            })
            .ok_or_else(|| AppError::not_found("Filtro não encontrado para atualização."))?;

        if let Some(map) = params {
            for (k, v) in map {
                let s = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                target_filter.set_prop(k.as_str(), s);
            }
        }
        if let Some(opt_in) = in_frame {
            match opt_in {
                Some(f) => target_filter.set_attr("in", f.to_string()),
                None => target_filter.remove_attr("in"),
            }
        }
        if let Some(opt_out) = out_frame {
            match opt_out {
                Some(f) => target_filter.set_attr("out", f.to_string()),
                None => target_filter.remove_attr("out"),
            }
        }
        let fid = target_filter.attr("id").unwrap_or("").to_string();
        let svc = target_filter.get_prop("mlt_service").unwrap_or_default();
        Ok((fid, svc))
    }

    pub fn remove_transition(
        &mut self,
        transition_id: Option<&str>,
        mlt_service: Option<&str>,
        a_track: Option<usize>,
        b_track: Option<usize>,
        include_internal: bool,
    ) -> AppResult<usize> {
        let tr_idx = self
            .main_tractor_index()
            .ok_or_else(|| AppError::xml("Tractor principal não encontrado"))?;
        let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) else {
            return Err(AppError::xml("Tractor principal inválido"));
        };
        let a_str = a_track.map(|v| v.to_string());
        let b_str = b_track.map(|v| v.to_string());
        let before = tr.children.len();
        tr.children.retain(|node| {
            let XmlNode::Element(el) = node else { return true; };
            if el.name != "transition" {
                return true;
            }
            if !include_internal && transition_id.is_none() && el.get_prop("internal_added").as_deref() == Some("237") {
                return true;
            }
            if let Some(tid) = transition_id {
                if el.attr("id") != Some(tid) {
                    return true;
                }
            }
            if let Some(svc) = mlt_service {
                if el.get_prop("mlt_service").as_deref() != Some(svc) {
                    return true;
                }
            }
            if let Some(ref a) = a_str {
                if el.get_prop("a_track").as_deref() != Some(a.as_str()) {
                    return true;
                }
            }
            if let Some(ref b) = b_str {
                if el.get_prop("b_track").as_deref() != Some(b.as_str()) {
                    return true;
                }
            }
            false
        });
        Ok(before - tr.children.len())
    }

    pub fn remove_marker(
        &mut self,
        index: Option<usize>,
        comment: Option<&str>,
        time_s: Option<f64>,
        clear_all: bool,
    ) -> AppResult<usize> {
        let fps = self.fps();
        let bin = self
            .root
            .child_elements_mut()
            .find(|e| e.name == "playlist" && e.attr("id") == Some("main_bin"))
            .ok_or_else(|| AppError::xml("Playlist main_bin não encontrada"))?;
        let existing = bin
            .get_prop("kdenlive:docproperties.guides")
            .unwrap_or_else(|| "[]".to_string());
        let mut guides: Vec<Value> = serde_json::from_str(&existing).unwrap_or_default();
        let before = guides.len();

        if clear_all {
            guides.clear();
        } else if let Some(idx) = index {
            if idx >= guides.len() {
                return Err(AppError::invalid_arg(format!(
                    "marker index {idx} fora do intervalo (0..{}).",
                    guides.len().saturating_sub(1)
                )));
            }
            guides.remove(idx);
        } else {
            let needle = comment.map(|c| c.trim().to_lowercase());
            guides.retain(|g| {
                let mut matches = true;
                if let Some(ref c) = needle {
                    let gc = g
                        .get("comment")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_lowercase();
                    if !gc.contains(c.as_str()) {
                        matches = false;
                    }
                }
                if let Some(ts) = time_s {
                    let pos_f = g.get("pos").and_then(Value::as_u64).unwrap_or(0);
                    let g_s = frames_to_seconds(pos_f, fps);
                    if (g_s - ts).abs() > 0.15 {
                        matches = false;
                    }
                }
                !matches
            });
        }

        let removed = before - guides.len();
        bin.set_prop("kdenlive:docproperties.guides", serde_json::to_string(&guides)?);
        Ok(removed)
    }

    pub fn remove_track(&mut self, playlist_id: &str) -> AppResult<(usize, usize)> {
        if playlist_id == "main_bin" {
            return Err(AppError::invalid_arg("Não é permitido remover a playlist main_bin."));
        }
        if self
            .root
            .find_child_with_attr("playlist", "id", playlist_id)
            .is_none()
        {
            return Err(AppError::not_found(format!("Playlist '{playlist_id}' não encontrada.")));
        }
        let is_audio = self.is_track_audio(playlist_id);
        if !is_audio {
            let video_count = self
                .ordered_primary_tracks()
                .iter()
                .filter(|(_, is_audio)| !*is_audio)
                .count();
            if video_count <= 1 {
                return Err(AppError::invalid_arg("Não é permitido remover a última faixa de vídeo do projeto."));
            }
        }

        let removed_tractor_idx = self
            .track_tractor_index(playlist_id)
            .ok_or_else(|| AppError::not_found(format!("Faixa '{playlist_id}' não está conectada ao tractor.")))?;

        let sub_tractor_info: Option<(String, Vec<String>)> =
            self.find_sub_tractor_for_playlist(playlist_id).map(|st| {
                let st_id = st.attr("id").unwrap_or("").to_string();
                let child_pls: Vec<String> = st
                    .child_elements()
                    .filter(|e| e.name == "track")
                    .filter_map(|t| t.attr("producer").map(String::from))
                    .collect();
                (st_id, child_pls)
            });

        let tr_idx = self
            .main_tractor_index()
            .ok_or_else(|| AppError::xml("Tractor principal não encontrado"))?;
        let mut removed_transitions = 0usize;

        if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) {
            // Remove the matching <track> element
            let mut seen_tracks = 0usize;
            tr.children.retain(|node| {
                if let XmlNode::Element(el) = node {
                    if el.name == "track" {
                        let keep = seen_tracks != removed_tractor_idx;
                        seen_tracks += 1;
                        return keep;
                    }
                }
                true
            });

            // Remove transitions referencing the removed track and decrement indices > removed_tractor_idx
            tr.children.retain_mut(|node| {
                let XmlNode::Element(el) = node else { return true; };
                if el.name != "transition" {
                    return true;
                }
                let a_val = el.get_prop("a_track").and_then(|s| s.parse::<usize>().ok());
                let b_val = el.get_prop("b_track").and_then(|s| s.parse::<usize>().ok());
                if a_val == Some(removed_tractor_idx) || b_val == Some(removed_tractor_idx) {
                    removed_transitions += 1;
                    return false;
                }
                if let Some(a) = a_val {
                    if a > removed_tractor_idx {
                        el.set_prop("a_track", (a - 1).to_string());
                    }
                }
                if let Some(b) = b_val {
                    if b > removed_tractor_idx {
                        el.set_prop("b_track", (b - 1).to_string());
                    }
                }
                true
            });
        }

        // Remove the sub-tractor (if any) and its playlists, or the standalone playlist
        if let Some((st_id, child_pls)) = sub_tractor_info {
            let pl_set: HashSet<String> = child_pls.into_iter().collect();
            self.root.children.retain(|node| {
                if let XmlNode::Element(el) = node {
                    if el.name == "tractor" && el.attr("id") == Some(st_id.as_str()) {
                        return false;
                    }
                    if el.name == "playlist" {
                        if let Some(id) = el.attr("id") {
                            if id == playlist_id || pl_set.contains(id) {
                                return false;
                            }
                        }
                    }
                }
                true
            });
        } else {
            self.root.children.retain(|node| {
                !matches!(node, XmlNode::Element(el) if el.name == "playlist" && el.attr("id") == Some(playlist_id))
            });
        }

        // Re-anchor auto_blend (qtblend) and auto_mix (mix) on remaining tracks if removing a base
        // video or base audio track invalidated downstream composition/mixing transitions.
        let mut black_idx: Option<usize> = None;
        let mut video_indices: Vec<usize> = Vec::new();
        let mut audio_indices: Vec<usize> = Vec::new();
        if let Some(tr_idx_now) = self.main_tractor_index() {
            if let Some(XmlNode::Element(tr)) = self.root.children.get(tr_idx_now) {
                for (i, t) in tr.child_elements().filter(|e| e.name == "track").enumerate() {
                    let Some(prod) = t.attr("producer") else { continue; };
                    if prod == "black_track" {
                        black_idx = Some(i);
                        continue;
                    }
                    if prod == "main_bin" {
                        continue;
                    }
                    let primary = self
                        .primary_playlist_of_tractor(prod)
                        .unwrap_or_else(|| prod.to_string());
                    if self.is_track_audio(&primary) {
                        audio_indices.push(i);
                    } else {
                        video_indices.push(i);
                    }
                }
            }
        }

        if let Some(tr_idx_now) = self.main_tractor_index() {
            if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx_now) {
                let mut existing_ids: HashSet<String> = tr
                    .child_elements()
                    .filter(|e| e.name == "transition")
                    .filter_map(|e| e.attr("id").map(String::from))
                    .collect();

                if let Some(&first_v) = video_indices.first() {
                    let base_v = black_idx.unwrap_or(first_v);
                    for &v_idx in &video_indices {
                        if black_idx.is_none() && v_idx == first_v {
                            continue;
                        }
                        if v_idx <= base_v {
                            continue;
                        }
                        let v_str = v_idx.to_string();
                        let has_blend = tr.child_elements().any(|e| {
                            e.name == "transition"
                                && e.get_prop("mlt_service").as_deref() == Some("qtblend")
                                && e.get_prop("b_track").as_deref() == Some(v_str.as_str())
                        });
                        if !has_blend {
                            let mut tid = format!("auto_blend_{v_idx}");
                            let mut n = 2usize;
                            while existing_ids.contains(&tid) {
                                tid = format!("auto_blend_{v_idx}_{n}");
                                n += 1;
                            }
                            existing_ids.insert(tid.clone());
                            let mut blend = XmlElement::with_attrs("transition", vec![("id", tid)]);
                            blend.set_prop("a_track", base_v.to_string());
                            blend.set_prop("b_track", v_str);
                            blend.set_prop("mlt_service", "qtblend");
                            blend.set_prop("always_active", "1");
                            blend.set_prop("compositing", "0");
                            blend.set_prop("distort", "0");
                            blend.set_prop("rotate_center", "0");
                            blend.set_prop("internal_added", "237");
                            tr.push_child(blend);
                        }
                    }
                }

                if let Some(&first_a) = audio_indices.first() {
                    let base_a = black_idx.unwrap_or(first_a);
                    for &a_idx in &audio_indices {
                        if black_idx.is_none() && a_idx == first_a {
                            continue;
                        }
                        if a_idx <= base_a {
                            continue;
                        }
                        let a_str = a_idx.to_string();
                        let has_mix = tr.child_elements().any(|e| {
                            e.name == "transition"
                                && e.get_prop("mlt_service").as_deref() == Some("mix")
                                && e.get_prop("b_track").as_deref() == Some(a_str.as_str())
                        });
                        if !has_mix {
                            let mut tid = format!("auto_mix_{a_idx}");
                            let mut n = 2usize;
                            while existing_ids.contains(&tid) {
                                tid = format!("auto_mix_{a_idx}_{n}");
                                n += 1;
                            }
                            existing_ids.insert(tid.clone());
                            let mut mix = XmlElement::with_attrs("transition", vec![("id", tid)]);
                            mix.set_prop("a_track", base_a.to_string());
                            mix.set_prop("b_track", a_str);
                            mix.set_prop("mlt_service", "mix");
                            mix.set_prop("always_active", "1");
                            mix.set_prop("sum", "1");
                            mix.set_prop("internal_added", "237");
                            tr.push_child(mix);
                        }
                    }
                }
            }
        }

        Ok((removed_tractor_idx, removed_transitions))
    }

    pub fn set_track_state(
        &mut self,
        playlist_id: &str,
        new_name: Option<&str>,
        muted: Option<bool>,
        hidden: Option<bool>,
        locked: Option<bool>,
    ) -> AppResult<Value> {
        let is_audio = self.is_track_audio(playlist_id);
        let st_idx_opt = self.find_sub_tractor_index_for_playlist(playlist_id);
        let target_track_pos = self.track_tractor_index(playlist_id);

        {
            let pl = self.playlist_mut(playlist_id)?;
            if let Some(name) = new_name {
                pl.set_prop("kdenlive:track_name", name);
            }
            if let Some(lock) = locked {
                pl.set_prop("kdenlive:locked_track", if lock { "1" } else { "0" });
            }
        }

        let mut tractor_id: Option<String> = None;
        if let Some(st_idx) = st_idx_opt {
            if let Some(XmlNode::Element(st)) = self.root.children.get_mut(st_idx) {
                tractor_id = st.attr("id").map(String::from);
                if let Some(name) = new_name {
                    st.set_prop("kdenlive:track_name", name);
                }
                if let Some(lock) = locked {
                    st.set_prop("kdenlive:locked_track", if lock { "1" } else { "0" });
                }
            }
        }

        let mut final_hide = String::new();
        if let (Some(tr_idx), Some(pos)) = (self.main_tractor_index(), target_track_pos) {
            if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) {
                if let Some(track_el) = tr
                    .child_elements_mut()
                    .filter(|e| e.name == "track")
                    .nth(pos)
                {
                    let cur_hide = track_el.attr("hide").unwrap_or(if is_audio { "video" } else { "audio" });
                    let mut hide_audio = matches!(cur_hide, "audio" | "both");
                    let mut hide_video = matches!(cur_hide, "video" | "both");
                    if let Some(m) = muted {
                        hide_audio = m || !is_audio;
                    }
                    if let Some(h) = hidden {
                        hide_video = h || is_audio;
                    }
                    final_hide = match (hide_video, hide_audio) {
                        (true, true) => "both",
                        (true, false) => "video",
                        (false, true) => "audio",
                        (false, false) => "none",
                    }
                    .to_string();
                    if final_hide == "none" {
                        track_el.remove_attr("hide");
                    } else {
                        track_el.set_attr("hide", final_hide.clone());
                    }
                }
            }
        }

        let pl = self
            .root
            .find_child_with_attr("playlist", "id", playlist_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{playlist_id}' não encontrada.")))?;
        let is_locked = pl.get_prop("kdenlive:locked_track").as_deref() == Some("1")
            || self
                .find_sub_tractor_for_playlist(playlist_id)
                .and_then(|st| st.get_prop("kdenlive:locked_track"))
                .as_deref()
                == Some("1");
        Ok(json!({
            "status": "track_state_updated",
            "track_id": playlist_id,
            "tractor_id": tractor_id,
            "name": self.track_display_name(playlist_id),
            "is_audio": is_audio,
            "hide": final_hide,
            "muted": matches!(final_hide.as_str(), "audio" | "both"),
            "hidden": matches!(final_hide.as_str(), "video" | "both"),
            "locked": is_locked,
        }))
    }

    pub fn validate(&self, installed_filters: Option<&HashSet<String>>) -> Value {
        let fps = self.fps();
        let mut errors: Vec<Value> = Vec::new();
        let mut warnings: Vec<Value> = Vec::new();

        let producer_ids = self.producer_ids();
        let mut playlist_ids: HashSet<String> = HashSet::new();
        let mut tractor_ids: HashSet<String> = HashSet::new();
        for el in self.root.child_elements() {
            if el.name == "playlist" {
                if let Some(id) = el.attr("id") {
                    playlist_ids.insert(id.to_string());
                }
            } else if el.name == "tractor" {
                if let Some(id) = el.attr("id") {
                    tractor_ids.insert(id.to_string());
                }
            }
        }

        // 1. Check producers for missing media files (resolving relative paths & ignoring generative services)
        for el in self.root.child_elements() {
            if el.name == "producer" || el.name == "chain" {
                let id = el.attr("id").unwrap_or("");
                if id == "black_track" {
                    continue;
                }
                let resource = el.get_prop("resource").unwrap_or_default();
                let service = el.get_prop("mlt_service").unwrap_or_default();
                if is_generative_service(&service) || resource.trim().is_empty() {
                    continue;
                }
                let resolved = self.resolve_resource_path(&resource);
                if !resolved.is_empty() && !Path::new(&resolved).is_file() {
                    errors.push(json!({
                        "code": "missing_media",
                        "producer_id": id,
                        "resource": resolved,
                        "raw_resource": resource,
                        "message": format!("Arquivo de mídia não encontrado no disco: {resolved}"),
                    }));
                }
            }
        }

        // Helper to validate filter elements
        let check_filter = |scope: &str,
                            flt: &XmlElement,
                            errors: &mut Vec<Value>,
                            warnings: &mut Vec<Value>| {
            let fid = flt.attr("id").unwrap_or("");
            let svc = flt.get_prop("mlt_service").unwrap_or_default();
            if svc.is_empty() {
                errors.push(json!({
                    "code": "filter_missing_service",
                    "scope": scope,
                    "filter_id": fid,
                    "message": "Filtro sem propriedade mlt_service.",
                }));
            } else {
                if svc == "avfilter.loudnorm" {
                    warnings.push(json!({
                        "code": "unsafe_loudnorm",
                        "scope": scope,
                        "filter_id": fid,
                        "message": "avfilter.loudnorm pode falhar no melt 7.43; prefira kdenlive_normalize_audio.",
                    }));
                }
                if svc.eq_ignore_ascii_case("frei0r.letterb0xed") {
                    warnings.push(json!({
                        "code": "letterbox_filter",
                        "scope": scope,
                        "filter_id": fid,
                        "message": "Filtro frei0r.letterb0xed adiciona bordas pretas; verifique se foi solicitado.",
                    }));
                }
                if let Some(catalog) = installed_filters {
                    if !catalog.contains(&svc) {
                        errors.push(json!({
                            "code": "unknown_filter_service",
                            "scope": scope,
                            "filter_id": fid,
                            "mlt_service": svc,
                            "message": format!("Filtro '{svc}' não está instalado no melt local."),
                        }));
                    }
                }
            }
            if let (Some(in_s), Some(out_s)) = (flt.attr("in"), flt.attr("out")) {
                let in_f = parse_xml_frame(in_s, fps);
                let out_f = parse_xml_frame(out_s, fps);
                if out_f < in_f {
                    errors.push(json!({
                        "code": "invalid_filter_range",
                        "scope": scope,
                        "filter_id": fid,
                        "message": format!("Filtro com out ({out_f}) menor que in ({in_f})."),
                    }));
                }
            }
        };

        // 2. Check playlists, entries and filters
        let mut total_entries = 0usize;
        for pl in self.root.child_elements() {
            if pl.name != "playlist" {
                continue;
            }
            let pl_id = pl.attr("id").unwrap_or("");
            if pl_id == "main_bin" {
                continue;
            }
            for child in pl.child_elements() {
                match child.name.as_str() {
                    "entry" => {
                        total_entries += 1;
                        let pid = child.attr("producer").unwrap_or("");
                        if !producer_ids.contains(pid) {
                            errors.push(json!({
                                "code": "broken_producer_ref",
                                "track": pl_id,
                                "producer_id": pid,
                                "message": format!("Clipe em '{pl_id}' referencia producer inexistente '{pid}'."),
                            }));
                        }
                        if let (Some(in_s), Some(out_s)) = (child.attr("in"), child.attr("out")) {
                            let in_f = parse_xml_frame(in_s, fps);
                            let out_f = parse_xml_frame(out_s, fps);
                            if out_f < in_f {
                                errors.push(json!({
                                    "code": "invalid_clip_range",
                                    "track": pl_id,
                                    "producer_id": pid,
                                    "message": format!("Clipe com out ({out_f}) menor que in ({in_f})."),
                                }));
                            }
                        }
                        let scope = format!("{pl_id}:{pid}");
                        for flt in child.child_elements().filter(|e| e.name == "filter") {
                            check_filter(&scope, flt, &mut errors, &mut warnings);
                        }
                    }
                    "filter" => check_filter(pl_id, child, &mut errors, &mut warnings),
                    _ => {}
                }
            }
        }

        if total_entries == 0 {
            warnings.push(json!({
                "code": "empty_timeline",
                "message": "A timeline não possui nenhum clipe.",
            }));
        }

        // 2b. Check sub-tractors (Kdenlive GUI multi-tractor tracks)
        for st in self.sub_tractors() {
            let st_id = st.attr("id").unwrap_or("");
            for (i, t) in st.child_elements().filter(|e| e.name == "track").enumerate() {
                let prod = t.attr("producer").unwrap_or("");
                if prod != "black_track"
                    && !playlist_ids.contains(prod)
                    && !producer_ids.contains(prod)
                    && !tractor_ids.contains(prod)
                {
                    errors.push(json!({
                        "code": "broken_track_ref",
                        "tractor_id": st_id,
                        "tractor_index": i,
                        "producer": prod,
                        "message": format!("Track #{i} do sub-tractor '{st_id}' aponta para producer/playlist inexistente '{prod}'."),
                    }));
                }
            }
            for flt in st.child_elements().filter(|e| e.name == "filter") {
                if flt.get_prop("internal_added").as_deref() == Some("237") {
                    continue;
                }
                check_filter(st_id, flt, &mut errors, &mut warnings);
            }
        }

        // 3. Check main_tractor tracks & transitions
        if let Some(tr_idx) = self.main_tractor_index() {
            if let Some(XmlNode::Element(tr)) = self.root.children.get(tr_idx) {
                let tracks: Vec<&XmlElement> = tr.child_elements().filter(|e| e.name == "track").collect();
                let track_count = tracks.len();
                for (i, t) in tracks.iter().enumerate() {
                    let prod = t.attr("producer").unwrap_or("");
                    if prod != "black_track"
                        && !playlist_ids.contains(prod)
                        && !producer_ids.contains(prod)
                        && !tractor_ids.contains(prod)
                    {
                        errors.push(json!({
                            "code": "broken_track_ref",
                            "tractor_index": i,
                            "producer": prod,
                            "message": format!("Track #{i} do tractor aponta para producer/playlist/tractor inexistente '{prod}'."),
                        }));
                    }
                }
                for trans in tr.child_elements().filter(|e| e.name == "transition") {
                    let tid = trans.attr("id").unwrap_or("");
                    for prop in ["a_track", "b_track"] {
                        if let Some(v) = trans.get_prop(prop) {
                            match v.parse::<usize>() {
                                Ok(idx) if idx < track_count => {}
                                _ => errors.push(json!({
                                    "code": "transition_track_out_of_bounds",
                                    "transition_id": tid,
                                    "property": prop,
                                    "value": v,
                                    "track_count": track_count,
                                    "message": format!("Transição '{tid}' referencia {prop}={v}, mas o tractor tem {track_count} faixas."),
                                })),
                            }
                        }
                    }
                    if let (Some(in_s), Some(out_s)) = (trans.attr("in"), trans.attr("out")) {
                        let in_f = parse_xml_frame(in_s, fps);
                        let out_f = parse_xml_frame(out_s, fps);
                        if out_f < in_f {
                            errors.push(json!({
                                "code": "invalid_transition_range",
                                "transition_id": tid,
                                "message": format!("Transição '{tid}' com out ({out_f}) menor que in ({in_f})."),
                            }));
                        }
                    }
                }
            }
        } else {
            errors.push(json!({
                "code": "missing_main_tractor",
                "message": "Nenhum elemento <tractor> encontrado no projeto.",
            }));
        }

        json!({
            "project_path": norm_path(&self.path),
            "valid": errors.is_empty(),
            "error_count": errors.len(),
            "warning_count": warnings.len(),
            "errors": errors,
            "warnings": warnings,
            "duration_s": (self.total_duration_seconds() * 1000.0).round() / 1000.0,
        })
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
        let needle = canonical_resource_key(resource);
        let needle_is_timewarp = split_timewarp_resource(resource).0.is_some();
        for el in self.root.child_elements() {
            if el.name == "producer" || el.name == "chain" {
                let Some(prop_res) = el.get_prop("resource") else { continue; };
                let prop_is_timewarp = el.get_prop("mlt_service").as_deref() == Some("timewarp")
                    || split_timewarp_resource(&prop_res).0.is_some();
                if canonical_resource_key(&prop_res) == needle {
                    let id = el.attr("id")?.to_string();
                    let dur_s = self.producer_duration_seconds(el);
                    return Some((id, dur_s));
                }
                if !needle_is_timewarp && !prop_is_timewarp {
                    let resolved = self.resolve_resource_path(&prop_res);
                    if !resolved.is_empty() && canonical_resource_key(&resolved) == needle {
                        let id = el.attr("id")?.to_string();
                        let dur_s = self.producer_duration_seconds(el);
                        return Some((id, dur_s));
                    }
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

    /// Expands still-image (`qimage` / `pixbuf`) producer `out` and `length` (plus its
    /// `main_bin` entry) whenever a timeline clip requests a duration longer than the
    /// default 5-second still length, preventing MLT `melt` from clamping the image early.
    pub fn ensure_image_producer_min_out(&mut self, producer_id: &str, min_out_frame: u64) -> bool {
        let fps = self.fps();
        let should_expand = self
            .find_producer(producer_id)
            .map(|prod| {
                let svc = prod
                    .get_prop("mlt_service")
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if svc != "qimage" && svc != "pixbuf" {
                    return false;
                }
                let cur_out = prod
                    .attr("out")
                    .map(|s| parse_xml_frame(s, fps))
                    .unwrap_or(0);
                let cur_len = prod
                    .get_prop("length")
                    .map(|s| parse_xml_frame(&s, fps))
                    .unwrap_or(0);
                min_out_frame > cur_out || min_out_frame.saturating_add(1) > cur_len
            })
            .unwrap_or(false);
        if !should_expand {
            return false;
        }
        let new_out_str = min_out_frame.to_string();
        let new_len_str = min_out_frame.saturating_add(1).to_string();
        if let Some(prod) = self.find_producer_mut(producer_id) {
            prod.set_attr("out", new_out_str.clone());
            prod.set_prop("length", new_len_str);
        }
        if let Some(bin) = self
            .root
            .child_elements_mut()
            .find(|e| e.name == "playlist" && e.attr("id") == Some("main_bin"))
        {
            for entry in bin
                .child_elements_mut()
                .filter(|e| e.name == "entry" && e.attr("producer") == Some(producer_id))
            {
                let cur = entry
                    .attr("out")
                    .map(|s| parse_xml_frame(s, fps))
                    .unwrap_or(0);
                if min_out_frame > cur {
                    entry.set_attr("out", new_out_str.clone());
                }
            }
        }
        true
    }

    pub fn resolve_track_id(&self, track: &str) -> AppResult<String> {
        let raw = track.trim();
        let lower = raw.to_lowercase();
        let upper = raw.to_uppercase();

        let v_num: Option<usize> = upper
            .strip_prefix('V')
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| n >= 1);
        let a_num: Option<usize> = upper
            .strip_prefix('A')
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| n >= 1);

        let flat_alias: Option<String> = if let Some(n) = v_num {
            Some(format!("track_v{n}"))
        } else {
            a_num.map(|n| format!("track_a{n}"))
        };

        // 1. Exact ID match on sub-tractor (e.g. "tractor0" -> primary playlist "playlist0") or playlist
        for st in self.sub_tractors() {
            if let Some(st_id) = st.attr("id") {
                if st_id.eq_ignore_ascii_case(raw) {
                    if let Some(primary) = self.primary_playlist_of_tractor(st_id) {
                        return Ok(primary);
                    }
                }
            }
        }
        for el in self.root.child_elements() {
            if el.name != "playlist" {
                continue;
            }
            let Some(id) = el.attr("id") else { continue; };
            if id == "main_bin" {
                continue;
            }
            if id.eq_ignore_ascii_case(raw) {
                return Ok(id.to_string());
            }
        }

        // 2. Match kdenlive:track_name on sub-tractors or playlists (ignoring empty secondary playlists)
        for st in self.sub_tractors() {
            if let Some(tname) = st.get_prop("kdenlive:track_name") {
                if !tname.trim().is_empty() && tname.trim().to_lowercase() == lower {
                    if let Some(st_id) = st.attr("id") {
                        if let Some(primary) = self.primary_playlist_of_tractor(st_id) {
                            return Ok(primary);
                        }
                    }
                }
            }
        }
        for el in self.root.child_elements() {
            if el.name != "playlist" {
                continue;
            }
            let Some(id) = el.attr("id") else { continue; };
            if id == "main_bin" || self.is_internal_secondary_playlist(id) {
                continue;
            }
            if let Some(tname) = el.get_prop("kdenlive:track_name") {
                if !tname.trim().is_empty() && tname.trim().to_lowercase() == lower {
                    return Ok(id.to_string());
                }
            }
        }

        // 3. MCP flat alias (track_v<n> / track_a<n>) and positional aliases V1/V2/... / A1/A2/...
        if let Some(ref alias) = flat_alias {
            for el in self.root.child_elements() {
                if el.name != "playlist" {
                    continue;
                }
                let Some(id) = el.attr("id") else { continue; };
                if id != "main_bin" && id == alias.as_str() {
                    return Ok(id.to_string());
                }
            }
        }
        if v_num.is_some() || a_num.is_some() {
            let ordered = self.ordered_primary_tracks();
            if let Some(n) = v_num {
                let video_tracks: Vec<&str> = ordered
                    .iter()
                    .filter(|(_, is_audio)| !*is_audio)
                    .map(|(id, _)| id.as_str())
                    .collect();
                if let Some(&pl_id) = video_tracks.get(n - 1) {
                    return Ok(pl_id.to_string());
                }
            }
            if let Some(n) = a_num {
                let audio_tracks: Vec<&str> = ordered
                    .iter()
                    .filter(|(_, is_audio)| *is_audio)
                    .map(|(id, _)| id.as_str())
                    .collect();
                if let Some(&pl_id) = audio_tracks.get(n - 1) {
                    return Ok(pl_id.to_string());
                }
            }
        }

        let avail: Vec<String> = self
            .root
            .child_elements()
            .filter(|e| e.name == "playlist")
            .filter_map(|e| e.attr("id"))
            .filter(|&id| id != "main_bin" && !self.is_internal_secondary_playlist(id))
            .map(|id| {
                let name = self.track_display_name(id);
                if let Some(st_id) = self.find_sub_tractor_for_playlist(id).and_then(|st| st.attr("id")) {
                    format!("{name} ({id} via {st_id})")
                } else {
                    format!("{name} ({id})")
                }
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
                    let out_excl_s = if let Some(o) = child.attr("out") {
                        parse_xml_out_exclusive_s(o, fps)
                    } else if let Some(pid) = child.attr("producer") {
                        self.find_producer(pid)
                            .map(|p| self.producer_duration_seconds(p))
                            .unwrap_or(in_s)
                    } else {
                        in_s
                    };
                    total += (out_excl_s - in_s).max(0.0);
                }
                _ => {}
            }
        }
        total
    }

    // GUI saves wrap the active sequence in a one-track project tractor.
    fn gui_sequence(&self) -> Option<(usize, usize)> {
        let (wrapper, node) = self
            .root
            .children
            .iter()
            .enumerate()
            .find_map(|(i, n)| match n {
                XmlNode::Element(e)
                    if e.name == "tractor"
                        && e.get_prop("kdenlive:projectTractor").as_deref() == Some("1") =>
                {
                    Some((i, e))
                }
                _ => None,
            })?;
        let mut tracks = node.child_elements().filter(|e| e.name == "track");
        let id = tracks.next()?.attr("producer")?;
        if tracks.next().is_some() {
            return None;
        }
        let active = self.root.children.iter().position(|n| matches!(n, XmlNode::Element(e)
                if e.name == "tractor" && e.attr("id") == Some(id)
                && e.child_elements().any(|t| t.name == "track" && t.attr("producer").is_some_and(|p| self.root.find_child_with_attr("tractor","id",p).is_some()))))?;
        Some((wrapper, active))
    }

    pub fn main_tractor_index(&self) -> Option<usize> {
        if let Some((_, active)) = self.gui_sequence() {
            return Some(active);
        }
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

        let main_idx = self.main_tractor_index();
        let gui = self.gui_sequence();
        if let Some((wrapper, _)) = gui {
            if let XmlNode::Element(tr) = &mut self.root.children[wrapper] {
                tr.set_attr("out", out_frame.to_string());
                for child in tr.child_elements_mut().filter(|c| c.name == "track") {
                    child.set_attr("out", out_frame.to_string());
                }
            }
        }
        // Keep sub-tractors' `out` aligned with their playlists so added clips aren't truncated
        let sub_tractor_updates: Vec<(usize, u64)> = self
                .root
                .children
                .iter()
                .enumerate()
                .filter_map(|(i, node)| {
                    if Some(i) == main_idx {
                        return None;
                    }
                    let XmlNode::Element(st) = node else { return None; };
                    if st.name != "tractor" || st.attr("out").is_none() {
                        return None;
                    }
                    // Leave other sequences and the project wrapper intact.
                    if gui.is_some() && !st.attr("id").is_some_and(|id| {
                        matches!(&self.root.children[main_idx.unwrap()], XmlNode::Element(main)
                            if main.child_elements().any(|t| t.name=="track" && t.attr("producer")==Some(id)))
                    }) { return None; }
                    let mut st_dur = 0.0f64;
                    for t in st.child_elements().filter(|e| e.name == "track") {
                        if let Some(pid) = t.attr("producer") {
                            st_dur = st_dur.max(self.playlist_duration(pid));
                        }
                    }
                    let st_frames = seconds_to_frames(st_dur, fps);
                    Some((i, st_frames.saturating_sub(1)))
                })
                .collect();
        for (i, st_out) in sub_tractor_updates {
            if let Some(XmlNode::Element(st)) = self.root.children.get_mut(i) {
                st.set_attr("out", st_out.to_string());
            }
        }

        if let Some(tr_idx) = main_idx {
            if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(tr_idx) {
                tr.set_attr("in", "0");
                tr.set_attr("out", out_frame.to_string());
                for child in tr.child_elements_mut() {
                    if child.name == "transition"
                        && child.get_prop("kdenlive:open_ended").as_deref() == Some("1")
                    {
                        let in_f = child
                            .attr("in")
                            .map(|s| parse_xml_frame(s, fps))
                            .unwrap_or(0);
                        child.set_attr("out", out_frame.max(in_f).to_string());
                    }
                }
            }
        }
        if let Some(black) = self
            .root
            .child_elements_mut()
            .find(|e| e.name == "producer" && e.attr("id") == Some("black_track"))
        {
            let black_frames = seconds_to_frames(max_dur.max(0.04), fps)
                .max(total_frames)
                .max(1);
            black.set_attr("in", "00:00:00.000");
            black.set_attr("out", black_tc);
            black.set_prop("length", black_frames.to_string());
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

        // Precompute black_track, first video, and first audio track indices in main_tractor
        let mut black_idx: Option<usize> = None;
        let mut existing_first_video: Option<usize> = None;
        let mut existing_first_audio: Option<usize> = None;
        if let Some(ti) = self.main_tractor_index() {
            if let Some(XmlNode::Element(tr)) = self.root.children.get(ti) {
                for (i, t) in tr.child_elements().filter(|e| e.name == "track").enumerate() {
                    let Some(prod) = t.attr("producer") else { continue; };
                    if prod == "black_track" {
                        black_idx = Some(i);
                        continue;
                    }
                    if prod == "main_bin" {
                        continue;
                    }
                    let pl_id = self
                        .primary_playlist_of_tractor(prod)
                        .unwrap_or_else(|| prod.to_string());
                    if self.is_track_audio(&pl_id) {
                        if existing_first_audio.is_none() {
                            existing_first_audio = Some(i);
                        }
                    } else if existing_first_video.is_none() {
                        existing_first_video = Some(i);
                    }
                }
            }
        }

        let tr_idx = self.main_tractor_index().ok_or_else(|| AppError::xml("Tractor principal não encontrado"))?;
        self.root.children.insert(tr_idx, XmlNode::Element(pl));

        // Update tractor index (shifted by +1 after insert)
        let new_tr_idx = tr_idx + 1;
        let b_track_idx = if let Some(XmlNode::Element(tr)) = self.root.children.get_mut(new_tr_idx) {
            let track_count = tr.child_elements().filter(|e| e.name == "track").count();
            let existing_tr_ids: HashSet<String> = tr
                .child_elements()
                .filter(|e| e.name == "transition")
                .filter_map(|e| e.attr("id").map(String::from))
                .collect();
            let hide = if is_audio { "video" } else { "audio" };
            let insert_track_at = tr
                .children
                .iter()
                .rposition(|n| matches!(n, XmlNode::Element(e) if e.name == "track"))
                .map(|i| i + 1)
                .unwrap_or(0);
            tr.children.insert(
                insert_track_at,
                XmlNode::Element(XmlElement::with_attrs(
                    "track",
                    vec![("hide", hide.to_string()), ("producer", tid.clone())],
                )),
            );
            if is_audio {
                if let Some(base_a) = black_idx.or(existing_first_audio) {
                    if base_a != track_count {
                        let mut auto_id = format!("auto_mix_{track_count}");
                        let mut n = 2usize;
                        while existing_tr_ids.contains(&auto_id) {
                            auto_id = format!("auto_mix_{track_count}_{n}");
                            n += 1;
                        }
                        let mut auto_tr = XmlElement::with_attrs("transition", vec![("id", auto_id)]);
                        auto_tr.set_prop("a_track", base_a.to_string());
                        auto_tr.set_prop("b_track", track_count.to_string());
                        auto_tr.set_prop("mlt_service", "mix");
                        auto_tr.set_prop("always_active", "1");
                        auto_tr.set_prop("sum", "1");
                        auto_tr.set_prop("internal_added", "237");
                        tr.push_child(auto_tr);
                    }
                }
            } else if let Some(base_v) = black_idx.or(existing_first_video) {
                if track_count > base_v {
                    let mut auto_id = format!("auto_blend_{track_count}");
                    let mut n = 2usize;
                    while existing_tr_ids.contains(&auto_id) {
                        auto_id = format!("auto_blend_{track_count}_{n}");
                        n += 1;
                    }
                    let mut auto_tr = XmlElement::with_attrs("transition", vec![("id", auto_id)]);
                    auto_tr.set_prop("a_track", base_v.to_string());
                    auto_tr.set_prop("b_track", track_count.to_string());
                    auto_tr.set_prop("mlt_service", "qtblend");
                    auto_tr.set_prop("always_active", "1");
                    auto_tr.set_prop("compositing", "0");
                    auto_tr.set_prop("distort", "0");
                    auto_tr.set_prop("rotate_center", "0");
                    auto_tr.set_prop("internal_added", "237");
                    tr.push_child(auto_tr);
                }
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

    pub fn export_chapters(&self, format: &str) -> Value {
        let fps = self.fps();
        let total_dur_s = self.total_duration_seconds();
        let guides: Vec<Value> = self
            .root
            .find_child_with_attr("playlist", "id", "main_bin")
            .and_then(|b| b.get_prop("kdenlive:docproperties.guides"))
            .and_then(|g| serde_json::from_str(&g).ok())
            .unwrap_or_default();

        let mut parsed: Vec<(u64, f64, String, i64)> = guides
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let pos_f = g.get("pos").and_then(Value::as_u64).unwrap_or(0);
                let time_s = frames_to_seconds(pos_f, fps);
                let title = g
                    .get("comment")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| format!("Capítulo {}", i + 1));
                let cat_type = g.get("type").and_then(Value::as_i64).unwrap_or(0);
                (pos_f, time_s, title, cat_type)
            })
            .collect();
        parsed.sort_by_key(|(pos_f, _, _, _)| *pos_f);

        let max_chapter_s = parsed.last().map(|(_, t, _, _)| *t).unwrap_or(0.0);
        let effective_total_s = total_dur_s.max(max_chapter_s);
        let use_hours = effective_total_s >= 3600.0;

        let mut chapters_json: Vec<Value> = Vec::with_capacity(parsed.len());
        let mut yt_lines: Vec<String> = Vec::with_capacity(parsed.len());
        let mut ffmeta = String::from(";FFMETADATA1\n");

        for (i, (pos_f, start_s, title, cat_type)) in parsed.iter().enumerate() {
            let end_s = if i + 1 < parsed.len() {
                parsed[i + 1].1.max(*start_s)
            } else {
                effective_total_s.max(*start_s)
            };
            let yt_ts = format_youtube_ts(*start_s, use_hours);
            yt_lines.push(format!("{yt_ts} {title}"));

            let start_ms = (*start_s * 1000.0).round() as u64;
            let end_ms = ((end_s * 1000.0).round() as u64).max(start_ms);
            ffmeta.push_str("[CHAPTER]\n");
            ffmeta.push_str("TIMEBASE=1/1000\n");
            ffmeta.push_str(&format!("START={start_ms}\n"));
            ffmeta.push_str(&format!("END={end_ms}\n"));
            ffmeta.push_str(&format!("title={}\n", escape_ffmetadata_value(title)));

            chapters_json.push(json!({
                "index": i,
                "title": title,
                "start_s": (*start_s * 1000.0).round() / 1000.0,
                "end_s": (end_s * 1000.0).round() / 1000.0,
                "frame": pos_f,
                "timestamp": yt_ts,
                "type": cat_type,
            }));
        }

        let fmt = format.trim().to_lowercase();
        let (canonical_fmt, content) = match fmt.as_str() {
            "ffmetadata" => ("ffmetadata", ffmeta),
            "json" => (
                "json",
                serde_json::to_string_pretty(&chapters_json).unwrap_or_else(|_| "[]".to_string()),
            ),
            _ => ("youtube", yt_lines.join("\n")),
        };

        json!({
            "project_path": norm_path(&self.path),
            "format": canonical_fmt,
            "chapter_count": chapters_json.len(),
            "total_duration_s": (effective_total_s * 1000.0).round() / 1000.0,
            "chapters": chapters_json,
            "content": content,
        })
    }

    #[allow(dead_code)]
    pub fn inspect_json(&self) -> Value {
        self.inspect_json_filtered(false, None, true)
    }

    pub fn inspect_json_filtered(
        &self,
        summary_only: bool,
        track_filter: Option<&str>,
        include_entries: bool,
    ) -> Value {
        let fps = self.fps();
        let omit_entries = summary_only || !include_entries;
        let resolved_filter_id: Option<String> = track_filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|tf| self.resolve_track_id(tf).unwrap_or_else(|_| tf.to_string()));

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
                let is_file = !resource.trim().is_empty() && !is_generative_service(&service);
                let resolved = if is_file {
                    self.resolve_resource_path(&resource)
                } else {
                    String::new()
                };
                let exists = if is_file && !resolved.is_empty() {
                    Path::new(&resolved).is_file()
                } else {
                    true
                };
                if is_file && !resolved.is_empty() && !exists {
                    missing_media.push(json!({ "id": id, "resource": resolved }));
                }
                media_bin.push(json!({
                    "id": id,
                    "tag": el.name,
                    "name": el.get_prop("kdenlive:clipname").unwrap_or_default(),
                    "resource": resource,
                    "resolved_resource": if is_file { Some(resolved) } else { None },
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
            if pl_id == "main_bin" || self.is_internal_secondary_playlist(&pl_id) {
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
                        if !omit_entries {
                            entries.push(json!({
                                "index": item_idx,
                                "type": "blank",
                                "start_s": (cursor * 1000.0).round() / 1000.0,
                                "duration_s": (len_s * 1000.0).round() / 1000.0,
                                "length": len_str,
                            }));
                        }
                        cursor += len_s;
                        item_idx += 1;
                    }
                    "entry" => {
                        let prod_id = child.attr("producer").unwrap_or("").to_string();
                        let prod = self.find_producer(&prod_id);
                        let (in_f, out_f) = self.entry_frame_range(child);
                        let in_s = child.attr("in").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                        let out_excl_s = child
                            .attr("out")
                            .map(|s| parse_xml_out_exclusive_s(s, fps))
                            .or_else(|| prod.map(|p| self.producer_duration_seconds(p)))
                            .unwrap_or(in_s);
                        let dur_s = (out_excl_s - in_s).max(0.0);
                        if !omit_entries {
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
                                "out_s": (out_excl_s * 1000.0).round() / 1000.0,
                                "in_frame": in_f,
                                "out_frame": out_f,
                                "duration_s": (dur_s * 1000.0).round() / 1000.0,
                                "filters": filters,
                                "filter_details": filter_details,
                            }));
                        }
                        cursor += dur_s;
                        item_idx += 1;
                    }
                    _ => {}
                }
            }
            max_dur = max_dur.max(cursor);

            if let Some(ref wanted_id) = resolved_filter_id {
                let disp = self.track_display_name(&pl_id);
                if !pl_id.eq_ignore_ascii_case(wanted_id) && !disp.eq_ignore_ascii_case(wanted_id) {
                    continue;
                }
            }

            let sub_tractor = self.find_sub_tractor_for_playlist(&pl_id);
            let tractor_id: Option<String> = sub_tractor.and_then(|st| st.attr("id").map(String::from));
            let tractor_idx = self.track_tractor_index(&pl_id);

            let mut track_filters: Vec<String> = pl
                .child_elements()
                .filter(|e| e.name == "filter")
                .filter_map(|e| e.get_prop("mlt_service"))
                .collect();
            let mut track_filter_details: Vec<Value> = pl
                .child_elements()
                .filter(|e| e.name == "filter")
                .map(|e| json!({
                    "id": e.attr("id"),
                    "service": e.get_prop("mlt_service"),
                    "in": e.attr("in"),
                    "out": e.attr("out"),
                }))
                .collect();
            if let Some(st) = sub_tractor {
                for flt in st.child_elements().filter(|e| {
                    e.name == "filter" && e.get_prop("internal_added").as_deref() != Some("237")
                }) {
                    if let Some(svc) = flt.get_prop("mlt_service") {
                        track_filters.push(svc);
                    }
                    track_filter_details.push(json!({
                        "id": flt.attr("id"),
                        "service": flt.get_prop("mlt_service"),
                        "in": flt.attr("in"),
                        "out": flt.attr("out"),
                    }));
                }
            }
            let hide_attr = self
                .main_tractor_index()
                .and_then(|ti| match (self.root.children.get(ti), tractor_idx) {
                    (Some(XmlNode::Element(tr)), Some(pos)) => tr
                        .child_elements()
                        .filter(|e| e.name == "track")
                        .nth(pos)
                        .and_then(|t| t.attr("hide"))
                        .map(String::from),
                    _ => None,
                });
            let is_audio_track = self.is_track_audio(&pl_id);
            let is_locked = pl.get_prop("kdenlive:locked_track").as_deref() == Some("1")
                || sub_tractor
                    .and_then(|st| st.get_prop("kdenlive:locked_track"))
                    .as_deref()
                    == Some("1");
            let mut track_obj = json!({
                "id": pl_id,
                "tractor_id": tractor_id,
                "tractor_index": tractor_idx,
                "name": self.track_display_name(&pl_id),
                "is_audio": is_audio_track,
                "muted": matches!(hide_attr.as_deref(), Some("audio") | Some("both")),
                "hidden": matches!(hide_attr.as_deref(), Some("video") | Some("both")),
                "locked": is_locked,
                "entry_count": item_idx,
                "duration_s": (cursor * 1000.0).round() / 1000.0,
                "filters": track_filters,
                "filter_details": track_filter_details,
            });
            if !omit_entries {
                track_obj["entries"] = Value::Array(entries);
            }
            tracks.push(track_obj);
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

        let video_dur = self.video_duration_seconds();
        let total_dur = self.total_duration_seconds();
        let file_mtime_ms = Self::file_mtime_ms(&self.path);
        let gui_locks = Self::detect_gui_locks(&self.path);

        json!({
            "project_path": norm_path(&self.path),
            "summary_only": summary_only,
            "file_mtime_ms": file_mtime_ms,
            "kdenlive_lock_detected": !gui_locks.is_empty(),
            "kdenlive_lock_files": gui_locks,
            "fps": (fps * 10000.0).round() / 10000.0,
            "total_duration_s": (total_dur * 1000.0).round() / 1000.0,
            "total_duration_tc": seconds_to_tc(total_dur),
            "video_duration_s": (video_dur * 1000.0).round() / 1000.0,
            "max_track_duration_s": (max_dur * 1000.0).round() / 1000.0,
            "profile": profile,
            "media_bin": media_bin,
            "missing_media": missing_media,
            "tracks": tracks,
            "tractor_track_order": track_order,
            "custom_transitions": custom_transitions,
            "markers": guides,
        })
    }

    /// Returns any MLT filter services present in the project that Kdenlive Desktop's GUI
    /// typically flags for removal on open (e.g. raw `avfilter.ass` used by `melt` headless).
    pub fn gui_unsupported_filter_services(&self) -> Vec<String> {
        fn walk(el: &XmlElement, out: &mut Vec<String>) {
            if el.name == "filter" {
                if let Some(svc) = el.get_prop("mlt_service") {
                    if svc == "avfilter.ass" && !out.contains(&svc) {
                        out.push(svc);
                    }
                }
            }
            for child in el.child_elements() {
                walk(child, out);
            }
        }
        let mut found = Vec::new();
        walk(&self.root, &mut found);
        found
    }

    /// Converts a flat MCP-generated `.kdenlive` project into a Kdenlive 23.08+/24/25/26
    /// (`version="1.1"`) multi-tractor sequence project so Kdenlive Desktop opens it cleanly
    /// without `Found an invalid sequence clip in Bin: {00000000-...}`.
    ///
    /// Idempotent: returns `false` if the project already has a GUI sequence wrapper.
    pub fn upgrade_to_gui_1_1(&mut self) -> bool {
        if self.gui_sequence().is_some() {
            return false;
        }
        let Some(old_tr_idx) = self.main_tractor_index() else {
            return false;
        };

        let fps = self.fps();
        let total_dur = self.total_duration_seconds();
        let out_frame = seconds_to_frames(total_dur, fps).saturating_sub(1);
        let out_str = out_frame.to_string();
        let seq_uuid = format!("{{{}}}", Uuid::new_v4());

        // Capture old tractor's track order (index -> playlist_id) and custom non-internal transitions
        let mut old_idx_to_pl: std::collections::HashMap<usize, String> =
            std::collections::HashMap::new();
        let mut custom_transitions: Vec<XmlElement> = Vec::new();
        let mut extra_tractor_filters: Vec<XmlElement> = Vec::new();
        if let Some(XmlNode::Element(old_tr)) = self.root.children.get(old_tr_idx) {
            for (i, t) in old_tr
                .child_elements()
                .filter(|e| e.name == "track")
                .enumerate()
            {
                if let Some(pid) = t.attr("producer") {
                    old_idx_to_pl.insert(i, pid.to_string());
                }
            }
            for t in old_tr.child_elements().filter(|e| e.name == "transition") {
                if t.get_prop("internal_added").as_deref() != Some("237") {
                    custom_transitions.push(t.clone());
                }
            }
            for f in old_tr.child_elements().filter(|e| e.name == "filter") {
                if f.get_prop("internal_added").as_deref() != Some("237") {
                    extra_tractor_filters.push(f.clone());
                }
            }
        }

        // Partition root children into profile, producers/chains, main_bin, audio/video playlists, and other elements (e.g. nested sequences)
        let mut profile_el: Option<XmlElement> = None;
        let mut media_nodes: Vec<XmlElement> = Vec::new();
        let mut other_tractors: Vec<XmlElement> = Vec::new();
        let mut old_main_bin: Option<XmlElement> = None;
        let mut audio_pls: Vec<XmlElement> = Vec::new();
        let mut video_pls: Vec<XmlElement> = Vec::new();
        let mut existing_ids: HashSet<String> = HashSet::new();

        for (i, node) in self.root.children.drain(..).enumerate() {
            let XmlNode::Element(mut el) = node else {
                continue;
            };
            if i == old_tr_idx {
                continue;
            }
            if let Some(id) = el.attr("id") {
                existing_ids.insert(id.to_string());
            }
            match el.name.as_str() {
                "profile" => profile_el = Some(el),
                "producer" | "chain" => media_nodes.push(el),
                "tractor" => other_tractors.push(el),
                "playlist" if el.attr("id") == Some("main_bin") => old_main_bin = Some(el),
                "playlist" => {
                    let is_audio = el.get_prop("kdenlive:audio_track").as_deref() == Some("1");
                    if is_audio {
                        audio_pls.push(el);
                    } else {
                        video_pls.push(el);
                    }
                }
                _ => {
                    el.set_prop("kdenlive:preserved", "1");
                    media_nodes.push(el);
                }
            }
        }

        // Assign unique integer kdenlive:id (starting at 4; 3 is reserved for the main sequence)
        let mut next_kid: u64 = 4;
        for node in &mut media_nodes {
            if let Some(existing) = node
                .get_prop("kdenlive:id")
                .and_then(|s| s.trim().parse::<u64>().ok())
            {
                next_kid = next_kid.max(existing + 1);
            }
        }
        for node in &mut media_nodes {
            if (node.name == "producer" || node.name == "chain")
                && node.get_prop("kdenlive:id").is_none()
            {
                node.set_prop("kdenlive:id", next_kid.to_string());
                next_kid += 1;
            }
        }

        // Kdenlive GUI orders audio tracks bottom-to-top (A_n .. A1) then video bottom-to-top (V1 .. V_n)
        audio_pls.reverse();

        let mut new_children: Vec<XmlNode> = Vec::new();
        if let Some(prof) = profile_el {
            new_children.push(XmlNode::Element(prof));
        }
        for node in media_nodes {
            new_children.push(XmlNode::Element(node));
        }
        for tr in other_tractors {
            new_children.push(XmlNode::Element(tr));
        }

        // black_track at index 0 of sequence tractor
        let mut black = XmlElement::with_attrs(
            "producer",
            vec![
                ("id", "black_track".to_string()),
                ("in", "0".to_string()),
                ("out", out_str.clone()),
            ],
        );
        black.set_prop("length", "2147483647");
        black.set_prop("eof", "continue");
        black.set_prop("resource", "black");
        black.set_prop("aspect_ratio", "1");
        black.set_prop("mlt_service", "color");
        black.set_prop("kdenlive:playlistid", "black_track");
        black.set_prop("mlt_image_format", "rgba");
        black.set_prop("set.test_audio", "0");
        new_children.push(XmlNode::Element(black));

        // Build per-track sub-tractors (playlist + secondary playlist)
        let mut sub_tractors: Vec<(String, String, bool)> = Vec::new();
        let mut next_tr_num = 0usize;
        let alloc_tractor_id = |num: &mut usize, used: &mut HashSet<String>| -> String {
            loop {
                let cand = format!("tractor{}", *num);
                *num += 1;
                if used.insert(cand.clone()) {
                    return cand;
                }
            }
        };

        let mut new_pl_to_seq_idx: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let audio_count = audio_pls.len();

        for (is_audio, pls) in [(true, audio_pls), (false, video_pls)] {
            for pl in pls {
                let pl_id = pl.attr("id").unwrap_or("playlist").to_string();
                let mut pl_b_id = format!("{pl_id}_b");
                while existing_ids.contains(&pl_b_id) {
                    pl_b_id.push('_');
                }
                existing_ids.insert(pl_b_id.clone());

                let track_name = pl
                    .get_prop("kdenlive:track_name")
                    .unwrap_or_else(|| pl_id.clone());
                let st_id = alloc_tractor_id(&mut next_tr_num, &mut existing_ids);

                new_children.push(XmlNode::Element(pl));

                let mut pl_b = XmlElement::with_attrs("playlist", vec![("id", pl_b_id.clone())]);
                if is_audio {
                    pl_b.set_prop("kdenlive:audio_track", "1");
                }
                new_children.push(XmlNode::Element(pl_b));

                let mut st = XmlElement::with_attrs(
                    "tractor",
                    vec![
                        ("id", st_id.clone()),
                        ("in", "0".to_string()),
                        ("out", out_str.clone()),
                    ],
                );
                st.set_prop("kdenlive:track_name", track_name);
                if is_audio {
                    st.set_prop("kdenlive:audio_track", "1");
                }
                let hide = if is_audio { "video" } else { "audio" };
                st.push_child(XmlElement::with_attrs(
                    "track",
                    vec![("hide", hide.to_string()), ("producer", pl_id.clone())],
                ));
                st.push_child(XmlElement::with_attrs(
                    "track",
                    vec![("hide", hide.to_string()), ("producer", pl_b_id)],
                ));
                if is_audio {
                    for svc in ["volume", "panner", "audiolevel"] {
                        let mut flt = XmlElement::with_attrs(
                            "filter",
                            vec![("id", format!("flt_{st_id}_{svc}"))],
                        );
                        flt.set_prop("mlt_service", svc);
                        flt.set_prop("internal_added", "237");
                        flt.set_prop("disable", "1");
                        st.push_child(flt);
                    }
                }
                new_children.push(XmlNode::Element(st));

                let seq_track_idx = sub_tractors.len() + 1; // 0 is black_track
                new_pl_to_seq_idx.insert(pl_id.clone(), seq_track_idx);
                sub_tractors.push((st_id, pl_id, is_audio));
            }
        }

        // Build main sequence tractor
        let seq_id = alloc_tractor_id(&mut next_tr_num, &mut existing_ids);
        let mut seq_tr = XmlElement::with_attrs(
            "tractor",
            vec![
                ("id", seq_id.clone()),
                ("in", "0".to_string()),
                ("out", out_str.clone()),
            ],
        );
        seq_tr.set_prop("kdenlive:uuid", seq_uuid.clone());
        seq_tr.set_prop("kdenlive:clipname", "Sequence 1");
        seq_tr.set_prop("kdenlive:id", "3");
        seq_tr.set_prop("kdenlive:sequenceproperties.hasAudio", "1");
        seq_tr.set_prop("kdenlive:sequenceproperties.hasVideo", "1");
        seq_tr.set_prop(
            "kdenlive:sequenceproperties.tracksCount",
            sub_tractors.len().to_string(),
        );
        seq_tr.set_prop(
            "kdenlive:sequenceproperties.activeTrack",
            audio_count.to_string(),
        );

        seq_tr.push_child(XmlElement::with_attrs(
            "track",
            vec![("producer", "black_track".to_string())],
        ));
        for (st_id, _, _) in &sub_tractors {
            seq_tr.push_child(XmlElement::with_attrs(
                "track",
                vec![("producer", st_id.clone())],
            ));
        }

        // Re-attach remapped custom transitions BEFORE internal auto transitions
        for mut ctr in custom_transitions {
            for key in ["a_track", "b_track"] {
                if let Some(old_num) = ctr.get_prop(key).and_then(|s| s.trim().parse::<usize>().ok())
                {
                    if let Some(pl_id) = old_idx_to_pl.get(&old_num) {
                        if let Some(&new_num) = new_pl_to_seq_idx.get(pl_id) {
                            ctr.set_prop(key, new_num.to_string());
                        }
                    }
                }
            }
            seq_tr.push_child(ctr);
        }

        for (i, (_, _, is_audio)) in sub_tractors.iter().enumerate() {
            let b_idx = i + 1;
            let mut tr = XmlElement::with_attrs(
                "transition",
                vec![("id", format!("auto_seq_tr_{b_idx}"))],
            );
            tr.set_prop("a_track", "0");
            tr.set_prop("b_track", b_idx.to_string());
            tr.set_prop("always_active", "1");
            tr.set_prop("internal_added", "237");
            if *is_audio {
                tr.set_prop("mlt_service", "mix");
                tr.set_prop("sum", "1");
            } else {
                tr.set_prop("mlt_service", "qtblend");
                tr.set_prop("compositing", "0");
                tr.set_prop("distort", "0");
                tr.set_prop("rotate_center", "0");
            }
            seq_tr.push_child(tr);
        }

        for f in extra_tractor_filters {
            seq_tr.push_child(f);
        }
        new_children.push(XmlNode::Element(seq_tr));

        // Rebuild main_bin AFTER sequence tractor and register sequence entry + activetimeline
        let mut main_bin = old_main_bin.unwrap_or_else(|| {
            XmlElement::with_attrs("playlist", vec![("id", "main_bin".to_string())])
        });
        main_bin.set_prop("kdenlive:docproperties.activetimeline", seq_uuid.clone());
        main_bin.set_prop("kdenlive:docproperties.opensequences", seq_uuid);
        main_bin.set_prop("kdenlive:docproperties.sequenceFolder", "2");
        main_bin.set_prop("kdenlive:docproperties.version", "1.1");
        main_bin.push_child(XmlElement::with_attrs(
            "entry",
            vec![
                ("producer", seq_id.clone()),
                ("in", "0".to_string()),
                ("out", out_str.clone()),
            ],
        ));
        new_children.push(XmlNode::Element(main_bin));

        // Outer projectTractor wrapping the active sequence
        let mut proj_tr = XmlElement::with_attrs(
            "tractor",
            vec![
                ("id", "main_tractor".to_string()),
                ("in", "0".to_string()),
                ("out", out_str.clone()),
            ],
        );
        proj_tr.set_prop("kdenlive:projectTractor", "1");
        proj_tr.push_child(XmlElement::with_attrs(
            "track",
            vec![
                ("producer", seq_id),
                ("in", "0".to_string()),
                ("out", out_str),
            ],
        ));
        new_children.push(XmlNode::Element(proj_tr));

        self.root.set_attr("producer", "main_bin");
        self.root.children = new_children;
        true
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
    let stripped = content.trim_start_matches('\u{FEFF}');
    let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();
    let mut idx = 1usize;

    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for raw_line in normalized.lines() {
        let line = raw_line.trim_end();
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    for lines in blocks {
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

    #[test]
    fn cdata_preserved_on_roundtrip() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<mlt LC_NUMERIC="C" producer="main_tractor">
  <profile width="1920" height="1080" frame_rate_num="30" frame_rate_den="1"/>
  <producer id="title1" in="0" out="89">
    <property name="mlt_service">kdenlivetitle</property>
    <property name="xmldata"><![CDATA[<kdenlivetitle><content>Ola &amp; Mundo</content></kdenlivetitle>]]></property>
  </producer>
  <playlist id="main_bin"/>
  <playlist id="track_v1"/>
  <tractor id="main_tractor" in="0" out="0">
    <track hide="audio" producer="track_v1"/>
  </tractor>
</mlt>"#;
        let root = parse_xml(xml).unwrap();
        let prod = root.find_child_with_attr("producer", "id", "title1").unwrap();
        assert_eq!(
            prod.get_prop("xmldata").as_deref(),
            Some("<kdenlivetitle><content>Ola &amp; Mundo</content></kdenlivetitle>")
        );
        let serialized = serialize_xml(&root).unwrap();
        assert!(serialized.contains("<![CDATA[<kdenlivetitle><content>Ola &amp; Mundo</content></kdenlivetitle>]]>"));
    }

    #[test]
    fn resolve_dynamic_track_aliases_above_three() {
        let tmp = std::env::temp_dir().join(format!("kdenlive_rs_tracks_{}.kdenlive", Uuid::new_v4().simple()));
        let proj = MltProject::create_new(tmp, 1920, 1080, 30, 1, 709, None, 4, 4);
        assert_eq!(proj.resolve_track_id("V4").unwrap(), "track_v4");
        assert_eq!(proj.resolve_track_id("a4").unwrap(), "track_a4");
    }

    #[test]
    fn scope_auto_blend_splits_around_transition() {
        let tmp = std::env::temp_dir().join(format!("kdenlive_rs_blend_{}.kdenlive", Uuid::new_v4().simple()));
        let mut proj = MltProject::create_new(tmp, 1920, 1080, 30, 1, 709, None, 2, 1);
        proj.scope_auto_blend_around(0, 1, 100, 129).unwrap();
        let tr_idx = proj.main_tractor_index().unwrap();
        let XmlNode::Element(tr) = &proj.root.children[tr_idx] else { panic!("tractor missing"); };
        let qtblends: Vec<&XmlElement> = tr
            .child_elements()
            .filter(|e| e.name == "transition" && e.get_prop("mlt_service").as_deref() == Some("qtblend"))
            .collect();
        assert_eq!(qtblends.len(), 2);
        assert_eq!(qtblends[0].attr("in"), Some("0"));
        assert_eq!(qtblends[0].attr("out"), Some("99"));
        assert_eq!(qtblends[1].attr("in"), Some("130"));
        assert_eq!(qtblends[1].get_prop("kdenlive:open_ended").as_deref(), Some("1"));

        // Second cross-transition later on the same track must ALSO split the open-ended post segment cleanly!
        proj.scope_auto_blend_around(0, 1, 200, 229).unwrap();
        let XmlNode::Element(tr2) = &proj.root.children[tr_idx] else { panic!("tractor missing"); };
        let qtblends2: Vec<&XmlElement> = tr2
            .child_elements()
            .filter(|e| e.name == "transition" && e.get_prop("mlt_service").as_deref() == Some("qtblend"))
            .collect();
        assert_eq!(qtblends2.len(), 3);
        assert_eq!(qtblends2[0].attr("out"), Some("99"));
        assert_eq!(qtblends2[1].attr("in"), Some("130"));
        assert_eq!(qtblends2[1].attr("out"), Some("199"));
        assert_eq!(qtblends2[2].attr("in"), Some("230"));
        assert_eq!(qtblends2[2].get_prop("kdenlive:open_ended").as_deref(), Some("1"));
    }

    #[test]
    fn cdata_with_closing_delimiter_roundtrips_safely() {
        let mut root = XmlElement::new("mlt");
        let mut prod = XmlElement::with_attrs("producer", vec![("id", "t1".to_string())]);
        prod.set_prop_cdata("xmldata", "<kdenlivetitle>a ]]> b</kdenlivetitle>");
        root.push_child(prod);
        let serialized = serialize_xml(&root).unwrap();
        assert!(serialized.contains("]]]]><![CDATA[>"));
        let reparsed = parse_xml(&serialized).unwrap();
        let p = reparsed.find_child_with_attr("producer", "id", "t1").unwrap();
        assert_eq!(p.get_prop("xmldata").as_deref(), Some("<kdenlivetitle>a ]]> b</kdenlivetitle>"));
    }

    #[test]
    fn add_audio_track_creates_mix_even_when_a1_is_muted() {
        let tmp = std::env::temp_dir().join(format!("kdenlive_rs_muted_{}.kdenlive", Uuid::new_v4().simple()));
        let mut proj = MltProject::create_new(tmp, 1920, 1080, 30, 1, 709, None, 1, 1);
        proj.set_track_state("track_a1", None, Some(true), None, None).unwrap();
        let (_tid, new_idx) = proj.add_track("A2_SFX", true).unwrap();
        let tr_idx = proj.main_tractor_index().unwrap();
        let XmlNode::Element(tr) = &proj.root.children[tr_idx] else { panic!("tractor missing"); };
        let has_mix = tr.child_elements().any(|e| {
            e.name == "transition"
                && e.get_prop("mlt_service").as_deref() == Some("mix")
                && e.get_prop("b_track").as_deref() == Some(&new_idx.to_string())
        });
        assert!(has_mix, "expected auto_mix transition even when A1 is muted");
    }

    fn gui_multi_tractor_fixture() -> MltProject {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<mlt LC_NUMERIC="C" producer="main_tractor" version="7.24.0">
  <profile description="HD 1080p 30 fps" width="1920" height="1080" progressive="1" sample_aspect_num="1" sample_aspect_den="1" display_aspect_num="16" display_aspect_den="9" frame_rate_num="30" frame_rate_den="1" colorspace="709"/>
  <producer id="black_track" in="00:00:00.000" out="00:05:00.000">
    <property name="length">9000</property>
    <property name="resource">0</property>
    <property name="mlt_service">color</property>
  </producer>
  <producer id="title1" in="0" out="89">
    <property name="length">90</property>
    <property name="mlt_service">kdenlivetitle</property>
    <property name="xmldata"><![CDATA[<kdenlivetitle width="1920" height="1080"><item type="QGraphicsTextItem"><content>Test</content></item></kdenlivetitle>]]></property>
  </producer>
  <playlist id="main_bin">
    <property name="kdenlive:docproperties.guides">[]</property>
  </playlist>
  <playlist id="playlist0"/>
  <playlist id="playlist1"/>
  <tractor id="tractor0" in="0" out="89">
    <property name="kdenlive:audio_track">1</property>
    <property name="kdenlive:track_name">Audio 1</property>
    <track hide="video" producer="playlist0"/>
    <track hide="video" producer="playlist1"/>
    <filter id="internal_vol">
      <property name="mlt_service">volume</property>
      <property name="internal_added">237</property>
    </filter>
  </tractor>
  <playlist id="playlist2">
    <entry producer="title1" in="0" out="89"/>
  </playlist>
  <playlist id="playlist3"/>
  <tractor id="tractor1" in="0" out="89">
    <property name="kdenlive:track_name">Video 1</property>
    <track hide="audio" producer="playlist2"/>
    <track hide="audio" producer="playlist3"/>
  </tractor>
  <playlist id="playlist4"/>
  <playlist id="playlist5"/>
  <tractor id="tractor2" in="0" out="0">
    <property name="kdenlive:track_name">Overlay V2</property>
    <track hide="audio" producer="playlist4"/>
    <track hide="audio" producer="playlist5"/>
  </tractor>
  <tractor id="main_tractor" in="0" out="89">
    <property name="kdenlive:projectTractor">1</property>
    <track producer="black_track"/>
    <track hide="video" producer="tractor0"/>
    <track hide="audio" producer="tractor1"/>
    <track hide="audio" producer="tractor2"/>
    <transition id="transition0">
      <property name="a_track">0</property>
      <property name="b_track">1</property>
      <property name="mlt_service">mix</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
    <transition id="transition1">
      <property name="a_track">0</property>
      <property name="b_track">2</property>
      <property name="mlt_service">qtblend</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
    <transition id="transition2">
      <property name="a_track">0</property>
      <property name="b_track">3</property>
      <property name="mlt_service">qtblend</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
  </tractor>
</mlt>"#;
        let root = parse_xml(xml).unwrap();
        MltProject {
            path: PathBuf::from("fixture_gui.kdenlive"),
            root,
        }
    }

    fn gui_roundtrip(proj: &MltProject) -> MltProject {
        let xml = serialize_xml(&proj.root).unwrap();
        let restored = MltProject {
            path: proj.path.clone(),
            root: parse_xml(&xml).unwrap(),
        };
        assert_eq!(restored.inspect_json()["tracks"], proj.inspect_json()["tracks"]);
        assert_eq!(restored.validate(None)["valid"], true);
        restored
    }

    #[test]
    fn gui_roundtrip_preserves_internal_tracks_filters_and_titles() {
        let proj = gui_roundtrip(&gui_multi_tractor_fixture());
        let again = gui_roundtrip(&proj);
        assert_eq!(again.resolve_track_id("V1").unwrap(), "playlist2");
        assert_eq!(again.track_tractor_index("playlist2"), Some(2));
        assert!(again.is_internal_secondary_playlist("playlist3"));
        assert!(again.is_track_audio("playlist0"));
        let xml = serialize_xml(&again.root).unwrap();
        assert!(xml.contains("<![CDATA[<kdenlivetitle"));
        assert!(xml.contains("id=\"internal_vol\""));
        assert_eq!(xml.matches("<transition ").count(), 3);
        assert_eq!(again.video_duration_seconds(), 3.0);
    }

    #[test]
    fn gui_roundtrip_preserves_edits_and_escaped_track_names() {
        let mut proj = gui_multi_tractor_fixture();
        let name = "Câmera & <principal>";
        proj.set_track_state("playlist2", Some(name), None, Some(true), Some(true)).unwrap();
        proj.remove_track("playlist4").unwrap();
        let restored = gui_roundtrip(&proj);
        assert_eq!(restored.resolve_track_id(name).unwrap(), "playlist2");
        assert_eq!(restored.sub_tractors().len(), 2);
        assert!(restored.root.find_child_with_attr("playlist", "id", "playlist5").is_none());
        let xml = serialize_xml(&restored.root).unwrap();
        assert_eq!(xml.matches("<transition ").count(), 2);
    }

    #[test]
    fn gui_multi_tractor_resolve_and_index() {
        let proj = gui_multi_tractor_fixture();
        // Positional V1/V2/A1 aliases (even when track names are custom)
        assert_eq!(proj.resolve_track_id("V1").unwrap(), "playlist2");
        assert_eq!(proj.resolve_track_id("V2").unwrap(), "playlist4");
        assert_eq!(proj.resolve_track_id("A1").unwrap(), "playlist0");
        // Sub-tractor IDs and sub-tractor kdenlive:track_name
        assert_eq!(proj.resolve_track_id("tractor0").unwrap(), "playlist0");
        assert_eq!(proj.resolve_track_id("tractor1").unwrap(), "playlist2");
        assert_eq!(proj.resolve_track_id("tractor2").unwrap(), "playlist4");
        assert_eq!(proj.resolve_track_id("Video 1").unwrap(), "playlist2");
        assert_eq!(proj.resolve_track_id("Audio 1").unwrap(), "playlist0");
        assert_eq!(proj.resolve_track_id("Overlay V2").unwrap(), "playlist4");

        // Tractor indices in main_tractor (0=black_track, 1=tractor0, 2=tractor1, 3=tractor2)
        assert_eq!(proj.track_tractor_index("playlist0"), Some(1));
        assert_eq!(proj.track_tractor_index("playlist2"), Some(2));
        assert_eq!(proj.track_tractor_index("playlist4"), Some(3));

        // Audio & secondary playlist detection
        assert!(proj.is_track_audio("playlist0"));
        assert!(!proj.is_track_audio("playlist2"));
        assert!(!proj.is_track_audio("playlist4"));
        assert!(proj.is_internal_secondary_playlist("playlist1"));
        assert!(proj.is_internal_secondary_playlist("playlist3"));
        assert!(proj.is_internal_secondary_playlist("playlist5"));
        assert!(!proj.is_internal_secondary_playlist("playlist0"));
        assert!(!proj.is_internal_secondary_playlist("playlist2"));
        assert!((proj.video_duration_seconds() - 3.0).abs() < 1e-3);
    }

    #[test]
    fn gui_multi_tractor_validate_and_inspect() {
        let proj = gui_multi_tractor_fixture();
        let val = proj.validate(None);
        assert_eq!(val["valid"], json!(true), "validate errors: {}", val);
        assert_eq!(val["error_count"], json!(0));

        let info = proj.inspect_json();
        let tracks = info["tracks"].as_array().unwrap();
        // Should expose only the 3 primary playlists (ignoring empty playlist1/playlist3/playlist5)
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0]["id"], json!("playlist0"));
        assert_eq!(tracks[0]["tractor_id"], json!("tractor0"));
        assert_eq!(tracks[0]["name"], json!("Audio 1"));
        assert_eq!(tracks[0]["is_audio"], json!(true));
        assert_eq!(tracks[1]["id"], json!("playlist2"));
        assert_eq!(tracks[1]["tractor_id"], json!("tractor1"));
        assert_eq!(tracks[1]["name"], json!("Video 1"));
        assert_eq!(tracks[1]["is_audio"], json!(false));
        assert_eq!(tracks[2]["id"], json!("playlist4"));
        assert_eq!(tracks[2]["tractor_id"], json!("tractor2"));
        assert_eq!(tracks[2]["name"], json!("Overlay V2"));
        assert_eq!(tracks[2]["is_audio"], json!(false));
        assert!(info["missing_media"].as_array().unwrap().is_empty());
    }

    #[test]
    fn gui_multi_tractor_set_track_state_and_remove_track() {
        let mut proj = gui_multi_tractor_fixture();
        let state = proj
            .set_track_state("playlist2", Some("Main Cam"), None, Some(true), Some(true))
            .unwrap();
        assert_eq!(state["name"], json!("Main Cam"));
        assert_eq!(state["tractor_id"], json!("tractor1"));
        assert_eq!(state["hidden"], json!(true));
        assert_eq!(state["locked"], json!(true));
        assert_eq!(proj.resolve_track_id("Main Cam").unwrap(), "playlist2");

        // Remove V2 (tractor2 + playlist4 + playlist5)
        let (removed_idx, removed_trs) = proj.remove_track("playlist4").unwrap();
        assert_eq!(removed_idx, 3);
        assert_eq!(removed_trs, 1);
        assert!(proj.root.find_child_with_attr("tractor", "id", "tractor2").is_none());
        assert!(proj.root.find_child_with_attr("playlist", "id", "playlist4").is_none());
        assert!(proj.root.find_child_with_attr("playlist", "id", "playlist5").is_none());
        let val = proj.validate(None);
        assert_eq!(val["valid"], json!(true), "validate after remove: {}", val);
    }

    #[test]
    fn set_prop_cdata_writes_and_updates_cdata() {
        let mut el = XmlElement::with_attrs("producer", vec![("id", "t1".to_string())]);
        el.set_prop_cdata("xmldata", "<kdenlivetitle>Hello</kdenlivetitle>");
        let s1 = serialize_xml_fragment(&el).unwrap();
        assert!(s1.contains("<![CDATA[<kdenlivetitle>Hello</kdenlivetitle>]]>"));

        el.set_prop_cdata("xmldata", "<kdenlivetitle>Updated</kdenlivetitle>");
        let s2 = serialize_xml_fragment(&el).unwrap();
        assert!(s2.contains("<![CDATA[<kdenlivetitle>Updated</kdenlivetitle>]]>"));
        assert!(!s2.contains("Hello"));
    }

    #[test]
    fn resolve_resource_path_with_mlt_root_parent_and_timewarp() {
        let base = std::env::temp_dir().join(format!("kdenlive_res_{}", Uuid::new_v4().simple()));
        let root_media = base.join("media_root");
        let proj_dir = base.join("proj_dir");
        fs::create_dir_all(root_media.join("clips")).unwrap();
        fs::create_dir_all(&proj_dir).unwrap();

        let f_in_root = root_media.join("clips").join("a.mp4");
        let f_in_proj = proj_dir.join("local.wav");
        fs::write(&f_in_root, b"fake mp4").unwrap();
        fs::write(&f_in_proj, b"fake wav").unwrap();

        let proj_path = proj_dir.join("rel.kdenlive");
        let mut proj = MltProject::create_new(proj_path.clone(), 1920, 1080, 30, 1, 709, None, 2, 1);
        proj.root.set_attr("root", norm_path(&root_media));

        // 1. Relative path resolved against <mlt root="...">
        let res1 = proj.resolve_resource_path("clips/a.mp4");
        assert_eq!(res1, norm_path(&f_in_root));

        // 2. timewarp:<speed>:<relative> and <speed>:<relative> resolved cleanly
        let res_tw = proj.resolve_resource_path("timewarp:2.0:clips/a.mp4");
        assert_eq!(res_tw, norm_path(&f_in_root));
        let res_tw_std = proj.resolve_resource_path("0.5500:clips/a.mp4");
        assert_eq!(res_tw_std, norm_path(&f_in_root));

        // 3. Fallback against self.path.parent() when not under <mlt root>
        let res2 = proj.resolve_resource_path("local.wav");
        assert_eq!(res2, norm_path(&f_in_proj));

        // 4. validate() and inspect_json() report zero missing_media for relative paths & generative producers
        let mut p1 = XmlElement::with_attrs("producer", vec![("id", "p1".to_string()), ("in", "0".to_string()), ("out", "29".to_string())]);
        p1.set_prop("resource", "clips/a.mp4");
        p1.set_prop("mlt_service", "avformat-novalidate");
        proj.insert_producer(p1);

        let mut p2 = XmlElement::with_attrs("producer", vec![("id", "p2".to_string()), ("in", "0".to_string()), ("out", "29".to_string())]);
        p2.set_prop("resource", "timewarp:1.5:clips/a.mp4");
        p2.set_prop("mlt_service", "timewarp");
        proj.insert_producer(p2);

        let mut p_gen = XmlElement::with_attrs("producer", vec![("id", "gen1".to_string()), ("in", "0".to_string()), ("out", "29".to_string())]);
        p_gen.set_prop("resource", "tone");
        p_gen.set_prop("mlt_service", "tone");
        proj.insert_producer(p_gen);

        let mut p_frei = XmlElement::with_attrs("producer", vec![("id", "gen2".to_string()), ("in", "0".to_string()), ("out", "29".to_string())]);
        p_frei.set_prop("resource", "frei0r.plasma");
        p_frei.set_prop("mlt_service", "frei0r.plasma");
        proj.insert_producer(p_frei);

        let val = proj.validate(None);
        assert_eq!(val["valid"], json!(true), "unexpected validate errors: {val}");
        let insp = proj.inspect_json();
        assert!(insp["missing_media"].as_array().unwrap().is_empty(), "unexpected missing_media: {insp}");

        // 5. find_producer_by_resource matches backslash & case variations
        let backslash_path = norm_path(&f_in_root).replace('/', "\\");
        assert_eq!(proj.find_producer_by_resource(&backslash_path).map(|(id, _)| id), Some("p1".to_string()));
        #[cfg(windows)]
        {
            let upper = backslash_path.to_uppercase();
            assert_eq!(proj.find_producer_by_resource(&upper).map(|(id, _)| id), Some("p1".to_string()));
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn auto_snapshots_and_consecutive_undos() {
        let base = std::env::temp_dir().join(format!("kdenlive_undo_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let proj_path = base.join("edit_me.kdenlive");
        let p_str = proj_path.to_string_lossy().to_string();

        // Save 0: initial state (no snapshot created yet because file didn't exist)
        let mut proj = MltProject::create_new(proj_path.clone(), 1920, 1080, 30, 1, 709, None, 2, 1);
        proj.save().unwrap();
        assert_eq!(MltProject::list_snapshots(&p_str).unwrap().len(), 0);

        // Edit 1 + Save -> snapshot 1 stores state 0 (0 markers)
        proj.add_marker(1.0, "M1", 0).unwrap();
        proj.save().unwrap();
        assert_eq!(MltProject::list_snapshots(&p_str).unwrap().len(), 1);

        // Edit 2 + Save -> snapshot 2 stores state 1 (1 marker)
        proj.add_marker(2.0, "M2", 0).unwrap();
        proj.save().unwrap();
        assert_eq!(MltProject::list_snapshots(&p_str).unwrap().len(), 2);

        // Edit 3 + Save -> snapshot 3 stores state 2 (2 markers)
        proj.add_marker(3.0, "M3", 0).unwrap();
        proj.save().unwrap();
        assert_eq!(MltProject::list_snapshots(&p_str).unwrap().len(), 3);

        // First undo -> restores state 2 (2 markers), consumes snapshot 3
        let u1 = MltProject::restore_snapshot(&p_str, None, 1).unwrap();
        assert_eq!(u1["status"], json!("restored"));
        assert_eq!(u1["remaining_snapshots"], json!(2));
        let loaded1 = MltProject::load(&p_str).unwrap();
        assert_eq!(loaded1.inspect_json()["markers"].as_array().unwrap().len(), 2);

        // Second consecutive undo -> restores state 1 (1 marker), consumes snapshot 2
        let u2 = MltProject::restore_snapshot(&p_str, None, 1).unwrap();
        assert_eq!(u2["remaining_snapshots"], json!(1));
        let loaded2 = MltProject::load(&p_str).unwrap();
        assert_eq!(loaded2.inspect_json()["markers"].as_array().unwrap().len(), 1);

        // Third consecutive undo -> restores state 0 (0 markers)
        let u3 = MltProject::restore_snapshot(&p_str, None, 1).unwrap();
        assert_eq!(u3["remaining_snapshots"], json!(0));
        let loaded3 = MltProject::load(&p_str).unwrap();
        assert_eq!(loaded3.inspect_json()["markers"].as_array().unwrap().len(), 0);

        // Test cap at MAX_HISTORY_SNAPSHOTS (20)
        for i in 0..25 {
            proj.add_marker(i as f64, &format!("Cap {i}"), 0).unwrap();
            proj.save().unwrap();
        }
        assert_eq!(MltProject::list_snapshots(&p_str).unwrap().len(), MAX_HISTORY_SNAPSHOTS);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn remove_base_video_and_audio_tracks_reanchors_transitions() {
        let tmp = std::env::temp_dir().join(format!("kdenlive_reanchor_{}.kdenlive", Uuid::new_v4().simple()));
        let mut proj = MltProject::create_new(tmp, 1920, 1080, 30, 1, 709, None, 3, 3);
        // Tracks initially: V1=0, V2=1, V3=2, A1=3, A2=4, A3=5

        // Remove base video V1 (index 0)
        let (rem_v_idx, _) = proj.remove_track("track_v1").unwrap();
        assert_eq!(rem_v_idx, 0);
        // Now V2=0 (new base video), V3=1 -> V3 MUST have qtblend(a_track=0, b_track=1)
        let tr_idx = proj.main_tractor_index().unwrap();
        let XmlNode::Element(tr) = &proj.root.children[tr_idx] else { panic!("tractor missing"); };
        let has_v3_blend = tr.child_elements().any(|e| {
            e.name == "transition"
                && e.get_prop("mlt_service").as_deref() == Some("qtblend")
                && e.get_prop("a_track").as_deref() == Some("0")
                && e.get_prop("b_track").as_deref() == Some("1")
        });
        assert!(has_v3_blend, "V3 must be re-anchored to new base video track 0");

        // Now remove base audio A1 (now at index 2)
        let (rem_a_idx, _) = proj.remove_track("track_a1").unwrap();
        assert_eq!(rem_a_idx, 2);
        // Remaining tracks: V2=0, V3=1, A2=2 (new base audio), A3=3 -> A3 MUST have mix(a_track=2, b_track=3)
        let tr_idx2 = proj.main_tractor_index().unwrap();
        let XmlNode::Element(tr2) = &proj.root.children[tr_idx2] else { panic!("tractor missing"); };
        let has_a3_mix = tr2.child_elements().any(|e| {
            e.name == "transition"
                && e.get_prop("mlt_service").as_deref() == Some("mix")
                && e.get_prop("a_track").as_deref() == Some("2")
                && e.get_prop("b_track").as_deref() == Some("3")
        });
        assert!(has_a3_mix, "A3 must be re-anchored to new base audio track 2");

        let val = proj.validate(None);
        assert_eq!(val["valid"], json!(true), "validate after re-anchor: {val}");
    }

    #[test]
    fn inspect_json_filtered_summary_and_track_filter() {
        let mut proj = MltProject::create_new(PathBuf::from("filt.kdenlive"), 1920, 1080, 30, 1, 709, None, 2, 1);
        let mut p = XmlElement::with_attrs("producer", vec![("id", "t1".to_string()), ("in", "0".to_string()), ("out", "89".to_string())]);
        p.set_prop("mlt_service", "color");
        p.set_prop("resource", "0x000000ff");
        proj.insert_producer(p);
        proj.playlist_mut("track_v1").unwrap().push_child(XmlElement::with_attrs(
            "entry",
            vec![("producer", "t1".to_string()), ("in", "0".to_string()), ("out", "89".to_string())],
        ));

        let filtered = proj.inspect_json_filtered(true, Some("V1"), true);
        let tracks = filtered["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["id"], json!("track_v1"));
        assert_eq!(tracks[0]["entry_count"], json!(1));
        assert!(tracks[0].get("entries").is_none(), "summary_only must omit entries");
        assert!((tracks[0]["duration_s"].as_f64().unwrap() - 3.0).abs() < 1e-3);

        let full = proj.inspect_json();
        assert_eq!(full["tracks"].as_array().unwrap().len(), 3);
        assert!(full["tracks"][0]["entries"].is_array());
    }

    #[test]
    fn export_chapters_youtube_and_ffmetadata() {
        let mut proj = MltProject::create_new(PathBuf::from("chap.kdenlive"), 1920, 1080, 30, 1, 709, None, 1, 1);
        let mut p = XmlElement::with_attrs("producer", vec![("id", "c1".to_string()), ("in", "0".to_string()), ("out", "5399".to_string())]);
        p.set_prop("mlt_service", "color");
        p.set_prop("resource", "0x000000ff");
        proj.insert_producer(p);
        proj.playlist_mut("track_v1").unwrap().push_child(XmlElement::with_attrs(
            "entry",
            vec![("producer", "c1".to_string()), ("in", "0".to_string()), ("out", "5399".to_string())],
        ));

        proj.add_marker(85.0, "Tema 2", 0).unwrap();
        proj.add_marker(0.0, "Intro", 0).unwrap();
        proj.add_marker(150.0, "Conclusão", 1).unwrap();

        let yt = proj.export_chapters("youtube");
        assert_eq!(yt["format"], json!("youtube"));
        assert_eq!(yt["chapter_count"], json!(3));
        assert_eq!(yt["content"], json!("00:00 Intro\n01:25 Tema 2\n02:30 Conclusão"));

        let ff = proj.export_chapters("ffmetadata");
        assert_eq!(ff["format"], json!("ffmetadata"));
        let ff_str = ff["content"].as_str().unwrap();
        assert!(ff_str.starts_with(";FFMETADATA1\n"));
        assert!(ff_str.contains("[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=85000\ntitle=Intro\n"));
        assert!(ff_str.contains("START=85000\nEND=150000\ntitle=Tema 2\n"));
        assert!(ff_str.contains("START=150000\nEND=180000\ntitle=Conclusão\n"));

        // >= 1 hour uses HH:MM:SS format
        proj.add_marker(3665.0, "Bônus", 0).unwrap();
        let yt_long = proj.export_chapters("youtube");
        assert!(yt_long["content"].as_str().unwrap().contains("00:00:00 Intro"));
        assert!(yt_long["content"].as_str().unwrap().contains("01:01:05 Bônus"));
    }

    #[test]
    fn set_track_blend_mode_updates_all_scoped_segments_and_preserves_windows() {
        let mut proj = MltProject::create_new(PathBuf::from("blend_scoped.kdenlive"), 1920, 1080, 30, 1, 709, None, 2, 1);
        proj.scope_auto_blend_around(0, 1, 60, 89).unwrap();
        proj.set_track_blend_mode("track_v2", Some("track_v1"), 14).unwrap();

        let tr_idx = proj.main_tractor_index().unwrap();
        let XmlNode::Element(tr) = &proj.root.children[tr_idx] else { panic!("tractor missing"); };
        let qtblends: Vec<&XmlElement> = tr
            .child_elements()
            .filter(|e| {
                e.name == "transition"
                    && e.get_prop("mlt_service").as_deref() == Some("qtblend")
                    && e.get_prop("b_track").as_deref() == Some("1")
            })
            .collect();
        assert_eq!(qtblends.len(), 2);
        for seg in &qtblends {
            assert_eq!(seg.get_prop("compositing").as_deref(), Some("14"));
            assert_eq!(seg.get_prop("a_track").as_deref(), Some("0"));
            assert!(seg.attr("in").is_some() && seg.attr("out").is_some());
            assert_ne!(
                seg.get_prop("always_active").as_deref(),
                Some("1"),
                "scoped segment must not gain always_active=1"
            );
        }

        // Creating a brand-new blend transition (e.g. after removing existing ones) must set internal_added=237
        proj.remove_transition(None, Some("qtblend"), None, Some(1), true).unwrap();
        proj.set_track_blend_mode("track_v2", Some("track_v1"), 12).unwrap();
        let XmlNode::Element(tr2) = &proj.root.children[tr_idx] else { panic!("tractor missing"); };
        let new_blends: Vec<&XmlElement> = tr2
            .child_elements()
            .filter(|e| {
                e.name == "transition"
                    && e.get_prop("mlt_service").as_deref() == Some("qtblend")
                    && e.get_prop("b_track").as_deref() == Some("1")
            })
            .collect();
        assert_eq!(new_blends.len(), 1);
        assert_eq!(new_blends[0].get_prop("internal_added").as_deref(), Some("237"));
        assert_eq!(new_blends[0].get_prop("always_active").as_deref(), Some("1"));
    }

    #[test]
    fn add_track_uses_base_v_and_deduplicates_transition_ids() {
        // Case 1: remove + add track must never create duplicate transition IDs
        let mut proj = MltProject::create_new(PathBuf::from("dedup_tr.kdenlive"), 1920, 1080, 30, 1, 709, None, 2, 2);
        // Tracks: V1=0, V2=1, A1=2, A2=3 (has auto_blend_1, auto_mix_3)
        proj.remove_track("track_v2").unwrap();
        // Now V1=0, A1=1, A2=2 (auto_mix_3 still has id="auto_mix_3", b_track=2)
        let (_tid, idx) = proj.add_track("A3", true).unwrap();
        assert_eq!(idx, 3);
        let tr_idx = proj.main_tractor_index().unwrap();
        let XmlNode::Element(tr) = &proj.root.children[tr_idx] else { panic!("tractor missing"); };
        let ids: Vec<&str> = tr
            .child_elements()
            .filter(|e| e.name == "transition")
            .filter_map(|e| e.attr("id"))
            .collect();
        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(ids.len(), unique.len(), "duplicate transition IDs found: {ids:?}");

        // Case 2: GUI project without black_track where A1 is at index 0 and V1 is at index 1
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<mlt LC_NUMERIC="C" producer="main_tractor">
  <profile width="1920" height="1080" frame_rate_num="30" frame_rate_den="1"/>
  <playlist id="main_bin"/>
  <playlist id="track_a1"><property name="kdenlive:audio_track">1</property></playlist>
  <playlist id="track_v1"/>
  <tractor id="main_tractor" in="0" out="0">
    <property name="kdenlive:projectTractor">1</property>
    <track hide="video" producer="track_a1"/>
    <track hide="audio" producer="track_v1"/>
  </tractor>
</mlt>"#;
        let mut audio_first = MltProject {
            path: PathBuf::from("audio_first.kdenlive"),
            root: parse_xml(xml).unwrap(),
        };
        let (_v2_id, v2_idx) = audio_first.add_track("V2", false).unwrap();
        assert_eq!(v2_idx, 2);
        let ti = audio_first.main_tractor_index().unwrap();
        let XmlNode::Element(tr_af) = &audio_first.root.children[ti] else { panic!("tractor missing"); };
        let blend = tr_af
            .child_elements()
            .find(|e| e.name == "transition" && e.get_prop("mlt_service").as_deref() == Some("qtblend"))
            .expect("qtblend must exist for V2");
        assert_eq!(blend.get_prop("a_track").as_deref(), Some("1"), "base_v must be first video track (1), not audio track (0)");
        assert_eq!(blend.get_prop("b_track").as_deref(), Some("2"));
    }

    #[test]
    fn update_timeline_length_updates_black_track_length_and_inspect_durations() {
        let mut proj = gui_multi_tractor_fixture();
        // Add a 10s (300 frames) clip on audio playlist0 while video playlist2 is 3s (90 frames)
        let mut ap = XmlElement::with_attrs("producer", vec![("id", "aud1".to_string()), ("in", "0".to_string()), ("out", "299".to_string())]);
        ap.set_prop("mlt_service", "tone");
        ap.set_prop("length", "300");
        proj.insert_producer(ap);
        proj.playlist_mut("playlist0").unwrap().push_child(XmlElement::with_attrs(
            "entry",
            vec![("producer", "aud1".to_string()), ("in", "0".to_string()), ("out", "299".to_string())],
        ));

        let insp = proj.inspect_json();
        assert!((insp["video_duration_s"].as_f64().unwrap() - 3.0).abs() < 1e-3);
        assert!((insp["total_duration_s"].as_f64().unwrap() - 3.0).abs() < 1e-3);
        assert!((insp["max_track_duration_s"].as_f64().unwrap() - 10.0).abs() < 1e-3);

        // Expand video playlist2 to 20s (600 frames) and verify black_track <property name="length"> updates
        let mut vp = XmlElement::with_attrs("producer", vec![("id", "vid_long".to_string()), ("in", "0".to_string()), ("out", "599".to_string())]);
        vp.set_prop("mlt_service", "color");
        vp.set_prop("length", "600");
        proj.insert_producer(vp);
        proj.playlist_mut("playlist2").unwrap().push_child(XmlElement::with_attrs(
            "entry",
            vec![("producer", "vid_long".to_string()), ("in", "0".to_string()), ("out", "599".to_string())],
        ));
        proj.update_timeline_length();
        let black = proj.find_producer("black_track").unwrap();
        // playlist2 now has 90 + 600 = 690 frames (23.0s)
        assert_eq!(black.get_prop("length").as_deref(), Some("690"));
    }

    #[test]
    fn remove_track_blocks_last_video_even_with_nonempty_secondary_playlist() {
        let mut proj = gui_multi_tractor_fixture();
        // Remove V2 first so only 1 video track (tractor1 = playlist2 + playlist3) remains
        proj.remove_track("playlist4").unwrap();
        // Put a same-track mix entry into secondary playlist3
        proj.playlist_mut("playlist3").unwrap().push_child(XmlElement::with_attrs(
            "entry",
            vec![("producer", "title1".to_string()), ("in", "0".to_string()), ("out", "29".to_string())],
        ));
        // Attempting to remove the last remaining video track must fail!
        let err = proj.remove_track("playlist2").unwrap_err();
        assert!(err.message.contains("última faixa de vídeo"));
    }

    #[test]
    fn resolve_track_id_prioritizes_exact_id_then_track_name_then_alias() {
        let mut proj = MltProject::create_new(PathBuf::from("prio.kdenlive"), 1920, 1080, 30, 1, 709, None, 2, 1);
        proj.set_track_state("track_v1", Some("Main"), None, None, None).unwrap();
        proj.set_track_state("track_v2", Some("V1"), None, None, None).unwrap();
        // Exact playlist ID wins first
        assert_eq!(proj.resolve_track_id("track_v1").unwrap(), "track_v1");
        // kdenlive:track_name "V1" on track_v2 wins over flat_alias track_v1
        assert_eq!(proj.resolve_track_id("V1").unwrap(), "track_v2");
        assert_eq!(proj.resolve_track_id("Main").unwrap(), "track_v1");
    }

    #[test]
    fn add_track_appends_after_all_existing_tracks_without_shifting_audio_indices() {
        let mut proj = MltProject::create_new(PathBuf::from("multi.kdenlive"), 1920, 1080, 30, 1, 709, None, 2, 2);
        let (v3, idx3) = proj.add_track("V3", false).unwrap();
        let (v4, idx4) = proj.add_track("V4", false).unwrap();
        assert_eq!(idx3, 4);
        assert_eq!(idx4, 5);
        assert_eq!(proj.track_tractor_index("track_v1"), Some(0));
        assert_eq!(proj.track_tractor_index("track_v2"), Some(1));
        assert_eq!(proj.track_tractor_index("track_a1"), Some(2));
        assert_eq!(proj.track_tractor_index("track_a2"), Some(3));
        assert_eq!(proj.track_tractor_index(&v3), Some(4));
        assert_eq!(proj.track_tractor_index(&v4), Some(5));
        let ti = proj.main_tractor_index().unwrap();
        let XmlNode::Element(tr) = &proj.root.children[ti] else { panic!("tractor missing"); };
        let has_blend = |b: &str| {
            tr.child_elements().any(|e| {
                e.name == "transition"
                    && e.get_prop("mlt_service").as_deref() == Some("qtblend")
                    && e.get_prop("a_track").as_deref() == Some("0")
                    && e.get_prop("b_track").as_deref() == Some(b)
            })
        };
        assert!(has_blend("1"));
        assert!(has_blend("4"));
        assert!(has_blend("5"));
    }

    #[test]
    fn parse_srt_handles_bom_and_whitespace_blank_lines() {
        let sample = "\u{FEFF}1\r\n00:00:01,000 --> 00:00:02,000\r\nPrimeiro\r\n   \r\n2\r\n00:00:03,000 --> 00:00:04,500\r\nSegundo\r\n";
        let cues = parse_srt(sample);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Primeiro");
        assert_eq!(cues[1].text, "Segundo");
    }

    #[test]
    fn parse_xml_ignores_whitespace_around_property_cdata() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<mlt>
  <producer id="t1">
    <property name="xmldata">
      <![CDATA[<kdenlivetitle><content>Hi</content></kdenlivetitle>]]>
    </property>
  </producer>
</mlt>"#;
        let root = parse_xml(xml).unwrap();
        let prod = root.find_child_with_attr("producer", "id", "t1").unwrap();
        assert_eq!(
            prod.get_prop("xmldata").as_deref(),
            Some("<kdenlivetitle><content>Hi</content></kdenlivetitle>")
        );
    }

    #[test]
    fn restore_snapshot_rotates_redo_backups() {
        let base = std::env::temp_dir().join(format!("kdenlive_redo_rot_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let proj_path = base.join("redo.kdenlive");
        let p_str = proj_path.to_string_lossy().to_string();

        let mut proj = MltProject::create_new(proj_path.clone(), 1920, 1080, 30, 1, 709, None, 1, 1);
        proj.save().unwrap();
        for i in 0..23 {
            proj.add_marker(i as f64, &format!("Step {i}"), 0).unwrap();
            proj.save().unwrap();
            MltProject::restore_snapshot(&p_str, None, 1).unwrap();
            proj = MltProject::load(&p_str).unwrap();
        }
        let redo_dir = MltProject::history_dir(&proj_path).join(".redo");
        let redo_count = collect_snapshots_sorted(&redo_dir).len();
        assert!(redo_count <= MAX_HISTORY_SNAPSHOTS, "redo_count={redo_count} exceeded {MAX_HISTORY_SNAPSHOTS}");
        assert_eq!(redo_count, MAX_HISTORY_SNAPSHOTS);
        let _ = fs::remove_dir_all(&base);
    }
}
