//! Documents closed without saving: for a while they can come back, from
//! File > Restore Recent Closed File or File > Closed Without Saving.
//!
//! A document closed with "No" (Don't Save) leaves a copy of its text, with
//! what a session keeps of a tab. The copy is encrypted with the key of
//! unsaved text ([`crate::vault`]), in a file of its own in `closed` of the
//! settings folder of this computer:
//!
//! ```text
//! closed/<closed at, ms since 1970>-<id>.sealed
//!     length of the first part (4 bytes, little endian)
//!     sealed: { "name": the file, "title": the tab's name, "start": first words }
//!     sealed: a session (nex_session) of the one document, text included
//! ```
//!
//! The first part is all that the menu reads. Copies are deleted after
//! [`DAYS`] days, once the document is back and stored again, and when there
//! are more than [`MAX`] of them or they take more than [`MAX_BYTES`].
//!
//! The user chose not to save the text, so it is never written as it is: a
//! copy that cannot be encrypted (no credential store, `-settingsDir`) stays
//! in memory until the window closes, like the copies of the web app and of
//! `-nosession`. Password-protected documents and huge files leave none.
//!
//! Preferences > Backup turns this off.

use crate::app::App;
use crate::file_prefs::BACKUP;
use egui::Ui;
use nex_core::FrozenText;
use nex_session::TabState;
use std::cell::Cell;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

/// How long a copy is kept. The label in Preferences says it too.
#[cfg(not(target_arch = "wasm32"))]
const DAYS: u64 = 7;
/// Most copies kept.
const MAX: usize = 50;
/// Most room the copies take. The newest one is kept whatever its size.
#[cfg(not(target_arch = "wasm32"))]
const MAX_BYTES: u64 = 200 << 20;

/// File > Closed Without Saving: copy `n` is `CMD_COPY + n`.
const CMD_COPY: i32 = 908_700;
const CMD_DELETE_ALL: i32 = CMD_COPY + MAX as i32;

#[cfg(not(target_arch = "wasm32"))]
const TITLE: &str = "Closed Without Saving";

/// What the menu shows of a copy.
#[derive(Clone, Default)]
struct About {
    /// Its file, if it had one.
    name: Option<String>,
    /// The name of its tab.
    title: String,
    /// Its first words, for a document without a file.
    start: String,
}

struct Copy {
    id: String,
    /// When it was closed, in milliseconds since 1970.
    at: u64,
    about: About,
    /// The document itself, until it is on the disk.
    held: Option<(TabState, FrozenText)>,
}

/// A document that is about to be closed without saving.
pub struct Closing {
    about: About,
    state: TabState,
    text: FrozenText,
}

/// A document that is back, whose copy goes once it is stored elsewhere.
struct Back {
    id: String,
    at: u64,
    tab: u64,
}

#[derive(Default)]
pub struct State {
    /// The newest first.
    copies: Vec<Copy>,
    back: Vec<Back>,
    /// The menu is shown: the copies of other windows are looked for.
    shown: Cell<bool>,
    was_shown: bool,
    #[cfg(not(target_arch = "wasm32"))]
    disk: disk::State,
}

fn is_on(app: &App) -> bool {
    app.dialogs
        .preference_page(BACKUP)
        .checked("IDC_CHECK_KEEPCLOSED")
}

// ----- closing ----------------------------------------------------------------

/// What is to be kept of document `i`, which is closed without saving next.
pub fn take(app: &App, i: usize) -> Option<Closing> {
    let t = &app.tabs[i];
    let doc = &t.doc;
    if !is_on(app)
        || !doc.is_dirty()
        || doc.is_encrypted()
        || doc.is_outside()
        || crate::collab::is_notes(app, i)
    {
        return None;
    }
    let beginning = doc.slice(0, doc.len_chars().min(400));
    let start = beginning.lines().map(str::trim).find(|l| !l.is_empty());
    if doc.path.is_none() && start.is_none() && doc.len_chars() <= 400 {
        return None;
    }
    let (state, text) = crate::session::unsaved(app, i);
    let start = start.filter(|_| doc.path.is_none()).unwrap_or_default();
    Some(Closing {
        about: About {
            name: state.name.clone(),
            title: t.name(),
            start: start.chars().take(40).collect(),
        },
        state,
        text,
    })
}

