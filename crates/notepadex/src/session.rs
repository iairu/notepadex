//! The session of this window: every open document, saved or not, comes
//! back at the next launch (see the `nex-session` crate for the stored form).
//!
//! * Desktop: `<config dir>/sessions/<id>.json`, one file per window, with
//!   each unsaved text in a file of its own beside it. A document that is its file unchanged is stored by name and read again
//!   from disk; unsaved text is stored in the session, like Notepad++'s
//!   backup snapshots, so quitting does not ask about unsaved changes.
//! * Web app: the browser's IndexedDB (`platform/web_store.rs`), with the
//!   text of every document, for each tab of the browser on its own. A new
//!   tab goes on with the documents of tabs that were closed. Browsers
//!   without IndexedDB use the local storage, which holds about 5 MB.
//!
//! The session is written a moment after it stops changing, and right away
//! when the window closes.

use crate::app::App;
use crate::opening::{Read, What, Why};
use nex_core::{Document, Encoding, Eol, LangType, Language, Selection};
use nex_session::{Session, TabState};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use crate::platform::web_store;

/// Seconds without a change before the session is written.
const QUIET: f64 = 0.5;

/// Seconds after the last key before unsaved text is stored, sooner than
/// Preferences > Backup asks for...
const PAUSE: f64 = 1.0;

/// ...as long as storing the session takes no longer than this, in seconds.
const QUICK: f64 = 0.05;

/// Seconds before the session is written again after that failed: a full
/// disk may have room again.
const RETRY: f64 = 5.0;

/// What tells a tab's stored state from its current one.
#[derive(Clone, Debug, PartialEq)]
struct Print {
    id: u64,
    revision: u64,
    /// Caret, anchor and first line shown: they change often, and wait
    /// like the text.
    place: (usize, usize, usize),
    /// Whether there are steps to undo and to redo, when they are stored.
    history: (bool, bool),
    /// The rest.
    meta: Meta,
}

/// What else of a tab the session keeps.
#[derive(Clone, Debug, PartialEq)]
struct Meta {
    dirty: bool,
    path: Option<PathBuf>,
    encoding: Encoding,
    eol: u8,
    sync: Option<String>,
    lang: Option<&'static str>,
    /// The id of its password.
    encryption: Option<u64>,
    marks: Vec<usize>,
    folds: Vec<usize>,
    /// View, shown in it, clone stand-in.
    view: (usize, bool, bool),
    /// Read-only, pinned, colour, RTL.
    flags: (bool, bool, Option<u8>, bool),
    shown_as: Vec<&'static str>,
    /// The web app: the file the text goes with.
    disk: Option<(u64, u64)>,
}

/// The session of this window and what was last written of it.
pub struct Local {
    /// The session id; Dropbox sync uses the same id in the cloud.
    pub id: String,
    /// False with `-nosession`: nothing is read or written.
    pub persist: bool,
    /// The window has folders of its own in Folder as Workspace (a folder
    /// opened in a new window): the session keeps them, and `config.xml`
    /// goes on with these, the ones of the other windows.
    pub shared_folders: Option<String>,
    /// Those folders as last written.
    stored_folders: Option<Vec<String>>,
    /// The layout of the views as last written.
    stored_layout: Option<nex_session::Layout>,
    /// The saved workspace as last written.
    stored_workspace: Option<String>,
    stored: Option<(Vec<Print>, usize)>,
    /// Time of the last change that is not stored yet.
    changed_at: Option<f64>,
    /// Documents of the last session that wait for the user's answer to
    /// the Network Path Warning: they stay in the session until then.
    waiting: Vec<TabState>,
    /// The last write failed.
    failed: bool,
    /// When it is tried again.
    retry_at: f64,
    /// The text of the documents as last seen (tab and revision), and since
    /// when it has been so.
    text: (Vec<(u64, u64)>, f64),
    /// How long the last write of text took, in seconds.
    cost: f64,
    /// The last write had text that was not stored before.
    with_text: bool,
    /// The last write has begun, and its end is not known yet.
    underway: bool,
    /// How it ended: whether it is stored.
    ended: Option<bool>,
    #[cfg(not(target_arch = "wasm32"))]
    pub desktop: crate::platform::SessionHost,
}

impl Local {
    pub fn new(id: String) -> Local {
        Local {
            id,
            persist: true,
            shared_folders: None,
            stored_folders: None,
            stored_layout: None,
            stored_workspace: None,
            stored: None,
            changed_at: None,
            waiting: Vec::new(),
            failed: false,
            retry_at: 0.0,
            text: Default::default(),
            cost: 0.0,
            with_text: false,
            underway: false,
            ended: None,
            #[cfg(not(target_arch = "wasm32"))]
            desktop: Default::default(),
        }
    }
}

#[cfg(test)]
impl Local {
    /// The session is being written, or its end was not taken note of yet.
    pub fn is_writing(&self) -> bool {
        self.underway
    }
}

fn encoding_name(e: Encoding) -> String {
    match e {
        Encoding::Ansi => "ansi".into(),
        Encoding::Utf8 => "utf8".into(),
        Encoding::Utf8Bom => "utf8bom".into(),
        Encoding::Utf16BeBom => "utf16be".into(),
        Encoding::Utf16LeBom => "utf16le".into(),
        Encoding::CodePage(cp) => format!("cp{cp}"),
    }
}

fn encoding_from(name: &str) -> Encoding {
    match name {
        "ansi" => Encoding::Ansi,
        "utf8bom" => Encoding::Utf8Bom,
        "utf16be" => Encoding::Utf16BeBom,
        "utf16le" => Encoding::Utf16LeBom,
        _ => match name.strip_prefix("cp").and_then(|n| n.parse().ok()) {
            Some(cp) => Encoding::CodePage(cp),
            None => Encoding::Utf8,
        },
    }
}

fn eol_name(e: Eol) -> &'static str {
    match e {
        Eol::Windows => "crlf",
        Eol::Unix => "lf",
        Eol::Mac => "cr",
    }
}

fn eol_from(name: &str) -> Option<Eol> {
    match name {
        "crlf" => Some(Eol::Windows),
        "cr" => Some(Eol::Mac),
        "lf" => Some(Eol::Unix),
        _ => None,
    }
}

/// The key of a language picked for a document, in the JSON.
fn lang_key(l: &Language) -> String {
    match l.lang_type {
        LangType::USER => format!("udl:{}", l.short_name),
        LangType::EXTERNAL if l.name.starts_with("ext:") => format!("ext:{}", l.short_name),
        _ => l.name.to_owned(),
    }
}

fn lang_from_key(key: &str) -> Option<&'static Language> {
    if let Some(name) = key.strip_prefix("udl:") {
        return Some(crate::udl::language(name));
    }
    if let Some(name) = key.strip_prefix("ext:") {
        return Some(crate::lsp::extension_language(name));
    }
    nex_core::lang::by_name(key)
}

/// A language by its Language menu name, as a `session.xml` has it.
fn lang_from_menu(app: &mut App, name: &str) -> Option<&'static Language> {
    if let Some(l) = nex_core::lang::LANGUAGES
        .iter()
        .find(|l| l.short_name.eq_ignore_ascii_case(name))
    {
        return Some(l);
    }
    app.udl.load();
    if let Some(l) = app.udl.get(name) {
        let name = l.name.clone();
        return Some(crate::udl::language(&name));
    }
    nex_core::lang::by_name(name)
}

/// The language picked for tab `i`, if any.
fn chosen(app: &App, i: usize) -> Option<&'static Language> {
    app.lsp.chosen.get(&app.tabs[i].id).copied()
}

