//! Beyond Notepad++: File > Publish Notes as Website: a folder of notes as
//! a website, as Obsidian Publish and Quartz make one.
//!
//! Every note gets a page, with its links, pictures, formulas, code and
//! diagrams, the notes that link to it, and its tags. The website has a
//! search, a tree of the notes, the graph and a page of all tags. Canvas
//! boards, Excalidraw, draw.io and UMLet files have pages too.
//!
//! The website is a folder of plain files: any web server can have it, and
//! it works when `index.html` is opened from the disk. It loads nothing from
//! other places. The web app hands it over as a zip archive.
//!
//! What stays at home: notes with `publish: false` in their properties (or,
//! when chosen, all without `publish: true`), files no published note links
//! to, `%% comments %%`, properties, and hidden files. A link to a note that
//! is not published is only its text.
//!
//! Publishing again to the same folder changes what changed and removes
//! what is gone. Files that are not of an earlier website are never touched
//! ([`write`]).

mod board;
mod code;
pub use code::Highlighter;
mod page;
mod site;
#[cfg(test)]
mod tests;

use crate::app::App;
use serde::{Deserialize, Serialize};
use site::{Content, Job, Options, Site, Source};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

pub const CMD_PUBLISH: i32 = 949_950;
pub const TITLE: &str = "Publish Notes as Website";

/// What was chosen for each folder, in the settings folder.
const SETTINGS_FILE: &str = "publish.json";
/// The folders remembered.
const REMEMBERED: usize = 30;
/// The list of the website's files, in it: only those are ever replaced or
/// removed.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const LIST: &str = "assets/site.json";

/// A path without the prefix Windows gives long ones.
#[cfg(not(target_arch = "wasm32"))]
use crate::devcontainer::plain_path;

/// The browser's paths are plain already.
#[cfg(target_arch = "wasm32")]
fn plain_path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn handles(id: i32) -> bool {
    id == CMD_PUBLISH
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [(format!("File: {TITLE}"), CMD_PUBLISH)].into_iter()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Choice {
    /// The notes.
    folder: String,
    /// The website.
    target: String,
    title: String,
    home: String,
    marked_only: bool,
}

/// The choices of the last times, the latest first.
fn remembered() -> Vec<Choice> {
    crate::app::read_config(SETTINGS_FILE)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn remember(choice: &Choice) {
    let mut all = remembered();
    all.retain(|c| c.folder != choice.folder);
    all.insert(0, choice.clone());
    all.truncate(REMEMBERED);
    if let Ok(text) = serde_json::to_string_pretty(&all) {
        // (the website is made all the same)
        let _ = crate::app::write_config(SETTINGS_FILE, &text);
    }
}

/// The choice for `folder`: the last one, or what most want.
fn choice_for(folder: &str) -> Choice {
    if let Some(c) = remembered().into_iter().find(|c| c.folder == folder) {
        return c;
    }
    let path = Path::new(folder);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let target = match path.parent() {
        Some(p) if !name.is_empty() && !crate::platform::IS_WEB => {
            p.join(format!("{name} website")).display().to_string()
        }
        _ => String::new(),
    };
    Choice {
        folder: folder.to_string(),
        target,
        title: name,
        ..Default::default()
    }
}

struct Window {
    choice: Choice,
    /// The notes at the top of the folder, one of which can be the front
    /// page, and the folder they are of.
    tops: (String, Vec<String>),
    outcome: Option<Result<Done, String>>,
}

impl Window {
    fn new(folder: &str) -> Window {
        Window {
            choice: choice_for(folder),
            tops: Default::default(),
            outcome: None,
        }
    }
}

/// A website that is made.
struct Done {
    /// Its folder, or the name of the archive.
    target: PathBuf,
    pages: usize,
    attachments: usize,
    left_out: usize,
    /// The notes with changes that are not saved.
    unsaved: usize,
    warnings: Vec<String>,
}

#[derive(Default)]
struct Progress {
    done: AtomicUsize,
    all: AtomicUsize,
    stop: AtomicBool,
}

pub struct Publish {
    window: Option<Window>,
    running: Option<Arc<Progress>>,
    send: Sender<Result<Done, String>>,
    receive: Receiver<Result<Done, String>>,
}

impl Default for Publish {
    fn default() -> Self {
        let (send, receive) = channel();
        Publish {
            window: None,
            running: None,
            send,
            receive,
        }
    }
}

/// The folder most likely meant: the one of the workspace with the current
/// note, the first one, or the note's own.
fn likely_folder(app: &App) -> String {
    let current = app.tabs[app.active.min(app.tabs.len() - 1)]
        .doc
        .path
        .clone();
    let of_workspace = app
        .panels
        .folders
        .iter()
        .find(|f| current.as_ref().is_some_and(|p| p.starts_with(f)))
        .or(app.panels.folders.first())
        .cloned();
    let own = || {
        let p = current.as_ref().filter(|p| crate::wiki::is_note_path(p))?;
        p.parent().map(Path::to_path_buf)
    };
    of_workspace
        .or_else(own)
        .map(|p| plain_path(&p))
        .unwrap_or_default()
}

pub fn run(app: &mut App, _ctx: &egui::Context) {
    if app.publish.window.is_none() {
        app.publish.window = Some(Window::new(&likely_folder(app)));
    }
}

/// Each frame: the window, and the end of the work.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    while let Ok(outcome) = app.publish.receive.try_recv() {
        app.publish.running = None;
        match &mut app.publish.window {
            Some(w) => w.outcome = Some(outcome),
            None => match outcome {
                Ok(d) => app.notify(ctx, format!("{} Website: {}", said(&d), d.target.display())),
                Err(e) => app.dialogs.message(TITLE, e),
            },
        }
    }
    window(app, ctx);
}

