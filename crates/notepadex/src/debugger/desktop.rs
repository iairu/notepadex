//! The desktop side of the debugger: sessions on threads of their own,
//! the Debugger and Watch panels, the Edit Breakpoint dialog and the
//! `debug.json` scenarios.

mod low_level;

use super::dap_ext::{self, Build};
use super::*;
use crate::ext_host;
use crate::motion::UiExt as _;
use crate::roles::roles;
use egui::RichText;
use nex_core::ssh::Server;
use nex_ext_host::dap::{
    Access, AdapterStart, Capabilities, Command, DataBreakpoint, DataTarget, ExceptionChoice,
    ExceptionFilter, ExceptionInfo, Frame, Session, SessionStart, SourceBreakpoint, Thread, Update,
    Variable, Watch,
};
use nex_ext_host::{
    DebugConfig, DebugRequest, DebugTaskDefinition, ExtensionInfo, LaunchRequest,
    StartDebuggingRequestArgumentsRequest,
};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender};

enum Job {
    Config(Result<String, String>),
    /// What a session waits on before it starts (its build task).
    Busy(String),
    /// Scenarios the extensions' debug locators made of the project's
    /// tasks.
    Located(Vec<Scenario>),
    /// The scenario files of a server's folder: their text, by file, or
    /// `None` if they could not be read.
    Files(PathBuf, Option<Vec<(PathBuf, String)>>),
    /// Show this file (one that was just made on a server).
    Open(PathBuf),
    /// A session started (its name), or why not.
    Started(String, Result<Session, String>),
}

/// The kinds of exceptions each debug adapter can stop on, as it said when
/// it last ran, and what the user chose. Adapters go by their id in lower
/// case: the Test Explorer and an extension may write it differently.
#[derive(Default)]
pub struct Exceptions {
    filters: BTreeMap<String, Vec<ExceptionFilter>>,
    /// By adapter, then by filter.
    choices: BTreeMap<String, BTreeMap<String, ExceptionChoice>>,
}

impl Exceptions {
    fn filters(&self, adapter: &str) -> Option<&[ExceptionFilter]> {
        self.filters.get(&adapter.to_lowercase()).map(Vec::as_slice)
    }

    fn choices(&self, adapter: &str) -> BTreeMap<String, ExceptionChoice> {
        self.choices
            .get(&adapter.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    /// Whether a filter is on, and its condition.
    fn choice(&self, adapter: &str, filter: &ExceptionFilter) -> ExceptionChoice {
        self.choices
            .get(&adapter.to_lowercase())
            .and_then(|c| c.get(&filter.id))
            .cloned()
            .unwrap_or(ExceptionChoice {
                on: filter.default,
                condition: String::new(),
            })
    }

    pub fn to_json(&self) -> Value {
        let mut out = serde_json::Map::new();
        for (adapter, filters) in &self.filters {
            let filters: Vec<Value> = filters
                .iter()
                .map(|f| {
                    serde_json::json!({
                        "filter": f.id, "label": f.label, "description": f.description,
                        "default": f.default, "supportsCondition": f.conditions,
                        "conditionDescription": f.condition_hint,
                    })
                })
                .collect();
            out.insert(adapter.clone(), serde_json::json!({"filters": filters}));
        }
        for (adapter, choices) in &self.choices {
            let choices: serde_json::Map<String, Value> = choices
                .iter()
                .map(|(id, c)| {
                    let c = serde_json::json!({"on": c.on, "condition": c.condition});
                    (id.clone(), c)
                })
                .collect();
            let entry = out
                .entry(adapter.clone())
                .or_insert_with(|| serde_json::json!({}));
            entry["choices"] = Value::Object(choices);
        }
        Value::Object(out)
    }

    pub fn from_json(v: &Value) -> Exceptions {
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        let mut out = Exceptions::default();
        for (adapter, v) in v.as_object().into_iter().flatten() {
            if let Some(list) = v["filters"].as_array() {
                let list = list
                    .iter()
                    .map(|f| ExceptionFilter {
                        id: text(&f["filter"]),
                        label: text(&f["label"]),
                        description: text(&f["description"]),
                        default: f["default"].as_bool().unwrap_or(false),
                        conditions: f["supportsCondition"].as_bool().unwrap_or(false),
                        condition_hint: text(&f["conditionDescription"]),
                    })
                    .collect();
                out.filters.insert(adapter.clone(), list);
            }
            if let Some(choices) = v["choices"].as_object() {
                let choices = choices
                    .iter()
                    .map(|(id, c)| {
                        let choice = ExceptionChoice {
                            on: c["on"].as_bool().unwrap_or(false),
                            condition: text(&c["condition"]),
                        };
                        (id.clone(), choice)
                    })
                    .collect();
                out.choices.insert(adapter.clone(), choices);
            }
        }
        out
    }
}

/// What a new value goes to.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    /// A variable: the reference of what it is in, its name and the
    /// expression that reads it.
    Variable(i64, String, Option<String>),
    /// A watch expression.
    Expression(String),
}

/// A value being changed in the Variables or the Watch list.
struct ValueEdit {
    target: Target,
    /// In the Watch list, which may show a variable of the other one.
    watch: bool,
    text: String,
    /// Take the focus, with the text selected, once.
    focus: bool,
}

/// The value being changed, as the list `watch` says draws it.
struct Edits<'a> {
    open: &'a mut Option<ValueEdit>,
    watch: bool,
}

/// One debug session and what it shows.
struct Run {
    name: String,
    session: Session,
    ended: bool,
    stopped: bool,
    status: String,
    /// Where it stopped (0-based line).
    at: Option<(PathBuf, usize)>,
    frames: Vec<Frame>,
    frame: Option<i64>,
    scopes: Vec<(Variable, Vec<Variable>)>,
    children: HashMap<i64, Vec<Variable>>,
    expanded: HashSet<i64>,
    /// Those asked for again since the variables were read.
    asked: HashSet<i64>,
    output: String,
    verified: HashMap<PathBuf, Vec<(usize, bool)>>,
    watches: Vec<Watch>,
    caps: Option<Capabilities>,
    threads: Vec<Thread>,
    /// The selected thread.
    thread: i64,
    /// What the selected thread stopped on.
    exception: Option<ExceptionInfo>,
    /// Why a value was not changed, or cannot be paused on.
    not_set: Option<String>,
    /// The value whose change paused the program: `count: 3 → 4`.
    changed: Option<String>,
    /// The breakpoints on values.
    data: Vec<DataBreakpoint>,
    memory: low_level::RunMemory,
    code: low_level::RunCode,
    /// The scopes that are read only when opened (registers) and are open.
    open_scopes: HashSet<String>,
}

/// After variables were read again: those that were open are read again
/// too, by the references they have now. Returns what to ask for.
fn carry(
    old: &[Variable],
    new: &[Variable],
    expanded: &mut HashSet<i64>,
    children: &mut HashMap<i64, Vec<Variable>>,
) -> Vec<i64> {
    let mut ask = Vec::new();
    for was in old {
        if was.reference == 0 || !expanded.contains(&was.reference) {
            continue;
        }
        let now = new
            .iter()
            .find(|v| v.name == was.name)
            .map_or(0, |v| v.reference);
        if now != was.reference {
            expanded.remove(&was.reference);
            let had = children.remove(&was.reference);
            if now == 0 {
                continue;
            }
            expanded.insert(now);
            if let Some(had) = had {
                children.insert(now, had);
            }
        }
        ask.push(now);
    }
    ask
}

impl Run {
    /// Asks again for the children of the variables that are open.
    fn carry(&mut self, old: &[Variable], new: &[Variable]) {
        for r in carry(old, new, &mut self.expanded, &mut self.children) {
            // (once: a list can hold itself)
            if self.asked.insert(r) {
                self.send(Command::Expand(r));
            }
        }
    }

    /// Whether an expression can be assigned to, and as what. A variable of
    /// the frame is changed as one: some adapters change nothing else, and
    /// gdb shows the old value in the list after an assignment.
    fn target(&self, expression: &str) -> Option<Target> {
        let variable = self.scopes.iter().find_map(|(scope, vars)| {
            let v = vars.iter().find(|v| v.name == expression)?;
            self.target_of(scope.reference, v)
        });
        variable.or_else(|| {
            self.caps?
                .set_expression
                .then(|| Target::Expression(expression.to_string()))
        })
    }

    /// How to change a variable that is in `container`, if it can be.
    fn target_of(&self, container: i64, v: &Variable) -> Option<Target> {
        let caps = self.caps?;
        // a group ("special variables") has children and no value
        let group = v.value.is_empty() && v.reference != 0;
        let can = caps.set_variable || caps.set_expression && v.evaluate_name.is_some();
        (self.stopped && can && !group && !v.read_only)
            .then(|| Target::Variable(container, v.name.clone(), v.evaluate_name.clone()))
    }

    fn new(name: String, session: Session) -> Run {
        Run {
            name,
            session,
            ended: false,
            stopped: false,
            status: crate::native_lang::ui("Starting...").into_owned(),
            at: None,
            frames: Vec::new(),
            frame: None,
            scopes: Vec::new(),
            children: HashMap::new(),
            expanded: HashSet::new(),
            asked: HashSet::new(),
            output: String::new(),
            verified: HashMap::new(),
            watches: Vec::new(),
            caps: None,
            threads: Vec::new(),
            thread: 0,
            exception: None,
            not_set: None,
            changed: None,
            data: Vec::new(),
            memory: Default::default(),
            code: Default::default(),
            open_scopes: HashSet::new(),
        }
    }

    /// The address of the instruction the selected frame is at.
    fn pointer(&self) -> Option<u64> {
        let frame = self.frames.iter().find(|f| Some(f.id) == self.frame)?;
        frame.pointer
    }

    /// New scopes are shown: those that were opened by hand open again.
    fn new_scopes(&mut self, scopes: Vec<(Variable, Vec<Variable>)>) {
        self.children.clear();
        self.expanded.clear();
        for (s, vars) in &scopes {
            if vars.is_empty() && s.reference != 0 && self.open_scopes.contains(&s.name) {
                self.expanded.insert(s.reference);
                self.send(Command::Expand(s.reference));
            }
        }
        self.scopes = scopes;
    }

    fn send(&self, c: Command) {
        if !self.ended {
            self.session.send(c);
        }
    }
}

/// A launch scenario of a `debug.json` (or `launch.json`).
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub label: String,
    pub adapter: String,
    /// The adapter's settings: the scenario without its label, adapter
    /// and build task.
    pub config: Value,
    /// The file it is from.
    pub source: String,
    /// A task to run first; a debug locator may find what to launch in
    /// what it built.
    pub build: Option<Build>,
    /// The extension that thought of `build`.
    pub by: Option<ExtensionInfo>,
}

/// The Edit Breakpoint dialog.
struct Editing {
    path: PathBuf,
    line: usize,
    bp: Breakpoint,
    new: bool,
    /// Focus the log message (Add Logpoint) once.
    focus_log: bool,
}

pub struct State {
    window_open: bool,
    watch_open: bool,
    /// The chosen adapter, by name.
    adapter: Option<String>,
    config: String,
    /// The chosen scenario (an index into `scenarios`).
    scenario: Option<usize>,
    scenarios: Vec<Scenario>,
    scenario_errors: Vec<String>,
    /// The scenario files of servers' folders, as last read.
    files: HashMap<PathBuf, Vec<(PathBuf, String)>>,
    /// The window opened and waits for them to have something to start.
    offer_later: bool,
    /// The JSON schema of an adapter's settings, as last read.
    schema: Option<(String, Option<std::sync::Arc<Value>>)>,
    tx: Sender<Job>,
    rx: Receiver<Job>,
    busy: Option<String>,
    status: String,
    runs: Vec<Run>,
    /// The selected session.
    active: usize,
    console: String,
    watch_input: String,
    editing: Option<Editing>,
    value_edit: Option<ValueEdit>,
    panes: low_level::Panes,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State {
            window_open: false,
            watch_open: false,
            adapter: None,
            config: String::new(),
            scenario: None,
            scenarios: Vec::new(),
            scenario_errors: Vec::new(),
            files: HashMap::new(),
            offer_later: false,
            schema: None,
            tx,
            rx,
            busy: None,
            status: String::new(),
            runs: Vec::new(),
            active: 0,
            console: String::new(),
            watch_input: String::new(),
            editing: None,
            value_edit: None,
            panes: Default::default(),
        }
    }
}

