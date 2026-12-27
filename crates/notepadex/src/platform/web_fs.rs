//! The web app's folders and files: opens them, carries out what
//! [`nex_core::fs`] queued, and goes on with what waited for it.
//!
//! In Chromium browsers folders and files are written in place and come
//! back on the next visit (once the user allows it again); elsewhere a
//! folder can be read only, and saving hands over a download.

use crate::app::App;
use nex_core::fs;
use nex_core::fs::mem::{Mount, Op};
use nex_core::{FileContent, SaveMark};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/platform/web_fs.js")]
extern "C" {
    #[wasm_bindgen(js_name = fsSupport)]
    fn fs_support() -> u32;
    #[wasm_bindgen(js_name = fsInit)]
    fn fs_init(picked: &JsValue, answer: &JsValue, place: &str, taken: &str, places: &str);
    #[wasm_bindgen(js_name = fsRemember)]
    fn fs_remember(open: &str, keep: &str);
    #[wasm_bindgen(js_name = fsPickFolder)]
    fn fs_pick_folder();
    #[wasm_bindgen(js_name = fsPickFiles)]
    fn fs_pick_files();
    #[wasm_bindgen(js_name = fsPickSave)]
    fn fs_pick_save(name: &str, near: &str);
    #[wasm_bindgen(js_name = fsSaveCopy)]
    fn fs_save_copy(name: &str, bytes: Vec<u8>, done: &JsValue);
    #[wasm_bindgen(js_name = fsTakeDrop)]
    pub fn take_drop() -> bool;
    #[wasm_bindgen(js_name = fsBind)]
    fn fs_bind(id: u32, path: &str);
    #[wasm_bindgen(js_name = fsDrop)]
    fn fs_drop(id: u32);
    #[wasm_bindgen(js_name = fsUnlock)]
    fn fs_unlock(path: &str);
    #[wasm_bindgen(js_name = fsRun)]
    fn fs_run(op: u32, kind: &str, path: &str, to: &str, bytes: Option<Vec<u8>>);
}

/// Where earlier versions kept the sizes and times of the open files, which
/// are in the session now.
const STAMPS: &str = "notepadex:file-stamps";

/// Something the page tells.
enum Event {
    /// What the user opened: kind, path (if it has one already), name, id,
    /// access allowed, open last time.
    Picked(String, PathBuf, String, u32, bool, bool),
    /// The end of an operation: how it went (2 not saved, as another
    /// program changed the file, 1 done, 0 not found, -1 failed, -2 no
    /// access any more), text, size, time, bytes.
    Answer(u32, i32, String, f64, f64, Option<Vec<u8>>),
    /// Save a Copy As failed.
    CopyFailed(String),
}

type OnFolder = Box<dyn FnOnce(&mut App, &egui::Context, PathBuf)>;
type Then = Box<dyn FnOnce(&mut App)>;
type OnFile = Box<dyn FnMut(&mut App, &Path, std::io::Result<Vec<u8>>)>;

/// Files read one after the other, a few at a time.
struct Batch {
    paths: VecDeque<PathBuf>,
    /// The rest is left once this is false.
    go_on: Box<dyn Fn() -> bool>,
    each: OnFile,
    done: Then,
}

/// How many files of a batch are asked for ahead.
const AHEAD: usize = 32;
/// The bytes a batch works through in a frame: the page stays responsive.
const PER_FRAME: usize = 4 * 1024 * 1024;

/// A document on its way to its file. It counts as modified until the file
/// is written.
struct Save {
    content: FileContent,
    mark: SaveMark,
    path: PathBuf,
    /// Save As: the document's file from now on.
    becomes: bool,
    /// The tab that had this file until now.
    replaces: Option<u64>,
}