fn count(n: usize, one: &str, many: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

/// What was published, in words.
fn said(d: &Done) -> String {
    let mut s = format!("Published {}", count(d.pages, "page", "pages"));
    if d.attachments > 0 {
        s.push_str(&format!(" and {}", count(d.attachments, "file", "files")));
    }
    s.push('.');
    if d.left_out > 0 {
        s.push_str(&match d.left_out {
            1 => " 1 note is not marked for publishing and was left out.".to_string(),
            n => format!(" {n} notes are not marked for publishing and were left out."),
        });
    }
    if d.unsaved > 0 {
        s.push_str(&match d.unsaved {
            1 => " 1 note has unsaved changes: they are not on the website.".to_string(),
            n => format!(" {n} notes have unsaved changes: they are not on the website."),
        });
    }
    s
}

fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.publish.window.take() else {
        return;
    };
    let id = egui::Id::unique("publish_notes");
    let mut open = !crate::os_window::escaped(ctx, id);
    let running = app.publish.running.clone();
    let folders: Vec<String> = app.panels.folders.iter().map(|p| plain_path(p)).collect();
    if w.tops.0 != w.choice.folder {
        let folder = w.choice.folder.clone();
        let of = folder.clone();
        // (a drive that does not answer is asked again)
        w.tops = match crate::drives::ask(Path::new(folder.trim()), move || tops(&of)) {
            Some(names) => (folder, names),
            None => Default::default(),
        };
    }
    let mut browse = None;
    let (mut start, mut close, mut show) = (false, false, None);
    egui::Window::new(TITLE)
        .id(id)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.add_enabled_ui(running.is_none(), |ui| {
                form(ui, &mut w, &folders, &mut browse);
            });
            ui.separator();
            if let Some(p) = &running {
                let (done, all) = (
                    p.done.load(Ordering::Relaxed),
                    p.all.load(Ordering::Relaxed),
                );
                let text = match all {
                    0 => "Reading the notes...".to_string(),
                    all if done >= all => "Writing the website...".to_string(),
                    all => format!("{done} of {all} pages"),
                };
                let part = if all == 0 {
                    0.0
                } else {
                    done as f32 / all as f32
                };
                ui.add(egui::ProgressBar::new(part).text(text));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            match &w.outcome {
                Some(Ok(d)) => {
                    ui.label(said(d));
                    if !d.warnings.is_empty() {
                        ui.collapsing(count(d.warnings.len(), "problem", "problems"), |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(140.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for w in &d.warnings {
                                        ui.label(w);
                                    }
                                });
                        });
                    }
                }
                Some(Err(e)) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                None => {}
            }
            ui.horizontal(|ui| {
                if let Some(p) = &running {
                    if ui.button("Stop").clicked() {
                        p.stop.store(true, Ordering::Relaxed);
                    }
                    return;
                }
                let ready = !w.choice.folder.trim().is_empty()
                    && (crate::platform::IS_WEB || !w.choice.target.trim().is_empty());
                let name = if crate::platform::IS_WEB {
                    "Download"
                } else {
                    "Publish"
                };
                start = ui.add_enabled(ready, egui::Button::new(name)).clicked();
                if let (Some(Ok(d)), false) = (&w.outcome, crate::platform::IS_WEB) {
                    let index = d.target.join("index.html");
                    if ui.button("Open Website").clicked() {
                        show = Some((index, true));
                    } else if ui.button("Show in Folder").clicked() {
                        show = Some((index, false));
                    }
                }
                close = ui.button("Close").clicked();
            });
        });
    if let Some((path, open)) = show {
        let shown = if open {
            crate::platform::open_url(ctx, &path.display().to_string())
        } else {
            crate::platform::reveal_in_file_manager(&path)
        };
        if let Err(e) = shown {
            w.outcome = Some(Err(e.to_string()));
        }
    }
    if start {
        w.outcome = None;
        begin(app, ctx, &w.choice);
    }
    if !open || close {
        return;
    }
    app.publish.window = Some(w);
    if let Some(what) = browse {
        crate::platform::pick_folder_then(app, ctx, move |app, _, dir| {
            let Some(w) = &mut app.publish.window else {
                return;
            };
            let dir = plain_path(&dir);
            match what {
                Browse::Notes => *w = Window::new(&dir),
                Browse::Website => w.choice.target = dir,
            }
        });
    }
}

