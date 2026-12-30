//! Beyond Notepad++: Run > HTTP Client, as the REST Client of VS Code and
//! the HTTP Client of the JetBrains IDEs have it. The requests of a
//! `.http` or `.rest` file (crate `nex-http` reads them) are sent from the
//! editor, and the answer shows beside them (crate::http_panel).
//!
//! * The ▶ in the margin, or Send HTTP Request (Ctrl+Shift+Enter, the
//!   key of Run Cell or Selection), sends the request at the caret; Send All goes through the file from the top
//!   and stops at a request that gets no answer.
//! * `{{variables}}` come from the file, the chosen environment
//!   (`http-client.env.json` and `http-client.private.env.json`, looked
//!   for from the document's folder up), the system and the responses to
//!   requests with a `# @name`.
//! * The history keeps the last [`MAX_HISTORY`] requests between runs:
//!   when, what address and how it went. Never headers, bodies or
//!   secrets: what private variables stood for is not written down.
//!   Responses are kept while NotepadEX runs.
//! * Copy Request as cURL, and Paste cURL as HTTP Request. A `curl`
//!   command in a `.http` file can be sent as it is, too.
//!
//! * WebSockets stay open for more messages, typed in the panel, and gRPC
//!   services are called with JSON (crate::http_net).
//! * Scripts before a request and on its response (`> {% … %}`, crate
//!   `nex-http`) set variables and check the answers; the panel's Tests
//!   page has the results.

use crate::app::App;
use crate::editor::{AnnotationLook, AnnotationRun, PluginDecor};
use crate::http_net::{Call, Client};
use crate::http_script::Running;
use nex_core::{Document, LineMark};
use nex_http::script::{Code, Done, Input, Test};
use nex_http::vars::{Environments, Host, Scope};
use nex_http::{Exchange, HttpFile, Kind, Prepared, Script};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const TITLE: &str = "HTTP Client";
pub const PANEL_TITLE: &str = "HTTP Response";

pub const CMD_SEND: i32 = 917_100;
pub const CMD_SEND_ALL: i32 = 917_101;
pub const CMD_CANCEL: i32 = 917_102;
pub const CMD_PANEL: i32 = 917_103;
pub const CMD_COPY_CURL: i32 = 917_104;
pub const CMD_PASTE_CURL: i32 = 917_105;
pub const CMD_ENVIRONMENTS: i32 = 917_106;
pub const CMD_PRIVATE_ENVIRONMENTS: i32 = 917_107;
pub const CMD_NEW: i32 = 917_108;
pub const CMD_CLEAR_COOKIES: i32 = 917_109;

pub fn handles(id: i32) -> bool {
    (CMD_SEND..=CMD_CLEAR_COOKIES).contains(&id)
}

/// Run > HTTP Client: title and command; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("New HTTP Request", CMD_NEW),
    ("Send HTTP Request", CMD_SEND),
    ("Send All Requests in File", CMD_SEND_ALL),
    ("Cancel HTTP Requests", CMD_CANCEL),
    ("", 0),
    ("HTTP Response and History", CMD_PANEL),
    ("", 0),
    ("Copy Request as cURL", CMD_COPY_CURL),
    ("Paste cURL as HTTP Request", CMD_PASTE_CURL),
    ("", 0),
    ("Edit HTTP Environments", CMD_ENVIRONMENTS),
    ("Edit Private HTTP Environments", CMD_PRIVATE_ENVIRONMENTS),
    ("Clear HTTP Cookies", CMD_CLEAR_COOKIES),
];

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        // the browser keeps the web app's cookies
        .filter(|(_, id)| *id != 0 && !(crate::platform::IS_WEB && *id == CMD_CLEAR_COOKIES))
        .map(|(t, id)| (format!("{TITLE}: {t}"), *id))
}

/// The items of Run > HTTP Client.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    for (title, id) in MENU {
        if *id == 0 {
            ui.separator();
            continue;
        }
        if crate::platform::IS_WEB && *id == CMD_CLEAR_COOKIES {
            continue;
        }
        let open = *id == CMD_PANEL && app.panels.is_open(crate::panels::Panel::Http);
        let title = if open {
            format!("✔ {title}")
        } else {
            title.to_string()
        };
        let mut button = egui::Button::new(title);
        // in a .http file, Run Cell or Selection sends
        let key = app.shortcut_text(*id).or_else(|| {
            (*id == CMD_SEND)
                .then(|| app.shortcut_text(crate::repl::CMD_REPL_RUN))
                .flatten()
        });
        if let Some(s) = key {
            button = button.shortcut_text(s);
        }
        if ui.add_enabled(enabled(app, *id), button).clicked() {
            *clicked = Some(*id);
        }
    }
}

fn enabled(app: &App, id: i32) -> bool {
    match id {
        CMD_SEND | CMD_SEND_ALL | CMD_COPY_CURL => active(app).is_some_and(|di| is_http(app, di)),
        CMD_CANCEL => app.http.busy(),
        _ => true,
    }
}

/// The document of the active tab.
fn active(app: &App) -> Option<usize> {
    let last = app.tabs.len().checked_sub(1)?;
    Some(crate::views::document_index(app, app.active.min(last)))
}

pub fn is_http(app: &App, di: usize) -> bool {
    crate::lsp::language_of(app, di).name == "http"
}

// ---- state --------------------------------------------------------------------

/// The most requests the history keeps, and the most it keeps the
/// responses of.
const MAX_HISTORY: usize = 200;
const MAX_RESPONSES: usize = 30;
const MAX_RESPONSE_BYTES: usize = 100 * 1024 * 1024;
const CONFIG: &str = "http-client.json";

/// A request that was sent.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub id: u64,
    /// Unix time in seconds.
    pub when: i64,
    pub method: String,
    /// The address, without secrets.
    pub url: String,
    pub file: Option<PathBuf>,
    /// Its `# @name`.
    pub name: Option<String>,
    pub env: Option<String>,
    pub status: u16,
    pub error: Option<String>,
    pub millis: u64,
    pub size: usize,
    /// The status code of a gRPC call.
    pub grpc: Option<u32>,
    /// How many tests its scripts have, and how many of them passed.
    pub tests: usize,
    pub passed: usize,
    /// While NotepadEX runs: the tests, what the scripts said, and what is
    /// wrong with a script.
    pub results: Vec<Test>,
    pub log: Vec<String>,
    pub script_error: Option<String>,
    /// What to say about it besides: parts that are left out.
    pub notes: Vec<String>,
    /// While NotepadEX runs.
    pub exchange: Option<Arc<Exchange>>,
    /// Not written down: from a password-protected document.
    pub secret: bool,
}