/// Keeps a document that was closed.
pub fn keep(app: &mut App, closing: Option<Closing>) {
    let Some(Closing { about, state, text }) = closing else {
        return;
    };
    let copy = Copy {
        id: crate::session::new_id(),
        at: crate::session::now_ms(),
        about,
        held: Some((state, text)),
    };
    #[cfg(not(target_arch = "wasm32"))]
    if app.session.persist {
        app.closed_unsaved.disk.write(&copy);
    }
    let copies = &mut app.closed_unsaved.copies;
    copies.insert(0, copy);
    copies.truncate(MAX);
}

/// The program ends once the copies are written.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_exit(app: &mut App) {
    app.closed_unsaved.settle(true);
}

// ----- the menu -----------------------------------------------------------------

/// There are copies. Called while the File menu is shown.
pub fn any(app: &App) -> bool {
    app.closed_unsaved.shown.set(true);
    !app.closed_unsaved.copies.is_empty()
}

fn label(about: &About) -> String {
    match about.start.is_empty() || about.title.contains(&about.start) {
        true => about.title.clone(),
        false => format!("{}: {}", about.title, about.start),
    }
}

pub fn menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    use crate::scroll_menu::UiExt;
    let copies = &app.closed_unsaved.copies;
    if copies.is_empty() {
        return;
    }
    ui.scroll_menu_button("Closed Without Saving", |ui| {
        for (id, copy) in (CMD_COPY..).zip(copies) {
            let when = crate::file_prefs::when(copy.at as i64);
            // without the seconds
            let when = when.get(..16).unwrap_or(&when);
            let button = egui::Button::new(label(&copy.about)).shortcut_text(when);
            let mut entry = ui.add(button);
            if let Some(name) = &copy.about.name {
                entry = entry.on_hover_text(name);
            }
            if entry.clicked() {
                *clicked = Some(id);
            }
        }
        ui.separator();
        // one more step: they are gone for good
        ui.scroll_menu_button("Delete All", |ui| {
            let text = match copies.len() {
                1 => "Delete This Document for Good".to_owned(),
                n => format!("Delete These {n} Documents for Good"),
            };
            if ui.button(text).clicked() {
                *clicked = Some(CMD_DELETE_ALL);
            }
        });
    });
}

/// The commands that bring the copies back, for the command palette.
pub fn entries(app: &App) -> Vec<(i32, String)> {
    (CMD_COPY..)
        .zip(&app.closed_unsaved.copies)
        .map(|(id, copy)| (id, label(&copy.about)))
        .collect()
}

/// Whether a command brings back a copy.
pub fn is_entry(id: i32) -> bool {
    (CMD_COPY..CMD_DELETE_ALL).contains(&id)
}

/// Returns false for the commands of others.
pub fn run(app: &mut App, id: i32) -> bool {
    if id == CMD_DELETE_ALL {
        for copy in std::mem::take(&mut app.closed_unsaved.copies) {
            app.closed_unsaved.delete(&copy.id, copy.at);
        }
        return true;
    }
    if !is_entry(id) {
        return false;
    }
    let copy = app.closed_unsaved.copies.get((id - CMD_COPY) as usize);
    if let Some(id) = copy.map(|c| c.id.clone()) {
        restore(app, id);
    }
    true
}

// ----- coming back --------------------------------------------------------------

/// File > Restore Recent Closed File: what was closed last, a file or a
/// document that was not saved.
pub fn restore_last(app: &mut App) {
    look_then(app, |app| {
        let file = crate::file_prefs::last_closed(app);
        let copy = app.closed_unsaved.copies.first();
        match (copy, file) {
            (Some(copy), file) if file.as_ref().is_none_or(|(_, at)| copy.at >= *at) => {
                let id = copy.id.clone();
                restore(app, id);
            }
            (_, Some((path, _))) => app.open_path(&path),
            _ => {}
        }
    });
}

