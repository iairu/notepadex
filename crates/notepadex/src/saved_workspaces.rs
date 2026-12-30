//! Saved workspaces, beyond Notepad++: File > Workspaces > Save Workspace...
//! gives what the window has open a name, to come back to it later. A
//! workspace has the folders of the Explorer (it needs none), the files that
//! are open, the split views, and the panels with their places and sizes.
//!
//! While one is open it is kept up to date, as VS Code does it: another
//! panel, file or folder belongs to it a moment later. Opening a recent
//! folder, `nex .` and Close This Workspace leave it first, so that it stays
//! as it was.
//!
//! Text that is not in a file is never part of a workspace: documents with
//! unsaved changes, and those without a file, stay open in the window when
//! another workspace opens.
//!
//! Kept in `workspaces.json` of the settings folder on this computer only,
//! as paths are in it. Which one a window has open is in its session
//! (crate::session). The panels of folders that were not saved as a
//! workspace are remembered by crate::workspace_panels.

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use nex_session::{Session, TabState};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const FILE: &str = "workspaces.json";
/// Where a file that is none of ours goes before a new one is written.
#[cfg(not(target_arch = "wasm32"))]
const DAMAGED: &str = "workspaces.damaged.json";
#[cfg(not(target_arch = "wasm32"))]
const LOCK: &str = "workspaces.lock";

pub const TITLE: &str = "Workspaces";
pub const CMD_SAVE: i32 = 909_300;
pub const CMD_RENAME: i32 = 909_301;
pub const CMD_CLOSE: i32 = 909_302;
/// Opens workspace `n` of the list.
const ID_OPEN: i32 = 909_400;
/// Deletes it.
const ID_DELETE: i32 = 909_500;
/// The most there can be: each has a number after [`ID_OPEN`].
const MOST: usize = 100;
/// Seconds without a change before it is written.
const QUIET: f64 = 1.0;

const COMMANDS: [(&str, i32); 3] = [
    ("Save Workspace...", CMD_SAVE),
    ("Rename Workspace...", CMD_RENAME),
    ("Close This Workspace", CMD_CLOSE),
];

/// A workspace of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub id: String,
    pub name: String,
    has: Content,
}

/// What a workspace brings back.
#[derive(Clone, Debug, Default, PartialEq)]
struct Content {
    folders: Vec<String>,
    /// As crate::workspace_panels has them.
    panels: Value,
    /// The files and the views, as a session without texts.
    session: Value,
}

#[derive(Default)]
pub struct State {
    /// Those of the file, by name.
    list: Vec<Saved>,
    /// The id of the one that is open.
    current: Option<String>,
    started: bool,
    had_focus: bool,
    /// Something of the open one changed, and when that was seen.
    touched: bool,
    since: Option<f64>,
    /// The folders as last seen.
    folders: Vec<PathBuf>,
    /// What was last written of the open one.
    written: Option<Content>,
    /// Files of the open one that could not be opened (their drive is not
    /// there): it keeps them.
    absent: Vec<TabState>,
    /// The program is about to quit and closes documents: they stay in the
    /// workspace.
    leaving: bool,
    naming: Option<Naming>,
    #[cfg(not(target_arch = "wasm32"))]
    writer: Option<std::thread::JoinHandle<()>>,
}

/// The window that asks for a name.
struct Naming {
    /// The workspace that gets another name; none for one that is saved.
    rename: Option<String>,
    name: String,
    focus: bool,
    error: Option<String>,
}

impl State {
    /// The id of the workspace that is open.
    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// The name of the workspace that is open.
    pub fn name(&self) -> Option<&str> {
        let id = self.current()?;
        self.list.iter().find(|w| w.id == id).map(|w| &*w.name)
    }

    /// The panels of the workspace that is open, as they were stored.
    pub fn panels(&self) -> Option<Value> {
        let id = self.current()?;
        let saved = self.list.iter().find(|w| w.id == id)?;
        saved
            .has
            .panels
            .is_object()
            .then(|| saved.has.panels.clone())
    }

    /// Something that belongs to a workspace changed.
    pub fn touch(&mut self) {
        self.touched = true;
        self.since = None;
    }

    fn named(&self, name: &str) -> Option<&Saved> {
        let name = name.to_lowercase();
        self.list.iter().find(|w| w.name.to_lowercase() == name)
    }
}

// ----- commands ------------------------------------------------------------

