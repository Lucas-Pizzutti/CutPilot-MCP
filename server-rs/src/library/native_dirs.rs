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

struct CraftSuiteDirSpec {
    id: &'static str,
    name: &'static str,
    app_dir: &'static str,
    sub_dir: &'static str,
    priority: i32,
    default_category: Option<&'static str>,
    tags: &'static [&'static str],
}

/// Auto-discovery table for the ArtCraft / CraftSuite open-source Rust family (github.com/storytold).
/// Priorities are cleanly ordered in 30..=37 (below `effectcraft-user` at 38 and above `kdenlive-bundled` at 25)
/// so explicit user libraries always take precedence.
const CRAFTSUITE_DIR_SPECS: &[CraftSuiteDirSpec] = &[
    // LightCraft (priority 37)
    CraftSuiteDirSpec {
        id: "lightcraft-luts",
        name: "LightCraft LUTs",
        app_dir: "LightCraft",
        sub_dir: "LUTs",
        priority: 37,
        default_category: Some("lut"),
        tags: &["native", "craftsuite", "lightcraft"],
    },
    CraftSuiteDirSpec {
        id: "lightcraft-presets",
        name: "LightCraft Presets",
        app_dir: "LightCraft",
        sub_dir: "Presets",
        priority: 37,
        default_category: Some("preset"),
        tags: &["native", "craftsuite", "lightcraft"],
    },
    // SoundCraft (priority 36)
    CraftSuiteDirSpec {
        id: "soundcraft-audio",
        name: "SoundCraft Audio",
        app_dir: "SoundCraft",
        sub_dir: "Audio",
        priority: 36,
        default_category: Some("sfx"),
        tags: &["native", "craftsuite", "soundcraft"],
    },
    CraftSuiteDirSpec {
        id: "soundcraft-presets",
        name: "SoundCraft Presets",
        app_dir: "SoundCraft",
        sub_dir: "Presets",
        priority: 36,
        default_category: None,
        tags: &["native", "craftsuite", "soundcraft"],
    },
    CraftSuiteDirSpec {
        id: "soundcraft-templates",
        name: "SoundCraft Templates",
        app_dir: "SoundCraft",
        sub_dir: "Templates",
        priority: 36,
        default_category: None,
        tags: &["native", "craftsuite", "soundcraft"],
    },
    // PhotoCraft (priority 35)
    CraftSuiteDirSpec {
        id: "photocraft-templates",
        name: "PhotoCraft Templates",
        app_dir: "PhotoCraft",
        sub_dir: "Templates",
        priority: 35,
        default_category: Some("overlay"),
        tags: &["native", "craftsuite", "photocraft"],
    },
    CraftSuiteDirSpec {
        id: "photocraft-assets",
        name: "PhotoCraft Assets",
        app_dir: "PhotoCraft",
        sub_dir: "Assets",
        priority: 35,
        default_category: Some("overlay"),
        tags: &["native", "craftsuite", "photocraft"],
    },
    CraftSuiteDirSpec {
        id: "photocraft-presets",
        name: "PhotoCraft Presets",
        app_dir: "PhotoCraft",
        sub_dir: "Presets",
        priority: 35,
        default_category: None,
        tags: &["native", "craftsuite", "photocraft"],
    },
    // VectorCraft (priority 34)
    CraftSuiteDirSpec {
        id: "vectorcraft-templates",
        name: "VectorCraft Templates",
        app_dir: "VectorCraft",
        sub_dir: "Templates",
        priority: 34,
        default_category: Some("overlay"),
        tags: &["native", "craftsuite", "vectorcraft"],
    },
    CraftSuiteDirSpec {
        id: "vectorcraft-assets",
        name: "VectorCraft Assets",
        app_dir: "VectorCraft",
        sub_dir: "Assets",
        priority: 34,
        default_category: Some("overlay"),
        tags: &["native", "craftsuite", "vectorcraft"],
    },
    // AniCraft (priority 33)
    CraftSuiteDirSpec {
        id: "anicraft-templates",
        name: "AniCraft Templates",
        app_dir: "AniCraft",
        sub_dir: "Templates",
        priority: 33,
        default_category: Some("motion"),
        tags: &["native", "craftsuite", "anicraft"],
    },
    // DeckCraft (priority 32)
    CraftSuiteDirSpec {
        id: "deckcraft-templates",
        name: "DeckCraft Templates",
        app_dir: "DeckCraft",
        sub_dir: "Templates",
        priority: 32,
        default_category: None,
        tags: &["native", "craftsuite", "deckcraft"],
    },
    // MaterialCraft (priority 31)
    CraftSuiteDirSpec {
        id: "materialcraft-materials",
        name: "MaterialCraft Materials",
        app_dir: "MaterialCraft",
        sub_dir: "Materials",
        priority: 31,
        default_category: Some("model"),
        tags: &["native", "craftsuite", "materialcraft"],
    },
    CraftSuiteDirSpec {
        id: "materialcraft-assets",
        name: "MaterialCraft Assets",
        app_dir: "MaterialCraft",
        sub_dir: "Assets",
        priority: 31,
        default_category: Some("model"),
        tags: &["native", "craftsuite", "materialcraft"],
    },
    // TextureCraft (priority 30)
    CraftSuiteDirSpec {
        id: "texturecraft-materials",
        name: "TextureCraft Materials",
        app_dir: "TextureCraft",
        sub_dir: "Materials",
        priority: 30,
        default_category: Some("model"),
        tags: &["native", "craftsuite", "texturecraft"],
    },
    CraftSuiteDirSpec {
        id: "texturecraft-assets",
        name: "TextureCraft Assets",
        app_dir: "TextureCraft",
        sub_dir: "Assets",
        priority: 30,
        default_category: Some("model"),
        tags: &["native", "craftsuite", "texturecraft"],
    },
];

