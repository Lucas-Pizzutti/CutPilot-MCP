use super::{dispatch, project::select_video_dimensions, select_video_fps};
use serde_json::json;
use std::fs;
use uuid::Uuid;

fn temp_proj_path(tag: &str) -> String {
    std::env::temp_dir()
        .join(format!(
            "kdenlive_test_{tag}_{}.kdenlive",
            Uuid::new_v4().simple()
        ))
        .to_string_lossy()
        .into_owned()
}

#[test]
fn frame_exact_add_trim_split_remove_workflow() {
    let proj_path = temp_proj_path("frames");
    let dummy_media =
        std::env::temp_dir().join(format!("kdenlive_dummy_{}.mp4", Uuid::new_v4().simple()));
    fs::write(&dummy_media, b"").unwrap();
    let dummy_str = dummy_media.to_string_lossy().into_owned();

    dispatch(
        "kdenlive_create_project",
        &json!({
            "project_path": proj_path,
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "overwrite": true
        }),
    )
    .unwrap();

    let imp = dispatch(
        "kdenlive_import_media",
        &json!({
            "project_path": proj_path,
            "media_path": dummy_str,
            "duration_seconds": 10.0
        }),
    )
    .unwrap();
    let pid = imp["producer_id"].as_str().unwrap().to_string();

    // Add full 10s clip -> frames 0..=299 (300 frames)
    let added = dispatch(
        "kdenlive_add_clip",
        &json!({
            "project_path": proj_path,
            "track": "V1",
            "producer_id": pid
        }),
    )
    .unwrap();
    assert_eq!(added["in"], "0");
    assert_eq!(added["out"], "299");
    assert_eq!(added["duration_s"], 10.0);

    // Trim only in_tc to 2.0s -> out must remain 299 (exact 240 frames = 8.0s)
    let trimmed = dispatch(
        "kdenlive_trim_clip",
        &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "in_tc": 2.0
        }),
    )
    .unwrap();
    assert_eq!(trimmed["in"], "60");
    assert_eq!(trimmed["out"], "299");
    assert_eq!(trimmed["duration_s"], 8.0);

    // Split 3.0s into the trimmed clip -> first: 60..=149 (3.0s), second: 150..=299 (5.0s)
    let split = dispatch(
        "kdenlive_split_clip",
        &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "split_at": 3.0,
            "relative_to_clip": true
        }),
    )
    .unwrap();
    assert_eq!(split["split_frame"], 150);
    assert_eq!(split["first_duration_s"], 3.0);
    assert_eq!(split["second_duration_s"], 5.0);

    // Remove first clip with ripple=false -> replaced with exact 90-frame blank, total stays 8.0s
    let rem = dispatch(
        "kdenlive_remove_clip",
        &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "ripple": false
        }),
    )
    .unwrap();
    assert_eq!(rem["status"], "replaced_with_blank");

    let insp = dispatch(
        "kdenlive_inspect_project",
        &json!({ "project_path": proj_path }),
    )
    .unwrap();
    assert_eq!(insp["total_duration_s"], 8.0);
    assert_eq!(insp["tracks"][0]["entries"][0]["length"], "90");
    assert_eq!(insp["tracks"][0]["entries"][1]["in_frame"], 150);
    assert_eq!(insp["tracks"][0]["entries"][1]["out_frame"], 299);

    let _ = fs::remove_file(&proj_path);
    let _ = fs::remove_file(&dummy_media);
}