impl Entry {
    pub fn ok(&self) -> bool {
        self.answered_well() && self.script_error.is_none() && self.passed == self.tests
    }

    fn answered_well(&self) -> bool {
        self.error.is_none()
            && (100..400).contains(&self.status)
            && self.grpc.unwrap_or(0) == 0
            && self
                .exchange
                .as_ref()
                .is_none_or(|x| x.response.trouble.is_none())
    }

    /// `200 OK`, or that it failed.
    pub fn outcome(&self) -> String {
        if self.error.is_some() {
            return crate::native_lang::ui("Failed").into_owned();
        }
        if let Some(code) = self.grpc {
            return format!("{code} {}", nex_http::grpc_code(code));
        }
        if self.method == "WEBSOCKET" && self.status == 101 {
            return crate::native_lang::ui("Closed").into_owned();
        }
        let said = self
            .exchange
            .as_ref()
            .map(|x| x.response.reason.clone())
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| nex_http::format::reason(self.status).to_string());
        format!("{} {said}", self.status).trim_end().to_string()
    }

    /// `3 of 4 tests passed`
    pub fn tests_said(&self) -> Option<String> {
        if self.script_error.is_some() {
            return Some(crate::native_lang::ui("a script failed").into_owned());
        }
        match (self.passed, self.tests) {
            (_, 0) => None,
            (1, 1) => Some("1 test passed".into()),
            (p, t) if p == t => Some(format!("{t} tests passed")),
            (p, t) => Some(format!("{p} of {t} tests passed")),
        }
    }

    /// Takes in what scripts did.
    fn ran(&mut self, done: &Done) {
        self.tests += done.tests.len();
        self.passed += done.tests.iter().filter(|t| t.error.is_none()).count();
        self.results.extend(done.tests.iter().cloned());
        self.log.extend(done.log.iter().cloned());
        if self.script_error.is_none() {
            self.script_error.clone_from(&done.error);
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "when": self.when, "method": self.method, "url": self.url,
            "file": self.file, "name": self.name, "env": self.env,
            "status": self.status, "failed": self.error.is_some(), "millis": self.millis, "size": self.size,
            "grpc": self.grpc, "tests": self.tests, "passed": self.passed,
        })
    }

    fn from_json(v: &Value) -> Option<Entry> {
        let text = |k: &str| v[k].as_str().map(str::to_string);
        Some(Entry {
            when: v["when"].as_i64()?,
            method: text("method")?,
            url: text("url")?,
            file: text("file").map(PathBuf::from),
            name: text("name"),
            env: text("env"),
            status: v["status"].as_u64()? as u16,
            // why it failed may quote what was sent: not written down
            error: (v["failed"] == true).then(|| "The request failed.".to_string()),
            millis: v["millis"].as_u64().unwrap_or(0),
            size: v["size"].as_u64().unwrap_or(0) as usize,
            grpc: v["grpc"].as_u64().map(|c| c as u32),
            tests: v["tests"].as_u64().unwrap_or(0) as usize,
            passed: v["passed"].as_u64().unwrap_or(0) as usize,
            ..Default::default()
        })
    }
}

/// How the last request of a line went, shown after the line.
struct Badge {
    mark: LineMark,
    /// The number of the request that is on its way.
    pending: u64,
    /// The history entry, once it ended.
    entry: Option<u64>,
}

/// A request on its way.
pub struct Pending {
    pub id: u64,
    tab: u64,
    pub label: String,
    file: Arc<HttpFile>,
    /// Which one of the file.
    ri: usize,
    /// Of Send All: a WebSocket ends after its messages.
    all: bool,
    pub entry: Entry,
    /// What `request.variables` holds.
    variables: Map<String, Value>,
    request: Prepared,
    /// A WebSocket that was told to close.
    pub closing: bool,
    pub stage: Stage,
}

/// Where a request is.
pub enum Stage {
    /// Between two of the others.
    Ready,
    /// Its scripts run before it is sent.
    Before(Running),
    Sent(Call),
    /// Its scripts look at the response.
    After(Running),
}

impl Pending {
    /// The call of an open WebSocket.
    pub fn open(&self) -> Option<&Call> {
        match &self.stage {
            Stage::Sent(c) if c.open => Some(c),
            _ => None,
        }
    }

    /// The call, when it has messages to show or takes some.
    pub fn live(&self) -> Option<&Call> {
        match &self.stage {
            Stage::Sent(c) if c.open || !c.messages.is_empty() => Some(c),
            _ => None,
        }
    }
}

/// Send All: the requests still to send.
struct Queue {
    tab: u64,
    file: Arc<HttpFile>,
    marks: Vec<LineMark>,
    next: VecDeque<usize>,
}

/// The environments of a folder, read again now and then.
#[derive(Default)]
pub struct EnvCache {
    tab: u64,
    look: crate::drives::Look<Vec<String>>,
    pub names: Vec<String>,
}

#[derive(Default)]
pub struct HttpClient {
    loaded: bool,
    client: Client,
    /// The chosen environment.
    pub env: Option<String>,
    pub envs: EnvCache,
    /// Each tab's requests, and the revision they are of.
    files: HashMap<u64, (u64, Arc<HttpFile>)>,
    /// The last exchange of each named request, by tab.
    named: HashMap<(u64, String), Arc<Exchange>>,
    /// `client.global` of the scripts, while NotepadEX runs.
    pub globals: Map<String, Value>,
    pub pending: Vec<Pending>,
    queue: Option<Queue>,
    badges: HashMap<u64, Vec<Badge>>,
    /// The latest last.
    pub history: Vec<Entry>,
    next_id: u64,
    pub panel: crate::http_panel::PanelState,
}

impl HttpClient {
    pub fn busy(&self) -> bool {
        !self.pending.is_empty() || self.queue.is_some()
    }

    pub fn entry(&self, id: u64) -> Option<&Entry> {
        self.history.iter().rev().find(|e| e.id == id)
    }

