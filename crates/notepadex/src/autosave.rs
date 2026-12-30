//! Beyond Notepad++: files that save themselves, after a pause in the typing
//! and when the user goes to another tab or program. File > Automatic
//! Saving turns it on, for all files or folder by folder. Off by default.
//!
//! * Only a document that has a file is saved, and only over the file as
//!   NotepadEX last read or wrote it. When another program changed it, the
//!   user is asked ([`crate::overwrite`]); one that was deleted is not made
//!   again.
//! * What cannot be saved without a question or an error message is left
//!   alone after it was said once, until the user saves it: nothing asks
//!   again at every pause.
//! * A save after a pause leaves the lines with a caret as they are, where
//!   a save by hand would trim them ([`crate::editorconfig`]), and nothing
//!   saved here is formatted: the user may be in the middle of a word.
//! * Preferences > Backup > Backup on save copies the version before the
//!   first of these saves, not the one of a moment ago.
//! * The choice of a folder is the user's, kept in their own settings: a
//!   project's files cannot turn this on.

use crate::app::App;
use nex_core::Document;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const CMD_SETTINGS: i32 = 936_200;
pub const TITLE: &str = "Automatic Saving...";
pub const FILE: &str = "autosave.json";

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [("File: Automatic Saving".to_string(), CMD_SETTINGS)].into_iter()
}

// ----- the settings -------------------------------------------------------------

/// The longest pause, in seconds.
pub const MAX_PAUSE: u32 = 3600;

#[derive(Clone, Debug, PartialEq)]
struct Settings {
    /// For the files that are in none of `folders`.
    on: bool,
    after_pause: bool,
    /// In seconds.
    pause: u32,
    on_leaving: bool,
    /// Whether the files in a folder save themselves.
    folders: BTreeMap<String, bool>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            on: false,
            after_pause: true,
            pause: 1,
            on_leaving: true,
            folders: BTreeMap::new(),
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Settings {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        let d = Settings::default();
        let bool_of = |key: &str, or: bool| v[key].as_bool().unwrap_or(or);
        let folders = v["folders"].as_object().into_iter().flatten();
        Settings {
            on: bool_of("enabled", d.on),
            after_pause: bool_of("afterPause", d.after_pause),
            pause: v["pauseSeconds"]
                .as_u64()
                .map_or(d.pause, |n| n.clamp(1, MAX_PAUSE.into()) as u32),
            on_leaving: bool_of("whenSwitching", d.on_leaving),
            folders: folders
                .filter_map(|(k, v)| Some((k.clone(), v.as_bool()?)))
                .collect(),
        }
    }

    fn to_json(&self) -> String {
        let v = json!({
            "enabled": self.on,
            "afterPause": self.after_pause,
            "pauseSeconds": self.pause,
            "whenSwitching": self.on_leaving,
            "folders": self.folders,
        });
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    /// Nothing saves itself anywhere.
    fn is_off(&self) -> bool {
        !(self.after_pause || self.on_leaving) || !(self.on || self.folders.values().any(|on| *on))
    }

    /// Whether the file `path` saves itself: as the closest folder above it
    /// says, else as all files.
    fn covers(&self, path: &Path) -> bool {
        let closest = self
            .folders
            .iter()
            .filter(|(folder, _)| is_in(path, Path::new(folder)))
            .max_by_key(|(folder, _)| Path::new(folder).components().count());
        closest.map_or(self.on, |(_, on)| *on)
    }
}

/// Whether `path` is somewhere in `folder`, by their names.
pub fn is_in(path: &Path, folder: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        return lower(path).starts_with(lower(folder));
    }
    path.starts_with(folder)
}

#[cfg(test)]
pub fn default_text() -> String {
    Settings::default().to_json()
}

// ----- the documents --------------------------------------------------------------

/// A document that is about to save itself.
struct Waiting {
    revision: u64,
    /// When it was last changed.
    since: f64,
    /// The user went elsewhere: it is saved as soon as it can be.
    left: bool,
}

/// Documents go by their [`Document::lineage`].
#[derive(Default)]
pub struct State {
    settings: Option<Settings>,
    waiting: HashMap<u64, Waiting>,
    /// Not saved again before the user does it, and why.
    held: HashMap<u64, String>,
    /// Backup on save has the version before the first save.
    backed_up: HashSet<u64>,
    /// The document that was in front.
    front: Option<u64>,
    window_in_front: bool,
    window: bool,
}

