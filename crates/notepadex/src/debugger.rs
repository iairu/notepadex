//! The debugger: debug adapters of extensions (Debug Adapter Protocol),
//! as zedex runs them. Zed Extensions > Debug: breakpoints on lines (a click
//! in the margin while the Debugger is open, Alt+click any time), with
//! conditions, hit counts and log messages (logpoints); a Debugger window
//! to start sessions, from the project's `debug.json` scenarios or a
//! configuration of its own, several at once; which exceptions to stop on;
//! stepping, the threads, the call stack, variables that can be changed and
//! output; a Watch panel; and, for native programs, breakpoints on values
//! and the Memory and Disassembly panels.

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// The settings of a breakpoint; empty strings are unset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Breakpoint {
    /// Stop only when this expression is true.
    pub condition: String,
    /// Stop only when the hit count meets this (`5`, `>5`, `==5`, `%5`).
    pub hit_condition: String,
    /// A logpoint: write this (`{expression}`s evaluated) instead of
    /// stopping.
    pub log_message: String,
    pub disabled: bool,
}

impl Breakpoint {
    pub fn is_logpoint(&self) -> bool {
        !self.log_message.trim().is_empty()
    }

    pub fn is_conditional(&self) -> bool {
        !self.condition.trim().is_empty() || !self.hit_condition.trim().is_empty()
    }

    /// What it does, for the Breakpoints list.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.condition.trim().is_empty() {
            parts.push(crate::said!("when {}", self.condition.trim()));
        }
        if !self.hit_condition.trim().is_empty() {
            parts.push(crate::said!("hit {}", self.hit_condition.trim()));
        }
        if self.is_logpoint() {
            parts.push(format!("log \"{}\"", self.log_message.trim()));
        }
        parts.join(", ")
    }
}

/// The breakpoint marks of a document: its revision, its path and the
/// mark of each breakpoint line.
type Marks = ((u64, u64), PathBuf, Vec<(usize, nex_core::LineMark)>);