    /// Reads the history and the environment of the last run.
    pub fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let Some(v) =
            crate::app::read_config(CONFIG).and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return;
        };
        self.env = v["environment"].as_str().map(str::to_string);
        for e in v["history"].as_array().into_iter().flatten() {
            if let Some(mut e) = Entry::from_json(e) {
                self.next_id += 1;
                e.id = self.next_id;
                self.history.push(e);
            }
        }
    }

    pub fn save(&self) {
        let history: Vec<Value> = self
            .history
            .iter()
            .filter(|e| !e.secret)
            .map(Entry::to_json)
            .collect();
        let v = json!({ "environment": self.env, "history": history });
        if let Ok(text) = serde_json::to_string_pretty(&v) {
            let _ = crate::app::write_config(CONFIG, &text);
        }
    }

    /// Puts a request that ended in the history: its number there.
    fn record(&mut self, mut e: Entry) -> u64 {
        self.next_id += 1;
        e.id = self.next_id;
        self.history.push(e);
        let extra = self.history.len().saturating_sub(MAX_HISTORY);
        self.history.drain(..extra);
        // the responses of the latest only
        let (mut kept, mut bytes) = (0, 0);
        for e in self.history.iter_mut().rev() {
            let Some(x) = &e.exchange else {
                continue;
            };
            kept += 1;
            bytes += x.response.body.len() + x.request.body.len();
            if kept > 1 && (kept > MAX_RESPONSES || bytes > MAX_RESPONSE_BYTES) {
                e.exchange = None;
            }
        }
        self.save();
        self.next_id
    }
}

// ---- the machine ----------------------------------------------------------------

pub(crate) fn now_ms() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64)
    }
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as i64
    }
}

/// Seconds the local time is ahead of UTC (zones differ by quarters of
/// an hour).
pub fn utc_offset() -> i64 {
    let ahead = crate::platform::clock_secs() - now_ms() / 1000;
    (ahead as f64 / 900.0).round() as i64 * 900
}

/// What the variables of a document need: its folder, and in the web app
/// the open documents in place of files.
#[derive(Clone)]
struct Machine {
    dir: Option<PathBuf>,
    open: Vec<(String, Vec<u8>)>,
}

impl Machine {
    fn of(app: &App, di: usize) -> Machine {
        let open = if crate::platform::IS_WEB {
            app.tabs
                .iter()
                .map(|t| (t.name(), t.doc.text().into_bytes()))
                .collect()
        } else {
            Vec::new()
        };
        Machine {
            dir: folder(app, di),
            open,
        }
    }

    /// A file of this name in the document's folder or above it.
    fn nearest(&self, names: &[&str]) -> Option<PathBuf> {
        self.dir
            .as_deref()?
            .ancestors()
            .find(|d| names.iter().any(|n| d.join(n).is_file()))
            .map(Path::to_path_buf)
    }

    fn opened(&self, name: &str) -> Option<&[u8]> {
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
        self.open
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, b)| b.as_slice())
    }
}

impl Host for Machine {
    fn now_ms(&self) -> i64 {
        now_ms()
    }

    fn utc_offset(&self) -> i64 {
        utc_offset()
    }

    fn random(&self, buf: &mut [u8]) {
        #[cfg(not(target_arch = "wasm32"))]
        getrandom::fill(buf).expect("the operating system provides randomness");
        #[cfg(target_arch = "wasm32")]
        for b in buf {
            *b = (js_sys::Math::random() * 256.0) as u8;
        }
    }

    fn process_env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn dotenv(&self, name: &str) -> Option<String> {
        if let Some(b) = self.opened(".env") {
            return nex_http::vars::dotenv(&String::from_utf8_lossy(b), name);
        }
        let text = std::fs::read_to_string(self.nearest(&[".env"])?.join(".env")).ok()?;
        nex_http::vars::dotenv(&text, name)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        if crate::platform::IS_WEB {
            return self.opened(path).map(<[u8]>::to_vec).ok_or_else(|| {
                format!("Open {path} in a tab: the web app sends the text of open documents.")
            });
        }
        let p = Path::new(path);
        let full = match &self.dir {
            _ if p.is_absolute() => p.to_path_buf(),
            Some(d) => d.join(p),
            None => {
                return Err(format!(
                    "Save the document first: \"{path}\" is looked for beside it."
                ))
            }
        };
        std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))
    }
}

/// The folder a document's files are looked for in: its own, or for one
/// not saved yet the first of the Explorer.
fn folder(app: &App, di: usize) -> Option<PathBuf> {
    if crate::platform::IS_WEB {
        return None;
    }
    match &app.tabs[di].doc.path {
        Some(p) => p.parent().map(Path::to_path_buf),
        None => app.panels.folders.first().cloned(),
    }
}

const PUBLIC: &str = "http-client.env.json";
const PRIVATE: &str = "http-client.private.env.json";

fn environments(m: &Machine) -> Result<Environments, String> {
    let Some(dir) = &m.dir else {
        return environments_near(m);
    };
    let asked = m.clone();
    crate::drives::ask(dir, move || environments_near(&asked))
        .unwrap_or_else(|| Err(crate::drives::silent(dir)))
}