#[derive(Default)]
struct State {
    /// The saves among them.
    saves: HashMap<u32, Save>,
    /// The operations under way (a write without its bytes).
    running: HashMap<u32, Op>,
    next: u32,
    /// What the folder being picked is for.
    folder_for: Option<OnFolder>,
    /// The tab Save As was chosen for.
    saving: Option<u64>,
    /// Closed once it is saved.
    close_after: Option<u64>,
    /// What waits for a file to be read.
    waiting: Vec<(PathBuf, Then)>,
    batches: Vec<Batch>,
    /// The folders and files of the last visit have arrived.
    restored: bool,
    /// What [`fs_remember`] was last told.
    remembered: (String, String),
    /// The stamps of an earlier version.
    old_stamps: HashMap<PathBuf, (u64, u64)>,
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static STATE: RefCell<State> = RefCell::new(State::default());
    static SUPPORT: Cell<Option<u32>> = const { Cell::new(None) };
}

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn support() -> u32 {
    SUPPORT.with(|s| match s.get() {
        Some(n) => n,
        None => {
            let n = fs_support();
            s.set(Some(n));
            n
        }
    })
}

/// Folders can be opened (if only to read them).
pub fn has_folders() -> bool {
    support() > 0
}

/// Files are written in place.
pub fn in_place() -> bool {
    support() == 1
}

pub fn start(ctx: &egui::Context) {
    let repaint = ctx.clone();
    let picked = Closure::<dyn FnMut(String, String, String, u32, bool, bool)>::new(
        move |kind, path: String, name, id, ready, open| {
            let e = Event::Picked(kind, PathBuf::from(path), name, id, ready, open);
            EVENTS.with(|v| v.borrow_mut().push(e));
            repaint.request_repaint();
        },
    );
    let repaint = ctx.clone();
    let answer = Closure::<dyn FnMut(u32, i32, String, f64, f64, JsValue)>::new(
        move |op, how, text, size, modified, bytes: JsValue| {
            let bytes = bytes
                .dyn_into::<js_sys::Uint8Array>()
                .ok()
                .map(|a| a.to_vec());
            let e = Event::Answer(op, how, text, size, modified, bytes);
            EVENTS.with(|v| v.borrow_mut().push(e));
            repaint.request_repaint();
        },
    );
    let old = super::storage_get(STAMPS).unwrap_or_default();
    state(|s| {
        s.old_stamps = old
            .lines()
            .filter_map(|l| {
                let mut p = l.splitn(3, ' ');
                let (time, len) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
                Some((PathBuf::from(p.next()?), (time, len)))
            })
            .collect();
    });
    super::storage_remove(STAMPS);
    let repaint = ctx.clone();
    fs::set_waker(move || repaint.request_repaint());
    let (taken, places) = super::web_store::places();
    fs_init(
        &picked.into_js_value(),
        &answer.into_js_value(),
        &super::web_store::place(),
        &taken.join("\0"),
        &places.join("\0"),
    );
}

// ----- opening -----------------------------------------------------------------

/// Asks for a folder; `then` gets it once it was chosen.
pub fn pick_folder(
    app: &mut App,
    ctx: &egui::Context,
    then: impl FnOnce(&mut App, &egui::Context, PathBuf) + 'static,
) {
    if !has_folders() {
        app.notify(ctx, "This browser cannot open folders");
        return;
    }
    state(|s| s.folder_for = Some(Box::new(then)));
    fs_pick_folder();
}

pub fn pick_files() {
    fs_pick_files();
}

/// Asks the user again for access to the folder or file `path` is in.
pub fn unlock(path: &Path) {
    let mount = fs::with(|f| f.mount_of(path).map(|m| m.path.clone()));
    if let Some(m) = mount {
        fs_unlock(&m.display().to_string());
    }
}

/// Whether the folder or file `path` is in waits for the user's leave.
pub fn locked(path: &Path) -> bool {
    fs::with(|f| f.mount_of(path).is_some_and(|m| !m.ready))
}

/// Runs `then` once `path` can be read at once. False (and `then` is not
/// kept) when that is so already, or it is not a file of ours.
pub fn wait_for(path: &Path, then: impl FnOnce(&mut App) + 'static) -> bool {
    if !fs::covers(path) {
        return false;
    }
    if locked(path) {
        unlock(path);
    } else if !fs::read(path).is_err_and(|e| fs::is_pending(&e)) {
        return false;
    }
    state(|s| s.waiting.push((path.to_path_buf(), Box::new(then))));
    true
}

