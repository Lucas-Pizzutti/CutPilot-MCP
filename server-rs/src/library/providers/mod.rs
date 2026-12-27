mod byok;
mod authenticated;
pub mod pexels;
pub mod pixabay;
pub mod freesound;
pub mod ambientcg;
pub mod fontsource;
pub mod knewstuff;
pub mod noto_lottie;
pub mod openverse;
pub mod polyhaven;

use crate::effectcraft::compute_motion_cache_hash;
use crate::error::{AppError, AppResult};
use crate::library::config::{
    libraries_config_path, load_config, resolved_download_dir, sanitize_library_id,
    search_cache_dir, LibraryConfig,
};
use crate::library::invalidate_registry;
use crate::library::staging::stage_for_effectcraft;
use crate::mlt::norm_path;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
pub const USER_AGENT: &str =
    "Kdenlive-MCP/0.14.0 (https://github.com/Lucas-Pizzutti/Kdenlive-MCP; video-editing-mcp)";
pub const SEARCH_CACHE_TTL_SECS: u64 = 24 * 60 * 60;

pub const MAX_SMALL_ASSET_BYTES: u64 = 15 * 1024 * 1024; // LUT, Lottie, Font, Title
pub const MAX_AUDIO_ASSET_BYTES: u64 = 50 * 1024 * 1024; // SFX, Music
pub const MAX_MODEL_ASSET_BYTES: u64 = 100 * 1024 * 1024; // 3D Model, Texture
#[allow(dead_code)]
pub const MAX_VIDEO_ASSET_BYTES: u64 = 250 * 1024 * 1024; // Video, Overlay

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalSearchItem {
    pub provider: String,
    pub asset_id: String,
    pub title: String,
    pub category: String,
    pub license: String,
    pub commercial_ok: bool,
    pub attribution_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetCreditRecord {
    pub provider: String,
    pub asset_id: String,
    pub title: String,
    pub file_path: String,
    pub license: String,
    pub commercial_ok: bool,
    pub attribution_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_credit: Option<String>,
    pub downloaded_at_epoch_s: u64,
    pub sha256: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadedAsset {
    pub local_path: PathBuf,
    pub sidecar_path: PathBuf,
    pub companions: Vec<PathBuf>,
    pub credit: AssetCreditRecord,
    pub cache_hit: bool,
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn providers_status_json(cfg: &LibraryConfig) -> Value {
    let mut sources = BTreeMap::new();
    let specs: &[(&str, &str, &str)] = &[
        ("kde_store", "Wipes/Lumas, LUTs, Títulos e Efeitos Kdenlive (OCS v1)", "zero-auth"),
        ("polyhaven", "Modelos 3D (.gltf), HDRIs e Texturas PBR (CC0)", "zero-auth"),
        ("ambientcg", "Modelos 3D, HDRIs e Materiais PBR (CC0)", "zero-auth"),
        ("fontsource", "Fontes Open-Source (.ttf/.woff2)", "zero-auth"),
        ("pexels", "Fotos e vídeos", "PEXELS_API_KEY"),
        ("pixabay", "Vídeos e catálogo de áudio", "PIXABAY_API_KEY"),
        ("freesound", "Prévias de efeitos sonoros", "FREESOUND_API_KEY"),
        ("openverse", "Áudio/SFX/Música e Imagens Creative Commons", "zero-auth"),
        ("noto_lottie", "Animações Lottie JSON (Google Noto Emoji)", "zero-auth"),
    ];
    for (id, desc, auth) in specs {
        let enabled = cfg
            .providers
            .sources
            .get(*id)
            .map(|s| s.enabled)
            .unwrap_or(false);
        sources.insert(
            id.to_string(),
            json!({
                "enabled": cfg.providers.enabled && enabled,
                "configured_enabled": enabled,
                "auth": auth,
                "description": desc,
            }),
        );
    }
    json!({
        "compiled": cfg!(feature = "external-providers"),
        "enabled": cfg.providers.enabled,
        "download_dir": norm_path(&resolved_download_dir(cfg)),
        "allow_non_commercial_default": cfg.providers.allow_non_commercial_default,
        "sources": sources,
    })
}

pub fn is_commercial_safe_license(lic: &str) -> bool {
    let l = lic.trim().to_ascii_lowercase();
    if l.is_empty() {
        return false;
    }
    if l.contains("-nc") || l.contains("noncommercial") || l.contains("non-commercial") || l.contains("-nd") {
        return false;
    }
    l.contains("cc0")
        || l.contains("public domain")
        || l.contains("pdm")
        || l.contains("cc-by")
        || l.contains("by-sa")
        || l.contains("attribution")
        || l.contains("ofl")
        || l.contains("apache")
        || l.contains("mit")
        || l.contains("gpl")
        || l.contains("lgpl")
        || l.contains("bsd")
        || l.contains("pexels")
        || l.contains("pixabay")
}

pub fn license_requires_attribution(lic: &str) -> bool {
    let l = lic.trim().to_ascii_lowercase();
    !(l.contains("cc0") || l.contains("public domain") || l.contains("pdm"))
}

#[allow(dead_code)]
pub fn extract_https_host(url: &str) -> AppResult<String> {
    let trimmed = url.trim();
    let rest = trimmed.strip_prefix("https://").ok_or_else(|| {
        AppError::invalid_arg(format!(
            "Apenas URLs HTTPS são permitidas para downloads externos: '{trimmed}'"
        ))
    })?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(AppError::invalid_arg(format!(
            "URL HTTPS inválida ou com credenciais embutidas: '{trimmed}'"
        )));
    }
    let host = if authority.starts_with('[') {
        // IPv6 literal — block directly to avoid loopback/private SSRF
        return Err(AppError::invalid_arg(format!(
            "Endereços IP literais não são permitidos em provedores externos: '{trimmed}'"
        )));
    } else {
        authority.split(':').next().unwrap_or("").to_ascii_lowercase()
    };
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return Err(AppError::invalid_arg(format!(
            "Host bloqueado por segurança (SSRF/privado): '{host}'"
        )));
    }
    Ok(host)
}

#[allow(dead_code)]
pub fn validate_url_against_allowlist(url: &str, allowed_hosts: &[&str]) -> AppResult<String> {
    let host = extract_https_host(url)?;
    let ok = allowed_hosts.iter().any(|allowed| {
        let a = allowed.to_ascii_lowercase();
        host == a || host.ends_with(&format!(".{a}"))
    });
    if !ok {
        return Err(AppError::invalid_arg(format!(
            "Domínio '{host}' fora da allowlist do provedor ({}).",
            allowed_hosts.join(", ")
        )));
    }
    Ok(host)
}

pub fn safe_relative_path(raw: &str) -> AppResult<PathBuf> {
    let p = PathBuf::from(raw.replace('\\', "/"));
    if p.is_absolute() {
        return Err(AppError::invalid_arg(format!(
            "Caminho absoluto rejeitado por segurança: '{raw}'"
        )));
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::invalid_arg(format!(
                    "Path traversal rejeitado por segurança: '{raw}'"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(AppError::invalid_arg("Caminho relativo vazio."));
    }
    Ok(clean)
}

pub fn validate_downloaded_bytes(ext: &str, bytes: &[u8]) -> AppResult<()> {
    if bytes.is_empty() {
        return Err(AppError::invalid_arg("Arquivo baixado está vazio (0 bytes)."));
    }
    match ext.to_ascii_lowercase().as_str() {
        "mp4" if !byok::valid_mp4(bytes) => {
            return Err(AppError::invalid_arg("Magic bytes inválidos para MP4."));
        }
        "glb" => {
            if bytes.len() < 4 || &bytes[0..4] != b"glTF" {
                return Err(AppError::invalid_arg("Magic bytes inválidos para .glb (esperado 'glTF')."));
            }
        }
        "gltf" => {
            let v: Value = serde_json::from_slice(bytes)
                .map_err(|e| AppError::invalid_arg(format!("JSON .gltf inválido: {e}")))?;
            if v.get("asset").is_none() {
                return Err(AppError::invalid_arg("JSON .gltf sem campo obrigatório 'asset'."));
            }
        }
        "json" => {
            let v: Value = serde_json::from_slice(bytes)
                .map_err(|e| AppError::invalid_arg(format!("JSON inválido: {e}")))?;
            // Lottie JSON requires animation structure keys (v/fr/ip/op/layers)
            if v.get("layers").is_none() || v.get("fr").is_none() {
                return Err(AppError::invalid_arg(
                    "JSON baixado não possui estrutura Lottie válida ('fr'/'layers').",
                ));
            }
        }
        "ttf" | "otf" | "ttc" => {
            let ok = bytes.len() >= 4
                && (&bytes[0..4] == b"\x00\x01\x00\x00"
                    || &bytes[0..4] == b"OTTO"
                    || &bytes[0..4] == b"true"
                    || &bytes[0..4] == b"ttcf");
            if !ok {
                return Err(AppError::invalid_arg("Magic bytes inválidos para fonte TTF/OTF."));
            }
        }
        "woff2" => {
            if bytes.len() < 4 || &bytes[0..4] != b"wOF2" {
                return Err(AppError::invalid_arg("Magic bytes inválidos para fonte WOFF2."));
            }
        }
        "wav" => {
            if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
                return Err(AppError::invalid_arg("Magic bytes inválidos para WAV."));
            }
        }
        "ogg" => {
            if bytes.len() < 4 || &bytes[0..4] != b"OggS" {
                return Err(AppError::invalid_arg("Magic bytes inválidos para OGG."));
            }
        }
        "mp3" => {
            let ok = (bytes.len() >= 3 && &bytes[0..3] == b"ID3")
                || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0);
            if !ok {
                return Err(AppError::invalid_arg("Magic bytes inválidos para MP3."));
            }
        }
        "flac" => {
            if bytes.len() < 4 || &bytes[0..4] != b"fLaC" {
                return Err(AppError::invalid_arg("Magic bytes inválidos para FLAC."));
            }
        }
        "png" => {
            if bytes.len() < 8 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
                return Err(AppError::invalid_arg("Magic bytes inválidos para PNG."));
            }
        }
        "jpg" | "jpeg" => {
            if bytes.len() < 3 || &bytes[0..3] != b"\xFF\xD8\xFF" {
                return Err(AppError::invalid_arg("Magic bytes inválidos para JPEG."));
            }
        }
        "pgm" => {
            if bytes.len() < 2 || (&bytes[0..2] != b"P2" && &bytes[0..2] != b"P5") {
                return Err(AppError::invalid_arg("Magic bytes inválidos para PGM."));
            }
        }
        "cube" => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| AppError::invalid_arg("Arquivo .cube não é UTF-8 válido."))?;
            if !text.contains("LUT_3D_SIZE") && !text.contains("LUT_1D_SIZE") {
                return Err(AppError::invalid_arg(
                    "Arquivo .cube sem cabeçalho LUT_3D_SIZE / LUT_1D_SIZE.",
                ));
            }
        }
        "hdr" => {
            if bytes.len() < 10
                || (!bytes.starts_with(b"#?RADIANCE") && !bytes.starts_with(b"#?RGBE"))
            {
                return Err(AppError::invalid_arg("Magic bytes inválidos para HDR Radiance."));
            }
        }
        "zip" if bytes.len() < 4 || &bytes[0..2] != b"PK" => {
            return Err(AppError::invalid_arg("Magic bytes inválidos para ZIP."));
        }
        _ => {}
    }
    Ok(())
}

