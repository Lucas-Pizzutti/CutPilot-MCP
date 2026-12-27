#![recursion_limit = "256"]

mod catalog;
mod craftsuite;
mod effectcraft;
mod effectcraft_lifecycle;
mod effectcraft_vfx;
mod effects;
mod env;
mod error;
mod library;
mod mcp_app;
mod media;
mod mlt;
mod nle_pro;
mod phase2;
mod phase3_features;
mod phase4_utils;
mod timecode;
mod tools;
mod wave4;
mod wave5;
mod wave6;

use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

const SERVER_NAME: &str = "kdenlive";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_INLINE_IMAGE_BYTES: u64 = 4 * 1024 * 1024;

static STDOUT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static ACTIVE_CANCELS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
static ACTIVE_TOOL_CTX: OnceLock<Mutex<RequestContext>> = OnceLock::new();
static ACTIVE_TOOLSET_FILTER: OnceLock<tools::ToolsetFilter> = OnceLock::new();

fn active_toolset_filter() -> &'static tools::ToolsetFilter {
    ACTIVE_TOOLSET_FILTER.get_or_init(|| {
        let profile = std::env::var("KDENLIVE_MCP_PROFILE").ok();
        let toolsets = std::env::var("KDENLIVE_MCP_TOOLSETS").ok();
        tools::ToolsetFilter::from_profile_and_list(profile.as_deref(), toolsets.as_deref())
    })
}

#[derive(Clone, Default)]
struct RequestContext {
    progress_token: Option<Value>,
    cancel_flag: Option<Arc<AtomicBool>>,
}

thread_local! {
    static REQUEST_CTX: RefCell<RequestContext> = RefCell::new(RequestContext::default());
}

fn write_json_line(msg: &Value) {
    let lock = STDOUT_LOCK.get_or_init(|| Mutex::new(()));
    if let Ok(_guard) = lock.lock() {
        if let Ok(serialized) = serde_json::to_string(msg) {
            let stdout = io::stdout();
            let mut handle = stdout.lock();
            let _ = writeln!(handle, "{serialized}");
            let _ = handle.flush();
        }
    }
}

fn id_key(id: &Value) -> String {
    match id {
        Value::String(s) => format!("s:{s}"),
        Value::Number(n) => format!("n:{n}"),
        other => format!("v:{other}"),
    }
}

fn register_cancel(id: &Value) -> (String, Arc<AtomicBool>) {
    let key = id_key(id);
    let flag = Arc::new(AtomicBool::new(false));
    let map = ACTIVE_CANCELS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.insert(key.clone(), Arc::clone(&flag));
    }
    (key, flag)
}

fn unregister_cancel(key: &str) {
    let map = ACTIVE_CANCELS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.remove(key);
    }
}

fn cancel_request_by_id(request_id: &Value) -> bool {
    let key = id_key(request_id);
    let map = ACTIVE_CANCELS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock() {
        if let Some(flag) = guard.get(&key) {
            flag.store(true, Ordering::Relaxed);
            return true;
        }
    }
    false
}

struct RequestContextGuard {
    prev_tls: RequestContext,
}

impl RequestContextGuard {
    fn activate(progress_token: Option<Value>, cancel_flag: Option<Arc<AtomicBool>>) -> Self {
        let next = RequestContext {
            progress_token,
            cancel_flag,
        };
        let prev_tls = REQUEST_CTX.with(|cell| cell.replace(next.clone()));
        let global = ACTIVE_TOOL_CTX.get_or_init(|| Mutex::new(RequestContext::default()));
        if let Ok(mut guard) = global.lock() {
            *guard = next;
        }
        Self { prev_tls }
    }
}

impl Drop for RequestContextGuard {
    fn drop(&mut self) {
        let prev = std::mem::take(&mut self.prev_tls);
        REQUEST_CTX.with(|cell| {
            *cell.borrow_mut() = prev;
        });
        let global = ACTIVE_TOOL_CTX.get_or_init(|| Mutex::new(RequestContext::default()));
        if let Ok(mut guard) = global.lock() {
            *guard = RequestContext::default();
        }
    }
}

/// Returns the active request's cancellation flag (checking thread-local context first,
/// then falling back to the active tool context so scoped worker threads inherit cancellation).
pub fn current_cancel_flag() -> Option<Arc<AtomicBool>> {
    let tls_flag = REQUEST_CTX.with(|cell| cell.borrow().cancel_flag.clone());
    if tls_flag.is_some() {
        return tls_flag;
    }
    ACTIVE_TOOL_CTX
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|g| g.cancel_flag.clone())
}

/// Returns true if the currently executing MCP request was cancelled by the client.
pub fn is_cancelled() -> bool {
    current_cancel_flag()
        .map(|f| f.load(Ordering::Relaxed))
        .unwrap_or(false)
}