/// Tab `i` as a session has it. `snapshot`: with its unsaved text, which
/// `text_of` gives encrypted for a document with a password.
fn tab_state(
    app: &App,
    i: usize,
    clone_of: Option<usize>,
    snapshot: bool,
    text_of: &mut impl FnMut(&Document) -> String,
) -> TabState {
    let t = &app.tabs[i];
    let d = crate::views::document_index(app, i);
    let doc = &app.tabs[d].doc;
    // a huge file is kept as its path only
    let outside = doc.is_outside();
    let sel = if outside {
        let (anchor, caret) = crate::huge_view::selection(app, d);
        nex_core::Selection { anchor, caret }
    } else if d != i {
        t.split.saved_sel.unwrap_or(t.doc.sel)
    } else {
        doc.sel
    };
    let dirty = doc.is_dirty() && snapshot && clone_of.is_none() && !outside;
    // In the browser there is no file to read back.
    let keep_text =
        clone_of.is_none() && !outside && (crate::platform::IS_WEB || dirty || doc.path.is_none());
    TabState {
        name: t.doc.path.as_ref().map(|p| p.display().to_string()),
        untitled: t.untitled.clone(),
        text: keep_text.then(|| text_of(doc)),
        encoding: encoding_name(doc.encoding),
        eol: eol_name(doc.eol).into(),
        dirty,
        caret: sel.caret,
        sync: app.cloud.doc_id(t.id).map(str::to_owned),
        anchor: (sel.anchor != sel.caret).then_some(sel.anchor),
        first_line: t.view.visible_lines.0,
        lang: chosen(app, i).map(lang_key),
        marks: doc.bookmarks().collect(),
        folds: doc.folded_lines().into_iter().collect(),
        view: crate::views::view_of(app, i),
        shown: crate::views::is_shown(app, i),
        clone_of,
        read_only: app
            .logs
            .own_read_only(app.tabs[d].id)
            .unwrap_or(app.tabs[d].view.read_only && !app.tabs[d].view.monitoring),
        pinned: t.pinned,
        colour: t.colour,
        rtl: t.view.rtl,
        // (the web app may see the file only once the text was changed)
        disk: (dirty || (crate::platform::IS_WEB && keep_text))
            .then(|| app.watch.stamp(app.tabs[d].id))
            .flatten(),
        backup: None,
        part: crate::csv_view::excel::part(doc).filter(|_| keep_text),
        text_file: None,
        // (see `unwritten`)
        history: Vec::new(),
        shown_as: Some(
            (crate::shown_as::of(app, i).into_iter())
                .map(str::to_owned)
                .collect(),
        ),
        protected: doc.encryption().filter(|_| keep_text).map(|e| e.armor),
    }
}

/// What document `i` has to come back with once its tab is closed, and its
/// text.
pub fn unsaved(app: &App, i: usize) -> (TabState, nex_core::FrozenText) {
    let state = tab_state(app, i, None, true, &mut |_| String::new());
    let state = TabState {
        text: None,
        // it left the cloud when it was closed
        sync: None,
        view: 0,
        shown: true,
        ..state
    };
    (state, app.tabs[i].doc.frozen_text())
}

/// Opens a document of [`unsaved`] with its text. Beside its file, when that
/// is open already, it is a document of its own. Returns its tab; none when
/// the user is asked about its file first (the Network Path Warning).
pub fn bring_back(app: &mut App, mut t: TabState) -> Option<u64> {
    plain_name(&mut t);
    let is_open = t.name.as_deref().is_some_and(|name| {
        let is_it = |x: &crate::app::Tab| x.doc.path.as_deref() == Some(Path::new(name));
        app.tabs.iter().any(is_it)
    });
    let t = match without_file(&t).filter(|_| is_open) {
        Some(own) => own,
        None => t,
    };
    let before: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    let session = Session {
        tabs: vec![t],
        ..Default::default()
    };
    open(app, &session, How::Beside);
    let new = app.tabs.iter().position(|t| !before.contains(&t.id))?;
    app.activate(new);
    Some(app.tabs[new].id)
}

/// Everything on screen is in the stored session, unsaved text included.
pub fn is_stored(app: &App) -> bool {
    let state = &app.session;
    state.persist
        && crate::file_prefs::snapshot_mode(app)
        && !state.underway
        && !state.failed
        && state
            .stored
            .as_ref()
            .is_some_and(|(old, _)| *old == print(app))
}

/// The tabs that are in the stored session as they are now, with their unsaved
/// text and undo steps; None: nothing is stored of this window's documents.
#[cfg(not(target_arch = "wasm32"))]
pub fn stored_tabs(app: &App) -> Option<std::collections::HashSet<u64>> {
    let state = &app.session;
    if !state.persist || !crate::file_prefs::snapshot_mode(app) {
        return None;
    }
    let Some((stored, _)) = state.stored.as_ref().filter(|_| !state.underway) else {
        return Some(Default::default());
    };
    let same = |(now, then): (&Print, &Print)| {
        let kept = !state.failed || (!now.meta.dirty && now.meta.path.is_some());
        (kept && now == then).then_some(now.id)
    };
    let now = print(app);
    let then = |p: &Print| stored.iter().find(|s| s.id == p.id);
    Some(now.iter().filter_map(|p| same((p, then(p)?))).collect())
}

/// Stores what was typed last without waiting for a pause.
#[cfg(not(target_arch = "wasm32"))]
pub fn hurry(app: &mut App) {
    app.session.changed_at = Some(f64::NEG_INFINITY);
}

/// The open tabs as a session's, with the index in `app.tabs` of each, and
/// the session index of the focused tab. Caret and anchor are char indices.
/// `text_of` gives what is kept as the text of a document.
fn snapshot_tabs(
    app: &App,
    mut text_of: impl FnMut(&Document) -> String,
) -> (Vec<(usize, TabState)>, usize) {
    // Preferences > Backup: without the snapshot only the files are kept
    let snapshot = crate::file_prefs::snapshot_mode(app);
    let kept: Vec<usize> = (0..app.tabs.len())
        .filter(|&i| snapshot || app.tabs[i].doc.path.is_some())
        // two folders compared are no document, nor is the Help Book
        .filter(|&i| !crate::folder_compare::is_view(app, app.tabs[i].id))
        .filter(|&i| !crate::help::is_view(app, app.tabs[i].id))
        // the notes of a channel are kept there
        .filter(|&i| !crate::collab::is_notes(app, i))
        .collect();
    let index_of = |i: usize| kept.iter().position(|&k| k == i);
    let tabs = kept
        .iter()
        .map(|&i| {
            // a clone's stand-in: its twin holds the document
            let d = crate::views::document_index(app, i);
            let clone_of = (d != i).then(|| index_of(d)).flatten();
            (i, tab_state(app, i, clone_of, snapshot, &mut text_of))
        })
        .collect();
    let active = index_of(app.active).unwrap_or(0);
    (tabs, active)
}

/// The open documents as a session.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn snapshot(app: &App) -> Session {
    snapshot_with(app, |doc| kept_text(doc).unwrap_or_default()).0
}

/// The text of a document for the session: encrypted when it has a password.
/// None when that fails.
#[cfg(any(test, target_arch = "wasm32"))]
fn kept_text(doc: &Document) -> Option<String> {
    match doc.encryption() {
        Some(e) => e.seal(doc.text().as_bytes()).ok(),
        None => Some(doc.text()),
    }
}

/// The session would have nothing worth bringing back.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_empty(app: &App) -> bool {
    // (what the text is does not matter)
    let some = |doc: &Document| if doc.len_chars() == 0 { "" } else { " " }.to_owned();
    app.session.waiting.is_empty() && snapshot_with(app, some).0.is_empty()
}

