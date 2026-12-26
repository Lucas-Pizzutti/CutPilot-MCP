use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
};
struct Client {
    child: Child,
    stdout: BufReader<ChildStdout>,
    dir: PathBuf,
    id: i32,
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
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_kdenlive-mcp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut c = Self {
            child,
            stdout,
            dir,
            id: 0,
        };
        c.rpc("initialize", json!({"protocolVersion":"2025-06-18"}));
        c
    }
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        writeln!(
            self.child.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","method":method,"id":self.id,"params":params})
        )
        .unwrap();
        loop {
            let mut line = String::new();
            assert!(self.stdout.read_line(&mut line).unwrap() > 0);
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == self.id {
                assert!(v["error"].is_null(), "{v}");
                return v["result"].clone();
            }
        }
    }
    fn tool(&mut self, name: &str, a: Value) -> Value {
        let r = self.rpc(
            "tools/call",
            json!({"name":format!("kdenlive_{name}"),"arguments":a}),
        );
        assert_eq!(r["isError"], false, "{r}");
        serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn fixture(&mut self) -> PathBuf {
        let path = self.dir.join("test.kdenlive");
        self.tool("create_project",json!({"project_path":path,"fps_num":30,"fps_den":1,"width":1280,"height":720,"video_tracks":2,"audio_tracks":1}));
        for (i, t) in ["V1", "A1"].iter().enumerate() {
            let src = self.dir.join(format!("mídia {i}.mp4"));
            fs::write(&src, b"fixture").unwrap();
            let pid = format!("media{i}");
            self.tool("import_media",json!({"project_path":path,"media_path":src,"producer_id":pid,"duration_seconds":9}));
            self.tool("add_clip",json!({"project_path":path,"producer_id":pid,"track":t,"in_tc":1,"out_tc":3+i,"position_tc":i}));
            self.tool(
                "add_marker",
                json!({"project_path":path,"time_tc":i,"comment":format!("A & B {i}")}),
            );
        }
        path
    }
}
#[test]
fn schemas_and_resource() {
    fn check(v: &Value) {
        match v {
            Value::Object(m) => {
                assert!(!m.is_empty());
                for x in m.values() {
                    check(x)
                }
            }
            Value::Array(a) => {
                for x in a {
                    check(x)
                }
            }
            _ => (),
        }
    }
    let mut c = Client::new();
    let tools = c.rpc("tools/list", json!({}));
    for name in [
        "check_craft_suite",
        "create_thumbnail",
        "soundcraft_roundtrip",
        "render_vector_asset",
        "add_2d_animation",
        "develop_photo_sequence",
        "import_deck_as_video",
        "vfx_roto_isolate",
        "vfx_remove_object",
        "vfx_track_and_pin",
        "vfx_warp_stabilize",
        "add_audio_reactive_graphic",
        "import_aep_motion",
        "interchange_timeline",
    ] {
        let found: Vec<_> = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["name"] == format!("kdenlive_{name}"))
            .collect();
        assert_eq!(found.len(), 1, "{name}");
        let tool = found[0];
        assert_eq!(tool["inputSchema"]["type"], "object");
        check(&tool["inputSchema"]);
        let ro = name == "check_craft_suite";
        for (k, b) in [
            ("readOnlyHint", ro),
            ("idempotentHint", ro),
            ("destructiveHint", !ro),
            ("openWorldHint", false),
        ] {
            assert_eq!(tool["annotations"][k], b, "{name}")
        }
    }
    let v = c.tool("check_craft_suite", json!({"refresh":true}));
    assert_eq!(v["apps"].as_array().unwrap().len(), 14);
    let r = c.rpc("resources/read", json!({"uri":"kdenlive://craft-suite"}));
    assert_eq!(
        serde_json::from_str::<Value>(r["contents"][0]["text"].as_str().unwrap()).unwrap(),
        v
    );
}
#[test]
fn native_roundtrip() {
    let mut c = Client::new();
    let p = c.fixture();
    for fmt in ["otio", "edl", "fcpxml", "xml"] {
        let file = c.dir.join(format!("export.{fmt}"));
        c.tool(
            "interchange_timeline",
            json!({"direction":"export","format":fmt,"project_path":p,"output_path":file}),
        );
        let data = fs::read_to_string(&file).unwrap();
        match fmt {
            "otio" => {
                let v: Value = serde_json::from_str(&data).unwrap();
                assert_eq!(v["OTIO_SCHEMA"], "Timeline.1");
                assert_eq!(v["tracks"]["markers"].as_array().unwrap().len(), 2);
                assert_eq!(v["tracks"]["children"].as_array().unwrap().len(), 3);
                assert!(data.contains("Gap.1"));
            }
            "edl" => {
                assert!(data.contains("00:00:01:00 00:00:03:00"));
                assert!(data.contains("* MARKER"));
            }
            _ => {
                assert!(data.contains(if fmt == "xml" {
                    "<xmeml"
                } else {
                    "<fcpxml version=\"1.10\""
                }));
                assert!(data.contains("A &amp; B"));
                let mut reader = quick_xml::Reader::from_str(&data);
                while reader.read_event().unwrap() != quick_xml::events::Event::Eof {}
                continue;
            }
        }
        let dest = c.dir.join(format!("{fmt}.kdenlive"));
        c.tool(
            "interchange_timeline",
            json!({"direction":"import","format":fmt,"input_path":file,"project_path":dest}),
        );
        let again = c.dir.join("again.otio");
        c.tool(
            "interchange_timeline",
            json!({"direction":"export","format":"otio","project_path":dest,"output_path":again}),
        );
        let json = fs::read_to_string(again).unwrap();
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["tracks"]["children"].as_array().unwrap().len(), 3);
        let mut frames = vec![];
        for l in v["tracks"]["children"].as_array().unwrap() {
            for item in l["children"].as_array().unwrap() {
                if item["OTIO_SCHEMA"] == "Clip.1" {
                    assert_eq!(item["source_range"]["start_time"]["value"], 30);
                    frames.push(item["source_range"]["duration"]["value"].as_u64().unwrap())
                }
            }
        }
        frames.sort();
        assert_eq!(frames, [60, 90]);
        assert_eq!(v["tracks"]["markers"].as_array().unwrap().len(), 2);
    }
}
#[test]
fn validation_and_real_effectcraft() {
    let mut c = Client::new();
    let p = c.fixture();
    for (name, args) in [
        (
            "vfx_roto_isolate",
            json!({"project_path":p,"entry_index":0,"dry_run":true,"points":[]}),
        ),
        (
            "render_vector_asset",
            json!({"vector_path":c.dir.join("absent.svg"),"output_path":c.dir.join("out.png")}),
        ),
    ] {
        let r = c.rpc(
            "tools/call",
            json!({"name":format!("kdenlive_{name}"),"arguments":args}),
        );
        assert_eq!(r["isError"], true);
        assert!(r.to_string().contains("hint"), "{r}");
    }
    let suite = c.tool("check_craft_suite", json!({}));
    if suite["apps"][3]["cli_path"].is_null() {
        let svg = c.dir.join("art.svg");
        fs::write(&svg, "<svg/>").unwrap();
        let r=c.rpc("tools/call",json!({"name":"kdenlive_render_vector_asset","arguments":{"vector_path":svg,"output_path":c.dir.join("art.png")}}));
        assert_eq!(r["isError"], true);
        assert!(r.to_string().contains("VECTORCRAFT_CLI"), "{r}");
    }
    if let Some(cli) = suite["apps"][0]["cli_path"].as_str() {
        let out = Command::new(cli)
            .args(["exec", "file.timelineFormats", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let formats: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(formats
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "otio"));
        let plan=c.tool("vfx_roto_isolate",json!({"project_path":p,"track":"V1","entry_index":0,"dry_run":true,"points":[[10,20],[20,30]]}));
        assert_eq!(plan["frames"], 60);
        assert!(plan["models"]["models"].is_array());
        assert_eq!(plan["model_installed"], true);
        assert!(!c.dir.join(".test.vfx_cache").exists());
    }
}
