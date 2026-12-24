//! GitHub Copilot, through the language server GitHub makes for editors
//! (`@github/copilot-language-server` on npm): installing it, signing in,
//! completions at the caret (`textDocument/inlineCompletion`) and the edit
//! that comes next (`textDocument/copilotInlineEdit`).
//!
//! It is not one of [`crate::SERVERS`]: one process serves every language,
//! it is only started when Copilot is chosen, and most of what it speaks is
//! its own. A thread owns the process; [`Client`] sends it [`Ask`]s and
//! polls [`Event`]s.

use crate::manager::incremental_change;
use crate::process::Tree;
use crate::rpc::{Connection, Inbound};
use crate::{install, path_from_uri, path_to_uri, Position, Text};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{channel, Receiver, Sender};

const PROGRAM: &str = "copilot-language-server";
/// Documents the server keeps open, for Copilot to look at beside the one
/// being completed.
const OPEN_DOCS: usize = 10;

// ---- the program ---------------------------------------------------------

/// The npm package with the program for this machine (it needs no Node.js).
fn package() -> Option<String> {
    let platform = match install::platform() {
        "linux-x64" => "linux-x64",
        "linux-arm64" => "linux-arm64",
        "macos-x64" => "darwin-x64",
        "macos-arm64" => "darwin-arm64",
        "windows-x64" => "win32-x64",
        "windows-arm64" => "win32-arm64",
        _ => return None,
    };
    Some(format!("@github/{PROGRAM}-{platform}"))
}

/// "1.583.0" as something to compare.
fn version_key(v: &str) -> Vec<u64> {
    v.split(['.', '-'])
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

/// The versions in NotepadEX's own folder, newest first.
fn installed(install_dir: &Path) -> Vec<(String, PathBuf)> {
    let exe = format!("{PROGRAM}{}", std::env::consts::EXE_SUFFIX);
    let mut all: Vec<(String, PathBuf)> = std::fs::read_dir(install_dir.join(PROGRAM))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let version = e.file_name().into_string().ok()?;
            let program = e.path().join("package").join(&exe);
            // (a download on its way is in `<version>.new`)
            (!version.ends_with(".new") && program.is_file()).then_some((version, program))
        })
        .collect();
    all.sort_by_key(|(v, _)| std::cmp::Reverse(version_key(v)));
    all
}

/// The language server: the user's own on `PATH`, else the one NotepadEX
/// downloaded.
pub fn find(install_dir: &Path) -> Option<PathBuf> {
    install::which(PROGRAM, None, PROGRAM)
        .or_else(|| installed(install_dir).into_iter().next().map(|(_, p)| p))
}

/// Downloads the newest language server from npm, unless it is there. It is
/// not pinned as the servers are ([`crate::pins`]), because GitHub stops
/// serving old versions; the file must be the one npm's registry lists.
/// `progress` hears of the bytes so far and of all of them (0: unknown).
pub fn download(install_dir: &Path, progress: impl Fn(u64, u64)) -> Result<PathBuf, String> {
    let package = package().ok_or("GitHub Copilot has no language server for this system")?;
    let about = install::get(&format!("https://registry.npmjs.org/{package}/latest"))?;
    let about: Value = serde_json::from_slice(&about).map_err(|e| e.to_string())?;
    let version = about["version"].as_str().unwrap_or_default();
    let url = about["dist"]["tarball"].as_str().unwrap_or_default();
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    if !version.starts_with(|c: char| c.is_ascii_digit())
        || !version.chars().all(plain)
        || !url.starts_with("https://registry.npmjs.org/")
    {
        return Err(format!("npm does not say where {package} is"));
    }
    if let Some((_, p)) = installed(install_dir)
        .into_iter()
        .find(|(v, _)| v == version)
    {
        return Ok(p);
    }
    let bytes = install::get_with(url, progress)?;
    let integrity = about["dist"]["integrity"].as_str().unwrap_or_default();
    crate::pins::check_integrity(PROGRAM, &bytes, integrity)?;
    let own = install_dir.join(PROGRAM);
    let new = own.join(format!("{version}.new"));
    let dir = own.join(version);
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    let done = install::unpack("server.tgz", &bytes, &new, PROGRAM, cfg!(windows)).and_then(|_| {
        let _ = std::fs::remove_dir_all(&dir);
        install::rename(&new, &dir)
    });
    let _ = std::fs::remove_dir_all(&new);
    done?;
    let all = installed(install_dir);
    // the one before may still run in another window
    for (v, _) in all.iter().skip(2) {
        let _ = std::fs::remove_dir_all(own.join(v));
    }
    all.into_iter()
        .find(|(v, _)| v == version)
        .map(|(_, p)| p)
        .ok_or_else(|| format!("{package} holds no {PROGRAM}"))
}