/// The kept text of `t` opens with a password only.
fn is_sealed(t: &TabState) -> bool {
    let Some(text) = &t.text else {
        return false;
    };
    // (a damaged session does not tell)
    let recovered = t.name.is_none() && t.untitled.starts_with("recovered ");
    t.protected.is_some() || (recovered && nex_core::age::is_armored(text.as_bytes()))
}

/// The unsaved documents whose password was not entered yet.
pub fn sealed(app: &App) -> impl Iterator<Item = &TabState> {
    app.session.waiting.iter().filter(|t| is_sealed(t))
}

pub fn waits_for_password(app: &App) -> bool {
    sealed(app).next().is_some()
}

/// `t` waits in the session until its password is entered.
fn wait_for_password(app: &mut App, t: &TabState) {
    if !app.session.waiting.contains(t) {
        app.session.waiting.push(t.clone());
    }
    crate::encryption::queue_kept(app, t.clone());
}

/// The text of `t` cannot be read in this run. The session keeps it as a
/// document of its own, beside its file, for the next start.
#[cfg(not(target_arch = "wasm32"))]
pub fn wait_for_text(app: &mut App, t: TabState) {
    let untitled = match &t.name {
        Some(name) => name.rsplit(['/', '\\']).next().unwrap_or(name).to_owned(),
        None => t.untitled.clone(),
    };
    app.session.waiting.push(TabState {
        name: None,
        untitled,
        clone_of: None,
        sync: None,
        disk: None,
        dirty: true,
        ..t
    });
    app.session.stored = None;
}

/// The user gives up the unsaved text of `t`.
pub fn forget_sealed(app: &mut App, t: &TabState) {
    app.session.waiting.retain(|w| w != t);
    // written again without it
    app.session.stored = None;
}

/// Opens `t`, whose kept text was opened: `plain` with `encryption`. Beside
/// its file, when that is open already, it is a document of its own.
pub fn open_sealed(app: &mut App, t: &TabState, plain: Vec<u8>, encryption: nex_core::Encryption) {
    // (its view is a number of the layout there is)
    let layout = layout(app).1;
    app.session.waiting.retain(|w| w != t);
    app.session.stored = None;
    let is_open = app
        .tabs
        .iter()
        .any(|x| x.doc.path.is_some() && x.doc.path.as_deref() == t.name.as_deref().map(Path::new));
    let t = match without_file(t).filter(|_| is_open) {
        Some(own) => own,
        None => t.clone(),
    };
    let session = Session {
        tabs: vec![t],
        layout,
        ..Default::default()
    };
    let mut files = Files {
        unlocked: Some((String::from_utf8_lossy(&plain).into_owned(), encryption)),
        ..Default::default()
    };
    let (_, new) = open_tabs(app, &session, How::Beside, &mut files, &|_| false);
    let index = |id: u64| app.tabs.iter().position(|t| t.id == id);
    if let Some(i) = new.first().and_then(|(_, id)| index(*id)) {
        app.activate(i);
    }
}

/// The same with another text for each document, and the index in `app.tabs`
/// of each tab.
fn snapshot_with(app: &App, text_of: impl FnMut(&Document) -> String) -> (Session, Vec<usize>) {
    let (mut tabs, active) = snapshot_tabs(app, text_of);
    let (numbers, layout) = layout(app);
    for (i, t) in &mut tabs {
        let view = app.tabs[*i].split.view;
        t.view = numbers.iter().find(|x| x.0 == view).map_or(0, |x| x.1);
    }
    let places = tabs.iter().map(|(i, _)| *i).collect();
    let session = Session {
        id: app.session.id.clone(),
        updated_ms: now_ms(),
        open: true,
        active,
        tabs: tabs.into_iter().map(|(_, t)| t).collect(),
        byte_offsets: false,
        folders: own_folders(app),
        layout,
        workspace: app.saved_workspaces.current().map(str::to_owned),
    };
    (session, places)
}

/// The files that are open and the views, for a saved workspace
/// (crate::saved_workspaces): no text, and nothing of the documents without
/// a file.
pub fn of_files(app: &App) -> Session {
    // (it has no texts)
    let (session, _) = snapshot_with(app, |_| String::new());
    let waiting = app.session.waiting.iter().map(|t| TabState {
        clone_of: None,
        ..t.clone()
    });
    let all: Vec<TabState> = session.tabs.into_iter().chain(waiting).collect();
    let files: Vec<usize> = (0..all.len()).filter(|&i| all[i].name.is_some()).collect();
    let place = |i: usize| files.iter().position(|f| *f == i);
    let tabs = files.iter().map(|&i| TabState {
        text: None,
        dirty: false,
        sync: None,
        disk: None,
        part: None,
        text_file: None,
        history: Vec::new(),
        protected: None,
        clone_of: all[i].clone_of.and_then(place),
        ..all[i].clone()
    });
    Session {
        active: place(session.active).unwrap_or(files.len()),
        tabs: tabs.collect(),
        layout: session.layout,
        ..Default::default()
    }
}

/// Whether file `name` is still to be opened: it is being read, or the user
/// is asked about it.
pub fn waits_for(app: &App, name: &str) -> bool {
    let mut waiting = app.session.waiting.iter();
    waiting.any(|t| t.name.as_deref() == Some(name))
}

/// Opens the files of `session` ([`of_files`]) in its views, in place of
/// those that are open. What would be lost stays open: unsaved changes and
/// documents without a file. So does a file that is in `session` too.
pub fn switch(app: &mut App, session: &Session) {
    // what waits for an answer belongs to the files before, but for text
    app.session.waiting.retain(|t| t.text.is_some());
    let names: Vec<&str> = (session.tabs.iter())
        .filter_map(|t| t.name.as_deref())
        .collect();
    let goes = |app: &App, i: usize| {
        let tab = &app.tabs[i];
        // the clones, whose documents stay with their twins
        if tab.split.shadow {
            return true;
        }
        if tab.doc.is_dirty()
            || crate::saving::of_tab(app, i)
            || crate::huge_view::saving(app, i)
            || crate::collab::kept_elsewhere(app, i)
        {
            return false;
        }
        match &tab.doc.path {
            Some(path) => {
                let again = names.iter().any(|n| Path::new(n) == path);
                // (the browser may not give a file twice)
                !again && !(crate::platform::IS_WEB && !nex_core::fs::is_file(path))
            }
            None => {
                is_blank(tab)
                    && !crate::folder_compare::is_view(app, tab.id)
                    && !crate::help::is_view(app, tab.id)
            }
        }
    };
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    for shadows in [true, false] {
        for id in &ids {
            let i = app.tabs.iter().position(|t| t.id == *id);
            if i.is_some_and(|i| app.tabs[i].split.shadow == shadows && goes(app, i)) {
                app.remove_tab(*id);
            }
        }
    }
    crate::views::join_all(app);
    open(app, session, How::Switch);
}

/// How the views share the editor area, with the places of the documents
/// that are still to come, and the number of each view.
fn layout(
    app: &App,
) -> (
    Vec<(crate::views::ViewId, usize)>,
    Option<nex_session::Layout>,
) {
    let late: Vec<usize> = app.session.waiting.iter().map(|t| t.view).collect();
    crate::views::stored(app, &late)
}

/// From now on this window's folders are its own.
#[cfg(not(target_arch = "wasm32"))]
pub fn keep_own_folders(app: &mut App) {
    if app.session.shared_folders.is_none() {
        app.session.shared_folders = Some(crate::config::folders_value(app));
    }
}