impl State {
    fn run(&self) -> Option<&Run> {
        self.runs.get(self.active)
    }

    fn live(&self) -> usize {
        self.runs.iter().filter(|r| !r.ended).count()
    }

    fn send(&self, c: Command) {
        if let Some(r) = self.run() {
            r.send(c);
        }
    }
}

/// Whether the selected session runs and whether it is stopped, and how
/// many sessions run.
pub fn status(app: &App) -> (bool, bool, usize) {
    let s = &app.debugger.state;
    let run = s.run().filter(|r| !r.ended);
    (run.is_some(), run.is_some_and(|r| r.stopped), s.live())
}

/// What can be done with the selected session, which is paused; nothing
/// when it is not.
pub fn abilities(app: &App) -> Capabilities {
    let run = app.debugger.state.run().filter(|r| !r.ended && r.stopped);
    run.and_then(|r| r.caps).unwrap_or_default()
}

/// Pauses the program when the value of an expression changes.
pub fn pause_when_changed(app: &mut App, expression: String) {
    let state = &mut app.debugger.state;
    state.window_open = true;
    if let Some(run) = state.runs.get_mut(state.active) {
        run.not_set = None;
    }
    let target = DataTarget {
        container: None,
        name: expression.clone(),
        expression: Some(expression),
    };
    state.send(Command::WatchData(target, Access::Write));
}

/// Whether a plain click in the margin sets breakpoints: while the
/// Debugger is open or a session runs.
pub fn margin_sets_breakpoints(app: &App) -> bool {
    let s = &app.debugger.state;
    s.window_open || s.live() > 0
}

/// Whether the selected session's adapter set a breakpoint.
pub fn verified(app: &App, path: &Path, line: usize) -> Option<bool> {
    app.debugger
        .state
        .run()
        .filter(|r| !r.ended)?
        .verified
        .get(path)?
        .iter()
        .find(|(l, _)| *l == line + 1)
        .map(|(_, ok)| *ok)
}

/// Which panels are open: the Debugger, Watch, Memory and Disassembly.
pub fn open_panes(app: &App) -> [bool; 4] {
    let s = &app.debugger.state;
    [
        s.window_open,
        s.watch_open,
        s.panes.memory_open,
        s.panes.code_open,
    ]
}

/// Opens and closes them (crate::workspace_panels). What a running session
/// shows stays open.
pub fn set_open_panes(app: &mut App, open: [bool; 4]) {
    let s = &mut app.debugger.state;
    let runs = s.live() > 0;
    let [window, watch, memory, code] = open;
    s.window_open = window || runs && s.window_open;
    s.watch_open = watch || runs && s.watch_open;
    s.panes.memory_open = memory || runs && s.panes.memory_open;
    s.panes.code_open = code || runs && s.panes.code_open;
}

pub fn show_watch(app: &mut App) {
    app.debugger.state.watch_open = true;
}

/// Opens the Edit Breakpoint dialog for a line.
pub fn edit_breakpoint(app: &mut App, path: &Path, line: usize, log: bool) {
    let existing = app
        .debugger
        .breakpoints
        .get(path)
        .and_then(|l| l.get(&line))
        .cloned();
    app.debugger.state.editing = Some(Editing {
        path: path.to_path_buf(),
        line,
        new: existing.is_none(),
        bp: existing.unwrap_or_default(),
        focus_log: log,
    });
}

/// The enabled breakpoints, as the protocol has them.
fn dap_breakpoints(lines: &BTreeMap<usize, Breakpoint>) -> Vec<SourceBreakpoint> {
    let opt = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    lines
        .iter()
        .filter(|(_, b)| !b.disabled)
        .map(|(l, b)| SourceBreakpoint {
            line: l + 1,
            condition: opt(&b.condition),
            hit_condition: opt(&b.hit_condition),
            log_message: opt(&b.log_message),
        })
        .collect()
}

pub fn breakpoints_changed(app: &mut App, path: &Path) {
    let list = app
        .debugger
        .breakpoints
        .get(path)
        .map(dap_breakpoints)
        .unwrap_or_default();
    for r in &mut app.debugger.state.runs {
        r.verified.remove(path);
        r.send(Command::Breakpoints(path.to_path_buf(), list.clone()));
    }
}

/// Chooses whether to stop on a kind of exception; the sessions of the
/// adapter that run are told.
fn set_exception(app: &mut App, adapter: &str, filter: &str, choice: ExceptionChoice) {
    app.debugger
        .exceptions
        .choices
        .entry(adapter.to_lowercase())
        .or_default()
        .insert(filter.to_string(), choice);
    let choices = app.debugger.exceptions.choices(adapter);
    for r in &app.debugger.state.runs {
        if r.session.adapter_id.eq_ignore_ascii_case(adapter) {
            r.send(Command::Exceptions(choices.clone()));
        }
    }
    save(app);
}

pub fn watches_changed(app: &mut App) {
    let w = app.debugger.watches.clone();
    for r in &mut app.debugger.state.runs {
        if r.watches.len() != w.len() {
            r.watches.retain(|x| w.contains(&x.expression));
        }
        r.send(Command::Watches(w.clone()));
    }
}

/// The debug adapters of the enabled extensions with Wasm code.
fn adapters(app: &App) -> Vec<(String, String, ExtensionInfo)> {
    app.extensions
        .store
        .extensions
        .iter()
        .filter(|e| e.enabled && e.manifest.has_wasm)
        .flat_map(|e| {
            let info = ext_host::info(e);
            e.manifest
                .debug_adapters
                .iter()
                .map(move |a| (a.clone(), e.manifest.name.clone(), info.clone()))
        })
        .collect()
}

fn root(app: &App) -> Option<PathBuf> {
    crate::tasks::project_root(app, app.tabs[app.active].doc.path.as_deref())
        .or_else(|| app.panels.folders.first().cloned())
}

/// The server the active document's project is on, or its WSL distro, and
/// the project's folder there: what is debugged runs there too.
fn there(app: &App) -> Option<(Server, String)> {
    nex_core::there::locate(&root(app)?)
}

/// Fills in Zed's task variables ($ZED_FILE, $ZED_WORKTREE_ROOT, ...) in
/// the strings of a configuration.
fn substitute(value: &mut Value, vars: &crate::tasks::Context) {
    match value {
        Value::String(s) => {
            if let Some(t) = crate::tasks::substitute(s, vars) {
                *s = t;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| substitute(v, vars)),
        Value::Object(o) => o.values_mut().for_each(|v| substitute(v, vars)),
        _ => {}
    }
}

/// The paths of the editor in the strings of a configuration, as `server`
/// has them.
fn paths_on(server: &Server, value: &mut Value) {
    match value {
        Value::String(s) => *s = nex_core::there::text_on(server, s),
        Value::Array(a) => a.iter_mut().for_each(|v| paths_on(server, v)),
        Value::Object(o) => o.values_mut().for_each(|v| paths_on(server, v)),
        _ => {}
    }
}

fn chosen(app: &App) -> Option<(String, ExtensionInfo)> {
    let list = adapters(app);
    let name = app.debugger.state.adapter.clone();
    list.into_iter()
        .find(|(a, _, _)| name.as_deref().is_none_or(|n| n == a))
        .map(|(a, _, i)| (a, i))
}

/// The debug locators of the enabled extensions with Wasm code.
fn locators(app: &App) -> Vec<(String, ExtensionInfo)> {
    app.extensions
        .store
        .extensions
        .iter()
        .filter(|e| e.enabled && e.manifest.has_wasm)
        .flat_map(|e| {
            let info = ext_host::info(e);
            e.manifest
                .debug_locators
                .iter()
                .map(move |l| (l.clone(), info.clone()))
        })
        .collect()
}

/// The JSON schema of the settings of the adapter shown (read once).
fn schema(app: &mut App) -> Option<std::sync::Arc<Value>> {
    let adapter = app
        .debugger
        .state
        .adapter
        .clone()
        .or_else(|| adapters(app).first().map(|(a, _, _)| a.clone()))?;
    if let Some((a, s)) = &app.debugger.state.schema {
        if *a == adapter {
            return s.clone();
        }
    }
    let read = app
        .extensions
        .store
        .extensions
        .iter()
        .filter(|e| e.enabled)
        .find_map(|e| {
            let rel = e.manifest.debug_adapter_schemas.get(&adapter)?;
            let text = std::fs::read_to_string(e.dir.join(rel)).ok()?;
            serde_json::from_str::<Value>(&jsonc(&text)).ok()
        })
        .map(std::sync::Arc::new);
    app.debugger.state.schema = Some((adapter, read.clone()));
    read
}

// ---- scenarios -------------------------------------------------------------

/// JSON with comments and trailing commas made plain (twice: a trailing
/// comma before a comment goes once the comment has).
fn jsonc(text: &str) -> String {
    crate::tasks::strip_jsonc(&crate::tasks::strip_jsonc(text))
}

/// The scenarios of a Zed `debug.json`: an array of objects with a
/// `label`, an `adapter` and the adapter's settings.
pub fn parse_debug_json(text: &str, source: &str) -> Result<Vec<Scenario>, String> {
    let v: Value = serde_json::from_str(&jsonc(text)).map_err(|e| e.to_string())?;
    let list = v.as_array().ok_or("debug.json holds a list of scenarios")?;
    Ok(list
        .iter()
        .filter_map(|s| {
            let mut config = s.as_object()?.clone();
            let label = config.remove("label")?.as_str()?.to_string();
            let adapter = config.remove("adapter")?.as_str()?.to_string();
            let build = config
                .remove("build")
                .as_ref()
                .and_then(dap_ext::parse_build);
            config.remove("tcp_connection");
            Some(Scenario {
                label,
                adapter,
                config: Value::Object(config),
                source: source.to_string(),
                build,
                by: None,
            })
        })
        .collect())
}

/// Zed's adapter for a VS Code debug `type`.
fn adapter_of_vscode_type(t: &str) -> String {
    match t {
        "python" | "debugpy" => "Debugpy",
        "lldb" | "codelldb" => "CodeLLDB",
        "node" | "pwa-node" | "node-terminal" | "chrome" | "pwa-chrome" | "msedge"
        | "pwa-msedge" => "JavaScript",
        "go" => "Delve",
        "cppdbg" | "gdb" => "GDB",
        "php" => "Xdebug",
        "rdbg" | "ruby" => "Ruby",
        other => other,
    }
    .to_string()
}

fn vscode_vars(value: &mut Value) {
    match value {
        Value::String(s) => *s = crate::tasks::from_vscode_vars(s),
        Value::Array(a) => a.iter_mut().for_each(vscode_vars),
        Value::Object(o) => o.values_mut().for_each(vscode_vars),
        _ => {}
    }
}

/// The configurations of a VS Code `launch.json`, as Zed converts them.
pub fn parse_launch_json(text: &str, source: &str) -> Result<Vec<Scenario>, String> {
    let v: Value = serde_json::from_str(&jsonc(text)).map_err(|e| e.to_string())?;
    let list = v
        .get("configurations")
        .and_then(Value::as_array)
        .ok_or("no \"configurations\" in launch.json")?;
    Ok(list
        .iter()
        .filter_map(|c| {
            let mut config = c.as_object()?.clone();
            let label = config.remove("name")?.as_str()?.to_string();
            let adapter = adapter_of_vscode_type(config.remove("type")?.as_str()?);
            // the task to run first, by its label (as Zed converts it)
            let build = config
                .remove("preLaunchTask")
                .and_then(|t| t.as_str().map(|t| Build::Task(t.to_string())));
            for k in ["presentation", "postDebugTask", "internalConsoleOptions"] {
                config.remove(k);
            }
            let mut config = Value::Object(config);
            vscode_vars(&mut config);
            Some(Scenario {
                label,
                adapter,
                config,
                source: source.to_string(),
                build,
                by: None,
            })
        })
        .collect())
}

/// The scenario files of the project: its `.zed/debug.json` and
/// `.vscode/launch.json` (with those of the workspace folders), then
/// NotepadEX's own `debug.json` for every project.
fn scenario_files(app: &App) -> Vec<(PathBuf, bool)> {
    let mut roots: Vec<PathBuf> = root(app).into_iter().collect();
    for f in &app.panels.folders {
        if !roots.contains(f) {
            roots.push(f.clone());
        }
    }
    let mut out = Vec::new();
    for r in roots {
        let r = crate::tasks::files_root(r);
        out.push((r.join(".zed").join("debug.json"), false));
        out.push((r.join(".vscode").join("launch.json"), true));
    }
    out.push((crate::app::config_dir().join("debug.json"), false));
    out
}

/// The folder on a server whose scenario file `path` is, unless the file
/// is one of this computer.
fn root_there(path: &Path) -> Option<PathBuf> {
    nex_core::ssh::locate(path)?;
    Some(path.parent()?.parent()?.to_path_buf())
}

/// Reads the scenario files; those on servers come a moment later.
/// Reads the scenario files. Whether some are still to come from a server.
fn load_scenarios(app: &mut App, ctx: &egui::Context) -> bool {
    let mut roots: Vec<PathBuf> = scenario_files(app)
        .iter()
        .filter_map(|(p, _)| root_there(p))
        .collect();
    roots.dedup();
    let mut to_come = false;
    for root in roots {
        let Some((server, dir)) = nex_core::ssh::locate(&root) else {
            continue;
        };
        to_come = true;
        let tx = app.debugger.state.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            const FILES: [&str; 2] = [".zed/debug.json", ".vscode/launch.json"];
            // a line before each file, which no JSON file has
            let script = format!(
                "cd -- {} || exit 1; for f in {}; do [ -f \"$f\" ] && printf '\\nNEX:file=%s\\n' \"$f\" && cat -- \"$f\"; done; exit 0",
                nex_core::ssh::quote(&dir),
                FILES.join(" ")
            );
            let out = nex_core::ssh::run(&server, &crate::remote::sh(&script)).ok();
            let files = out.map(|out| {
                out.split("\nNEX:file=")
                    .skip(1)
                    .filter_map(|part| {
                        let (name, text) = part.split_once('\n')?;
                        let path = name.split('/').fold(root.clone(), |p, n| p.join(n));
                        Some((path, text.to_string()))
                    })
                    .collect()
            });
            let _ = tx.send(Job::Files(root, files));
            ctx.request_repaint();
        });
    }
    read_scenarios(app);
    to_come
}