/// Looks for a newer version, once a day, for the next start: GitHub stops
/// serving old ones. Only when `program` is NotepadEX's own download.
fn update(program: &Path, install_dir: &Path) {
    let own = install_dir.join(PROGRAM);
    if !program.starts_with(&own) {
        return;
    }
    let stamp = own.join("checked");
    let day = std::time::Duration::from_secs(24 * 3600);
    let fresh = std::fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e < day));
    if !fresh && std::fs::write(&stamp, "").is_ok() {
        let _ = download(install_dir, |_, _| {});
    }
}

// ---- the client ----------------------------------------------------------

/// What to talk to.
pub enum Launch {
    /// The program, and the folder [`download`] uses.
    Program(PathBuf, PathBuf),
    /// Something that already runs (the tests).
    Streams(Box<dyn Read + Send>, Box<dyn Write + Send>),
}

pub struct Options {
    /// NotepadEX's version.
    pub version: String,
    /// The address of a GitHub Enterprise server; empty: github.com.
    pub enterprise: String,
    pub folders: Vec<PathBuf>,
}

/// Whether Copilot can be used.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Starting,
    SignedOut,
    /// GitHub waits for this code at this address.
    Code {
        code: String,
        uri: String,
    },
    SignedIn(String),
    /// Signed in, but the account has no Copilot: what GitHub says.
    NoAccess(String),
}

/// One completion, or one next edit.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub text: String,
    /// It is an edit: it may be anywhere in the document.
    pub edit: bool,
    /// What the text takes the place of.
    pub start: Position,
    pub end: Position,
    /// As it came: the reports of what became of it carry it.
    raw: Value,
}

impl Item {
    fn parse(v: &Value) -> Option<Item> {
        let pos = |v: &Value| {
            Some(Position {
                line: v["line"].as_u64()? as u32,
                character: v["character"].as_u64()? as u32,
            })
        };
        Some(Item {
            text: v["insertText"]
                .as_str()
                .or_else(|| v["text"].as_str())?
                .replace("\r\n", "\n"),
            edit: v["insertText"].is_null(),
            start: pos(&v["range"]["start"])?,
            end: pos(&v["range"]["end"])?,
            raw: v.clone(),
        })
    }

    /// The text to put in at the caret, `line` being the caret's line and
    /// `caret` the characters before it; how many characters after the
    /// caret it takes the place of; and how much of [`Item::text`] is
    /// before the caret already, in UTF-16 units. `None`: the completion
    /// changes something else than what follows the caret.
    pub fn at_caret(&self, line_no: u32, line: &str, caret: usize) -> Option<(String, usize, u32)> {
        if self.start.line != line_no || self.end.line != line_no {
            return None;
        }
        let col = |c: u32| crate::position::from_lsp_col(line, c, false);
        let (from, to) = (
            col(self.start.character),
            col(self.end.character).max(caret),
        );
        if from > caret {
            return None;
        }
        let part = |a: usize, b: usize| line.chars().skip(a).take(b - a).collect::<String>();
        let before = part(from, caret);
        let rest = self.text.strip_prefix(&before)?;
        let after = part(caret, to);
        let (text, over) = match rest.strip_suffix(&after) {
            Some(t) => (t, 0),
            None => (rest, to - caret),
        };
        (!text.trim().is_empty())
            .then(|| (text.to_string(), over, before.encode_utf16().count() as u32))
    }
}

/// The document a completion is asked in.
pub struct Doc {
    pub uri: String,
    pub language_id: &'static str,
    pub text: Text,
    pub at: Position,
    pub tab_size: u32,
    pub insert_spaces: bool,
}

