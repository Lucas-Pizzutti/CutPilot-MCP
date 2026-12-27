use crate::effects::installed_filter_set;
use crate::error::{AppError, AppResult};
use crate::media::detect_silence;
use crate::mlt::{
    parse_xml, parse_xml_time, serialize_xml_fragment, split_timewarp_resource, MltProject,
    XmlElement, XmlNode,
};
use crate::timecode::{
    exclusive_end_to_inclusive_out, frames_to_seconds, linear_to_db, parse_time_value,
    seconds_to_frames,
};
use crate::tools::{opt_bool, opt_f64, opt_str, push_filter_to_target, req_str};
use serde_json::{json, Value};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Linked A/V entry resolution (for split / trim / remove / move)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct EntryFingerprint {
    pub producer: String,
    pub in_f: u64,
    pub out_f: u64,
    pub start_f: u64,
    pub is_entry: bool,
}

/// Computes the timeline start frame and frame range of `entry_index` in `pl_id`.
pub fn capture_entry_fingerprint(proj: &MltProject, pl_id: &str, entry_idx: usize) -> Option<EntryFingerprint> {
    let fps = proj.fps();
    let pl = proj.root.find_child_with_attr("playlist", "id", pl_id)?;
    let mut cursor_f = 0u64;
    let mut cur_idx = 0usize;
    for child in pl.child_elements() {
        match child.name.as_str() {
            "blank" => {
                let len_f = child
                    .attr("length")
                    .map(|s| seconds_to_frames(parse_xml_time(s, fps), fps))
                    .unwrap_or(0);
                if cur_idx == entry_idx {
                    return Some(EntryFingerprint {
                        producer: String::new(),
                        in_f: 0,
                        out_f: len_f.saturating_sub(1),
                        start_f: cursor_f,
                        is_entry: false,
                    });
                }
                cursor_f += len_f;
                cur_idx += 1;
            }
            "entry" => {
                let (in_f, out_f) = proj.entry_frame_range(child);
                let dur_f = out_f.saturating_sub(in_f) + 1;
                if cur_idx == entry_idx {
                    return Some(EntryFingerprint {
                        producer: child.attr("producer").unwrap_or("").to_string(),
                        in_f,
                        out_f,
                        start_f: cursor_f,
                        is_entry: true,
                    });
                }
                cursor_f += dur_f;
                cur_idx += 1;
            }
            _ => {}
        }
    }
    None
}

/// Resolves linked `(playlist_id, entry_index)` pairs based on `linked_tracks` or `auto_link`.
pub fn find_linked_targets(
    proj: &MltProject,
    primary_pl_id: &str,
    primary_idx: usize,
    fp: &EntryFingerprint,
    args: &Value,
) -> AppResult<Vec<(String, usize)>> {
    let explicit_tracks: Option<Vec<String>> = args
        .get("linked_tracks")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        });
    let auto_link = opt_bool(args, "auto_link", false);

    let is_explicit = explicit_tracks.is_some();
    let candidate_ids: Vec<String> = if let Some(list) = explicit_tracks {
        let mut out = Vec::new();
        for t in list {
            let resolved = proj.resolve_track_id(&t)?;
            if resolved != primary_pl_id && !out.contains(&resolved) {
                out.push(resolved);
            }
        }
        out
    } else if auto_link {
        let primary_is_audio = proj.is_track_audio(primary_pl_id);
        proj.root
            .child_elements()
            .filter(|e| e.name == "playlist")
            .filter_map(|e| e.attr("id"))
            .filter(|&id| {
                id != "main_bin"
                    && id != primary_pl_id
                    && !proj.is_internal_secondary_playlist(id)
                    && proj.is_track_audio(id) != primary_is_audio
            })
            .map(String::from)
            .collect()
    } else {
        return Ok(Vec::new());
    };

    let fps = proj.fps();
    let mut matches = Vec::new();

    for cand_id in candidate_ids {
        let Some(pl) = proj.root.find_child_with_attr("playlist", "id", &cand_id) else {
            continue;
        };
        let mut cursor_f = 0u64;
        let mut cur_idx = 0usize;
        let mut exact_match: Option<usize> = None;
        let mut aligned_match: Option<usize> = None;
        let primary_resource = if !fp.producer.is_empty() {
            proj.find_producer(&fp.producer)
                .and_then(|p| p.get_prop("resource"))
                .map(|r| r.replace('\\', "/").to_lowercase())
        } else {
            None
        };

        for child in pl.child_elements() {
            match child.name.as_str() {
                "blank" => {
                    let len_f = child
                        .attr("length")
                        .map(|s| seconds_to_frames(parse_xml_time(s, fps), fps))
                        .unwrap_or(0);
                    if !fp.is_entry && cur_idx == primary_idx && cursor_f.abs_diff(fp.start_f) <= 2 {
                        aligned_match = Some(cur_idx);
                    }
                    cursor_f += len_f;
                    cur_idx += 1;
                }
                "entry" => {
                    let (in_f, out_f) = proj.entry_frame_range(child);
                    let dur_f = out_f.saturating_sub(in_f) + 1;
                    let prod = child.attr("producer").unwrap_or("");
                    let start_close = cursor_f.abs_diff(fp.start_f) <= 2;
                    let same_resource = if let Some(ref pr) = primary_resource {
                        proj.find_producer(prod)
                            .and_then(|p| p.get_prop("resource"))
                            .map(|r| r.replace('\\', "/").to_lowercase() == *pr)
                            .unwrap_or(false)
                    } else {
                        false
                    };

                    if fp.is_entry
                        && ((!fp.producer.is_empty() && prod == fp.producer) || same_resource)
                        && in_f == fp.in_f
                        && out_f == fp.out_f
                        && start_close
                    {
                        exact_match = Some(cur_idx);
                        break;
                    }
                    if fp.is_entry && start_close && aligned_match.is_none() {
                        aligned_match = Some(cur_idx);
                    }
                    cursor_f += dur_f;
                    cur_idx += 1;
                }
                _ => {}
            }
        }

        if let Some(m) = exact_match.or(if is_explicit { aligned_match } else { None }) {
            matches.push((cand_id, m));
        }
    }

    Ok(matches)
}

// ---------------------------------------------------------------------------
// Native kdenlivetitle XML builder, producer & updater (CDATA-preserving)
// ---------------------------------------------------------------------------

/// Converts `#AARRGGBB`, `#RRGGBB`, `#ARGB`, `#RGB`, named colors or existing `r,g,b,a`
/// into Qt/Kdenlive `r,g,b,a` format (0..255).
pub fn hex_to_qt_rgba(color: &str) -> String {
    let raw = color.trim();
    // Already "r,g,b,a"
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok()) {
        return parts.join(",");
    }
    if parts.len() == 3 && parts.iter().all(|p| p.parse::<u8>().is_ok()) {
        return format!("{},{},{},255", parts[0], parts[1], parts[2]);
    }
    if let Some(hex) = raw.strip_prefix('#').or_else(|| raw.strip_prefix("0x")).or_else(|| raw.strip_prefix("0X")) {
        let h = hex.trim();
        let parse_byte = |s: &str| u8::from_str_radix(s, 16).ok();
        match h.len() {
            8 => {
                // #AARRGGBB (Qt / MLT qtext convention)
                if let (Some(a), Some(r), Some(g), Some(b)) = (
                    parse_byte(&h[0..2]),
                    parse_byte(&h[2..4]),
                    parse_byte(&h[4..6]),
                    parse_byte(&h[6..8]),
                ) {
                    return format!("{r},{g},{b},{a}");
                }
            }
            6 => {
                // #RRGGBB
                if let (Some(r), Some(g), Some(b)) = (
                    parse_byte(&h[0..2]),
                    parse_byte(&h[2..4]),
                    parse_byte(&h[4..6]),
                ) {
                    return format!("{r},{g},{b},255");
                }
            }
            4 => {
                // #ARGB
                let expand = |ch: &str| u8::from_str_radix(ch, 16).ok().map(|v| v * 17);
                if let (Some(a), Some(r), Some(g), Some(b)) = (
                    expand(&h[0..1]),
                    expand(&h[1..2]),
                    expand(&h[2..3]),
                    expand(&h[3..4]),
                ) {
                    return format!("{r},{g},{b},{a}");
                }
            }
            3 => {
                // #RGB
                let expand = |ch: &str| u8::from_str_radix(ch, 16).ok().map(|v| v * 17);
                if let (Some(r), Some(g), Some(b)) = (
                    expand(&h[0..1]),
                    expand(&h[1..2]),
                    expand(&h[2..3]),
                ) {
                    return format!("{r},{g},{b},255");
                }
            }
            _ => {}
        }
    }
    match raw.to_lowercase().as_str() {
        "black" => "0,0,0,255".to_string(),
        "transparent" | "none" => "0,0,0,0".to_string(),
        "red" => "255,0,0,255".to_string(),
        "green" => "0,255,0,255".to_string(),
        "blue" => "0,0,255,255".to_string(),
        "yellow" => "255,255,0,255".to_string(),
        "cyan" => "0,255,255,255".to_string(),
        "magenta" => "255,0,255,255".to_string(),
        _ => "255,255,255,255".to_string(),
    }
}