/// Something to start in the window that was just opened: the first
/// scenario, else a configuration for the current file.
fn offer(app: &mut App, ctx: &egui::Context) {
    let state = &app.debugger.state;
    if !state.config.is_empty() {
        return;
    }
    if state.scenarios.is_empty() {
        ask_config(app, ctx);
    } else {
        choose_scenario(app, Some(0));
    }
}

fn read_scenarios(app: &mut App) {
    let mut list = Vec::new();
    let mut errors = Vec::new();
    for (path, vscode) in scenario_files(app) {
        let text = match root_there(&path) {
            Some(root) => app
                .debugger
                .state
                .files
                .get(&root)
                .and_then(|files| files.iter().find(|(p, _)| *p == path))
                .map(|(_, text)| text.clone()),
            None => crate::drives::read_to_string(&path),
        };
        let Some(text) = text else {
            continue;
        };
        let source = crate::remote::shown(&path);
        let parsed = if vscode {
            parse_launch_json(&text, &source)
        } else {
            parse_debug_json(&text, &source)
        };
        match parsed {
            Ok(s) => list.extend(s),
            Err(e) => errors.push(format!("{source}: {e}")),
        }
    }
    let state = &mut app.debugger.state;
    let keep = state
        .scenario
        .and_then(|i| state.scenarios.get(i))
        .map(|s| s.label.clone());
    state.scenario = keep.and_then(|l| list.iter().position(|s| s.label == l));
    state.scenarios = list;
    state.scenario_errors = errors;
}

/// Asks the extensions' debug locators which of the project's tasks they
/// can debug, as zedex's new session list offers them ("debug: cargo
/// test"). They join the scenarios when they answer.
fn locate_scenarios(app: &mut App, ctx: &egui::Context) {
    let locators = locators(app);
    let Some((adapter, _)) = chosen(app) else {
        return;
    };
    if locators.is_empty() || app.tabs.is_empty() {
        return;
    }
    let (tasks, _, _) = crate::tasks::offered(app, app.active);
    let tasks: Vec<_> = tasks.iter().take(30).map(dap_ext::template).collect();
    if tasks.is_empty() {
        return;
    }
    let tx = app.debugger.state.tx.clone();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut found = Vec::new();
        for (locator, info) in locators {
            let Ok(ext) = ext_host::load(&info) else {
                continue;
            };
            for t in &tasks {
                let Ok(Some(s)) =
                    ext.dap_locator_create_scenario(&locator, t.clone(), &t.label, &adapter)
                else {
                    continue;
                };
                let config = serde_json::from_str::<Value>(&s.config)
                    .ok()
                    .filter(Value::is_object)
                    .unwrap_or_else(|| Value::Object(Default::default()));
                let build = s.build.map(|b| match b {
                    nex_ext_host::BuildTaskDefinition::ByName(n) => Build::Task(n),
                    nex_ext_host::BuildTaskDefinition::Template(p) => Build::Template {
                        task: Box::new(dap_ext::task_def(&p.template)),
                        locator: p.locator_name.or_else(|| Some(locator.clone())),
                    },
                });
                found.push(Scenario {
                    label: s.label,
                    adapter: s.adapter,
                    config,
                    source: format!("{} (debug locator {locator})", info.name),
                    build,
                    by: Some(info.clone()),
                });
            }
        }
        if !found.is_empty() {
            let _ = tx.send(Job::Located(found));
            ctx.request_repaint();
        }
    });
}

fn choose_scenario(app: &mut App, index: Option<usize>) {
    let state = &mut app.debugger.state;
    state.scenario = index;
    if let Some(s) = index.and_then(|i| state.scenarios.get(i)).cloned() {
        state.adapter = Some(s.adapter.clone());
        state.config = serde_json::to_string_pretty(&s.config).unwrap_or_default();
        let installed = adapters(app).iter().any(|(a, _, _)| *a == s.adapter);
        app.debugger.state.status = if installed {
            String::new()
        } else {
            format!(
                "No installed Zed extension has the {} debug adapter.",
                s.adapter
            )
        };
    }
}

/// Opens the project's `.zed/debug.json`, made with an example first.
fn edit_scenarios(app: &mut App, ctx: &egui::Context) {
    let path = match root(app) {
        Some(r) => crate::tasks::files_root(r).join(".zed").join("debug.json"),
        None => crate::app::config_dir().join("debug.json"),
    };
    let there = nex_core::ssh::locate(&path);
    if there.is_none() && crate::drives::refuses(app, &path) {
        return;
    }
    if there.is_some() || !path.exists() {
        let adapter = adapters(app)
            .first()
            .map(|(a, _, _)| a.clone())
            .unwrap_or_else(|| crate::native_lang::ui("Debugpy").into_owned());
        let example = format!(
            "// Debug scenarios of this project, in Zed's format: the Debugger lists them.\n\
// \"adapter\" names the debug adapter of an installed extension; the other\n\
// fields are the adapter's own launch or attach settings.\n\
// Variables: $ZED_FILE, $ZED_FILENAME, $ZED_DIRNAME, $ZED_STEM, $ZED_RELATIVE_FILE,\n\
// $ZED_WORKTREE_ROOT, $ZED_ROW, $ZED_SELECTED_TEXT, with a default: ${{ZED_ROW:1}}\n\
[\n  {{\n    \"label\": \"Debug the current file\",\n    \"adapter\": \"{adapter}\",\n    \"request\": \"launch\",\n    \"program\": \"$ZED_FILE\",\n    \"cwd\": \"$ZED_WORKTREE_ROOT\"\n  }}\n]\n"
        );
        if let Some((server, file)) = there {
            let tx = app.debugger.state.tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let script = format!(
                    "f={}; [ -e \"$f\" ] || {{ mkdir -p -- \"${{f%/*}}\" && cat > \"$f\"; }}",
                    nex_core::ssh::quote(&file)
                );
                let script = crate::remote::sh(&script);
                let made = nex_core::ssh::run_input(&server, &script, Some(example.as_bytes()));
                let _ = tx.send(match made {
                    Ok(_) => Job::Open(path),
                    Err(e) => Job::Config(Err(format!("{}: {e}", server.url(&file)))),
                });
                ctx.request_repaint();
            });
            return;
        }
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = nex_core::safe_write::write(&path, example) {
            app.notify(ctx, format!("{}: {e}", path.display()));
            return;
        }
    }
    app.open_path(&path);
}

// ---- sessions --------------------------------------------------------------

/// Asks the extension for its configuration for the current file.
fn ask_config(app: &mut App, ctx: &egui::Context) {
    let Some((adapter, info)) = chosen(app) else {
        return;
    };
    let doc = &app.tabs[app.active].doc;
    let program = doc
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let cwd = root(app).map(|p| p.display().to_string());
    let there = there(app);
    let on = |text: String| match &there {
        Some((server, _)) => nex_core::there::text_on(server, &text),
        None => text,
    };
    let (program, cwd) = (on(program), cwd.map(on));
    let tx = app.debugger.state.tx.clone();
    let ctx = ctx.clone();
    app.debugger.state.scenario = None;
    app.debugger.state.busy = Some(format!("Asking {} for a configuration...", info.name));
    std::thread::spawn(move || {
        let config = DebugConfig {
            label: "NotepadEX".into(),
            adapter: adapter.clone(),
            request: DebugRequest::Launch(LaunchRequest {
                program: program.clone(),
                cwd: cwd.clone(),
                args: Vec::new(),
                envs: Vec::new(),
            }),
            stop_on_entry: None,
        };
        let server = there.as_ref().map(|(s, _)| s);
        let result = ext_host::load_on(server, &info)
            .and_then(|ext| ext.dap_config_to_scenario(config))
            .map(|s| pretty(&s.config))
            .or_else(|_| {
                // the extension has no generic configuration: a
                // launch of the current file
                Ok::<_, String>(pretty(
                    &serde_json::json!({
                        "request": "launch",
                        "program": program,
                        "cwd": cwd,
                    })
                    .to_string(),
                ))
            });
        let _ = tx.send(Job::Config(result));
        ctx.request_repaint();
    });
}

fn pretty(json: &str) -> String {
    serde_json::from_str::<Value>(json)
        .and_then(|v| serde_json::to_string_pretty(&v))
        .unwrap_or_else(|_| json.to_string())
}