/// Emits an MCP `notifications/progress` message to stdout if the active `tools/call`
/// request provided a `_meta.progressToken`.
pub fn emit_progress(progress: f64, total: Option<f64>, message: Option<&str>) {
    let token = REQUEST_CTX
        .with(|cell| cell.borrow().progress_token.clone())
        .or_else(|| {
            ACTIVE_TOOL_CTX
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.progress_token.clone())
        });
    let Some(token) = token else {
        return;
    };

    let mut params = Map::new();
    params.insert("progressToken".to_string(), token);
    params.insert("progress".to_string(), json!(progress));
    if let Some(t) = total {
        params.insert("total".to_string(), json!(t));
    }
    if let Some(m) = message {
        params.insert("message".to_string(), json!(m));
    }
    let notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/progress",
        "params": Value::Object(params),
    });
    write_json_line(&notif);
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn detect_image_mime(path: &Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

fn tool_annotations_for(name: &str) -> Value {
    if let Some((ro, destr, idem, ow)) = nle_pro::tool_annotation_flags(name)
        .or_else(|| craftsuite::tool_annotation_flags(name))
        .or_else(|| effectcraft_vfx::tool_annotation_flags(name))
        .or_else(|| wave4::tool_annotation_flags(name))
        .or_else(|| wave5::tool_annotation_flags(name))
        .or_else(|| match name {
            wave6::H => Some((true,false,true,false)),
            wave6::B => Some((false,false,false,true)),
            _ => None,
        })
        .or_else(|| phase4_utils::tool_annotation_flags(name))
        .or_else(|| mcp_app::tool_annotation_flags(name))
    {
        return json!({
            "readOnlyHint": ro,
            "destructiveHint": destr,
            "idempotentHint": idem,
            "openWorldHint": ow
        });
    }
    let read_only = matches!(
        name,
        "kdenlive_check_environment"
            | "kdenlive_list_presets"
            | "kdenlive_inspect_project"
            | "kdenlive_validate_project"
            | "kdenlive_probe_media"
            | "kdenlive_probe_batch"
            | "kdenlive_detect_silence"
            | "kdenlive_detect_scenes"
            | "kdenlive_list_effects"
            | "kdenlive_inspect_effect"
            | "kdenlive_list_assets"
            | "kdenlive_analyze_audio"
            | "kdenlive_detect_beats"
            | "kdenlive_list_snapshots"
            | "kdenlive_inspect_effectcraft"
            | "kdenlive_list_motion_graphics"
            | "kdenlive_list_libraries"
            | "kdenlive_search_library"
    );
    let destructive = matches!(
        name,
        "kdenlive_remove_clip"
            | "kdenlive_remove_filter"
            | "kdenlive_remove_transition"
            | "kdenlive_remove_marker"
            | "kdenlive_remove_track"
            | "kdenlive_auto_cut_silence"
            | "kdenlive_batch_edit"
            | "kdenlive_undo"
            | "kdenlive_redo"
            | "kdenlive_swap_proxy"
            | "kdenlive_export_video"
            | "kdenlive_lossless_cut"
            | "kdenlive_extract_audio"
            | "kdenlive_generate_proxy"
            | "kdenlive_stabilize_video"
            | "kdenlive_render_preview"
            | "kdenlive_render_contact_sheet"
            | "kdenlive_generate_filmstrip"
            | "kdenlive_render_effectcraft"
            | "kdenlive_clean_motion_cache"
            | "kdenlive_update_motion_graphic"
            | "kdenlive_create_effectcraft_template"
            | "kdenlive_remove_library"
    );
    let idempotent = read_only
        || matches!(
            name,
            "kdenlive_set_track_state"
                | "kdenlive_update_title"
                | "kdenlive_update_filter"
                | "kdenlive_import_media"
                | "kdenlive_export_chapters"
                | "kdenlive_add_library"
                | "kdenlive_sync_library"
                | "kdenlive_stage_asset"
                | "kdenlive_export_credits"
        );
    let open_world = name == "kdenlive_fetch_asset";
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": idempotent,
        "openWorldHint": open_world
    })
}

fn list_annotated_tools() -> Value {
    let mut list = tools::filter_tools(tools::list_tools(), active_toolset_filter());
    if let Some(arr) = list.as_array_mut() {
        for item in arr.iter_mut() {
            if let Some(obj) = item.as_object_mut() {
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                obj.insert("annotations".to_string(), tool_annotations_for(&name));
                if let Some(meta) = mcp_app::tool_meta_for(&name) {
                    obj.insert("_meta".to_string(), meta);
                }
            }
        }
    }
    list
}

fn mcp_resources_list() -> Value {
    json!([
        {
            "uri": "kdenlive://presets",
            "name": "Kdenlive Project & Export Presets",
            "mimeType": "application/json",
            "description": "Presets prontos de projeto (1080p, 4K, Reels, Cinema) e exportação."
        },
        {
            "uri": "kdenlive://assets",
            "name": "Kdenlive Local Assets Library",
            "mimeType": "application/json",
            "description": "Catálogo local de presets de efeitos, LUTs .cube, overlays, máscaras luma, SFX e templates EffectCraft (assets/motion/)."
        },
        {
            "uri": "kdenlive://motion-catalog",
            "name": "EffectCraft Motion Graphics Catalog",
            "mimeType": "application/json",
            "description": "Catálogo unificado de templates locais (.ecproj/.ectemplate), 8 templates built-in do EffectCraft e 8 text presets nativos."
        },
        {
            "uri": "kdenlive://effectcraft-jsx-cookbook",
            "name": "EffectCraft JSX Cookbook",
            "mimeType": "text/markdown",
            "description": "Receitas JSX verificadas para EffectCraft (KDENLIVE_WIDTH/HEIGHT/FPS, sourceRectAtTime, easing por expressão, texto cinético e undo groups)."
        },
        {
            "uri": "kdenlive://libraries",
            "name": "Kdenlive Local & Optional External Libraries",
            "mimeType": "application/json",
            "description": "Registro de bibliotecas locais configuradas (~/.kdenlive-mcp/libraries.json), pastas nativas Kdenlive/EffectCraft, status de sandbox e provedores externos opcionais."
        },
        {
            "uri": "kdenlive://craft-suite",
            "name": "ArtCraft / CraftSuite Ecosystem Status",
            "mimeType": "application/json",
            "description": "Inventário ao vivo dos aplicativos open-source em Rust da família ArtCraft/storytold (EffectCraft, SoundCraft, PhotoCraft, VectorCraft, LightCraft, AniCraft, DeckCraft, DesignCraft, FigCraft, MaterialCraft, TextureCraft, FilmCraft) e gateway craft-ai-mcp."
        },
        {
            "uri": "kdenlive://color-and-audio-specs",
            "name": "Color Grading, Safe Zones & Audio Loudness Specs",
            "mimeType": "application/json",
            "description": "Especificações técnicas de loudness (LUFS/True Peak), safe zones (16:9 e 9:16) e receitas MLT validadas (timeremap, glaxnimate, lift_gamma_gain, afftdn, pillar_echo)."
        },
        {
            "uri": mcp_app::TIMELINE_APP_URI,
            "name": "Kdenlive Timeline Studio (MCP App UI)",
            "mimeType": mcp_app::TIMELINE_APP_MIME,
            "description": "Interface interativa autocontida (SEP-1865 / @modelcontextprotocol/ext-apps) para timeline multi-faixa, scrubbing no melt, validação e ações rápidas.",
            "_meta": {
                "ui": {
                    "prefersBorder": false
                }
            }
        }
    ])
}