fn halign_to_qt(halign: &str) -> i32 {
    match halign.trim().to_lowercase().as_str() {
        "left" => 1,
        "right" => 2,
        "justify" => 8,
        _ => 4, // Qt::AlignHCenter
    }
}

fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn compute_title_box_and_pos(
    width: u32,
    height: u32,
    text: &str,
    font_size: i32,
    halign: &str,
    valign: &str,
) -> (u32, u32, u32, u32) {
    let px = font_size.max(8) as f64;
    let lines: Vec<&str> = text.lines().collect();
    let line_count = lines.len().max(1) as f64;
    let max_chars = lines
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(1)
        .max(1) as f64;

    let margin_x = ((width as f64) * 0.05).round() as u32;
    let margin_y = ((height as f64) * 0.08).round() as u32;
    let max_w = width.saturating_sub(margin_x.saturating_mul(2)).max(64);
    let box_w = ((max_chars * px * 0.6).round() as u32).clamp(64, max_w);
    let box_h = ((line_count * px * 1.35).round() as u32).max(px.round() as u32);

    let x = match halign.trim().to_lowercase().as_str() {
        "left" => margin_x,
        "right" => width.saturating_sub(box_w.saturating_add(margin_x)),
        _ => width.saturating_sub(box_w) / 2,
    };
    let y = match valign.trim().to_lowercase().as_str() {
        "top" => margin_y,
        "bottom" => height.saturating_sub(box_h.saturating_add(margin_y)),
        _ => height.saturating_sub(box_h) / 2,
    };
    (x, y, box_w, box_h)
}

#[allow(clippy::too_many_arguments)]
fn build_kdenlivetitle_xml_with_duration(
    width: u32,
    height: u32,
    duration_frames: u64,
    text: &str,
    font_family: &str,
    font_size: i32,
    color: &str,
    bg_color: &str,
    outline: i32,
    outline_color: &str,
    halign: &str,
    valign: &str,
) -> String {
    let dur = duration_frames.max(1);
    let out = dur.saturating_sub(1);
    let px = font_size.max(8);
    let ol = outline.max(0);
    let fg_rgba = hex_to_qt_rgba(color);
    let bg_rgba = hex_to_qt_rgba(bg_color);
    let ol_rgba = hex_to_qt_rgba(outline_color);
    let align_qt = halign_to_qt(halign);
    let (x, y, box_w, box_h) = compute_title_box_and_pos(width, height, text, px, halign, valign);
    let esc_font = escape_xml_attr(font_family);
    let esc_text = escape_xml_text(text);

    format!(
        "<kdenlivetitle duration=\"{dur}\" LC_NUMERIC=\"C\" width=\"{width}\" height=\"{height}\" out=\"{out}\">\n \
         <item type=\"QGraphicsTextItem\" z-index=\"1\">\n  \
          <position x=\"{x}\" y=\"{y}\">\n   \
           <transform>1,0,0,0,1,0,0,0,1</transform>\n  \
          </position>\n  \
          <content line-spacing=\"0\" shadow=\"0;#64000000;3;3;3\" font-underline=\"0\" box-height=\"{box_h}\" font=\"{esc_font}\" letter-spacing=\"0\" font-pixel-size=\"{px}\" font-italic=\"0\" typewriter=\"0;2;1;0;0\" alignment=\"{align_qt}\" font-weight=\"50\" box-width=\"{box_w}\" font-color=\"{fg_rgba}\" font-outline=\"{ol}\" font-outline-color=\"{ol_rgba}\">{esc_text}</content>\n \
         </item>\n \
         <startviewport rect=\"0,0,{width},{height}\"/>\n \
         <endviewport rect=\"0,0,{width},{height}\"/>\n \
         <background color=\"{bg_rgba}\"/>\n\
         </kdenlivetitle>"
    )
}

/// Builds a native Kdenlive GUI-editable `<kdenlivetitle>` XML string.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn build_kdenlivetitle_xml(
    width: u32,
    height: u32,
    text: &str,
    font_family: &str,
    font_size: i32,
    color: &str,
    bg_color: &str,
    outline: i32,
    outline_color: &str,
    halign: &str,
    valign: &str,
) -> String {
    build_kdenlivetitle_xml_with_duration(
        width,
        height,
        150,
        text,
        font_family,
        font_size,
        color,
        bg_color,
        outline,
        outline_color,
        halign,
        valign,
    )
}

/// Creates a native `kdenlivetitle` `<producer>` element with `xmldata` stored as `CDATA`.
#[allow(clippy::too_many_arguments)]
pub fn create_kdenlivetitle_producer(
    proj: &MltProject,
    pid: &str,
    frame_count: u64,
    text: &str,
    font_family: &str,
    font_size: i32,
    color: &str,
    bg_color: &str,
    outline: i32,
    outline_color: &str,
    halign: &str,
    valign: &str,
) -> XmlElement {
    let frames = frame_count.max(1);
    let out_f = frames.saturating_sub(1).to_string();
    let preview_name: String = text.chars().take(24).collect();
    let xmldata = build_kdenlivetitle_xml_with_duration(
        proj.width(),
        proj.height(),
        frames,
        text,
        font_family,
        font_size,
        color,
        bg_color,
        outline,
        outline_color,
        halign,
        valign,
    );

    let mut prod = XmlElement::with_attrs(
        "producer",
        vec![
            ("id", pid.to_string()),
            ("in", "0".to_string()),
            ("out", out_f),
        ],
    );
    prod.set_prop("length", frames.to_string());
    prod.set_prop("eof", "pause");
    prod.set_prop("resource", "");
    prod.set_prop("mlt_service", "kdenlivetitle");
    prod.set_prop("kdenlive:clipname", format!("Título: {preview_name}"));
    prod.set_prop("kdenlive:clip_type", "2");
    prod.set_prop("kdenlive:duration", frames.to_string());
    prod.set_prop("force_reload", "0");
    prod.set_prop_cdata("xmldata", xmldata);
    prod
}

// ---------------------------------------------------------------------------
// kdenlive_update_title (supports both qtext and kdenlivetitle preserving CDATA)
// ---------------------------------------------------------------------------