/// The window's folders, when they are its own.
fn own_folders(app: &App) -> Option<Vec<String>> {
    app.session.shared_folders.as_ref()?;
    let folders = app.panels.folders.iter();
    Some(folders.map(|p| p.display().to_string()).collect())
}

/// Brings back the folders of a window that has its own.
#[cfg(not(target_arch = "wasm32"))]
pub fn restore_folders(app: &mut App, session: &Session) {
    crate::saved_workspaces::resume(app, session.workspace.as_deref());
    if let Some(folders) = &session.folders {
        keep_own_folders(app);
        app.panels.folders = folders
            .iter()
            .map(std::path::PathBuf::from)
            // (kept while its drive does not answer)
            .filter(|p| crate::drives::is_dir(p) != Some(false))
            .collect();
    }
}

/// File > Save Session: the open files as Notepad++'s `session.xml`.
/// Documents without a file are left out, as in Notepad++.
pub fn to_npp_xml(app: &App) -> String {
    // (it has no texts)
    let (tabs, active) = snapshot_tabs(app, |_| String::new());
    let focused = tabs.get(active).map(|(i, _)| *i);
    let mut session = Session::default();
    for (i, mut t) in tabs {
        if t.name.is_none() {
            continue;
        }
        if Some(i) == focused {
            session.active = session.tabs.len();
        }
        let doc = &app.tabs[crate::views::document_index(app, i)].doc;
        if !doc.is_outside() {
            t.caret = doc.char_to_offset(t.caret.min(doc.len_chars()));
            t.anchor = t.anchor.map(|a| doc.char_to_offset(a.min(doc.len_chars())));
        }
        t.lang = Some(crate::lsp::language_of(app, i).short_name.to_owned());
        t.clone_of = None;
        session.tabs.push(t);
    }
    nex_session::npp::to_xml(&session, app.settings.word_wrap)
}

/// File > Load Session (and `-openSession`): opens the files of a
/// Notepad++ `session.xml` next to the open ones. None when `xml` is not a
/// session; else how many of its documents are open.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn load_npp_xml(app: &mut App, xml: &str) -> Option<usize> {
    let session = nex_session::npp::from_xml(xml, read_backup)?;
    Some(open(app, &session, How::Beside))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_backup(path: &str) -> Option<String> {
    let bytes = crate::drives::read(Path::new(path))?;
    Some(Document::from_bytes(&bytes).text())
}

#[cfg(target_arch = "wasm32")]
fn read_backup(_path: &str) -> Option<String> {
    None
}

/// The files of a session, as they were read.
#[derive(Default)]
struct Files {
    read: HashMap<PathBuf, Read>,
    /// The text of the one tab that is opened, and its password: the session
    /// has it encrypted.
    unlocked: Option<(String, nex_core::Encryption)>,
}

impl Files {
    /// No password was entered for what is to be opened.
    fn is_shut(&self) -> bool {
        self.unlocked.is_none()
    }

    /// Asks for the password of a protected file. True when `name` waits for
    /// it.
    fn is_locked(&mut self, app: &mut App, name: &Path) -> bool {
        match self.read.remove(name) {
            Some(Read {
                what: What::Locked(bytes),
                ..
            }) => {
                crate::encryption::queue(app, name.to_path_buf(), bytes);
                true
            }
            Some(read) => {
                self.read.insert(name.to_path_buf(), read);
                false
            }
            None => false,
        }
    }

    /// The document of a file, which is read now if it was not before.
    fn document(&mut self, app: &App, name: &Path) -> std::io::Result<Document> {
        let read = self.read.remove(name);
        let mut read = read.unwrap_or_else(|| {
            crate::opening::read(&crate::opening::asked(app, name, Why::Session))
        });
        read.learn(app);
        match read.what {
            What::Text(doc) | What::Notebook(doc) => doc,
            _ => Err(std::io::ErrorKind::PermissionDenied.into()),
        }
    }
}

/// The document of a session's tab; none for a file that can no longer
/// be read (unless Preferences > Backup keeps it).
///
/// `files` are those that were read.
fn doc_of(app: &App, t: &TabState, files: &mut Files) -> Option<Document> {
    let mut doc = match (&t.text, &t.name) {
        (Some(text), _) => {
            let unlocked = files.unlocked.take();
            let mut doc = Document::from_text(unlocked.as_ref().map_or(text, |(plain, _)| plain));
            if let Some((_, encryption)) = unlocked {
                doc.restore_encryption(encryption);
            }
            doc.encoding = encoding_from(&t.encoding);
            doc.path = t.name.as_ref().map(PathBuf::from);
            match &t.name {
                Some(_) => crate::repl::restored(&mut doc),
                None => crate::repl::without_file(&mut doc, &t.untitled),
            }
            crate::csv_view::excel::restored(&mut doc, t.part.as_deref());
            if t.dirty {
                doc.mark_restored_unsaved();
            }
            doc
        }
        (None, Some(name)) => match files.document(app, std::path::Path::new(name)) {
            Ok(doc) => doc,
            // Preferences > Backup: "Remember inaccessible files from
            // past session"
            // (never for a password-protected file: an empty document
            // would be saved over it)
            Err(e)
                if e.kind() != std::io::ErrorKind::PermissionDenied
                    && crate::file_prefs::keep_absent_files(app) =>
            {
                let mut doc = Document::new();
                doc.path = Some(PathBuf::from(name));
                doc
            }
            Err(_) => return None,
        },
        (None, None) => Document::new(),
    };
    if let Some(eol) = eol_from(&t.eol) {
        doc.eol = eol;
    }
    Some(doc)
}

fn push(app: &mut App, doc: Document, untitled: String, sync: Option<String>) {
    app.push_tab(doc, untitled);
    if let (Some(sync), Some(tab)) = (sync, app.tabs.last()) {
        let id = tab.id;
        app.cloud.restore(id, &sync);
    }
}

/// A position of a session in tab `i`'s document, as a char index.
fn position(app: &App, i: usize, pos: usize, bytes: bool) -> usize {
    let doc = &app.tabs[i].doc;
    if bytes {
        doc.byte_to_pos(pos)
    } else {
        pos.min(doc.len_chars())
    }
}

/// Gives tab `i` the state of a session's tab: selection, first line
/// shown, language, bookmarks, folds, read-only, pin, colour and RTL.
fn apply_state(app: &mut App, i: usize, t: &TabState, bytes: bool) {
    let shadow = app.tabs[i].split.shadow;
    if app.tabs[i].doc.is_outside() {
        let (caret, anchor) = (t.caret as u64, t.anchor.unwrap_or(t.caret) as u64);
        crate::huge_view::place(app, i, crate::huge_view::Place::Select(anchor, caret));
    } else if !shadow {
        let caret = position(app, i, t.caret, bytes);
        let anchor = t.anchor.map_or(caret, |a| position(app, i, a, bytes));
        let doc = &mut app.tabs[i].doc;
        doc.select(anchor, caret);
        let lines = doc.len_lines();
        for &line in t.marks.iter().filter(|&&l| l < lines) {
            if !doc.has_bookmark(line) {
                doc.toggle_bookmark(line);
            }
        }
        for &line in &t.folds {
            doc.set_folded(line, true);
        }
    }
    let lang = match &t.lang {
        Some(name) if bytes => {
            lang_from_menu(app, name).filter(|l| !std::ptr::eq(*l, crate::lsp::language_of(app, i)))
        }
        Some(key) => lang_from_key(key),
        None => None,
    };
    if let Some(l) = lang {
        let id = app.tabs[i].id;
        app.lsp.chosen.insert(id, l);
    }
    let tab = &mut app.tabs[i];
    if t.first_line > 0 {
        tab.view.scroll_to_line = Some(t.first_line);
        // until the tab is drawn, the session keeps its first line
        tab.view.visible_lines = (t.first_line, t.first_line);
    }
    tab.view.read_only |= t.read_only;
    tab.view.rtl = t.rtl;
    if t.colour.is_some() {
        tab.colour = t.colour;
    }
    tab.pinned |= t.pinned;
    if let (Some(_), Some(disk), Some(path)) = (&t.text, t.disk, tab.doc.path.clone()) {
        let id = tab.id;
        if t.dirty {
            app.watch.restored(id, path, disk);
        } else {
            app.watch.restored_clean(id, path, disk);
        }
    }
    if let Some(names) = &t.shown_as {
        crate::shown_as::restore(app, i, names);
    }
    if !shadow {
        crate::undo_history::opened(app, i, &t.history);
    }
}