/// Starts a session with the chosen adapter and configuration (beside
/// those that run).
fn start(app: &mut App, ctx: &egui::Context) {
    let Some((adapter, info)) = chosen(app) else {
        let state = &mut app.debugger.state;
        state.window_open = true;
        state.status = match &state.adapter {
            Some(a) => format!("No installed Zed extension has the {a} debug adapter."),
            None => "No debug adapter: install a Zed extension that provides one.".into(),
        };
        return;
    };
    if app.debugger.state.config.trim().is_empty() {
        app.debugger.state.window_open = true;
        ask_config(app, ctx);
        return;
    }
    let mut config: Value = match serde_json::from_str(&jsonc(&app.debugger.state.config)) {
        Ok(v) => v,
        Err(e) => {
            let state = &mut app.debugger.state;
            state.window_open = true;
            state.status = format!("The configuration is not JSON: {e}");
            return;
        }
    };
    let there = there(app);
    if there.is_some() && crate::terminal::container_starting(root(app).as_deref()) {
        app.debugger.state.status = crate::terminal::CONTAINER_STARTING.into();
        return;
    }
    // the toolchains of the active file's project
    let path = app.tab().doc.path.clone();
    let activated = crate::toolchains::activated_for(app, path.as_deref());
    let limits = match (root(app), &there) {
        (Some(root), Some((server, _))) => crate::restricted::limits_there(app, server, &[&root]),
        (Some(root), None) => crate::restricted::limits(app, &[&root], &activated),
        (None, _) => Ok(None),
    };
    let limits = match limits {
        Ok(l) => l,
        Err(e) => {
            let state = &mut app.debugger.state;
            state.window_open = true;
            state.status = e;
            return;
        }
    };
    let mut vars = crate::tasks::context(app, app.active);
    if limits.is_some() {
        vars.insert(crate::tasks::RESTRICTED.into(), "1".into());
    }
    let mut own = vars.clone();
    if let Some((server, _)) = &there {
        dap_ext::vars_on(server, &mut own);
    }
    substitute(&mut config, &own);
    if let Some((server, _)) = &there {
        paths_on(server, &mut config);
    }
    let config = config.to_string();
    // the scenario's build task, filled in
    let (build, by) = {
        let state = &app.debugger.state;
        let scenario = state.scenario.and_then(|i| state.scenarios.get(i));
        scenario.map_or((None, None), |s| (s.build.clone(), s.by.clone()))
    };
    // (one of the project's own tasks is not the extension's)
    let by = by.filter(|_| matches!(build, Some(Build::Template { .. })));
    let build = match build {
        None => None,
        Some(Build::Task(label)) => {
            let (tasks, _, _) = crate::tasks::offered(app, app.active);
            match tasks.into_iter().find(|t| t.label == label) {
                Some(t) => Some((t, None)),
                None => {
                    let state = &mut app.debugger.state;
                    state.window_open = true;
                    state.status =
                        format!("The build task \"{label}\" is not one of the project's tasks.");
                    return;
                }
            }
        }
        Some(Build::Template { task, locator }) => match crate::tasks::resolve(&task, &vars) {
            Some(t) => Some((t, locator)),
            None => {
                let state = &mut app.debugger.state;
                state.window_open = true;
                state.status = format!(
                    "The build task \"{}\" names a variable that has no value here.",
                    task.label
                );
                return;
            }
        },
    };
    let locators = locators(app);
    let root = match &there {
        Some((_, dir)) => dir.clone(),
        None => root(app).map_or(".".into(), |r| r.display().to_string()),
    };
    let breakpoints: BTreeMap<PathBuf, Vec<SourceBreakpoint>> = app
        .debugger
        .breakpoints
        .iter()
        .map(|(p, ls)| (p.clone(), dap_breakpoints(ls)))
        .filter(|(_, ls)| !ls.is_empty())
        .collect();
    let watches = app.debugger.watches.clone();
    let exceptions = app.debugger.exceptions.choices(&adapter);
    let state = &mut app.debugger.state;
    let name = match state.scenario.and_then(|i| state.scenarios.get(i)) {
        Some(s) => s.label.clone(),
        None => {
            let file = app.tabs[app.active]
                .doc
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string());
            match file {
                Some(f) => format!("{adapter}: {f}"),
                None => adapter.clone(),
            }
        }
    };
    let mut name = match &there {
        Some((server, _)) => format!("{name} on {}", nex_core::there::label(server)),
        None => name,
    };
    if limits.is_some() {
        name.push_str(" (restricted)");
    }
    // ended sessions make room
    let selected = state.run().map(|r| r as *const Run);
    state.runs.retain(|r| !r.ended);
    state.active = selected
        .and_then(|p| state.runs.iter().position(|r| std::ptr::eq(r, p)))
        .unwrap_or(0);
    let tx = state.tx.clone();
    let ctx = ctx.clone();
    state.busy = Some(crate::said!("Starting {name}..."));
    state.status.clear();
    std::thread::spawn(move || {
        let result = (|| {
            let server = there.as_ref().map(|(s, _)| s);
            let ext = ext_host::load_on(server, &info)?;
            let mut config = config;
            if let Some((task, locator)) = &build {
                if let Some(by) = &by {
                    // the shell line it runs as
                    let argv = match server {
                        Some(_) => {
                            let line = crate::tasks::command_line(task, false);
                            vec!["sh".to_string(), "-c".to_string(), line]
                        }
                        None => crate::tasks::argv(task, cfg!(windows)),
                    };
                    if let Some((shell, args)) = argv.split_first() {
                        crate::ext_permissions::ask_run(by, shell, args, &task.env, server)?;
                    }
                }
                let _ = tx.send(Job::Busy(crate::said!("Building: {}...", task.label)));
                ctx.request_repaint();
                dap_ext::run_build(task, &activated, there.as_ref(), limits.as_ref())?;
                let mut task = task.clone();
                if let Some(server) = server {
                    dap_ext::task_on(server, &mut task);
                }
                if let Some(request) =
                    locate(server, &locators, locator.as_deref(), &task, &adapter)
                {
                    // the adapter's configuration for what was built, the
                    // scenario's own settings over it (as zedex does)
                    let own: Value = serde_json::from_str(&config).unwrap_or(Value::Null);
                    let mut base = ext
                        .dap_config_to_scenario(DebugConfig {
                            label: task.label.clone(),
                            adapter: adapter.clone(),
                            request: request.clone(),
                            stop_on_entry: None,
                        })
                        .ok()
                        .and_then(|s| serde_json::from_str::<Value>(&s.config).ok())
                        .filter(Value::is_object)
                        .unwrap_or_else(|| dap_ext::request_settings(&request));
                    dap_ext::merge(own, &mut base);
                    config = base.to_string();
                }
            }
            let kind = ext
                .dap_request_kind(&adapter, &config)
                .unwrap_or(StartDebuggingRequestArgumentsRequest::Launch);
            let task = DebugTaskDefinition {
                label: "NotepadEX".into(),
                adapter: adapter.clone(),
                config: config.clone(),
                tcp_connection: None,
            };
            let worktree = ext_host::worktree_on(server, &root);
            let mut bin = ext.get_dap_binary(&adapter, task, None, worktree)?;
            if let Some(c) = &bin.command {
                // before it is copied to a server
                let program = match server {
                    Some(_) => ext_host::own_program(server, &info, c)?,
                    None => ext_host::program(&info, c),
                };
                let named = program.to_string_lossy();
                crate::ext_permissions::ask_run(&info, &named, &bin.arguments, &bin.envs, server)?;
            }
            let request = match bin.request_args.request {
                StartDebuggingRequestArgumentsRequest::Attach => "attach",
                StartDebuggingRequestArgumentsRequest::Launch => match kind {
                    StartDebuggingRequestArgumentsRequest::Attach => "attach",
                    _ => "launch",
                },
            };
            let mut configuration: Value = serde_json::from_str(&bin.request_args.configuration)
                .map_err(|e| format!("the configuration is not JSON: {e}"))?;
            if let Some(server) = server {
                ext_host::move_adapter(server, &info, &mut bin, &mut configuration, &|text| {
                    let _ = tx.send(Job::Busy(text));
                    ctx.request_repaint();
                })?;
            }
            let tcp = bin.connection.map(|c| {
                let ip: std::net::IpAddr = c.host.into();
                (
                    ip.to_string(),
                    c.port,
                    c.timeout.map(std::time::Duration::from_millis),
                )
            });
            let program = bin.command.as_deref().map(|c| match server {
                Some(_) => PathBuf::from(c),
                None => ext_host::program(&info, c),
            });
            let start = SessionStart {
                adapter_id: adapter.clone(),
                adapter: AdapterStart {
                    program,
                    args: bin.arguments,
                    env: {
                        // the adapter's own variables come first
                        let mut env = activated;
                        nex_lsp::toolchain::set_vars(&mut env, bin.envs);
                        env
                    },
                    cwd: Some(PathBuf::from(bin.cwd.unwrap_or(root))),
                    tcp,
                    server: server.cloned(),
                    limits,
                },
                request: request.into(),
                configuration,
                breakpoints,
                watches,
                exceptions,
            };
            let wake = ctx.clone();
            Ok(Session::start(start, move || wake.request_repaint()))
        })();
        let _ = tx.send(Job::Started(name, result));
        ctx.request_repaint();
    });
}

/// Starts a session that is worked out already (the Test Explorer's), with
/// the breakpoints and watches there are, and shows the Debugger.
pub fn start_session(app: &mut App, ctx: &egui::Context, name: String, mut start: SessionStart) {
    start.breakpoints = app
        .debugger
        .breakpoints
        .iter()
        .map(|(p, ls)| (p.clone(), dap_breakpoints(ls)))
        .filter(|(_, ls)| !ls.is_empty())
        .collect();
    start.watches = app.debugger.watches.clone();
    start.exceptions = app.debugger.exceptions.choices(&start.adapter_id);
    let wake = ctx.clone();
    let session = Session::start(start, move || wake.request_repaint());
    let state = &mut app.debugger.state;
    state.runs.retain(|r| !r.ended);
    state.runs.push(Run::new(name, session));
    state.active = state.runs.len() - 1;
    state.window_open = true;
}

/// What to launch once build task `task` ran, as a debug locator finds
/// it: `locator` when the scenario names one, else the first locator
/// that knows the task.
fn locate(
    server: Option<&Server>,
    locators: &[(String, ExtensionInfo)],
    locator: Option<&str>,
    task: &crate::tasks::Resolved,
    adapter: &str,
) -> Option<DebugRequest> {
    let template = dap_ext::template(task);
    for (name, info) in locators {
        if locator.is_some_and(|l| l != name) {
            continue;
        }
        let Ok(ext) = ext_host::load_on(server, info) else {
            continue;
        };
        if locator.is_none()
            && !matches!(
                ext.dap_locator_create_scenario(name, template.clone(), &task.label, adapter),
                Ok(Some(_))
            )
        {
            continue;
        }
        if let Ok(r) = ext.run_dap_locator(name, template.clone()) {
            return Some(r);
        }
    }
    None
}

pub fn command(app: &mut App, ctx: &egui::Context, id: i32) {
    let state = &mut app.debugger.state;
    let live = state.run().is_some_and(|r| !r.ended);
    match id {
        CMD_DEBUGGER => {
            state.window_open = true;
            let to_come = load_scenarios(app, ctx);
            locate_scenarios(app, ctx);
            app.debugger.state.offer_later = to_come;
            if !to_come {
                offer(app, ctx);
            }
        }
        CMD_WATCH => state.watch_open = !state.watch_open,
        CMD_MEMORY => state.panes.memory_open = !state.panes.memory_open,
        CMD_DISASSEMBLY => state.panes.code_open = !state.panes.code_open,
        CMD_EDIT_SCENARIOS => edit_scenarios(app, ctx),
        CMD_EDIT_BREAKPOINT | CMD_LOGPOINT => {
            if let Some((path, line)) = caret_line(app) {
                edit_breakpoint(app, &path, line, id == CMD_LOGPOINT);
            }
        }
        CMD_CONTINUE | CMD_NEW_SESSION if !live || id == CMD_NEW_SESSION => {
            if state.busy.is_none() {
                start(app, ctx);
            }
        }
        CMD_CONTINUE => state.send(Command::Continue),
        CMD_PAUSE => state.send(Command::Pause),
        CMD_STEP_OVER => state.send(Command::Next),
        CMD_STEP_INTO => state.send(Command::StepIn),
        CMD_STEP_OUT => state.send(Command::StepOut),
        CMD_STEP_OVER_INSTRUCTION => state.send(Command::NextInstruction),
        CMD_STEP_INTO_INSTRUCTION => state.send(Command::StepInstruction),
        CMD_STOP => state.send(Command::Stop),
        CMD_STOP_ALL => {
            for r in &state.runs {
                r.send(Command::Stop);
            }
        }
        _ => {}
    }
}