pub fn update_title_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let pid = req_str(args, "producer_id")?;
    let (proj_w, proj_h) = (proj.width(), proj.height());
    let prod = proj
        .find_producer_mut(pid)
        .ok_or_else(|| AppError::not_found(format!("Producer '{pid}' não encontrado.")))?;

    let svc = prod.get_prop("mlt_service").unwrap_or_default();
    match svc.as_str() {
        "qtext" => {
            let mut updated_fields: Vec<&str> = Vec::new();
            if let Some(text) = args.get("text").and_then(Value::as_str) {
                prod.set_prop("text", text);
                let preview: String = text.chars().take(24).collect();
                prod.set_prop("kdenlive:clipname", format!("Texto: {preview}"));
                updated_fields.push("text");
            }
            if let Some(size) = args.get("font_size").and_then(Value::as_i64) {
                prod.set_prop("size", size.max(8).to_string());
                updated_fields.push("font_size");
            }
            if let Some(family) = opt_str(args, "font_family") {
                prod.set_prop("family", family);
                updated_fields.push("font_family");
            }
            if let Some(color) = opt_str(args, "color") {
                prod.set_prop("fgcolour", color);
                updated_fields.push("color");
            }
            if let Some(bg) = opt_str(args, "bg_color") {
                prod.set_prop("bgcolour", bg);
                updated_fields.push("bg_color");
            }
            if let Some(outline) = args.get("outline").and_then(Value::as_i64) {
                prod.set_prop("outline", outline.max(0).to_string());
                updated_fields.push("outline");
            }
            if let Some(ol_color) = opt_str(args, "outline_color") {
                prod.set_prop("olcolour", ol_color);
                updated_fields.push("outline_color");
            }
            if let Some(ha) = opt_str(args, "halign") {
                prod.set_prop("halign", ha);
                updated_fields.push("halign");
            }
            if let Some(va) = opt_str(args, "valign") {
                prod.set_prop("valign", va);
                updated_fields.push("valign");
            }

            if updated_fields.is_empty() {
                return Err(AppError::invalid_arg(
                    "Informe ao menos um campo para atualizar (text, font_size, font_family, color, bg_color, outline, outline_color, halign, valign).",
                ));
            }

            Ok(json!({
                "status": "title_updated",
                "producer_id": pid,
                "mlt_service": "qtext",
                "updated_fields": updated_fields,
                "text": prod.get_prop("text").unwrap_or_default(),
            }))
        }
        "kdenlivetitle" => {
            let xmldata = prod
                .get_prop("xmldata")
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    AppError::xml(format!(
                        "Producer kdenlivetitle '{pid}' não possui propriedade 'xmldata'."
                    ))
                })?;
            let mut title_root = parse_xml(&xmldata)?;
            let canvas_w = title_root
                .attr("width")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(proj_w);
            let canvas_h = title_root
                .attr("height")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(proj_h);

            let mut updated_fields: Vec<&str> = Vec::new();
            let mut final_text = String::new();

            // Find primary text item: prefer type="QGraphicsTextItem", fallback to first item containing <content>
            let item_pos = title_root
                .children
                .iter()
                .position(|n| {
                    matches!(n, XmlNode::Element(el) if el.name == "item" && el.attr("type") == Some("QGraphicsTextItem"))
                })
                .or_else(|| {
                    title_root.children.iter().position(|n| {
                        matches!(n, XmlNode::Element(el) if el.name == "item" && el.find_child("content").is_some())
                    })
                });

            let mut new_clipname: Option<String> = None;
            let ha_opt = opt_str(args, "halign");
            let va_opt = opt_str(args, "valign");

            if let Some(idx) = item_pos {
                if let Some(XmlNode::Element(item)) = title_root.children.get_mut(idx) {
                    // Ensure <content> exists
                    if item.find_child("content").is_none() {
                        item.push_child(XmlElement::new("content"));
                    }
                    let mut effective_font_size: i32 = 64;
                    if let Some(content) = item.child_elements_mut().find(|e| e.name == "content") {
                        if let Some(text) = args.get("text").and_then(Value::as_str) {
                            content.set_text(text);
                            let preview: String = text.chars().take(24).collect();
                            new_clipname = Some(format!("Título: {preview}"));
                            updated_fields.push("text");
                        }
                        final_text = content.text_content();

                        if let Some(size) = args.get("font_size").and_then(Value::as_i64) {
                            let s = size.max(8) as i32;
                            content.set_attr("font-pixel-size", s.to_string());
                            effective_font_size = s;
                            updated_fields.push("font_size");
                        } else if let Some(cur_sz) = content
                            .attr("font-pixel-size")
                            .and_then(|s| s.parse::<i32>().ok())
                        {
                            effective_font_size = cur_sz;
                        }

                        if let Some(family) = opt_str(args, "font_family") {
                            content.set_attr("font", family);
                            updated_fields.push("font_family");
                        }
                        if let Some(color) = opt_str(args, "color") {
                            content.set_attr("font-color", hex_to_qt_rgba(color));
                            updated_fields.push("color");
                        }
                        if let Some(outline) = args.get("outline").and_then(Value::as_i64) {
                            content.set_attr("font-outline", outline.max(0).to_string());
                            updated_fields.push("outline");
                        }
                        if let Some(ol_color) = opt_str(args, "outline_color") {
                            content.set_attr("font-outline-color", hex_to_qt_rgba(ol_color));
                            updated_fields.push("outline_color");
                        }
                        if let Some(ha) = ha_opt {
                            content.set_attr("alignment", halign_to_qt(ha).to_string());
                            updated_fields.push("halign");
                        }
                        if va_opt.is_some() {
                            updated_fields.push("valign");
                        }
                    }

                    // Recalculate box dimensions whenever text, font_size, or alignment changes;
                    // update <position> x/y only when halign/valign is explicitly requested.
                    let text_or_size_changed =
                        updated_fields.contains(&"text") || updated_fields.contains(&"font_size");
                    if text_or_size_changed || ha_opt.is_some() || va_opt.is_some() {
                        let (new_x, new_y, box_w, box_h) = compute_title_box_and_pos(
                            canvas_w,
                            canvas_h,
                            &final_text,
                            effective_font_size,
                            ha_opt.unwrap_or("center"),
                            va_opt.unwrap_or("middle"),
                        );
                        if let Some(content) = item.child_elements_mut().find(|e| e.name == "content") {
                            content.set_attr("box-width", box_w.to_string());
                            content.set_attr("box-height", box_h.to_string());
                        }
                        if ha_opt.is_some() || va_opt.is_some() {
                            let pos_idx = item
                                .children
                                .iter()
                                .position(|n| matches!(n, XmlNode::Element(e) if e.name == "position"));
                            if let Some(pi) = pos_idx {
                                if let Some(XmlNode::Element(pos_el)) = item.children.get_mut(pi) {
                                    if ha_opt.is_some() {
                                        pos_el.set_attr("x", new_x.to_string());
                                    }
                                    if va_opt.is_some() {
                                        pos_el.set_attr("y", new_y.to_string());
                                    }
                                }
                            } else {
                                let mut pos_el = XmlElement::with_attrs(
                                    "position",
                                    vec![("x", new_x.to_string()), ("y", new_y.to_string())],
                                );
                                let mut tf = XmlElement::new("transform");
                                tf.set_text("1,0,0,0,1,0,0,0,1");
                                pos_el.push_child(tf);
                                item.children.insert(0, XmlNode::Element(pos_el));
                            }
                        }
                    }
                }
            } else if let Some(text) = args.get("text").and_then(Value::as_str) {
                // Minimal <kdenlivetitle><content>...</content></kdenlivetitle> fallback
                if let Some(content) = title_root.child_elements_mut().find(|e| e.name == "content") {
                    content.set_text(text);
                    final_text = text.to_string();
                    let preview: String = text.chars().take(24).collect();
                    new_clipname = Some(format!("Título: {preview}"));
                    updated_fields.push("text");
                }
            }

            if let Some(bg) = opt_str(args, "bg_color") {
                let bg_rgba = hex_to_qt_rgba(bg);
                let bg_idx = title_root
                    .children
                    .iter()
                    .position(|n| matches!(n, XmlNode::Element(e) if e.name == "background"));
                if let Some(bi) = bg_idx {
                    if let Some(XmlNode::Element(bg_el)) = title_root.children.get_mut(bi) {
                        bg_el.set_attr("color", bg_rgba);
                    }
                } else {
                    title_root.push_child(XmlElement::with_attrs(
                        "background",
                        vec![("color", bg_rgba)],
                    ));
                }
                updated_fields.push("bg_color");
            }

            if updated_fields.is_empty() {
                return Err(AppError::invalid_arg(
                    "Informe ao menos um campo para atualizar (text, font_size, font_family, color, bg_color, outline, outline_color, halign, valign).",
                ));
            }

            if let Some(cn) = new_clipname {
                prod.set_prop("kdenlive:clipname", cn);
            }
            let updated_xml = serialize_xml_fragment(&title_root)?;
            prod.set_prop_cdata("xmldata", updated_xml);

            Ok(json!({
                "status": "title_updated",
                "producer_id": pid,
                "mlt_service": "kdenlivetitle",
                "updated_fields": updated_fields,
                "text": final_text,
            }))
        }
        other => Err(AppError::invalid_arg(format!(
            "Producer '{pid}' tem mlt_service='{other}', não é um título 'qtext' ou 'kdenlivetitle'."
        ))),
    }
}

// ---------------------------------------------------------------------------
// kdenlive_add_fade (1-call video/audio fade-in & fade-out)
// ---------------------------------------------------------------------------