/// Pure-Rust FIPS 180-4 SHA-256 (zero external crate dependencies).
pub fn compute_sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

pub fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn read_search_cache(cache_key: &str) -> Option<Value> {
    let h = &compute_motion_cache_hash(cache_key)[..16];
    let path = search_cache_dir().join(format!("{h}.json"));
    if !path.is_file() {
        return None;
    }
    let raw = fs::read_to_string(&path).ok()?;
    let doc: Value = serde_json::from_str(&raw).ok()?;
    let cached_at = doc.get("cached_at_s").and_then(Value::as_u64)?;
    if now_secs().saturating_sub(cached_at) > SEARCH_CACHE_TTL_SECS {
        return None;
    }
    doc.get("payload").cloned()
}

pub fn write_search_cache(cache_key: &str, payload: &Value) {
    let dir = search_cache_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let h = &compute_motion_cache_hash(cache_key)[..16];
    let path = dir.join(format!("{h}.json"));
    let doc = json!({
        "cached_at_s": now_secs(),
        "key": cache_key,
        "payload": payload,
    });
    if let Ok(text) = serde_json::to_string(&doc) {
        let _ = fs::write(&path, text);
    }
}

#[cfg(feature = "external-providers")]
pub fn http_get_bytes(url: &str, allowed_hosts: &[&str], max_bytes: u64) -> AppResult<Vec<u8>> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use uuid::Uuid;

    let curl_bin = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut current_url = url.to_string();

    for _hop in 0..6 {
        validate_url_against_allowlist(&current_url, allowed_hosts)?;
        let hdr_path = std::env::temp_dir().join(format!(
            "kdenlive_mcp_hdr_{}.txt",
            Uuid::new_v4().simple()
        ));

        let mut child = Command::new(curl_bin)
            .args([
                "-sS",
                "--proto",
                "=https",
                "--max-redirs",
                "0",
                "--connect-timeout",
                "10",
                "--max-time",
                "60",
                "--max-filesize",
                &max_bytes.to_string(),
                "-A",
                USER_AGENT,
                "-D",
            ])
            .arg(&hdr_path)
            .arg("--")
            .arg(&current_url)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                AppError::missing_tool(format!(
                    "Falha ao executar '{curl_bin}' para provedores externos: {e}"
                ))
            })?;

        let mut buf = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            let mut limited = stdout.take(max_bytes.saturating_add(1));
            limited.read_to_end(&mut buf)?;
        }
        let output = child.wait_with_output()?;
        let headers_raw = fs::read_to_string(&hdr_path).unwrap_or_default();
        let _ = fs::remove_file(&hdr_path);

        if (buf.len() as u64) > max_bytes {
            return Err(AppError::invalid_arg(format!(
                "Download abortado: excedeu limite máximo de {max_bytes} bytes."
            )));
        }

        let mut status: u16 = 0;
        let mut location: Option<String> = None;
        for line in headers_raw.lines() {
            let l = line.trim();
            if l.starts_with("HTTP/") {
                if let Some(code_str) = l.split_whitespace().nth(1) {
                    if let Ok(code) = code_str.parse::<u16>() {
                        status = code;
                    }
                }
            } else if let Some((k, v)) = l.split_once(':') {
                if k.trim().eq_ignore_ascii_case("location") {
                    location = Some(v.trim().to_string());
                }
            }
        }

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = location.ok_or_else(|| {
                AppError::process("Redirect HTTP sem cabeçalho Location.")
            })?;
            current_url = if loc.starts_with("https://") || loc.starts_with("http://") {
                loc
            } else if loc.starts_with('/') {
                let host = extract_https_host(&current_url)?;
                format!("https://{host}{loc}")
            } else {
                return Err(AppError::process(format!(
                    "Redirect relativo não suportado: '{loc}'"
                )));
            };
            continue;
        }

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(AppError::process(format!(
                "Falha HTTP ao consultar '{current_url}': {}",
                stderr.trim()
            )));
        }
        if status >= 400 {
            return Err(AppError::process(format!(
                "Provedor retornou HTTP {status} para '{current_url}'."
            )));
        }
        return Ok(buf);
    }

    Err(AppError::process(
        "Muitos redirects HTTP (>5) ao consultar provedor externo.",
    ))
}

