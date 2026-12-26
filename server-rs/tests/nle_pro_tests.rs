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
            "kdenlive_nle_pro_{}_{}",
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
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("failed to create parent dir");
        }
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
        let exe = env!("CARGO_BIN_EXE_kdenlive-mcp");
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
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

    fn initialize(&mut self) {
        let resp = self.request(
            1,
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "nle-pro-tests", "version": "1.0" }
            }),
        );
        assert!(resp.get("result").is_some(), "initialize failed: {resp}");
    }

    fn call_tool_raw(&mut self, id: i64, name: &str, arguments: Value) -> (Value, Value, bool) {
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
        let result = resp["result"].clone();
        let is_error = result["isError"]
            .as_bool()
            .unwrap_or_else(|| panic!("missing boolean result.isError in: {resp}"));
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("missing result.content[0].text in: {resp}"));
        let payload: Value = serde_json::from_str(text)
            .unwrap_or_else(|e| panic!("tool '{name}' text was not JSON ({e}): {text}"));
        (payload, result, is_error)
    }

    fn call_tool(&mut self, id: i64, name: &str, arguments: Value) -> (Value, bool) {
        let (payload, _, is_error) = self.call_tool_raw(id, name, arguments);
        (payload, is_error)
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find_local_binary(name: &str) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let cand = PathBuf::from(local_app)
            .join("Programs")
            .join("kdenlive")
            .join("bin")
            .join(&exe_name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    let pf = PathBuf::from(r"C:\Program Files\kdenlive\bin").join(&exe_name);
    if pf.is_file() {
        return Some(pf);
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(&exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn assert_no_empty_schema_objects(v: &Value, path: &str) {
    if let Some(obj) = v.as_object() {
        assert!(!obj.is_empty(), "Empty schema object found at {path}");
        for (k, child) in obj {
            assert_no_empty_schema_objects(child, &format!("{path}.{k}"));
        }
    } else if let Some(arr) = v.as_array() {
        for (i, item) in arr.iter().enumerate() {
            assert_no_empty_schema_objects(item, &format!("{path}[{i}]"));
        }
    }
}

// ---------------------------------------------------------------------------
// Test 1: tools/list & resources/read contract for all 11 NLE Pro tools
// ---------------------------------------------------------------------------

#[test]
fn mcp_lists_all_11_nle_pro_tools_and_color_audio_specs_resource() {
    let mut client = McpClient::spawn();
    client.initialize();

    let list_resp = client.request(2, "tools/list", json!({}));
    let tools = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array");

    let expected = [
        "kdenlive_add_speed_ramp",
        "kdenlive_add_freeze_frame",
        "kdenlive_add_lottie_animation",
        "kdenlive_censor_region",
        "kdenlive_color_grade",
        "kdenlive_enhance_voice",
        "kdenlive_add_audio_visualizer",
        "kdenlive_smart_reframe",
        "kdenlive_render_scopes",
        "kdenlive_archive_project",
        "kdenlive_relink_media",
    ];

    let mut found: HashSet<String> = HashSet::new();
    for tool in tools {
        let name = tool["name"].as_str().unwrap_or("");
        if expected.contains(&name) {
            found.insert(name.to_string());
            assert_eq!(
                tool["inputSchema"]["type"],
                json!("object"),
                "tool {name} inputSchema.type must be 'object'"
            );
            assert_no_empty_schema_objects(&tool["inputSchema"], name);
            assert!(
                tool["annotations"].is_object(),
                "tool {name} missing annotations"
            );
            assert!(tool["annotations"]["readOnlyHint"].is_boolean());
            assert!(tool["annotations"]["destructiveHint"].is_boolean());
            assert!(tool["annotations"]["idempotentHint"].is_boolean());
            assert!(tool["annotations"]["openWorldHint"].is_boolean());
        }
    }

    for name in expected {
        assert!(
            found.contains(name),
            "NLE Pro tool '{name}' missing from tools/list"
        );
    }

    // Verify kdenlive://color-and-audio-specs resource
    let res_resp = client.request(
        3,
        "resources/read",
        json!({ "uri": "kdenlive://color-and-audio-specs" }),
    );
    let text = res_resp["result"]["contents"][0]["text"]
        .as_str()
        .expect("color-and-audio-specs text");
    let spec: Value = serde_json::from_str(text).expect("valid JSON spec");
    assert_eq!(spec["loudness_targets_lufs"]["youtube"], json!(-14.0));
    assert_eq!(spec["loudness_targets_lufs"]["podcast"], json!(-16.0));
    assert_eq!(
        spec["loudness_targets_lufs"]["broadcast_ebu_r128"],
        json!(-23.0)
    );
    assert!(spec["safe_zones"]["16:9"].is_object());
    assert!(spec["safe_zones"]["9:16"].is_object());
    assert!(spec["validated_mlt_recipes"]["timeremap"].is_object());
    assert!(spec["validated_mlt_recipes"]["glaxnimate"].is_object());
}

// ---------------------------------------------------------------------------
// Test 2: Full real melt.exe + ffmpeg end-to-end smoke test
// ---------------------------------------------------------------------------

#[test]
fn nle_pro_real_melt_and_ffmpeg_end_to_end_smoke() {
    let Some(ffmpeg) = find_local_binary("ffmpeg") else {
        eprintln!("SKIP: ffmpeg not installed on this machine");
        return;
    };
    let Some(_melt) = find_local_binary("melt") else {
        eprintln!("SKIP: melt not installed on this machine");
        return;
    };

    let tmp = TempDir::new("e2e");
    let media_path = tmp.join("source_clip.mp4");
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-ac",
            "2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&media_path)
        .status()
        .expect("failed to run ffmpeg to generate synthetic clip");
    assert!(status.success() && media_path.is_file());

    let lottie_path = tmp.write_file(
        "pulse.json",
        br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":200,"h":200,"nm":"pulse","ddd":0,"assets":[],"layers":[]}"#,
    );
    let proj_path = tmp.join("nle_pro_smoke.kdenlive");
    let scopes_png = tmp.join("scopes.png");
    let preview_png = tmp.join("preview.png");
    let archive_dir = tmp.join("portable_bundle");

    let mut client = McpClient::spawn();
    client.initialize();

    // 1. Auto-create project from synthetic media
    let (res, is_err) = client.call_tool(
        10,
        "kdenlive_auto_project_from_media",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "media_path": media_path.to_string_lossy(),
            "overwrite": true
        }),
    );
    assert!(!is_err, "auto_project_from_media failed: {res}");

    // 2. Color grade
    let (res, is_err) = client.call_tool(
        11,
        "kdenlive_color_grade",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "track": "V1",
            "entry_index": 0,
            "preset": "cinematic_warm",
            "vibrance": 0.15
        }),
    );
    assert!(!is_err, "color_grade failed: {res}");
    assert_eq!(res["status"], json!("color_grade_applied"));

    // 3. Enhance voice on A1
    let (res, is_err) = client.call_tool(
        12,
        "kdenlive_enhance_voice",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "track": "A1",
            "preset": "podcast",
            "denoise_nr": 10.0
        }),
    );
    assert!(!is_err, "enhance_voice failed: {res}");
    assert_eq!(res["status"], json!("voice_chain_applied"));

    // 4. Audio visualizer on V1
    let (res, is_err) = client.call_tool(
        13,
        "kdenlive_add_audio_visualizer",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "track": "V1",
            "style": "waveform",
            "color": "#FF00E5FF",
            "rect": "5% 80% 90% 15%"
        }),
    );
    assert!(!is_err, "add_audio_visualizer failed: {res}");
    assert_eq!(res["mlt_service"], json!("audiowaveform"));

    // 5. Smart reframe (blur_bg via pillar_echo)
    let (res, is_err) = client.call_tool(
        14,
        "kdenlive_smart_reframe",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "target_aspect": "9:16",
            "mode": "blur_bg",
            "track": "V1",
            "blur": 4.0
        }),
    );
    assert!(!is_err, "smart_reframe failed: {res}");
    assert_eq!(res["mlt_service"], json!("pillar_echo"));

    // 6. Censor region (obscure)
    let (res, is_err) = client.call_tool(
        15,
        "kdenlive_censor_region",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "track": "V1",
            "entry_index": 0,
            "mode": "obscure",
            "x": 0.1,
            "y": 0.1,
            "width": 0.2,
            "height": 0.2,
            "strength": 0.6
        }),
    );
    assert!(!is_err, "censor_region failed: {res}");
    assert_eq!(res["status"], json!("censor_region_applied"));

    // 7. Freeze frame (insert + auto_link)
    let (res, is_err) = client.call_tool(
        16,
        "kdenlive_add_freeze_frame",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "track": "V1",
            "at_tc": 1.0,
            "duration_s": 0.5,
            "mode": "insert",
            "auto_link": true
        }),
    );
    assert!(!is_err, "add_freeze_frame failed: {res}");
    assert_eq!(res["status"], json!("freeze_frame_inserted"));

    // 8. Speed ramp (timeremap chain appended to V1)
    let (res, is_err) = client.call_tool(
        17,
        "kdenlive_add_speed_ramp",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "media_path": media_path.to_string_lossy(),
            "track": "V1",
            "preset": "pulse_fast",
            "output_duration_s": 1.5
        }),
    );
    assert!(!is_err, "add_speed_ramp failed: {res}");
    assert_eq!(res["mlt_service"], json!("timeremap"));

    // 9. Lottie animation on V2
    let (res, is_err) = client.call_tool(
        18,
        "kdenlive_add_lottie_animation",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "lottie_path": lottie_path.to_string_lossy(),
            "track": "V2",
            "duration_s": 1.5,
            "scale": 0.5
        }),
    );
    assert!(!is_err, "add_lottie_animation failed: {res}");
    assert_eq!(res["mlt_service"], json!("glaxnimate"));

    // 10. Validate project (must have 0 errors!)
    let (val, is_err) = client.call_tool(
        19,
        "kdenlive_validate_project",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "check_filters": true
        }),
    );
    assert!(!is_err, "validate_project error: {val}");
    assert_eq!(val["valid"], json!(true), "project validation failed: {val}");

    // 11. Render scopes on the live project with return_image=true
    let (scopes_payload, raw_result, is_err) = client.call_tool_raw(
        20,
        "kdenlive_render_scopes",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "time_tc": 0.5,
            "output_path": scopes_png.to_string_lossy(),
            "return_image": true
        }),
    );
    assert!(!is_err, "render_scopes failed: {scopes_payload}");
    assert_eq!(scopes_payload["status"], json!("scopes_rendered"));
    assert!(scopes_png.is_file() && fs::metadata(&scopes_png).unwrap().len() > 1000);
    assert!(scopes_payload["y_max"].as_f64().unwrap() > 0.0);
    assert!(scopes_payload["y_avg"].as_f64().unwrap() > 0.0);
    assert!(scopes_payload["sat_max"].is_number());
    let content = raw_result["content"].as_array().expect("content array");
    assert_eq!(
        content.len(),
        2,
        "return_image=true must attach inline PNG image block: {raw_result}"
    );
    assert_eq!(content[1]["type"], json!("image"));
    assert_eq!(content[1]["mimeType"], json!("image/png"));
    assert!(!content[1]["data"].as_str().unwrap_or("").is_empty());

    // 12. Render a preview frame inside the speed-ramped section via melt
    let (prev, is_err) = client.call_tool(
        21,
        "kdenlive_render_preview",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "output_path": preview_png.to_string_lossy(),
            "time_tc": 3.0
        }),
    );
    assert!(!is_err, "render_preview on speed-ramped frame failed: {prev}");
    assert!(preview_png.is_file() && fs::metadata(&preview_png).unwrap().len() > 500);

    // 13. Archive project into portable bundle
    let (arch, is_err) = client.call_tool(
        22,
        "kdenlive_archive_project",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "output_dir": archive_dir.to_string_lossy(),
            "prune_unused": true
        }),
    );
    assert!(!is_err, "archive_project failed: {arch}");
    assert_eq!(arch["status"], json!("project_archived"));
    assert!(arch["copied_count"].as_u64().unwrap() >= 2);
    let archived_proj = arch["archived_project_path"].as_str().unwrap().to_string();
    assert!(Path::new(&archived_proj).is_file());

    // Validate archived project
    let (arch_val, is_err) = client.call_tool(
        23,
        "kdenlive_validate_project",
        json!({ "project_path": archived_proj }),
    );
    assert!(!is_err);
    assert_eq!(
        arch_val["valid"],
        json!(true),
        "archived project failed validation: {arch_val}"
    );

    // 14. Move source media and relink original project
    let relocated_dir = tmp.join("moved_footage");
    fs::create_dir_all(&relocated_dir).unwrap();
    let moved_media = relocated_dir.join("source_clip.mp4");
    fs::rename(&media_path, &moved_media).unwrap();

    let (relink, is_err) = client.call_tool(
        24,
        "kdenlive_relink_media",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "search_dirs": [relocated_dir.to_string_lossy()],
            "include_libraries": false,
            "dry_run": false
        }),
    );
    assert!(!is_err, "relink_media failed: {relink}");
    assert_eq!(relink["saved"], json!(true));
    assert!(relink["relinked_count"].as_u64().unwrap() >= 1);
    assert_eq!(relink["still_missing_count"], json!(0));

    let (post_val, is_err) = client.call_tool(
        25,
        "kdenlive_validate_project",
        json!({ "project_path": proj_path.to_string_lossy() }),
    );
    assert!(!is_err);
    assert_eq!(
        post_val["valid"],
        json!(true),
        "post-relink project failed validation: {post_val}"
    );
}