fn environments_near(m: &Machine) -> Result<Environments, String> {
    let mut envs = Environments::default();
    let dir = m.nearest(&[PUBLIC, PRIVATE]);
    for (name, private) in [(PUBLIC, false), (PRIVATE, true)] {
        let text = match (m.opened(name), &dir) {
            (Some(b), _) => String::from_utf8_lossy(b).into_owned(),
            (None, Some(d)) => match std::fs::read_to_string(d.join(name)) {
                Ok(t) => t,
                Err(_) => continue,
            },
            _ => continue,
        };
        let text = crate::tasks::strip_jsonc(text.trim_start_matches('\u{FEFF}'));
        if text.trim().is_empty() {
            continue;
        }
        envs.add(&text, private)
            .map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(envs)
}

/// The names of the environments for the active document, for the
/// panel's list: another thread looks for them again every two seconds.
pub fn environment_names(app: &mut App) -> Vec<String> {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(2);
    let Some(di) = active(app) else {
        return Vec::new();
    };
    let tab = app.tabs[di].id;
    if app.http.envs.tab != tab {
        app.http.envs = EnvCache {
            tab,
            ..EnvCache::default()
        };
    }
    let mut envs = std::mem::take(&mut app.http.envs);
    let dir = folder(app, di).unwrap_or_default();
    let news = envs.look.again(&dir, EVERY, || {
        let (m, before) = (Machine::of(app, di), envs.names.clone());
        move || {
            let names: Vec<String> = environments_near(&m)
                .map(|e| e.names().map(str::to_string).collect())
                .unwrap_or_default();
            (names != before).then_some(names)
        }
    });
    if let Some(names) = news {
        envs.names = names;
    }
    app.http.envs = envs;
    app.http.envs.names.clone()
}

// ---- sending --------------------------------------------------------------------

/// The requests of tab `di`, read again when it changed.
fn file_of(app: &mut App, di: usize) -> Arc<HttpFile> {
    let (id, rev) = (app.tabs[di].id, app.tabs[di].doc.revision());
    if let Some((r, f)) = app.http.files.get(&id) {
        if *r == rev {
            return f.clone();
        }
    }
    let file = Arc::new(nex_http::parse(&app.tabs[di].doc.text()));
    app.http.files.insert(id, (rev, file.clone()));
    file
}

/// The lines with a ▶ when tab `index` is a `.http` file.
pub fn request_lines(app: &mut App, index: usize) -> Option<BTreeSet<usize>> {
    let di = crate::views::document_index(app, index);
    if !is_http(app, di) {
        return None;
    }
    Some(file_of(app, di).requests.iter().map(|r| r.line).collect())
}

/// Request `ri` of `file` with its variables filled in, and its address
/// without secrets.
fn fill_in(
    app: &App,
    di: usize,
    file: &HttpFile,
    ri: usize,
    variables: &Map<String, Value>,
) -> (Result<Prepared, String>, String) {
    let r = &file.requests[ri];
    let machine = Machine::of(app, di);
    let envs = environments(&machine);
    let env = app.http.env.as_deref();
    let tab = app.tabs[di].id;
    let vars = envs.as_ref().map(|e| e.variables(env)).unwrap_or_default();
    let exchange = |name: &str| {
        app.http
            .named
            .get(&(tab, name.to_string()))
            .map(|x| (**x).clone())
    };
    let script: Vec<(String, Value)> = variables
        .iter()
        .chain(&app.http.globals)
        .map(|(n, v)| (n.clone(), v.clone()))
        .collect();
    let mut scope = Scope {
        script: &script,
        file: &file.variables,
        env: &vars,
        exchange: &exchange,
        is_request: &|n| file.named(n).is_some(),
        host: &machine,
        mask: false,
    };
    let filled = match &envs {
        Ok(envs) => nex_http::prepare(r, &scope).map_err(|e| {
            // the usual reason for a variable without a value
            if env.is_none() && e.contains("has no value") && envs.names().next().is_some() {
                format!("{e}\n\nNo environment is chosen: pick one in the list at the top of this panel.")
            } else {
                e
            }
        }),
        Err(e) => Err(e.clone()),
    };
    scope.mask = true;
    let url = scope.resolve(&r.url).unwrap_or_else(|_| r.url.clone());
    (filled, nex_http::prepare::without_secrets(&url))
}

/// The scripts of a request, those in files read.
fn codes(app: &App, di: usize, scripts: &[Script]) -> Result<Vec<Code>, String> {
    let machine = Machine::of(app, di);
    scripts
        .iter()
        .map(|s| match s {
            Script::Inline { text, line } => Ok(Code {
                text: text.clone(),
                line: *line,
                ..Default::default()
            }),
            Script::File(path) => {
                let text = String::from_utf8(machine.read(path)?)
                    .map_err(|_| format!("The script {path} is not UTF-8."))?;
                Ok(Code {
                    name: path.clone(),
                    text: text.trim_start_matches('\u{FEFF}').to_string(),
                    line: 0,
                })
            }
        })
        .collect()
}

/// Starts the scripts of a pending request: those before it, or with
/// `response` those after it.
fn run_scripts(
    app: &App,
    ctx: &egui::Context,
    di: usize,
    p: &Pending,
    response: Option<&nex_http::Response>,
) -> Result<Running, String> {
    let r = &p.file.requests[p.ri];
    let scripts = codes(
        app,
        di,
        if response.is_some() {
            &r.after
        } else {
            &r.before
        },
    )?;
    let mut environment = Map::new();
    // a mistake in the environments is told when the request is filled in
    if let Ok(envs) = environments(&Machine::of(app, di)) {
        for v in envs.variables(app.http.env.as_deref()) {
            environment.insert(v.name, v.value.into());
        }
    }
    let mut known = environment.clone();
    for (n, v) in &p.file.variables {
        known.insert(n.clone(), v.clone().into());
    }
    let request = if response.is_some() {
        p.request.clone()
    } else {
        // as it is written
        let text = r.body.iter().map(|b| match b {
            nex_http::BodyPart::Text(t) => t.clone(),
            nex_http::BodyPart::File { path, variables } => {
                format!("<{} {path}", if *variables { "@" } else { "" })
            }
        });
        Prepared {
            method: r.method.clone(),
            url: r.url.clone(),
            headers: r.headers.clone(),
            body: text.collect::<String>().into_bytes(),
            ..Default::default()
        }
    };
    let program = nex_http::script::program(&Input {
        scripts: &scripts,
        globals: app.http.globals.clone(),
        variables: p.variables.clone(),
        environment,
        known,
        request,
        response,
    });
    Ok(Running::start(program, ctx))
}

/// Starts request `ri` of tab `di`: with its scripts, if it has some.
/// `all`: it is one of Send All.
fn send(
    app: &mut App,
    ctx: &egui::Context,
    di: usize,
    file: &Arc<HttpFile>,
    ri: usize,
    mark: LineMark,
    all: bool,
) {
    app.http.load();
    let r = &file.requests[ri];
    let tab = app.tabs[di].id;
    let mut entry = Entry {
        when: now_ms() / 1000,
        method: r.method.clone(),
        url: nex_http::prepare::without_secrets(&r.url),
        file: app.tabs[di].doc.path.clone(),
        name: r.name.clone(),
        env: app.http.env.clone(),
        secret: app.tabs[di].doc.is_encrypted(),
        ..Default::default()
    };
    if !r.ignored.is_empty() {
        entry.notes = vec![crate::said!("Left out: {}.", r.ignored.join(", "))];
    }
    app.http.next_id += 1;
    let id = app.http.next_id;
    // one badge a line: the latest
    let line = app.tabs[di].doc.line_of_mark(&mark);
    let doc = &app.tabs[di].doc;
    let badges = app.http.badges.entry(tab).or_default();
    badges.retain(|b| doc.line_of_mark(&b.mark) != line);
    badges.push(Badge {
        mark,
        pending: id,
        entry: None,
    });
    app.panels.show(crate::panels::Panel::Http);
    app.http.panel.live = Some(id);
    let mut p = Pending {
        id,
        tab,
        label: r.label(),
        file: file.clone(),
        ri,
        all,
        entry,
        variables: Map::new(),
        request: Prepared::default(),
        closing: false,
        stage: Stage::Ready,
    };
    if r.before.is_empty() {
        dispatch(app, ctx, p);
        return;
    }
    match run_scripts(app, ctx, di, &p, None) {
        Ok(running) => {
            p.stage = Stage::Before(running);
            app.http.pending.push(p);
        }
        Err(e) => {
            p.entry.error = Some(e);
            finish(app, ctx, p);
        }
    }
}

/// Fills in the variables of a request and sends it.
fn dispatch(app: &mut App, ctx: &egui::Context, mut p: Pending) {
    let Some(di) = app.tabs.iter().position(|t| t.id == p.tab) else {
        return;
    };
    let (filled, url) = fill_in(app, di, &p.file, p.ri, &p.variables);
    p.entry.url = url;
    match filled {
        Ok(mut request) => {
            if request.kind != Kind::Http {
                p.entry.method.clone_from(&request.method);
            }
            request.hang_up = p.all;
            let wake = ctx.clone();
            let call = app
                .http
                .client
                .send(request.clone(), move || wake.request_repaint());
            p.request = request;
            p.stage = Stage::Sent(call);
            app.http.pending.push(p);
        }
        Err(e) => {
            p.entry.error = Some(e);
            finish(app, ctx, p);
        }
    }
}

/// The outcome of a request: its scripts get the response.
fn answered(app: &mut App, ctx: &egui::Context, mut p: Pending, outcome: crate::http_net::Outcome) {
    let response = match outcome {
        Ok(r) => r,
        Err(e) => {
            p.entry.error = Some(e);
            finish(app, ctx, p);
            return;
        }
    };
    p.entry.status = response.status;
    p.entry.millis = response.millis;
    p.entry.grpc = response.grpc.as_ref().map(|g| g.code);
    p.entry.size = if response.messages.is_empty() {
        response.body.len()
    } else {
        response.messages.iter().map(|m| m.data.len()).sum()
    };
    let x = Arc::new(Exchange {
        request: p.request.clone(),
        response,
    });
    let r = &p.file.requests[p.ri];
    if let Some(name) = &r.name {
        app.http.named.insert((p.tab, name.clone()), x.clone());
    }
    p.entry.exchange = Some(x.clone());
    let di = app.tabs.iter().position(|t| t.id == p.tab);
    if let (false, Some(di)) = (r.after.is_empty(), di) {
        match run_scripts(app, ctx, di, &p, Some(&x.response)) {
            Ok(running) => {
                p.stage = Stage::After(running);
                app.http.pending.push(p);
                return;
            }
            Err(e) => p.entry.script_error = Some(e),
        }
    }
    finish(app, ctx, p);
}

/// The scripts of a request ended.
fn scripts_ran(
    app: &mut App,
    ctx: &egui::Context,
    mut p: Pending,
    outcome: crate::http_script::Outcome,
) {
    let before = matches!(p.stage, Stage::Before(_));
    p.stage = Stage::Ready;
    match outcome {
        Ok(done) => {
            p.entry.ran(&done);
            app.http.globals = done.globals;
            p.variables = done.variables;
        }
        Err(e) => p.entry.script_error = Some(e),
    }
    match &p.entry.script_error {
        Some(e) if before => {
            p.entry.error = Some(format!(
                "The script before the request failed, so it was not sent.\n\n{e}"
            ));
            finish(app, ctx, p);
        }
        _ if before => dispatch(app, ctx, p),
        _ => finish(app, ctx, p),
    }
}

/// Puts a request that ended in the history and shows it.
fn finish(app: &mut App, ctx: &egui::Context, p: Pending) {
    if p.entry.error.is_some() {
        // the others would need its answer
        app.http.queue = None;
    }
    let mut said = format!("{}: {}", p.label, p.entry.outcome());
    if let Some(t) = p.entry.tests_said() {
        said.push_str(&format!(", {t}"));
    }
    let id = app.http.record(p.entry);
    if let Some(b) = app
        .http
        .badges
        .get_mut(&p.tab)
        .and_then(|b| b.iter_mut().find(|b| b.pending == p.id))
    {
        b.entry = Some(id);
    }
    // a connection that is looked at stays in view
    let looked_at = app.http.panel.live.filter(|l| *l != p.id);
    if !looked_at.is_some_and(|l| app.http.pending.iter().any(|p| p.id == l)) {
        app.http.panel.show(id);
    }
    app.notify(ctx, said);
}

/// Sends the request that `line` of tab `index` belongs to.
pub fn send_at(app: &mut App, ctx: &egui::Context, index: usize, line: usize) {
    let di = crate::views::document_index(app, index);
    let file = file_of(app, di);
    match file.at_line(line) {
        Some(ri) => {
            let mark = app.tabs[di].doc.line_mark(file.requests[ri].line);
            send(app, ctx, di, &file, ri, mark, false);
        }
        None => app.notify(ctx, "There is no request in this file"),
    }
}

/// Gives up what is on its way. An open WebSocket is closed, and what it
/// said stays.
fn cancel(app: &mut App) {
    app.http.queue = None;
    let mut given_up = Vec::new();
    app.http.pending.retain_mut(|p| {
        if p.open().is_some() && !p.closing {
            close(p);
            return true;
        }
        if let Stage::Sent(c) = &p.stage {
            c.cancel();
        }
        given_up.push(p.id);
        false
    });
    for b in app.http.badges.values_mut() {
        b.retain(|b| !given_up.contains(&b.pending));
    }
}

/// Says goodbye to an open WebSocket.
fn close(p: &mut Pending) {
    if let Stage::Sent(c) = &mut p.stage {
        c.close();
        p.closing = true;
    }
}

/// Disconnect: closes the WebSocket of a pending request.
pub fn disconnect(app: &mut App, id: u64) {
    if let Some(p) = app.http.pending.iter_mut().find(|p| p.id == id) {
        close(p);
    }
}

/// Sends what was typed in the panel into an open WebSocket.
pub fn say(app: &mut App, id: u64, text: String) {
    let p = app.http.pending.iter().find(|p| p.id == id);
    if let Some(c) = p.and_then(Pending::open) {
        c.say(text);
    }
}

/// Every frame: the answers that came, and the next request of Send All.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let ids: std::collections::HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    let h = &mut app.http;
    h.files.retain(|id, _| ids.contains(id));
    h.badges.retain(|id, _| ids.contains(id));
    h.named.retain(|(id, _), _| ids.contains(id));
    if h.queue.as_ref().is_some_and(|q| !ids.contains(&q.tab)) {
        h.queue = None;
    }
    for p in &mut h.pending {
        // its document was closed
        if !p.closing && !ids.contains(&p.tab) && p.open().is_some() {
            close(p);
        }
    }
    enum Came {
        Answer(crate::http_net::Outcome),
        Scripts(crate::http_script::Outcome),
    }
    let mut ended = Vec::new();
    let mut i = 0;
    while i < app.http.pending.len() {
        let came = match &mut app.http.pending[i].stage {
            Stage::Ready => None,
            Stage::Sent(c) => c.poll().map(Came::Answer),
            Stage::Before(r) | Stage::After(r) => r.poll().map(Came::Scripts),
        };
        match came {
            Some(c) => ended.push((app.http.pending.remove(i), c)),
            None => i += 1,
        }
    }
    for (p, came) in ended {
        match came {
            Came::Answer(o) => answered(app, ctx, p, o),
            Came::Scripts(o) => scripts_ran(app, ctx, p, o),
        }
    }
    // a WebSocket that is open for the panel does not hold up the others
    let busy = |p: &Pending| p.all || p.open().is_none();
    if !app.http.pending.iter().any(busy) {
        if let Some(mut q) = app.http.queue.take() {
            let di = app.tabs.iter().position(|t| t.id == q.tab);
            if let (Some(di), Some(ri)) = (di, q.next.pop_front()) {
                let (file, mark) = (q.file.clone(), q.marks[ri].clone());
                if !q.next.is_empty() {
                    app.http.queue = Some(q);
                }
                send(app, ctx, di, &file, ri, mark, true);
                ctx.request_repaint();
            }
        }
    }
    if crate::platform::IS_WEB && !app.http.pending.is_empty() {
        // nothing wakes the page when a time is up
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
}

// ---- in the editor --------------------------------------------------------------

/// `200 OK · 85 ms · 1.2 KB` after the line of a request that was sent.
pub fn decorate(app: &App, index: usize, decor: &mut PluginDecor) {
    let di = crate::views::document_index(app, index);
    let Some(badges) = app.http.badges.get(&app.tabs[di].id) else {
        return;
    };
    let dark = app.theme.is_dark();
    for b in badges {
        let (text, fore) = match b.entry {
            None => {
                let p = app.http.pending.iter().find(|p| p.id == b.pending);
                let text = match p.and_then(Pending::open) {
                    Some(c) => crate::said!("Connected · {}", messages(c.messages.len())),
                    None => crate::native_lang::ui("Sending…").into_owned(),
                };
                (text, app.theme.dim_text)
            }
            Some(id) => match app.http.entry(id) {
                Some(e) => (summary(e), colour(e, dark)),
                None => continue,
            },
        };
        let run = AnnotationRun {
            text,
            fore,
            back: None,
        };
        decor.eol_annotations.insert(
            app.tabs[di].doc.line_of_mark(&b.mark),
            AnnotationLook {
                rows: vec![vec![run]].into(),
                visible: 1,
                ..Default::default()
            },
        );
    }
}

/// `3 messages`
pub fn messages(n: usize) -> String {
    match n {
        1 => "1 message".into(),
        n => crate::said!("{n} messages"),
    }
}

/// Outcome, time and size on one line, and how the tests went.
pub fn summary(e: &Entry) -> String {
    use nex_http::format::{duration, size};
    if e.error.is_some() {
        return e.outcome();
    }
    let mut out = format!(
        "{} · {} · {}",
        e.outcome(),
        duration(e.millis),
        size(e.size)
    );
    if let Some(t) = e.tests_said() {
        out.push_str(&format!(" · {t}"));
    }
    out
}

/// The colour of what went well.
pub fn pass(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0x6A, 0xC9, 0x6A)
    } else {
        egui::Color32::from_rgb(0x2E, 0x7D, 0x32)
    }
}