fn handle_resources_read(id: &Value, params: &Value) -> Value {
    let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
    if let Some(res) = mcp_app::try_read_resource(uri) {
        return match res {
            Ok((mime, text)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": mime,
                        "text": text
                    }]
                }
            }),
            Err(err) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32603,
                    "message": err.message
                }
            }),
        };
    }
    match uri {
        "kdenlive://presets" => {
            let val = env::list_presets_json();
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": "application/json",
                        "text": text
                    }]
                }
            })
        }
        "kdenlive://assets" => match effects::list_assets(None) {
            Ok(val) => {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": text
                        }]
                    }
                })
            }
            Err(err) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32603,
                    "message": err.message
                }
            }),
        },
        "kdenlive://motion-catalog" => {
            let val = effectcraft_lifecycle::motion_catalog_resource_json();
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": "application/json",
                        "text": text
                    }]
                }
            })
        }
        "kdenlive://effectcraft-jsx-cookbook" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/markdown",
                    "text": effectcraft_lifecycle::effectcraft_jsx_cookbook_text()
                }]
            }
        }),
        "kdenlive://libraries" => {
            let val = library::libraries_resource_json();
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": "application/json",
                        "text": text
                    }]
                }
            })
        }
        "kdenlive://craft-suite" => {
            let val = craftsuite::craft_suite_resource_json();
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": "application/json",
                        "text": text
                    }]
                }
            })
        }
        "kdenlive://color-and-audio-specs" => {
            let val = nle_pro::color_and_audio_specs_resource_json();
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": "application/json",
                        "text": text
                    }]
                }
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32602,
                "message": format!("Resource URI desconhecida: {uri}")
            }
        }),
    }
}

fn mcp_prompts_list() -> Value {
    json!([
        {
            "name": "edit-reels",
            "description": "Edição dinâmica vertical 9:16 com cortes de silêncio, legendas estilizadas ASS, zoom/ritmo e áudio normalizado.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo de entrada (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Estilo visual/ritmo desejado (ex.: dinâmico, clean, impactante)",
                    "required": false
                }
            ]
        },
        {
            "name": "clean-podcast",
            "description": "Limpeza de silêncios, normalização EBU R128, preset clean_voice_podcast, ducking de trilha e exportação de capítulos YouTube.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo/áudio do podcast (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Tom/ritmo desejado (ex.: natural, ágil, broadcast)",
                    "required": false
                }
            ]
        },
        {
            "name": "cinematic-grade",
            "description": "Preservação de resolução/FPS originais, aplicação de LUT .cube ou preset cinematográfico, fades suaves, preview inline e exportação GPU.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo original (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Look cinematográfico desejado (ex.: teal_and_gold, warm_cinema, filmic)",
                    "required": false
                }
            ]
        },
        {
            "name": "motion-graphics",
            "description": "Combina EffectCraft (motion graphics com canal alpha, lower-thirds, títulos cinéticos, badges e scripts JSX) diretamente na timeline do Kdenlive.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo base (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Tipo de motion graphic desejado (ex.: lower_third_modern, title_kinetic_hero, callout_badge ou script JSX)",
                    "required": false
                }
            ]
        },
        {
            "name": "youtube-graphics-pack",
            "description": "Pacote completo para YouTube: lower-thirds, chapter cards sincronizados com marcadores, CTA Inscreva-se e transições stinger com SFX.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo principal (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Identidade visual/tom desejado (ex.: tech, educacional, corporativo)",
                    "required": false
                }
            ]
        },
        {
            "name": "reels-viral-graphics",
            "description": "Gráficos verticais 9:16 com safe zones: hook inicial, KPIs/callouts, legendas cinéticas e fluxo Draft → Master.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo vertical (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Ritmo visual desejado (ex.: impactante, clean, creator)",
                    "required": false
                }
            ]
        },
        {
            "name": "youtube-full-production",
            "description": "Produção completa YouTube combinando Kdenlive + EffectCraft + SoundCraft (master de áudio) + PhotoCraft (thumbnail PSD) + capítulos.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo principal (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Identidade visual/tom desejado (ex.: tech, review, documental)",
                    "required": false
                }
            ]
        },
        {
            "name": "slides-to-course-video",
            "description": "Converte apresentações DeckCraft (.deckcraft/.pptx) em vídeo de aula/explicador no Kdenlive com marcadores, transições e voiceover.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do deck (.deckcraft/.pptx) ou áudio de narração (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Ritmo desejado (ex.: aula, pitch, corporativo)",
                    "required": false
                }
            ]
        },
        {
            "name": "vfx-text-behind-subject",
            "description": "Isola o apresentador/objeto com Roto Brush SAM2 (EffectCraft) para posicionar títulos gigantes ou motion graphics atrás do sujeito na timeline do Kdenlive.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do vídeo de entrada (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Estilo da tipografia atrás do sujeito (ex.: bold, editorial, neon)",
                    "required": false
                }
            ]
        },
        {
            "name": "multicam-podcast",
            "description": "Fluxo de podcast: limpeza de voz/ruído, SoundCraft round-trip, visualizador de áudio nativo, ducking e exportação de capítulos.",
            "arguments": [
                {
                    "name": "media_path",
                    "description": "Caminho do episódio principal (opcional)",
                    "required": false
                },
                {
                    "name": "style",
                    "description": "Estilo de masterização/visual (ex.: studio, broadcast, youtube)",
                    "required": false
                }
            ]
        }
    ])
}

