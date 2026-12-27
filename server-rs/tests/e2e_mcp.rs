use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Test harness: TempDir RAII + real JSON-RPC 2.0 stdio client
// ---------------------------------------------------------------------------

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "kdenlive_e2e_{}_{}",
            prefix,
            Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&path).expect("failed to create temp dir");
        Self { path }
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn write_file(&self, name: &str, contents: &[u8]) -> PathBuf {
        let p = self.join(name);
        fs::write(&p, contents).expect("failed to write temp fixture");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct McpClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl McpClient {
    fn spawn() -> Self {
        Self::spawn_with_env(&[])
    }

    fn spawn_with_env(extra_env: &[(&str, &str)]) -> Self {
        let exe = env!("CARGO_BIN_EXE_kdenlive-mcp");
        let mut cmd = Command::new(exe);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .unwrap_or_else(|e| panic!("failed to spawn {exe}: {e}"));
        let stdin = child.stdin.take().expect("child stdin");
        let stdout = BufReader::new(child.stdout.take().expect("child stdout"));
        Self {
            child,
            stdin: Some(stdin),
            stdout,
        }
    }

    fn send_raw_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin already closed");
        writeln!(stdin, "{line}").expect("failed to write to child stdin");
        stdin.flush().expect("failed to flush child stdin");
    }

    fn read_json_line(&mut self) -> Value {
        let mut line = String::new();
        let n = self
            .stdout
            .read_line(&mut line)
            .expect("failed to read from child stdout");
        assert!(n > 0, "unexpected EOF reading JSON-RPC response from server");
        serde_json::from_str(line.trim())
            .unwrap_or_else(|e| panic!("invalid JSON from server: {e}\nraw line: {line}"))
    }

    fn request(&mut self, id: i64, method: &str, params: Value) -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_raw_line(&serde_json::to_string(&req).unwrap());
        let resp = self.read_json_line();
        assert_eq!(resp["jsonrpc"], json!("2.0"));
        assert_eq!(resp["id"], json!(id), "response id mismatch: {resp}");
        resp
    }

    fn notify(&mut self, method: &str, params: Option<Value>) {
        let msg = match params {
            Some(p) => json!({ "jsonrpc": "2.0", "method": method, "params": p }),
            None => json!({ "jsonrpc": "2.0", "method": method }),
        };
        self.send_raw_line(&serde_json::to_string(&msg).unwrap());
    }

    fn call_tool(&mut self, id: i64, name: &str, arguments: Value) -> (Value, bool) {
        let resp = self.request(
            id,
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments,
            }),
        );
        assert!(
            resp.get("error").is_none(),
            "unexpected JSON-RPC protocol error on tools/call({name}): {resp}"
        );
        let result = &resp["result"];
        let is_error = result["isError"]
            .as_bool()
            .unwrap_or_else(|| panic!("missing boolean result.isError in: {resp}"));
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("missing result.content[0].text in: {resp}"));
        let payload: Value = serde_json::from_str(text)
            .unwrap_or_else(|e| panic!("tool '{name}' text was not JSON ({e}): {text}"));
        (payload, is_error)
    }

    fn call_tool_ok(&mut self, id: i64, name: &str, arguments: Value) -> Value {
        let (payload, is_error) = self.call_tool(id, name, arguments);
        assert!(
            !is_error,
            "expected tool '{name}' to succeed, got isError=true: {payload}"
        );
        payload
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn find_track<'a>(inspect: &'a Value, id: &str) -> &'a Value {
    inspect["tracks"]
        .as_array()
        .expect("tracks array")
        .iter()
        .find(|t| t["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("track '{id}' not found in inspect: {inspect}"))
}

// ---------------------------------------------------------------------------
// 1. Full MCP protocol, UTF-8 BOM, notifications, tools/list (57 tools), errors
// ---------------------------------------------------------------------------

#[test]
fn e2e_protocol_bom_notifications_tools_list_and_errors() {
    let mut client = McpClient::spawn();

    // 1a. Initialize WITH leading UTF-8 BOM (\u{FEFF}) on the very first line
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "qa-e2e", "version": "1.0.0" }
        }
    });
    client.send_raw_line(&format!("\u{FEFF}{}", serde_json::to_string(&init_req).unwrap()));
    let init_resp = client.read_json_line();
    assert_eq!(init_resp["jsonrpc"], json!("2.0"));
    assert_eq!(init_resp["id"], json!(1));
    assert_eq!(init_resp["result"]["protocolVersion"], json!("2025-06-18"));
    assert_eq!(init_resp["result"]["serverInfo"]["name"], json!("kdenlive"));
    assert_eq!(init_resp["result"]["serverInfo"]["version"], json!(env!("CARGO_PKG_VERSION")));
    assert!(init_resp["result"]["capabilities"]["tools"].is_object());
    assert!(init_resp["result"]["capabilities"]["logging"].is_object());
    assert!(init_resp["result"]["capabilities"]["resources"].is_object());
    assert!(init_resp["result"]["capabilities"]["prompts"].is_object());
    assert!(
        init_resp["result"]["instructions"]
            .as_str()
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        "initialize should include non-empty instructions"
    );

    // 1b. Notifications without `id` and blank lines MUST NOT produce any response
    client.notify("notifications/initialized", None);
    client.notify("notifications/cancelled", Some(json!({ "requestId": 999 })));
    client.send_raw_line("   ");

    // Immediately send ping; the VERY NEXT line from stdout must be ping's response
    let ping_resp = client.request(2, "ping", json!({}));
    assert_eq!(ping_resp["result"], json!({}));

    // 1c. Standard MCP housekeeping + Resources + Prompts
    let log_resp = client.request(3, "logging/setLevel", json!({ "level": "info" }));
    assert_eq!(log_resp["result"], json!({}));

    let res_resp = client.request(4, "resources/list", json!({}));
    let resources = res_resp["result"]["resources"].as_array().expect("resources array");
    assert_eq!(resources.len(), 7, "expected 7 MCP resources: {res_resp}");
    let res_read_presets = client.request(41, "resources/read", json!({ "uri": "kdenlive://presets" }));
    assert_eq!(
        res_read_presets["result"]["contents"][0]["uri"],
        json!("kdenlive://presets")
    );
    let res_read_assets = client.request(42, "resources/read", json!({ "uri": "kdenlive://assets" }));
    assert_eq!(
        res_read_assets["result"]["contents"][0]["uri"],
        json!("kdenlive://assets")
    );
    let res_read_catalog = client.request(43, "resources/read", json!({ "uri": "kdenlive://motion-catalog" }));
    assert_eq!(
        res_read_catalog["result"]["contents"][0]["uri"],
        json!("kdenlive://motion-catalog")
    );
    let res_read_cookbook = client.request(44, "resources/read", json!({ "uri": "kdenlive://effectcraft-jsx-cookbook" }));
    assert_eq!(
        res_read_cookbook["result"]["contents"][0]["mimeType"],
        json!("text/markdown")
    );
    let res_read_libs = client.request(45, "resources/read", json!({ "uri": "kdenlive://libraries" }));
    assert_eq!(
        res_read_libs["result"]["contents"][0]["uri"],
        json!("kdenlive://libraries")
    );

    let prompts_resp = client.request(5, "prompts/list", json!({}));
    let prompts = prompts_resp["result"]["prompts"].as_array().expect("prompts array");
    assert_eq!(prompts.len(), 10, "expected 10 MCP prompts: {prompts_resp}");
    let prompt_get = client.request(
        51,
        "prompts/get",
        json!({
            "name": "edit-reels",
            "arguments": { "media_path": "demo.mp4", "style": "dinamico" }
        }),
    );
    let edit_reels_text = prompt_get["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("expected non-empty text for edit-reels prompt");
    assert!(
        edit_reels_text.contains("kdenlive_add_styled_subtitles"),
        "edit-reels prompt should recommend kdenlive_add_styled_subtitles: {edit_reels_text}"
    );

    // Unsupported protocolVersion falls back to latest supported (2025-06-18)
    let fallback_init = client.request(
        6,
        "initialize",
        json!({ "protocolVersion": "1999-01-01" }),
    );
    assert_eq!(
        fallback_init["result"]["protocolVersion"],
        json!("2025-06-18")
    );

    // 1d. tools/list: exactly 112 unique tools, inputSchema.type == "object", zero empty `{}` schemas, coherent annotations
    let tools_resp = client.request(7, "tools/list", json!({}));
    let tools = tools_resp["result"]["tools"]
        .as_array()
        .expect("result.tools array");
    assert_eq!(tools.len(), 112, "expected exactly 112 MCP tools, got {}", tools.len());

    let expected_read_only: HashSet<&str> = [
        "kdenlive_check_environment",
        "kdenlive_list_presets",
        "kdenlive_inspect_project",
        "kdenlive_validate_project",
        "kdenlive_probe_media",
        "kdenlive_probe_batch",
        "kdenlive_detect_silence",
        "kdenlive_detect_scenes",
        "kdenlive_list_effects",
        "kdenlive_inspect_effect",
        "kdenlive_list_assets",
        "kdenlive_analyze_audio",
        "kdenlive_detect_beats",
        "kdenlive_list_snapshots",
        "kdenlive_inspect_effectcraft",
        "kdenlive_list_motion_graphics",
        "kdenlive_list_libraries",
        "kdenlive_search_library",
        "kdenlive_check_craft_suite",
    ]
    .into_iter()
    .collect();

    let expected_destructive: HashSet<&str> = [
        "kdenlive_remove_clip",
        "kdenlive_remove_filter",
        "kdenlive_remove_transition",
        "kdenlive_remove_marker",
        "kdenlive_remove_track",
        "kdenlive_auto_cut_silence",
        "kdenlive_batch_edit",
        "kdenlive_undo",
        "kdenlive_swap_proxy",
        "kdenlive_export_video",
        "kdenlive_lossless_cut",
        "kdenlive_extract_audio",
        "kdenlive_generate_proxy",
        "kdenlive_stabilize_video",
        "kdenlive_render_preview",
        "kdenlive_render_contact_sheet",
        "kdenlive_generate_filmstrip",
        "kdenlive_render_effectcraft",
        "kdenlive_clean_motion_cache",
        "kdenlive_update_motion_graphic",
        "kdenlive_create_effectcraft_template",
        "kdenlive_remove_library",
        "kdenlive_render_scopes",
        "kdenlive_create_thumbnail",
        "kdenlive_soundcraft_roundtrip",
        "kdenlive_render_vector_asset",
        "kdenlive_add_2d_animation",
        "kdenlive_develop_photo_sequence",
        "kdenlive_import_deck_as_video",
        "kdenlive_apply_film_emulation",
        "kdenlive_import_design_overlay",
        "kdenlive_vfx_roto_isolate",
        "kdenlive_vfx_remove_object",
        "kdenlive_vfx_track_and_pin",
        "kdenlive_vfx_warp_stabilize",
        "kdenlive_add_audio_reactive_graphic",
        "kdenlive_import_aep_motion",
        "kdenlive_interchange_timeline",
        "kdenlive_transcribe_audio",
        "kdenlive_sync_multicam_audio",
        "kdenlive_batch_export",
    ]
    .into_iter()
    .collect();

    let expected_idempotent_non_ro: HashSet<&str> = [
        "kdenlive_set_track_state",
        "kdenlive_update_title",
        "kdenlive_update_filter",
        "kdenlive_import_media",
        "kdenlive_export_chapters",
        "kdenlive_add_library",
        "kdenlive_sync_library",
        "kdenlive_stage_asset",
        "kdenlive_export_credits",
        "kdenlive_relink_media",
    ]
    .into_iter()
    .collect();

    fn assert_no_empty_property_schemas(tool_name: &str, schema_obj: &Value) {
        if let Some(props) = schema_obj.get("properties").and_then(Value::as_object) {
            for (k, v) in props {
                let is_empty = v.as_object().map(|m| m.is_empty()).unwrap_or(false);
                assert!(
                    !is_empty,
                    "tool '{tool_name}' has empty schema '{{}}' for property '{k}'"
                );
                let has_type_or_oneof = v.get("type").is_some()
                    || v.get("oneOf").is_some()
                    || v.get("anyOf").is_some()
                    || v.get("enum").is_some();
                assert!(
                    has_type_or_oneof,
                    "tool '{tool_name}' property '{k}' lacks type/oneOf/enum: {v}"
                );
                if let Some(items) = v.get("items") {
                    assert_no_empty_property_schemas(tool_name, items);
                }
            }
        }
    }

    let mut seen_names = HashSet::new();
    for tool in tools {
        let name = tool["name"].as_str().expect("tool.name string");
        assert!(
            seen_names.insert(name.to_string()),
            "duplicate tool name: {name}"
        );
        assert!(
            tool["description"]
                .as_str()
                .map(|d| !d.trim().is_empty())
                .unwrap_or(false),
            "tool '{name}' missing description"
        );
        assert_eq!(
            tool["inputSchema"]["type"],
            json!("object"),
            "tool '{name}' inputSchema.type must be 'object'"
        );
        assert_no_empty_property_schemas(name, &tool["inputSchema"]);

        let ann = tool["annotations"]
            .as_object()
            .unwrap_or_else(|| panic!("tool '{name}' missing annotations object"));
        let ro = ann["readOnlyHint"]
            .as_bool()
            .unwrap_or_else(|| panic!("tool '{name}' missing readOnlyHint"));
        let destr = ann["destructiveHint"]
            .as_bool()
            .unwrap_or_else(|| panic!("tool '{name}' missing destructiveHint"));
        let idem = ann["idempotentHint"]
            .as_bool()
            .unwrap_or_else(|| panic!("tool '{name}' missing idempotentHint"));
        let open_world = ann["openWorldHint"]
            .as_bool()
            .unwrap_or_else(|| panic!("tool '{name}' missing openWorldHint"));

        assert_eq!(
            open_world,
            name == "kdenlive_fetch_asset",
            "tool '{name}' has unexpected openWorldHint={open_world}"
        );
        assert!(
            !(ro && destr),
            "tool '{name}' cannot be both readOnly and destructive"
        );

        let exp_ro = expected_read_only.contains(name);
        let exp_destr = expected_destructive.contains(name);
        let exp_idem = exp_ro || expected_idempotent_non_ro.contains(name);
        assert_eq!(ro, exp_ro, "readOnlyHint mismatch for '{name}'");
        assert_eq!(destr, exp_destr, "destructiveHint mismatch for '{name}'");
        assert_eq!(idem, exp_idem, "idempotentHint mismatch for '{name}'");
    }

    // 1e. Error handling: invalid JSON (-32700), unknown method (-32601), unknown tool (isError=true)
    client.send_raw_line("{invalid json payload");
    let parse_err = client.read_json_line();
    assert_eq!(parse_err["id"], Value::Null);
    assert_eq!(parse_err["error"]["code"], json!(-32700));

    let method_err = client.request(8, "mcp/unknown_method", json!({}));
    assert_eq!(method_err["error"]["code"], json!(-32601));

    let (unknown_tool_payload, is_error) =
        client.call_tool(9, "kdenlive_nonexistent_tool", json!({}));
    assert!(is_error, "unknown tool call must return isError=true");
    assert!(
        unknown_tool_payload["error"]
            .as_str()
            .unwrap_or("")
            .contains("kdenlive_nonexistent_tool"),
        "unexpected error body: {unknown_tool_payload}"
    );
}

