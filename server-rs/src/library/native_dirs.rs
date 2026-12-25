use crate::env::find_binary;
use crate::library::config::user_home_dir;
use crate::mlt::norm_path;
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct NativeLibrarySpec {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub priority: i32,
    pub default_category: Option<String>,
    pub tags: Vec<String>,
}

fn push_if_dir(
    out: &mut Vec<NativeLibrarySpec>,
    seen: &mut HashSet<String>,
    id: &str,
    name: &str,
    path: PathBuf,
    priority: i32,
    default_category: Option<&str>,
    tags: &[&str],
) {
    if !path.is_dir() {
        return;
    }
    let key = norm_path(&path).to_lowercase();
    if !seen.insert(key) {
        return;
    }
    out.push(NativeLibrarySpec {
        id: id.to_string(),
        name: name.to_string(),
        path,
        priority,
        default_category: default_category.map(String::from),
        tags: tags.iter().map(|s| s.to_string()).collect(),
    });
}

/// Auto-discovers native Kdenlive (25/26) and EffectCraft user/bundled asset directories.
pub fn discover_native_libraries() -> Vec<NativeLibrarySpec> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if cfg!(windows) {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let kden_local = PathBuf::from(&local).join("kdenlive");
            push_if_dir(
                &mut out,
                &mut seen,
                "kdenlive-user-local",
                "Kdenlive User Data (LocalAppData)",
                kden_local,
                40,
                None,
                &["native", "kdenlive"],
            );
        }
        if let Ok(roaming) = std::env::var("APPDATA") {
            let kden_roaming = PathBuf::from(&roaming).join("kdenlive");
            push_if_dir(
                &mut out,
                &mut seen,
                "kdenlive-user-roaming",
                "Kdenlive User Data (AppData)",
                kden_roaming,
                39,
                None,
                &["native", "kdenlive"],
            );
            let ec_templates = PathBuf::from(&roaming).join("EffectCraft").join("Templates");
            push_if_dir(
                &mut out,
                &mut seen,
                "effectcraft-user",
                "EffectCraft User Templates",
                ec_templates,
                38,
                Some("motion"),
                &["native", "effectcraft"],
            );
        }
    } else if cfg!(target_os = "macos") {
        let home = user_home_dir();
        push_if_dir(
            &mut out,
            &mut seen,
            "kdenlive-user",
            "Kdenlive User Data (macOS)",
            home.join("Library").join("Application Support").join("kdenlive"),
            40,
            None,
            &["native", "kdenlive"],
        );
        push_if_dir(
            &mut out,
            &mut seen,
            "effectcraft-user",
            "EffectCraft User Templates (macOS)",
            home.join("Library")
                .join("Application Support")
                .join("EffectCraft")
                .join("Templates"),
            38,
            Some("motion"),
            &["native", "effectcraft"],
        );
    } else {
        let home = user_home_dir();
        push_if_dir(
            &mut out,
            &mut seen,
            "kdenlive-user",
            "Kdenlive User Data (Linux)",
            home.join(".local").join("share").join("kdenlive"),
            40,
            None,
            &["native", "kdenlive"],
        );
        push_if_dir(
            &mut out,
            &mut seen,
            "kdenlive-flatpak",
            "Kdenlive User Data (Flatpak)",
            home.join(".var")
                .join("app")
                .join("org.kde.kdenlive")
                .join("data")
                .join("kdenlive"),
            39,
            None,
            &["native", "kdenlive", "flatpak"],
        );
        push_if_dir(
            &mut out,
            &mut seen,
            "effectcraft-user",
            "EffectCraft User Templates (Linux)",
            home.join(".local")
                .join("share")
                .join("EffectCraft")
                .join("Templates"),
            38,
            Some("motion"),
            &["native", "effectcraft"],
        );
        push_if_dir(
            &mut out,
            &mut seen,
            "kdenlive-system",
            "Kdenlive System Data",
            PathBuf::from("/usr/share/kdenlive"),
            20,
            None,
            &["native", "kdenlive", "system"],
        );
    }

    // Derive Kdenlive installed data directory from kdenlive binary location
    if let Some(kden_bin) = find_binary("kdenlive") {
        if let Some(bin_dir) = kden_bin.parent() {
            let candidates = [
                bin_dir.join("data").join("kdenlive"),
                bin_dir
                    .parent()
                    .map(|p| p.join("share").join("kdenlive"))
                    .unwrap_or_default(),
                bin_dir
                    .parent()
                    .map(|p| p.join("Resources").join("kdenlive"))
                    .unwrap_or_default(),
            ];
            for cand in candidates {
                push_if_dir(
                    &mut out,
                    &mut seen,
                    "kdenlive-bundled",
                    "Kdenlive Installed Data",
                    cand,
                    25,
                    None,
                    &["native", "kdenlive", "installed"],
                );
            }
        }
    }

    out
}