/// Unsaved text of a file that is not to be opened (Network Path Warning):
/// a document of its own, or it would be lost.
fn without_file(t: &TabState) -> Option<TabState> {
    let name = t.name.as_deref()?;
    (t.dirty && t.text.is_some()).then(|| TabState {
        name: None,
        untitled: name.rsplit(['/', '\\']).next().unwrap_or(name).to_owned(),
        sync: None,
        disk: None,
        ..t.clone()
    })
}

/// Replaces the open documents with those of `session`. A file that can no
/// longer be read is left out, as in Notepad++. Returns false, and changes
/// nothing, when no document of the session could be brought back.
///
/// A file on a network share asks first (the Network Path Warning): it
/// comes back after the others once the user agrees.
pub fn apply(app: &mut App, session: &Session) -> bool {
    open(app, session, How::Replace) > 0
}

/// The file of a session's tab as the paths of tabs are written: older
/// versions wrote `\\?\C:\x`.
fn plain_name(t: &mut TabState) {
    if let Some(name) = &mut t.name {
        let path = nex_core::fs::plain(PathBuf::from(&*name));
        *name = path.display().to_string();
    }
}

/// Where the documents of a session go.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// In place of the open ones, if any of them can be opened.
    Replace,
    /// Next to the open ones: a file already open keeps its tab and takes
    /// the session's state.
    Beside,
    /// The same, but the views become those of the session, and a file
    /// already open goes to its place there.
    Switch,
}

/// Opens the documents of `session` in their views, with their state.
/// Returns how many documents are open.
fn open(app: &mut App, session: &Session, how: How) -> usize {
    let mut session = session.clone();
    session.tabs.iter_mut().for_each(plain_name);
    let session = &session;
    for t in &session.tabs {
        if let (Some(name), Some(shown_as)) = (&t.name, &t.shown_as) {
            crate::shown_as::before_reading(app, Path::new(name), shown_as);
        }
    }
    // the files are read at once, those there is no question about
    let names = (session.tabs.iter())
        .filter(|t| t.text.is_none())
        .filter_map(|t| t.name.as_deref())
        .filter(|n| {
            matches!(
                crate::netpath::verdict(n, false),
                crate::netpath::Verdict::Load
            )
        })
        .map(PathBuf::from)
        .collect();
    let mut reading = crate::opening::session(app, names);
    let mut files = Files {
        read: std::mem::take(&mut reading.read),
        ..Default::default()
    };
    let is_late = |p: &Path| reading.is_late(p);
    let (count, ids) = open_tabs(app, session, how, &mut files, &is_late);
    // those that take long come one by one, to their places
    let tabs = Rc::new(RefCell::new(ids));
    let session = Rc::new(session.clone());
    crate::opening::later(app, reading, |_| {
        let (tabs, session) = (tabs.clone(), session.clone());
        Box::new(move |app, read| came_late(app, &session, &mut tabs.borrow_mut(), read))
    });
    count
}

/// The documents of the session that are not open yet.
#[cfg(test)]
pub fn late(app: &App) -> Vec<TabState> {
    app.session.waiting.clone()
}

/// All that is open is the empty document that gives way to those of the
/// session, which are still being read.
pub fn is_coming(app: &App) -> bool {
    !app.session.waiting.is_empty()
        && crate::opening::any(app)
        && matches!(&app.tabs[..], [tab] if is_blank(tab) && !tab.doc.is_dirty())
}

/// A file of `session` is there after all: its document opens (and its clone,
/// if it has one) among the `tabs` of the others.
fn came_late(app: &mut App, session: &Session, tabs: &mut Vec<(usize, u64)>, read: Read) {
    let is_it = |t: &TabState| {
        t.text.is_none() && t.name.as_deref().map(Path::new) == Some(read.path.as_path())
    };
    let came: Vec<usize> = (0..session.tabs.len())
        .filter(|k| is_it(&session.tabs[*k]))
        .collect();
    let place = |k: usize| came.iter().position(|c| *c == k);
    let own: Vec<TabState> = came
        .iter()
        .map(|k| {
            let t = session.tabs[*k].clone();
            app.session.waiting.retain(|w| *w != t);
            TabState {
                clone_of: t.clone_of.and_then(place),
                ..t
            }
        })
        .collect();
    let part = Session {
        active: place(session.active).unwrap_or(usize::MAX),
        tabs: own,
        byte_offsets: session.byte_offsets,
        layout: session.layout.clone(),
        ..Default::default()
    };
    let waited_for = crate::opening::is_waited_for(app);
    let back = app.tabs.get(app.active).map(|t| t.id);
    let mut files = Files {
        read: HashMap::from([(read.path.clone(), read)]),
        ..Default::default()
    };
    let (_, new) = open_tabs(app, &part, How::Beside, &mut files, &|_| false);
    for (n, id) in new {
        put_in_order(app, tabs, came[n], id);
        tabs.push((came[n], id));
    }
    // the document that was in front in the session comes in front
    if let Some(back) = back.filter(|_| !(waited_for && part.active < came.len())) {
        crate::opening::go_back(app, back);
    }
    if waited_for {
        crate::opening::still_here(app);
    }
}

/// Moves tab `id`, number `k` of a session, next to those of `tabs` that
/// were beside it there.
fn put_in_order(app: &mut App, tabs: &[(usize, u64)], k: usize, id: u64) {
    let index = |id: u64| app.tabs.iter().position(|t| t.id == id);
    let Some(from) = index(id) else {
        return;
    };
    let others = tabs
        .iter()
        .filter(|(_, other)| *other != id)
        .filter_map(|(n, other)| Some((*n, index(*other)?)))
        .filter(|(_, i)| app.tabs[*i].pinned == app.tabs[from].pinned);
    let before = others.clone().filter(|(n, _)| *n < k).max();
    let to = match (before, others.filter(|(n, _)| *n > k).min()) {
        (Some((_, i)), _) if i < from => i + 1,
        (Some((_, i)), _) => i,
        (None, Some((_, i))) if i < from => i,
        (None, Some((_, i))) => i - 1,
        (None, None) => return,
    };
    app.move_tab(from, to);
}

/// Opens the document of one tab of a session after the others. `planned`:
/// the session has a layout, where the tab has its place.
fn add(app: &mut App, t: &TabState, mut files: Files, bytes: bool, planned: bool) {
    if is_sealed(t) {
        return wait_for_password(app, t);
    }
    if let (Some(name), None) = (&t.name, &t.text) {
        if files.is_locked(app, Path::new(name)) {
            return;
        }
    }
    if let Some(doc) = doc_of(app, t, &mut files) {
        push(app, doc, t.untitled.clone(), t.sync.clone());
        let i = app.tabs.len() - 1;
        apply_state(app, i, t, bytes);
        if planned {
            let id = app.tabs[i].id;
            crate::views::restore(app, &[(id, t.view)], &[], id, true);
        }
    }
}