#[cfg(not(feature = "external-providers"))]
pub fn http_get_bytes(_url: &str, _allowed_hosts: &[&str], _max_bytes: u64) -> AppResult<Vec<u8>> {
    Err(AppError::missing_tool(
        "Suporte a provedores externos não foi compilado neste binário.",
    )
    .with_hint("Recompile com `cargo build --release --features external-providers`."))
}

pub fn http_get_json(url: &str, allowed_hosts: &[&str]) -> AppResult<Value> {
    let bytes = http_get_bytes(url, allowed_hosts, MAX_SMALL_ASSET_BYTES)?;
    serde_json::from_slice::<Value>(&bytes)
        .map_err(|e| AppError::process(format!("Resposta JSON inválida de '{url}': {e}")))
}

pub fn write_asset_and_sidecar(
    dest_path: &Path,
    bytes: &[u8],
    ext: &str,
    mut credit: AssetCreditRecord,
) -> AppResult<PathBuf> {
    validate_downloaded_bytes(ext, bytes)?;
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(dest_path, bytes)?;
    credit.file_path = norm_path(dest_path);
    credit.sha256 = compute_sha256_hex(bytes);
    credit.downloaded_at_epoch_s = now_secs();

    let fname = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("asset");
    let sidecar_path = dest_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{fname}.meta.json"));
    let text = serde_json::to_string_pretty(&credit)?;
    fs::write(&sidecar_path, format!("{text}\n"))?;
    Ok(sidecar_path)
}