/// Whether `path` is being read to be opened.
pub fn is_waiting(path: &Path) -> bool {
    state(|s| s.waiting.iter().any(|(p, _)| p == path))
}

/// Runs `then` after what waits for `path` already.
pub fn after(path: &Path, then: impl FnOnce(&mut App) + 'static) {
    state(|s| s.waiting.push((path.to_path_buf(), Box::new(then))));
}

/// Runs `then` once `dir` and what is under it is listed.
pub fn when_listed(dir: &Path, then: impl FnOnce(&mut App) + 'static) {
    if locked(dir) {
        unlock(dir);
    }
    state(|s| s.waiting.push((dir.to_path_buf(), Box::new(then))));
    if let Some(ctx) = super::REPAINT.with(|c| c.borrow().clone()) {
        ctx.request_repaint();
    }
}

/// Reads the files at `paths`, a few at a time: `each` gets their content
/// in no order, then `done` runs.
pub fn for_each_file(
    paths: Vec<PathBuf>,
    each: impl FnMut(&mut App, &Path, std::io::Result<Vec<u8>>) + 'static,
    done: impl FnOnce(&mut App) + 'static,
) {
    for_each_file_while(paths, || true, each, done);
}

/// [`for_each_file`] for as long as `go_on` says: then the files left are
/// not read, and `done` does not run.
pub fn for_each_file_while(
    paths: Vec<PathBuf>,
    go_on: impl Fn() -> bool + 'static,
    each: impl FnMut(&mut App, &Path, std::io::Result<Vec<u8>>) + 'static,
    done: impl FnOnce(&mut App) + 'static,
) {
    let batch = Batch {
        paths: paths.into(),
        go_on: Box::new(go_on),
        each: Box::new(each),
        done: Box::new(done),
    };
    state(|s| s.batches.push(batch));
    if let Some(ctx) = super::REPAINT.with(|c| c.borrow().clone()) {
        ctx.request_repaint();
    }
}

/// Runs `then` with the files at `paths` read, for work that goes through
/// them all at once. Those that are not files of ours are left out.
pub fn with_files(app: &mut App, paths: Vec<PathBuf>, then: impl FnOnce(&mut App) + 'static) {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| fs::covers(p)).collect();
    if paths.is_empty() {
        then(app);
        return;
    }
    let held = paths.clone();
    for_each_file(
        paths,
        |_, path, _| fs::with(|f| f.hold(path, true)),
        move |app| {
            then(app);
            fs::with(|f| held.iter().for_each(|p| f.hold(p, false)));
        },
    );
}

fn run_batches(app: &mut App, ctx: &egui::Context) {
    for mut b in state(|s| std::mem::take(&mut s.batches)) {
        let mut later = VecDeque::new();
        let mut bytes = 0;
        while later.len() < AHEAD && bytes < PER_FRAME && (b.go_on)() {
            let Some(path) = b.paths.pop_front() else {
                break;
            };
            match fs::read(&path) {
                Err(e) if fs::is_pending(&e) => later.push_back(path),
                result => {
                    bytes += result.as_ref().map_or(0, Vec::len);
                    (b.each)(app, &path, result);
                }
            }
        }
        if !(b.go_on)() {
            continue;
        }
        if bytes >= PER_FRAME {
            ctx.request_repaint();
        }
        later.append(&mut b.paths);
        b.paths = later;
        if b.paths.is_empty() {
            (b.done)(app);
        } else {
            state(|s| s.batches.push(b));
        }
    }
}

/// A path for what the browser only names: `/name` for a folder, `name`
/// for a file, or with a number when that is taken.
fn free_path(app: &App, name: &str, folder: bool) -> PathBuf {
    (1..)
        .map(|n| match (folder, n) {
            (true, 1) => PathBuf::from(format!("/{name}")),
            (true, n) => PathBuf::from(format!("/{name} ({n})")),
            (false, 1) => PathBuf::from(name),
            (false, n) => PathBuf::from(format!("({n})/{name}")),
        })
        .find(|p| {
            // (/NotepadEX holds the notes kept in the browser)
            !fs::covers(p)
                && !crate::notes::stored_in_browser(p)
                && !app.tabs.iter().any(|t| {
                    t.doc
                        .path
                        .as_ref()
                        .is_some_and(|d| d == p || (folder && d.starts_with(p)))
                })
        })
        .unwrap_or_default()
}

