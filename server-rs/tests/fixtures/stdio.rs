use serde_json::{json, Value};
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
        Self::spawn_args(extra_env, &[])
    }
    fn spawn_args(extra_env: &[(&str, &str)], args: &[&str]) -> Self {
        let exe = env!("CARGO_BIN_EXE_kdenlive-mcp");
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdin(Stdio::piped())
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
        assert!(
            n > 0,
            "unexpected EOF reading JSON-RPC response from server"
        );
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
