#![recursion_limit = "256"]
#![allow(dead_code)]
// O servidor é um binário. Reutilize seus módulos com contexto MCP inativo.
#[path = "../src/craftsuite.rs"]
mod craftsuite;
#[path = "../src/effectcraft.rs"]
mod effectcraft;
#[path = "../src/effectcraft_lifecycle.rs"]
mod effectcraft_lifecycle;
#[path = "../src/effects.rs"]
mod effects;
#[path = "../src/env.rs"]
mod env;
#[path = "../src/error.rs"]
mod error;
#[path = "../src/library/mod.rs"]
mod library;
#[path = "../src/media.rs"]
mod media;
#[path = "../src/mlt.rs"]
mod mlt;
#[path = "../src/phase2.rs"]
mod phase2;
#[path = "../src/timecode.rs"]
mod timecode;
#[path = "../src/tools"]
mod tools {
    mod args;
    mod clips;
    mod filters;
    mod project;
    use crate::wave5::project_op;
    pub(crate) use args::*;
    pub(crate) use clips::{append_clip_entry, import_media_internal};
    pub(crate) use filters::{
        parse_blend_mode, push_filter_to_target, push_filter_to_target_frames,
    };
    pub(crate) use project::select_video_fps;
}
#[path = "../src/wave5.rs"]
mod wave5;
use serde_json::{json, Value};
use std::sync::{atomic::AtomicBool, Arc};
fn current_cancel_flag() -> Option<Arc<AtomicBool>> {
    None
}
fn is_cancelled() -> bool {
    false
}
fn emit_progress(_: f64, _: Option<f64>, _: Option<&str>) {}

