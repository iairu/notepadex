//! The worker thread that owns the language servers.

use crate::config::{Config, Launch, Resolved};
use crate::rpc::{Connection, Inbound};
use crate::servers::{self, Install};
use crate::uri::{path_from_uri, path_to_uri};
use nex_core::Language;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

/// The editor's name for an open document (a tab id).
pub type DocId = u64;

/// Zero-based line and UTF-16 column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: Option<String>,
    /// LSP `CompletionItemKind` (3 function, 6 variable, 14 keyword...).
    pub kind: Option<u32>,
    /// What to insert in place of the word before the caret, snippet
    /// placeholders already expanded.
    pub insert_text: String,
    /// Where the caret goes, in chars from the start of `insert_text`
    /// (the first tab stop of a snippet); `None` puts it at the end.
    pub caret: Option<usize>,
    /// The range to replace, when the server gave one.
    pub range: Option<Range>,
    pub filter_text: String,
    pub sort_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServerState {
    /// No server is known for the language.
    NoServer,
    /// Servers are known but none is installed.
    Missing {
        server: String,
        hint: String,
        installable: bool,
    },
    Installing {
        server: String,
    },
    Starting {
        server: String,
    },
    Running {
        server: String,
    },
    Failed {
        server: String,
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Replaces the document's diagnostics.
    Diagnostics { doc: DocId, items: Vec<Diagnostic> },
    Completion {
        doc: DocId,
        request: u64,
        items: Vec<CompletionItem>,
    },
    Hover {
        doc: DocId,
        request: u64,
        text: Option<String>,
    },
    Definition {
        doc: DocId,
        request: u64,
        locations: Vec<Location>,
    },
    /// The server state of a document changed.
    Status { doc: DocId, state: ServerState },
    /// Work the server reports (`$/progress`), `None` when it is done.
    Progress {
        server: String,
        message: Option<String>,
    },
    /// `window/showMessage` of type error or warning.
    Message { server: String, text: String },
    /// An install finished; the error says why it failed.
    Installed {
        server: String,
        result: Result<(), String>,
    },
}

#[derive(Debug)]
pub enum Command {
    Open {
        doc: DocId,
        path: PathBuf,
        language: &'static Language,
        text: String,
    },
    Change {
        doc: DocId,
        text: String,
    },
    Saved {
        doc: DocId,
    },
    Close {
        doc: DocId,
    },
    Completion {
        doc: DocId,
        request: u64,
        pos: Position,
    },
    Hover {
        doc: DocId,
        request: u64,
        pos: Position,
    },
    Definition {
        doc: DocId,
        request: u64,
        pos: Position,
    },
    /// Installs the best server for the document's language and starts it.
    Install {
        doc: DocId,
    },
    /// Stops the document's server and starts it again.
    Restart {
        doc: DocId,
    },
    SetConfig(Config),
    Shutdown(Sender<()>),
}

enum Msg {
    Cmd(Command),
    In(Inbound),
    Installed {
        server: String,
        result: Result<(), String>,
    },
}

/// The editor's handle on the language servers.
pub struct LspManager {
    tx: Sender<Msg>,
    events: Receiver<Event>,
    next_request: u64,
}

impl LspManager {
    /// `wake` is called from the worker when events are waiting (to
    /// repaint the window).
    pub fn new(config: Config, wake: impl Fn() + Send + 'static) -> LspManager {
        let (tx, rx) = channel();
        let (etx, events) = channel();
        let inbound_tx = tx.clone();
        std::thread::Builder::new()
            .name("lsp-worker".into())
            .spawn(move || {
                Worker {
                    config,
                    tx: inbound_tx,
                    events: etx,
                    wake: Box::new(wake),
                    servers: HashMap::new(),
                    docs: HashMap::new(),
                    next_conn: 1,
                }
                .run(rx)
            })
            .expect("spawn lsp worker");
        LspManager {
            tx,
            events,
            next_request: 1,
        }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(Msg::Cmd(cmd));
    }

    /// A fresh id for a completion, hover or definition request.
    pub fn request_id(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }

    /// Events that arrived since the last call.
    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Waits up to `timeout` for the next event (for tests and tools).
    pub fn wait(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }
}

impl Drop for LspManager {
    fn drop(&mut self) {
        let (tx, rx) = channel();
        let _ = self.tx.send(Msg::Cmd(Command::Shutdown(tx)));
        let _ = rx.recv_timeout(Duration::from_millis(1500));
    }
}

enum Pending {
    Initialize,
    Completion { doc: DocId, request: u64 },
    Hover { doc: DocId, request: u64 },
    Definition { doc: DocId, request: u64 },
}

#[derive(PartialEq)]
enum Phase {
    Starting,
    Running,
    Dead,
}

struct Server {
    id: String,
    root: PathBuf,
    conn: Connection,
    child: Option<Child>,
    phase: Phase,
    capabilities: Value,
    settings: Option<Value>,
    pending: HashMap<i64, Pending>,
    docs: HashSet<DocId>,
    stderr: VecDeque<String>,
}

struct Doc {
    path: PathBuf,
    uri: String,
    language: &'static Language,
    text: String,
    version: i32,
    /// Connection id of its server.
    server: Option<u64>,
    open_sent: bool,
}

struct Worker {
    config: Config,
    tx: Sender<Msg>,
    events: Sender<Event>,
    wake: Box<dyn Fn() + Send>,
    servers: HashMap<u64, Server>,
    docs: HashMap<DocId, Doc>,
    next_conn: u64,
}

/// The project root of `file` for a server: the nearest directory holding
/// the first marker found, trying markers in order; the file's directory
/// when none is.
pub fn find_root(file: &Path, markers: &[String]) -> PathBuf {
    let dir = file.parent().unwrap_or(Path::new("/")).to_path_buf();
    let has = |d: &Path, m: &str| -> bool {
        if let Some(ext) = m.strip_prefix("*.") {
            std::fs::read_dir(d).is_ok_and(|rd| {
                rd.flatten().any(|e| {
                    e.path()
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case(ext))
                })
            })
        } else {
            d.join(m).exists()
        }
    };
    for m in markers {
        if let Some(d) = dir.ancestors().find(|d| has(d, m)) {
            return d.to_path_buf();
        }
    }
    dir
}

