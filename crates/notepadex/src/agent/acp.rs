//! External agents, as in Zed: Claude Code, Gemini CLI, Codex and any
//! other program that speaks the Agent Client Protocol
//! (<https://agentclientprotocol.com>) work in the Agent Panel. The agent
//! runs as a program of its own, with its own models, sign-in and tools;
//! NotepadEX shows its answers, thinking, plan and tool calls, asks for
//! its permissions (Allow, Always Allow, Reject as the agent words them),
//! and reads and writes files for it, open documents' unsaved text
//! included. What it changes goes into the message's checkpoint.
//!
//! Pick one at the top of the model list; Agent Settings > External
//! agents adds others by their command line.

use super::checkpoints::Checkpoint;
use super::rpc::{Incoming, Peer, Who};
use super::unsafe_options::{self, Risk};
use super::{Agent, Call, CallState, Entry, Thread};
use crate::app::App;
use nex_fence::Kind;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The protocol version spoken.
const PROTOCOL: u64 = 1;

/// An agent program.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentSpec {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The keys among these that are kept apart (see [`super::keep`]).
    pub saved: super::keep::Saved,
}

impl AgentSpec {
    pub fn from_json(v: &Value) -> Option<AgentSpec> {
        let name = v["name"].as_str()?.trim().to_string();
        let command = v["command"].as_str()?.trim().to_string();
        if name.is_empty() || command.is_empty() {
            return None;
        }
        let mut saved = Vec::new();
        let args = super::keep::read_args(&v["args"], &mut saved);
        let env = super::keep::read_env(&v["env"], &mut saved);
        Some(AgentSpec {
            id: format!("custom:{name}"),
            name,
            command,
            args,
            env,
            saved,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "command": self.command,
            "args": super::keep::args_json(&self.args, &self.saved),
            "env": super::keep::env_json(&self.env, &self.saved),
        })
    }

    /// What its command line and variables say, for the files they name.
    fn named(&self) -> Vec<String> {
        let values = self.env.iter().map(|(_, v)| v);
        self.args.iter().chain(values).cloned().collect()
    }

    pub fn command_line(&self) -> String {
        super::rpc::join_command(
            &self.command,
            &super::keep::shown_args(&self.args, &self.saved),
        )
    }
}

/// The agents offered without setting up: Zed's (their ACP adapters are
/// fetched by npx the first time; Gemini CLI speaks ACP itself).
pub fn presets() -> Vec<AgentSpec> {
    let s = |x: &str| x.to_string();
    vec![
        AgentSpec {
            id: s("claude-code"),
            name: s("Claude Code"),
            command: s("npx"),
            args: vec![s("-y"), s("@zed-industries/claude-agent-acp")],
            env: Vec::new(),
            saved: Vec::new(),
        },
        AgentSpec {
            id: s("gemini"),
            name: s("Gemini CLI"),
            command: s("gemini"),
            args: vec![s("--acp")],
            env: Vec::new(),
            saved: Vec::new(),
        },
        AgentSpec {
            id: s("codex"),
            name: s("Codex"),
            command: s("npx"),
            args: vec![s("-y"), s("@zed-industries/codex-acp")],
            env: Vec::new(),
            saved: Vec::new(),
        },
        AgentSpec {
            id: s("opencode"),
            name: s("OpenCode"),
            command: s("opencode"),
            args: vec![s("acp")],
            env: Vec::new(),
            saved: Vec::new(),
        },
        AgentSpec {
            id: s("antigravity"),
            name: s("Antigravity"),
            command: s("agy"),
            args: vec![s("acp")],
            env: Vec::new(),
            saved: Vec::new(),
        },
    ]
}

/// The presets, then the user's own agents.
pub fn all(custom: &[AgentSpec]) -> Vec<AgentSpec> {
    let mut v = presets();
    v.extend(custom.iter().cloned());
    v
}