fn mount(path: &Path, folder: bool, writable: bool, ready: bool) {
    fs::with(|f| {
        f.mount(Mount {
            path: path.to_path_buf(),
            folder,
            writable,
            ready,
        })
    });
}

/// Takes in what the user chose; returns its path.
fn bind(app: &App, path: PathBuf, name: &str, id: u32, folder: bool) -> PathBuf {
    if !path.as_os_str().is_empty() {
        fs_drop(id);
        // picked again: that is leave to use it
        if let Some(m) = fs::with(|f| f.mounts().iter().find(|m| m.path == path).cloned()) {
            if !m.ready {
                mount(&path, m.folder, m.writable, true);
            }
        }
        return path;
    }
    let path = free_path(app, name, folder);
    fs_bind(id, &path.display().to_string());
    mount(&path, folder, in_place(), true);
    path
}

fn picked(app: &mut App, ctx: &egui::Context, e: Event) {
    let Event::Picked(kind, path, name, id, ready, open) = e else {
        return;
    };
    match kind.as_str() {
        "stored" => {
            let folder = name == "folder";
            mount(&path, folder, true, ready);
            if folder {
                crate::file_finder::remember(app, &path);
                if open && !app.panels.folders.contains(&path) {
                    app.panels.folders.push(path.clone());
                }
            }
            if ready {
                reconnect(app, &path);
            }
        }
        "restored" => state(|s| s.restored = true),
        "folder" => {
            let was_locked = locked(&path);
            let path = bind(app, path, &name, id, true);
            if was_locked {
                reconnect(app, &path);
            }
            match state(|s| s.folder_for.take()) {
                Some(then) => then(app, ctx, path),
                None => crate::file_finder::add_folder(app, path),
            }
            if !in_place() {
                app.notify(
                    ctx,
                    "This browser can only read folders: saving a file downloads it",
                );
            }
        }
        "file" => {
            let was_locked = locked(&path);
            let path = bind(app, path, &name, id, false);
            if was_locked {
                reconnect(app, &path);
            }
            app.open_path(&path);
        }
        "save" => {
            let path = bind(app, path, &name, id, false);
            let tab = state(|s| s.saving.take());
            if let Some(i) = app.tabs.iter().position(|t| Some(t.id) == tab) {
                // another tab with the file just replaced: it is this one now
                let other = app
                    .tabs
                    .iter()
                    .find(|t| Some(t.id) != tab && t.doc.path.as_ref() == Some(&path))
                    .map(|t| t.id);
                if write_tab(app, i, &path, true, other) {
                    saved(app, tab);
                }
            }
        }
        "nothing" => {
            state(|s| {
                s.folder_for = None;
                s.saving = None;
                s.close_after = None;
            });
            if !name.is_empty() {
                app.dialogs.message("Open", name);
            }
        }
        "access" => {
            if ready {
                let m = fs::with(|f| f.mounts().iter().find(|m| m.path == path).cloned());
                if let Some(m) = m {
                    mount(&path, m.folder, m.writable, true);
                }
                reconnect(app, &path);
            } else {
                state(|s| {
                    s.waiting.retain(|(p, _)| !p.starts_with(&path));
                    s.close_after = None;
                });
                app.notify(
                    ctx,
                    format!("The browser has no access to \"{}\"", path.display()),
                );
            }
        }
        _ => {}
    }
}