fn pos_json(p: Position) -> Value {
    json!({"line": p.line, "character": p.character})
}

fn parse_pos(v: &Value) -> Position {
    Position {
        line: v.get("line").and_then(Value::as_u64).unwrap_or(0) as u32,
        character: v.get("character").and_then(Value::as_u64).unwrap_or(0) as u32,
    }
}

fn parse_range(v: &Value) -> Range {
    Range {
        start: parse_pos(&v["start"]),
        end: parse_pos(&v["end"]),
    }
}

/// Expands an LSP snippet to plain text: `${1:name}` becomes `name`, tab
/// stops and `$0` disappear; returns where the first tab stop was.
pub fn expand_snippet(s: &str) -> (String, Option<usize>) {
    let mut out = String::new();
    let mut first: Option<(u32, usize)> = None;
    let stop = |n: u32, at: usize, first: &mut Option<(u32, usize)>| {
        // $0 is the final position: only used when nothing else is
        let rank = if n == 0 { u32::MAX } else { n };
        if first.is_none_or(|(r, _)| rank < r) {
            *first = Some((rank, at));
        }
    };
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut depth_close: Vec<usize> = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '}' && !depth_close.is_empty() {
            depth_close.pop();
            i += 1;
            continue;
        }
        if c == '$' && i + 1 < chars.len() {
            let at = out.chars().count();
            if chars[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                let mut n = 0u32;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    n = n * 10 + chars[j].to_digit(10).unwrap();
                    j += 1;
                }
                stop(n, at, &mut first);
                i = j;
                continue;
            }
            if chars[i + 1] == '{' {
                let mut j = i + 2;
                let mut n = 0u32;
                let mut digits = false;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    n = n * 10 + chars[j].to_digit(10).unwrap();
                    j += 1;
                    digits = true;
                }
                if digits {
                    stop(n, at, &mut first);
                }
                if j < chars.len() && chars[j] == ':' {
                    depth_close.push(i);
                    i = j + 1;
                    continue;
                }
                if j < chars.len() && chars[j] == '|' {
                    // choice: keep the first option
                    let rest: String = chars[j + 1..].iter().collect();
                    let end = rest.find("|}").unwrap_or(rest.len());
                    let choice = rest[..end].split(',').next().unwrap_or("");
                    out.push_str(choice);
                    i = j + 1 + rest[..end].chars().count() + 2;
                    continue;
                }
                // ${1} or ${VAR}
                while j < chars.len() && chars[j] != '}' {
                    j += 1;
                }
                i = j + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    (out, first.map(|(_, at)| at))
}

