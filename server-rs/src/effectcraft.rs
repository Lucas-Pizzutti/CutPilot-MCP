use crate::effects::{find_assets_dir, resolve_asset_file};
use crate::env::{
    default_timeout_s, find_binary, find_effectcraft_binary, run_cmd_cancellable, run_cmd_timeout,
};
use crate::error::{AppError, AppResult};
use crate::media::probe_media;
use crate::mlt::{norm_path, MltProject};
use crate::timecode::parse_time_value;
use crate::tools::{
    append_clip_entry, import_media_internal, opt_bool, opt_f64, opt_str, parse_blend_mode,
    push_filter_to_target, req_str,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::{Duration, Instant, UNIX_EPOCH};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Temp workspace & working-file RAII guards, CLI discovery & cache utilities
// ---------------------------------------------------------------------------

struct TempWorkDir {
    path: PathBuf,
}

impl TempWorkDir {
    fn new(prefix: &str) -> AppResult<Self> {
        let path = std::env::temp_dir().join(format!(
            "kdenlive_ec_{prefix}_{}",
            &Uuid::new_v4().simple().to_string()[..10]
        ));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempWorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// RAII guard for a single temporary working `.ecproj` created next to an original project
/// so relative footage paths keep resolving (Fix A4).
struct TempFileGuard {
    path: PathBuf,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        if let (Some(parent), Some(fname)) = (
            self.path.parent(),
            self.path.file_name().and_then(|s| s.to_str()),
        ) {
            let _ = fs::remove_file(parent.join(format!(".{fname}.lock")));
        }
    }
}

pub fn require_effectcraft_cli() -> AppResult<PathBuf> {
    find_effectcraft_binary("effectcraft-cli").ok_or_else(|| {
        AppError::not_found("effectcraft-cli não encontrado no sistema.").with_hint(
            "Instale o EffectCraft (https://github.com/storytold/effectcraft/releases) em %LOCALAPPDATA%/Programs/ArtCraft/EffectCraft ou %LOCALAPPDATA%/EffectCraft, ou defina a variável de ambiente EFFECTCRAFT_CLI.",
        )
    })
}

pub fn motion_assets_dir() -> Option<PathBuf> {
    find_assets_dir(None)
        .map(|d| d.join("motion"))
        .filter(|d| d.is_dir())
}

/// Deterministic FNV-1a 128-bit hex digest (32 lowercase hex chars, zero external dependencies).
pub fn compute_motion_cache_hash(inputs: &str) -> String {
    const FNV_OFFSET_BASIS: u128 = 0x6c62272e07bb014262b821756295c58d;
    const FNV_PRIME: u128 = 0x0000000001000000000000000000013b;
    let mut hash = FNV_OFFSET_BASIS;
    for &b in inputs.as_bytes() {
        hash ^= b as u128;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{hash:032x}")
}

/// Best-effort cleanup of `.effectcraft-cleanup-*` leftover files or directories.
pub fn clean_effectcraft_leftovers(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with(".effectcraft-cleanup-") {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Runs a `Command` feeding `stdin_bytes` via `Stdio::piped()`, respecting timeout and cancellation.
fn run_cmd_with_stdin_timeout(
    cmd: &mut Command,
    stdin_bytes: &[u8],
    timeout_s: u64,
    label: &str,
) -> AppResult<Output> {
    let cancel_flag = crate::current_cancel_flag();
    if cancel_flag
        .as_deref()
        .map(|f| f.load(Ordering::Relaxed))
        .unwrap_or(false)
    {
        return Err(AppError::process(format!(
            "Operação '{label}' cancelada pelo cliente."
        )));
    }

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    let mut stdin_pipe = child.stdin.take();
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let limit = Duration::from_secs(timeout_s.max(1));

    std::thread::scope(|scope| {
        let in_handle = scope.spawn(move || {
            if let Some(mut w) = stdin_pipe.take() {
                let _ = w.write_all(stdin_bytes);
                let _ = w.flush();
                // Dropping `w` closes stdin so child sees EOF.
            }
        });

        let out_handle = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(ref mut r) = stdout_pipe {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        });

        let err_handle = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(ref mut r) = stderr_pipe {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        });

        let start = Instant::now();
        let wait_res = loop {
            if cancel_flag
                .as_deref()
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
            {
                let _ = child.kill();
                let _ = child.wait();
                break Err(AppError::process(format!(
                    "Operação '{label}' cancelada pelo cliente."
                )));
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    if start.elapsed() >= limit {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(AppError::process(format!(
                            "Timeout após {}s executando {label}.",
                            timeout_s.max(1)
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(AppError::from(e));
                }
            }
        };

        let _ = in_handle.join();
        let stdout = out_handle.join().unwrap_or_default();
        let stderr = err_handle.join().unwrap_or_default();

        wait_res.map(|status| Output {
            status,
            stdout,
            stderr,
        })
    })
}

/// Executes an EffectCraft command batch in a single `effectcraft-cli run --commands -` process,
/// passing the JSON command array via `stdin`.
pub fn run_ec_commands_batch(
    cli: &Path,
    project_path: Option<&Path>,
    commands: &[Value],
    save: bool,
    save_as: Option<&Path>,
    use_demo: bool,
) -> AppResult<Value> {
    if commands.is_empty() && !save && save_as.is_none() {
        return Ok(json!([]));
    }

    // `effectcraft-cli run --commands -` rejects an empty JSON array; when only materializing
    // a copy via `--save-as` (e.g., `--demo --save-as`), execute a benign `comp.info` step.
    let fallback_cmds;
    let effective_cmds: &[Value] = if commands.is_empty() {
        fallback_cmds = vec![json!({ "command": "comp.info", "params": {} })];
        &fallback_cmds
    } else {
        commands
    };

    let payload = serde_json::to_string(effective_cmds)?;
    let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 120);

    let mut cmd = Command::new(cli);
    cmd.args(["run", "--commands", "-"]);
    if let Some(p) = project_path {
        cmd.arg("--project").arg(p);
    } else if use_demo {
        cmd.arg("--demo");
    } else {
        cmd.arg("--empty");
    }
    if let Some(out) = save_as {
        cmd.arg("--save-as").arg(out);
    } else if save {
        cmd.arg("--save");
    }
    cmd.arg("--json");

    let out = run_cmd_with_stdin_timeout(&mut cmd, payload.as_bytes(), timeout_s, "effectcraft-cli run")?;
    let parsed = extract_json_stdout(&out.stdout);

    if !out.status.success() {
        let json_err = parsed
            .as_ref()
            .and_then(|v| v.get("error"))
            .map(|e| match e {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
        let stderr_txt = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout_txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = json_err
            .filter(|s| !s.is_empty())
            .or(if !stderr_txt.is_empty() { Some(stderr_txt) } else { None })
            .or(if !stdout_txt.is_empty() { Some(stdout_txt) } else { None })
            .unwrap_or_else(|| format!("exit {:?}", out.status.code()));
        return Err(AppError::process(format!(
            "effectcraft-cli run falhou: {detail}"
        )));
    }

    Ok(parsed.unwrap_or_else(|| {
        json!({ "raw": String::from_utf8_lossy(&out.stdout).trim() })
    }))
}

static BUILTIN_TEMPLATES_CACHE: OnceLock<Vec<Value>> = OnceLock::new();

/// Lists the built-in EffectCraft templates (`effectcraft-cli exec templates.list --empty --json`),
/// cached for the lifetime of the process via `OnceLock`.
pub fn list_builtin_effectcraft_templates() -> Vec<Value> {
    BUILTIN_TEMPLATES_CACHE
        .get_or_init(|| {
            let Ok(cli) = require_effectcraft_cli() else {
                return Vec::new();
            };
            let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 30);
            let mut cmd = Command::new(&cli);
            cmd.args(["exec", "templates.list", "--empty", "--json"]);
            let Ok(out) = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli templates.list") else {
                return Vec::new();
            };
            if !out.status.success() {
                return Vec::new();
            }
            match extract_json_stdout(&out.stdout) {
                Some(Value::Array(arr)) => arr,
                Some(Value::Object(obj)) => obj
                    .get("result")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                _ => Vec::new(),
            }
        })
        .clone()
}

fn load_motion_catalog(assets_dir_override: Option<&str>) -> Option<Value> {
    let assets_dir = find_assets_dir(assets_dir_override)?;
    let catalog_path = assets_dir.join("motion").join("catalog.json");
    if !catalog_path.is_file() {
        return None;
    }
    let raw = fs::read_to_string(&catalog_path).ok()?;
    serde_json::from_str::<Value>(&raw).ok()
}

fn list_motion_templates(assets_dir_override: Option<&str>) -> Vec<Value> {
    let Some(assets_dir) = find_assets_dir(assets_dir_override) else {
        return Vec::new();
    };
    let dir = assets_dir.join("motion");
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    let allowed = ["ecproj", "ecprojx", "ectemplate", "jsx"];
    let mut out = Vec::new();
    for p in paths {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !allowed.contains(&ext.as_str()) {
            continue;
        }
        let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        out.push(json!({
            "name": p.file_stem().and_then(|s| s.to_str()).unwrap_or(""),
            "file": p.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "ext": ext,
            "path": norm_path(&p),
            "size_bytes": size,
        }));
    }
    out
}

// ---------------------------------------------------------------------------
// Source classification & canonicalization
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum MotionSource {
    ProjectFile(PathBuf),
    TemplateFile(PathBuf),
    JsxFile(PathBuf),
    BuiltinTemplate(String),
    InlineScript(String),
    Demo,
}

#[derive(Debug, Clone)]
struct SourceDescriptor {
    source: MotionSource,
    label: String,
    source_type: &'static str,
    source_value: String,
}

impl SourceDescriptor {
    fn to_ec_source_json(&self) -> String {
        json!({
            "type": self.source_type,
            "value": self.source_value,
        })
        .to_string()
    }

    fn cache_fingerprint(&self) -> String {
        match &self.source {
            MotionSource::ProjectFile(p)
            | MotionSource::TemplateFile(p)
            | MotionSource::JsxFile(p) => {
                let canon = fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                let (mtime_ms, size) = fs::metadata(p)
                    .map(|m| {
                        let mt = m
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_millis())
                            .unwrap_or(0);
                        (mt, m.len())
                    })
                    .unwrap_or((0, 0));
                format!("file:{}|mtime:{mtime_ms}|size:{size}", norm_path(&canon))
            }
            MotionSource::BuiltinTemplate(id) => format!("builtin:{id}"),
            MotionSource::InlineScript(code) => format!("script:{code}"),
            MotionSource::Demo => "demo".to_string(),
        }
    }
}

fn resolve_motion_source(args: &Value) -> AppResult<SourceDescriptor> {
    let assets_dir = opt_str(args, "assets_dir");
    if let Some(script) = opt_str(args, "script") {
        return Ok(SourceDescriptor {
            source: MotionSource::InlineScript(script.to_string()),
            label: "inline_script".to_string(),
            source_type: "script",
            source_value: script.to_string(),
        });
    }
    if let Some(tpl) = opt_str(args, "template") {
        let trimmed = tpl.trim();
        if let Some(rest) = trimmed
            .strip_prefix("builtin:")
            .or_else(|| trimmed.strip_prefix("BUILTIN:"))
        {
            let id = rest.trim();
            if id.is_empty() {
                return Err(AppError::invalid_arg(
                    "Template 'builtin:' precisa de um ID (ex.: 'builtin:lower-third').",
                )
                .with_hint(
                    "Use kdenlive_inspect_effectcraft para listar todos os builtin_templates disponíveis.",
                ));
            }
            return Ok(SourceDescriptor {
                source: MotionSource::BuiltinTemplate(id.to_string()),
                label: format!("builtin_{id}"),
                source_type: "builtin",
                source_value: id.to_string(),
            });
        }
        let p = resolve_asset_file(
            "motion",
            trimmed,
            &["ecproj", "ecprojx", "ectemplate", "jsx"],
            assets_dir,
        )
        .map_err(|err| {
            let builtins = list_builtin_effectcraft_templates();
            let matching_builtin = builtins.iter().any(|b| {
                b.get("id")
                    .and_then(Value::as_str)
                    .map(|id| id.eq_ignore_ascii_case(trimmed))
                    .unwrap_or(false)
            });
            if matching_builtin {
                err.with_hint(format!(
                    "'{trimmed}' é um template built-in do EffectCraft. Use template: 'builtin:{trimmed}'."
                ))
            } else {
                err.with_hint(
                    "Use kdenlive_inspect_effectcraft para listar templates em assets/motion/ e builtin_templates ('builtin:<id>').",
                )
            }
        })?;
        let label = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("template")
            .to_string();
        let src = classify_motion_path(p.clone());
        let (src_type, src_value) = match &src {
            MotionSource::TemplateFile(_) => ("ectemplate", norm_path(&p)),
            _ => ("template", trimmed.to_string()),
        };
        return Ok(SourceDescriptor {
            source: src,
            label,
            source_type: src_type,
            source_value: src_value,
        });
    }
    if let Some(raw_path) = opt_str(args, "ecproj_path") {
        let direct = PathBuf::from(raw_path);
        let p = if direct.is_file() {
            direct
        } else {
            resolve_asset_file(
                "motion",
                raw_path,
                &["ecproj", "ecprojx", "ectemplate", "jsx"],
                assets_dir,
            )?
        };
        let label = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("motion")
            .to_string();
        let src = classify_motion_path(p.clone());
        let src_type = match &src {
            MotionSource::TemplateFile(_) => "ectemplate",
            _ => "ecproj",
        };
        return Ok(SourceDescriptor {
            source: src,
            label,
            source_type: src_type,
            source_value: norm_path(&p),
        });
    }
    if opt_bool(args, "use_demo", false) {
        return Ok(SourceDescriptor {
            source: MotionSource::Demo,
            label: "demo".to_string(),
            source_type: "demo",
            source_value: "demo".to_string(),
        });
    }
    Err(AppError::invalid_arg(
        "Informe uma fonte EffectCraft: 'template' (assets/motion/ ou 'builtin:<id>'), 'ecproj_path', 'script' ou 'use_demo': true.",
    )
    .with_hint(
        "Use kdenlive_list_assets ou kdenlive_inspect_effectcraft para listar os templates em assets/motion/ e os templates built-in do EffectCraft.",
    ))
}

fn classify_motion_path(p: PathBuf) -> MotionSource {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "ectemplate" => MotionSource::TemplateFile(p),
        "jsx" | "js" => MotionSource::JsxFile(p),
        _ => MotionSource::ProjectFile(p),
    }
}

/// Parses `progress <done> <total> <elapsed> <left>` lines from `effectcraft-cli render --progress`.
pub fn parse_effectcraft_progress_line(line: &str) -> Option<(u64, u64)> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("progress ")?;
    let mut parts = rest.split_whitespace();
    let done: u64 = parts.next()?.parse().ok()?;
    let total: u64 = parts.next()?.parse().ok()?;
    if total == 0 {
        return None;
    }
    Some((done, total))
}

fn extract_json_stdout(stdout: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(stdout);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Some(v);
    }
    for line in trimmed.lines().rev() {
        let l = line.trim();
        if l.starts_with('{') || l.starts_with('[') {
            if let Ok(v) = serde_json::from_str::<Value>(l) {
                return Some(v);
            }
        }
    }
    None
}

fn sanitize_filename_token(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "motion".to_string()
    } else {
        trimmed.chars().take(36).collect()
    }
}

