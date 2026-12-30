//! Preferences > MISC. > File Status Auto-Detection: notices when another
//! program changes or deletes the file of an open document, and reloads it
//! or asks, as Notepad++ does.
//!
//! * "Enable for current file(s)" looks at the active document only, so a
//!   document in the background is looked at when it comes to the front.
//! * "Enable for all opened files" looks at every document.
//! * "Update silently" reloads a document without unsaved changes without
//!   asking; "Scroll to the last line after update" shows its end.

use crate::app::{file_stamp, App};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

/// Seconds between two looks at the files.
const EVERY: f64 = 1.0;

pub type Stamp = Option<(SystemTime, u64)>;

/// The file a document's text goes with. Unlike what is known of the file,
/// this stays as it is when the file changes: the text still goes with the
/// one before.
struct Held {
    path: PathBuf,
    stamp: Stamp,
    /// [`nex_core::Document::saved_text`] is what was in the file.
    based: bool,
}

#[derive(Default)]
pub struct Watch {
    /// Per tab: the file and its stamp when last read or written. A stamp
    /// of None is a file that did not exist.
    known: HashMap<u64, (PathBuf, Stamp)>,
    /// Per tab: what a save may write over without a question.
    held: HashMap<u64, Held>,
    /// Tabs whose stamp is that of the last session: their files were not
    /// looked at yet.
    restored: HashSet<u64>,
    next: f64,
    /// The looks at the file in front and at those of the other tabs, each
    /// on a thread of its own: a drive that does not answer holds up neither
    /// the window nor the other look.
    #[cfg(not(target_arch = "wasm32"))]
    looking: [Option<std::sync::mpsc::Receiver<Vec<Seen>>>; 2],
    /// The question on screen.
    asking: Option<Ask>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ask {
    /// Modified by another program: reload?
    Reload(u64),
    /// File > Reload from Disk: lose the changes?
    Discard(u64),
    /// Deleted: keep it in the editor?
    Keep(u64),
}

impl Ask {
    fn tab(self) -> u64 {
        match self {
            Ask::Reload(id) | Ask::Discard(id) | Ask::Keep(id) => id,
        }
    }
}

/// A file as another thread saw it: tab, file, what was known of it when
/// the thread was asked, and what it found.
#[cfg(not(target_arch = "wasm32"))]
type Seen = (u64, PathBuf, Option<Stamp>, Stamp);

/// The File Status Auto-Detection choice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detection {
    pub all_files: bool,
    pub silent: bool,
    pub go_to_end: bool,
}

/// None when detection is disabled.
pub fn detection(app: &App) -> Option<Detection> {
    let p = app.dialogs.preference_page("MISC.");
    match crate::prefs::choice(p, "IDC_COMBO_FILEUPDATECHOICE") {
        2 => None,
        choice => Some(Detection {
            all_files: choice == 1,
            silent: p.checked("IDC_CHECK_UPDATESILENTLY"),
            go_to_end: p.checked("IDC_CHECK_UPDATEGOTOEOF"),
        }),
    }
}

impl Watch {
    /// The document of `tab` was just written to or read from `path`.
    pub fn synced(&mut self, tab: u64, path: PathBuf) {
        let file = path.clone();
        let stamp = crate::drives::ask(&path, move || file_stamp(&file));
        self.restored.remove(&tab);
        crate::drives::forget(&path);
        match stamp {
            Some(stamp) => self.hold(tab, path, stamp, true),
            // the next look finds out
            None => {
                self.known.remove(&tab);
                self.held.remove(&tab);
            }
        }
    }

    /// The document of `tab` goes with `path` as it was with `stamp`.
    /// `based`: that is what [`nex_core::Document::saved_text`] gives.
    pub fn hold(&mut self, tab: u64, path: PathBuf, stamp: Stamp, based: bool) {
        self.known.insert(tab, (path.clone(), stamp));
        self.held.insert(tab, Held { path, stamp, based });
    }

    /// The file of `tab` has another name now.
    pub fn renamed(&mut self, tab: u64, to: &std::path::Path) {
        if let Some((path, _)) = self.known.get_mut(&tab) {
            *path = to.to_path_buf();
        }
        if let Some(h) = self.held.get_mut(&tab) {
            h.path = to.to_path_buf();
        }
    }

    /// The stamp `path` has when nobody but the document of `tab` changed
    /// it. None when that is not known.
    pub fn held(&self, tab: u64, path: &std::path::Path) -> Option<Stamp> {
        let h = self.held.get(&tab)?;
        (h.path == path).then_some(h.stamp)
    }