pub fn add_fade_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);
    let all_clips = opt_bool(args, "all_clips", false);
    let fade_in_s = opt_f64(args, "fade_in_s", 0.0).max(0.0);
    let fade_out_s = opt_f64(args, "fade_out_s", 0.0).max(0.0);
    if fade_in_s <= 0.001 && fade_out_s <= 0.001 {
        return Err(AppError::invalid_arg("Informe fade_in_s > 0 e/ou fade_out_s > 0."));
    }

    if all_clips && entry_idx_opt.is_none() {
        let clip_indices: Vec<usize> = {
            let pl = proj
                .root
                .find_child_with_attr("playlist", "id", &pl_id)
                .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
            pl.playlist_item_indices()
                .into_iter()
                .enumerate()
                .filter_map(|(item_idx, raw_idx)| match pl.children.get(raw_idx) {
                    Some(XmlNode::Element(el)) if el.name == "entry" => Some(item_idx),
                    _ => None,
                })
                .collect()
        };
        if clip_indices.is_empty() {
            return Err(AppError::invalid_arg(format!(
                "Faixa '{pl_id}' não possui clipes ('entry') para aplicar fade."
            )));
        }
        let mut applied = Vec::with_capacity(clip_indices.len());
        for idx in clip_indices {
            let mut single = args.clone();
            if let Some(obj) = single.as_object_mut() {
                obj.insert("entry_index".to_string(), json!(idx));
                obj.insert("all_clips".to_string(), json!(false));
            }
            let r = add_fade_op(proj, &single)?;
            applied.push(json!({
                "entry_index": idx,
                "filter_id": r.get("filter_id"),
            }));
        }
        return Ok(json!({
            "status": "fades_added_all_clips",
            "track": pl_id,
            "all_clips": true,
            "clips_updated": applied.len(),
            "fade_in_s": fade_in_s,
            "fade_out_s": fade_out_s,
            "applied": applied,
        }));
    }

    let is_audio_track = proj.is_track_audio(&pl_id);
    let (in_f, out_f) = {
        let pl = proj
            .root
            .find_child_with_attr("playlist", "id", &pl_id)
            .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
        let (start_f, end_f) = if let Some(idx) = entry_idx_opt {
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
            })?;
            match pl.children.get(raw_idx) {
                Some(XmlNode::Element(el)) if el.name == "entry" => proj.entry_frame_range(el),
                _ => return Err(AppError::invalid_arg(format!("entry_index {idx} não é um clipe ('entry')."))),
            }
        } else {
            let dur_s = proj.playlist_duration(&pl_id);
            if dur_s <= 0.0 {
                return Err(AppError::invalid_arg(format!("Faixa '{pl_id}' está vazia.")));
            }
            let total_f = seconds_to_frames(dur_s, fps).max(1);
            (0, total_f.saturating_sub(1))
        };
        (start_f, end_f)
    };

    let kind = opt_str(args, "kind")
        .map(|s| s.to_lowercase())
        .unwrap_or_else(|| if is_audio_track { "audio".to_string() } else { "video".to_string() });
    let service = match kind.as_str() {
        "audio" => "volume",
        "video" => "brightness",
        other => return Err(AppError::invalid_arg(format!("kind inválido: '{other}'. Use 'video' ou 'audio'."))),
    };

    let peak = opt_f64(args, "peak_level", 1.0).max(0.0);
    let is_audio = service == "volume";
    let silence_val = if is_audio { "-70.00".to_string() } else { "0".to_string() };
    let peak_val = if is_audio {
        format!("{:.2}", linear_to_db(peak))
    } else {
        format!("{peak:.3}")
    };
    let fi_frames = seconds_to_frames(fade_in_s, fps);
    let fo_frames = seconds_to_frames(fade_out_s, fps);

    let fi_end = in_f.saturating_add(fi_frames).min(out_f);
    let fo_start = out_f.saturating_sub(fo_frames).max(in_f);

    let mut kf_parts: Vec<(u64, String)> = Vec::new();
    if fi_frames > 0 && fi_end > in_f {
        kf_parts.push((in_f, silence_val.clone()));
        kf_parts.push((fi_end, peak_val.clone()));
    } else {
        kf_parts.push((in_f, peak_val.clone()));
    }
    if fo_frames > 0 && out_f > in_f {
        if fo_start > fi_end {
            kf_parts.push((fo_start, peak_val));
        }
        kf_parts.push((out_f, silence_val));
    }

    // Deduplicate same-frame points keeping the latest value
    let mut dedup: Vec<(u64, String)> = Vec::new();
    for (f, v) in kf_parts {
        if let Some(last) = dedup.last_mut() {
            if last.0 == f {
                last.1 = v;
                continue;
            }
        }
        dedup.push((f, v));
    }
    let expr = dedup
        .iter()
        .map(|(f, v)| format!("{f}={v}"))
        .collect::<Vec<_>>()
        .join(";");

    let mut params = serde_json::Map::new();
    params.insert("level".to_string(), json!(expr));
    let (resolved_pl, flt_id) =
        push_filter_to_target(proj, &pl_id, entry_idx_opt, service, &params, None, None)?;

    Ok(json!({
        "status": "fade_added",
        "filter_id": flt_id,
        "kind": kind,
        "mlt_service": service,
        "track": resolved_pl,
        "entry_index": entry_idx_opt,
        "fade_in_s": fade_in_s,
        "fade_out_s": fade_out_s,
        "expression": expr,
    }))
}

// ---------------------------------------------------------------------------
// kdenlive_transform_clip (PiP, Reframe, Scale, Position, Rotation, Opacity)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn compute_rect(
    canvas_w: f64,
    canvas_h: f64,
    scale: f64,
    width_opt: Option<f64>,
    height_opt: Option<f64>,
    x_opt: Option<f64>,
    y_opt: Option<f64>,
    anchor: &str,
    margin: f64,
    opacity: f64,
) -> (i64, i64, i64, i64, String) {
    let (mut rw, mut rh) = (
        width_opt.unwrap_or((canvas_w * scale).round()),
        height_opt.unwrap_or((canvas_h * scale).round()),
    );
    let (auto_x, auto_y) = match anchor {
        "top_left" => (margin, margin),
        "top_right" => (canvas_w - rw - margin, margin),
        "bottom_left" => (margin, canvas_h - rh - margin),
        "bottom_right" => (canvas_w - rw - margin, canvas_h - rh - margin),
        "top_center" => ((canvas_w - rw) / 2.0, margin),
        "bottom_center" => ((canvas_w - rw) / 2.0, canvas_h - rh - margin),
        "left_half" => {
            if width_opt.is_none() { rw = (canvas_w / 2.0).round(); }
            if height_opt.is_none() { rh = canvas_h; }
            (0.0, 0.0)
        }
        "right_half" => {
            if width_opt.is_none() { rw = (canvas_w / 2.0).round(); }
            if height_opt.is_none() { rh = canvas_h; }
            (canvas_w - rw, 0.0)
        }
        _ => ((canvas_w - rw) / 2.0, (canvas_h - rh) / 2.0),
    };
    let x = x_opt.unwrap_or(auto_x).round() as i64;
    let y = y_opt.unwrap_or(auto_y).round() as i64;
    let w = rw.max(1.0).round() as i64;
    let h = rh.max(1.0).round() as i64;
    let op = opacity.clamp(0.0, 1.0);
    let rect_str = format!("{x} {y} {w} {h} {op:.3}");
    (x, y, w, h, rect_str)
}