fn restore(app: &mut App, id: String) {
    let Some(copy) = app.closed_unsaved.copies.iter().find(|c| c.id == id) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    if copy.held.is_none() {
        let at = copy.at;
        crate::opening::aside(
            app,
            move || disk::read(&disk::path(at, &id)).map(|state| (id, state)),
            |app, read| match read {
                Ok((id, state)) => bring_back(app, &id, state),
                Err(why) => app.dialogs.message(TITLE, why),
            },
        );
        return;
    }
    if let Some((state, text)) = copy.held.clone() {
        let state = TabState {
            text: Some(text.into_text()),
            ..state
        };
        bring_back(app, &id, state);
    }
}

fn bring_back(app: &mut App, id: &str, state: TabState) {
    // asked for twice
    if !app.closed_unsaved.copies.iter().any(|c| c.id == id) {
        return;
    }
    let name = state.name.clone();
    // else the user is asked about its file first, and the copy stays
    let Some(tab) = crate::session::bring_back(app, state) else {
        return;
    };
    if let Some(name) = name {
        crate::file_prefs::opened(app, std::path::Path::new(&name));
    }
    let state = &mut app.closed_unsaved;
    if let Some(i) = state.copies.iter().position(|c| c.id == id) {
        let Copy { id, at, .. } = state.copies.remove(i);
        state.back.push(Back { id, at, tab });
    }
}

impl State {
    fn delete(&mut self, id: &str, at: u64) {
        #[cfg(not(target_arch = "wasm32"))]
        self.disk.delete(id, at);
        #[cfg(target_arch = "wasm32")]
        let _ = (id, at);
    }
}

/// Every frame.
pub fn frame(app: &mut App) {
    #[cfg(not(target_arch = "wasm32"))]
    app.closed_unsaved.settle(false);
    // a copy goes once its text is in the stored session, or was saved or
    // closed again: a crash before that costs nothing
    if !app.closed_unsaved.back.is_empty() {
        let stored = crate::session::is_stored(app);
        let needed =
            |b: &Back| !stored && app.tabs.iter().any(|t| t.id == b.tab && t.doc.is_dirty());
        let (keep, gone) = std::mem::take(&mut app.closed_unsaved.back)
            .into_iter()
            .partition(needed);
        app.closed_unsaved.back = keep;
        let gone: Vec<Back> = gone;
        for b in gone {
            app.closed_unsaved.delete(&b.id, b.at);
        }
    }
    let shown = app.closed_unsaved.shown.take();
    let opened = shown && !std::mem::replace(&mut app.closed_unsaved.was_shown, shown);
    app.closed_unsaved.was_shown = shown;
    if opened || is_due(app) {
        look_again(app);
    }
}

/// Copies are deleted when their time is over also while the program runs
/// for days.
#[cfg(not(target_arch = "wasm32"))]
fn is_due(app: &App) -> bool {
    app.closed_unsaved.disk.is_due()
}

#[cfg(target_arch = "wasm32")]
fn is_due(_app: &App) -> bool {
    false
}

/// Looks for the copies of other windows and of earlier runs.
pub fn look_again(app: &mut App) {
    look_then(app, |_| {});
}

#[cfg(target_arch = "wasm32")]
fn look_then(app: &mut App, then: impl FnOnce(&mut App) + 'static) {
    then(app);
}

#[cfg(not(target_arch = "wasm32"))]
fn look_then(app: &mut App, then: impl FnOnce(&mut App) + 'static) {
    if !app.session.persist {
        then(app);
        return;
    }
    let state = &mut app.closed_unsaved;
    state.disk.looked = Some(std::time::Instant::now());
    let known = state.copies.iter().map(|c| c.id.clone()).collect();
    crate::opening::aside(
        app,
        move || disk::look(&known),
        |app, look| {
            let state = &mut app.closed_unsaved;
            state
                .copies
                .retain(|c| c.held.is_some() || look.there.contains(&c.id));
            for copy in look.new {
                let is_known = state.copies.iter().any(|c| c.id == copy.id)
                    || state.back.iter().any(|b| b.id == copy.id);
                // (or it was brought back or deleted since)
                if !is_known && disk::path(copy.at, &copy.id).is_file() {
                    state.copies.push(copy);
                }
            }
            state.copies.sort_by_key(|c| std::cmp::Reverse(c.at));
            state.copies.truncate(MAX);
            then(app);
        },
    );
}