pub enum Ask {
    SignIn,
    /// The user has the code: open GitHub and wait for them.
    EnterCode,
    SignOut,
    Complete {
        id: u64,
        doc: Doc,
        /// The next edit, not a completion at the caret.
        edit: bool,
        /// Asked for by the user, not by typing.
        invoked: bool,
        /// The documents that are open: the server forgets the others.
        open: Vec<String>,
    },
    Shown(Item),
    Accepted(Item),
    /// Accepted up to here, in UTF-16 units of the item's text.
    Partly(Item, u32),
    Folders(Vec<PathBuf>),
    Enterprise(String),
    /// The answer to [`Event::Question`]: which action, if any.
    Answer(Value, Option<String>),
}

#[derive(Debug)]
pub enum Event {
    State(State),
    Completions(u64, Result<Vec<Item>, String>),
    /// Signing in did not work.
    Failed(String),
    /// To open in the browser (always https).
    OpenUrl(String),
    /// The server tells the user something.
    Message(String),
    /// The same with a choice, for [`Ask::Answer`].
    Question {
        id: Value,
        text: String,
        actions: Vec<String>,
    },
    /// The server is gone, and why if it said so.
    Stopped(String),
}

enum Msg {
    Ask(Ask),
    In(Inbound),
    Quit,
}

/// The document's name for the server: a file's address, or one of its own
/// for a document without a file.
pub fn uri_of(path: Option<&Path>, tab: u64) -> String {
    match path {
        Some(p) => path_to_uri(p),
        None => format!("untitled:Untitled-{tab}"),
    }
}

pub struct Client {
    tx: Sender<Msg>,
    rx: Receiver<Event>,
}

impl Client {
    /// Starts the server on a thread; `wake` is called for every event.
    pub fn start(launch: Launch, options: Options, wake: impl Fn() + Send + 'static) -> Client {
        let (tx, inbox) = channel();
        let (out, rx) = channel();
        let own = tx.clone();
        std::thread::spawn(move || {
            let emit = move |e| {
                let _ = out.send(e);
                wake();
            };
            emit(Event::State(State::Starting));
            if let Err(e) = serve(launch, options, own, &inbox, &emit) {
                emit(Event::Stopped(e));
            }
        });
        Client { tx, rx }
    }

    pub fn send(&self, ask: Ask) {
        let _ = self.tx.send(Msg::Ask(ask));
    }

    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
    }
}