fn handle_prompts_get(id: &Value, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments");
    let media_path = args
        .and_then(|a| a.get("media_path"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let style = args
        .and_then(|a| a.get("style"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());

    let media_clause = media_path
        .map(|p| format!(" para a mídia `{p}`"))
        .unwrap_or_default();
    let style_clause = style
        .map(|s| format!(" com estilo `{s}`"))
        .unwrap_or_default();

    let (description, prompt_text) = match name {
        "edit-reels" => (
            "Edição dinâmica vertical 9:16 para Reels/Shorts/TikTok",
            format!(
                "Monte uma edição dinâmica vertical 9:16{media_clause}{style_clause} usando o Kdenlive MCP:\n\
                 1. Faça `kdenlive_probe_media` para checar dimensões, rotação e FPS; crie projeto vertical 9:16 (ou preserve 9:16 original sem barras pretas).\n\
                 2. Remova pausas mortas com `kdenlive_auto_cut_silence` (mantendo padding natural).\n\
                 3. Normalize a voz (`kdenlive_normalize_audio`, alvo -14 LUFS) e adicione ritmo com leves push-ins (`kdenlive_transform_clip` / `kdenlive_apply_ken_burns`).\n\
                 4. Importe legendas estilizadas em ASS (com borda/sombra legíveis em vertical) via `kdenlive_add_styled_subtitles`.\n\
                 5. Valide visualmente com `kdenlive_render_contact_sheet` (`return_image: true`) antes de exportar com `kdenlive_export_video` (`preset: \"reels_vertical\"`)."
            ),
        ),
        "clean-podcast" => (
            "Limpeza, tratamento de voz, ducking e capítulos para podcast",
            format!(
                "Trate e edite o episódio de podcast{media_clause}{style_clause} usando o Kdenlive MCP:\n\
                 1. Crie o projeto preservando resolução/FPS originais com `kdenlive_auto_project_from_media`.\n\
                 2. Detecte e corte silêncios longos (`kdenlive_auto_cut_silence`) preservando respiração natural.\n\
                 3. Aplique o preset de voz `clean_voice_podcast` (`kdenlive_apply_effect_preset`) e normalize para -16 LUFS (`kdenlive_normalize_audio`).\n\
                 4. Se houver trilha de fundo, aplique `kdenlive_duck_audio` sincronizado com os segmentos de fala.\n\
                 5. Marque tópicos principais (`kdenlive_add_marker`), exporte os capítulos YouTube (`kdenlive_export_chapters`) e valide o projeto (`kdenlive_validate_project`)."
            ),
        ),
        "cinematic-grade" => (
            "Color grading cinematográfico preservando resolução e FPS originais",
            format!(
                "Faça uma finalização cinematográfica{media_clause}{style_clause} usando o Kdenlive MCP:\n\
                 1. Preserve 100% a resolução, aspect ratio e FPS originais com `kdenlive_auto_project_from_media` (sem bordas pretas/letterbox).\n\
                 2. Liste os assets locais (`kdenlive_list_assets`) e aplique uma LUT `.cube` (`kdenlive_apply_lut`) ou preset cinematográfico (`kdenlive_apply_effect_preset`) ajustando intensidade.\n\
                 3. Adicione fades suaves de entrada/saída (`kdenlive_add_fade`) e transições discretas quando houver múltiplos cortes.\n\
                 4. Renderize preview inline (`kdenlive_render_preview` / `kdenlive_render_contact_sheet` com `return_image: true`) para aprovar a cor.\n\
                 5. Exporte em alta qualidade com aceleração GPU (`kdenlive_export_video`, `hw_accel: \"auto\"`)."
            ),
        ),
        "motion-graphics" => (
            "Motion graphics com transparência (EffectCraft) compostos na timeline do Kdenlive",
            format!(
                "Adicione motion graphics profissionais com canal alpha{media_clause}{style_clause} combinando Kdenlive MCP + EffectCraft:\n\
                 1. Verifique `kdenlive_check_environment` (`ready_for_effectcraft_motion`) e liste os templates prontos em `assets/motion/` com `kdenlive_list_assets` ou `kdenlive_inspect_effectcraft`.\n\
                 2. Prepare o projeto preservando resolução/FPS originais (`kdenlive_auto_project_from_media`).\n\
                 3. Insira lower-thirds, títulos cinéticos, badges ou composições JSX customizadas diretamente em `V2` com `kdenlive_add_motion_graphic` (usando `text_overrides`, `position_tc` e `blend_mode: \"normal\"` para transparência ProRes 4444 RGBA).\n\
                 4. Opcionalmente sincronize SFX (`kdenlive_add_sfx`) no instante da animação.\n\
                 5. Valide visualmente com `kdenlive_render_preview` (`return_image: true`) e exporte com `kdenlive_export_video`."
            ),
        ),
        "youtube-graphics-pack" => (
            "Pacote completo de motion graphics YouTube (lower-thirds, chapter cards, CTA e stingers)",
            format!(
                "Monte um pacote de gráficos YouTube{media_clause}{style_clause} com Kdenlive + EffectCraft:\n\
                 1. Consulte o recurso `kdenlive://motion-catalog` para escolher templates `.ectemplate`/`.ecproj` e controles exatos.\n\
                 2. Prepare o projeto com `kdenlive_auto_project_from_media` e crie marcadores de capítulos (`kdenlive_add_marker`).\n\
                 3. Gere os chapter cards automaticamente com `kdenlive_sync_motion_graphics` (`mode: \"markers\"`, `template: \"chapter_title_card\"`) e insira `lower_third_modern` + `subscribe_cta_pill` em `quality: \"draft\"`.\n\
                 4. Adicione transições stinger nos cortes principais com `kdenlive_add_stinger_transition` (`template: \"stinger_wipe_modern\"`, `sfx: \"cinematic_whoosh\"`).\n\
                 5. Valide visualmente com `kdenlive_render_contact_sheet` (`return_image: true`), promova os drafts para master via `kdenlive_update_motion_graphic` (`quality: \"best\"`, `resolution: \"full\"`) e exporte com `kdenlive_export_video`."
            ),
        ),
        "reels-viral-graphics" => (
            "Pacote de motion graphics vertical 9:16 para Reels/Shorts/TikTok",
            format!(
                "Crie uma edição vertical 9:16 com gráficos de alta retenção{media_clause}{style_clause}:\n\
                 1. Preserve a resolução vertical 9:16 com `kdenlive_auto_project_from_media` e corte pausas mortas (`kdenlive_auto_cut_silence`).\n\
                 2. Insira um gancho nos primeiros 3s com `kdenlive_add_motion_graphic` (`template: \"reels_hook_headline\"`, `fit_mode: \"auto\"`) e métricas/destaques com `stat_counter_kpi` ou `callout_badge` (`Label`/`Value`).\n\
                 3. Aplique legendas estilizadas ASS (`kdenlive_add_styled_subtitles`) ou tipografia cinética RGBA (`kdenlive_sync_motion_graphics`, `mode: \"subtitles\"`).\n\
                 4. Inspecione rapidamente com `kdenlive_render_effectcraft` (`preview_times_s: [0.3, 1.0, 2.0]`, `return_image: true`) e exporte com `kdenlive_export_video`."
            ),
        ),
        "youtube-full-production" => (
            "Produção completa YouTube com Kdenlive + EffectCraft + SoundCraft + PhotoCraft",
            format!(
                "Conduza uma produção completa para YouTube{media_clause}{style_clause} integrando o ecossistema ArtCraft:\n\
                 1. Verifique ambiente e apps instalados com `kdenlive_check_environment` e `kdenlive_check_craft_suite`.\n\
                 2. Monte a timeline preservando resolução/FPS (`kdenlive_auto_project_from_media`), limpe pausas (`kdenlive_auto_cut_silence`) e trate a voz com `kdenlive_enhance_voice` ou `kdenlive_soundcraft_roundtrip`.\n\
                 3. Ajuste cor com `kdenlive_color_grade` validando nos scopes (`kdenlive_render_scopes`, `return_image: true`) e adicione motion graphics/stingers EffectCraft.\n\
                 4. Gere a thumbnail em camadas com `kdenlive_create_thumbnail` (PhotoCraft, `return_image: true`), exporte capítulos (`kdenlive_export_chapters`) e renderize o master GPU (`kdenlive_export_video`)."
            ),
        ),
        "slides-to-course-video" => (
            "Conversão de apresentação DeckCraft em vídeo de curso/explicador no Kdenlive",
            format!(
                "Transforme a apresentação em vídeo finalizado{media_clause}{style_clause}:\n\
                 1. Verifique `deckcraft-cli` via `kdenlive_check_craft_suite` e importe os slides com `kdenlive_import_deck_as_video` (criando clipes, transições e marcadores automáticos).\n\
                 2. Sincronize narração/trilha com `kdenlive_enhance_voice`, `kdenlive_normalize_audio` (-16 LUFS) e `kdenlive_duck_audio`.\n\
                 3. Opcionalmente destaque capítulos com `kdenlive_sync_motion_graphics` (`mode: \"markers\"`), valide com `kdenlive_render_contact_sheet` e exporte com `kdenlive_export_video`."
            ),
        ),
        "vfx-text-behind-subject" => (
            "Efeito viral de texto/motion graphic atrás do apresentador usando Roto Brush SAM2",
            format!(
                "Crie o efeito de texto atrás do sujeito{media_clause}{style_clause} combinando Kdenlive + EffectCraft VFX:\n\
                 1. Prepare o projeto com `kdenlive_auto_project_from_media` e identifique o trecho (`in_tc`/`out_tc`).\n\
                 2. Isole o apresentador em `V3` (ProRes 4444 RGBA) usando `kdenlive_vfx_roto_isolate`.\n\
                 3. Posicione o título gigante ou motion graphic em `V2` (atrás de `V3` e na frente do fundo em `V1`) com `kdenlive_add_motion_graphic`.\n\
                 4. Inspecione o recorte em `kdenlive_render_preview` (`return_image: true`) antes de exportar com `kdenlive_export_video`."
            ),
        ),
        "multicam-podcast" => (
            "Produção de podcast com voz limpa, visualizador, ducking e capítulos",
            format!(
                "Produza o episódio de podcast{media_clause}{style_clause}:\n\
                 1. Crie o projeto com `kdenlive_auto_project_from_media`, remova silêncios longos (`kdenlive_auto_cut_silence`) e trate a voz com `kdenlive_enhance_voice` (`preset: \"podcast\"`) ou `kdenlive_soundcraft_roundtrip`.\n\
                 2. Normalize para -16 LUFS (`kdenlive_normalize_audio`), aplique `kdenlive_duck_audio` na música de fundo e adicione opcionalmente `kdenlive_add_audio_visualizer`.\n\
                 3. Exporte capítulos YouTube/Podcast (`kdenlive_export_chapters`), valide (`kdenlive_validate_project`) e renderize com `kdenlive_export_video`."
            ),
        ),
        _ => {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32602,
                    "message": format!("Prompt desconhecido: {name}")
                }
            });
        }
    };

    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "description": description,
            "messages": [{
                "role": "user",
                "content": {
                    "type": "text",
                    "text": prompt_text
                }
            }]
        }
    })
}