#[test]
fn keyframes_offset_by_clip_in_frame_and_unclipped_by_default() {
    let proj_path = temp_proj_path("kf");
    let dummy_media =
        std::env::temp_dir().join(format!("kdenlive_kf_dummy_{}.mp4", Uuid::new_v4().simple()));
    fs::write(&dummy_media, b"").unwrap();
    let dummy_str = dummy_media.to_string_lossy().into_owned();

    dispatch(
        "kdenlive_create_project",
        &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        }),
    )
    .unwrap();
    let imp = dispatch(
        "kdenlive_import_media",
        &json!({
            "project_path": proj_path, "media_path": dummy_str, "duration_seconds": 10.0
        }),
    )
    .unwrap();
    let pid = imp["producer_id"].as_str().unwrap().to_string();
    dispatch("kdenlive_add_clip", &json!({
        "project_path": proj_path, "track": "V1", "producer_id": pid, "in_tc": 5.0, "out_tc": 9.0
    })).unwrap();

    let kf = dispatch(
        "kdenlive_add_keyframes",
        &json!({
            "project_path": proj_path,
            "track": "V1",
            "entry_index": 0,
            "mlt_service": "brightness",
            "property": "level",
            "keyframes": [
                { "time_tc": 0.0, "value": 0.0 },
                { "time_tc": 1.0, "value": 1.0 }
            ]
        }),
    )
    .unwrap();
    assert_eq!(kf["base_frame_offset"], 150);
    assert_eq!(kf["expression"], "150=0.0;180=1.0");

    let insp = dispatch(
        "kdenlive_inspect_project",
        &json!({ "project_path": proj_path }),
    )
    .unwrap();
    let fd = &insp["tracks"][0]["entries"][0]["filter_details"][0];
    assert!(fd["in"].is_null());
    assert!(fd["out"].is_null());

    let _ = fs::remove_file(&proj_path);
    let _ = fs::remove_file(&dummy_media);
}

#[test]
fn subtitles_overlapping_do_not_accumulate_drift() {
    let proj_path = temp_proj_path("srt");
    let srt_path =
        std::env::temp_dir().join(format!("kdenlive_test_{}.srt", Uuid::new_v4().simple()));
    let srt_content = "1\n00:00:01,000 --> 00:00:04,000\nPrimeira\n\n\
                       2\n00:00:03,500 --> 00:00:06,000\nSegunda sobreposta\n\n\
                       3\n00:00:07,000 --> 00:00:09,000\nTerceira no tempo certo\n";
    fs::write(&srt_path, srt_content).unwrap();

    dispatch(
        "kdenlive_create_project",
        &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        }),
    )
    .unwrap();

    let res = dispatch(
        "kdenlive_import_subtitles",
        &json!({
            "project_path": proj_path,
            "srt_path": srt_path.to_string_lossy(),
            "track": "V2"
        }),
    )
    .unwrap();
    assert_eq!(res["cues_imported"], 3);
    assert_eq!(res["adjusted_overlaps"], 1);

    let insp = dispatch(
        "kdenlive_inspect_project",
        &json!({ "project_path": proj_path }),
    )
    .unwrap();
    let v2_entries = insp["tracks"][1]["entries"].as_array().unwrap();
    let third_entry = v2_entries
        .iter()
        .filter(|e| e["type"] == "entry")
        .nth(2)
        .unwrap();
    assert!((third_entry["start_s"].as_f64().unwrap() - 7.0).abs() < 0.05);
    assert!((third_entry["end_s"].as_f64().unwrap() - 9.0).abs() < 0.05);

    let _ = fs::remove_file(&proj_path);
    let _ = fs::remove_file(&srt_path);
}

#[test]
fn vfr_fps_and_rotation_helpers_prefer_sane_values() {
    let vfr_stream = json!({
        "r_frame_rate": "90000/1",
        "avg_frame_rate": "30000/1001",
        "width": 1920,
        "height": 1080,
        "effective_width": 1080,
        "effective_height": 1920
    });
    assert_eq!(select_video_fps(&vfr_stream), Some((30000, 1001)));
    assert_eq!(
        select_video_dimensions(&vfr_stream),
        (Some(1080), Some(1920))
    );
}

#[test]
fn overlap_position_sets_adjusted_flag() {
    let proj_path = temp_proj_path("overlap");
    let dummy_media =
        std::env::temp_dir().join(format!("kdenlive_ov_dummy_{}.mp4", Uuid::new_v4().simple()));
    fs::write(&dummy_media, b"").unwrap();
    let dummy_str = dummy_media.to_string_lossy().into_owned();

    dispatch(
        "kdenlive_create_project",
        &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        }),
    )
    .unwrap();
    let imp = dispatch(
        "kdenlive_import_media",
        &json!({
            "project_path": proj_path, "media_path": dummy_str, "duration_seconds": 5.0
        }),
    )
    .unwrap();
    let pid = imp["producer_id"].as_str().unwrap().to_string();

    dispatch(
        "kdenlive_add_clip",
        &json!({
            "project_path": proj_path, "track": "V1", "producer_id": pid
        }),
    )
    .unwrap();

    let second = dispatch(
        "kdenlive_add_clip",
        &json!({
            "project_path": proj_path, "track": "V1", "producer_id": pid, "position_tc": 1.0
        }),
    )
    .unwrap();
    assert_eq!(second["position_adjusted"], true);
    assert_eq!(second["actual_start_s"], 5.0);
    assert!(second.get("warning").is_some());

    let _ = fs::remove_file(&proj_path);
    let _ = fs::remove_file(&dummy_media);
}

