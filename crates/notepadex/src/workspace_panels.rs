//! The panels of each workspace: which are open, the one in front in each
//! dock, where every one is docked or floats, and the sizes of the docks.
//! They come back when NotepadEX starts, and when the folders of the
//! Explorer become those of a workspace that was open before. The window
//! without folders is a workspace too, the default one.
//!
//! Kept in `workspace_panels.json` of the settings folder on this computer
//! only, as the paths of its folders are in it. A workspace that is not in
//! it starts with the panels as they are: at the start of NotepadEX those
//! of `config.xml` (crate::prefs), later those of the workspace before.
//!
//! A workspace saved with a name (crate::saved_workspaces) has its panels in
//! its own file; here they are only noted and shown.
//!
//! The panels of Notepad++ plugins stay as their plugins have them
//! (crate::npp), and Zen Mode counts with what it put away.

use crate::app::App;
use crate::panels::{Panel, Shown};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

const FILE: &str = "workspace_panels.json";
/// The workspaces kept, those used last.
const MOST: usize = 100;
/// A larger file is not one of ours.
#[cfg(not(target_arch = "wasm32"))]
const LARGEST: u64 = 4 << 20;
/// Seconds without a change before it is written.
const QUIET: f64 = 1.0;
/// Frames before a loading Agent Panel comes back: it reads its keys and
/// asks for models, and the window is shown first.
const AGENT_AFTER: u8 = 3;

/// The panels that have an open state of their own, besides those of
/// [`crate::panels::Panels`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Others {
    terminal: bool,
    agent: bool,
    results: bool,
    /// The Debugger, its watch, memory and disassembly.
    debugger: [bool; 4],
}

impl Others {
    fn of(app: &App) -> Others {
        Others {
            terminal: app.terminal.open,
            agent: app.agent.open,
            results: app.find_results.open,
            debugger: crate::debugger::open_panes(app),
        }
    }

    fn value(self) -> Vec<&'static str> {
        let [window, watch, memory, code] = self.debugger;
        [
            ("terminal", self.terminal),
            ("agent", self.agent),
            ("search_results", self.results),
            ("debugger", window),
            ("debug_watch", watch),
            ("debug_memory", memory),
            ("debug_code", code),
        ]
        .into_iter()
        .filter_map(|(name, open)| open.then_some(name))
        .collect()
    }

    fn read(names: &HashSet<&str>) -> Others {
        let has = |name| names.contains(name);
        Others {
            terminal: has("terminal"),
            agent: has("agent"),
            results: has("search_results"),
            debugger: [
                has("debugger"),
                has("debug_watch"),
                has("debug_memory"),
                has("debug_code"),
            ],
        }
    }
}

/// What the window looked like when last seen, to tell a change without
/// writing it all out in every frame.
#[derive(Default)]
struct Seen {
    open: Vec<Panel>,
    shown: Shown,
    others: Others,
    docking: u64,
}

#[derive(Default)]
pub struct State {
    started: bool,
    /// The folders and the profile of the workspace, and its key.
    folders: Vec<PathBuf>,
    profile: String,
    /// The saved workspace, if the window has one open.
    saved: Option<String>,
    key: String,
    seen: Seen,
    /// The workspaces of this run, as they were last.
    known: BTreeMap<String, Value>,
    /// Those not written yet.
    dirty: HashSet<String>,
    write_at: f64,
    #[cfg(not(target_arch = "wasm32"))]
    writer: Option<std::thread::JoinHandle<()>>,
    /// The Agent Panel comes back in this many frames, in a dock of its own
    /// or (`true`) among the panels.
    agent: Option<(u8, bool)>,
    /// The panels of NotepadEX plugins that were open, for those that are
    /// loaded later; and those that have asked.
    plugins: Option<HashSet<String>>,
    asked: HashSet<String>,
}

fn key(profile: &str, folders: &[PathBuf]) -> String {
    let mut names: Vec<String> = folders
        .iter()
        .map(|f| {
            let name = f.display().to_string();
            // the same folder, however it was typed
            if cfg!(windows) {
                name.to_lowercase()
            } else {
                name
            }
        })
        .collect();
    names.sort();
    names.insert(0, profile.to_string());
    names.join("\n")
}

fn saved_key(id: &str) -> String {
    // (a profile has no such name)
    format!("saved workspace\n{id}")
}