    /// Whether the document of `tab` knows the text its file had.
    pub fn is_based(&self, tab: u64) -> bool {
        self.held.get(&tab).is_some_and(|h| h.based)
    }

    /// The user is asked elsewhere about the change of `path` to `stamp`
    /// ([`crate::overwrite`]), so not here too.
    pub fn told(&mut self, tab: u64, path: PathBuf, stamp: Stamp) {
        self.known.insert(tab, (path, stamp));
        self.asking.take_if(|a| a.tab() == tab);
    }

    /// The document of `tab` was written to `path`, which had `stamp` then.
    pub fn wrote(&mut self, tab: u64, path: PathBuf, stamp: Stamp) {
        self.hold(tab, path, stamp, true);
    }

    /// The document went from tab `from` to its clone `to`.
    pub fn moved(&mut self, from: u64, to: u64) {
        match self.known.remove(&from) {
            Some(known) => self.known.insert(to, known),
            None => self.known.remove(&to),
        };
        match self.held.remove(&from) {
            Some(held) => self.held.insert(to, held),
            None => self.held.remove(&to),
        };
    }

    /// The document of `tab` was read from `path` when that had `stamp`.
    pub fn known_as(&mut self, tab: u64, path: PathBuf, stamp: (SystemTime, u64)) {
        self.hold(tab, path, Some(stamp), true);
        self.restored.remove(&tab);
    }

    /// The web app can look at a file of the last visit only now: a change
    /// since then is noticed.
    #[cfg(target_arch = "wasm32")]
    pub fn recall(&mut self, tab: u64) {
        if let Some(h) = self.held.get(&tab) {
            self.known.insert(tab, (h.path.clone(), h.stamp));
        }
    }
}

impl Watch {
    /// The stamp of the file `path` when tab `tab` last read or wrote it, if
    /// it was looked at.
    #[cfg(not(target_arch = "wasm32"))]
    fn known_of(&self, tab: u64, path: &std::path::Path) -> Option<Stamp> {
        let (known_path, stamp) = self.known.get(&tab)?;
        (known_path == path).then_some(*stamp)
    }

    /// The file the document of `tab` goes with, for the session.
    pub fn stamp(&self, tab: u64) -> Option<(u64, u64)> {
        let (time, size) = self.held.get(&tab)?.stamp?;
        let time = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
        Some((u64::try_from(time.as_nanos()).ok()?, size))
    }

    /// Unsaved text came back from the session: a file changed since then
    /// is asked about, or saving would undo the change unseen.
    pub fn restored(&mut self, tab: u64, path: PathBuf, (time, size): (u64, u64)) {
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_nanos(time);
        // (the text the file had is not in the session)
        self.hold(tab, path, Some((time, size)), false);
        // (whether it is there is seen at the first look: it can be on a
        // slow drive)
        self.restored.insert(tab);
    }
}

impl Watch {
    /// The web app: the text of a file came back from the session, without
    /// unsaved changes. A file changed since then is read again
    /// (`platform/web_fs.rs`), or asked about if the text was changed before
    /// the browser gave access to it.
    pub fn restored_clean(&mut self, tab: u64, path: PathBuf, (time, size): (u64, u64)) {
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_nanos(time);
        let stamp = Some((time, size));
        self.held.insert(
            tab,
            Held {
                path,
                stamp,
                based: true,
            },
        );
    }
}

/// What a look at one document found.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    None,
    Modified,
    Deleted,
}

#[cfg(any(test, target_arch = "wasm32"))]
fn look(watch: &mut Watch, tab: u64, path: &std::path::Path) -> Change {
    compare(watch, tab, path, file_stamp(path))
}

/// The same for a file whose stamp is `now`.
fn compare(watch: &mut Watch, tab: u64, path: &std::path::Path, now: Stamp) -> Change {
    if watch.restored.remove(&tab) && now.is_none() {
        // gone since the last session: nothing to ask about
        watch.known.insert(tab, (path.to_path_buf(), None));
        return Change::None;
    }
    match watch.known.get_mut(&tab) {
        Some((known_path, known)) if known_path == path => {
            if *known == now {
                return Change::None;
            }
            let before = known.is_some();
            *known = now;
            match (before, now.is_some()) {
                (true, false) => Change::Deleted,
                (_, true) => Change::Modified,
                (false, false) => Change::None,
            }
        }
        // first look, or saved under another name: what is there now is
        // what the document holds
        _ => {
            match watch.held.get(&tab) {
                Some(h) if h.path == path => {
                    watch.known.insert(tab, (path.to_path_buf(), now));
                }
                _ => watch.hold(tab, path.to_path_buf(), now, false),
            }
            Change::None
        }
    }
}