impl State {
    /// `settings.json` changed them: read again when they are needed.
    pub fn reload_settings(&mut self) {
        self.settings = None;
    }

    fn settings(&mut self) -> &Settings {
        self.settings.get_or_insert_with(|| {
            let text = crate::settings_json::stores::read(FILE);
            Settings::parse(&text.unwrap_or_default())
        })
    }
}

/// Why the document of tab `i` does not save itself although it was turned
/// on for its file.
fn hindrance(app: &App, i: usize) -> Option<String> {
    let tab = &app.tabs[i];
    let doc = &tab.doc;
    if let Some(why) = app.autosave.held.get(&doc.lineage()) {
        return Some(format!("{why}. Save it once to go on"));
    }
    let why = if crate::cmdline::saving_forbidden(app) {
        "NotepadEX was started with -fullReadOnlySavingForbidden"
    } else if doc.is_outside() || crate::huge_view::shows(app, i) {
        "the file is too large"
    } else if doc.format.is_some() {
        "workbooks are saved by hand"
    } else if doc.path.as_deref().is_some_and(crate::pdf_view::is_pdf) {
        "PDF files are saved by hand"
    } else if doc
        .path
        .as_deref()
        .is_some_and(crate::image_view::is_raster)
    {
        "pictures are saved by hand"
    } else if crate::merge::shows(app, i) {
        "it is being merged"
    } else if crate::collab::kept_elsewhere(app, i) {
        "it is kept somewhere else"
    } else if (doc.path.as_deref()).is_none_or(|p| app.watch.held(tab.id, p).is_none()) {
        // nothing would tell another program's change
        "it is not known whether another program changed the file. Save it once to go on"
    } else {
        return None;
    };
    Some(why.to_string())
}

/// Whether the changed document of tab `i` is one that saves itself.
fn applies(app: &mut App, i: usize) -> bool {
    let tab = &app.tabs[i];
    // (the stand-in of a split view has no document of its own)
    if tab.split.shadow || !tab.doc.is_dirty() || tab.doc.is_sealed() {
        return false;
    }
    let Some(path) = tab.doc.path.as_deref() else {
        return false;
    };
    let settings = app.autosave.settings();
    !settings.is_off() && settings.covers(path) && hindrance(app, i).is_none()
}

/// Whether the file is a copy of one on a server, which every save sends
/// there.
fn is_sent(path: &Path) -> bool {
    crate::sftp::remote_file(path).is_some()
}

/// Begins to save the document of tab `i`. False when nothing began.
fn save(app: &mut App, i: usize, after_pause: bool) -> bool {
    let id = app.tabs[i].id;
    app.autosave.waiting.remove(&app.tabs[i].doc.lineage());
    // a script's handler can change the document, or close others
    crate::scripts::before_save(app, i);
    let Some(i) = app.tabs.iter().position(|t| t.id == id) else {
        return false;
    };
    crate::npp::saving(app, i, None);
    let backs_up = !app.autosave.backed_up.contains(&app.tabs[i].doc.lineage());
    crate::saving::start_by_itself(app, i, after_pause, backs_up).is_some()
}

/// The document `lineage` was saved, `by_itself` or by the user.
pub fn saved(app: &mut App, lineage: u64, by_itself: bool) {
    let state = &mut app.autosave;
    if by_itself {
        state.backed_up.insert(lineage);
    } else {
        state.held.remove(&lineage);
        state.backed_up.remove(&lineage);
    }
}

/// The document could not save itself, or the user is asked about it: from
/// now on the user saves it.
pub fn hold(app: &mut App, lineage: u64, why: impl Into<String>) {
    app.autosave.held.insert(lineage, why.into());
}

/// The same, and the status bar says so.
pub fn give_up(app: &mut App, ctx: &egui::Context, doc: usize, why: impl Into<String>) {
    let why = why.into();
    let name = app.tabs[doc].name();
    app.notify(
        ctx,
        format!("\"{name}\" was not saved automatically: {why}. Save it once to go on"),
    );
    // it is there to be read when the user looks up from the text
    if let Some((_, until)) = &mut app.status_message {
        *until += 11.0;
    }
    hold(app, app.tabs[doc].doc.lineage(), why);
}

