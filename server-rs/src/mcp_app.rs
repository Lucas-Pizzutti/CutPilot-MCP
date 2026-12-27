//! Native MCP App (SEP-1865 / @modelcontextprotocol/ext-apps) + MCP Resource Templates.
//!
//! Exposes:
//! - Resource `ui://kdenlive/timeline.html` (`text/html;profile=mcp-app`), embedded via `include_str!`
//!   with live dev override via `KDENLIVE_APP_HTML`.
//! - Tool `kdenlive_open_timeline_ui` (inline + Antigravity `aux_pane` & `global` entrypoints).
//! - App-only tools (`_meta.ui.visibility = ["app"]`, hidden from LLM):
//!   - `kdenlive_ui_render_frame` (exact `melt` scrubbing / split before-after / RGB scopes)
//!   - `kdenlive_ui_quick_action` (reload, undo, redo, promote_drafts, toggle_mute, toggle_hide, remove_clip, close_gaps, open_in_kdenlive)
//!   - `kdenlive_ui_list_projects` (fast bounded discovery of `.kdenlive` projects)
//! - Resource Templates (`resources/templates/list` + dynamic `resources/read`):
//!   - `kdenlive://project/{path}/summary`
//!   - `kdenlive://project/{path}/markers`
//!   - `kdenlive://effect/{service}`

use crate::effectcraft_lifecycle::{list_motion_graphics_op, update_motion_graphic_in_project};
use crate::effects::{inspect_effect, render_exact_project_frame};
use crate::env::{default_timeout_s, find_binary, run_cmd_timeout};
use crate::error::{AppError, AppResult};
use crate::media::open_in_app;
use crate::mlt::{norm_path, MltProject};
use crate::phase2::validate_project_op;
use crate::phase4_utils::{close_gaps_op, render_preview_compare_raw};
use crate::timecode::{frames_to_seconds, parse_time_value, parse_xml_frame};
use crate::tools::{opt_bool, opt_f64, opt_str, opt_usize, req_str};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

pub const TIMELINE_APP_URI: &str = "ui://kdenlive/timeline.html";
pub const TIMELINE_APP_MIME: &str = "text/html;profile=mcp-app";
const EMBEDDED_TIMELINE_HTML: &str = include_str!("../../assets/ui/timeline.html");

const OPEN_UI: &str = "kdenlive_open_timeline_ui";
const UI_RENDER_FRAME: &str = "kdenlive_ui_render_frame";
const UI_QUICK_ACTION: &str = "kdenlive_ui_quick_action";
const UI_LIST_PROJECTS: &str = "kdenlive_ui_list_projects";

pub fn timeline_app_html() -> String {
    if let Ok(path) = std::env::var("KDENLIVE_APP_HTML") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            if let Ok(text) = fs::read_to_string(trimmed) {
                if !text.trim().is_empty() {
                    return text;
                }
            }
        }
    }
    EMBEDDED_TIMELINE_HTML.to_string()
}

pub fn dispatch(name: &str, args: &Value) -> Option<AppResult<Value>> {
    Some(match name {
        OPEN_UI => open_timeline_ui(args),
        UI_RENDER_FRAME => ui_render_frame(args),
        UI_QUICK_ACTION => ui_quick_action(args),
        UI_LIST_PROJECTS => ui_list_projects(args),
        _ => return None,
    })
}

pub fn tool_annotation_flags(name: &str) -> Option<(bool, bool, bool, bool)> {
    Some(match name {
        OPEN_UI => (true, false, true, false),
        UI_RENDER_FRAME => (true, false, true, false),
        UI_QUICK_ACTION => (false, true, false, false),
        UI_LIST_PROJECTS => (true, false, true, false),
        _ => return None,
    })
}

pub fn tool_meta_for(name: &str) -> Option<Value> {
    match name {
        OPEN_UI => Some(json!({
            "ui": {
                "resourceUri": TIMELINE_APP_URI
            },
            "com.google.antigravity/ui": {
                "entrypoints": [
                    {
                        "type": "aux_pane",
                        "title": "Kdenlive Timeline",
                        "hideFloatingComposer": true
                    },
                    {
                        "type": "global",
                        "title": "Kdenlive Timeline"
                    }
                ]
            }
        })),
        UI_RENDER_FRAME | UI_QUICK_ACTION | UI_LIST_PROJECTS => Some(json!({
            "ui": {
                "visibility": ["app"]
            }
        })),
        _ => None,
    }
}