#[derive(Clone, Copy)]
enum Browse {
    Notes,
    Website,
}

fn form(ui: &mut egui::Ui, w: &mut Window, folders: &[String], browse: &mut Option<Browse>) {
    let wide = crate::narrow::field(ui.ctx(), 340.0);
    let field = |ui: &mut egui::Ui, name: &str, value: &mut String, hint: &str| {
        let label = ui.label(name);
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(wide),
        )
        .labelled_by(label.id)
    };
    egui::Grid::new("publish_grid")
        .num_columns(3)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            if crate::platform::IS_WEB || folders.len() > 1 {
                let label = ui.label("Notes folder:");
                let mut chosen = w.choice.folder.clone();
                crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt("publish_folder"))
                    .width(wide)
                    .selected_text(&chosen)
                    .show_ui(ui, |ui| {
                        for f in folders {
                            ui.selectable_value(&mut chosen, f.clone(), f);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if chosen != w.choice.folder {
                    *w = Window::new(&chosen);
                }
            } else {
                field(ui, "Notes folder:", &mut w.choice.folder, "");
            }
            if !crate::platform::IS_WEB
                && ui.button("...").on_hover_text("Choose the notes").clicked()
            {
                *browse = Some(Browse::Notes);
            }
            ui.end_row();
            if !crate::platform::IS_WEB {
                field(ui, "Website folder:", &mut w.choice.target, "");
                if ui
                    .button("...")
                    .on_hover_text("Choose where the website goes")
                    .clicked()
                {
                    *browse = Some(Browse::Website);
                }
                ui.end_row();
            }
            field(ui, "Title:", &mut w.choice.title, "Notes");
            ui.end_row();
            let label = ui.label("Front page:");
            let shown = match w.choice.home.as_str() {
                "" => "Automatic",
                home => home,
            };
            crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt("publish_home"))
                .width(wide)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut w.choice.home, String::new(), "Automatic")
                        .on_hover_text(
                            "The note named index, Home or README, or else a list of all notes",
                        );
                    for n in &w.tops.1 {
                        ui.selectable_value(&mut w.choice.home, n.clone(), n);
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();
        });
    ui.checkbox(
        &mut w.choice.marked_only,
        "Only notes with the property publish: true",
    );
    ui.weak(
        "Notes with publish: false are always left out. Pictures and other \
         files are included when a published note links to them.",
    );
}