fn execute_tool_call(
    id: &Value,
    name: &str,
    args: &Value,
    progress_token: Option<Value>,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> Value {
    if cancel_flag
        .as_ref()
        .map(|f| f.load(Ordering::Relaxed))
        .unwrap_or(false)
    {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string_pretty(&json!({
                        "error": format!("Operação '{name}' cancelada pelo cliente antes de iniciar."),
                        "type": "ProcessError"
                    })).unwrap_or_else(|_| "Operação cancelada pelo cliente.".to_string())
                }],
                "isError": true
            }
        });
    }

    let _ctx_guard = RequestContextGuard::activate(progress_token, cancel_flag);
    let res = tools::dispatch(name, args);
    match res {
        Ok(mut value) => {
            let mut inline_image: Option<Value> = None;
            let is_image_tool = matches!(
                name,
                "kdenlive_render_preview"
                    | "kdenlive_render_contact_sheet"
                    | "kdenlive_generate_filmstrip"
                    | "kdenlive_render_effectcraft"
                    | "kdenlive_render_scopes"
                    | "kdenlive_create_thumbnail"
                    | "kdenlive_render_vector_asset"
            );
            if is_image_tool
                && args.get("return_image").and_then(Value::as_bool) == Some(true)
            {
                let img_path = value
                    .get("output_path")
                    .and_then(Value::as_str)
                    .or_else(|| args.get("output_path").and_then(Value::as_str))
                    .map(String::from);
                if let Some(raw_path) = img_path {
                    let p = Path::new(&raw_path);
                    match detect_image_mime(p) {
                        Some(mime) => match fs::metadata(p) {
                            Ok(meta) if meta.is_file() && meta.len() <= MAX_INLINE_IMAGE_BYTES => {
                                if let Ok(bytes) = fs::read(p) {
                                    inline_image = Some(json!({
                                        "type": "image",
                                        "data": encode_base64(&bytes),
                                        "mimeType": mime
                                    }));
                                }
                            }
                            Ok(meta) if meta.is_file() => {
                                if let Some(obj) = value.as_object_mut() {
                                    obj.insert(
                                        "return_image_warning".to_string(),
                                        json!(format!(
                                            "Imagem inline omitida: tamanho ({} bytes) excede o limite de {} bytes.",
                                            meta.len(),
                                            MAX_INLINE_IMAGE_BYTES
                                        )),
                                    );
                                }
                            }
                            _ => {}
                        },
                        None => {
                            if let Some(obj) = value.as_object_mut() {
                                obj.insert(
                                    "return_image_warning".to_string(),
                                    json!(format!(
                                        "return_image=true ignorado porque '{}' não é uma imagem (use preview_time_s ou preview_times_s para prévia PNG inline).",
                                        p.file_name().and_then(|n| n.to_str()).unwrap_or(&raw_path)
                                    )),
                                );
                            }
                        }
                    }
                }
            }
            if let (Some(summary), Some(structured)) = (
                value.get("__mcp_text_summary").and_then(Value::as_str),
                value.get("__mcp_structured_content"),
            ) {
                return json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": summary
                        }],
                        "structuredContent": structured,
                        "isError": false
                    }
                });
            }
            let mut content = vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
            })];
            if let Some(img_block) = inline_image {
                content.push(img_block);
            }
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": content,
                    "isError": false
                }
            })
        }
        Err(err) => {
            let mut err_payload = json!({
                "error": err.message,
                "type": err.kind
            });
            if let Some(ref hint) = err.hint {
                err_payload["hint"] = json!(hint);
            }
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&err_payload).unwrap_or_else(|_| err.to_string())
                    }],
                    "isError": true
                }
            })
        }
    }
}