pub fn find(custom: &[AgentSpec], id: &str) -> Option<AgentSpec> {
    all(custom).into_iter().find(|a| a.id == id)
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConnState {
    Starting,
    Ready,
    Failed(String),
}

/// What an answer is for: the thread, by its serial number.
enum Pending {
    Initialize,
    NewSession(u64),
    /// Opening a session of an earlier run again.
    LoadSession(u64),
    Prompt(u64),
    Authenticate(u64),
}

/// A running agent program.
pub struct Connection {
    pub spec: AgentSpec,
    peer: Option<Peer>,
    /// The folders it may work in, when it is fenced in.
    may_open: Option<Vec<PathBuf>>,
    pub state: ConnState,
    /// How it can be signed in to (`authMethods`).
    pub auth_methods: Vec<Value>,
    /// It can open earlier sessions again (`loadSession`).
    loads: bool,
    pending: HashMap<u64, Pending>,
}

/// The running agents.
#[derive(Default)]
pub struct Connections {
    pub list: Vec<Connection>,
}

impl Connections {
    pub fn get(&self, id: &str) -> Option<&Connection> {
        self.list.iter().find(|c| c.spec.id == id)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Connection> {
        self.list.iter_mut().find(|c| c.spec.id == id)
    }

    /// The agent running, started if it is not (or has failed).
    fn ensure(
        &mut self,
        spec: &AgentSpec,
        ctx: &egui::Context,
        cwd: &Path,
        needs: nex_fence::Needs,
    ) -> &mut Connection {
        let alive = self
            .list
            .iter()
            .position(|c| c.spec == *spec && !matches!(c.state, ConnState::Failed(_)));
        let i = match alive {
            Some(i) => i,
            None => {
                self.list.retain(|c| c.spec.id != spec.id);
                self.list
                    .push(Connection::start(spec.clone(), ctx, cwd, needs));
                self.list.len() - 1
            }
        };
        &mut self.list[i]
    }
}

impl Connection {
    fn start(
        spec: AgentSpec,
        ctx: &egui::Context,
        cwd: &Path,
        needs: nex_fence::Needs,
    ) -> Connection {
        let wake = ctx.clone();
        let may_open = nex_fence::is_fenced(Kind::Agent, &spec.id).then(|| needs.write.clone());
        let mut c = Connection {
            spec,
            peer: None,
            may_open,
            state: ConnState::Starting,
            auth_methods: Vec::new(),
            loads: false,
            pending: HashMap::new(),
        };
        let who = Who {
            kind: Kind::Agent,
            id: &c.spec.id,
            name: &c.spec.name,
            needs,
        };
        match Peer::spawn(
            &who,
            &c.spec.command,
            &c.spec.args,
            &c.spec.env,
            Some(cwd),
            move || wake.request_repaint(),
        ) {
            Ok(mut peer) => {
                #[cfg(not(target_arch = "wasm32"))]
                peer.watch(nex_helpers::Kind::Agent, &c.spec.name, Some(cwd));
                let id = peer.request(
                    "initialize",
                    json!({
                        "protocolVersion": PROTOCOL,
                        "clientCapabilities": {
                            "fs": { "readTextFile": true, "writeTextFile": true },
                            "terminal": false,
                            "auth": { "terminal": true },
                        },
                        "clientInfo": { "name": "notepadex", "title": "NotepadEX", "version": env!("CARGO_PKG_VERSION") },
                    }),
                );
                c.pending.insert(id, Pending::Initialize);
                c.peer = Some(peer);
            }
            Err(e) => {
                c.state = ConnState::Failed(hint(&c.spec, &e));
            }
        }
        c
    }

    fn request(&mut self, method: &str, params: Value, purpose: Pending) {
        if let Some(p) = self.peer.as_mut() {
            let id = p.request(method, params);
            self.pending.insert(id, purpose);
        }
    }
}

/// Why an agent could not start, with what to install.
fn hint(spec: &AgentSpec, e: &str) -> String {
    let what = match spec.command.as_str() {
        "npx" | "node" => " Install Node.js (https://nodejs.org) for npx.",
        "gemini" => " Install Gemini CLI: npm install -g @google/gemini-cli",
        "opencode" => " Install OpenCode: https://opencode.ai",
        "agy" => " Install the Antigravity CLI: https://antigravity.google",
        _ => "",
    };
    format!("{e}.{what}")
}

/// The folder agent `id` runs in: the project's first root, else the home
/// folder, or an empty one when that is closed to it. A session works there
/// too, or in its thread's copy of it.
fn cwd(app: &App, id: &str) -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    let none = || nex_fence::is_fenced(Kind::Agent, id).then(crate::fence::no_project);
    #[cfg(target_arch = "wasm32")]
    let none = || {
        let _ = id;
        None
    };
    super::tools::project_roots(app)
        .into_iter()
        .next()
        .or_else(none)
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

/// What an agent works with besides its own files: the project, the copies
/// of projects made for threads, and what the MCP servers it starts are
/// told to use.
fn needs(app: &App, spec: &AgentSpec, dir: &Path) -> nex_fence::Needs {
    let copies = super::copies::root();
    #[cfg(not(target_arch = "wasm32"))]
    let _ = std::fs::create_dir_all(&copies);
    let mut write = super::tools::project_roots(app);
    write.push(dir.to_path_buf());
    write.push(copies);
    let mut named = spec.named();
    let servers = app.agent.settings.servers.iter();
    named.extend(servers.filter(|s| s.enabled).flat_map(|s| s.named()));
    nex_fence::Needs {
        write,
        named,
        ..Default::default()
    }
}

/// Ends agent `id` when it may not open a folder of the project that was
/// opened after it started: it starts again with the next message. While
/// it works on another thread, says so instead.
fn follow_project(a: &mut Agent, id: &str, needs: &nex_fence::Needs) -> Result<(), String> {
    let Some(conn) = a.connections.get(id) else {
        return Ok(());
    };
    let covered = |then: &Vec<PathBuf>| crate::fence::covers(then, &needs.write);
    if conn.may_open.as_ref().is_none_or(covered) {
        return Ok(());
    }
    let working = a
        .history
        .iter()
        .any(|t| t.external.as_deref() == Some(id) && t.acp_busy);
    if working {
        return Err(format!(
            "{} is still working in another folder, and may not open this one yet. Send the message again when it is done.",
            conn.spec.name
        ));
    }
    a.connections.list.retain(|c| c.spec.id != id);
    fail_threads(a, id, "The agent was started again.");
    Ok(())
}

/// Ends every agent: what they may open changed.
pub fn stop_all(a: &mut Agent) {
    let ids: Vec<String> = (a.connections.list.drain(..)).map(|c| c.spec.id).collect();
    for id in ids {
        fail_threads(a, &id, "The agent was stopped: what it may open changed.");
    }
}

/// Sends the thread's message to its external agent: at once when its
/// session is open, else once it is.
pub fn send(app: &mut App, ctx: &egui::Context, text: String) {
    let Some(id) = app.agent.thread.external.clone() else {
        return;
    };
    let dir = cwd(app, &id);
    let spec = find(&app.agent.settings.agents, &id);
    let needs = spec.as_ref().map(|s| needs(app, s, &dir));
    let a = &mut app.agent;
    let (Some(spec), Some(needs)) = (spec, needs) else {
        a.thread.entries.push(Entry::Error(format!(
            "The agent {id} is not set up any more."
        )));
        return;
    };
    if let Err(e) = follow_project(a, &id, &needs) {
        a.thread.entries.push(Entry::Error(e));
        return;
    }
    a.thread.acp_busy = true;
    a.thread.sent = Some(text.clone());
    a.thread.queued = Some(text);
    let serial = a.thread.serial;
    let conn = a.connections.ensure(&spec, ctx, &dir, needs);
    if let ConnState::Failed(e) = &conn.state {
        let e = e.clone();
        a.thread.acp_busy = false;
        a.thread.queued = None;
        a.thread
            .entries
            .push(Entry::Error(format!("{}: {e}", spec.name)));
        return;
    }
    if conn.state == ConnState::Ready {
        advance(a, serial, &dir);
    }
    // else: once initialized
}

/// Opens the thread's session, or sends its queued message. `dir` is the
/// project's folder.
fn advance(a: &mut Agent, serial: u64, dir: &Path) {
    let servers: Vec<Value> = a
        .settings
        .servers
        .iter()
        .filter(|s| s.enabled)
        .map(|s| s.to_acp())
        .collect();
    let Some(t) = a.thread_by_serial(serial) else {
        return;
    };
    let Some(id) = t.external.clone() else {
        return;
    };
    let dir = &super::copies::mapped(&t.trees, dir);
    let session = t.session.clone();
    let Some(text) = t.queued.clone() else {
        return;
    };
    if session.is_some() && t.creating {
        return;
    }
    let earlier = (t.resume.clone(), t.folder.clone());
    let creating = session.is_none();
    if creating {
        t.creating = true;
    } else {
        t.queued = None;
    }
    let Some(conn) = a.connections.get_mut(&id) else {
        return;
    };
    let named = |dir: &Path| super::wsl::for_agent(Some(&conn.spec), dir);
    let (cwd, before) = (
        named(dir),
        earlier.1.map(|folder| named(Path::new(&folder))),
    );
    match session {
        // it says the whole conversation again while it loads; the thread
        // has that, and has no session yet to show it for
        None if conn.loads && earlier.0.is_some() => conn.request(
            "session/load",
            json!({
                "sessionId": earlier.0,
                "cwd": before.unwrap_or(cwd),
                "mcpServers": servers,
            }),
            Pending::LoadSession(serial),
        ),
        None => conn.request(
            "session/new",
            json!({ "cwd": cwd, "mcpServers": servers }),
            Pending::NewSession(serial),
        ),
        Some(sid) => conn.request(
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] }),
            Pending::Prompt(serial),
        ),
    }
}

