use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
};
use uuid::Uuid;

struct Client {
    dir: PathBuf,
    child: Child,
    reader: BufReader<ChildStdout>,
    id: u64,
    progress: Vec<f64>,
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Client {
    fn new() -> Self {
        Self::spawn(false)
    }
    fn spawn(mock: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("wave4-test-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let mut server = Command::new(env!("CARGO_BIN_EXE_kdenlive-mcp"));
        if mock {
            #[cfg(windows)]
            let exe = {
                let exe = dir.join("whisper-cli.cmd");
                fs::write(
                    &exe,
                    r#"@echo off
if not "%~7"=="-of" exit /b 2
copy /y "%~dp0tokens.json" "%~8.json" >nul
"#,
                )
                .unwrap();
                exe
            };
            #[cfg(not(windows))]
            let exe = {
                use std::os::unix::fs::PermissionsExt;
                let exe = dir.join("whisper-cli");
                fs::write(
                    &exe,
                    "#!/bin/sh\nif [ \"$7\" != \"-of\" ]; then exit 2; fi\ncp \"$(dirname \"$0\")/tokens.json\" \"$8.json\"\n",
                )
                .unwrap();
                fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
                exe
            };
            fs::write(dir.join("tokens.json"),json!({"transcription":[{"text":" Hum, teste","offsets":{"from":100,"to":900},"tokens":[{"text":" Hum","offsets":{"from":100,"to":300}},{"text":",","offsets":{"from":300,"to":310}},{"text":" teste","offsets":{"from":410,"to":900}}]}]}).to_string()).unwrap();
            server.env("KDENLIVE_WHISPER_CLI", exe);
        }
        let mut child = server
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let mut c = Self {
            dir,
            child,
            reader,
            id: 0,
            progress: vec![],
        };
        c.request("initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"wave4","version":"1"}}));
        c
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let req = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        writeln!(self.child.stdin.as_mut().unwrap(), "{req}").unwrap();
        loop {
            let mut line = String::new();
            assert_ne!(self.reader.read_line(&mut line).unwrap(), 0);
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["method"] == "notifications/progress" {
                assert_eq!(v["params"]["progressToken"], "wave4");
                self.progress
                    .push(v["params"]["progress"].as_f64().unwrap());
            }
            if v.get("id").is_none() {
                continue;
            }
            assert_eq!(v["id"], self.id);
            assert!(v.get("error").is_none(), "{v}");
            return v["result"].clone();
        }
    }
    fn call(&mut self, name: &str, mut args: Value) -> Value {
        args["project_path"] = json!(self.dir.join("test.kdenlive"));
        let r = self.request(
            "tools/call",
            json!({"name":format!("kdenlive_{name}"),"arguments":args,"_meta":{"progressToken":"wave4"}}),
        );
        assert_eq!(r["isError"], false, "{name}: {r}");
        serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn require_media_runtime(&mut self) -> bool {
        if find_ffmpeg().is_none() {
            eprintln!("SKIP: ffmpeg not installed on this machine");
            return false;
        }
        let env_info = self.call("check_environment", json!({}));
        let ready_render = env_info["ready_for_render"].as_bool().unwrap_or(false);
        let ready_ffmpeg = env_info["ready_for_ffmpeg_ops"].as_bool().unwrap_or(false);
        if !ready_render || !ready_ffmpeg {
            eprintln!(
                "SKIP: melt/ffmpeg runtime unavailable (ready_for_render={ready_render}, ready_for_ffmpeg_ops={ready_ffmpeg})"
            );
            return false;
        }
        true
    }
    fn project(&mut self) {
        self.call("create_project",json!({"width":320,"height":180,"fps_num":30,"fps_den":1,"video_tracks":2,"audio_tracks":1}));
    }
    fn media(&mut self) {
        self.project();
        let clip = self.dir.join("test.mp4");
        ffmpeg()
            .args([
                "-f",
                "lavfi",
                "-i",
                "color=red:s=320x180:r=30:d=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&clip)
            .output_ok();
        for t in ["V1", "A1"] {
            self.call(
                "add_clip",
                json!({"media_path":clip,"track":t,"out_tc":1.0}),
            );
        }
    }
}
trait OutputOk {
    fn output_ok(&mut self) -> Vec<u8>;
}
impl OutputOk for Command {
    fn output_ok(&mut self) -> Vec<u8> {
        let r = self.output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        r.stdout
    }
}
fn find_ffmpeg() -> Option<PathBuf> {
    let mut paths =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    for key in ["LOCALAPPDATA", "ProgramFiles", "USERPROFILE"] {
        if let Some(root) = std::env::var_os(key) {
            paths.push(PathBuf::from(&root).join("Programs/kdenlive/bin"));
            paths.push(PathBuf::from(root).join("kdenlive/bin"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        paths.push(PathBuf::from("/Applications/kdenlive.app/Contents/MacOS"));
        paths.push(PathBuf::from("/opt/homebrew/bin"));
        paths.push(PathBuf::from("/usr/local/bin"));
    }
    paths
        .iter()
        .map(|p| p.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| p.is_file())
}
fn ffmpeg() -> Command {
    let exe = find_ffmpeg().expect("FFmpeg necessário");
    let mut cmd = Command::new(exe);
    cmd.args(["-nostdin", "-v", "error"]);
    cmd
}
fn strict(v: &Value) {
    match v {
        Value::Object(o) => {
            assert!(!o.is_empty());
            for val in o.values() {
                strict(val)
            }
        }
        Value::Array(a) => a.iter().for_each(strict),
        _ => {}
    }
}
#[test]
fn schemas() {
    let mut c = Client::new();
    let r = c.request("tools/list", json!({}));
    for name in [
        "transcribe_audio",
        "sync_multicam_audio",
        "manage_sequences",
        "batch_export",
    ] {
        let t = r["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == format!("kdenlive_{name}"))
            .unwrap();
        assert_eq!(t["inputSchema"]["type"], "object");
        strict(&t["inputSchema"]);
        assert_eq!(t["annotations"]["openWorldHint"], false);
    }
    assert_eq!(
        c.call("transcribe_audio", json!({"dry_run":true}))["dry_run"],
        true
    );
}
#[test]
fn sync_and_apply() {
    let mut c = Client::new();
    if !c.require_media_runtime() {
        return;
    }
    c.project();
    let src = c.dir.join("source.wav");
    let late = c.dir.join("late.wav");
    ffmpeg()
        .args([
            "-f",
            "lavfi",
            "-i",
            r"sine=frequency=500:sample_rate=8000:duration=5",
            "-af",
            r"volume='if(lt(mod(t,0.87),0.13)+between(t,2,2.5),1,0)':eval=frame",
        ])
        .arg(&src)
        .output_ok();
    ffmpeg()
        .arg("-i")
        .arg(&src)
        .args(["-af", "adelay=1500:all=1"])
        .arg(&late)
        .output_ok();
    c.call("add_clip", json!({"media_path":late,"track":"A1"}));
    let report=c.call("sync_multicam_audio",json!({"reference_track":"A1","media_paths":[src],"max_offset_s":3.0,"apply_to_project":true,"audio_tracks":["A2"]}));
    let r = &report["results"][0];
    assert!((r["offset_s"].as_f64().unwrap() - 1.5).abs() < 0.02, "{r}");
    assert_eq!(r["offset_frames"], 45);
    assert_eq!(r["synced"], true);
    assert_eq!(r["applied_track"], "track_a2");
    assert!(fs::read_to_string(c.dir.join("test.kdenlive"))
        .unwrap()
        .contains("<blank length=\"45\""));
    assert_eq!(c.call("validate_project", json!({}))["valid"], true);
    let opposite=c.call("sync_multicam_audio",json!({"reference_media_path":src,"media_paths":[late],"max_offset_s":3.0,"apply_to_project":true}));
    assert_eq!(opposite["results"][0]["offset_frames"], -45);
    assert!(fs::read_to_string(c.dir.join("test.kdenlive"))
        .unwrap()
        .contains("in=\"45\""));
}
#[test]
fn nested_render() {
    let mut c = Client::new();
    if !c.require_media_runtime() {
        return;
    }
    c.media();
    let seq = c.call(
        "manage_sequences",
        json!({"action":"create","name":"Composto","from_track":"V1","entry_indices":[0]}),
    );
    let id = &seq["sequence_id"];
    let job=c.call("batch_edit",json!({"operations":[{"tool":"kdenlive_manage_sequences","arguments":{"action":"nest","sequence_id":id,"target_track":"V1","position_tc":1.0}}]}));
    assert_eq!(job["operations_succeeded"], 1, "{job}");
    let v = c.call("validate_project", json!({}));
    assert_eq!(v["valid"], true, "{v}");
    c.call("inspect_project", json!({}));
    let audio = c.call(
        "batch_export",
        json!({"output_dir":c.dir,"deliverables":[{"kind":"audio_podcast","audio_format":"wav"}]}),
    );
    let wav = audio["results"][0]["output_path"]
        .as_str()
        .unwrap_or_else(|| panic!("{audio}"));
    let samples = ffmpeg()
        .args([
            "-ss", "1.2", "-i", wav, "-t", "0.4", "-ac", "1", "-f", "s16le", "pipe:1",
        ])
        .output_ok();
    assert!(
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .any(|&s| i16::from_le_bytes(s).unsigned_abs() > 500),
        "Áudio aninhado ausente"
    );
    let frame = c.dir.join("frame.png");
    c.call(
        "render_preview",
        json!({"output_path":frame,"time_tc":1.4,"time_s":1.4}),
    );
    let rgb = ffmpeg()
        .arg("-i")
        .arg(&frame)
        .args([
            "-vf",
            "scale=1:1",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output_ok();
    assert!(rgb[0] > 200 && rgb[1] < 40 && rgb[2] < 40, "{rgb:?}");
    c.call(
        "manage_sequences",
        json!({"action":"unnest","sequence_id":id}),
    );
    c.call(
        "manage_sequences",
        json!({"action":"delete","sequence_id":id}),
    );
}
#[test]
fn render_queue() {
    let mut c = Client::new();
    if !c.require_media_runtime() {
        return;
    }
    c.media();
    let project = c.dir.join("test.kdenlive");
    let before = fs::read(&project).unwrap();
    let jobs=["master_video","audio_podcast","thumbnail","chapters","otio","credits","vertical_reels","square_social"].map(|kind|json!({"kind":kind,"reframe_mode":if kind=="square_social"{"crop_pan"}else{"blur_bg"}}));
    let r = c.call(
        "batch_export",
        json!({"output_dir":c.dir,"hw_accel":"cpu","deliverables":jobs}),
    );
    for item in r["results"].as_array().unwrap() {
        assert_eq!(item["success"], true, "{item}");
        let size = fs::metadata(item["output_path"].as_str().unwrap())
            .unwrap()
            .len();
        assert!(size > 0);
        assert_eq!(item["size_bytes"], size);
        if matches!(
            item["kind"].as_str(),
            Some("vertical_reels" | "square_social")
        ) {
            let pixels = ffmpeg()
                .arg("-i")
                .arg(item["output_path"].as_str().unwrap())
                .args([
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=8:16",
                    "-pix_fmt",
                    "rgb24",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .output_ok();
            assert!(
                pixels
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .all(|rgb| rgb[0] > 200 && rgb[1] < 40),
                "{}: {:?}",
                item["kind"],
                pixels
                    .as_chunks::<24>()
                    .0
                    .iter()
                    .map(|row| row[0])
                    .collect::<Vec<_>>()
            );
        }
    }
    assert_eq!(c.progress, (0..=8).map(f64::from).collect::<Vec<_>>());
    assert_eq!(r["succeeded"], 8);
    assert_eq!(r["failed"], 0);
    let partial=c.call("batch_export",json!({"output_dir":c.dir,"deliverables":[{"kind":"chapters","filename":"test.kdenlive"},{"kind":"chapters","chapter_format":"json"}]}));
    assert_eq!(partial["failed"], 1);
    assert_eq!(partial["succeeded"], 1);
    assert_eq!(before, fs::read(project).unwrap());
}
#[test]
fn whisper_cpp_fixture() {
    let mut c = Client::spawn(true);
    if !c.require_media_runtime() {
        return;
    }
    c.media();
    let srt = c.dir.join("captions.srt");
    let words = c.dir.join("words.json");
    let model = c.dir.join("stub.bin");
    fs::write(&model, b"fixture").unwrap();
    let report=c.call("transcribe_audio",json!({"engine":"whisper_cpp","model":model,"track":"A1","output_srt_path":srt,"output_json_path":words,"detect_filler_words":true,"apply_styled_subtitles":true}));
    assert_eq!(report["filler_segments"][0]["out_tc"], 0.31);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(words).unwrap()).unwrap()["segments"][0]["words"]
            [1]["word"],
        "teste"
    );
    assert!(fs::read_to_string(srt)
        .unwrap()
        .contains("00:00:00,100 --> 00:00:00,900"));
    let doc = fs::read_to_string(report["output_ass_path"].as_str().unwrap()).unwrap();
    assert!(doc.contains(r"{\kf21}Hum, {\k10}{\kf49}teste"), "{doc}");
    assert!(fs::read_to_string(c.dir.join("test.kdenlive"))
        .unwrap()
        .contains("avfilter.ass"));
    assert_eq!(c.call("validate_project", json!({}))["valid"], true);
}
