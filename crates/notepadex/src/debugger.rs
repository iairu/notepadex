//! The debugger: debug adapters of extensions (Debug Adapter Protocol),
//! as zedex runs them. Extensions > Debug: breakpoints on lines, a Debugger
//! window to start a session, step through it and look at the call stack,
//! variables and output.

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Breakpoints, and the session (desktop).
#[derive(Default)]
pub struct Debugger {
    /// Breakpoint lines (0-based) by file.
    pub breakpoints: BTreeMap<PathBuf, BTreeSet<usize>>,
    /// Where the program stopped (0-based line).
    pub current: Option<(PathBuf, usize)>,
    #[cfg(not(target_arch = "wasm32"))]
    state: desktop::State,
}

pub const CMD_DEBUGGER: i32 = 910_007;
pub const CMD_BREAKPOINT: i32 = 910_008;
pub const CMD_CONTINUE: i32 = 910_020;
pub const CMD_STEP_OVER: i32 = 910_021;
pub const CMD_STEP_INTO: i32 = 910_022;
pub const CMD_STEP_OUT: i32 = 910_023;
pub const CMD_STOP: i32 = 910_024;
pub const CMD_PAUSE: i32 = 910_025;

/// The commands for the Extensions > Debug menu and the command palette.
pub const COMMANDS: &[(i32, &str)] = &[
    (CMD_DEBUGGER, "Debugger..."),
    (CMD_BREAKPOINT, "Toggle Breakpoint"),
    (CMD_CONTINUE, "Start / Continue"),
    (CMD_PAUSE, "Pause"),
    (CMD_STEP_OVER, "Step Over"),
    (CMD_STEP_INTO, "Step Into"),
    (CMD_STEP_OUT, "Step Out"),
    (CMD_STOP, "Stop Debugging"),
];

const BREAKPOINT: egui::Color32 = egui::Color32::from_rgb(0xE5, 0x14, 0x00);
const STOPPED_BG: egui::Color32 = egui::Color32::from_rgba_premultiplied(0x60, 0x58, 0x00, 0x60);

/// Breakpoints and the stopped line of the file a view shows, as markers
/// for the editor to draw.
pub fn decorate(app: &App, index: usize, decor: &mut crate::editor::PluginDecor) {
    use crate::editor::MarginSymbol;
    let Some(path) = app.tabs[index].doc.path.as_ref() else {
        return;
    };
    let dbg = &app.debugger;
    if let Some(lines) = dbg.breakpoints.get(path) {
        for &l in lines {
            let look = decor.lines.entry(l).or_default();
            look.symbol = Some(MarginSymbol {
                shape: 0, // SC_MARK_CIRCLE
                fore: BREAKPOINT,
                back: BREAKPOINT,
            });
        }
    }
    if let Some((p, l)) = &dbg.current {
        if p == path {
            let look = decor.lines.entry(*l).or_default();
            look.background = Some(STOPPED_BG);
            look.symbol = Some(MarginSymbol {
                shape: 4, // SC_MARK_SHORTARROW
                fore: egui::Color32::from_rgb(0x20, 0x20, 0x00),
                back: egui::Color32::from_rgb(0xFF, 0xD7, 0x00),
            });
        }
    }
}

/// Toggles the breakpoint on the caret's line of the current document.
pub fn toggle_breakpoint(app: &mut App) {
    let tab = &app.tabs[app.active];
    let Some(path) = tab.doc.path.clone() else {
        app.dialogs.message(
            "Debug",
            "Save the document first: breakpoints are set in files.",
        );
        return;
    };
    let line = tab.doc.line_of(tab.doc.sel.caret);
    let lines = app.debugger.breakpoints.entry(path.clone()).or_default();
    if !lines.remove(&line) {
        lines.insert(line);
    }
    if lines.is_empty() {
        app.debugger.breakpoints.remove(&path);
    }
    #[cfg(not(target_arch = "wasm32"))]
    desktop::breakpoints_changed(app, &path);
}

pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button(crate::native_lang::ui("Debug").as_ref(), |ui| {
        let desktop = !crate::platform::IS_WEB;
        #[cfg(not(target_arch = "wasm32"))]
        let (running, stopped) = desktop::status(app);
        #[cfg(target_arch = "wasm32")]
        let (running, stopped) = (false, false);
        for &(id, text) in COMMANDS {
            let enabled = match id {
                CMD_DEBUGGER | CMD_BREAKPOINT => desktop,
                CMD_CONTINUE => desktop && (!running || stopped),
                CMD_PAUSE => running && !stopped,
                CMD_STOP => running,
                _ => stopped,
            };
            if id == CMD_CONTINUE || id == CMD_STEP_OVER {
                ui.separator();
            }
            let label = crate::native_lang::ui(text);
            if ui
                .add_enabled(enabled, egui::Button::new(label.as_ref()))
                .clicked()
            {
                *clicked = Some(id);
            }
        }
        let _ = app;
    });
}