#[test]
fn registry() {
    let all = wave5::tool_schemas();
    assert_eq!(all.len(), 7);
    for t in all {
        let name = t["name"].as_str().unwrap();
        assert!(wave5::project_op(name).is_some());
        assert!(wave5::tool_annotation_flags(name).is_some());
        assert!(!t.to_string().contains(":{}"));
    }
    assert!(wave5::dispatch("unknown", &json!({})).is_none());
}
fn project() -> mlt::MltProject {
    mlt::MltProject::create_new(
        std::env::temp_dir().join(format!("wave5-{}.kdenlive", uuid::Uuid::new_v4())),
        1280,
        720,
        30,
        1,
        709,
        None,
        3,
        2,
    )
}
fn apply(p: &mut mlt::MltProject, name: &str, a: Value) -> Value {
    wave5::project_op(&format!("kdenlive_{name}")).unwrap()(p, &a).unwrap()
}
fn pair(p: &mut mlt::MltProject) {
    let (pid, ..) = tools::import_media_internal(p, "source.mp4", Some(10.), None).unwrap();
    for t in ["V1", "A1"] {
        let id = p.resolve_track_id(t).unwrap();
        for i in 1..=2 {
            tools::append_clip_entry(p, &id, &pid, i as f64, i as f64 + 1., None).unwrap();
        }
    }
}
#[test]
fn transcript_merges_and_keeps_sync() {
    let mut p = project();
    pair(&mut p);
    let tmp = craftsuite::Scratch::new(&std::env::temp_dir()).unwrap();
    let path = tmp.0.join("words.json");
    std::fs::write(
        &path,
        json!({"segments":[{"words":[{"word":" Um,","start":0.2,"end":0.4}]}]}).to_string(),
    )
    .unwrap();
    let mut args = json!({"transcript_json_path":path,"remove_fillers":true,"remove_ranges":[{"start_s":0.3,"end_s":0.6}],"dry_run":true});
    let before = mlt::serialize_xml(&p.root).unwrap();
    let plan = apply(&mut p, "edit_by_transcript", args.clone());
    assert_eq!(plan["removed_frames"], json!([[6, 18]]));
    assert_eq!(before, mlt::serialize_xml(&p.root).unwrap());
    args["dry_run"] = json!(false);
    apply(&mut p, "edit_by_transcript", args);
    for t in ["V1", "A1"] {
        let id = p.resolve_track_id(t).unwrap();
        assert!((p.playlist_duration(&id) - 1.6).abs() < 0.001);
    }
    assert_eq!(
        mlt::serialize_xml(&p.root)
            .unwrap()
            .matches(">volume<")
            .count(),
        2
    );
}
#[test]
fn jl_consumes_neighbor_only_on_audio() {
    for (kind, i) in [("j_cut", 1), ("l_cut", 0)] {
        let mut p = project();
        pair(&mut p);
        apply(
            &mut p,
            "add_jl_cut",
            json!({"kind":kind,"offset_s":0.2,"track":"V1","audio_track":"A1","entry_index":i}),
        );
        for (t, n) in [("A1", if i == 1 { 24 } else { 36 }), ("V1", 30)] {
            let id = p.resolve_track_id(t).unwrap();
            assert_eq!(
                phase2::capture_entry_fingerprint(&p, &id, 1)
                    .unwrap()
                    .start_f,
                n
            );
            assert_eq!(p.playlist_duration(&id), 2.);
        }
    }
}
#[test]
fn vad_hold_delay_and_wide() {
    let a = vec![0.3, 0.3, 0., 0., 0., 0.3, 0.3, 0.3];
    let b = vec![0., 0., 0.2, 0.2, 0.2, 0.2, 0.2, 0.2];
    assert_eq!(
        wave5::decisions(&[a, b], true, 3, 1),
        vec![(0, 0), (3, 1), (6, 2)]
    );
}
#[test]
fn masks_beats_and_craft_plans() {
    let tmp = craftsuite::Scratch::new(&std::env::temp_dir()).unwrap();
    let mut p = project();
    p.path = tmp.0.join("p.kdenlive");
    let path = tmp.0.join("a.png");
    std::fs::write(&path, b"fixture").unwrap();
    let result = apply(
        &mut p,
        "assemble_on_beats",
        json!({"media_paths":[path],"beat_times_s":[0,0.1,1,2],"transition_s":0.1}),
    );
    assert_eq!(result["clips"].as_array().unwrap().len(), 2);
    for shape in ["rect", "circle", "vignette"] {
        let result = apply(&mut p, "add_mask", json!({"shape":shape,"entry_index":0}));
        assert_eq!(result["filters"][0][0], "mask_start");
        assert_eq!(result["filters"][2][0], "mask_apply");
    }
    p.save().unwrap();
    let before = std::fs::read(&p.path).unwrap();
    for name in [
        "kdenlive_import_design_overlay",
        "kdenlive_apply_film_emulation",
    ] {
        let plan=craftsuite::dispatch(name,&json!({"project_path":p.path,"dry_run":true,"media_path":path,"design_path":path,"install_mode":"portable"})).unwrap().unwrap();
        assert_eq!(plan["dry_run"], true);
    }
    assert_eq!(before, std::fs::read(&p.path).unwrap());
}
#[test]
fn brands_round_trip() {
    let tmp = craftsuite::Scratch::new(&std::env::temp_dir()).unwrap();
    let kit = json!({"font":"Inter","palette":["#112233"],"target_lufs":-16});
    let call = |action: &str| {
        wave5::brand(&tmp.0, &json!({"action":action,"id":"test","kit":kit})).unwrap()
    };
    call("save");
    assert_eq!(call("get")["kit"], kit);
    assert_eq!(call("list")["ids"], json!(["test"]));
    call("delete");
    assert_eq!(call("list")["ids"], json!([]));
    assert!(wave5::brand(&tmp.0, &json!({"action":"delete","id":"../test"})).is_err());
}
#[test]
fn multicam_pcm_splits_video_only() {
    let tmp = craftsuite::Scratch::new(&std::env::temp_dir()).unwrap();
    let mut p = project();
    for cam in 1..=2 {
        let path = tmp.0.join(format!("mic{cam}.wav"));
        let mut wav = b"RIFF".to_vec();
        wav.extend(32036u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend(32000u32.to_le_bytes());
        for i in 0..16000 {
            let active = (i < 8000) == (cam == 1);
            wav.extend(
                (if active {
                    if i % 2 == 0 {
                        9000i16
                    } else {
                        -9000
                    }
                } else {
                    0
                })
                .to_le_bytes(),
            )
        }
        std::fs::write(&path, wav).unwrap();
        for (name, file) in [
            (format!("A{cam}"), mlt::norm_path(&path)),
            (format!("V{cam}"), format!("cam{cam}.mp4")),
        ] {
            let (pid, ..) = tools::import_media_internal(&mut p, &file, Some(2.), None).unwrap();
            let id = p.resolve_track_id(&name).unwrap();
            tools::append_clip_entry(&mut p, &id, &pid, 0., 2., None).unwrap();
        }
    }
    let args = json!({"audio_tracks":["A1","A2"],"video_tracks":["V1","V2"],"min_hold_s":0.5,"l_cut_s":0.2});
    let result = apply(&mut p, "auto_switch_multicam", args);
    assert_eq!(result["cuts"][1]["start_frame"], 36);
    for t in ["A1", "A2", "V1", "V2"] {
        let id = p.resolve_track_id(t).unwrap();
        assert_eq!(p.playlist_duration(&id), 2.);
        assert_eq!(
            p.playlist_mut(&id).unwrap().playlist_item_indices().len(),
            if t.starts_with('A') { 1 } else { 2 }
        );
    }
}