#[allow(clippy::too_many_arguments)]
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

fn discover_craftsuite_in_roots_into(
    roots: &[PathBuf],
    out: &mut Vec<NativeLibrarySpec>,
    seen_paths: &mut HashSet<String>,
) {
    let mut seen_ids: HashSet<String> = out.iter().map(|s| s.id.clone()).collect();

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        for spec in CRAFTSUITE_DIR_SPECS {
            let candidates = [
                root.join(spec.app_dir).join(spec.sub_dir),
                root.join("ArtCraft").join(spec.app_dir).join(spec.sub_dir),
            ];
            for cand in candidates {
                if !cand.is_dir() {
                    continue;
                }
                let key = norm_path(&cand).to_lowercase();
                if !seen_paths.insert(key) {
                    continue;
                }
                let mut final_id = spec.id.to_string();
                let mut suffix = 2usize;
                while !seen_ids.insert(final_id.clone()) {
                    final_id = format!("{}-{suffix}", spec.id);
                    suffix += 1;
                }
                out.push(NativeLibrarySpec {
                    id: final_id,
                    name: spec.name.to_string(),
                    path: cand,
                    priority: spec.priority,
                    default_category: spec.default_category.map(String::from),
                    tags: spec.tags.iter().map(|s| s.to_string()).collect(),
                });
            }
        }
    }
}

/// Discovers ArtCraft / CraftSuite asset directories under the provided application-data roots.
/// Non-existent roots or app subdirectories are skipped safely, and duplicate paths are deduplicated.
#[cfg_attr(not(test), allow(dead_code))]
pub fn discover_craftsuite_in_roots(roots: &[PathBuf]) -> Vec<NativeLibrarySpec> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    discover_craftsuite_in_roots_into(roots, &mut out, &mut seen);
    out
}

