//! A Model Context Protocol client for context servers: newline-delimited
//! JSON-RPC over a server's stdin and stdout, as zedex's `context_server`
//! crate speaks it.

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The protocol version asked for; servers answer with the one they speak.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>;

/// A running context server.
pub struct McpClient {
    child: Mutex<Child>,
    /// While it is watched for what it uses.
    helper: Option<nex_helpers::Helper>,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    next_id: AtomicU64,
    stderr: Arc<Mutex<VecDeque<String>>>,
    /// What `initialize` answered.
    pub initialize: Value,
}

/// A tool, prompt or resource the server offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Tools: the JSON schema of the arguments; prompts: the `arguments`
    /// list; resources: the URI and MIME type.
    pub detail: Value,
}

fn items(v: &Value, key: &str) -> Vec<Item> {
    v[key]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| Item {
            name: t["name"].as_str().unwrap_or_default().to_string(),
            title: t["title"].as_str().map(str::to_string),
            description: t["description"].as_str().map(str::to_string),
            detail: match key {
                "tools" => t["inputSchema"].clone(),
                "prompts" => t["arguments"].clone(),
                _ => json!({"uri": t["uri"], "mimeType": t["mimeType"]}),
            },
        })
        .collect()
}

impl McpClient {
    /// Starts `program` and runs the `initialize` handshake.
    pub fn start(
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> Result<McpClient, String> {
        Self::start_with(std::process::Command::new(program), program, args, env, cwd)
    }

    /// The same with a command that runs `program` in a way of its own.
    pub fn start_with(
        mut cmd: std::process::Command,
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> Result<McpClient, String> {
        cmd.args(args)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        crate::hide_console(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
        let stdin = Arc::new(Mutex::new(child.stdin.take().expect("stdin")));
        let stdout = child.stdout.take().expect("stdout");
        let stderr_pipe = child.stderr.take().expect("stderr");
        let pending: Pending = Arc::default();
        let stderr: Arc<Mutex<VecDeque<String>>> = Arc::default();
        {
            let stderr = stderr.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr_pipe).lines().map_while(Result::ok) {
                    let mut s = stderr.lock().unwrap_or_else(|e| e.into_inner());
                    s.push_back(line);
                    if s.len() > 20 {
                        s.pop_front();
                    }
                }
            });
        }
        {
            let pending = pending.clone();
            let stdin = stdin.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    let id = msg.get("id").cloned();
                    if msg.get("method").is_some() {
                        // a request from the server: answer the ones a
                        // client without roots or sampling can
                        if let Some(id) = id {
                            let reply = match msg["method"].as_str() {
                                Some("ping") => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
                                Some("roots/list") => {
                                    json!({"jsonrpc": "2.0", "id": id, "result": {"roots": []}})
                                }
                                _ => json!({"jsonrpc": "2.0", "id": id,
                                    "error": {"code": -32601, "message": "method not found"}}),
                            };
                            let mut w = stdin.lock().unwrap_or_else(|e| e.into_inner());
                            let _ = writeln!(w, "{reply}");
                            let _ = w.flush();
                        }
                        continue;
                    }
                    let Some(id) = id.and_then(|i| i.as_u64()) else {
                        continue;
                    };
                    let Some(tx) = pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id)
                    else {
                        continue;
                    };
                    let result = match msg.get("error") {
                        Some(e) => Err(e["message"]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| e.to_string())),
                        None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = tx.send(result);
                }
                // the server is gone: fail what still waits
                for (_, tx) in pending.lock().unwrap_or_else(|e| e.into_inner()).drain() {
                    let _ = tx.send(Err("the context server stopped".into()));
                }
            });
        }
        let mut client = McpClient {
            child: Mutex::new(child),
            helper: None,
            stdin,
            pending,
            next_id: AtomicU64::new(1),
            stderr,
            initialize: Value::Null,
        };
        let init = client
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "NotepadEX", "version": env!("CARGO_PKG_VERSION")},
                }),
                Duration::from_secs(60),
            )
            .map_err(|e| client.with_stderr(e))?;
        client.notify("notifications/initialized", json!({}))?;
        client.initialize = init;
        Ok(client)
    }

    /// Has it stopped when it uses too much memory, and listed as `name`
    /// in Helper Programs.
    pub fn watch(&mut self, name: &str, folder: Option<&Path>) {
        let child = self.child.get_mut().unwrap_or_else(|e| e.into_inner());
        self.helper = Some(nex_helpers::Helper::watch(
            nex_helpers::Kind::McpServer,
            name,
            folder.map(Path::to_path_buf),
            child.id(),
        ));
    }

    /// `error`, or why the server was ended.
    fn or_ending(&self, error: String) -> String {
        let ending = self.helper.as_ref().and_then(|h| h.ending().get());
        ending.map_or(error, |e| format!("the context server was {e}"))
    }

    fn with_stderr(&self, error: String) -> String {
        let tail = self.stderr_tail();
        if tail.is_empty() {
            error
        } else {
            format!("{error}: {}", tail.join(" | "))
        }
    }

    /// The last lines the server wrote to stderr.
    pub fn stderr_tail(&self) -> Vec<String> {
        let s = self.stderr.lock().unwrap_or_else(|e| e.into_inner());
        s.iter().rev().take(3).rev().cloned().collect()
    }

    fn send(&self, msg: Value) -> Result<(), String> {
        let mut w = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(w, "{msg}")
            .and_then(|_| w.flush())
            .map_err(|e| self.or_ending(format!("the context server stopped: {e}")))
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        match rx.recv_timeout(timeout) {
            Ok(r) => r.map_err(|e| self.or_ending(e)),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                Err(format!(
                    "{method}: no answer within {} s",
                    timeout.as_secs()
                ))
            }
        }
    }

    /// The server's name and version, as `initialize` gave them.
    pub fn server_name(&self) -> String {
        let info = &self.initialize["serverInfo"];
        match (info["name"].as_str(), info["version"].as_str()) {
            (Some(n), Some(v)) => format!("{n} {v}"),
            (Some(n), None) => n.to_string(),
            _ => String::new(),
        }
    }

    fn offers(&self, capability: &str) -> bool {
        self.initialize["capabilities"].get(capability).is_some()
    }

    fn list(&self, method: &str, key: &str) -> Result<Vec<Item>, String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let page = self.request(method, params, Duration::from_secs(30))?;
            out.extend(items(&page, key));
            cursor = page["nextCursor"].as_str().map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    pub fn tools(&self) -> Result<Vec<Item>, String> {
        if !self.offers("tools") {
            return Ok(Vec::new());
        }
        self.list("tools/list", "tools")
    }

    pub fn prompts(&self) -> Result<Vec<Item>, String> {
        if !self.offers("prompts") {
            return Ok(Vec::new());
        }
        self.list("prompts/list", "prompts")
    }

    pub fn resources(&self) -> Result<Vec<Item>, String> {
        if !self.offers("resources") {
            return Ok(Vec::new());
        }
        self.list("resources/list", "resources")
    }

    /// Calls tool `name`; the text of its content.
    pub fn call_tool(&self, name: &str, arguments: Value) -> Result<String, String> {
        let r = self.request(
            "tools/call",
            json!({"name": name, "arguments": arguments}),
            Duration::from_secs(300),
        )?;
        let text = content_text(&r["content"]);
        let text = if text.is_empty() && !r["structuredContent"].is_null() {
            serde_json::to_string_pretty(&r["structuredContent"]).unwrap_or_default()
        } else {
            text
        };
        if r["isError"].as_bool() == Some(true) {
            Err(text)
        } else {
            Ok(text)
        }
    }

    /// Prompt `name` with its arguments; its messages as text.
    pub fn get_prompt(&self, name: &str, arguments: Value) -> Result<String, String> {
        let r = self.request(
            "prompts/get",
            json!({"name": name, "arguments": arguments}),
            Duration::from_secs(120),
        )?;
        let mut out = String::new();
        for m in r["messages"].as_array().into_iter().flatten() {
            let role = m["role"].as_str().unwrap_or("message");
            let text = content_text(&json!([m["content"]]));
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!("## {role}\n\n{text}"));
        }
        Ok(out)
    }

    /// The text of resource `uri`.
    pub fn read_resource(&self, uri: &str) -> Result<String, String> {
        let r = self.request(
            "resources/read",
            json!({"uri": uri}),
            Duration::from_secs(120),
        )?;
        let mut out = Vec::new();
        for c in r["contents"].as_array().into_iter().flatten() {
            if let Some(t) = c["text"].as_str() {
                out.push(t.to_string());
            } else if c["blob"].is_string() {
                out.push(format!(
                    "[binary content, {}]",
                    c["mimeType"].as_str().unwrap_or("unknown type")
                ));
            }
        }
        Ok(out.join("\n\n"))
    }
}

/// The text of MCP content blocks.
pub fn content_text(content: &Value) -> String {
    let mut out = Vec::new();
    for c in content.as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("text") => out.push(c["text"].as_str().unwrap_or_default().to_string()),
            Some("resource") => {
                let r = &c["resource"];
                out.push(
                    r["text"].as_str().map(str::to_string).unwrap_or_else(|| {
                        format!("[resource {}]", r["uri"].as_str().unwrap_or(""))
                    }),
                );
            }
            Some("resource_link") => out.push(format!(
                "[{}]({})",
                c["name"].as_str().unwrap_or(""),
                c["uri"].as_str().unwrap_or("")
            )),
            Some(kind) => out.push(format!("[{kind} content]")),
            None => {}
        }
    }
    out.join("\n\n")
}

impl Drop for McpClient {
    fn drop(&mut self) {
        self.helper = None;
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}
