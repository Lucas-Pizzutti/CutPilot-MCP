use crate::{
    effectcraft::compute_motion_cache_hash,
    env::{default_timeout_s, find_binary, run_cmd_timeout},
    error::{AppError, AppResult},
    mlt::{norm_path, serialize_xml, MltProject},
    timecode::{parse_time_value, seconds_to_frames},
    tools::*,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

pub type ProjectOpFn = fn(&mut MltProject, &Value) -> AppResult<Value>;
const NAMES: [&str; 9] = [
    "kdenlive_check_craft_suite",
    "kdenlive_create_thumbnail",
    "kdenlive_soundcraft_roundtrip",
    "kdenlive_render_vector_asset",
    "kdenlive_add_2d_animation",
    "kdenlive_develop_photo_sequence",
    "kdenlive_import_deck_as_video",
    "kdenlive_apply_film_emulation",
    "kdenlive_import_design_overlay",
];
pub fn project_op(name: &str) -> Option<ProjectOpFn> {
    match NAMES.iter().position(|s| *s == name)? {
        4 => Some(animation),
        6 => Some(deck),
        _ => None,
    }
}
pub fn dispatch(name: &str, args: &Value) -> Option<AppResult<Value>> {
    Some(match NAMES.iter().position(|s| *s == name)? {
        0 => Ok(inventory_with_mode(
            opt_bool(args, "refresh", false),
            parse_install_mode(args),
        )),
        1 => thumbnail(args),
        2 => audio(args),
        3 => vector(args),
        5 => photos(args),
        7 => render_to_project(film, args),
        8 => render_to_project(overlay, args),
        _ => return None,
    })
}
pub fn tool_annotation_flags(name: &str) -> Option<(bool, bool, bool, bool)> {
    NAMES
        .contains(&name)
        .then_some((name == NAMES[0], name != NAMES[0], name == NAMES[0], false))
}

// Compact definitions keep the two registries consistent, including nested list types.
pub(crate) fn schema(name: &str, desc: &str, required: &str, fields: &str) -> Value {
    let mut props = serde_json::Map::new();
    for token in fields.split_whitespace().chain(required.split_whitespace()) {
        let (k, t) = token.split_once(':').unwrap_or((token, "string"));
        props.entry(k).or_insert_with(||match t{
 "tc"=>json!({"oneOf":[{"type":"string"},{"type":"number","minimum":0}]}),
 "strings"|"objects"|"numbers"=>json!({"type":"array","items":{"type":t.trim_end_matches('s')}}),
 "points"=>json!({"type":"array","items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}}),
 _ if t.contains('|')=>json!({"type":"string","enum":t.split('|').collect::<Vec<_>>()}),
 _=>json!({"type":t})
 });
    }
    json!({"name":name,"description":desc,"inputSchema":{"type":"object","required":required.split_whitespace().collect::<Vec<_>>(),"properties":props}})
}
pub fn tool_schemas() -> Vec<Value> {
    vec![
schema(NAMES[0],"Detecta aplicativos ArtCraft (instalados via MSI e portáteis), versões, gateway craft-ai-mcp e recursos disponíveis. Use refresh para atualizar ou install_mode para escolher entre instalado e portátil.","","refresh:boolean install_mode:auto|installed|portable"),
schema(NAMES[1],"Cria capa de imagem ou quadro do projeto em time_tc. Aceita PSD transparente e texto.","output_path","project_path time_tc:tc source_image_path template_psd title subtitle text_overrides:object width:integer height:integer format:png|webp fallback_ffmpeg:boolean return_image:boolean install_mode:auto|installed|portable"),
schema(NAMES[2],"Masteriza mídia ou faixas A1/A2 em WAV 48 kHz com SoundCraft e permite reimportar o resultado.","","project_path media_path output_path tracks:strings session_path commands:objects target_lufs:number normalize:boolean import_to_project:boolean output_track install_mode:auto|installed|portable"),
schema(NAMES[3],"Rasteriza vetor para sobreposição RGBA ou máscara luma, ou exporta SVG.","vector_path output_path","project_path width:integer height:integer output_mode:rgba_png|luma_pgm|svg add_to_track position_tc:tc duration_s:number return_image:boolean install_mode:auto|installed|portable"),
schema(NAMES[4],"Renderiza animação AniCraft com transparência e cache, por padrão em V2.","project_path anicraft_path","track position_tc:tc scale:number fps:number format:prores|webp|apng|png_seq from_frame:integer to_frame:integer install_mode:auto|installed|portable"),
schema(NAMES[5],"Revela fotos ordenadas com LightCraft. Use fps para timelapse ou slide_duration_s para apresentação.","output_dir","input_dir photo_paths:strings preset_path settings:object format:png|jpg fps:number slide_duration_s:number transition_s:number project_path track install_mode:auto|installed|portable"),
schema(NAMES[6],"Exporta slides do DeckCraft e monta capítulos com dissoluções na timeline.","project_path deck_path","slide_duration_s:number transition_s:number track add_markers:boolean install_mode:auto|installed|portable"),
schema(NAMES[7],"Exporta filmcraft_path (.fcproj) ou usa media_path como fallback. Aplica halation e grain (0..1) com FFmpeg e reimporta.","project_path","filmcraft_path media_path grain:number halation:number track position_tc:tc dry_run:boolean install_mode:auto|installed|portable"),
schema(NAMES[8],"Exporta página DesignCraft ou artboard FigCraft como PNG RGBA em V2+.","project_path design_path","app:auto|designcraft|figcraft artboard page:integer track position_tc:tc duration_s:number dry_run:boolean install_mode:auto|installed|portable")
]
}

const APPS: [&str; 14] = [
    "EffectCraft",
    "SoundCraft",
    "PhotoCraft",
    "VectorCraft",
    "LightCraft",
    "AniCraft",
    "DeckCraft",
    "DesignCraft",
    "FigCraft",
    "MaterialCraft",
    "TextureCraft",
    "FilmCraft",
    "craft-ai-mcp",
    "ArtCraft Launcher",
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallMode {
    Auto,
    Installed,
    Portable,
}

impl InstallMode {
    fn from_str_opt(raw: Option<&str>) -> Self {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("installed" | "msi" | "system") => Self::Installed,
            Some("portable" | "zip") => Self::Portable,
            _ => Self::Auto,
        }
    }
    fn from_env() -> Self {
        let env_raw = std::env::var("KDENLIVE_CRAFTSUITE_MODE")
            .ok()
            .or_else(|| std::env::var("KDENLIVE_CRAFTSUITE_PREFER").ok());
        Self::from_str_opt(env_raw.as_deref())
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Installed => "installed",
            Self::Portable => "portable",
        }
    }
}

fn parse_install_mode(args: &Value) -> InstallMode {
    match opt_str(args, "install_mode") {
        Some(raw) => InstallMode::from_str_opt(Some(raw)),
        None => InstallMode::from_env(),
    }
}

#[derive(Clone, Debug, Default)]
struct LocatedVariants {
    env_path: Option<PathBuf>,
    installed_path: Option<PathBuf>,
    portable_path: Option<PathBuf>,
    path_bin: Option<PathBuf>,
}

impl LocatedVariants {
    fn select(&self, mode: InstallMode) -> (Option<PathBuf>, Option<&'static str>) {
        if let Some(p) = &self.env_path {
            return (Some(p.clone()), Some("env"));
        }
        match mode {
            InstallMode::Portable => {
                if let Some(p) = &self.portable_path {
                    (Some(p.clone()), Some("portable"))
                } else if let Some(p) = &self.installed_path {
                    (Some(p.clone()), Some("installed"))
                } else if let Some(p) = &self.path_bin {
                    (Some(p.clone()), Some("path"))
                } else {
                    (None, None)
                }
            }
            InstallMode::Auto | InstallMode::Installed => {
                if let Some(p) = &self.installed_path {
                    (Some(p.clone()), Some("installed"))
                } else if let Some(p) = &self.portable_path {
                    (Some(p.clone()), Some("portable"))
                } else if let Some(p) = &self.path_bin {
                    (Some(p.clone()), Some("path"))
                } else {
                    (None, None)
                }
            }
        }
    }
}

fn find_in_dirs(dirs: &[PathBuf], names: &[String], descend_one: bool) -> Option<PathBuf> {
    for d in dirs {
        for n in names {
            let p = d.join(format!("{n}{}", std::env::consts::EXE_SUFFIX));
            if p.is_file() {
                return Some(p);
            }
        }
        if descend_one {
            if let Ok(rd) = fs::read_dir(d) {
                for entry in rd.flatten() {
                    let sub = entry.path();
                    if sub.is_dir() {
                        for n in names {
                            let p = sub.join(format!("{n}{}", std::env::consts::EXE_SUFFIX));
                            if p.is_file() {
                                return Some(p);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn locate_variants(app: &str, cli: bool) -> LocatedVariants {
    let mut out = LocatedVariants::default();
    let slug = app.to_lowercase().replace(' ', "-");
    let env_key = slug.replace('-', "_").to_uppercase();
    let env_candidates = if app == APPS[12] {
        vec!["CRAFT_AI_MCP".to_string(), "CRAFT_GATEWAY_CLI".to_string()]
    } else {
        vec![format!("{env_key}_{}", if cli { "CLI" } else { "GUI" })]
    };
    for key in env_candidates {
        if let Some(p) = std::env::var_os(&key)
            .map(PathBuf::from)
            .filter(|p| p.is_file())
        {
            out.env_path = Some(p);
            break;
        }
    }

    let names = if cli && app != APPS[12] {
        vec![format!("{slug}-cli")]
    } else {
        vec![slug.clone(), app.into()]
    };

    let mut installed_dirs = vec![];
    let mut portable_dirs = vec![];
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        if app == APPS[12] || app == APPS[13] {
            installed_dirs.push(local.join("Programs/ArtCraft/Launcher"));
            installed_dirs.push(local.join("Programs/ArtCraft"));
            portable_dirs.push(local.join("ArtCraft-Portable/Launcher"));
            portable_dirs.push(local.join("ArtCraft-Portable"));
        } else {
            installed_dirs.push(local.join("Programs/ArtCraft").join(app));
            portable_dirs.push(local.join("ArtCraft-Portable").join(app));
            portable_dirs.push(local.join(app));
        }
    }
    if let Some(custom_port) = std::env::var_os("KDENLIVE_CRAFTSUITE_PORTABLE_DIR").map(PathBuf::from) {
        portable_dirs.insert(0, custom_port.join(app));
        portable_dirs.insert(1, custom_port);
    }
    if cfg!(windows) {
        if app == APPS[12] || app == APPS[13] {
            installed_dirs.push(PathBuf::from("C:/Program Files/ArtCraft/Launcher"));
            installed_dirs.push(PathBuf::from("C:/Program Files/ArtCraft"));
        } else {
            installed_dirs.push(PathBuf::from("C:/Program Files/ArtCraft").join(app));
        }
    }
    installed_dirs.push(PathBuf::from(format!(
        "/Applications/{app}.app/Contents/MacOS"
    )));
    installed_dirs.push(PathBuf::from("/Applications"));
    installed_dirs.push("/usr/local/bin".into());

    let mut path_dirs = vec![];
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    {
        path_dirs.extend([home.join(".local/bin"), home.join(".cargo/bin")]);
    }
    path_dirs.extend(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute()),
    );

    out.installed_path = find_in_dirs(&installed_dirs, &names, false);
    out.portable_path = find_in_dirs(&portable_dirs, &names, true);
    out.path_bin = find_in_dirs(&path_dirs, &names, false);
    if cli && app == "EffectCraft" && out.installed_path.is_none() && out.portable_path.is_none() {
        if let Ok(p) = crate::effectcraft::require_effectcraft_cli() {
            out.path_bin = Some(p);
        }
    }
    out
}

#[allow(dead_code)]
fn locate(app: &str, cli: bool) -> Option<PathBuf> {
    locate_variants(app, cli).select(InstallMode::from_env()).0
}
fn missing(app: &str) -> AppError {
    AppError::missing_tool(format!("CLI de {app} ausente")).with_hint(format!(
        "Instale o MSI em https://getartcraft.com, extraia o portátil em %LOCALAPPDATA%/ArtCraft-Portable/{app} ou configure {}_CLI.",
        app.to_uppercase()
    ))
}
fn cli_with_mode(app: &str, mode: InstallMode) -> AppResult<Command> {
    let (path, _) = locate_variants(app, true).select(mode);
    Ok(Command::new(path.ok_or_else(|| missing(app))?))
}
#[cfg(test)]
fn cli(app: &str) -> AppResult<Command> {
    cli_with_mode(app, InstallMode::from_env())
}
fn inventory(refresh: bool) -> Value {
    inventory_with_mode(refresh, InstallMode::from_env())
}
fn inventory_with_mode(refresh: bool, mode: InstallMode) -> Value {
    static CACHE: Mutex<Option<(InstallMode, Value)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !refresh {
        if let Some((cached_mode, v)) = cache.as_ref() {
            if *cached_mode == mode {
                return v.clone();
            }
        }
    }
    let apps: Vec<_> = APPS
        .iter()
        .map(|&name| {
            let cli_vars = if name == APPS[13] {
                LocatedVariants::default()
            } else {
                locate_variants(name, true)
            };
            let gui_vars = if name == APPS[12] {
                LocatedVariants::default()
            } else {
                locate_variants(name, false)
            };
            let (bin, cli_source) = cli_vars.select(mode);
            let (gui, gui_source) = gui_vars.select(mode);
            let active_source = cli_source.or(gui_source);
            let version = bin
                .as_ref()
                .and_then(|p| run_cmd_timeout(Command::new(p).arg("--version"), 2, name).ok())
                .filter(|o| o.status.success())
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .next()
                        .map(str::to_owned)
                });
            json!({
                "name": name,
                "installed": bin.is_some() || gui.is_some(),
                "active_source": active_source,
                "cli_path": bin,
                "gui_path": gui,
                "installed_cli_path": cli_vars.installed_path,
                "installed_gui_path": gui_vars.installed_path,
                "portable_cli_path": cli_vars.portable_path,
                "portable_gui_path": gui_vars.portable_path,
                "version": version,
                "install": match name {
                    "craft-ai-mcp" => "https://github.com/storytold/craft-ai-integrations".into(),
                    "ArtCraft Launcher" => "https://getartcraft.com".into(),
                    _ => format!("https://github.com/storytold/{name}"),
                }
            })
        })
        .collect();
    let ready = |i: usize| apps[i]["cli_path"].is_string();
    let portable_root = std::env::var_os("KDENLIVE_CRAFTSUITE_PORTABLE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(|l| PathBuf::from(l).join("ArtCraft-Portable"))
        })
        .map(|p| norm_path(&p));
    let v = json!({
        "suite": "ArtCraft / CraftSuite (storytold)",
        "install_mode": mode.as_str(),
        "portable_root": portable_root,
        "apps": apps,
        "craft_ai_mcp": apps[12],
        "artcraft_launcher": apps[13],
        "ready_for_audio_mastering": ready(1),
        "ready_for_thumbnails": ready(2) || find_binary("ffmpeg").is_some(),
        "ready_for_vectors": ready(3),
        "ready_for_2d_animation": ready(5),
        "ready_for_raw_develop": ready(4),
        "ready_for_slide_decks": ready(6),
        "ready_for_3d_pbr": ready(9) && ready(10),
        "hint": "https://getartcraft.com (use install_mode='installed'|'portable'|'auto' ou KDENLIVE_CRAFTSUITE_MODE)"
    });
    *cache = Some((mode, v.clone()));
    v
}
pub fn craft_suite_resource_json() -> Value {
    inventory(false)
}

pub(crate) struct Scratch(pub PathBuf);
impl Scratch {
    pub(crate) fn new(dir: &Path) -> AppResult<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!(".work-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(crate) fn cache_dir(p: &MltProject, kind: &str) -> PathBuf {
    p.path.with_file_name(format!(
        ".{}.{kind}_cache",
        p.path.file_stem().unwrap_or_default().to_string_lossy()
    ))
}
pub(crate) fn source_hash(path: &Path, a: &Value) -> AppResult<String> {
    let info = fs::metadata(path)?;
    Ok(compute_motion_cache_hash(&format!(
        "{path:?}:{:?}:{}:{a}",
        info.modified()?,
        info.len()
    )))
}
pub(crate) fn run(cmd: &mut Command) -> AppResult<String> {
    let label = cmd.get_program().to_string_lossy().into_owned();
    let o = run_cmd_timeout(
        cmd,
        default_timeout_s("KDENLIVE_MCP_CRAFT_TIMEOUT_S", 600),
        &label,
    )?;
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    if !o.status.success() {
        return Err(AppError::process(format!(
            "{label}: {} {stdout}",
            String::from_utf8_lossy(&o.stderr)
        ))
        .with_hint("Confira a versão da CLI, permissões e parâmetros com --help."));
    }
    Ok(stdout)
}
fn binary(name: &str) -> AppResult<Command> {
    Ok(Command::new(find_binary(name).ok_or_else(|| {
        AppError::missing_tool(name).with_hint("Instale o Kdenlive e FFmpeg e confira o PATH.")
    })?))
}
pub(crate) fn ffmpeg() -> AppResult<Command> {
    let mut c = binary("ffmpeg")?;
    c.args(["-nostdin", "-v", "error", "-y"]);
    Ok(c)
}
pub(crate) fn bad(s: &str) -> AppError {
    AppError::invalid_arg(s).with_hint("Confira o esquema e os caminhos dos arquivos de entrada.")
}
pub(crate) fn input(a: &Value, key: &str) -> AppResult<PathBuf> {
    let p = PathBuf::from(req_str(a, key)?);
    if !p.is_file() {
        return Err(bad(&format!("Arquivo inexistente: {}", p.display())));
    }
    Ok(p)
}
pub(crate) fn output(a: &Value) -> AppResult<PathBuf> {
    let p = PathBuf::from(req_str(a, "output_path")?);
    if p.exists()
        && a.as_object().into_iter().flatten().any(|(k, v)| {
            k != "output_path"
                && v.as_str()
                    .is_some_and(|s| Path::new(s).canonicalize().ok() == p.canonicalize().ok())
        })
    {
        return Err(bad("Saída igual à entrada"));
    }
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?
    }
    Ok(p)
}
pub(crate) fn positive(a: &Value, k: &str, d: f64) -> AppResult<f64> {
    let x = opt_f64(a, k, d);
    if x <= 0.0 {
        return Err(bad(k));
    }
    Ok(x)
}
pub(crate) fn track(p: &mut MltProject, t: &str, audio: bool) -> AppResult<String> {
    let id = match p.resolve_track_id(t) {
        Ok(id) => id,
        Err(_) => p.add_track(t, audio)?.0,
    };
    if p.is_track_audio(&id) != audio {
        return Err(bad("Tipo de faixa incompatível"));
    }
    Ok(id)
}
pub(crate) fn place(
    p: &mut MltProject,
    path: &Path,
    t: &str,
    d: Option<f64>,
    pos: Option<f64>,
    audio: bool,
) -> AppResult<Value> {
    let id = track(p, t, audio)?;
    let (pid, dur, _) = import_media_internal(p, &norm_path(path), d, None)?;
    let (idx, _, _, start, adjusted) = append_clip_entry(p, &id, &pid, 0., d.unwrap_or(dur), pos)?;
    if adjusted {
        return Err(bad(
            "A faixa está ocupada nessa posição. Escolha outra faixa.",
        ));
    }
    if !audio && p.resolve_track_id("V1").ok().as_ref() != Some(&id) {
        p.set_track_blend_mode(&id, None, parse_blend_mode("normal"))?;
    }
    Ok(
        json!({"track":id,"entry_index":idx,"producer_id":pid,"start_s":start,"duration_s":d.unwrap_or(dur),"output_path":path}),
    )
}
// Render a snapshot of the in-memory batch, resolving media relative to the original project.
pub(crate) fn extract(
    p: &MltProject,
    tmp: &Path,
    out: &Path,
    start: u64,
    len: u64,
    only: Option<&str>,
    audio: bool,
) -> AppResult<()> {
    let mut copy = MltProject {
        path: p.path.clone(),
        root: p.root.clone(),
    };
    copy.update_timeline_length();
    if let Some(dir) = p.path.parent() {
        copy.root
            .set_attr("root", norm_path(&std::path::absolute(dir)?));
    }
    if let Some(t) = only {
        let id = p.resolve_track_id(t)?;
        if p.is_track_audio(&id) != audio {
            return Err(bad("Faixa de origem incompatível"));
        }
        for pl in p.root.child_elements().filter(|e| e.name == "playlist") {
            let Some(other) = pl.attr("id") else { continue };
            if other != id && other != "main_bin" && !p.is_internal_secondary_playlist(other) {
                copy.clear_playlist_items(other)?;
            }
        }
    }
    let xml = tmp.join("source.mlt");
    fs::write(&xml, serialize_xml(&copy.root)?)?;
    let mut c = binary("melt")?;
    c.arg(xml).args([
        format!("in={start}"),
        format!("out={}", start + len - 1),
        "-consumer".into(),
        format!("avformat:{}", norm_path(out)),
        "real_time=-1".into(),
    ]);
    if audio {
        c.args(["vn=1", "acodec=pcm_s24le", "ar=48000"]);
    } else {
        c.args(["an=1", "vcodec=ffv1", "pix_fmt=yuv444p"]);
    }
    run(&mut c)?;
    if fs::metadata(out)?.len() == 0 {
        return Err(bad("Melt não produziu mídia"));
    }
    Ok(())
}

fn thumbnail(a: &Value) -> AppResult<Value> {
    let out = std::path::absolute(output(a)?)?;
    let temp = Scratch::new(&std::env::temp_dir())?;
    let src = if a.get("source_image_path").is_some() {
        input(a, "source_image_path")?
    } else {
        let file = req_str(a, "project_path")?;
        let p = MltProject::load(file)?;
        let f = seconds_to_frames(parse_time_value(a.get("time_tc"), p.fps()), p.fps());
        let img = temp.0.join("frame.png");
        crate::effects::render_exact_project_frame(
            &find_binary("melt").ok_or_else(|| AppError::missing_tool("melt"))?,
            file,
            &img,
            f,
        )?;
        img
    };
    let w = opt_u32(a, "width", 1280);
    let h = opt_u32(a, "height", 720);
    let mut cmd = ffmpeg()?;
    cmd.arg("-i")
        .arg(std::path::absolute(src)?)
        .current_dir(&temp.0);
    let mut filter =
        format!("[0:v]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},setsar=1");
    let mut psd = false;
    if a.get("template_psd").is_some() {
        if let Ok(mut pc) = cli_with_mode("PhotoCraft", parse_install_mode(a)) {
            pc.arg("run").arg(input(a, "template_psd")?);
            if let Some(map) = a["text_overrides"].as_object() {
                for (k, v) in map {
                    pc.args(["--cmd", "type.edit", "--params"])
                        .arg(json!({"layer":k.parse::<u64>().map(Value::from).unwrap_or_else(|_|json!(k)),"text":v}).to_string());
                }
            }
            let top = temp.0.join("overlay.png");
            run(pc.arg("--out").arg(&top))?;
            cmd.arg("-i").arg(top);
            filter.push_str(&format!(
                "[base];[1:v]scale={w}:{h}[top];[base][top]overlay"
            ));
            psd = true;
        }
    }
    if !psd && !opt_bool(a, "fallback_ffmpeg", true) {
        return Err(missing("PhotoCraft")
            .with_hint("Forneça template_psd e PhotoCraft ou use fallback_ffmpeg=true."));
    }
    let use_ass = (opt_str(a, "title").is_some() || opt_str(a, "subtitle").is_some())
        && !run(binary("ffmpeg")?.args(["-hide_banner", "-filters"]))?.contains(" drawtext ");
    let mut ass=format!("[Script Info]\nScriptType: v4.00+\nPlayResX: {w}\nPlayResY: {h}\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,36,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,0,8,0,0,0,1\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
    for (key, size, y) in [("title", h / 10, 0.62), ("subtitle", h / 18, 0.79)] {
        if let Some(s) = opt_str(a, key) {
            if use_ass {
                ass.push_str(&format!("Dialogue: 0,0:00:00.00,9:59:59.00,Default,,0,0,0,,{{\\pos({},{})\\fs{size}}}{}\n",w/2,(h as f64*y) as u32,s.replace(['\r','\n','{','}','\\']," ")));
                continue;
            }
            fs::write(temp.0.join(key), s)?;
            filter.push_str(&format!(",drawtext=textfile={key}:expansion=none:fontsize={size}:fontcolor=white:borderw=3:x=(w-tw)/2:y=h*{y}"));
        }
    }
    if use_ass {
        fs::write(temp.0.join("caption.ass"), ass)?;
        filter.push_str(",ass=caption.ass");
    }
    let fmt = opt_str(a, "format")
        .or_else(|| out.extension()?.to_str())
        .unwrap_or("png");
    let codec = match fmt {
        "webp" => "libwebp",
        "png" => "png",
        _ => return Err(bad("Formato de capa inválido")),
    };
    run(cmd
        .args([
            "-filter_complex",
            &filter,
            "-frames:v",
            "1",
            "-c:v",
            codec,
            "-f",
            "image2",
        ])
        .arg(&out))?;
    Ok(json!({"output_path":out,"used_template":psd}))
}
fn vector(a: &Value) -> AppResult<Value> {
    let src = input(a, "vector_path")?;
    let out = output(a)?;
    let mut proj = opt_str(a, "project_path")
        .map(MltProject::load)
        .transpose()?;
    let w = opt_u32(a, "width", proj.as_ref().map_or(1920, MltProject::width));
    let h = opt_u32(a, "height", proj.as_ref().map_or(1080, MltProject::height));
    let mode = opt_str(a, "output_mode").unwrap_or("rgba_png");
    if !matches!(mode, "rgba_png" | "svg" | "luma_pgm")
        || mode != "rgba_png"
            && (a.get("add_to_track").is_some() || opt_bool(a, "return_image", false))
    {
        return Err(bad("Use rgba_png para visualizar ou inserir na timeline"));
    }
    let tmp = Scratch::new(&std::env::temp_dir())?;
    let img = tmp.0.join("vector.png");
    run(cli_with_mode("VectorCraft", parse_install_mode(a))?
        .args(["run", "--in"])
        .arg(src)
        .arg("--width")
        .arg(w.to_string())
        .arg("--height")
        .arg(h.to_string())
        .args(["--background", "transparent", "--export"])
        .arg(if mode == "svg" { &out } else { &img }))?;
    if mode != "svg" {
        run(ffmpeg()?
            .arg("-i")
            .arg(img)
            .args(["-pix_fmt", if mode == "rgba_png" { "rgba" } else { "gray" }])
            .arg(&out))?;
    }
    let mut result = json!({"output_path":out});
    if let Some(t) = opt_str(a, "add_to_track") {
        let p = proj.as_mut().ok_or_else(|| bad("Informe project_path"))?;
        let pos = a
            .get("position_tc")
            .map(|x| parse_time_value(Some(x), p.fps()));
        result = place(p, &out, t, Some(positive(a, "duration_s", 5.)?), pos, false)?;
        p.save()?;
    }
    Ok(result)
}
fn audio(a: &Value) -> AppResult<Value> {
    let mut p = opt_str(a, "project_path")
        .map(MltProject::load)
        .transpose()?;
    let media = opt_str(a, "media_path");
    let base = media
        .or(opt_str(a, "project_path"))
        .ok_or_else(|| bad("Informe project_path ou media_path"))?;
    let out = if a.get("output_path").is_some() {
        output(a)?
    } else {
        Path::new(base).with_extension("master.wav")
    };
    if opt_bool(a, "import_to_project", false) && p.is_none() {
        return Err(bad("Informe project_path para reimportar o master"));
    }
    let mut sc = cli_with_mode("SoundCraft", parse_install_mode(a))?;
    let tmp = Scratch::new(&std::env::temp_dir())?;
    let mut stems = Vec::new();
    if let Some(src) = media {
        let wav = tmp.0.join("media.wav");
        run(ffmpeg()?
            .arg("-i")
            .arg(src)
            .args(["-vn", "-ar", "48000", "-c:a", "pcm_s24le"])
            .arg(&wav))?;
        stems.push(wav);
    } else if let Some(proj) = &p {
        let tracks = a.get("tracks").cloned().unwrap_or(json!(["A1", "A2"]));
        for (i, t) in serde_json::from_value::<Vec<String>>(tracks)?
            .iter()
            .enumerate()
        {
            let wav = tmp.0.join(format!("{i}.wav"));
            let len = seconds_to_frames(proj.total_duration_seconds(), proj.fps()).max(1);
            extract(proj, &tmp.0, &wav, 0, len, Some(t), true)?;
            stems.push(wav);
        }
    }
    if stems.is_empty() {
        return Err(bad("Selecione pelo menos uma faixa"));
    }
    let mix = tmp.0.join("mix.wav");
    sc.arg("run");
    if let Some(s) = opt_str(a, "session_path") {
        sc.arg("--in").arg(s);
    }
    for path in &stems {
        sc.arg("--cmd")
            .arg(format!("file.import_audio={}", json!({"path":path,"at":0})));
    }
    if let Some(commands) = a["commands"].as_array() {
        for c in commands {
            let id = req_str(c, "command")?;
            let params = c.get("params").cloned().unwrap_or(json!({}));
            sc.arg("--cmd").arg(format!("{id}={params}"));
        }
    }
    run(sc.arg("--bounce").arg(&mix))?;
    let mut f = ffmpeg()?;
    f.arg("-i").arg(mix);
    if opt_bool(a, "normalize", true) {
        f.arg("-af").arg(format!(
            "loudnorm=I={}:TP=-1.5:LRA=11",
            opt_f64(a, "target_lufs", -16.)
        ));
    }
    run(f.args(["-ar", "48000", "-c:a", "pcm_s24le"]).arg(&out))?;
    let mut result = json!({"output_path":out,"stem_count":stems.len()});
    if opt_bool(a, "import_to_project", false) {
        let proj = p.as_mut().ok_or_else(|| bad("Informe project_path"))?;
        result["clip"] = place(
            proj,
            &out,
            opt_str(a, "output_track").unwrap_or("A_Master"),
            None,
            Some(0.),
            true,
        )?;
        proj.save()?;
    }
    Ok(result)
}
fn images(dir: &Path, ext: &str) -> AppResult<Vec<PathBuf>> {
    let mut paths = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    paths.retain(|p| {
        p.is_file()
            && p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| ext.split_whitespace().any(|e| s.eq_ignore_ascii_case(e)))
    });
    paths.sort_by_cached_key(|p| {
        let name = p.file_stem().unwrap_or_default().to_string_lossy();
        let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
        (
            base.to_owned(),
            name[base.len()..].parse::<u64>().unwrap_or(0),
        )
    });
    if paths.is_empty() {
        return Err(bad("Nenhuma imagem encontrada"));
    }
    Ok(paths)
}
fn animation(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let src = input(a, "anicraft_path")?;
    let fps = positive(a, "fps", p.fps())?;
    let fmt = opt_str(a, "format").unwrap_or("prores");
    let ext = match fmt {
        "prores" => "mov",
        "webp" => "webp",
        "apng" => "apng",
        "png_seq" => "png",
        _ => return Err(bad("Formato inválido")),
    };
    let dir = cache_dir(p, "anicraft").join(source_hash(&src, &json!([a, fps]))?);
    let hit = dir.is_dir();
    if !hit {
        let tmp = Scratch::new(dir.parent().unwrap())?;
        let raw = tmp.0.join("raw");
        run(cli_with_mode("AniCraft", parse_install_mode(a))?
            .arg("render-seq")
            .arg(src)
            .arg("--out-dir")
            .arg(&raw)
            .arg("--scale")
            .arg(positive(a, "scale", 1.)?.to_string()))?;
        let files = images(&raw, "png")?;
        let start = opt_usize(a, "from_frame", 0);
        let end = opt_usize(a, "to_frame", files.len() - 1);
        if end < start || end >= files.len() {
            return Err(bad("Intervalo de quadros inválido"));
        }
        for (i, path) in files[start..=end].iter().enumerate() {
            fs::rename(path, tmp.0.join(format!("{i:08}.png")))?
        }
        fs::remove_dir_all(raw)?;
        if fmt != "png_seq" {
            let mut c = ffmpeg()?;
            c.arg("-framerate")
                .arg(fps.to_string())
                .arg("-i")
                .arg(tmp.0.join("%08d.png"));
            match fmt {
                "prores" => c.args([
                    "-c:v",
                    "prores_ks",
                    "-profile:v",
                    "4",
                    "-pix_fmt",
                    "yuva444p10le",
                ]),
                "webp" => c.args(["-c:v", "libwebp_anim", "-lossless", "1"]),
                _ => c.args(["-f", "apng"]),
            };
            run(c.arg(tmp.0.join(format!("animation.{ext}"))))?;
        }
        fs::rename(&tmp.0, &dir)?;
    }
    let frames = images(&dir, "png")?;
    let pos = a
        .get("position_tc")
        .map(|x| parse_time_value(Some(x), p.fps()));
    let t = opt_str(a, "track").unwrap_or("V2");
    let mut res = if fmt == "png_seq" {
        let id = track(p, t, false)?;
        let origin = pos.unwrap_or_else(|| p.playlist_duration(&id));
        let mut count = 0;
        for (i, f) in frames.iter().enumerate() {
            let first = seconds_to_frames(i as f64 / fps, p.fps());
            let last = seconds_to_frames((i + 1) as f64 / fps, p.fps());
            if last > first {
                place(
                    p,
                    f,
                    t,
                    Some((last - first) as f64 / p.fps()),
                    Some(origin + first as f64 / p.fps()),
                    false,
                )?;
                count += 1;
            }
        }
        json!({"output_path":dir,"clips":count})
    } else {
        place(
            p,
            &dir.join(format!("animation.{ext}")),
            t,
            Some(frames.len() as f64 / fps),
            pos,
            false,
        )?
    };
    res["cache_hit"] = json!(hit);
    Ok(res)
}
fn slides(
    p: &mut MltProject,
    a: &Value,
    paths: &[PathBuf],
    titles: &[String],
    is_deck: bool,
) -> AppResult<()> {
    let t = opt_str(a, "track").unwrap_or("V1");
    let id = track(p, t, false)?;
    let dur = positive(a, "slide_duration_s", 5.)?;
    let fade = opt_f64(a, "transition_s", if is_deck { 0.5 } else { 0. });
    if fade < 0. || fade * 2. > dur {
        return Err(bad("Transição fora do intervalo"));
    }
    let other = if fade > 0. && paths.len() > 1 {
        let n = t
            .strip_prefix('V')
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1);
        track(p, &format!("V{}", n.saturating_add(1)), false)?
    } else {
        id.clone()
    };
    let origin = p.playlist_duration(&id).max(p.playlist_duration(&other));
    for (i, path) in paths.iter().enumerate() {
        let pl = if i % 2 == 0 { &id } else { &other };
        let pos = origin + i as f64 * (dur - fade);
        let r = place(p, path, pl, Some(dur), Some(pos), false)?;
        if fade > 0. && i % 2 == 1 {
            // Animate only the upper slide's alpha so the lower image remains visible.
            let last = seconds_to_frames(dur, p.fps()).saturating_sub(1);
            let overlap = seconds_to_frames(fade, p.fps()).max(1);
            let mut alpha = format!("0=0;{overlap}=1");
            if i + 1 < paths.len() {
                let from = last.saturating_sub(overlap);
                if from > overlap {
                    alpha.push_str(&format!(";{from}=1"))
                }
                alpha.push_str(&format!(";{last}=0"));
            }
            let mut params = serde_json::Map::new();
            params.insert("level".into(), json!(1.0));
            params.insert("alpha".into(), json!(alpha));
            push_filter_to_target(
                p,
                pl,
                Some(req_usize(&r, "entry_index")?),
                "brightness",
                &params,
                None,
                None,
            )?;
        }
        if is_deck && opt_bool(a, "add_markers", true) {
            p.add_marker(
                pos,
                &titles
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| format!("Slide {}", i + 1)),
                0,
            )?;
        }
    }
    Ok(())
}
fn deck(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let src = input(a, "deck_path")?;
    let dir = cache_dir(p, "deck").join(source_hash(&src, &Value::Null)?);
    if !dir.exists() {
        let tmp = Scratch::new(dir.parent().unwrap())?;
        run(cli_with_mode("DeckCraft", parse_install_mode(a))?
            .arg("render")
            .arg(&src)
            .arg("--all")
            .arg(&tmp.0))?;
        images(&tmp.0, "png")?;
        let _ = run(cli_with_mode("DeckCraft", parse_install_mode(a))?
            .arg("convert")
            .arg(src)
            .arg(tmp.0.join("notes.md")));
        fs::rename(&tmp.0, &dir)?;
    }
    let files = images(&dir, "png")?;
    let md = dir.join("notes.md");
    let titles: Vec<_> = fs::read_to_string(&md)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with('#'))
        .map(|l| l.trim_start_matches('#').trim().to_owned())
        .collect();
    slides(p, a, &files, &titles, true)?;
    Ok(json!({"slides":files.len(),"output_dir":dir,"notes":md.exists().then_some(md)}))
}
fn photos(a: &Value) -> AppResult<Value> {
    let mut files: Vec<PathBuf> = if let Some(v) = a.get("photo_paths") {
        serde_json::from_value(v.clone())?
    } else {
        images(
            Path::new(req_str(a, "input_dir")?),
            "jpg jpeg png tif tiff dng cr2 cr3 nef arw raf rw2 orf pef webp",
        )?
    };
    if files.is_empty() {
        return Err(bad("Lista de fotos vazia"));
    }
    if a.get("photo_paths").is_some() {
        files.sort()
    }
    let out = PathBuf::from(req_str(a, "output_dir")?);
    let tmp = Scratch::new(&out)?;
    let ext = opt_str(a, "format").unwrap_or("png");
    if !matches!(ext, "png" | "jpg") {
        return Err(bad("Formato inválido"));
    }
    let mut paths = vec![];
    let settings = tmp.0.join("settings.json");
    if a["settings"].is_object() {
        fs::write(&settings, a["settings"].to_string())?;
    }
    for (i, f) in files.iter().enumerate() {
        let dest = out.join(format!("photo_{i:08}.{ext}"));
        if dest.exists() {
            return Err(bad(
                "Use um diretório de saída sem fotos com os mesmos nomes",
            ));
        }
        let mut c = cli_with_mode("LightCraft", parse_install_mode(a))?;
        c.arg("render").arg(f).arg("-o").arg(&dest);
        if let Some(path) = opt_str(a, "preset_path") {
            c.arg("--settings").arg(path);
        } else if settings.exists() {
            c.arg("--settings").arg(&settings);
        }
        run(&mut c)?;
        paths.push(dest);
    }
    let mut result = json!({"photos":paths});
    let mut project = opt_str(a, "project_path")
        .map(MltProject::load)
        .transpose()?;
    if a.get("fps").is_some() {
        let fps = positive(a, "fps", 30.)?;
        let video = out.join("timelapse.mov");
        if video.exists() {
            return Err(bad("Já existe um timelapse.mov na saída"));
        }
        run(ffmpeg()?
            .arg("-framerate")
            .arg(fps.to_string())
            .arg("-i")
            .arg(out.join(format!("photo_%08d.{ext}")))
            .arg("-frames:v")
            .arg(paths.len().to_string())
            .args(["-c:v", "prores_ks"])
            .arg(&video))?;
        result["output_path"] = json!(video);
        if let Some(p) = project.as_mut() {
            result["clip"] = place(
                p,
                &video,
                opt_str(a, "track").unwrap_or("V1"),
                Some(paths.len() as f64 / fps),
                None,
                false,
            )?;
        }
    } else if let Some(p) = project.as_mut() {
        slides(p, a, &paths, &[], false)?
    }
    if let Some(p) = project.as_mut() {
        p.save()?;
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventory_contract() {
        let v = craft_suite_resource_json();
        assert_eq!(v["apps"].as_array().unwrap().len(), 14);
        assert_eq!(v, dispatch(NAMES[0], &json!({})).unwrap().unwrap());
    }
    #[test]
    fn unavailable_cli_has_hint() {
        let err = cli("NonexistentCraftForTesting").unwrap_err();
        assert_eq!(err.kind, "MissingBinary");
        assert!(err.hint.unwrap().contains("_CLI"));
    }
    #[test]
    fn ordered_slides() {
        let mut p =
            MltProject::create_new("test.kdenlive".into(), 1280, 720, 30, 1, 709, None, 2, 1);
        slides(
            &mut p,
            &json!({}),
            &["1.png".into(), "2.png".into(), "3.png".into()],
            &[],
            true,
        )
        .unwrap();
        assert_eq!(p.export_chapters("youtube")["chapter_count"], 3);
        assert_eq!(p.video_duration_seconds(), 14.);
    }
    #[test]
    fn install_mode_switches_between_installed_and_portable() {
        let both = LocatedVariants {
            env_path: None,
            installed_path: Some(PathBuf::from("C:/Installed/soundcraft-cli.exe")),
            portable_path: Some(PathBuf::from("C:/Portable/soundcraft-cli.exe")),
            path_bin: Some(PathBuf::from("C:/Path/soundcraft-cli.exe")),
        };
        assert_eq!(
            both.select(InstallMode::Auto),
            (Some(PathBuf::from("C:/Installed/soundcraft-cli.exe")), Some("installed"))
        );
        assert_eq!(
            both.select(InstallMode::Installed),
            (Some(PathBuf::from("C:/Installed/soundcraft-cli.exe")), Some("installed"))
        );
        assert_eq!(
            both.select(InstallMode::Portable),
            (Some(PathBuf::from("C:/Portable/soundcraft-cli.exe")), Some("portable"))
        );

        let only_portable = LocatedVariants {
            portable_path: Some(PathBuf::from("C:/Portable/soundcraft-cli.exe")),
            ..Default::default()
        };
        assert_eq!(
            only_portable.select(InstallMode::Installed),
            (Some(PathBuf::from("C:/Portable/soundcraft-cli.exe")), Some("portable"))
        );

        let with_env = LocatedVariants {
            env_path: Some(PathBuf::from("C:/CustomEnv/soundcraft-cli.exe")),
            ..both
        };
        assert_eq!(
            with_env.select(InstallMode::Portable),
            (Some(PathBuf::from("C:/CustomEnv/soundcraft-cli.exe")), Some("env"))
        );
    }
}

// O despacho padrão de ProjectOp salva mesmo em simulação.
fn render_to_project(op: ProjectOpFn, args: &Value) -> AppResult<Value> {
    if !matches!(opt_str(args, "install_mode"), None | Some("auto" | "installed" | "portable")) {
        return Err(bad("install_mode"));
    }
    let mut project = MltProject::load(req_str(args, "project_path")?)?;
    let result = op(&mut project, args)?;
    if !opt_bool(args, "dry_run", false) {
        project.save()?;
    }
    Ok(result)
}

fn film(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let mode = parse_install_mode(a);
    let project = opt_str(a, "filmcraft_path")
        .map(|_| input(a, "filmcraft_path"))
        .transpose()?;
    let media = opt_str(a, "media_path")
        .map(|_| input(a, "media_path"))
        .transpose()?;
    if project.is_none() && media.is_none() {
        return Err(bad("Informe filmcraft_path ou media_path"));
    }
    let grain = opt_f64(a, "grain", 0.2);
    let halo = opt_f64(a, "halation", 0.15);
    if !(0.0..=1.).contains(&grain) || !(0.0..=1.).contains(&halo) {
        return Err(bad("grain e halation devem estar em 0..1"));
    }
    let t = opt_str(a, "track").unwrap_or("V2");
    let cli = locate_variants("FilmCraft", true).select(mode).0;
    let available = project.is_some() && cli.is_some();
    if opt_bool(a, "dry_run", false) {
        return Ok(
            json!({"dry_run":true,"cli":cli,"use_filmcraft":available,"fallback_available":media.is_some(),"track":t,"grain":grain,"halation":halo}),
        );
    }
    let dir = cache_dir(p, "film");
    let tmp = Scratch::new(&dir)?;
    let exported = tmp.0.join("export.mp4");
    let mut fallback = None;
    let source = if let Some(path) = project {
        let export = cli_with_mode("FilmCraft", mode).and_then(|mut c| {
            run(c
                .arg("--project")
                .arg(path)
                .arg("export")
                .arg(&exported)
                .args(["--range", "entire"]))
        });
        match export {
            Ok(_) if exported.is_file() => exported,
            result => {
                let err = result
                    .err()
                    .unwrap_or_else(|| bad("FilmCraft não gerou vídeo"));
                if media.is_none() {
                    return Err(err);
                }
                fallback = Some(err.to_string());
                media.unwrap()
            }
        }
    } else {
        media.unwrap()
    };
    // Isola os realces, difunde o vermelho e mescla antes do grão temporal.
    let graph=format!("[0:v]split[base][high];[high]lutrgb=r='max(val-175,0)':g='max(val-200,0)*0.4':b=0,gblur=sigma=7[glow];[base][glow]blend=all_mode=screen:all_opacity={halo},eq=contrast=1.04:saturation=0.93,noise=alls={}:allf=t+u[v]",(grain*40.).round());
    let rendered = tmp.0.join("film.mov");
    run(ffmpeg()?
        .arg("-i")
        .arg(source)
        .args([
            "-filter_complex",
            &graph,
            "-map",
            "[v]",
            "-map",
            "0:a?",
            "-c:v",
            "prores_ks",
            "-profile:v",
            "3",
            "-pix_fmt",
            "yuv422p10le",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&rendered))?;
    let duration = crate::media::probe_media(&norm_path(&rendered))?["duration_seconds"]
        .as_f64()
        .filter(|v| *v > 0.)
        .ok_or_else(|| bad("Duração inválida"))?;
    let out = dir.join(format!("{}.mov", uuid::Uuid::new_v4()));
    fs::rename(rendered, &out)?;
    let pos = a
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), p.fps()));
    let mut report = place(p, &out, t, Some(duration), pos, false)?;
    report["filmcraft_export"] = json!(available && fallback.is_none());
    report["fallback_reason"] = json!(fallback);
    Ok(report)
}
fn overlay(p: &mut MltProject, a: &Value) -> AppResult<Value> {
    let path = input(a, "design_path")?;
    let t = opt_str(a, "track").unwrap_or("V2");
    if !t
        .strip_prefix('V')
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n >= 2)
    {
        return Err(bad("Overlay exige V2 ou superior"));
    }
    let d = positive(a, "duration_s", 5.)?;
    let mode = parse_install_mode(a);
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_lowercase();
    let app = match opt_str(a, "app").unwrap_or("auto") {
        "auto" if matches!(ext.as_str(), "designcraft" | "idml") => "DesignCraft",
        "auto" | "figcraft" => "FigCraft",
        "designcraft" => "DesignCraft",
        _ => return Err(bad("app")),
    };
    let page = opt_usize(a, "page", 0);
    let node = opt_str(a, "artboard");
    if opt_bool(a, "dry_run", false) {
        return Ok(
            json!({"dry_run":true,"app":app,"cli":locate_variants(app,true).select(mode).0,"artboard":node,"page":page,"track":t,"duration_s":d}),
        );
    }
    let mut cmd = cli_with_mode(app, mode)?;
    let dir = cache_dir(p, "design");
    let tmp = Scratch::new(&dir)?;
    let png = tmp.0.join("page.png");
    if app == "DesignCraft" {
        cmd.args(["run", "--in"])
            .arg(path)
            .arg("--page")
            .arg(page.to_string())
            .arg("--export")
            .arg(&png);
    } else {
        cmd.arg("export")
            .arg(std::path::absolute(path)?)
            .arg("-o")
            .arg(&png);
        if let Some(name) = node {
            cmd.arg(format!("--node={name}"));
        }
    }
    run(&mut cmd)?;
    let rgba = tmp.0.join("rgba.png");
    run(ffmpeg()?
        .arg("-i")
        .arg(png)
        .args(["-frames:v", "1", "-pix_fmt", "rgba"])
        .arg(&rgba))?;
    let bytes = fs::read(&rgba)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.get(25) != Some(&6) {
        return Err(bad("PNG RGBA inválido"));
    }
    let out = dir.join(format!("{}.png", uuid::Uuid::new_v4()));
    fs::rename(rgba, &out)?;
    let pos = a
        .get("position_tc")
        .map(|v| parse_time_value(Some(v), p.fps()));
    let mut result = place(p, &out, t, Some(d), pos, false)?;
    result["app"] = json!(app);
    Ok(result)
}