/// Opens the documents of `session` but for the files that are late: how many
/// there are, and the tabs of those open now, by their place in the session.
fn open_tabs(
    app: &mut App,
    session: &Session,
    how: How,
    files: &mut Files,
    is_late: &dyn Fn(&Path) -> bool,
) -> (usize, Vec<(usize, u64)>) {
    let replace = how == How::Replace;
    let bytes = session.byte_offsets;
    let planned = session.layout.is_some();
    // a tab that can show its twin's document waits for it
    let is_clone = |t: &TabState| {
        t.clone_of.is_some_and(|j| {
            session
                .tabs
                .get(j)
                .is_some_and(|twin| twin.clone_of.is_none())
        })
    };
    let mut docs: Vec<(usize, Document)> = Vec::new();
    // tabs open already (adding to the open ones): session index, tab id
    let mut reused: Vec<(usize, u64)> = Vec::new();
    let mut asked = 0;
    for (k, t) in session.tabs.iter().enumerate() {
        if is_clone(t) {
            continue;
        }
        if !replace {
            if let Some(name) = &t.name {
                if let Some(tab) = app.tabs.iter().find(|x| {
                    x.doc.path.as_deref() == Some(std::path::Path::new(name)) && !x.split.shadow
                }) {
                    reused.push((k, tab.id));
                    continue;
                }
            }
        }
        if let Some(name) = &t.name {
            match crate::netpath::verdict(name, false) {
                crate::netpath::Verdict::Load => {}
                crate::netpath::Verdict::Skip => {
                    let own = without_file(t);
                    if let Some(own) = own.as_ref().filter(|t| is_sealed(t) && files.is_shut()) {
                        wait_for_password(app, own);
                        asked += 1;
                    } else if let Some(doc) = own.and_then(|t| doc_of(app, &t, files)) {
                        docs.push((k, doc));
                    }
                    continue;
                }
                crate::netpath::Verdict::Ask => {
                    let t = t.clone();
                    app.session.waiting.push(t.clone());
                    crate::netpath::ask(
                        name,
                        crate::netpath::Origin::Session,
                        move |app, _, load| {
                            app.session.waiting.retain(|w| *w != t);
                            let t = match load {
                                true => t.clone(),
                                false => match without_file(&t) {
                                    Some(t) => t,
                                    None => return,
                                },
                            };
                            let path = match (&t.name, &t.text) {
                                (Some(name), None) => PathBuf::from(name),
                                _ => return add(app, &t, Files::default(), bytes, planned),
                            };
                            app.session.waiting.push(t.clone());
                            crate::opening::read_then(app, &path, Why::Session, move |app, it| {
                                app.session.waiting.retain(|w| *w != t);
                                let files = Files {
                                    read: HashMap::from([(it.path.clone(), it)]),
                                    ..Default::default()
                                };
                                add(app, &t, files, bytes, planned);
                            });
                        },
                    );
                    asked += 1;
                    continue;
                }
            }
        }
        if is_sealed(t) && files.is_shut() {
            wait_for_password(app, t);
            asked += 1;
            continue;
        }
        // a password-protected file asks for its password
        if let (Some(name), None) = (&t.name, &t.text) {
            if is_late(Path::new(name)) {
                app.session.waiting.push(t.clone());
                asked += 1;
                continue;
            }
            if files.is_locked(app, Path::new(name)) {
                continue;
            }
        }
        if let Some(doc) = doc_of(app, t, files) {
            docs.push((k, doc));
        }
    }
    // a clone whose twin did not open opens on its own
    let opened: Vec<usize> = docs
        .iter()
        .map(|(k, _)| *k)
        .chain(reused.iter().map(|(k, _)| *k))
        .collect();
    let mut clones = Vec::new();
    for (k, t) in session.tabs.iter().enumerate().filter(|(_, t)| is_clone(t)) {
        match t.clone_of.filter(|j| opened.contains(j)) {
            Some(j) => clones.push((k, j)),
            None if t.text.is_none() && t.name.as_ref().is_some_and(|n| is_late(Path::new(n))) => {
                app.session.waiting.push(t.clone());
            }
            // its document waits for the password
            None if t.clone_of.is_some_and(|j| is_sealed(&session.tabs[j])) => {}
            None => {
                if let Some(doc) = doc_of(app, t, files) {
                    docs.push((k, doc));
                }
            }
        }
    }
    if how != How::Beside {
        // (also when all of the documents come later)
        crate::views::lay_out(app, session.layout.as_ref());
    }
    if docs.is_empty() && reused.is_empty() {
        return (asked, Vec::new());
    }
    // an untouched "new 1" alone gives way
    let blank = app.tabs.len() == 1
        && app.tabs[0].doc.path.is_none()
        && !app.tabs[0].doc.is_dirty()
        && app.tabs[0].doc.len_chars() == 0;
    if replace || blank {
        app.tabs.clear();
    }
    if replace && planned {
        app.views.layout = crate::views::Layout::View(crate::views::MAIN);
    }
    let start = match how {
        How::Switch => 0,
        _ => app.tabs.len(),
    };
    // session index of each tab
    let mut ids: Vec<(usize, u64)> = reused.clone();
    for (k, doc) in docs {
        let t = &session.tabs[k];
        let untitled = match without_file(t).filter(|_| doc.path.is_none()) {
            Some(own) => own.untitled,
            None => t.untitled.clone(),
        };
        push(app, doc, untitled, t.sync.clone());
        let id = app.tabs[app.tabs.len() - 1].id;
        ids.push((k, id));
    }
    for (k, j) in clones {
        let Some(&(_, twin)) = ids.iter().find(|(x, _)| *x == j) else {
            continue;
        };
        let Some(r) = app.tabs.iter().position(|t| t.id == twin) else {
            continue;
        };
        // an open document that has a clone keeps it: with another one, the
        // first would be left with an empty stand-in
        let clone = app.tabs[r].split.twin;
        if let Some(clone) = clone.filter(|c| app.tabs.iter().any(|t| t.id == *c)) {
            ids.push((k, clone));
            // it stays in its view
            reused.push((k, clone));
            continue;
        }
        let t = &session.tabs[k];
        let mut stand_in = Document::new();
        stand_in.path = app.tabs[r].doc.path.clone();
        stand_in.encoding = app.tabs[r].doc.encoding;
        let untitled = app.tabs[r].untitled.clone();
        let caret = position(app, r, t.caret, bytes);
        let anchor = t.anchor.map_or(caret, |a| position(app, r, a, bytes));
        app.push_tab(stand_in, untitled);
        let c = app.tabs.len() - 1;
        let id = app.tabs[c].id;
        app.tabs[c].split = crate::views::TabView {
            view: crate::views::MAIN,
            twin: Some(twin),
            shadow: true,
            saved_sel: Some(Selection { anchor, caret }),
        };
        app.tabs[r].split.twin = Some(id);
        ids.push((k, id));
    }
    // the new tabs in the session's order
    let order = |id: u64| {
        ids.iter()
            .find(|(_, x)| *x == id)
            .map_or(usize::MAX, |(k, _)| *k)
    };
    app.tabs[start..].sort_by_key(|t| order(t.id));
    for &(k, id) in &ids {
        if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
            apply_state(app, i, &session.tabs[k], bytes);
        }
    }
    // pinned tabs first
    app.tabs.sort_by_key(|t| !t.pinned);
    let new: Vec<(u64, usize)> = ids
        .iter()
        .filter(|(_, id)| how == How::Switch || !reused.iter().any(|(_, r)| r == id))
        .map(|&(k, id)| (id, session.tabs[k].view))
        .collect();
    let shown: Vec<u64> = ids
        .iter()
        .filter(|(k, _)| session.tabs[*k].shown)
        .map(|(_, id)| *id)
        .collect();
    let focus = ids
        .iter()
        .find(|(k, _)| *k == session.active)
        .or_else(|| ids.iter().find(|(k, _)| session.tabs[*k].shown))
        .or(ids.first())
        .map_or(0, |(_, id)| *id);
    crate::views::restore(app, &new, &shown, focus, planned);
    if replace {
        app.session.id = session.id.clone();
    }
    (ids.len() + asked, ids)
}