pub fn handles(id: i32) -> bool {
    (CMD_SAVE..=CMD_CLOSE).contains(&id) || is_entry(id)
}

/// Whether a command is one for a certain workspace.
pub fn is_entry(id: i32) -> bool {
    (ID_OPEN..ID_DELETE + MOST as i32).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    COMMANDS
        .into_iter()
        .map(|(name, id)| (format!("File: {name}"), id))
}

/// The commands that open the workspaces there are, for the command palette.
pub fn entries(app: &App) -> Vec<(i32, String)> {
    (ID_OPEN..)
        .zip(&app.saved_workspaces.list)
        .take(MOST)
        .map(|(id, w)| (id, format!("File: Open Workspace: {}", w.name)))
        .collect()
}

/// Whether there is something to close: folders, or a saved workspace.
pub fn can_close(app: &App) -> bool {
    app.saved_workspaces.current.is_some() || !app.panels.folders.is_empty()
}

/// File > Workspaces.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    let state = &app.saved_workspaces;
    ui.scroll_menu_button(TITLE, |ui| {
        for (name, id) in COMMANDS {
            let on = match id {
                CMD_RENAME => state.current.is_some(),
                CMD_CLOSE => can_close(app),
                _ => true,
            };
            let mut button = egui::Button::new(name);
            if let Some(keys) = app.shortcut_text.get(&id) {
                button = button.shortcut_text(keys.as_str());
            }
            if ui.add_enabled(on, button).clicked() {
                *clicked = Some(id);
            }
        }
        if state.list.is_empty() {
            return;
        }
        ui.separator();
        for (id, w) in (ID_OPEN..).zip(&state.list).take(MOST) {
            let is_open = state.current() == Some(&*w.id);
            let entry = ui.selectable_label(is_open, &w.name);
            if entry.on_hover_text(about(w)).clicked() {
                *clicked = Some(id);
                ui.close();
            }
        }
        ui.separator();
        // one more step: it is gone for good. The files stay.
        ui.scroll_menu_button("Delete Workspace", |ui| {
            for (id, w) in (ID_DELETE..).zip(&state.list).take(MOST) {
                if ui.button(&w.name).clicked() {
                    *clicked = Some(id);
                }
            }
        });
    });
}

/// What is in a workspace, in a few words.
fn about(w: &Saved) -> String {
    let files = w.has.session["tabs"].as_array().map_or(0, Vec::len);
    let files = match files {
        0 => crate::native_lang::ui("No files").into_owned(),
        1 => "1 file".to_owned(),
        n => crate::said!("{n} files"),
    };
    match &w.has.folders[..] {
        [] => crate::said!("{files}, no folder"),
        folders => format!("{files}\n{}", folders.join("\n")),
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_SAVE => {
            look(app);
            let name = proposed(app);
            ask(app, None, name);
        }
        CMD_RENAME => {
            let state = &app.saved_workspaces;
            if let Some((id, name)) = state.current().zip(state.name()) {
                let (id, name) = (id.to_owned(), name.to_owned());
                ask(app, Some(id), name);
            }
        }
        CMD_CLOSE => {
            leave(app);
            let folders = std::mem::take(&mut app.panels.folders);
            app.panels.explorer.forget_all(&folders);
        }
        _ => {
            let (first, delete) = match id < ID_DELETE {
                true => (ID_OPEN, false),
                false => (ID_DELETE, true),
            };
            let list = &app.saved_workspaces.list;
            let Some(w) = list.get((id - first) as usize) else {
                return;
            };
            let id = w.id.clone();
            match delete {
                true => remove(app, ctx, &id),
                false => open(app, ctx, &id),
            }
        }
    }
}

fn ask(app: &mut App, rename: Option<String>, name: String) {
    app.saved_workspaces.naming = Some(Naming {
        rename,
        name,
        focus: true,
        error: None,
    });
}

/// The name for the workspace to save: the one it has, or that of its
/// folder, or a new one.
fn proposed(app: &App) -> String {
    let state = &app.saved_workspaces;
    if let Some(name) = state.name() {
        return name.to_owned();
    }
    let folder = app.panels.folders.first().and_then(|f| f.file_name());
    let name = folder.map_or("Workspace".into(), |n| n.to_string_lossy().into_owned());
    let name = crate::profiles::clean_name(&name);
    if state.named(&name).is_none() {
        return name;
    }
    let numbered = (2..).map(|n| format!("{name} {n}"));
    let mut free = numbered.filter(|n| state.named(n).is_none());
    free.next().unwrap_or(name)
}

