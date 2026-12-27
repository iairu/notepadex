//! MCP servers as the agent's tools, Zed's "context servers": programs
//! that speak the Model Context Protocol on their standard input and
//! output (<https://modelcontextprotocol.io>), such as a GitHub, database
//! or browser server. Their tools join the built-in agent's own, named
//! `mcp__<server>__<tool>`; a tool that does not say it only reads asks
//! for Allow like the agent's own changes. The same servers are handed to
//! external agents when their sessions start.
//!
//! Agent Settings > MCP servers adds, turns off and removes them; they
//! are kept in `agent.json` as `contextServers`, without their keys
//! ([`super::keep`]).

use super::rpc::{Incoming, Peer, Who};
use nex_fence::Kind;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The protocol version asked for.
const PROTOCOL: &str = "2025-06-18";
/// Tool names the hosted models accept: `^[a-zA-Z0-9_-]{1,64}$`.
const MAX_NAME: usize = 64;

/// A server, as the user set it up.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The keys among these that are kept apart (see [`super::keep`]).
    pub saved: super::keep::Saved,
    pub enabled: bool,
}

impl ServerConfig {
    pub fn from_json(v: &Value) -> Option<ServerConfig> {
        let name = v["name"].as_str()?.trim().to_string();
        let command = v["command"].as_str()?.trim().to_string();
        if name.is_empty() || command.is_empty() {
            return None;
        }
        let mut saved = Vec::new();
        let args = super::keep::read_args(&v["args"], &mut saved);
        let env = super::keep::read_env(&v["env"], &mut saved);
        Some(ServerConfig {
            name,
            command,
            args,
            env,
            saved,
            enabled: v["enabled"].as_bool().unwrap_or(true),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "command": self.command,
            "args": super::keep::args_json(&self.args, &self.saved),
            "env": super::keep::env_json(&self.env, &self.saved),
            "enabled": self.enabled,
        })
    }

    /// What its command line and variables say, for the files they name.
    pub fn named(&self) -> Vec<String> {
        let values = self.env.iter().map(|(_, v)| v);
        self.args.iter().chain(values).cloned().collect()
    }

    /// The server as ACP's `session/new` takes it.
    pub fn to_acp(&self) -> Value {
        json!({
            "name": self.name,
            // ACP wants the program's path
            "command": super::rpc::find_program(&self.command),
            "args": self.args,
            "env": self.env.iter().map(|(k, v)| json!({ "name": k, "value": v })).collect::<Vec<_>>(),
        })
    }
}