pub fn transform_clip_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let canvas_w = proj.width() as f64;
    let canvas_h = proj.height() as f64;
    let track = opt_str(args, "track").unwrap_or("V1");
    let pl_id = proj.resolve_track_id(track)?;
    let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);

    let scale = opt_f64(args, "scale", 1.0).max(0.01);
    let width_opt = args.get("width").and_then(Value::as_f64);
    let height_opt = args.get("height").and_then(Value::as_f64);
    let x_opt = args.get("x").and_then(Value::as_f64);
    let y_opt = args.get("y").and_then(Value::as_f64);
    let anchor = opt_str(args, "anchor").unwrap_or("center").to_lowercase();
    let margin = opt_f64(args, "margin", 40.0);
    let opacity = opt_f64(args, "opacity", 1.0).clamp(0.0, 1.0);
    let rotation = opt_f64(args, "rotation", 0.0);
    let distort = opt_bool(args, "distort", false);

    let (x, y, w, h, start_rect) = compute_rect(
        canvas_w, canvas_h, scale, width_opt, height_opt, x_opt, y_opt, &anchor, margin, opacity,
    );

    let has_end = args.get("end_scale").is_some()
        || args.get("end_x").is_some()
        || args.get("end_y").is_some()
        || args.get("end_opacity").is_some();

    let rect_prop = if has_end {
        let (in_f, out_f) = if let Some(idx) = entry_idx_opt {
            let pl = proj
                .root
                .find_child_with_attr("playlist", "id", &pl_id)
                .ok_or_else(|| AppError::not_found(format!("Playlist '{pl_id}' não encontrada.")))?;
            let indices = pl.playlist_item_indices();
            let &raw_idx = indices.get(idx).ok_or_else(|| {
                AppError::invalid_arg(format!("entry_index {idx} fora do intervalo."))
            })?;
            match pl.children.get(raw_idx) {
                Some(XmlNode::Element(el)) if el.name == "entry" => proj.entry_frame_range(el),
                _ => return Err(AppError::invalid_arg(format!("entry_index {idx} não é um clipe ('entry')."))),
            }
        } else {
            let dur_f = seconds_to_frames(proj.playlist_duration(&pl_id), proj.fps()).max(1);
            (0, dur_f.saturating_sub(1))
        };
        let end_scale = opt_f64(args, "end_scale", scale).max(0.01);
        let end_x = args.get("end_x").and_then(Value::as_f64).or(x_opt);
        let end_y = args.get("end_y").and_then(Value::as_f64).or(y_opt);
        let end_opacity = opt_f64(args, "end_opacity", opacity).clamp(0.0, 1.0);
        let (_, _, _, _, end_rect) = compute_rect(
            canvas_w, canvas_h, end_scale, width_opt, height_opt, end_x, end_y, &anchor, margin, end_opacity,
        );
        format!("{in_f}={start_rect};{out_f}={end_rect}")
    } else {
        start_rect
    };

    let mut params = serde_json::Map::new();
    params.insert("rect".to_string(), json!(rect_prop));
    params.insert("compositing".to_string(), json!(0));
    params.insert("distort".to_string(), json!(if distort { 1 } else { 0 }));
    params.insert("rotate_center".to_string(), json!(1));
    if rotation.abs() > 1e-4 {
        params.insert("rotation".to_string(), json!(rotation));
    }

    let (resolved_pl, flt_id) =
        push_filter_to_target(proj, &pl_id, entry_idx_opt, "qtblend", &params, None, None)?;

    Ok(json!({
        "status": "transform_applied",
        "filter_id": flt_id,
        "track": resolved_pl,
        "entry_index": entry_idx_opt,
        "rect": rect_prop,
        "x": x,
        "y": y,
        "width": w,
        "height": h,
        "opacity": opacity,
        "rotation": rotation,
        "animated": has_end,
    }))
}

// ---------------------------------------------------------------------------
// kdenlive_duck_audio (auto-duck music under speech)
// ---------------------------------------------------------------------------

pub fn duck_audio_op(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let fps = proj.fps();
    let music_track = opt_str(args, "music_track").unwrap_or("A2");
    let music_pl_id = proj.resolve_track_id(music_track)?;
    let entry_idx_opt = args.get("entry_index").and_then(Value::as_u64).map(|v| v as usize);

    let normal_vol = opt_f64(args, "normal_volume", 1.0).clamp(0.0, 10.0);
    let duck_vol = opt_f64(args, "duck_volume", 0.25).clamp(0.0, 10.0);
    let attack_s = opt_f64(args, "attack_s", 0.15).max(0.02);
    let release_s = opt_f64(args, "release_s", 0.35).max(0.02);
    let noise_db = opt_f64(args, "noise_db", -35.0);
    let min_silence_s = opt_f64(args, "min_silence_s", 0.4);
    let padding_s = opt_f64(args, "padding_s", 0.1);

    // 1. Collect timeline speech intervals [(start_s, end_s)]
    let mut raw_segments: Vec<(f64, f64)> = Vec::new();
    if let Some(arr) = args.get("speech_segments").and_then(Value::as_array) {
        for seg in arr {
            let st = parse_time_value(seg.get("start_s").or_else(|| seg.get("start_tc")), fps);
            let en = parse_time_value(seg.get("end_s").or_else(|| seg.get("end_tc")), fps);
            if en > st + 0.02 {
                raw_segments.push((st, en));
            }
        }
    } else if let Some(mp) = opt_str(args, "voice_media_path") {
        let det = detect_silence(mp, noise_db, min_silence_s, padding_s)?;
        if let Some(arr) = det.get("speech_segments").and_then(Value::as_array) {
            for seg in arr {
                let st = seg.get("start_s").and_then(Value::as_f64).unwrap_or(0.0);
                let en = seg.get("end_s").and_then(Value::as_f64).unwrap_or(0.0);
                if en > st + 0.02 {
                    raw_segments.push((st, en));
                }
            }
        }
    } else {
        let voice_track = opt_str(args, "voice_track").unwrap_or("A1");
        let voice_pl_id = proj.resolve_track_id(voice_track)?;
        let voice_clips: Vec<(String, f64, f64, f64, f64)> = {
            let pl = proj
                .root
                .find_child_with_attr("playlist", "id", &voice_pl_id)
                .ok_or_else(|| AppError::not_found(format!("Faixa de voz '{voice_pl_id}' não encontrada.")))?;
            let mut cursor_s = 0.0f64;
            let mut list = Vec::new();
            for child in pl.child_elements() {
                match child.name.as_str() {
                    "blank" => {
                        cursor_s += child.attr("length").map(|s| parse_xml_time(s, fps)).unwrap_or(0.0);
                    }
                    "entry" => {
                        let (in_f, out_f) = proj.entry_frame_range(child);
                        let in_s = frames_to_seconds(in_f, fps);
                        let dur_s = frames_to_seconds(out_f.saturating_sub(in_f) + 1, fps);
                        if let Some(pid) = child.attr("producer") {
                            if let Some(prod) = proj.find_producer(pid) {
                                if let Some(res) = prod.get_prop("resource") {
                                    let (tw_prefix, _) = split_timewarp_resource(&res);
                                    let speed = tw_prefix
                                        .as_deref()
                                        .and_then(|p| {
                                            let s = p.strip_prefix("timewarp:").unwrap_or(p);
                                            s.strip_suffix(':').unwrap_or(s).parse::<f64>().ok()
                                        })
                                        .or_else(|| {
                                            if prod.get_prop("mlt_service").as_deref() == Some("timewarp") {
                                                prod.get_prop("warp_speed").and_then(|s| s.parse::<f64>().ok())
                                            } else {
                                                None
                                            }
                                        })
                                        .filter(|s| s.is_finite() && *s > 0.0)
                                        .unwrap_or(1.0);
                                    list.push((res, cursor_s, in_s, in_s + dur_s, speed));
                                }
                            }
                        }
                        cursor_s += dur_s;
                    }
                    _ => {}
                }
            }
            list
        };

        if voice_clips.is_empty() {
            return Err(AppError::not_found(format!(
                "Nenhum clipe de áudio encontrado em '{voice_pl_id}' (ou informe speech_segments / voice_media_path)."
            )));
        }

        let mut silence_cache: HashMap<String, Value> = HashMap::new();
        for (raw_resource, tl_start, clip_in_s, clip_out_s, speed) in voice_clips {
            let media_res = proj.resolve_resource_path(&raw_resource);
            let det = if let Some(cached) = silence_cache.get(&media_res) {
                cached.clone()
            } else {
                let fresh = detect_silence(&media_res, noise_db, min_silence_s, padding_s)?;
                silence_cache.insert(media_res.clone(), fresh.clone());
                fresh
            };
            if let Some(arr) = det.get("speech_segments").and_then(Value::as_array) {
                for seg in arr {
                    let st = seg.get("start_s").and_then(Value::as_f64).unwrap_or(0.0) / speed;
                    let en = seg.get("end_s").and_then(Value::as_f64).unwrap_or(0.0) / speed;
                    let clipped_st = st.max(clip_in_s);
                    let clipped_en = en.min(clip_out_s);
                    if clipped_en > clipped_st + 0.02 {
                        raw_segments.push((
                            tl_start + (clipped_st - clip_in_s),
                            tl_start + (clipped_en - clip_in_s),
                        ));
                    }
                }
            }
        }
    }

    if raw_segments.is_empty() {
        return Err(AppError::process("Nenhum segmento de fala encontrado para aplicar ducking."));
    }

    // 2. Sort & merge segments closer than attack + release so volume doesn't pump awkwardly
    raw_segments.sort_by(|a, b| a.0.total_cmp(&b.0));
    let merge_gap = attack_s + release_s;
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (st, en) in raw_segments {
        if let Some(last) = merged.last_mut() {
            if st <= last.1 + merge_gap {
                last.1 = last.1.max(en);
                continue;
            }
        }
        merged.push((st, en));
    }

    // 3. Build keyframe ramp pairs in dB (MLT volume.level expects decibels: 0 dB = unity, -12 dB ≈ 0.25)
    let normal_db = linear_to_db(normal_vol);
    let duck_db = linear_to_db(duck_vol);
    let clip_window: Option<(u64, u64, u64, f64, f64)> = if let Some(idx) = entry_idx_opt {
        let fp = capture_entry_fingerprint(proj, &music_pl_id, idx).ok_or_else(|| {
            AppError::invalid_arg(format!("entry_index {idx} fora do intervalo em '{music_pl_id}'."))
        })?;
        if !fp.is_entry {
            return Err(AppError::invalid_arg(format!(
                "entry_index {idx} em '{music_pl_id}' não é um clipe ('entry')."
            )));
        }
        let clip_dur_f = fp.out_f.saturating_sub(fp.in_f) + 1;
        let tl_start_s = frames_to_seconds(fp.start_f, fps);
        let tl_end_s = frames_to_seconds(fp.start_f.saturating_add(clip_dur_f), fps);
        Some((fp.start_f, fp.in_f, fp.out_f, tl_start_s, tl_end_s))
    } else {
        None
    };

    if let Some((_, _, _, clip_tl_start_s, clip_tl_end_s)) = clip_window {
        merged = merged
            .into_iter()
            .filter_map(|(st, en)| {
                let cs = st.max(clip_tl_start_s);
                let ce = en.min(clip_tl_end_s);
                if ce > cs + 0.02 {
                    Some((cs, ce))
                } else {
                    None
                }
            })
            .collect();
        if merged.is_empty() {
            return Err(AppError::process(format!(
                "Nenhum segmento de fala sobrepõe a janela do clipe alvo ([{clip_tl_start_s:.3}s, {clip_tl_end_s:.3}s])."
            )));
        }
    }

    let win_start_s = clip_window.map(|w| w.3).unwrap_or(0.0);
    let win_end_s = clip_window.map(|w| w.4);

    let to_target_frame = |tl_s: f64| -> u64 {
        let tl_f = seconds_to_frames(tl_s.max(0.0), fps);
        if let Some((clip_tl_start_f, clip_in_f, clip_out_f, _, _)) = clip_window {
            clip_in_f
                .saturating_add(tl_f.saturating_sub(clip_tl_start_f))
                .min(clip_out_f)
        } else {
            tl_f
        }
    };

    let mut points: Vec<(u64, f64)> = Vec::new();
    let first_ramp_start = (merged[0].0 - attack_s).max(win_start_s);
    if first_ramp_start > win_start_s + 0.01 {
        points.push((to_target_frame(win_start_s), normal_db));
    }

    for &(st, en) in &merged {
        let pre = (st - attack_s).max(win_start_s);
        let post = match win_end_s {
            Some(we) => (en + release_s).min(we),
            None => en + release_s,
        };
        let pre_f = to_target_frame(pre);
        let st_f = to_target_frame(st);
        let en_f = to_target_frame(en);
        let post_f = to_target_frame(post);
        if pre_f < st_f {
            points.push((pre_f, normal_db));
        }
        points.push((st_f, duck_db));
        points.push((en_f, duck_db));
        if post_f > en_f {
            points.push((post_f, normal_db));
        }
    }

    // Sort and collapse identical frames cleanly
    points.sort_by_key(|(f, _)| *f);
    let mut clean: Vec<(u64, f64)> = Vec::new();
    for (f, v) in points {
        if let Some(last) = clean.last_mut() {
            if last.0 == f {
                last.1 = v;
                continue;
            }
        }
        clean.push((f, v));
    }

    let expr = clean
        .iter()
        .map(|(f, v)| format!("{f}={v:.2}"))
        .collect::<Vec<_>>()
        .join(";");

    let mut params = serde_json::Map::new();
    params.insert("level".to_string(), json!(expr));
    let (resolved_pl, flt_id) =
        push_filter_to_target(proj, &music_pl_id, entry_idx_opt, "volume", &params, None, None)?;

    Ok(json!({
        "status": "audio_ducked",
        "filter_id": flt_id,
        "music_track": resolved_pl,
        "entry_index": entry_idx_opt,
        "normal_volume": normal_vol,
        "duck_volume": duck_vol,
        "normal_db": (normal_db * 100.0).round() / 100.0,
        "duck_db": (duck_db * 100.0).round() / 100.0,
        "attack_s": attack_s,
        "release_s": release_s,
        "speech_windows_count": merged.len(),
        "keyframe_count": clean.len(),
        "expression": expr,
    }))
}