/// Stops the current thread's turn: tells the agent, and answers its
/// questions with "cancelled".
pub fn cancel(app: &mut App) {
    let a = &mut app.agent;
    let Some(id) = a.thread.external.clone() else {
        return;
    };
    let session = a.thread.session.clone();
    let mut answers = Vec::new();
    for c in &mut a.thread.calls {
        if let Some(rid) = c.permission.take() {
            answers.push(rid);
        }
        if matches!(c.state, CallState::Waiting | CallState::Running) {
            c.state = CallState::Failed("Cancelled".into());
        }
    }
    a.thread.queued = None;
    if let Some(conn) = a.connections.get_mut(&id) {
        if let Some(p) = conn.peer.as_ref() {
            for rid in answers {
                p.respond(&rid, json!({ "outcome": { "outcome": "cancelled" } }));
            }
            if let Some(sid) = session {
                p.notify("session/cancel", json!({ "sessionId": sid }));
            }
        }
    }
    // the agent answers the prompt with "cancelled"; until then it is busy
    if a.thread.session.is_none() {
        a.thread.acp_busy = false;
    }
}

/// Answers a permission request with the option picked.
pub fn choose(app: &mut App, i: usize, option: &str) {
    let a = &mut app.agent;
    let Some(id) = a.thread.external.clone() else {
        return;
    };
    let Some(c) = a.thread.calls.get_mut(i) else {
        return;
    };
    let Some(rid) = c.permission.take() else {
        return;
    };
    let kind = c
        .options
        .iter()
        .find(|o| o.0 == option)
        .map(|o| o.2.clone())
        .unwrap_or_default();
    c.state = if kind.starts_with("reject") {
        CallState::Denied
    } else {
        CallState::Running
    };
    if let Some(p) = a.connections.get(&id).and_then(|c| c.peer.as_ref()) {
        p.respond(
            &rid,
            json!({ "outcome": { "outcome": "selected", "optionId": option } }),
        );
    }
}