fn canonical_json_string(v: &Value) -> String {
    match v {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, String> = map
                .iter()
                .map(|(k, val)| (k, canonical_json_string(val)))
                .collect();
            let mut s = String::from("{");
            for (idx, (k, val_s)) in sorted.iter().enumerate() {
                if idx > 0 {
                    s.push(',');
                }
                s.push_str(&serde_json::to_string(k).unwrap_or_else(|_| format!("\"{k}\"")));
                s.push(':');
                s.push_str(val_s);
            }
            s.push('}');
            s
        }
        Value::Array(arr) => {
            let mut s = String::from("[");
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    s.push(',');
                }
                s.push_str(&canonical_json_string(item));
            }
            s.push(']');
            s
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

// ---------------------------------------------------------------------------
// JSX KDENLIVE_* injection (Fix M1) + Script error diagnostics (QW-6)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
struct KdenliveJsxContext {
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
}

impl KdenliveJsxContext {
    fn is_empty(&self) -> bool {
        self.width.is_none() && self.height.is_none() && self.fps.is_none()
    }
}

/// Injects `globalThis.KDENLIVE_*` assignments in a single compact line AFTER any UTF-8 BOM,
/// leading comments, and `"use strict";` directive prologue so it never conflicts with `const`/`let`
/// or breaks strict mode. Returns `(wrapped_code, inserted_after_line_1based, added_lines)`.
fn inject_kdenlive_jsx_globals(raw_code: &str, ctx: KdenliveJsxContext) -> (String, usize, usize) {
    if ctx.is_empty() {
        return (raw_code.to_string(), 0, 0);
    }

    let mut stmts = Vec::new();
    if let Some(w) = ctx.width {
        stmts.push(format!(
            "if (typeof globalThis.KDENLIVE_WIDTH === \"undefined\") globalThis.KDENLIVE_WIDTH = {w};"
        ));
    }
    if let Some(h) = ctx.height {
        stmts.push(format!(
            "if (typeof globalThis.KDENLIVE_HEIGHT === \"undefined\") globalThis.KDENLIVE_HEIGHT = {h};"
        ));
    }
    if let Some(fps) = ctx.fps.filter(|&f| f > 0.0 && f.is_finite()) {
        stmts.push(format!(
            "if (typeof globalThis.KDENLIVE_FPS === \"undefined\") globalThis.KDENLIVE_FPS = {fps:.6};"
        ));
    }
    if stmts.is_empty() {
        return (raw_code.to_string(), 0, 0);
    }
    let header_line = stmts.join(" ");

    let code_no_bom = raw_code.strip_prefix('\u{FEFF}').unwrap_or(raw_code);
    let bytes = code_no_bom.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    // Skip leading whitespace, comments, and directive prologue ("use strict"; / 'use strict';)
    loop {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            continue;
        }
        // Check for directive prologue string literal ("use strict" or 'use strict')
        if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let quote = bytes[i];
            let mut j = i + 1;
            while j < len && bytes[j] != quote && bytes[j] != b'\n' && bytes[j] != b'\r' {
                if bytes[j] == b'\\' && j + 1 < len {
                    j += 2;
                } else {
                    j += 1;
                }
            }
            if j < len && bytes[j] == quote {
                let directive_body = &code_no_bom[i + 1..j];
                if directive_body == "use strict" {
                    j += 1;
                    while j < len && (bytes[j] == b' ' || bytes[j] == b'\t') {
                        j += 1;
                    }
                    if j < len && bytes[j] == b';' {
                        j += 1;
                    }
                    while j < len && (bytes[j] == b' ' || bytes[j] == b'\t') {
                        j += 1;
                    }
                    if j < len && bytes[j] == b'\r' {
                        j += 1;
                    }
                    if j < len && bytes[j] == b'\n' {
                        j += 1;
                    }
                    i = j;
                    continue;
                }
            }
        }
        break;
    }

    let prefix = &code_no_bom[..i];
    let suffix = &code_no_bom[i..];
    let lines_before = prefix.bytes().filter(|&b| b == b'\n').count();
    let at_line_start = i == 0 || prefix.ends_with('\n');

    if at_line_start {
        let mut out = String::with_capacity(code_no_bom.len() + header_line.len() + 2);
        out.push_str(prefix);
        out.push_str(&header_line);
        out.push('\n');
        out.push_str(suffix);
        (out, lines_before, 1)
    } else {
        // Inline right after `"use strict";` when code continues on the same line -> 0 lines added!
        let mut out = String::with_capacity(code_no_bom.len() + header_line.len() + 4);
        out.push_str(prefix);
        out.push(' ');
        out.push_str(&header_line);
        out.push(' ');
        out.push_str(suffix);
        (out, lines_before, 0)
    }
}

/// Extracts `line` and `column` from EffectCraft script error JSON or `file:line:col` text,
/// compensates for injected header lines, and attaches a code context snippet (QW-6).
fn format_script_error(
    raw_user_code: &str,
    inserted_after_line: usize,
    added_lines: usize,
    stdout: &[u8],
    stderr: &[u8],
    source_label: &str,
) -> AppError {
    let stdout_str = String::from_utf8_lossy(stdout);
    let stderr_str = String::from_utf8_lossy(stderr);

    let mut message: Option<String> = None;
    let mut raw_line: Option<usize> = None;
    let mut col: Option<usize> = None;

    if let Some(v) = extract_json_stdout(stdout) {
        if let Some(err_obj) = v.get("error").and_then(Value::as_object) {
            message = err_obj
                .get("message")
                .and_then(Value::as_str)
                .map(String::from);
            raw_line = err_obj
                .get("line")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            col = err_obj
                .get("column")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
        } else if let Some(err_s) = v.get("error").and_then(Value::as_str) {
            message = Some(err_s.to_string());
        }
    }

    if raw_line.is_none() {
        // Fallback: look for `:line:col` pattern in stderr/stdout
        let combined = format!("{stderr_str}\n{stdout_str}");
        for token in combined.split_whitespace() {
            let parts: Vec<&str> = token.trim_end_matches(':').rsplitn(3, ':').collect();
            if parts.len() >= 2 {
                if let (Ok(c), Ok(l)) = (parts[0].parse::<usize>(), parts[1].parse::<usize>()) {
                    if l > 0 {
                        raw_line = Some(l);
                        col = Some(c);
                        break;
                    }
                }
            }
        }
    }

    let err_msg = message.unwrap_or_else(|| {
        let joined = format!("{} {}", stderr_str.trim(), stdout_str.trim());
        joined.trim().to_string()
    });

    if let Some(rl) = raw_line {
        let user_line = if added_lines > 0 && rl > inserted_after_line + added_lines {
            rl - added_lines
        } else if added_lines > 0 && rl > inserted_after_line {
            1
        } else {
            rl
        };
        let col_str = col.map(|c| format!(":{c}")).unwrap_or_default();
        let code_no_bom = raw_user_code.strip_prefix('\u{FEFF}').unwrap_or(raw_user_code);
        let lines: Vec<&str> = code_no_bom.lines().collect();
        let mut snippet_lines = Vec::new();
        if !lines.is_empty() {
            let target_idx = user_line.saturating_sub(1).min(lines.len().saturating_sub(1));
            let start = target_idx.saturating_sub(2);
            let end = (target_idx + 2).min(lines.len().saturating_sub(1));
            for (idx, line) in lines.iter().enumerate().take(end + 1).skip(start) {
                let marker = if idx == target_idx { ">" } else { " " };
                snippet_lines.push(format!("{marker} {:>4} | {}", idx + 1, line));
            }
        }
        let mut app_err = AppError::process(format!(
            "effectcraft-cli script falhou ({source_label}) na linha {user_line}{col_str}: {err_msg}"
        ));
        if !snippet_lines.is_empty() {
            app_err = app_err.with_hint(format!("Trecho do script:\n{}", snippet_lines.join("\n")));
        }
        return app_err;
    }

    AppError::process(format!(
        "effectcraft-cli script falhou ({source_label}): {err_msg}"
    ))
}

// ---------------------------------------------------------------------------
// Format, transparency, fit_mode & GPU error classification (Fix C3, QW-3)
// ---------------------------------------------------------------------------

fn validate_resolution(raw: Option<&str>) -> AppResult<String> {
    let val = raw.unwrap_or("full").trim().to_lowercase();
    match val.as_str() {
        "full" | "half" | "third" | "quarter" => Ok(val),
        _ => Err(AppError::invalid_arg(format!(
            "resolution inválida: '{val}'. Valores permitidos: 'full', 'half', 'third', 'quarter'."
        ))),
    }
}

fn validate_quality(raw: Option<&str>) -> AppResult<String> {
    let val = raw.unwrap_or("best").trim().to_lowercase();
    match val.as_str() {
        "best" | "draft" => Ok(val),
        _ => Err(AppError::invalid_arg(format!(
            "quality inválida: '{val}'. Valores permitidos: 'best', 'draft'."
        ))),
    }
}

fn validate_fit_mode(raw: Option<&str>) -> AppResult<String> {
    let val = raw.unwrap_or("auto").trim().to_lowercase();
    match val.as_str() {
        "auto" | "scale" | "reframe" | "none" => Ok(val),
        _ => Err(AppError::invalid_arg(format!(
            "fit_mode inválido: '{val}'. Valores permitidos: 'auto', 'scale', 'reframe', 'none'."
        ))),
    }
}

fn validate_webm_codec(raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(r) = raw else {
        return Ok(None);
    };
    let val = r.trim().to_lowercase();
    match val.as_str() {
        "vp9" | "av1" => Ok(Some(val)),
        _ => Err(AppError::invalid_arg(format!(
            "webm_codec inválido: '{val}'. Valores permitidos: 'vp9', 'av1'."
        ))),
    }
}

fn validate_audio_mode(raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(r) = raw else {
        return Ok(None);
    };
    let val = r.trim().to_lowercase();
    match val.as_str() {
        "auto" | "on" | "off" => Ok(Some(val)),
        _ => Err(AppError::invalid_arg(format!(
            "audio inválido: '{val}'. Valores permitidos: 'auto', 'on', 'off'."
        ))),
    }
}

/// Resolves `(format, transparent, effective_prores_profile, prores_promoted)` enforcing Fix C3:
/// - `h264`/`hevc`/`av1` with omitted `transparent` defaults to `transparent = false`
/// - `h264`/`hevc`/`av1` with explicit `transparent: true` fails fast with `InvalidArgument`
/// - `prores` with `transparent: true` promotes profile to `"4444"` unless already `"4444"` or `"4444xq"`
fn resolve_format_and_alpha(args: &Value) -> AppResult<(String, bool, String, bool)> {
    let explicit_transparent = args.get("transparent").and_then(Value::as_bool);
    let explicit_format = opt_str(args, "format").map(|s| s.trim().to_lowercase());

    let (format, transparent) = match explicit_format {
        Some(fmt) => {
            if matches!(fmt.as_str(), "h264" | "hevc" | "av1") {
                if explicit_transparent == Some(true) {
                    return Err(AppError::invalid_arg(format!(
                        "O formato '{fmt}' não suporta canal alpha (transparent: true). Use 'prores' (ProRes 4444 RGBA), 'webm' ou 'png', ou defina 'transparent': false."
                    )));
                }
                (fmt, false)
            } else {
                (fmt, explicit_transparent.unwrap_or(true))
            }
        }
        None => {
            let tr = explicit_transparent.unwrap_or(true);
            let fmt = if tr { "prores" } else { "h264" };
            (fmt.to_string(), tr)
        }
    };

    let requested_prores = opt_str(args, "prores_profile")
        .unwrap_or(if transparent { "4444" } else { "standard" })
        .trim()
        .to_lowercase();
    let mut effective_prores = requested_prores.clone();
    let mut prores_promoted = false;
    if format == "prores"
        && transparent
        && !matches!(effective_prores.as_str(), "4444" | "4444xq")
    {
        effective_prores = "4444".to_string();
        prores_promoted = true;
    }

    Ok((format, transparent, effective_prores, prores_promoted))
}

/// Restricts GPU->CPU fallback to errors that look like GPU/Vulkan/DX12/Metal/compositor failures
/// (or unexpected native crash), never retrying on invalid CLI arguments or missing files/layers.
fn looks_like_gpu_error(output: &Output) -> bool {
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    )
    .to_lowercase();

    let non_gpu_markers = [
        "usage:",
        "unknown option",
        "unrecognized",
        "invalid argument",
        "invalid parameters",
        "no such file",
        "not found",
        "no layer",
        "no comp",
        "missing effect",
        "missing footage",
        "does not support alpha",
    ];
    if non_gpu_markers.iter().any(|m| combined.contains(m)) {
        return false;
    }

    let gpu_markers = [
        "gpu",
        "vulkan",
        "dx12",
        "d3d12",
        "direct3d",
        "metal",
        "wgpu",
        "adapter",
        "swapchain",
        "compositor",
        "device lost",
        "shader",
        "vk_",
        "vram",
        "opengl",
        "egl",
        "cuda",
        "driver",
        "graphics device",
        "surface",
    ];
    if gpu_markers.iter().any(|m| combined.contains(m)) {
        return true;
    }

    // Native driver crash with no message (e.g., SIGSEGV / access violation)
    if combined.trim().is_empty() {
        return match output.status.code() {
            None => true,
            Some(code) => !(0..=128).contains(&code),
        };
    }
    false
}

// ---------------------------------------------------------------------------
// Composition dimension peeking & layer listing (fit_mode + QW-6 diagnostics)
// ---------------------------------------------------------------------------