// ----- saving and opening --------------------------------------------------

/// What the window has open now.
fn content(app: &App) -> Content {
    let folders = app.panels.folders.iter();
    let mut session = crate::session::of_files(app);
    let open: Vec<Option<String>> = session.tabs.iter().map(|t| t.name.clone()).collect();
    let absent = app.saved_workspaces.absent.iter();
    let absent = absent.filter(|t| !open.contains(&t.name)).cloned();
    session.tabs.extend(absent);
    Content {
        folders: folders.map(|f| f.display().to_string()).collect(),
        panels: crate::workspace_panels::now(app),
        session: serde_json::from_str(&session.to_json()).unwrap_or_default(),
    }
}

/// Saves what the window has open as `name`, in place of a workspace that
/// has this name, and goes on in it.
fn save_as(app: &mut App, ctx: &egui::Context, name: &str) -> Result<(), String> {
    // the one that was open keeps what it has
    store(app);
    let state = &mut app.saved_workspaces;
    // what is not there is not saved: that is how a file that is gone
    // leaves a workspace
    state.absent.clear();
    let id = match state.named(name) {
        Some(w) => w.id.clone(),
        None if state.list.len() >= MOST => {
            return Err(format!(
                "There are {MOST} workspaces, the most there can be. Delete one first."
            ))
        }
        None => crate::session::new_id(),
    };
    let new = Saved {
        id: id.clone(),
        name: name.to_owned(),
        has: content(app),
    };
    let has = new.has.clone();
    change(app, move |list| {
        list.retain(|w| w.id != new.id);
        list.push(new);
    })?;
    enter(app, id, has);
    // the panels are its own from now on, as they are
    crate::workspace_panels::keep(app, ctx);
    app.notify(ctx, crate::said!("Workspace saved: {name}"));
    Ok(())
}

/// The window has workspace `id` open. Its folders are its own: other
/// windows go on with theirs.
fn enter(app: &mut App, id: String, has: Content) {
    #[cfg(not(target_arch = "wasm32"))]
    crate::session::keep_own_folders(app);
    let state = &mut app.saved_workspaces;
    state.current = Some(id);
    state.written = Some(has);
    state.folders.clone_from(&app.panels.folders);
    state.touched = false;
}

/// Opens workspace `id` in this window, in place of what is there. What is
/// not saved stays open.
fn open(app: &mut App, ctx: &egui::Context, id: &str) {
    // documents are being closed, and the user may be asked about them
    if app.saved_workspaces.current() == Some(id) || !app.close_queue.is_empty() {
        return;
    }
    if crate::opening::any(app) {
        app.notify(ctx, "Files are still being opened. Try again in a moment.");
        return;
    }
    store(app);
    look(app);
    let list = &app.saved_workspaces.list;
    let Some(w) = list.iter().find(|w| w.id == id).cloned() else {
        app.notify(ctx, "This workspace was deleted");
        return;
    };
    app.saved_workspaces.absent.clear();
    // the other windows go on with the folders they have
    #[cfg(not(target_arch = "wasm32"))]
    crate::session::keep_own_folders(app);
    // (all of them, as a drive may be missing for today only)
    let folders = std::mem::take(&mut app.panels.folders);
    app.panels.explorer.forget_all(&folders);
    app.panels.folders = w.has.folders.iter().map(PathBuf::from).collect();
    let session = session(&w.has);
    crate::session::switch(app, &session);
    let absent = absent(app, &session);
    let missing = absent.len();
    app.saved_workspaces.absent = absent;
    crate::workspace_panels::forget(app, id);
    enter(app, w.id, w.has);
    let note = match missing {
        0 => crate::said!("Workspace: {}", w.name),
        1 => format!("Workspace: {}. 1 file could not be opened", w.name),
        n => format!("Workspace: {}. {n} files could not be opened", w.name),
    };
    app.notify(ctx, note);
}

fn session(has: &Content) -> Session {
    Session::from_json(&has.session.to_string(), "").unwrap_or_default()
}

