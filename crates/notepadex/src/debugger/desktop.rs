//! The desktop side of the debugger: sessions on threads of their own,
//! the Debugger and Watch panels, the Edit Breakpoint dialog and the
//! `debug.json` scenarios.

use super::*;
use crate::ext_host;
use egui::RichText;
use nex_ext_host::dap::{
    AdapterStart, Capabilities, Command, Frame, Session, SessionStart, SourceBreakpoint, Update,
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
    /// A session started (its name), or why not.
    Started(String, Result<Session, String>),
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
    output: String,
    verified: HashMap<PathBuf, Vec<(usize, bool)>>,
    watches: Vec<Watch>,
    caps: Option<Capabilities>,
}

impl Run {
    fn new(name: String, session: Session) -> Run {
        Run {
            name,
            session,
            ended: false,
            stopped: false,
            status: "Starting...".into(),
            at: None,
            frames: Vec::new(),
            frame: None,
            scopes: Vec::new(),
            children: HashMap::new(),
            expanded: HashSet::new(),
            output: String::new(),
            verified: HashMap::new(),
            watches: Vec::new(),
            caps: None,
        }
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
            tx,
            rx,
            busy: None,
            status: String::new(),
            runs: Vec::new(),
            active: 0,
            console: String::new(),
            watch_input: String::new(),
            editing: None,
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

fn chosen(app: &App) -> Option<(String, ExtensionInfo)> {
    let list = adapters(app);
    let name = app.debugger.state.adapter.clone();
    list.into_iter()
        .find(|(a, _, _)| name.as_deref().is_none_or(|n| n == a))
        .map(|(a, _, i)| (a, i))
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
            config.remove("build");
            config.remove("tcp_connection");
            Some(Scenario {
                label,
                adapter,
                config: Value::Object(config),
                source: source.to_string(),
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
            for k in [
                "presentation",
                "preLaunchTask",
                "postDebugTask",
                "internalConsoleOptions",
            ] {
                config.remove(k);
            }
            let mut config = Value::Object(config);
            vscode_vars(&mut config);
            Some(Scenario {
                label,
                adapter,
                config,
                source: source.to_string(),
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
        out.push((r.join(".zed").join("debug.json"), false));
        out.push((r.join(".vscode").join("launch.json"), true));
    }
    out.push((crate::app::config_dir().join("debug.json"), false));
    out
}

fn load_scenarios(app: &mut App) {
    let mut list = Vec::new();
    let mut errors = Vec::new();
    for (path, vscode) in scenario_files(app) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let source = path.display().to_string();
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
                "No installed extension has the {} debug adapter.",
                s.adapter
            )
        };
    }
}

/// Opens the project's `.zed/debug.json`, made with an example first.
fn edit_scenarios(app: &mut App, ctx: &egui::Context) {
    let path = match root(app) {
        Some(r) => r.join(".zed").join("debug.json"),
        None => crate::app::config_dir().join("debug.json"),
    };
    if !path.exists() {
        let adapter = adapters(app)
            .first()
            .map(|(a, _, _)| a.clone())
            .unwrap_or_else(|| "Debugpy".into());
        let example = format!(
            "// Debug scenarios of this project, in Zed's format: the Debugger lists them.\n\
// \"adapter\" names the debug adapter of an installed extension; the other\n\
// fields are the adapter's own launch or attach settings.\n\
// Variables: $ZED_FILE, $ZED_FILENAME, $ZED_DIRNAME, $ZED_STEM, $ZED_RELATIVE_FILE,\n\
// $ZED_WORKTREE_ROOT, $ZED_ROW, $ZED_SELECTED_TEXT, with a default: ${{ZED_ROW:1}}\n\
[\n  {{\n    \"label\": \"Debug the current file\",\n    \"adapter\": \"{adapter}\",\n    \"request\": \"launch\",\n    \"program\": \"$ZED_FILE\",\n    \"cwd\": \"$ZED_WORKTREE_ROOT\"\n  }}\n]\n"
        );
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(&path, example) {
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
        let result = ext_host::load(&info)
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
            Some(a) => format!("No installed extension has the {a} debug adapter."),
            None => "No debug adapter: install an extension that provides one.".into(),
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
    let vars = crate::tasks::context(app, app.active);
    substitute(&mut config, &vars);
    let config = config.to_string();
    let root = root(app).unwrap_or_else(|| PathBuf::from("."));
    let breakpoints: BTreeMap<PathBuf, Vec<SourceBreakpoint>> = app
        .debugger
        .breakpoints
        .iter()
        .map(|(p, ls)| (p.clone(), dap_breakpoints(ls)))
        .filter(|(_, ls)| !ls.is_empty())
        .collect();
    let watches = app.debugger.watches.clone();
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
    // ended sessions make room
    let selected = state.run().map(|r| r as *const Run);
    state.runs.retain(|r| !r.ended);
    state.active = selected
        .and_then(|p| state.runs.iter().position(|r| std::ptr::eq(r, p)))
        .unwrap_or(0);
    let tx = state.tx.clone();
    let ctx = ctx.clone();
    state.busy = Some(format!("Starting {name}..."));
    state.status.clear();
    std::thread::spawn(move || {
        let result = (|| {
            let ext = ext_host::load(&info)?;
            let kind = ext
                .dap_request_kind(&adapter, &config)
                .unwrap_or(StartDebuggingRequestArgumentsRequest::Launch);
            let task = DebugTaskDefinition {
                label: "NotepadEX".into(),
                adapter: adapter.clone(),
                config: config.clone(),
                tcp_connection: None,
            };
            let bin = ext.get_dap_binary(&adapter, task, None, ext_host::worktree(&root))?;
            let request = match bin.request_args.request {
                StartDebuggingRequestArgumentsRequest::Attach => "attach",
                StartDebuggingRequestArgumentsRequest::Launch => match kind {
                    StartDebuggingRequestArgumentsRequest::Attach => "attach",
                    _ => "launch",
                },
            };
            let configuration: Value = serde_json::from_str(&bin.request_args.configuration)
                .map_err(|e| format!("the configuration is not JSON: {e}"))?;
            let tcp = bin.connection.map(|c| {
                let ip: std::net::IpAddr = c.host.into();
                (
                    ip.to_string(),
                    c.port,
                    c.timeout.map(std::time::Duration::from_millis),
                )
            });
            let start = SessionStart {
                adapter_id: adapter.clone(),
                adapter: AdapterStart {
                    program: bin.command.as_deref().map(|c| ext_host::program(&info, c)),
                    args: bin.arguments,
                    env: bin.envs,
                    cwd: bin.cwd.map(PathBuf::from).or(Some(root)),
                    tcp,
                },
                request: request.into(),
                configuration,
                breakpoints,
                watches,
            };
            let wake = ctx.clone();
            Ok(Session::start(start, move || wake.request_repaint()))
        })();
        let _ = tx.send(Job::Started(name, result));
        ctx.request_repaint();
    });
}

pub fn command(app: &mut App, ctx: &egui::Context, id: i32) {
    let state = &mut app.debugger.state;
    let live = state.run().is_some_and(|r| !r.ended);
    match id {
        CMD_DEBUGGER => {
            state.window_open = true;
            load_scenarios(app);
            let state = &mut app.debugger.state;
            if state.config.is_empty() {
                if state.scenarios.is_empty() {
                    ask_config(app, ctx);
                } else {
                    choose_scenario(app, Some(0));
                }
            }
        }
        CMD_WATCH => state.watch_open = !state.watch_open,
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
    let known = app
        .tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(path));
    match known {
        Some(i) => app.activate(i),
        None if path.is_file() => app.open_path(path),
        None => return,
    }
    let tab = &mut app.tabs[app.active];
    if tab.doc.path.as_deref() == Some(path) {
        let pos = tab
            .doc
            .line_start(line.min(tab.doc.len_lines().saturating_sub(1)));
        tab.doc.set_caret(pos, false);
        tab.view.reveal_caret = true;
        tab.view.desired_col = None;
    }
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
    while let Ok(job) = app.debugger.state.rx.try_recv() {
        let state = &mut app.debugger.state;
        state.busy = None;
        match job {
            Job::Config(Ok(c)) => state.config = c,
            Job::Config(Err(e)) => state.status = e,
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
    let mut stop_at = None;
    let mut children = Vec::new();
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
                    run.status = "Running".into();
                    run.at = None;
                }
                Update::Stopped {
                    reason,
                    frames,
                    scopes,
                    ..
                } => {
                    run.stopped = true;
                    run.status = format!("Paused ({reason})");
                    run.frame = frames.first().map(|f| f.id);
                    run.at = frames
                        .first()
                        .and_then(|f| Some((f.path.clone()?, f.line.saturating_sub(1))));
                    run.frames = frames;
                    run.scopes = scopes;
                    run.children.clear();
                    run.expanded.clear();
                    stop_at = run.at.clone();
                    // the session that stopped is the one shown
                    state.active = i;
                    state.window_open = true;
                }
                Update::Scopes(id, scopes) => {
                    run.frame = Some(id);
                    run.scopes = scopes;
                    run.children.clear();
                    run.expanded.clear();
                }
                Update::Children(r, vars) => {
                    run.children.insert(r, vars);
                }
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
                Update::Watches(w) => run.watches = w,
                Update::Child(start) => children.push((format!("{} (child)", run.name), start)),
                Update::Ended(err) => {
                    run.ended = true;
                    run.stopped = false;
                    run.at = None;
                    run.frames.clear();
                    run.scopes.clear();
                    run.children.clear();
                    run.status = match err {
                        Some(e) => format!("Ended: {e}"),
                        None => "Ended".into(),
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
    Select(usize),
    Close(usize),
    Watches(Vec<String>),
    Evaluate(String),
}

fn variable_rows(
    ui: &mut egui::Ui,
    vars: &[Variable],
    run: &Run,
    depth: usize,
    acts: &mut Vec<Act>,
) {
    for v in vars {
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 14.0);
            expander(ui, v, run, acts);
            ui.label(RichText::new(&v.name).strong());
            ui.label(RichText::new(&v.value).monospace());
            if let Some(k) = &v.kind {
                ui.label(RichText::new(k).small().weak());
            }
        });
        children(ui, v, run, depth, acts);
    }
}

fn expander(ui: &mut egui::Ui, v: &Variable, run: &Run, acts: &mut Vec<Act>) {
    if v.reference != 0 {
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

fn children(ui: &mut egui::Ui, v: &Variable, run: &Run, depth: usize, acts: &mut Vec<Act>) {
    if v.reference != 0 && run.expanded.contains(&v.reference) {
        if let Some(children) = run.children.get(&v.reference) {
            variable_rows(ui, children, run, depth + 1, acts);
        }
    }
}

/// The Debugger, the Watch panel and the Edit Breakpoint dialog; the two
/// panels docked or floating as the docking manager has them.
pub fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = &ui.ctx().clone();
    let mut acts = Vec::new();
    breakpoint_dialog(app, ctx, &mut acts);
    let state = &app.debugger.state;
    if !state.window_open && !state.watch_open {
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
    app.panels.dock = dock;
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
    let breakpoints = &app.debugger.breakpoints;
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
        ui.colored_label(egui::Color32::from_rgb(0xD0, 0x40, 0x40), e);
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
                    .selected_text(current.clone().unwrap_or_else(|| "(none installed)".into()))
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
            ui.spinner();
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
    let run = state.run();
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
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
                if breakpoints.is_empty() {
                    ui.weak(
                        "None: click in the margin, or Extensions > Debug > Toggle Breakpoint.",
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
            });
        let ui = &mut cols[1];
        ui.label(RichText::new("Variables").strong());
        egui::ScrollArea::vertical()
            .id_salt("dap_vars")
            .max_height(260.0)
            .show(ui, |ui| {
                if let Some(run) = run {
                    for (scope, vars) in &run.scopes {
                        ui.label(RichText::new(&scope.name).underline());
                        variable_rows(ui, vars, run, 0, acts);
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
    egui::ScrollArea::vertical()
        .id_salt("dap_watch")
        .auto_shrink([false, true])
        .max_height(ui.available_height() - 30.0)
        .show(ui, |ui| {
            if watches.is_empty() {
                ui.weak("Add an expression below, or select text and use Extensions > Debug > Add Selection to Watch.");
            }
            for (i, w) in watches.iter().enumerate() {
                let value = run.and_then(|r| r.watches.iter().find(|x| x.expression == *w));
                ui.horizontal(|ui| {
                    match (value, run) {
                        (Some(Watch { result: Ok(v), .. }), Some(run)) => {
                            expander(ui, v, run, acts);
                            ui.label(RichText::new(w).strong());
                            let text = RichText::new(&v.value).monospace();
                            ui.label(if stopped { text } else { text.weak() });
                            if let Some(k) = &v.kind {
                                ui.label(RichText::new(k).small().weak());
                            }
                        }
                        (Some(Watch { result: Err(e), .. }), _) => {
                            ui.add_space(18.0);
                            ui.label(RichText::new(w).strong());
                            ui.label(RichText::new(e).small().color(egui::Color32::from_rgb(0xD0, 0x40, 0x40)));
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
                    children(ui, v, run, 0, acts);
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
                            .desired_width(300.0),
                    );
                    ui.end_row();
                    ui.label("Hit count:");
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.bp.hit_condition)
                            .hint_text("5 (from the 5th hit on), ==5, >5, %5")
                            .desired_width(300.0),
                    );
                    ui.end_row();
                    ui.label("Log message:");
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut ed.bp.log_message)
                            .hint_text("write this instead of stopping: x is {x}")
                            .desired_width(300.0),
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
                    if !run.children.contains_key(&r) {
                        run.send(Command::Expand(r));
                    }
                }
            }
            Act::Collapse(r) => {
                if let Some(run) = state.runs.get_mut(state.active) {
                    run.expanded.remove(&r);
                }
            }
            Act::RemoveBreakpoint(p, l) => set_breakpoint(app, &p, l, None),
            Act::SetBreakpoint(p, l, b) => set_breakpoint(app, &p, l, Some(b)),
            Act::EditBreakpoint(p, l) => edit_breakpoint(app, &p, l, false),
            Act::Scenario(i) => choose_scenario(app, i),
            Act::ReloadScenarios => load_scenarios(app),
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
