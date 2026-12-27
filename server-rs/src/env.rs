use crate::error::{AppError, AppResult};
use serde::Serialize;
use serde_json::{json, Value};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Serialize)]
pub struct BinaryInfo {
    pub path: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HwEncoders {
    pub h264_qsv: bool,
    pub hevc_qsv: bool,
    pub av1_qsv: bool,
    pub h264_nvenc: bool,
    pub hevc_nvenc: bool,
    pub av1_nvenc: bool,
    pub h264_amf: bool,
    pub hevc_amf: bool,
    pub av1_amf: bool,
    pub h264_vaapi: bool,
    pub hevc_vaapi: bool,
    pub h264_videotoolbox: bool,
    pub hevc_videotoolbox: bool,
}

impl HwEncoders {
    pub fn none() -> Self {
        Self {
            h264_qsv: false,
            hevc_qsv: false,
            av1_qsv: false,
            h264_nvenc: false,
            hevc_nvenc: false,
            av1_nvenc: false,
            h264_amf: false,
            hevc_amf: false,
            av1_amf: false,
            h264_vaapi: false,
            hevc_vaapi: false,
            h264_videotoolbox: false,
            hevc_videotoolbox: false,
        }
    }

    pub fn recommended_h264(&self, gpu_names: &[String]) -> (&'static str, &'static str) {
        if cfg!(target_os = "macos") && self.h264_videotoolbox {
            return ("h264_videotoolbox", "videotoolbox");
        }

        let gpu_lower = gpu_names.join(" ").to_lowercase();
        let prefer_vt = gpu_lower.contains("apple");
        let prefer_qsv = gpu_lower.contains("intel") || gpu_lower.contains("arc");
        let prefer_nvenc = gpu_lower.contains("nvidia")
            || gpu_lower.contains("geforce")
            || gpu_lower.contains("rtx")
            || gpu_lower.contains("gtx");
        let prefer_amf = gpu_lower.contains("amd") || gpu_lower.contains("radeon");

        if prefer_vt && self.h264_videotoolbox {
            return ("h264_videotoolbox", "videotoolbox");
        }
        // Prefer discrete GPUs (NVIDIA / AMD) over integrated Intel QSV on hybrid laptops
        if prefer_nvenc && self.h264_nvenc {
            return ("h264_nvenc", "nvenc");
        }
        if prefer_amf && self.h264_amf {
            return ("h264_amf", "amf");
        }
        if prefer_qsv && self.h264_qsv {
            return ("h264_qsv", "qsv");
        }
        if cfg!(target_os = "linux") && (prefer_amf || prefer_qsv) && self.h264_vaapi {
            return ("h264_vaapi", "vaapi");
        }

        if self.h264_videotoolbox {
            return ("h264_videotoolbox", "videotoolbox");
        }
        if self.h264_nvenc {
            return ("h264_nvenc", "nvenc");
        }
        if self.h264_amf {
            return ("h264_amf", "amf");
        }
        if self.h264_qsv {
            return ("h264_qsv", "qsv");
        }
        if self.h264_vaapi {
            return ("h264_vaapi", "vaapi");
        }
        ("libx264", "cpu")
    }

    pub fn recommended_hevc(&self, gpu_names: &[String]) -> Option<&'static str> {
        if cfg!(target_os = "macos") && self.hevc_videotoolbox {
            return Some("hevc_videotoolbox");
        }

        let gpu_lower = gpu_names.join(" ").to_lowercase();
        let prefer_vt = gpu_lower.contains("apple");
        let prefer_qsv = gpu_lower.contains("intel") || gpu_lower.contains("arc");
        let prefer_nvenc = gpu_lower.contains("nvidia")
            || gpu_lower.contains("geforce")
            || gpu_lower.contains("rtx")
            || gpu_lower.contains("gtx");
        let prefer_amf = gpu_lower.contains("amd") || gpu_lower.contains("radeon");

        if prefer_vt && self.hevc_videotoolbox {
            return Some("hevc_videotoolbox");
        }
        // Prefer discrete GPUs (NVIDIA / AMD) over integrated Intel QSV on hybrid laptops
        if prefer_nvenc && self.hevc_nvenc {
            return Some("hevc_nvenc");
        }
        if prefer_amf && self.hevc_amf {
            return Some("hevc_amf");
        }
        if prefer_qsv && self.hevc_qsv {
            return Some("hevc_qsv");
        }
        if cfg!(target_os = "linux") && (prefer_amf || prefer_qsv) && self.hevc_vaapi {
            return Some("hevc_vaapi");
        }