/// The notes at the top of a folder.
fn tops(folder: &str) -> Vec<String> {
    let dir = Path::new(folder.trim());
    if folder.trim().is_empty() || nex_core::ssh::locate(dir).is_some() {
        return Vec::new();
    }
    let mut out: Vec<String> = nex_core::fs::list(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| !e.dir && !e.name.starts_with('.'))
        .map(|e| e.name)
        .filter(|n| site::Kind::of(n).is_some_and(site::Kind::is_note))
        .collect();
    out.sort_by(|a, b| crate::note_query::value::natural(a, b));
    out
}

/// The files of the notes folder; those of the website are none of them
/// when it is in there.
fn sources(folder: &Path, target: Option<&Path>) -> Vec<Source> {
    crate::file_finder::list_files(&[folder.to_path_buf()])
        .into_iter()
        .filter(|f| target.is_none_or(|t| !f.path.starts_with(t)))
        .map(|f| Source {
            #[cfg(not(target_arch = "wasm32"))]
            stat: std::fs::metadata(&f.path)
                .map(|m| crate::wiki::Stat::of(&m, crate::platform::utc_offset_secs()))
                .unwrap_or_default(),
            #[cfg(target_arch = "wasm32")]
            stat: Default::default(),
            path: f.path,
            rel: f.rel,
        })
        .collect()
}

fn options_of(c: &Choice) -> Options {
    Options {
        title: c.title.trim().to_string(),
        home: c.home.clone(),
        marked_only: c.marked_only,
    }
}

fn begin(app: &mut App, ctx: &egui::Context, choice: &Choice) {
    let folder = PathBuf::from(choice.folder.trim());
    if nex_core::ssh::locate(&folder).is_some() {
        let _ = app.publish.send.send(Err(
            "Notes on a server can't be published from here. Copy the folder to this computer first."
                .into(),
        ));
        return;
    }
    remember(choice);
    let unsaved = (0..app.tabs.len())
        .filter(|&i| crate::views::document_index(app, i) == i)
        .map(|i| &app.tabs[i].doc)
        .filter(|d| d.is_dirty())
        .filter_map(|d| d.path.as_ref())
        .filter(|p| Path::new(&plain_path(p)).starts_with(&folder))
        .count();
    let progress = Arc::new(Progress::default());
    app.publish.running = Some(progress.clone());
    let send = app.publish.send.clone();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (ctx, choice) = (ctx.clone(), choice.clone());
        let work = move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                on_disk(&folder, &choice, &progress, unsaved)
            }));
            let made = made.unwrap_or_else(|_| Err("The website could not be made.".into()));
            let _ = send.send(made);
            ctx.request_repaint();
        };
        // lists and quotes can lie deep in each other
        let spawned = std::thread::Builder::new()
            .name("publish".into())
            .stack_size(32 << 20)
            .spawn(work);
        if let Err(e) = spawned {
            let _ = app.publish.send.send(Err(e.to_string()));
        }
    }
    #[cfg(target_arch = "wasm32")]
    in_browser(ctx.clone(), folder, choice.clone(), progress, unsaved, send);
}