/// Shows where the program stopped.
fn reveal(app: &mut App, path: &Path, line: usize) {
    let known = |t: &crate::app::Tab| t.doc.path.as_deref() == Some(path);
    // a file of a server is fetched
    let there = nex_core::ssh::locate(path).is_some();
    if !app.tabs.iter().any(known) && !there && crate::drives::is_file(path) != Some(true) {
        return;
    }
    app.open_path_then(path, move |app| {
        let tab = app.tab();
        let pos = tab
            .doc
            .line_start(line.min(tab.doc.len_lines().saturating_sub(1)));
        tab.doc.set_caret(pos, false);
        tab.view.reveal_caret = true;
        tab.view.desired_col = None;
    });
}

fn push_output(output: &mut String, text: &str) {
    output.push_str(text);
    // keep the last part of long output
    if output.len() > 200_000 {
        let cut = output.len() - 150_000;
        let cut = (cut..output.len())
            .find(|&i| output.is_char_boundary(i))
            .unwrap_or(cut);
        output.drain(..cut);
    }
}

fn poll(app: &mut App, ctx: &egui::Context) {
    let (mut read_again, mut open) = (false, None);
    while let Ok(job) = app.debugger.state.rx.try_recv() {
        let state = &mut app.debugger.state;
        if !matches!(job, Job::Files(..)) {
            state.busy = None;
        }
        match job {
            Job::Config(Ok(c)) => state.config = c,
            Job::Busy(b) => state.busy = Some(b),
            Job::Located(list) => {
                for s in list {
                    if !state.scenarios.iter().any(|h| h.label == s.label) {
                        state.scenarios.push(s);
                    }
                }
            }
            Job::Config(Err(e)) => state.status = e,
            Job::Files(root, files) => {
                if let Some(files) = files {
                    state.files.insert(root, files);
                }
                read_again = true;
            }
            Job::Open(path) => open = Some(path),
            Job::Started(name, Ok(s)) => {
                state.runs.push(Run::new(name, s));
                state.active = state.runs.len() - 1;
            }
            Job::Started(name, Err(e)) => {
                state.status = format!("{name} did not start: {e}");
                state.window_open = true;
            }
        }
    }
    if read_again {
        read_scenarios(app);
        if std::mem::take(&mut app.debugger.state.offer_later) {
            offer(app, ctx);
        }
    }
    if let Some(path) = open {
        app.open_path(&path);
    }
    let mut stop_at = None;
    let mut children = Vec::new();
    let mut filters = Vec::new();
    let state = &mut app.debugger.state;
    for i in 0..state.runs.len() {
        loop {
            let run = &mut state.runs[i];
            let Ok(update) = run.session.updates.try_recv() else {
                break;
            };
            match update {
                Update::Running => {
                    run.stopped = false;
                    run.status = crate::native_lang::ui("Running").into_owned();
                    run.at = None;
                    run.exception = None;
                    run.not_set = None;
                    run.changed = None;
                }
                Update::Stopped {
                    reason,
                    thread,
                    frames,
                    frame,
                    scopes,
                    exception,
                    changed,
                } => {
                    run.stopped = true;
                    run.status = crate::said!("Paused ({reason})");
                    run.thread = thread;
                    run.exception = exception;
                    run.changed = changed;
                    run.memory.stopped();
                    run.code.stopped();
                    run.not_set = None;
                    state.value_edit = None;
                    run.frame = frame;
                    run.at = frames
                        .iter()
                        .find(|f| Some(f.id) == frame)
                        .and_then(|f| Some((f.path.clone()?, f.line.saturating_sub(1))));
                    run.frames = frames;
                    run.new_scopes(scopes);
                    stop_at = run.at.clone();
                    // the session that stopped is the one shown
                    state.active = i;
                    state.window_open = true;
                }
                Update::Scopes(id, scopes) => {
                    run.frame = Some(id);
                    run.new_scopes(scopes);
                    run.memory.frame_changed();
                    run.code.stopped();
                }
                Update::Refreshed(id, scopes) => {
                    if run.frame == Some(id) {
                        run.asked.clear();
                        let old = std::mem::replace(&mut run.scopes, scopes.clone());
                        for (scope, vars) in &old {
                            if let Some((s, new)) =
                                scopes.iter().find(|(s, _)| s.name == scope.name)
                            {
                                run.carry(vars, new);
                                run.carry(std::slice::from_ref(scope), std::slice::from_ref(s));
                            }
                        }
                    }
                }
                Update::Children(r, vars) => {
                    if let Some(old) = run.children.insert(r, vars.clone()) {
                        run.carry(&old, &vars);
                    }
                }
                Update::Threads(threads, selected) => {
                    run.threads = threads;
                    run.thread = selected;
                }
                Update::ExceptionFilters(f) => filters.push((run.session.adapter_id.clone(), f)),
                Update::NotSet(e) => run.not_set = Some(crate::said!("Not changed: {e}")),
                Update::NotWatched(e) => {
                    run.not_set = Some(format!("The breakpoint on the value: {e}"));
                }
                Update::DataBreakpoints(list) => run.data = list,
                Update::Memory(result) => run.memory.read(result),
                Update::MemoryChanged => run.memory.changed(),
                Update::Disassembly(result) => run.code.read(result),
                Update::InstructionBreakpoints(list) => run.code.verified(list),
                Update::Output(cat, text) => {
                    if cat == "result" {
                        push_output(&mut run.output, &format!("< {text}"));
                    } else {
                        push_output(&mut run.output, &text);
                    }
                }
                Update::Verified(path, lines) => {
                    run.verified.insert(path, lines);
                }
                Update::Capabilities(c) => run.caps = Some(c),
                Update::Watches(w) => {
                    let values = |list: &[Watch]| -> Vec<Variable> {
                        list.iter().filter_map(|w| w.result.clone().ok()).collect()
                    };
                    let old = values(&run.watches);
                    run.carry(&old, &values(&w));
                    run.watches = w;
                }
                Update::Child(start) => children.push((format!("{} (child)", run.name), start)),
                Update::Ended(err) => {
                    run.ended = true;
                    run.stopped = false;
                    run.at = None;
                    run.frames.clear();
                    run.scopes.clear();
                    run.children.clear();
                    run.threads.clear();
                    run.exception = None;
                    run.changed = None;
                    run.data.clear();
                    run.code = Default::default();
                    run.memory = Default::default();
                    run.status = match err {
                        Some(e) => crate::said!("Ended: {e}"),
                        None => crate::native_lang::ui("Ended").into_owned(),
                    };
                    if state.active == i {
                        if let Some(j) = state.runs.iter().position(|r| !r.ended) {
                            state.active = j;
                        }
                    }
                    break;
                }
            }
        }
    }
    for (name, start) in children {
        let wake = ctx.clone();
        let s = Session::start(*start, move || wake.request_repaint());
        state.runs.push(Run::new(name, s));
    }
    app.debugger.current = state.run().and_then(|r| r.at.clone());
    for (adapter, list) in filters {
        let known = &mut app.debugger.exceptions.filters;
        if known.insert(adapter.to_lowercase(), list.clone()) != Some(list) {
            save(app);
        }
    }
    if let Some((path, line)) = stop_at {
        reveal(app, &path, line);
    }
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    poll(app, ctx);
    // Development hook: start debugging at launch.
    if std::env::var_os("NOTEPADEX_DEBUG").is_some() {
        let s = &app.debugger.state;
        let quiet = s.runs.is_empty() && s.busy.is_none() && s.status.is_empty();
        if !s.window_open && quiet {
            command(app, ctx, CMD_DEBUGGER);
        } else if quiet && !s.config.is_empty() {
            start(app, ctx);
        }
    }
}

// ---- the panels -------------------------------------------------------------

/// What a click in the panels does, after they are drawn.
enum Act {
    Run(i32),
    AskConfig,
    Frame(i64),
    Reveal(PathBuf, usize),
    Expand(i64),
    Collapse(i64),
    RemoveBreakpoint(PathBuf, usize),
    SetBreakpoint(PathBuf, usize, Breakpoint),
    EditBreakpoint(PathBuf, usize),
    Scenario(Option<usize>),
    ReloadScenarios,
    /// A setting of the adapter's schema, added to the configuration.
    AddSetting(String, Value),
    Select(usize),
    Close(usize),
    Watches(Vec<String>),
    Evaluate(String),
    Thread(i64),
    /// Which exceptions to stop on: the adapter, the filter and the choice.
    Exception(String, String, ExceptionChoice),
    /// Edit a value, from the text it has; in the Watch list or not.
    EditValue(Target, String, bool),
    SetValue(Target, String),
    CancelValue,
    /// Pause when a value changes or is read; and no longer.
    WatchData(DataTarget, Access),
    UnwatchData(u64),
    /// Show the memory, or the machine code, at an address or expression.
    ShowMemory(String),
    ShowCode(String),
    /// The Disassembly goes to where the program is paused.
    FollowCode,
    ToggleInstruction(u64),
}

/// The adapter schema's checks of the configuration, and its settings to
/// add.
fn schema_ui(ui: &mut egui::Ui, schema: &Value, config: &str, acts: &mut Vec<Act>) {
    let parsed: Option<Value> = if config.trim().is_empty() {
        Some(Value::Object(Default::default()))
    } else {
        serde_json::from_str(&jsonc(config)).ok()
    };
    if let Some(v) = parsed.as_ref().filter(|_| !config.trim().is_empty()) {
        for p in dap_ext::check(schema, v) {
            ui.colored_label(roles().warn, p);
        }
    }
    let Some(parsed) = parsed.filter(Value::is_object) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.menu_button("Add Setting", |ui| {
            let settings = dap_ext::settings(schema);
            let mut any = false;
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for st in settings {
                        if parsed.get(&st.name).is_some() {
                            continue;
                        }
                        any = true;
                        let mut tip = st.description.clone();
                        if !st.types.is_empty() {
                            if !tip.is_empty() {
                                tip.push_str("\n\n");
                            }
                            tip.push_str(&st.types.join(" or "));
                        }
                        let r = ui.button(&st.name);
                        let r = if tip.is_empty() {
                            r
                        } else {
                            r.on_hover_text(tip)
                        };
                        if r.clicked() {
                            acts.push(Act::AddSetting(st.name, st.default));
                            ui.close();
                        }
                    }
                });
            if !any {
                ui.label(RichText::new("Every setting is in the configuration.").weak());
            }
        })
        .response
        .on_hover_text("The settings the debug adapter's schema lists");
        ui.label(
            RichText::new("Checked against the adapter's schema.")
                .small()
                .weak(),
        );
    });
}

/// The variables in `container` (a scope or a variable), and those open
/// below them. `above`: the variables these are in, by their references.
#[allow(clippy::too_many_arguments)]
fn variable_rows(
    ui: &mut egui::Ui,
    vars: &[Variable],
    container: i64,
    place: &low_level::Place,
    run: &Run,
    edit: &mut Edits,
    above: &mut Vec<i64>,
    acts: &mut Vec<Act>,
) {
    for v in vars {
        ui.horizontal(|ui| {
            ui.add_space(above.len() as f32 * 14.0);
            expander(ui, v, run, above, acts);
            ui.label(RichText::new(&v.name).strong());
            let more = low_level::More::of(run, Some(container), v, place);
            value_ui(ui, v, run.target_of(container, v), more, true, edit, acts);
        });
        let inside = place.inside(v, place.expression(v, low_level::is_gdb(run)));
        children(ui, v, &inside, run, edit, above, acts);
    }
}