// ---------------------------------------------------------------------------
// 2. Full editing workflow + kdenlive_batch_edit + rollback + CDATA integrity
// ---------------------------------------------------------------------------

#[test]
fn e2e_full_edit_batch_and_rollback() {
    let tmp = TempDir::new("batch_edit");
    let proj_path = tmp.join("demo_30fps.kdenlive");
    let clip_file = tmp.write_file("clip_main.mp4", b"dummy-video-bytes");
    let music_file = tmp.write_file("bgm.mp3", b"dummy-audio-bytes");

    let mut client = McpClient::spawn();
    let _ = client.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    client.notify("notifications/initialized", None);

    // Create 30fps project
    let created = client.call_tool_ok(
        2,
        "kdenlive_create_project",
        json!({
            "project_path": path_str(&proj_path),
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "video_tracks": 2,
            "audio_tracks": 2
        }),
    );
    assert_eq!(created["status"], json!("created"));
    assert_eq!(created["fps"], json!("30/1"));

    // Run full editing flow in a single kdenlive_batch_edit transaction
    let batch = client.call_tool_ok(
        3,
        "kdenlive_batch_edit",
        json!({
            "project_path": path_str(&proj_path),
            "operations": [
                {
                    "tool": "kdenlive_import_media",
                    "arguments": {
                        "media_path": path_str(&clip_file),
                        "duration_seconds": 12.0,
                        "producer_id": "clip_main"
                    }
                },
                {
                    "tool": "kdenlive_import_media",
                    "arguments": {
                        "media_path": path_str(&music_file),
                        "duration_seconds": 12.0,
                        "producer_id": "bgm_main"
                    }
                },
                {
                    "tool": "kdenlive_add_clip",
                    "arguments": {
                        "track": "V1",
                        "producer_id": "clip_main",
                        "in_tc": 0,
                        "out_tc": 10
                    }
                },
                {
                    "tool": "kdenlive_add_clip",
                    "arguments": {
                        "track": "A1",
                        "producer_id": "clip_main",
                        "in_tc": 0,
                        "out_tc": 10
                    }
                },
                {
                    "tool": "kdenlive_add_clip",
                    "arguments": {
                        "track": "A2",
                        "producer_id": "bgm_main",
                        "in_tc": 0,
                        "out_tc": 10
                    }
                },
                {
                    "tool": "kdenlive_split_clip",
                    "arguments": {
                        "track": "V1",
                        "entry_index": 0,
                        "split_at": 4.0,
                        "relative_to_clip": true,
                        "auto_link": true
                    }
                },
                {
                    "tool": "kdenlive_trim_clip",
                    "arguments": {
                        "track": "V1",
                        "entry_index": 1,
                        "in_tc": 4.5,
                        "out_tc": 9.0,
                        "auto_link": true
                    }
                },
                {
                    "tool": "kdenlive_add_fade",
                    "arguments": {
                        "track": "V1",
                        "entry_index": 0,
                        "fade_in_s": 0.5,
                        "fade_out_s": 0.5
                    }
                },
                {
                    "tool": "kdenlive_transform_clip",
                    "arguments": {
                        "track": "V1",
                        "entry_index": 1,
                        "scale": 0.5,
                        "anchor": "bottom_right",
                        "opacity": 0.9,
                        "end_scale": 0.75
                    }
                },
                {
                    "tool": "kdenlive_duck_audio",
                    "arguments": {
                        "music_track": "A2",
                        "entry_index": 0,
                        "speech_segments": [
                            { "start_s": 1.0, "end_s": 3.0 },
                            { "start_s": 5.0, "end_s": 7.5 }
                        ],
                        "normal_volume": 1.0,
                        "duck_volume": 0.2,
                        "attack_s": 0.15,
                        "release_s": 0.35
                    }
                },
                {
                    "tool": "kdenlive_add_title",
                    "arguments": {
                        "track": "V2",
                        "text": "Título Inicial & QA",
                        "position_tc": 0.5,
                        "duration": 3.0,
                        "font_size": 60,
                        "title_engine": "kdenlivetitle"
                    }
                },
                {
                    "tool": "kdenlive_update_title",
                    "arguments": {
                        "producer_id": "title1",
                        "text": "Título Atualizado <v0.6> & OK",
                        "font_size": 76,
                        "color": "#FFFFCC00",
                        "halign": "center",
                        "valign": "top"
                    }
                },
                {
                    "tool": "kdenlive_add_marker",
                    "arguments": {
                        "time_tc": 4.0,
                        "comment": "Corte Principal",
                        "category": 1
                    }
                }
            ]
        }),
    );

    assert_eq!(batch["status"], json!("batch_complete"));
    assert_eq!(batch["operations_total"], json!(13));
    assert_eq!(batch["operations_succeeded"], json!(13));
    assert_eq!(batch["operations_failed"], json!(0));

    // Verify auto_link propagated both split and trim to A1
    let split_res = &batch["results"][5]["result"];
    assert_eq!(split_res["linked_results"].as_array().unwrap().len(), 1);
    assert_eq!(split_res["linked_results"][0]["track"], json!("track_a1"));

    let trim_res = &batch["results"][6]["result"];
    assert_eq!(trim_res["linked_results"].as_array().unwrap().len(), 1);
    assert_eq!(trim_res["linked_results"][0]["track"], json!("track_a1"));

    // Verify inspect_project
    let inspect = client.call_tool_ok(
        4,
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert!(
        inspect["missing_media"].as_array().unwrap().is_empty(),
        "no media should be missing: {inspect}"
    );

    let v1 = find_track(&inspect, "track_v1");
    let a1 = find_track(&inspect, "track_a1");
    let a2 = find_track(&inspect, "track_a2");
    let v2 = find_track(&inspect, "track_v2");

    // V1 and A1 must remain frame-synchronized: [0..=119] and [135..=269]
    let v1_entries = v1["entries"].as_array().unwrap();
    let a1_entries = a1["entries"].as_array().unwrap();
    assert_eq!(v1_entries.len(), 2);
    assert_eq!(a1_entries.len(), 2);
    assert_eq!(v1_entries[0]["in_frame"], json!(0));
    assert_eq!(v1_entries[0]["out_frame"], json!(119));
    assert_eq!(a1_entries[0]["in_frame"], json!(0));
    assert_eq!(a1_entries[0]["out_frame"], json!(119));
    assert_eq!(v1_entries[1]["in_frame"], json!(135));
    assert_eq!(v1_entries[1]["out_frame"], json!(269));
    assert_eq!(a1_entries[1]["in_frame"], json!(135));
    assert_eq!(a1_entries[1]["out_frame"], json!(269));

    // Filters on V1 (fade brightness + transform qtblend) and A2 (ducking volume)
    assert!(v1_entries[0]["filters"]
        .as_array()
        .unwrap()
        .contains(&json!("brightness")));
    assert!(v1_entries[1]["filters"]
        .as_array()
        .unwrap()
        .contains(&json!("qtblend")));
    assert!(a2["entries"][0]["filters"]
        .as_array()
        .unwrap()
        .contains(&json!("volume")));

    // V2 has blank (0.5s) + title1 entry
    let v2_entries = v2["entries"].as_array().unwrap();
    assert_eq!(v2_entries.len(), 2);
    assert_eq!(v2_entries[0]["type"], json!("blank"));
    assert_eq!(v2_entries[1]["producer"], json!("title1"));

    // Marker present at frame 120
    let markers = inspect["markers"].as_array().unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0]["comment"], json!("Corte Principal"));
    assert_eq!(markers[0]["pos"], json!(120));

    // Validate project
    let validation = client.call_tool_ok(
        5,
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(
        validation["valid"],
        json!(true),
        "project validation failed: {validation}"
    );
    assert_eq!(validation["error_count"], json!(0));

    // Verify saved .kdenlive XML keeps <![CDATA[ intact for kdenlivetitle
    let raw_xml = fs::read_to_string(&proj_path).expect("read saved .kdenlive");
    assert!(
        raw_xml.contains("<property name=\"xmldata\"><![CDATA[<kdenlivetitle"),
        "saved .kdenlive lost CDATA wrapper for kdenlivetitle"
    );
    assert!(
        raw_xml.contains("Título Atualizado &lt;v0.6&gt; &amp; OK"),
        "updated escaped title text not found in saved .kdenlive"
    );

    // Test rollback on mid-batch error: file on disk MUST remain byte-for-byte identical
    let snapshot_bytes = fs::read(&proj_path).expect("snapshot bytes before failed batch");

    let (rollback_err, is_err) = client.call_tool(
        6,
        "kdenlive_batch_edit",
        json!({
            "project_path": path_str(&proj_path),
            "stop_on_error": true,
            "operations": [
                {
                    "tool": "kdenlive_add_marker",
                    "arguments": { "time_tc": 1.0, "comment": "Must be rolled back" }
                },
                {
                    "tool": "kdenlive_set_track_state",
                    "arguments": { "track": "V1", "locked": true }
                },
                {
                    "tool": "kdenlive_trim_clip",
                    "arguments": { "track": "V1", "entry_index": 99, "in_tc": 0.0, "out_tc": 1.0 }
                }
            ]
        }),
    );
    assert!(is_err, "failing batch_edit must return isError=true");
    assert!(
        rollback_err["error"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .contains("rollback"),
        "rollback error should mention rollback: {rollback_err}"
    );

    let after_bytes = fs::read(&proj_path).expect("bytes after failed batch");
    assert_eq!(
        snapshot_bytes, after_bytes,
        "file on disk was modified despite batch_edit rollback!"
    );

    // Also test rollback when a non-mutation tool is included mid-batch
    let (_, is_err_non_mut) = client.call_tool(
        7,
        "kdenlive_batch_edit",
        json!({
            "project_path": path_str(&proj_path),
            "operations": [
                {
                    "tool": "kdenlive_add_marker",
                    "arguments": { "time_tc": 2.0, "comment": "Also rolled back" }
                },
                {
                    "tool": "kdenlive_inspect_project",
                    "arguments": {}
                }
            ]
        }),
    );
    assert!(is_err_non_mut);
    assert_eq!(
        snapshot_bytes,
        fs::read(&proj_path).unwrap(),
        "file on disk changed after unsupported tool in batch_edit"
    );
}

// ---------------------------------------------------------------------------
// 3. Kdenlive GUI multi-tractor project (23.08+ / 24.x / 26.x)
// ---------------------------------------------------------------------------

#[test]
fn e2e_gui_multi_tractor_project_flow() {
    let tmp = TempDir::new("gui_multi_tractor");
    let media_file = tmp.write_file("camera_a.mp4", b"dummy-gui-camera-clip");
    let media_path = path_str(&media_file);
    let proj_path = tmp.join("gui_project.kdenlive");

    let fixture_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<mlt LC_NUMERIC="C" producer="main_tractor" version="7.24.0">
  <profile description="HD 1080p 30 fps" width="1920" height="1080" progressive="1" sample_aspect_num="1" sample_aspect_den="1" display_aspect_num="16" display_aspect_den="9" frame_rate_num="30" frame_rate_den="1" colorspace="709"/>
  <producer id="black_track" in="00:00:00.000" out="00:05:00.000">
    <property name="length">9000</property>
    <property name="resource">0</property>
    <property name="mlt_service">color</property>
  </producer>
  <chain id="chain0" in="0" out="149">
    <property name="length">150</property>
    <property name="resource">{media_path}</property>
    <property name="mlt_service">avformat-novalidate</property>
    <property name="kdenlive:clipname">camera_a.mp4</property>
  </chain>
  <producer id="title_orig" in="0" out="89">
    <property name="length">90</property>
    <property name="mlt_service">kdenlivetitle</property>
    <property name="xmldata"><![CDATA[<kdenlivetitle duration="90" width="1920" height="1080" out="89"><item type="QGraphicsTextItem"><content>GUI Original &amp; Preserved</content></item></kdenlivetitle>]]></property>
  </producer>
  <playlist id="main_bin">
    <property name="kdenlive:docproperties.guides">[]</property>
    <entry producer="chain0" in="0" out="149"/>
  </playlist>
  <playlist id="playlist0">
    <entry producer="chain0" in="0" out="149"/>
  </playlist>
  <playlist id="playlist1"/>
  <tractor id="tractor0" in="0" out="149">
    <property name="kdenlive:audio_track">1</property>
    <property name="kdenlive:track_name">Audio 1</property>
    <track hide="video" producer="playlist0"/>
    <track hide="video" producer="playlist1"/>
    <filter id="internal_vol_a1">
      <property name="mlt_service">volume</property>
      <property name="internal_added">237</property>
    </filter>
  </tractor>
  <playlist id="playlist2">
    <entry producer="chain0" in="0" out="149"/>
  </playlist>
  <playlist id="playlist3"/>
  <tractor id="tractor1" in="0" out="149">
    <property name="kdenlive:track_name">Video 1</property>
    <track hide="audio" producer="playlist2"/>
    <track hide="audio" producer="playlist3"/>
  </tractor>
  <playlist id="playlist4"/>
  <playlist id="playlist5"/>
  <tractor id="tractor2" in="0" out="0">
    <property name="kdenlive:track_name">Video 2</property>
    <track hide="audio" producer="playlist4"/>
    <track hide="audio" producer="playlist5"/>
  </tractor>
  <tractor id="main_tractor" in="0" out="149">
    <property name="kdenlive:projectTractor">1</property>
    <track producer="black_track"/>
    <track hide="video" producer="tractor0"/>
    <track hide="audio" producer="tractor1"/>
    <track hide="audio" producer="tractor2"/>
    <transition id="transition0">
      <property name="a_track">0</property>
      <property name="b_track">1</property>
      <property name="mlt_service">mix</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
    <transition id="transition1">
      <property name="a_track">0</property>
      <property name="b_track">2</property>
      <property name="mlt_service">qtblend</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
    <transition id="transition2">
      <property name="a_track">0</property>
      <property name="b_track">3</property>
      <property name="mlt_service">qtblend</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
  </tractor>
</mlt>"#
    );
    fs::write(&proj_path, fixture_xml).expect("write GUI multi-tractor fixture");

    let mut client = McpClient::spawn();
    let _ = client.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    client.notify("notifications/initialized", None);

    // 1. Inspect initial GUI project
    let inspect1 = client.call_tool_ok(
        2,
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    let tracks1 = inspect1["tracks"].as_array().unwrap();
    assert_eq!(
        tracks1.len(),
        3,
        "GUI multi-tractor should expose 3 primary tracks, not secondary playlists: {inspect1}"
    );
    assert_eq!(tracks1[0]["id"], json!("playlist0"));
    assert_eq!(tracks1[0]["tractor_id"], json!("tractor0"));
    assert_eq!(tracks1[0]["is_audio"], json!(true));
    assert_eq!(tracks1[1]["id"], json!("playlist2"));
    assert_eq!(tracks1[1]["tractor_id"], json!("tractor1"));
    assert_eq!(tracks1[2]["id"], json!("playlist4"));
    assert_eq!(tracks1[2]["tractor_id"], json!("tractor2"));

    // 2. Validate initial GUI project
    let val1 = client.call_tool_ok(
        3,
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(val1["valid"], json!(true), "initial GUI validate failed: {val1}");
    assert_eq!(val1["error_count"], json!(0));

    // 3. Add title on "V2" -> MUST resolve to playlist4!
    let add_title = client.call_tool_ok(
        4,
        "kdenlive_add_title",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V2",
            "text": "Overlay em V2 (GUI)",
            "position_tc": 0.5,
            "duration": 2.0,
            "title_engine": "kdenlivetitle"
        }),
    );
    assert_eq!(add_title["status"], json!("title_added"));
    assert_eq!(
        add_title["track"],
        json!("playlist4"),
        "V2 in GUI multi-tractor must resolve to playlist4"
    );

    // 4. Mute "A1" -> must target tractor0 / playlist0
    let mute_a1 = client.call_tool_ok(
        5,
        "kdenlive_set_track_state",
        json!({
            "project_path": path_str(&proj_path),
            "track": "A1",
            "muted": true
        }),
    );
    assert_eq!(mute_a1["track_id"], json!("playlist0"));
    assert_eq!(mute_a1["tractor_id"], json!("tractor0"));
    assert_eq!(mute_a1["muted"], json!(true));

    // 5. Add filter on "V1" -> must resolve to playlist2
    let add_flt = client.call_tool_ok(
        6,
        "kdenlive_add_filter",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "mlt_service": "brightness",
            "params": { "level": "1.20" }
        }),
    );
    assert_eq!(add_flt["track"], json!("playlist2"));
    let filter_id = add_flt["filter_id"].as_str().unwrap().to_string();

    // 6. Update filter on "V1"
    let upd_flt = client.call_tool_ok(
        7,
        "kdenlive_update_filter",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "filter_id": filter_id,
            "params": { "level": "0.85" },
            "in_tc": 0.5,
            "out_tc": 2.5
        }),
    );
    assert_eq!(upd_flt["status"], json!("filter_updated"));
    assert_eq!(upd_flt["track"], json!("playlist2"));
    assert_eq!(upd_flt["filter_id"], json!(filter_id));

    // 7. Remove track "V2" -> removes tractor2 + playlist4 + playlist5 + transition2
    let rem_v2 = client.call_tool_ok(
        8,
        "kdenlive_remove_track",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V2"
        }),
    );
    assert_eq!(rem_v2["status"], json!("track_removed"));
    assert_eq!(rem_v2["track_id"], json!("playlist4"));
    assert_eq!(rem_v2["removed_tractor_index"], json!(3));
    assert_eq!(rem_v2["removed_transitions"], json!(1));

    // 8. Re-validate GUI project after all mutations
    let val2 = client.call_tool_ok(
        9,
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(val2["valid"], json!(true), "post-edit GUI validate failed: {val2}");
    assert_eq!(val2["error_count"], json!(0));

    // 9. Inspect final state & XML integrity
    let inspect2 = client.call_tool_ok(
        10,
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    let tracks2 = inspect2["tracks"].as_array().unwrap();
    assert_eq!(tracks2.len(), 2);
    let a1 = find_track(&inspect2, "playlist0");
    assert_eq!(a1["muted"], json!(true));
    let v1 = find_track(&inspect2, "playlist2");
    assert!(v1["filters"].as_array().unwrap().contains(&json!("brightness")));
    assert_eq!(v1["filter_details"][0]["in"], json!("15"));
    assert_eq!(v1["filter_details"][0]["out"], json!("74"));

    let saved_xml = fs::read_to_string(&proj_path).unwrap();
    assert!(!saved_xml.contains("id=\"tractor2\""));
    assert!(!saved_xml.contains("id=\"playlist4\""));
    assert!(!saved_xml.contains("id=\"playlist5\""));
    assert!(
        saved_xml.contains("<![CDATA[<kdenlivetitle"),
        "existing kdenlivetitle CDATA must survive GUI edits"
    );
}

// ---------------------------------------------------------------------------
// 4. Full CRUD + overlapping SRT subtitles with kdenlivetitle (zero drift)
// ---------------------------------------------------------------------------

#[test]
fn e2e_crud_and_overlapping_subtitles_kdenlivetitle() {
    let tmp = TempDir::new("crud_subs");
    let proj_path = tmp.join("crud.kdenlive");

    let mut client = McpClient::spawn();
    let _ = client.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    client.notify("notifications/initialized", None);

    client.call_tool_ok(
        2,
        "kdenlive_create_project",
        json!({
            "project_path": path_str(&proj_path),
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "video_tracks": 2,
            "audio_tracks": 1
        }),
    );

    // add_track
    let added_tr = client.call_tool_ok(
        3,
        "kdenlive_add_track",
        json!({
            "project_path": path_str(&proj_path),
            "name": "V3_Temp",
            "is_audio": false
        }),
    );
    assert_eq!(added_tr["status"], json!("track_added"));
    let new_tid = added_tr["track_id"].as_str().unwrap().to_string();

    // set_track_state (rename + hide + lock)
    let state = client.call_tool_ok(
        4,
        "kdenlive_set_track_state",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V3_Temp",
            "name": "B-Roll",
            "hidden": true,
            "locked": true
        }),
    );
    assert_eq!(state["track_id"], json!(new_tid));
    assert_eq!(state["name"], json!("B-Roll"));
    assert_eq!(state["hidden"], json!(true));
    assert_eq!(state["locked"], json!(true));

    // add_transition -> inspect -> remove_transition
    let tr_added = client.call_tool_ok(
        5,
        "kdenlive_add_transition",
        json!({
            "project_path": path_str(&proj_path),
            "mlt_service": "luma",
            "a_track": 0,
            "b_track": 1,
            "in_tc": 1.0,
            "out_tc": 2.5,
            "params": { "softness": "0.2" }
        }),
    );
    let tr_id = tr_added["transition_id"].as_str().unwrap().to_string();

    let inspect_tr = client.call_tool_ok(
        6,
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(
        inspect_tr["custom_transitions"].as_array().unwrap().len(),
        1
    );
    assert_eq!(inspect_tr["custom_transitions"][0]["id"], json!(tr_id));

    let tr_removed = client.call_tool_ok(
        7,
        "kdenlive_remove_transition",
        json!({
            "project_path": path_str(&proj_path),
            "transition_id": tr_id
        }),
    );
    assert_eq!(tr_removed["removed_count"], json!(1));

    // add_marker (x2) -> remove_marker (by comment, then by index)
    client.call_tool_ok(
        8,
        "kdenlive_add_marker",
        json!({
            "project_path": path_str(&proj_path),
            "time_tc": 1.0,
            "comment": "Intro"
        }),
    );
    client.call_tool_ok(
        9,
        "kdenlive_add_marker",
        json!({
            "project_path": path_str(&proj_path),
            "time_tc": 3.5,
            "comment": "Outro"
        }),
    );
    let rem_m1 = client.call_tool_ok(
        10,
        "kdenlive_remove_marker",
        json!({
            "project_path": path_str(&proj_path),
            "comment": "Intro"
        }),
    );
    assert_eq!(rem_m1["removed_count"], json!(1));

    let rem_m2 = client.call_tool_ok(
        11,
        "kdenlive_remove_marker",
        json!({
            "project_path": path_str(&proj_path),
            "index": 0
        }),
    );
    assert_eq!(rem_m2["removed_count"], json!(1));

    // remove_track by renamed alias "B-Roll"
    let rem_track = client.call_tool_ok(
        12,
        "kdenlive_remove_track",
        json!({
            "project_path": path_str(&proj_path),
            "track": "B-Roll"
        }),
    );
    assert_eq!(rem_track["track_id"], json!(new_tid));

    // Overlapping SRT subtitles with title_engine="kdenlivetitle" -> verify NO drift!
    let srt_content = "\
1
00:00:01,000 --> 00:00:03,500
Primeira legenda normal

2
00:00:02,500 --> 00:00:05,000
Sobrepõe a primeira & ajusta

3
00:00:03,000 --> 00:00:04,500
Totalmente coberta deve ser ignorada

4
00:00:07,000 --> 00:00:09,000
Após gap sem drift nenhum
";
    let srt_path = tmp.write_file("overlap.srt", srt_content.as_bytes());

    let sub_res = client.call_tool_ok(
        13,
        "kdenlive_import_subtitles",
        json!({
            "project_path": path_str(&proj_path),
            "srt_path": path_str(&srt_path),
            "track": "V2",
            "title_engine": "kdenlivetitle"
        }),
    );
    assert_eq!(sub_res["status"], json!("subtitles_imported"));
    assert_eq!(sub_res["cues_imported"], json!(3));
    assert_eq!(sub_res["adjusted_overlaps"], json!(2));
    assert_eq!(sub_res["skipped_overlaps"], json!(1));

    let inspect_end = client.call_tool_ok(
        14,
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert!(inspect_end["custom_transitions"].as_array().unwrap().is_empty());
    assert!(inspect_end["markers"].as_array().unwrap().is_empty());

    let v2 = find_track(&inspect_end, "track_v2");
    let entries = v2["entries"].as_array().unwrap();
    // Expect: [blank 0..1, cue1 1..3.5, cue2 3.5..5.0, blank 5.0..7.0, cue4 7.0..9.0]
    let clips: Vec<&Value> = entries
        .iter()
        .filter(|e| e["type"] == json!("entry"))
        .collect();
    assert_eq!(clips.len(), 3, "expected 3 subtitle clips in V2: {v2}");
    assert!((clips[0]["start_s"].as_f64().unwrap() - 1.0).abs() < 0.01);
    assert!((clips[0]["end_s"].as_f64().unwrap() - 3.5).abs() < 0.01);
    assert!((clips[1]["start_s"].as_f64().unwrap() - 3.5).abs() < 0.01);
    assert!((clips[1]["end_s"].as_f64().unwrap() - 5.0).abs() < 0.01);
    // Cue 4 MUST start right at 7.000s and end at 9.000s (no cumulative drift!)
    assert!(
        (clips[2]["start_s"].as_f64().unwrap() - 7.0).abs() < 0.01,
        "subtitle drift detected on cue 4 start: {}",
        clips[2]
    );
    assert!(
        (clips[2]["end_s"].as_f64().unwrap() - 9.0).abs() < 0.01,
        "subtitle drift detected on cue 4 end: {}",
        clips[2]
    );

    let val = client.call_tool_ok(
        15,
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(val["valid"], json!(true), "validation failed: {val}");
    assert_eq!(val["error_count"], json!(0));

    let saved_xml = fs::read_to_string(&proj_path).unwrap();
    assert_eq!(
        saved_xml.matches("<![CDATA[<kdenlivetitle").count(),
        3,
        "expected 3 kdenlivetitle CDATA blocks in saved project"
    );
}

// ---------------------------------------------------------------------------
// 5. Frame precision stress test at fractional 29.97fps (30000/1001) & 60fps
// ---------------------------------------------------------------------------

fn run_frame_precision_stress(fps_num: u32, fps_den: u32) {
    let tmp = TempDir::new(&format!("fps_{fps_num}_{fps_den}"));
    let proj_path = tmp.join(&format!("stress_{fps_num}_{fps_den}.kdenlive"));
    let media_file = tmp.write_file("source.mp4", b"dummy-stress-media");

    let mut client = McpClient::spawn();
    let _ = client.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    client.notify("notifications/initialized", None);

    let mut req_id = 2i64;
    let mut next_id = || {
        let cur = req_id;
        req_id += 1;
        cur
    };

    client.call_tool_ok(
        next_id(),
        "kdenlive_create_project",
        json!({
            "project_path": path_str(&proj_path),
            "width": 1920,
            "height": 1080,
            "fps_num": fps_num,
            "fps_den": fps_den,
            "video_tracks": 1,
            "audio_tracks": 1
        }),
    );

    client.call_tool_ok(
        next_id(),
        "kdenlive_import_media",
        json!({
            "project_path": path_str(&proj_path),
            "media_path": path_str(&media_file),
            "duration_seconds": 20.0,
            "producer_id": "src1"
        }),
    );

    client.call_tool_ok(
        next_id(),
        "kdenlive_add_clip",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "producer_id": "src1",
            "in_tc": 0.0,
            "out_tc": 10.0
        }),
    );

    let fps = fps_num as f64 / fps_den as f64;
    let expected_initial_frames = (10.0 * fps).round() as u64;
    let expected_out_frame = expected_initial_frames - 1;

    let inspect0 = client.call_tool_ok(
        next_id(),
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    let e0 = &find_track(&inspect0, "track_v1")["entries"][0];
    assert_eq!(e0["in_frame"].as_u64().unwrap(), 0);
    assert_eq!(
        e0["out_frame"].as_u64().unwrap(),
        expected_out_frame,
        "initial out_frame mismatch at {fps_num}/{fps_den}"
    );

    // Perform 6 consecutive in_tc-only trims: out_frame MUST stay rock-solid (zero drift!)
    let mut last_in_frame = 0u64;
    for in_s in [0.25, 0.75, 1.333, 2.0, 2.5, 3.0] {
        let trim_res = client.call_tool_ok(
            next_id(),
            "kdenlive_trim_clip",
            json!({
                "project_path": path_str(&proj_path),
                "track": "V1",
                "entry_index": 0,
                "in_tc": in_s
            }),
        );
        let parsed_out: u64 = trim_res["out"].as_str().unwrap().parse().unwrap();
        let parsed_in: u64 = trim_res["in"].as_str().unwrap().parse().unwrap();
        assert_eq!(
            parsed_out, expected_out_frame,
            "in_tc-only trim ({in_s}s) drifted out_frame at {fps_num}/{fps_den}!"
        );
        assert!(parsed_in > last_in_frame);
        last_in_frame = parsed_in;
    }

    let trimmed_total_frames = expected_out_frame - last_in_frame + 1;

    // Split twice -> 3 contiguous segments with ZERO frame loss or overlap
    client.call_tool_ok(
        next_id(),
        "kdenlive_split_clip",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "entry_index": 0,
            "split_at": 2.0,
            "relative_to_clip": true
        }),
    );
    client.call_tool_ok(
        next_id(),
        "kdenlive_split_clip",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "entry_index": 1,
            "split_at": 2.5,
            "relative_to_clip": true
        }),
    );

    let inspect_split = client.call_tool_ok(
        next_id(),
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    let split_entries = find_track(&inspect_split, "track_v1")["entries"]
        .as_array()
        .unwrap();
    assert_eq!(split_entries.len(), 3);

    let seg0_in = split_entries[0]["in_frame"].as_u64().unwrap();
    let seg0_out = split_entries[0]["out_frame"].as_u64().unwrap();
    let seg1_in = split_entries[1]["in_frame"].as_u64().unwrap();
    let seg1_out = split_entries[1]["out_frame"].as_u64().unwrap();
    let seg2_in = split_entries[2]["in_frame"].as_u64().unwrap();
    let seg2_out = split_entries[2]["out_frame"].as_u64().unwrap();

    assert_eq!(seg0_in, last_in_frame);
    assert_eq!(seg0_out + 1, seg1_in, "gap/overlap between seg 0 and seg 1");
    assert_eq!(seg1_out + 1, seg2_in, "gap/overlap between seg 1 and seg 2");
    assert_eq!(seg2_out, expected_out_frame);

    let seg0_frames = seg0_out - seg0_in + 1;
    let seg1_frames = seg1_out - seg1_in + 1;
    let seg2_frames = seg2_out - seg2_in + 1;
    assert_eq!(
        seg0_frames + seg1_frames + seg2_frames,
        trimmed_total_frames,
        "frame count changed across splits at {fps_num}/{fps_den}"
    );

    // Non-ripple remove of middle segment -> replaced with exact-length blank!
    let rem_res = client.call_tool_ok(
        next_id(),
        "kdenlive_remove_clip",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "entry_index": 1,
            "ripple": false
        }),
    );
    assert_eq!(rem_res["status"], json!("replaced_with_blank"));

    let inspect_after = client.call_tool_ok(
        next_id(),
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    let after_entries = find_track(&inspect_after, "track_v1")["entries"]
        .as_array()
        .unwrap();
    assert_eq!(after_entries.len(), 3);
    assert_eq!(after_entries[1]["type"], json!("blank"));
    let blank_frames: u64 = after_entries[1]["length"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        blank_frames, seg1_frames,
        "non-ripple blank length mismatch at {fps_num}/{fps_den}"
    );
    assert_eq!(
        seg0_frames + blank_frames + seg2_frames,
        trimmed_total_frames,
        "total timeline frames changed after non-ripple remove at {fps_num}/{fps_den}"
    );

    // Validate project at fractional/high FPS
    let val = client.call_tool_ok(
        next_id(),
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(
        val["valid"],
        json!(true),
        "validation failed at {fps_num}/{fps_den}: {val}"
    );
    assert_eq!(val["error_count"], json!(0));
}

#[test]
fn e2e_frame_precision_stress_2997_and_60fps() {
    run_frame_precision_stress(30000, 1001);
    run_frame_precision_stress(60, 1);
}

// ---------------------------------------------------------------------------
// 6. Adversarial edge cases: GUI multi-tractor middle-track removal,
//    auto_link in GUI projects, partial batch_edit, filter clear/remove,
//    and CDATA boundary characters ("]]>") in kdenlivetitle
// ---------------------------------------------------------------------------

#[test]
fn e2e_gui_multi_tractor_auto_link_middle_remove_and_add_track() {
    let tmp = TempDir::new("gui_adv");
    let media_file = tmp.write_file("av_sync.mp4", b"dummy-av-sync");
    let media_path = path_str(&media_file);
    let proj_path = tmp.join("gui_adv.kdenlive");

    let fixture_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<mlt LC_NUMERIC="C" producer="main_tractor" version="7.24.0">
  <profile description="HD 1080p 30 fps" width="1920" height="1080" progressive="1" sample_aspect_num="1" sample_aspect_den="1" display_aspect_num="16" display_aspect_den="9" frame_rate_num="30" frame_rate_den="1" colorspace="709"/>
  <producer id="black_track" in="0" out="8999">
    <property name="length">9000</property>
    <property name="resource">0</property>
    <property name="mlt_service">color</property>
  </producer>
  <chain id="chain0" in="0" out="299">
    <property name="length">300</property>
    <property name="resource">{media_path}</property>
    <property name="mlt_service">avformat-novalidate</property>
  </chain>
  <playlist id="main_bin">
    <property name="kdenlive:docproperties.guides">[]</property>
    <entry producer="chain0" in="0" out="299"/>
  </playlist>
  <playlist id="playlist0">
    <entry producer="chain0" in="0" out="299"/>
  </playlist>
  <playlist id="playlist1"/>
  <tractor id="tractor0" in="0" out="299">
    <property name="kdenlive:audio_track">1</property>
    <property name="kdenlive:track_name">Audio 1</property>
    <track hide="video" producer="playlist0"/>
    <track hide="video" producer="playlist1"/>
  </tractor>
  <playlist id="playlist2">
    <entry producer="chain0" in="0" out="299"/>
  </playlist>
  <playlist id="playlist3"/>
  <tractor id="tractor1" in="0" out="299">
    <property name="kdenlive:track_name">Video 1</property>
    <track hide="audio" producer="playlist2"/>
    <track hide="audio" producer="playlist3"/>
  </tractor>
  <playlist id="playlist4"/>
  <playlist id="playlist5"/>
  <tractor id="tractor2" in="0" out="0">
    <property name="kdenlive:track_name">Video 2</property>
    <track hide="audio" producer="playlist4"/>
    <track hide="audio" producer="playlist5"/>
  </tractor>
  <tractor id="main_tractor" in="0" out="299">
    <property name="kdenlive:projectTractor">1</property>
    <track producer="black_track"/>
    <track hide="video" producer="tractor0"/>
    <track hide="audio" producer="tractor1"/>
    <track hide="audio" producer="tractor2"/>
    <transition id="transition0">
      <property name="a_track">0</property>
      <property name="b_track">1</property>
      <property name="mlt_service">mix</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
    <transition id="transition1">
      <property name="a_track">0</property>
      <property name="b_track">2</property>
      <property name="mlt_service">qtblend</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
    <transition id="transition2">
      <property name="a_track">0</property>
      <property name="b_track">3</property>
      <property name="mlt_service">qtblend</property>
      <property name="always_active">1</property>
      <property name="internal_added">237</property>
    </transition>
  </tractor>
</mlt>"#
    );
    fs::write(&proj_path, fixture_xml).expect("write gui adv fixture");

    let mut client = McpClient::spawn();
    let _ = client.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    client.notify("notifications/initialized", None);

    // auto_link split on V1 (playlist2) must link to A1 (playlist0), ignoring secondary playlists
    let split = client.call_tool_ok(
        2,
        "kdenlive_split_clip",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "entry_index": 0,
            "split_at": 4.0,
            "auto_link": true
        }),
    );
    assert_eq!(split["track"], json!("playlist2"));
    assert_eq!(split["linked_results"].as_array().unwrap().len(), 1);
    assert_eq!(split["linked_results"][0]["track"], json!("playlist0"));

    // Remove MIDDLE track V1 (tractor1 at index 2) while V2 (tractor2 at index 3) remains -> must reindex transition2!
    let rem_mid = client.call_tool_ok(
        3,
        "kdenlive_remove_track",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1"
        }),
    );
    assert_eq!(rem_mid["track_id"], json!("playlist2"));
    assert_eq!(rem_mid["removed_tractor_index"], json!(2));

    let val1 = client.call_tool_ok(
        4,
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(
        val1["valid"],
        json!(true),
        "middle-track removal in GUI project broke validation: {val1}"
    );
    assert_eq!(val1["error_count"], json!(0));

    // Add a new track to the GUI multi-tractor project and re-validate
    let add_tr = client.call_tool_ok(
        5,
        "kdenlive_add_track",
        json!({
            "project_path": path_str(&proj_path),
            "name": "V_Extra",
            "is_audio": false
        }),
    );
    assert_eq!(add_tr["status"], json!("track_added"));

    let val2 = client.call_tool_ok(
        6,
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(
        val2["valid"],
        json!(true),
        "adding track to GUI project broke validation: {val2}"
    );
    assert_eq!(val2["error_count"], json!(0));
}

#[test]
fn e2e_partial_batch_filter_clear_and_cdata_boundary_in_title() {
    let tmp = TempDir::new("edge_cases");
    let proj_path = tmp.join("edge.kdenlive");

    let mut client = McpClient::spawn();
    let _ = client.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    client.notify("notifications/initialized", None);

    client.call_tool_ok(
        2,
        "kdenlive_create_project",
        json!({
            "project_path": path_str(&proj_path),
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "video_tracks": 2,
            "audio_tracks": 1
        }),
    );

    // 1. Partial batch with stop_on_error: false
    let partial = client.call_tool_ok(
        3,
        "kdenlive_batch_edit",
        json!({
            "project_path": path_str(&proj_path),
            "stop_on_error": false,
            "operations": [
                {
                    "tool": "kdenlive_add_marker",
                    "arguments": { "time_tc": 1.0, "comment": "Kept 1" }
                },
                {
                    "tool": "kdenlive_trim_clip",
                    "arguments": { "track": "V1", "entry_index": 5, "in_tc": 0.0, "out_tc": 1.0 }
                },
                {
                    "tool": "kdenlive_add_marker",
                    "arguments": { "time_tc": 2.0, "comment": "Kept 2" }
                }
            ]
        }),
    );
    assert_eq!(partial["operations_succeeded"], json!(2));
    assert_eq!(partial["operations_failed"], json!(1));

    // 2. Add filter -> update with in_tc/out_tc -> clear in_tc/out_tc with null -> remove filter
    let flt = client.call_tool_ok(
        4,
        "kdenlive_add_filter",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "mlt_service": "brightness",
            "params": { "level": "1.1" },
            "in_tc": 1.0,
            "out_tc": 3.0
        }),
    );
    let flt_id = flt["filter_id"].as_str().unwrap().to_string();

    client.call_tool_ok(
        5,
        "kdenlive_update_filter",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "filter_id": flt_id,
            "params": { "level": "0.9" },
            "in_tc": null,
            "out_tc": ""
        }),
    );
    let insp_flt = client.call_tool_ok(
        6,
        "kdenlive_inspect_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    let v1_flts = find_track(&insp_flt, "track_v1")["filter_details"]
        .as_array()
        .unwrap();
    assert_eq!(v1_flts.len(), 1);
    assert!(v1_flts[0]["in"].is_null(), "in_tc should be cleared: {}", v1_flts[0]);
    assert!(v1_flts[0]["out"].is_null(), "out_tc should be cleared: {}", v1_flts[0]);

    let rem_flt = client.call_tool_ok(
        7,
        "kdenlive_remove_filter",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "filter_id": flt_id
        }),
    );
    assert_eq!(rem_flt["removed_count"], json!(1));

    // 3. kdenlivetitle with XML-sensitive characters & CDATA terminator sequence "]]>"
    let t_add = client.call_tool_ok(
        8,
        "kdenlive_add_title",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V2",
            "text": "Init ]]> & <xml>",
            "duration": 2.0,
            "title_engine": "kdenlivetitle"
        }),
    );
    let tid = t_add["producer_id"].as_str().unwrap().to_string();

    client.call_tool_ok(
        9,
        "kdenlive_update_title",
        json!({
            "project_path": path_str(&proj_path),
            "producer_id": tid,
            "text": "Updated ]]> & <tag>"
        }),
    );

    // Reloading & validating the saved project proves the XML/CDATA remained well-formed!
    let val = client.call_tool_ok(
        10,
        "kdenlive_validate_project",
        json!({ "project_path": path_str(&proj_path) }),
    );
    assert_eq!(val["valid"], json!(true), "CDATA boundary test broke XML: {val}");
    assert_eq!(val["error_count"], json!(0));
}