pub fn tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": OPEN_UI,
            "title": "Kdenlive Timeline",
            "description": "Abre o MCP App interativo Kdenlive Timeline Studio (inline no chat, painel lateral aux_pane ou sidebar global) com timeline multi-faixa, monitor melt com scrubbing, validação ao vivo e ações rápidas. Todos os parâmetros são opcionais.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": {
                        "type": "string",
                        "description": "Caminho de um arquivo .kdenlive (opcional; se omitido, descobre projetos recentes automaticamente)."
                    },
                    "search_dir": {
                        "type": "string",
                        "description": "Diretório opcional para buscar arquivos .kdenlive."
                    },
                    "focus_time_s": {
                        "type": "number",
                        "minimum": 0.0,
                        "description": "Posição inicial opcional da agulha em segundos."
                    }
                }
            }
        }),
        json!({
            "name": UI_RENDER_FRAME,
            "description": "App-only: renderiza um frame do projeto .kdenlive via melt (normal, split Antes/Depois ou scopes RGB) e retorna data_url para o monitor do MCP App.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "time_tc": { "oneOf": [{ "type": "number" }, { "type": "string" }], "default": 0 },
                    "mode": {
                        "type": "string",
                        "enum": ["normal", "compare_raw", "scopes"],
                        "default": "normal"
                    },
                    "split_position": { "type": "number", "default": 0.5, "minimum": 0.1, "maximum": 0.9 }
                },
                "required": ["project_path"]
            }
        }),
        json!({
            "name": UI_QUICK_ACTION,
            "description": "App-only: executa ações rápidas diretas do MCP App (reload, undo, redo, promote_drafts, toggle_mute, toggle_hide, remove_clip, close_gaps, open_in_kdenlive) e devolve o estado atualizado da timeline.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string" },
                    "action": {
                        "type": "string",
                        "enum": [
                            "reload",
                            "undo",
                            "redo",
                            "promote_drafts",
                            "toggle_mute",
                            "toggle_hide",
                            "remove_clip",
                            "close_gaps",
                            "open_in_kdenlive"
                        ]
                    },
                    "track": { "type": "string" },
                    "entry_index": { "type": "integer", "minimum": 0 },
                    "ripple": { "type": "boolean", "default": true }
                },
                "required": ["project_path", "action"]
            }
        }),
        json!({
            "name": UI_LIST_PROJECTS,
            "description": "App-only: lista projetos .kdenlive recentes no workspace e pastas padrão para o seletor do MCP App.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "search_dir": { "type": "string" },
                    "limit": { "type": "integer", "default": 30, "minimum": 1, "maximum": 100 }
                }
            }
        }),
    ]
}

// ---------------------------------------------------------------------------
// MCP Resource Templates
// ---------------------------------------------------------------------------