fn read_ecproj_comp_dimensions_fast(ecproj_path: &Path, comp_arg: Option<&str>) -> Option<(u32, u32)> {
    let ext = ecproj_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if ext != "ecproj" {
        return None;
    }
    let meta = fs::metadata(ecproj_path).ok()?;
    if meta.len() > 25 * 1024 * 1024 {
        return None;
    }
    let raw = fs::read_to_string(ecproj_path).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let items = v.get("items").and_then(Value::as_object)?;

    let extract_dims = |item: &Value| -> Option<(u32, u32)> {
        let kind = item.get("kind")?;
        if kind.get("type").and_then(Value::as_str) != Some("Comp") {
            return None;
        }
        let w = kind.get("width").and_then(Value::as_u64)? as u32;
        let h = kind.get("height").and_then(Value::as_u64)? as u32;
        if w > 0 && h > 0 {
            Some((w, h))
        } else {
            None
        }
    };

    if let Some(c) = comp_arg.filter(|&s| !s.is_empty() && s != "-") {
        for item in items.values() {
            let name_match = item
                .get("name")
                .and_then(Value::as_str)
                .map(|n| n == c)
                .unwrap_or(false);
            let id_match = item
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| id.to_string() == c)
                .unwrap_or(false);
            if name_match || id_match {
                if let Some(dims) = extract_dims(item) {
                    return Some(dims);
                }
            }
        }
    }

    if let Some(active_id) = v.get("activeComp").and_then(Value::as_u64) {
        if let Some(item) = items.get(&active_id.to_string()) {
            if let Some(dims) = extract_dims(item) {
                return Some(dims);
            }
        }
    }

    for item in items.values() {
        if let Some(dims) = extract_dims(item) {
            return Some(dims);
        }
    }
    None
}

fn query_comp_dimensions(
    cli: &Path,
    source: &MotionSource,
    comp_arg: Option<&str>,
) -> Option<(u32, u32)> {
    match source {
        MotionSource::ProjectFile(p) => {
            if let Some(dims) = read_ecproj_comp_dimensions_fast(p, comp_arg) {
                return Some(dims);
            }
            let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 30);
            let mut cmd = Command::new(cli);
            cmd.args(["info", "--project"]).arg(p).arg("--json");
            let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli info").ok()?;
            if !out.status.success() {
                return None;
            }
            extract_comp_dims_from_info(&extract_json_stdout(&out.stdout)?, comp_arg)
        }
        MotionSource::BuiltinTemplate(id) => {
            let builtins = list_builtin_effectcraft_templates();
            for tpl in builtins {
                if tpl.get("id").and_then(Value::as_str) == Some(id.as_str()) {
                    let w = tpl.get("width").and_then(Value::as_u64)? as u32;
                    let h = tpl.get("height").and_then(Value::as_u64)? as u32;
                    if w > 0 && h > 0 {
                        return Some((w, h));
                    }
                }
            }
            None
        }
        MotionSource::Demo => {
            let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 30);
            let mut cmd = Command::new(cli);
            cmd.args(["info", "--demo", "--json"]);
            let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli info").ok()?;
            if !out.status.success() {
                return None;
            }
            extract_comp_dims_from_info(&extract_json_stdout(&out.stdout)?, comp_arg)
        }
        MotionSource::TemplateFile(_)
        | MotionSource::InlineScript(_)
        | MotionSource::JsxFile(_) => None,
    }
}

fn extract_comp_dims_from_info(info: &Value, comp_arg: Option<&str>) -> Option<(u32, u32)> {
    if let Some(c) = comp_arg.filter(|&s| !s.is_empty() && s != "-") {
        if let Some(items) = info
            .get("project")
            .and_then(|p| p.get("items"))
            .and_then(Value::as_array)
        {
            for item in items {
                if item.get("type").and_then(Value::as_str) != Some("Composition") {
                    continue;
                }
                let name_ok = item.get("name").and_then(Value::as_str) == Some(c);
                let id_ok = item
                    .get("id")
                    .and_then(Value::as_u64)
                    .map(|id| id.to_string() == c)
                    .unwrap_or(false);
                if name_ok || id_ok {
                    if let Some(sz) = item.get("size").and_then(Value::as_array) {
                        let w = sz.first().and_then(Value::as_u64)? as u32;
                        let h = sz.get(1).and_then(Value::as_u64)? as u32;
                        if w > 0 && h > 0 {
                            return Some((w, h));
                        }
                    }
                }
            }
        }
    }
    let ac = info.get("activeComp")?;
    let w = ac.get("width").and_then(Value::as_u64)? as u32;
    let h = ac.get("height").and_then(Value::as_u64)? as u32;
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

fn query_available_layers_hint(
    cli: &Path,
    project_path: Option<&Path>,
    use_demo: bool,
) -> Option<String> {
    let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 30);
    let mut cmd = Command::new(cli);
    cmd.arg("info");
    if let Some(p) = project_path {
        cmd.arg("--project").arg(p);
    } else if use_demo {
        cmd.arg("--demo");
    } else {
        return None;
    }
    cmd.arg("--json");
    let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli info layers").ok()?;
    if !out.status.success() {
        return None;
    }
    let info = extract_json_stdout(&out.stdout)?;
    let layers = info
        .get("activeComp")
        .and_then(|c| c.get("layers"))
        .and_then(Value::as_array)?;
    let names: Vec<String> = layers
        .iter()
        .filter_map(|l| {
            let name = l.get("name").and_then(Value::as_str)?;
            let ty = l.get("type").and_then(Value::as_str).unwrap_or("Layer");
            Some(format!("'{name}' ({ty})"))
        })
        .collect();
    if names.is_empty() {
        None
    } else {
        Some(format!(
            "Camadas disponíveis na composição: {}.",
            names.join(", ")
        ))
    }
}

/// Computes an optional fit command (`comp.scale` or `comp.settings`) and/or warning when
/// target project dimensions differ from composition dimensions (QW-3 `fit_mode`).
fn build_fit_command(
    cli: &Path,
    source: &MotionSource,
    comp_arg: Option<&str>,
    target_dims: Option<(u32, u32)>,
    fit_mode: &str,
) -> (Option<Value>, Option<String>) {
    let Some((target_w, target_h)) = target_dims else {
        return (None, None);
    };
    if target_w == 0 || target_h == 0 {
        return (None, None);
    }
    let Some((comp_w, comp_h)) = query_comp_dimensions(cli, source, comp_arg) else {
        return (None, None);
    };
    if comp_w == target_w && comp_h == target_h {
        return (None, None);
    }

    let comp_ar = comp_w as f64 / comp_h as f64;
    let target_ar = target_w as f64 / target_h as f64;
    let same_ar = (comp_ar - target_ar).abs() / target_ar.max(0.001) < 0.02;

    let comp_param = comp_arg.filter(|&c| !c.is_empty() && c != "-");

    match fit_mode {
        "none" => {
            let warn = if !same_ar {
                Some(format!(
                    "Proporção da composição EffectCraft ({comp_w}x{comp_h}) difere do projeto Kdenlive ({target_w}x{target_h}) com fit_mode='none'."
                ))
            } else {
                None
            };
            (None, warn)
        }
        "scale" => {
            let mut params = Map::new();
            if let Some(c) = comp_param {
                params.insert("comp".to_string(), json!(c));
            }
            params.insert("width".to_string(), json!(target_w));
            (
                Some(json!({ "command": "comp.scale", "params": Value::Object(params) })),
                None,
            )
        }
        "reframe" => {
            let mut params = Map::new();
            if let Some(c) = comp_param {
                params.insert("comp".to_string(), json!(c));
            }
            params.insert("width".to_string(), json!(target_w));
            params.insert("height".to_string(), json!(target_h));
            params.insert("anchor".to_string(), json!(4));
            (
                Some(json!({ "command": "comp.settings", "params": Value::Object(params) })),
                None,
            )
        }
        _ => {
            // "auto"
            if same_ar {
                let mut params = Map::new();
                if let Some(c) = comp_param {
                    params.insert("comp".to_string(), json!(c));
                }
                params.insert("width".to_string(), json!(target_w));
                (
                    Some(json!({ "command": "comp.scale", "params": Value::Object(params) })),
                    None,
                )
            } else {
                let mut params = Map::new();
                if let Some(c) = comp_param {
                    params.insert("comp".to_string(), json!(c));
                }
                params.insert("width".to_string(), json!(target_w));
                params.insert("height".to_string(), json!(target_h));
                params.insert("anchor".to_string(), json!(4));
                (
                    Some(json!({ "command": "comp.settings", "params": Value::Object(params) })),
                    None,
                )
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Override command building (Fix M6) & preparation pipeline
// ---------------------------------------------------------------------------

/// Validates `text_overrides` and `property_overrides` and builds EffectCraft batch commands
/// (`layer.setText`, `prop.set`, `prop.addKey`, `prop.setExpression`).
fn build_override_commands(
    text_overrides: Option<&Map<String, Value>>,
    property_overrides: Option<&Vec<Value>>,
) -> AppResult<Vec<Value>> {
    let mut cmds = Vec::new();

    if let Some(texts) = text_overrides {
        for (layer_ref, val) in texts {
            if layer_ref.trim().is_empty() {
                return Err(AppError::invalid_arg(
                    "text_overrides contém uma chave de camada vazia.",
                ));
            }
            let mut params = Map::new();
            params.insert("layer".to_string(), json!(layer_ref));
            match val {
                Value::String(s) => {
                    params.insert("text".to_string(), json!(s));
                }
                Value::Object(obj) => {
                    if obj.is_empty() {
                        return Err(AppError::invalid_arg(format!(
                            "text_overrides['{layer_ref}'] é um objeto vazio; informe 'text' e/ou propriedades tipográficas (font, size, fill, stroke, strokeWidth)."
                        )));
                    }
                    for (k, v) in obj {
                        if k == "layer" || v.is_null() {
                            continue;
                        }
                        params.insert(k.clone(), v.clone());
                    }
                    if params.len() <= 1 {
                        return Err(AppError::invalid_arg(format!(
                            "text_overrides['{layer_ref}'] precisa definir ao menos um campo não-nulo (ex.: 'text', 'font', 'size', 'fill', 'stroke', 'strokeWidth')."
                        )));
                    }
                }
                Value::Null => {
                    return Err(AppError::invalid_arg(format!(
                        "text_overrides['{layer_ref}'] não pode ser null."
                    )));
                }
                other => {
                    params.insert("text".to_string(), json!(other.to_string()));
                }
            }
            cmds.push(json!({
                "command": "layer.setText",
                "params": Value::Object(params),
            }));
        }
    }

    if let Some(props) = property_overrides {
        for (idx, item) in props.iter().enumerate() {
            let layer_ref = item
                .get("layer")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    AppError::invalid_arg(format!(
                        "property_overrides[{idx}] precisa do campo 'layer'."
                    ))
                })?;
            let prop_path = item
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    AppError::invalid_arg(format!(
                        "property_overrides[{idx}] precisa do campo 'path'."
                    ))
                })?;

            let val_opt = item.get("value").filter(|v| !v.is_null());
            let expr_opt = item
                .get("expression")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());

            if val_opt.is_none() && expr_opt.is_none() {
                return Err(AppError::invalid_arg(format!(
                    "property_overrides[{idx}] ({layer_ref} {prop_path}) precisa informar 'value' e/ou 'expression'."
                )));
            }

            let time_opt = item.get("time").and_then(Value::as_f64);
            if let Some(val) = val_opt {
                if let Some(t) = time_opt {
                    cmds.push(json!({
                        "command": "prop.addKey",
                        "params": {
                            "layer": layer_ref,
                            "path": prop_path,
                            "time": t,
                            "value": val,
                        }
                    }));
                } else {
                    cmds.push(json!({
                        "command": "prop.set",
                        "params": {
                            "layer": layer_ref,
                            "path": prop_path,
                            "value": val,
                        }
                    }));
                }
            }

            if let Some(expr) = expr_opt {
                cmds.push(json!({
                    "command": "prop.setExpression",
                    "params": {
                        "layer": layer_ref,
                        "path": prop_path,
                        "expression": expr,
                    }
                }));
            }
        }
    }

    Ok(cmds)
}

/// Legacy fallback using `effectcraft-cli set` if an older CLI build lacks `run --commands -`
/// or `layer.setText`/`prop.set`.
fn apply_overrides_legacy_set(
    cli: &Path,
    proj_file: &Path,
    comp_arg: Option<&str>,
    text_overrides: Option<&Map<String, Value>>,
    property_overrides: Option<&Vec<Value>>,
) -> AppResult<()> {
    let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 120);
    let comp_target = comp_arg.unwrap_or("-");

    if let Some(texts) = text_overrides {
        for (layer_ref, val) in texts {
            let text_str = match val {
                Value::String(s) => s.clone(),
                Value::Object(obj) => obj
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                other => other.to_string(),
            };
            let json_val = serde_json::to_string(&text_str)?;
            let mut cmd = Command::new(cli);
            cmd.args(["set", comp_target, layer_ref.as_str(), "text/sourceText", &json_val])
                .arg("--project")
                .arg(proj_file)
                .args(["--save", "--json"]);
            let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli set text")?;
            if !out.status.success() {
                let msg = format!(
                    "{} {}",
                    String::from_utf8_lossy(&out.stdout).trim(),
                    String::from_utf8_lossy(&out.stderr).trim()
                );
                let mut err = AppError::process(format!(
                    "Falha ao aplicar text_override na camada '{layer_ref}': {}",
                    msg.trim()
                ));
                if let Some(hint) = query_available_layers_hint(cli, Some(proj_file), false) {
                    err = err.with_hint(hint);
                }
                return Err(err);
            }
        }
    }

    if let Some(props) = property_overrides {
        for (idx, item) in props.iter().enumerate() {
            let layer_ref = item["layer"].as_str().unwrap_or("");
            let prop_path = item["path"].as_str().unwrap_or("");
            let val_json = match item.get("value") {
                Some(v) => serde_json::to_string(v)?,
                None => "null".to_string(),
            };
            let mut cmd = Command::new(cli);
            cmd.args(["set", comp_target, layer_ref, prop_path, &val_json]);
            if let Some(t) = item.get("time").and_then(Value::as_f64) {
                cmd.args(["--time", &format!("{t:.6}")]);
            }
            if let Some(expr) = item.get("expression").and_then(Value::as_str) {
                cmd.args(["--expression", expr]);
            }
            cmd.arg("--project")
                .arg(proj_file)
                .args(["--save", "--json"]);
            let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli set property")?;
            if !out.status.success() {
                let msg = format!(
                    "{} {}",
                    String::from_utf8_lossy(&out.stdout).trim(),
                    String::from_utf8_lossy(&out.stderr).trim()
                );
                let mut err = AppError::process(format!(
                    "Falha ao aplicar property_overrides[{idx}] ({layer_ref} {prop_path}): {}",
                    msg.trim()
                ));
                if let Some(hint) = query_available_layers_hint(cli, Some(proj_file), false) {
                    err = err.with_hint(hint);
                }
                return Err(err);
            }
        }
    }
    Ok(())
}