#[test]
fn e2e_real_melt_and_ffmpeg_lut3d_and_volume_db_runtime() {
    let mut client = McpClient::spawn();
    let _ = client.request(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    let env_info = client.call_tool_ok(2, "kdenlive_check_environment", json!({}));
    let ready_render = env_info["ready_for_rendering"].as_bool().unwrap_or(false);
    let ready_ffmpeg = env_info["ready_for_ffmpeg_ops"].as_bool().unwrap_or(false);
    if !ready_render || !ready_ffmpeg {
        // Gracefully skip on environments without melt/ffmpeg installed
        return;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().expect("repo root");
    let overlay_mp4 = repo_root.join("assets").join("overlays").join("warm_light_leak_sweep.mp4");
    let sfx_wav = repo_root.join("assets").join("sfx").join("celestial_pad_d.wav");
    if !overlay_mp4.is_file() || !sfx_wav.is_file() {
        return;
    }

    let tmp = TempDir::new("real_runtime");

    // 1. Verify avfilter.lut3d ACTUALLY alters rendered pixels (catches C\:/ escaping bug on Windows!)
    let p_plain = tmp.join("lut_plain.kdenlive");
    let p_lut = tmp.join("lut_applied.kdenlive");
    let png_plain = tmp.join("plain.png");
    let png_lut = tmp.join("lut.png");

    client.call_tool_ok(10, "kdenlive_auto_project_from_media", json!({
        "project_path": path_str(&p_plain),
        "media_path": path_str(&overlay_mp4),
        "overwrite": true
    }));
    client.call_tool_ok(11, "kdenlive_render_preview", json!({
        "project_path": path_str(&p_plain),
        "output_path": path_str(&png_plain),
        "time_tc": 1.0
    }));

    client.call_tool_ok(12, "kdenlive_auto_project_from_media", json!({
        "project_path": path_str(&p_lut),
        "media_path": path_str(&overlay_mp4),
        "overwrite": true
    }));
    client.call_tool_ok(13, "kdenlive_apply_lut", json!({
        "project_path": path_str(&p_lut),
        "lut": "teal_and_gold",
        "assets_dir": path_str(&repo_root.join("assets")),
        "track": "V1",
        "entry_index": 0
    }));
    let prev_resp = client.request(14, "tools/call", json!({
        "name": "kdenlive_render_preview",
        "arguments": {
            "project_path": path_str(&p_lut),
            "output_path": path_str(&png_lut),
            "time_tc": 1.0,
            "return_image": true
        }
    }));
    assert_eq!(prev_resp["result"]["isError"], json!(false));
    let content_arr = prev_resp["result"]["content"].as_array().expect("content array");
    assert!(
        content_arr.iter().any(|c| c["type"] == "image" && c["mimeType"] == "image/png"),
        "expected inline base64 PNG image in MCP content: {prev_resp}"
    );
    let plain_bytes = fs::read(&png_plain).expect("read plain.png");
    let lut_bytes = fs::read(&png_lut).expect("read lut.png");
    assert_ne!(
        plain_bytes, lut_bytes,
        "avfilter.lut3d did not alter rendered pixels! Check av.file path formatting."
    );

    // 2. Verify MLT volume filter uses dB scale (volume=1.0 -> 0 dB vs volume=0.25 -> -12 dB)
    let p_v0 = tmp.join("vol_0db.kdenlive");
    let p_vlow = tmp.join("vol_low.kdenlive");
    let mp4_v0 = tmp.join("vol_0db.mp4");
    let mp4_vlow = tmp.join("vol_low.mp4");

    client.call_tool_ok(20, "kdenlive_create_project", json!({
        "project_path": path_str(&p_v0), "width": 320, "height": 240, "fps_num": 30, "fps_den": 1, "overwrite": true
    }));
    client.call_tool_ok(21, "kdenlive_batch_edit", json!({
        "project_path": path_str(&p_v0),
        "operations": [
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "media_path": path_str(&overlay_mp4), "duration": 2.0 } },
            { "tool": "kdenlive_add_sfx", "arguments": { "track": "A1", "sfx": path_str(&sfx_wav), "volume": 1.0, "duration": 2.0 } }
        ]
    }));
    client.call_tool_ok(22, "kdenlive_export_video", json!({
        "project_path": path_str(&p_v0), "output_path": path_str(&mp4_v0), "preset": "fast_preview", "hw_accel": "cpu"
    }));

    client.call_tool_ok(23, "kdenlive_create_project", json!({
        "project_path": path_str(&p_vlow), "width": 320, "height": 240, "fps_num": 30, "fps_den": 1, "overwrite": true
    }));
    client.call_tool_ok(24, "kdenlive_batch_edit", json!({
        "project_path": path_str(&p_vlow),
        "operations": [
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "media_path": path_str(&overlay_mp4), "duration": 2.0 } },
            { "tool": "kdenlive_add_sfx", "arguments": { "track": "A1", "sfx": path_str(&sfx_wav), "volume": 0.25, "duration": 2.0 } }
        ]
    }));
    client.call_tool_ok(25, "kdenlive_export_video", json!({
        "project_path": path_str(&p_vlow), "output_path": path_str(&mp4_vlow), "preset": "fast_preview", "hw_accel": "cpu"
    }));

    let a0 = client.call_tool_ok(26, "kdenlive_analyze_audio", json!({ "media_path": path_str(&mp4_v0) }));
    let alow = client.call_tool_ok(27, "kdenlive_analyze_audio", json!({ "media_path": path_str(&mp4_vlow) }));
    let m0 = a0["mean_volume_db"].as_f64().expect("mean_volume_db 0db");
    let mlow = alow["mean_volume_db"].as_f64().expect("mean_volume_db low");
    let delta = mlow - m0;
    assert!(
        (-13.5..=-10.5).contains(&delta),
        "expected ~-12.0 dB attenuation for volume=0.25, got delta={delta:.2} dB (m0={m0}, mlow={mlow})"
    );

    // 3. Verify export_video clamps to exact video duration even if audio track is longer (no checkerboard tail!)
    let p_over = tmp.join("audio_overhang.kdenlive");
    let mp4_over = tmp.join("audio_overhang.mp4");
    client.call_tool_ok(28, "kdenlive_create_project", json!({
        "project_path": path_str(&p_over), "width": 320, "height": 240, "fps_num": 25, "fps_den": 1, "overwrite": true
    }));
    client.call_tool_ok(29, "kdenlive_batch_edit", json!({
        "project_path": path_str(&p_over),
        "operations": [
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "media_path": path_str(&overlay_mp4), "duration": 1.0 } },
            { "tool": "kdenlive_add_sfx", "arguments": { "track": "A1", "sfx": path_str(&sfx_wav), "volume": 0.5, "duration": 2.5, "clamp_to_video": false } }
        ]
    }));
    client.call_tool_ok(30, "kdenlive_export_video", json!({
        "project_path": path_str(&p_over), "output_path": path_str(&mp4_over), "preset": "fast_preview", "hw_accel": "cpu"
    }));
    let over_probe = client.call_tool_ok(31, "kdenlive_probe_media", json!({ "media_path": path_str(&mp4_over) }));
    let over_dur = over_probe["video_duration_seconds"]
        .as_f64()
        .or_else(|| over_probe["duration_seconds"].as_f64())
        .expect("exported video duration");
    assert!(
        over_dur <= 1.15,
        "export_video failed to clamp longer audio track to 1.0s video duration (got {over_dur:.3}s — risks trailing checkerboard!)"
    );
}