pub fn resource_templates_list() -> Value {
    json!([
        {
            "uriTemplate": "kdenlive://project/{path}/summary",
            "name": "Kdenlive Project Summary",
            "mimeType": "application/json",
            "description": "Resumo compacto (profile, duração, contagens por faixa, mídias faltando e status de lock GUI) de qualquer arquivo .kdenlive."
        },
        {
            "uriTemplate": "kdenlive://project/{path}/markers",
            "name": "Kdenlive Project Markers & Chapters",
            "mimeType": "application/json",
            "description": "Lista de marcadores e capítulos YouTube/JSON de um projeto .kdenlive."
        },
        {
            "uriTemplate": "kdenlive://effect/{service}",
            "name": "MLT Effect / Filter Schema",
            "mimeType": "application/json",
            "description": "Parâmetros, defaults e ranges de qualquer filtro/transição MLT instalado (ex.: lift_gamma_gain, qtblend, avfilter.ass)."
        }
    ])
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Attempts to resolve a `ui://` or dynamic template URI (`kdenlive://project/...`, `kdenlive://effect/...`).
pub fn try_read_resource(uri: &str) -> Option<AppResult<(String, String)>> {
    if uri == TIMELINE_APP_URI {
        return Some(Ok((TIMELINE_APP_MIME.to_string(), timeline_app_html())));
    }
    if let Some(rest) = uri.strip_prefix("kdenlive://project/") {
        if let Some(raw_path) = rest.strip_suffix("/summary") {
            let path = percent_decode(raw_path);
            return Some(MltProject::load(&path).map(|proj| {
                let val = proj.inspect_json_filtered(true, None, false);
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                ("application/json".to_string(), text)
            }));
        }
        if let Some(raw_path) = rest.strip_suffix("/markers") {
            let path = percent_decode(raw_path);
            return Some(MltProject::load(&path).map(|proj| {
                let val = proj.export_chapters("json");
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                ("application/json".to_string(), text)
            }));
        }
    }
    if let Some(raw_svc) = uri.strip_prefix("kdenlive://effect/") {
        let svc = percent_decode(raw_svc);
        if !svc.trim().is_empty() {
            return Some(inspect_effect(&svc).map(|val| {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                ("application/json".to_string(), text)
            }));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Project discovery & Timeline snapshot builder
// ---------------------------------------------------------------------------

fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "target" | "node_modules" | "bin" | "assets" | "docs" | "scripts" | "skills" | "ui"
        )
}

fn scan_kdenlive_dir(dir: &Path, depth: usize, max_depth: usize, seen: &mut HashSet<String>, out: &mut Vec<(u128, Value)>) {
    if depth > max_depth || out.len() >= 120 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for ent in entries.flatten() {
        let p = ent.path();
        let fname = ent.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if !should_skip_dir(&fname) {
                scan_kdenlive_dir(&p, depth + 1, max_depth, seen, out);
            }
        } else if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("kdenlive"))
            && !fname.starts_with('.')
        {
            let norm = norm_path(&p);
            let key = norm.to_ascii_lowercase();
            if seen.insert(key) {
                let mtime = MltProject::file_mtime_ms(&p).unwrap_or(0);
                let size = ent.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((
                    mtime,
                    json!({
                        "name": fname,
                        "path": norm,
                        "mtime_ms": mtime,
                        "size_bytes": size,
                    }),
                ));
            }
        }
    }
}