        if self.hevc_videotoolbox {
            return Some("hevc_videotoolbox");
        }
        if self.hevc_nvenc {
            return Some("hevc_nvenc");
        }
        if self.hevc_amf {
            return Some("hevc_amf");
        }
        if self.hevc_qsv {
            return Some("hevc_qsv");
        }
        if self.hevc_vaapi {
            return Some("hevc_vaapi");
        }
        None
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvReport {
    pub os: &'static str,
    pub arch: &'static str,
    pub server_engine: &'static str,
    pub kdenlive: BinaryInfo,
    pub melt: BinaryInfo,
    pub ffmpeg: BinaryInfo,
    pub ffprobe: BinaryInfo,
    pub effectcraft_cli: BinaryInfo,
    pub effectcraft_app: BinaryInfo,
    pub gpus: Vec<String>,
    pub hw_encoders_in_ffmpeg: HwEncoders,
    pub recommended_encoder: String,
    pub recommended_backend: String,
    pub ready_for_xml_editing: bool,
    pub ready_for_media_probing: bool,
    pub ready_for_ffmpeg_ops: bool,
    pub ready_for_rendering: bool,
    pub ready_for_effectcraft_motion: bool,
    pub install_hint: Option<String>,
}

fn candidate_kdenlive_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA", "USERPROFILE"] {
        if let Ok(base) = env::var(var) {
            let p = PathBuf::from(base);
            dirs.push(p.join("kdenlive").join("bin"));
            dirs.push(p.join("kdenlive"));
            dirs.push(p.join("Programs").join("kdenlive").join("bin"));
            dirs.push(p.join("Programs").join("kdenlive"));
        }
    }
    if cfg!(windows) {
        dirs.push(PathBuf::from("C:/kdenlive/bin"));
        dirs.push(PathBuf::from("C:/kdenlive"));
        dirs.push(PathBuf::from("D:/kdenlive/bin"));
        dirs.push(PathBuf::from("D:/kdenlive"));
        // Common winget / scoop / choco ffmpeg locations
        if let Ok(local) = env::var("LOCALAPPDATA") {
            let p = PathBuf::from(&local).join("Microsoft").join("WinGet").join("Links");
            dirs.push(p);
        }
        dirs.push(PathBuf::from("C:/ffmpeg/bin"));
        dirs.push(PathBuf::from("C:/ProgramData/chocolatey/bin"));
    } else {
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        if cfg!(target_os = "macos") {
            dirs.push(PathBuf::from("/Applications/kdenlive.app/Contents/MacOS"));
        }
    }
    dirs
}

pub fn find_binary(name: &str) -> Option<PathBuf> {
    let exe_names: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.exe"), name.to_string()]
    } else {
        vec![name.to_string()]
    };

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            for exe in &exe_names {
                let candidate = dir.join(exe);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    for dir in candidate_kdenlive_dirs() {
        if !dir.is_dir() {
            continue;
        }
        for exe in &exe_names {
            let candidate = dir.join(exe);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn candidate_effectcraft_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let prefer_portable = env::var("KDENLIVE_CRAFTSUITE_MODE")
        .ok()
        .or_else(|| env::var("KDENLIVE_CRAFTSUITE_PREFER").ok())
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "portable" | "zip"))
        .unwrap_or(false);
    if cfg!(windows) {
        let mut installed_roots = Vec::new();
        let mut portable_roots = Vec::new();
        if let Ok(custom_port) = env::var("KDENLIVE_CRAFTSUITE_PORTABLE_DIR") {
            let cp = PathBuf::from(custom_port);
            portable_roots.push(cp.join("EffectCraft"));
            portable_roots.push(cp);
        }
        if let Ok(local) = env::var("LOCALAPPDATA") {
            let l = PathBuf::from(&local);
            installed_roots.push(l.join("Programs").join("ArtCraft").join("EffectCraft"));
            portable_roots.push(l.join("ArtCraft-Portable").join("EffectCraft"));
            portable_roots.push(l.join("EffectCraft"));
            portable_roots.push(l.join("ArtCraft").join("EffectCraft"));
        }
        for var in ["ProgramFiles", "ProgramFiles(x86)", "USERPROFILE"] {
            if let Ok(base) = env::var(var) {
                let p = PathBuf::from(base);
                installed_roots.push(p.join("ArtCraft").join("EffectCraft"));
                portable_roots.push(p.join("EffectCraft"));
            }
        }
        portable_roots.push(PathBuf::from("C:/EffectCraft"));

        let ordered: Vec<PathBuf> = if prefer_portable {
            portable_roots.into_iter().chain(installed_roots).collect()
        } else {
            installed_roots.into_iter().chain(portable_roots).collect()
        };
        for r in ordered {
            dirs.push(r.clone());
            if let Ok(rd) = std::fs::read_dir(&r) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        dirs.push(p);
                    }
                }
            }
        }
    } else if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/Applications/EffectCraft.app/Contents/MacOS"));
        if let Ok(home) = env::var("HOME") {
            dirs.push(PathBuf::from(&home).join("Applications/EffectCraft.app/Contents/MacOS"));
            dirs.push(PathBuf::from(&home).join(".local/bin"));
        }
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    } else {
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        if let Ok(home) = env::var("HOME") {
            dirs.push(PathBuf::from(&home).join(".local/bin"));
            dirs.push(PathBuf::from(&home).join(".cargo/bin"));
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            dirs.push(bin_dir.to_path_buf());
        }
    }
    dirs
}