fn markup_to_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(markup_to_text)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        Value::Object(o) => {
            let value = o.get("value").and_then(Value::as_str).unwrap_or_default();
            if o.get("language").is_some()
                || o.get("kind").and_then(Value::as_str) == Some("markdown")
            {
                // drop code fences: the text is shown as is
                value
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("```"))
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                value.to_string()
            }
        }
        _ => String::new(),
    }
}

fn parse_completion(item: &Value) -> CompletionItem {
    let label = item["label"].as_str().unwrap_or_default().to_string();
    let snippet = item["insertTextFormat"].as_u64() == Some(2);
    let (raw, range) = match item.get("textEdit") {
        Some(te) if te.is_object() => {
            let range = te
                .get("range")
                .or_else(|| te.get("replace"))
                .map(parse_range);
            (te["newText"].as_str().unwrap_or(&label).to_string(), range)
        }
        _ => (
            item["insertText"].as_str().unwrap_or(&label).to_string(),
            None,
        ),
    };
    let (insert_text, caret) = if snippet {
        expand_snippet(&raw)
    } else {
        (raw, None)
    };
    CompletionItem {
        detail: item["detail"].as_str().map(str::to_owned),
        kind: item["kind"].as_u64().map(|k| k as u32),
        filter_text: item["filterText"].as_str().unwrap_or(&label).to_string(),
        sort_text: item["sortText"].as_str().unwrap_or(&label).to_string(),
        label,
        insert_text,
        caret,
        range,
    }
}