fn discover_projects(search_dir: Option<&str>, limit: usize) -> Vec<Value> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(sd) = search_dir.map(str::trim).filter(|s| !s.is_empty()) {
        roots.push(PathBuf::from(sd));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.join("edits"));
        roots.push(cwd);
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        roots.push(PathBuf::from(home).join("Videos"));
    }

    let mut seen = HashSet::new();
    let mut found: Vec<(u128, Value)> = Vec::new();
    for root in roots {
        if root.is_dir() {
            scan_kdenlive_dir(&root, 0, 3, &mut seen, &mut found);
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().take(limit).map(|(_, v)| v).collect()
}

fn build_timeline_snapshot(
    project_path: &str,
    search_dir: Option<&str>,
    focus_time_s: Option<f64>,
) -> AppResult<Value> {
    let proj = MltProject::load(project_path)?;
    let fps = proj.fps();
    let inspect = proj.inspect_json_filtered(false, None, true);
    let validation = validate_project_op(&json!({ "project_path": project_path }))
        .unwrap_or_else(|_| json!({ "valid": true, "errors": [], "warnings": [] }));
    let motions = list_motion_graphics_op(&json!({ "project_path": project_path, "check_stale": false }))
        .unwrap_or_else(|_| json!({ "count": 0, "draft_count": 0, "motion_graphics": [] }));

    let mut ec_by_producer: HashMap<String, (String, String)> = HashMap::new();
    if let Some(arr) = motions.get("motion_graphics").and_then(Value::as_array) {
        for m in arr {
            if let Some(pid) = m.get("producer_id").and_then(Value::as_str) {
                let tier = m.get("tier").and_then(Value::as_str).unwrap_or("master").to_string();
                let id = m.get("motion_id").and_then(Value::as_str).unwrap_or("").to_string();
                ec_by_producer.insert(pid.to_string(), (tier, id));
            }
        }
    }

    let mut tracks_out = Vec::new();
    if let Some(tracks) = inspect.get("tracks").and_then(Value::as_array) {
        for t in tracks {
            let mut t_clone = t.clone();
            if let Some(entries) = t_clone.get_mut("entries").and_then(Value::as_array_mut) {
                let mut clip_count = 0usize;
                for e in entries.iter_mut() {
                    if let Some(obj) = e.as_object_mut() {
                        let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
                        if kind == "clip" || kind == "entry" {
                            clip_count += 1;
                            let start = obj.get("start_s").and_then(Value::as_f64).unwrap_or(0.0);
                            let dur = obj.get("duration_s").and_then(Value::as_f64).unwrap_or(0.0);
                            obj.insert(
                                "end_s".to_string(),
                                json!(((start + dur) * 1000.0).round() / 1000.0),
                            );
                            if let Some(pid) = obj.get("producer").and_then(Value::as_str) {
                                if let Some((tier, ec_id)) = ec_by_producer.get(pid) {
                                    obj.insert("ec_tier".to_string(), json!(tier));
                                    obj.insert("ec_id".to_string(), json!(ec_id));
                                }
                            }
                        }
                    }
                }
                if let Some(tobj) = t_clone.as_object_mut() {
                    tobj.insert("clip_count".to_string(), json!(clip_count));
                }
            }
            tracks_out.push(t_clone);
        }
    }

    let markers_out: Vec<Value> = inspect
        .get("markers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|m| {
                    let pos = m.get("pos").and_then(Value::as_u64).unwrap_or(0);
                    let time_s = (frames_to_seconds(pos, fps) * 1000.0).round() / 1000.0;
                    json!({
                        "pos": pos,
                        "time_s": time_s,
                        "comment": m.get("comment").and_then(Value::as_str).unwrap_or(""),
                        "type": m.get("type").and_then(Value::as_i64).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let trans_out: Vec<Value> = inspect
        .get("custom_transitions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|tr| {
                    let in_f = tr.get("in").and_then(Value::as_str).map(|s| parse_xml_frame(s, fps)).unwrap_or(0);
                    let out_f = tr.get("out").and_then(Value::as_str).map(|s| parse_xml_frame(s, fps)).unwrap_or(in_f);
                    json!({
                        "id": tr.get("id"),
                        "service": tr.get("service"),
                        "a_track": tr.get("a_track"),
                        "b_track": tr.get("b_track"),
                        "start_s": (frames_to_seconds(in_f, fps) * 1000.0).round() / 1000.0,
                        "end_s": (frames_to_seconds(out_f + 1, fps) * 1000.0).round() / 1000.0,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let undo_count = MltProject::list_snapshots(project_path)
        .map(|v| v.len())
        .unwrap_or(0);
    let redo_count = MltProject::list_redo_snapshots(project_path).len();
    let projects = discover_projects(search_dir, 25);

    let p = Path::new(project_path);
    let project_name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(project_path)
        .to_string();

    Ok(json!({
        "project_path": norm_path(p),
        "project_name": project_name,
        "fps": inspect["fps"],
        "total_duration_s": inspect["total_duration_s"],
        "total_duration_tc": inspect["total_duration_tc"],
        "profile": inspect["profile"],
        "file_mtime_ms": inspect["file_mtime_ms"],
        "kdenlive_lock_detected": inspect["kdenlive_lock_detected"],
        "focus_time_s": focus_time_s,
        "tracks": tracks_out,
        "markers": markers_out,
        "custom_transitions": trans_out,
        "missing_media": inspect["missing_media"],
        "validation": {
            "valid": validation["valid"],
            "errors": validation["errors"],
            "warnings": validation["warnings"],
        },
        "motion_count": motions["count"],
        "motion_draft_count": motions["draft_count"],
        "undo_count": undo_count,
        "redo_count": redo_count,
        "projects": projects,
    }))
}

fn wrap_structured_result(summary: String, structured: Value) -> Value {
    json!({
        "__mcp_text_summary": summary,
        "__mcp_structured_content": structured,
    })
}

fn open_timeline_ui(args: &Value) -> AppResult<Value> {
    let search_dir = opt_str(args, "search_dir");
    let focus_time_s = args.get("focus_time_s").and_then(Value::as_f64);
    let explicit_path = opt_str(args, "project_path").map(String::from);

    let target_path = if let Some(p) = explicit_path {
        Some(p)
    } else {
        discover_projects(search_dir, 1)
            .first()
            .and_then(|v| v.get("path"))
            .and_then(Value::as_str)
            .map(String::from)
    };

    if let Some(path) = target_path {
        let snap = build_timeline_snapshot(&path, search_dir, focus_time_s)?;
        let summary = format!(
            "Kdenlive Timeline Studio aberto para '{}' ({}, {} faixas, {} marcadores, {} draft(s) EffectCraft, válido={}).",
            snap["project_name"].as_str().unwrap_or(&path),
            snap["total_duration_tc"].as_str().unwrap_or("00:00:00.000"),
            snap["tracks"].as_array().map(|a| a.len()).unwrap_or(0),
            snap["markers"].as_array().map(|a| a.len()).unwrap_or(0),
            snap["motion_draft_count"].as_u64().unwrap_or(0),
            snap["validation"]["valid"].as_bool().unwrap_or(true),
        );
        Ok(wrap_structured_result(summary, snap))
    } else {
        let projects = discover_projects(search_dir, 25);
        let payload = json!({
            "project_path": null,
            "projects": projects,
        });
        let summary = "Kdenlive Timeline Studio aberto sem projeto selecionado (nenhum arquivo .kdenlive encontrado nas pastas padrão).".to_string();
        Ok(wrap_structured_result(summary, payload))
    }
}

struct TmpDir(PathBuf);
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn encode_base64_local(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn ui_render_frame(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let proj = MltProject::load(project_path)?;
    let fps = proj.fps();
    let time_s = parse_time_value(args.get("time_tc"), fps);
    let mode = opt_str(args, "mode").unwrap_or("normal").to_ascii_lowercase();
    let split = opt_f64(args, "split_position", 0.5);
    let frame = (time_s.max(0.0) * fps).round() as u64;

    let tmp_dir = std::env::temp_dir().join(format!("kdenlive_ui_{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&tmp_dir)?;
    let _guard = TmpDir(tmp_dir.clone());
    let raw_img = tmp_dir.join("frame.png");
    let compact_jpg = tmp_dir.join("frame_compact.jpg");

    match mode.as_str() {
        "compare_raw" => {
            render_preview_compare_raw(
                &proj,
                project_path,
                &norm_path(&raw_img),
                time_s,
                fps,
                split,
            )?;
        }
        "scopes" => {
            let scope_args = json!({
                "project_path": project_path,
                "output_path": norm_path(&raw_img),
                "time_tc": time_s,
                "return_image": false,
            });
            crate::nle_pro::dispatch("kdenlive_render_scopes", &scope_args)
                .ok_or_else(|| AppError::process("kdenlive_render_scopes indisponível"))??;
        }
        _ => {
            let melt = find_binary("melt").ok_or_else(|| {
                AppError::missing_tool(
                    "melt não encontrado. Instale com: winget install KDE.Kdenlive",
                )
            })?;
            render_exact_project_frame(&melt, project_path, &raw_img, frame)?;
        }
    }

    // Compress preview to <= 960px JPEG when ffmpeg is available so payload stays small (< 200 KB)
    let (final_bytes, mime) = if let Some(ffmpeg) = find_binary("ffmpeg") {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-y", "-hide_banner", "-i"])
            .arg(&raw_img)
            .args([
                "-vf",
                "scale='min(960,iw)':-2",
                "-q:v",
                "4",
                "-frames:v",
                "1",
            ])
            .arg(&compact_jpg);
        let ok = run_cmd_timeout(
            &mut cmd,
            default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 30),
            "ffmpeg ui preview compress",
        )
        .map(|o| o.status.success())
        .unwrap_or(false);
        if ok && compact_jpg.is_file() {
            (fs::read(&compact_jpg)?, "image/jpeg")
        } else {
            (fs::read(&raw_img)?, "image/png")
        }
    } else {
        (fs::read(&raw_img)?, "image/png")
    };

    let b64 = encode_base64_local(&final_bytes);
    let data_url = format!("data:{mime};base64,{b64}");
    let payload = json!({
        "status": "ui_frame_rendered",
        "project_path": norm_path(Path::new(project_path)),
        "time_s": (time_s * 1000.0).round() / 1000.0,
        "frame": frame,
        "mode": mode,
        "size_bytes": final_bytes.len(),
        "data_url": data_url,
    });
    Ok(wrap_structured_result(
        format!("Frame {frame} ({time_s:.2}s, modo {mode}) renderizado para o monitor."),
        payload,
    ))
}

fn ui_quick_action(args: &Value) -> AppResult<Value> {
    let project_path = req_str(args, "project_path")?;
    let action = req_str(args, "action")?.trim().to_ascii_lowercase();

    let message = match action.as_str() {
        "reload" => "Timeline recarregada do disco.".to_string(),
        "undo" => {
            let r = MltProject::restore_snapshot(project_path, None, 1)?;
            format!(
                "Undo aplicado (snapshot {}).",
                r["restored_snapshot_id"].as_str().unwrap_or("-")
            )
        }
        "redo" => {
            let r = MltProject::redo_snapshot(project_path, None, 1)?;
            format!(
                "Redo aplicado (backup {}).",
                r["restored_redo_id"].as_str().unwrap_or("-")
            )
        }
        "promote_drafts" => {
            let list = list_motion_graphics_op(&json!({ "project_path": project_path, "check_stale": false }))?;
            let draft_ids: Vec<String> = list
                .get("motion_graphics")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter(|m| m.get("tier").and_then(Value::as_str) == Some("draft"))
                        .filter_map(|m| m.get("motion_id").and_then(Value::as_str).map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            if draft_ids.is_empty() {
                "Nenhum motion graphic em draft para promover.".to_string()
            } else {
                let mut proj = MltProject::load(project_path)?;
                for mid in &draft_ids {
                    update_motion_graphic_in_project(
                        &mut proj,
                        project_path,
                        &json!({
                            "project_path": project_path,
                            "motion_id": mid,
                            "quality": "best",
                            "resolution": "full",
                        }),
                    )?;
                }
                proj.save()?;
                format!("{} motion graphic(s) promovido(s) de draft para Master.", draft_ids.len())
            }
        }
        "toggle_mute" | "toggle_hide" => {
            let track = req_str(args, "track")?;
            let mut proj = MltProject::load(project_path)?;
            let inspect = proj.inspect_json_filtered(false, Some(track), false);
            let tr = inspect
                .get("tracks")
                .and_then(Value::as_array)
                .and_then(|a| a.first());
            let cur_muted = tr.and_then(|t| t.get("muted")).and_then(Value::as_bool).unwrap_or(false);
            let cur_hidden = tr.and_then(|t| t.get("hidden")).and_then(Value::as_bool).unwrap_or(false);
            let mut st_args = json!({ "project_path": project_path, "track": track });
            if action == "toggle_mute" {
                st_args["muted"] = json!(!cur_muted);
            } else {
                st_args["hidden"] = json!(!cur_hidden);
            }
            let pl_id = proj.resolve_track_id(track)?;
            let m = st_args.get("muted").and_then(Value::as_bool);
            let h = st_args.get("hidden").and_then(Value::as_bool);
            proj.set_track_state(&pl_id, None, m, h, None)?;
            proj.save()?;
            format!("Faixa '{track}' atualizada ({action}).")
        }
        "remove_clip" => {
            let track = req_str(args, "track")?;
            let entry_index = args
                .get("entry_index")
                .and_then(Value::as_u64)
                .ok_or_else(|| AppError::invalid_arg("Informe entry_index para remove_clip."))?;
            let ripple = opt_bool(args, "ripple", true);
            crate::tools::dispatch(
                "kdenlive_remove_clip",
                &json!({
                    "project_path": project_path,
                    "track": track,
                    "entry_index": entry_index,
                    "ripple": ripple,
                }),
            )?;
            format!("Clipe #{entry_index} removido de '{track}'.")
        }
        "close_gaps" => {
            let track = opt_str(args, "track").unwrap_or("V1");
            let mut proj = MltProject::load(project_path)?;
            let r = close_gaps_op(&mut proj, &json!({ "track": track }))?;
            proj.save()?;
            format!(
                "{} lacuna(s) fechada(s) em '{track}'.",
                r["gaps_removed"].as_u64().unwrap_or(0)
            )
        }
        "open_in_kdenlive" => {
            let r = open_in_app(project_path)?;
            let upgraded = r["upgraded_to_gui_1_1"].as_bool().unwrap_or(false);
            let warns: Vec<&str> = r["gui_warnings"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut msg = if upgraded {
                "Projeto convertido para formato Kdenlive 1.1 e aberto no Kdenlive Desktop.".to_string()
            } else {
                "Projeto enviado para o Kdenlive Desktop.".to_string()
            };
            if !warns.is_empty() {
                msg.push_str(&format!(" Aviso: {}", warns.join(" ")));
            }
            msg
        }
        other => {
            return Err(AppError::invalid_arg(format!(
                "Ação rápida desconhecida: '{other}'."
            )));
        }
    };

    let timeline = build_timeline_snapshot(project_path, None, None)?;
    let payload = json!({
        "status": "quick_action_complete",
        "action": action,
        "message": message,
        "timeline": timeline,
    });
    Ok(wrap_structured_result(message, payload))
}

fn ui_list_projects(args: &Value) -> AppResult<Value> {
    let search_dir = opt_str(args, "search_dir");
    let limit = opt_usize(args, "limit", 30).clamp(1, 100);
    let projects = discover_projects(search_dir, limit);
    let count = projects.len();
    let payload = json!({
        "status": "projects_listed",
        "count": count,
        "projects": projects,
    });
    Ok(wrap_structured_result(
        format!("{count} projeto(s) .kdenlive encontrado(s)."),
        payload,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_html_is_nonempty_and_under_limit() {
        let html = timeline_app_html();
        assert!(html.contains("Kdenlive Timeline"));
        assert!(html.contains("McpExtApps"));
        assert!(html.len() < 10 * 1024 * 1024);
    }

    #[test]
    fn open_timeline_ui_and_resource_templates_work() {
        let tmp = std::env::temp_dir().join(format!("kdenlive_app_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&tmp).unwrap();
        let proj = tmp.join("demo.kdenlive");
        let pstr = proj.to_str().unwrap();

        crate::tools::dispatch(
            "kdenlive_create_project",
            &json!({ "project_path": pstr, "preset": "youtube_1080p30" }),
        )
        .unwrap();
        crate::tools::dispatch(
            "kdenlive_add_marker",
            &json!({ "project_path": pstr, "time_tc": 1.5, "comment": "Intro" }),
        )
        .unwrap();

        let res = open_timeline_ui(&json!({ "project_path": pstr })).unwrap();
        assert!(res["__mcp_text_summary"].as_str().unwrap().contains("demo.kdenlive"));
        assert_eq!(res["__mcp_structured_content"]["project_name"], json!("demo.kdenlive"));
        assert_eq!(
            res["__mcp_structured_content"]["markers"].as_array().map(|a| a.len()),
            Some(1)
        );

        // Dynamic resource templates
        let encoded = norm_path(&proj).replace(':', "%3A").replace('/', "%2F");
        let (mime_s, summary_json) =
            try_read_resource(&format!("kdenlive://project/{encoded}/summary"))
                .unwrap()
                .unwrap();
        assert_eq!(mime_s, "application/json");
        assert!(summary_json.contains("demo.kdenlive"));

        let (mime_m, markers_json) =
            try_read_resource(&format!("kdenlive://project/{encoded}/markers"))
                .unwrap()
                .unwrap();
        assert_eq!(mime_m, "application/json");
        assert!(markers_json.contains("Intro"));

        let (mime_ui, ui_html) = try_read_resource(TIMELINE_APP_URI).unwrap().unwrap();
        assert_eq!(mime_ui, TIMELINE_APP_MIME);
        assert!(ui_html.contains("<!doctype html>"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn tool_meta_declares_entrypoints_and_app_only_visibility() {
        let open_meta = tool_meta_for(OPEN_UI).unwrap();
        assert_eq!(open_meta["ui"]["resourceUri"], json!(TIMELINE_APP_URI));
        let eps = open_meta["com.google.antigravity/ui"]["entrypoints"]
            .as_array()
            .unwrap();
        assert_eq!(eps.len(), 2);

        for app_only in [UI_RENDER_FRAME, UI_QUICK_ACTION, UI_LIST_PROJECTS] {
            let m = tool_meta_for(app_only).unwrap();
            assert_eq!(m["ui"]["visibility"], json!(["app"]));
        }
    }
}