fn handle_request(req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    if method == "notifications/cancelled" {
        if let Some(req_id) = req.get("params").and_then(|p| p.get("requestId")) {
            let _ = cancel_request_by_id(req_id);
        }
        return None;
    }
    if method.starts_with("notifications/") {
        return None;
    }
    let id = req.get("id")?;
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let client_ver = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0]);
            let ver = if SUPPORTED_PROTOCOL_VERSIONS.contains(&client_ver) {
                client_ver
            } else {
                SUPPORTED_PROTOCOL_VERSIONS[0]
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": ver,
                    "capabilities": {
                        "tools": {},
                        "logging": {},
                        "resources": {},
                        "prompts": {}
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    },
                    "instructions": "Regra 1 (Contexto ambíguo): quando o usuário chamar /kdenlive ou pedir uma edição vaga/com pouco contexto (ex.: 'edita isso', 'faz uma edição legal', 'melhora esse vídeo'), faça primeiro perguntas objetivas e curtas (múltipla escolha ou bullets) sobre estilo desejado, movimento de câmera/zoom (sem zoom vs push-in/impacto), cor/VFX, áudio/voz/SFX e texto/legendas/transições antes de editar. Se o pedido já for claro, execute direto. Regra 2 (Resolução e enquadramento): sempre preserve a resolução, proporção (aspect ratio) e FPS originais da mídia de entrada (prefira kdenlive_auto_project_from_media ou match_media) e NÃO adicione bordas pretas, letterbox ou pillarbox (ex.: frei0r.letterb0xed, crop/pad com barras), salvo pedido explícito. Use kdenlive_list_effects, kdenlive_inspect_effect, kdenlive_list_assets e o recurso kdenlive://motion-catalog para descobrir filtros, LUTs, presets, lumas, overlays, SFX e templates EffectCraft (.ecproj/.ectemplate/built-ins). Quando EffectCraft estiver disponível (ready_for_effectcraft_motion=true), use kdenlive_add_motion_graphic (suporta quality='draft', fit_mode='auto' e batch_edit), kdenlive_list_motion_graphics, kdenlive_update_motion_graphic, kdenlive_add_stinger_transition, kdenlive_sync_motion_graphics e kdenlive_clean_motion_cache."
                }
            }))
        }
        "ping" | "logging/setLevel" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "resources/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "resources": mcp_resources_list()
            }
        })),
        "resources/templates/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "resourceTemplates": mcp_app::resource_templates_list()
            }
        })),
        "resources/read" => Some(handle_resources_read(id, &params)),
        "prompts/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "prompts": mcp_prompts_list()
            }
        })),
        "prompts/get" => Some(handle_prompts_get(id, &params)),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": list_annotated_tools()
            }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let progress_token = params
                .get("_meta")
                .and_then(|m| m.get("progressToken"))
                .cloned();
            let (key, cancel_flag) = register_cancel(id);
            let resp = execute_tool_call(id, name, &args, progress_token, Some(cancel_flag));
            unregister_cancel(&key);
            Some(resp)
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        })),
    }
}