/// `root` can be used again: its documents, brought back from the
/// browser's storage, are compared with their files.
fn reconnect(app: &mut App, root: &Path) {
    for i in 0..app.tabs.len() {
        let tab = &app.tabs[i];
        let Some(path) = tab.doc.path.clone().filter(|p| p.starts_with(root)) else {
            continue;
        };
        if tab.split.shadow {
            continue;
        }
        let id = tab.id;
        let then = move |app: &mut App| compare_with_file(app, id);
        // before what waits for the same file (a save)
        state(|s| s.waiting.insert(0, (path, Box::new(then))));
    }
}

/// A document of the last visit and its file: without unsaved changes it
/// takes over what the file holds now; with some, a file that changed since
/// is asked about (crate::file_watch).
fn compare_with_file(app: &mut App, id: u64) {
    let Some(i) = app.tabs.iter().position(|t| t.id == id) else {
        return;
    };
    let Some(path) = app.tabs[i].doc.path.clone() else {
        return;
    };
    let Ok(bytes) = fs::read(&path) else {
        return;
    };
    // a notebook's document is only its cells
    crate::repl::restored(&mut app.tabs[i].doc);
    let part = crate::csv_view::excel::part(&app.tabs[i].doc);
    crate::csv_view::excel::restored(&mut app.tabs[i].doc, part.as_deref());
    if !app.tabs[i].doc.is_dirty() {
        if app.tabs[i].doc.file_bytes().ok() != Some(bytes) {
            crate::file_watch::reload(app, i, false);
        }
        app.watch.synced(id, path);
        return;
    }
    let old = state(|s| s.old_stamps.get(&path).copied());
    match old.filter(|_| app.watch.held(id, &path).is_none()) {
        Some((time, len)) => app.watch.known_as(id, path, stamp(len as f64, time as f64)),
        None => app.watch.recall(id),
    }
}

// ----- saving ------------------------------------------------------------------

/// The time (ms since 1970) and size of a file, as [`crate::file_watch`] has
/// them.
fn stamp(size: f64, modified: f64) -> (SystemTime, u64) {
    let time = SystemTime::UNIX_EPOCH + Duration::from_millis(modified.max(0.0) as u64);
    (time, size as u64)
}

/// Begins to write tab `index` to `path`, a file of the browser's: false when
/// that cannot be. [`answered`] hears how it went. `becomes`: it is the
/// document's file from now on, in place of tab `replaces`. Its own file is
/// not written over when another program changed it: the user is asked first
/// ([`crate::overwrite`]).
fn write_tab(
    app: &mut App,
    index: usize,
    path: &Path,
    becomes: bool,
    replaces: Option<u64>,
) -> bool {
    crate::editorconfig::before_save(app, index, path);
    let taken = crate::csv_view::excel::saved_to(app, index, path, |doc| doc.begin_save());
    // the page does what was queued before, and then this one write
    send_ops();
    let written = taken.and_then(|(content, mark)| {
        fs::write(path, &content.to_bytes()?)?;
        Ok((content, mark))
    });
    let (content, mark) = match written {
        Ok(taken) => taken,
        Err(e) => {
            if !crate::lossy_save::ask_again(app, index, &e) {
                let name = app.tabs[index].full_name();
                app.dialogs
                    .message("Save failed", format!("Cannot save file \"{name}\".\n{e}"));
            }
            return false;
        }
    };
    let tab = app.tabs[index].id;
    let mut over = mark.lineage().to_string();
    if let Some(held) = app.watch.held(tab, path).filter(|_| !becomes) {
        // (a file that was not there: nothing is like it)
        let (size, ms) = held.map_or((-1, 0), |(time, size)| {
            let since = time.duration_since(SystemTime::UNIX_EPOCH);
            (size as i64, since.map_or(0, |d| d.as_millis()))
        });
        over += &format!(" {size} {ms}");
    }
    send_ops_as(Some((
        Save {
            content,
            mark,
            path: path.to_path_buf(),
            becomes,
            replaces,
        },
        over,
    )));
    true
}

/// Whether the document of this [`nex_core::Document::lineage`] is being
/// written.
pub fn is_saving(lineage: u64) -> bool {
    state(|s| s.saves.values().any(|j| j.mark.lineage() == lineage))
}

