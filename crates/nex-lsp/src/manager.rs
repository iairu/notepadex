//! The worker thread that owns the language servers.

use crate::config::{Config, Launch, MayInstall, Resolved};
use crate::features::{self, Answer, Legend, Query, Triggers, WorkspaceEdit};
#[cfg(not(target_arch = "wasm32"))]
use crate::process::Tree;
use crate::rpc::{Connection, Inbound};
use crate::scope::{self, Folders, RustLoad, RustProject, Scope};
use crate::servers::{self, Install};
#[cfg(not(target_arch = "wasm32"))]
use crate::share;
use crate::toolchain::{self, Lang};
use crate::uri::{path_from_uri, path_to_uri};
use nex_core::Language;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::Stdio;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

/// How long a server may take to answer `initialize`. Eclipse JDT LS and
/// the servers that load a project first take tens of seconds.
const START_TIMEOUT: Duration = Duration::from_secs(180);
/// How long it may take to answer `shutdown`, and then to exit.
#[cfg(not(target_arch = "wasm32"))]
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(not(target_arch = "wasm32"))]
const EXIT_TIMEOUT: Duration = Duration::from_secs(10);
/// ... and for a server that did not answer `shutdown` either.
#[cfg(not(target_arch = "wasm32"))]
const DEAF_EXIT_TIMEOUT: Duration = Duration::from_secs(2);
/// The same for all servers together when NotepadEX closes.
#[cfg(not(target_arch = "wasm32"))]
const QUIT_TIMEOUT: Duration = Duration::from_millis(2500);
/// A server that crashes this often within [`CRASH_WINDOW`] stays down.
const MAX_CRASHES: usize = 4;
const CRASH_WINDOW: Duration = Duration::from_secs(180);
/// One that was stopped for the memory it used starts again, unless that
/// happened before within this time.
#[cfg(not(target_arch = "wasm32"))]
const CUT_OFF_WINDOW: Duration = Duration::from_secs(3600);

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
    /// The rule or error number ("E0308", "no-unused-vars").
    pub code: Option<String>,
    /// Code that does nothing (an unused import), shown faded.
    pub unnecessary: bool,
    /// Something deprecated is used, shown struck out.
    pub deprecated: bool,
    /// Other places that explain it, with what they say.
    pub related: Vec<(Location, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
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
    /// The snippet that `insert_text` was, if it was one
    /// ([`nex_core::snippet`]).
    pub snippet: Option<String>,
    /// The range to replace, when the server gave one.
    pub range: Option<Range>,
    pub filter_text: String,
    pub sort_text: String,
    /// The item's documentation, as plain text.
    pub documentation: Option<String>,
    pub deprecated: bool,
    /// Edits elsewhere in the document that go with it (an import).
    pub additional_edits: Vec<TextEdit>,
    /// The server has more to say about it ([`Query::ResolveCompletion`]).
    pub resolvable: bool,
    /// Runs on the server after the item went in.
    pub command: Option<features::LspCommand>,
    pub server: u64,
    /// The item as the server sent it, to resolve it.
    pub raw: Value,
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
    /// It was stopped as nobody used it, and starts when somebody looks at
    /// the document ([`Command::InUse`]).
    Resting {
        server: String,
    },
    /// It would start, but its project's folder is not trusted.
    Untrusted {
        server: String,
    },
}

/// How a server that was told to stop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// It answered `shutdown` and exited on `exit`, with this code (`None`
    /// after a signal, or for a server reached over TCP).
    Clean(Option<i32>),
    /// It exited without answering `shutdown`.
    Unanswered,
    /// It had to be killed.
    Killed,
}

/// An answer to the question whether a tool may be installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    Install,
    /// Not in this session.
    NotNow,
    /// Do not ask again.
    Never,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Replaces the document's diagnostics.
    Diagnostics { doc: DocId, items: Vec<Diagnostic> },
    Completion {
        doc: DocId,
        request: u64,
        items: Vec<CompletionItem>,
        /// There are more: ask again when the word grows.
        incomplete: bool,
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
    /// `window/showMessageRequest`: a question with buttons, answered by
    /// [`Command::Reply`].
    Question {
        question: u64,
        server: String,
        text: String,
        choices: Vec<String>,
    },
    /// `server` did not start, as `folder` is not trusted
    /// ([`Config::trust`]).
    Untrusted { folder: PathBuf, server: String },
    /// `server` is missing and may be installed, if the user agrees:
    /// answered by [`Command::InstallAnswer`]. `offer` names the version
    /// and where it comes from.
    AskInstall { server: String, offer: String },
    /// An install finished; the error says why it failed.
    Installed {
        server: String,
        result: Result<(), String>,
    },
    /// A server that was told to stop (its last file closed, a restart, or
    /// NotepadEX closing) is gone.
    Stopped { server: String, exit: Exit },
    /// The answer to a [`Command::Query`].
    Answer {
        doc: DocId,
        request: u64,
        answer: Answer,
    },
    /// A server asks to change files (`workspace/applyEdit`, typically
    /// while a code action's command runs). It was told the edit applied.
    ApplyEdit {
        label: Option<String>,
        edit: WorkspaceEdit,
    },
    /// The characters that should ask the servers again while typing in
    /// `doc`, once its servers run.
    Triggers { doc: DocId, triggers: Triggers },
    /// Everything one server reports for one file, open in the editor or
    /// not (the project diagnostics list); empty when cleared.
    FileDiagnostics {
        server: String,
        path: PathBuf,
        items: Vec<Diagnostic>,
    },
    /// What servers computed may have changed (a server finished loading
    /// the project, or asked for hints, tokens or lenses to be fetched
    /// again): automatic requests should be made again.
    Refresh,
    /// A server asks to show a file (`window/showDocument`).
    ShowDocument {
        path: PathBuf,
        selection: Option<Range>,
    },
}

/// The text of a document, or how to make it. Only the last text of a
/// burst of changes is made, on the thread that talks to the servers.
pub struct Text(Box<dyn FnOnce() -> String + Send>);

impl Text {
    pub fn later(make: impl FnOnce() -> String + Send + 'static) -> Text {
        Text(Box::new(make))
    }

    pub(crate) fn make(self) -> String {
        (self.0)()
    }
}

impl From<String> for Text {
    fn from(text: String) -> Text {
        Text::later(move || text)
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Text {
        text.to_string().into()
    }
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Text")
    }
}

/// The text the servers have of a document.
enum Held {
    Awake(String),
    /// Packed (LZ4), see [`Command::Rest`].
    Packed(Vec<u8>),
}

impl Held {
    fn get(&self) -> Cow<'_, str> {
        match self {
            Held::Awake(text) => Cow::Borrowed(text),
            Held::Packed(p) => Cow::Owned(unpack(p)),
        }
    }

    fn into_text(self) -> String {
        match self {
            Held::Awake(text) => text,
            Held::Packed(p) => unpack(&p),
        }
    }

    fn rest(&mut self) {
        if let Held::Awake(text) = self {
            *self = Held::Packed(lz4_flex::compress_prepend_size(text.as_bytes()));
        }
    }
}

fn unpack(packed: &[u8]) -> String {
    let text = lz4_flex::decompress_size_prepended(packed).expect("packed by Held::rest");
    String::from_utf8(text).expect("packed from a str")
}