fn parse_locations(v: &Value) -> Vec<Location> {
    let one = |l: &Value| -> Option<Location> {
        let uri = l.get("uri").or_else(|| l.get("targetUri"))?.as_str()?;
        let range = l
            .get("range")
            .or_else(|| l.get("targetSelectionRange"))
            .map(parse_range)?;
        Some(Location {
            path: path_from_uri(uri)?,
            range,
        })
    };
    match v {
        Value::Array(a) => a.iter().filter_map(one).collect(),
        Value::Object(_) => one(v).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// `settings` at a dotted `section` ("python.analysis").
fn section(settings: &Value, section: &str) -> Value {
    if section.is_empty() {
        return settings.clone();
    }
    let mut v = settings;
    for part in section.split('.') {
        match v.get(part) {
            Some(x) => v = x,
            None => return Value::Null,
        }
    }
    v.clone()
}

impl Worker {
    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
        (self.wake)();
    }

    fn run(mut self, rx: Receiver<Msg>) {
        while let Ok(first) = rx.recv() {
            // Typing sends a change per key: of a burst only the last text
            // of each document matters.
            let mut batch = vec![first];
            batch.extend(rx.try_iter());
            let mut last_change: HashMap<DocId, usize> = HashMap::new();
            for (i, m) in batch.iter().enumerate() {
                if let Msg::Cmd(Command::Change { doc, .. }) = m {
                    last_change.insert(*doc, i);
                }
            }
            for (i, m) in batch.into_iter().enumerate() {
                if let Msg::Cmd(Command::Change { doc, .. }) = &m {
                    if last_change.get(doc) != Some(&i) {
                        continue;
                    }
                }
                match m {
                    Msg::Cmd(Command::Shutdown(done)) => {
                        self.shutdown();
                        let _ = done.send(());
                        return;
                    }
                    Msg::Cmd(c) => self.command(c),
                    Msg::In(i) => self.inbound(i),
                    Msg::Installed { server, result } => {
                        let ok = result.is_ok();
                        self.emit(Event::Installed {
                            server: server.clone(),
                            result,
                        });
                        // documents waiting for a server try again
                        let waiting: Vec<DocId> = self
                            .docs
                            .iter()
                            .filter(|(_, d)| d.server.is_none())
                            .map(|(id, _)| *id)
                            .collect();
                        for doc in waiting {
                            if ok {
                                self.attach(doc);
                            } else {
                                let state = self.missing_state(self.docs[&doc].language);
                                self.emit(Event::Status { doc, state });
                            }
                        }
                    }
                }
            }
        }
        self.shutdown();
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Open {
                doc,
                path,
                language,
                text,
            } => {
                if self.docs.contains_key(&doc) {
                    self.close(doc);
                }
                self.docs.insert(
                    doc,
                    Doc {
                        uri: path_to_uri(&path),
                        path,
                        language,
                        text,
                        version: 0,
                        server: None,
                        open_sent: false,
                    },
                );
                self.attach(doc);
            }
            Command::Change { doc, text } => {
                let Some(d) = self.docs.get_mut(&doc) else {
                    return;
                };
                if d.text == text {
                    return;
                }
                d.text = text;
                d.version += 1;
                let (Some(conn), true) = (d.server, d.open_sent) else {
                    return;
                };
                let params = json!({
                    "textDocument": {"uri": d.uri, "version": d.version},
                    "contentChanges": [{"text": d.text}],
                });
                if let Some(s) = self.servers.get(&conn) {
                    if sync_kind(&s.capabilities) != 0 {
                        let _ = s.conn.notify("textDocument/didChange", params);
                    }
                }
            }
            Command::Saved { doc } => {
                let Some(d) = self.docs.get(&doc) else { return };
                let Some(s) = d.server.and_then(|c| self.servers.get(&c)) else {
                    return;
                };
                if !d.open_sent {
                    return;
                }
                let save = &s.capabilities["textDocumentSync"]["save"];
                let mut params = json!({"textDocument": {"uri": d.uri}});
                if save["includeText"].as_bool() == Some(true) {
                    params["text"] = json!(d.text);
                }
                let _ = s.conn.notify("textDocument/didSave", params);
            }
            Command::Close { doc } => self.close(doc),
            Command::Completion { doc, request, pos } => {
                let sent = self.request(
                    doc,
                    "textDocument/completion",
                    |uri| {
                        json!({"textDocument": {"uri": uri}, "position": pos_json(pos),
                                  "context": {"triggerKind": 1}})
                    },
                    Pending::Completion { doc, request },
                );
                if !sent {
                    self.emit(Event::Completion {
                        doc,
                        request,
                        items: Vec::new(),
                    });
                }
            }
            Command::Hover { doc, request, pos } => {
                let sent = self.request(
                    doc,
                    "textDocument/hover",
                    |uri| json!({"textDocument": {"uri": uri}, "position": pos_json(pos)}),
                    Pending::Hover { doc, request },
                );
                if !sent {
                    self.emit(Event::Hover {
                        doc,
                        request,
                        text: None,
                    });
                }
            }
            Command::Definition { doc, request, pos } => {
                let sent = self.request(
                    doc,
                    "textDocument/definition",
                    |uri| json!({"textDocument": {"uri": uri}, "position": pos_json(pos)}),
                    Pending::Definition { doc, request },
                );
                if !sent {
                    self.emit(Event::Definition {
                        doc,
                        request,
                        locations: Vec::new(),
                    });
                }
            }
            Command::Install { doc } => self.install(doc),
            Command::Restart { doc } => {
                if let Some(conn) = self.docs.get(&doc).and_then(|d| d.server) {
                    let docs: Vec<DocId> = self.servers[&conn].docs.iter().copied().collect();
                    self.stop_server(conn);
                    for d in docs {
                        self.attach(d);
                    }
                } else {
                    self.attach(doc);
                }
            }
            Command::SetConfig(config) => {
                self.config = config;
                let ids: Vec<u64> = self.servers.keys().copied().collect();
                for conn in ids {
                    self.stop_server(conn);
                }
                let docs: Vec<DocId> = self.docs.keys().copied().collect();
                for d in docs {
                    self.attach(d);
                }
            }
            Command::Shutdown(_) => unreachable!(),
        }
    }

    fn request(
        &mut self,
        doc: DocId,
        method: &str,
        params: impl FnOnce(&str) -> Value,
        pending: Pending,
    ) -> bool {
        let Some(d) = self.docs.get(&doc) else {
            return false;
        };
        let Some(s) = d.server.and_then(|c| self.servers.get_mut(&c)) else {
            return false;
        };
        if s.phase != Phase::Running {
            return false;
        }
        match s.conn.request(method, params(&d.uri)) {
            Ok(id) => {
                s.pending.insert(id, pending);
                true
            }
            Err(_) => false,
        }
    }

    fn missing_state(&self, language: &Language) -> ServerState {
        let ids = self.config.candidates(language.name);
        let Some(first) = ids.first() else {
            return ServerState::NoServer;
        };
        // Offer the first server NotepadEX can install by itself.
        let spec = ids
            .iter()
            .filter_map(|id| servers::by_id(id))
            .find(|s| s.install != Install::Manual)
            .or_else(|| servers::by_id(first));
        match spec {
            Some(s) => ServerState::Missing {
                server: s.id.to_string(),
                hint: s.hint.to_string(),
                installable: s.install != Install::Manual,
            },
            None => ServerState::Missing {
                server: first.clone(),
                hint: format!("Set the command of \"{first}\" in lsp.json."),
                installable: false,
            },
        }
    }

    /// Finds or starts the server of `doc` and opens the document there.
    fn attach(&mut self, doc: DocId) {
        let Some(d) = self.docs.get(&doc) else { return };
        let language = d.language;
        let Some(resolved) = self.config.resolve(language.name) else {
            let state = self.missing_state(language);
            self.emit(Event::Status { doc, state });
            return;
        };
        let root = find_root(&d.path, &resolved.root_markers);
        let existing = self
            .servers
            .iter()
            .find(|(_, s)| s.id == resolved.id && s.root == root && s.phase != Phase::Dead)
            .map(|(c, _)| *c);
        let conn = match existing {
            Some(c) => c,
            None => match self.start(&resolved, &root) {
                Ok(c) => c,
                Err(error) => {
                    self.emit(Event::Status {
                        doc,
                        state: ServerState::Failed {
                            server: resolved.id.clone(),
                            error,
                        },
                    });
                    return;
                }
            },
        };
        let s = self.servers.get_mut(&conn).expect("server");
        s.docs.insert(doc);
        let running = s.phase == Phase::Running;
        let server = s.id.clone();
        self.docs.get_mut(&doc).unwrap().server = Some(conn);
        if running {
            self.did_open(conn, doc);
            self.emit(Event::Status {
                doc,
                state: ServerState::Running { server },
            });
        } else {
            self.emit(Event::Status {
                doc,
                state: ServerState::Starting { server },
            });
        }
    }

    fn did_open(&mut self, conn: u64, doc: DocId) {
        let Some(d) = self.docs.get_mut(&doc) else {
            return;
        };
        let Some(s) = self.servers.get(&conn) else {
            return;
        };
        let _ = s.conn.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": d.uri,
                "languageId": servers::language_id(d.language, Some(&d.path)),
                "version": d.version,
                "text": d.text,
            }}),
        );
        d.open_sent = true;
    }

    fn start(&mut self, r: &Resolved, root: &Path) -> Result<u64, String> {
        let id = self.next_conn;
        self.next_conn += 1;
        let inbound = {
            let tx = self.tx.clone();
            let (itx, irx) = channel::<Inbound>();
            std::thread::spawn(move || {
                for m in irx {
                    if tx.send(Msg::In(m)).is_err() {
                        return;
                    }
                }
            });
            itx
        };
        let (conn, child) = match &r.launch {
            Launch::Process { program, args } => {
                let mut cmd = Process::new(program);
                cmd.args(args)
                    .current_dir(root)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                crate::install::hide_console(&mut cmd);
                let mut child = cmd
                    .spawn()
                    .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
                let stdin = child.stdin.take().unwrap();
                let stdout = child.stdout.take().unwrap();
                let stderr = child.stderr.take().unwrap();
                let tx = inbound.clone();
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    for line in std::io::BufReader::new(stderr)
                        .lines()
                        .map_while(Result::ok)
                    {
                        if tx.send(Inbound::Stderr { conn: id, line }).is_err() {
                            return;
                        }
                    }
                });
                (
                    Connection::new(id, Box::new(stdout), Box::new(stdin), inbound),
                    Some(child),
                )
            }
            Launch::Tcp(port) => {
                let stream = std::net::TcpStream::connect_timeout(
                    &([127, 0, 0, 1], *port).into(),
                    Duration::from_millis(500),
                )
                .map_err(|e| format!("nothing listens on port {port}: {e}"))?;
                let read = stream.try_clone().map_err(|e| e.to_string())?;
                (
                    Connection::new(id, Box::new(read), Box::new(stream), inbound),
                    None,
                )
            }
        };
        let root_uri = path_to_uri(root);
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": {"name": "NotepadEX", "version": env!("CARGO_PKG_VERSION")},
            "rootUri": root_uri,
            "rootPath": root,
            "workspaceFolders": [{"uri": root_uri, "name": name}],
            "initializationOptions": r.initialization_options.clone().unwrap_or(Value::Null),
            "capabilities": {
                "general": {"positionEncodings": ["utf-16"]},
                "textDocument": {
                    "synchronization": {"didSave": true, "dynamicRegistration": false},
                    "completion": {
                        "completionItem": {
                            "snippetSupport": true,
                            "documentationFormat": ["plaintext", "markdown"],
                        },
                        "contextSupport": true,
                    },
                    "hover": {"contentFormat": ["plaintext", "markdown"]},
                    "definition": {"linkSupport": true},
                    "publishDiagnostics": {"relatedInformation": false},
                },
                "workspace": {
                    "configuration": true,
                    "workspaceFolders": true,
                    "didChangeConfiguration": {"dynamicRegistration": false},
                },
                "window": {"workDoneProgress": true},
            },
        });
        let init = conn
            .request("initialize", params)
            .map_err(|e| format!("{} did not start: {e}", r.id))?;
        let mut pending = HashMap::new();
        pending.insert(init, Pending::Initialize);
        self.servers.insert(
            id,
            Server {
                id: r.id.clone(),
                root: root.to_path_buf(),
                conn,
                child,
                phase: Phase::Starting,
                capabilities: Value::Null,
                settings: r.settings.clone(),
                pending,
                docs: HashSet::new(),
                stderr: VecDeque::new(),
            },
        );
        Ok(id)
    }

    fn close(&mut self, doc: DocId) {
        let Some(d) = self.docs.remove(&doc) else {
            return;
        };
        let Some(conn) = d.server else { return };
        let Some(s) = self.servers.get_mut(&conn) else {
            return;
        };
        s.docs.remove(&doc);
        if d.open_sent {
            let _ = s.conn.notify(
                "textDocument/didClose",
                json!({"textDocument": {"uri": d.uri}}),
            );
        }
        // the last document of a server takes it down
        if s.docs.is_empty() {
            self.stop_server(conn);
        }
    }

    fn stop_server(&mut self, conn: u64) {
        let Some(mut s) = self.servers.remove(&conn) else {
            return;
        };
        for doc in &s.docs {
            if let Some(d) = self.docs.get_mut(doc) {
                d.server = None;
                d.open_sent = false;
            }
        }
        let _ = s.conn.request("shutdown", Value::Null);
        let _ = s.conn.notify("exit", Value::Null);
        if let Some(mut child) = s.child.take() {
            // give it a moment to exit by itself
            std::thread::spawn(move || {
                for _ in 0..20 {
                    if let Ok(Some(_)) = child.try_wait() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }

    fn shutdown(&mut self) {
        let ids: Vec<u64> = self.servers.keys().copied().collect();
        let mut children = Vec::new();
        for conn in ids {
            if let Some(mut s) = self.servers.remove(&conn) {
                let _ = s.conn.request("shutdown", Value::Null);
                let _ = s.conn.notify("exit", Value::Null);
                children.extend(s.child.take());
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_millis(800);
        for mut c in children {
            while std::time::Instant::now() < deadline {
                if let Ok(Some(_)) = c.try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn install(&mut self, doc: DocId) {
        let Some(d) = self.docs.get(&doc) else { return };
        let state = self.missing_state(d.language);
        let ServerState::Missing {
            server,
            installable: true,
            ..
        } = state
        else {
            self.emit(Event::Status { doc, state });
            return;
        };
        let Some(dir) = self.config.install_dir.clone() else {
            return;
        };
        let spec = servers::by_id(&server).expect("known server");
        self.emit(Event::Status {
            doc,
            state: ServerState::Installing {
                server: server.clone(),
            },
        });
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = crate::install::install(spec, &dir);
            let _ = tx.send(Msg::Installed { server, result });
        });
    }

    fn inbound(&mut self, m: Inbound) {
        match m {
            Inbound::Response { conn, id, result } => self.response(conn, id, result),
            Inbound::Request {
                conn,
                id,
                method,
                params,
            } => {
                let Some(s) = self.servers.get(&conn) else {
                    return;
                };
                let result = match method.as_str() {
                    "workspace/configuration" => {
                        let settings = s.settings.clone().unwrap_or(json!({}));
                        let items = params["items"].as_array().cloned().unwrap_or_default();
                        Value::Array(
                            items
                                .iter()
                                .map(|i| section(&settings, i["section"].as_str().unwrap_or("")))
                                .collect(),
                        )
                    }
                    "workspace/workspaceFolders" => {
                        let uri = path_to_uri(&s.root);
                        json!([{"uri": uri, "name": s.root.file_name()
                            .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()}])
                    }
                    "window/workDoneProgress/create"
                    | "client/registerCapability"
                    | "client/unregisterCapability"
                    | "window/showMessageRequest"
                    | "workspace/semanticTokens/refresh"
                    | "workspace/inlayHint/refresh"
                    | "workspace/codeLens/refresh"
                    | "workspace/diagnostic/refresh" => Value::Null,
                    "workspace/applyEdit" => json!({"applied": false}),
                    _ => {
                        let _ = s.conn.respond_error(id, -32601, "method not found");
                        return;
                    }
                };
                let _ = s.conn.respond(id, result);
            }
            Inbound::Notification {
                conn,
                method,
                params,
            } => self.notification(conn, &method, params),
            Inbound::Stderr { conn, line } => {
                if let Some(s) = self.servers.get_mut(&conn) {
                    s.stderr.push_back(line);
                    if s.stderr.len() > 20 {
                        s.stderr.pop_front();
                    }
                }
            }
            Inbound::Closed { conn } => {
                let Some(s) = self.servers.get_mut(&conn) else {
                    return;
                };
                s.phase = Phase::Dead;
                let tail: Vec<String> = s.stderr.iter().rev().take(3).rev().cloned().collect();
                let error = if tail.is_empty() {
                    "the server stopped".to_string()
                } else {
                    format!("the server stopped: {}", tail.join(" | "))
                };
                let server = s.id.clone();
                let docs: Vec<DocId> = s.docs.drain().collect();
                if let Some(mut c) = s.child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                self.servers.remove(&conn);
                for doc in docs {
                    if let Some(d) = self.docs.get_mut(&doc) {
                        d.server = None;
                        d.open_sent = false;
                    }
                    self.emit(Event::Diagnostics {
                        doc,
                        items: Vec::new(),
                    });
                    self.emit(Event::Status {
                        doc,
                        state: ServerState::Failed {
                            server: server.clone(),
                            error: error.clone(),
                        },
                    });
                }
            }
        }
    }

    fn response(&mut self, conn: u64, id: i64, result: Result<Value, String>) {
        let Some(s) = self.servers.get_mut(&conn) else {
            return;
        };
        let Some(p) = s.pending.remove(&id) else {
            return;
        };
        match p {
            Pending::Initialize => match result {
                Ok(v) => {
                    s.capabilities = v["capabilities"].clone();
                    s.phase = Phase::Running;
                    let _ = s.conn.notify("initialized", json!({}));
                    if let Some(settings) = &s.settings {
                        let _ = s.conn.notify(
                            "workspace/didChangeConfiguration",
                            json!({"settings": settings}),
                        );
                    }
                    let server = s.id.clone();
                    let docs: Vec<DocId> = s.docs.iter().copied().collect();
                    for doc in docs {
                        self.did_open(conn, doc);
                        self.emit(Event::Status {
                            doc,
                            state: ServerState::Running {
                                server: server.clone(),
                            },
                        });
                    }
                }
                Err(error) => {
                    let server = s.id.clone();
                    let docs: Vec<DocId> = s.docs.iter().copied().collect();
                    self.stop_server(conn);
                    for doc in docs {
                        self.emit(Event::Status {
                            doc,
                            state: ServerState::Failed {
                                server: server.clone(),
                                error: error.clone(),
                            },
                        });
                    }
                }
            },
            Pending::Completion { doc, request } => {
                let v = result.unwrap_or(Value::Null);
                let list = v.get("items").unwrap_or(&v);
                let items = list
                    .as_array()
                    .map(|a| a.iter().map(parse_completion).collect())
                    .unwrap_or_default();
                self.emit(Event::Completion {
                    doc,
                    request,
                    items,
                });
            }
            Pending::Hover { doc, request } => {
                let text = result
                    .ok()
                    .map(|v| markup_to_text(&v["contents"]))
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                self.emit(Event::Hover { doc, request, text });
            }
            Pending::Definition { doc, request } => {
                let locations = result.map(|v| parse_locations(&v)).unwrap_or_default();
                self.emit(Event::Definition {
                    doc,
                    request,
                    locations,
                });
            }
        }
    }

    fn notification(&mut self, conn: u64, method: &str, params: Value) {
        let Some(s) = self.servers.get(&conn) else {
            return;
        };
        let server = s.id.clone();
        match method {
            "textDocument/publishDiagnostics" => {
                let uri = params["uri"].as_str().unwrap_or_default();
                let path = path_from_uri(uri);
                let Some((&doc, _)) = self.docs.iter().find(|(_, d)| {
                    d.server == Some(conn)
                        && (d.uri == uri || path.as_deref() == Some(d.path.as_path()))
                }) else {
                    return;
                };
                let items = params["diagnostics"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|d| Diagnostic {
                                range: parse_range(&d["range"]),
                                severity: match d["severity"].as_u64() {
                                    Some(2) => Severity::Warning,
                                    Some(3) => Severity::Information,
                                    Some(4) => Severity::Hint,
                                    _ => Severity::Error,
                                },
                                message: d["message"].as_str().unwrap_or_default().to_string(),
                                source: d["source"].as_str().map(str::to_owned),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.emit(Event::Diagnostics { doc, items });
            }
            "$/progress" => {
                let v = &params["value"];
                let message = match v["kind"].as_str() {
                    Some("end") => None,
                    _ => {
                        let title = v["title"].as_str().unwrap_or_default();
                        let msg = v["message"].as_str().unwrap_or_default();
                        let pct = v["percentage"]
                            .as_u64()
                            .map(|p| format!(" {p}%"))
                            .unwrap_or_default();
                        Some(format!("{title} {msg}{pct}").trim().to_string())
                    }
                };
                self.emit(Event::Progress { server, message });
            }
            "window/showMessage" if params["type"].as_u64().is_some_and(|t| t <= 2) => {
                let text = params["message"].as_str().unwrap_or_default().to_string();
                self.emit(Event::Message { server, text });
            }
            _ => {}
        }
    }
}

/// `TextDocumentSyncKind`: 0 none, 1 full, 2 incremental.
fn sync_kind(caps: &Value) -> u64 {
    let s = &caps["textDocumentSync"];
    s.as_u64()
        .or_else(|| s["change"].as_u64())
        .unwrap_or(if s.is_null() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets() {
        assert_eq!(expand_snippet("foo($1)$0"), ("foo()".into(), Some(4)));
        assert_eq!(
            expand_snippet("fn ${1:name}(${2:args}) {$0}"),
            ("fn name(args) {}".into(), Some(3))
        );
        assert_eq!(expand_snippet("plain"), ("plain".into(), None));
        assert_eq!(expand_snippet("a\\$b"), ("a$b".into(), None));
        assert_eq!(expand_snippet("${1|one,two|}x"), ("onex".into(), Some(0)));
        assert_eq!(expand_snippet("x$0"), ("x".into(), Some(1)));
    }

    #[test]
    fn hover_text() {
        assert_eq!(
            markup_to_text(&json!({"kind": "markdown", "value": "```rust\nfn x()\n```\ndoc"})),
            "fn x()\ndoc"
        );
        assert_eq!(
            markup_to_text(&json!(["a", {"language": "c", "value": "int"}])),
            "a\n\nint"
        );
    }

    #[test]
    fn completion_items() {
        let c = parse_completion(&json!({
            "label": "push", "kind": 2, "insertTextFormat": 2,
            "textEdit": {"range": {"start": {"line": 1, "character": 4},
                                   "end": {"line": 1, "character": 6}},
                         "newText": "push(${1:value})"}
        }));
        assert_eq!(c.insert_text, "push(value)");
        assert_eq!(c.caret, Some(5));
        assert_eq!(
            c.range.unwrap().start,
            Position {
                line: 1,
                character: 4
            }
        );
        let c = parse_completion(&json!({"label": "x"}));
        assert_eq!(c.insert_text, "x");
    }

    #[test]
    fn roots() {
        let dir = std::env::temp_dir().join(format!("nex-lsp-root-{}", std::process::id()));
        let sub = dir.join("crate/src");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("crate/Cargo.toml"), "").unwrap();
        let root = find_root(&sub.join("main.rs"), &["Cargo.toml".into(), ".git".into()]);
        assert_eq!(root, dir.join("crate"));
        let root = find_root(&sub.join("main.rs"), &["nothing-here".into()]);
        assert_eq!(root, sub);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