/// The files of `session` that are neither open nor on their way.
fn absent(app: &App, session: &Session) -> Vec<TabState> {
    let is_there = |name: &str| {
        let is_it = |p: &PathBuf| p.as_path() == Path::new(name);
        app.tabs
            .iter()
            .any(|t| t.doc.path.as_ref().is_some_and(is_it))
            || crate::session::waits_for(app, name)
    };
    let tabs = session.tabs.iter();
    tabs.filter(|t| t.name.as_deref().is_some_and(|n| !is_there(n)))
        .map(|t| TabState {
            clone_of: None,
            ..t.clone()
        })
        .collect()
}

/// The window leaves its saved workspace, which stays as it is now. What is
/// open stays open. Called before the folders change to others.
pub fn leave(app: &mut App) {
    store(app);
    forget(app);
}

fn forget(app: &mut App) {
    let state = &mut app.saved_workspaces;
    state.current = None;
    state.written = None;
    state.absent.clear();
}

fn remove(app: &mut App, ctx: &egui::Context, id: &str) {
    let name = |app: &App| {
        let mut list = app.saved_workspaces.list.iter();
        list.find(|w| w.id == id).map(|w| w.name.clone())
    };
    let name = name(app).unwrap_or_default();
    let gone = id.to_owned();
    match change(app, move |list| list.retain(|w| w.id != gone)) {
        Ok(()) => {
            if app.saved_workspaces.current() == Some(id) {
                forget(app);
                // the window stays as it is
                crate::workspace_panels::keep(app, ctx);
            }
            app.notify(ctx, crate::said!("Workspace deleted: {name}"));
        }
        Err(e) => app.notify(ctx, e),
    }
}

/// The session of this window comes back, which had workspace `id` open.
pub fn resume(app: &mut App, id: Option<&str>) {
    let Some(id) = id else {
        return;
    };
    look(app);
    let list = &app.saved_workspaces.list;
    let Some(w) = list.iter().find(|w| w.id == id).cloned() else {
        return;
    };
    // (the desktop's session has them)
    if crate::platform::IS_WEB {
        app.panels.folders = w.has.folders.iter().map(PathBuf::from).collect();
    }
    enter(app, w.id, w.has);
}

// ----- once a frame --------------------------------------------------------

pub fn frame(app: &mut App, ctx: &egui::Context) {
    let focused = ctx.input(|i| i.focused);
    let state = &mut app.saved_workspaces;
    let came_back = focused && !state.had_focus;
    state.had_focus = focused;
    if !state.started {
        look(app);
        start(app);
    } else if came_back {
        // another window may have saved one
        look(app);
    }
    window(app, ctx);
    let state = &mut app.saved_workspaces;
    if state.current.is_none() {
        return;
    }
    if state.folders != app.panels.folders {
        state.folders.clone_from(&app.panels.folders);
        state.touch();
    }
    if app.is_exiting() {
        return;
    }
    // (quitting was cancelled)
    let state = &mut app.saved_workspaces;
    state.leaving = false;
    if !state.touched {
        return;
    }
    let now = ctx.input(|i| i.time);
    let left = QUIET - (now - *state.since.get_or_insert(now));
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if state.writer.as_ref().is_some_and(|w| !w.is_finished()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return;
    }
    let Some((id, has)) = changed(app) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        // (one that cannot be written is tried again with the next change)
        let write = move || drop(file::change(|list| put(list, &id, has)));
        app.saved_workspaces.writer = Some(std::thread::spawn(write));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = file::change(|list| put(list, &id, has));
}

/// The files of the session are there: takes note of those that are missing.
fn start(app: &mut App) {
    let state = &mut app.saved_workspaces;
    if std::mem::replace(&mut state.started, true) {
        return;
    }
    if let Some(has) = state.written.clone() {
        app.saved_workspaces.absent = absent(app, &session(&has));
    }
}

/// What there is to write of the open workspace, which counts as written.
fn changed(app: &mut App) -> Option<(String, Content)> {
    let id = app.saved_workspaces.current.clone()?;
    app.saved_workspaces.touched = false;
    let has = content(app);
    let state = &mut app.saved_workspaces;
    if state.written.as_ref() == Some(&has) {
        return None;
    }
    state.written = Some(has.clone());
    // (the list tells what is in it)
    put(&mut state.list, &id, has.clone());
    Some((id, has))
}

/// Workspace `id` has other contents. One that was deleted, in another
/// window, does not come back.
fn put(list: &mut [Saved], id: &str, has: Content) {
    if let Some(w) = list.iter_mut().find(|w| w.id == id) {
        w.has = has;
    }
}