/// The panels as they are, without Zen Mode.
pub fn now(app: &App) -> Value {
    let state = &app.workspace_panels;
    if !state.started {
        // the window does not have them yet
        return app.saved_workspaces.panels().unwrap_or_else(|| value(app));
    }
    let noted = state.known.get(&state.key).filter(|_| app.modes.zen);
    noted.cloned().unwrap_or_else(|| value(app))
}

/// The window got another workspace, or none, and its panels stay as they
/// are.
pub fn keep(app: &mut App, ctx: &egui::Context) {
    let now = now(app);
    workspace(app);
    let state = &mut app.workspace_panels;
    state.known.insert(state.key.clone(), now.clone());
    if state.saved.is_none() {
        state.dirty.insert(state.key.clone());
        state.write_at = ctx.input(|i| i.time) + QUIET;
    }
}

/// The panels of saved workspace `id` are read anew.
pub fn forget(app: &mut App, id: &str) {
    app.workspace_panels.known.remove(&saved_key(id));
}

/// Before the panels are drawn: another workspace gets its panels, and a
/// change of them is noted.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // it put the panels away for a while
    if app.modes.zen {
        return;
    }
    if !app.workspace_panels.started {
        app.workspace_panels.started = true;
        workspace(app);
        if let Some(v) = find(app) {
            // in place of those of config.xml
            app.prefs_state.no_panels();
            apply(app, &v, true);
            ctx.request_repaint();
        }
        return;
    }
    let state = &mut app.workspace_panels;
    if let Some((left, grouped)) = &mut state.agent {
        ctx.request_repaint();
        *left -= 1;
        if *left > 0 {
            return;
        }
        if *grouped {
            // it goes behind the one in front, unless that was the agent
            app.panels.open.push(Panel::Agent);
        } else {
            app.agent.open = true;
        }
        app.workspace_panels.agent = None;
    }
    if app.panels.folders != app.workspace_panels.folders
        || crate::profiles::active().id != app.workspace_panels.profile
        || app.saved_workspaces.current() != app.workspace_panels.saved.as_deref()
    {
        // (the old one was noted as it was before this frame)
        workspace(app);
        if let Some(v) = find(app) {
            apply(app, &v, false);
            ctx.request_repaint();
        }
        note(app, ctx);
        return;
    }
    let seen = &app.workspace_panels.seen;
    if seen.open != app.panels.open
        || seen.shown != *app.panels.shown()
        || seen.docking != app.panels.dock.changes()
        || seen.others != Others::of(app)
    {
        note(app, ctx);
    }
    write_soon(app, ctx);
}

/// Takes note of the workspace the window has now.
fn workspace(app: &mut App) {
    let state = &mut app.workspace_panels;
    state.folders.clone_from(&app.panels.folders);
    state.profile.clone_from(&crate::profiles::active().id);
    state.saved = app.saved_workspaces.current().map(str::to_owned);
    state.key = match &state.saved {
        Some(id) => saved_key(id),
        None => key(&state.profile, &state.folders),
    };
}

/// The panels as they are now are those of the workspace.
fn note(app: &mut App, ctx: &egui::Context) {
    let value = value(app);
    let seen = Seen {
        open: app.panels.open.clone(),
        shown: *app.panels.shown(),
        others: Others::of(app),
        docking: app.panels.dock.changes(),
    };
    let state = &mut app.workspace_panels;
    state.seen = seen;
    if state.known.get(&state.key) == Some(&value) {
        return;
    }
    state.known.insert(state.key.clone(), value);
    if state.saved.is_some() {
        app.saved_workspaces.touch();
        return;
    }
    state.dirty.insert(state.key.clone());
    state.write_at = ctx.input(|i| i.time) + QUIET;
}

fn value(app: &App) -> Value {
    let kept = |p: &Panel| !matches!(p, Panel::Npp(_));
    let mut open: Vec<String> = app
        .panels
        .open
        .iter()
        .filter(|p| kept(p))
        .map(|p| p.key())
        .collect();
    // a plugin that is not loaded yet
    let state = &app.workspace_panels;
    for p in state.plugins.iter().flatten() {
        if !state.asked.contains(p) && !open.contains(p) {
            open.push(p.clone());
        }
    }
    let shown: Vec<String> = app
        .panels
        .shown()
        .iter()
        .flatten()
        .map(|p| p.filter(kept).map_or_else(String::new, Panel::key))
        .collect();
    json!({
        "open": open,
        "shown": shown,
        "others": Others::of(app).value(),
        "docking": app.panels.dock.value(),
        "sizes": app.panels.dock.sizes_value(),
    })
}