// ---------------------------------------------------------------------------
// kdenlive_validate_project
// ---------------------------------------------------------------------------

pub fn validate_project_op(args: &Value) -> AppResult<Value> {
    let proj = MltProject::load(req_str(args, "project_path")?)?;
    let check_melt = opt_bool(args, "check_melt_filters", false);
    let catalog = if check_melt {
        Some(installed_filter_set()?)
    } else {
        None
    };
    Ok(proj.validate(catalog.as_ref()))
}

// ---------------------------------------------------------------------------
// Helper to parse optional nullable frame update for kdenlive_update_filter
// ---------------------------------------------------------------------------

pub fn parse_optional_nullable_frame(args: &Value, key: &str, fps: f64) -> Option<Option<u64>> {
    match args.get(key) {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) if s.trim().is_empty() => Some(None),
        Some(v) => {
            let s = parse_time_value(Some(v), fps);
            let frame = if key == "out_tc" {
                let in_f = args
                    .get("in_tc")
                    .filter(|iv| !iv.is_null())
                    .filter(|iv| !matches!(iv, Value::String(st) if st.trim().is_empty()))
                    .map(|iv| seconds_to_frames(parse_time_value(Some(iv), fps), fps))
                    .unwrap_or(0);
                exclusive_end_to_inclusive_out(in_f, s, fps)
            } else {
                seconds_to_frames(s, fps)
            };
            Some(Some(frame))
        }
    }
}

// ---------------------------------------------------------------------------
// Phase 2 MCP tool schemas (11 new tools -> 57 total)
// ---------------------------------------------------------------------------