/// Makes the website of `folder` and writes it.
#[cfg(not(target_arch = "wasm32"))]
fn on_disk(
    folder: &Path,
    choice: &Choice,
    progress: &Progress,
    unsaved: usize,
) -> Result<Done, String> {
    if !folder.is_dir() {
        return Err(format!("There is no folder {}.", folder.display()));
    }
    let target = PathBuf::from(choice.target.trim());
    if !target.is_absolute() {
        return Err("Choose a folder for the website.".into());
    }
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if real(folder) == real(&target) {
        return Err(
            "The website needs a folder of its own: choose another one than that of the notes."
                .into(),
        );
    }
    // a website in the folder of the notes is none of the notes
    let inside = match real(&target).strip_prefix(real(folder)) {
        Ok(rel) => folder.join(rel),
        Err(_) => target.clone(),
    };
    let files = sources(folder, Some(&inside));
    let site = site::make(&Job {
        files: &files,
        read: &|p| std::fs::read(p).map_err(|e| e.to_string()),
        options: &options_of(choice),
        now: crate::platform::clock_secs(),
        progress: &|done, all| {
            progress.done.store(done, Ordering::Relaxed);
            progress.all.store(all, Ordering::Relaxed);
            !progress.stop.load(Ordering::Relaxed)
        },
    })?;
    write(&target, &site)?;
    Ok(done(target, site, unsaved))
}

fn done(target: PathBuf, site: Site, unsaved: usize) -> Done {
    Done {
        target,
        pages: site.pages,
        attachments: site.attachments,
        left_out: site.left_out,
        unsaved,
        warnings: site.warnings,
    }
}

/// The files of the website that is in `target`, by its own list. Names that
/// lead out of the folder are not taken.
#[cfg(not(target_arch = "wasm32"))]
fn listed(target: &Path) -> Vec<String> {
    use std::path::Component;
    let list = std::fs::read(target.join(LIST)).unwrap_or_default();
    let list: Vec<String> = serde_json::from_slice(&list).unwrap_or_default();
    let within = |f: &String| {
        !f.is_empty()
            && !f.contains(['\\', ':'])
            && Path::new(f)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
    };
    list.into_iter().filter(within).collect()
}

/// Writes the website into `target`: what changed since the last time, and
/// what is gone is removed. Nothing is written when that would replace a
/// file that is not of a website made here.
#[cfg(not(target_arch = "wasm32"))]
fn write(target: &Path, site: &Site) -> Result<(), String> {
    use std::collections::BTreeSet;
    let told = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let old: BTreeSet<String> = listed(target).into_iter().collect();
    let new: BTreeSet<String> = site.files.iter().map(|(f, _)| f.clone()).collect();
    let mut strange: Vec<&str> = new
        .iter()
        .map(String::as_str)
        .chain([LIST])
        .filter(|f| target.join(f).symlink_metadata().is_ok())
        .filter(|f| !old.contains(*f) && (*f != LIST || old.is_empty()))
        // (an empty file, such as .nojekyll, has nothing to lose)
        .filter(|f| std::fs::metadata(target.join(f)).map_or(true, |m| m.is_dir() || m.len() > 0))
        .collect();
    if !strange.is_empty() {
        let more = strange.len().saturating_sub(5);
        strange.truncate(5);
        let mut names = strange.join(", ");
        if more > 0 {
            names.push_str(&format!(" and {more} more"));
        }
        return Err(format!(
            "{} has files that are not from a website made here, and they would be replaced: {names}. \
             Choose an empty folder.",
            target.display()
        ));
    }
    let store_list = |files: &BTreeSet<String>| {
        let path = target.join(LIST);
        let text = serde_json::to_string(files).unwrap_or_default();
        nex_core::safe_write::write(&path, text).map_err(|e| told(&path, e))
    };
    let assets = target.join("assets");
    std::fs::create_dir_all(&assets).map_err(|e| told(&assets, e))?;
    // whatever happens on the way, the next time knows what is whose
    store_list(&old.union(&new).cloned().collect())?;
    for (name, content) in &site.files {
        let path = target.join(name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| told(dir, e))?;
        }
        match content {
            Content::Data(bytes) => {
                let len = std::fs::metadata(&path).map(|m| m.len()).ok();
                let same = len == Some(bytes.len() as u64)
                    && std::fs::read(&path).is_ok_and(|b| b == *bytes);
                if !same {
                    std::fs::write(&path, bytes).map_err(|e| told(&path, e))?;
                }
            }
            Content::File(from) => {
                let facts = |p: &Path| {
                    let m = std::fs::metadata(p).ok()?;
                    Some((m.len(), m.modified().ok()?))
                };
                let same = match (facts(from), facts(&path)) {
                    (Some((a, changed)), Some((b, copied))) => a == b && copied > changed,
                    _ => false,
                };
                if !same {
                    copy(from, &path)?;
                }
            }
        }
    }
    for gone in old.difference(&new) {
        let path = target.join(gone);
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(told(&path, e)),
            _ => {}
        }
        // and the folders that are empty now
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != target && d.starts_with(target)) {
            if std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
    store_list(&new)
}

