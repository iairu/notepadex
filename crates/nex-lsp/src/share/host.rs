//! The side of the shared process: one thread for each server that runs
//! there, between it and the windows that use it.
//!
//! The server sees one editor. It is told the text of a document as one of
//! the windows has it. When all have the same text, which is so but for the
//! moments in which a file is changed in one of them and not yet saved, all
//! get what it says about it. When they differ, the server has the text of
//! the window somebody works in: that is told as a change whenever another
//! one types in the document or asks about it, and only the windows with
//! that very text hear of diagnostics and get their automatic questions
//! answered. An edit that was worked out from one text never reaches a
//! window that has another ([`Instance::conflict`]).

use super::text::changed;
use super::*;
use crate::manager::{incremental_change, section, sync_kind};
use crate::process::Tree;
use crate::rpc::{read_message, write_message};
use crate::uri::path_from_uri;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::BufReader;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{MutexGuard, Once};
use std::time::{Duration, Instant};

/// As in the manager: how long it may take to answer `shutdown`, then to
/// exit, and to exit when it did not answer.
const SHUTDOWN: Duration = Duration::from_secs(5);
const EXIT: Duration = Duration::from_secs(10);
const DEAF: Duration = Duration::from_secs(2);
/// The same when no window waits for it any more: NotepadEX was closed.
const ALONE: Duration = Duration::from_millis(2500);
/// How long the last lines of stderr may come after the end.
const LAST_LINES: Duration = Duration::from_millis(300);
/// The longest that what windows say waits for the projects to be loaded
/// anew.
const RELOAD: Duration = Duration::from_secs(5);
/// Windows that watch the same folder all tell of a changed file, within
/// this time.
const SAME_CHANGE: Duration = Duration::from_secs(5);
/// Errors of the protocol: the text is another one meanwhile; no such
/// method; not possible now; the request makes no sense.
const CONTENT_MODIFIED: i64 = -32801;
const REQUEST_FAILED: i64 = -32803;
const INVALID: i64 = -32600;

type Answer = Result<(u64, Receiver<()>), String>;

enum In {
    Join {
        join: Box<Join>,
        stream: TcpStream,
        /// The window's number, and what tells when all that was done for it
        /// has ended. Nothing is said when this server is about to end.
        answer: Sender<Answer>,
    },
    /// What a window sent, `None` when it hung up.
    Window(u64, Option<Value>),
    Server(Option<Value>),
    Stderr(String),
    Busy,
    Refused(nex_fence::Connection),
}

struct Running {
    number: u64,
    id: String,
    root: PathBuf,
    to: Sender<In>,
}

/// By [`Join::key`].
static RUNNING: Mutex<BTreeMap<String, Running>> = Mutex::new(BTreeMap::new());