/// Signs in with one of the agent's methods: in a terminal for a
/// `terminal` method (the agent's own command with the method's
/// arguments), else by asking the agent.
#[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
pub fn authenticate(app: &mut App, ctx: &egui::Context, method: &Value) {
    let Some(id) = app.agent.thread.external.clone() else {
        return;
    };
    let serial = app.agent.thread.serial;
    let Some(spec) = find(&app.agent.settings.agents, &id) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    if method["type"].as_str() == Some("terminal") {
        let mut argv = vec![spec.command.clone()];
        argv.extend(spec.args.iter().cloned());
        argv.extend(super::context_servers::strings(&method["args"]));
        let mut env = spec.env.clone();
        env.extend(super::context_servers::env_of(&method["env"]));
        let dir = cwd(app, &id);
        let label = format!("{} sign-in", spec.name);
        let line = super::rpc::join_command(&argv[0], &argv[1..]);
        if let Err(e) = crate::terminal::spawn_task(
            app,
            ctx,
            &label,
            &line,
            argv,
            Some(dir),
            env,
            None,
            None,
            crate::tasks::Reveal::Always,
            crate::tasks::Hide::Never,
            false,
            false,
        ) {
            app.agent.thread.entries.push(Entry::Error(e));
        } else {
            app.agent.thread.entries.push(Entry::Note(format!(
                "Sign in to {} in the terminal, then press Retry.",
                spec.name
            )));
        }
        return;
    }
    let Some(mid) = method["id"].as_str().map(str::to_string) else {
        return;
    };
    if let Some(conn) = app.agent.connections.get_mut(&id) {
        conn.request(
            "authenticate",
            json!({ "methodId": mid }),
            Pending::Authenticate(serial),
        );
        app.agent.thread.entries.push(Entry::Note(format!(
            "Signing in to {}… (a browser window may open)",
            spec.name
        )));
    }
}

/// Tries the thread's last message again (after signing in).
pub fn retry(app: &mut App, ctx: &egui::Context) {
    let last = app.agent.thread.entries.iter().rev().find_map(|e| match e {
        Entry::User(t) => Some(t.clone()),
        _ => None,
    });
    app.agent.thread.auth = false;
    if let Some(id) = app.agent.thread.external.clone() {
        // a fresh start of the program picks up a sign-in made elsewhere;
        // not while it works on another thread
        let a = &mut app.agent;
        let working = a
            .history
            .iter()
            .any(|t| t.external.as_ref() == Some(&id) && t.acp_busy);
        if !working {
            a.connections.list.retain(|c| c.spec.id != id);
            fail_threads(a, &id, "The agent was started again.");
        }
    }
    if let Some(text) = last {
        let text = super::mentions::expand(app, &text);
        send(app, ctx, text);
    }
}

/// Every frame: what the agents sent.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let mut i = 0;
    while i < app.agent.connections.list.len() {
        let got: Vec<Incoming> = match app.agent.connections.list[i].peer.as_ref() {
            Some(p) => p.rx.try_iter().collect(),
            None => Vec::new(),
        };
        let id = app.agent.connections.list[i].spec.id.clone();
        if got.is_empty() {
            i += 1;
            continue;
        }
        let dir = cwd(app, &id);
        for m in got {
            handle(app, ctx, &id, m, &dir);
        }
        i += 1;
    }
}