/// A value and its type: a double click or the pencil edits it in place,
/// when it can be changed.
fn value_ui(
    ui: &mut egui::Ui,
    v: &Variable,
    target: Option<Target>,
    more: Option<low_level::More>,
    fresh: bool,
    edit: &mut Edits,
    acts: &mut Vec<Act>,
) {
    let watch = edit.watch;
    let open = edit.open.as_mut();
    if let Some(e) = open.filter(|e| e.watch == watch && Some(&e.target) == target.as_ref()) {
        let out = egui::TextEdit::singleline(&mut e.text)
            .id_salt("dap_value")
            .font(egui::TextStyle::Monospace)
            .desired_width(160.0)
            .show(ui);
        if std::mem::take(&mut e.focus) {
            out.response.request_focus();
            let mut st = out.state;
            let end = egui::text::CCursor::new(e.text.chars().count());
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                end,
            )));
            st.store(ui.ctx(), out.response.id);
        } else if out.response.lost_focus() {
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            acts.push(if enter && !e.text.trim().is_empty() {
                Act::SetValue(e.target.clone(), e.text.trim().to_string())
            } else {
                Act::CancelValue
            });
        }
        return;
    }
    let text = RichText::new(&v.value).monospace();
    let kind = v.kind.as_ref().filter(|k| !k.is_empty());
    let kind = kind.map(|k| RichText::new(k).small().weak());
    // a long value is cut (the pointer shows all of it), so that its type
    // and the pencil stay in view
    let gap = ui.spacing().item_spacing.x;
    let kind_width = kind.clone().map_or(0.0, |k| {
        let galley = egui::WidgetText::from(k).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        );
        galley.size().x + gap
    });
    let pencil_width = if target.is_some() { 26.0 + gap } else { 0.0 };
    let more_width = if more.is_some() { 26.0 + gap } else { 0.0 };
    let room = (ui.available_width() - kind_width - pencil_width - more_width).max(60.0);
    let sense = if target.is_some() {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let label = ui
        .scope(|ui| {
            ui.set_max_width(room);
            let text = if fresh { text } else { text.weak() };
            ui.add(egui::Label::new(text).truncate().sense(sense))
        })
        .inner;
    if let Some(k) = kind {
        ui.label(k);
    }
    if let Some(target) = target {
        let pencil = ui.small_button("✎").on_hover_text("Change the value");
        if label.double_clicked() || pencil.clicked() {
            acts.push(Act::EditValue(target, v.value.clone(), watch));
        }
    }
    if let Some(more) = more {
        low_level::more_ui(ui, more, acts);
    }
}

fn expander(ui: &mut egui::Ui, v: &Variable, run: &Run, above: &[i64], acts: &mut Vec<Act>) {
    if above.contains(&v.reference) {
        // a list that holds itself has no end
        ui.add_enabled(false, egui::Button::new("▸").small())
            .on_disabled_hover_text("This is a value it is in: it is open above.");
    } else if v.reference != 0 {
        let open = run.expanded.contains(&v.reference);
        if ui.small_button(if open { "▾" } else { "▸" }).clicked() {
            acts.push(if open {
                Act::Collapse(v.reference)
            } else {
                Act::Expand(v.reference)
            });
        }
    } else {
        ui.add_space(18.0);
    }
}

fn children(
    ui: &mut egui::Ui,
    v: &Variable,
    inside: &low_level::Place,
    run: &Run,
    edit: &mut Edits,
    above: &mut Vec<i64>,
    acts: &mut Vec<Act>,
) {
    let r = v.reference;
    if r != 0 && run.expanded.contains(&r) && !above.contains(&r) {
        if let Some(children) = run.children.get(&r) {
            above.push(r);
            variable_rows(ui, children, r, inside, run, edit, above, acts);
            above.pop();
        }
    }
}

/// The kinds of exceptions `adapter` can stop on, to choose from.
fn exceptions_ui(
    ui: &mut egui::Ui,
    exceptions: &Exceptions,
    adapter: Option<&str>,
    acts: &mut Vec<Act>,
) {
    let Some(adapter) = adapter else {
        return;
    };
    let Some(filters) = exceptions.filters(adapter) else {
        ui.weak(format!(
            "{adapter} lists the exceptions it can stop on when a session starts."
        ));
        return;
    };
    if filters.is_empty() {
        ui.weak(format!("{adapter} cannot stop on exceptions."));
    }
    for f in filters {
        let mut choice = exceptions.choice(adapter, f);
        ui.horizontal(|ui| {
            let r = ui.checkbox(&mut choice.on, &f.label);
            let mut changed = r.changed();
            if !f.description.is_empty() {
                r.on_hover_text(&f.description);
            }
            if f.conditions && choice.on {
                // typed text is kept by the field until it loses the focus
                let id = ui.scope_id().with(("dap_exception", adapter, &f.id));
                let mut text = ui
                    .data(|d| d.get_temp::<String>(id))
                    .unwrap_or_else(|| choice.condition.clone());
                let hint = if f.condition_hint.is_empty() {
                    "condition"
                } else {
                    &f.condition_hint
                };
                let r = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY),
                );
                if r.lost_focus() {
                    ui.data_mut(|d| d.remove::<String>(id));
                    changed |= text.trim() != choice.condition;
                    choice.condition = text.trim().to_string();
                } else if r.changed() {
                    ui.data_mut(|d| d.insert_temp(id, text));
                }
            }
            if changed {
                acts.push(Act::Exception(
                    adapter.to_string(),
                    f.id.clone(),
                    choice.clone(),
                ));
            }
        });
    }
}

/// The Debugger, the Watch panel and the Edit Breakpoint dialog; the two
/// panels docked or floating as the docking manager has them.
pub fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = &ui.ctx().clone();
    let mut acts = Vec::new();
    breakpoint_dialog(app, ctx, &mut acts);
    let state = &app.debugger.state;
    let panes = &state.panes;
    if !state.window_open && !state.watch_open && !panes.memory_open && !panes.code_open {
        apply(app, ctx, acts);
        return;
    }
    let list = adapters(app);
    let mut close_debugger = false;
    let mut close_watch = false;
    let mut dock = std::mem::take(&mut app.panels.dock);
    let fill = app.theme.bg;
    let theme = app.theme;
    if app.debugger.state.window_open {
        let place = dock.place("debugger", crate::dock::Place::Float);
        dock.show(ui, "debugger", place, 560.0, fill, |ui, dock| {
            if dock
                .caption(ui, "debugger", "Debugger", place, &theme)
                .close
            {
                close_debugger = true;
            }
            egui::Frame::new().inner_margin(6).show(ui, |ui| {
                debugger_ui(app, ui, &list, &mut acts);
            });
        });
    }
    if app.debugger.state.watch_open {
        let place = dock.place("debug_watch", crate::dock::Place::Right);
        dock.show(ui, "debug_watch", place, 300.0, fill, |ui, dock| {
            if dock
                .caption(ui, "debug_watch", "Watch", place, &theme)
                .close
            {
                close_watch = true;
            }
            egui::Frame::new().inner_margin(6).show(ui, |ui| {
                watch_ui(app, ui, &mut acts);
            });
        });
    }
    let (mut close_memory, mut close_code) = (false, false);
    if app.debugger.state.panes.code_open {
        let place = dock.place("debug_code", crate::dock::Place::Right);
        dock.show(ui, "debug_code", place, 560.0, fill, |ui, dock| {
            let title = "Disassembly";
            close_code = dock.caption(ui, "debug_code", title, place, &theme).close;
            egui::Frame::new().inner_margin(6).show(ui, |ui| {
                low_level::code_ui(app, ui, &mut acts);
            });
        });
    }
    if app.debugger.state.panes.memory_open {
        let place = dock.place("debug_memory", crate::dock::Place::Bottom);
        dock.show(ui, "debug_memory", place, 260.0, fill, |ui, dock| {
            let title = "Memory";
            close_memory = dock.caption(ui, "debug_memory", title, place, &theme).close;
            egui::Frame::new().inner_margin(6).show(ui, |ui| {
                low_level::memory_ui(app, ui);
            });
        });
    }
    app.panels.dock = dock;
    app.debugger.state.panes.memory_open &= !close_memory;
    app.debugger.state.panes.code_open &= !close_code;
    if close_debugger {
        app.debugger.state.window_open = false;
    }
    if close_watch {
        app.debugger.state.watch_open = false;
    }
    apply(app, ctx, acts);
}