/// The colour of what did not.
pub fn fail(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0xF4, 0x6A, 0x6A)
    } else {
        egui::Color32::from_rgb(0xC6, 0x28, 0x28)
    }
}

/// Green when it went well, amber for a redirect, red for an error.
pub fn colour(e: &Entry, dark: bool) -> egui::Color32 {
    let rgb = egui::Color32::from_rgb;
    match (e.ok(), e.status, dark) {
        (true, 300..=399, true) => rgb(0xE5, 0xA5, 0x0A),
        (true, 300..=399, false) => rgb(0x9A, 0x57, 0x00),
        (true, ..) => pass(dark),
        (false, ..) => fail(dark),
    }
}

// ---- commands -------------------------------------------------------------------

const SAMPLE: &str = "@host = https://httpbin.org\n\n### Get something\nGET {{host}}/get?name=NotepadEX\nAccept: application/json\n\n### Send JSON\n# @name send\nPOST {{host}}/post\nContent-Type: application/json\n\n{\n  \"id\": \"{{$uuid}}\",\n  \"sent\": \"{{$isoTimestamp}}\"\n}\n\n### Use the response of the request above\nGET {{host}}/anything/{{send.response.body.$.json.id}}\n\n> {%\n  client.test(\"The answer is OK\", () => {\n    client.assert(response.status === 200, `The status is ${response.status}`);\n  });\n%}\n";

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    app.http.load();
    match id {
        CMD_PANEL => app.panels.toggle(crate::panels::Panel::Http),
        CMD_CANCEL => cancel(app),
        CMD_NEW => {
            new_document(app, SAMPLE, "http");
        }
        CMD_CLEAR_COOKIES => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                app.http.client = Client::default();
            }
            app.notify(ctx, "HTTP cookies cleared");
        }
        CMD_PASTE_CURL => paste_curl(app, ctx),
        CMD_ENVIRONMENTS => edit_environments(app, ctx, false),
        CMD_PRIVATE_ENVIRONMENTS => edit_environments(app, ctx, true),
        _ => {
            let Some(di) = active(app).filter(|di| is_http(app, *di)) else {
                app.notify(ctx, "Open a .http or .rest file to send its requests");
                return;
            };
            let doc = &app.tabs[di].doc;
            let line = doc.line_of(doc.sel.caret);
            match id {
                CMD_SEND => send_at(app, ctx, di, line),
                CMD_SEND_ALL => {
                    let file = file_of(app, di);
                    if file.requests.is_empty() {
                        app.notify(ctx, "There is no request in this file");
                        return;
                    }
                    cancel(app);
                    let doc = &app.tabs[di].doc;
                    app.http.queue = Some(Queue {
                        tab: app.tabs[di].id,
                        marks: file
                            .requests
                            .iter()
                            .map(|r| doc.line_mark(r.line))
                            .collect(),
                        next: (0..file.requests.len()).collect(),
                        file,
                    });
                    ctx.request_repaint();
                }
                CMD_COPY_CURL => {
                    let file = file_of(app, di);
                    let Some(ri) = file.at_line(line) else {
                        app.notify(ctx, "There is no request in this file");
                        return;
                    };
                    let (filled, _) = fill_in(app, di, &file, ri, &Map::new());
                    match filled.and_then(|p| nex_http::curl::to_curl(&p)) {
                        Ok(text) => {
                            ctx.copy_text(text);
                            app.notify(ctx, "Copied as cURL, with the values of its variables");
                        }
                        Err(e) => app.dialogs.message(TITLE, e),
                    }
                }
                _ => {}
            }
        }
    }
}