fn running() -> MutexGuard<'static, BTreeMap<String, Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A number for each window and server.
fn number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Serves one window ([`nex_share::Service`]).
pub fn serve(mut stream: TcpStream, hello: Value) {
    static LISTEN: Once = Once::new();
    LISTEN.call_once(listen);
    let mut refuse = |why: &str| drop(nex_share::put(&mut stream, &why));
    let join: Join = match serde_json::from_value(hello) {
        Ok(j) => j,
        Err(e) => return refuse(&e.to_string()),
    };
    join.choices.clone().apply();
    // what a fence lets through depends on the variables of this process
    if nex_fence::is_fenced(nex_fence::Kind::Server, &join.id) && join.tools != tools() {
        return refuse(ELSEWHERE);
    }
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        let Ok(own) = stream.try_clone() else { return };
        let (answer, heard) = channel();
        let to = instance(&join);
        let _ = to.send(In::Join {
            join: Box::new(join.clone()),
            stream: own,
            answer,
        });
        match heard.recv() {
            Ok(Ok((window, released))) => {
                read_all(stream, |m| to.send(In::Window(window, m)).is_ok());
                drop(to);
                let _ = released.recv();
                return;
            }
            Ok(Err(why)) => return drop(nex_share::put(&mut stream, &why)),
            // it was about to end: the next one
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// The server for `join`: the one that runs, or a new one.
fn instance(join: &Join) -> Sender<In> {
    let mut all = running();
    if let Some(r) = all.get(&join.key) {
        return r.to.clone();
    }
    let (to, rx) = channel();
    let new = Running {
        number: number(),
        id: join.id.clone(),
        root: join.root.clone(),
        to: to.clone(),
    };
    let (n, own) = (new.number, to.clone());
    all.insert(join.key.clone(), new);
    // (out of threads: nobody answers, and the window tries again)
    let started = std::thread::Builder::new()
        .name(format!("server-{}", join.id))
        .spawn(move || Instance::run(n, own, rx));
    if started.is_err() {
        all.remove(&join.key);
    }
    to
}

/// What this process notices about its programs goes to their windows.
fn listen() {
    let tell = |is: &dyn Fn(&Running) -> bool, what: &dyn Fn() -> In| {
        for r in running().values().filter(|r| is(r)) {
            let _ = r.to.send(what());
        }
    };
    nex_helpers::on_notice(move || {
        for n in nex_helpers::notices() {
            if n.what == What::Busy {
                let of = |r: &Running| r.id == n.name && Some(&r.root) == n.folder.as_ref();
                tell(&of, &|| In::Busy);
            }
        }
    });
    nex_fence::on_refusal(move || {
        for c in nex_fence::refusals() {
            let of = |r: &Running| nex_fence::key(nex_fence::Kind::Server, &r.id) == c.key;
            tell(&of, &|| In::Refused(c.clone()));
        }
    });
}

/// Hands over each message, and `None` at the end.
fn read_all(from: impl io::Read, mut to: impl FnMut(Option<Value>) -> bool) {
    let mut from = BufReader::new(from);
    while let Ok(Some(m)) = read_message(&mut from) {
        if !to(Some(m)) {
            return;
        }
    }
    to(None);
}

/// Writes messages on a thread of its own, so that who reads slowly holds
/// up nobody else. `to` is closed after the last one.
struct Writer(Sender<Value>);

impl Writer {
    fn new(mut to: impl io::Write + Send + 'static, done: Option<Sender<()>>) -> Writer {
        let (tx, rx) = channel::<Value>();
        std::thread::spawn(move || {
            for m in rx {
                if write_message(&mut to, &m).is_err() {
                    break;
                }
            }
            drop(to);
            drop(done);
        });
        Writer(tx)
    }

    fn send(&self, m: Value) {
        let _ = self.0.send(m);
    }

    fn notify(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn respond(&self, id: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn refuse(&self, id: &Value, code: i64, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": id,
            "error": {"code": code, "message": message}}));
    }
}

struct Window {
    to: Writer,
    /// It has heard of what the server said before it came.
    ready: bool,
    /// It said `shutdown`.
    leaving: bool,
}

/// A document that is open in windows.
struct File {
    uri: String,
    /// As the server has it.
    text: Arc<str>,
    version: i64,
    /// The first version with the text of the window that has its say now.
    since: i64,
    /// As the windows have it; the very same `Arc` where it is the same.
    windows: BTreeMap<u64, Arc<str>>,
}

impl File {
    /// Whether what the server says is about the text of `window`.
    fn same(&self, window: u64) -> bool {
        self.windows
            .get(&window)
            .is_none_or(|t| Arc::ptr_eq(t, &self.text))
    }
}

/// What an answer of the server is for.
enum Asked {
    Initialize,
    Reload,
    For {
        window: u64,
        id: Value,
        method: String,
    },
}

enum Init {
    No,
    /// The windows that wait for it, with the ids of their requests.
    Asked(Vec<(u64, Value)>),
    Done(Value),
}

struct Instance {
    number: u64,
    key: String,
    server: Option<Writer>,
    tree: Tree,
    windows: BTreeMap<u64, Window>,
    /// The window somebody worked in last.
    active: u64,
    next: i64,
    asked: HashMap<i64, Asked>,
    /// Requests of the server that windows are to answer: who, and the id
    /// the server knows it by, unless it was answered already.
    asks: HashMap<i64, (u64, Option<Value>)>,
    init: Init,
    /// No window comes any more.
    closing: bool,
    files: HashMap<String, File>,
    // what a window that comes later is told
    registrations: Vec<Value>,
    progress: BTreeMap<String, Value>,
    status: Option<Value>,
    diagnostics: HashMap<String, Value>,
    /// Who told of a changed file, by URI and kind of change.
    changes: HashMap<(String, u64), (u64, Instant)>,
    merges: bool,
    settings: Option<Value>,
    /// The settings it was last told of, and those its projects were loaded
    /// with.
    told: Option<Value>,
    loaded: Option<Value>,
    /// It loads its projects anew: windows wait until then.
    reload: Option<Instant>,
    held: VecDeque<(u64, Value)>,
}

impl Drop for Instance {
    /// Also when its thread panics: the next window starts another one.
    fn drop(&mut self) {
        self.close();
    }
}

/// The same name for one file, however a server spells it.
fn file_key(uri: &str) -> String {
    path_from_uri(uri).map_or_else(|| uri.into(), |p| p.to_string_lossy().into_owned())
}

/// Requests that somebody waits for: the server gets the text of the window
/// that asks. The others are asked again and again by themselves, and would
/// have two windows take the document from each other for ever.
fn is_waited_for(method: &str) -> bool {
    !matches!(
        method.strip_prefix("textDocument/").unwrap_or(method),
        "semanticTokens/full"
            | "semanticTokens/full/delta"
            | "semanticTokens/range"
            | "inlayHint"
            | "codeLens"
            | "foldingRange"
            | "documentColor"
            | "documentLink"
            | "diagnostic"
            | "documentHighlight"
            | "documentSymbol"
            | "linkedEditingRange"
    )
}

/// What comes back changes files, also others than the one asked about.
fn makes_edits(method: &str) -> bool {
    matches!(
        method,
        "textDocument/rename"
            | "textDocument/codeAction"
            | "codeAction/resolve"
            | "workspace/willRenameFiles"
            | "workspace/executeCommand"
    )
}

fn merge(into: &mut Value, new: &Value) {
    match (into, new) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            for v in b {
                if !a.contains(v) {
                    a.push(v.clone());
                }
            }
        }
        (a, b) => *a = b.clone(),
    }
}