/// The tab of the document of `save`. One that was closed meanwhile comes
/// back, as its text is in no file.
fn tab_again(app: &mut App, save: &Save) -> usize {
    let is_it = |t: &crate::app::Tab| t.doc.lineage() == save.mark.lineage();
    app.tabs.iter().position(is_it).unwrap_or_else(|| {
        app.push_tab(save.content.to_document(&save.path), String::new());
        app.tabs.len() - 1
    })
}

/// `save` is in its file, which has the stamp `now`.
fn finish(app: &mut App, save: Save, now: (SystemTime, u64)) {
    let is_it = |t: &crate::app::Tab| t.doc.lineage() == save.mark.lineage();
    let Some(i) = app.tabs.iter().position(is_it) else {
        return;
    };
    let tab = &mut app.tabs[i];
    if save.becomes {
        tab.doc.path = Some(save.path.clone());
    }
    tab.doc.finish_save(&save.mark);
    let id = tab.id;
    crate::csv_view::excel::became(app, i);
    app.watch.wrote(id, save.path, Some(now));
    app.after_save(i);
    crate::power_mode::saved(app, i);
    if let Some(other) = save.replaces.filter(|other| *other != id) {
        app.remove_tab(other);
    }
}

/// The file of `save` is not as its document knows it: it has the stamp `now`
/// and, unless it is large, the content `there`. Nothing was written.
fn changed(app: &mut App, save: Save, now: (SystemTime, u64), there: Option<Vec<u8>>) {
    if there.is_some() && save.content.to_bytes().ok() == there {
        // the same change was made here
        finish(app, save, now);
        return;
    }
    let i = tab_again(app, &save);
    let tab = &app.tabs[i];
    let is_same = app.watch.is_based(tab.id)
        && there
            .as_ref()
            .is_some_and(|b| crate::overwrite::has_saved_text(&tab.doc, b));
    if is_same {
        // only touched: nobody's change is lost
        app.watch.hold(tab.id, save.path.clone(), Some(now), true);
        if !write_tab(app, i, &save.path, false, None) {
            app.stop_closing();
        }
        return;
    }
    crate::overwrite::ask(app, i, save.path, false, Some(now), there, false);
}

/// Saves tab `index` in place, or asks where. None when that is not for
/// this browser, or for this document: it is downloaded.
pub fn save_tab(app: &mut App, index: usize, ask: bool) -> Option<bool> {
    let id = app.tabs[index].id;
    let path = app.tabs[index].doc.path.clone();
    let here = path.clone().filter(|p| !ask && fs::covers(p));
    if let Some(path) = here {
        if locked(&path) {
            // asks for access, then saves
            wait_for(&path, move |app| {
                if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                    if app.save_tab(i, false) {
                        saved(app, Some(id));
                    }
                }
            });
            return Some(false);
        }
        if fs::writable(&path) {
            return Some(write_tab(app, index, &path, false, None));
        }
        // read only: a download, and the folder shows what was saved
        crate::editorconfig::before_save(app, index, &path);
        if let Ok(bytes) = app.tabs[index].doc.file_bytes() {
            fs::with(|f| f.keep(&path, &bytes));
        }
        return None;
    }
    if !in_place() {
        return None;
    }
    let tab = &app.tabs[index];
    let name = if path.is_none() && !tab.name().contains('.') {
        format!("{}.txt", tab.name())
    } else {
        tab.name()
    };
    let near = path.map(|p| p.display().to_string()).unwrap_or_default();
    state(|s| s.saving = Some(id));
    fs_pick_save(&name, &near);
    Some(false)
}

/// Tab `id` was to be closed, and is being saved first.
pub fn close_once_saved(id: u64) {
    let later = state(|s| s.saving == Some(id));
    let locked = STATE.with(|s| !s.borrow().waiting.is_empty());
    if later || locked {
        state(|s| s.close_after = Some(id));
    }
}

fn saved(app: &mut App, tab: Option<u64>) {
    let close = state(|s| s.close_after.take());
    if let Some(id) = close.filter(|id| Some(*id) == tab) {
        app.request_close([id]);
    }
}