/// Shows the panels of `v` in place of those of now. `start`: NotepadEX has
/// just started.
fn apply(app: &mut App, v: &Value, start: bool) {
    let texts = |name: &str| -> Vec<&str> {
        let list = v[name].as_array().into_iter().flatten();
        list.filter_map(Value::as_str).collect()
    };
    let docking = v["docking"].as_str().unwrap_or("");
    app.panels.dock.reset();
    app.panels.dock.restore(docking);
    let sizes = v["sizes"].as_str().unwrap_or("");
    app.panels.dock.restore_sizes(sizes);

    let mut open: Vec<Panel> = Vec::new();
    for p in texts("open").into_iter().filter_map(Panel::from_key) {
        if !open.contains(&p) && !(start && !crate::prefs::panel_kept(app, p)) {
            open.push(p);
        }
    }
    let agent = open.contains(&Panel::Agent);
    // a plugin that is off has none
    open.retain(|p| match p {
        Panel::Plugin(_) => crate::nexplugins::has_panel(app, *p),
        // it comes a little later
        Panel::Agent => app.agent.loaded(),
        _ => true,
    });
    // The Explorer stays: the folder was opened, or left, in it. And the
    // panels of Notepad++'s plugins, which are told when theirs close.
    // (A saved workspace says itself whether it has the Explorer.)
    let saved = app.saved_workspaces.current().is_some();
    for p in &app.panels.open {
        let stays = match p {
            Panel::FolderAsWorkspace => !saved,
            Panel::Npp(_) => true,
            _ => false,
        };
        if stays && !open.contains(p) {
            open.push(*p);
        }
    }
    let mut shown = Shown::default();
    let was = texts("shown").into_iter().map(Panel::from_key);
    for (now, was) in shown.iter_mut().flatten().zip(was) {
        *now = was;
    }
    app.panels.set_open(open, shown);

    let names: HashSet<&str> = texts("others").into_iter().collect();
    let mut others = Others::read(&names);
    let kept = !start || crate::prefs::own_panels_kept(app);
    if !kept {
        others = Others::default();
    }
    let has_agent = app.agent.loaded();
    app.agent.open = others.agent && has_agent;
    app.workspace_panels.agent = (kept && !has_agent && (others.agent || agent))
        .then_some((AGENT_AFTER, agent && !others.agent));
    // at the start the session may have them too
    app.find_results.open = others.results || start && app.find_results.open;
    crate::debugger::set_open_panes(app, others.debugger);
    #[cfg(not(target_arch = "wasm32"))]
    crate::terminal::show(app, others.terminal, start);
    if start && kept {
        let plugins = texts("open").into_iter();
        let plugins = plugins.filter(|k| k.starts_with("plugin."));
        app.workspace_panels.plugins = Some(plugins.map(str::to_owned).collect());
    }
}

/// Whether the panel `key` of a NotepadEX plugin, which is being loaded,
/// was open in this workspace. None when that is not known: asked before,
/// or a workspace not seen before.
pub fn plugin_panel(app: &mut App, key: &str) -> Option<bool> {
    let state = &mut app.workspace_panels;
    let open = state.plugins.as_ref()?.contains(key);
    state.asked.insert(key.to_owned()).then_some(open)
}

// ----- the file ----------------------------------------------------------------

/// The panels the workspace had when it was last open.
fn find(app: &App) -> Option<Value> {
    let state = &app.workspace_panels;
    if let Some(v) = state.known.get(&state.key) {
        return Some(v.clone());
    }
    if state.saved.is_some() {
        return app.saved_workspaces.panels();
    }
    let list = read();
    let found = list.into_iter().find(|(k, _)| *k == state.key);
    found.map(|(_, v)| v)
}

/// The workspaces of the file, those used last first.
fn read() -> Vec<(String, Value)> {
    text().map(|t| parse(&t)).unwrap_or_default()
}