fn handle(app: &mut App, ctx: &egui::Context, id: &str, m: Incoming, dir: &Path) {
    let name = app
        .agent
        .connections
        .get(id)
        .map(|c| c.spec.name.clone())
        .unwrap_or_default();
    match m {
        Incoming::Response { id: rid, result } => {
            let Some(conn) = app.agent.connections.get_mut(id) else {
                return;
            };
            let Some(purpose) = conn.pending.remove(&rid) else {
                return;
            };
            match (purpose, result) {
                (Pending::Initialize, Ok(r)) => {
                    conn.state = ConnState::Ready;
                    conn.auth_methods = r["authMethods"].as_array().cloned().unwrap_or_default();
                    conn.loads = r["agentCapabilities"]["loadSession"].as_bool() == Some(true);
                    let waiting: Vec<u64> = std::iter::once(&app.agent.thread)
                        .chain(&app.agent.history)
                        .filter(|t| t.external.as_deref() == Some(id) && t.queued.is_some())
                        .map(|t| t.serial)
                        .collect();
                    for s in waiting {
                        advance(&mut app.agent, s, dir);
                    }
                }
                (Pending::Initialize, Err(e)) => {
                    conn.state = ConnState::Failed(e.message.clone());
                    fail_threads(&mut app.agent, id, &format!("{name}: {}", e.message));
                }
                (Pending::LoadSession(serial), r) => {
                    let Some(t) = app.agent.thread_by_serial(serial) else {
                        return;
                    };
                    t.creating = false;
                    match r {
                        Ok(_) => t.session = t.resume.take(),
                        Err(e) if needs_sign_in(e.code, &e.message) => {
                            t.acp_busy = false;
                            t.queued = None;
                            t.auth = true;
                            return;
                        }
                        // gone: a new one is opened
                        Err(_) => t.resume = None,
                    }
                    if t.session.is_none() {
                        t.entries.push(Entry::Note(forgot(&name)));
                    }
                    advance(&mut app.agent, serial, dir);
                }
                (Pending::NewSession(serial), r) => {
                    let Some(t) = app.agent.thread_by_serial(serial) else {
                        return;
                    };
                    t.creating = false;
                    match r {
                        Ok(v) => {
                            t.session = v["sessionId"].as_str().map(str::to_string);
                            if t.session.is_some() {
                                let folder = super::copies::mapped(&t.trees, dir);
                                t.folder = Some(folder.to_string_lossy().into_owned());
                                if t.resume.take().is_some() {
                                    t.entries.push(Entry::Note(forgot(&name)));
                                }
                                advance(&mut app.agent, serial, dir);
                            } else {
                                t.acp_busy = false;
                                t.entries
                                    .push(Entry::Error(format!("{name} opened no session.")));
                            }
                        }
                        Err(e) => {
                            t.acp_busy = false;
                            t.queued = None;
                            t.auth = needs_sign_in(e.code, &e.message);
                            if !t.auth || e.code != -32000 {
                                t.entries
                                    .push(Entry::Error(format!("{name}: {}", e.message)));
                            }
                        }
                    }
                }
                (Pending::Prompt(serial), r) => {
                    let Some(t) = app.agent.thread_by_serial(serial) else {
                        return;
                    };
                    t.acp_busy = false;
                    if !r.as_ref().is_ok_and(|v| v["stopReason"] != "cancelled") {
                        // (it may not have taken the message in)
                        t.document_given = None;
                    }
                    for c in &mut t.calls {
                        if c.state == CallState::Running {
                            c.state = CallState::Done(std::mem::take(&mut c.output));
                        }
                    }
                    match r {
                        Ok(v) => match v["stopReason"].as_str().unwrap_or("end_turn") {
                            "end_turn" => {}
                            "cancelled" => t.entries.push(Entry::Note("Stopped.".into())),
                            "max_tokens" => t.entries.push(Entry::Note(format!("{name} reached its token limit."))),
                            "max_turn_requests" => t.entries.push(Entry::Note(format!("{name} reached its most requests for one turn. Send a message to go on."))),
                            "refusal" => t.entries.push(Entry::Note(format!("{name} declined to go on."))),
                            other => t.entries.push(Entry::Note(format!("{name} stopped ({other})."))),
                        },
                        Err(e) => {
                            t.auth = needs_sign_in(e.code, &e.message);
                            if !t.auth || e.code != -32000 {
                                t.entries.push(Entry::Error(format!("{name}: {}", e.message)));
                            }
                        }
                    }
                }
                (Pending::Authenticate(serial), r) => {
                    let Some(t) = app.agent.thread_by_serial(serial) else {
                        return;
                    };
                    match r {
                        Ok(_) => {
                            t.entries.push(Entry::Note(format!("Signed in to {name}.")));
                            t.auth = false;
                            let last = t.entries.iter().rev().find_map(|e| match e {
                                Entry::User(x) => Some(x.clone()),
                                _ => None,
                            });
                            if let Some(text) = t.sent.clone().or(last) {
                                t.acp_busy = true;
                                t.queued = Some(text);
                                advance(&mut app.agent, serial, dir);
                            }
                        }
                        Err(e) => t
                            .entries
                            .push(Entry::Error(format!("{name}: {}", e.message))),
                    }
                }
            }
        }
        Incoming::Request {
            id: rid,
            method,
            params,
        } => {
            let answer = request(app, id, &method, &params);
            if let Some(p) = app.agent.connections.get(id).and_then(|c| c.peer.as_ref()) {
                match answer {
                    Answer::Now(Ok(v)) => p.respond(&rid, v),
                    Answer::Now(Err((code, e))) => p.respond_error(&rid, code, &e),
                    Answer::Later => {}
                }
            }
            if method == "session/request_permission" {
                // asked: the call waits for the user's choice
                let sid = params["sessionId"].as_str().unwrap_or_default().to_string();
                let mut tc = params["toolCall"].clone();
                let spec = app.agent.connections.get(id).map(|c| &c.spec);
                super::wsl::tool_call(spec, &mut tc);
                let options: Vec<(String, String, String)> = params["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| {
                        Some((
                            o["optionId"].as_str()?.to_string(),
                            o["name"].as_str().unwrap_or_default().to_string(),
                            o["kind"].as_str().unwrap_or_default().to_string(),
                        ))
                    })
                    .collect();
                let mut refused = false;
                let mut allowed = None;
                let any = unsafe_options::allowed(Risk::AllowRequests);
                match app.agent.thread_by_session(&sid) {
                    Some(t) => {
                        let i = tool_call(t, &tc, app_roots_none());
                        // a change in the thread's own copy is reviewed at
                        // the end
                        let once = options.iter().find(|o| o.2 == "allow_once");
                        let once = once.map(|o| o.0.clone());
                        let own = any || stays_in_copy(t, i);
                        let c = &mut t.calls[i];
                        if let Some(once) = once.filter(|_| own) {
                            c.state = CallState::Running;
                            allowed = Some(once);
                        } else {
                            c.options = options;
                            c.permission = Some(rid.clone());
                            c.state = CallState::Waiting;
                        }
                    }
                    None => refused = true,
                }
                if let Some(option) = allowed {
                    if let Some(p) = app.agent.connections.get(id).and_then(|c| c.peer.as_ref()) {
                        p.respond(
                            &rid,
                            json!({ "outcome": { "outcome": "selected", "optionId": option } }),
                        );
                    }
                }
                if refused {
                    if let Some(p) = app.agent.connections.get(id).and_then(|c| c.peer.as_ref()) {
                        p.respond(&rid, json!({ "outcome": { "outcome": "cancelled" } }));
                    }
                }
            }
        }
        Incoming::Notification { method, mut params } => {
            if method == "session/update" {
                let spec = app.agent.connections.get(id).map(|c| &c.spec);
                if let Some(u) = params.get_mut("update") {
                    super::wsl::tool_call(spec, u);
                }
                let sid = params["sessionId"].as_str().unwrap_or_default().to_string();
                if let Some(t) = app.agent.thread_by_session(&sid) {
                    update(t, &params["update"]);
                }
            }
        }
        Incoming::Closed(why) => {
            let why = if why.trim().is_empty() {
                "the program ended".to_string()
            } else {
                why
            };
            let why = why + crate::fence::hint(Kind::Agent, id);
            if let Some(conn) = app.agent.connections.get_mut(id) {
                let spec = conn.spec.clone();
                conn.state = ConnState::Failed(why.clone());
                conn.peer = None;
                conn.pending.clear();
                fail_threads(
                    &mut app.agent,
                    id,
                    &format!("{} stopped: {}", spec.name, hint_short(&why)),
                );
            }
            let _ = ctx;
        }
    }
}