#[test]
fn batch_edit_commits_atomically_and_rolls_back_on_error() {
    let proj_path = temp_proj_path("batch");
    let dummy_media = std::env::temp_dir().join(format!(
        "kdenlive_batch_dummy_{}.mp4",
        Uuid::new_v4().simple()
    ));
    fs::write(&dummy_media, b"").unwrap();
    let dummy_str = dummy_media.to_string_lossy().into_owned();

    dispatch(
        "kdenlive_create_project",
        &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        }),
    )
    .unwrap();

    // Successful multi-op batch
    let ok = dispatch("kdenlive_batch_edit", &json!({
        "project_path": proj_path,
        "operations": [
            { "tool": "kdenlive_import_media", "arguments": { "media_path": dummy_str, "duration_seconds": 10.0 } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "producer_id": "producer1" } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "A1", "producer_id": "producer1" } },
            { "tool": "kdenlive_add_fade", "arguments": { "track": "V1", "entry_index": 0, "fade_in_s": 0.5, "fade_out_s": 0.5 } },
            { "tool": "kdenlive_add_marker", "arguments": { "time_tc": 5.0, "comment": "Metade" } }
        ]
    })).unwrap();
    assert_eq!(ok["operations_succeeded"], 5);
    assert_eq!(ok["operations_failed"], 0);
    assert_eq!(ok["timeline_duration_s"], 10.0);

    // Failing batch must rollback completely (marker "NaoSalvo" must NOT persist)
    let before_xml = fs::read_to_string(&proj_path).unwrap();
    let err = dispatch(
        "kdenlive_batch_edit",
        &json!({
            "project_path": proj_path,
            "operations": [
                { "tool": "kdenlive_add_marker", "arguments": { "time_tc": 2.0, "comment": "NaoSalvo" } },
                { "tool": "kdenlive_split_clip", "arguments": { "track": "V1", "entry_index": 99, "split_at": 1.0 } }
            ]
        }),
    );
    assert!(err.is_err());
    let after_xml = fs::read_to_string(&proj_path).unwrap();
    assert_eq!(before_xml, after_xml);

    let _ = fs::remove_file(&proj_path);
    let _ = fs::remove_file(&dummy_media);
}

#[test]
fn linked_av_operations_keep_video_and_audio_in_sync() {
    let proj_path = temp_proj_path("linked");
    let dummy_media = std::env::temp_dir().join(format!(
        "kdenlive_link_dummy_{}.mp4",
        Uuid::new_v4().simple()
    ));
    fs::write(&dummy_media, b"").unwrap();
    let dummy_str = dummy_media.to_string_lossy().into_owned();

    dispatch(
        "kdenlive_create_project",
        &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        }),
    )
    .unwrap();
    dispatch("kdenlive_batch_edit", &json!({
        "project_path": proj_path,
        "operations": [
            { "tool": "kdenlive_import_media", "arguments": { "media_path": dummy_str, "duration_seconds": 10.0 } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "producer_id": "producer1" } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "A1", "producer_id": "producer1" } }
        ]
    })).unwrap();

    // Split V1 with auto_link=true -> A1 splits at the exact same frame
    let sp = dispatch("kdenlive_split_clip", &json!({
        "project_path": proj_path, "track": "V1", "entry_index": 0, "split_at": 4.0, "auto_link": true
    })).unwrap();
    assert_eq!(sp["linked_results"].as_array().unwrap().len(), 1);
    assert_eq!(sp["linked_results"][0]["track"], "track_a1");

    // Trim V1 entry 0 with auto_link=true -> A1 entry 0 trims too
    let tr = dispatch("kdenlive_trim_clip", &json!({
        "project_path": proj_path, "track": "V1", "entry_index": 0, "in_tc": 1.0, "auto_link": true
    })).unwrap();
    assert_eq!(tr["linked_results"][0]["in"], "30");
    assert_eq!(tr["linked_results"][0]["out"], "119");

    // Remove V1 entry 0 with ripple=true & auto_link=true -> both V1 and A1 end up with 1 clip (6.0s)
    let rm = dispatch("kdenlive_remove_clip", &json!({
        "project_path": proj_path, "track": "V1", "entry_index": 0, "ripple": true, "auto_link": true
    })).unwrap();
    assert_eq!(rm["linked_results"][0]["status"], "removed_ripple");

    let insp = dispatch(
        "kdenlive_inspect_project",
        &json!({ "project_path": proj_path }),
    )
    .unwrap();
    assert_eq!(insp["tracks"][0]["duration_s"], 6.0);
    assert_eq!(insp["tracks"][2]["duration_s"], 6.0);

    let _ = fs::remove_file(&proj_path);
    let _ = fs::remove_file(&dummy_media);
}