// ---------------------------------------------------------------------------
// 9. v0.7.0 features E2E: undo/snapshots, chapters, chroma key, styled ASS,
//    proxy swap, summary_only/track inspect, named transitions & ping-pong
// ---------------------------------------------------------------------------

#[test]
fn e2e_v070_undo_chapters_chroma_ass_proxy_inspect_and_transitions() {
    let tmp = TempDir::new("v070_features");
    let proj_path = tmp.join("v070.kdenlive");
    let clip_orig = tmp.write_file("clip_4k.mp4", b"4k-video");
    let clip_proxy = tmp.write_file("clip_proxy.mp4", b"proxy-video");
    let clip2 = tmp.write_file("clip_b.mp4", b"clip-b");
    let srt_file = tmp.write_file(
        "captions.srt",
        b"1\n00:00:00,200 --> 00:00:02,000\nLegenda Reels v0.7\n\n2\n00:00:02,500 --> 00:00:04,500\nDestaque Karaoke\n",
    );

    let mut client = McpClient::spawn();
    let _ = client.request(1, "initialize", json!({ "protocolVersion": "2025-06-18" }));
    client.notify("notifications/initialized", None);

    // Save 1: create project
    client.call_tool_ok(2, "kdenlive_create_project", json!({
        "project_path": path_str(&proj_path),
        "width": 1080,
        "height": 1920,
        "fps_num": 30,
        "fps_den": 1,
        "video_tracks": 2,
        "audio_tracks": 1
    }));

    // Save 2: marker 1 + clips + chroma key + styled ASS subtitles in batch_edit
    let batch = client.call_tool_ok(3, "kdenlive_batch_edit", json!({
        "project_path": path_str(&proj_path),
        "operations": [
            { "tool": "kdenlive_import_media", "arguments": { "media_path": path_str(&clip_orig), "duration_seconds": 6.0, "producer_id": "p_main" } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V1", "producer_id": "p_main" } },
            { "tool": "kdenlive_add_clip", "arguments": { "track": "V2", "producer_id": "p_main", "in_tc": 0.0, "out_tc": 3.0 } },
            { "tool": "kdenlive_add_chroma_key", "arguments": { "track": "V2", "entry_index": 0, "key_color": "#00FF00", "similarity": 0.2, "blend": 0.08, "despill": true } },
            { "tool": "kdenlive_add_styled_subtitles", "arguments": { "track": "V1", "srt_path": path_str(&srt_file), "style_preset": "karaoke_highlight", "uppercase": true } },
            { "tool": "kdenlive_add_marker", "arguments": { "time_tc": 0.0, "comment": "Intro" } }
        ]
    }));
    assert_eq!(batch["operations_succeeded"], json!(6));

    // Verify ASS file generated
    let ass_path_str = batch["results"][4]["result"]["ass_path"].as_str().expect("ass_path");
    assert!(Path::new(ass_path_str).is_file(), "ASS file should exist at {ass_path_str}");

    // Save 3: add second marker
    client.call_tool_ok(4, "kdenlive_add_marker", json!({
        "project_path": path_str(&proj_path),
        "time_tc": 65.0,
        "comment": "Parte 2"
    }));

    // Export chapters (youtube + ffmetadata + file)
    let chap_file = tmp.join("chapters.txt");
    let ch_yt = client.call_tool_ok(5, "kdenlive_export_chapters", json!({
        "project_path": path_str(&proj_path),
        "format": "youtube",
        "output_path": path_str(&chap_file)
    }));
    assert_eq!(ch_yt["written"], json!(true));
    assert_eq!(ch_yt["content"], json!("00:00 Intro\n01:05 Parte 2"));

    let ch_ff = client.call_tool_ok(6, "kdenlive_export_chapters", json!({
        "project_path": path_str(&proj_path),
        "format": "ffmetadata"
    }));
    assert!(ch_ff["content"].as_str().unwrap().contains(";FFMETADATA1"));

    // Proxy swap round-trip (to_proxy -> to_original all=true)
    let to_p = client.call_tool_ok(7, "kdenlive_swap_proxy", json!({
        "project_path": path_str(&proj_path),
        "mode": "to_proxy",
        "producer_id": "p_main",
        "proxy_path": path_str(&clip_proxy)
    }));
    assert_eq!(to_p["status"], json!("swapped_to_proxy"));

    let to_orig = client.call_tool_ok(8, "kdenlive_swap_proxy", json!({
        "project_path": path_str(&proj_path),
        "mode": "to_original",
        "all": true
    }));
    assert_eq!(to_orig["restored_count"], json!(1));

    // Named track transition add & remove ("V1" / "V2")
    let tr_add = client.call_tool_ok(9, "kdenlive_add_transition", json!({
        "project_path": path_str(&proj_path),
        "mlt_service": "luma",
        "a_track": "V1",
        "b_track": "V2",
        "in_tc": 1.0,
        "out_tc": 2.0
    }));
    assert_eq!(tr_add["a_track"], json!(0));
    assert_eq!(tr_add["b_track"], json!(1));

    let tr_rem = client.call_tool_ok(10, "kdenlive_remove_transition", json!({
        "project_path": path_str(&proj_path),
        "a_track": "V1",
        "b_track": "V2"
    }));
    assert_eq!(tr_rem["removed_count"], json!(1));

    // Compact inspect_project (summary_only + track filter)
    let insp_sum = client.call_tool_ok(11, "kdenlive_inspect_project", json!({
        "project_path": path_str(&proj_path),
        "summary_only": true,
        "track": "V1"
    }));
    assert_eq!(insp_sum["summary_only"], json!(true));
    assert_eq!(insp_sum["tracks"].as_array().unwrap().len(), 1);
    assert_eq!(insp_sum["tracks"][0]["id"], json!("track_v1"));
    assert!(insp_sum["tracks"][0].get("entries").is_none());

    // Snapshots list + consecutive undo
    let snaps = client.call_tool_ok(12, "kdenlive_list_snapshots", json!({
        "project_path": path_str(&proj_path)
    }));
    assert!(snaps["count"].as_u64().unwrap() >= 3, "expected >=3 snapshots: {snaps}");

    // Undo back 5 steps to before marker "Parte 2" was added
    let undo_res = client.call_tool_ok(13, "kdenlive_undo", json!({
        "project_path": path_str(&proj_path),
        "steps": 5
    }));
    assert_eq!(undo_res["status"], json!("restored"));
    let ch_after = client.call_tool_ok(14, "kdenlive_export_chapters", json!({
        "project_path": path_str(&proj_path),
        "format": "youtube"
    }));
    assert_eq!(ch_after["chapter_count"], json!(1));
    assert_eq!(ch_after["content"], json!("00:00 Intro"));

    // Ping-pong cross transition V2 -> V1
    let p_pp = tmp.join("pingpong.kdenlive");
    client.call_tool_ok(15, "kdenlive_create_project", json!({
        "project_path": path_str(&p_pp), "width": 640, "height": 360, "fps_num": 30, "fps_den": 1
    }));
    client.call_tool_ok(16, "kdenlive_add_clip", json!({
        "project_path": path_str(&p_pp), "track": "V2", "media_path": path_str(&clip_orig), "duration": 4.0
    }));
    let pp_res = client.call_tool_ok(17, "kdenlive_add_cross_transition", json!({
        "project_path": path_str(&p_pp),
        "media_path": path_str(&clip2),
        "from_track": "V2",
        "to_track": "V1",
        "overlap_s": 0.5,
        "include_audio": false
    }));
    assert_eq!(pp_res["a_track"], json!(0));
    assert_eq!(pp_res["b_track"], json!(1));
    assert_eq!(pp_res["reverse"], json!(true));
}

// ---------------------------------------------------------------------------
// 10. Real melt + ffmpeg v0.7.0 validation: ASS render, chroma key, vidstab,
//     streaming progress & cooperative cancellation
// ---------------------------------------------------------------------------

#[test]
fn e2e_real_melt_and_ffmpeg_v070_ass_chromakey_stabilize_and_cancel() {
    let mut client = McpClient::spawn();
    let _ = client.request(1, "initialize", json!({ "protocolVersion": "2025-06-18" }));
    let env_info = client.call_tool_ok(2, "kdenlive_check_environment", json!({}));
    if !env_info["ready_for_rendering"].as_bool().unwrap_or(false)
        || !env_info["ready_for_ffmpeg_ops"].as_bool().unwrap_or(false)
    {
        return;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().expect("repo root");
    let overlay_mp4 = repo_root.join("assets").join("overlays").join("warm_light_leak_sweep.mp4");
    if !overlay_mp4.is_file() {
        return;
    }

    let tmp = TempDir::new("real_v070");

    // 1. Real melt render test for avfilter.ass (styled subtitles must visibly alter pixels!)
    let p_plain = tmp.join("ass_plain.kdenlive");
    let p_ass = tmp.join("ass_styled.kdenlive");
    let png_plain = tmp.join("ass_plain.png");
    let png_ass = tmp.join("ass_styled.png");
    let srt_file = tmp.write_file(
        "test.srt",
        b"1\n00:00:00,000 --> 00:00:04,000\nTESTE LEGENDA VISIVEL ASS\n",
    );

    client.call_tool_ok(10, "kdenlive_auto_project_from_media", json!({
        "project_path": path_str(&p_plain), "media_path": path_str(&overlay_mp4), "overwrite": true
    }));
    client.call_tool_ok(11, "kdenlive_render_preview", json!({
        "project_path": path_str(&p_plain), "output_path": path_str(&png_plain), "time_tc": 1.0
    }));

    client.call_tool_ok(12, "kdenlive_auto_project_from_media", json!({
        "project_path": path_str(&p_ass), "media_path": path_str(&overlay_mp4), "overwrite": true
    }));
    client.call_tool_ok(13, "kdenlive_add_styled_subtitles", json!({
        "project_path": path_str(&p_ass),
        "srt_path": path_str(&srt_file),
        "track": "V1",
        "style_preset": "box_caption",
        "alignment": 5,
        "font_size": 72
    }));
    client.call_tool_ok(14, "kdenlive_render_preview", json!({
        "project_path": path_str(&p_ass), "output_path": path_str(&png_ass), "time_tc": 1.0
    }));
    assert_ne!(
        fs::read(&png_plain).expect("read ass_plain.png"),
        fs::read(&png_ass).expect("read ass_styled.png"),
        "avfilter.ass did not visibly alter rendered frame!"
    );

    // 2. Real melt render test for avfilter.chromakey + avfilter.despill + kdenlive_add_speed (timewarp)
    let p_ck = tmp.join("chromakey.kdenlive");
    let png_ck = tmp.join("chromakey.png");
    client.call_tool_ok(15, "kdenlive_auto_project_from_media", json!({
        "project_path": path_str(&p_ck), "media_path": path_str(&overlay_mp4), "overwrite": true
    }));
    client.call_tool_ok(16, "kdenlive_add_chroma_key", json!({
        "project_path": path_str(&p_ck),
        "track": "V1",
        "entry_index": 0,
        "key_color": "#00FF00",
        "similarity": 0.15,
        "blend": 0.08,
        "despill": true
    }));
    client.call_tool_ok(17, "kdenlive_render_preview", json!({
        "project_path": path_str(&p_ck), "output_path": path_str(&png_ck), "time_tc": 1.0
    }));
    assert!(fs::metadata(&png_ck).map(|m| m.len() > 100).unwrap_or(false));

    // 2b. Verify kdenlive_add_speed uses MLT `[speed:resource]` (not `timewarp:speed:resource`) and renders valid frames
    let p_spd = tmp.join("speed_test.kdenlive");
    let png_spd = tmp.join("speed_frame.png");
    client.call_tool_ok(171, "kdenlive_create_project", json!({
        "project_path": path_str(&p_spd),
        "match_media": path_str(&overlay_mp4),
        "overwrite": true
    }));
    let spd_res = client.call_tool_ok(172, "kdenlive_add_speed", json!({
        "project_path": path_str(&p_spd),
        "media_path": path_str(&overlay_mp4),
        "speed": 0.5,
        "track": "V1"
    }));
    let spd_pid = spd_res["producer_id"].as_str().expect("speed producer_id");
    let spd_insp = client.call_tool_ok(173, "kdenlive_inspect_project", json!({
        "project_path": path_str(&p_spd)
    }));
    let spd_prod = spd_insp["media_bin"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"].as_str() == Some(spd_pid))
        .expect("speed producer in media_bin");
    let spd_resource = spd_prod["resource"].as_str().expect("speed resource");
    assert!(
        spd_resource.starts_with("0.5000:") && !spd_resource.starts_with("timewarp:"),
        "kdenlive_add_speed resource must use `[speed:path]` format for melt timewarp: {spd_resource}"
    );
    assert_eq!(spd_prod["exists_on_disk"], json!(true));
    client.call_tool_ok(174, "kdenlive_render_preview", json!({
        "project_path": path_str(&p_spd), "output_path": path_str(&png_spd), "time_tc": 2.0
    }));
    assert_eq!(
        fs::read(&png_spd).expect("read speed_frame.png"),
        fs::read(&png_plain).expect("read ass_plain.png"),
        "0.5x timewarp at t=2.0s must render the exact same frame as 1.0x at t=1.0s (proves melt did not render INVALID!)"
    );

    // 3. Real 2-pass FFmpeg vidstab stabilization + MCP progress notifications
    let cut_short = tmp.join("short_in.mp4");
    client.call_tool_ok(18, "kdenlive_lossless_cut", json!({
        "media_path": path_str(&overlay_mp4),
        "output_path": path_str(&cut_short),
        "start_tc": 0.0,
        "end_tc": 1.5
    }));
    let stab_out = tmp.join("stabilized.mp4");
    let stab_req = json!({
        "jsonrpc": "2.0",
        "id": 19,
        "method": "tools/call",
        "params": {
            "name": "kdenlive_stabilize_video",
            "arguments": {
                "media_path": path_str(&cut_short),
                "output_path": path_str(&stab_out),
                "shakiness": 4,
                "accuracy": 9,
                "smoothing": 6,
                "hw_accel": "cpu"
            },
            "_meta": { "progressToken": "stab-tok-1" }
        }
    });
    client.send_raw_line(&serde_json::to_string(&stab_req).unwrap());
    let mut progress_count = 0usize;
    let stab_resp = loop {
        let msg = client.read_json_line();
        if msg.get("method").and_then(Value::as_str) == Some("notifications/progress") {
            assert_eq!(msg["params"]["progressToken"], json!("stab-tok-1"));
            progress_count += 1;
            continue;
        }
        assert_eq!(msg["id"], json!(19));
        break msg;
    };
    assert_eq!(stab_resp["result"]["isError"], json!(false), "stabilize failed: {stab_resp}");
    assert!(progress_count >= 2, "expected >=2 progress notifications during stabilize_video, got {progress_count}");
    assert!(fs::metadata(&stab_out).map(|m| m.len() > 1000).unwrap_or(false));

    // 4. Non-blocking ping + cooperative cancellation on active export
    let p_cancel = tmp.join("cancel_proj.kdenlive");
    let out_cancel = tmp.join("cancel_out.mp4");
    client.call_tool_ok(20, "kdenlive_auto_project_from_media", json!({
        "project_path": path_str(&p_cancel), "media_path": path_str(&overlay_mp4), "overwrite": true
    }));
    let cancel_req = json!({
        "jsonrpc": "2.0",
        "id": 21,
        "method": "tools/call",
        "params": {
            "name": "kdenlive_export_video",
            "arguments": {
                "project_path": path_str(&p_cancel),
                "output_path": path_str(&out_cancel),
                "preset": "high_quality",
                "hw_accel": "cpu"
            }
        }
    });
    client.send_raw_line(&serde_json::to_string(&cancel_req).unwrap());
    // Send immediate ping + cancellation while export is running!
    let ping_during = json!({ "jsonrpc": "2.0", "id": 22, "method": "ping", "params": {} });
    client.send_raw_line(&serde_json::to_string(&ping_during).unwrap());
    client.notify("notifications/cancelled", Some(json!({ "requestId": 21 })));

    let mut got_ping = false;
    let mut got_export = false;
    while !got_ping || !got_export {
        let msg = client.read_json_line();
        if msg.get("id") == Some(&json!(22)) {
            assert_eq!(msg["result"], json!({}));
            got_ping = true;
        } else if msg.get("id") == Some(&json!(21)) {
            got_export = true;
        }
    }
    assert!(got_ping && got_export);
}

// ---------------------------------------------------------------------------
// EffectCraft Motion Graphics Bridge E2E (runs live when effectcraft-cli is installed)
// ---------------------------------------------------------------------------

#[test]
fn e2e_effectcraft_motion_graphic_bridge() {
    let mut client = McpClient::spawn();
    let env_info = client.call_tool_ok(1, "kdenlive_check_environment", json!({}));
    assert!(env_info.get("effectcraft_cli").is_some());
    assert!(env_info.get("ready_for_effectcraft_motion").is_some());

    let assets = client.call_tool_ok(2, "kdenlive_list_assets", json!({}));
    let motion_count = assets["counts"]["motion_templates"].as_u64().unwrap_or(0);
    assert!(
        motion_count >= 3,
        "expected >=3 curated motion templates in assets/motion/, got {motion_count}: {assets}"
    );

    if env_info["ready_for_effectcraft_motion"].as_bool() != Some(true) {
        return;
    }

    let tmp = TempDir::new("effectcraft_bridge");

    // 1. Inspect lower_third_modern template
    let insp = client.call_tool_ok(
        3,
        "kdenlive_inspect_effectcraft",
        json!({ "template": "lower_third_modern", "layer": "Title" }),
    );
    assert_eq!(insp["status"], json!("inspected"));
    assert!(insp["info"]["activeComp"].is_object());
    assert!(insp["layer_props"].is_object());

    // 2. Render inline transparent PNG preview frame with text override
    let preview_png = tmp.join("lt_preview.png");
    let prev_resp = client.request(
        4,
        "tools/call",
        json!({
            "name": "kdenlive_render_effectcraft",
            "arguments": {
                "template": "lower_third_modern",
                "text_overrides": { "Title": "LUCAS E2E", "Subtitle": "Kdenlive + EffectCraft" },
                "preview_time_s": 1.2,
                "transparent": true,
                "output_path": path_str(&preview_png),
                "return_image": true
            }
        }),
    );
    assert_eq!(prev_resp["result"]["isError"], json!(false), "preview failed: {prev_resp}");
    let content_arr = prev_resp["result"]["content"].as_array().unwrap();
    assert_eq!(content_arr.len(), 2, "expected text + inline PNG image content");
    assert_eq!(content_arr[1]["type"], json!("image"));
    assert_eq!(content_arr[1]["mimeType"], json!("image/png"));
    assert!(preview_png.is_file());

    // 3. Dynamic Link into a real Kdenlive project (ProRes 4444 RGBA alpha over V1)
    let proj_path = tmp.join("motion_test.kdenlive");
    client.call_tool_ok(
        5,
        "kdenlive_create_project",
        json!({
            "project_path": path_str(&proj_path),
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "video_tracks": 2,
            "audio_tracks": 1,
            "overwrite": true
        }),
    );

    let mg = client.call_tool_ok(
        6,
        "kdenlive_add_motion_graphic",
        json!({
            "project_path": path_str(&proj_path),
            "template": "callout_badge",
            "text_overrides": { "Label": "AO VIVO", "Value": "PRORES 4444 RGBA" },
            "track": "V2",
            "base_track": "V1",
            "position_tc": 0.0,
            "duration": 0.6,
            "clamp_to_video": false
        }),
    );
    assert_eq!(mg["status"], json!("motion_graphic_added"));
    assert_eq!(mg["track"], json!("track_v2"));
    assert_eq!(mg["compositing"], json!(0));
    assert_eq!(mg["transparent"], json!(true));
    let rendered_mov = PathBuf::from(mg["rendered_path"].as_str().unwrap());
    assert!(rendered_mov.is_file(), "rendered alpha .mov missing");

    let val = client.call_tool_ok(7, "kdenlive_validate_project", json!({ "project_path": path_str(&proj_path) }));
    assert_eq!(val["valid"], json!(true), "project with motion graphic invalid: {val}");

    // 4. Regression C3 + C4: format="h264" without transparent defaults to opaque, and return_image=true
    //    must NOT attach video bytes as image/png.
    let h264_mp4 = tmp.join("opaque_badge.mp4");
    let h264_resp = client.request(
        8,
        "tools/call",
        json!({
            "name": "kdenlive_render_effectcraft",
            "arguments": {
                "template": "callout_badge",
                "format": "h264",
                "start_s": 0.5,
                "end_s": 0.7,
                "resolution": "half",
                "quality": "draft",
                "output_path": path_str(&h264_mp4),
                "return_image": true
            }
        }),
    );
    assert_eq!(h264_resp["result"]["isError"], json!(false), "h264 render failed: {h264_resp}");
    let h264_content = h264_resp["result"]["content"].as_array().unwrap();
    assert_eq!(h264_content.len(), 1, "video output must NOT attach inline image block: {h264_resp}");
    let h264_payload: Value = serde_json::from_str(h264_content[0]["text"].as_str().unwrap()).unwrap();
    assert!(h264_payload.get("return_image_warning").is_some());
    assert!(h264_mp4.is_file());

    // 5. QW-3: multi-frame preview_times_s contact sheet inline PNG
    let sheet_png = tmp.join("ec_contact_sheet.png");
    let sheet_resp = client.request(
        9,
        "tools/call",
        json!({
            "name": "kdenlive_render_effectcraft",
            "arguments": {
                "template": "lower_third_modern",
                "preview_times_s": [0.4, 1.2],
                "transparent": true,
                "output_path": path_str(&sheet_png),
                "return_image": true
            }
        }),
    );
    assert_eq!(sheet_resp["result"]["isError"], json!(false), "preview_times_s failed: {sheet_resp}");
    let sheet_content = sheet_resp["result"]["content"].as_array().unwrap();
    assert_eq!(sheet_content.len(), 2, "expected text + inline contact sheet PNG");
    assert_eq!(sheet_content[1]["mimeType"], json!("image/png"));
    assert!(sheet_png.is_file());

    // 6. Dynamic Link Lifecycle: list -> update in-place -> cache hit -> clean cache
    let listed = client.call_tool_ok(
        10,
        "kdenlive_list_motion_graphics",
        json!({ "project_path": path_str(&proj_path), "check_stale": true }),
    );
    assert_eq!(listed["count"], json!(1), "expected 1 tracked motion graphic: {listed}");
    let ec_id = listed["motion_graphics"][0]["motion_id"]
        .as_str()
        .expect("motion_id")
        .to_string();

    let updated = client.call_tool_ok(
        11,
        "kdenlive_update_motion_graphic",
        json!({
            "project_path": path_str(&proj_path),
            "motion_id": ec_id,
            "text_overrides": { "Value": "UPDATED IN-PLACE" },
            "quality": "draft",
            "resolution": "half"
        }),
    );
    assert_eq!(updated["status"], json!("motion_graphic_updated"));
    assert_eq!(updated["tier"], json!("draft"));

    // Clean cache dry_run should succeed and preserve active + snapshot refs
    let clean_dry = client.call_tool_ok(
        12,
        "kdenlive_clean_motion_cache",
        json!({
            "project_path": path_str(&proj_path),
            "dry_run": true,
            "keep_referenced_by_snapshots": false
        }),
    );
    assert!(clean_dry["orphan_count"].as_u64().unwrap_or(0) >= 1, "expected old render to be orphan: {clean_dry}");

    let clean_real = client.call_tool_ok(
        13,
        "kdenlive_clean_motion_cache",
        json!({
            "project_path": path_str(&proj_path),
            "dry_run": false,
            "keep_referenced_by_snapshots": false
        }),
    );
    assert!(clean_real["removed_count"].as_u64().unwrap_or(0) >= 1, "expected removed_count >= 1: {clean_real}");

    // 7. kdenlive_add_motion_graphic works inside kdenlive_batch_edit (and hits deterministic cache!)
    let batch = client.call_tool_ok(
        14,
        "kdenlive_batch_edit",
        json!({
            "project_path": path_str(&proj_path),
            "operations": [
                {
                    "tool": "kdenlive_add_motion_graphic",
                    "arguments": {
                        "template": "callout_badge",
                        "text_overrides": { "Label": "AO VIVO", "Value": "UPDATED IN-PLACE" },
                        "track": "V2",
                        "position_tc": 1.0,
                        "duration": 0.6,
                        "quality": "draft",
                        "resolution": "half",
                        "clamp_to_video": false
                    }
                }
            ]
        }),
    );
    assert_eq!(batch["operations_succeeded"], json!(1));
    assert_eq!(batch["results"][0]["result"]["cache_hit"], json!(true), "expected deterministic cache hit: {batch}");
}

#[test]
fn e2e_local_libraries_staging_credits_and_offline_provider_guard() {
    let tmp = TempDir::new("libraries_e2e");
    let cfg_dir = tmp.join("cfg");
    let lib_dir = tmp.join("studio_pack");
    let proj_dir = tmp.join("project");
    fs::create_dir_all(lib_dir.join("luts").join("Cinema")).unwrap();
    fs::create_dir_all(lib_dir.join("models").join("props")).unwrap();
    fs::create_dir_all(lib_dir.join("lottie")).unwrap();
    fs::create_dir_all(lib_dir.join("sfx")).unwrap();
    fs::create_dir_all(&proj_dir).unwrap();

    fs::write(
        lib_dir.join("luts/Cinema/studio_warm.cube"),
        "TITLE \"Studio Warm\"\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
    )
    .unwrap();
    fs::write(lib_dir.join("models/props/mesh.bin"), b"BIN").unwrap();
    fs::write(
        lib_dir.join("models/props/ship.gltf"),
        r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"mesh.bin"}]}"#,
    )
    .unwrap();
    fs::write(
        lib_dir.join("lottie/badge.json"),
        r#"{"v":"5.7","fr":30,"ip":0,"op":30,"layers":[]}"#,
    )
    .unwrap();
    fs::write(
        lib_dir.join("sfx/pop.wav"),
        b"RIFF\x24\x00\x00\x00WAVEfmt ",
    )
    .unwrap();
    fs::write(
        lib_dir.join("sfx/pop.wav.meta.json"),
        json!({
            "provider": "openverse",
            "asset_id": "ov_123",
            "title": "Clean Pop SFX",
            "file_path": "sfx/pop.wav",
            "license": "CC-BY-4.0",
            "commercial_ok": true,
            "attribution_required": true,
            "author": "SoundArtist",
            "source_url": "https://freesound.org/s/123",
            "downloaded_at_epoch_s": 1700000000u64,
            "sha256": "deadbeef"
        })
        .to_string(),
    )
    .unwrap();

    let cfg_str = path_str(&cfg_dir);
    let mut client = McpClient::spawn_with_env(&[("KDENLIVE_MCP_CONFIG_DIR", &cfg_str)]);
    client.request(1, "initialize", json!({ "protocolVersion": "2025-06-18" }));

    // 1. Add local library
    let added = client.call_tool_ok(
        10,
        "kdenlive_add_library",
        json!({
            "id": "studio-pack",
            "name": "Studio Pack",
            "path": path_str(&lib_dir),
            "tags": ["cinema"]
        }),
    );
    assert_eq!(added["status"], json!("library_added"));
    assert_eq!(added["asset_count"], json!(4), "expected 4 assets: {added}");

    // 2. List libraries & search across categories
    let listed = client.call_tool_ok(11, "kdenlive_list_libraries", json!({}));
    assert!(listed["libraries"].as_array().unwrap().iter().any(|l| l["id"] == "studio-pack"));
    assert_eq!(listed["external_providers"]["enabled"], json!(false));

    let found_lut = client.call_tool_ok(
        12,
        "kdenlive_search_library",
        json!({ "query": "studio_warm", "category": "lut", "library": "studio-pack" }),
    );
    assert_eq!(found_lut["total_matches"], json!(1));

    // 3. Use nested LUT from custom library directly in a Kdenlive project + verify cross_transition ordering
    let proj_path = proj_dir.join("lib_demo.kdenlive");
    let dummy_vid = tmp.write_file("clip.mp4", b"");
    client.call_tool_ok(
        13,
        "kdenlive_create_project",
        json!({
            "project_path": path_str(&proj_path),
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "video_tracks": 4,
            "audio_tracks": 2,
            "overwrite": true
        }),
    );
    client.call_tool_ok(
        14,
        "kdenlive_import_media",
        json!({ "project_path": path_str(&proj_path), "media_path": path_str(&dummy_vid), "duration_seconds": 5.0 }),
    );
    client.call_tool_ok(
        15,
        "kdenlive_add_clip",
        json!({ "project_path": path_str(&proj_path), "track": "V1", "producer_id": "producer1" }),
    );
    let lut_res = client.call_tool_ok(
        16,
        "kdenlive_apply_lut",
        json!({
            "project_path": path_str(&proj_path),
            "track": "V1",
            "entry_index": 0,
            "lut": "studio-pack:studio_warm"
        }),
    );
    assert_eq!(lut_res["status"], json!("lut_applied"));

    // Cross transition V1 -> V2 must keep b_track=1 transitions BEFORE b_track=2..3
    client.call_tool_ok(
        17,
        "kdenlive_add_cross_transition",
        json!({
            "project_path": path_str(&proj_path),
            "from_track": "V1",
            "to_track": "V2",
            "media_path": path_str(&dummy_vid),
            "overlap_s": 0.5,
            "include_audio": false
        }),
    );
    let xml = fs::read_to_string(&proj_path).unwrap();
    let idx_post = xml.find("auto_blend_1_post_").expect("auto_blend_1_post present");
    let idx_v3 = xml.find("auto_blend_2").expect("auto_blend_2 present");
    assert!(
        idx_post < idx_v3,
        "b_track=1 transitions must precede b_track=2 in tractor XML"
    );

    // 4. Stage .gltf model (+ companion mesh.bin) for EffectCraft sandbox
    let staged = client.call_tool_ok(
        18,
        "kdenlive_stage_asset",
        json!({
            "asset": "studio-pack:ship",
            "category": "model",
            "project_path": path_str(&proj_path)
        }),
    );
    assert_eq!(staged["status"], json!("asset_staged"));
    assert_eq!(staged["companions_count"], json!(1));
    assert!(Path::new(staged["staged_path"].as_str().unwrap()).is_file());

    // 5. Export credits from sidecar metadata
    let credits = client.call_tool_ok(
        19,
        "kdenlive_export_credits",
        json!({
            "source_dir": path_str(&lib_dir),
            "output_dir": path_str(&proj_dir),
            "include_downloads": false,
            "write_files": true
        }),
    );
    assert_eq!(credits["total_assets"], json!(1));
    assert_eq!(credits["required_attributions"], json!(1));
    assert!(proj_dir.join("CREDITS.md").is_file());
    assert!(proj_dir.join("credits.json").is_file());

    // 6. External fetch MUST be blocked by default (offline-first opt-in guard)
    let (fetch_val, is_err) = client.call_tool(
        20,
        "kdenlive_fetch_asset",
        json!({ "provider": "polyhaven", "action": "search", "query": "chair" }),
    );
    assert!(is_err, "kdenlive_fetch_asset must fail when providers.enabled=false: {fetch_val}");

    // 7. Sync + remove library (without deleting files on disk)
    let synced = client.call_tool_ok(21, "kdenlive_sync_library", json!({ "library": "studio-pack" }));
    assert_eq!(synced["synced_count"], json!(1));

    let removed = client.call_tool_ok(22, "kdenlive_remove_library", json!({ "id": "studio-pack" }));
    assert_eq!(removed["status"], json!("library_removed"));
    assert!(lib_dir.join("luts/Cinema/studio_warm.cube").is_file());
}