fn forgot(name: &str) -> String {
    format!("{name} could not open its earlier session, so it does not remember the conversation above.")
}

/// An error that asks for signing in: ACP's "authentication required",
/// or an agent's own wording of it (Claude Code's "Authentication error").
fn needs_sign_in(code: i64, message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    code == -32000
        || m.contains("authentication")
        || m.contains("not logged in")
        || m.contains("/login")
}

fn hint_short(why: &str) -> String {
    super::shorten(why, 600)
}

/// No path checks for a permission's tool call: it has not run.
fn app_roots_none() -> Option<&'static mut Checkpoint> {
    None
}

/// The agent stopped: its threads stop waiting, and their sessions are
/// gone (the next message opens a new one).
fn fail_threads(a: &mut Agent, id: &str, message: &str) {
    for t in std::iter::once(&mut a.thread).chain(a.history.iter_mut()) {
        if t.external.as_deref() != Some(id) {
            continue;
        }
        // opened again with the next message, if the agent can
        t.resume = t.session.take().or(t.resume.take());
        t.creating = false;
        for c in &mut t.calls {
            c.permission = None;
            if matches!(c.state, CallState::Waiting | CallState::Running) {
                c.state = CallState::Failed("The agent stopped.".into());
            }
        }
        if t.acp_busy || t.queued.is_some() {
            t.acp_busy = false;
            t.queued = None;
            t.entries.push(Entry::Error(message.to_string()));
        }
    }
}

enum Answer {
    Now(Result<Value, (i64, String)>),
    /// Answered when the user decides (a permission).
    Later,
}

/// The agent asks the editor something.
fn request(app: &mut App, id: &str, method: &str, params: &Value) -> Answer {
    let spec = app.agent.connections.get(id).map(|c| c.spec.clone());
    let path = || -> Result<PathBuf, (i64, String)> {
        let p = params["path"].as_str().unwrap_or_default();
        let p = super::wsl::from_agent(spec.as_ref(), p);
        if p.is_absolute() {
            Ok(p)
        } else {
            Err((-32602, "The path must be absolute.".into()))
        }
    };
    match method {
        "session/request_permission" => Answer::Later,
        "fs/read_text_file" => Answer::Now(path().and_then(|p| {
            let text = super::tools::read_text(app, &p).map_err(|e| (-32002, e))?;
            let line = params["line"].as_u64().map(|l| l.max(1) as usize);
            let limit = params["limit"].as_u64().map(|l| l as usize);
            Ok(json!({ "content": slice_lines(&text, line, limit) }))
        })),
        "fs/write_text_file" => Answer::Now(path().and_then(|p| {
            let content = params["content"].as_str().unwrap_or_default();
            let sid = params["sessionId"].as_str().unwrap_or_default().to_string();
            let mut own = false;
            if let Some(t) = app.agent.thread_by_session(&sid) {
                own = super::copies::inside(&t.trees, &p);
                if let Some(m) = t.checkpoints.last_mut() {
                    m.checkpoint.keep_path(&p);
                }
            }
            let before = (!own)
                .then(|| super::changes::before_file(app, &p))
                .flatten();
            write_file(app, &p, content, own).map_err(|e| (-32603, e))?;
            if let Some(b) = before {
                super::changes::after(app, b);
            }
            Ok(Value::Null)
        })),
        _ => Answer::Now(Err((
            -32601,
            format!("NotepadEX does not support {method}."),
        ))),
    }
}

/// Writes a file for the agent, and shows it: its tab is updated, or it
/// opens. One in the thread's `own` copy of the project is only written.
fn write_file(app: &mut App, p: &Path, content: &str, own: bool) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot make {}: {e}", dir.display()))?;
    }
    nex_core::safe_write::write(p, content)
        .map_err(|e| format!("Cannot write {}: {e}", p.display()))?;
    match super::tools::tab_of(app, p) {
        _ if own => {}
        Some(i) => {
            app.tabs[i].doc.set_text(content);
            app.tabs[i].doc.mark_clean();
            // written here: no "modified by another program"
            let id = app.tabs[i].id;
            app.watch.synced(id, p.to_path_buf());
        }
        None => crate::opening::open_behind(app, p, Box::new(|_| ())),
    }
    Ok(())
}