#[test]
fn crud_tracks_filters_transitions_markers_and_titles() {
    let proj_path = temp_proj_path("crud");
    dispatch("kdenlive_create_project", &json!({
        "project_path": proj_path, "fps_num": 30, "fps_den": 1, "video_tracks": 2, "audio_tracks": 2, "overwrite": true
    })).unwrap();

    // Add track V3, set state (rename + hide + lock), add custom transition referencing V3, then remove V2 and verify reindexing!
    let t3 = dispatch(
        "kdenlive_add_track",
        &json!({ "project_path": proj_path, "name": "Overlay3", "is_audio": false }),
    )
    .unwrap();
    let t3_id = t3["track_id"].as_str().unwrap().to_string();
    let st = dispatch("kdenlive_set_track_state", &json!({
        "project_path": proj_path, "track": t3_id, "name": "V3_Top", "hidden": true, "locked": true
    })).unwrap();
    assert_eq!(st["hidden"], true);
    assert_eq!(st["locked"], true);

    // Add & remove transition
    let tr = dispatch("kdenlive_add_transition", &json!({
        "project_path": proj_path, "mlt_service": "luma", "a_track": 0, "b_track": 1, "in_tc": 0.0, "out_tc": 1.0
    })).unwrap();
    let tr_id = tr["transition_id"].as_str().unwrap().to_string();
    let tr_rm = dispatch(
        "kdenlive_remove_transition",
        &json!({
            "project_path": proj_path, "transition_id": tr_id
        }),
    )
    .unwrap();
    assert_eq!(tr_rm["removed_count"], 1);

    // Remove V2 (tractor index 1): remaining tracks re-index cleanly & validate passes with 0 errors
    let rm_t = dispatch(
        "kdenlive_remove_track",
        &json!({ "project_path": proj_path, "track": "V2" }),
    )
    .unwrap();
    assert_eq!(rm_t["removed_tractor_index"], 1);

    // Add & update filter preserving position
    let f1 = dispatch("kdenlive_add_filter", &json!({
        "project_path": proj_path, "track": "V1", "mlt_service": "brightness", "params": { "level": 1.1 }
    })).unwrap();
    let f1_id = f1["filter_id"].as_str().unwrap().to_string();
    dispatch("kdenlive_add_filter", &json!({
        "project_path": proj_path, "track": "V1", "mlt_service": "avfilter.eq", "params": { "av.contrast": 1.2 }
    })).unwrap();
    let upd = dispatch("kdenlive_update_filter", &json!({
        "project_path": proj_path, "track": "V1", "filter_id": f1_id, "params": { "level": 1.35 }, "in_tc": 1.0
    })).unwrap();
    assert_eq!(upd["status"], "filter_updated");

    // Add & update title
    let title = dispatch(
        "kdenlive_add_title",
        &json!({
            "project_path": proj_path, "track": "V1", "text": "Titulo Inicial", "duration": 2.0
        }),
    )
    .unwrap();
    let t_pid = title["producer_id"].as_str().unwrap().to_string();
    let t_upd = dispatch("kdenlive_update_title", &json!({
        "project_path": proj_path, "producer_id": t_pid, "text": "Titulo Editado", "font_size": 80
    })).unwrap();
    assert_eq!(t_upd["text"], "Titulo Editado");

    // Add & remove marker
    dispatch(
        "kdenlive_add_marker",
        &json!({ "project_path": proj_path, "time_tc": 1.0, "comment": "Intro" }),
    )
    .unwrap();
    dispatch(
        "kdenlive_add_marker",
        &json!({ "project_path": proj_path, "time_tc": 2.0, "comment": "Fim" }),
    )
    .unwrap();
    let m_rm = dispatch(
        "kdenlive_remove_marker",
        &json!({ "project_path": proj_path, "comment": "Intro" }),
    )
    .unwrap();
    assert_eq!(m_rm["removed_count"], 1);

    let val = dispatch(
        "kdenlive_validate_project",
        &json!({ "project_path": proj_path }),
    )
    .unwrap();
    assert_eq!(val["valid"], true);
    assert_eq!(val["error_count"], 0);

    let _ = fs::remove_file(&proj_path);
}