struct ToolJob {
    id: Value,
    id_key: String,
    name: String,
    args: Value,
    progress_token: Option<Value>,
    cancel_flag: Arc<AtomicBool>,
}

fn parse_cli_toolset_filter(args: &[String]) -> Option<tools::ToolsetFilter> {
    let mut profile: Option<String> = std::env::var("KDENLIVE_MCP_PROFILE").ok();
    let mut toolsets: Option<String> = std::env::var("KDENLIVE_MCP_TOOLSETS").ok();
    let mut saw_cli = false;
    let mut i = 1usize;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some(val) = a.strip_prefix("--profile=") {
            profile = Some(val.to_string());
            saw_cli = true;
        } else if a == "--profile" && i + 1 < args.len() {
            i += 1;
            profile = Some(args[i].clone());
            saw_cli = true;
        } else if let Some(val) = a.strip_prefix("--toolsets=") {
            toolsets = Some(val.to_string());
            saw_cli = true;
        } else if a == "--toolsets" && i + 1 < args.len() {
            i += 1;
            toolsets = Some(args[i].clone());
            saw_cli = true;
        }
        i += 1;
    }
    if saw_cli || profile.is_some() || toolsets.is_some() {
        Some(tools::ToolsetFilter::from_profile_and_list(
            profile.as_deref(),
            toolsets.as_deref(),
        ))
    } else {
        None
    }
}