fn enrich_batch_error(
    mut err: AppError,
    cli: &Path,
    project_path: Option<&Path>,
    use_demo: bool,
) -> AppError {
    let lower = err.message.to_lowercase();
    if lower.contains("no layer") || lower.contains("layer") {
        if let Some(hint) = query_available_layers_hint(cli, project_path, use_demo) {
            err = err.with_hint(hint);
        }
    }
    err
}

enum PreparedSource {
    EcProj(PathBuf),
    EcTemplate(PathBuf),
    Demo,
}

struct PreparedProject {
    source: PreparedSource,
    warnings: Vec<String>,
    _temp_file_guard: Option<TempFileGuard>,
}

/// Prepares a temporary `.ecproj` when using a script, builtin template, fit resize, or
/// applying text/property overrides so source templates and original user projects are
/// never modified in place.
#[allow(clippy::too_many_arguments)]
fn prepare_project_with_overrides(
    cli: &Path,
    work: &TempWorkDir,
    source: &MotionSource,
    comp_arg: Option<&str>,
    text_overrides: Option<&Map<String, Value>>,
    property_overrides: Option<&Vec<Value>>,
    kdenlive_context: KdenliveJsxContext,
    fit_mode: &str,
) -> AppResult<PreparedProject> {
    let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 120);
    let has_text_overrides = text_overrides.map(|m| !m.is_empty()).unwrap_or(false);
    let has_prop_overrides = property_overrides.map(|v| !v.is_empty()).unwrap_or(false);
    let has_overrides = has_text_overrides || has_prop_overrides;

    // Fix M2: Reject text_overrides/property_overrides on `.ectemplate` early with a clear message.
    if let MotionSource::TemplateFile(p) = source {
        if has_overrides {
            return Err(AppError::invalid_arg(
                "Templates '.ectemplate' não suportam 'text_overrides' ou 'property_overrides'. Use 'template_values' com os nomes dos controles do template.",
            )
            .with_hint(
                "Use kdenlive_inspect_effectcraft neste arquivo .ectemplate para listar os controles aceitos por 'template_values'.",
            ));
        }
        return Ok(PreparedProject {
            source: PreparedSource::EcTemplate(p.clone()),
            warnings: Vec::new(),
            _temp_file_guard: None,
        });
    }

    // Validate overrides up front (Fix M6) before spawning any subprocess.
    let override_cmds = build_override_commands(text_overrides, property_overrides)?;

    // Determine optional composition resize/reframe command (QW-3 fit_mode)
    let target_dims = match (kdenlive_context.width, kdenlive_context.height) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };
    let (fit_cmd, fit_warning) = build_fit_command(cli, source, comp_arg, target_dims, fit_mode);
    let mut warnings = Vec::new();
    if let Some(w) = fit_warning {
        warnings.push(w);
    }

    let comp_open_cmd = comp_arg
        .filter(|&c| !c.is_empty() && c != "-")
        .map(|c| json!({ "command": "comp.open", "params": { "comp": c } }));

    let mut post_cmds: Vec<Value> = Vec::new();
    if let Some(open_c) = comp_open_cmd {
        if fit_cmd.is_some() || !override_cmds.is_empty() {
            post_cmds.push(open_c);
        }
    }
    if let Some(fc) = fit_cmd {
        post_cmds.push(fc);
    }
    post_cmds.extend(override_cmds);

    match source {
        MotionSource::TemplateFile(_) => unreachable!(),
        MotionSource::InlineScript(code) => {
            let (full_code, inserted_after, added_lines) =
                inject_kdenlive_jsx_globals(code, kdenlive_context);
            let jsx_path = work.join("generated.jsx");
            fs::write(&jsx_path, full_code)?;

            let out_proj = work.join("from_script.ecproj");
            let mut cmd = Command::new(cli);
            cmd.args(["script"])
                .arg(&jsx_path)
                .args(["--empty", "--save-as"])
                .arg(&out_proj)
                .arg("--json");
            let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli script")?;
            if !out.status.success() || !out_proj.is_file() {
                return Err(format_script_error(
                    code,
                    inserted_after,
                    added_lines,
                    &out.stdout,
                    &out.stderr,
                    "inline_script",
                ));
            }
            if !post_cmds.is_empty() {
                run_ec_commands_batch(cli, Some(&out_proj), &post_cmds, true, None, false)
                    .map_err(|e| enrich_batch_error(e, cli, Some(&out_proj), false))?;
            }
            Ok(PreparedProject {
                source: PreparedSource::EcProj(out_proj),
                warnings,
                _temp_file_guard: None,
            })
        }
        MotionSource::JsxFile(jsx_file) => {
            let raw_code = fs::read_to_string(jsx_file)?;
            let (full_code, inserted_after, added_lines) =
                inject_kdenlive_jsx_globals(&raw_code, kdenlive_context);
            let jsx_path = work.join("script_wrapped.jsx");
            fs::write(&jsx_path, full_code)?;

            let out_proj = work.join("from_jsx.ecproj");
            let mut cmd = Command::new(cli);
            cmd.args(["script"])
                .arg(&jsx_path)
                .args(["--empty", "--save-as"])
                .arg(&out_proj)
                .arg("--json");
            let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli script")?;
            if !out.status.success() || !out_proj.is_file() {
                return Err(format_script_error(
                    &raw_code,
                    inserted_after,
                    added_lines,
                    &out.stdout,
                    &out.stderr,
                    &norm_path(jsx_file),
                ));
            }
            if !post_cmds.is_empty() {
                run_ec_commands_batch(cli, Some(&out_proj), &post_cmds, true, None, false)
                    .map_err(|e| enrich_batch_error(e, cli, Some(&out_proj), false))?;
            }
            Ok(PreparedProject {
                source: PreparedSource::EcProj(out_proj),
                warnings,
                _temp_file_guard: None,
            })
        }
        MotionSource::BuiltinTemplate(id) => {
            let out_proj = work.join(&format!("builtin_{}.ecproj", sanitize_filename_token(id)));
            let mut all_cmds = Vec::with_capacity(1 + post_cmds.len());
            all_cmds.push(json!({
                "command": "templates.create",
                "params": { "id": id }
            }));
            all_cmds.extend(post_cmds);

            let res = run_ec_commands_batch(cli, None, &all_cmds, false, Some(&out_proj), false);
            if let Err(mut e) = res {
                let lower = e.message.to_lowercase();
                if lower.contains("no layer") || lower.contains("layer") {
                    // Materialize clean template once to report available layers in hint
                    let probe_proj = work.join("builtin_probe.ecproj");
                    if run_ec_commands_batch(
                        cli,
                        None,
                        &[json!({"command": "templates.create", "params": {"id": id}})],
                        false,
                        Some(&probe_proj),
                        false,
                    )
                    .is_ok()
                    {
                        if let Some(hint) =
                            query_available_layers_hint(cli, Some(&probe_proj), false)
                        {
                            e = e.with_hint(hint);
                        }
                    }
                } else if lower.contains("template") || lower.contains("unknown") {
                    let ids: Vec<String> = list_builtin_effectcraft_templates()
                        .iter()
                        .filter_map(|t| t.get("id").and_then(Value::as_str).map(|s| format!("builtin:{s}")))
                        .collect();
                    if !ids.is_empty() {
                        e = e.with_hint(format!(
                            "Templates built-in disponíveis: {}.",
                            ids.join(", ")
                        ));
                    }
                }
                return Err(e);
            }
            if !out_proj.is_file() {
                return Err(AppError::process(format!(
                    "effectcraft-cli não gravou o projeto para template built-in 'builtin:{id}'."
                )));
            }
            Ok(PreparedProject {
                source: PreparedSource::EcProj(out_proj),
                warnings,
                _temp_file_guard: None,
            })
        }
        MotionSource::ProjectFile(p) => {
            if post_cmds.is_empty() {
                return Ok(PreparedProject {
                    source: PreparedSource::EcProj(p.clone()),
                    warnings,
                    _temp_file_guard: None,
                });
            }

            // Fix A4: Copy next to the original `.ecproj` using RAII `TempFileGuard` so relative
            // footage paths keep resolving; fall back to TempWorkDir if the folder is read-only.
            let (copy_path, guard) = if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                let candidate = parent.join(format!(
                    ".kdenlive_working_{}.ecproj",
                    &Uuid::new_v4().simple().to_string()[..10]
                ));
                if fs::copy(p, &candidate).is_ok() {
                    (candidate.clone(), Some(TempFileGuard::new(candidate)))
                } else {
                    let fallback = work.join("working.ecproj");
                    fs::copy(p, &fallback)?;
                    (fallback, None)
                }
            } else {
                let fallback = work.join("working.ecproj");
                fs::copy(p, &fallback)?;
                (fallback, None)
            };

            if let Err(batch_err) =
                run_ec_commands_batch(cli, Some(&copy_path), &post_cmds, true, None, false)
            {
                let lower = batch_err.message.to_lowercase();
                let is_unsupported_cmd = lower.contains("unknown command")
                    || lower.contains("unrecognized")
                    || lower.contains("no such command");
                if is_unsupported_cmd && has_overrides {
                    apply_overrides_legacy_set(
                        cli,
                        &copy_path,
                        comp_arg,
                        text_overrides,
                        property_overrides,
                    )?;
                } else {
                    return Err(enrich_batch_error(batch_err, cli, Some(&copy_path), false));
                }
            }

            Ok(PreparedProject {
                source: PreparedSource::EcProj(copy_path),
                warnings,
                _temp_file_guard: guard,
            })
        }
        MotionSource::Demo => {
            if post_cmds.is_empty() {
                return Ok(PreparedProject {
                    source: PreparedSource::Demo,
                    warnings,
                    _temp_file_guard: None,
                });
            }
            // Fix C1: Materialize demo AND apply all overrides/fit commands in a single batch!
            let copy = work.join("demo_working.ecproj");
            run_ec_commands_batch(cli, None, &post_cmds, false, Some(&copy), true)
                .map_err(|e| enrich_batch_error(e, cli, None, true))?;
            if !copy.is_file() {
                return Err(AppError::process(
                    "Falha ao materializar projeto demo via effectcraft-cli run --demo --save-as.",
                ));
            }
            Ok(PreparedProject {
                source: PreparedSource::EcProj(copy),
                warnings,
                _temp_file_guard: None,
            })
        }
    }
}

// ---------------------------------------------------------------------------
// 1. kdenlive_inspect_effectcraft (QW-4)
// ---------------------------------------------------------------------------