#[test]
fn fade_transform_duck_audio_and_validator_work() {
    let proj_path = temp_proj_path("vfx2");
    let dummy_media = std::env::temp_dir().join(format!(
        "kdenlive_vfx2_dummy_{}.mp4",
        Uuid::new_v4().simple()
    ));
    fs::write(&dummy_media, b"").unwrap();
    let dummy_str = dummy_media.to_string_lossy().into_owned();

    dispatch("kdenlive_create_project", &json!({
        "project_path": proj_path, "width": 1920, "height": 1080, "fps_num": 30, "fps_den": 1, "overwrite": true
    })).unwrap();
    dispatch("kdenlive_batch_edit", &json!({
        "project_path": proj_path,
        "operations": [
            { "tool": "kdenlive_import_media", "arguments": { "media_path": dummy_str, "duration_seconds": 10.0 } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "producer_id": "producer1" } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "A2", "producer_id": "producer1" } }
        ]
    })).unwrap();

    // Video fade
    let fade = dispatch("kdenlive_add_fade", &json!({
        "project_path": proj_path, "track": "V1", "entry_index": 0, "fade_in_s": 1.0, "fade_out_s": 1.0
    })).unwrap();
    assert_eq!(fade["mlt_service"], "brightness");
    assert_eq!(fade["expression"], "0=0;30=1.000;269=1.000;299=0");

    // PiP bottom_right transform
    let pip = dispatch("kdenlive_transform_clip", &json!({
        "project_path": proj_path, "track": "V1", "entry_index": 0, "scale": 0.25, "anchor": "bottom_right", "margin": 40.0
    })).unwrap();
    assert_eq!(pip["width"], 480);
    assert_eq!(pip["height"], 270);
    assert_eq!(pip["x"], 1400);
    assert_eq!(pip["y"], 770);

    // Duck audio with explicit speech segments (MLT volume.level uses dB: 1.0 -> 0.00 dB, 0.2 -> -13.98 dB)
    let duck = dispatch(
        "kdenlive_duck_audio",
        &json!({
            "project_path": proj_path,
            "music_track": "A2",
            "entry_index": 0,
            "speech_segments": [
                { "start_s": 2.0, "end_s": 5.0 },
                { "start_s": 7.0, "end_s": 9.0 }
            ],
            "normal_volume": 1.0,
            "duck_volume": 0.2
        }),
    )
    .unwrap();
    assert_eq!(duck["speech_windows_count"], 2);
    assert!(duck["expression"].as_str().unwrap().contains("=-13.98"));
    assert_eq!(duck["normal_db"], 0.0);
    assert_eq!(duck["duck_db"], -13.98);

    // Audio fade uses dB (-70.00 dB silence -> 0.00 dB unity -> -70.00 dB silence)
    let afade = dispatch("kdenlive_add_fade", &json!({
        "project_path": proj_path, "track": "A2", "entry_index": 0, "fade_in_s": 1.0, "fade_out_s": 1.0
    })).unwrap();
    assert_eq!(afade["mlt_service"], "volume");
    assert_eq!(afade["expression"], "0=-70.00;30=0.00;269=0.00;299=-70.00");

    // Validator detects unsafe loudnorm warning + missing media error after removing dummy file
    dispatch(
        "kdenlive_add_filter",
        &json!({
            "project_path": proj_path, "track": "A2", "mlt_service": "avfilter.loudnorm"
        }),
    )
    .unwrap();
    let _ = fs::remove_file(&dummy_media);
    let val = dispatch(
        "kdenlive_validate_project",
        &json!({ "project_path": proj_path }),
    )
    .unwrap();
    assert_eq!(val["valid"], false);
    assert!(val["error_count"].as_u64().unwrap() >= 1);
    assert!(val["warning_count"].as_u64().unwrap() >= 1);

    let _ = fs::remove_file(&proj_path);
}