fn print(app: &App) -> Vec<Print> {
    (0..app.tabs.len())
        .map(|i| {
            let t = &app.tabs[i];
            let d = &t.doc;
            Print {
                id: t.id,
                revision: d.revision(),
                place: (d.sel.caret, d.sel.anchor, t.view.visible_lines.0),
                history: match crate::undo_history::is_kept(app, i) {
                    true => (d.can_undo(), d.can_redo()),
                    false => (false, false),
                },
                meta: Meta {
                    dirty: d.is_dirty(),
                    path: d.path.clone(),
                    encoding: d.encoding,
                    eol: d.eol as u8,
                    sync: app.cloud.doc_id(t.id).map(str::to_owned),
                    lang: chosen(app, i).map(|l| l.name),
                    encryption: d.encryption().map(|e| e.id()),
                    marks: d.bookmarks().collect(),
                    folds: d.folded_lines().into_iter().collect(),
                    view: (
                        crate::views::view_of(app, i),
                        crate::views::is_shown(app, i),
                        t.split.shadow,
                    ),
                    flags: (t.view.read_only, t.pinned, t.colour, t.view.rtl),
                    shown_as: crate::shown_as::of(app, i),
                    disk: crate::platform::IS_WEB
                        .then(|| app.watch.stamp(t.id))
                        .flatten(),
                },
            }
        })
        .collect()
}

/// Stores the session a moment after it stops changing. Returns true when
/// what is on screen is stored.
pub fn autosave(app: &mut App, ctx: &egui::Context) -> bool {
    if !app.session.persist {
        return false;
    }
    let now = ctx.input(|i| i.time);
    settle(app, ctx, now);
    if app.session.underway {
        look_again(ctx);
        return false;
    }
    let print = print(app);
    let same_window = own_folders(app) == app.session.stored_folders
        && layout(app).1 == app.session.stored_layout
        && app.saved_workspaces.current() == app.session.stored_workspace.as_deref();
    let state = &mut app.session;
    let text = print.iter().map(|p| (p.id, p.revision));
    if !text.clone().eq(state.text.0.iter().copied()) {
        state.text = (text.clone().collect(), now);
    }
    if same_window && state.stored.as_ref() == Some(&(print.clone(), app.active)) {
        state.changed_at = None;
        if !state.failed || now < state.retry_at {
            if state.failed {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(RETRY));
            }
            return !state.failed;
        }
    }
    // Preferences > Backup: unsaved text is stored every N seconds; a tab
    // opened, closed or saved is stored right away
    let text_only = same_window
        && state.stored.as_ref().is_some_and(|(old, active)| {
            *active == app.active
                && old.len() == print.len()
                && old
                    .iter()
                    .zip(&print)
                    .all(|(a, b)| a.id == b.id && a.meta == b.meta)
        });
    let wait = if text_only && !crate::platform::IS_WEB {
        crate::file_prefs::snapshot_seconds(app).max(QUIET)
    } else if crate::platform::IS_WEB {
        // large documents are stored less often, not to slow down the typing
        (app.session.cost * 20.0).clamp(QUIET, 10.0)
    } else {
        QUIET
    };
    let state = &mut app.session;
    let since = *state.changed_at.get_or_insert(now);
    // unsaved text waits for a pause in the typing only
    let new_text = state
        .stored
        .as_ref()
        .is_some_and(|(old, _)| !text.eq(old.iter().map(|p| (p.id, p.revision))));
    let mut left = wait - (now - since);
    if new_text && state.cost < QUICK {
        left = left.min(PAUSE - (now - state.text.1));
    }
    if state.failed {
        left = state.retry_at - now;
    }
    if state.stored.is_some() && left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        return false;
    }
    begin(app, print, new_text);
    settle(app, ctx, now);
    if app.session.underway {
        look_again(ctx);
    }
    !app.session.failed && !app.session.underway
}