fn main() {
    let cli_args: Vec<String> = std::env::args().collect();
    if cli_args.iter().skip(1).any(|arg| arg == "--dump-catalog") {
        print!("{}", catalog::markdown());
        return;
    }
    if let Some(filter) = parse_cli_toolset_filter(&cli_args) {
        let _ = ACTIVE_TOOLSET_FILTER.set(filter);
    }

    let (tx, rx) = mpsc::channel::<ToolJob>();
    let worker = std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            let resp = execute_tool_call(
                &job.id,
                &job.name,
                &job.args,
                job.progress_token,
                Some(job.cancel_flag),
            );
            unregister_cancel(&job.id_key);
            write_json_line(&resp);
        }
    });

    let stdin = io::stdin();
    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break; };
        let trimmed = line.trim().trim_start_matches('\u{FEFF}').trim();
        if trimmed.is_empty() {
            continue;
        }
        let req = match serde_json::from_str::<Value>(trimmed) {
            Ok(v) => v,
            Err(e) => {
                write_json_line(&json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("Parse error: {e}")
                    }
                }));
                continue;
            }
        };

        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "tools/call" {
            if let Some(id) = req.get("id").cloned() {
                let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let progress_token = params
                    .get("_meta")
                    .and_then(|m| m.get("progressToken"))
                    .cloned();
                let (key, cancel_flag) = register_cancel(&id);
                let job = ToolJob {
                    id,
                    id_key: key,
                    name,
                    args,
                    progress_token,
                    cancel_flag,
                };
                if tx.send(job).is_err() {
                    break;
                }
            }
            continue;
        }

        if let Some(msg) = handle_request(&req) {
            write_json_line(&msg);
        }
    }

    // Close the tool queue and wait for all queued FIFO tool calls to finish cleanly.
    drop(tx);
    let _ = worker.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_base64_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64(&[0x00, 0xFF, 0x80, 0x7F]), "AP+Afw==");
    }

    #[test]
    fn tool_annotations_match_categories() {
        let ro = tool_annotations_for("kdenlive_inspect_project");
        assert_eq!(ro["readOnlyHint"], json!(true));
        assert_eq!(ro["destructiveHint"], json!(false));
        assert_eq!(ro["idempotentHint"], json!(true));
        assert_eq!(ro["openWorldHint"], json!(false));

        let snaps = tool_annotations_for("kdenlive_list_snapshots");
        assert_eq!(snaps["readOnlyHint"], json!(true));
        assert_eq!(snaps["destructiveHint"], json!(false));
        assert_eq!(snaps["idempotentHint"], json!(true));

        let chapters = tool_annotations_for("kdenlive_export_chapters");
        assert_eq!(chapters["readOnlyHint"], json!(false));
        assert_eq!(chapters["destructiveHint"], json!(false));
        assert_eq!(chapters["idempotentHint"], json!(true));

        for d_name in [
            "kdenlive_remove_clip",
            "kdenlive_undo",
            "kdenlive_swap_proxy",
            "kdenlive_export_video",
            "kdenlive_lossless_cut",
            "kdenlive_extract_audio",
            "kdenlive_generate_proxy",
            "kdenlive_stabilize_video",
            "kdenlive_render_preview",
            "kdenlive_render_contact_sheet",
            "kdenlive_generate_filmstrip",
        ] {
            let destr = tool_annotations_for(d_name);
            assert_eq!(destr["readOnlyHint"], json!(false), "{d_name}");
            assert_eq!(destr["destructiveHint"], json!(true), "{d_name}");
            assert_eq!(destr["idempotentHint"], json!(false), "{d_name}");
            assert_eq!(destr["openWorldHint"], json!(false), "{d_name}");
        }

        let open_app = tool_annotations_for("kdenlive_open_in_app");
        assert_eq!(open_app["readOnlyHint"], json!(false));
        assert_eq!(open_app["destructiveHint"], json!(false));
        assert_eq!(open_app["idempotentHint"], json!(false));

        let idem = tool_annotations_for("kdenlive_set_track_state");
        assert_eq!(idem["readOnlyHint"], json!(false));
        assert_eq!(idem["destructiveHint"], json!(false));
        assert_eq!(idem["idempotentHint"], json!(true));
        assert_eq!(idem["openWorldHint"], json!(false));

        let mut_op = tool_annotations_for("kdenlive_add_clip");
        assert_eq!(mut_op["readOnlyHint"], json!(false));
        assert_eq!(mut_op["destructiveHint"], json!(false));
        assert_eq!(mut_op["idempotentHint"], json!(false));
        assert_eq!(mut_op["openWorldHint"], json!(false));
    }

    #[test]
    fn handle_request_protocol_methods() {
        let init = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }))
        .expect("initialize response");
        assert_eq!(init["result"]["protocolVersion"], json!("2025-06-18"));
        assert_eq!(init["result"]["serverInfo"]["name"], json!("kdenlive"));
        assert!(init["result"]["capabilities"]["resources"].is_object());
        assert!(init["result"]["capabilities"]["prompts"].is_object());

        let ping = handle_request(&json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
            .expect("ping response");
        assert_eq!(ping["result"], json!({}));

        let log = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "logging/setLevel",
            "params": { "level": "info" }
        }))
        .expect("logging/setLevel response");
        assert_eq!(log["result"], json!({}));

        let res = handle_request(&json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list" }))
            .expect("resources/list response");
        let resources = res["result"]["resources"].as_array().expect("resources array");
        assert_eq!(resources.len(), 8);
        assert_eq!(resources[0]["uri"], json!("kdenlive://presets"));
        assert_eq!(resources[1]["uri"], json!("kdenlive://assets"));
        assert_eq!(resources[2]["uri"], json!("kdenlive://motion-catalog"));
        assert_eq!(resources[3]["uri"], json!("kdenlive://effectcraft-jsx-cookbook"));
        assert_eq!(resources[4]["uri"], json!("kdenlive://libraries"));
        assert_eq!(resources[5]["uri"], json!("kdenlive://craft-suite"));
        assert_eq!(resources[6]["uri"], json!("kdenlive://color-and-audio-specs"));
        assert_eq!(resources[7]["uri"], json!(mcp_app::TIMELINE_APP_URI));

        let tmpl = handle_request(&json!({ "jsonrpc": "2.0", "id": 44, "method": "resources/templates/list" }))
            .expect("resources/templates/list response");
        assert_eq!(
            tmpl["result"]["resourceTemplates"].as_array().map(|a| a.len()),
            Some(3)
        );
        let ui_read = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 45,
            "method": "resources/read",
            "params": { "uri": mcp_app::TIMELINE_APP_URI }
        }))
        .expect("ui resource read");
        assert_eq!(
            ui_read["result"]["contents"][0]["mimeType"],
            json!(mcp_app::TIMELINE_APP_MIME)
        );

        let res_cookbook = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 43,
            "method": "resources/read",
            "params": { "uri": "kdenlive://effectcraft-jsx-cookbook" }
        }))
        .expect("cookbook response");
        assert_eq!(res_cookbook["result"]["contents"][0]["mimeType"], json!("text/markdown"));
        assert!(res_cookbook["result"]["contents"][0]["text"].as_str().unwrap().contains("KDENLIVE_WIDTH"));

        assert_eq!(detect_image_mime(Path::new("frame.png")), Some("image/png"));
        assert_eq!(detect_image_mime(Path::new("clip.mov")), None);
        assert_eq!(detect_image_mime(Path::new("clip.mp4")), None);

        let res_read = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 41,
            "method": "resources/read",
            "params": { "uri": "kdenlive://presets" }
        }))
        .expect("resources/read response");
        let contents = res_read["result"]["contents"].as_array().expect("contents array");
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["uri"], json!("kdenlive://presets"));
        assert_eq!(contents[0]["mimeType"], json!("application/json"));
        let parsed_presets: Value =
            serde_json::from_str(contents[0]["text"].as_str().unwrap()).expect("valid presets json");
        assert!(parsed_presets["project_presets"].is_array());
        assert!(parsed_presets["export_presets"].is_array());

        let res_bad = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "resources/read",
            "params": { "uri": "kdenlive://nonexistent" }
        }))
        .expect("resources/read error response");
        assert_eq!(res_bad["error"]["code"], json!(-32602));

        let prompts = handle_request(&json!({ "jsonrpc": "2.0", "id": 5, "method": "prompts/list" }))
            .expect("prompts/list response");
        let prompt_arr = prompts["result"]["prompts"].as_array().expect("prompts array");
        assert_eq!(prompt_arr.len(), 10);
        assert_eq!(prompt_arr[0]["name"], json!("edit-reels"));
        assert_eq!(prompt_arr[1]["name"], json!("clean-podcast"));
        assert_eq!(prompt_arr[2]["name"], json!("cinematic-grade"));
        assert_eq!(prompt_arr[3]["name"], json!("motion-graphics"));
        assert_eq!(prompt_arr[4]["name"], json!("youtube-graphics-pack"));
        assert_eq!(prompt_arr[5]["name"], json!("reels-viral-graphics"));

        let prompt_get = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 51,
            "method": "prompts/get",
            "params": {
                "name": "edit-reels",
                "arguments": {
                    "media_path": "C:/videos/demo.mp4",
                    "style": "dinâmico"
                }
            }
        }))
        .expect("prompts/get response");
        let msg_text = prompt_get["result"]["messages"][0]["content"]["text"]
            .as_str()
            .expect("prompt message text");
        assert!(msg_text.contains("C:/videos/demo.mp4"));
        assert!(msg_text.contains("dinâmico"));
        assert!(msg_text.contains("kdenlive_add_styled_subtitles"));

        let prompt_bad = handle_request(&json!({
            "jsonrpc": "2.0",
            "id": 52,
            "method": "prompts/get",
            "params": { "name": "unknown-prompt" }
        }))
        .expect("prompts/get error response");
        assert_eq!(prompt_bad["error"]["code"], json!(-32602));

        let notif_init = handle_request(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }));
        assert!(notif_init.is_none());

        let (k, flag) = register_cancel(&json!(99));
        let notif_cancel = handle_request(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": { "requestId": 99 }
        }));
        assert!(notif_cancel.is_none());
        assert!(flag.load(Ordering::Relaxed));
        unregister_cancel(&k);
    }
}