pub fn save_copy(name: &str, bytes: Vec<u8>) {
    let done = Closure::once_into_js(move |error: String| {
        if !error.is_empty() {
            EVENTS.with(|v| v.borrow_mut().push(Event::CopyFailed(error)));
        }
    });
    fs_save_copy(name, bytes, &done);
}

/// Whether leaving the page now would lose a write.
pub fn writing() -> bool {
    fs::with(|f| f.writing())
}

// ----- once a frame ------------------------------------------------------------

fn answered(app: &mut App, ctx: &egui::Context, e: Event) {
    let Event::Answer(id, how, text, size, modified, bytes) = e else {
        return;
    };
    let Some(op) = state(|s| s.running.remove(&id)) else {
        return;
    };
    let save = state(|s| s.saves.remove(&id));
    if let (2, Op::Write(path, _)) = (how, &op) {
        fs::with(|f| {
            f.failed(&op, false, "");
            match &bytes {
                Some(b) => f.took_body(path, b.clone(), modified),
                None => f.took_stat(path, size as u64, modified),
            }
        });
        if let Some(save) = save {
            changed(app, save, stamp(size, modified), bytes);
        }
        ctx.request_repaint();
        return;
    }
    if how == 1 {
        match &op {
            Op::List(dir, version) => {
                let names = text
                    .split('\0')
                    .filter(|n| n.len() > 1)
                    .map(|n| (n[1..].to_string(), n.starts_with('d')))
                    .collect();
                fs::with(|f| f.listed(dir, *version, names));
            }
            Op::Read(path) => {
                fs::with(|f| f.took_body(path, bytes.unwrap_or_default(), modified));
                if path
                    .file_name()
                    .is_some_and(|n| n == nex_core::editorconfig::FILE_NAME)
                {
                    app.editorconfig.clear();
                }
            }
            Op::Stat(path) => fs::with(|f| f.took_stat(path, size as u64, modified)),
            Op::Write(path, _) | Op::Create(path) => {
                fs::with(|f| f.written(path, size as u64, modified));
                if let Some(save) = save {
                    finish(app, save, stamp(size, modified));
                    ctx.request_repaint();
                    return;
                }
                // what is on disk now is our own writing
                let ids: Vec<u64> = app
                    .tabs
                    .iter()
                    .filter(|t| t.doc.path.as_ref() == Some(path))
                    .map(|t| t.id)
                    .collect();
                for id in ids {
                    app.watch.synced(id, path.clone());
                }
            }
            _ => {}
        }
        return;
    }
    fs::with(|f| f.failed(&op, how == 0, &text));
    // the browser took its leave back
    if how == -2 {
        let path = match &op {
            Op::List(p, _) | Op::Read(p) | Op::Stat(p) | Op::Write(p, _) | Op::Create(p) => p,
            Op::MakeDir(p) | Op::Remove(p) | Op::Rename(p, _) | Op::Copy(p, _) => p,
        };
        if let Some(m) = fs::with(|f| f.mount_of(path).cloned()) {
            mount(&m.path, m.folder, m.writable, false);
        }
    }
    let (what, path) = match &op {
        Op::Write(p, _) => {
            // nothing closes with text that is in no file
            if let Some(save) = &save {
                app.stop_closing();
                tab_again(app, save);
            }
            // the document is not saved after all
            for t in &mut app.tabs {
                if t.doc.path.as_ref() == Some(p) {
                    t.doc.mark_dirty();
                }
            }
            ("save", p)
        }
        Op::Create(p) => {
            // the tab opened for it shows what is there
            if let Some(i) = app.tabs.iter().position(|t| t.doc.path.as_ref() == Some(p)) {
                let id = app.tabs[i].id;
                state(|s| {
                    s.waiting
                        .push((p.clone(), Box::new(move |app| compare_with_file(app, id))))
                });
            }
            ("create", p)
        }
        Op::MakeDir(p) => ("create", p),
        Op::Remove(p) => ("delete", p),
        Op::Rename(p, to) => {
            crate::folder_ops::moved(app, to, p);
            ("move", p)
        }
        Op::Copy(p, _) => ("copy", p),
        _ => return,
    };
    app.dialogs.message(
        "NotepadEX",
        format!("Cannot {what} \"{}\".\n{text}", path.display()),
    );
    ctx.request_repaint();
}