/// Auto-discovers native Kdenlive (25/26), EffectCraft, and ArtCraft / CraftSuite user/bundled asset directories.
pub fn discover_native_libraries() -> Vec<NativeLibrarySpec> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut craft_roots: Vec<PathBuf> = Vec::new();

    if cfg!(windows) {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let local_root = PathBuf::from(&local);
            let kden_local = local_root.join("kdenlive");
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
            craft_roots.push(local_root);
        }
        if let Ok(roaming) = std::env::var("APPDATA") {
            let roaming_root = PathBuf::from(&roaming);
            let kden_roaming = roaming_root.join("kdenlive");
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
            let ec_templates = roaming_root.join("EffectCraft").join("Templates");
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
            // Prefer roaming APPDATA before LOCALAPPDATA for CraftSuite discovery
            craft_roots.insert(0, roaming_root);
        }
    } else if cfg!(target_os = "macos") {
        let home = user_home_dir();
        let app_support = home.join("Library").join("Application Support");
        push_if_dir(
            &mut out,
            &mut seen,
            "kdenlive-user",
            "Kdenlive User Data (macOS)",
            app_support.join("kdenlive"),
            40,
            None,
            &["native", "kdenlive"],
        );
        push_if_dir(
            &mut out,
            &mut seen,
            "effectcraft-user",
            "EffectCraft User Templates (macOS)",
            app_support.join("EffectCraft").join("Templates"),
            38,
            Some("motion"),
            &["native", "effectcraft"],
        );
        craft_roots.push(app_support);
    } else {
        let home = user_home_dir();
        let local_share = home.join(".local").join("share");
        push_if_dir(
            &mut out,
            &mut seen,
            "kdenlive-user",
            "Kdenlive User Data (Linux)",
            local_share.join("kdenlive"),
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
            local_share.join("EffectCraft").join("Templates"),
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
        craft_roots.push(local_share);
    }

    // Discover CraftSuite sibling app asset directories (priorities 30..=37, below effectcraft-user=38)
    discover_craftsuite_in_roots_into(&craft_roots, &mut out, &mut seen);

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn make_temp_root(label: &str) -> PathBuf {
        let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "kdenlive_mcp_native_dirs_{label}_{}_{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp root");
        dir
    }

    #[test]
    fn craftsuite_skips_missing_roots_and_dirs() {
        let missing = std::env::temp_dir().join("kdenlive_mcp_does_not_exist_987654321");
        let empty = make_temp_root("empty");

        let found = discover_craftsuite_in_roots(&[missing, empty.clone()]);
        assert!(found.is_empty(), "expected no specs for missing/empty roots");

        let _ = fs::remove_dir_all(&empty);
    }

    #[test]
    fn craftsuite_discovers_all_family_specs_with_expected_categories_and_priorities() {
        let root = make_temp_root("full_family");

        let dirs = [
            "PhotoCraft/Templates",
            "PhotoCraft/Assets",
            "PhotoCraft/Presets",
            "VectorCraft/Templates",
            "VectorCraft/Assets",
            "LightCraft/LUTs",
            "LightCraft/Presets",
            "AniCraft/Templates",
            "SoundCraft/Presets",
            "SoundCraft/Templates",
            "SoundCraft/Audio",
            "DeckCraft/Templates",
            "MaterialCraft/Materials",
            "MaterialCraft/Assets",
            "TextureCraft/Materials",
            "TextureCraft/Assets",
        ];
        for rel in dirs {
            fs::create_dir_all(root.join(rel)).expect("create craftsuite dir");
        }

        let found = discover_craftsuite_in_roots(std::slice::from_ref(&root));
        assert_eq!(found.len(), dirs.len());

        let by_id = |id: &str| -> &NativeLibrarySpec {
            found
                .iter()
                .find(|s| s.id == id)
                .unwrap_or_else(|| panic!("missing spec '{id}'"))
        };

        // LightCraft
        let lc_luts = by_id("lightcraft-luts");
        assert_eq!(lc_luts.default_category.as_deref(), Some("lut"));
        assert_eq!(lc_luts.tags, vec!["native", "craftsuite", "lightcraft"]);
        assert_eq!(by_id("lightcraft-presets").default_category.as_deref(), Some("preset"));

        // SoundCraft
        let sc_audio = by_id("soundcraft-audio");
        assert_eq!(sc_audio.default_category.as_deref(), Some("sfx"));
        assert_eq!(sc_audio.tags, vec!["native", "craftsuite", "soundcraft"]);
        assert_eq!(by_id("soundcraft-presets").default_category, None);
        assert_eq!(by_id("soundcraft-templates").default_category, None);

        // PhotoCraft
        let pc_tpl = by_id("photocraft-templates");
        assert_eq!(pc_tpl.default_category.as_deref(), Some("overlay"));
        assert_eq!(pc_tpl.tags, vec!["native", "craftsuite", "photocraft"]);
        assert_eq!(by_id("photocraft-assets").default_category.as_deref(), Some("overlay"));
        assert_eq!(by_id("photocraft-presets").default_category, None);

        // VectorCraft
        let vc_tpl = by_id("vectorcraft-templates");
        assert_eq!(vc_tpl.default_category.as_deref(), Some("overlay"));
        assert_eq!(vc_tpl.tags, vec!["native", "craftsuite", "vectorcraft"]);
        assert_eq!(by_id("vectorcraft-assets").default_category.as_deref(), Some("overlay"));

        // AniCraft
        let ac_tpl = by_id("anicraft-templates");
        assert_eq!(ac_tpl.default_category.as_deref(), Some("motion"));
        assert_eq!(ac_tpl.tags, vec!["native", "craftsuite", "anicraft"]);

        // DeckCraft
        let dc_tpl = by_id("deckcraft-templates");
        assert_eq!(dc_tpl.default_category, None);
        assert_eq!(dc_tpl.tags, vec!["native", "craftsuite", "deckcraft"]);

        // MaterialCraft & TextureCraft
        let mc_mat = by_id("materialcraft-materials");
        assert_eq!(mc_mat.default_category.as_deref(), Some("model"));
        assert_eq!(mc_mat.tags, vec!["native", "craftsuite", "materialcraft"]);
        assert_eq!(by_id("materialcraft-assets").default_category.as_deref(), Some("model"));

        let tc_mat = by_id("texturecraft-materials");
        assert_eq!(tc_mat.default_category.as_deref(), Some("model"));
        assert_eq!(tc_mat.tags, vec!["native", "craftsuite", "texturecraft"]);
        assert_eq!(by_id("texturecraft-assets").default_category.as_deref(), Some("model"));

        // All CraftSuite priorities must stay cleanly below effectcraft-user (38) and above kdenlive-bundled (25)
        for spec in &found {
            assert!(
                (30..=37).contains(&spec.priority),
                "spec '{}' priority {} outside 30..=37",
                spec.id,
                spec.priority
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn craftsuite_deduplicates_duplicate_roots_and_disambiguates_distinct_roots() {
        let root_a = make_temp_root("dedup_a");
        let root_b = make_temp_root("dedup_b");

        fs::create_dir_all(root_a.join("LightCraft").join("LUTs")).expect("create a");
        fs::create_dir_all(root_b.join("LightCraft").join("LUTs")).expect("create b");
        fs::create_dir_all(root_a.join("AniCraft").join("Templates")).expect("create ani");

        // Passing root_a twice must deduplicate identical paths; root_b is distinct so both are kept with unique IDs.
        let found = discover_craftsuite_in_roots(&[root_a.clone(), root_a.clone(), root_b.clone()]);
        assert_eq!(found.len(), 3);

        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"lightcraft-luts"));
        assert!(ids.contains(&"lightcraft-luts-2"));
        assert!(ids.contains(&"anicraft-templates"));

        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }
}