/// File > Reload from Disk: asks first when changes would be lost.
pub fn reload_asked(app: &mut App, index: usize) {
    let tab = &app.tabs[index];
    if tab.doc.path.is_none() {
        return;
    }
    if tab.doc.is_dirty() {
        app.watch.asking = Some(Ask::Discard(tab.id));
    } else if !reload(app, index, false) {
        app.dialogs
            .message("Reload failed", "The file could not be read.");
    }
}

/// Reloads the document of tab `index` from its file: at once, or a little
/// later when that takes long to read. Returns false when it could not be
/// read; later, the status bar says so.
pub fn reload(app: &mut App, index: usize, go_to_end: bool) -> bool {
    let Some(path) = app.tabs[index].doc.path.clone() else {
        return false;
    };
    // the web app: reloaded once the browser has read it
    #[cfg(target_arch = "wasm32")]
    {
        let id = app.tabs[index].id;
        let again = move |app: &mut App| {
            if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                reload(app, i, go_to_end);
            }
        };
        if crate::platform::web_fs::wait_for(&path, again) {
            return true;
        }
    }
    // whether it was read, once that is known; and whether this waits for it
    let read = Rc::new(Cell::new(None));
    let waiting = Rc::new(Cell::new(true));
    let (outcome, still) = (read.clone(), waiting.clone());
    let then = move |app: &mut App, i: usize, read: crate::opening::Read| {
        let ok = replace(app, i, &path, read, go_to_end);
        outcome.set(Some(ok));
        if let (false, false, Some(ctx)) = (ok, still.get(), app.opening.wake()) {
            let shown = crate::remote::shown(&path);
            app.notify(&ctx, crate::said!("Cannot reload \"{shown}\""));
        }
    };
    // typed in since: that is not lost without a question
    let changed = |app: &mut App, id| app.watch.asking = Some(Ask::Reload(id));
    crate::opening::reload(app, index, then, changed);
    waiting.set(false);
    read.get().unwrap_or(true)
}

/// Puts what was read of `path` in place of the document of tab `index`.
fn replace(
    app: &mut App,
    index: usize,
    path: &std::path::Path,
    read: crate::opening::Read,
    go_to_end: bool,
) -> bool {
    use crate::opening::What;
    let (What::Text(Ok(doc)) | What::Notebook(Ok(doc))) = read.what else {
        return false;
    };
    let tab = &mut app.tabs[index];
    let caret = tab.doc.sel.caret;
    let mut doc = crate::csv_view::excel::reloaded(&tab.doc, doc);
    doc.goes_on_from(&tab.doc);
    tab.doc = doc;
    let end = tab.doc.len_chars();
    tab.doc
        .set_caret(if go_to_end { end } else { caret.min(end) }, false);
    tab.view.reveal_caret = go_to_end;
    let id = tab.id;
    match read.stamp {
        // what was changed since it was read is noticed
        Some(stamp) => app.watch.known_as(id, path.to_path_buf(), stamp),
        None => app.watch.synced(id, path.to_path_buf()),
    }
    true
}