#[derive(Debug)]
pub enum Command {
    /// What the user said to [`Event::AskInstall`].
    InstallAnswer {
        server: String,
        answer: Consent,
    },
    Open {
        doc: DocId,
        path: PathBuf,
        language: &'static Language,
        text: Text,
    },
    Change {
        doc: DocId,
        text: Text,
    },
    Saved {
        doc: DocId,
    },
    /// Nobody looks at the document: its text is packed until it is needed.
    Rest {
        doc: DocId,
    },
    /// Somebody works with NotepadEX and has these documents on screen. A
    /// server none of whose documents was named for a while rests
    /// ([`Config::rest_after`]); this starts it again.
    InUse(Vec<DocId>),
    Close {
        doc: DocId,
    },
    Completion {
        doc: DocId,
        request: u64,
        pos: Position,
        /// The character that asked for it, when one of the servers'
        /// trigger characters did. Only the servers it is one of are asked.
        trigger: Option<char>,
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
    /// Any other feature: references, rename, code actions, formatting,
    /// symbols... answered by [`Event::Answer`] with the same `request`.
    Query {
        doc: DocId,
        request: u64,
        query: Query,
    },
    /// A file or folder is about to be renamed: what has to change with it
    /// (imports of it) comes back as [`Answer::Edit`], for document 0.
    WillRename {
        request: u64,
        from: PathBuf,
        to: PathBuf,
        folder: bool,
    },
    /// It was renamed. Some servers change the imports of it only now;
    /// without `update` they are not told in the way that makes them.
    Renamed {
        from: PathBuf,
        to: PathBuf,
        folder: bool,
        update: bool,
    },
    /// The button chosen for an [`Event::Question`], or none.
    Reply {
        question: u64,
        choice: Option<usize>,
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
    /// The folders the user opened (Folder as Workspace). Files in them
    /// are checked as part of their project, all others by themselves.
    SetFolders(Vec<PathBuf>),
    /// Files other programs changed in the opened folders, and whether
    /// each is new.
    FilesChanged(Vec<(PathBuf, bool)>),
    Shutdown(Sender<()>),
}

// the web app installs nothing and its servers end at once
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum Msg {
    Cmd(Command),
    In(Inbound),
    /// The process of a connection being stopped is gone.
    Stopped {
        conn: u64,
        server: String,
        exit: Exit,
    },
    Installed {
        server: String,
        result: Result<(), String>,
    },
    /// An extension answered how its server starts in `root`.
    Launched {
        server: String,
        root: PathBuf,
        result: Result<crate::config::ExtensionLaunch, String>,
    },
}

/// The editor's handle on the language servers.
pub struct LspManager {
    #[cfg(not(target_arch = "wasm32"))]
    tx: Sender<Msg>,
    /// The web app has no thread for the worker: it works when it is spoken
    /// to, on what is in its queue.
    #[cfg(target_arch = "wasm32")]
    worker: std::cell::RefCell<(Worker, Receiver<Msg>)>,
    events: Receiver<Event>,
    next_request: u64,
}

impl LspManager {
    /// `wake` is called from the worker when events are waiting (to
    /// repaint the window).
    pub fn new(config: Config, wake: impl Fn() + Send + Sync + 'static) -> LspManager {
        let (tx, rx) = channel();
        let (etx, events) = channel();
        let worker = Worker {
            config,
            tx: tx.clone(),
            events: etx,
            wake: Arc::new(wake),
            servers: HashMap::new(),
            docs: HashMap::new(),
            folders: Folders::default(),
            needs_folder: HashSet::new(),
            next_conn: 1,
            groups: HashMap::new(),
            questions: HashMap::new(),
            next_question: 1,
            installs: Default::default(),
            installing: Default::default(),
            asked: Default::default(),
            launches: Default::default(),
            stopping: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            quit: Default::default(),
            crashes: Default::default(),
            cut_off: Default::default(),
            down: Default::default(),
            errors: Default::default(),
            later: Later::default(),
            progress: HashMap::new(),
            rested: HashMap::new(),
            waking: false,
            held: Vec::new(),
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::Builder::new()
            .name("lsp-worker".into())
            .spawn(move || worker.run(rx))
            .expect("spawn lsp worker");
        LspManager {
            #[cfg(not(target_arch = "wasm32"))]
            tx,
            #[cfg(target_arch = "wasm32")]
            worker: std::cell::RefCell::new((worker, rx)),
            events,
            next_request: 1,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(Msg::Cmd(cmd));
    }

    #[cfg(target_arch = "wasm32")]
    pub fn send(&self, cmd: Command) {
        self.worker.borrow_mut().0.batch(vec![Msg::Cmd(cmd)]);
    }

    /// A fresh id for a completion, hover or definition request.
    pub fn request_id(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }

    /// Events that arrived since the last call.
    pub fn poll(&self) -> Vec<Event> {
        #[cfg(target_arch = "wasm32")]
        {
            let (worker, queue) = &mut *self.worker.borrow_mut();
            let waiting: Vec<Msg> = queue.try_iter().collect();
            if !waiting.is_empty() {
                worker.batch(waiting);
            }
            worker.check_starting();
            crate::web::go_on();
        }
        self.events.try_iter().collect()
    }

    /// Waits up to `timeout` for the next event (for tests and tools).
    pub fn wait(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for LspManager {
    fn drop(&mut self) {
        let (tx, rx) = channel();
        let _ = self.tx.send(Msg::Cmd(Command::Shutdown(tx)));
        let _ = rx.recv_timeout(QUIT_TIMEOUT + Duration::from_millis(1500));
    }
}

enum Pending {
    /// rust-analyzer is told to load its projects anew.
    Reload,
    Initialize,
    Completion {
        doc: DocId,
        request: u64,
    },
    Hover {
        doc: DocId,
        request: u64,
    },
    Definition {
        doc: DocId,
        request: u64,
    },
    Query {
        doc: DocId,
        request: u64,
        query: Box<Query>,
    },
    /// Code actions are asked of every server and merged.
    CodeActions {
        doc: DocId,
        request: u64,
    },
    /// `workspace/willRenameFiles`, asked of every server and merged.
    WillRename {
        request: u64,
    },
    /// `codeLens/resolve` or `documentLink/resolve` of the entry `index`
    /// of an answer that waits for them all.
    Entry {
        doc: DocId,
        request: u64,
        index: usize,
    },
    /// `codeAction/resolve`, then the action runs.
    Resolve {
        doc: DocId,
        request: u64,
    },
    Execute {
        doc: DocId,
        request: u64,
    },
    /// `textDocument/diagnostic` (pull diagnostics).
    PullDiagnostics {
        doc: DocId,
    },
}

#[derive(PartialEq)]
enum Phase {
    Starting,
    Running,
}

struct Server {
    id: String,
    root: PathBuf,
    /// It serves files of no opened folder: `root` is only where it runs.
    single: bool,
    /// What rust-analyzer was told to load.
    rust: Option<RustLoad>,
    /// It has to load that anew once it has read its settings; documents
    /// are opened after that: it would go on ignoring one that is in a
    /// folder it was not to read before.
    reload: bool,
    conn: Arc<Connection>,
    #[cfg(not(target_arch = "wasm32"))]
    child: Option<Tree>,
    /// It runs in the process that windows share.
    #[cfg(not(target_arch = "wasm32"))]
    link: Option<share::Link>,
    phase: Phase,
    started: Instant,
    /// It is a program, which can rest when nobody uses it.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    rests: bool,
    /// It does not rest before.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    awake_until: Instant,
    /// It takes the place of one that rested: what it is asked meanwhile
    /// waits until it runs.
    woken: bool,
    /// The files it reports something for ([`Event::FileDiagnostics`]).
    reported: HashSet<PathBuf>,
    /// See [`Resolved::found`].
    found: Option<PathBuf>,
    capabilities: Value,
    legend: Legend,
    settings: Option<Value>,
    pending: HashMap<i64, Pending>,
    /// Documents attached to it.
    docs: HashSet<DocId>,
    /// Documents it was sent `didOpen` for.
    opened: HashSet<DocId>,
    /// It registered for `workspace/didChangeWatchedFiles`.
    watches_files: bool,
    /// The names of the files it registered for.
    watched: Vec<globset::GlobMatcher>,
    stderr: VecDeque<String>,
}

impl Server {
    fn scope(&self) -> Scope {
        Scope {
            root: self.root.clone(),
            single: self.single,
        }
    }

    fn key(&self) -> Key {
        (self.id.clone(), self.root.clone(), self.single)
    }

    /// Whether other windows may use it too.
    fn is_shared(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.link.is_some();
        #[cfg(target_arch = "wasm32")]
        false
    }
}

/// What tells servers apart: name, root, and whether it serves files by
/// themselves.
type Key = (String, PathBuf, bool);

struct Doc {
    path: PathBuf,
    uri: String,
    language: &'static Language,
    text: Held,
    version: i32,
    /// Connection ids of its servers, the main one first.
    servers: Vec<u64>,
    /// By server and whether pulled (`textDocument/diagnostic`) or pushed.
    diagnostics: HashMap<(u64, bool), Vec<Diagnostic>>,
    /// The same as the servers sent them: code actions are asked with the
    /// diagnostics they are to fix.
    raw_diagnostics: HashMap<(u64, bool), Vec<Value>>,
    /// The last failure to start its main server.
    failure: Option<ServerState>,
    /// When somebody looked at it last.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    used: Instant,
    /// Its servers that were stopped as nobody used them.
    resting: Vec<Key>,
}

impl Doc {
    /// The language whose servers it uses.
    fn language(&self) -> &'static str {
        servers::server_language(self.language.name, &self.path)
    }
}

/// Answers asked of several servers at once, merged as they come.
#[derive(Default)]
struct Group {
    remaining: usize,
    completions: Vec<CompletionItem>,
    /// A server left some completions out: typing on has to ask again.
    incomplete: bool,
    actions: Vec<features::CodeAction>,
    edit: features::WorkspaceEdit,
    /// Code lenses or links as the server sent them, being resolved.
    entries: Option<(Query, u64, Vec<Value>)>,
}

/// The most code lenses of a document that are resolved.
const MAX_RESOLVED: usize = 300;

/// A server that was asked to shut down, until its process is gone.
struct Stopping {
    conn: Arc<Connection>,
    /// The id of the `shutdown` request.
    request: i64,
    answered: Sender<()>,
    /// How a shared one ended.
    #[cfg(not(target_arch = "wasm32"))]
    exited: Sender<Exit>,
}

struct Worker {
    config: Config,
    tx: Sender<Msg>,
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    servers: HashMap<u64, Server>,
    docs: HashMap<DocId, Doc>,
    /// The folders the user opened.
    folders: Folders,
    /// Servers that do not start without a folder.
    needs_folder: HashSet<String>,
    next_conn: u64,
    groups: HashMap<(DocId, u64), Group>,
    /// Questions the user has not answered yet: the server's connection,
    /// the id of its request and the answers it offered.
    questions: HashMap<u64, (u64, Value, Vec<Value>)>,
    next_question: u64,
    /// Servers downloaded (or being downloaded) this session, so a failed
    /// download is not tried again for every file opened.
    installs: std::collections::HashSet<String>,
    /// Downloads running now.
    installing: std::collections::HashSet<String>,
    /// The servers the user was asked about in this session.
    asked: std::collections::HashSet<String>,
    /// How extension servers start, per server and root; `None` while the
    /// extension is being asked.
    launches: HashMap<(String, PathBuf), Option<Result<crate::config::ExtensionLaunch, String>>>,
    stopping: HashMap<u64, Stopping>,
    /// Set when NotepadEX closes and the time for a clean stop is over.
    #[cfg(not(target_arch = "wasm32"))]
    quit: Arc<AtomicBool>,
    /// When a server crashed lately, by server and root.
    crashes: HashMap<(String, PathBuf), Vec<Instant>>,
    /// When a server was last stopped for the memory it used.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    cut_off: HashMap<(String, PathBuf), Instant>,
    /// Servers that stay stopped until the user restarts them, and why.
    down: HashMap<(String, PathBuf), String>,
    /// Why a built-in server's programs did not start, by server.
    errors: HashMap<String, String>,
    /// What waits for the typing to pause.
    later: Later,
    /// When a server's progress was last shown.
    progress: HashMap<String, Instant>,
    /// The files that servers which rest now reported something for. It is
    /// shown until they start again.
    rested: HashMap<Key, HashSet<PathBuf>>,
    /// Servers that start now take the place of ones that rested.
    waking: bool,
    /// Commands that wait for such servers to run.
    held: Vec<Command>,
}

/// A server that should have rested this long ago already: the computer
/// slept meanwhile, and whoever woke it is likely to go on working.
#[cfg(not(target_arch = "wasm32"))]
const OVERSLEPT: Duration = Duration::from_secs(60);
/// It is given this long then.
#[cfg(not(target_arch = "wasm32"))]
const GRACE: Duration = Duration::from_secs(300);

/// How long the documents and servers rest before servers are asked again.
#[cfg(not(target_arch = "wasm32"))]
const QUIET: Duration = Duration::from_millis(200);
/// Asked again after this long even when they do not rest.
#[cfg(not(target_arch = "wasm32"))]
const LONGEST_WAIT: Duration = Duration::from_secs(1);
/// The progress of a server is shown at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Questions put off until the typing pauses, each asked once then.
/// rust-analyzer says after every key that all it told is out of date, and
/// works on answers that the next key makes useless.
#[derive(Default)]
struct Later {
    /// Documents to ask the diagnostics of.
    pulls: HashSet<DocId>,
    /// [`Event::Refresh`] is due.
    refresh: bool,
    /// When the first and the last of these came.
    since: Option<(Instant, Instant)>,
}

impl Later {
    fn note(&mut self) {
        let now = Instant::now();
        self.since = Some((self.since.map_or(now, |s| s.0), now));
    }

    fn pull(&mut self, doc: DocId) {
        self.pulls.insert(doc);
        self.note();
    }

    fn refresh(&mut self) {
        self.refresh = true;
        self.note();
    }

    /// How long until they are asked.
    #[cfg(not(target_arch = "wasm32"))]
    fn wait(&self) -> Option<Duration> {
        let (first, last) = self.since?;
        let at = (last + QUIET).min(first + LONGEST_WAIT);
        Some(at.saturating_duration_since(Instant::now()))
    }
}

/// The nearest folder above `file` holding the first marker found, trying
/// markers in order; the file's folder when none is. For the servers that
/// have to be given a folder even when none is open.
pub fn find_root(file: &Path, markers: &[String]) -> PathBuf {
    let dir = file.parent().unwrap_or(Path::new("/"));
    markers
        .iter()
        .find_map(|m| dir.ancestors().find(|d| scope::has_marker(d, m)))
        .unwrap_or(dir)
        .to_path_buf()
}

/// The project root of `file`, a file of a remote folder (`remote` on
/// `server`), for server `r`: found on the server, in one round trip;
/// else, or when that is above it, the opened `folder` holding it.
fn remote_root(
    folder: &Path,
    server: &nex_core::ssh::Server,
    remote: &str,
    r: &Resolved,
) -> Option<PathBuf> {
    let dir = remote.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let dir = if dir.is_empty() { "/" } else { dir };
    match nex_core::ssh::find_root(server, dir, &r.root_markers) {
        Some(found) => Some(nex_core::ssh::local_of(server, &found))
            .filter(|root| root.starts_with(folder))
            .or_else(|| (!r.requires_marker).then(|| folder.to_path_buf())),
        None if r.requires_marker => None,
        None => Some(folder.to_path_buf()),
    }
}

pub(crate) fn pos_json(p: Position) -> Value {
    json!({"line": p.line, "character": p.character})
}

pub(crate) fn parse_pos(v: &Value) -> Position {
    Position {
        line: v.get("line").and_then(Value::as_u64).unwrap_or(0) as u32,
        character: v.get("character").and_then(Value::as_u64).unwrap_or(0) as u32,
    }
}

pub(crate) fn parse_range(v: &Value) -> Range {
    Range {
        start: parse_pos(&v["start"]),
        end: parse_pos(&v["end"]),
    }
}

/// Expands an LSP snippet to plain text: `${1:name}` becomes `name`, tab
/// stops and `$0` disappear; returns where the first tab stop was, in chars.
pub fn expand_snippet(s: &str) -> (String, Option<usize>) {
    let r = nex_core::snippet::Template::parse(s).render(&Default::default());
    let first = r.first();
    let at = r.stops.iter().find(|s| Some(s.number) == first);
    let caret = at.map(|s| r.text[..s.start].chars().count());
    (r.text, caret)
}

/// `text` without the Markdown images whose picture is in their address
/// (`![alt](data:...)`): the HTML server's are kilobytes long.
fn without_images(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("](data:") {
        let start = rest[..at].rfind("![");
        let end = rest[at..].find(')').map(|e| at + e + 1);
        let (Some(start), Some(end)) = (start, end) else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[end..];
    }
    out + rest
}

pub(crate) fn markup_to_text(v: &Value) -> String {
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
                without_images(value)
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

/// Whether a completion item or diagnostic has LSP tag `tag`.
fn has_tag(v: &Value, tag: u64) -> bool {
    v["tags"]
        .as_array()
        .is_some_and(|t| t.iter().any(|t| t.as_u64() == Some(tag)))
}

pub(crate) fn parse_completion(item: &Value, server: u64) -> CompletionItem {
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
    let (insert_text, caret, snippet) = if snippet {
        let (text, caret) = expand_snippet(&raw);
        (text, caret, Some(raw))
    } else {
        (raw, None, None)
    };
    CompletionItem {
        detail: item["detail"].as_str().map(str::to_owned),
        kind: item["kind"].as_u64().map(|k| k as u32),
        filter_text: item["filterText"].as_str().unwrap_or(&label).to_string(),
        sort_text: item["sortText"].as_str().unwrap_or(&label).to_string(),
        documentation: features::markup_text(&item["documentation"]),
        deprecated: item["deprecated"].as_bool() == Some(true) || has_tag(item, 1),
        additional_edits: features::parse_text_edits(&item["additionalTextEdits"]),
        resolvable: false,
        command: features::parse_command(&item["command"]),
        server,
        raw: item.clone(),
        label,
        insert_text,
        caret,
        snippet,
        range,
    }
}

pub(crate) fn parse_locations(v: &Value) -> Vec<Location> {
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

/// The file names a server registered to hear about: the last part of each
/// pattern (`/project/**/*.rs`); what it gets is in its folder anyway.
fn watched_names(options: &Value) -> Vec<globset::GlobMatcher> {
    let watchers = options["watchers"].as_array().into_iter().flatten();
    watchers
        .filter_map(|w| {
            let glob = &w["globPattern"];
            let glob = glob.as_str().or_else(|| glob["pattern"].as_str())?;
            let name = glob.rsplit('/').next().unwrap_or(glob);
            Some(globset::Glob::new(name).ok()?.compile_matcher())
        })
        .collect()
}

/// `settings` at a dotted `section` ("python.analysis").
pub(crate) fn section(settings: &Value, section: &str) -> Value {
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

/// The single change that turns `old` into `new` (common start and end
/// kept), as an incremental `TextDocumentContentChangeEvent`. Lines break
/// at `\n`, `\r\n` and `\r`, as LSP counts them.
pub fn incremental_change(old: &str, new: &str) -> Value {
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut pre = ob.iter().zip(nb).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(pre) || !new.is_char_boundary(pre) {
        pre -= 1;
    }
    // never between the \r and \n of a line break
    if pre > 0 && ob[pre - 1] == b'\r' && ob.get(pre) == Some(&b'\n') {
        pre -= 1;
    }
    let max_suf = ob.len().min(nb.len()) - pre;
    let mut suf = ob
        .iter()
        .rev()
        .zip(nb.iter().rev())
        .take(max_suf)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(ob.len() - suf) || !new.is_char_boundary(nb.len() - suf) {
        suf -= 1;
    }
    let end = ob.len() - suf;
    if suf > 0 && end > 0 && ob[end - 1] == b'\r' && ob[end] == b'\n' {
        suf -= 1;
    }
    let end = ob.len() - suf;
    json!({
        "range": {"start": pos_json(lsp_pos(old, pre)), "end": pos_json(lsp_pos(old, end))},
        "text": &new[pre..nb.len() - suf],
    })
}

/// LSP position of byte offset `at` in `text`.
fn lsp_pos(text: &str, at: usize) -> Position {
    let mut line = 0u32;
    let mut col = 0u32;
    let mut it = text[..at].chars().peekable();
    let rest_starts_lf = text[at..].starts_with('\n');
    while let Some(c) = it.next() {
        match c {
            '\n' => {
                line += 1;
                col = 0;
            }
            '\r' => {
                // \r\n breaks once, at the \n
                let lf_next = match it.peek() {
                    Some(&n) => n == '\n',
                    None => rest_starts_lf,
                };
                if !lf_next {
                    line += 1;
                    col = 0;
                }
            }
            _ => col += c.len_utf16() as u32,
        }
    }
    Position {
        line,
        character: col,
    }
}

/// The capability key a dynamically registered method turns on.
fn registered_capability(method: &str) -> Option<&'static str> {
    Some(match method {
        "textDocument/completion" => "completionProvider",
        "textDocument/hover" => "hoverProvider",
        "textDocument/signatureHelp" => "signatureHelpProvider",
        "textDocument/definition" => "definitionProvider",
        "textDocument/declaration" => "declarationProvider",
        "textDocument/typeDefinition" => "typeDefinitionProvider",
        "textDocument/implementation" => "implementationProvider",
        "textDocument/references" => "referencesProvider",
        "textDocument/documentHighlight" => "documentHighlightProvider",
        "textDocument/documentSymbol" => "documentSymbolProvider",
        "textDocument/codeAction" => "codeActionProvider",
        "textDocument/codeLens" => "codeLensProvider",
        "textDocument/documentLink" => "documentLinkProvider",
        "textDocument/formatting" => "documentFormattingProvider",
        "textDocument/rangeFormatting" => "documentRangeFormattingProvider",
        "textDocument/onTypeFormatting" => "documentOnTypeFormattingProvider",
        "textDocument/rename" => "renameProvider",
        "textDocument/foldingRange" => "foldingRangeProvider",
        "textDocument/selectionRange" => "selectionRangeProvider",
        "textDocument/prepareCallHierarchy" => "callHierarchyProvider",
        "textDocument/prepareTypeHierarchy" => "typeHierarchyProvider",
        "textDocument/semanticTokens" => "semanticTokensProvider",
        "textDocument/inlayHint" => "inlayHintProvider",
        "textDocument/linkedEditingRange" => "linkedEditingRangeProvider",
        "textDocument/documentColor" => "colorProvider",
        "textDocument/diagnostic" => "diagnosticProvider",
        "workspace/symbol" => "workspaceSymbolProvider",
        "workspace/executeCommand" => "executeCommandProvider",
        _ => return None,
    })
}

/// Whether `a`, a path from a server, is the open file `b`. Some servers
/// follow links (macOS' /tmp is one) and spell out Windows' short names.
fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    name(a) == name(b) && matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// What the last lines a server wrote before it ended say about the
/// reason: the ones that are not part of a stack trace.
fn last_words<'a>(lines: impl Iterator<Item = &'a String>) -> String {
    let mut all: Vec<&str> = lines
        .map(|l| l.trim_end())
        .filter(|l| !l.is_empty())
        .collect();
    let telling: Vec<&str> = all
        .iter()
        .copied()
        .filter(|l| !l.starts_with([' ', '\t']))
        .collect();
    if !telling.is_empty() {
        all = telling;
    }
    all[all.len().saturating_sub(3)..].join(" | ")
}

fn parse_diagnostics(v: &Value) -> Vec<Diagnostic> {
    v.as_array()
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
                    code: match &d["code"] {
                        Value::String(s) if !s.is_empty() => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    },
                    unnecessary: has_tag(d, 1),
                    deprecated: has_tag(d, 2),
                    related: d["relatedInformation"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| {
                            let l = parse_locations(&r["location"]).pop()?;
                            Some((l, r["message"].as_str().unwrap_or_default().to_string()))
                        })
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Worker {
    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
        (self.wake)();
    }

    fn answer(&self, doc: DocId, request: u64, answer: Answer) {
        self.emit(Event::Answer {
            doc,
            request,
            answer,
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            let later = self.later.wait();
            if later.is_some_and(|w| w.is_zero()) {
                self.ask_later();
                continue;
            }
            self.release();
            let resting = self.rest_unused();
            // while a server starts, look now and then if it still does
            let starting = self.servers.values().any(|s| s.phase == Phase::Starting);
            let starting = starting.then_some(Duration::from_secs(1));
            let wait = [later, starting, resting].into_iter().flatten().min();
            let first = if let Some(wait) = wait {
                match rx.recv_timeout(wait) {
                    Ok(m) => m,
                    Err(RecvTimeoutError::Timeout) => {
                        self.check_starting();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match rx.recv() {
                    Ok(m) => m,
                    Err(_) => break,
                }
            };
            let mut batch = vec![first];
            batch.extend(rx.try_iter());
            if let Some(done) = self.batch(batch) {
                self.shutdown(&rx);
                let _ = done.send(());
                return;
            }
        }
        self.shutdown(&rx);
    }

    /// Handles messages in their order, up to a [`Command::Shutdown`], whose
    /// sender it returns.
    fn batch(&mut self, batch: Vec<Msg>) -> Option<Sender<()>> {
        // Typing sends a change per key: of a burst only the last text
        // of each document matters.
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
                Msg::Cmd(Command::Shutdown(done)) => return Some(done),
                Msg::Cmd(c) => self.command(c),
                Msg::In(i) => self.inbound(i),
                Msg::Stopped { conn, server, exit } => {
                    self.stopping.remove(&conn);
                    self.emit(Event::Stopped { server, exit });
                }
                Msg::Launched {
                    server,
                    root,
                    result,
                } => {
                    let ok = result.is_ok();
                    // the web app's launcher tells the user itself; the
                    // documents get the next server of their language
                    #[cfg(target_arch = "wasm32")]
                    let ok = ok || self.config.not_here.insert(server.clone());
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Err(error) = &result {
                        self.emit(Event::Installed {
                            server: server.clone(),
                            result: Err(error.clone()),
                        });
                    }
                    self.launches.insert((server, root), Some(result));
                    let waiting: Vec<DocId> = self
                        .docs
                        .iter()
                        .filter(|(_, d)| d.servers.is_empty())
                        .map(|(id, _)| *id)
                        .collect();
                    for doc in waiting {
                        if ok || self.docs[&doc].failure.is_none() {
                            self.attach(doc);
                        }
                    }
                }
                Msg::Installed { server, result } => {
                    self.installed(server, result);
                }
            }
        }
        // the web app's worker has no clock of its own
        #[cfg(target_arch = "wasm32")]
        self.ask_later();
        None
    }

    /// Asks what was put off.
    fn ask_later(&mut self) {
        let later = std::mem::take(&mut self.later);
        for doc in later.pulls {
            self.pull_diagnostics(doc);
        }
        if later.refresh {
            self.emit(Event::Refresh);
        }
    }

    /// An installer finished: the documents that wanted the server get it.
    fn installed(&mut self, server: String, result: Result<(), String>) {
        self.installing.remove(&server);
        if self.config.is_addon(&server) {
            // a linter that could not be fetched is no reason for a dialog
            if let Err(e) = &result {
                let text = format!("could not be installed: {e}");
                self.emit(Event::Message { server, text });
                return;
            }
        }
        let ok = result.is_ok();
        if let Err(e) = &result {
            self.errors.insert(server.clone(), e.clone());
        }
        self.emit(Event::Installed {
            server: server.clone(),
            result,
        });
        let addon = self.config.is_addon(&server);
        let docs: Vec<DocId> = self
            .docs
            .iter()
            .filter(|(_, d)| {
                (d.servers.is_empty() && d.resting.is_empty())
                    || (addon && self.config.candidates(d.language()).contains(&server))
            })
            .map(|(id, _)| *id)
            .collect();
        for doc in docs {
            if ok {
                self.attach(doc);
            } else {
                let state = self.missing_state(self.docs[&doc].language(), &self.docs[&doc].path);
                self.emit(Event::Status { doc, state });
            }
        }
    }

    fn command(&mut self, c: Command) {
        if self.waits(&c) {
            self.held.push(c);
            return;
        }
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
                        #[cfg(not(target_arch = "wasm32"))]
                        uri: path_to_uri(&path),
                        #[cfg(target_arch = "wasm32")]
                        uri: crate::web::uri_for(doc, &path),
                        path,
                        language,
                        text: Held::Awake(text.make()),
                        version: 0,
                        servers: Vec::new(),
                        diagnostics: HashMap::new(),
                        raw_diagnostics: HashMap::new(),
                        failure: None,
                        used: Instant::now(),
                        resting: Vec::new(),
                    },
                );
                self.attach(doc);
            }
            Command::Change { doc, text } => {
                let Some(d) = self.docs.get_mut(&doc) else {
                    return;
                };
                let text = text.make();
                let old = std::mem::replace(&mut d.text, Held::Awake(String::new())).into_text();
                if old == text {
                    d.text = Held::Awake(old);
                    return;
                }
                d.text = Held::Awake(text);
                d.version += 1;
                let d = &self.docs[&doc];
                let text = d.text.get();
                let mut incremental = None;
                for conn in d.servers.clone() {
                    let Some(s) = self.servers.get(&conn) else {
                        continue;
                    };
                    if !s.opened.contains(&doc) {
                        continue;
                    }
                    let change = match sync_kind(&s.capabilities) {
                        0 => continue,
                        2 => incremental
                            .get_or_insert_with(|| incremental_change(&old, &text))
                            .clone(),
                        _ => json!({"text": text}),
                    };
                    let _ = s.conn.notify(
                        "textDocument/didChange",
                        json!({
                            "textDocument": {"uri": d.uri, "version": d.version},
                            "contentChanges": [change],
                        }),
                    );
                }
                self.later.pull(doc);
            }
            Command::Rest { doc } => {
                if let Some(d) = self.docs.get_mut(&doc) {
                    d.text.rest();
                }
            }
            Command::Saved { doc } => {
                let Some(d) = self.docs.get(&doc) else { return };
                for conn in &d.servers {
                    let Some(s) = self.servers.get(conn) else {
                        continue;
                    };
                    if !s.opened.contains(&doc) {
                        continue;
                    }
                    let save = &s.capabilities["textDocumentSync"]["save"];
                    let mut params = json!({"textDocument": {"uri": d.uri}});
                    if save["includeText"].as_bool() == Some(true) {
                        params["text"] = json!(d.text.get());
                    }
                    let _ = s.conn.notify("textDocument/didSave", params);
                }
                // servers watching the project hear about the file
                for s in self.servers.values() {
                    let has = s.docs.contains(&doc) || (!s.single && d.path.starts_with(&s.root));
                    if s.watches_files && s.phase == Phase::Running && has {
                        let _ = s.conn.notify(
                            "workspace/didChangeWatchedFiles",
                            json!({"changes": [{"uri": d.uri, "type": 2}]}),
                        );
                    }
                }
                self.pull_diagnostics(doc);
            }
            Command::InUse(docs) => {
                let now = Instant::now();
                for doc in docs {
                    if let Some(d) = self.docs.get_mut(&doc) {
                        d.used = now;
                        self.wake_doc(doc);
                    }
                }
            }
            Command::Close { doc } => self.close(doc),
            Command::Completion {
                doc,
                request,
                pos,
                trigger,
            } => {
                // every server that completes is asked; the lists merge
                let mut targets = self.capable(doc, "completionProvider");
                let context = match trigger {
                    Some(c) => {
                        targets.retain(|t| {
                            Triggers::from_capabilities(&self.servers[t].capabilities)
                                .completion
                                .contains(&c)
                        });
                        json!({"triggerKind": 2, "triggerCharacter": c.to_string()})
                    }
                    None => json!({"triggerKind": 1}),
                };
                let mut sent = 0;
                for conn in targets {
                    let ok = self.send_to(
                        conn,
                        doc,
                        "textDocument/completion",
                        |uri| {
                            json!({"textDocument": {"uri": uri}, "position": pos_json(pos),
                                  "context": context})
                        },
                        Pending::Completion { doc, request },
                    );
                    sent += ok as usize;
                }
                if sent == 0 {
                    self.emit(Event::Completion {
                        doc,
                        request,
                        items: Vec::new(),
                        incomplete: false,
                    });
                } else {
                    self.groups.insert(
                        (doc, request),
                        Group {
                            remaining: sent,
                            ..Default::default()
                        },
                    );
                }
            }
            Command::Hover { doc, request, pos } => {
                let sent = self.request(
                    doc,
                    "hoverProvider",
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
                    "definitionProvider",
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
            Command::Query {
                doc,
                request,
                query,
            } => self.query(doc, request, query),
            Command::WillRename {
                request,
                from,
                to,
                folder,
            } => self.will_rename(request, &from, &to, folder),
            Command::Renamed {
                from,
                to,
                folder,
                update,
            } => self.renamed(&from, &to, folder, update),
            Command::Reply { question, choice } => {
                let Some((conn, id, offered)) = self.questions.remove(&question) else {
                    return;
                };
                if let Some(s) = self.servers.get(&conn) {
                    let chosen = choice.and_then(|i| offered.get(i).cloned());
                    let _ = s.conn.respond(id, chosen.unwrap_or(Value::Null));
                }
            }
            Command::Install { doc } => self.install(doc),
            Command::InstallAnswer { server, answer } => self.install_answer(&server, answer),
            Command::Restart { doc } => {
                // everything gets another chance
                self.config.broken.clear();
                self.crashes.clear();
                self.cut_off.clear();
                self.down.clear();
                self.errors.clear();
                let conns = self
                    .docs
                    .get(&doc)
                    .map(|d| d.servers.clone())
                    .unwrap_or_default();
                let mut docs: HashSet<DocId> = HashSet::from([doc]);
                // the others whose server stays stopped
                docs.extend(
                    self.docs
                        .iter()
                        .filter(|(_, d)| d.servers.is_empty())
                        .filter(|(_, d)| matches!(d.failure, Some(ServerState::Failed { .. })))
                        .map(|(id, _)| *id),
                );
                for conn in conns {
                    if let Some(s) = self.servers.get(&conn) {
                        docs.extend(s.docs.iter().copied());
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(link) = &s.link {
                            link.restart();
                        }
                    }
                    self.stop_server(conn);
                }
                for d in docs {
                    if !self.wake_doc(d) {
                        self.attach(d);
                    }
                }
            }
            Command::SetConfig(config) => {
                self.config = config;
                self.crashes.clear();
                self.cut_off.clear();
                self.down.clear();
                self.errors.clear();
                self.launches.retain(|_, l| l.is_none());
                let ids: Vec<u64> = self.servers.keys().copied().collect();
                for conn in ids {
                    self.stop_server(conn);
                }
                let docs: Vec<DocId> = self.docs.keys().copied().collect();
                for d in docs {
                    self.attach(d);
                }
            }
            Command::SetFolders(folders) => {
                let folders = Folders::new(&folders);
                let old = std::mem::replace(&mut self.folders, folders);
                // only the files whose folder was opened or closed move
                let moved: Vec<DocId> = self
                    .docs
                    .iter()
                    .filter(|(_, d)| old.holding(&d.path) != self.folders.holding(&d.path))
                    .map(|(id, _)| *id)
                    .collect();
                for d in &moved {
                    self.detach(*d);
                }
                for d in moved {
                    self.attach(d);
                }
            }
            Command::FilesChanged(files) => {
                for s in self.servers.values() {
                    if s.single || !s.watches_files || s.phase != Phase::Running {
                        continue;
                    }
                    let root = scope::plain(&s.root);
                    let changes: Vec<Value> = files
                        .iter()
                        .filter(|(p, _)| {
                            let name = p.file_name().unwrap_or_default();
                            scope::plain(p).starts_with(&root)
                                && s.watched.iter().any(|w| w.is_match(name))
                        })
                        .map(|(p, new)| {
                            // one on a server has at most a copy here
                            let there = p.exists() || nex_core::ssh::locate(p).is_some();
                            let kind = match (there, new) {
                                (false, _) => 3,
                                (true, true) => 1,
                                (true, false) => 2,
                            };
                            json!({"uri": path_to_uri(p), "type": kind})
                        })
                        .collect();
                    if !changes.is_empty() {
                        let _ = s.conn.notify(
                            "workspace/didChangeWatchedFiles",
                            json!({"changes": changes}),
                        );
                    }
                }
            }
            Command::Shutdown(_) => unreachable!(),
        }
    }

    /// The running servers of `doc` that offer `capability`, main first.
    fn capable(&self, doc: DocId, capability: &str) -> Vec<u64> {
        let Some(d) = self.docs.get(&doc) else {
            return Vec::new();
        };
        d.servers
            .iter()
            .copied()
            .filter(|c| {
                self.servers.get(c).is_some_and(|s| {
                    s.phase == Phase::Running && features::supports(&s.capabilities, capability)
                })
            })
            .collect()
    }

    /// Sends a request about `doc` to server `conn`.
    fn send_to(
        &mut self,
        conn: u64,
        doc: DocId,
        method: &str,
        params: impl FnOnce(&str) -> Value,
        pending: Pending,
    ) -> bool {
        let Some(d) = self.docs.get(&doc) else {
            return false;
        };
        let Some(s) = self.servers.get_mut(&conn) else {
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

    /// Sends a request to the first server of `doc` offering `capability`.
    fn request(
        &mut self,
        doc: DocId,
        capability: &str,
        method: &str,
        params: impl FnOnce(&str) -> Value,
        pending: Pending,
    ) -> bool {
        match self.capable(doc, capability).first() {
            Some(&conn) => self.send_to(conn, doc, method, params, pending),
            None => false,
        }
    }

    fn query(&mut self, doc: DocId, request: u64, query: Query) {
        match query {
            Query::RunCodeAction(action) => {
                let conn = action.server;
                let resolvable = self.servers.get(&conn).is_some_and(|s| {
                    s.capabilities["codeActionProvider"]["resolveProvider"].as_bool() == Some(true)
                });
                if action.edit.is_none() && action.command.is_none() && resolvable {
                    let raw = action.raw.clone();
                    let sent = self.send_to(
                        conn,
                        doc,
                        "codeAction/resolve",
                        |_| raw,
                        Pending::Resolve { doc, request },
                    );
                    if !sent {
                        self.answer(doc, request, Answer::Error("the server stopped".into()));
                    }
                } else {
                    self.run_action(doc, request, action);
                }
            }
            Query::ExecuteCommand { server, command } => {
                let sent = self.send_to(
                    server,
                    doc,
                    "workspace/executeCommand",
                    |_| json!({"command": command.command, "arguments": command.arguments}),
                    Pending::Execute { doc, request },
                );
                if !sent {
                    self.answer(doc, request, Answer::Error("the server stopped".into()));
                }
            }
            Query::CodeActions { .. } => {
                let targets = self.capable(doc, query.capability());
                let mut sent = 0;
                for conn in targets {
                    let q = query.clone();
                    let context = self.diagnostics_at(doc, conn, &query);
                    sent += self.send_to(
                        conn,
                        doc,
                        "textDocument/codeAction",
                        |uri| {
                            let mut params = q.request(uri).expect("a request").1;
                            params["context"]["diagnostics"] = context;
                            params
                        },
                        Pending::CodeActions { doc, request },
                    ) as usize;
                }
                if sent == 0 {
                    self.answer(doc, request, Answer::Unsupported);
                } else {
                    self.groups.insert(
                        (doc, request),
                        Group {
                            remaining: sent,
                            ..Default::default()
                        },
                    );
                }
            }
            _ => {
                // what is about something a server sent goes to that server
                let conn = match query.server() {
                    Some(conn) => conn,
                    None => match self.capable(doc, query.capability()).first() {
                        Some(&conn) => conn,
                        None => {
                            self.answer(doc, request, Answer::Unsupported);
                            return;
                        }
                    },
                };
                let q = query.clone();
                let (method, _) = q.request("").expect("a request");
                let pending = Pending::Query {
                    doc,
                    request,
                    query: Box::new(query),
                };
                let sent = self.send_to(
                    conn,
                    doc,
                    method,
                    |uri| q.request(uri).expect("a request").1,
                    pending,
                );
                if !sent {
                    self.answer(doc, request, Answer::Error("the server stopped".into()));
                }
            }
        }
    }

    /// The diagnostics server `conn` reported where a code action query
    /// asks, as it sent them.
    fn diagnostics_at(&self, doc: DocId, conn: u64, query: &Query) -> Value {
        let (Some(d), Query::CodeActions { range, .. }) = (self.docs.get(&doc), query) else {
            return json!([]);
        };
        let mut found: Vec<Value> = Vec::new();
        for pulled in [false, true] {
            for v in d.raw_diagnostics.get(&(conn, pulled)).into_iter().flatten() {
                let r = parse_range(&v["range"]);
                if r.start <= range.end && range.start <= r.end && !found.contains(v) {
                    found.push(v.clone());
                }
            }
        }
        Value::Array(found)
    }

    /// The running servers whose project holds `path` or lies in it.
    fn servers_around(&self, path: &Path) -> Vec<u64> {
        let mut conns: Vec<u64> = self
            .servers
            .iter()
            .filter(|(_, s)| {
                let around = if s.single {
                    let of = |d: &DocId| self.docs.get(d).is_some_and(|d| d.path.starts_with(path));
                    s.docs.iter().any(of)
                } else {
                    path.starts_with(&s.root) || s.root.starts_with(path)
                };
                s.phase == Phase::Running && around
            })
            .map(|(id, _)| *id)
            .collect();
        conns.sort_unstable();
        conns
    }

    fn will_rename(&mut self, request: u64, from: &Path, to: &Path, folder: bool) {
        let mut sent = 0;
        for conn in self.servers_around(from) {
            let s = self.servers.get_mut(&conn).expect("listed above");
            if !features::wants_file_operation(&s.capabilities, "willRename", from, folder) {
                continue;
            }
            let params =
                json!({"files": [{"oldUri": path_to_uri(from), "newUri": path_to_uri(to)}]});
            if let Ok(id) = s.conn.request("workspace/willRenameFiles", params) {
                s.pending.insert(id, Pending::WillRename { request });
                sent += 1;
            }
        }
        if sent == 0 {
            self.answer(0, request, Answer::Unsupported);
        } else {
            self.groups.insert(
                (0, request),
                Group {
                    remaining: sent,
                    ..Default::default()
                },
            );
        }
    }

    fn renamed(&mut self, from: &Path, to: &Path, folder: bool, update: bool) {
        let (old, new) = (path_to_uri(from), path_to_uri(to));
        for conn in self.servers_around(from) {
            let s = &self.servers[&conn];
            if update && features::wants_file_operation(&s.capabilities, "didRename", from, folder)
            {
                let _ = s.conn.notify(
                    "workspace/didRenameFiles",
                    json!({"files": [{"oldUri": old, "newUri": new}]}),
                );
            }
            if s.watches_files {
                let _ = s.conn.notify(
                    "workspace/didChangeWatchedFiles",
                    json!({"changes": [{"uri": old, "type": 3}, {"uri": new, "type": 1}]}),
                );
            }
        }
    }

    /// One server's edits for a rename, merged the same way as completions.
    fn rename_edits(&mut self, request: u64, edit: features::WorkspaceEdit) {
        let Some(g) = self.groups.get_mut(&(0, request)) else {
            return;
        };
        // two servers of a language would both change the same import
        if g.edit.is_empty() {
            g.edit = edit;
        }
        g.remaining -= 1;
        if g.remaining == 0 {
            let g = self.groups.remove(&(0, request)).expect("group");
            self.answer(0, request, Answer::Edit(g.edit));
        }
    }

    /// Asks for what the lenses or links in `v` left out. False when
    /// nothing is missing or the server has no more to say.
    fn resolve_entries(
        &mut self,
        conn: u64,
        doc: DocId,
        request: u64,
        q: &Query,
        v: &Value,
    ) -> bool {
        let (method, missing) = match q {
            Query::CodeLenses => ("codeLens/resolve", "command"),
            Query::DocumentLinks => ("documentLink/resolve", "target"),
            _ => return false,
        };
        let Some(s) = self.servers.get_mut(&conn) else {
            return false;
        };
        if s.capabilities[q.capability()]["resolveProvider"].as_bool() != Some(true) {
            return false;
        }
        let entries = v.as_array().cloned().unwrap_or_default();
        let mut sent = 0;
        for (index, e) in entries.iter().enumerate() {
            if !e[missing].is_null() || sent == MAX_RESOLVED {
                continue;
            }
            if let Ok(id) = s.conn.request(method, e.clone()) {
                s.pending.insert(
                    id,
                    Pending::Entry {
                        doc,
                        request,
                        index,
                    },
                );
                sent += 1;
            }
        }
        if sent > 0 {
            self.groups.insert(
                (doc, request),
                Group {
                    remaining: sent,
                    entries: Some((q.clone(), conn, entries)),
                    ..Default::default()
                },
            );
        }
        sent > 0
    }

    /// One lens or link resolved (or not); the answer goes out with the
    /// last.
    fn entry(&mut self, doc: DocId, request: u64, index: usize, resolved: Option<Value>) {
        let Some(g) = self.groups.get_mut(&(doc, request)) else {
            return;
        };
        if let (Some((_, _, entries)), Some(v)) = (&mut g.entries, resolved) {
            entries[index] = v;
        }
        g.remaining -= 1;
        if g.remaining == 0 {
            let g = self.groups.remove(&(doc, request)).expect("group");
            let (query, conn, entries) = g.entries.expect("entries");
            let answer = query.answer(&Value::Array(entries), conn, &Legend::default());
            self.answer(doc, request, answer);
        }
    }

    /// Applies a code action: its edit goes to the editor, its command to
    /// the server.
    fn run_action(&mut self, doc: DocId, request: u64, action: features::CodeAction) {
        if let Some(edit) = action.edit {
            self.emit(Event::ApplyEdit {
                label: Some(action.title.clone()),
                edit,
            });
        }
        match action.command {
            Some(command) => {
                let sent = self.send_to(
                    action.server,
                    doc,
                    "workspace/executeCommand",
                    |_| json!({"command": command.command, "arguments": command.arguments}),
                    Pending::Execute { doc, request },
                );
                if !sent {
                    self.answer(doc, request, Answer::Done);
                }
            }
            None => self.answer(doc, request, Answer::Done),
        }
    }

    /// Asks the servers that offer pull diagnostics for `doc`'s.
    fn pull_diagnostics(&mut self, doc: DocId) {
        for conn in self.capable(doc, "diagnosticProvider") {
            let opened = self.servers[&conn].opened.contains(&doc);
            if opened {
                self.send_to(
                    conn,
                    doc,
                    "textDocument/diagnostic",
                    |uri| json!({"textDocument": {"uri": uri}}),
                    Pending::PullDiagnostics { doc },
                );
            }
        }
    }

    /// Sends `doc`'s diagnostics from all its servers.
    fn emit_diagnostics(&self, doc: DocId) {
        let Some(d) = self.docs.get(&doc) else { return };
        let mut keys: Vec<&(u64, bool)> = d.diagnostics.keys().collect();
        keys.sort();
        // Verible sends the same ones by itself and when asked
        let mut items: Vec<Diagnostic> = Vec::new();
        for key in keys {
            let other = (key.0, !key.1);
            let twin = d.diagnostics.get(&other).filter(|_| key.1);
            items.extend(
                d.diagnostics[key]
                    .iter()
                    .filter(|i| twin.is_none_or(|t| !t.contains(i)))
                    .cloned(),
            );
        }
        self.emit(Event::Diagnostics { doc, items });
    }

    /// What to say of a file at `path` that no server runs for.
    fn missing_state(&self, language: &str, path: &Path) -> ServerState {
        // one that only some projects use is missing in those alone
        let wanted = |id: &str| {
            let Some(spec) = servers::by_id(id).filter(|s| s.requires_marker) else {
                return true;
            };
            let markers: Vec<String> = spec.root_markers.iter().map(|m| m.to_string()).collect();
            self.config
                .servers
                .get(id)
                .is_some_and(|s| s.command.is_some() || s.root_markers.is_some())
                || self
                    .folders
                    .holding(path)
                    .is_some_and(|f| scope::root_in(&f, path, id, &markers, true).is_some())
        };
        let ids = self.config.candidates(language);
        let ids: Vec<&String> = ids
            .iter()
            .filter(|id| !self.config.is_addon(id) && wanted(id))
            .collect();
        let Some(first) = ids.first() else {
            return ServerState::NoServer;
        };
        // Offer the first server NotepadEX can install by itself, one whose
        // installer is on this machine if there is any.
        let installable: Vec<_> = ids
            .iter()
            .filter_map(|id| servers::by_id(id))
            .filter(|s| !matches!(s.install, Install::Manual | Install::BuiltIn))
            .collect();
        let spec = installable
            .iter()
            .find(|s| crate::install::can_install(s))
            .or(installable.first())
            .copied()
            .or_else(|| servers::by_id(first));
        match spec {
            Some(s) => ServerState::Missing {
                server: s.id.to_string(),
                hint: s.hint.to_string(),
                installable: !matches!(s.install, Install::Manual | Install::BuiltIn),
            },
            None => ServerState::Missing {
                server: first.to_string(),
                hint: format!("Set the command of \"{first}\" in lsp.json."),
                installable: false,
            },
        }
    }

    /// The state the status bar shows for `doc`: its main server's, named
    /// with the servers beside it.
    fn doc_state(&self, doc: DocId) -> ServerState {
        let Some(d) = self.docs.get(&doc) else {
            return ServerState::NoServer;
        };
        let resting: Vec<&str> = d.resting.iter().map(|k| k.0.as_str()).collect();
        // (without a linter beside it the main one still runs)
        if resting.iter().any(|id| !self.config.is_addon(id)) {
            let server = resting.join(" + ");
            return ServerState::Resting { server };
        }
        let Some(main) = d.servers.first().and_then(|c| self.servers.get(c)) else {
            return d
                .failure
                .clone()
                .unwrap_or_else(|| self.missing_state(d.language(), &d.path));
        };
        let names: Vec<&str> = d
            .servers
            .iter()
            .filter_map(|c| self.servers.get(c))
            .filter(|s| s.phase == Phase::Running || std::ptr::eq(*s, main))
            .map(|s| s.id.as_str())
            .collect();
        let server = names.join(" + ");
        match main.phase {
            Phase::Running => ServerState::Running { server },
            _ => ServerState::Starting {
                server: main.id.clone(),
            },
        }
    }

    fn emit_status(&self, doc: DocId) {
        let state = self.doc_state(doc);
        let running = matches!(state, ServerState::Running { .. });
        self.emit(Event::Status { doc, state });
        if running {
            let mut triggers = Triggers::default();
            for c in &self.docs[&doc].servers {
                if let Some(s) = self.servers.get(c).filter(|s| s.phase == Phase::Running) {
                    triggers.merge(Triggers::from_capabilities(&s.capabilities));
                }
            }
            self.emit(Event::Triggers { doc, triggers });
        }
    }

    /// Finds or starts the servers of `doc` and opens the document there.
    fn attach(&mut self, doc: DocId) {
        let Some(d) = self.docs.get(&doc) else { return };
        if self.config.disabled {
            // nothing to start, and nothing to download either
            let state = ServerState::NoServer;
            self.emit(Event::Status { doc, state });
            return;
        }
        if !d.resting.is_empty() {
            // not before somebody looks at it
            self.emit_status(doc);
            return;
        }
        let language = d.language();
        let path = d.path.clone();
        let wsl = nex_core::wsl::locate(&path).map(|(distro, _)| distro);
        // a file of a remote folder: the servers of its server, run there
        let ssh = nex_core::ssh::locate(&path);
        let mut resolved = match (&wsl, &ssh) {
            (Some(distro), _) => self.config.resolve_all_in_wsl(language, &distro.name),
            (None, Some((server, _))) => self.config.resolve_all_remote(language, server),
            (None, None) => self.config.resolve_all(language),
        };
        let folder = self.folders.holding(&path);
        // before anything is downloaded: a server runs what the project's
        // files say, such as build scripts and plugins
        if let Some((held, server)) = self.held_back(
            language,
            &path,
            folder.as_deref(),
            &mut resolved,
            wsl.is_some(),
            &ssh,
        ) {
            self.emit(Event::Untrusted {
                folder: held,
                server: server.clone(),
            });
            if resolved.is_empty() {
                let state = ServerState::Untrusted { server };
                if let Some(d) = self.docs.get_mut(&doc) {
                    d.failure = Some(state.clone());
                }
                self.emit(Event::Status { doc, state });
                return;
            }
        } else if resolved.is_empty() {
            if let Some((host, _)) = &ssh {
                let state = match self.missing_state(language, &path) {
                    ServerState::Missing { server, hint, .. } => ServerState::Missing {
                        hint: if host.is_container() {
                            format!(
                                "The file is in a dev container: install {server} there, in its image or with a feature or postCreateCommand of devcontainer.json. {hint}"
                            )
                        } else {
                            format!(
                            "The file is on {host}: install {server} there, on the PATH of your login shell. {hint}"
                        )
                        },
                        server,
                        installable: false,
                    },
                    other => other,
                };
                self.emit(Event::Status { doc, state });
                return;
            }
            if let Some(distro) = &wsl {
                // a file inside WSL needs the server installed there
                let state = match self.missing_state(language, &path) {
                    ServerState::Missing { server, hint, .. } => ServerState::Missing {
                        hint: format!(
                            "The file is in WSL: install {server} inside {} (in a WSL terminal). {hint}",
                            distro.name
                        ),
                        server,
                        installable: false,
                    },
                    other => other,
                };
                self.emit(Event::Status { doc, state });
                return;
            }
            let state = self.missing_state(language, &path);
            // the first time a file needs a missing server, offer it
            // (lsp.json's "auto_install": installed without a question, or
            // not at all)
            if let ServerState::Missing {
                server,
                installable: true,
                ..
            } = &state
            {
                if !self.installs.contains(server) {
                    match self.config.may_install(server) {
                        MayInstall::Yes => {
                            self.install(doc);
                            return;
                        }
                        MayInstall::Ask => self.ask_install(&server.clone()),
                        MayInstall::No => {}
                    }
                }
            }
            // one is installed but does not start: say why
            let failed = self
                .config
                .candidates(language)
                .into_iter()
                .find_map(|id| Some((self.errors.get(&id)?.clone(), id)))
                .map(|(error, server)| ServerState::Failed { server, error });
            let state = failed.unwrap_or(state);
            if let Some(d) = self.docs.get_mut(&doc) {
                d.failure = Some(state.clone());
            }
            self.emit(Event::Status { doc, state });
            return;
        }
        if wsl.is_none() && ssh.is_none() && self.allowed(&path, folder.as_deref()) {
            self.install_addons(language, &path, &resolved);
        }
        let library = folder.is_none() && ssh.is_none() && scope::is_library(&path);
        let mut conns = Vec::new();
        let mut failure = None;
        for (i, r) in resolved.iter().enumerate() {
            // a library's source, reached from a file: its server knows it
            let host = library.then(|| self.library_host(&r.id)).flatten();
            let scope = match host {
                Some(c) => Some(self.servers[&c].scope()),
                None => self.scope(r, &path, folder.as_deref(), wsl.is_some(), ssh.as_ref()),
            };
            let Some(scope) = scope else {
                continue;
            };
            let root = scope.root.clone();
            let existing = host.or_else(|| {
                self.servers
                    .iter()
                    .find(|(_, s)| s.id == r.id && s.root == root && s.single == scope.single)
                    .map(|(c, _)| *c)
            });
            let stopped = self.down.get(&(r.id.clone(), root.clone()));
            if let Some(error) = stopped.filter(|_| existing.is_none()) {
                if i == 0 {
                    failure = Some(ServerState::Failed {
                        server: r.id.clone(),
                        error: error.clone(),
                    });
                }
                continue;
            }
            let concrete;
            let r = match &r.launch {
                Launch::Extension { language } if existing.is_none() => {
                    match self.extension_launch(r, language, &root) {
                        Some(Ok(c)) => {
                            concrete = c;
                            &concrete
                        }
                        Some(Err(error)) => {
                            if i == 0 {
                                failure = Some(ServerState::Failed {
                                    server: r.id.clone(),
                                    error,
                                });
                            }
                            continue;
                        }
                        None => {
                            // the extension is being asked: wait for it
                            if i == 0 {
                                self.emit(Event::Status {
                                    doc,
                                    state: ServerState::Installing {
                                        server: r.id.clone(),
                                    },
                                });
                                return;
                            }
                            continue;
                        }
                    }
                }
                _ => r,
            };
            let local = wsl.is_none() && ssh.is_none();
            let mut r = r.clone();
            // a local Python project: the environment chosen for it
            let project = match path.parent() {
                Some(dir) if scope.single => dir,
                _ => root.as_path(),
            };
            match crate::python::for_root(&self.config.python, project) {
                Some(env) if language == "python" && local => crate::python::apply(&mut r, env),
                _ => {}
            }
            // and the Rust, Go or Java chosen for one of theirs
            let toolchain = Lang::of_language(language)
                .filter(|_| local)
                .and_then(|l| toolchain::for_root(&self.config.toolchains, l, project));
            if let Some(t) = toolchain {
                toolchain::apply(&mut r, t);
            }
            if scope.single {
                scope::for_single_files(&mut r);
            }
            // rust-analyzer loads what it is told to: this file's project
            let mut rust = None;
            if r.id == scope::RUST && host.is_none() && ssh.is_none() {
                let to = |p: &Path| match &wsl {
                    Some(d) => nex_core::wsl::linux_path(d, p),
                    None => Some(scope::plain(p).to_string_lossy().into_owned()),
                };
                let project = scope::rust_project(folder.as_deref(), &path);
                match existing {
                    Some(c) => self.load_rust(c, project, &to, local),
                    None => {
                        let mut load = RustLoad::new(&r, scope.single);
                        load.add(project, &to, local);
                        load.apply(&mut r);
                        rust = Some(load);
                    }
                }
            }
            let r = &r;
            let conn = match existing {
                Some(c) => c,
                None => match self.start(
                    r,
                    &scope,
                    wsl.as_ref(),
                    ssh.as_ref().map(|(s, _)| s),
                    scope.single.then_some(path.as_path()),
                    rust.as_ref(),
                ) {
                    Ok(c) => {
                        self.servers.get_mut(&c).expect("started").rust = rust;
                        c
                    }
                    Err(error) => {
                        if self.pass_over(&r.id.clone(), r.found.clone(), &error) {
                            // the next program or server, if there is one
                            return self.attach(doc);
                        }
                        if i == 0 {
                            failure = Some(ServerState::Failed {
                                server: r.id.clone(),
                                error,
                            });
                        }
                        continue;
                    }
                },
            };
            conns.push(conn);
        }
        if conns.is_empty() {
            let state = failure.unwrap_or_else(|| self.missing_state(language, &path));
            if let Some(d) = self.docs.get_mut(&doc) {
                d.failure = Some(state.clone());
            }
            self.emit(Event::Status { doc, state });
            return;
        }
        for &conn in &conns {
            let s = self.servers.get_mut(&conn).expect("server");
            s.docs.insert(doc);
        }
        let d = self.docs.get_mut(&doc).unwrap();
        d.servers = conns.clone();
        d.failure = failure;
        let keys: Vec<Key> = conns.iter().map(|c| self.servers[c].key()).collect();
        for conn in conns {
            if self.servers[&conn].phase == Phase::Running {
                self.open_waiting(conn);
            }
        }
        self.emit_status(doc);
        // the server has to know the unsaved text of the others it served
        self.wake(&keys);
    }

    /// Stops the servers nobody used for long. How long until the next one
    /// is due.
    #[cfg(not(target_arch = "wasm32"))]
    fn rest_unused(&mut self) -> Option<Duration> {
        let after = self.config.rest_after()?;
        let now = Instant::now();
        let mut next: Option<Duration> = None;
        let mut unused = Vec::new();
        for (conn, s) in &mut self.servers {
            if !s.rests || s.phase != Phase::Running {
                continue;
            }
            let used = s
                .docs
                .iter()
                .filter_map(|d| self.docs.get(d))
                .map(|d| d.used);
            let due = used.max().map_or(now, |u| u + after).max(s.awake_until);
            if now.saturating_duration_since(due) > OVERSLEPT {
                s.awake_until = now + GRACE.min(after);
            } else if due <= now {
                unused.push(*conn);
                continue;
            }
            let left = due.max(s.awake_until) - now;
            next = Some(next.map_or(left, |n| n.min(left)));
        }
        for conn in unused {
            self.rest(conn);
        }
        next
    }

    /// Stops server `conn` until one of its documents is looked at. What it
    /// reported stays on screen.
    #[cfg(not(target_arch = "wasm32"))]
    fn rest(&mut self, conn: u64) {
        let Some(mut s) = self.servers.remove(&conn) else {
            return;
        };
        for pending in std::mem::take(&mut s.pending).into_values() {
            self.unanswered(pending);
        }
        let key = s.key();
        let docs: Vec<DocId> = s.docs.iter().copied().collect();
        for doc in &docs {
            if let Some(d) = self.docs.get_mut(doc) {
                d.servers.retain(|c| *c != conn);
                d.diagnostics.retain(|(c, _), _| *c != conn);
                d.raw_diagnostics.retain(|(c, _), _| *c != conn);
                d.resting.push(key.clone());
                // the main server first
                let config = &self.config;
                d.resting.sort_by_key(|k| config.is_addon(&k.0));
            }
        }
        self.rested.insert(key, std::mem::take(&mut s.reported));
        self.end(conn, s);
        for doc in docs {
            self.emit_status(doc);
        }
    }

    /// Starts the servers of `doc` that rest; false when none does.
    fn wake_doc(&mut self, doc: DocId) -> bool {
        let keys = self.docs.get(&doc).map(|d| d.resting.clone());
        let keys = keys.unwrap_or_default();
        self.wake(&keys);
        !keys.is_empty()
    }

    /// Gives all documents whose servers `keys` rest their servers again.
    fn wake(&mut self, keys: &[Key]) {
        let mut docs: Vec<(bool, DocId)> = self
            .docs
            .iter()
            .filter(|(_, d)| d.resting.iter().any(|k| keys.contains(k)))
            // a library's source goes to the server of a project: that first
            .map(|(id, d)| (scope::is_library(&d.path), *id))
            .collect();
        if docs.is_empty() {
            return;
        }
        docs.sort_unstable();
        for (_, doc) in &docs {
            let Some(d) = self.docs.get_mut(doc) else {
                continue;
            };
            for key in std::mem::take(&mut d.resting) {
                self.forget_reported(&key);
            }
            // what they said is said again, if it still holds
            self.emit_diagnostics(*doc);
        }
        let before = std::mem::replace(&mut self.waking, true);
        for (_, doc) in docs {
            self.attach(doc);
        }
        self.waking = before;
    }

    /// Takes back what a server that rests reported.
    fn forget_reported(&mut self, key: &Key) {
        for path in self.rested.remove(key).into_iter().flatten() {
            self.emit(Event::FileDiagnostics {
                server: key.0.clone(),
                path,
                items: Vec::new(),
            });
        }
    }

    /// Whether `c` has to wait for servers that rested. Those that still
    /// rest are started for it.
    fn waits(&mut self, c: &Command) -> bool {
        let starting = |s: &Server| s.woken && s.phase == Phase::Starting;
        match c {
            Command::Query { doc, .. } => {
                self.wake_doc(*doc);
                let servers = self.docs.get(doc).into_iter().flat_map(|d| &d.servers);
                servers.filter_map(|c| self.servers.get(c)).any(starting)
            }
            Command::WillRename { from, .. } | Command::Renamed { from, .. } => {
                let around = |key: &Key, path: &Path| match key.2 {
                    true => path.starts_with(from),
                    false => from.starts_with(&key.1) || key.1.starts_with(from),
                };
                let mut keys: Vec<Key> = Vec::new();
                for d in self.docs.values() {
                    let of_doc = d.resting.iter().filter(|k| around(k, &d.path));
                    keys.extend(of_doc.cloned());
                }
                self.wake(&keys);
                let path = |d: &DocId| self.docs.get(d).map(|d| d.path.as_path());
                self.servers.values().filter(|s| starting(s)).any(|s| {
                    let key = s.key();
                    s.docs.iter().filter_map(path).any(|p| around(&key, p))
                })
            }
            _ => false,
        }
    }

    /// Goes on with what waited for servers, if they run now.
    #[cfg(not(target_arch = "wasm32"))]
    fn release(&mut self) {
        for c in std::mem::take(&mut self.held) {
            self.command(c);
        }
    }

    /// Whether servers may be downloaded for `path`: in an opened folder
    /// that is trusted, or for a file by itself.
    fn allowed(&self, path: &Path, folder: Option<&Path>) -> bool {
        folder.is_none() || self.config.trusts(path.parent().unwrap_or(path))
    }

    /// Takes the servers out of `resolved` that would work in a folder that
    /// is not trusted: that folder, and the first of them. NotepadEX's own
    /// engine takes the place of the main one. A server given a file by
    /// itself runs in an empty folder, where the project has no say.
    fn held_back(
        &self,
        language: &str,
        path: &Path,
        folder: Option<&Path>,
        resolved: &mut Vec<Resolved>,
        wsl: bool,
        ssh: &Option<(nex_core::ssh::Server, String)>,
    ) -> Option<(PathBuf, String)> {
        self.config.trust.as_ref()?;
        let dir = path.parent().unwrap_or(path);
        let trusted = self.config.trusts(dir);
        // the source of a library goes to the server of the project it was
        // reached from
        let library = folder.is_none() && ssh.is_none() && scope::is_library(path);
        let mut held = None;
        let main = resolved.first().filter(|r| !r.addon).map(|r| r.id.clone());
        resolved.retain(|r| {
            let program = matches!(r.launch, Launch::Process { .. } | Launch::Extension { .. });
            if !program || (library && self.library_host(&r.id).is_some()) {
                return true;
            }
            let Some(s) = self.scope(r, path, folder, wsl, ssh.as_ref()) else {
                return true;
            };
            if s.single && !dir.starts_with(&s.root) {
                return true;
            }
            // (the project may start above a folder that is trusted)
            let place = if !trusted {
                dir
            } else if !self.config.trusts(&s.root) {
                s.root.as_path()
            } else {
                return true;
            };
            held.get_or_insert_with(|| (place.to_path_buf(), r.id.clone()));
            false
        });
        // none is installed: it is not offered here either
        if resolved.is_empty() && held.is_none() && !self.allowed(path, folder) {
            if let ServerState::Missing { server, .. } = self.missing_state(language, path) {
                held = Some((dir.to_path_buf(), server));
            }
        }
        if held.is_some() && main.is_none_or(|m| resolved.first().is_none_or(|r| r.id != m)) {
            if let Some(own) = self.config.resolve_built_in(language) {
                resolved.insert(0, own);
            }
        }
        held
    }

    /// A running server `id` of this machine that a library's source file
    /// can go to, rather one of an opened folder.
    fn library_host(&self, id: &str) -> Option<u64> {
        self.servers
            .iter()
            .filter(|(_, s)| {
                s.id == id
                    && nex_core::ssh::locate(&s.root).is_none()
                    && nex_core::wsl::locate(&s.root).is_none()
            })
            .min_by_key(|(c, s)| (s.single, **c))
            .map(|(c, _)| *c)
    }

    /// Where server `r` runs for the file `path`, in the opened `folder`
    /// if one holds it; `None` when the server has no business there.
    fn scope(
        &self,
        r: &Resolved,
        path: &Path,
        folder: Option<&Path>,
        wsl: bool,
        ssh: Option<&(nex_core::ssh::Server, String)>,
    ) -> Option<Scope> {
        let whole = |root| Scope {
            root,
            single: false,
        };
        // the web app's documents are in an opened folder, or in none
        if cfg!(target_arch = "wasm32") {
            return Some(whole(folder.unwrap_or(Path::new("/")).to_path_buf()));
        }
        let dir = path.parent().unwrap_or(Path::new("/"));
        // a program that runs already, with its own project open
        if matches!(r.launch, Launch::Tcp(_)) {
            return Some(whole(find_root(path, &r.root_markers)));
        }
        let single = |root| Some(Scope { root, single: true });
        // no round trip to the server for what runs here
        if ssh.is_some() && r.launch == Launch::BuiltIn {
            return single(dir.to_path_buf());
        }
        // a Rust file in no Cargo project is on its own in a folder too:
        // rust-analyzer does not take such a file later on in a folder
        let alone = |f: &Path| {
            r.id == scope::RUST
                && ssh.is_none()
                && matches!(scope::rust_project(Some(f), path), RustProject::Detached(_))
        };
        let Some(folder) = folder.filter(|f| !alone(f)) else {
            if r.requires_marker {
                return None;
            }
            if wsl || ssh.is_some() {
                return single(dir.to_path_buf());
            }
            if self.needs_folder.contains(&r.id) {
                return Some(whole(find_root(path, &r.root_markers)));
            }
            // files with different Python environments or toolchains get
            // servers of their own
            let serves = |l: &str| servers::by_id(&r.id).is_some_and(|s| s.languages.contains(&l));
            let python =
                crate::python::project_of(&self.config.python, dir).filter(|_| serves("python"));
            let toolchain = || {
                let (_, lang) = toolchain::SERVERS.iter().find(|(id, _)| *id == r.id)?;
                toolchain::project_of(&self.config.toolchains, *lang, dir)
            };
            return single(match python.or_else(toolchain) {
                Some(project) => project.to_path_buf(),
                None => scope::empty_dir(self.config.install_dir.as_deref())
                    .unwrap_or_else(|| dir.to_path_buf()),
            });
        };
        match ssh {
            Some((server, remote)) => remote_root(folder, server, remote, r),
            None => scope::root_in(folder, path, &r.id, &r.root_markers, r.requires_marker),
        }
        .map(whole)
    }

    /// Has the rust-analyzer `conn` load `project` too.
    fn load_rust(
        &mut self,
        conn: u64,
        project: RustProject,
        to: &dyn Fn(&Path) -> Option<String>,
        local: bool,
    ) {
        let Some(s) = self.servers.get_mut(&conn) else {
            return;
        };
        let Some(load) = s.rust.as_mut() else { return };
        if !load.add(project, to, local) {
            return;
        }
        let settings = load.settings();
        // one that is still starting is sent its settings when it is up
        if s.phase == Phase::Running {
            let _ = s.conn.notify(
                "workspace/didChangeConfiguration",
                json!({"settings": settings}),
            );
        }
        s.settings = Some(settings);
        // (the shared process sees to that itself)
        s.reload = !s.is_shared();
    }

    /// Opens the documents that waited for server `conn` to be ready.
    fn open_waiting(&mut self, conn: u64) {
        let Some(s) = self.servers.get(&conn).filter(|s| !s.reload) else {
            return;
        };
        let docs: Vec<DocId> = s.docs.difference(&s.opened).copied().collect();
        for doc in docs {
            self.did_open(conn, doc);
        }
    }

    /// Notes that `program` of server `id` does not start, so the next one
    /// is tried. False when lsp.json or an extension chose the program:
    /// then its error is what the user needs to see.
    fn pass_over(&mut self, id: &str, program: Option<PathBuf>, error: &str) -> bool {
        self.errors.insert(id.to_string(), error.to_string());
        program.is_some_and(|p| self.config.broken.insert(p))
    }

    /// Offers `server`, once, if its installer can run here.
    fn ask_install(&mut self, server: &str) {
        let Some(spec) = servers::by_id(server).filter(|s| crate::install::can_install(s)) else {
            return;
        };
        if self.asked.insert(server.to_string()) {
            self.emit(Event::AskInstall {
                server: server.to_string(),
                offer: crate::install::offer(spec, self.config.install_dir.as_deref()),
            });
        }
    }

    fn install_answer(&mut self, server: &str, answer: Consent) {
        match answer {
            Consent::NotNow => {}
            Consent::Never => self.config.set_declined(server, true),
            Consent::Install => {
                let Some(spec) = servers::by_id(server) else {
                    return;
                };
                self.start_install(spec);
                let waiting: Vec<DocId> = self
                    .docs
                    .iter()
                    .filter(|(_, d)| d.servers.is_empty())
                    .filter(|(_, d)| {
                        matches!(self.missing_state(d.language(), &d.path),
                            ServerState::Missing { server: s, .. } if s == server)
                    })
                    .map(|(id, _)| *id)
                    .collect();
                for doc in waiting {
                    let server = server.to_string();
                    let state = ServerState::Installing { server };
                    self.emit(Event::Status { doc, state });
                }
            }
        }
    }

    /// Installs or offers the linters that `path`'s project is set up for
    /// and that are not installed yet.
    fn install_addons(&mut self, language: &str, path: &Path, resolved: &[Resolved]) {
        for id in self.config.candidates(language) {
            let Some(spec) = servers::by_id(&id).filter(|s| s.addon && s.install.downloads())
            else {
                continue;
            };
            let markers: Vec<String> = spec.root_markers.iter().map(|m| m.to_string()).collect();
            if resolved.iter().any(|r| r.id == id)
                || self.installs.contains(&id)
                || self
                    .config
                    .servers
                    .get(&id)
                    .is_some_and(|s| s.command.is_some())
                || match self.folders.holding(path) {
                    Some(f) => {
                        scope::root_in(&f, path, &id, &markers, spec.requires_marker).is_none()
                    }
                    None => spec.requires_marker,
                }
            {
                continue;
            }
            match self.config.may_install(&id) {
                MayInstall::Yes => self.start_install(spec),
                MayInstall::Ask => self.ask_install(&id),
                MayInstall::No => {}
            }
        }
    }

    /// Servers that never answered `initialize` are given up on.
    fn check_starting(&mut self) {
        let late: Vec<u64> = self
            .servers
            .iter()
            .filter(|(_, s)| s.phase == Phase::Starting && s.started.elapsed() > START_TIMEOUT)
            .map(|(c, _)| *c)
            .collect();
        for conn in late {
            let secs = START_TIMEOUT.as_secs();
            self.start_failed(conn, format!("no answer within {secs} seconds"));
        }
    }

    /// Server `conn` did not get as far as running.
    fn start_failed(&mut self, conn: u64, error: String) {
        let Some(s) = self.servers.get(&conn) else {
            return;
        };
        let (id, found) = (s.id.clone(), s.found.clone());
        let docs: Vec<DocId> = s.docs.iter().copied().collect();
        // perhaps it cannot do without a folder
        let retry = s.single
            && nex_core::ssh::locate(&s.root).is_none()
            && nex_core::wsl::locate(&s.root).is_none()
            && self.needs_folder.insert(id.clone());
        self.stop_server(conn);
        if retry {
            for doc in docs {
                self.attach(doc);
            }
            return;
        }
        let next = self.pass_over(&id, found, &error);
        for doc in docs {
            let Some(d) = self.docs.get_mut(&doc) else {
                continue;
            };
            if next {
                self.attach(doc);
            } else if self.config.is_addon(&id) && !d.servers.is_empty() {
                self.emit_status(doc);
            } else {
                let state = ServerState::Failed {
                    server: id.clone(),
                    error: error.clone(),
                };
                d.failure = Some(state.clone());
                self.emit(Event::Status { doc, state });
            }
        }
    }

    fn did_open(&mut self, conn: u64, doc: DocId) {
        let Some(d) = self.docs.get(&doc) else {
            return;
        };
        let Some(s) = self.servers.get_mut(&conn) else {
            return;
        };
        let _ = s.conn.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": d.uri,
                "languageId": servers::language_id(d.language, Some(&d.path)),
                "version": d.version,
                "text": d.text.get(),
            }}),
        );
        s.opened.insert(doc);
        if features::supports(&s.capabilities, "diagnosticProvider") {
            self.send_to(
                conn,
                doc,
                "textDocument/diagnostic",
                |uri| json!({"textDocument": {"uri": uri}}),
                Pending::PullDiagnostics { doc },
            );
        }
    }

    /// Starts the web worker of server `r`, or the built-in engine, as
    /// connection `id`.
    #[cfg(target_arch = "wasm32")]
    fn connect(&self, id: u64, r: &Resolved, scope: &Scope) -> Result<Connection, String> {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let inbound = move |m| {
            let _ = tx.send(Msg::In(m));
            wake();
        };
        match &r.launch {
            Launch::Worker(script) => crate::web::start(script, id, inbound)?,
            Launch::BuiltIn => {
                let keywords = self.config.keywords.as_ref().map(|k| k.0.clone());
                crate::web::start_built_in(id, keywords, inbound);
            }
            Launch::Sandboxed { extension, args } => {
                let root = (!scope.single).then_some(scope.root.as_path());
                crate::web::start_program(extension, args, &r.env, root, id, inbound);
            }
            _ => return Err(format!("{} does not run in the web app", r.id)),
        }
        Ok(Connection::to_worker(id))
    }

    /// What server `r` opens when it is fenced in (crate nex-fence): the
    /// opened folder its project is in, its own data, and the environment
    /// it was given. Without a folder, `beside` is the file it starts for:
    /// what lies next to that is read, such as the headers it includes.
    #[cfg(not(target_arch = "wasm32"))]
    fn needs(
        &self,
        r: &Resolved,
        root: &Path,
        vars: &crate::config::Vars,
        beside: Option<&Path>,
    ) -> nex_fence::Needs {
        let mut write = vec![root.to_path_buf(), vars.data_dir()];
        write.extend(self.folders.holding(&root.join("file")));
        // not all of Downloads or Documents
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let home = home.map(PathBuf::from).unwrap_or_default();
        let read = (beside.and_then(Path::parent).into_iter())
            .filter(|d| *d != home && d.parent() != Some(home.as_path()) && !home.starts_with(d))
            .map(Path::to_path_buf)
            .collect();
        nex_fence::Needs {
            write,
            read,
            tools: r.env.clone(),
            ..Default::default()
        }
    }

    /// The same for a server that runs on `on`, with the paths there.
    #[cfg(not(target_arch = "wasm32"))]
    fn needs_there(
        &self,
        r: &Resolved,
        root: &Path,
        vars: &crate::config::Vars,
        beside: Option<&Path>,
        on: &nex_core::ssh::Server,
    ) -> nex_fence::Needs {
        let there = |p: &Path| nex_core::there::path_on(on, p).map(PathBuf::from);
        let mut write = vec![root.to_path_buf()];
        write.extend(self.folders.holding(&root.join("file")));
        // (in WSL, which opens the files of Windows)
        let data = |a: &String| a.contains("${dataDir}");
        if matches!(&r.launch, Launch::Process { args, .. } if args.iter().any(data)) {
            write.push(vars.data_dir());
        }
        nex_fence::Needs {
            write: write.iter().filter_map(|p| there(p)).collect(),
            read: (beside.and_then(Path::parent).into_iter())
                .filter_map(there)
                .collect(),
            tools: r.env.clone(),
            ..Default::default()
        }
    }

    /// Runs server `r` (or reaches it over TCP) as connection `id`.
    /// The last of what it returns: it is shared with other windows.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    fn connect(
        &self,
        id: u64,
        r: &Resolved,
        root: &Path,
        single: bool,
        rust: Option<&RustLoad>,
        vars: &crate::config::Vars,
        wsl: Option<&nex_core::wsl::Distro>,
        ssh: Option<&nex_core::ssh::Server>,
        beside: Option<&Path>,
    ) -> Result<(Connection, Option<Tree>, bool), String> {
        // the built-in engine runs here and names files as NotepadEX does
        let here = r.launch == Launch::BuiltIn;
        let map = match (wsl, ssh) {
            _ if here => None,
            (Some(d), _) => Some(crate::uri::PathMap::Wsl(crate::uri::WslMap::new(d.clone()))),
            (None, Some(s)) => Some(crate::uri::PathMap::Ssh(crate::uri::SshMap::new(s.clone()))),
            (None, None) => None,
        };
        let inbound = {
            let tx = self.tx.clone();
            let (itx, irx) = channel::<Inbound>();
            std::thread::spawn(move || {
                while let Ok(m) = irx.recv() {
                    // the last lines a server printed say why it ended:
                    // they go first
                    if let Inbound::Closed { .. } = m {
                        let end = Instant::now() + Duration::from_millis(500);
                        while let Ok(line) =
                            irx.recv_timeout(end.saturating_duration_since(Instant::now()))
                        {
                            let _ = tx.send(Msg::In(line));
                        }
                    }
                    if tx.send(Msg::In(m)).is_err() {
                        return;
                    }
                }
            });
            itx
        };
        Ok(match &r.launch {
            Launch::Process { program, args } => {
                let options = r.initialization_options.as_ref().map(Value::to_string);
                if args
                    .iter()
                    .chain(&options)
                    .any(|a| a.contains("${dataDir}"))
                {
                    let dir = vars.data_dir();
                    std::fs::create_dir_all(&dir)
                        .map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
                }
                let args: &Vec<String> = &args.iter().map(|a| vars.fill_str(a)).collect();
                let needs = || self.needs(r, root, vars, beside);
                // (each window excludes other folders for its loose files)
                let shares = wsl.is_none() && ssh.is_none() && !(single && r.id == scope::RUST);
                if shares && nex_share::is_available() {
                    let join = share_join(r, program, args, root, single, rust, needs(), vars);
                    let stream = match share::join(&join) {
                        Ok(s) => Some(s),
                        Err(None) => None,
                        Err(Some(why)) => return Err(why),
                    };
                    if let Some(stream) = stream {
                        let read = stream.try_clone().map_err(|e| e.to_string())?;
                        let write = Box::new(share::Socket::buffered(stream));
                        let conn = Connection::new(id, Box::new(read), write, inbound, None);
                        return Ok((conn, None, true));
                    }
                }
                // cd <root> && exec env K=V program args
                let line = |program: &str, args: &[String]| {
                    let mut line = String::from("exec env");
                    let env = r.env.iter().map(|(k, v)| format!("{k}={v}"));
                    for word in env.chain([program.to_string()]).chain(args.iter().cloned()) {
                        line.push(' ');
                        line.push_str(&nex_core::ssh::quote(&word));
                    }
                    line
                };
                let there = program.to_string_lossy().replace('\\', "/");
                // the same within limits, when it has some there
                let limited = |server: &nex_core::ssh::Server, script: &str| {
                    let Some(fence) = crate::FENCE_THERE.get() else {
                        return Ok(None);
                    };
                    let needs = self.needs_there(r, root, vars, beside, server);
                    let kind = nex_fence::Kind::Server;
                    let script = fence(server, kind, &r.id, &r.id, &there, needs, script)?;
                    Ok::<_, String>(script.map(|s| {
                        let script = nex_core::there::sh(&s);
                        nex_core::ssh::login_shell(server, &script)
                    }))
                };
                let mut cmd = match wsl {
                    // over ssh, in the user's login shell there
                    None if ssh.is_some() => {
                        let server = ssh.unwrap();
                        let remote_root = nex_core::ssh::locate(root)
                            .map(|(_, p)| p)
                            .unwrap_or_default();
                        let script = nex_core::ssh::in_dir(&remote_root, &line(&there, args));
                        let script = limited(server, &script)?
                            .unwrap_or_else(|| nex_core::ssh::login_shell(server, &script));
                        nex_core::ssh::command(server, &script)
                    }
                    // wsl.exe -d <distro> --cd <root> -e env PATH=... program args
                    Some(d) => {
                        let linux_root = nex_core::wsl::linux_path(d, root);
                        // paths among the arguments (C:\x) as the distro names them
                        let args: Vec<String> = args
                            .iter()
                            .map(|a| {
                                let p = Path::new(a);
                                if a.get(1..2) == Some(":") || a.starts_with(r"\\") {
                                    nex_core::wsl::linux_path(d, p).unwrap_or_else(|| a.clone())
                                } else {
                                    a.clone()
                                }
                            })
                            .collect();
                        let server = nex_core::ssh::Server::wsl(d);
                        let folder = linux_root.as_deref().unwrap_or_default();
                        let script = nex_core::ssh::in_dir(folder, &line(&there, &args));
                        match limited(&server, &script)? {
                            Some(script) => nex_core::ssh::command(&server, &script),
                            None => nex_core::wsl::command(
                                &d.name,
                                linux_root.as_deref(),
                                &there,
                                &args,
                                &r.env,
                            ),
                        }
                    }
                    None => {
                        let mut cmd = nex_fence::command(
                            nex_fence::Kind::Server,
                            &r.id,
                            &r.id,
                            program,
                            &needs(),
                        )?;
                        cmd.args(args).current_dir(root);
                        for (k, v) in &r.env {
                            cmd.env(k, v);
                        }
                        cmd
                    }
                };
                cmd.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                crate::install::hide_console(&mut cmd);
                let mut tree = Tree::spawn(&mut cmd)
                    .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
                tree.watch(nex_helpers::Kind::LanguageServer, &r.id, Some(root));
                let child = tree.child();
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
                    Connection::new(id, Box::new(stdout), Box::new(stdin), inbound, map),
                    Some(tree),
                    false,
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
                    Connection::new(
                        id,
                        Box::new(read),
                        Box::new(share::Socket::buffered(stream)),
                        inbound,
                        None,
                    ),
                    None,
                    false,
                )
            }
            Launch::BuiltIn => {
                let keywords = self.config.keywords.as_ref().map(|k| k.0.clone());
                let (read, write) = crate::builtin::start(keywords).map_err(|e| e.to_string())?;
                (Connection::new(id, read, write, inbound, None), None, false)
            }
            Launch::Extension { .. } => {
                return Err(format!("{} has not been asked how to start", r.id));
            }
            Launch::Worker(_) => return Err(format!("{} runs in the web app only", r.id)),
        })
    }

    /// Starts server `r` for the folder of `scope`, or for single files;
    /// inside `wsl`'s distro when the folder is there.
    fn start(
        &mut self,
        r: &Resolved,
        scope: &Scope,
        wsl: Option<&nex_core::wsl::Distro>,
        ssh: Option<&nex_core::ssh::Server>,
        beside: Option<&Path>,
        rust: Option<&RustLoad>,
    ) -> Result<u64, String> {
        let root = scope.root.as_path();
        let id = self.next_conn;
        self.next_conn += 1;
        let root_uri = path_to_uri(root);
        let vars =
            crate::config::Vars::new(self.config.install_dir.as_deref(), &r.id, &root_uri, root);
        #[cfg(not(target_arch = "wasm32"))]
        let (conn, child, shared) =
            self.connect(id, r, root, scope.single, rust, &vars, wsl, ssh, beside)?;
        #[cfg(target_arch = "wasm32")]
        let conn = {
            let _ = (wsl, ssh, beside, rust);
            self.connect(id, r, scope)?
        };
        let conn = Arc::new(conn);
        let name = vars.fill_str("${rootName}");
        let mut capabilities = features::client_capabilities();
        if r.id == scope::RUST {
            // or it watches the folders itself, the excluded ones too, and
            // follows every link in them
            capabilities["workspace"]["didChangeWatchedFiles"] =
                json!({"dynamicRegistration": true});
        }
        let params = json!({
            // a browser has no processes, and a server elsewhere would
            // look for this process there, not find it and stop
            // (nor may one that is fenced in ask about it)
            "processId": if cfg!(target_arch = "wasm32")
                || ssh.is_some()
                || wsl.is_some()
                || nex_fence::is_fenced(nex_fence::Kind::Server, &r.id)
            {
                Value::Null
            } else {
                json!(std::process::id())
            },
            "clientInfo": {"name": "NotepadEX", "version": env!("CARGO_PKG_VERSION")},
            "rootUri": if scope.single { Value::Null } else { json!(root_uri) },
            "rootPath": if scope.single { Value::Null } else { json!(root) },
            "workspaceFolders": if scope.single {
                Value::Null
            } else {
                json!([{"uri": root_uri, "name": name}])
            },
            "initializationOptions": r.initialization_options.as_ref().map(|v| vars.fill(v)).unwrap_or(Value::Null),
            "capabilities": capabilities,
        });
        // When the server is gone already, its connection closes and says
        // so with what it printed.
        let mut pending = HashMap::new();
        if let Ok(init) = conn.request("initialize", params) {
            pending.insert(init, Pending::Initialize);
        }
        self.servers.insert(
            id,
            Server {
                id: r.id.clone(),
                root: root.to_path_buf(),
                single: scope.single,
                rust: None,
                reload: false,
                #[cfg(not(target_arch = "wasm32"))]
                link: shared.then(|| share::Link::new(&conn, &r.id, root)),
                conn,
                #[cfg(not(target_arch = "wasm32"))]
                child,
                phase: Phase::Starting,
                started: Instant::now(),
                rests: matches!(r.launch, Launch::Process { .. }),
                awake_until: Instant::now() + self.config.rest_after().unwrap_or_default(),
                woken: self.waking,
                reported: HashSet::new(),
                found: r.found.clone(),
                capabilities: Value::Null,
                legend: Legend::default(),
                settings: r.settings.as_ref().map(|v| vars.fill(v)),
                pending,
                docs: HashSet::new(),
                opened: HashSet::new(),
                watches_files: false,
                watched: Vec::new(),
                stderr: VecDeque::new(),
            },
        );
        Ok(id)
    }

    fn close(&mut self, doc: DocId) {
        let Some(d) = self.docs.remove(&doc) else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        crate::web::forget(&d.uri);
        self.groups.retain(|(g, _), _| *g != doc);
        for key in &d.resting {
            if !self.docs.values().any(|d| d.resting.contains(key)) {
                self.forget_reported(key);
            }
        }
        self.leave(doc, &d.uri, d.servers);
    }

    /// Closes `doc` in the servers `conns`.
    fn leave(&mut self, doc: DocId, uri: &str, conns: Vec<u64>) {
        for conn in conns {
            let Some(s) = self.servers.get_mut(&conn) else {
                continue;
            };
            s.docs.remove(&doc);
            if s.opened.remove(&doc) {
                let _ = s.conn.notify(
                    "textDocument/didClose",
                    json!({"textDocument": {"uri": uri}}),
                );
            }
            // the last document of a server takes it down
            if s.docs.is_empty() {
                self.stop_server(conn);
            }
        }
    }

    /// Takes `doc` from its servers, to give it to others.
    fn detach(&mut self, doc: DocId) {
        let Some(d) = self.docs.get_mut(&doc) else {
            return;
        };
        d.failure = None;
        d.diagnostics.clear();
        d.raw_diagnostics.clear();
        let conns = std::mem::take(&mut d.servers);
        let uri = d.uri.clone();
        self.leave(doc, &uri, conns);
        self.emit_diagnostics(doc);
    }

    fn stop_server(&mut self, conn: u64) {
        let Some(s) = self.servers.remove(&conn) else {
            return;
        };
        for doc in &s.docs {
            if let Some(d) = self.docs.get_mut(doc) {
                d.servers.retain(|c| *c != conn);
                d.diagnostics.retain(|(c, _), _| *c != conn);
                d.raw_diagnostics.retain(|(c, _), _| *c != conn);
            }
        }
        self.end(conn, s);
    }

    /// The servers of the web app have nothing to save: they just end.
    #[cfg(target_arch = "wasm32")]
    fn end(&mut self, conn: u64, s: Server) {
        crate::web::stop(conn);
        self.emit(Event::Stopped {
            server: s.id,
            exit: Exit::Clean(None),
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn end(&mut self, conn: u64, mut s: Server) {
        // The protocol wants an answer to `shutdown` before `exit`: servers
        // save their caches in between. One that is still starting, or that
        // already closed its output, has nothing to save.
        let running = s.phase == Phase::Running;
        let link = s.conn;
        let shared = s.link.is_some();
        let request = match link.request("shutdown", Value::Null) {
            Ok(id) if running => Some(id),
            _ => None,
        };
        let (answered, answer) = channel();
        let (exited, how) = channel();
        self.stopping.insert(
            conn,
            Stopping {
                conn: link.clone(),
                request: request.unwrap_or(-1),
                answered,
                exited,
            },
        );
        let (tx, quit, server) = (self.tx.clone(), self.quit.clone(), s.id);
        let mut tree = s.child.take();
        std::thread::spawn(move || {
            let until = |limit: Duration, done: &mut dyn FnMut() -> bool| -> bool {
                let end = Instant::now() + limit;
                loop {
                    if done() {
                        return true;
                    }
                    if Instant::now() >= end || quit.load(Ordering::Relaxed) {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            // (neocmakelsp leaves on `shutdown` without an answer)
            let clean = request.is_some()
                && until(SHUTDOWN_TIMEOUT, &mut || {
                    let left = tree
                        .as_mut()
                        .and_then(|t| t.try_wait().ok().flatten())
                        .is_some_and(|s| s.success());
                    left || answer.try_recv().is_ok()
                });
            let _ = link.notify("exit", Value::Null);
            let mut exit = Exit::Clean(None);
            if shared {
                // (ending what does not end is up to the other side)
                let gone = until(EXIT_TIMEOUT + DEAF_EXIT_TIMEOUT, &mut || {
                    how.try_recv().map(|e| exit = e).is_ok()
                });
                if !gone {
                    exit = Exit::Killed;
                }
            }
            link.close();
            let exit = match &mut tree {
                None => exit,
                Some(tree) => {
                    let limit = if clean {
                        EXIT_TIMEOUT
                    } else {
                        DEAF_EXIT_TIMEOUT
                    };
                    let mut status = None;
                    let gone = until(limit, &mut || {
                        status = tree.try_wait().ok().flatten();
                        status.is_some()
                    });
                    match status {
                        Some(s) if clean => Exit::Clean(s.code()),
                        _ if gone => Exit::Unanswered,
                        _ => Exit::Killed,
                    }
                }
            };
            // whatever it started goes with it
            drop(tree);
            let _ = tx.send(Msg::Stopped { conn, server, exit });
        });
    }

    /// Stops every server and waits for them, for a limited time.
    #[cfg(not(target_arch = "wasm32"))]
    fn shutdown(&mut self, rx: &Receiver<Msg>) {
        let conns: Vec<u64> = self.servers.keys().copied().collect();
        for conn in conns {
            self.stop_server(conn);
        }
        let mut deadline = Instant::now() + QUIT_TIMEOUT;
        while !self.stopping.is_empty() {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Msg::Stopped { conn, server, exit }) => {
                    self.stopping.remove(&conn);
                    self.emit(Event::Stopped { server, exit });
                }
                Ok(Msg::In(m)) => self.inbound(m),
                Ok(_) => {}
                // time is up: the rest is killed
                Err(RecvTimeoutError::Timeout) if !self.quit.load(Ordering::Relaxed) => {
                    self.quit.store(true, Ordering::Relaxed);
                    deadline = Instant::now() + Duration::from_secs(1);
                }
                Err(_) => return,
            }
        }
    }

    /// The process launch of extension server `r` in `root`: `None` while
    /// the extension is being asked (on a thread of its own, since it may
    /// download the server).
    fn extension_launch(
        &mut self,
        r: &Resolved,
        language: &str,
        root: &Path,
    ) -> Option<Result<Resolved, String>> {
        let key = (r.id.clone(), root.to_path_buf());
        match self.launches.get(&key) {
            Some(Some(Ok(l))) => {
                let mut env = l.env.clone();
                for (k, v) in &r.env {
                    if !env.iter().any(|(e, _)| e == k) {
                        env.push((k.clone(), v.clone()));
                    }
                }
                Some(Ok(Resolved {
                    #[cfg(not(target_arch = "wasm32"))]
                    launch: Launch::Process {
                        program: l.program.clone(),
                        args: l.args.clone(),
                    },
                    #[cfg(target_arch = "wasm32")]
                    launch: Launch::Sandboxed {
                        extension: l.program.to_string_lossy().into_owned(),
                        args: l.args.clone(),
                    },
                    initialization_options: r
                        .initialization_options
                        .clone()
                        .or_else(|| l.initialization_options.clone()),
                    settings: r.settings.clone().or_else(|| l.settings.clone()),
                    env,
                    ..r.clone()
                }))
            }
            Some(Some(Err(e))) => Some(Err(e.clone())),
            Some(None) => None,
            None => {
                let launcher = self.config.launcher.clone()?;
                self.launches.insert(key, None);
                let tx = self.tx.clone();
                let (server, language, root) =
                    (r.id.clone(), language.to_string(), root.to_path_buf());
                #[cfg(target_arch = "wasm32")]
                {
                    let wake = self.wake.clone();
                    let (s, r) = (server.clone(), root.clone());
                    let done = move |result| {
                        let _ = tx.send(Msg::Launched {
                            server: s,
                            root: r,
                            result,
                        });
                        wake();
                    };
                    (launcher.0).launch(&server, &language, &root, Box::new(done));
                }
                #[cfg(not(target_arch = "wasm32"))]
                std::thread::spawn(move || {
                    let result = launcher.0.launch(&server, &language, &root);
                    let _ = tx.send(Msg::Launched {
                        server,
                        root,
                        result,
                    });
                });
                None
            }
        }
    }

    fn install(&mut self, doc: DocId) {
        let Some(d) = self.docs.get(&doc) else { return };
        let state = self.missing_state(d.language(), &d.path);
        let ServerState::Missing {
            server,
            installable: true,
            ..
        } = state
        else {
            self.emit(Event::Status { doc, state });
            return;
        };
        if self.config.install_dir.is_none() {
            return;
        }
        let spec = servers::by_id(&server).expect("known server");
        self.emit(Event::Status {
            doc,
            state: ServerState::Installing {
                server: server.clone(),
            },
        });
        self.start_install(spec);
    }

    /// Runs the installer of `spec` on a thread, unless it runs already
    /// (then the documents wait for that one).
    fn start_install(&mut self, spec: &'static servers::ServerSpec) {
        let Some(dir) = self.config.install_dir.clone() else {
            return;
        };
        let server = spec.id.to_string();
        if !self.installing.insert(server.clone()) {
            return;
        }
        self.installs.insert(server.clone());
        self.config.set_declined(&server, false);
        // a new copy may work where the old one did not
        if let Some(own) = self.config.own_dir(spec.id) {
            self.config.broken.retain(|p| !p.starts_with(&own));
        }
        // (the web app has no folder to install to)
        #[cfg(target_arch = "wasm32")]
        let _ = dir;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let result = crate::install::install(spec, &dir);
                let _ = tx.send(Msg::Installed { server, result });
            });
        }
    }

    fn inbound(&mut self, m: Inbound) {
        // a server that is stopping: its answer to `shutdown` counts, and
        // some ask something themselves first and wait for a reply
        match &m {
            Inbound::Response { conn, id, .. } => {
                if let Some(s) = self.stopping.get(conn) {
                    if s.request == *id {
                        let _ = s.answered.send(());
                    }
                    return;
                }
            }
            Inbound::Request { conn, id, .. } => {
                if let Some(s) = self.stopping.get(conn) {
                    let _ = s.conn.respond_error(id.clone(), -32600, "shutting down");
                    return;
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Inbound::Notification {
                conn,
                method,
                params,
            } => {
                if let Some(s) = self.stopping.get(conn) {
                    if let Some(exit) = share::exited(method, params) {
                        let _ = s.exited.send(exit);
                    }
                    return;
                }
            }
            _ => {}
        }
        match m {
            Inbound::Response { conn, id, result } => self.response(conn, id, result),
            Inbound::Request {
                conn,
                id,
                method,
                params,
            } => self.server_request(conn, id, &method, params),
            Inbound::Notification {
                conn,
                method,
                params,
            } => self.notification(conn, &method, params),
            Inbound::Stderr { conn, line } => {
                if let Some(s) = self.servers.get_mut(&conn) {
                    s.stderr.push_back(line);
                    if s.stderr.len() > 100 {
                        s.stderr.pop_front();
                    }
                }
            }
            Inbound::Closed { conn } => {
                let Some(s) = self.servers.get_mut(&conn) else {
                    return;
                };
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let mut ending = s.child.as_ref().and_then(Tree::ending);
                    if let Some(link) = &s.link {
                        match &link.ended {
                            Some(e) if e.restart => {
                                return self.gone(conn, "it starts again".into(), true);
                            }
                            Some(e) => ending = e.ending.clone(),
                            // not the server crashed, but what it ran in
                            None => {
                                nex_share::failed();
                                return self.gone(conn, "the server stopped".into(), true);
                            }
                        }
                    }
                    if let Some(why) = ending {
                        return self.was_ended(conn, why);
                    }
                }
                let error = match last_words(s.stderr.iter()) {
                    w if w.is_empty() => "the server stopped".to_string(),
                    w => format!("the server stopped: {w}"),
                };
                if s.phase == Phase::Starting {
                    return self.start_failed(conn, error);
                }
                self.crashed(conn, error);
            }
        }
    }

    /// A server was ended for what it used, or by the user in Helper
    /// Programs.
    #[cfg(not(target_arch = "wasm32"))]
    fn was_ended(&mut self, conn: u64, why: nex_helpers::Ending) {
        use nex_helpers::Ending;
        let Some(s) = self.servers.get(&conn) else {
            return;
        };
        let key = (s.id.clone(), s.root.clone());
        let again = match why {
            Ending::Restart => true,
            Ending::Stopped => false,
            // a fresh start may do with less, but not for ever
            Ending::TooMuch { .. } | Ending::Scarce { .. } => self
                .cut_off
                .insert(key.clone(), Instant::now())
                .is_none_or(|t| t.elapsed() > CUT_OFF_WINDOW),
        };
        let error = format!("{why}. \"Language Server: Restart\" starts it again");
        if !again {
            self.down.insert(key, error.clone());
        }
        self.gone(conn, error, again);
    }

    /// A running server went away by itself: it is started again, unless
    /// that keeps happening.
    fn crashed(&mut self, conn: u64, error: String) {
        let Some(s) = self.servers.get(&conn) else {
            return;
        };
        let now = Instant::now();
        let crashes = self
            .crashes
            .entry((s.id.clone(), s.root.clone()))
            .or_default();
        crashes.retain(|t| now.duration_since(*t) < CRASH_WINDOW);
        crashes.push(now);
        let again = crashes.len() < MAX_CRASHES;
        self.gone(conn, error, again);
    }

    /// Forgets a server that ended; its documents get a new one if it is to
    /// start `again`.
    fn gone(&mut self, conn: u64, error: String, again: bool) {
        let Some(s) = self.servers.remove(&conn) else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        crate::web::stop(conn);
        // requests nobody will answer now
        for pending in s.pending.into_values() {
            self.unanswered(pending);
        }
        for doc in s.docs {
            let Some(d) = self.docs.get_mut(&doc) else {
                continue;
            };
            let was_main = d.servers.first() == Some(&conn);
            d.servers.retain(|c| *c != conn);
            d.diagnostics.retain(|(c, _), _| *c != conn);
            d.raw_diagnostics.retain(|(c, _), _| *c != conn);
            self.emit_diagnostics(doc);
            if again {
                self.attach(doc);
            } else if was_main {
                let state = ServerState::Failed {
                    server: s.id.clone(),
                    error: error.clone(),
                };
                if let Some(d) = self.docs.get_mut(&doc) {
                    d.failure = Some(state.clone());
                }
                self.emit(Event::Status { doc, state });
            } else {
                self.emit_status(doc);
            }
        }
    }

    /// Tells the editor that a request will get no answer.
    fn unanswered(&mut self, p: Pending) {
        match p {
            Pending::Initialize | Pending::Reload | Pending::PullDiagnostics { .. } => {}
            Pending::Completion { doc, request } => {
                self.completions(doc, request, Vec::new(), false);
            }
            Pending::CodeActions { doc, request } => self.actions(doc, request, Vec::new()),
            Pending::Hover { doc, request } => self.emit(Event::Hover {
                doc,
                request,
                text: None,
            }),
            Pending::Definition { doc, request } => self.emit(Event::Definition {
                doc,
                request,
                locations: Vec::new(),
            }),
            Pending::WillRename { request } => self.rename_edits(request, Default::default()),
            Pending::Entry {
                doc,
                request,
                index,
            } => self.entry(doc, request, index, None),
            Pending::Query { doc, request, .. }
            | Pending::Resolve { doc, request }
            | Pending::Execute { doc, request } => {
                self.answer(doc, request, Answer::Error("the server stopped".into()));
            }
        }
    }

    /// One server's completions: the lists of all go to the editor together.
    fn completions(
        &mut self,
        doc: DocId,
        request: u64,
        items: Vec<CompletionItem>,
        incomplete: bool,
    ) {
        let Some(g) = self.groups.get_mut(&(doc, request)) else {
            return;
        };
        g.incomplete |= incomplete;
        g.completions.extend(items);
        g.remaining -= 1;
        if g.remaining == 0 {
            let g = self.groups.remove(&(doc, request)).expect("group");
            self.emit(Event::Completion {
                doc,
                request,
                items: g.completions,
                incomplete: g.incomplete,
            });
        }
    }

    /// One server's code actions, merged the same way.
    fn actions(&mut self, doc: DocId, request: u64, actions: Vec<features::CodeAction>) {
        let Some(g) = self.groups.get_mut(&(doc, request)) else {
            return;
        };
        g.actions.extend(actions);
        g.remaining -= 1;
        if g.remaining == 0 {
            let mut g = self.groups.remove(&(doc, request)).expect("group");
            // preferred fixes first, otherwise in the servers' order
            g.actions.sort_by_key(|a| !a.preferred);
            self.answer(doc, request, Answer::CodeActions(g.actions));
        }
    }

    fn server_request(&mut self, conn: u64, id: Value, method: &str, params: Value) {
        let Some(s) = self.servers.get_mut(&conn) else {
            return;
        };
        let result = match method {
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
            "workspace/workspaceFolders" if s.single => Value::Null,
            "workspace/workspaceFolders" => {
                let uri = path_to_uri(&s.root);
                json!([{"uri": uri, "name": s.root.file_name()
                    .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()}])
            }
            "client/registerCapability" => {
                for r in params["registrations"].as_array().into_iter().flatten() {
                    let m = r["method"].as_str().unwrap_or_default();
                    if m == "workspace/didChangeWatchedFiles" {
                        s.watches_files = true;
                        s.watched.extend(watched_names(&r["registerOptions"]));
                    } else if let Some(key) = registered_capability(m) {
                        let options = match &r["registerOptions"] {
                            Value::Object(o) => Value::Object(o.clone()),
                            _ => json!(true),
                        };
                        if let Some(caps) = s.capabilities.as_object_mut() {
                            caps.insert(key.to_string(), options);
                        }
                        if key == "semanticTokensProvider" {
                            s.legend = Legend::from_capabilities(&s.capabilities);
                        }
                    }
                }
                let _ = s.conn.respond(id, Value::Null);
                // the editor hears what the documents' servers offer now
                let docs: Vec<DocId> = s.docs.iter().copied().collect();
                for doc in docs {
                    self.emit_status(doc);
                }
                return;
            }
            "client/unregisterCapability" => {
                for r in params["unregisterations"].as_array().into_iter().flatten() {
                    if let Some(key) = registered_capability(r["method"].as_str().unwrap_or("")) {
                        if let Some(caps) = s.capabilities.as_object_mut() {
                            caps.remove(key);
                        }
                    }
                }
                Value::Null
            }
            "workspace/semanticTokens/refresh"
            | "workspace/inlayHint/refresh"
            | "workspace/codeLens/refresh"
            | "workspace/foldingRange/refresh" => {
                let _ = s.conn.respond(id, Value::Null);
                self.later.refresh();
                return;
            }
            "workspace/diagnostic/refresh" => {
                let _ = s.conn.respond(id, Value::Null);
                for doc in &s.docs {
                    self.later.pull(*doc);
                }
                return;
            }
            "window/showMessageRequest" => {
                let offered = params["actions"].as_array().cloned().unwrap_or_default();
                let text = params["message"].as_str().unwrap_or_default().to_string();
                let server = s.id.clone();
                if offered.is_empty() {
                    let _ = s.conn.respond(id, Value::Null);
                    self.emit(Event::Message { server, text });
                    return;
                }
                let question = self.next_question;
                self.next_question += 1;
                let choices = offered
                    .iter()
                    .map(|a| a["title"].as_str().unwrap_or_default().to_string())
                    .collect();
                self.questions.insert(question, (conn, id, offered));
                self.emit(Event::Question {
                    question,
                    server,
                    text,
                    choices,
                });
                return;
            }
            "window/workDoneProgress/create" => Value::Null,
            "workspace/applyEdit" => {
                let edit = features::parse_workspace_edit(&params["edit"]);
                let label = params["label"].as_str().map(str::to_owned);
                let _ = s.conn.respond(id, json!({"applied": true}));
                self.emit(Event::ApplyEdit { label, edit });
                return;
            }
            "window/showDocument" => {
                let path = params["uri"].as_str().and_then(path_from_uri);
                let external = params["external"].as_bool() == Some(true);
                let ok = path.is_some() && !external;
                let _ = s.conn.respond(id, json!({"success": ok}));
                if let (Some(path), false) = (path, external) {
                    self.emit(Event::ShowDocument {
                        path,
                        selection: params.get("selection").map(parse_range),
                    });
                }
                return;
            }
            _ => {
                let _ = s.conn.respond_error(id, -32601, "method not found");
                return;
            }
        };
        let _ = s.conn.respond(id, result);
        if method == "workspace/configuration" && s.reload {
            // rust-analyzer goes on with the old list of excluded folders
            // otherwise; it answers at once, with nothing
            if let Ok(id) = s.conn.request("rust-analyzer/reloadWorkspace", Value::Null) {
                s.pending.insert(id, Pending::Reload);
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
                    if !s.capabilities.is_object() {
                        s.capabilities = json!({});
                    }
                    s.legend = Legend::from_capabilities(&s.capabilities);
                    s.phase = Phase::Running;
                    let _ = s.conn.notify("initialized", json!({}));
                    if let Some(settings) = &s.settings {
                        let _ = s.conn.notify(
                            "workspace/didChangeConfiguration",
                            json!({"settings": settings}),
                        );
                    }
                    let docs: Vec<DocId> = s.docs.iter().copied().collect();
                    self.open_waiting(conn);
                    for doc in docs {
                        self.emit_status(doc);
                    }
                }
                Err(error) => self.start_failed(conn, error),
            },
            Pending::Completion { doc, request } => {
                let v = result.unwrap_or(Value::Null);
                let list = v.get("items").unwrap_or(&v);
                let incomplete = v["isIncomplete"].as_bool() == Some(true);
                let resolvable =
                    s.capabilities["completionProvider"]["resolveProvider"].as_bool() == Some(true);
                let commands = &s.capabilities["executeCommandProvider"]["commands"];
                let items: Vec<CompletionItem> = list
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| {
                        let mut item = parse_completion(i, conn);
                        item.resolvable = resolvable;
                        // (others are commands of VS Code's)
                        item.command = item.command.filter(|c| {
                            commands
                                .as_array()
                                .is_some_and(|k| k.iter().any(|k| k == c.command.as_str()))
                        });
                        item
                    })
                    .collect();
                self.completions(doc, request, items, incomplete);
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
            Pending::Query {
                doc,
                request,
                query,
            } => {
                let answer = match result {
                    Ok(v) => {
                        let answer = query.answer(&v, conn, &s.legend);
                        if self.resolve_entries(conn, doc, request, &query, &v) {
                            return;
                        }
                        answer
                    }
                    Err(e) => Answer::Error(e),
                };
                self.answer(doc, request, answer);
            }
            Pending::WillRename { request } => {
                let edit = result
                    .map(|v| features::parse_workspace_edit(&v))
                    .unwrap_or_default();
                self.rename_edits(request, edit);
            }
            Pending::Entry {
                doc,
                request,
                index,
            } => self.entry(doc, request, index, result.ok().filter(Value::is_object)),
            Pending::CodeActions { doc, request } => {
                let actions: Vec<features::CodeAction> = result
                    .ok()
                    .and_then(|v| v.as_array().cloned())
                    .into_iter()
                    .flatten()
                    .map(|a| features::parse_code_action(&a, conn))
                    .collect();
                self.actions(doc, request, actions);
            }
            Pending::Resolve { doc, request } => match result {
                Ok(v) => {
                    let action = features::parse_code_action(&v, conn);
                    if action.edit.is_none() && action.command.is_none() {
                        self.answer(doc, request, Answer::Done);
                    } else {
                        self.run_action(doc, request, action);
                    }
                }
                Err(e) => self.answer(doc, request, Answer::Error(e)),
            },
            Pending::Execute { doc, request } => {
                let answer = match result {
                    Ok(_) => Answer::Done,
                    Err(e) => Answer::Error(e),
                };
                self.answer(doc, request, answer);
            }
            Pending::Reload => {
                s.reload = false;
                self.open_waiting(conn);
            }
            Pending::PullDiagnostics { doc } => {
                let Ok(v) = result else { return };
                if v["kind"].as_str() != Some("full") {
                    return;
                }
                let items = parse_diagnostics(&v["items"]);
                let server = s.id.clone();
                let Some(d) = self.docs.get_mut(&doc) else {
                    return;
                };
                let path = d.path.clone();
                d.diagnostics.insert((conn, true), items.clone());
                let raw = v["items"].as_array().cloned().unwrap_or_default();
                d.raw_diagnostics.insert((conn, true), raw);
                self.emit_diagnostics(doc);
                self.note_reported(conn, &path, &items);
                self.emit(Event::FileDiagnostics {
                    server,
                    path,
                    items,
                });
            }
        }
    }

    /// What the process that windows share says about server `conn`.
    #[cfg(not(target_arch = "wasm32"))]
    fn of_shared(&mut self, conn: u64, method: &str, params: Value) {
        let Some(s) = self.servers.get_mut(&conn) else {
            return;
        };
        let Some(link) = &mut s.link else { return };
        match link.heard(method, params) {
            share::News::None => {}
            share::News::Stderr(line) => self.inbound(Inbound::Stderr { conn, line }),
            share::News::Refresh => {
                for doc in &s.docs {
                    self.later.pull(*doc);
                }
                self.later.refresh();
            }
        }
    }

    fn note_reported(&mut self, conn: u64, path: &Path, items: &[Diagnostic]) {
        if let Some(s) = self.servers.get_mut(&conn) {
            if items.is_empty() {
                s.reported.remove(path);
            } else {
                s.reported.insert(path.to_path_buf());
            }
        }
    }

    fn notification(&mut self, conn: u64, method: &str, params: Value) {
        let Some(s) = self.servers.get(&conn) else {
            return;
        };
        let server = s.id.clone();
        #[cfg(not(target_arch = "wasm32"))]
        if method.starts_with(share::OWN) {
            return self.of_shared(conn, method, params);
        }
        match method {
            "textDocument/publishDiagnostics" => {
                let uri = params["uri"].as_str().unwrap_or_default();
                let path = path_from_uri(uri);
                let items = parse_diagnostics(&params["diagnostics"]);
                let find = |is: &dyn Fn(&Doc) -> bool| {
                    self.docs
                        .iter()
                        .find(|(_, d)| d.servers.contains(&conn) && is(d))
                        .map(|(id, _)| *id)
                };
                let doc = find(&|d| d.uri == uri)
                    .or_else(|| find(&|d| path.as_deref().is_some_and(|p| same_file(p, &d.path))));
                if let Some(doc) = doc {
                    let d = self.docs.get_mut(&doc).expect("doc");
                    d.diagnostics.insert((conn, false), items.clone());
                    let raw = params["diagnostics"].as_array().cloned();
                    d.raw_diagnostics
                        .insert((conn, false), raw.unwrap_or_default());
                    self.emit_diagnostics(doc);
                }
                if let Some(path) = path {
                    self.note_reported(conn, &path, &items);
                    self.emit(Event::FileDiagnostics {
                        server,
                        path,
                        items,
                    });
                }
            }
            // Vue's server asks the editor to pass this on to a TypeScript
            // server with Vue's plugin, and waits for the answer. There is
            // none here: with "nothing" it does what it can by itself.
            "tsserver/request" => {
                let asked = params.as_array().into_iter().flatten();
                let answers: Vec<Value> = asked.map(|r| json!([r[0], null])).collect();
                if let Some(s) = self.servers.get(&conn) {
                    let _ = s.conn.notify("tsserver/response", json!(answers));
                }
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
                // a server that finished indexing knows more now
                if message.is_none() {
                    self.later.refresh();
                } else {
                    let now = Instant::now();
                    let shown = self.progress.get(&server);
                    if shown.is_some_and(|t| now.duration_since(*t) < PROGRESS_EVERY) {
                        return;
                    }
                    self.progress.insert(server.clone(), now);
                }
                self.emit(Event::Progress { server, message });
            }
            // rust-analyzer finds nothing in a file until its project is
            // loaded, and does not always ask to be asked again
            "experimental/serverStatus" => {
                if params["quiescent"].as_bool() == Some(true) {
                    for doc in &s.docs {
                        self.later.pull(*doc);
                    }
                }
            }
            "window/showMessage" if params["type"].as_u64().is_some_and(|t| t <= 2) => {
                let text = params["message"].as_str().unwrap_or_default().to_string();
                self.emit(Event::Message { server, text });
            }
            _ => {}
        }
    }
}

/// What the server is asked for with in the process windows share.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn share_join(
    r: &Resolved,
    program: &Path,
    args: &[String],
    root: &Path,
    single: bool,
    rust: Option<&RustLoad>,
    needs: nex_fence::Needs,
    vars: &crate::config::Vars,
) -> share::Join {
    let merges = rust.is_some();
    let options = r.initialization_options.as_ref().map(|v| vars.fill(v));
    let settings = r.settings.as_ref().map(|v| vars.fill(v));
    // (each window adds the projects of its files to those)
    let own = rust.is_none().then_some((&options, &settings));
    let about = (single, own, rust.map(RustLoad::base));
    let server = share::ServerToRun {
        id: &r.id,
        program,
        args,
        env: &r.env,
        root,
    };
    share::Join::new(server, needs, merges, settings.clone(), &about)
}

/// `TextDocumentSyncKind`: 0 none, 1 full, 2 incremental.
pub(crate) fn sync_kind(caps: &Value) -> u64 {
    let s = &caps["textDocumentSync"];
    s.as_u64()
        .or_else(|| s["change"].as_u64())
        .unwrap_or(if s.is_null() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_a_server_ended_leaves_out_the_stack_trace() {
        let lines = [
            "Exception in thread \"main\" java.lang.Error: no Java",
            "\tat a.B.c(B.java:1)",
            "\tat a.B.d(B.java:2)",
            "",
        ]
        .map(String::from);
        assert_eq!(
            last_words(lines.iter()),
            "Exception in thread \"main\" java.lang.Error: no Java"
        );
        assert_eq!(last_words([" a".to_string()].iter()), " a");
        assert_eq!(last_words([].iter()), "");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_is_known_by_the_path_behind_a_link() {
        let dir = std::env::temp_dir().join(format!("nex-lsp-link-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::fs::write(dir.join("real/a.txt"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        assert!(same_file(&dir.join("real/a.txt"), &dir.join("link/a.txt")));
        assert!(!same_file(&dir.join("real/a.txt"), &dir.join("link/b.txt")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
            markup_to_text(&json!({"kind": "markdown",
                "value": "a ![Baseline](data:image/svg+xml;base64,AAA) b [x](y) ![z](w)"})),
            "a  b [x](y) ![z](w)"
        );
        assert_eq!(
            markup_to_text(&json!(["a", {"language": "c", "value": "int"}])),
            "a\n\nint"
        );
    }

    #[test]
    fn completion_items() {
        let c = parse_completion(
            &json!({
                "label": "push", "kind": 2, "insertTextFormat": 2,
                "textEdit": {"range": {"start": {"line": 1, "character": 4},
                                       "end": {"line": 1, "character": 6}},
                             "newText": "push(${1:value})"}
            }),
            1,
        );
        assert_eq!(c.insert_text, "push(value)");
        assert_eq!(c.caret, Some(5));
        assert_eq!(
            c.range.unwrap().start,
            Position {
                line: 1,
                character: 4
            }
        );
        let c = parse_completion(&json!({"label": "x"}), 1);
        assert_eq!(c.insert_text, "x");
    }

    #[test]
    fn incremental_changes() {
        let c = incremental_change("ab\ncd", "ab\nxcd");
        assert_eq!(c["range"]["start"], json!({"line": 1, "character": 0}));
        assert_eq!(c["range"]["end"], json!({"line": 1, "character": 0}));
        assert_eq!(c["text"], "x");
        // CRLF counts as one break, the emoji as two units
        let c = incremental_change("😀\r\nab", "😀\r\nb");
        assert_eq!(c["range"]["start"], json!({"line": 1, "character": 0}));
        assert_eq!(c["range"]["end"], json!({"line": 1, "character": 1}));
        assert_eq!(c["text"], "");
        let c = incremental_change("x😀", "x😀y");
        assert_eq!(c["range"]["start"], json!({"line": 0, "character": 3}));
        // never splits a CRLF
        let c = incremental_change("a\r\nb", "a\rz\nb");
        assert_eq!(c["range"]["start"]["line"], 0);
        assert_eq!(c["text"], "\rz\n");
        let c = incremental_change("same", "same");
        assert_eq!(c["text"], "");
        // a lone CR breaks a line too
        assert_eq!(
            lsp_pos("a\rb", 3),
            Position {
                line: 1,
                character: 1
            }
        );
        assert_eq!(
            lsp_pos("a\r\nb", 2),
            Position {
                line: 0,
                character: 1
            }
        );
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