/// Writes the open workspace as it is now.
fn store(app: &mut App) {
    if app.saved_workspaces.leaving {
        return;
    }
    start(app);
    wait(app);
    if let Some((id, has)) = changed(app) {
        let _ = file::change(|list| put(list, &id, has));
    }
}

/// The program is about to close documents to quit: the workspace keeps
/// them.
pub fn before_exit(app: &mut App) {
    store(app);
    app.saved_workspaces.leaving = true;
}

/// (The web app has no end of its own: it writes as it goes.)
#[cfg(not(target_arch = "wasm32"))]
pub fn on_exit(app: &mut App) {
    store(app);
    wait(app);
}

/// Waits for what is being written.
fn wait(_app: &mut App) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(w) = _app.saved_workspaces.writer.take() {
        let _ = w.join();
    }
}

/// Reads the workspaces again.
fn look(app: &mut App) {
    wait(app);
    if let Some(list) = file::read() {
        app.saved_workspaces.list = list;
    }
}

/// Changes the workspaces there are.
fn change(app: &mut App, change: impl FnOnce(&mut Vec<Saved>)) -> Result<(), String> {
    wait(app);
    app.saved_workspaces.list = file::change(change)?;
    Ok(())
}

// ----- the window ----------------------------------------------------------

fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.saved_workspaces.naming.take() else {
        return;
    };
    let mut open = true;
    let (mut done, mut cancel) = (false, false);
    let state = &app.saved_workspaces;
    let title = match w.rename {
        Some(_) => "Rename Workspace",
        None => "Save Workspace",
    };
    let name = crate::profiles::clean_name(&w.name);
    let taken = state.named(&name);
    let taken = match &w.rename {
        Some(id) => taken.filter(|t| t.id != *id),
        None => taken.filter(|t| state.current() != Some(&*t.id)),
    };
    let (is_taken, renames) = (taken.is_some(), w.rename.is_some());
    let no_folder = app.panels.folders.is_empty();
    crate::os_window::simple(ctx, "save-workspace", title, 420.0, &mut open, |ui| {
        let mut enter = false;
        ui.horizontal(|ui| {
            let label = ui.label("Name:").id;
            let width = crate::narrow::field(ui.ctx(), 340.0);
            let field = egui::TextEdit::singleline(&mut w.name).desired_width(width);
            let field = ui.add(field).labelled_by(label);
            if std::mem::take(&mut w.focus) {
                field.request_focus();
            }
            enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
        ui.add_space(6.0);
        if !renames {
            ui.label(match no_folder {
                true => "Keeps the open files, the split views and the panels with their places and sizes. No folder is needed.",
                false => "Keeps the folders, the open files, the split views and the panels with their places and sizes.",
            });
            ui.weak("While it is open, it is kept up to date. Documents without a file are not part of it.");
            ui.add_space(6.0);
        }
        if is_taken {
            ui.label("There is a workspace with this name.");
        }
        if let Some(e) = &w.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let text = match (renames, is_taken) {
                (true, _) => "Rename",
                (false, true) => "Replace",
                (false, false) => "Save",
            };
            let on = !name.is_empty() && !(renames && is_taken);
            let ok = ui.add_enabled(on, egui::Button::new(text)).clicked();
            // (replacing one takes a click)
            done = ok || (enter && on && !is_taken);
            cancel = ui.button("Cancel").clicked();
        });
    });
    if !open || cancel {
        return;
    }
    if done {
        let result = match w.rename.clone() {
            Some(id) => change(app, |list| {
                if let Some(w) = list.iter_mut().find(|w| w.id == id) {
                    w.name.clone_from(&name);
                }
            }),
            None => save_as(app, ctx, &name),
        };
        match result {
            Ok(()) => return,
            Err(e) => w.error = Some(e),
        }
    }
    app.saved_workspaces.naming = Some(w);
}

// ----- the file ------------------------------------------------------------

mod file {
    use super::*;

    /// The workspaces of the file. None when it cannot be read.
    pub fn read() -> Option<Vec<Saved>> {
        match text() {
            Ok(Some(text)) => parse(&text),
            Ok(None) => Some(Vec::new()),
            Err(_) => None,
        }
    }