/// Tab `i` closes: true when its document is being saved now, and nobody has
/// to be asked.
pub fn before_close(app: &mut App, i: usize) -> bool {
    applies(app, i) && save(app, i, false)
}

/// The window closes: what saves itself is written first.
pub fn before_exit(app: &mut App) {
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    for id in ids {
        if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
            if !crate::saving::of_tab(app, i) && applies(app, i) {
                save(app, i, false);
            }
        }
    }
}

/// Every frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    window(app, ctx);
    let front = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let front = app.tabs[front].doc.lineage();
    let left = app.autosave.front.replace(front).filter(|d| *d != front);
    let in_front = ctx.input(|i| i.viewport().focused.unwrap_or(true));
    let was = std::mem::replace(&mut app.autosave.window_in_front, in_front);
    let left_window = was && !in_front;
    if app.autosave.settings().is_off() {
        app.autosave.waiting.clear();
        return;
    }
    let (after_pause, on_leaving, pause) = {
        let s = app.autosave.settings();
        (s.after_pause, s.on_leaving, f64::from(s.pause))
    };
    let now = ctx.input(|i| i.time);
    // a question is open
    let busy = !app.close_queue.is_empty()
        || app.lossy.any()
        || app.overwrites.any()
        || ctx.memory(|m| m.top_modal_layer().is_some())
        || crate::os_window::modal_open();
    let mut due = Vec::new();
    let mut seen = HashSet::new();
    for i in 0..app.tabs.len() {
        if !applies(app, i) {
            continue;
        }
        let Document { path, .. } = &app.tabs[i].doc;
        let sent = path.as_deref().is_some_and(is_sent);
        let (id, doc) = (app.tabs[i].id, &app.tabs[i].doc);
        let (lineage, revision) = (doc.lineage(), doc.revision());
        seen.insert(lineage);
        let w = app.autosave.waiting.entry(lineage).or_insert(Waiting {
            revision,
            since: now,
            left: false,
        });
        if w.revision != revision {
            (w.revision, w.since) = (revision, now);
        }
        w.left |= on_leaving && (left_window || left == Some(lineage));
        let rest = pause - (now - w.since);
        // (a file on a server is not sent at every pause)
        let paused = after_pause && !(sent && on_leaving);
        if w.left || paused && rest <= 0.0 {
            due.push((id, !w.left));
        } else if paused {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(rest));
        }
    }
    app.autosave.waiting.retain(|d, _| seen.contains(d));
    if busy {
        return;
    }
    for (id, after_pause) in due {
        // (a save's handlers can close tabs)
        let Some(i) = app.tabs.iter().position(|t| t.id == id) else {
            continue;
        };
        // what was typed during a save waits for its end
        if !crate::saving::of_tab(app, i) {
            save(app, i, after_pause);
        }
    }
}

// ----- the window -----------------------------------------------------------------

pub fn run(app: &mut App) {
    app.autosave.window = true;
}

/// Whether the document in front saves itself: the tick in the menu.
pub fn checked(app: &App) -> bool {
    let Some(settings) = &app.autosave.settings else {
        return false;
    };
    let path = app.tabs.get(app.active).and_then(|t| t.doc.path.as_deref());
    !settings.is_off() && path.map_or(settings.on, |p| settings.covers(p))
}

/// What becomes of the document in front.
fn about_front(app: &App, s: &Settings) -> String {
    let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let name = app.tabs[i].name();
    let Some(path) = &app.tabs[i].doc.path else {
        return format!("\"{name}\" has no file yet. Save it once, and it can save itself.");
    };
    if s.is_off() || !s.covers(path) {
        return format!("\"{name}\" does not save itself.");
    }
    match hindrance(app, i) {
        Some(why) => format!("\"{name}\" does not save itself: {why}."),
        None => crate::said!("\"{name}\" saves itself."),
    }
}