fn ensure_provider_enabled(cfg: &LibraryConfig, provider: &str) -> AppResult<()> {
    if !cfg!(feature = "external-providers") {
        return Err(AppError::missing_tool(
            "Feature 'external-providers' não está compilada neste binário.",
        )
        .with_hint("Compile com `--features external-providers` (padrão no v0.10.0)."));
    }
    let cfg_path = norm_path(&libraries_config_path());
    if !cfg.providers.enabled {
        return Err(AppError::invalid_arg(format!(
            "Provedores externos estão DESATIVADOS (modo offline padrão). Para habilitar, defina \"providers\": {{ \"enabled\": true, \"sources\": {{ \"{provider}\": {{ \"enabled\": true }} }} }} em {cfg_path}."
        )));
    }
    let src_enabled = cfg
        .providers
        .sources
        .get(provider)
        .map(|s| s.enabled)
        .unwrap_or(false);
    if !src_enabled {
        return Err(AppError::invalid_arg(format!(
            "Provedor externo '{provider}' não está habilitado em {cfg_path}. Defina providers.sources.{provider}.enabled = true para ativá-lo."
        )));
    }
    Ok(())
}

pub fn tool_fetch_asset(args: &Value) -> AppResult<Value> {
    let provider = args
        .get("provider")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .ok_or_else(|| {
            AppError::invalid_arg(
                "Informe 'provider' (kde_store, polyhaven, ambientcg, fontsource, openverse, noto_lottie, pexels, pixabay, freesound).",
            )
        })?;
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("search")
        .trim()
        .to_ascii_lowercase();

    let cfg = load_config();
    ensure_provider_enabled(&cfg, &provider)?;

    let allow_nc = args
        .get("allow_non_commercial")
        .and_then(Value::as_bool)
        .unwrap_or(cfg.providers.allow_non_commercial_default);

    match action.as_str() {
        "search" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
            let category = args.get("category").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15).clamp(1, 50) as usize;

            let mut items = match provider.as_str() {
                "kde_store" => knewstuff::search(query, category, limit)?,
                "polyhaven" => polyhaven::search(query, category, limit)?,
                "ambientcg" => ambientcg::search(query, category, limit)?,
                "fontsource" => fontsource::search(query, limit)?,
                "pexels" | "pixabay" | "freesound" => authenticated::search(&provider, category, query, None, limit)?,
                "openverse" => openverse::search(query, category, allow_nc, limit)?,
                "noto_lottie" => noto_lottie::search(query, limit)?,
                _ => {
                    return Err(AppError::invalid_arg(format!(
                        "Provedor desconhecido '{provider}'. Suportados: kde_store, polyhaven, ambientcg, fontsource, openverse, noto_lottie, pexels, pixabay, freesound."
                    )));
                }
            };
            if !allow_nc {
                items.retain(|i| i.commercial_ok);
            }
            items.truncate(limit);
            Ok(json!({
                "status": "search_complete",
                "provider": provider,
                "query": query,
                "allow_non_commercial": allow_nc,
                "count": items.len(),
                "items": items,
            }))
        }
        "download" => {
            let asset_id = args
                .get("asset_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::invalid_arg("Informe 'asset_id' para action='download'."))?;
            let variant = args.get("variant").and_then(Value::as_str);
            let category = args.get("category").and_then(Value::as_str);

            let base_dir = if let Some(lib_id) = args
                .get("target_library")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                let safe_id = sanitize_library_id(lib_id);
                cfg.libraries
                    .iter()
                    .find(|l| l.id == safe_id && !l.read_only)
                    .map(|l| PathBuf::from(&l.path))
                    .ok_or_else(|| {
                        AppError::invalid_arg(format!(
                            "Biblioteca alvo '{safe_id}' não encontrada ou marcada como read_only."
                        ))
                    })?
            } else {
                resolved_download_dir(&cfg)
            };
            fs::create_dir_all(&base_dir)?;

            let dl = match provider.as_str() {
                "kde_store" => knewstuff::download(asset_id, category, &base_dir)?,
                "polyhaven" => polyhaven::download(asset_id, variant, &base_dir)?,
                "ambientcg" => ambientcg::download(asset_id, variant, &base_dir)?,
                "fontsource" => fontsource::download(asset_id, variant, &base_dir)?,
                "pexels" | "pixabay" | "freesound" => authenticated::download(&provider, asset_id, category, &base_dir, allow_nc)?,
                "openverse" => openverse::download(asset_id, category, &base_dir)?,
                "noto_lottie" => noto_lottie::download(asset_id, &base_dir)?,
                _ => {
                    return Err(AppError::invalid_arg(format!(
                        "Provedor desconhecido '{provider}'."
                    )));
                }
            };

            invalidate_registry();

            let staged = if let Some(proj) = args
                .get("stage_to_project")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                Some(stage_for_effectcraft(&dl.local_path, Path::new(proj), true)?)
            } else {
                None
            };

            Ok(json!({
                "status": "asset_downloaded",
                "provider": provider,
                "asset_id": asset_id,
                "local_path": norm_path(&dl.local_path),
                "sidecar_path": norm_path(&dl.sidecar_path),
                "companions": dl.companions.iter().map(|p| norm_path(p)).collect::<Vec<_>>(),
                "cache_hit": dl.cache_hit,
                "credit": dl.credit,
                "staged": staged,
            }))
        }
        other => Err(AppError::invalid_arg(format!(
            "action inválida '{other}'. Use 'search' ou 'download'."
        ))),
    }
}

