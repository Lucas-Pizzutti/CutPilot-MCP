use serde::Serialize;
use serde_json::{json, Value};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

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
        }
    }

    pub fn recommended_h264(&self, gpu_names: &[String]) -> (&'static str, &'static str) {
        let gpu_lower = gpu_names.join(" ").to_lowercase();
        let prefer_qsv = gpu_lower.contains("intel") || gpu_lower.contains("arc");
        let prefer_nvenc = gpu_lower.contains("nvidia") || gpu_lower.contains("geforce") || gpu_lower.contains("rtx") || gpu_lower.contains("gtx");
        let prefer_amf = gpu_lower.contains("amd") || gpu_lower.contains("radeon");

        if prefer_qsv && self.h264_qsv {
            return ("h264_qsv", "qsv");
        }
        if prefer_nvenc && self.h264_nvenc {
            return ("h264_nvenc", "nvenc");
        }
        if prefer_amf && self.h264_amf {
            return ("h264_amf", "amf");
        }
        if self.h264_qsv {
            return ("h264_qsv", "qsv");
        }
        if self.h264_nvenc {
            return ("h264_nvenc", "nvenc");
        }
        if self.h264_amf {
            return ("h264_amf", "amf");
        }
        ("libx264", "cpu")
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
    pub gpus: Vec<String>,
    pub hw_encoders_in_ffmpeg: HwEncoders,
    pub recommended_encoder: String,
    pub recommended_backend: String,
    pub ready_for_xml_editing: bool,
    pub ready_for_media_probing: bool,
    pub ready_for_ffmpeg_ops: bool,
    pub ready_for_rendering: bool,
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

fn path_to_string(p: &Option<PathBuf>) -> Option<String> {
    p.as_ref().map(|x| x.to_string_lossy().replace('\\', "/"))
}

fn run_first_line(bin: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().ok()?;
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
    if !cfg!(windows) {
        return Vec::new();
    }
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name",
        ])
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
        _ => Vec::new(),
    }
}

fn detect_hw_encoders(ffmpeg: Option<&Path>) -> HwEncoders {
    let Some(ff) = ffmpeg else {
        return HwEncoders::none();
    };
    let out = Command::new(ff)
        .args(["-hide_banner", "-encoders"])
        .output();
    let Ok(o) = out else {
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
    }
}

pub fn detect_environment() -> EnvReport {
    let kdenlive = find_binary("kdenlive");
    let melt = find_binary("melt");
    let ffmpeg = find_binary("ffmpeg");
    let ffprobe = find_binary("ffprobe");

    let gpus = detect_gpus();
    let hw = detect_hw_encoders(ffmpeg.as_deref());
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

    let all_present = kdenlive.is_some() && melt.is_some() && ffmpeg.is_some() && ffprobe.is_some();
    EnvReport {
        os: env::consts::OS,
        arch: env::consts::ARCH,
        server_engine: "rust-native",
        kdenlive: k_info,
        melt: m_info,
        ffmpeg: f_info,
        ffprobe: p_info,
        gpus,
        hw_encoders_in_ffmpeg: hw,
        recommended_encoder: rec_enc.to_string(),
        recommended_backend: rec_backend.to_string(),
        ready_for_xml_editing: true,
        ready_for_media_probing: ffprobe.is_some(),
        ready_for_ffmpeg_ops: ffmpeg.is_some(),
        ready_for_rendering: melt.is_some(),
        install_hint: if all_present {
            None
        } else {
            Some("No Windows, instale com: winget install KDE.Kdenlive (inclui melt.exe, ffmpeg.exe e ffprobe.exe na pasta bin/).".to_string())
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