/// Copies a file's content: a copy as old as the original, or one that
/// can't be written, would be in the way the next time.
#[cfg(not(target_arch = "wasm32"))]
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let mut source = std::fs::File::open(from).map_err(|e| format!("{}: {e}", from.display()))?;
    std::fs::File::create(to)
        .and_then(|mut f| std::io::copy(&mut source, &mut f))
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", to.display()))
}

/// The web app: the notes are read first, then the files they link to, and
/// the website is downloaded as an archive.
#[cfg(target_arch = "wasm32")]
fn in_browser(
    ctx: egui::Context,
    folder: PathBuf,
    choice: Choice,
    progress: Arc<Progress>,
    unsaved: usize,
    send: Sender<Result<Done, String>>,
) {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    type Bytes = Rc<RefCell<HashMap<PathBuf, Result<Vec<u8>, String>>>>;
    let read = |paths: Vec<PathBuf>, then: Box<dyn FnOnce(Bytes)>| {
        let bytes = Bytes::default();
        let into = bytes.clone();
        crate::platform::web_fs::for_each_file(
            paths,
            move |_, path, b| {
                let b = b.map_err(|e| e.to_string());
                into.borrow_mut().insert(path.to_path_buf(), b);
            },
            move |_| then(bytes),
        );
    };
    let files = sources(&folder, None);
    let notes = files
        .iter()
        .filter(|f| site::Kind::of(&f.rel).is_some())
        .map(|f| f.path.clone())
        .collect();
    read(
        notes,
        Box::new(move |notes| {
            let made = site::make(&Job {
                files: &files,
                read: &|p| {
                    let missing = || Err("the file can't be read".to_string());
                    notes.borrow().get(p).cloned().unwrap_or_else(missing)
                },
                options: &options_of(&choice),
                now: crate::platform::clock_secs(),
                progress: &|_, _| !progress.stop.load(Ordering::Relaxed),
            });
            let mut site = match made {
                Ok(site) => site,
                Err(e) => {
                    let _ = send.send(Err(e));
                    ctx.request_repaint();
                    return;
                }
            };
            let attached = site
                .files
                .iter()
                .filter_map(|(_, c)| match c {
                    Content::File(p) => Some(p.clone()),
                    Content::Data(_) => None,
                })
                .collect();
            read(
                attached,
                Box::new(move |attached| {
                    let mut zip = nex_convert::package::Builder::new();
                    let mut put = || {
                        for (name, content) in std::mem::take(&mut site.files) {
                            match content {
                                Content::Data(b) => zip.add(&name, &b)?,
                                Content::File(p) => match attached.borrow_mut().remove(&p) {
                                    Some(Ok(b)) => zip.store(&name, &b)?,
                                    Some(Err(e)) => {
                                        site.warnings.push(format!("{}: {e}", p.display()))
                                    }
                                    None => {}
                                },
                            }
                        }
                        Ok::<(), String>(())
                    };
                    let outcome = put().and_then(|()| zip.finish()).map(|bytes| {
                        let title = options_of(&choice).title;
                        let name = format!("{}-website.zip", site::slug(&title));
                        crate::platform::download(&name, &bytes);
                        done(PathBuf::from(name), site, unsaved)
                    });
                    let _ = send.send(outcome);
                    ctx.request_repaint();
                }),
            );
        }),
    );
}