/// Lines `line..line+limit` (1-based) of `text`.
pub fn slice_lines(text: &str, line: Option<usize>, limit: Option<usize>) -> String {
    if line.is_none() && limit.is_none() {
        return text.to_string();
    }
    let start = line.unwrap_or(1).saturating_sub(1);
    text.split_inclusive('\n')
        .skip(start)
        .take(limit.unwrap_or(usize::MAX))
        .collect()
}

/// The text of tool call content, and its diffs.
fn content_of(content: &Value) -> (String, Vec<(String, String, String)>) {
    let mut text = Vec::new();
    let mut diffs = Vec::new();
    for c in content.as_array().into_iter().flatten() {
        match c["type"].as_str().unwrap_or_default() {
            "content" => {
                let b = &c["content"];
                match b["type"].as_str().unwrap_or_default() {
                    "text" => text.push(b["text"].as_str().unwrap_or_default().to_string()),
                    "resource_link" => text.push(b["uri"].as_str().unwrap_or_default().to_string()),
                    "resource" => text.push(
                        b["resource"]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    ),
                    other => text.push(format!("[{other}]")),
                }
            }
            "diff" => diffs.push((
                c["path"].as_str().unwrap_or_default().to_string(),
                c["oldText"].as_str().unwrap_or_default().to_string(),
                c["newText"].as_str().unwrap_or_default().to_string(),
            )),
            "terminal" => text.push("[terminal]".into()),
            _ => {}
        }
    }
    (text.join("\n"), diffs)
}

fn state_of(status: &str, output: &str) -> Option<CallState> {
    Some(match status {
        "pending" | "in_progress" => CallState::Running,
        "completed" => CallState::Done(output.to_string()),
        "failed" => CallState::Failed(if output.is_empty() {
            "Failed".into()
        } else {
            output.to_string()
        }),
        _ => return None,
    })
}

/// The files a call works on.
fn paths_of(c: &Call) -> Vec<PathBuf> {
    c.locations
        .iter()
        .cloned()
        .chain(c.diffs.iter().map(|d| PathBuf::from(&d.0)))
        .filter(|p| p.is_absolute())
        .collect()
}

/// Whether a call edits only files in the thread's copy of the project.
fn stays_in_copy(t: &Thread, i: usize) -> bool {
    let c = &t.calls[i];
    let paths = paths_of(c);
    matches!(c.name.as_str(), "edit" | "delete" | "move")
        && !paths.is_empty()
        && paths.len() == c.locations.len() + c.diffs.len()
        && paths.iter().all(|p| super::copies::inside(&t.trees, p))
}

/// Creates or updates the card of a tool call; returns its index.
fn tool_call(t: &mut Thread, tc: &Value, _cp: Option<&mut Checkpoint>) -> usize {
    let tid = tc["toolCallId"].as_str().unwrap_or_default().to_string();
    let i = match t.acp_calls.get(&tid) {
        Some(&i) => i,
        None => {
            t.entries.push(Entry::Call(t.calls.len()));
            t.calls.push(Call {
                title: String::new(),
                id: tid.clone(),
                name: String::new(),
                args: Value::Null,
                state: CallState::Running,
                external: true,
                ..Call::default()
            });
            t.acp_calls.insert(tid, t.calls.len() - 1);
            t.calls.len() - 1
        }
    };
    let c = &mut t.calls[i];
    if let Some(s) = tc["title"].as_str() {
        c.title = s.to_string();
    }
    if let Some(s) = tc["kind"].as_str() {
        c.name = s.to_string();
    }
    if let Some(v) = tc.get("rawInput").filter(|v| !v.is_null()) {
        c.args = v.clone();
    }
    if let Some(content) = tc.get("content").filter(|v| v.is_array()) {
        let (text, diffs) = content_of(content);
        c.output = text;
        if !diffs.is_empty() {
            c.diffs = diffs;
        }
    }
    if let Some(locs) = tc["locations"].as_array() {
        c.locations = locs
            .iter()
            .filter_map(|l| l["path"].as_str().map(PathBuf::from))
            .collect();
    }
    if c.permission.is_none() {
        if let Some(s) = state_of(tc["status"].as_str().unwrap_or_default(), &c.output) {
            c.state = s;
        }
    }
    if c.title.is_empty() {
        c.title = if c.name.is_empty() {
            "Tool call".into()
        } else {
            c.name.clone()
        };
    }
    i
}