    /// Changes the workspaces of the file, those that other windows saved
    /// included, and returns them.
    pub fn change(change: impl FnOnce(&mut Vec<Saved>)) -> Result<Vec<Saved>, String> {
        let failed = |e: String| format!("The workspaces could not be saved: {e}");
        #[cfg(not(target_arch = "wasm32"))]
        let _lock = lock();
        let old = text().map_err(|e| failed(e.to_string()))?;
        let mut list = match old.as_deref().map(parse) {
            Some(Some(list)) => list,
            None => Vec::new(),
            // damaged: whoever wants to repair it finds it
            Some(None) => {
                #[cfg(not(target_arch = "wasm32"))]
                std::fs::rename(path(FILE), path(DAMAGED)).map_err(|e| failed(e.to_string()))?;
                Vec::new()
            }
        };
        change(&mut list);
        list.sort_by_cached_key(|w| (w.name.to_lowercase(), w.id.clone()));
        let new = to_text(&list);
        if old.as_deref() != Some(&*new) {
            write(&new).map_err(failed)?;
        }
        Ok(list)
    }

    pub fn parse(text: &str) -> Option<Vec<Saved>> {
        let mut v: Value = serde_json::from_str(text).ok()?;
        let list = v.get_mut("workspaces")?.as_array_mut()?;
        let saved = std::mem::take(list).into_iter().filter_map(|mut w| {
            let text = |name: &str| w.get(name)?.as_str().map(str::to_owned);
            let id = text("id").filter(|id| nex_session::is_valid_id(id))?;
            let name = text("name").map(|n| crate::profiles::clean_name(&n));
            let name = name.filter(|n| !n.is_empty())?;
            let folders = w["folders"].as_array().into_iter().flatten();
            let folders = folders.filter_map(|f| f.as_str().map(str::to_owned));
            let folders = folders.collect();
            let has = Content {
                folders,
                panels: w["panels"].take(),
                session: w["session"].take(),
            };
            Some(Saved { id, name, has })
        });
        Some(saved.collect())
    }

    pub fn to_text(list: &[Saved]) -> String {
        let one = |w: &Saved| {
            json!({
                "id": w.id,
                "name": w.name,
                "folders": w.has.folders,
                "panels": w.has.panels,
                "session": w.has.session,
            })
        };
        let list: Vec<Value> = list.iter().map(one).collect();
        json!({ "workspaces": list }).to_string()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn path(name: &str) -> PathBuf {
        crate::app::local_config_dir().join(name)
    }

    /// One window at a time. One that hangs holds up the others for a moment
    /// only.
    #[cfg(not(target_arch = "wasm32"))]
    fn lock() -> Option<std::fs::File> {
        std::fs::create_dir_all(crate::app::local_config_dir()).ok()?;
        let mut options = std::fs::OpenOptions::new();
        let options = options.create(true).truncate(false).write(true);
        let file = options.open(path(LOCK)).ok()?;
        for _ in 0..50 {
            if file.try_lock().is_ok() {
                return Some(file);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn text() -> std::io::Result<Option<String>> {
        match std::fs::read(path(FILE)) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn text() -> std::io::Result<Option<String>> {
        Ok(crate::platform::storage_get(&format!("notepadex:{FILE}")))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn write(text: &str) -> Result<(), String> {
        nex_core::safe_write::write(path(FILE), text).map_err(|e| e.to_string())
    }

    #[cfg(target_arch = "wasm32")]
    fn write(text: &str) -> Result<(), String> {
        let stored = crate::platform::storage_set(&format!("notepadex:{FILE}"), text);
        stored
            .then_some(())
            .ok_or_else(|| "the browser's storage is full".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_keeps_what_it_can_read() {
        let one = Saved {
            id: "0123456789abcdef".into(),
            name: "Work".into(),
            has: Content {
                folders: vec!["/a".into(), "/b".into()],
                panels: json!({ "open": ["git"] }),
                session: json!({ "tabs": [] }),
            },
        };
        let text = file::to_text(std::slice::from_ref(&one));
        assert_eq!(file::parse(&text), Some(vec![one.clone()]));
        // entries that are none of ours are left out
        let mut v: Value = serde_json::from_str(&text).unwrap();
        let list = v["workspaces"].as_array_mut().unwrap();
        list.push(json!(1));
        list.push(json!({ "id": "../x", "name": "a" }));
        list.push(json!({ "id": "0123456789abcdee", "name": " " }));
        assert_eq!(file::parse(&v.to_string()), Some(vec![one]));
        // a damaged file is told from one without workspaces
        for bad in ["", "{", "[]", "{\"workspaces\":3}"] {
            assert_eq!(file::parse(bad), None, "{bad}");
        }
    }
}