/// Runs until the client is dropped (`Ok`) or the server ends.
fn serve(
    launch: Launch,
    options: Options,
    own: Sender<Msg>,
    inbox: &Receiver<Msg>,
    emit: &dyn Fn(Event),
) -> Result<(), String> {
    let (read, write, mut tree) = match launch {
        Launch::Streams(r, w) => (r, w, None),
        Launch::Program(program, install_dir) => {
            let needs = nex_fence::Needs {
                read: std::iter::once(install_dir.clone())
                    .chain(options.folders.iter().cloned())
                    .collect(),
                ..Default::default()
            };
            let mut cmd = nex_fence::command(
                nex_fence::Kind::Server,
                "copilot",
                "GitHub Copilot",
                &program,
                &needs,
            )?;
            cmd.arg("--stdio")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            install::hide_console(&mut cmd);
            let mut tree =
                Tree::spawn(&mut cmd).map_err(|e| format!("{}: {e}", program.display()))?;
            tree.watch(nex_helpers::Kind::LanguageServer, "GitHub Copilot", None);
            let child = tree.child();
            let (Some(out), Some(input), Some(err)) =
                (child.stdout.take(), child.stdin.take(), child.stderr.take())
            else {
                return Err("no pipes to the server".into());
            };
            let lines = own.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let _ = lines.send(Msg::In(Inbound::Stderr { conn: 0, line }));
                }
            });
            std::thread::spawn(move || update(&program, &install_dir));
            (Box::new(out) as _, Box::new(input) as _, Some(tree))
        }
    };
    let (in_tx, in_rx) = channel();
    std::thread::spawn(move || {
        for m in in_rx {
            if own.send(Msg::In(m)).is_err() {
                return;
            }
        }
    });
    let mut server = Server {
        conn: Connection::new(0, read, write, in_tx, None),
        emit,
        waiting: HashMap::new(),
        docs: Vec::new(),
        focus: String::new(),
        folders: options.folders,
        enterprise: options.enterprise,
        ready: false,
        code_out: false,
        early: Vec::new(),
        last_words: String::new(),
    };
    server.initialize(&options.version);
    let result = loop {
        match inbox.recv() {
            Ok(Msg::Ask(a)) => server.ask(a),
            Ok(Msg::In(Inbound::Closed { .. })) => {
                let ending = tree.as_ref().and_then(Tree::ending);
                break Err(ending.map_or(server.last_words.clone(), |e| e.to_string()));
            }
            Ok(Msg::In(m)) => server.receive(m),
            Ok(Msg::Quit) | Err(_) => break Ok(()),
        }
    };
    // the end of its input ends the server too, should it be quicker
    server.conn.close();
    if let Some(t) = &mut tree {
        for _ in 0..20 {
            if !matches!(t.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        t.kill();
    }
    result
}

/// What an answer on its way is to.
enum Waiting {
    Initialize,
    /// `checkStatus`, `signOut`, `finishDeviceFlow`: a status.
    Status,
    SignIn,
    Finish,
    Complete(u64),
    /// The next edit in this document.
    Edit(u64, String),
}

struct Open {
    uri: String,
    version: i32,
    text: String,
}

struct Server<'a> {
    conn: Connection,
    emit: &'a dyn Fn(Event),
    waiting: HashMap<i64, Waiting>,
    /// The last one used at the end.
    docs: Vec<Open>,
    focus: String,
    folders: Vec<PathBuf>,
    enterprise: String,
    ready: bool,
    /// The user has a code to enter: until then the server keeps saying
    /// that nobody is signed in.
    code_out: bool,
    /// Asked before the server was ready.
    early: Vec<Ask>,
    last_words: String,
}

fn folder_json(folder: &Path) -> Value {
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
    json!({
        "uri": path_to_uri(folder),
        "name": name.unwrap_or_else(|| folder.display().to_string()),
    })
}