pub fn inspect_effectcraft_op(args: &Value) -> AppResult<Value> {
    let assets_dir = opt_str(args, "assets_dir");
    let available_templates = list_motion_templates(assets_dir);
    let catalog = load_motion_catalog(assets_dir);
    let cli = require_effectcraft_cli()?;
    let builtin_templates = list_builtin_effectcraft_templates();
    let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_TIMEOUT_S", 60);
    let check_health = opt_bool(args, "check_health", false);

    let has_explicit_source = opt_str(args, "ecproj_path").is_some()
        || opt_str(args, "template").is_some()
        || opt_bool(args, "use_demo", false);

    let work = TempWorkDir::new("inspect")?;

    let (source_desc, proj_arg): (String, Option<PathBuf>) = if has_explicit_source {
        let desc = resolve_motion_source(args)?;
        match desc.source {
            MotionSource::ProjectFile(p) => (norm_path(&p), Some(p)),
            MotionSource::BuiltinTemplate(id) => {
                let tmp_proj = work.join(&format!("builtin_{}.ecproj", sanitize_filename_token(&id)));
                run_ec_commands_batch(
                    &cli,
                    None,
                    &[json!({ "command": "templates.create", "params": { "id": id } })],
                    false,
                    Some(&tmp_proj),
                    false,
                )?;
                (format!("builtin:{id}"), Some(tmp_proj))
            }
            MotionSource::TemplateFile(p) => {
                // QW-4: Inspect `.ectemplate` manifest & Essential Graphics controls via `essential.templateInfo`
                let params_json = json!({ "path": norm_path(&p) }).to_string();
                let mut cmd = Command::new(&cli);
                cmd.args([
                    "exec",
                    "essential.templateInfo",
                    "--params",
                    &params_json,
                    "--empty",
                    "--json",
                ]);
                let mut template_info = Value::Null;
                if let Ok(out) =
                    run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli essential.templateInfo")
                {
                    if out.status.success() {
                        template_info = extract_json_stdout(&out.stdout).unwrap_or_else(|| {
                            json!({ "raw": String::from_utf8_lossy(&out.stdout).trim() })
                        });
                    } else {
                        template_info = json!({
                            "error": String::from_utf8_lossy(&out.stderr).trim().to_string()
                        });
                    }
                }
                let controls = template_info
                    .get("controls")
                    .or_else(|| template_info.get("result").and_then(|r| r.get("controls")))
                    .cloned();
                let mut resp = json!({
                    "status": "inspected_template",
                    "effectcraft_cli": norm_path(&cli),
                    "template_path": norm_path(&p),
                    "template_name": desc.label,
                    "template_info": template_info,
                    "controls": controls,
                    "available_templates": available_templates,
                    "builtin_templates": builtin_templates,
                });
                if let Some(cat) = catalog {
                    resp["catalog"] = cat;
                }
                return Ok(resp);
            }
            MotionSource::JsxFile(p) => {
                let mut resp = json!({
                    "status": "inspected_jsx",
                    "effectcraft_cli": norm_path(&cli),
                    "jsx_path": norm_path(&p),
                    "available_templates": available_templates,
                    "builtin_templates": builtin_templates,
                });
                if let Some(cat) = catalog {
                    resp["catalog"] = cat;
                }
                return Ok(resp);
            }
            MotionSource::Demo => ("demo".to_string(), None),
            MotionSource::InlineScript(_) => ("inline_script".to_string(), None),
        }
    } else {
        ("demo".to_string(), None)
    };

    let mut cmd = Command::new(&cli);
    cmd.arg("info");
    if let Some(ref p) = proj_arg {
        cmd.arg("--project").arg(p);
    } else {
        cmd.arg("--demo");
    }
    cmd.arg("--json");

    let out = run_cmd_timeout(&mut cmd, timeout_s, "effectcraft-cli info")?;
    if !out.status.success() {
        return Err(AppError::process(format!(
            "effectcraft-cli info falhou: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }

    let info_json = extract_json_stdout(&out.stdout)
        .unwrap_or_else(|| json!({ "raw": String::from_utf8_lossy(&out.stdout).trim() }));

    let mut layer_props: Option<Value> = None;
    if let Some(layer_ref) = opt_str(args, "layer") {
        let comp_ref = opt_str(args, "comp").unwrap_or("-");
        let mut pcmd = Command::new(&cli);
        pcmd.args(["props", comp_ref, layer_ref, "--flat", "--json"]);
        if let Some(ref p) = proj_arg {
            pcmd.arg("--project").arg(p);
        } else {
            pcmd.arg("--demo");
        }
        let pout = run_cmd_timeout(&mut pcmd, timeout_s, "effectcraft-cli props")?;
        if pout.status.success() {
            layer_props = extract_json_stdout(&pout.stdout);
        } else {
            layer_props = Some(json!({
                "error": String::from_utf8_lossy(&pout.stderr).trim().to_string()
            }));
        }
    }

    let mut health_json: Option<Value> = None;
    if check_health {
        let mut expr_params = Map::new();
        if let Some(c) = opt_str(args, "comp").filter(|&s| s != "-") {
            expr_params.insert("comp".to_string(), json!(c));
        }
        let health_cmds = vec![
            json!({ "command": "expr.errors", "params": Value::Object(expr_params) }),
            json!({ "command": "library.missing", "params": {} }),
            json!({ "command": "footage.missing", "params": {} }),
        ];
        match run_ec_commands_batch(
            &cli,
            proj_arg.as_deref(),
            &health_cmds,
            false,
            None,
            proj_arg.is_none(),
        ) {
            Ok(batch_res) => {
                let steps = batch_res
                    .as_array()
                    .or_else(|| batch_res.get("result").and_then(Value::as_array));
                let expr_res = steps
                    .and_then(|a| a.first())
                    .and_then(|s| s.get("result"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let missing_fx_res = steps
                    .and_then(|a| a.get(1))
                    .and_then(|s| s.get("result"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let missing_footage_res = steps
                    .and_then(|a| a.get(2))
                    .and_then(|s| s.get("result"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let expr_count = expr_res.get("count").and_then(Value::as_u64).unwrap_or(0);
                let missing_fx_count = missing_fx_res
                    .get("effects")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .unwrap_or(0);
                let missing_footage_count = missing_footage_res
                    .get("missing")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .unwrap_or(0);
                health_json = Some(json!({
                    "healthy": expr_count == 0 && missing_fx_count == 0 && missing_footage_count == 0,
                    "expression_errors": expr_res,
                    "missing_effects": missing_fx_res,
                    "missing_footage": missing_footage_res,
                }));
            }
            Err(e) => {
                health_json = Some(json!({ "error": e.message }));
            }
        }
    }

    let mut resp = json!({
        "status": "inspected",
        "effectcraft_cli": norm_path(&cli),
        "source": source_desc,
        "info": info_json,
        "layer_props": layer_props,
        "available_templates": available_templates,
        "builtin_templates": builtin_templates,
    });
    if let Some(cat) = catalog {
        resp["catalog"] = cat;
    }
    if let Some(health) = health_json {
        resp["health"] = health;
    }
    Ok(resp)
}

// ---------------------------------------------------------------------------
// 2. kdenlive_render_effectcraft (internal + tool entry)
// ---------------------------------------------------------------------------

struct RenderEffectcraftOpts<'a> {
    output_path: PathBuf,
    comp: Option<&'a str>,
    fps: Option<f64>,
    start_s: Option<f64>,
    end_s: Option<f64>,
    work_area: bool,
    resolution: String,
    quality: String,
    webm_codec: Option<String>,
    audio: Option<String>,
    allow_missing_effects: bool,
    fit_mode: String,
    transparent: bool,
    format: String,
    prores_profile: String,
    prores_promoted: bool,
    use_gpu: bool,
    preview_time_s: Option<f64>,
    preview_times_s: Option<Vec<f64>>,
    thumb_width: u32,
    template_values: Option<&'a Value>,
    kdenlive_context: KdenliveJsxContext,
}

/// Finds PNG sequence frames generated by `effectcraft-cli render --format png --out foo.png`
/// (e.g., `foo_00000.png`, `foo_00001.png`, ...), or `foo.png` if single-frame (Fix C2).
fn collect_png_sequence_outputs(requested_out: &Path) -> Vec<PathBuf> {
    let mut frames = Vec::new();
    let parent = requested_out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = requested_out
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let prefix = format!("{stem}_");

    if let Ok(rd) = fs::read_dir(parent) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext_ok = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("png"))
                .unwrap_or(false);
            if !ext_ok {
                continue;
            }
            if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                if fname.starts_with(&prefix) {
                    frames.push(p);
                }
            }
        }
    }
    frames.sort();
    if frames.is_empty() && requested_out.is_file() {
        frames.push(requested_out.to_path_buf());
    }
    frames
}

#[allow(clippy::too_many_arguments)]
fn render_single_frame_with_fallback(
    cli: &Path,
    prepared: &PreparedSource,
    values_file: Option<&Path>,
    comp: Option<&str>,
    time_s: f64,
    transparent: bool,
    use_gpu: bool,
    out_png: &Path,
    timeout_s: u64,
) -> AppResult<(bool, bool)> {
    let cancel_flag = crate::current_cancel_flag();
    let run_once = |try_gpu: bool| -> AppResult<Output> {
        let mut cmd = Command::new(cli);
        cmd.arg("render-frame");
        match prepared {
            PreparedSource::EcProj(p) => {
                cmd.arg("--project").arg(p);
            }
            PreparedSource::EcTemplate(p) => {
                cmd.arg("--template").arg(p);
                if let Some(vf) = values_file {
                    cmd.arg("--values").arg(vf);
                }
            }
            PreparedSource::Demo => {
                cmd.arg("--demo");
            }
        }
        if let Some(c) = comp {
            cmd.args(["--comp", c]);
        }
        cmd.args(["--time", &format!("{time_s:.6}")]);
        if transparent {
            cmd.arg("--transparent");
        }
        if try_gpu {
            cmd.arg("--gpu");
        }
        cmd.arg("--out").arg(out_png);
        run_cmd_cancellable(
            &mut cmd,
            timeout_s,
            "effectcraft-cli render-frame",
            cancel_flag.as_deref(),
            None::<fn(&str)>,
        )
    };

    let mut used_gpu = use_gpu;
    let mut gpu_fallback = false;
    let mut output = run_once(used_gpu)?;

    if !output.status.success() && used_gpu && looks_like_gpu_error(&output) {
        used_gpu = false;
        gpu_fallback = true;
        output = run_once(false)?;
    }

    if !output.status.success() || !out_png.is_file() {
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        let stdout_str = String::from_utf8_lossy(&output.stdout);
        return Err(AppError::process(format!(
            "effectcraft-cli render-frame falhou em t={time_s:.3}s (exit {:?}): {} {}",
            output.status.code(),
            stderr_str.trim(),
            stdout_str.trim()
        )));
    }

    Ok((used_gpu, gpu_fallback))
}

fn execute_effectcraft_render(
    cli: &Path,
    source: &MotionSource,
    text_overrides: Option<&Map<String, Value>>,
    property_overrides: Option<&Vec<Value>>,
    opts: &RenderEffectcraftOpts<'_>,
) -> AppResult<Value> {
    let work = TempWorkDir::new("render")?;
    let prepared = prepare_project_with_overrides(
        cli,
        &work,
        source,
        opts.comp,
        text_overrides,
        property_overrides,
        opts.kdenlive_context,
        &opts.fit_mode,
    )?;

    if let Some(parent) = opts.output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let values_file: Option<PathBuf> = if let Some(vals) = opts.template_values {
        let vf = work.join("template_values.json");
        fs::write(&vf, serde_json::to_string_pretty(vals)?)?;
        Some(vf)
    } else {
        None
    };

    let timeout_s = default_timeout_s("KDENLIVE_MCP_EFFECTCRAFT_RENDER_TIMEOUT_S", 900);

    // QW-3: Multi-timestamp preview contact sheet (`preview_times_s`)
    if let Some(ref times) = opts.preview_times_s {
        let n = times.len();
        let ffmpeg = find_binary("ffmpeg").ok_or_else(|| {
            AppError::missing_tool(
                "ffmpeg não encontrado para montar contact sheet de preview_times_s.",
            )
        })?;

        let mut used_gpu = opts.use_gpu;
        let mut any_gpu_fallback = false;
        let frames_dir = work.join("preview_frames");
        fs::create_dir_all(&frames_dir)?;

        for (idx, &t_s) in times.iter().enumerate() {
            if crate::is_cancelled() {
                return Err(AppError::process(
                    "Operação 'effectcraft preview_times_s' cancelada pelo cliente.",
                ));
            }
            let frame_path = frames_dir.join(format!("f_{idx:03}.png"));
            let (g, fb) = render_single_frame_with_fallback(
                cli,
                &prepared.source,
                values_file.as_deref(),
                opts.comp,
                t_s,
                opts.transparent,
                used_gpu,
                &frame_path,
                timeout_s,
            )?;
            used_gpu = g;
            any_gpu_fallback |= fb;
            crate::emit_progress(
                (idx + 1) as f64,
                Some((n + 1) as f64),
                Some(&format!("EffectCraft preview frame {}/{n} (t={t_s:.2}s)", idx + 1)),
            );
        }

        let cols = (n as f64).sqrt().ceil().clamp(1.0, 4.0) as usize;
        let rows = n.div_ceil(cols);
        let thumb_w = opts.thumb_width.clamp(160, 1920);
        let pattern = frames_dir.join("f_%03d.png");
        let vf = format!("scale={thumb_w}:-1,tile={cols}x{rows}");

        let mut ff_cmd = Command::new(&ffmpeg);
        ff_cmd
            .env("LC_ALL", "C")
            .args(["-y", "-hide_banner", "-loglevel", "error", "-start_number", "0", "-i"])
            .arg(&pattern)
            .args(["-vf", &vf, "-frames:v", "1"])
            .arg(&opts.output_path);
        let ff_out = run_cmd_timeout(
            &mut ff_cmd,
            default_timeout_s("KDENLIVE_MCP_FFMPEG_TIMEOUT_S", 120),
            "ffmpeg effectcraft preview contact sheet",
        )?;
        if !ff_out.status.success() || !opts.output_path.is_file() {
            return Err(AppError::process(format!(
                "ffmpeg falhou ao montar contact sheet EffectCraft: {}",
                String::from_utf8_lossy(&ff_out.stderr).trim()
            )));
        }

        crate::emit_progress(
            (n + 1) as f64,
            Some((n + 1) as f64),
            Some("EffectCraft preview contact sheet concluído"),
        );

        let size_bytes = fs::metadata(&opts.output_path).map(|m| m.len()).unwrap_or(0);
        let mut resp = json!({
            "status": "preview_contact_sheet_rendered",
            "output_path": norm_path(&opts.output_path),
            "format": "png",
            "grid": format!("{cols}x{rows}"),
            "preview_times_s": times,
            "frame_count": n,
            "transparent": opts.transparent,
            "used_gpu": used_gpu,
            "gpu_fallback": any_gpu_fallback,
            "size_bytes": size_bytes,
        });
        if !prepared.warnings.is_empty() {
            resp["warning"] = json!(prepared.warnings.join(" "));
            resp["warnings"] = json!(prepared.warnings);
        }
        return Ok(resp);
    }

    // Single-frame preview (`preview_time_s`)
    if let Some(t_s) = opts.preview_time_s {
        let (used_gpu, gpu_fallback) = render_single_frame_with_fallback(
            cli,
            &prepared.source,
            values_file.as_deref(),
            opts.comp,
            t_s,
            opts.transparent,
            opts.use_gpu,
            &opts.output_path,
            timeout_s,
        )?;
        let size_bytes = fs::metadata(&opts.output_path).map(|m| m.len()).unwrap_or(0);
        let mut resp = json!({
            "status": "preview_rendered",
            "output_path": norm_path(&opts.output_path),
            "format": "png",
            "prores_profile": Value::Null,
            "transparent": opts.transparent,
            "used_gpu": used_gpu,
            "gpu_fallback": gpu_fallback,
            "size_bytes": size_bytes,
            "probe": Value::Null,
        });
        if !prepared.warnings.is_empty() {
            resp["warning"] = json!(prepared.warnings.join(" "));
            resp["warnings"] = json!(prepared.warnings);
        }
        return Ok(resp);
    }

    // Full video or image-sequence render
    let cancel_flag = crate::current_cancel_flag();
    let run_once = |try_gpu: bool| -> AppResult<Output> {
        let mut cmd = Command::new(cli);
        cmd.arg("render");
        match &prepared.source {
            PreparedSource::EcProj(p) => {
                cmd.arg("--project").arg(p);
            }
            PreparedSource::EcTemplate(p) => {
                cmd.arg("--template").arg(p);
                if let Some(ref vf) = values_file {
                    cmd.arg("--values").arg(vf);
                }
            }
            PreparedSource::Demo => {
                cmd.arg("--demo");
            }
        }
        if let Some(c) = opts.comp {
            cmd.args(["--comp", c]);
        }
        cmd.args(["--format", &opts.format]);
        if opts.format == "prores" {
            cmd.args(["--prores", &opts.prores_profile]);
        }
        if opts.format == "webm" {
            if let Some(ref wc) = opts.webm_codec {
                cmd.args(["--webm-codec", wc]);
            }
        }
        if !matches!(opts.format.as_str(), "h264" | "hevc" | "av1") {
            cmd.args(["--channels", if opts.transparent { "rgba" } else { "rgb" }]);
        } else {
            cmd.args(["--channels", "rgb"]);
        }
        if opts.resolution != "full" {
            cmd.args(["--resolution", &opts.resolution]);
        }
        if opts.quality != "best" {
            cmd.args(["--quality", &opts.quality]);
        }
        if opts.work_area {
            cmd.arg("--work-area");
        }
        if let Some(ref aud) = opts.audio {
            cmd.args(["--audio", aud]);
        }
        if opts.allow_missing_effects {
            cmd.arg("--allow-missing-effects");
        }
        if let Some(fps) = opts.fps.filter(|&f| f > 0.0 && f.is_finite()) {
            cmd.args(["--fps", &format!("{fps:.4}")]);
        }
        if let Some(s) = opts.start_s {
            cmd.args(["--start", &format!("{s:.6}")]);
        }
        if let Some(e) = opts.end_s {
            cmd.args(["--end", &format!("{e:.6}")]);
        }
        if try_gpu {
            cmd.arg("--gpu");
        }
        cmd.arg("--progress");
        cmd.arg("--out").arg(&opts.output_path);

        run_cmd_cancellable(
            &mut cmd,
            timeout_s,
            "effectcraft-cli render",
            cancel_flag.as_deref(),
            Some(|line: &str| {
                if let Some((done, total)) = parse_effectcraft_progress_line(line) {
                    let pct = (done as f64 / total as f64 * 100.0).min(100.0);
                    crate::emit_progress(
                        pct,
                        Some(100.0),
                        Some(&format!(
                            "EffectCraft render: {done}/{total} frames ({pct:.0}%)"
                        )),
                    );
                }
            }),
        )
    };

    let mut used_gpu = opts.use_gpu;
    let mut gpu_fallback = false;
    let mut output = run_once(used_gpu)?;

    // Fix C3: Retry on CPU only when failure looks like a GPU/compositor/driver error.
    if !output.status.success() && used_gpu && looks_like_gpu_error(&output) {
        used_gpu = false;
        gpu_fallback = true;
        output = run_once(false)?;
    }

    if let Some(parent) = opts.output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        clean_effectcraft_leftovers(parent);
    }

    // Fix C2: PNG sequence renders write `<stem>_00000.png`, `<stem>_00001.png`, ...
    if opts.format == "png" {
        if !output.status.success() {
            let stderr_str = String::from_utf8_lossy(&output.stderr);
            let stdout_str = String::from_utf8_lossy(&output.stdout);
            return Err(AppError::process(format!(
                "effectcraft-cli render (png) falhou (exit {:?}): {} {}",
                output.status.code(),
                stderr_str.trim(),
                stdout_str.trim()
            )));
        }
        let frames = collect_png_sequence_outputs(&opts.output_path);
        if frames.is_empty() {
            let stderr_str = String::from_utf8_lossy(&output.stderr);
            let stdout_str = String::from_utf8_lossy(&output.stdout);
            return Err(AppError::process(format!(
                "effectcraft-cli render (png) não gerou frames PNG para '{}': {} {}",
                norm_path(&opts.output_path),
                stderr_str.trim(),
                stdout_str.trim()
            )));
        }
        let total_bytes: u64 = frames
            .iter()
            .map(|p| fs::metadata(p).map(|m| m.len()).unwrap_or(0))
            .sum();
        let frame_paths: Vec<String> = frames.iter().map(|p| norm_path(p)).collect();
        let primary_out = frame_paths
            .first()
            .cloned()
            .unwrap_or_else(|| norm_path(&opts.output_path));
        let mut resp = json!({
            "status": "rendered_sequence",
            "output_path": primary_out,
            "requested_output_path": norm_path(&opts.output_path),
            "frames": frame_paths,
            "frame_count": frames.len(),
            "format": "png",
            "prores_profile": Value::Null,
            "transparent": opts.transparent,
            "resolution": opts.resolution,
            "quality": opts.quality,
            "used_gpu": used_gpu,
            "gpu_fallback": gpu_fallback,
            "size_bytes": total_bytes,
            "probe": Value::Null,
        });
        if !prepared.warnings.is_empty() {
            resp["warning"] = json!(prepared.warnings.join(" "));
            resp["warnings"] = json!(prepared.warnings);
        }
        return Ok(resp);
    }

    if !output.status.success() || !opts.output_path.is_file() {
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        let stdout_str = String::from_utf8_lossy(&output.stdout);
        return Err(AppError::process(format!(
            "effectcraft-cli render falhou (exit {:?}): {} {}",
            output.status.code(),
            stderr_str.trim(),
            stdout_str.trim()
        )));
    }

    let size_bytes = fs::metadata(&opts.output_path).map(|m| m.len()).unwrap_or(0);
    let probed = probe_media(&norm_path(&opts.output_path)).ok();

    let mut resp = json!({
        "status": "rendered",
        "output_path": norm_path(&opts.output_path),
        "format": opts.format.as_str(),
        "prores_profile": if opts.format == "prores" { Some(opts.prores_profile.as_str()) } else { None },
        "prores_profile_promoted": opts.prores_promoted,
        "transparent": opts.transparent,
        "resolution": opts.resolution,
        "quality": opts.quality,
        "used_gpu": used_gpu,
        "gpu_fallback": gpu_fallback,
        "size_bytes": size_bytes,
        "probe": probed,
    });
    if !prepared.warnings.is_empty() {
        resp["warning"] = json!(prepared.warnings.join(" "));
        resp["warnings"] = json!(prepared.warnings);
    }
    Ok(resp)
}

pub fn render_effectcraft_op(args: &Value) -> AppResult<Value> {
    let cli = require_effectcraft_cli()?;
    let desc = resolve_motion_source(args)?;
    let (format, transparent, prores_profile, prores_promoted) = resolve_format_and_alpha(args)?;
    let resolution = validate_resolution(opt_str(args, "resolution"))?;
    let quality = validate_quality(opt_str(args, "quality"))?;
    let fit_mode = validate_fit_mode(opt_str(args, "fit_mode"))?;
    let webm_codec = validate_webm_codec(opt_str(args, "webm_codec"))?;
    let audio = validate_audio_mode(opt_str(args, "audio"))?;
    let work_area = opt_bool(args, "work_area", false);
    let allow_missing_effects = opt_bool(args, "allow_missing_effects", false);

    let preview_time_s = args.get("preview_time_s").and_then(Value::as_f64);
    let preview_times_s = if let Some(raw_arr) = args.get("preview_times_s").filter(|v| !v.is_null())
    {
        let arr = raw_arr.as_array().ok_or_else(|| {
            AppError::invalid_arg("'preview_times_s' deve ser uma lista de números em segundos.")
        })?;
        if arr.is_empty() || arr.len() > 16 {
            return Err(AppError::invalid_arg(
                "'preview_times_s' deve conter entre 1 e 16 instantes em segundos.",
            ));
        }
        let mut parsed = Vec::with_capacity(arr.len());
        for (i, item) in arr.iter().enumerate() {
            let t = item.as_f64().filter(|&v| v.is_finite() && v >= 0.0).ok_or_else(|| {
                AppError::invalid_arg(format!(
                    "preview_times_s[{i}] deve ser um número finito >= 0."
                ))
            })?;
            parsed.push(t);
        }
        Some(parsed)
    } else {
        None
    };

    let is_preview = preview_time_s.is_some() || preview_times_s.is_some();
    let output_path = if let Some(out) = opt_str(args, "output_path") {
        PathBuf::from(out)
    } else {
        let ext = if is_preview {
            "png"
        } else {
            match format.as_str() {
                "prores" => "mov",
                "webm" => "webm",
                "gif" => "gif",
                "png" => "png",
                _ => "mp4",
            }
        };
        std::env::temp_dir().join(format!(
            "effectcraft_{}_{}.{ext}",
            sanitize_filename_token(&desc.label),
            &Uuid::new_v4().simple().to_string()[..8]
        ))
    };

    // Fix M1: Pass width, height, and fps independently so KDENLIVE_FPS is injected even
    // when width/height are omitted.
    let width = args.get("width").and_then(Value::as_u64).map(|v| v as u32);
    let height = args.get("height").and_then(Value::as_u64).map(|v| v as u32);
    let fps = args.get("fps").and_then(Value::as_f64).filter(|&f| f > 0.0);
    let kdenlive_ctx = KdenliveJsxContext { width, height, fps };
    let thumb_width = args
        .get("thumb_width")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(640);

    let opts = RenderEffectcraftOpts {
        output_path,
        comp: opt_str(args, "comp"),
        fps,
        start_s: args.get("start_s").and_then(Value::as_f64),
        end_s: args.get("end_s").and_then(Value::as_f64),
        work_area,
        resolution,
        quality,
        webm_codec,
        audio,
        allow_missing_effects,
        fit_mode,
        transparent,
        format,
        prores_profile,
        prores_promoted,
        use_gpu: opt_bool(args, "gpu", true),
        preview_time_s,
        preview_times_s,
        thumb_width,
        template_values: args.get("template_values").filter(|v| v.is_object()),
        kdenlive_context: kdenlive_ctx,
    };

    execute_effectcraft_render(
        &cli,
        &desc.source,
        args.get("text_overrides").and_then(Value::as_object),
        args.get("property_overrides").and_then(Value::as_array),
        &opts,
    )
}

// ---------------------------------------------------------------------------
// 3. kdenlive_add_motion_graphic ("Dynamic Link" bridge into .kdenlive)
// ---------------------------------------------------------------------------

fn absolutize_path(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p.to_path_buf()
    }
}

pub fn compute_motion_cache_key_and_filename(
    args: &Value,
    proj_w: u32,
    proj_h: u32,
    fps: f64,
) -> AppResult<(String, String)> {
    let desc = resolve_motion_source(args)?;
    let (format, transparent, prores_profile, _) = resolve_format_and_alpha(args)?;
    let resolution = validate_resolution(opt_str(args, "resolution"))?;
    let quality = validate_quality(opt_str(args, "quality"))?;
    let fit_mode = validate_fit_mode(opt_str(args, "fit_mode"))?;
    let webm_codec = validate_webm_codec(opt_str(args, "webm_codec"))?;
    let audio = validate_audio_mode(opt_str(args, "audio"))?;
    let work_area = opt_bool(args, "work_area", false);

    let ext = match format.as_str() {
        "prores" => "mov",
        "webm" => "webm",
        "gif" => "gif",
        _ => "mp4",
    };

    let start_s = args.get("start_s").and_then(Value::as_f64);
    let requested_dur = args
        .get("duration")
        .filter(|v| !v.is_null())
        .map(|v| parse_time_value(Some(v), fps))
        .filter(|&d| d > 0.04);
    let end_s = args
        .get("end_s")
        .and_then(Value::as_f64)
        .or_else(|| requested_dur.map(|d| start_s.unwrap_or(0.0) + d));

    let comp_opt = opt_str(args, "comp");
    let text_overrides = args.get("text_overrides").and_then(Value::as_object);
    let property_overrides = args.get("property_overrides").and_then(Value::as_array);
    let template_values = args.get("template_values").filter(|v| v.is_object());

    let hash_input_obj = json!({
        "source": desc.cache_fingerprint(),
        "comp": comp_opt.unwrap_or("-"),
        "text_overrides": text_overrides.map(|m| Value::Object(m.clone())).unwrap_or(Value::Null),
        "property_overrides": property_overrides.map(|v| Value::Array(v.clone())).unwrap_or(Value::Null),
        "template_values": template_values.cloned().unwrap_or(Value::Null),
        "fps": format!("{fps:.4}"),
        "start_s": start_s.map(|v| format!("{v:.6}")),
        "end_s": end_s.map(|v| format!("{v:.6}")),
        "work_area": work_area,
        "resolution": resolution,
        "quality": quality,
        "fit_mode": fit_mode,
        "format": format,
        "prores_profile": prores_profile,
        "webm_codec": webm_codec,
        "audio": audio,
        "transparent": transparent,
        "proj_w": proj_w,
        "proj_h": proj_h,
    });
    let source_hash = compute_motion_cache_hash(&canonical_json_string(&hash_input_obj));
    let hash12 = &source_hash[..12];
    let filename = format!("{}_{hash12}.{ext}", sanitize_filename_token(&desc.label));
    Ok((source_hash, filename))
}

pub fn add_motion_graphic_in_project(
    proj: &mut MltProject,
    project_path: &str,
    args: &Value,
) -> AppResult<Value> {
    let fps = proj.fps();
    let proj_w = proj.width();
    let proj_h = proj.height();

    let desc = resolve_motion_source(args)?;
    let (format, transparent, prores_profile, prores_promoted) = resolve_format_and_alpha(args)?;
    let resolution = validate_resolution(opt_str(args, "resolution"))?;
    let quality = validate_quality(opt_str(args, "quality"))?;
    let fit_mode = validate_fit_mode(opt_str(args, "fit_mode"))?;
    let webm_codec = validate_webm_codec(opt_str(args, "webm_codec"))?;
    let audio = validate_audio_mode(opt_str(args, "audio"))?;
    let work_area = opt_bool(args, "work_area", false);
    let allow_missing_effects = opt_bool(args, "allow_missing_effects", false);
    let force_rerender = opt_bool(args, "force_rerender", false);

    let ext = match format.as_str() {
        "prores" => "mov",
        "webm" => "webm",
        "gif" => "gif",
        _ => "mp4",
    };

    let start_s = args.get("start_s").and_then(Value::as_f64);
    let requested_dur = args
        .get("duration")
        .filter(|v| !v.is_null())
        .map(|v| parse_time_value(Some(v), fps))
        .filter(|&d| d > 0.04);
    let end_s = args
        .get("end_s")
        .and_then(Value::as_f64)
        .or_else(|| requested_dur.map(|d| start_s.unwrap_or(0.0) + d));

    let comp_opt = opt_str(args, "comp");
    let text_overrides = args.get("text_overrides").and_then(Value::as_object);
    let property_overrides = args.get("property_overrides").and_then(Value::as_array);
    let template_values = args.get("template_values").filter(|v| v.is_object());

    // QW-2: Deterministic cache hash over all inputs that affect the rendered video
    let hash_input_obj = json!({
        "source": desc.cache_fingerprint(),
        "comp": comp_opt.unwrap_or("-"),
        "text_overrides": text_overrides.map(|m| Value::Object(m.clone())).unwrap_or(Value::Null),
        "property_overrides": property_overrides.map(|v| Value::Array(v.clone())).unwrap_or(Value::Null),
        "template_values": template_values.cloned().unwrap_or(Value::Null),
        "fps": format!("{fps:.4}"),
        "start_s": start_s.map(|v| format!("{v:.6}")),
        "end_s": end_s.map(|v| format!("{v:.6}")),
        "work_area": work_area,
        "resolution": resolution,
        "quality": quality,
        "fit_mode": fit_mode,
        "format": format,
        "prores_profile": prores_profile,
        "webm_codec": webm_codec,
        "audio": audio,
        "transparent": transparent,
        "proj_w": proj_w,
        "proj_h": proj_h,
    });
    let source_hash = compute_motion_cache_hash(&canonical_json_string(&hash_input_obj));
    let hash12 = &source_hash[..12];

    let raw_output_path = if let Some(custom_out) = opt_str(args, "output_path") {
        PathBuf::from(custom_out)
    } else {
        let proj_p = Path::new(project_path);
        let parent = proj_p
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stem = proj_p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project");
        let cache_dir = parent.join(format!(".{stem}.motion_cache"));
        fs::create_dir_all(&cache_dir)?;
        cache_dir.join(format!(
            "{}_{hash12}.{ext}",
            sanitize_filename_token(&desc.label)
        ))
    };

    // Always normalize to an absolute path before importing into MLT XML (QW-2).
    let output_path = absolutize_path(&raw_output_path);
    let rendered_path_str = norm_path(&output_path);

    let mut warnings: Vec<String> = Vec::new();
    if format == "webm" && transparent {
        warnings.push(
            "WebM com canal alpha (VP9/AV1) pode ter decodificação limitada de transparência em algumas versões do MLT/Kdenlive; prefira format='prores' (ProRes 4444 RGBA) para alpha garantido."
                .to_string(),
        );
    }

    let is_cache_hit = !force_rerender
        && output_path.is_file()
        && fs::metadata(&output_path)
            .map(|m| m.len() > 0)
            .unwrap_or(false);

    let render_res = if is_cache_hit {
        let size_bytes = fs::metadata(&output_path).map(|m| m.len()).unwrap_or(0);
        let probed = probe_media(&rendered_path_str).ok();
        json!({
            "status": "cache_hit",
            "cache_hit": true,
            "output_path": rendered_path_str,
            "format": format.as_str(),
            "prores_profile": if format == "prores" { Some(prores_profile.as_str()) } else { None },
            "prores_profile_promoted": prores_promoted,
            "transparent": transparent,
            "resolution": resolution,
            "quality": quality,
            "size_bytes": size_bytes,
            "probe": probed,
        })
    } else {
        let cli = require_effectcraft_cli()?;
        let opts = RenderEffectcraftOpts {
            output_path: output_path.clone(),
            comp: comp_opt,
            fps: Some(fps),
            start_s,
            end_s,
            work_area,
            resolution: resolution.clone(),
            quality: quality.clone(),
            webm_codec: webm_codec.clone(),
            audio: audio.clone(),
            allow_missing_effects,
            fit_mode: fit_mode.clone(),
            transparent,
            format: format.clone(),
            prores_profile: prores_profile.clone(),
            prores_promoted,
            use_gpu: opt_bool(args, "gpu", true),
            preview_time_s: None,
            preview_times_s: None,
            thumb_width: 640,
            template_values,
            kdenlive_context: KdenliveJsxContext {
                width: Some(proj_w),
                height: Some(proj_h),
                fps: Some(fps),
            },
        };
        let mut res = execute_effectcraft_render(
            &cli,
            &desc.source,
            text_overrides,
            property_overrides,
            &opts,
        )?;
        if let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            clean_effectcraft_leftovers(parent);
        }
        if let Some(w_arr) = res.get("warnings").and_then(Value::as_array) {
            for w in w_arr {
                if let Some(ws) = w.as_str() {
                    warnings.push(ws.to_string());
                }
            }
        }
        res["cache_hit"] = json!(false);
        res
    };

    let track = opt_str(args, "track").unwrap_or("V2");
    let base_track = opt_str(args, "base_track").unwrap_or("V1");
    let blend_name = opt_str(args, "blend_mode").unwrap_or("normal");
    let compositing = parse_blend_mode(blend_name);
    let opacity = opt_f64(args, "opacity", 1.0).clamp(0.0, 1.0);
    let pos_s = args
        .get("position_tc")
        .filter(|v| !v.is_null())
        .map(|v| parse_time_value(Some(v), fps));

    let (pid, dur_s, _) = import_media_internal(proj, &rendered_path_str, None, None)?;

    // Persist lossless EffectCraft metadata (`kdenlive:ec_*`) on the imported `<producer>`
    let ec_id = opt_str(args, "_ec_id")
        .map(String::from)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let ec_tier = if quality == "draft" || resolution != "full" {
        "draft"
    } else {
        "master"
    };
    let ec_overrides_json = json!({
        "text_overrides": text_overrides.map(|m| Value::Object(m.clone())).unwrap_or(Value::Null),
        "property_overrides": property_overrides.map(|v| Value::Array(v.clone())).unwrap_or(Value::Null),
        "template_values": template_values.cloned().unwrap_or(Value::Null),
    })
    .to_string();
    let ec_render_opts_json = json!({
        "format": format,
        "prores_profile": prores_profile,
        "transparent": transparent,
        "resolution": resolution,
        "quality": quality,
        "fit_mode": fit_mode,
        "start_s": start_s,
        "end_s": end_s,
        "fps": fps,
    })
    .to_string();

    if let Some(prod) = proj.find_producer_mut(&pid) {
        prod.set_prop("kdenlive:ec_id", ec_id.clone());
        prod.set_prop("kdenlive:ec_source", desc.to_ec_source_json());
        prod.set_prop("kdenlive:ec_comp", comp_opt.unwrap_or("-"));
        prod.set_prop("kdenlive:ec_overrides", ec_overrides_json);
        prod.set_prop("kdenlive:ec_render_opts", ec_render_opts_json);
        prod.set_prop("kdenlive:ec_source_hash", source_hash.clone());
        prod.set_prop("kdenlive:ec_tier", ec_tier);
    }

    let mut clip_dur = if let Some(d) = requested_dur {
        d.min(dur_s).max(0.04)
    } else {
        dur_s
    };

    let clamp_to_video = opt_bool(args, "clamp_to_video", true);
    let mut clamped_to_video = false;
    let pl_id = proj.resolve_track_id(track)?;
    let base_pl_id = proj.resolve_track_id(base_track)?;
    if clamp_to_video {
        let v_dur = proj.playlist_duration(&base_pl_id);
        let start_pos = pos_s.unwrap_or_else(|| proj.playlist_duration(&pl_id));
        if v_dur > 0.0 && start_pos < v_dur && start_pos + clip_dur > v_dur {
            clip_dur = (v_dur - start_pos).max(0.04);
            clamped_to_video = true;
        }
    }

    let (entry_idx, in_f, out_f, actual_start_s, position_adjusted) =
        append_clip_entry(proj, &pl_id, &pid, 0.0, clip_dur, pos_s)?;

    if opacity < 0.999 {
        let mut params = Map::new();
        let is_additive = matches!(compositing, 12 | 14 | 17);
        params.insert(
            "level".to_string(),
            json!(if is_additive { opacity } else { 1.0 }),
        );
        params.insert("alpha".to_string(), json!(opacity));
        let _ = push_filter_to_target(
            proj,
            &pl_id,
            Some(entry_idx),
            "brightness",
            &params,
            None,
            None,
        )?;
    }

    let (a_idx, b_idx) = proj.set_track_blend_mode(&pl_id, Some(&base_pl_id), compositing)?;

    if position_adjusted {
        warnings.push(format!(
            "position_tc sobrepunha conteúdo existente em '{pl_id}'; motion graphic inserido em {actual_start_s:.3}s."
        ));
    }

    let mut resp = json!({
        "status": "motion_graphic_added",
        "project_path": norm_path(Path::new(project_path)),
        "rendered_path": rendered_path_str,
        "producer_id": pid,
        "ec_id": ec_id,
        "ec_tier": ec_tier,
        "ec_source_hash": source_hash,
        "cache_hit": is_cache_hit,
        "track": pl_id,
        "base_track": base_pl_id,
        "a_track": a_idx,
        "b_track": b_idx,
        "blend_mode": blend_name,
        "compositing": compositing,
        "transparent": transparent,
        "format": format,
        "prores_profile": if format == "prores" { Some(prores_profile.as_str()) } else { None },
        "resolution": resolution,
        "quality": quality,
        "fit_mode": fit_mode,
        "opacity": opacity,
        "entry_index": entry_idx,
        "actual_start_s": (actual_start_s * 1000.0).round() / 1000.0,
        "position_adjusted": position_adjusted,
        "duration_s": (clip_dur * 1000.0).round() / 1000.0,
        "clamped_to_video": clamped_to_video,
        "in": in_f,
        "out": out_f,
        "render": render_res,
    });
    if !warnings.is_empty() {
        resp["warning"] = json!(warnings.join(" "));
        resp["warnings"] = json!(warnings);
    }
    Ok(resp)
}

#[allow(dead_code)]
pub fn add_motion_graphic_op(args: &Value) -> AppResult<Value> {
    let project_path_str = req_str(args, "project_path")?;
    let mut proj = MltProject::load(project_path_str)?;
    let resp = add_motion_graphic_in_project(&mut proj, project_path_str, args)?;
    proj.save()?;
    Ok(resp)
}

// ---------------------------------------------------------------------------
// MCP Tool Schemas (3 EffectCraft bridge tools)
// ---------------------------------------------------------------------------

pub fn effectcraft_tool_schemas() -> Vec<Value> {
    let time_one_of = json!({
        "oneOf": [
            { "type": "number" },
            { "type": "string" }
        ]
    });

    let rich_text_override_schema = json!({
        "type": "object",
        "additionalProperties": {
            "oneOf": [
                { "type": "string" },
                {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "font": { "type": "string" },
                        "style": { "type": "string" },
                        "size": { "type": "number" },
                        "fill": { "oneOf": [{ "type": "string" }, { "type": "array", "items": { "type": "number" } }] },
                        "stroke": { "oneOf": [{ "type": "string" }, { "type": "array", "items": { "type": "number" } }] },
                        "strokeWidth": { "type": "number" },
                        "applyFill": { "type": "boolean" },
                        "applyStroke": { "type": "boolean" },
                        "tracking": { "type": "number" },
                        "justify": { "type": "string" }
                    }
                }
            ]
        },
        "description": "Mapa { \"Camada\": \"Novo Texto\" } ou { \"Camada\": { \"text\": \"...\", \"font\": \"...\", \"size\": 64, \"fill\": \"#FFFFFF\", \"stroke\": \"#000000\", \"strokeWidth\": 2 } }. Ex.: lower_third_modern/title_kinetic_hero usam Title/Subtitle; callout_badge usa Label/Value."
    });

    let property_overrides_schema = json!({
        "type": "array",
        "description": "Lista de overrides de propriedade/keyframe/expressão (executados em lote num único processo). Cada item exige 'layer', 'path' e ao menos 'value' ou 'expression'.",
        "items": {
            "type": "object",
            "properties": {
                "layer": { "type": "string" },
                "path": { "type": "string" },
                "value": { "oneOf": [{ "type": "string" }, { "type": "number" }, { "type": "boolean" }, { "type": "array", "items": { "type": "number" } }] },
                "time": { "type": "number" },
                "expression": { "type": "string" }
            },
            "required": ["layer", "path"]
        }
    });

    let template_values_schema = json!({
        "type": "object",
        "additionalProperties": { "oneOf": [{ "type": "string" }, { "type": "number" }, { "type": "boolean" }, { "type": "array", "items": { "type": "number" } }] },
        "description": "Valores JSON para controles Essential Graphics de templates .ectemplate."
    });

    vec![
        json!({
            "name": "kdenlive_inspect_effectcraft",
            "description": "Inspeciona um projeto EffectCraft (.ecproj/.ecprojx), template (.ectemplate com controles Essential Graphics), template local de assets/motion/ ou template built-in ('builtin:<id>'), listando composições, camadas, propriedades editáveis, saúde do projeto (expr.errors + library.missing) e todos os templates disponíveis.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ecproj_path": { "type": "string", "description": "Caminho do arquivo .ecproj/.ectemplate ou nome do template em assets/motion/." },
                    "template": { "type": "string", "description": "Nome do template em assets/motion/ (ex.: 'lower_third_modern', 'title_kinetic_hero', 'callout_badge' com camadas Label/Value) ou template built-in do EffectCraft ('builtin:lower-third', 'builtin:title-card', 'builtin:vertical-story', etc.)." },
                    "use_demo": { "type": "boolean", "default": false, "description": "Inspeciona o projeto demo embutido no EffectCraft." },
                    "comp": { "type": "string", "description": "Nome ou ID da composição (opcional; padrão: composição ativa)." },
                    "layer": { "type": "string", "description": "Nome, índice ('#1') ou ID da camada para inspecionar sua árvore de propriedades." },
                    "check_health": { "type": "boolean", "default": false, "description": "Quando true, executa expr.errors, library.missing e footage.missing no projeto inspecionado." },
                    "assets_dir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "kdenlive_render_effectcraft",
            "description": "Renderiza headless uma composição EffectCraft (.ecproj, template de assets/motion/, 'builtin:<id>', .ectemplate ou script JSX estilo After Effects) para vídeo com canal alpha (ProRes 4444 RGBA/WebM), sequência PNG, frame PNG de prévia ou contact-sheet multi-instantes (preview_times_s com return_image=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ecproj_path": { "type": "string", "description": "Caminho de um projeto .ecproj/.ectemplate/.jsx." },
                    "template": { "type": "string", "description": "Template de assets/motion/ ('lower_third_modern', 'title_kinetic_hero', 'callout_badge' [Label/Value]) ou built-in ('builtin:lower-third', 'builtin:title-card', etc.)." },
                    "script": { "type": "string", "description": "Código JavaScript estilo After Effects (ExtendScript) para gerar a composição dinamicamente." },
                    "use_demo": { "type": "boolean", "default": false },
                    "comp": { "type": "string", "description": "Nome ou ID da composição a renderizar." },
                    "output_path": { "type": "string", "description": "Caminho do vídeo/PNG de saída (opcional; gera em temp se omitido)." },
                    "text_overrides": rich_text_override_schema.clone(),
                    "property_overrides": property_overrides_schema.clone(),
                    "template_values": template_values_schema.clone(),
                    "width": { "type": "integer", "description": "Largura de referência injetada em globalThis.KDENLIVE_WIDTH (e usada por fit_mode)." },
                    "height": { "type": "integer", "description": "Altura de referência injetada em globalThis.KDENLIVE_HEIGHT (e usada por fit_mode)." },
                    "fps": { "type": "number", "description": "FPS de saída (injetado em globalThis.KDENLIVE_FPS para scripts JSX)." },
                    "start_s": { "type": "number" },
                    "end_s": { "type": "number" },
                    "work_area": { "type": "boolean", "default": false, "description": "Renderiza apenas a work area da composição (--work-area)." },
                    "resolution": { "type": "string", "enum": ["full", "half", "third", "quarter"], "default": "full", "description": "Escala de resolução do render (ex.: 'half'/'quarter' para rascunhos rápidos)." },
                    "quality": { "type": "string", "enum": ["best", "draft"], "default": "best", "description": "Qualidade de renderização ('draft' para iteração rápida)." },
                    "fit_mode": { "type": "string", "enum": ["auto", "scale", "reframe", "none"], "default": "auto", "description": "Ajuste automático da composição quando width/height diferem da comp original." },
                    "transparent": { "type": "boolean", "default": true, "description": "Mantém canal alpha (RGBA). Para h264/hevc/av1 assume false automaticamente se omitido." },
                    "format": {
                        "type": "string",
                        "enum": ["prores", "webm", "h264", "hevc", "av1", "png", "gif"],
                        "description": "Formato de saída (padrão: 'prores' com alpha ou 'h264' opaco; 'png' gera sequência <stem>_00000.png)."
                    },
                    "prores_profile": {
                        "type": "string",
                        "enum": ["proxy", "lt", "standard", "hq", "4444", "4444xq"],
                        "default": "4444",
                        "description": "Perfil ProRes (promovido para '4444' automaticamente quando transparent=true)."
                    },
                    "webm_codec": { "type": "string", "enum": ["vp9", "av1"], "description": "Codec WebM quando format='webm'." },
                    "audio": { "type": "string", "enum": ["auto", "on", "off"], "default": "auto", "description": "Política de faixa de áudio no render (--audio)." },
                    "allow_missing_effects": { "type": "boolean", "default": false, "description": "Permite renderizar mesmo com efeitos ausentes (--allow-missing-effects)." },
                    "force_rerender": { "type": "boolean", "default": false, "description": "Ignora cache prévio e força re-render." },
                    "gpu": { "type": "boolean", "default": true, "description": "Tenta compositor GPU (Vulkan/DX12/Metal) com fallback automático para CPU em falhas de GPU." },
                    "preview_time_s": { "type": "number", "description": "Se informado, renderiza apenas um frame PNG nesse instante em segundos." },
                    "preview_times_s": {
                        "type": "array",
                        "items": { "type": "number" },
                        "maxItems": 16,
                        "description": "Lista de até 16 instantes em segundos para renderizar um contact-sheet PNG (compatível com return_image=true)."
                    },
                    "thumb_width": { "type": "integer", "default": 640, "description": "Largura de cada miniatura ao usar preview_times_s." },
                    "return_image": { "type": "boolean", "default": false, "description": "Quando preview_time_s ou preview_times_s é usado, retorna o PNG inline na resposta MCP." },
                    "assets_dir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "kdenlive_add_motion_graphic",
            "description": "Ponte estilo 'Dynamic Link' entre EffectCraft e Kdenlive: renderiza (com cache determinístico em .motion_cache/) um template de assets/motion/, 'builtin:<id>', projeto .ecproj ou script JSX no FPS/resolução do projeto Kdenlive, insere na timeline (V2+) com alpha-over e grava metadados lossless kdenlive:ec_* no producer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path": { "type": "string", "description": "Caminho do projeto .kdenlive alvo." },
                    "template": { "type": "string", "description": "Template em assets/motion/ ('lower_third_modern', 'title_kinetic_hero', 'callout_badge' [Label/Value]) ou built-in ('builtin:lower-third', 'builtin:title-card', 'builtin:vertical-story', etc.)." },
                    "ecproj_path": { "type": "string", "description": "Caminho de um arquivo .ecproj/.ectemplate/.jsx customizado." },
                    "script": { "type": "string", "description": "Script JS estilo After Effects (recebe globalThis.KDENLIVE_WIDTH, KDENLIVE_HEIGHT e KDENLIVE_FPS automaticamente)." },
                    "use_demo": { "type": "boolean", "default": false },
                    "comp": { "type": "string" },
                    "text_overrides": rich_text_override_schema,
                    "property_overrides": property_overrides_schema,
                    "template_values": template_values_schema,
                    "track": { "type": "string", "default": "V2", "description": "Faixa de vídeo superior onde inserir o motion graphic." },
                    "base_track": { "type": "string", "default": "V1", "description": "Faixa base abaixo do motion graphic." },
                    "position_tc": time_one_of.clone(),
                    "duration": time_one_of,
                    "start_s": { "type": "number" },
                    "end_s": { "type": "number" },
                    "work_area": { "type": "boolean", "default": false },
                    "resolution": { "type": "string", "enum": ["full", "half", "third", "quarter"], "default": "full" },
                    "quality": { "type": "string", "enum": ["best", "draft"], "default": "best" },
                    "fit_mode": { "type": "string", "enum": ["auto", "scale", "reframe", "none"], "default": "auto", "description": "Adapta composição à resolução do projeto ('auto' usa comp.scale na mesma proporção ou comp.settings anchor=4 em proporção diferente)." },
                    "blend_mode": {
                        "type": "string",
                        "enum": ["normal", "screen", "plus", "overlay", "multiply", "lighten", "darken"],
                        "default": "normal",
                        "description": "Modo de composição (padrão 'normal' para alpha-over RGBA nativo)."
                    },
                    "opacity": { "type": "number", "default": 1.0, "minimum": 0.0, "maximum": 1.0 },
                    "clamp_to_video": { "type": "boolean", "default": true },
                    "transparent": { "type": "boolean", "default": true },
                    "format": { "type": "string", "enum": ["prores", "webm", "h264", "hevc", "av1"], "default": "prores" },
                    "prores_profile": { "type": "string", "enum": ["proxy", "lt", "standard", "hq", "4444", "4444xq"], "default": "4444" },
                    "webm_codec": { "type": "string", "enum": ["vp9", "av1"] },
                    "audio": { "type": "string", "enum": ["auto", "on", "off"], "default": "auto" },
                    "allow_missing_effects": { "type": "boolean", "default": false },
                    "force_rerender": { "type": "boolean", "default": false, "description": "Ignora .motion_cache/ e força re-renderização." },
                    "gpu": { "type": "boolean", "default": true },
                    "output_path": { "type": "string", "description": "Caminho opcional do vídeo renderizado (padrão: .<projeto>.motion_cache/<nome>_<hash12>.<ext>)." },
                    "assets_dir": { "type": "string" }
                },
                "required": ["project_path"]
            }
        }),
    ]
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_effectcraft_progress_handles_valid_and_invalid_lines() {
        assert_eq!(parse_effectcraft_progress_line("progress 0 30 0.3 -"), Some((0, 30)));
        assert_eq!(parse_effectcraft_progress_line("progress 16 30 4.5 3.9"), Some((16, 30)));
        assert_eq!(parse_effectcraft_progress_line("progress 30 30 5.7 0.0"), Some((30, 30)));
        assert_eq!(parse_effectcraft_progress_line("progress 5 0 1.0 -"), None);
        assert_eq!(parse_effectcraft_progress_line("render: Lower Third -> out.mov"), None);
    }

    #[test]
    fn sanitize_filename_token_keeps_safe_ascii() {
        assert_eq!(sanitize_filename_token("Lower Third (v2)!"), "Lower_Third__v2");
        assert_eq!(sanitize_filename_token("///"), "motion");
    }

    #[test]
    fn compute_motion_cache_hash_is_deterministic_and_long() {
        let h1 = compute_motion_cache_hash("lower_third|1920x1080|30.0");
        let h2 = compute_motion_cache_hash("lower_third|1920x1080|30.0");
        let h3 = compute_motion_cache_hash("lower_third|1080x1920|30.0");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert_eq!(h1.len(), 32);
        assert!(h1.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn jsx_global_injection_respects_bom_comments_and_use_strict() {
        let raw = "\u{FEFF}// header comment\n/* block\n   comment */\n\"use strict\";\nconst KDENLIVE_WIDTH = 1280;\n";
        let ctx = KdenliveJsxContext {
            width: Some(1920),
            height: Some(1080),
            fps: Some(29.97),
        };
        let (wrapped, after_line, added) = inject_kdenlive_jsx_globals(raw, ctx);
        assert_eq!(after_line, 4);
        assert_eq!(added, 1);
        let lines: Vec<&str> = wrapped.lines().collect();
        assert_eq!(lines[0], "// header comment");
        assert_eq!(lines[3], "\"use strict\";");
        assert!(lines[4].contains("globalThis.KDENLIVE_WIDTH = 1920;"));
        assert!(lines[4].contains("globalThis.KDENLIVE_FPS = 29.970000;"));
        assert_eq!(lines[5], "const KDENLIVE_WIDTH = 1280;");
    }

    #[test]
    fn jsx_global_injection_supports_fps_only() {
        let ctx = KdenliveJsxContext {
            width: None,
            height: None,
            fps: Some(60.0),
        };
        let (wrapped, after_line, added) = inject_kdenlive_jsx_globals("app.project;", ctx);
        assert_eq!(after_line, 0);
        assert_eq!(added, 1);
        assert!(wrapped.contains("globalThis.KDENLIVE_FPS = 60.000000;"));
        assert!(!wrapped.contains("KDENLIVE_WIDTH"));
    }

    #[test]
    fn format_alpha_rules_fix_c3_and_prores_promotion() {
        // h264 with omitted transparent defaults to false
        let (fmt, tr, _, _) = resolve_format_and_alpha(&json!({ "format": "h264" })).unwrap();
        assert_eq!(fmt, "h264");
        assert!(!tr);

        // h264 with explicit transparent: true fails fast
        assert!(resolve_format_and_alpha(&json!({ "format": "h264", "transparent": true })).is_err());
        assert!(resolve_format_and_alpha(&json!({ "format": "hevc", "transparent": true })).is_err());
        assert!(resolve_format_and_alpha(&json!({ "format": "av1", "transparent": true })).is_err());

        // prores with transparent: true promotes standard -> 4444
        let (fmt, tr, prof, promoted) = resolve_format_and_alpha(&json!({
            "format": "prores",
            "prores_profile": "standard",
            "transparent": true
        }))
        .unwrap();
        assert_eq!(fmt, "prores");
        assert!(tr);
        assert_eq!(prof, "4444");
        assert!(promoted);
    }

    #[test]
    fn build_override_commands_validates_and_builds_rich_batch() {
        let mut texts = Map::new();
        texts.insert("Title".to_string(), json!("Hello"));
        texts.insert(
            "Subtitle".to_string(),
            json!({ "text": "World", "size": 48, "fill": "#FFCC00" }),
        );
        let props = vec![
            json!({ "layer": "Title", "path": "transform/opacity", "value": 80 }),
            json!({ "layer": "Title", "path": "transform/opacity", "value": 100, "time": 1.0 }),
            json!({ "layer": "Title", "path": "transform/position", "expression": "wiggle(2,10)" }),
        ];
        let cmds = build_override_commands(Some(&texts), Some(&props)).unwrap();
        assert_eq!(cmds.len(), 5);
        // serde_json::Map uses BTreeMap ordering: "Subtitle" precedes "Title"
        assert_eq!(cmds[0]["command"], "layer.setText");
        assert_eq!(cmds[0]["params"]["layer"], "Subtitle");
        assert_eq!(cmds[0]["params"]["size"], 48);
        assert_eq!(cmds[1]["command"], "layer.setText");
        assert_eq!(cmds[1]["params"]["layer"], "Title");
        assert_eq!(cmds[1]["params"]["text"], "Hello");
        assert_eq!(cmds[2]["command"], "prop.set");
        assert_eq!(cmds[3]["command"], "prop.addKey");
        assert_eq!(cmds[4]["command"], "prop.setExpression");

        // Missing both value and expression must fail validation (Fix M6)
        let bad = vec![json!({ "layer": "Title", "path": "transform/opacity" })];
        assert!(build_override_commands(None, Some(&bad)).is_err());
    }

    #[test]
    fn format_script_error_compensates_injected_line_offset() {
        let user_code = "\"use strict\";\nvar a = 1;\nundefinedFunc();\n";
        let stdout = br#"{"error":{"column":1,"file":"generated.jsx","line":4,"message":"ReferenceError: undefinedFunc is not defined"},"ok":false}"#;
        let err = format_script_error(user_code, 1, 1, stdout, b"", "inline_script");
        assert!(err.message.contains("linha 3:1"));
        assert!(err.message.contains("undefinedFunc is not defined"));
        let hint = err.hint.expect("expected code snippet hint");
        assert!(hint.contains(">    3 | undefinedFunc();"));
    }

    #[test]
    fn clean_effectcraft_leftovers_removes_only_matching_entries() {
        let work = TempWorkDir::new("cleanup_test").unwrap();
        let leftover_file = work.join(".effectcraft-cleanup-12345");
        let leftover_dir = work.join(".effectcraft-cleanup-dir");
        let keep_file = work.join("motion_abc123.mov");
        fs::write(&leftover_file, b"tmp").unwrap();
        fs::create_dir_all(&leftover_dir).unwrap();
        fs::write(leftover_dir.join("inner.tmp"), b"x").unwrap();
        fs::write(&keep_file, b"keep").unwrap();

        clean_effectcraft_leftovers(&work.path);
        assert!(!leftover_file.exists());
        assert!(!leftover_dir.exists());
        assert!(keep_file.is_file());
    }

    #[test]
    fn effectcraft_schemas_are_strict_and_complete() {
        let schemas = effectcraft_tool_schemas();
        assert_eq!(schemas.len(), 3);
        let names: Vec<&str> = schemas.iter().filter_map(|s| s["name"].as_str()).collect();
        assert_eq!(
            names,
            vec![
                "kdenlive_inspect_effectcraft",
                "kdenlive_render_effectcraft",
                "kdenlive_add_motion_graphic"
            ]
        );
        for s in &schemas {
            assert_eq!(s["inputSchema"]["type"], json!("object"));
            let props = s["inputSchema"]["properties"].as_object().unwrap();
            for (k, v) in props {
                let has_type = v.get("type").is_some()
                    || v.get("oneOf").is_some()
                    || v.get("enum").is_some();
                assert!(has_type, "property '{k}' missing type/oneOf/enum in {}", s["name"]);
            }
        }
    }
}