pub fn find_effectcraft_binary(name: &str) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        if name.to_ascii_lowercase().ends_with(".exe") {
            name.to_string()
        } else {
            format!("{name}.exe")
        }
    } else {
        name.to_string()
    };

    let env_key = match name {
        "effectcraft-cli" => Some("EFFECTCRAFT_CLI"),
        "effectcraft" => Some("EFFECTCRAFT_APP"),
        _ => None,
    };
    if let Some(key) = env_key {
        if let Ok(raw) = env::var(key) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_file() {
                    return Some(p);
                }
                if p.is_dir() {
                    let cand = p.join(&exe_name);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    for dir in candidate_effectcraft_dirs() {
        if !dir.is_dir() {
            continue;
        }
        let candidate = dir.join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_sibling_binary(reference: &Path, name: &str) -> Option<PathBuf> {
    let dir = reference.parent()?;
    let exe_names: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.exe"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    for exe in &exe_names {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn path_to_string(p: &Option<PathBuf>) -> Option<String> {
    p.as_ref().map(|x| x.to_string_lossy().replace('\\', "/"))
}

const MAX_CAPTURED_STDERR_BYTES: usize = 512 * 1024;
const MAX_CAPTURED_STDOUT_BYTES: usize = 128 * 1024 * 1024;
const MAX_STDERR_LINE_BYTES: usize = 64 * 1024;

fn append_capped_tail(buf: &mut Vec<u8>, data: &[u8], max_bytes: usize) {
    if max_bytes == 0 {
        return;
    }
    if data.len() >= max_bytes {
        buf.clear();
        buf.extend_from_slice(&data[data.len() - max_bytes..]);
        return;
    }
    buf.extend_from_slice(data);
    if buf.len() > max_bytes.saturating_mul(2) {
        let drop_n = buf.len() - max_bytes;
        buf.drain(..drop_n);
    }
}

fn finalize_capped_tail(buf: &mut Vec<u8>, max_bytes: usize) {
    if buf.len() > max_bytes {
        let drop_n = buf.len() - max_bytes;
        buf.drain(..drop_n);
    }
}

fn kill_process_tree(child: &mut std::process::Child) {
    #[cfg(any(windows, unix))]
    let pid = child.id().to_string();
    #[cfg(windows)]
    {
        use std::process::Stdio;
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        use std::process::Stdio;
        let _ = Command::new("pkill")
            .args(["-KILL", "-P", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

enum CancellableOutcome {
    Completed(std::process::Output),
    TimedOut,
    Cancelled,
    IoError(std::io::Error),
}

fn run_command_cancellable_duration<F>(
    cmd: &mut Command,
    timeout: std::time::Duration,
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
    mut on_stderr_line: Option<F>,
) -> CancellableOutcome
where
    F: FnMut(&str) + Send,
{
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    if cancel_flag
        .map(|f| f.load(Ordering::Relaxed))
        .unwrap_or(false)
    {
        return CancellableOutcome::Cancelled;
    }

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return CancellableOutcome::IoError(e),
    };
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    std::thread::scope(|scope| {
        let out_handle = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = stdout_pipe {
                let mut chunk = [0u8; 8192];
                loop {
                    match r.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => append_capped_tail(&mut buf, &chunk[..n], MAX_CAPTURED_STDOUT_BYTES),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            }
            finalize_capped_tail(&mut buf, MAX_CAPTURED_STDOUT_BYTES);
            buf
        });

        let err_handle = scope.spawn(move || {
            let mut all_bytes = Vec::new();
            if let Some(r) = stderr_pipe {
                let mut reader = std::io::BufReader::new(r);
                let mut chunk = [0u8; 4096];
                let mut line_buf = Vec::new();
                loop {
                    match reader.read(&mut chunk) {
                        Ok(0) => {
                            if !line_buf.is_empty() {
                                if let Some(ref mut cb) = on_stderr_line {
                                    let line = String::from_utf8_lossy(&line_buf);
                                    cb(line.trim_end_matches(&['\r', '\n'][..]));
                                }
                                line_buf.clear();
                            }
                            break;
                        }
                        Ok(n) => {
                            append_capped_tail(&mut all_bytes, &chunk[..n], MAX_CAPTURED_STDERR_BYTES);
                            if on_stderr_line.is_some() {
                                for &b in &chunk[..n] {
                                    if b == b'\n' || b == b'\r' {
                                        if !line_buf.is_empty() {
                                            if let Some(ref mut cb) = on_stderr_line {
                                                let line = String::from_utf8_lossy(&line_buf);
                                                cb(&line);
                                            }
                                            line_buf.clear();
                                        }
                                    } else if line_buf.len() < MAX_STDERR_LINE_BYTES {
                                        line_buf.push(b);
                                    }
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            }
            finalize_capped_tail(&mut all_bytes, MAX_CAPTURED_STDERR_BYTES);
            all_bytes
        });

        let start = Instant::now();
        let wait_res = loop {
            if cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
            {
                kill_process_tree(&mut child);
                break Err(CancellableOutcome::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        kill_process_tree(&mut child);
                        break Err(CancellableOutcome::TimedOut);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(e) => {
                    kill_process_tree(&mut child);
                    break Err(CancellableOutcome::IoError(e));
                }
            }
        };

        // Always join both reader threads after child exit/kill so threads never leak.
        let stdout = out_handle.join().unwrap_or_default();
        let stderr = err_handle.join().unwrap_or_default();

        match wait_res {
            Ok(status) => CancellableOutcome::Completed(std::process::Output {
                status,
                stdout,
                stderr,
            }),
            Err(early) => early,
        }
    })
}

pub fn run_cmd_cancellable<F>(
    cmd: &mut Command,
    timeout_s: u64,
    label: &str,
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
    on_stderr_line: Option<F>,
) -> AppResult<std::process::Output>
where
    F: FnMut(&str) + Send,
{
    let limit = timeout_s.max(1);
    match run_command_cancellable_duration(
        cmd,
        std::time::Duration::from_secs(limit),
        cancel_flag,
        on_stderr_line,
    ) {
        CancellableOutcome::Completed(out) => Ok(out),
        CancellableOutcome::Cancelled => Err(AppError::process(format!(
            "Operação '{label}' cancelada pelo cliente."
        ))),
        CancellableOutcome::TimedOut => Err(AppError::process(format!(
            "Timeout após {limit}s executando {label}."
        ))),
        CancellableOutcome::IoError(e) => Err(AppError::from(e)),
    }
}

pub fn run_output_with_timeout(
    cmd: &mut Command,
    timeout: std::time::Duration,
) -> Option<std::process::Output> {
    match run_command_cancellable_duration(cmd, timeout, None, None::<fn(&str)>) {
        CancellableOutcome::Completed(out) => Some(out),
        CancellableOutcome::TimedOut
        | CancellableOutcome::Cancelled
        | CancellableOutcome::IoError(_) => None,
    }
}

pub fn run_cmd_timeout(
    cmd: &mut Command,
    timeout_s: u64,
    label: &str,
) -> AppResult<std::process::Output> {
    let cancel_flag = crate::current_cancel_flag();
    run_cmd_cancellable(
        cmd,
        timeout_s,
        label,
        cancel_flag.as_deref(),
        None::<fn(&str)>,
    )
}

pub fn default_timeout_s(env_override: &str, fallback_s: u64) -> u64 {
    if !env_override.is_empty() {
        if let Ok(raw) = env::var(env_override) {
            if let Ok(val) = raw.trim().parse::<u64>() {
                if val > 0 {
                    return val;
                }
            }
        }
    }
    if env_override != "KDENLIVE_MCP_TIMEOUT_S" {
        if let Ok(raw) = env::var("KDENLIVE_MCP_TIMEOUT_S") {
            if let Ok(val) = raw.trim().parse::<u64>() {
                if val > 0 {
                    return val;
                }
            }
        }
    }
    fallback_s.max(1)
}

fn run_first_line(bin: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let out = run_output_with_timeout(&mut cmd, std::time::Duration::from_secs(5))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let line = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    Some(line.to_string())
}

fn detect_gpus() -> Vec<String> {
    if cfg!(target_os = "windows") {
        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name",
        ]);
        return match run_output_with_timeout(&mut cmd, std::time::Duration::from_secs(10)) {
            Some(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect(),
            _ => Vec::new(),
        };
    }
    if cfg!(target_os = "linux") {
        let mut cmd = Command::new("lspci");
        return match run_output_with_timeout(&mut cmd, std::time::Duration::from_secs(3)) {
            Some(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| l.contains("VGA") || l.contains("3D") || l.contains("Display"))
                .map(|l| {
                    let trimmed = l.trim();
                    trimmed
                        .split_once(": ")
                        .map(|(_, rest)| rest.trim())
                        .unwrap_or(trimmed)
                        .to_string()
                })
                .filter(|l| !l.is_empty())
                .collect(),
            _ => Vec::new(),
        };
    }
    if cfg!(target_os = "macos") {
        let mut cmd = Command::new("system_profiler");
        cmd.arg("SPDisplaysDataType");
        return match run_output_with_timeout(&mut cmd, std::time::Duration::from_secs(5)) {
            Some(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.trim().strip_prefix("Chipset Model:"))
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .collect(),
            _ => Vec::new(),
        };
    }
    Vec::new()
}

fn detect_hw_encoders(ffmpeg: Option<&Path>) -> HwEncoders {
    let Some(ff) = ffmpeg else {
        return HwEncoders::none();
    };
    let mut cmd = Command::new(ff);
    cmd.args(["-hide_banner", "-encoders"]);
    let Some(o) = run_output_with_timeout(&mut cmd, std::time::Duration::from_secs(10)) else {
        return HwEncoders::none();
    };
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let has = |needle: &str| text.contains(needle);
    HwEncoders {
        h264_qsv: has("h264_qsv"),
        hevc_qsv: has("hevc_qsv"),
        av1_qsv: has("av1_qsv"),
        h264_nvenc: has("h264_nvenc"),
        hevc_nvenc: has("hevc_nvenc"),
        av1_nvenc: has("av1_nvenc"),
        h264_amf: has("h264_amf"),
        hevc_amf: has("hevc_amf"),
        av1_amf: has("av1_amf"),
        h264_vaapi: has("h264_vaapi"),
        hevc_vaapi: has("hevc_vaapi"),
        h264_videotoolbox: has("h264_videotoolbox"),
        hevc_videotoolbox: has("hevc_videotoolbox"),
    }
}

static ENV_CACHE: OnceLock<Mutex<Option<EnvReport>>> = OnceLock::new();

pub fn detect_environment() -> EnvReport {
    detect_environment_cached(false)
}

pub fn detect_environment_cached(refresh: bool) -> EnvReport {
    let lock = ENV_CACHE.get_or_init(|| Mutex::new(None));
    if !refresh {
        if let Ok(guard) = lock.lock() {
            if let Some(ref cached) = *guard {
                return cached.clone();
            }
        }
    }
    let fresh = detect_environment_uncached();
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(fresh.clone());
    }
    fresh
}

fn detect_environment_uncached() -> EnvReport {
    let kdenlive = find_binary("kdenlive");
    let melt = find_binary("melt");
    let ffmpeg = find_binary("ffmpeg");
    let ffprobe = find_binary("ffprobe");
    let effectcraft_cli = find_effectcraft_binary("effectcraft-cli");
    let effectcraft_app = find_effectcraft_binary("effectcraft");

    let gpus = detect_gpus();
    let hw_probe_ffmpeg = melt
        .as_deref()
        .and_then(|m| find_sibling_binary(m, "ffmpeg"))
        .or_else(|| ffmpeg.clone());
    let hw = detect_hw_encoders(hw_probe_ffmpeg.as_deref());
    let (rec_enc, rec_backend) = hw.recommended_h264(&gpus);

    let k_info = BinaryInfo {
        path: path_to_string(&kdenlive),
        version: kdenlive.as_deref().and_then(|p| run_first_line(p, &["--version"])),
    };
    let m_info = BinaryInfo {
        path: path_to_string(&melt),
        version: melt.as_deref().and_then(|p| run_first_line(p, &["-version"])),
    };
    let f_info = BinaryInfo {
        path: path_to_string(&ffmpeg),
        version: ffmpeg.as_deref().and_then(|p| run_first_line(p, &["-version"])),
    };
    let p_info = BinaryInfo {
        path: path_to_string(&ffprobe),
        version: ffprobe.as_deref().and_then(|p| run_first_line(p, &["-version"])),
    };
    let ec_cli_info = BinaryInfo {
        path: path_to_string(&effectcraft_cli),
        version: effectcraft_cli.as_deref().and_then(|p| run_first_line(p, &["--version"])),
    };
    // Do NOT invoke effectcraft GUI binary with `--version` (WINDOWS_GUI subsystem);
    // reuse version from sibling effectcraft-cli when located in the same folder.
    let ec_app_version = match (&effectcraft_app, &effectcraft_cli) {
        (Some(app_p), Some(cli_p)) => match (app_p.parent(), cli_p.parent()) {
            (Some(a), Some(b)) => {
                let ca = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
                let cb = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
                #[cfg(windows)]
                let same_dir = ca.to_string_lossy().eq_ignore_ascii_case(&cb.to_string_lossy());
                #[cfg(not(windows))]
                let same_dir = ca == cb;
                if same_dir {
                    ec_cli_info.version.clone()
                } else {
                    None
                }
            }
            _ => None,
        },
        _ => None,
    };
    let ec_app_info = BinaryInfo {
        path: path_to_string(&effectcraft_app),
        version: ec_app_version,
    };

    let all_present = kdenlive.is_some() && melt.is_some() && ffmpeg.is_some() && ffprobe.is_some();
    EnvReport {
        os: env::consts::OS,
        arch: env::consts::ARCH,
        server_engine: "rust-native",
        kdenlive: k_info,
        melt: m_info,
        ffmpeg: f_info,
        ffprobe: p_info,
        effectcraft_cli: ec_cli_info,
        effectcraft_app: ec_app_info,
        gpus,
        hw_encoders_in_ffmpeg: hw,
        recommended_encoder: rec_enc.to_string(),
        recommended_backend: rec_backend.to_string(),
        ready_for_xml_editing: true,
        ready_for_media_probing: ffprobe.is_some(),
        ready_for_ffmpeg_ops: ffmpeg.is_some(),
        ready_for_rendering: melt.is_some(),
        ready_for_effectcraft_motion: effectcraft_cli.is_some(),
        install_hint: if all_present {
            None
        } else if cfg!(target_os = "windows") {
            Some("No Windows, instale com: winget install KDE.Kdenlive (inclui melt.exe, ffmpeg.exe e ffprobe.exe na pasta bin/).".to_string())
        } else if cfg!(target_os = "macos") {
            Some("No macOS, instale com: brew install --cask kdenlive ffmpeg (ou instale o pacote Kdenlive que inclui melt).".to_string())
        } else if cfg!(target_os = "linux") {
            Some("No Linux, instale com: flatpak install flathub org.kde.kdenlive ou sudo apt install kdenlive melt ffmpeg.".to_string())
        } else {
            Some("Instale Kdenlive, melt, ffmpeg e ffprobe e garanta que estejam no PATH.".to_string())
        },
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ProjectPreset {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub colorspace: u32,
    pub description: &'static str,
}

pub const PROJECT_PRESETS: &[ProjectPreset] = &[
    ProjectPreset { name: "youtube_1080p30", width: 1920, height: 1080, fps_num: 30, fps_den: 1, colorspace: 709, description: "Full HD 1080p 30fps (YouTube)" },
    ProjectPreset { name: "youtube_1080p60", width: 1920, height: 1080, fps_num: 60, fps_den: 1, colorspace: 709, description: "Full HD 1080p 60fps (Gameplay/YouTube)" },
    ProjectPreset { name: "youtube_4k30", width: 3840, height: 2160, fps_num: 30, fps_den: 1, colorspace: 709, description: "4K UHD 2160p 30fps" },
    ProjectPreset { name: "youtube_4k60", width: 3840, height: 2160, fps_num: 60, fps_den: 1, colorspace: 709, description: "4K UHD 2160p 60fps" },
    ProjectPreset { name: "reels_1080x1920_30", width: 1080, height: 1920, fps_num: 30, fps_den: 1, colorspace: 709, description: "Vertical 9:16 30fps (Shorts/Reels/TikTok)" },
    ProjectPreset { name: "reels_1080x1920_60", width: 1080, height: 1920, fps_num: 60, fps_den: 1, colorspace: 709, description: "Vertical 9:16 60fps (Shorts/Reels/TikTok)" },
    ProjectPreset { name: "square_1080", width: 1080, height: 1080, fps_num: 30, fps_den: 1, colorspace: 709, description: "Quadrado 1:1 30fps (Feed)" },
    ProjectPreset { name: "cinema_1080p24", width: 1920, height: 1080, fps_num: 24, fps_den: 1, colorspace: 709, description: "Cinema 1080p 24fps" },
];

pub fn find_project_preset(name: &str) -> Option<&'static ProjectPreset> {
    let lower = name.trim().to_lowercase();
    PROJECT_PRESETS.iter().find(|p| p.name == lower)
}

#[derive(Debug, Clone, Copy)]
pub struct ExportPreset {
    pub name: &'static str,
    pub container: &'static str,
    pub vcodec_cpu: &'static str,
    pub acodec: &'static str,
    pub crf: i32,
    pub preset: &'static str,
    pub audio_bitrate: &'static str,
    pub description: &'static str,
}

pub const EXPORT_PRESETS: &[ExportPreset] = &[
    ExportPreset { name: "youtube_1080p", container: "mp4", vcodec_cpu: "libx264", acodec: "aac", crf: 20, preset: "medium", audio_bitrate: "192k", description: "Equilíbrio ideal qualidade/tamanho para YouTube/Web (H.264 + AAC)" },
    ExportPreset { name: "youtube_4k", container: "mp4", vcodec_cpu: "libx264", acodec: "aac", crf: 18, preset: "medium", audio_bitrate: "256k", description: "Alta qualidade para 4K UHD" },
    ExportPreset { name: "reels_vertical", container: "mp4", vcodec_cpu: "libx264", acodec: "aac", crf: 20, preset: "fast", audio_bitrate: "192k", description: "Otimizado para Shorts/Reels/TikTok" },
    ExportPreset { name: "fast_preview", container: "mp4", vcodec_cpu: "libx264", acodec: "aac", crf: 28, preset: "ultrafast", audio_bitrate: "128k", description: "Renderização ultra-rápida para revisão" },
    ExportPreset { name: "high_quality", container: "mkv", vcodec_cpu: "libx264", acodec: "flac", crf: 15, preset: "slow", audio_bitrate: "320k", description: "Arquivo mestre com áudio sem perdas" },
    ExportPreset { name: "hevc_compact", container: "mp4", vcodec_cpu: "libx265", acodec: "aac", crf: 24, preset: "medium", audio_bitrate: "160k", description: "Arquivo bem menor em H.265/HEVC" },
    ExportPreset { name: "webm_vp9", container: "webm", vcodec_cpu: "libvpx-vp9", acodec: "libopus", crf: 30, preset: "good", audio_bitrate: "128k", description: "WebM moderno (VP9 + Opus)" },
];

pub fn find_export_preset(name: &str) -> Option<&'static ExportPreset> {
    let lower = name.trim().to_lowercase();
    EXPORT_PRESETS.iter().find(|p| p.name == lower)
}

pub fn list_presets_json() -> Value {
    let proj: Vec<Value> = PROJECT_PRESETS
        .iter()
        .map(|p| json!({
            "name": p.name,
            "width": p.width,
            "height": p.height,
            "fps": format!("{}/{}", p.fps_num, p.fps_den),
            "colorspace": p.colorspace,
            "description": p.description,
        }))
        .collect();
    let exp: Vec<Value> = EXPORT_PRESETS
        .iter()
        .map(|p| json!({
            "name": p.name,
            "container": p.container,
            "vcodec_cpu": p.vcodec_cpu,
            "acodec": p.acodec,
            "crf": p.crf,
            "preset": p.preset,
            "audio_bitrate": p.audio_bitrate,
            "description": p.description,
        }))
        .collect();
    json!({
        "project_presets": proj,
        "export_presets": exp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommended_h264_selects_intel_qsv() {
        let mut hw = HwEncoders::none();
        hw.h264_qsv = true;
        hw.h264_nvenc = true;
        let gpus = vec!["Intel(R) Arc(TM) A770 Graphics".to_string()];
        assert_eq!(hw.recommended_h264(&gpus), ("h264_qsv", "qsv"));
    }

    #[test]
    fn recommended_h264_selects_nvidia_nvenc() {
        let mut hw = HwEncoders::none();
        hw.h264_qsv = true;
        hw.h264_nvenc = true;
        let gpus = vec!["NVIDIA GeForce RTX 4070".to_string()];
        assert_eq!(hw.recommended_h264(&gpus), ("h264_nvenc", "nvenc"));
    }

    #[test]
    fn recommended_h264_selects_amd_amf() {
        let mut hw = HwEncoders::none();
        hw.h264_amf = true;
        hw.h264_qsv = true;
        let gpus = vec!["AMD Radeon RX 7800 XT".to_string()];
        assert_eq!(hw.recommended_h264(&gpus), ("h264_amf", "amf"));
    }

    #[test]
    fn recommended_h264_selects_linux_vaapi() {
        let mut hw = HwEncoders::none();
        hw.h264_vaapi = true;
        let gpus = vec!["Intel Corporation AlderLake-S GT1".to_string()];
        assert_eq!(hw.recommended_h264(&gpus), ("h264_vaapi", "vaapi"));
    }

    #[test]
    fn recommended_h264_selects_macos_videotoolbox() {
        let mut hw = HwEncoders::none();
        hw.h264_videotoolbox = true;
        hw.h264_qsv = true;
        let gpus = vec!["Apple M3 Pro".to_string()];
        assert_eq!(hw.recommended_h264(&gpus), ("h264_videotoolbox", "videotoolbox"));
    }

    #[test]
    fn recommended_h264_falls_back_to_cpu() {
        let hw = HwEncoders::none();
        let gpus = vec!["Generic Display Adapter".to_string()];
        assert_eq!(hw.recommended_h264(&gpus), ("libx264", "cpu"));
    }

    #[test]
    fn recommended_h264_prefers_discrete_nvenc_over_integrated_qsv() {
        let mut hw = HwEncoders::none();
        hw.h264_qsv = true;
        hw.h264_nvenc = true;
        let gpus = vec![
            "Intel(R) UHD Graphics".to_string(),
            "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
        ];
        assert_eq!(hw.recommended_h264(&gpus), ("h264_nvenc", "nvenc"));
    }

    #[test]
    fn default_timeout_uses_fallback_when_unset() {
        assert_eq!(default_timeout_s("KDENLIVE_MCP_NONEXISTENT_TEST_VAR", 180), 180);
    }

    #[test]
    fn run_cmd_cancellable_aborts_immediately_when_flag_already_set() {
        use std::sync::atomic::AtomicBool;

        let flag = AtomicBool::new(true);
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "echo should_not_run"]);
            c
        } else {
            let mut c = Command::new("echo");
            c.arg("should_not_run");
            c
        };
        let err = run_cmd_cancellable(
            &mut cmd,
            10,
            "test_cancel",
            Some(&flag),
            None::<fn(&str)>,
        )
        .expect_err("pre-cancelled command must return error");
        assert!(
            err.message.contains("cancelada"),
            "unexpected error message: {}",
            err.message
        );
    }

    #[test]
    fn run_cmd_cancellable_streams_stderr_lines_with_cr_and_lf() {
        let mut lines: Vec<String> = Vec::new();
        let tmp_file = if cfg!(windows) {
            let p = std::env::temp_dir().join(format!(
                "kdenlive_stderr_stream_{}.txt",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::write(&p, b"step1\rstep2\nstep3").expect("write temp stderr fixture");
            Some(p)
        } else {
            None
        };
        let mut cmd = if let Some(ref p) = tmp_file {
            let mut c = Command::new("cmd");
            c.args(["/C", "type"]).arg(p).arg("1>&2");
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", "printf 'step1\\rstep2\\nstep3' >&2"]);
            c
        };
        let res = run_cmd_cancellable(
            &mut cmd,
            30,
            "test_stderr_stream",
            None,
            Some(|line: &str| {
                lines.push(line.to_string());
            }),
        );
        if let Some(p) = tmp_file {
            let _ = std::fs::remove_file(p);
        }
        let out = res.expect("stderr stream command should succeed");
        assert!(out.status.success());
        assert!(lines.iter().any(|l| l.contains("step1")), "missing step1 in {lines:?}");
        assert!(lines.iter().any(|l| l.contains("step2")), "missing step2 in {lines:?}");
        assert!(lines.iter().any(|l| l.contains("step3")), "missing step3 in {lines:?}");
    }

    #[test]
    fn recommended_hevc_respects_vendor_and_prefers_discrete_gpu() {
        let mut hw = HwEncoders::none();
        hw.hevc_qsv = true;
        hw.hevc_nvenc = true;
        hw.hevc_amf = true;

        let hybrid_nv = vec![
            "Intel(R) UHD Graphics".to_string(),
            "NVIDIA GeForce RTX 4060".to_string(),
        ];
        assert_eq!(hw.recommended_hevc(&hybrid_nv), Some("hevc_nvenc"));

        let amd = vec!["AMD Radeon RX 7800 XT".to_string()];
        assert_eq!(hw.recommended_hevc(&amd), Some("hevc_amf"));

        let intel = vec!["Intel(R) Arc(TM) A770 Graphics".to_string()];
        assert_eq!(hw.recommended_hevc(&intel), Some("hevc_qsv"));

        let empty_hw = HwEncoders::none();
        assert_eq!(empty_hw.recommended_hevc(&hybrid_nv), None);
    }

    #[test]
    fn append_capped_tail_retains_latest_bytes() {
        let mut buf = Vec::new();
        for i in 0u8..20 {
            append_capped_tail(&mut buf, &[i; 10], 32);
        }
        finalize_capped_tail(&mut buf, 32);
        assert_eq!(buf.len(), 32);
        assert_eq!(&buf[22..32], &[19u8; 10]);
    }
}