fn window(app: &mut App, ctx: &egui::Context) {
    if !app.autosave.window {
        return;
    }
    let before = app.autosave.settings().clone();
    let mut s = before.clone();
    let front = about_front(app, &s);
    let here = app.tabs[app.active.min(app.tabs.len() - 1)]
        .doc
        .path
        .as_deref()
        .and_then(Path::parent)
        .map(|p| p.display().to_string());
    let id = egui::Id::unique("automatic_saving");
    let mut open = !crate::os_window::escaped(ctx, id);
    let (mut browse, mut close) = (false, false);
    egui::Window::new("Automatic Saving")
        .id(id)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 460.0));
            ui.checkbox(&mut s.on, "Save files automatically in all folders");
            ui.add_space(8.0);
            ui.strong("When");
            ui.horizontal(|ui| {
                ui.checkbox(&mut s.after_pause, "After a pause of");
                ui.add_enabled(
                    s.after_pause,
                    egui::DragValue::new(&mut s.pause).range(1..=MAX_PAUSE),
                );
                ui.label(if s.pause == 1 { "second" } else { "seconds" });
            });
            ui.checkbox(&mut s.on_leaving, "When I switch to another tab or program");
            ui.add_space(8.0);
            ui.strong("Folders");
            ui.label("A folder's own choice counts for everything in it.");
            ui.add_space(4.0);
            let mut gone = None;
            egui::ScrollArea::vertical()
                .max_height(180.0)
                .show(ui, |ui| {
                    for (folder, on) in s.folders.iter_mut() {
                        ui.horizontal(|ui| {
                            let salt = ("autosave_folder", folder);
                            egui::ComboBox::from_id_salt(salt)
                                .width(120.0)
                                .selected_text(choice(*on))
                                .show_ui(ui, |ui| {
                                    for c in [true, false] {
                                        ui.selectable_value(on, c, choice(c));
                                    }
                                });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Remove").clicked() {
                                        gone = Some(folder.clone());
                                    }
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add(egui::Label::new(folder.as_str()).truncate())
                                                .on_hover_text(folder.as_str());
                                        },
                                    );
                                },
                            );
                        });
                    }
                });
            if let Some(folder) = gone {
                s.folders.remove(&folder);
            }
            ui.horizontal(|ui| {
                browse = ui.button("Add Folder...").clicked();
                let new = here.filter(|h| !s.folders.contains_key(h));
                let button = egui::Button::new("Add This File's Folder");
                let r = ui.add_enabled(new.is_some(), button);
                if let Some(folder) = new {
                    if r.on_hover_text(&folder).clicked() {
                        // the other choice than the one it has now
                        let on = !s.covers(&Path::new(&folder).join("file"));
                        s.folders.insert(folder, on);
                    }
                }
            });
            ui.add_space(8.0);
            ui.separator();
            ui.label(front);
            ui.weak("If another program changed a file, you are asked before it is overwritten.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                close = ui.button("Close").clicked();
            });
        });
    app.autosave.window = open && !close;
    if s != before {
        change(app, s);
    }
    if browse {
        crate::platform::pick_folder_then(app, ctx, |app, _, dir| {
            let mut s = app.autosave.settings().clone();
            s.folders.insert(dir.display().to_string(), true);
            change(app, s);
        });
    }
}

fn choice(on: bool) -> &'static str {
    match on {
        true => "Saves itself",
        false => "Saved by hand",
    }
}

fn change(app: &mut App, s: Settings) {
    if let Err(e) = crate::settings_json::stores::write(FILE, &s.to_json()) {
        app.dialogs.message("Automatic Saving", e.to_string());
    }
    app.autosave.settings = Some(s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        assert_eq!(Settings::parse(""), Settings::default());
        assert!(!Settings::default().on && Settings::default().is_off());
        let mut s = Settings {
            on: true,
            after_pause: false,
            pause: 30,
            on_leaving: false,
            ..Settings::default()
        };
        s.folders.insert("/work".into(), false);
        assert_eq!(Settings::parse(&s.to_json()), s);
        assert!(s.is_off());
        let long = Settings::parse(r#"{"pauseSeconds": 99999}"#);
        assert_eq!(long.pause, MAX_PAUSE);
    }

    #[test]
    fn the_closest_folder_decides() {
        let mut s = Settings::default();
        s.folders.insert("/work".into(), true);
        s.folders.insert("/work/theirs".into(), false);
        assert!(!s.is_off());
        assert!(s.covers(Path::new("/work/a.txt")));
        assert!(s.covers(Path::new("/work/sub/a.txt")));
        assert!(!s.covers(Path::new("/work/theirs/a.txt")));
        assert!(!s.covers(Path::new("/works/a.txt")));
        s.on = true;
        assert!(s.covers(Path::new("/works/a.txt")));
        assert!(!s.covers(Path::new("/work/theirs/sub/a.txt")));
    }
}
