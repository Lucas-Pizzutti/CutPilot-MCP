include!("fixtures/stdio.rs");

fn session(args: &[&str]) -> McpClient {
    let mut c = if args.is_empty() {
        McpClient::spawn()
    } else {
        McpClient::spawn_args(&[], args)
    };
    c.request(1, "initialize", json!({"protocolVersion":"2025-06-18"}));
    c.notify("notifications/initialized", None);
    c
}
#[test]
fn gui_round_trip() {
    for xml in [
        include_str!("fixtures/gui/24.kdenlive"),
        include_str!("fixtures/gui/25.kdenlive"),
        include_str!("fixtures/gui/26.kdenlive"),
    ] {
        let t = TempDir::new("golden");
        let p = t.write_file("project.kdenlive", xml.as_bytes());
        let tx = t.write_file(
            "speech.json",
            br#"{"segments":[{"words":[{"word":"hum","start":2,"end":3}]}]}"#,
        );
        let mut c = session(&[]);
        c.call_tool_ok(2,"kdenlive_manage_sequences",json!({"project_path":p,"action":"create","name":"Select","from_track":"V1","out_tc":1}));
        c.call_tool_ok(3,"kdenlive_edit_by_transcript",json!({"project_path":p,"track":"V1","auto_link":false,"remove_fillers":true,"transcript_json_path":tx}));
        let list = c.call_tool_ok(
            4,
            "kdenlive_manage_sequences",
            json!({"project_path":p,"action":"list"}),
        );
        assert!(list.to_string().contains("Select"), "{list}");
        let saved = fs::read_to_string(&p).unwrap();
        for marker in [
            "qimage",
            "glaxnimate",
            "timeremap",
            "0=0;29=0.75",
            "avfilter.lut3d",
            "neutral.cube",
            "kdenlive:projectTractor",
            "motion.rawr",
        ] {
            assert!(saved.contains(marker), "{marker}");
        }
        assert_eq!(
            saved.matches("<tractor ").count(),
            xml.matches("<tractor ").count() + 1
        );
        assert!(saved.matches("producer=\"still\"").count() >= 3);
        assert!(!saved.contains("<tractor id=\"tractor4\" in=\"00:00:00.000\" out=\"0\""));
        c.call_tool_ok(5, "kdenlive_inspect_project", json!({"project_path":p}));
    }
}
#[test]
fn app_stdio_and_minimal() {
    let t = TempDir::new("app");
    let p = t.join("timeline.kdenlive");
    let mut c = session(&[]);
    c.call_tool_ok(2, "kdenlive_create_project", json!({"project_path":p}));
    let tools = c.request(3, "tools/list", json!({}));
    let ui = "kdenlive_open_timeline_ui";
    let entry = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == ui)
        .unwrap();
    assert_eq!(
        entry["_meta"]["ui"]["resourceUri"],
        "ui://kdenlive/timeline.html"
    );
    let app = c.request(
        4,
        "tools/call",
        json!({"name":ui,"arguments":{"project_path":p}}),
    );
    assert_eq!(
        app["result"]["structuredContent"]["project_name"], "timeline.kdenlive",
        "{app}"
    );
    let templates = c.request(5, "resources/templates/list", json!({}));
    assert_eq!(
        templates["result"]["resourceTemplates"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let mut minimal = session(&["--profile=minimal"]);
    let tools = minimal.request(2, "tools/list", json!({}));
    let names = tools["result"]["tools"].as_array().unwrap();
    assert!(names.iter().any(|v| v["name"] == "kdenlive_create_project"));
    assert!(!names
        .iter()
        .any(|v| v["name"] == ui || v["name"] == "kdenlive_detect_highlights"));
}
#[test]
fn tracking_and_bilingual() {
    let t = TempDir::new("vertical");
    let p = t.join("vertical.kdenlive");
    let mut c = session(&[]);
    c.call_tool_ok(
        2,
        "kdenlive_create_project",
        json!({"project_path":p,"preset":"youtube_1080p30"}),
    );
    let tr = t.write_file(
        "face.json",
        br#"{"fps":30,"frames":[{"frame":30,"center":[1,1]},{"frame":0,"center":[0,0]}]}"#,
    );
    let r=c.call_tool_ok(3,"kdenlive_smart_reframe",json!({"project_path":p,"mode":"track_subject","target_aspect":"9:16","update_project_profile":true,"tracking_json_path":tr,"smoothing":0.5}));
    let expr = r["rect"].as_str().unwrap();
    assert!(expr.starts_with("0=0 ") && expr.contains(";30=-"), "{expr}");
    let srt = t.write_file(
        "a.srt",
        b"1\n00:00:00,000 --> 00:00:01,000\none two three\n",
    );
    let alt = t.write_file("b.srt", b"1\n00:00:00,000 --> 00:00:01,000\num dois tres\n");
    let r=c.call_tool_ok(4,"kdenlive_add_styled_subtitles",json!({"project_path":p,"srt_path":srt,"secondary_srt_path":alt,"srt_output_path":t.join("wrapped.srt"),"max_words_per_line":2,"max_chars_per_line":7,"style_preset":"karaoke_highlight","word_pop_scale":1.25,"soft_sub_track":true}));
    let wrapped = fs::read_to_string(r["srt_path"].as_str().unwrap()).unwrap();
    assert!(wrapped.contains("one two\nthree"));
    let ass = fs::read_to_string(r["soft_sub_track"].as_str().unwrap()).unwrap();
    for s in [
        r"\fscx125\fscy125",
        r"\t(0,",
        r"um dois\Ntres",
        "Style: Secondary",
        ",Secondary,,",
    ] {
        assert!(ass.contains(s), "{ass}");
    }
    assert!(!fs::read_to_string(p).unwrap().contains("avfilter.ass"));
}
fn media_command(name: &str) -> Command {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        let exe = PathBuf::from(dir)
            .join("Programs/Kdenlive/bin")
            .join(format!("{name}.exe"));
        if exe.is_file() {
            return Command::new(exe);
        }
    }
    Command::new(name)
}
fn ff(args: &[&str]) -> Vec<u8> {
    let out = media_command("ffmpeg")
        .args(["-v", "error", "-nostdin"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
#[test]
fn real_render_and_highlights() {
    if ["ffmpeg", "melt"]
        .iter()
        .any(|cmd| media_command(cmd).arg("-version").output().is_err())
    {
        eprintln!("Requires melt and ffmpeg on PATH");
        return;
    }
    let t = TempDir::new("pixels");
    let mut c = session(&[]);
    let p = t.join("render.kdenlive");
    let img = path_str(&t.join("white.png"));
    let video = path_str(&t.join("eight.mp4"));
    let split = path_str(&t.join("split.png"));
    ff(&[
        "-f",
        "lavfi",
        "-i",
        "color=white:s=320x180",
        "-frames:v",
        "1",
        &img,
    ]);
    c.call_tool_ok(
        2,
        "kdenlive_create_project",
        json!({"project_path":p,"width":320,"height":180,"fps":25}),
    );
    let prod = c.call_tool_ok(
        3,
        "kdenlive_import_media",
        json!({"project_path":p,"media_path":img}),
    );
    c.call_tool_ok(
        4,
        "kdenlive_add_clip",
        json!({"project_path":p,"track":"V1","producer_id":prod["producer_id"],"out_tc":8}),
    );
    let sub = t.write_file("test.srt", b"1\n00:00:00,000 --> 00:00:01,000\nWhite\n");
    c.call_tool_ok(
        5,
        "kdenlive_export_video",
        json!({"project_path":p,"output_path":video,"hw_accel":"cpu","soft_sub_track":sub}),
    );
    let batch=c.call_tool_ok(50,"kdenlive_batch_export",json!({"project_path":p,"output_dir":t.join("batch"),"hw_accel":"cpu","deliverables":[{"kind":"master_video","out_tc":2,"filename":"selection.mp4","soft_sub_track":sub}]}));
    assert_eq!(batch["succeeded"], 1, "{batch}");
    let selected = path_str(&t.join("batch/selection.mp4"));
    assert!(
        String::from_utf8_lossy(&ff(&["-i", &selected, "-map", "0:s", "-f", "srt", "-"]))
            .contains("White")
    );
    let probe = c.call_tool_ok(51, "kdenlive_probe_media", json!({"media_path":video}));
    assert!(
        (probe["duration_seconds"].as_f64().unwrap() - 8.).abs() < 0.1,
        "{probe}"
    );
    let vertical = t.join("portrait.kdenlive");
    fs::copy(&p, &vertical).unwrap();
    c.call_tool_ok(52,"kdenlive_smart_reframe",json!({"project_path":vertical,"mode":"track_subject","target_aspect":"9:16","update_project_profile":true,"keyframes_xy":[{"time_s":0,"x":0,"y":1},{"time_s":6,"x":1,"y":0}],"smoothing":0}));
    let frame = path_str(&t.join("portrait.png"));
    c.call_tool_ok(
        53,
        "kdenlive_render_preview",
        json!({"project_path":vertical,"time_tc":6.5,"output_path":frame}),
    );
    let pixels = ff(&["-i", &frame, "-pix_fmt", "gray", "-f", "rawvideo", "-"]);
    assert_eq!(pixels.len(), 1080 * 1920);
    assert!(
        pixels.iter().all(|x| *x > 185),
        "dark pixels: {}",
        pixels.iter().filter(|x| **x <= 185).count()
    );
    let bytes = ff(&[
        "-ss",
        "6.5",
        "-i",
        &video,
        "-frames:v",
        "1",
        "-vf",
        "scale=1:1",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert!(bytes.first().is_some_and(|x| *x > 190), "{bytes:?}");
    assert!(
        String::from_utf8_lossy(&ff(&["-i", &video, "-map", "0:s", "-f", "srt", "-"]))
            .contains("White")
    );
    c.call_tool_ok(
        6,
        "kdenlive_add_filter",
        json!({"project_path":p,"track":"V1","mlt_service":"brightness","params":{"level":"0.2"}}),
    );
    let r = c.call_tool_ok(
        7,
        "kdenlive_render_preview",
        json!({"project_path":p,"time_tc":6.5,"output_path":split,"compare_raw":true}),
    );
    assert_eq!(r["compare_raw"], true);
    let halves = ff(&[
        "-i",
        &split,
        "-vf",
        "scale=8:1",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert!(halves[1] > 190 && halves[6] < 100, "{halves:?}");
    let clip = path_str(&t.join("speech.mp4"));
    ff(&[
        "-f",
        "lavfi",
        "-i",
        "color=black:s=160x90:d=2",
        "-f",
        "lavfi",
        "-i",
        "color=white:s=160x90:d=2",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=4",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-map",
        "2:a",
        &clip,
    ]);
    let tx = t.write_file(
        "t.json",
        br#"{"segments":[{"start":0,"end":4,"text":"montanhas neve"}]}"#,
    );
    let h = c.call_tool_ok(
        8,
        "kdenlive_detect_highlights",
        json!({"transcript_json_path":tx,"media_path":clip,"min_s":2,"max_s":4,"top_n":1}),
    );
    let first = &h["highlights"][0];
    assert_eq!(first["scene_changes"], 1, "{h}");
    assert!(first["rms_db"].as_f64().unwrap() > -40.);
}

#[test]
fn local_broll_is_opt_in_and_silent() {
    let t = TempDir::new("broll");
    let config = t.join("config");
    let root = t.join("lib");
    fs::create_dir_all(root.join("footage")).unwrap();
    fs::create_dir_all(&config).unwrap();
    let img = t.write_file("lib/footage/montanhas.png", b"placeholder");
    let tx = t.write_file(
        "speech.json",
        br#"{"segments":[{"start_s":1,"end_s":3,"text":"para montanhas montanhas"}]}"#,
    );
    let p = t.join("test.kdenlive");
    let mut c = McpClient::spawn_with_env(&[("KDENLIVE_MCP_CONFIG_DIR", &path_str(&config))]);
    c.request(1, "initialize", json!({"protocolVersion":"2025-06-18"}));
    c.call_tool_ok(2, "kdenlive_create_project", json!({"project_path":p}));
    c.call_tool_ok(
        3,
        "kdenlive_add_library",
        json!({"id":"sample","name":"Sample","path":root}),
    );
    c.call_tool_ok(
        4,
        "kdenlive_add_clip",
        json!({"project_path":p,"media_path":img,"track":"V1"}),
    );
    let before = fs::read(&p).unwrap();
    let mut a = json!({"project_path":p,"transcript_json_path":tx,"library":"sample"});
    let result = c.call_tool_ok(5, "kdenlive_suggest_broll", a.clone());
    assert_eq!(result["suggestions"][0]["keyword"], "montanhas", "{result}");
    assert_eq!(before, fs::read(&p).unwrap());
    a["apply"] = json!(true);
    let result = c.call_tool_ok(6, "kdenlive_suggest_broll", a);
    assert_eq!(result["applied"][0]["start_s"], 1.0, "{result}");
    let xml = fs::read_to_string(p).unwrap();
    assert_eq!(xml.matches("name=\"audio_index\">-1").count(), 1);
    assert!(xml.contains("producer=\"broll"));
}