#[cfg(not(target_arch = "wasm32"))]
impl State {
    /// Takes note of the copies that are written by now; `wait`: of all.
    fn settle(&mut self, wait: bool) {
        for id in self.disk.written(wait) {
            // its text is on the disk
            if let Some(copy) = self.copies.iter_mut().find(|c| c.id == id) {
                copy.held = None;
            }
        }
    }
}

// ----- the files ----------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use super::*;
    use crate::vault::{self, Opened};
    use nex_session::Session;
    use std::collections::HashSet;
    use std::io::{Read, Write};
    use std::path::Path;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    /// Longest first part of a file: a file with more is damaged.
    const MAX_HEAD: usize = 1 << 20;

    #[derive(Default)]
    pub struct State {
        writing: Vec<(String, u64, JoinHandle<bool>)>,
        /// Those deleted before they were written.
        unwanted: HashSet<String>,
        pub looked: Option<Instant>,
    }

    impl State {
        pub fn write(&mut self, copy: &Copy) {
            let Some((state, text)) = copy.held.clone() else {
                return;
            };
            let (id, at, about) = (copy.id.clone(), copy.at, copy.about.clone());
            let thread = std::thread::Builder::new().name("closed document".into());
            let job = thread.spawn(move || {
                let written = write(at, &id, &about, state, text).is_some();
                prune();
                written
            });
            if let Ok(job) = job {
                self.writing.push((copy.id.clone(), at, job));
            }
        }

        /// The copies that were written since the last time.
        pub fn written(&mut self, wait: bool) -> Vec<String> {
            let mut ids = Vec::new();
            for (id, at, job) in std::mem::take(&mut self.writing) {
                if !wait && !job.is_finished() {
                    self.writing.push((id, at, job));
                    continue;
                }
                let written = job.join().unwrap_or(false);
                if self.unwanted.remove(&id) {
                    let _ = std::fs::remove_file(path(at, &id));
                } else if written {
                    ids.push(id);
                }
            }
            ids
        }

        pub fn delete(&mut self, id: &str, at: u64) {
            if self.writing.iter().any(|w| w.0 == id) {
                self.unwanted.insert(id.to_owned());
            } else {
                let _ = std::fs::remove_file(path(at, id));
            }
        }

        pub fn is_due(&self) -> bool {
            const HOUR: Duration = Duration::from_secs(3600);
            self.looked.is_none_or(|t| t.elapsed() > HOUR)
        }
    }

    fn dir() -> PathBuf {
        crate::app::local_config_dir().join("closed")
    }

    pub fn path(at: u64, id: &str) -> PathBuf {
        dir().join(format!("{at}-{id}.sealed"))
    }

    /// When the copy of a file was made, and its id.
    fn parse(path: &Path) -> Option<(u64, String)> {
        let name = path.file_name()?.to_str()?.strip_suffix(".sealed")?;
        let (at, id) = name.split_once('-')?;
        let id = Some(id).filter(|id| nex_session::is_valid_id(id))?;
        Some((at.parse().ok()?, id.to_owned()))
    }

    /// None when it cannot be encrypted or written.
    fn write(at: u64, id: &str, about: &About, state: TabState, text: FrozenText) -> Option<()> {
        let head = serde_json::json!({
            "name": about.name,
            "title": about.title,
            "start": about.start,
        });
        let head = vault::seal(head.to_string().as_bytes())?;
        let session = Session {
            updated_ms: at,
            tabs: vec![TabState {
                text: Some(text.into_text()),
                ..state
            }],
            ..Session::new(id)
        };
        let body = vault::seal(session.to_json().as_bytes())?;
        let path = path(at, id);
        std::fs::create_dir_all(dir()).ok()?;
        let tmp = path.with_extension("tmp");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = options
            .open(&tmp)
            .and_then(|mut f| {
                f.write_all(&(head.len() as u32).to_le_bytes())?;
                f.write_all(&head)?;
                f.write_all(&body)?;
                f.sync_all()
            })
            .and_then(|()| nex_core::safe_write::rename(&tmp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written.ok()
    }

    /// The sealed first part of a copy.
    fn head(file: &mut std::fs::File) -> Option<Vec<u8>> {
        let mut len = [0; 4];
        file.read_exact(&mut len).ok()?;
        let len = u32::from_le_bytes(len) as usize;
        let mut head = vec![0; Some(len).filter(|l| *l <= MAX_HEAD)?];
        file.read_exact(&mut head).ok()?;
        Some(head)
    }

    fn about(path: &Path) -> Option<About> {
        let head = head(&mut std::fs::File::open(path).ok()?)?;
        let Opened::Content(json) = vault::open(head) else {
            return None;
        };
        let v: serde_json::Value = serde_json::from_slice(&json).ok()?;
        let text = |k: &str| v[k].as_str().map(str::to_owned);
        Some(About {
            name: text("name"),
            title: text("title")?,
            start: text("start").unwrap_or_default(),
        })
    }

    /// The document of a copy, or why it cannot come back.
    pub fn read(path: &Path) -> Result<TabState, String> {
        let gone = "The document is not there any more: another window brought it back, \
                    or its time was over.";
        let damaged = || "The document cannot be read: its copy is damaged.".to_owned();
        let mut file = std::fs::File::open(path).map_err(|_| gone.to_owned())?;
        head(&mut file).ok_or_else(damaged)?;
        let mut body = Vec::new();
        file.read_to_end(&mut body).map_err(|_| damaged())?;
        let json = match vault::open(body) {
            Opened::Content(json) => json,
            Opened::Damaged => return Err(damaged()),
            Opened::Locked => {
                return Err(format!(
                    "The document is encrypted, and its key could not be read from {}.",
                    vault::store_name()
                ))
            }
        };
        let session = Session::from_json(&String::from_utf8_lossy(&json), "");
        let tab = session.and_then(|s| s.tabs.into_iter().next());
        tab.filter(|t| t.text.is_some()).ok_or_else(damaged)
    }

    /// The copies there are, the newest first. Those whose time is over are
    /// deleted.
    fn prune() -> Vec<(u64, String, PathBuf)> {
        const DAY: u64 = 24 * 3600 * 1000;
        let now = crate::session::now_ms();
        let entries = std::fs::read_dir(dir()).into_iter().flatten().flatten();
        let mut all: Vec<(u64, String, PathBuf, u64)> = entries
            .filter_map(|e| {
                let path = e.path();
                let meta = e.metadata().ok()?;
                // what a crash left half written
                if path.extension().is_some_and(|x| x == "tmp") {
                    let age = meta.modified().ok()?.elapsed().ok()?;
                    if age.as_millis() as u64 > DAY {
                        let _ = std::fs::remove_file(&path);
                    }
                    return None;
                }
                let (at, id) = parse(&path)?;
                Some((at, id, path, meta.len()))
            })
            .collect();
        all.sort_by_key(|c| std::cmp::Reverse(c.0));
        let mut size = 0;
        let mut kept = Vec::new();
        for (i, (at, id, path, len)) in all.into_iter().enumerate() {
            size += len;
            let too_much = i > 0 && size > MAX_BYTES;
            if i >= MAX || too_much || now.saturating_sub(at) > DAYS * DAY {
                let _ = std::fs::remove_file(&path);
            } else {
                kept.push((at, id, path));
            }
        }
        kept
    }

    /// What a look at the folder found.
    pub struct Look {
        pub there: HashSet<String>,
        /// Those that were not known. One whose key cannot be had now is
        /// left out, and left alone.
        pub new: Vec<Copy>,
    }

    pub fn look(known: &HashSet<String>) -> Look {
        let copies = prune();
        Look {
            there: copies.iter().map(|c| c.1.clone()).collect(),
            new: copies
                .into_iter()
                .filter(|(_, id, _)| !known.contains(id))
                .filter_map(|(at, id, path)| {
                    let about = about(&path)?;
                    Some(Copy {
                        id,
                        at,
                        about,
                        held: None,
                    })
                })
                .collect(),
        }
    }
}