fn parse(text: &str) -> Vec<(String, Value)> {
    let Ok(mut v) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    // (indexing with a name panics when the file is not an object)
    let list = v.get_mut("workspaces").and_then(Value::as_array_mut);
    let Some(list) = list else {
        return Vec::new();
    };
    std::mem::take(list)
        .into_iter()
        .filter_map(|mut w| {
            let key = w["workspace"].as_str()?.to_owned();
            Some((key, w["panels"].take()))
        })
        .collect()
}

/// `list` with the workspaces `new` in front.
fn joined(list: Vec<(String, Value)>, new: Vec<(String, Value)>) -> String {
    let old = list
        .into_iter()
        .filter(|(k, _)| new.iter().all(|(n, _)| n != k))
        .collect::<Vec<_>>();
    let all: Vec<Value> = new
        .iter()
        .chain(&old)
        .take(MOST)
        .map(|(k, v)| json!({ "workspace": k, "panels": v }))
        .collect();
    json!({ "workspaces": all }).to_string()
}

#[cfg(not(target_arch = "wasm32"))]
fn path() -> PathBuf {
    crate::app::local_config_dir().join(FILE)
}

#[cfg(not(target_arch = "wasm32"))]
fn text() -> Option<String> {
    let path = path();
    let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= LARGEST);
    small.then(|| std::fs::read_to_string(path).ok()).flatten()
}

#[cfg(target_arch = "wasm32")]
fn text() -> Option<String> {
    crate::platform::storage_get(&format!("notepadex:{FILE}"))
}

/// Puts `new` into the file, over what other windows wrote there. One that
/// cannot be written costs the panels their places, nothing else.
fn write(new: Vec<(String, Value)>) {
    let text = joined(read(), new);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = nex_core::safe_write::write(path, text);
    }
    #[cfg(target_arch = "wasm32")]
    crate::platform::storage_set(&format!("notepadex:{FILE}"), &text);
}

fn take_dirty(state: &mut State) -> Vec<(String, Value)> {
    let dirty = std::mem::take(&mut state.dirty);
    dirty
        .into_iter()
        .filter_map(|k| state.known.get(&k).map(|v| (k.clone(), v.clone())))
        .collect()
}

/// Writes what changed once it has rested, on another thread.
fn write_soon(app: &mut App, ctx: &egui::Context) {
    let state = &mut app.workspace_panels;
    if state.dirty.is_empty() {
        return;
    }
    let left = state.write_at - ctx.input(|i| i.time);
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if state.writer.as_ref().is_some_and(|w| !w.is_finished()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let new = take_dirty(state);
        state.writer = Some(std::thread::spawn(move || write(new)));
    }
    #[cfg(target_arch = "wasm32")]
    write(take_dirty(state));
}

/// Writes what is not written yet.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_exit(app: &mut App) {
    let state = &mut app.workspace_panels;
    if let Some(w) = state.writer.take() {
        let _ = w.join();
    }
    let new = take_dirty(state);
    if !new.is_empty() {
        write(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_is_its_folders() {
        let (a, b) = (PathBuf::from("/one"), PathBuf::from("/two"));
        let both = key("", &[a.clone(), b.clone()]);
        assert_eq!(both, key("", &[b, a.clone()]));
        assert_ne!(both, key("", std::slice::from_ref(&a)));
        assert_ne!(key("", &[]), key("", std::slice::from_ref(&a)));
        assert_ne!(key("", &[]), key("0123", &[]));
    }

    #[test]
    fn the_file_keeps_the_last_ones() {
        let one = |k: &str, v: u32| (k.to_string(), json!({ "open": [v] }));
        let text = joined(vec![one("a", 1), one("b", 2)], vec![one("b", 3)]);
        assert_eq!(parse(&text), [one("b", 3), one("a", 1)]);
        let many = (0..MOST as u32).map(|n| one(&n.to_string(), n)).collect();
        let text = joined(many, vec![one("new", 0)]);
        let list = parse(&text);
        assert_eq!(list.len(), MOST);
        assert_eq!(list[0].0, "new");
        // damaged, or of a later version
        for bad in [
            "",
            "{",
            "[]",
            "{\"workspaces\":3}",
            "{\"workspaces\":[1,{}]}",
        ] {
            assert!(parse(bad).is_empty(), "{bad}");
        }
    }
}