/// Every frame: looks at the files now and then and asks what to do.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // forget closed tabs
    if app.watch.known.len() > app.tabs.len() {
        let open: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
        app.watch.known.retain(|id, _| open.contains(id));
        app.watch.held.retain(|id, _| open.contains(id));
    }
    if app.watch.asking.is_some() {
        ask(app, ctx);
        return;
    }
    let Some(detect) = detection(app) else {
        return;
    };
    if !app.tabs.iter().any(|t| t.doc.path.is_some()) {
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(EVERY));
    // what the threads saw
    #[cfg(not(target_arch = "wasm32"))]
    for n in 0..2 {
        use std::sync::mpsc::TryRecvError;
        let Some(seen) = app.watch.looking[n].as_ref().map(|l| l.try_recv()) else {
            continue;
        };
        if !matches!(seen, Err(TryRecvError::Empty)) {
            app.watch.looking[n] = None;
        }
        for (tab, path, known, stamp) in seen.unwrap_or_default() {
            let Some(i) = app.tabs.iter().position(|t| t.id == tab) else {
                continue;
            };
            // saved or reloaded meanwhile: what was seen is out of date
            if app.tabs[i].doc.path.as_ref() != Some(&path)
                || app.watch.known_of(tab, &path) != known
                || !looks_at(app, i)
                // the user went on to another document
                || !(detect.all_files || i == app.active)
            {
                continue;
            }
            let change = compare(&mut app.watch, tab, &path, stamp);
            if !react(app, i, change, detect) {
                return;
            }
        }
    }
    let now = ctx.input(|i| i.time);
    if now < app.watch.next {
        return;
    }
    app.watch.next = now + EVERY;
    let active = app.active.min(app.tabs.len() - 1);
    // the web app: files opened in place, once they can be looked at
    #[cfg(target_arch = "wasm32")]
    for i in 0..app.tabs.len() {
        if i != active && !detect.all_files {
            continue;
        }
        let Some(path) = app.tabs[i].doc.path.clone() else {
            continue;
        };
        let settled = nex_core::fs::with(|f| {
            // (asks for the size and time)
            let _ = f.metadata(&path);
            !f.unsettled(&path)
        });
        if !looks_at(app, i) || !settled {
            continue;
        }
        let change = look(&mut app.watch, app.tabs[i].id, &path);
        if !react(app, i, change, detect) {
            return;
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    for n in 0..2 {
        // the file in front, then the others: they may be many
        if app.watch.looking[n].is_some() || (n == 1 && !detect.all_files) {
            continue;
        }
        let files: Vec<(u64, PathBuf, Option<Stamp>)> = (0..app.tabs.len())
            .filter(|i| (*i == active) == (n == 0) && looks_at(app, *i))
            .filter_map(|i| {
                let (id, path) = (app.tabs[i].id, app.tabs[i].doc.path.clone()?);
                let known = app.watch.known_of(id, &path);
                Some((id, path, known))
            })
            .collect();
        if !files.is_empty() {
            app.watch.looking[n] = Some(look_aside(files, ctx));
        }
    }
}

/// Looks at `files` on another thread: those that are not as they are known
/// are handed back.
#[cfg(not(target_arch = "wasm32"))]
fn look_aside(
    files: Vec<(u64, PathBuf, Option<Stamp>)>,
    ctx: &egui::Context,
) -> std::sync::mpsc::Receiver<Vec<Seen>> {
    let (send, looking) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let see = |(tab, path, known): (u64, PathBuf, Option<Stamp>)| {
            #[cfg(test)]
            crate::opening::tests::be_slow(&path);
            let stamp = file_stamp(&path);
            // (most did not change)
            (known != Some(stamp)).then_some((tab, path, known, stamp))
        };
        let seen: Vec<Seen> = files.into_iter().filter_map(see).collect();
        let news = !seen.is_empty();
        let _ = send.send(seen);
        if news {
            ctx.request_repaint();
        }
    });
    looking
}

/// Whether the file of tab `i` is looked at here: View > Monitoring and the
/// log viewer follow it themselves, the stand-in of a split view has no
/// document of its own, and a file being saved is ours to change.
fn looks_at(app: &App, i: usize) -> bool {
    let tab = &app.tabs[i];
    !(tab.view.monitoring || tab.split.shadow || app.logs.is_on(tab.id))
        // (NotepadEX is locked: the change is seen when it is unlocked)
        && !tab.doc.is_sealed()
        && !crate::saving::of_tab(app, i)
}

fn overwrites() -> bool {
    use crate::agent::unsafe_options::{allowed, Risk};
    allowed(Risk::Overwrite)
}

fn own_settings(app: &App, i: usize) -> bool {
    let path = app.tabs[i].doc.path.as_deref();
    path.is_some_and(crate::settings_json::is_own_write)
}

/// Does what is to be done about the changed file of tab `i`. False when
/// that is a question: the other files wait for the answer.
fn react(app: &mut App, i: usize, change: Change, detect: Detection) -> bool {
    let (id, dirty) = (app.tabs[i].id, app.tabs[i].doc.is_dirty());
    // what another device changed in a synced folder is no surprise
    #[cfg(not(target_arch = "wasm32"))]
    if change == Change::Modified && crate::cloud::file_changed(app, i) {
        // the text has the change in it, or is newer
        let known = app.watch.known.get(&id).cloned();
        if let Some((path, stamp)) = known {
            let based = !app.tabs[i].doc.is_dirty();
            app.watch.hold(id, path, stamp, based);
        }
        return true;
    }
    let ask = match change {
        Change::None => return true,
        Change::Modified if detect.silent && !dirty => {
            reload(app, i, detect.go_to_end);
            return true;
        }
        // the agent at work changed it (an external one, with its own
        // tools): that is no surprise either
        // (over unsaved edits only where the user allowed that)
        Change::Modified if app.agent.at_work() && (!dirty || overwrites()) => {
            reload(app, i, false);
            return true;
        }
        // Preferences changed a setting that is in it
        Change::Modified if !dirty && own_settings(app, i) => {
            reload(app, i, false);
            return true;
        }
        Change::Modified => Ask::Reload(id),
        Change::Deleted => Ask::Keep(id),
    };
    app.activate(i);
    app.watch.asking = Some(ask);
    false
}