/// A `session/update`.
fn update(t: &mut Thread, u: &Value) {
    let text = || {
        u["content"]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    match u["sessionUpdate"].as_str().unwrap_or_default() {
        "agent_message_chunk" => match t.entries.last_mut() {
            Some(Entry::Assistant { text: tx, .. }) => tx.push_str(&text()),
            _ => t.entries.push(Entry::Assistant {
                thinking: String::new(),
                text: text(),
            }),
        },
        "agent_thought_chunk" => match t.entries.last_mut() {
            Some(Entry::Assistant { thinking, text: tx }) if tx.is_empty() => {
                thinking.push_str(&text())
            }
            _ => t.entries.push(Entry::Assistant {
                thinking: text(),
                text: String::new(),
            }),
        },
        "tool_call" | "tool_call_update" => {
            let i = tool_call(t, u, None);
            // keep what an edit, delete or move will change, before it runs
            let c = &t.calls[i];
            if matches!(c.name.as_str(), "edit" | "delete" | "move")
                && matches!(c.state, CallState::Running | CallState::Waiting)
            {
                let paths = paths_of(c);
                if let Some(m) = t.checkpoints.last_mut() {
                    for p in paths {
                        m.checkpoint.keep_path(&p);
                    }
                }
            }
        }
        "plan" => {
            t.plan = u["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| {
                    (
                        e["content"].as_str().unwrap_or_default().to_string(),
                        e["status"].as_str().unwrap_or("pending").to_string(),
                    )
                })
                .collect();
        }
        "usage_update" => {
            t.tokens = u["used"].as_u64().unwrap_or(t.tokens);
            t.context_size = u["size"].as_u64().unwrap_or(t.context_size);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_errors_are_recognised() {
        assert!(needs_sign_in(-32000, "Authentication required"));
        assert!(needs_sign_in(
            -32603,
            "Internal error: Authentication error · This may be a temporary network issue"
        ));
        assert!(!needs_sign_in(-32603, "Internal error: rate limited"));
    }

    #[test]
    fn lines_are_sliced() {
        let t = "a\nb\nc\nd\n";
        assert_eq!(slice_lines(t, None, None), t);
        assert_eq!(slice_lines(t, Some(2), Some(2)), "b\nc\n");
        assert_eq!(slice_lines(t, Some(4), None), "d\n");
        assert_eq!(slice_lines(t, None, Some(1)), "a\n");
    }

    #[test]
    fn updates_build_the_thread() {
        let mut t = Thread::default();
        t.checkpoints.push(super::super::Mark::default());
        update(
            &mut t,
            &json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Hmm" } }),
        );
        update(
            &mut t,
            &json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hel" } }),
        );
        update(
            &mut t,
            &json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "lo" } }),
        );
        assert!(
            matches!(&t.entries[..], [Entry::Assistant { thinking, text }] if thinking == "Hmm" && text == "Hello")
        );
        update(
            &mut t,
            &json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Read main.rs", "kind": "read", "status": "pending" }),
        );
        update(
            &mut t,
            &json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
            "content": [{ "type": "content", "content": { "type": "text", "text": "fn main() {}" } }] }),
        );
        assert_eq!(t.calls.len(), 1);
        assert_eq!(t.calls[0].title, "Read main.rs");
        assert_eq!(t.calls[0].state, CallState::Done("fn main() {}".into()));
        update(
            &mut t,
            &json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Done" } }),
        );
        assert_eq!(t.entries.len(), 3);
        update(
            &mut t,
            &json!({ "sessionUpdate": "plan", "entries": [{ "content": "Fix it", "priority": "high", "status": "in_progress" }] }),
        );
        assert_eq!(t.plan, vec![("Fix it".into(), "in_progress".into())]);
        update(
            &mut t,
            &json!({ "sessionUpdate": "usage_update", "used": 900, "size": 200000 }),
        );
        assert_eq!((t.tokens, t.context_size), (900, 200_000));
    }

    #[test]
    fn edits_are_kept_before_they_run() {
        let dir = std::env::temp_dir().join(format!("nex-acp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.txt");
        std::fs::write(&f, "before").unwrap();
        let mut t = Thread::default();
        t.checkpoints.push(super::super::Mark::default());
        update(
            &mut t,
            &json!({ "sessionUpdate": "tool_call", "toolCallId": "e1", "title": "Edit x.txt", "kind": "edit", "status": "pending",
            "locations": [{ "path": f.to_string_lossy() }] }),
        );
        std::fs::write(&f, "after").unwrap();
        let r = super::super::checkpoints::restore(&[t.checkpoints[0].checkpoint.clone()]);
        assert!(r.errors.is_empty());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edits_in_the_threads_copy_do_not_ask() {
        let dir = std::env::temp_dir().join(format!("nex-acp-copy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("copy")).unwrap();
        let mut t = Thread {
            trees: vec![super::super::copies::Tree {
                repo: dir.join("repo"),
                dir: dir.join("copy"),
                base: "aa".into(),
            }],
            ..Thread::default()
        };
        let mut asks = |kind: &str, paths: &[PathBuf]| {
            let locations: Vec<Value> = paths.iter().map(|p| json!({ "path": p })).collect();
            let i = tool_call(
                &mut t,
                &json!({ "toolCallId": format!("{kind}{paths:?}"), "kind": kind, "locations": locations }),
                None,
            );
            !stays_in_copy(&t, i)
        };
        let own = dir.join("copy/a.txt");
        assert!(!asks("edit", std::slice::from_ref(&own)));
        assert!(asks("execute", std::slice::from_ref(&own)));
        assert!(asks("edit", &[]));
        assert!(asks("edit", &[own.clone(), dir.join("repo/a.txt")]));
        assert!(asks("edit", &[own, PathBuf::from("a.txt")]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_agents_round_trip() {
        let a = AgentSpec {
            id: "custom:Goose".into(),
            name: "Goose".into(),
            command: "goose".into(),
            args: vec!["acp".into()],
            env: vec![],
            saved: vec![],
        };
        assert_eq!(AgentSpec::from_json(&a.to_json()), Some(a.clone()));
        assert_eq!(find(std::slice::from_ref(&a), "custom:Goose"), Some(a));
        assert!(find(&[], "claude-code").is_some());
        assert_eq!(
            content_of(&json!([{ "type": "diff", "path": "/a", "oldText": "x", "newText": "y" }]))
                .1,
            vec![("/a".into(), "x".into(), "y".into())]
        );
    }
}