fn debugger_ui(
    app: &mut App,
    ui: &mut egui::Ui,
    list: &[(String, String, ExtensionInfo)],
    acts: &mut Vec<Act>,
) {
    let schema = schema(app);
    let breakpoints = &app.debugger.breakpoints;
    let exceptions = &app.debugger.exceptions;
    let watch_open = app.debugger.state.watch_open;
    let state = &mut app.debugger.state;
    let running = state.run().is_some_and(|r| !r.ended);
    let stopped = running && state.run().is_some_and(|r| r.stopped);
    // the scenario and the configuration
    ui.horizontal(|ui| {
        ui.label("Scenario:");
        let current = state
            .scenario
            .and_then(|i| state.scenarios.get(i))
            .map(|s| s.label.clone())
            .unwrap_or_else(|| "(Configuration below)".into());
        egui::ComboBox::from_id_salt("dap_scenario")
            .selected_text(current)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(state.scenario.is_none(), "(Configuration below)")
                    .clicked()
                {
                    acts.push(Act::Scenario(None));
                }
                for (i, s) in state.scenarios.iter().enumerate() {
                    let r = ui.selectable_label(
                        state.scenario == Some(i),
                        format!("{}  ({})", s.label, s.adapter),
                    );
                    if r.on_hover_text(&s.source).clicked() {
                        acts.push(Act::Scenario(Some(i)));
                    }
                }
            });
        if ui
            .small_button("⟳")
            .on_hover_text("Read the debug.json files again")
            .clicked()
        {
            acts.push(Act::ReloadScenarios);
        }
        if ui.button("Edit debug.json").clicked() {
            acts.push(Act::Run(CMD_EDIT_SCENARIOS));
        }
        if ui.selectable_label(watch_open, "Watch").clicked() {
            acts.push(Act::Run(CMD_WATCH));
        }
    });
    for e in &state.scenario_errors {
        ui.colored_label(roles().bad, e);
    }
    egui::CollapsingHeader::new("Launch configuration")
        .id_salt("dap_config_header")
        .default_open(!running)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Debug adapter:");
                let current = state
                    .adapter
                    .clone()
                    .or_else(|| list.first().map(|(a, _, _)| a.clone()));
                egui::ComboBox::from_id_salt("dap_adapter")
                    .selected_text(
                        current.clone().unwrap_or_else(|| {
                            crate::native_lang::ui("(none installed)").into_owned()
                        }),
                    )
                    .show_ui(ui, |ui| {
                        for (a, ext, _) in list {
                            let on = current.as_deref() == Some(a.as_str());
                            if ui.selectable_label(on, format!("{a}  ({ext})")).clicked() {
                                state.adapter = Some(a.clone());
                                acts.push(Act::AskConfig);
                            }
                        }
                    });
                if ui.button("Configuration for Current File").clicked() {
                    acts.push(Act::AskConfig);
                }
            });
            ui.label(
                RichText::new(
                    "The adapter's own settings (JSON). $ZED_FILE, $ZED_DIRNAME, \
                     $ZED_WORKTREE_ROOT and Zed's other task variables are filled in.",
                )
                .small()
                .weak(),
            );
            egui::ScrollArea::vertical()
                .id_salt("dap_config")
                .max_height(120.0)
                .show(ui, |ui| {
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut state.config)
                            .code_editor()
                            .desired_rows(5)
                            .desired_width(f32::INFINITY),
                    );
                    if r.changed() {
                        state.scenario = None;
                    }
                });
            if let Some(schema) = schema.as_deref() {
                schema_ui(ui, schema, &state.config, acts);
            }
        });
    // the controls
    ui.horizontal_wrapped(|ui| {
        let mut b = |ui: &mut egui::Ui, id: i32, text: &str, on: bool| {
            if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                acts.push(Act::Run(id));
            }
        };
        let idle = state.busy.is_none();
        b(
            ui,
            CMD_CONTINUE,
            if running { "Continue" } else { "Start" },
            idle && (!running || stopped),
        );
        b(ui, CMD_NEW_SESSION, "Start Another", idle && running);
        b(ui, CMD_PAUSE, "Pause", running && !stopped);
        b(ui, CMD_STEP_OVER, "Step Over", stopped);
        b(ui, CMD_STEP_INTO, "Step Into", stopped);
        b(ui, CMD_STEP_OUT, "Step Out", stopped);
        b(ui, CMD_STOP, "Stop", running);
        if state.live() > 1 {
            b(ui, CMD_STOP_ALL, "Stop All", true);
        }
        if let Some(busy) = &state.busy {
            ui.busy();
            ui.label(busy);
        } else if !state.status.is_empty() {
            ui.label(RichText::new(&state.status).italics());
        } else if let Some(r) = state.run() {
            ui.label(RichText::new(&r.status).italics());
        }
    });
    // the sessions
    if !state.runs.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label("Sessions:");
            for (i, r) in state.runs.iter().enumerate() {
                let text = if r.ended {
                    RichText::new(format!("{} — {}", r.name, r.status)).weak()
                } else {
                    RichText::new(format!("{} — {}", r.name, r.status))
                };
                if ui.selectable_label(state.active == i, text).clicked() {
                    acts.push(Act::Select(i));
                }
                if r.ended && ui.small_button("✖").on_hover_text("Remove").clicked() {
                    acts.push(Act::Close(i));
                }
            }
        });
    }
    ui.separator();
    let run = state.runs.get(state.active);
    let edit = &mut Edits {
        open: &mut state.value_edit,
        watch: false,
    };
    if let Some(e) = run.and_then(|r| r.exception.as_ref()) {
        let what = match (e.name.is_empty(), e.message.is_empty()) {
            (false, false) => format!("{}: {}", e.name, e.message),
            (true, true) => "Stopped on an exception".into(),
            _ => format!("{}{}", e.name, e.message),
        };
        let r = ui.add(egui::Label::new(RichText::new(what).color(roles().bad).strong()).wrap());
        if !e.trace.is_empty() {
            r.on_hover_text(RichText::new(&e.trace).monospace());
        }
    }
    if let Some(what) = run.and_then(|r| r.changed.as_ref()) {
        ui.add(egui::Label::new(RichText::new(what).strong().monospace()).wrap());
    }
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        if let Some(run) = run.filter(|r| !r.threads.is_empty()) {
            ui.label(RichText::new("Threads").strong());
            egui::ScrollArea::vertical()
                .id_salt("dap_threads")
                .max_height(90.0)
                .show(ui, |ui| {
                    for t in &run.threads {
                        let state = if t.stopped { "paused" } else { "running" };
                        let r = ui
                            .selectable_label(t.id == run.thread, format!("{}  ({state})", t.name));
                        if r.on_hover_text(crate::said!("Thread {}", t.id)).clicked() {
                            acts.push(Act::Thread(t.id));
                        }
                    }
                });
        }
        ui.label(RichText::new("Call Stack").strong());
        egui::ScrollArea::vertical()
            .id_salt("dap_stack")
            .max_height(120.0)
            .show(ui, |ui| {
                for f in run.map(|r| r.frames.as_slice()).unwrap_or_default() {
                    let place = match &f.path {
                        Some(p) => format!(
                            "{}:{}",
                            p.file_name()
                                .map(|n| n.to_string_lossy())
                                .unwrap_or_default(),
                            f.line
                        ),
                        None => String::new(),
                    };
                    let on = run.is_some_and(|r| r.frame == Some(f.id));
                    if ui
                        .selectable_label(on, format!("{}  {place}", f.name))
                        .clicked()
                    {
                        acts.push(Act::Frame(f.id));
                        if let Some(p) = &f.path {
                            acts.push(Act::Reveal(p.clone(), f.line.saturating_sub(1)));
                        }
                    }
                }
            });
        ui.label(RichText::new("Breakpoints").strong());
        egui::ScrollArea::vertical()
            .id_salt("dap_bps")
            .max_height(120.0)
            .show(ui, |ui| {
                let live = run.filter(|r| !r.ended);
                let low = live.is_some_and(|r| !r.data.is_empty() || r.code.has_breakpoints());
                if breakpoints.is_empty() && !low {
                    ui.weak(
                        "None: click in the margin, or Zed Extensions > Debug > Toggle Breakpoint.",
                    );
                }
                for (p, lines) in breakpoints {
                    for (&l, bp) in lines {
                        ui.horizontal(|ui| {
                            let mut on = !bp.disabled;
                            if ui.checkbox(&mut on, "").changed() {
                                let mut b = bp.clone();
                                b.disabled = !on;
                                acts.push(Act::SetBreakpoint(p.clone(), l, b));
                            }
                            let verified = run
                                .filter(|r| !r.ended)
                                .and_then(|r| r.verified.get(p))
                                .and_then(|v| v.iter().find(|(x, _)| *x == l + 1))
                                .map(|(_, ok)| *ok);
                            let sym = symbol(bp, verified);
                            let dot = match (sym.shape, sym.back == egui::Color32::TRANSPARENT) {
                                (1, _) => "◆",
                                (_, true) => "○",
                                (20, _) => "⊖",
                                _ => "●",
                            };
                            let colour = if sym.back == egui::Color32::TRANSPARENT {
                                sym.fore
                            } else {
                                sym.back
                            };
                            ui.colored_label(colour, dot);
                            let name = p
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            if ui.link(format!("{name}:{}", l + 1)).clicked() {
                                acts.push(Act::Reveal(p.clone(), l));
                            }
                            let what = bp.describe();
                            if !what.is_empty() {
                                ui.label(RichText::new(what).small().weak());
                            }
                            if ui.small_button("✎").on_hover_text("Edit").clicked() {
                                acts.push(Act::EditBreakpoint(p.clone(), l));
                            }
                            if ui.small_button("✖").on_hover_text("Remove").clicked() {
                                acts.push(Act::RemoveBreakpoint(p.clone(), l));
                            }
                        });
                    }
                }
                if let Some(run) = live {
                    low_level::breakpoints_ui(ui, run, acts);
                }
            });
        ui.label(RichText::new("Stop on Exceptions").strong());
        // those of the session that runs, else of the adapter chosen
        let adapter = run
            .filter(|r| !r.ended)
            .map(|r| r.session.adapter_id.as_str())
            .or(state.adapter.as_deref())
            .or(list.first().map(|(a, _, _)| a.as_str()));
        egui::ScrollArea::vertical()
            .id_salt("dap_exceptions")
            .max_height(110.0)
            .show(ui, |ui| exceptions_ui(ui, exceptions, adapter, acts));
        let ui = &mut cols[1];
        ui.label(RichText::new("Variables").strong());
        egui::ScrollArea::vertical()
            .id_salt("dap_vars")
            .max_height(260.0)
            .show(ui, |ui| {
                if let Some(run) = run {
                    if let Some(e) = &run.not_set {
                        ui.colored_label(roles().bad, e);
                    }
                    for (scope, vars) in &run.scopes {
                        let place = low_level::Place::scope(&scope.name);
                        let title = RichText::new(&scope.name).underline();
                        if vars.is_empty() && scope.reference != 0 {
                            // read when it is opened, as registers often are
                            ui.horizontal(|ui| {
                                expander(ui, scope, run, &[], acts);
                                ui.label(title);
                            });
                            children(ui, scope, &place, run, edit, &mut Vec::new(), acts);
                            continue;
                        }
                        ui.label(title);
                        let above = &mut Vec::new();
                        variable_rows(ui, vars, scope.reference, &place, run, edit, above, acts);
                    }
                }
            });
    });
    ui.separator();
    ui.label(RichText::new("Output").strong());
    egui::ScrollArea::vertical()
        .id_salt("dap_output")
        .max_height(140.0)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            let text = run.map(|r| r.output.as_str()).unwrap_or("");
            ui.add(egui::Label::new(RichText::new(text).monospace()).wrap());
        });
    ui.horizontal(|ui| {
        let resp = ui.add_enabled(
            stopped,
            egui::TextEdit::singleline(&mut state.console)
                .hint_text("Evaluate an expression")
                .desired_width(f32::INFINITY),
        );
        if resp.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && !state.console.trim().is_empty()
        {
            acts.push(Act::Evaluate(std::mem::take(&mut state.console)));
            resp.request_focus();
        }
    });
}

fn watch_ui(app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let watches = &app.debugger.watches;
    let state = &mut app.debugger.state;
    let run = state.runs.get(state.active).filter(|r| !r.ended);
    let stopped = run.is_some_and(|r| r.stopped);
    let edit = &mut Edits {
        open: &mut state.value_edit,
        watch: true,
    };
    if let Some(e) = run.and_then(|r| r.not_set.as_ref()) {
        ui.colored_label(roles().bad, e);
    }
    egui::ScrollArea::vertical()
        .id_salt("dap_watch")
        .auto_shrink([false, true])
        .max_height(ui.available_height() - 30.0)
        .show(ui, |ui| {
            if watches.is_empty() {
                ui.weak("Add an expression below, or select text and use Zed Extensions > Debug > Add Selection to Watch.");
            }
            for (i, w) in watches.iter().enumerate() {
                let value = run.and_then(|r| r.watches.iter().find(|x| x.expression == *w));
                ui.horizontal(|ui| {
                    match (value, run) {
                        (Some(Watch { result: Ok(v), .. }), Some(run)) => {
                            expander(ui, v, run, &[], acts);
                            ui.label(RichText::new(w).strong());
                            let target = run.target(w).filter(|_| stopped && !v.read_only);
                            let more =
                                low_level::More::with(run, None, v, Some(w.clone()), w.starts_with('$'));
                            value_ui(ui, v, target, more, stopped, edit, acts);
                        }
                        (Some(Watch { result: Err(e), .. }), _) => {
                            ui.add_space(18.0);
                            ui.label(RichText::new(w).strong());
                            ui.label(RichText::new(e).small().color(roles().bad));
                        }
                        _ => {
                            ui.add_space(18.0);
                            ui.label(RichText::new(w).strong());
                            ui.label(RichText::new("not available").small().weak());
                        }
                    }
                    if ui.small_button("✖").on_hover_text("Remove").clicked() {
                        let mut list = watches.clone();
                        list.remove(i);
                        acts.push(Act::Watches(list));
                    }
                });
                if let (Some(Watch { result: Ok(v), .. }), Some(run)) = (value, run) {
                    let inside = low_level::Place::default().inside(v, Some(w.clone()));
                    children(ui, v, &inside, run, edit, &mut Vec::new(), acts);
                }
            }
        });
    let resp = ui.add(
        egui::TextEdit::singleline(&mut state.watch_input)
            .hint_text("Add an expression to watch")
            .desired_width(f32::INFINITY),
    );
    if resp.lost_focus()
        && ui.input(|i| i.key_pressed(egui::Key::Enter))
        && !state.watch_input.trim().is_empty()
    {
        let mut list = watches.clone();
        list.push(std::mem::take(&mut state.watch_input).trim().to_string());
        acts.push(Act::Watches(list));
        resp.request_focus();
    }
}