/// A JSON list of strings.
pub fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// An environment: an object of names to values, or ACP's list of
/// `{name, value}`.
pub fn env_of(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::Object(m) => m
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect(),
        Value::Array(a) => a
            .iter()
            .filter_map(|e| {
                Some((
                    e["name"].as_str()?.to_string(),
                    e["value"].as_str()?.to_string(),
                ))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A tool a server offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    /// Its name for the model: `mcp__server__tool`.
    pub qualified: String,
    /// Its name on the server.
    pub name: String,
    pub description: String,
    pub schema: Value,
    /// The server says it only reads (`annotations.readOnlyHint`).
    pub read_only: bool,
}

/// `mcp__server__tool`, with what the hosted models refuse replaced and
/// cut to their length.
pub fn qualified_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let mut n = format!("mcp__{}__{}", clean(server), clean(tool));
    n.truncate(MAX_NAME);
    n
}

/// The tools of a `tools/list` answer.
pub fn tools_of(server: &str, result: &Value) -> Vec<Tool> {
    result["tools"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let name = t["name"].as_str()?.to_string();
                    let mut schema = t
                        .get("inputSchema")
                        .filter(|s| s.is_object())
                        .cloned()
                        .unwrap_or_else(|| json!({ "type": "object" }));
                    if schema.get("properties").is_none() {
                        schema["properties"] = json!({});
                    }
                    Some(Tool {
                        qualified: qualified_name(server, &name),
                        description: t["description"]
                            .as_str()
                            .or(t["title"].as_str())
                            .unwrap_or_default()
                            .to_string(),
                        read_only: t["annotations"]["readOnlyHint"].as_bool().unwrap_or(false),
                        schema,
                        name,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The text of a `tools/call` answer: its text content, and what else it
/// held, named. `Err` when the tool reported an error.
pub fn call_result(result: &Value) -> Result<String, String> {
    let mut out = Vec::new();
    for c in result["content"].as_array().into_iter().flatten() {
        match c["type"].as_str().unwrap_or_default() {
            "text" => out.push(c["text"].as_str().unwrap_or_default().to_string()),
            "resource" => {
                let r = &c["resource"];
                out.push(r["text"].as_str().map(str::to_string).unwrap_or_else(|| {
                    format!("[resource {}]", r["uri"].as_str().unwrap_or_default())
                }));
            }
            "resource_link" => out.push(format!(
                "[resource {}]",
                c["uri"].as_str().unwrap_or_default()
            )),
            other => out.push(format!("[{other} content]")),
        }
    }
    if out.is_empty() {
        if let Some(s) = result.get("structuredContent").filter(|s| !s.is_null()) {
            out.push(s.to_string());
        }
    }
    let text = out.join("\n");
    if result["isError"].as_bool().unwrap_or(false) {
        Err(if text.is_empty() {
            "The tool reported an error.".into()
        } else {
            text
        })
    } else {
        Ok(text)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Starting,
    Ready,
    Failed(String),
}

/// What an answer is for.
enum Pending {
    Initialize,
    List {
        cursor_round: usize,
    },
    /// A tool call, by the token it was made with.
    Call(Token),
}

/// Which thread and call a tool call belongs to.
pub type Token = (u64, usize);

/// A running server.
pub struct Server {
    pub config: ServerConfig,
    peer: Option<Peer>,
    pub status: Status,
    /// The project's folders it was started with, `None` before.
    roots: Option<Vec<PathBuf>>,
    pub tools: Vec<Tool>,
    /// Tools of a listing still being paged.
    listing: Vec<Tool>,
    pending: HashMap<u64, Pending>,
}

impl Server {
    /// One that starts with the next frame, which knows the project.
    fn new(config: ServerConfig) -> Server {
        Server {
            config,
            peer: None,
            status: Status::Starting,
            roots: None,
            tools: Vec::new(),
            listing: Vec::new(),
            pending: HashMap::new(),
        }
    }

    fn start(config: ServerConfig, ctx: &egui::Context, roots: &[PathBuf]) -> Server {
        let wake = ctx.clone();
        let mut s = Server::new(config);
        s.roots = Some(roots.to_vec());
        #[cfg(not(target_arch = "wasm32"))]
        let none = nex_fence::is_fenced(Kind::Mcp, &s.config.name).then(crate::fence::no_project);
        #[cfg(target_arch = "wasm32")]
        let none: Option<PathBuf> = None;
        let dir = roots.first().or(none.as_ref());
        let who = Who {
            kind: Kind::Mcp,
            id: &s.config.name,
            name: &s.config.name,
            needs: nex_fence::Needs {
                write: roots.iter().chain(&none).cloned().collect(),
                named: s.config.named(),
                ..Default::default()
            },
        };
        match Peer::spawn(
            &who,
            &s.config.command,
            &s.config.args,
            &s.config.env,
            dir.map(PathBuf::as_path),
            move || wake.request_repaint(),
        ) {
            Ok(mut peer) => {
                #[cfg(not(target_arch = "wasm32"))]
                peer.watch(
                    nex_helpers::Kind::McpServer,
                    &s.config.name,
                    roots.first().map(|p| p.as_path()),
                );
                let id = peer.request(
                    "initialize",
                    json!({
                        "protocolVersion": PROTOCOL,
                        "capabilities": { "roots": { "listChanged": false } },
                        "clientInfo": { "name": "NotepadEX", "version": env!("CARGO_PKG_VERSION") },
                    }),
                );
                s.pending.insert(id, Pending::Initialize);
                s.peer = Some(peer);
            }
            Err(e) => s.status = Status::Failed(e),
        }
        s
    }

    fn list(&mut self, cursor: Option<&str>, round: usize) {
        if let Some(p) = self.peer.as_mut() {
            let params = match cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let id = p.request("tools/list", params);
            self.pending.insert(
                id,
                Pending::List {
                    cursor_round: round,
                },
            );
        }
    }

    /// Handles what the server sent; returns the finished tool calls.
    fn poll(&mut self, roots: &[PathBuf]) -> Vec<(Token, Result<String, String>)> {
        let mut done = Vec::new();
        let Some(peer) = self.peer.as_ref() else {
            return done;
        };
        let got: Vec<Incoming> = peer.rx.try_iter().collect();
        for m in got {
            match m {
                Incoming::Response { id, result } => match (self.pending.remove(&id), result) {
                    (Some(Pending::Initialize), Ok(_)) => {
                        if let Some(p) = self.peer.as_ref() {
                            p.notify("notifications/initialized", json!({}));
                        }
                        self.list(None, 0);
                    }
                    (Some(Pending::Initialize), Err(e)) => {
                        self.status = Status::Failed(e.message);
                    }
                    (Some(Pending::List { cursor_round }), Ok(r)) => {
                        self.listing.extend(tools_of(&self.config.name, &r));
                        match r["nextCursor"].as_str() {
                            Some(c) if cursor_round < 20 => self.list(Some(c), cursor_round + 1),
                            _ => {
                                self.tools = std::mem::take(&mut self.listing);
                                self.status = Status::Ready;
                            }
                        }
                    }
                    (Some(Pending::List { .. }), Err(e)) => {
                        // a server without tools
                        self.listing.clear();
                        self.status = if e.code == -32601 {
                            Status::Ready
                        } else {
                            Status::Failed(e.message)
                        };
                    }
                    (Some(Pending::Call(token)), r) => {
                        done.push((
                            token,
                            r.map_err(|e| e.message).and_then(|v| call_result(&v)),
                        ));
                    }
                    (None, _) => {}
                },
                Incoming::Request { id, method, .. } => {
                    let Some(p) = self.peer.as_ref() else {
                        continue;
                    };
                    match method.as_str() {
                        "ping" => p.respond(&id, json!({})),
                        "roots/list" => p.respond(
                            &id,
                            json!({ "roots": roots.iter().map(|r| json!({
                                "uri": file_uri(r),
                                "name": r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                            })).collect::<Vec<_>>() }),
                        ),
                        _ => p.respond_error(&id, -32601, "Not supported by NotepadEX"),
                    }
                }
                Incoming::Notification { method, .. } => {
                    if method == "notifications/tools/list_changed" {
                        self.list(None, 0);
                    }
                }
                Incoming::Closed(why) => {
                    let why = if why.is_empty() {
                        "The server stopped.".to_string()
                    } else {
                        why
                    };
                    let why = why + crate::fence::hint(Kind::Mcp, &self.config.name);
                    for (_, p) in self.pending.drain() {
                        if let Pending::Call(token) = p {
                            done.push((
                                token,
                                Err(format!("The MCP server {} stopped.", self.config.name)),
                            ));
                        }
                    }
                    self.status = Status::Failed(why);
                    self.tools.clear();
                }
            }
        }
        if matches!(self.status, Status::Failed(_)) {
            self.peer = None;
        }
        done
    }
}

/// `file:///…` of a path.
pub fn file_uri(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.replace(' ', "%20");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// Every configured server, running while it is turned on.
#[derive(Default)]
pub struct ContextServers {
    pub servers: Vec<Server>,
    /// Calls of servers that were stopped before they answered.
    dropped: Vec<Token>,
}

impl ContextServers {
    /// Has the servers that are turned on, and stops those turned off or
    /// removed. The next frame starts the new ones ([`Self::follow`]).
    pub fn sync(&mut self, configs: &[ServerConfig], ctx: &egui::Context) {
        self.servers
            .retain(|s| configs.iter().any(|c| c.enabled && *c == s.config));
        for c in configs.iter().filter(|c| c.enabled) {
            if !self.servers.iter().any(|s| s.config == *c) {
                self.servers.push(Server::new(c.clone()));
                ctx.request_repaint();
            }
        }
    }

    /// Every frame: starts the servers that wait for it, and again those
    /// that may not open a folder that joined the project, once they have
    /// answered what they were asked.
    pub fn follow(&mut self, ctx: &egui::Context, roots: &[PathBuf]) {
        for s in &mut self.servers {
            let start = match &s.roots {
                None => true,
                Some(then) => {
                    !crate::fence::covers(then, roots)
                        && !s.pending.values().any(|p| matches!(p, Pending::Call(_)))
                        && nex_fence::is_fenced(Kind::Mcp, &s.config.name)
                }
            };
            if start {
                *s = Server::start(s.config.clone(), ctx, roots);
            }
        }
    }

    /// Starts all again: what they may open changed. What they were asked
    /// is answered by [`Self::poll`].
    pub fn restart_all(&mut self) {
        for s in &mut self.servers {
            let asked = s.pending.drain().filter_map(|(_, p)| match p {
                Pending::Call(token) => Some(token),
                _ => None,
            });
            self.dropped.extend(asked);
            *s = Server::new(s.config.clone());
        }
    }

    /// Starts a server again (after it failed).
    pub fn restart(&mut self, name: &str, ctx: &egui::Context, roots: &[PathBuf]) {
        if let Some(s) = self.servers.iter_mut().find(|s| s.config.name == name) {
            *s = Server::start(s.config.clone(), ctx, roots);
        }
    }

    /// Starts those that failed again, with the next frame.
    #[cfg(unix)]
    pub fn retry_failed(&mut self) {
        for s in &mut self.servers {
            if matches!(s.status, Status::Failed(_)) {
                *s = Server::new(s.config.clone());
            }
        }
    }

    pub fn poll(&mut self, roots: &[PathBuf]) -> Vec<(Token, Result<String, String>)> {
        let mut done: Vec<_> = std::mem::take(&mut self.dropped)
            .into_iter()
            .map(|t| (t, Err("The MCP server was started again.".to_string())))
            .collect();
        done.extend(self.servers.iter_mut().flat_map(|s| s.poll(roots)));
        done
    }

    fn find(&self, qualified: &str) -> Option<(usize, &Tool)> {
        self.servers.iter().enumerate().find_map(|(i, s)| {
            s.tools
                .iter()
                .find(|t| t.qualified == qualified)
                .map(|t| (i, t))
        })
    }

    pub fn has(&self, qualified: &str) -> bool {
        self.find(qualified).is_some()
    }

    /// Whether the tool changes nothing (by the server's word).
    pub fn read_only(&self, qualified: &str) -> bool {
        self.find(qualified).is_some_and(|(_, t)| t.read_only)
    }

    /// "tool (server)", for a call's card.
    pub fn title(&self, qualified: &str) -> Option<String> {
        self.find(qualified)
            .map(|(i, t)| format!("{} ({})", t.name, self.servers[i].config.name))
    }

    /// Every ready server's tools, in the model's function form.
    pub fn definitions(&self) -> Vec<Value> {
        self.servers
            .iter()
            .filter(|s| s.status == Status::Ready)
            .flat_map(|s| &s.tools)
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.qualified,
                        "description": t.description,
                        "parameters": t.schema,
                    }
                })
            })
            .collect()
    }

    /// Calls a tool; its result comes from [`ContextServers::poll`] with
    /// `token`.
    pub fn call(&mut self, qualified: &str, args: &Value, token: Token) -> Result<(), String> {
        let (i, name) = self
            .find(qualified)
            .map(|(i, t)| (i, t.name.clone()))
            .ok_or_else(|| format!("No MCP server offers {qualified} now."))?;
        let s = &mut self.servers[i];
        let peer = s
            .peer
            .as_mut()
            .ok_or_else(|| format!("The MCP server {} is not running.", s.config.name))?;
        let args = if args.is_object() {
            args.clone()
        } else {
            json!({})
        };
        let id = peer.request("tools/call", json!({ "name": name, "arguments": args }));
        s.pending.insert(id, Pending::Call(token));
        Ok(())
    }

    /// Forgets the calls of a stopped answer (their results are dropped).
    pub fn forget(&mut self, serial: u64) {
        for s in &mut self.servers {
            s.pending
                .retain(|_, p| !matches!(p, Pending::Call((t, _)) if *t == serial));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_get_names_the_models_accept() {
        assert_eq!(
            qualified_name("github", "create_issue"),
            "mcp__github__create_issue"
        );
        assert_eq!(qualified_name("my server", "a.b"), "mcp__my_server__a_b");
        assert_eq!(qualified_name(&"x".repeat(80), "t").len(), 64);
        let tools = tools_of(
            "db",
            &json!({ "tools": [
                { "name": "query", "description": "Runs SQL", "inputSchema": { "type": "object", "properties": { "sql": { "type": "string" } } }, "annotations": { "readOnlyHint": true } },
                { "name": "drop", "inputSchema": { "type": "object" } },
            ] }),
        );
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].qualified, "mcp__db__query");
        assert!(tools[0].read_only);
        assert!(!tools[1].read_only);
        assert_eq!(tools[1].schema["properties"], json!({}));
    }

    #[test]
    fn call_results_become_text() {
        assert_eq!(
            call_result(
                &json!({ "content": [{ "type": "text", "text": "a" }, { "type": "image", "data": "", "mimeType": "image/png" }] })
            ),
            Ok("a\n[image content]".into())
        );
        assert_eq!(
            call_result(
                &json!({ "content": [{ "type": "text", "text": "bad" }], "isError": true })
            ),
            Err("bad".into())
        );
        assert_eq!(
            call_result(&json!({ "content": [], "structuredContent": { "n": 1 } })),
            Ok("{\"n\":1}".into())
        );
    }

    #[test]
    fn configs_round_trip() {
        let c = ServerConfig {
            name: "github".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-github".into()],
            env: vec![("GITHUB_TOKEN".into(), "x".into())],
            saved: Vec::new(),
            enabled: false,
        };
        assert_eq!(ServerConfig::from_json(&c.to_json()), Some(c.clone()));
        let acp = c.to_acp();
        assert_eq!(
            acp["env"],
            json!([{ "name": "GITHUB_TOKEN", "value": "x" }])
        );
        assert!(acp["command"].as_str().unwrap().contains("npx"));
        assert_eq!(
            ServerConfig::from_json(&json!({ "name": "", "command": "x" })),
            None
        );
    }
}