#[test]
fn nle_pro_batch_edit_and_media_scopes_and_guardrails() {
    let Some(ffmpeg) = find_local_binary("ffmpeg") else {
        eprintln!("SKIP: ffmpeg not installed on this machine");
        return;
    };
    if find_local_binary("ffprobe").is_none() {
        eprintln!("SKIP: ffprobe not installed on this machine");
        return;
    }

    let tmp = TempDir::new("batch");
    let media_path = tmp.join("clip.mp4");
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-ac",
            "2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&media_path)
        .status()
        .expect("ffmpeg failed");
    assert!(status.success());

    let proj_path = tmp.join("batch_proj.kdenlive");
    let mut client = McpClient::spawn();
    client.initialize();

    let (res, is_err) = client.call_tool(
        30,
        "kdenlive_auto_project_from_media",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "media_path": media_path.to_string_lossy(),
            "overwrite": true
        }),
    );
    assert!(!is_err, "auto_project failed: {res}");

    // Run 4 NLE Pro ProjectOps atomically inside kdenlive_batch_edit
    let (batch, is_err) = client.call_tool(
        31,
        "kdenlive_batch_edit",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "operations": [
                {
                    "tool": "kdenlive_color_grade",
                    "arguments": { "track": "V1", "entry_index": 0, "preset": "teal_orange" }
                },
                {
                    "tool": "kdenlive_enhance_voice",
                    "arguments": { "track": "A1", "preset": "youtube_crispy" }
                },
                {
                    "tool": "kdenlive_censor_region",
                    "arguments": { "track": "V1", "entry_index": 0, "mode": "delogo", "x": 10, "y": 10, "width": 80, "height": 40, "normalized": false }
                },
                {
                    "tool": "kdenlive_smart_reframe",
                    "arguments": { "target_aspect": "1:1", "mode": "crop_pan", "track": "V1", "entry_index": 0 }
                }
            ]
        }),
    );
    assert!(!is_err, "batch_edit with NLE Pro ops failed: {batch}");

    // Render scopes directly from media_path (no project_path needed)
    let scopes_png = tmp.join("media_scopes.png");
    let (sc, is_err) = client.call_tool(
        32,
        "kdenlive_render_scopes",
        json!({
            "media_path": media_path.to_string_lossy(),
            "time_tc": 0.5,
            "output_path": scopes_png.to_string_lossy()
        }),
    );
    assert!(!is_err, "media render_scopes failed: {sc}");
    assert!(scopes_png.is_file());
    assert!(sc["y_max"].as_f64().unwrap() > 0.0);

    // Guardrail: archiving into the same folder as source project must be rejected
    let (_err_payload, is_err) = client.call_tool(
        33,
        "kdenlive_archive_project",
        json!({
            "project_path": proj_path.to_string_lossy(),
            "output_dir": tmp.path.to_string_lossy()
        }),
    );
    assert!(is_err, "archiving over source directory must fail");
}