/// The Edit Breakpoint dialog: condition, hit count, log message.
fn breakpoint_dialog(app: &mut App, ctx: &egui::Context, acts: &mut Vec<Act>) {
    let caps = app
        .debugger
        .state
        .run()
        .filter(|r| !r.ended)
        .and_then(|r| r.caps);
    let Some(ed) = &mut app.debugger.state.editing else {
        return;
    };
    let mut done = None; // Some(save?)
    let mut remove = false;
    let name = ed
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let title = if ed.new {
        "Add Breakpoint"
    } else {
        "Edit Breakpoint"
    };
    egui::Window::new(title)
        .id(egui::Id::unique("dap_edit_breakpoint"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.label(format!("{name}, line {}", ed.line + 1));
            let mut enabled = !ed.bp.disabled;
            ui.checkbox(&mut enabled, "Enabled");
            ed.bp.disabled = !enabled;
            egui::Grid::new("dap_bp_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Condition:");
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.bp.condition)
                            .hint_text("stop when this is true: x > 10")
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    );
                    ui.end_row();
                    ui.label("Hit count:");
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.bp.hit_condition)
                            .hint_text("5 (from the 5th hit on), ==5, >5, %5")
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    );
                    ui.end_row();
                    ui.label("Log message:");
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut ed.bp.log_message)
                            .hint_text("write this instead of stopping: x is {x}")
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    );
                    if std::mem::take(&mut ed.focus_log) {
                        r.request_focus();
                    }
                    ui.end_row();
                });
            if let Some(c) = caps {
                let mut by_us = Vec::new();
                if !c.conditional_breakpoints && !ed.bp.condition.trim().is_empty() {
                    by_us.push("the condition");
                }
                if !c.hit_conditional_breakpoints && !ed.bp.hit_condition.trim().is_empty() {
                    by_us.push("the hit count");
                }
                if !c.log_points && ed.bp.is_logpoint() {
                    by_us.push("the log message");
                }
                if !by_us.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "This debug adapter cannot do {} itself: NotepadEX does, \
                             stopping on the line for a moment.",
                            by_us.join(", ")
                        ))
                        .small()
                        .weak(),
                    );
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    done = Some(true);
                }
                if !ed.new && ui.button("Remove").clicked() {
                    remove = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    done = Some(false);
                }
            });
        });
    if remove {
        acts.push(Act::RemoveBreakpoint(ed.path.clone(), ed.line));
        app.debugger.state.editing = None;
    } else if let Some(save) = done {
        if save {
            acts.push(Act::SetBreakpoint(ed.path.clone(), ed.line, ed.bp.clone()));
        }
        app.debugger.state.editing = None;
    }
}

fn apply(app: &mut App, ctx: &egui::Context, acts: Vec<Act>) {
    for act in acts {
        let state = &mut app.debugger.state;
        match act {
            Act::Run(id) => command(app, ctx, id),
            Act::AskConfig => ask_config(app, ctx),
            Act::Frame(id) => state.send(Command::Frame(id)),
            Act::Reveal(p, l) => reveal(app, &p, l),
            Act::Expand(r) => {
                if let Some(run) = state.runs.get_mut(state.active) {
                    run.expanded.insert(r);
                    if let Some((s, _)) = run.scopes.iter().find(|(s, _)| s.reference == r) {
                        run.open_scopes.insert(s.name.clone());
                    }
                    if !run.children.contains_key(&r) {
                        run.send(Command::Expand(r));
                    }
                }
            }
            Act::Collapse(r) => {
                if let Some(run) = state.runs.get_mut(state.active) {
                    run.expanded.remove(&r);
                    if let Some((s, _)) = run.scopes.iter().find(|(s, _)| s.reference == r) {
                        run.open_scopes.remove(&s.name);
                    }
                }
            }
            Act::WatchData(target, access) => {
                if let Some(run) = state.runs.get_mut(state.active) {
                    run.not_set = None;
                    run.send(Command::WatchData(target, access));
                }
            }
            Act::UnwatchData(key) => state.send(Command::UnwatchData(key)),
            Act::ShowMemory(at) => low_level::show_memory(state, at),
            Act::ShowCode(at) => low_level::show_code(state, at),
            Act::FollowCode => low_level::follow_code(state),
            Act::ToggleInstruction(a) => low_level::toggle_instruction(state, a),
            Act::RemoveBreakpoint(p, l) => set_breakpoint(app, &p, l, None),
            Act::SetBreakpoint(p, l, b) => set_breakpoint(app, &p, l, Some(b)),
            Act::EditBreakpoint(p, l) => edit_breakpoint(app, &p, l, false),
            Act::Scenario(i) => choose_scenario(app, i),
            Act::AddSetting(name, value) => {
                let state = &mut app.debugger.state;
                let config = if state.config.trim().is_empty() {
                    Value::Object(Default::default())
                } else {
                    match serde_json::from_str(&jsonc(&state.config)) {
                        Ok(v) => v,
                        Err(_) => continue,
                    }
                };
                let config = dap_ext::add_setting(&config, &name, value);
                state.config = serde_json::to_string_pretty(&config).unwrap_or_default();
                state.scenario = None;
            }
            Act::ReloadScenarios => {
                load_scenarios(app, ctx);
                locate_scenarios(app, ctx);
            }
            Act::Select(i) => {
                state.active = i;
                app.debugger.current = state.run().and_then(|r| r.at.clone());
                if let Some((p, l)) = app.debugger.current.clone() {
                    reveal(app, &p, l);
                }
            }
            Act::Close(i) => {
                if i < state.runs.len() && state.runs[i].ended {
                    state.runs.remove(i);
                    if state.active >= i && state.active > 0 {
                        state.active -= 1;
                    }
                }
            }
            Act::Watches(list) => set_watches(app, list),
            Act::Thread(id) => state.send(Command::Thread(id)),
            Act::Exception(adapter, filter, choice) => {
                set_exception(app, &adapter, &filter, choice)
            }
            Act::EditValue(target, text, watch) => {
                state.value_edit = Some(ValueEdit {
                    target,
                    watch,
                    text,
                    focus: true,
                });
            }
            Act::CancelValue => state.value_edit = None,
            Act::SetValue(target, value) => {
                state.value_edit = None;
                if let Some(run) = state.runs.get_mut(state.active) {
                    run.not_set = None;
                    run.send(match target {
                        Target::Variable(container, name, evaluate_name) => Command::SetVariable {
                            container,
                            name,
                            evaluate_name,
                            value,
                        },
                        Target::Expression(expression) => {
                            Command::SetExpression { expression, value }
                        }
                    });
                }
            }
            Act::Evaluate(expr) => {
                if let Some(run) = state.runs.get_mut(state.active) {
                    push_output(&mut run.output, &format!("> {expr}\n"));
                    run.send(Command::Evaluate(expr));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zed_debug_json() {
        let text = r#"// scenarios
        [
          {
            "label": "Run tests",
            "adapter": "Debugpy",
            "request": "launch",
            "program": "$ZED_WORKTREE_ROOT/main.py",
            "build": { "command": "make" },
            "args": ["-v"], // trailing comma next
          },
          { "label": "no adapter" }
        ]"#;
        let list = parse_debug_json(text, "x").unwrap();
        assert_eq!(list.len(), 1);
        let s = &list[0];
        assert_eq!(
            (s.label.as_str(), s.adapter.as_str()),
            ("Run tests", "Debugpy")
        );
        assert_eq!(s.config["program"], "$ZED_WORKTREE_ROOT/main.py");
        assert_eq!(s.config["args"][0], "-v");
        assert!(s.config.get("build").is_none() && s.config.get("label").is_none());
        assert!(
            matches!(&s.build, Some(Build::Template { task, locator: None }) if task.command == "make")
        );
        assert!(parse_debug_json("{}", "x").is_err());
    }

    #[test]
    fn vscode_launch_json() {
        let text = r#"{
          "version": "0.2.0",
          "configurations": [
            {
              "name": "Python: file",
              "type": "debugpy",
              "request": "launch",
              "program": "${file}",
              "cwd": "${workspaceFolder}",
              "preLaunchTask": "build"
            },
            { "name": "Node", "type": "pwa-node", "request": "attach", "port": 9229 }
          ]
        }"#;
        let list = parse_launch_json(text, "x").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].adapter, "Debugpy");
        assert_eq!(list[0].config["program"], "${ZED_FILE}");
        assert_eq!(list[0].config["cwd"], "${ZED_WORKTREE_ROOT}");
        assert!(list[0].config.get("preLaunchTask").is_none());
        assert_eq!(list[0].build, Some(Build::Task("build".into())));
        assert_eq!(list[1].build, None);
        assert_eq!(list[1].adapter, "JavaScript");
        assert_eq!(list[1].config["port"], 9229);
    }

    #[test]
    fn variables_are_filled_in_strings_only() {
        let mut v = serde_json::json!({
            "program": "${ZED_FILE}",
            "args": ["$ZED_ROW", 3],
            "env": {"A": "x\\y \"q\""},
        });
        let vars: crate::tasks::Context = [
            ("ZED_FILE".to_string(), r#"C:\a "b".py"#.to_string()),
            ("ZED_ROW".to_string(), "7".to_string()),
        ]
        .into_iter()
        .collect();
        substitute(&mut v, &vars);
        assert_eq!(v["program"], r#"C:\a "b".py"#);
        assert_eq!(v["args"][0], "7");
        assert_eq!(v["args"][1], 3);
        assert_eq!(v["env"]["A"], "x\\y \"q\"");
    }

    #[test]
    fn exception_choices_are_saved_and_read_back() {
        let filter = |id: &str, default| ExceptionFilter {
            id: id.into(),
            label: id.to_uppercase(),
            default,
            ..Default::default()
        };
        let mut e = Exceptions::default();
        e.filters.insert(
            "debugpy".into(),
            vec![filter("raised", false), filter("uncaught", true)],
        );
        let on = ExceptionChoice {
            on: true,
            condition: "ValueError".into(),
        };
        e.choices.insert(
            "debugpy".into(),
            [("raised".to_string(), on.clone())].into(),
        );
        let back = Exceptions::from_json(&e.to_json());
        assert_eq!(back.filters, e.filters);
        assert_eq!(back.choices, e.choices);
        // an adapter's id is written in different ways
        let filters = back.filters("Debugpy").unwrap();
        assert_eq!(back.choice("Debugpy", &filters[0]), on);
        assert!(back.choice("Debugpy", &filters[1]).on);
        assert!(Exceptions::from_json(&Value::Null).filters.is_empty());
    }

    #[test]
    fn open_variables_stay_open_when_read_again() {
        let var = |name: &str, reference| Variable {
            name: name.into(),
            value: "x".into(),
            kind: None,
            reference,
            evaluate_name: None,
            read_only: false,
            memory: None,
        };
        let old = [var("a", 1), var("b", 2), var("c", 3), var("d", 4)];
        let new = [var("a", 1), var("b", 9), var("c", 0), var("d", 4)];
        let mut expanded = HashSet::from([1, 2, 3]);
        let mut children = HashMap::from([(2, vec![var("in b", 0)])]);
        let ask = carry(&old, &new, &mut expanded, &mut children);
        assert_eq!(ask, vec![1, 9]);
        assert_eq!(expanded, HashSet::from([1, 9]));
        assert_eq!(children[&9][0].name, "in b");
        assert!(!children.contains_key(&2));
    }

    #[test]
    fn disabled_breakpoints_are_not_sent() {
        let mut lines = BTreeMap::new();
        lines.insert(0, Breakpoint::default());
        lines.insert(
            4,
            Breakpoint {
                disabled: true,
                ..Default::default()
            },
        );
        lines.insert(
            6,
            Breakpoint {
                condition: " x ".into(),
                log_message: "".into(),
                ..Default::default()
            },
        );
        let sent = dap_breakpoints(&lines);
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], SourceBreakpoint::at(1));
        assert_eq!(sent[1].line, 7);
        assert_eq!(sent[1].condition.as_deref(), Some("x"));
        assert_eq!(sent[1].log_message, None);
    }
}