/// While the session is being written on another thread: a frame soon, to
/// see how that went. The browser says so itself.
fn look_again(ctx: &egui::Context) {
    if !crate::platform::IS_WEB {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Writes the session, which is `print` now.
fn begin(app: &mut App, print: Vec<Print>, new_text: bool) {
    let begun = crate::startup::uptime();
    let end = store_open(app);
    let folders = own_folders(app);
    let layout = layout(app).1;
    let workspace = app.saved_workspaces.current().map(str::to_owned);
    app.saved_workspaces.touch();
    let state = &mut app.session;
    state.stored_workspace = workspace;
    state.stored_folders = folders;
    state.stored_layout = layout;
    state.with_text = new_text || state.stored.is_none();
    if state.with_text {
        state.cost = (crate::startup::uptime() - begun).as_secs_f64();
    }
    state.stored = Some((print, app.active));
    state.changed_at = None;
    state.underway = true;
    state.ended = end;
}

/// Takes note of how the last write went, once it is known.
fn settle(app: &mut App, ctx: &egui::Context, now: f64) {
    let state = &mut app.session;
    if !state.underway {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(written) = state.desktop.written() {
        state.ended = Some(written.ok);
        if state.with_text {
            state.cost = written.seconds;
        }
    }
    #[cfg(target_arch = "wasm32")]
    if let (None, Some(outcome)) = (state.ended, web_store::outcome()) {
        use web_store::Outcome;
        if outcome == Outcome::Again {
            state.underway = false;
            state.stored = None;
            return;
        }
        state.ended = Some(outcome == Outcome::Stored);
    }
    let Some(ok) = state.ended.take() else {
        return;
    };
    state.underway = false;
    state.retry_at = now + RETRY;
    let first_failure = !ok && !state.failed;
    let stored_again = ok && state.failed;
    state.failed = !ok;
    if first_failure {
        let text = if crate::platform::IS_WEB {
            "Save your documents: they do not fit in this browser's storage"
        } else {
            "The session could not be stored (is the disk full?): save your documents, or they will not come back after a restart"
        };
        app.notify(ctx, text);
    } else if stored_again {
        app.notify(ctx, "The session is stored again");
    }
}

/// The page is hidden or closed: stores right away what is not stored yet,
/// as no frame may be drawn any more. Returns true when all of it is stored.
#[cfg(target_arch = "wasm32")]
pub fn flush(app: &mut App, ctx: &egui::Context) -> bool {
    if !app.session.persist {
        return false;
    }
    let now = ctx.input(|i| i.time);
    settle(app, ctx, now);
    let print = print(app);
    if app.session.stored.as_ref() != Some(&(print.clone(), app.active))
        || layout(app).1 != app.session.stored_layout
        || app.saved_workspaces.current() != app.session.stored_workspace.as_deref()
    {
        begin(app, print, false);
        settle(app, ctx, now);
    }
    !app.session.failed && !app.session.underway
}

/// Waits for the write that is underway, if any. [`settle`] takes note of it.
#[cfg(not(target_arch = "wasm32"))]
pub fn finish_writing(app: &mut App) {
    if let Some(written) = app.session.desktop.finish_writing() {
        app.session.ended = Some(written.ok);
    }
}

/// Every unsaved text gets a new file soon: how they are encrypted changed.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_anew(app: &mut App) {
    finish_writing(app);
    app.session.desktop.forget_texts();
    app.huge.write_anew();
    app.session.stored = None;
    app.session.retry_at = 0.0;
}

/// Writes the session now, and returns when that is done. `open` tells
/// whether the window should come back at the next launch.
#[cfg(not(target_arch = "wasm32"))]
pub fn write(app: &mut App, open: bool) -> bool {
    if !app.session.persist {
        return false;
    }
    finish_writing(app);
    let mut unwritten = unwritten(app);
    unwritten.session.open = open;
    let ok = app.session.desktop.save(unwritten);
    if ok && app.session.underway {
        app.session.ended = Some(true);
    }
    ok
}

/// Writes the session now: whether it is stored for certain.
#[cfg(target_arch = "wasm32")]
pub fn write(app: &mut App, _open: bool) -> bool {
    app.session.persist && store_open(app) == Some(true)
}

/// Writes the session of this open window: whether that went well, or none
/// when only [`settle`] can tell. The text is put together and written on
/// another thread, so that typing in a large document never waits for it.
#[cfg(not(target_arch = "wasm32"))]
fn store_open(app: &mut App) -> Option<bool> {
    let unwritten = unwritten(app);
    let begun = app.session.desktop.save_aside(unwritten);
    (!begun).then_some(false)
}

/// The session as it is now, with the documents that wait for an answer.
#[cfg(not(target_arch = "wasm32"))]
fn unwritten(app: &mut App) -> crate::platform::Unwritten {
    #[cfg(test)]
    crate::uitest::stores(app);
    let mut frozen = Vec::new();
    let (mut session, places) = snapshot_with(app, |doc| {
        let encryption = doc.encryption().cloned();
        let key = encryption.as_ref().map_or(0, |e| e.id());
        let key = (doc.lineage(), doc.revision(), key);
        frozen.push((key, doc.frozen_text(), encryption));
        String::new()
    });
    let with_text = (session.tabs.iter().enumerate()).filter(|(_, t)| t.text.is_some());
    let texts = with_text
        .zip(frozen)
        .map(
            |((tab, _), (key, text, encryption))| crate::platform::UnwrittenText {
                tab,
                key,
                text,
                encryption,
            },
        )
        .collect();
    let mut histories = Vec::new();
    for (t, i) in places.into_iter().enumerate() {
        if session.tabs[t].clone_of.is_some() || !crate::undo_history::is_kept(app, i) {
            continue;
        }
        let tab = &app.tabs[i];
        if let Some(files) = crate::undo_history::waiting(app, tab.id) {
            session.tabs[t].history = files.to_vec();
            continue;
        }
        let host = &app.session.desktop;
        let encryption = tab.doc.encryption().cloned();
        let password = encryption.as_ref().map_or(0, |e| e.id());
        if let Some(parts) =
            (app.tabs[i].doc).history_parts(&|part| host.holds_history(part, password))
        {
            histories.push(crate::platform::UnwrittenHistory {
                tab: t,
                parts,
                encryption,
            });
        }
    }
    session.tabs.extend(app.session.waiting.iter().cloned());
    crate::platform::Unwritten {
        session,
        texts,
        histories,
    }
}

#[cfg(target_arch = "wasm32")]
fn store_open(app: &mut App) -> Option<bool> {
    let waiting = &app.session.waiting;
    if !web_store::usable() {
        let mut session = snapshot(app);
        session.tabs.extend(waiting.iter().cloned());
        return Some(web_store::save_locally(&session));
    }
    // each text is stored on its own, and only when it changed: the session
    // has its key
    let mut fresh: Vec<(String, String)> = Vec::new();
    let mut whole = true;
    let (mut session, _) = snapshot_with(app, |doc| {
        let password = doc.encryption().map_or(0, |e| e.id());
        let key = format!("{}.{}.{password}", doc.lineage(), doc.revision());
        let key = web_store::key(&key);
        if !web_store::holds(&key) {
            match kept_text(doc) {
                Some(text) => fresh.push((key.clone(), text)),
                None => whole = false,
            }
        }
        key
    });
    if !whole {
        return Some(false);
    }
    for (i, t) in waiting.iter().enumerate() {
        let mut t = t.clone();
        t.text = t.text.map(|text| {
            let key = web_store::key(&format!("waiting.{i}"));
            fresh.push((key.clone(), text));
            key
        });
        session.tabs.push(t);
    }
    let blank = waiting.is_empty() && app.tabs.iter().all(is_blank);
    web_store::save(&session, blank, fresh);
    None
}

#[cfg(target_arch = "wasm32")]
pub fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

#[cfg(not(target_arch = "wasm32"))]
pub fn now_ms() -> u64 {
    nex_session::now_ms()
}

/// A new session id.
pub fn new_id() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let mut bytes = [0u8; 8];
        for b in &mut bytes {
            *b = (js_sys::Math::random() * 256.0) as u8;
        }
        nex_session::id_from_bytes(bytes)
    }
    #[cfg(not(target_arch = "wasm32"))]
    nex_session::new_id()
}

/// A document without a file and without text.
fn is_blank(tab: &crate::app::Tab) -> bool {
    tab.doc.path.is_none() && !tab.doc.is_outside() && tab.doc.len_chars() == 0
}

/// The web app: brings back the documents of this tab of the browser. A new
/// tab brings back those of all the tabs that were closed.
#[cfg(target_arch = "wasm32")]
pub fn restore(app: &mut App) {
    let mut sessions = web_store::take_loaded().into_iter();
    let Some(mut first) = sessions.next() else {
        return;
    };
    if first.id.is_empty() {
        first.id = app.session.id.clone();
    }
    crate::saved_workspaces::resume(app, first.workspace.as_deref());
    apply(app, &first);
    app.session.id = first.id;
    let front = app.tabs.get(app.active).map(|t| t.id);
    for session in sessions {
        for t in session.tabs {
            // (the document of a clone comes with its twin)
            if t.clone_of.is_none() {
                bring_along(app, t);
            }
        }
    }
    if let Some(i) = app.tabs.iter().position(|t| Some(t.id) == front) {
        app.activate(i);
    }
}

/// Opens a document of a closed tab of the browser next to those there are.
#[cfg(target_arch = "wasm32")]
fn bring_along(app: &mut App, t: TabState) {
    if is_sealed(&t) {
        let t = TabState {
            sync: None,
            view: 0,
            shown: true,
            ..t
        };
        return wait_for_password(app, &t);
    }
    let text = t.text.clone().unwrap_or_default();
    let open = app.tabs.iter().find(|o| match (&o.doc.path, &t.name) {
        (Some(path), Some(name)) => path.as_path() == Path::new(name),
        (None, None) => o.untitled == t.untitled,
        _ => false,
    });
    let same = open.is_some_and(|o| o.doc.text() == text);
    if same || (t.name.is_none() && text.is_empty()) {
        return;
    }
    let mut t = TabState {
        // the cloud has it in the session of the closed tab
        sync: None,
        view: 0,
        shown: true,
        ..t
    };
    if open.is_some() {
        // another text for the same file: a document of its own
        let name = t.name.take();
        let name = name.as_deref().unwrap_or(&t.untitled);
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_owned();
        let taken = |n: &str| (app.tabs.iter()).any(|o| o.doc.path.is_none() && o.untitled == n);
        t.untitled = (2..)
            .map(|n| format!("{name} ({n})"))
            .find(|n| !taken(n))
            .unwrap_or(name);
        t.dirty = true;
        t.disk = None;
    }
    let session = Session {
        tabs: vec![t],
        ..Default::default()
    };
    self::open(app, &session, How::Beside);
}