fn start(join: &Join, me: &Sender<In>) -> Result<(Tree, Writer), String> {
    let kind = nex_fence::Kind::Server;
    let mut cmd = nex_fence::command(kind, &join.id, &join.id, &join.program, &join.needs)?;
    for name in TOOLS {
        match join.tools.iter().find(|(k, _)| k == name) {
            Some((_, v)) => cmd.env(name, v),
            None => cmd.env_remove(name),
        };
    }
    cmd.args(&join.args)
        .envs(join.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&join.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::install::hide_console(&mut cmd);
    let mut tree = Tree::spawn(&mut cmd)
        .map_err(|e| format!("cannot start {}: {e}", join.program.display()))?;
    let kind = nex_helpers::Kind::LanguageServer;
    tree.watch(kind, &join.id, Some(&join.root));
    let child = tree.child();
    let (stdin, stdout, stderr) = (
        child.stdin.take().expect("piped"),
        child.stdout.take().expect("piped"),
        child.stderr.take().expect("piped"),
    );
    let to = me.clone();
    std::thread::spawn(move || read_all(stdout, |m| to.send(In::Server(m)).is_ok()));
    let to = me.clone();
    std::thread::spawn(move || {
        let lines = io::BufRead::lines(BufReader::new(stderr));
        for line in lines.map_while(Result::ok) {
            if to.send(In::Stderr(line)).is_err() {
                return;
            }
        }
    });
    Ok((tree, Writer::new(io::BufWriter::new(stdin), None)))
}

impl Instance {
    fn run(number: u64, me: Sender<In>, rx: Receiver<In>) {
        // (it was made for somebody who joins)
        let Ok(In::Join {
            join,
            stream,
            answer,
        }) = rx.recv()
        else {
            return;
        };
        let forget = || {
            let mut all = running();
            if all.get(&join.key).is_some_and(|r| r.number == number) {
                all.remove(&join.key);
            }
        };
        let (tree, server) = match start(&join, &me) {
            Ok(s) => s,
            Err(why) => {
                forget();
                let _ = answer.send(Err(why));
                return;
            }
        };
        drop(me);
        let mut this = Instance {
            number,
            key: join.key.clone(),
            server: Some(server),
            tree,
            windows: BTreeMap::new(),
            active: 0,
            next: 0,
            asked: HashMap::new(),
            asks: HashMap::new(),
            init: Init::No,
            closing: false,
            files: HashMap::new(),
            registrations: Vec::new(),
            progress: BTreeMap::new(),
            status: None,
            diagnostics: HashMap::new(),
            changes: HashMap::new(),
            merges: join.merges,
            settings: None,
            told: None,
            loaded: join.settings.clone(),
            reload: None,
            held: VecDeque::new(),
        };
        this.join(*join, stream, answer);
        loop {
            let m = match this.reload {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
            };
            match m {
                Ok(In::Join { .. }) if this.closing => {}
                Ok(In::Join {
                    join,
                    stream,
                    answer,
                }) => this.join(*join, stream, answer),
                Ok(In::Window(w, m)) => {
                    let Some(m) = m.filter(|m| m["method"] != "exit") else {
                        // (it did not say `shutdown` when it crashed)
                        if this.is_last(w) {
                            return this.finish(&rx, None);
                        }
                        this.tell(w, EXITED, json!(Exited::Left));
                        this.leave(w);
                        continue;
                    };
                    if m["method"] == "shutdown" {
                        if this.is_last(w) {
                            return this.finish(&rx, Some((w, m["id"].clone())));
                        }
                        if let Some(o) = this.windows.get_mut(&w) {
                            o.leaving = true;
                            o.to.respond(&m["id"], Value::Null);
                        }
                        continue;
                    }
                    this.window(w, m);
                }
                Ok(In::Server(Some(m))) => this.server(m),
                Ok(In::Server(None)) => return this.ended(&rx),
                Ok(In::Stderr(line)) => this.all(STDERR, json!({ "line": line })),
                Ok(In::Busy) => this.tell(this.someone(), BUSY, json!({})),
                Ok(In::Refused(c)) => this.tell(this.someone(), REFUSED, json!(c)),
                Err(RecvTimeoutError::Timeout) => this.release(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    // ---- windows that come and go --------------------------------------

    fn join(&mut self, join: Join, stream: TcpStream, answer: Sender<Answer>) {
        let w = number();
        let (done, released) = channel();
        let mut to = Socket::buffered(stream);
        // (before anything else is written)
        if nex_share::put(&mut to, &Value::Null).is_err() {
            return;
        }
        let window = Window {
            to: Writer::new(to, Some(done)),
            ready: false,
            leaving: false,
        };
        self.windows.insert(w, window);
        if self.active == 0 {
            self.active = w;
        }
        if answer.send(Ok((w, released))).is_err() {
            self.windows.remove(&w);
            return;
        }
        if let Some(s) = &join.settings {
            self.take_settings(s);
            if matches!(self.init, Init::Done(_)) {
                self.tell_settings();
            }
        }
    }

    /// Whether the server ends with `window`.
    fn is_last(&self, window: u64) -> bool {
        let known = self.windows.get(&window).is_some_and(|w| !w.leaving);
        known && !(self.windows.iter()).any(|(n, w)| *n != window && !w.leaving)
    }

    /// No window comes any more.
    fn close(&mut self) {
        self.closing = true;
        let mut all = running();
        if all.get(&self.key).is_some_and(|r| r.number == self.number) {
            all.remove(&self.key);
        }
    }

    fn leave(&mut self, w: u64) {
        if self.windows.remove(&w).is_none() {
            return;
        }
        self.held.retain(|(of, _)| *of != w);
        self.changes.retain(|_, (of, _)| *of != w);
        let of = |a: &Asked| matches!(a, Asked::For { window, .. } if *window == w);
        let given_up: Vec<i64> = (self.asked.iter().filter(|(_, a)| of(a)))
            .map(|(id, _)| *id)
            .collect();
        for id in given_up {
            self.asked.remove(&id);
            self.notify("$/cancelRequest", json!({ "id": id }));
        }
        let asks: Vec<i64> = (self.asks.iter().filter(|(_, (of, _))| *of == w))
            .map(|(id, _)| *id)
            .collect();
        for id in asks {
            if let Some((_, Some(id))) = self.asks.remove(&id) {
                self.answer(&id, Value::Null);
            }
        }
        let open: Vec<String> = (self.files.iter())
            .filter(|(_, f)| f.windows.contains_key(&w))
            .map(|(k, _)| k.clone())
            .collect();
        for key in open {
            self.close_file(w, &key);
        }
        self.active = self.someone();
    }

    /// The window that hears what one is to hear.
    fn someone(&self) -> u64 {
        let fits = |ready: bool| {
            (self.windows.iter())
                .filter(|(_, w)| !w.leaving && w.ready == ready)
                .map(|(n, _)| *n)
                .max_by_key(|n| *n == self.active)
        };
        fits(true).or_else(|| fits(false)).unwrap_or(0)
    }

    fn tell(&self, w: u64, method: &str, params: Value) {
        if let Some(w) = self.windows.get(&w) {
            w.to.notify(method, params);
        }
    }

    /// Tells all windows, also those that have not asked for anything yet:
    /// for messages of our own.
    fn all(&self, method: &str, params: Value) {
        for w in self.windows.values() {
            w.to.notify(method, params.clone());
        }
    }

    fn ready(&self) -> impl Iterator<Item = (u64, &Window)> {
        self.windows
            .iter()
            .filter(|(_, w)| w.ready && !w.leaving)
            .map(|(n, w)| (*n, w))
    }

    // ---- to the server -------------------------------------------------

    fn send(&self, m: Value) {
        if let Some(s) = &self.server {
            s.send(m);
        }
    }

    fn notify(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn answer(&self, id: &Value, result: Value) {
        if let Some(s) = &self.server {
            s.respond(id, result);
        }
    }

    /// Sends a request under a number of our own.
    fn ask(&mut self, mut m: Value, of: Asked) -> i64 {
        self.next += 1;
        m["id"] = json!(self.next);
        self.asked.insert(self.next, of);
        self.send(m);
        self.next
    }

    // ---- what a window says --------------------------------------------

    fn window(&mut self, w: u64, mut m: Value) {
        if !self.windows.contains_key(&w) {
            return;
        }
        let Some(method) = m["method"].as_str().map(str::to_owned) else {
            // an answer to a request of the server
            let id = m["id"].as_i64().unwrap_or(-1);
            if let Some((_, Some(id))) = self.asks.remove(&id) {
                m["id"] = id;
                self.send(m);
            }
            return;
        };
        let at_once = method.starts_with(OWN)
            || matches!(
                method.as_str(),
                "initialize" | "initialized" | "workspace/didChangeConfiguration"
            );
        if self.reload.is_some() && !at_once {
            self.held.push_back((w, m));
            return;
        }
        let id = m.get("id").cloned().filter(|i| !i.is_null());
        match (method.as_str(), id) {
            ("initialize", Some(id)) => self.initialize(w, id, m),
            (_, Some(id)) => self.request(w, id, &method, m),
            ("initialized", _) => self.initialized(w, m),
            ("workspace/didChangeConfiguration", _) => {
                self.take_settings(&m["params"]["settings"]);
                self.tell_settings();
            }
            ("workspace/didChangeWatchedFiles", _) => self.files_changed(w, m),
            ("$/cancelRequest", _) => {
                let wanted = &m["params"]["id"];
                let of = |a: &Asked| matches!(a, Asked::For { window, id, .. } if *window == w && id == wanted);
                if let Some((id, _)) = self.asked.iter().find(|(_, a)| of(a)) {
                    self.notify("$/cancelRequest", json!({ "id": id }));
                }
            }
            ("textDocument/didOpen", _) => self.did_open(w, m),
            ("textDocument/didChange", _) => self.did_change(w, m),
            ("textDocument/didSave", _) => {
                self.active = w;
                let key = file_key(uri_of(&m));
                if self.take_over(w, &key) {
                    self.tell(w, REFRESH, json!({}));
                }
                self.send(m);
            }
            ("textDocument/didClose", _) => {
                let key = file_key(uri_of(&m));
                self.close_file(w, &key);
            }
            (RESTART, _) => {
                self.close();
                let ended = Ended {
                    restart: true,
                    ..Ended::default()
                };
                let others: Vec<u64> = self.windows.keys().copied().filter(|n| *n != w).collect();
                for o in others {
                    self.tell(o, ENDED, json!(ended));
                    self.windows.remove(&o);
                }
            }
            (END, _) => self.tree.stop(m["params"]["restart"] == true),
            (LOOK, _) => {
                if let Some(u) = self.tree.usage() {
                    let u = json!({"memory": u.memory, "cores": u.cores, "processes": u.processes});
                    self.tell(w, USAGE, u);
                }
            }
            (CHOICES, _) => {
                if let Ok(c) = serde_json::from_value::<Choices>(m["params"].take()) {
                    c.apply();
                }
            }
            _ => self.send(m),
        }
    }

    fn initialize(&mut self, w: u64, id: Value, mut m: Value) {
        match &mut self.init {
            Init::Done(result) => {
                let result = result.clone();
                if let Some(w) = self.windows.get(&w) {
                    w.to.respond(&id, result);
                }
            }
            Init::Asked(waiting) => waiting.push((w, id)),
            Init::No => {
                self.init = Init::Asked(vec![(w, id)]);
                // it ends when this one does, and not with a window
                let pid = &mut m["params"]["processId"];
                if !pid.is_null() {
                    *pid = json!(std::process::id());
                }
                if let Some(w) = self.windows.get_mut(&w) {
                    w.ready = true;
                }
                self.ask(m, Asked::Initialize);
            }
        }
    }

    fn initialized(&mut self, w: u64, m: Value) {
        let first = self.windows.get(&w).is_some_and(|w| w.ready);
        // (the one that started it may be gone)
        if first || self.told.is_none() && self.ready().next().is_none() {
            self.send(m);
        }
        if let Some(w) = self.windows.get_mut(&w) {
            w.ready = true;
        }
        if first {
            return;
        }
        if !self.registrations.is_empty() {
            let params = json!({ "registrations": self.registrations });
            self.forward(w, "client/registerCapability", params, None);
        }
        for v in self.progress.values() {
            self.tell(w, "$/progress", v.clone());
        }
        if let Some(s) = &self.status {
            self.tell(w, "experimental/serverStatus", s.clone());
        }
        for (key, d) in &self.diagnostics {
            if self.files.get(key).is_none_or(|f| f.same(w)) {
                self.tell(w, "textDocument/publishDiagnostics", d.clone());
            }
        }
    }

    fn request(&mut self, w: u64, id: Value, method: &str, m: Value) {
        let waited = is_waited_for(method);
        if waited {
            self.active = w;
        }
        let key = m["params"]["textDocument"]["uri"].as_str().map(file_key);
        if let Some(key) = key {
            if waited {
                if self.take_over(w, &key) {
                    self.tell(w, REFRESH, json!({}));
                }
            } else if self.files.get(&key).is_some_and(|f| !f.same(w)) {
                if let Some(w) = self.windows.get(&w) {
                    let why = "another window has other text";
                    w.to.refuse(&id, CONTENT_MODIFIED, why);
                }
                return;
            }
        }
        if makes_edits(method) {
            // the other documents of the window count as they are there too
            let others: Vec<String> = (self.files.iter())
                .filter(|(_, f)| !f.same(w))
                .map(|(k, _)| k.clone())
                .collect();
            for key in others {
                self.take_over(w, &key);
            }
        }
        let method = method.to_owned();
        let window = w;
        self.ask(m, Asked::For { window, id, method });
    }

    fn files_changed(&mut self, w: u64, mut m: Value) {
        let now = Instant::now();
        self.changes
            .retain(|_, (_, t)| now.duration_since(*t) < SAME_CHANGE);
        let Some(list) = m["params"]["changes"].as_array_mut() else {
            return;
        };
        list.retain(|c| {
            let uri = c["uri"].as_str().unwrap_or_default();
            let what = (file_key(uri), c["type"].as_u64().unwrap_or(0));
            if self.changes.get(&what).is_some_and(|(of, _)| *of != w) {
                return false;
            }
            self.changes.insert(what, (w, now));
            true
        });
        if !list.is_empty() {
            self.send(m);
        }
    }

    // ---- settings ------------------------------------------------------

    fn take_settings(&mut self, new: &Value) {
        match &mut self.settings {
            Some(s) if self.merges => merge(s, new),
            s => *s = Some(new.clone()),
        }
    }

    fn tell_settings(&mut self) {
        if self.told == self.settings {
            return;
        }
        self.told = self.settings.clone();
        self.notify(
            "workspace/didChangeConfiguration",
            json!({ "settings": self.settings }),
        );
        // rust-analyzer goes on with the old list of folders otherwise, and
        // would ignore documents in the new ones
        if self.merges && self.loaded != self.settings {
            self.loaded = self.settings.clone();
            self.reload = Some(Instant::now() + RELOAD);
        }
    }

    /// Goes on with what waited for the projects to be loaded.
    fn release(&mut self) {
        self.reload = None;
        while self.reload.is_none() {
            let Some((w, m)) = self.held.pop_front() else {
                return;
            };
            self.window(w, m);
        }
    }

    // ---- documents -----------------------------------------------------

    fn sync(&self) -> u64 {
        match &self.init {
            Init::Done(r) => sync_kind(&r["capabilities"]),
            _ => 0,
        }
    }

    /// Gives the server the text of `w`; true when it had another.
    fn take_over(&mut self, w: u64, key: &str) -> bool {
        let sync = self.sync();
        let Some(f) = self.files.get_mut(key).filter(|f| !f.same(w)) else {
            return false;
        };
        let text = f.windows[&w].clone();
        let change = match sync {
            2 => incremental_change(&f.text, &text),
            _ => json!({ "text": &*text }),
        };
        f.since = f.version + 1;
        self.change(key, text, json!([change]));
        true
    }

    /// The server's text becomes `text`.
    fn change(&mut self, key: &str, text: Arc<str>, changes: Value) {
        let sync = self.sync();
        let Some(f) = self.files.get_mut(key) else {
            return;
        };
        f.version += 1;
        // who had this one already
        for t in f.windows.values_mut().filter(|t| **t == text) {
            *t = text.clone();
        }
        f.text = text;
        let params = json!({
            "textDocument": {"uri": f.uri, "version": f.version},
            "contentChanges": changes,
        });
        if sync != 0 {
            self.notify("textDocument/didChange", params);
        }
    }

    fn did_open(&mut self, w: u64, mut m: Value) {
        self.active = w;
        let doc = &mut m["params"]["textDocument"];
        let uri = doc["uri"].as_str().unwrap_or_default().to_owned();
        let text: Arc<str> = doc["text"].as_str().unwrap_or_default().into();
        let key = file_key(&uri);
        if let Some(f) = self.files.get_mut(&key) {
            let same = f.text == text;
            let text = if same { f.text.clone() } else { text };
            f.windows.insert(w, text);
            if same {
                self.say_again(w, &key);
            } else {
                self.take_over(w, &key);
            }
            return;
        }
        doc["version"] = json!(1);
        let file = File {
            uri,
            text: text.clone(),
            version: 1,
            since: 1,
            windows: BTreeMap::from([(w, text)]),
        };
        self.files.insert(key, file);
        self.send(m);
    }

    fn did_change(&mut self, w: u64, m: Value) {
        self.active = w;
        let key = file_key(uri_of(&m));
        let Some(f) = self.files.get_mut(&key) else {
            return;
        };
        let changes = &m["params"]["contentChanges"];
        let had_say = f.same(w);
        let Some(own) = f.windows.get_mut(&w) else {
            return;
        };
        let text: Arc<str> = changed(own, changes).into();
        if text == f.text {
            *own = f.text.clone();
            if !had_say {
                self.say_again(w, &key);
            }
            return;
        }
        *own = text.clone();
        if had_say {
            self.change(&key, text, changes.clone());
        } else {
            self.take_over(w, &key);
        }
    }

    /// The text of `w` has become the server's without the server hearing of
    /// anything, so it says nothing new.
    fn say_again(&self, w: u64, key: &str) {
        let Some(f) = self.files.get(key) else { return };
        let none = || json!({"uri": f.uri, "diagnostics": []});
        let d = self.diagnostics.get(key).cloned().unwrap_or_else(none);
        self.tell(w, "textDocument/publishDiagnostics", d);
        self.tell(w, REFRESH, json!({}));
    }

    fn close_file(&mut self, w: u64, key: &str) {
        let Some(f) = self.files.get_mut(key) else {
            return;
        };
        f.windows.remove(&w);
        if f.windows.is_empty() {
            let params = json!({"textDocument": {"uri": f.uri}});
            self.files.remove(key);
            self.notify("textDocument/didClose", params);
        } else if !f.windows.keys().any(|w| f.same(*w)) {
            // nobody has what the server has: the text goes on being that of
            // a window
            let Some(next) = f.windows.keys().next().copied() else {
                return;
            };
            self.take_over(next, key);
            self.tell(next, REFRESH, json!({}));
        }
    }

    /// A file that `edit` is for and of which `w` has another text than the
    /// server: applied there, the edit would hit the wrong places.
    fn conflict(&self, w: u64, edit: &Value) -> Option<String> {
        let by_name = edit["changes"].as_object().into_iter().flatten();
        let by_name = by_name.map(|(uri, _)| uri.as_str());
        let listed = edit["documentChanges"].as_array().into_iter().flatten();
        let listed = listed.filter_map(|c| c["textDocument"]["uri"].as_str());
        let differs = |uri: &str| {
            let f = self.files.get(&file_key(uri))?;
            let path = path_from_uri(uri)?;
            let differs = match f.windows.get(&w) {
                Some(t) => !Arc::ptr_eq(t, &f.text),
                // it is changed on the disk then
                None => std::fs::read(&path).is_ok_and(|b| nex_core::decode(&b).0 != *f.text),
            };
            let name = path.file_name()?.to_string_lossy().into_owned();
            differs.then_some(name)
        };
        let seen: HashSet<&str> = by_name.chain(listed).collect();
        seen.into_iter().find_map(differs)
    }

    // ---- what the server says ------------------------------------------

    /// Hands a request to `w`; `id` is the one the server waits with.
    fn forward(&mut self, w: u64, method: &str, params: Value, id: Option<Value>) {
        self.next += 1;
        self.asks.insert(self.next, (w, id));
        if let Some(w) = self.windows.get(&w) {
            w.to.send(json!({"jsonrpc": "2.0", "id": self.next,
                "method": method, "params": params}));
        }
    }

    fn server(&mut self, mut m: Value) {
        let id = m.get("id").cloned().filter(|i| !i.is_null());
        let Some(method) = m["method"].as_str().map(str::to_owned) else {
            let id = id.and_then(|i| i.as_i64()).unwrap_or(-1);
            if let Some(of) = self.asked.remove(&id) {
                self.answered(of, m);
            }
            return;
        };
        let params = m["params"].take();
        match id {
            Some(id) => self.server_asks(id, &method, params),
            None => self.server_tells(&method, params),
        }
    }

    fn answered(&mut self, of: Asked, mut m: Value) {
        let (window, id, method) = match of {
            Asked::Reload => return self.release(),
            Asked::Initialize => {
                let Init::Asked(waiting) = std::mem::replace(&mut self.init, Init::No) else {
                    return;
                };
                if m.get("error").is_none_or(Value::is_null) {
                    self.init = Init::Done(m["result"].clone());
                } else {
                    self.close();
                }
                for (w, id) in waiting {
                    if let Some(w) = self.windows.get(&w) {
                        m["id"] = id;
                        w.to.send(m.clone());
                    }
                }
                return;
            }
            Asked::For { window, id, method } => (window, id, method),
        };
        let Some(w) = self.windows.get(&window) else {
            return;
        };
        m["id"] = id;
        let bad = match method.as_str() {
            "textDocument/rename" | "workspace/willRenameFiles" => {
                self.conflict(window, &m["result"])
            }
            "codeAction/resolve" => self.conflict(window, &m["result"]["edit"]),
            "textDocument/codeAction" => {
                if let Some(list) = m["result"].as_array_mut() {
                    list.retain(|a| self.conflict(window, &a["edit"]).is_none());
                }
                None
            }
            _ => None,
        };
        match bad {
            Some(name) => w.to.refuse(&m["id"], REQUEST_FAILED, &unsaved(&name)),
            None => w.to.send(m),
        }
    }

    fn server_asks(&mut self, id: Value, method: &str, params: Value) {
        match method {
            "workspace/configuration" => {
                let none = json!({});
                let settings = self.settings.as_ref().or(self.loaded.as_ref());
                let settings = settings.unwrap_or(&none);
                let items = params["items"].as_array().into_iter().flatten();
                let of = |i: &Value| section(settings, i["section"].as_str().unwrap_or(""));
                let all: Vec<Value> = items.map(of).collect();
                self.answer(&id, Value::Array(all));
                let waits = self.asked.values().any(|a| matches!(a, Asked::Reload));
                if self.reload.is_some() && !waits {
                    // it answers at once, with nothing
                    let m = json!({"jsonrpc": "2.0", "method": "rust-analyzer/reloadWorkspace"});
                    self.ask(m, Asked::Reload);
                }
            }
            "client/registerCapability" | "client/unregisterCapability" => {
                let new = params["registrations"].as_array().into_iter().flatten();
                self.registrations.extend(new.cloned());
                for old in params["unregisterations"].as_array().into_iter().flatten() {
                    self.registrations.retain(|r| r["id"] != old["id"]);
                }
                self.answer(&id, Value::Null);
                self.ask_all(method, params);
            }
            "workspace/semanticTokens/refresh"
            | "workspace/inlayHint/refresh"
            | "workspace/codeLens/refresh"
            | "workspace/foldingRange/refresh"
            | "workspace/diagnostic/refresh" => {
                self.answer(&id, Value::Null);
                self.ask_all(method, params);
            }
            "window/workDoneProgress/create" => self.answer(&id, Value::Null),
            "workspace/applyEdit" => {
                let runs = self.asked.values().find_map(|a| match a {
                    Asked::For { window, method, .. } if method == "workspace/executeCommand" => {
                        Some(*window)
                    }
                    _ => None,
                });
                let w = runs.unwrap_or_else(|| self.someone());
                if let Some(name) = self.conflict(w, &params["edit"]) {
                    let why = unsaved(&name);
                    let result = json!({"applied": false, "failureReason": why});
                    self.answer(&id, result);
                    let say = json!({"type": 2, "message": why});
                    return self.tell(w, "window/showMessage", say);
                }
                self.forward(w, method, params, Some(id));
            }
            _ => self.forward(self.someone(), method, params, Some(id)),
        }
    }

    /// Asks all windows what was answered already.
    fn ask_all(&mut self, method: &str, params: Value) {
        let all: Vec<u64> = self.ready().map(|(n, _)| n).collect();
        for w in all {
            self.forward(w, method, params.clone(), None);
        }
    }

    fn server_tells(&mut self, method: &str, mut params: Value) {
        match method {
            "textDocument/publishDiagnostics" => {
                let key = file_key(params["uri"].as_str().unwrap_or_default());
                let version = params["version"].as_i64();
                let file = self.files.get(&key);
                // about the text of a window that has no say any more
                if file.is_some_and(|f| version.is_some_and(|v| v < f.since)) {
                    return;
                }
                // (the number is ours)
                if let Some(p) = params.as_object_mut() {
                    p.remove("version");
                }
                for (n, w) in self.ready() {
                    if file.is_none_or(|f| f.same(n)) {
                        w.to.notify(method, params.clone());
                    }
                }
                if params["diagnostics"].as_array().is_none_or(Vec::is_empty) {
                    self.diagnostics.remove(&key);
                } else {
                    self.diagnostics.insert(key, params);
                }
            }
            "$/progress" => {
                let token = params["token"].to_string();
                match params["value"]["kind"].as_str() {
                    Some("begin") => drop(self.progress.insert(token, params.clone())),
                    Some("end") => drop(self.progress.remove(&token)),
                    _ => {}
                }
                self.tell_ready(method, &params);
            }
            "experimental/serverStatus" => {
                self.tell_ready(method, &params);
                self.status = Some(params);
            }
            "window/logMessage" | "telemetry/event" | "$/logTrace" | "$/cancelRequest" => {}
            _ => self.tell(self.someone(), method, params),
        }
    }

    fn tell_ready(&self, method: &str, params: &Value) {
        for (_, w) in self.ready() {
            w.to.notify(method, params.clone());
        }
    }

    // ---- the end -------------------------------------------------------

    /// It ended by itself, or for what it used.
    fn ended(mut self, rx: &Receiver<In>) {
        self.close();
        let end = Instant::now() + LAST_LINES;
        loop {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(In::Stderr(line)) => self.all(STDERR, json!({ "line": line })),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let someone = self.someone();
        for (n, w) in &self.windows {
            let ended = Ended {
                restart: false,
                ending: self.tree.ending(),
                tell: *n == someone,
            };
            w.to.notify(ENDED, json!(ended));
        }
    }

    /// Ends the server for its last window, which said `shutdown` with that
    /// id, or for none: that one hung up.
    fn finish(mut self, rx: &Receiver<In>, window: Option<(u64, Value)>) {
        self.close();
        let last = window.as_ref().map(|(w, _)| *w);
        for (n, w) in std::mem::take(&mut self.windows) {
            if Some(n) == last {
                self.windows.insert(n, w);
            } else {
                w.to.notify(EXITED, json!(Exited::Left));
            }
        }
        // servers save their caches before they answer; one that is only
        // starting has nothing to save
        let runs = matches!(self.init, Init::Done(_));
        let m = json!({"jsonrpc": "2.0", "method": "shutdown"});
        let asked = self.ask(m, Asked::Reload);
        // when the window does not wait any more
        let mut alone = last.is_none().then(|| Instant::now() + ALONE);
        let mut clean = false;
        let mut status = None;
        if runs {
            let end = Instant::now() + SHUTDOWN;
            while !clean && Instant::now() < alone.map_or(end, |a| a.min(end)) {
                match rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(In::Server(Some(m))) => clean = self.ending(&m, Some(asked)),
                    Ok(In::Window(w, m)) if Some(w) == last => match m {
                        Some(m) if m["method"] == "exit" => break,
                        Some(_) => {}
                        None => alone = Some(Instant::now() + ALONE),
                    },
                    Ok(_) => {}
                    Err(_) => {
                        status = self.tree.try_wait().ok().flatten();
                        // (neocmakelsp leaves on `shutdown` without an answer)
                        if let Some(s) = status {
                            clean = s.success();
                            break;
                        }
                    }
                }
            }
        }
        if let (true, Some((w, id))) = (clean, &window) {
            if let Some(w) = self.windows.get(w) {
                w.to.respond(id, Value::Null);
            }
        }
        self.send(json!({"jsonrpc": "2.0", "method": "exit"}));
        // many servers also take the end of their input as the end
        self.server = None;
        let end = Instant::now() + if clean { EXIT } else { DEAF };
        while status.is_none() && Instant::now() < alone.map_or(end, |a| a.min(end)) {
            match rx.recv_timeout(Duration::from_millis(5)) {
                Ok(In::Window(w, None)) if Some(w) == last => {
                    alone = Some(Instant::now() + Duration::from_secs(1));
                }
                Ok(_) => {}
                Err(_) => status = self.tree.try_wait().ok().flatten(),
            }
        }
        // whatever it started goes with it
        self.tree.kill();
        let exited = match status {
            Some(s) if clean => Exited::Clean(s.code()),
            Some(_) => Exited::Unanswered,
            None => Exited::Killed,
        };
        self.all(EXITED, json!(exited));
    }

    /// What the server says while it ends: whether that is the answer to
    /// `shutdown`. Some ask something first and wait for a reply.
    fn ending(&self, m: &Value, shutdown: Option<i64>) -> bool {
        let id = &m["id"];
        if m.get("method").is_none() {
            return id.as_i64() == shutdown;
        }
        if let (false, Some(s)) = (id.is_null(), &self.server) {
            s.refuse(id, INVALID, "shutting down");
        }
        false
    }
}

fn uri_of(m: &Value) -> &str {
    let doc = &m["params"]["textDocument"];
    doc["uri"].as_str().unwrap_or_default()
}

fn unsaved(name: &str) -> String {
    format!("{name} has unsaved changes in another window. Save it there first")
}