/// A new document in a language; its index.
pub fn new_document(app: &mut App, text: &str, language: &str) -> usize {
    app.new_document();
    let i = app.active.min(app.tabs.len() - 1);
    if let Some(l) = nex_core::lang::by_name(language) {
        app.lsp.chosen.insert(app.tabs[i].id, l);
    }
    let doc = &mut app.tabs[i].doc;
    let text = with_eol(text, doc);
    doc.insert(&text);
    doc.set_caret(0, false);
    app.tabs[i].view.reveal_caret = true;
    i
}

fn with_eol(text: &str, doc: &Document) -> String {
    let text = text.replace("\r\n", "\n");
    match doc.eol.as_str() {
        "\n" => text,
        eol => text.replace('\n', eol),
    }
}

/// Paste cURL as HTTP Request: the selected command, the one at the
/// caret of a `.http` file, or the clipboard's.
fn paste_curl(app: &mut App, ctx: &egui::Context) {
    let di = active(app);
    // a command in the document is replaced by the request
    let in_document = di
        .filter(|di| !app.tabs[*di].view.read_only)
        .and_then(|di| {
            let doc = &app.tabs[di].doc;
            let selected = doc.selected_text();
            if nex_http::curl::is_curl(&selected) {
                return Some((di, doc.sel.start(), doc.sel.end(), selected));
            }
            if !is_http(app, di) {
                return None;
            }
            let line = doc.line_of(doc.sel.caret);
            let file = nex_http::parse(&doc.text());
            let r = &file.requests[file.at_line(line)?];
            let mut last = r.end;
            while last > r.line + 1 && doc.line_text(last - 1).trim().is_empty() {
                last -= 1;
            }
            let (a, b) = (doc.line_start(r.line), doc.line_end(last - 1));
            let text = doc.slice(a, b);
            nex_http::curl::is_curl(&text).then_some((di, a, b, text))
        });
    let read = |text: &str| nex_http::curl::from_curl(text).map(|c| c.to_http());
    if let Some((di, a, b, text)) = in_document {
        match read(&text) {
            Ok(http) => {
                if is_http(app, di) {
                    let doc = &mut app.tabs[di].doc;
                    let http = with_eol(http.trim_end(), doc);
                    doc.replace_range(a, b, &http);
                    doc.set_caret(a, false);
                } else {
                    new_document(app, &http, "http");
                }
            }
            Err(e) => app.dialogs.message(TITLE, e),
        }
        return;
    }
    let Some(text) = crate::platform::clipboard_text().filter(|t| nex_http::curl::is_curl(t))
    else {
        app.dialogs.message(
            TITLE,
            "The clipboard has no cURL command.\n\nCopy one first (in a browser: the developer tools, Network, Copy as cURL), or write it into a .http file: it can be sent from there as it is.",
        );
        return;
    };
    let http = match read(&text) {
        Ok(h) => h,
        Err(e) => {
            app.dialogs.message(TITLE, e);
            return;
        }
    };
    let Some(di) = di.filter(|di| is_http(app, *di) && !app.tabs[*di].view.read_only) else {
        new_document(app, &http, "http");
        return;
    };
    // after the request at the caret
    let file = file_of(app, di);
    let doc = &mut app.tabs[di].doc;
    let line = doc.line_of(doc.sel.caret);
    let end = file
        .at_line(line)
        .map_or(doc.len_lines(), |i| file.requests[i].end);
    let at = if end >= doc.len_lines() {
        doc.len_chars()
    } else {
        doc.line_start(end)
    };
    let before = if at == 0 {
        ""
    } else if doc.char_at(at - 1) == '\n' {
        "###\n"
    } else {
        "\n\n###\n"
    };
    let after = if at < doc.len_chars() { "\n" } else { "" };
    let text = with_eol(&format!("{before}{http}{after}"), doc);
    let caret = at + with_eol(before, doc).chars().count();
    doc.replace_range(at, at, &text);
    doc.set_caret(caret, false);
    app.tabs[di].view.reveal_caret = true;
    app.notify(ctx, "The cURL command is a request now");
}