#[test]
fn add_clip_inserts_into_free_internal_blank_without_shifting_later_clips() {
    let proj_path = temp_proj_path("blank_insert");
    let dummy_media = std::env::temp_dir().join(format!(
        "kdenlive_blank_dummy_{}.mp4",
        Uuid::new_v4().simple()
    ));
    fs::write(&dummy_media, b"").unwrap();
    let dummy_str = dummy_media.to_string_lossy().into_owned();

    dispatch(
        "kdenlive_create_project",
        &json!({
            "project_path": proj_path, "fps_num": 30, "fps_den": 1, "overwrite": true
        }),
    )
    .unwrap();
    let imp = dispatch(
        "kdenlive_import_media",
        &json!({
            "project_path": proj_path, "media_path": dummy_str, "duration_seconds": 10.0
        }),
    )
    .unwrap();
    let pid = imp["producer_id"].as_str().unwrap().to_string();

    // Place first clip on V2 starting at 5.0s (leaving a free 0..5s blank)
    let first = dispatch(
        "kdenlive_add_clip",
        &json!({
            "project_path": proj_path, "track": "V2", "producer_id": pid,
            "in_tc": 0.0, "out_tc": 3.0, "position_tc": 5.0
        }),
    )
    .unwrap();
    assert_eq!(first["actual_start_s"], 5.0);
    assert_eq!(first["position_adjusted"], false);

    // Insert a 3.0s clip into the free 0.5..3.5s blank gap BEFORE the 5.0s clip
    let inserted = dispatch(
        "kdenlive_add_clip",
        &json!({
            "project_path": proj_path, "track": "V2", "producer_id": pid,
            "in_tc": 0.0, "out_tc": 3.0, "position_tc": 0.5
        }),
    )
    .unwrap();
    assert_eq!(inserted["position_adjusted"], false);
    assert_eq!(inserted["actual_start_s"], 0.5);
    assert!(inserted.get("warning").is_none());

    // Verify existing clip stayed at exact 5.0s and track duration remained 8.0s
    let insp = dispatch(
        "kdenlive_inspect_project",
        &json!({ "project_path": proj_path, "track": "V2" }),
    )
    .unwrap();
    let v2 = &insp["tracks"][0];
    assert_eq!(v2["duration_s"], 8.0);
    let clips: Vec<f64> = v2["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "entry")
        .map(|e| e["start_s"].as_f64().unwrap())
        .collect();
    assert_eq!(clips, vec![0.5, 5.0]);

    // Overlapping an occupied entry still falls back to appending with position_adjusted=true
    let overlap = dispatch(
        "kdenlive_add_clip",
        &json!({
            "project_path": proj_path, "track": "V2", "producer_id": pid,
            "in_tc": 0.0, "out_tc": 2.0, "position_tc": 1.0
        }),
    )
    .unwrap();
    assert_eq!(overlap["position_adjusted"], true);
    assert_eq!(overlap["actual_start_s"], 8.0);

    let _ = fs::remove_file(&proj_path);
    let _ = fs::remove_file(&dummy_media);
}

#[test]
fn transcript_json_with_utf8_bom_parses_cleanly() {
    let bom_json = std::env::temp_dir().join(format!(
        "kdenlive_bom_transcript_{}.json",
        Uuid::new_v4().simple()
    ));
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(
        br#"{"language":"pt","segments":[{"id":0,"start":0.0,"end":4.0,"text":"Cenario colorido cinematografico com transicao."}]}"#,
    );
    fs::write(&bom_json, bytes).unwrap();

    let res = dispatch(
        "kdenlive_suggest_broll",
        &json!({
            "transcript_json_path": bom_json.to_str().unwrap(),
            "apply": false,
            "top_n": 2
        }),
    )
    .unwrap();
    assert!(res.get("suggestions").is_some());
    let _ = fs::remove_file(&bom_json);
}