/// Hands the page what was queued.
fn send_ops() {
    send_ops_as(None);
}

/// The same; the write among it is this save, which may write over the file
/// as the text says (`write` in `web_fs.js`).
fn send_ops_as(mut save: Option<(Save, String)>) {
    for op in fs::with(|f| f.take_ops()) {
        let id = state(|s| {
            s.next = s.next.wrapping_add(1);
            s.next
        });
        let text = |p: &Path| p.display().to_string();
        let (kind, path, to, bytes, op) = match op {
            Op::Write(p, b) => {
                let (save, over) = save.take().unzip();
                if let Some(save) = save {
                    state(|s| s.saves.insert(id, save));
                }
                let op = Op::Write(p.clone(), Vec::new());
                ("write", text(&p), over.unwrap_or_default(), Some(b), op)
            }
            Op::Rename(a, b) => ("rename", text(&a), text(&b), None, Op::Rename(a, b)),
            Op::Copy(a, b) => ("copy", text(&a), text(&b), None, Op::Copy(a, b)),
            Op::List(p, v) => ("list", text(&p), String::new(), None, Op::List(p, v)),
            Op::Read(p) => ("read", text(&p), String::new(), None, Op::Read(p)),
            Op::Stat(p) => ("stat", text(&p), String::new(), None, Op::Stat(p)),
            Op::Create(p) => ("create", text(&p), String::new(), None, Op::Create(p)),
            Op::MakeDir(p) => ("mkdir", text(&p), String::new(), None, Op::MakeDir(p)),
            Op::Remove(p) => ("remove", text(&p), String::new(), None, Op::Remove(p)),
        };
        state(|s| s.running.insert(id, op));
        fs_run(id, kind, &path, &to, bytes);
    }
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    fs::with(|f| f.tick(now));
    for e in EVENTS.with(|v| std::mem::take(&mut *v.borrow_mut())) {
        match e {
            Event::Picked(..) => picked(app, ctx, e),
            Event::Answer(..) => answered(app, ctx, e),
            Event::CopyFailed(e) => app.dialogs.message("Save failed", e),
        }
    }
    // what waited for files, in order
    let waiting = state(|s| std::mem::take(&mut s.waiting));
    let mut held: HashSet<PathBuf> = HashSet::new();
    for (path, then) in waiting {
        let pending = held.contains(&path)
            || locked(&path)
            // (a folder: until all of it is known)
            || (fs::scanning() && fs::is_dir(&path))
            || fs::read(&path).is_err_and(|e| fs::is_pending(&e));
        if pending {
            held.insert(path.clone());
            state(|s| s.waiting.push((path, then)));
        } else {
            then(app);
        }
    }
    run_batches(app, ctx);
    remember(app);
    send_ops();
}

/// Keeps the open folders, the recent ones and the open files for the next
/// visit.
fn remember(app: &mut App) {
    if !state(|s| s.restored) {
        return;
    }
    let text = |p: &Path| p.display().to_string();
    let open: Vec<String> = app.panels.folders.iter().map(|p| text(p)).collect();
    let files: Vec<PathBuf> = app
        .tabs
        .iter()
        .filter_map(|t| t.doc.path.clone())
        .filter(|p| fs::covers(p))
        .collect();
    // (the folders of open files too)
    let mounts: Vec<String> = files
        .iter()
        .filter_map(|p| fs::with(|f| f.mount_of(p).map(|m| text(&m.path))))
        .chain(app.file_prefs.folders.iter().map(|p| text(p)))
        // the daily notes' folder
        .chain([crate::notes::Settings::load().folder])
        .collect();
    let new = (open.join("\0"), mounts.join("\0"));
    if state(|s| s.remembered != new) {
        fs_remember(&new.0, &new.1);
        state(|s| s.remembered = new);
    }
}