/// Breakpoints, watches and the sessions (desktop).
#[derive(Default)]
pub struct Debugger {
    /// Breakpoints by file and line (0-based).
    pub breakpoints: BTreeMap<PathBuf, BTreeMap<usize, Breakpoint>>,
    /// Where the program of the selected session stopped (0-based line).
    pub current: Option<(PathBuf, usize)>,
    /// The watch expressions.
    pub watches: Vec<String>,
    /// The kinds of exceptions each adapter can stop on, and those chosen.
    #[cfg(not(target_arch = "wasm32"))]
    pub exceptions: desktop::Exceptions,
    /// The breakpoints and watches were read from the settings folder.
    loaded: bool,
    /// Marks on the breakpoint lines of the open documents, by tab id
    /// (with the document's lineage, revision and path), so that breakpoints move
    /// with the lines as text is added or removed above them.
    marks: HashMap<u64, Marks>,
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
pub const CMD_EDIT_BREAKPOINT: i32 = 910_026;
pub const CMD_LOGPOINT: i32 = 910_027;
pub const CMD_ENABLE_BREAKPOINT: i32 = 910_028;
pub const CMD_REMOVE_BREAKPOINTS: i32 = 910_029;
pub const CMD_WATCH: i32 = 910_030;
pub const CMD_ADD_WATCH: i32 = 910_031;
pub const CMD_NEW_SESSION: i32 = 910_032;
pub const CMD_STOP_ALL: i32 = 910_033;
pub const CMD_EDIT_SCENARIOS: i32 = 910_034;
pub const CMD_MEMORY: i32 = 910_035;
pub const CMD_DISASSEMBLY: i32 = 910_036;
pub const CMD_STEP_OVER_INSTRUCTION: i32 = 910_037;
pub const CMD_STEP_INTO_INSTRUCTION: i32 = 910_038;
pub const CMD_PAUSE_WHEN_CHANGED: i32 = 910_039;
/// The last debug command id (they run from CMD_DEBUGGER to this one).
pub const CMD_LAST: i32 = CMD_PAUSE_WHEN_CHANGED;

/// The commands for the Zed Extensions > Debug menu and the command palette.
pub const COMMANDS: &[(i32, &str)] = &[
    (CMD_DEBUGGER, "Debugger..."),
    (CMD_WATCH, "Watch"),
    (CMD_MEMORY, "Memory"),
    (CMD_DISASSEMBLY, "Disassembly"),
    (CMD_EDIT_SCENARIOS, "Edit Debug Scenarios (debug.json)"),
    (CMD_BREAKPOINT, "Toggle Breakpoint"),
    (CMD_EDIT_BREAKPOINT, "Edit Breakpoint..."),
    (CMD_LOGPOINT, "Add Logpoint..."),
    (CMD_ENABLE_BREAKPOINT, "Enable / Disable Breakpoint"),
    (CMD_REMOVE_BREAKPOINTS, "Remove All Breakpoints"),
    (CMD_ADD_WATCH, "Add Selection to Watch"),
    (CMD_PAUSE_WHEN_CHANGED, "Pause When Selection Changes"),
    (CMD_CONTINUE, "Start / Continue"),
    (CMD_NEW_SESSION, "Start Another Session"),
    (CMD_PAUSE, "Pause"),
    (CMD_STEP_OVER, "Step Over"),
    (CMD_STEP_INTO, "Step Into"),
    (CMD_STEP_OUT, "Step Out"),
    (CMD_STEP_OVER_INSTRUCTION, "Step Over Instruction"),
    (CMD_STEP_INTO_INSTRUCTION, "Step Into Instruction"),
    (CMD_STOP, "Stop Debugging"),
    (CMD_STOP_ALL, "Stop All Sessions"),
];

const BREAKPOINT: egui::Color32 = egui::Color32::from_rgb(0xE5, 0x14, 0x00);
const DISABLED: egui::Color32 = egui::Color32::from_rgb(0x9E, 0x9E, 0x9E);
const STOPPED_BG: egui::Color32 = egui::Color32::from_rgba_premultiplied(0x60, 0x58, 0x00, 0x60);

/// The margin symbol of a breakpoint: a circle, with a bar when it has a
/// condition, a box for a logpoint; grey when disabled, hollow when the
/// adapter could not set it.
fn symbol(bp: &Breakpoint, verified: Option<bool>) -> crate::editor::MarginSymbol {
    let colour = if bp.disabled { DISABLED } else { BREAKPOINT };
    let shape = if bp.is_logpoint() {
        1 // SC_MARK_ROUNDRECT
    } else if bp.is_conditional() {
        20 // SC_MARK_CIRCLEMINUS
    } else {
        0 // SC_MARK_CIRCLE
    };
    let back = match verified {
        Some(false) if !bp.disabled => egui::Color32::TRANSPARENT,
        _ => colour,
    };
    let fore = if shape == 20 && back != egui::Color32::TRANSPARENT {
        egui::Color32::WHITE
    } else {
        colour
    };
    crate::editor::MarginSymbol { shape, fore, back }
}

/// Breakpoints and the stopped line of the file a view shows, as markers
/// for the editor to draw.
pub fn decorate(app: &App, index: usize, decor: &mut crate::editor::PluginDecor) {
    use crate::editor::MarginSymbol;
    let Some(path) = app.tabs[index].doc.path.as_ref() else {
        return;
    };
    let dbg = &app.debugger;
    if let Some(lines) = dbg.breakpoints.get(path) {
        for (&l, bp) in lines {
            #[cfg(not(target_arch = "wasm32"))]
            let verified = desktop::verified(app, path, l);
            #[cfg(target_arch = "wasm32")]
            let verified = None;
            let look = decor.lines.entry(l).or_default();
            look.symbol = Some(symbol(bp, verified));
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

/// The file and caret line of the current document, or a message why not.
fn caret_line(app: &mut App) -> Option<(PathBuf, usize)> {
    let tab = &app.tabs[app.active];
    let Some(path) = tab.doc.path.clone() else {
        app.dialogs.message(
            "Debug",
            "Save the document first: breakpoints are set in files.",
        );
        return None;
    };
    Some((path, tab.doc.line_of(tab.doc.sel.caret)))
}

/// Sets or removes the breakpoint on a line.
pub fn toggle_at(app: &mut App, path: &Path, line: usize) {
    let lines = app
        .debugger
        .breakpoints
        .entry(path.to_path_buf())
        .or_default();
    if lines.remove(&line).is_none() {
        lines.insert(line, Breakpoint::default());
    }
    changed(app, path);
}

/// Toggles the breakpoint on the caret's line of the current document.
pub fn toggle_breakpoint(app: &mut App) {
    if let Some((path, line)) = caret_line(app) {
        toggle_at(app, &path, line);
    }
}

/// Puts a breakpoint's new settings in place (None removes it).
pub fn set_breakpoint(app: &mut App, path: &Path, line: usize, bp: Option<Breakpoint>) {
    let lines = app
        .debugger
        .breakpoints
        .entry(path.to_path_buf())
        .or_default();
    match bp {
        Some(bp) => {
            lines.insert(line, bp);
        }
        None => {
            lines.remove(&line);
        }
    }
    changed(app, path);
}

/// After a change of the breakpoints of a file: the sessions are told,
/// the margin marks are made again and the breakpoints saved.
fn changed(app: &mut App, path: &Path) {
    if app
        .debugger
        .breakpoints
        .get(path)
        .is_some_and(|l| l.is_empty())
    {
        app.debugger.breakpoints.remove(path);
    }
    app.debugger.marks.retain(|_, (_, p, _)| p != path);
    #[cfg(not(target_arch = "wasm32"))]
    desktop::breakpoints_changed(app, path);
    save(app);
}

/// Moves the breakpoints of the open documents with their lines, as text
/// is added or removed above them.
fn follow_edits(app: &mut App) {
    let dbg = &mut app.debugger;
    let mut ids = std::collections::HashSet::new();
    let mut moved = Vec::new();
    for tab in &app.tabs {
        if tab.split.shadow {
            continue;
        }
        let Some(path) = &tab.doc.path else {
            continue;
        };
        let Some(lines) = dbg.breakpoints.get(path) else {
            continue;
        };
        ids.insert(tab.id);
        let rev = (tab.doc.lineage(), tab.doc.revision());
        let fresh = || {
            let marks = lines.keys().map(|&l| (l, tab.doc.line_mark(l))).collect();
            (rev, path.clone(), marks)
        };
        match dbg.marks.get_mut(&tab.id) {
            // (a file read again is another document: the lines stay)
            Some((r, p, marks)) if p == path && r.0 == rev.0 => {
                if *r == rev {
                    continue;
                }
                *r = rev;
                let moves: Vec<(usize, usize)> = marks
                    .iter()
                    .map(|(l, m)| (*l, tab.doc.line_of_mark(m)))
                    .filter(|(a, b)| a != b)
                    .collect();
                if !moves.is_empty() {
                    moved.push((path.clone(), moves));
                    dbg.marks.insert(tab.id, fresh());
                }
            }
            _ => {
                dbg.marks.insert(tab.id, fresh());
            }
        }
    }
    dbg.marks.retain(|id, _| ids.contains(id));
    for (path, moves) in moved {
        let Some(lines) = app.debugger.breakpoints.get(&path) else {
            continue;
        };
        let to: HashMap<usize, usize> = moves.into_iter().collect();
        let mut out = BTreeMap::new();
        for (l, bp) in lines {
            out.entry(to.get(l).copied().unwrap_or(*l))
                .or_insert_with(|| bp.clone());
        }
        app.debugger.breakpoints.insert(path.clone(), out);
        // the marks stay: they are on the new lines already
        #[cfg(not(target_arch = "wasm32"))]
        desktop::breakpoints_changed(app, &path);
        save(app);
    }
}

// ---- the settings file -----------------------------------------------------

fn settings_file() -> PathBuf {
    crate::app::config_dir().join("debugger.json")
}

/// The breakpoints, watches and exceptions as `debugger.json` holds them.
pub fn to_json(dbg: &Debugger) -> serde_json::Value {
    use serde_json::json;
    let mut bps = Vec::new();
    for (path, lines) in &dbg.breakpoints {
        for (l, bp) in lines {
            let mut v = json!({"path": path, "line": l + 1});
            for (k, s) in [
                ("condition", &bp.condition),
                ("hitCondition", &bp.hit_condition),
                ("logMessage", &bp.log_message),
            ] {
                if !s.is_empty() {
                    v[k] = json!(s);
                }
            }
            if bp.disabled {
                v["enabled"] = json!(false);
            }
            bps.push(v);
        }
    }
    #[allow(unused_mut)]
    let mut v = json!({"breakpoints": bps, "watches": dbg.watches});
    #[cfg(not(target_arch = "wasm32"))]
    {
        v["exceptions"] = dbg.exceptions.to_json();
    }
    v
}

/// Reads what [`to_json`] wrote.
pub fn from_json(dbg: &mut Debugger, v: &serde_json::Value) {
    let s = |b: &serde_json::Value, k: &str| b[k].as_str().unwrap_or("").to_string();
    for b in v["breakpoints"].as_array().into_iter().flatten() {
        let (Some(path), Some(line)) = (b["path"].as_str(), b["line"].as_u64()) else {
            continue;
        };
        let bp = Breakpoint {
            condition: s(b, "condition"),
            hit_condition: s(b, "hitCondition"),
            log_message: s(b, "logMessage"),
            disabled: b["enabled"].as_bool() == Some(false),
        };
        dbg.breakpoints
            .entry(nex_core::fs::plain(PathBuf::from(path)))
            .or_default()
            .insert((line as usize).saturating_sub(1), bp);
    }
    dbg.watches = v["watches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w.as_str().map(str::to_string))
        .collect();
    #[cfg(not(target_arch = "wasm32"))]
    {
        dbg.exceptions = desktop::Exceptions::from_json(&v["exceptions"]);
    }
}

fn load(app: &mut App) {
    app.debugger.loaded = true;
    if crate::platform::IS_WEB {
        return;
    }
    if let Some(v) = std::fs::read_to_string(settings_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
    {
        from_json(&mut app.debugger, &v);
    }
}

fn save(app: &App) {
    if crate::platform::IS_WEB || !app.debugger.loaded {
        return;
    }
    let file = settings_file();
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(text) = serde_json::to_string_pretty(&to_json(&app.debugger)) {
        let _ = nex_core::safe_write::write(file, text);
    }
}

/// Whether a program is being debugged.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_live(app: &App) -> bool {
    desktop::status(app).2 > 0
}

#[cfg(target_arch = "wasm32")]
pub fn is_live(_app: &App) -> bool {
    false
}

pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button(crate::native_lang::ui("Debug").as_ref(), |ui| {
        let desktop = !crate::platform::IS_WEB;
        #[cfg(not(target_arch = "wasm32"))]
        let (running, stopped, live) = desktop::status(app);
        #[cfg(target_arch = "wasm32")]
        let (running, stopped, live) = (false, false, 0usize);
        #[cfg(not(target_arch = "wasm32"))]
        let (data, instructions) = {
            let can = desktop::abilities(app);
            (can.data_breakpoints, can.step_instructions)
        };
        #[cfg(target_arch = "wasm32")]
        let (data, instructions) = (false, false);
        let any = !app.debugger.breakpoints.is_empty();
        for &(id, text) in COMMANDS {
            let enabled = match id {
                CMD_CONTINUE => desktop && (!running || stopped),
                CMD_NEW_SESSION => desktop && live > 0,
                CMD_PAUSE => running && !stopped,
                CMD_STOP => running,
                CMD_STOP_ALL => live > 0,
                CMD_REMOVE_BREAKPOINTS => desktop && any,
                CMD_STEP_OVER | CMD_STEP_INTO | CMD_STEP_OUT => stopped,
                CMD_STEP_OVER_INSTRUCTION | CMD_STEP_INTO_INSTRUCTION => instructions,
                CMD_PAUSE_WHEN_CHANGED => data,
                _ => desktop,
            };
            if matches!(id, CMD_BREAKPOINT | CMD_CONTINUE | CMD_STEP_OVER | CMD_STOP) {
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
    });
}

/// The selected text, or the word at the caret, when it is one line.
fn selected_expression(app: &App) -> Option<String> {
    let doc = &app.tabs[app.active].doc;
    let mut text = doc.selected_text();
    if text.trim().is_empty() {
        let (a, b) = doc.word_at(doc.sel.caret);
        text = doc.slice(a, b);
    }
    let text = text.trim().to_string();
    (!text.is_empty() && !text.contains('\n')).then_some(text)
}

/// Runs a debug command.
pub fn command(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_BREAKPOINT => toggle_breakpoint(app),
        CMD_ENABLE_BREAKPOINT => {
            if let Some((path, line)) = caret_line(app) {
                let bp = app
                    .debugger
                    .breakpoints
                    .get(&path)
                    .and_then(|l| l.get(&line))
                    .cloned();
                let bp = match bp {
                    Some(mut b) => {
                        b.disabled = !b.disabled;
                        b
                    }
                    None => Breakpoint::default(),
                };
                set_breakpoint(app, &path, line, Some(bp));
            }
        }
        CMD_REMOVE_BREAKPOINTS => {
            let paths: Vec<PathBuf> = app.debugger.breakpoints.keys().cloned().collect();
            app.debugger.breakpoints.clear();
            for p in paths {
                changed(app, &p);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        CMD_PAUSE_WHEN_CHANGED => {
            // the palette offers it at any time
            if !desktop::abilities(app).data_breakpoints {
                app.dialogs.message(
                    "Debug",
                    "This needs a paused program and a debug adapter that can stop when a \
                     value changes, such as CodeLLDB or GDB.",
                );
            } else if let Some(text) = selected_expression(app) {
                desktop::pause_when_changed(app, text);
            }
        }
        CMD_ADD_WATCH => {
            if let Some(text) = selected_expression(app) {
                set_watches(app, {
                    let mut w = app.debugger.watches.clone();
                    w.push(text);
                    w
                });
            }
            #[cfg(not(target_arch = "wasm32"))]
            desktop::show_watch(app);
        }
        #[cfg(not(target_arch = "wasm32"))]
        _ => desktop::command(app, ctx, id),
        #[cfg(target_arch = "wasm32")]
        _ => {
            let _ = ctx;
        }
    }
}

/// Sets the watch expressions.
pub fn set_watches(app: &mut App, watches: Vec<String>) {
    app.debugger.watches = watches;
    #[cfg(not(target_arch = "wasm32"))]
    desktop::watches_changed(app);
    save(app);
}

/// Once a frame: reads the saved breakpoints, moves them with edits and
/// takes the clicks in the margin.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.debugger.loaded {
        load(app);
    }
    if app.tabs.is_empty() {
        return;
    }
    follow_edits(app);
    #[cfg(not(target_arch = "wasm32"))]
    let margin = desktop::margin_sets_breakpoints(app);
    #[cfg(target_arch = "wasm32")]
    let margin = false;
    for v in crate::views::view_ids(app) {
        let Some(index) = crate::views::shown_in(app, v) else {
            continue;
        };
        let view = &mut app.tabs[index].view;
        view.breakpoint_margin = margin;
        let Some((line, shift)) = view.breakpoint_clicked.take() else {
            continue;
        };
        if crate::platform::IS_WEB {
            continue;
        }
        let di = crate::views::document_index(app, index);
        let Some(path) = app.tabs[di].doc.path.clone() else {
            app.dialogs.message(
                "Debug",
                "Save the document first: breakpoints are set in files.",
            );
            continue;
        };
        if shift {
            #[cfg(not(target_arch = "wasm32"))]
            desktop::edit_breakpoint(app, &path, line, false);
        } else {
            toggle_at(app, &path, line);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    desktop::frame(app, ctx);
    #[cfg(target_arch = "wasm32")]
    let _ = ctx;
}

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{open_panes, panel_ui, set_open_panes, start_session};

/// The web app has no Debugger panels.
#[cfg(target_arch = "wasm32")]
pub fn open_panes(_app: &App) -> [bool; 4] {
    [false; 4]
}

#[cfg(target_arch = "wasm32")]
pub fn set_open_panes(_app: &mut App, _open: [bool; 4]) {}

#[cfg(target_arch = "wasm32")]
pub fn panel_ui(_app: &mut App, _ui: &mut egui::Ui) {}

#[cfg(not(target_arch = "wasm32"))]
mod dap_ext;
#[cfg(not(target_arch = "wasm32"))]
mod desktop;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoints_and_watches_are_saved_and_read_back() {
        let mut dbg = Debugger::default();
        let lines = dbg.breakpoints.entry(PathBuf::from("/p/a.py")).or_default();
        lines.insert(0, Breakpoint::default());
        lines.insert(
            9,
            Breakpoint {
                condition: "x > 1".into(),
                hit_condition: "%2".into(),
                log_message: "x={x}".into(),
                disabled: true,
            },
        );
        dbg.watches = vec!["x".into(), "len(items)".into()];
        let v = to_json(&dbg);
        assert_eq!(v["breakpoints"][0]["line"], 1);
        assert_eq!(v["breakpoints"][1]["enabled"], false);
        let mut back = Debugger::default();
        from_json(&mut back, &v);
        assert_eq!(back.breakpoints, dbg.breakpoints);
        assert_eq!(back.watches, dbg.watches);
    }

    #[test]
    fn breakpoint_looks() {
        let plain = Breakpoint::default();
        assert_eq!(symbol(&plain, None).shape, 0);
        assert_eq!(symbol(&plain, Some(false)).back, egui::Color32::TRANSPARENT);
        let cond = Breakpoint {
            condition: "x".into(),
            ..Default::default()
        };
        assert_eq!(symbol(&cond, Some(true)).shape, 20);
        assert_eq!(cond.describe(), "when x");
        let log = Breakpoint {
            log_message: "hi {x}".into(),
            disabled: true,
            ..Default::default()
        };
        assert_eq!(symbol(&log, None).shape, 1);
        assert_eq!(symbol(&log, None).back, DISABLED);
    }
}
