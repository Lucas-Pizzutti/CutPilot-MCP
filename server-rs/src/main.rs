#![recursion_limit = "256"]

mod effects;
mod env;
mod error;
mod media;
mod mlt;
mod timecode;
mod tools;

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const SERVER_NAME: &str = "kdenlive";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

fn handle_request(req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id")?;
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let client_ver = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2024-11-05");
            let ver = if SUPPORTED_PROTOCOL_VERSIONS.contains(&client_ver) {
                client_ver
            } else {
                "2024-11-05"
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": ver,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    },
                    "instructions": "Regra 1 (Contexto ambíguo): quando o usuário chamar /kdenlive ou pedir uma edição vaga/com pouco contexto (ex.: 'edita isso', 'faz uma edição legal', 'melhora esse vídeo'), faça primeiro perguntas objetivas e curtas (múltipla escolha ou bullets) sobre estilo desejado, movimento de câmera/zoom (sem zoom vs push-in/impacto), cor/VFX, áudio/voz/SFX e texto/legendas/transições antes de editar. Se o pedido já for claro, execute direto. Regra 2 (Resolução e enquadramento): sempre preserve a resolução, proporção (aspect ratio) e FPS originais da mídia de entrada (prefira kdenlive_auto_project_from_media ou match_media) e NÃO adicione bordas pretas, letterbox ou pillarbox (ex.: frei0r.letterb0xed, crop/pad com barras), salvo pedido explícito. Use kdenlive_list_effects, kdenlive_inspect_effect e kdenlive_list_assets para descobrir filtros, LUTs, presets, lumas, overlays e SFX."
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": tools::list_tools()
            }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let res = tools::dispatch(name, &args);
            match res {
                Ok(value) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
                        }],
                        "isError": false
                    }
                })),
                Err(err) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&json!({
                                "error": err.message,
                                "type": err.kind
                            })).unwrap_or_else(|_| err.to_string())
                        }],
                        "isError": true
                    }
                })),
            }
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

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break; };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_request(&req),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32700,
                    "message": format!("Parse error: {e}")
                }
            })),
        };
        if let Some(msg) = resp {
            if let Ok(serialized) = serde_json::to_string(&msg) {
                let _ = writeln!(out, "{serialized}");
                let _ = out.flush();
            }
        }
    }
}