pub fn phase2_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "kdenlive_batch_edit",
            "description": "Executa múltiplas operações de edição no mesmo projeto .kdenlive em uma única transação atômica em memória (1 leitura, 1 save; rollback total em caso de erro; suporta dry_run=true e expected_mtime_ms anti-conflito).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "stop_on_error": { "type": "boolean", "default": true, "description": "Se true (padrão), qualquer erro aborta e não salva nada no disco (rollback)." },
                    "dry_run": { "type": "boolean", "default": false, "description": "Se true, simula todas as operações em memória e retorna o delta de duração sem salvar no disco." },
                    "expected_mtime_ms": { "type": "integer", "description": "Opcional: mtime_ms obtido em kdenlive_inspect_project para abortar se o arquivo foi alterado externamente (ex.: GUI do Kdenlive)." },
                    "operations": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tool": { "type": "string", "description": "Nome da ferramenta de edição (ex.: kdenlive_add_clip, kdenlive_split_clip, kdenlive_add_fade)." },
                                "arguments": { "type": "object" }
                            },
                            "required": ["tool"]
                        }
                    }
                },
                "required": ["project_path", "operations"]
            }
        }),
        json!({
            "name": "kdenlive_remove_transition",
            "description": "Remove uma ou mais transições do tractor principal por transition_id, mlt_service ou a_track/b_track.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "transition_id": { "type": "string" },
                    "mlt_service": { "type": "string" },
                    "a_track": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 0 ou 'V1')." },
                    "b_track": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "description": "Índice da faixa no tractor ou nome/ID da faixa (ex.: 1 ou 'V2')." },
                    "include_internal": { "type": "boolean", "default": false, "description": "Permite remover transições internas (internal_added=237) quando filtrando por service/tracks." }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_update_filter",
            "description": "Atualiza parâmetros (params) e/ou in_tc/out_tc de um filtro existente preservando sua posição exata na pilha de filtros.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer" },
                    "filter_id": { "type": "string" },
                    "mlt_service": { "type": "string" },
                    "params": { "type": "object" },
                    "in_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Novo início do filtro (passe '' para remover o recorte)." },
                    "out_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "description": "Novo fim do filtro (passe '' para remover o recorte)." }
                },
                "required": ["project_path", "track"]
            }
        }),
        json!({
            "name": "kdenlive_remove_marker",
            "description": "Remove marcadores/guias da timeline por índice, texto do comentário, timestamp ou limpa todos (clear_all=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "index": { "type": "integer" },
                    "comment": { "type": "string" },
                    "time_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }] },
                    "clear_all": { "type": "boolean", "default": false }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_remove_track",
            "description": "Remove uma faixa do projeto e suas transições vinculadas, reindexando automaticamente a_track/b_track no tractor principal.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" }
                },
                "required": ["project_path", "track"]
            }
        }),
        json!({
            "name": "kdenlive_set_track_state",
            "description": "Renomeia, muta (muted), oculta vídeo (hidden) ou bloqueia (locked) uma faixa do projeto.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string" },
                    "name": { "type": "string" },
                    "muted": { "type": "boolean" },
                    "hidden": { "type": "boolean" },
                    "locked": { "type": "boolean" }
                },
                "required": ["project_path", "track"]
            }
        }),
        json!({
            "name": "kdenlive_update_title",
            "description": "Edita texto, fonte, tamanho, cor, fundo, contorno ou alinhamento de um clipe de título (qtext ou kdenlivetitle) existente, preservando CDATA.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "producer_id": { "type": "string" },
                    "text": { "type": "string" },
                    "font_size": { "type": "integer" },
                    "font_family": { "type": "string" },
                    "color": { "type": "string" },
                    "bg_color": { "type": "string" },
                    "outline": { "type": "integer" },
                    "outline_color": { "type": "string" },
                    "halign": { "type": "string", "enum": ["left", "center", "right"] },
                    "valign": { "type": "string", "enum": ["top", "middle", "center", "bottom"] }
                },
                "required": ["project_path", "producer_id"]
            }
        }),
        json!({
            "name": "kdenlive_add_fade",
            "description": "Aplica fade-in e/ou fade-out de vídeo (brightness) ou áudio (volume) em 1 chamada, com frames exatos relativos ao clipe, faixa ou a todos os clipes da faixa (all_clips=true para micro-fades anti-clique).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "all_clips": { "type": "boolean", "default": false, "description": "Se true (sem entry_index), aplica o fade individualmente em cada clipe ('entry') da faixa." },
                    "kind": { "type": "string", "enum": ["video", "audio"], "description": "'video' ou 'audio' (auto-detectado pelo tipo da faixa se omitido)." },
                    "fade_in_s": { "type": "number", "default": 0.0 },
                    "fade_out_s": { "type": "number", "default": 0.0 },
                    "peak_level": { "type": "number", "default": 1.0 }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_transform_clip",
            "description": "Posiciona, redimensiona, rotaciona e ajusta opacidade de um clipe via qtblend (ideal para Picture-in-Picture, split-screen left_half/right_half e animações).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "track": { "type": "string", "default": "V1" },
                    "entry_index": { "type": "integer" },
                    "scale": { "type": "number", "default": 1.0 },
                    "width": { "type": "number" },
                    "height": { "type": "number" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "anchor": { "type": "string", "enum": ["center", "top_left", "top_right", "bottom_left", "bottom_right", "top_center", "bottom_center", "left_half", "right_half"], "default": "center", "description": "center | top_left | top_right | bottom_left | bottom_right | top_center | bottom_center | left_half | right_half" },
                    "margin": { "type": "number", "default": 40.0 },
                    "opacity": { "type": "number", "default": 1.0 },
                    "rotation": { "type": "number", "default": 0.0 },
                    "distort": { "type": "boolean", "default": false },
                    "end_scale": { "type": "number" },
                    "end_x": { "type": "number" },
                    "end_y": { "type": "number" },
                    "end_opacity": { "type": "number" }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_duck_audio",
            "description": "Aplica audio ducking automático na faixa de música (A2) abaixando o volume suavemente durante os trechos de fala de voice_track, voice_media_path ou speech_segments.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "music_track": { "type": "string", "default": "A2" },
                    "entry_index": { "type": "integer" },
                    "voice_track": { "type": "string", "default": "A1" },
                    "voice_media_path": { "type": "string" },
                    "speech_segments": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "start_s": { "type": "number" },
                                "end_s": { "type": "number" }
                            }
                        }
                    },
                    "normal_volume": { "type": "number", "default": 1.0 },
                    "duck_volume": { "type": "number", "default": 0.25 },
                    "attack_s": { "type": "number", "default": 0.15 },
                    "release_s": { "type": "number", "default": 0.35 },
                    "noise_db": { "type": "number", "default": -35.0 },
                    "min_silence_s": { "type": "number", "default": 0.4 },
                    "padding_s": { "type": "number", "default": 0.1 }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": "kdenlive_validate_project",
            "description": "Valida a integridade do projeto .kdenlive antes de exportar: mídias faltando, referências quebradas, ranges inválidos (out < in), índices de tractor e filtros problemáticos.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "check_melt_filters": { "type": "boolean", "default": false, "description": "Se true, valida também se cada mlt_service usado existe no melt instalado." }
                },
                "required": ["project_path"]
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mlt::serialize_xml;
    use std::path::PathBuf;

    #[test]
    fn hex_to_qt_rgba_conversions() {
        assert_eq!(hex_to_qt_rgba("#FFFFFFFF"), "255,255,255,255");
        assert_eq!(hex_to_qt_rgba("#00000000"), "0,0,0,0");
        assert_eq!(hex_to_qt_rgba("#80000000"), "0,0,0,128");
        assert_eq!(hex_to_qt_rgba("#FF112233"), "17,34,51,255");
        assert_eq!(hex_to_qt_rgba("#336699"), "51,102,153,255");
        assert_eq!(hex_to_qt_rgba("10, 20, 30, 200"), "10,20,30,200");
        assert_eq!(hex_to_qt_rgba("transparent"), "0,0,0,0");
    }

    #[test]
    fn build_kdenlivetitle_xml_is_valid_and_escaped() {
        let xml = build_kdenlivetitle_xml(
            1920,
            1080,
            "A & B <Test> 100%",
            "Inter",
            72,
            "#FF112233",
            "#80000000",
            4,
            "#FF000000",
            "left",
            "top",
        );
        assert!(xml.contains("A &amp; B &lt;Test&gt; 100%"));
        assert!(xml.contains("font-color=\"17,34,51,255\""));
        assert!(xml.contains("font-outline=\"4\""));
        assert!(xml.contains("font-outline-color=\"0,0,0,255\""));
        assert!(xml.contains("<background color=\"0,0,0,128\"/>"));
        assert!(xml.contains("alignment=\"1\""));

        // Must parse cleanly back into XmlElement
        let dom = parse_xml(&xml).unwrap();
        assert_eq!(dom.name, "kdenlivetitle");
        assert_eq!(dom.attr("width"), Some("1920"));
        assert_eq!(dom.attr("height"), Some("1080"));
        let item = dom.find_child("item").unwrap();
        let content = item.find_child("content").unwrap();
        assert_eq!(content.text_content(), "A & B <Test> 100%");
        assert_eq!(content.attr("font"), Some("Inter"));
        assert_eq!(content.attr("font-pixel-size"), Some("72"));
    }

    #[test]
    fn create_kdenlivetitle_producer_and_cdata_roundtrip() {
        let mut proj = MltProject::create_new(
            PathBuf::from("kdenlivetitle_test.kdenlive"),
            1920,
            1080,
            30,
            1,
            709,
            None,
            2,
            1,
        );
        let prod = create_kdenlivetitle_producer(
            &proj,
            "title1",
            120,
            "Bem-vindo & Olá!",
            "Montserrat",
            64,
            "#FFFFFFFF",
            "#00000000",
            3,
            "#FF000000",
            "center",
            "bottom",
        );
        assert_eq!(prod.get_prop("mlt_service").as_deref(), Some("kdenlivetitle"));
        assert_eq!(prod.attr("out"), Some("119"));
        proj.insert_producer(prod);

        let serialized = serialize_xml(&proj.root).unwrap();
        assert!(serialized.contains("<property name=\"xmldata\"><![CDATA[<kdenlivetitle"));
        assert!(serialized.contains("Bem-vindo &amp; Olá!"));

        // Round-trip parse and validate
        let reparsed = parse_xml(&serialized).unwrap();
        let proj2 = MltProject {
            path: proj.path.clone(),
            root: reparsed,
        };
        let p = proj2.find_producer("title1").unwrap();
        let xd = p.get_prop("xmldata").unwrap();
        let tdom = parse_xml(&xd).unwrap();
        assert_eq!(tdom.attr("duration"), Some("120"));
        assert_eq!(tdom.attr("out"), Some("119"));
        assert_eq!(
            tdom.find_child("item")
                .unwrap()
                .find_child("content")
                .unwrap()
                .text_content(),
            "Bem-vindo & Olá!"
        );
        let val = proj2.validate(None);
        assert_eq!(val["valid"], json!(true));
    }

    #[test]
    fn update_title_op_updates_kdenlivetitle_preserving_cdata() {
        let mut proj = MltProject::create_new(
            PathBuf::from("kdenlivetitle_update.kdenlive"),
            1920,
            1080,
            30,
            1,
            709,
            None,
            2,
            1,
        );
        let prod = create_kdenlivetitle_producer(
            &proj,
            "title1",
            90,
            "Texto Original",
            "Sans",
            48,
            "#FFFFFFFF",
            "#00000000",
            2,
            "#FF000000",
            "center",
            "bottom",
        );
        proj.insert_producer(prod);

        let res = update_title_op(
            &mut proj,
            &json!({
                "producer_id": "title1",
                "text": "Novo Título <2026> & Mais",
                "font_size": 80,
                "font_family": "Roboto",
                "color": "#FFFF0000",
                "bg_color": "#40000000",
                "outline": 5,
                "outline_color": "#FF00FF00",
                "halign": "right",
                "valign": "top"
            }),
        )
        .unwrap();

        assert_eq!(res["status"], json!("title_updated"));
        assert_eq!(res["mlt_service"], json!("kdenlivetitle"));
        assert_eq!(res["text"], json!("Novo Título <2026> & Mais"));

        let serialized = serialize_xml(&proj.root).unwrap();
        assert!(
            serialized.contains("<property name=\"xmldata\"><![CDATA[<kdenlivetitle"),
            "CDATA must be preserved after update_title_op: {}",
            serialized
        );

        let updated_xd = proj
            .find_producer("title1")
            .unwrap()
            .get_prop("xmldata")
            .unwrap();
        let tdom = parse_xml(&updated_xd).unwrap();
        let item = tdom.find_child("item").unwrap();
        let content = item.find_child("content").unwrap();
        assert_eq!(content.text_content(), "Novo Título <2026> & Mais");
        assert_eq!(content.attr("font-pixel-size"), Some("80"));
        assert_eq!(content.attr("font"), Some("Roboto"));
        assert_eq!(content.attr("font-color"), Some("255,0,0,255"));
        assert_eq!(content.attr("font-outline"), Some("5"));
        assert_eq!(content.attr("font-outline-color"), Some("0,255,0,255"));
        assert_eq!(content.attr("alignment"), Some("2"));
        assert_eq!(
            tdom.find_child("background").unwrap().attr("color"),
            Some("0,0,0,64")
        );
    }

    #[test]
    fn update_title_op_still_supports_qtext() {
        let mut proj = MltProject::create_new(
            PathBuf::from("qtext_update.kdenlive"),
            1920,
            1080,
            30,
            1,
            709,
            None,
            2,
            1,
        );
        let mut prod = XmlElement::with_attrs(
            "producer",
            vec![("id", "q1".to_string()), ("in", "0".to_string()), ("out", "89".to_string())],
        );
        prod.set_prop("mlt_service", "qtext");
        prod.set_prop("text", "Old");
        prod.set_prop("size", "40");
        proj.insert_producer(prod);

        let res = update_title_op(
            &mut proj,
            &json!({
                "producer_id": "q1",
                "text": "New",
                "font_size": 56
            }),
        )
        .unwrap();
        assert_eq!(res["status"], json!("title_updated"));
        assert_eq!(res["mlt_service"], json!("qtext"));
        assert_eq!(res["text"], json!("New"));
        assert_eq!(proj.find_producer("q1").unwrap().get_prop("size").as_deref(), Some("56"));

        // Clamping: font_size < 8 -> 8, outline < 0 -> 0
        update_title_op(
            &mut proj,
            &json!({
                "producer_id": "q1",
                "font_size": 2,
                "outline": -5
            }),
        )
        .unwrap();
        assert_eq!(proj.find_producer("q1").unwrap().get_prop("size").as_deref(), Some("8"));
        assert_eq!(proj.find_producer("q1").unwrap().get_prop("outline").as_deref(), Some("0"));
    }

    #[test]
    fn update_title_recalculates_box_when_text_or_size_changes_without_align() {
        let mut proj = MltProject::create_new(
            PathBuf::from("kdenlivetitle_box.kdenlive"),
            1920,
            1080,
            30,
            1,
            709,
            None,
            2,
            1,
        );
        let prod = create_kdenlivetitle_producer(
            &proj,
            "title1",
            90,
            "Hi",
            "Sans",
            32,
            "#FFFFFFFF",
            "#00000000",
            0,
            "#FF000000",
            "center",
            "bottom",
        );
        proj.insert_producer(prod);
        let orig_dom = parse_xml(&proj.find_producer("title1").unwrap().get_prop("xmldata").unwrap()).unwrap();
        let orig_w: u32 = orig_dom
            .find_child("item").unwrap()
            .find_child("content").unwrap()
            .attr("box-width").unwrap()
            .parse().unwrap();

        update_title_op(
            &mut proj,
            &json!({
                "producer_id": "title1",
                "text": "Um Título Muito Mais Longo Com Duas\nLinhas Diferentes",
                "font_size": 72
            }),
        )
        .unwrap();
        let new_dom = parse_xml(&proj.find_producer("title1").unwrap().get_prop("xmldata").unwrap()).unwrap();
        let new_content = new_dom.find_child("item").unwrap().find_child("content").unwrap();
        let new_w: u32 = new_content.attr("box-width").unwrap().parse().unwrap();
        let new_h: u32 = new_content.attr("box-height").unwrap().parse().unwrap();
        assert!(new_w > orig_w, "box-width must grow when text/font_size increases ({new_w} <= {orig_w})");
        assert!(new_h >= 144, "box-height must account for 2 lines at 72px ({new_h})");
    }

    #[test]
    fn duck_audio_clips_speech_to_offset_entry_window() {
        let mut proj = MltProject::create_new(
            PathBuf::from("duck_offset.kdenlive"),
            1920,
            1080,
            30,
            1,
            709,
            None,
            1,
            2,
        );
        let mut p = XmlElement::with_attrs(
            "producer",
            vec![("id", "music1".to_string()), ("in", "0".to_string()), ("out", "599".to_string())],
        );
        p.set_prop("mlt_service", "tone");
        p.set_prop("length", "600");
        proj.insert_producer(p);

        // Music clip placed at timeline [10.0s..15.0s] with source frames [30..179] (5.0s)
        let pl = proj.playlist_mut("track_a2").unwrap();
        pl.push_child(XmlElement::with_attrs("blank", vec![("length", "300".to_string())]));
        pl.push_child(XmlElement::with_attrs(
            "entry",
            vec![
                ("producer", "music1".to_string()),
                ("in", "30".to_string()),
                ("out", "179".to_string()),
            ],
        ));

        let res = duck_audio_op(
            &mut proj,
            &json!({
                "music_track": "A2",
                "entry_index": 1,
                "speech_segments": [
                    { "start_s": 1.0, "end_s": 4.0 },
                    { "start_s": 8.0, "end_s": 12.0 },
                    { "start_s": 14.0, "end_s": 20.0 }
                ]
            }),
        )
        .unwrap();

        assert_eq!(res["status"], json!("audio_ducked"));
        assert_eq!(res["speech_windows_count"], json!(2));
        let expr = res["expression"].as_str().unwrap();
        let frames: Vec<u64> = expr
            .split(';')
            .map(|pair| pair.split('=').next().unwrap().parse::<u64>().unwrap())
            .collect();
        assert!(frames.iter().all(|&f| (30..=179).contains(&f)), "all frames must be in [30..=179]: {expr}");
        // Should start ducked at frame 30 and remain ducked at frame 179
        assert!(expr.starts_with("30=-12.04"), "expected ducked start at frame 30: {expr}");
        assert!(expr.ends_with("179=-12.04"), "expected ducked end at frame 179: {expr}");
    }

    #[test]
    fn parse_optional_nullable_frame_handles_out_tc_inclusive() {
        let args = json!({ "in_tc": 1.0, "out_tc": 4.0 });
        assert_eq!(parse_optional_nullable_frame(&args, "in_tc", 30.0), Some(Some(30)));
        assert_eq!(parse_optional_nullable_frame(&args, "out_tc", 30.0), Some(Some(119)));

        let clear = json!({ "in_tc": null, "out_tc": "" });
        assert_eq!(parse_optional_nullable_frame(&clear, "in_tc", 30.0), Some(None));
        assert_eq!(parse_optional_nullable_frame(&clear, "out_tc", 30.0), Some(None));

        let absent = json!({});
        assert_eq!(parse_optional_nullable_frame(&absent, "out_tc", 30.0), None);
    }
}