fn ask(app: &mut App, ctx: &egui::Context) {
    let Some(asking) = app.watch.asking else {
        return;
    };
    let id = asking.tab();
    let Some(index) = app.tabs.iter().position(|t| t.id == id) else {
        app.watch.asking = None;
        return;
    };
    let tab = &app.tabs[index];
    let path = tab.doc.path.clone().unwrap_or_default();
    let (title, text) = match asking {
        Ask::Reload(_) if tab.doc.is_dirty() => (
            "Reload",
            format!(
                "\"{}\"\n\nThis file has been modified by another program.\nDo you want to reload it and lose the changes made in NotepadEX?",
                crate::remote::shown(&path)
            ),
        ),
        Ask::Reload(_) => (
            "Reload",
            format!(
                "\"{}\"\n\nThis file has been modified by another program.\nDo you want to reload it?",
                crate::remote::shown(&path)
            ),
        ),
        Ask::Discard(_) => (
            "Reload",
            format!(
                "\"{}\"\n\nAre you sure you want to reload the current file and lose the changes made in NotepadEX?",
                crate::remote::shown(&path)
            ),
        ),
        Ask::Keep(_) => (
            "Keep non existing file",
            format!(
                "The file \"{}\" doesn't exist anymore.\nKeep this file in editor?",
                crate::remote::shown(&path)
            ),
        ),
    };
    let mut answer = None;
    crate::a11y::modal(ctx, egui::Id::unique("file_status_changed"), |ui| {
        ui.set_max_width(crate::narrow::width(ui.ctx(), 420.0));
        ui.strong(title);
        ui.add_space(4.0);
        ui.label(text);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Yes").clicked() {
                answer = Some(true);
            }
            if ui.button("No").clicked() {
                answer = Some(false);
            }
        });
    });
    let Some(yes) = answer else {
        return;
    };
    app.watch.asking = None;
    match (asking, yes) {
        (Ask::Discard(_), false) => {}
        (Ask::Reload(_) | Ask::Discard(_), true) => {
            let follows = matches!(asking, Ask::Reload(_));
            let go_to_end = follows && detection(app).is_some_and(|d| d.go_to_end);
            if !reload(app, index, go_to_end) {
                app.notify(
                    ctx,
                    crate::said!("Cannot reload \"{}\"", crate::remote::shown(&path)),
                );
            }
        }
        // not reloaded: the document no longer matches its file
        (Ask::Reload(_), false) | (Ask::Keep(_), true) => app.tabs[index].doc.mark_dirty(),
        (Ask::Keep(_), false) => {
            let copy = crate::closed_unsaved::take(app, index);
            app.remove_tab(id);
            crate::closed_unsaved::keep(app, copy);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_changes_and_deletion() {
        let dir = std::env::temp_dir().join(format!("nex_watch_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("a.txt");
        std::fs::write(&path, "one").unwrap();
        let mut w = Watch::default();
        assert_eq!(look(&mut w, 1, &path), Change::None, "first look");
        assert_eq!(look(&mut w, 1, &path), Change::None);
        // the same after a restart, from the session
        let stamp = w.stamp(1).unwrap();
        w.restored(2, path.clone(), stamp);
        assert_eq!(look(&mut w, 2, &path), Change::None);
        std::fs::write(&path, "one two").unwrap();
        w.restored(3, path.clone(), stamp);
        assert_eq!(look(&mut w, 3, &path), Change::Modified, "while closed");
        assert_eq!(look(&mut w, 1, &path), Change::Modified);
        assert_eq!(look(&mut w, 1, &path), Change::None, "asked once");
        w.synced(1, path.clone());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(look(&mut w, 1, &path), Change::Deleted);
        assert_eq!(look(&mut w, 1, &path), Change::None);
        std::fs::write(&path, "back").unwrap();
        assert_eq!(look(&mut w, 1, &path), Change::Modified, "created again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