/// Opens the environments of the active document, made when there are
/// none.
fn edit_environments(app: &mut App, ctx: &egui::Context, private: bool) {
    let name = if private { PRIVATE } else { PUBLIC };
    let example = if private {
        "{\n  \"dev\": {\n    \"token\": \"\"\n  }\n}\n"
    } else {
        "{\n  \"$shared\": {\n    \"version\": \"v1\"\n  },\n  \"dev\": {\n    \"host\": \"http://localhost:3000\"\n  },\n  \"production\": {\n    \"host\": \"https://api.example.com\"\n  }\n}\n"
    };
    if crate::platform::IS_WEB {
        match app.tabs.iter().position(|t| t.name() == name) {
            Some(i) => app.activate(i),
            None => app.open_bytes(name, example.as_bytes()),
        }
        return;
    }
    let machine = active(app).map(|di| Machine::of(app, di));
    if let Some(dir) = machine.as_ref().and_then(|m| m.dir.clone()) {
        if crate::drives::refuses(app, &dir) {
            return;
        }
    }
    let nearest = |m: Machine| {
        let dir = m.dir.clone()?;
        let near = crate::drives::ask(&dir, move || m.nearest(&[PUBLIC, PRIVATE]));
        near.flatten().or(Some(dir))
    };
    let dir = machine.and_then(nearest);
    let Some(dir) = dir else {
        app.dialogs.message(
            TITLE,
            "Save the document first: its environments are kept in a file beside it.",
        );
        return;
    };
    let path = dir.join(name);
    if !path.exists() {
        if let Err(e) = nex_core::safe_write::write(&path, example) {
            app.dialogs
                .message(TITLE, format!("{}: {e}", path.display()));
            return;
        }
        if private {
            app.notify(ctx, format!("Keep {PRIVATE} out of git: it is for secrets"));
        }
    }
    app.open_path(&path);
}