fn collect_sidecar_credits_recursive(root: &Path, out: &mut Vec<AssetCreditRecord>) {
    if !root.is_dir() {
        return;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.ends_with(".meta.json"))
                    .unwrap_or(false)
            {
                if let Ok(raw) = fs::read_to_string(&p) {
                    if let Ok(rec) = serde_json::from_str::<AssetCreditRecord>(&raw) {
                        out.push(rec);
                    }
                }
            }
        }
    }
}

pub fn render_credits_markdown(records: &[AssetCreditRecord]) -> String {
    let mut required: Vec<&AssetCreditRecord> = Vec::new();
    let mut optional: Vec<&AssetCreditRecord> = Vec::new();
    for r in records {
        if r.attribution_required || r.api_credit.is_some() {
            required.push(r);
        } else {
            optional.push(r);
        }
    }

    let mut md = String::from("# Asset Credits & Licenses\n\n");
    md.push_str("## Required Attributions\n\n");
    if required.is_empty() {
        md.push_str("_None._\n\n");
    } else {
        for r in &required {
            let author = r.author.as_deref().unwrap_or("Unknown author");
            let url = r.source_url.as_deref().unwrap_or("");
            md.push_str(&format!(
                "- **{}** by {} — License: `{}` (Provider: `{}`){}\n",
                r.title,
                author,
                r.license,
                r.provider,
                if url.is_empty() {
                    String::new()
                } else {
                    format!(" — {url}")
                }
            ));
            if let Some(ref api_c) = r.api_credit {
                md.push_str(&format!("  - API Credit: {api_c}\n"));
            }
        }
        md.push('\n');
    }

    md.push_str("## Public Domain / CC0 / No Attribution Required\n\n");
    if optional.is_empty() {
        md.push_str("_None._\n");
    } else {
        for r in &optional {
            let author = r.author.as_deref().unwrap_or("Community");
            md.push_str(&format!(
                "- **{}** ({}) — License: `{}` (Provider: `{}`)\n",
                r.title, author, r.license, r.provider
            ));
        }
    }
    md
}