impl Server<'_> {
    // (a server that is gone is noticed by the reader: writing may fail)
    fn request(&mut self, method: &str, params: Value, waiting: Waiting) {
        if let Ok(id) = self.conn.request(method, params) {
            self.waiting.insert(id, waiting);
        }
    }

    fn notify(&self, method: &str, params: Value) {
        let _ = self.conn.notify(method, params);
    }

    fn folders_json(&self) -> Vec<Value> {
        self.folders.iter().map(|f| folder_json(f)).collect()
    }

    fn initialize(&mut self, version: &str) {
        let params = json!({
            "processId": std::process::id(),
            "workspaceFolders": self.folders_json(),
            "capabilities": {
                "workspace": { "workspaceFolders": true, "configuration": true },
                "window": { "showDocument": { "support": true } },
            },
            "initializationOptions": {
                "editorInfo": { "name": "NotepadEX", "version": version },
                "editorPluginInfo": { "name": "NotepadEX Copilot", "version": version },
            },
        });
        self.request("initialize", params, Waiting::Initialize);
    }

    fn settings(&self) -> Value {
        let mut enterprise = json!({});
        if !self.enterprise.is_empty() {
            enterprise["uri"] = json!(self.enterprise);
        }
        json!({
            "telemetry": { "telemetryLevel": "off" },
            "github-enterprise": enterprise,
        })
    }

    fn configure(&self) {
        self.notify(
            "workspace/didChangeConfiguration",
            json!({ "settings": self.settings() }),
        );
    }

    fn check(&mut self) {
        self.request("checkStatus", json!({}), Waiting::Status);
    }

    fn ask(&mut self, ask: Ask) {
        if !self.ready {
            // of completions only the last one is still wanted
            if matches!(ask, Ask::Complete { .. }) {
                self.early.retain(|a| !matches!(a, Ask::Complete { .. }));
            }
            self.early.push(ask);
            return;
        }
        match ask {
            Ask::SignIn => self.request("signIn", json!({}), Waiting::SignIn),
            Ask::EnterCode => self.request(
                "workspace/executeCommand",
                json!({ "command": "github.copilot.finishDeviceFlow", "arguments": [] }),
                Waiting::Finish,
            ),
            Ask::SignOut => self.request("signOut", json!({}), Waiting::Status),
            Ask::Complete {
                id,
                doc,
                edit,
                invoked,
                open,
            } => self.complete(id, doc, edit, invoked, &open),
            Ask::Shown(item) if item.edit => {
                self.notify(
                    "textDocument/didShowInlineEdit",
                    json!({ "item": item.raw }),
                );
            }
            Ask::Shown(item) => {
                self.notify(
                    "textDocument/didShowCompletion",
                    json!({ "item": item.raw }),
                );
            }
            Ask::Partly(item, len) => self.notify(
                "textDocument/didPartiallyAcceptCompletion",
                json!({ "item": item.raw, "acceptedLength": len }),
            ),
            Ask::Accepted(item) => {
                let command = &item.raw["command"];
                if command["command"].is_string() {
                    let params = json!({
                        "command": command["command"],
                        "arguments": command["arguments"],
                    });
                    let _ = self.conn.request("workspace/executeCommand", params);
                }
            }
            Ask::Folders(new) => {
                let gone = self.folders.iter().filter(|f| !new.contains(f));
                let added = new.iter().filter(|f| !self.folders.contains(f));
                let event = json!({
                    "added": added.map(|f| folder_json(f)).collect::<Vec<_>>(),
                    "removed": gone.map(|f| folder_json(f)).collect::<Vec<_>>(),
                });
                self.notify(
                    "workspace/didChangeWorkspaceFolders",
                    json!({ "event": event }),
                );
                self.folders = new;
            }
            Ask::Enterprise(uri) => {
                self.enterprise = uri;
                self.configure();
                self.check();
            }
            Ask::Answer(id, action) => {
                let answer = action.map_or(Value::Null, |t| json!({ "title": t }));
                let _ = self.conn.respond(id, answer);
            }
        }
    }

    /// Brings the server's copy of the document up to date: its version.
    fn sync(&mut self, uri: &str, language_id: &str, text: String) -> i32 {
        if let Some(i) = self.docs.iter().position(|d| d.uri == uri) {
            let mut d = self.docs.remove(i);
            if d.text != text {
                d.version += 1;
                self.notify(
                    "textDocument/didChange",
                    json!({
                        "textDocument": { "uri": uri, "version": d.version },
                        "contentChanges": [incremental_change(&d.text, &text)],
                    }),
                );
                d.text = text;
            }
            let version = d.version;
            self.docs.push(d);
            return version;
        }
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": {
                "uri": uri, "languageId": language_id, "version": 0, "text": text,
            }}),
        );
        self.docs.push(Open {
            uri: uri.into(),
            version: 0,
            text,
        });
        0
    }

    fn complete(&mut self, id: u64, doc: Doc, edit: bool, invoked: bool, open: &[String]) {
        let (keep, mut gone): (Vec<Open>, Vec<Open>) = std::mem::take(&mut self.docs)
            .into_iter()
            .partition(|d| open.contains(&d.uri));
        self.docs = keep;
        let version = self.sync(&doc.uri, doc.language_id, doc.text.make());
        if self.docs.len() > OPEN_DOCS {
            gone.push(self.docs.remove(0));
        }
        for d in gone {
            self.notify(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": d.uri } }),
            );
        }
        if self.focus != doc.uri {
            self.notify(
                "textDocument/didFocus",
                json!({ "textDocument": { "uri": doc.uri } }),
            );
            self.focus.clone_from(&doc.uri);
        }
        if edit {
            let params = json!({
                "textDocument": { "uri": doc.uri, "version": version },
                "position": { "line": doc.at.line, "character": doc.at.character },
            });
            let to = Waiting::Edit(id, doc.uri);
            return self.request("textDocument/copilotInlineEdit", params, to);
        }
        let params = json!({
            "textDocument": { "uri": doc.uri, "version": version },
            "position": { "line": doc.at.line, "character": doc.at.character },
            "context": { "triggerKind": if invoked { 1 } else { 2 } },
            "formattingOptions": {
                "tabSize": doc.tab_size,
                "insertSpaces": doc.insert_spaces,
            },
        });
        self.request(
            "textDocument/inlineCompletion",
            params,
            Waiting::Complete(id),
        );
    }

    /// `{"status": "OK", "user": "octocat"}`.
    fn status(&mut self, v: &Value, message: &str) {
        let user = || v["user"].as_str().unwrap_or_default().to_string();
        let state = match v["status"].as_str() {
            Some("OK" | "MaybeOK" | "AlreadySignedIn") => State::SignedIn(user()),
            Some("NotAuthorized") => State::NoAccess(if message.is_empty() {
                format!("{} has no access to GitHub Copilot.", user())
            } else {
                message.to_string()
            }),
            Some("NotSignedIn") if !self.code_out => State::SignedOut,
            _ => return,
        };
        self.code_out = false;
        (self.emit)(Event::State(state));
    }

    fn receive(&mut self, m: Inbound) {
        match m {
            Inbound::Response { id, result, .. } => {
                if let Some(w) = self.waiting.remove(&id) {
                    self.answer(w, result);
                }
            }
            Inbound::Notification { method, params, .. } => match method.as_str() {
                "didChangeStatus/v2" => {
                    let statuses = params["statuses"].as_array();
                    for s in statuses.into_iter().flatten() {
                        if s["category"] == "auth" {
                            let message = s["message"].as_str().unwrap_or_default();
                            self.status(&s["result"], message);
                        }
                    }
                }
                "window/showMessage" => {
                    if let Some(t) = params["message"].as_str() {
                        (self.emit)(Event::Message(t.to_string()));
                    }
                }
                _ => {}
            },
            Inbound::Request {
                id, method, params, ..
            } => self.requested(id, &method, &params),
            Inbound::Stderr { line, .. } => {
                if !line.trim().is_empty() {
                    self.last_words = line;
                }
            }
            Inbound::Closed { .. } => {}
        }
    }

    fn requested(&mut self, id: Value, method: &str, params: &Value) {
        let answer = match method {
            "window/showDocument" => {
                let uri = params["uri"].as_str().unwrap_or_default();
                let web = uri.starts_with("https://");
                if web {
                    (self.emit)(Event::OpenUrl(uri.to_string()));
                }
                json!({ "success": web })
            }
            "window/showMessageRequest" => {
                let titles = params["actions"].as_array().into_iter().flatten();
                (self.emit)(Event::Question {
                    id,
                    text: params["message"].as_str().unwrap_or_default().to_string(),
                    actions: titles
                        .filter_map(|a| a["title"].as_str().map(str::to_string))
                        .collect(),
                });
                return;
            }
            "workspace/configuration" => {
                let settings = self.settings();
                let items = params["items"].as_array().into_iter().flatten();
                items
                    .map(|i| settings[i["section"].as_str().unwrap_or_default()].clone())
                    .collect()
            }
            "workspace/workspaceFolders" => self.folders_json().into(),
            "client/registerCapability"
            | "client/unregisterCapability"
            | "window/workDoneProgress/create" => Value::Null,
            _ => {
                let _ = self.conn.respond_error(id, -32601, "not supported");
                return;
            }
        };
        let _ = self.conn.respond(id, answer);
    }

    fn answer(&mut self, waiting: Waiting, result: Result<Value, String>) {
        match (waiting, result) {
            (Waiting::Initialize, Ok(_)) => {
                self.notify("initialized", json!({}));
                self.configure();
                self.ready = true;
                self.check();
                for a in std::mem::take(&mut self.early) {
                    self.ask(a);
                }
            }
            (Waiting::Status, Ok(v)) => self.status(&v, ""),
            // signed in now; whether the account has Copilot is asked for
            (Waiting::Finish, Ok(_)) => {
                self.code_out = false;
                self.check();
            }
            (Waiting::SignIn, Ok(v)) => match v["userCode"].as_str() {
                Some(code) => {
                    self.code_out = true;
                    let uri = v["verificationUri"].as_str().unwrap_or_default();
                    (self.emit)(Event::State(State::Code {
                        code: code.to_string(),
                        uri: uri.to_string(),
                    }));
                }
                None => self.status(&v, ""),
            },
            (Waiting::Finish, Err(e)) => {
                self.code_out = false;
                (self.emit)(Event::Failed(e));
                (self.emit)(Event::State(State::SignedOut));
            }
            (Waiting::Initialize | Waiting::Status | Waiting::SignIn, Err(e)) => {
                (self.emit)(Event::Failed(e));
            }
            (Waiting::Complete(id), Ok(v)) => {
                let items = v["items"].as_array().into_iter().flatten();
                let items = items.filter_map(Item::parse).collect();
                (self.emit)(Event::Completions(id, Ok(items)));
            }
            (Waiting::Edit(id, uri), Ok(v)) => {
                let edits = v["edits"].as_array().into_iter().flatten();
                let here = |e: &&Value| match e["textDocument"]["uri"].as_str() {
                    Some(u) => u == uri || path_from_uri(u).is_some_and(|p| path_to_uri(&p) == uri),
                    None => true,
                };
                let items = edits.filter(here).filter_map(Item::parse).collect();
                (self.emit)(Event::Completions(id, Ok(items)));
            }
            (Waiting::Complete(id) | Waiting::Edit(id, _), Err(e)) => {
                // overtaken by a newer request, or the document moved on
                let lower = e.to_lowercase();
                let overtaken = ["cancel", "version", "content modified"]
                    .iter()
                    .any(|w| lower.contains(w));
                if lower.contains("not authenticated") {
                    self.check();
                }
                let result = if overtaken { Ok(Vec::new()) } else { Err(e) };
                (self.emit)(Event::Completions(id, result));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, from: u32, to: u32) -> Item {
        Item::parse(&json!({
            "insertText": text,
            "range": {
                "start": { "line": 3, "character": from },
                "end": { "line": 3, "character": to },
            },
        }))
        .unwrap()
    }

    #[test]
    fn completions_become_text_at_the_caret() {
        let at = |i: Item, line: &str, caret| i.at_caret(3, line, caret);
        // the whole line comes back: what is there already is not put in again
        assert_eq!(
            at(item("    return a + b", 0, 4), "    ", 4),
            Some(("return a + b".into(), 0, 4))
        );
        // up to the end of the line, which stays
        assert_eq!(
            at(item("add(a, b)", 0, 5), "add()", 4),
            Some(("a, b".into(), 0, 4))
        );
        // the end of the line is in the middle of the completion
        assert_eq!(
            at(item("if (x) {\r\n}", 0, 5), "if ()", 4),
            Some(("x) {\n}".into(), 1, 4))
        );
        // 😀 is two units
        assert_eq!(
            at(item("😀 = 1", 0, 3), "😀 ", 2),
            Some(("= 1".into(), 0, 3))
        );
        // it changes the text before the caret, starts after it, is on
        // another line, or adds nothing
        assert_eq!(at(item("let y", 0, 5), "let x", 5), None);
        assert_eq!(at(item("x", 2, 2), "ab", 1), None);
        assert_eq!(item("x", 0, 0).at_caret(2, "", 0), None);
        assert_eq!(at(item("add()", 0, 5), "add()", 4), None);
    }

    #[test]
    fn the_newest_download_is_used() {
        let dir = std::env::temp_dir().join(format!("nex-copilot-{}", std::process::id()));
        let exe = format!("{PROGRAM}{}", std::env::consts::EXE_SUFFIX);
        for v in ["1.99.0", "1.583.0", "1.600.0.new"] {
            let d = dir.join(PROGRAM).join(v).join("package");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(&exe), "").unwrap();
        }
        // a download that never finished
        std::fs::create_dir_all(dir.join(PROGRAM).join("1.601.0")).unwrap();
        let versions: Vec<String> = installed(&dir).into_iter().map(|(v, _)| v).collect();
        assert_eq!(versions, ["1.583.0", "1.99.0"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn documents_without_a_file_have_names() {
        assert_eq!(uri_of(None, 7), "untitled:Untitled-7");
        assert!(uri_of(Some(Path::new("/a/b.rs")), 7).starts_with("file:///"));
    }
}