/// The history's Go to Request: opens the file, with the caret at the
/// request.
pub fn go_to(app: &mut App, ctx: &egui::Context, id: u64) {
    let Some(e) = app.http.entry(id).cloned() else {
        return;
    };
    let Some(path) = e
        .file
        .clone()
        .filter(|p| crate::platform::IS_WEB || crate::drives::is_file(p) == Some(true))
    else {
        // written anew from what the history knows
        new_document(app, &format!("{} {}\n", e.method, e.url), "http");
        return;
    };
    let ctx = ctx.clone();
    app.open_path_then(&path, move |app| show_request(app, &ctx, &e));
}

/// Puts the caret at the request of `e` in the document in front.
fn show_request(app: &mut App, ctx: &egui::Context, e: &Entry) {
    let Some(di) = active(app) else {
        return;
    };
    let file = file_of(app, di);
    let found = e.name.as_deref().and_then(|n| file.named(n)).or_else(|| {
        (0..file.requests.len()).find(|&ri| {
            let method = &file.requests[ri].method;
            (*method == e.method || matches!(e.method.as_str(), "WEBSOCKET" | "GRPC"))
                && fill_in(app, di, &file, ri, &Map::new()).1 == e.url
        })
    });
    match found {
        Some(ri) => {
            let doc = &mut app.tabs[di].doc;
            let at = doc.line_start(file.requests[ri].line);
            doc.set_caret(at, false);
            app.tabs[di].view.reveal_caret = true;
        }
        None => app.notify(ctx, "The request is not in the file any more"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_is_kept_without_bodies() {
        let mut h = HttpClient {
            loaded: true,
            ..Default::default()
        };
        let x = |n: usize| {
            Some(Arc::new(Exchange {
                response: nex_http::Response {
                    status: 200,
                    body: vec![b'x'; n],
                    ..Default::default()
                },
                ..Default::default()
            }))
        };
        for i in 0..MAX_HISTORY + 5 {
            h.history.push(Entry {
                id: i as u64,
                exchange: x(10),
                status: 200,
                ..Default::default()
            });
        }
        h.next_id = 1000;
        // record() writes the settings: the same steps without it
        let e = Entry {
            method: "GET".into(),
            url: "http://a/".into(),
            status: 404,
            millis: 1200,
            size: 2048,
            file: Some("/x/a.http".into()),
            exchange: x(3),
            ..Default::default()
        };
        let v = e.to_json();
        assert!(!v.to_string().contains("xxx"));
        let back = Entry::from_json(&v).unwrap();
        assert_eq!((back.status, back.size), (404, 2048));
        assert_eq!(back.file, e.file);
        assert!(back.exchange.is_none() && !back.ok());
        assert_eq!(summary(&back), "404 Not Found · 1.20 s · 2.0 KB");
        assert!(Entry::from_json(&json!({"when": 1})).is_none());
    }

    #[test]
    fn environments_are_looked_for_above_the_document() {
        let top = std::env::temp_dir().join(format!("nex-http-{}", std::process::id()));
        let deep = top.join("a/b");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(
            top.join(PUBLIC),
            "{ // comment\n \"dev\": {\"host\": \"h\",}, }",
        )
        .unwrap();
        std::fs::write(top.join(PRIVATE), r#"{"dev":{"key":"k"}}"#).unwrap();
        std::fs::write(top.join(".env"), "A=1\n").unwrap();
        std::fs::write(deep.join("body.txt"), "hi").unwrap();
        let m = Machine {
            dir: Some(deep.clone()),
            open: Vec::new(),
        };
        let vars = environments(&m).unwrap().variables(Some("dev"));
        assert_eq!(vars.len(), 2);
        assert!(vars.iter().any(|v| v.name == "key" && v.private));
        assert_eq!(m.dotenv("A").as_deref(), Some("1"));
        assert_eq!(m.read("./body.txt").unwrap(), b"hi");
        assert!(m.read("none.txt").is_err());
        std::fs::write(top.join(PRIVATE), "{").unwrap();
        assert!(environments(&m).unwrap_err().starts_with(PRIVATE));
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn the_sample_can_be_sent() {
        let f = nex_http::parse(SAMPLE);
        assert_eq!(f.requests.len(), 3);
        assert!(f.requests.iter().all(|r| r.errors.is_empty()));
        assert_eq!(f.named("send"), Some(1));
    }
}