pub fn tool_export_credits(args: &Value) -> AppResult<Value> {
    let cfg = load_config();
    let mut scan_dirs: Vec<PathBuf> = Vec::new();
    let mut output_dir: Option<PathBuf> = None;

    if let Some(proj) = args
        .get("project_path")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        let pp = PathBuf::from(proj);
        if let Some(parent) = pp.parent() {
            scan_dirs.push(parent.to_path_buf());
            output_dir = Some(parent.to_path_buf());
        }
    }
    if let Some(src_dir) = args
        .get("source_dir")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        scan_dirs.push(PathBuf::from(src_dir));
    }
    let dl_dir = resolved_download_dir(&cfg);
    if (scan_dirs.is_empty() || args.get("include_downloads").and_then(Value::as_bool).unwrap_or(true))
        && dl_dir.is_dir()
    {
        scan_dirs.push(dl_dir.clone());
    }

    let mut records: Vec<AssetCreditRecord> = Vec::new();
    for dir in &scan_dirs {
        collect_sidecar_credits_recursive(dir, &mut records);
    }
    records.sort_by(|a, b| a.provider.cmp(&b.provider).then_with(|| a.title.cmp(&b.title)));
    records.dedup_by(|a, b| a.sha256 == b.sha256 && a.asset_id == b.asset_id);

    let md = render_credits_markdown(&records);
    let out_base = args
        .get("output_dir")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or(output_dir)
        .unwrap_or(dl_dir);

    let write_files = args.get("write_files").and_then(Value::as_bool).unwrap_or(true);
    let mut md_path = None;
    let mut json_path = None;
    if write_files {
        fs::create_dir_all(&out_base)?;
        let mp = out_base.join("CREDITS.md");
        let jp = out_base.join("credits.json");
        fs::write(&mp, &md)?;
        fs::write(&jp, serde_json::to_string_pretty(&records)?)?;
        md_path = Some(norm_path(&mp));
        json_path = Some(norm_path(&jp));
    }

    Ok(json!({
        "status": "credits_exported",
        "total_assets": records.len(),
        "required_attributions": records.iter().filter(|r| r.attribution_required || r.api_credit.is_some()).count(),
        "credits_md_path": md_path,
        "credits_json_path": json_path,
        "markdown": md,
        "records": records,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_and_ssrf_guards_work() {
        assert_eq!(
            compute_sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(validate_url_against_allowlist("https://api.polyhaven.com/assets", &["polyhaven.com"]).is_ok());
        assert!(validate_url_against_allowlist("http://api.polyhaven.com/assets", &["polyhaven.com"]).is_err());
        assert!(validate_url_against_allowlist("https://127.0.0.1/secret", &["polyhaven.com"]).is_err());
        assert!(validate_url_against_allowlist("https://localhost/x", &["localhost"]).is_err());
        assert!(validate_url_against_allowlist("https://evil.com/assets", &["polyhaven.com"]).is_err());
        assert!(safe_relative_path("textures/albedo.png").is_ok());
        assert!(safe_relative_path("../etc/passwd").is_err());
    }

    #[test]
    fn magic_byte_validation_catches_invalid_files() {
        assert!(validate_downloaded_bytes("glb", b"glTF\x02\x00\x00\x00").is_ok());
        assert!(validate_downloaded_bytes("glb", b"<html>error</html>").is_err());
        assert!(validate_downloaded_bytes("cube", b"TITLE \"Warm\"\nLUT_3D_SIZE 17\n").is_ok());
        assert!(validate_downloaded_bytes("cube", b"not a lut").is_err());
        assert!(validate_downloaded_bytes("wav", b"RIFF\x24\x00\x00\x00WAVEfmt ").is_ok());
        assert!(validate_downloaded_bytes("json", br#"{"v":"5.7","fr":30,"layers":[]}"#).is_ok());
        assert!(validate_downloaded_bytes("json", br#"{"not_lottie":true}"#).is_err());
    }

    #[test]
    fn credits_markdown_separates_required_and_cc0() {
        let recs = vec![
            AssetCreditRecord {
                provider: "openverse".into(),
                asset_id: "1".into(),
                title: "Whoosh FX".into(),
                file_path: "downloads/sfx/whoosh.ogg".into(),
                license: "CC-BY-4.0".into(),
                commercial_ok: true,
                attribution_required: true,
                author: Some("Alice".into()),
                author_url: None,
                source_url: Some("https://freesound.org/s/1".into()),
                api_credit: None,
                downloaded_at_epoch_s: 1,
                sha256: "aaa".into(),
                tags: vec![],
                description: None,
            },
            AssetCreditRecord {
                provider: "polyhaven".into(),
                asset_id: "chair_01".into(),
                title: "Wooden Chair".into(),
                file_path: "downloads/models/chair_01.gltf".into(),
                license: "CC0-1.0".into(),
                commercial_ok: true,
                attribution_required: false,
                author: Some("Poly Haven".into()),
                author_url: None,
                source_url: Some("https://polyhaven.com/a/chair_01".into()),
                api_credit: Some("Powered by Poly Haven".into()),
                downloaded_at_epoch_s: 1,
                sha256: "bbb".into(),
                tags: vec![],
                description: None,
            },
        ];
        let md = render_credits_markdown(&recs);
        assert!(md.contains("Whoosh FX"));
        assert!(md.contains("Powered by Poly Haven"));
    }
}