/// Runs a debug command.
pub fn command(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_BREAKPOINT => toggle_breakpoint(app),
        #[cfg(not(target_arch = "wasm32"))]
        _ => desktop::command(app, ctx, id),
        #[cfg(target_arch = "wasm32")]
        _ => {
            let _ = ctx;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{frame, panel_ui};

#[cfg(target_arch = "wasm32")]
pub fn frame(_app: &mut App, _ctx: &egui::Context) {}

#[cfg(target_arch = "wasm32")]
pub fn panel_ui(_app: &mut App, _ui: &mut egui::Ui) {}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::*;
    use crate::ext_host;
    use egui::RichText;
    use nex_ext_host::dap::{
        AdapterStart, Command, Frame, Session, SessionStart, Update, Variable,
    };
    use nex_ext_host::{
        DebugConfig, DebugRequest, DebugTaskDefinition, ExtensionInfo, LaunchRequest,
        StartDebuggingRequestArgumentsRequest,
    };
    use serde_json::Value;
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    use std::sync::mpsc::{channel, Receiver, Sender};

    enum Job {
        Config(Result<String, String>),
        Started(Result<Session, String>),
    }

    pub struct State {
        window_open: bool,
        /// The chosen adapter, by name.
        adapter: Option<String>,
        config: String,
        tx: Sender<Job>,
        rx: Receiver<Job>,
        busy: Option<String>,
        session: Option<Session>,
        stopped: bool,
        status: String,
        frames: Vec<Frame>,
        frame: Option<i64>,
        scopes: Vec<(Variable, Vec<Variable>)>,
        children: HashMap<i64, Vec<Variable>>,
        expanded: HashSet<i64>,
        output: String,
        console: String,
        verified: HashMap<PathBuf, Vec<(usize, bool)>>,
    }

    impl Default for State {
        fn default() -> Self {
            let (tx, rx) = channel();
            State {
                window_open: false,
                adapter: None,
                config: String::new(),
                tx,
                rx,
                busy: None,
                session: None,
                stopped: false,
                status: String::new(),
                frames: Vec::new(),
                frame: None,
                scopes: Vec::new(),
                children: HashMap::new(),
                expanded: HashSet::new(),
                output: String::new(),
                console: String::new(),
                verified: HashMap::new(),
            }
        }
    }

    /// Whether a session runs, and whether it is stopped.
    pub fn status(app: &App) -> (bool, bool) {
        let s = &app.debugger.state;
        (s.session.is_some(), s.stopped)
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
        app.panels.folders.first().cloned().or_else(|| {
            app.tabs[app.active]
                .doc
                .path
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
        })
    }

    /// Zed's task variables in a configuration.
    fn substitute(app: &App, text: &str) -> String {
        let file = app.tabs[app.active]
            .doc
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let dir = app.tabs[app.active]
            .doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let root = root(app)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let mut out = text.to_string();
        for (name, value) in [
            ("ZED_WORKTREE_ROOT", &root),
            ("ZED_FILE", &file),
            ("ZED_DIRNAME", &dir),
        ] {
            out = out
                .replace(&format!("${{{name}}}"), value)
                .replace(&format!("${name}"), value);
        }
        out
    }

    fn chosen(app: &App) -> Option<(String, ExtensionInfo)> {
        let list = adapters(app);
        let name = app.debugger.state.adapter.clone();
        list.into_iter()
            .find(|(a, _, _)| name.as_deref().is_none_or(|n| n == a))
            .map(|(a, _, i)| (a, i))
    }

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

    fn start(app: &mut App, ctx: &egui::Context) {
        let Some((adapter, info)) = chosen(app) else {
            app.debugger.state.window_open = true;
            app.debugger.state.status =
                "No debug adapter: install an extension that provides one.".into();
            return;
        };
        if app.debugger.state.config.trim().is_empty() {
            app.debugger.state.window_open = true;
            ask_config(app, ctx);
            return;
        }
        let config = substitute(app, &app.debugger.state.config);
        let root = root(app).unwrap_or_else(|| PathBuf::from("."));
        let breakpoints: BTreeMap<PathBuf, Vec<usize>> = app
            .debugger
            .breakpoints
            .iter()
            .map(|(p, ls)| (p.clone(), ls.iter().map(|l| l + 1).collect()))
            .collect();
        let tx = app.debugger.state.tx.clone();
        let ctx = ctx.clone();
        let state = &mut app.debugger.state;
        state.busy = Some(format!("Starting {adapter}..."));
        state.output.clear();
        state.status.clear();
        state.verified.clear();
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
                };
                let wake = ctx.clone();
                Ok(Session::start(start, move || wake.request_repaint()))
            })();
            let _ = tx.send(Job::Started(result));
            ctx.request_repaint();
        });
    }

    pub fn breakpoints_changed(app: &mut App, path: &Path) {
        let lines = app
            .debugger
            .breakpoints
            .get(path)
            .map(|ls| ls.iter().map(|l| l + 1).collect())
            .unwrap_or_default();
        app.debugger.state.verified.remove(path);
        if let Some(s) = &app.debugger.state.session {
            s.send(Command::Breakpoints(path.to_path_buf(), lines));
        }
    }

    pub fn command(app: &mut App, ctx: &egui::Context, id: i32) {
        let state = &mut app.debugger.state;
        let send = |state: &mut State, c: Command| {
            if let Some(s) = &state.session {
                s.send(c);
            }
        };
        match id {
            CMD_DEBUGGER => {
                state.window_open = true;
                if state.config.is_empty() {
                    ask_config(app, ctx);
                }
            }
            CMD_CONTINUE if state.session.is_none() => {
                if state.busy.is_none() {
                    start(app, ctx);
                }
            }
            CMD_CONTINUE => send(state, Command::Continue),
            CMD_PAUSE => send(state, Command::Pause),
            CMD_STEP_OVER => send(state, Command::Next),
            CMD_STEP_INTO => send(state, Command::StepIn),
            CMD_STEP_OUT => send(state, Command::StepOut),
            CMD_STOP => send(state, Command::Stop),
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

    fn poll(app: &mut App) {
        while let Ok(job) = app.debugger.state.rx.try_recv() {
            let state = &mut app.debugger.state;
            state.busy = None;
            match job {
                Job::Config(Ok(c)) => state.config = c,
                Job::Config(Err(e)) => state.status = e,
                Job::Started(Ok(s)) => {
                    state.session = Some(s);
                    state.stopped = false;
                    state.status = "Starting...".into();
                }
                Job::Started(Err(e)) => {
                    state.status = format!("The debugger did not start: {e}");
                    state.window_open = true;
                }
            }
        }
        let mut stop_at = None;
        loop {
            let state = &mut app.debugger.state;
            let Some(update) = state
                .session
                .as_ref()
                .and_then(|s| s.updates.try_recv().ok())
            else {
                break;
            };
            match update {
                Update::Running => {
                    state.stopped = false;
                    state.status = "Running".into();
                    app.debugger.current = None;
                }
                Update::Stopped {
                    reason,
                    frames,
                    scopes,
                    ..
                } => {
                    state.stopped = true;
                    state.status = format!("Paused ({reason})");
                    state.frame = frames.first().map(|f| f.id);
                    let at = frames
                        .first()
                        .and_then(|f| Some((f.path.clone()?, f.line.saturating_sub(1))));
                    state.frames = frames;
                    state.scopes = scopes;
                    state.children.clear();
                    state.expanded.clear();
                    app.debugger.current = at.clone();
                    stop_at = at;
                    state.window_open = true;
                }
                Update::Scopes(id, scopes) => {
                    state.frame = Some(id);
                    state.scopes = scopes;
                    state.children.clear();
                    state.expanded.clear();
                }
                Update::Children(r, vars) => {
                    state.children.insert(r, vars);
                }
                Update::Output(cat, text) => {
                    if cat == "stderr" {
                        state.output.push_str(&text);
                    } else if cat == "result" {
                        state.output.push_str(&format!("< {text}"));
                    } else {
                        state.output.push_str(&text);
                    }
                    // keep the last part of long output
                    if state.output.len() > 200_000 {
                        let cut = state.output.len() - 150_000;
                        let cut = (cut..state.output.len())
                            .find(|&i| state.output.is_char_boundary(i))
                            .unwrap_or(cut);
                        state.output.drain(..cut);
                    }
                }
                Update::Verified(path, lines) => {
                    state.verified.insert(path, lines);
                }
                Update::Ended(err) => {
                    state.session = None;
                    state.stopped = false;
                    state.frames.clear();
                    state.scopes.clear();
                    state.children.clear();
                    state.status = match err {
                        Some(e) => format!("Ended: {e}"),
                        None => "Ended".into(),
                    };
                    app.debugger.current = None;
                }
            }
        }
        if let Some((path, line)) = stop_at {
            reveal(app, &path, line);
        }
    }

    fn variable_rows(
        ui: &mut egui::Ui,
        vars: &[Variable],
        state: &State,
        depth: usize,
        expand: &mut Option<i64>,
        collapse: &mut Option<i64>,
    ) {
        for v in vars {
            ui.horizontal(|ui| {
                ui.add_space(depth as f32 * 14.0);
                if v.reference != 0 {
                    let open = state.expanded.contains(&v.reference);
                    if ui.small_button(if open { "▾" } else { "▸" }).clicked() {
                        if open {
                            *collapse = Some(v.reference);
                        } else {
                            *expand = Some(v.reference);
                        }
                    }
                } else {
                    ui.add_space(18.0);
                }
                ui.label(RichText::new(&v.name).strong());
                ui.label(RichText::new(&v.value).monospace());
                if let Some(k) = &v.kind {
                    ui.label(RichText::new(k).small().weak());
                }
            });
            if v.reference != 0 && state.expanded.contains(&v.reference) {
                if let Some(children) = state.children.get(&v.reference) {
                    variable_rows(ui, children, state, depth + 1, expand, collapse);
                }
            }
        }
    }

    pub fn frame(app: &mut App, ctx: &egui::Context) {
        poll(app);
        // Development hook: start debugging at launch.
        if std::env::var_os("NOTEPADEX_DEBUG").is_some() {
            let s = &app.debugger.state;
            if !s.window_open && s.session.is_none() && s.busy.is_none() && s.status.is_empty() {
                command(app, ctx, CMD_DEBUGGER);
            } else if s.session.is_none() && s.busy.is_none() && s.status.is_empty() {
                start(app, ctx);
            }
        }
    }

    /// The Debugger, docked or floating as the docking manager has it
    /// (floating at first, as it was a window).
    pub fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
        if !app.debugger.state.window_open {
            return;
        }
        let ctx = &ui.ctx().clone();
        let list = adapters(app);
        let mut open = true;
        let mut run = None;
        let mut ask = false;
        let mut goto_frame = None;
        let mut reveal_at = None;
        let mut expand = None;
        let mut collapse = None;
        let mut remove_bp = None;
        let place = app.panels.dock.place("debugger", crate::dock::Place::Float);
        let mut dock = std::mem::take(&mut app.panels.dock);
        let fill = app.theme.bg;
        let theme = app.theme;
        dock.show(ui, "debugger", place, 560.0, fill, |ui, dock| {
            if dock
                .caption(ui, "debugger", "Debugger", place, &theme)
                .close
            {
                open = false;
            }
            let ui = &mut *ui;
            egui::Frame::new().inner_margin(6).show(ui, |ui| {
                let state = &mut app.debugger.state;
                let running = state.session.is_some();
                ui.horizontal(|ui| {
                    ui.label("Debug adapter:");
                    let current = state
                        .adapter
                        .clone()
                        .or_else(|| list.first().map(|(a, _, _)| a.clone()));
                    ui.add_enabled_ui(!running, |ui| {
                        egui::ComboBox::from_id_salt("dap_adapter")
                            .selected_text(
                                current.clone().unwrap_or_else(|| "(none installed)".into()),
                            )
                            .show_ui(ui, |ui| {
                                for (a, ext, _) in &list {
                                    let on = current.as_deref() == Some(a.as_str());
                                    if ui.selectable_label(on, format!("{a}  ({ext})")).clicked() {
                                        state.adapter = Some(a.clone());
                                        ask = true;
                                    }
                                }
                            });
                    });
                    if !running && ui.button("Configuration for Current File").clicked() {
                        ask = true;
                    }
                });
                if !running {
                    ui.label(
                        RichText::new(
                            "The launch configuration (JSON, the adapter's own settings). \
                             $ZED_FILE, $ZED_DIRNAME and $ZED_WORKTREE_ROOT are filled in.",
                        )
                        .small()
                        .weak(),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("dap_config")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut state.config)
                                    .code_editor()
                                    .desired_rows(5)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                }
                ui.horizontal(|ui| {
                    let stopped = state.stopped;
                    let mut b = |ui: &mut egui::Ui, id: i32, text: &str, on: bool| {
                        if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                            run = Some(id);
                        }
                    };
                    let idle = state.busy.is_none();
                    b(
                        ui,
                        CMD_CONTINUE,
                        if running { "Continue" } else { "Start" },
                        idle && (!running || stopped),
                    );
                    b(ui, CMD_PAUSE, "Pause", running && !stopped);
                    b(ui, CMD_STEP_OVER, "Step Over", stopped);
                    b(ui, CMD_STEP_INTO, "Step Into", stopped);
                    b(ui, CMD_STEP_OUT, "Step Out", stopped);
                    b(ui, CMD_STOP, "Stop", running);
                    if let Some(busy) = &state.busy {
                        ui.spinner();
                        ui.label(busy);
                    } else if !state.status.is_empty() {
                        ui.label(RichText::new(&state.status).italics());
                    }
                });
                ui.separator();
                ui.columns(2, |cols| {
                    let ui = &mut cols[0];
                    ui.label(RichText::new("Call Stack").strong());
                    egui::ScrollArea::vertical()
                        .id_salt("dap_stack")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            for f in &state.frames {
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
                                let on = state.frame == Some(f.id);
                                if ui
                                    .selectable_label(on, format!("{}  {place}", f.name))
                                    .clicked()
                                {
                                    goto_frame = Some(f.id);
                                    if let Some(p) = &f.path {
                                        reveal_at = Some((p.clone(), f.line.saturating_sub(1)));
                                    }
                                }
                            }
                        });
                    ui.label(RichText::new("Breakpoints").strong());
                    egui::ScrollArea::vertical()
                        .id_salt("dap_bps")
                        .max_height(100.0)
                        .show(ui, |ui| {
                            let bps = &app.debugger.breakpoints;
                            if bps.is_empty() {
                                ui.weak("None: Extensions > Debug > Toggle Breakpoint.");
                            }
                            for (p, lines) in bps {
                                for &l in lines {
                                    ui.horizontal(|ui| {
                                        let verified = state
                                            .verified
                                            .get(p)
                                            .and_then(|v| v.iter().find(|(x, _)| *x == l + 1))
                                            .map(|(_, ok)| *ok);
                                        let dot = match verified {
                                            Some(false) => "○",
                                            _ => "●",
                                        };
                                        ui.colored_label(BREAKPOINT, dot);
                                        let name = p
                                            .file_name()
                                            .map(|n| n.to_string_lossy().to_string())
                                            .unwrap_or_default();
                                        if ui.link(format!("{name}:{}", l + 1)).clicked() {
                                            reveal_at = Some((p.clone(), l));
                                        }
                                        if ui.small_button("✖").clicked() {
                                            remove_bp = Some((p.clone(), l));
                                        }
                                    });
                                }
                            }
                        });
                    let ui = &mut cols[1];
                    ui.label(RichText::new("Variables").strong());
                    egui::ScrollArea::vertical()
                        .id_salt("dap_vars")
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for (scope, vars) in &state.scopes {
                                ui.label(RichText::new(&scope.name).underline());
                                variable_rows(ui, vars, state, 0, &mut expand, &mut collapse);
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
                        ui.add(egui::Label::new(RichText::new(&state.output).monospace()).wrap());
                    });
                ui.horizontal(|ui| {
                    let resp = ui.add_enabled(
                        state.stopped,
                        egui::TextEdit::singleline(&mut state.console)
                            .hint_text("Evaluate an expression")
                            .desired_width(f32::INFINITY),
                    );
                    if resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !state.console.trim().is_empty()
                    {
                        let expr = std::mem::take(&mut state.console);
                        state.output.push_str(&format!("> {expr}\n"));
                        if let Some(s) = &state.session {
                            s.send(Command::Evaluate(expr));
                        }
                        resp.request_focus();
                    }
                });
            });
        });
        app.panels.dock = dock;
        let state = &mut app.debugger.state;
        if !open {
            state.window_open = false;
        }
        if let Some(r) = expand {
            state.expanded.insert(r);
            if !state.children.contains_key(&r) {
                if let Some(s) = &state.session {
                    s.send(Command::Expand(r));
                }
            }
        }
        if let Some(r) = collapse {
            state.expanded.remove(&r);
        }
        if let Some(id) = goto_frame {
            if let Some(s) = &state.session {
                s.send(Command::Frame(id));
            }
        }
        if let Some((p, l)) = remove_bp {
            if let Some(lines) = app.debugger.breakpoints.get_mut(&p) {
                lines.remove(&l);
                if lines.is_empty() {
                    app.debugger.breakpoints.remove(&p);
                }
            }
            breakpoints_changed(app, &p);
        }
        if let Some((p, l)) = reveal_at {
            reveal(app, &p, l);
        }
        if ask {
            ask_config(app, ctx);
        }
        if let Some(id) = run {
            command(app, ctx, id);
        }
    }
}
