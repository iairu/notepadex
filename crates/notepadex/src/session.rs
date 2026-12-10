//! The session of this window: every open document, saved or not, comes
//! back at the next launch (see the `nex-session` crate for the stored form).
//!
//! * Desktop: `<config dir>/sessions/<id>.json`, one file per window. A
//!   document that is its file unchanged is stored by name and read again
//!   from disk; unsaved text is stored in the session, like Notepad++'s
//!   backup snapshots, so quitting does not ask about unsaved changes.
//! * Web app: the browser's storage, under [`KEY`].
//!
//! The session is written a moment after it stops changing, and right away
//! when the window closes.

use crate::app::App;
use nex_core::{Document, Encoding, Eol};
use nex_session::{Session, TabState};
use std::path::PathBuf;

/// Where the web app keeps its session.
#[cfg(target_arch = "wasm32")]
pub const KEY: &str = "notepadex.session.v1";

/// Seconds without a change before the session is written.
const QUIET: f64 = 0.5;

/// What tells a document's stored state from its current one: tab id,
/// revision, dirty flag, name, encoding, line ending, caret and sync id.
type Print = (
    u64,
    u64,
    bool,
    Option<PathBuf>,
    Encoding,
    u8,
    usize,
    Option<String>,
);

/// The session of this window and what was last written of it.
pub struct Local {
    /// The session id; Dropbox sync uses the same id in the cloud.
    pub id: String,
    /// False with `-nosession`: nothing is read or written.
    pub persist: bool,
    stored: Option<(Vec<Print>, usize)>,
    /// Time of the last change that is not stored yet.
    changed_at: Option<f64>,
    /// The last write failed.
    failed: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub desktop: crate::platform::SessionHost,
}

impl Local {
    pub fn new(id: String) -> Local {
        Local {
            id,
            persist: true,
            stored: None,
            changed_at: None,
            failed: false,
            #[cfg(not(target_arch = "wasm32"))]
            desktop: Default::default(),
        }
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

/// The open documents as a session.
pub fn snapshot(app: &App) -> Session {
    // Preferences > Backup: without the snapshot only the files are kept
    let snapshot = crate::file_prefs::snapshot_mode(app);
    let tabs = app
        .tabs
        .iter()
        .filter(|t| snapshot || t.doc.path.is_some())
        .map(|t| {
            let dirty = t.doc.is_dirty() && snapshot;
            // In the browser there is no file to read back.
            let keep_text = crate::platform::IS_WEB || dirty || t.doc.path.is_none();
            TabState {
                name: t.doc.path.as_ref().map(|p| p.display().to_string()),
                untitled: t.untitled.clone(),
                text: keep_text.then(|| t.doc.text()),
                encoding: encoding_name(t.doc.encoding),
                eol: eol_name(t.doc.eol).into(),
                dirty,
                caret: t.doc.sel.caret,
                sync: app.cloud.doc_id(t.id).map(str::to_owned),
            }
        })
        .collect();
    Session {
        id: app.session.id.clone(),
        updated_ms: now_ms(),
        open: true,
        active: app.active,
        tabs,
    }
}

/// The document of a session's tab; none for a file that can no longer
/// be read (unless Preferences > Backup keeps it).
fn doc_of(app: &App, t: &TabState) -> Option<Document> {
    let mut doc = match (&t.text, &t.name) {
        (Some(text), _) => {
            let mut doc = Document::from_bytes(text.as_bytes());
            doc.encoding = encoding_from(&t.encoding);
            doc.path = t.name.as_ref().map(PathBuf::from);
            if t.dirty {
                doc.mark_dirty();
            }
            doc
        }
        (None, Some(name)) => match Document::load(std::path::Path::new(name)) {
            Ok(doc) => doc,
            // Preferences > Backup: "Remember inaccessible files from
            // past session"
            Err(_) if crate::file_prefs::keep_absent_files(app) => {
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
    doc.set_caret(t.caret.min(doc.len_chars()), false);
    Some(doc)
}

fn push(app: &mut App, doc: Document, untitled: String, sync: Option<String>) {
    app.push_tab(doc, untitled);
    if let (Some(sync), Some(tab)) = (sync, app.tabs.last()) {
        let id = tab.id;
        app.cloud.restore(id, &sync);
    }
}

/// Replaces the open documents with those of `session`. A file that can no
/// longer be read is left out, as in Notepad++. Returns false, and changes
/// nothing, when no document of the session could be brought back.
///
/// A file on a network share asks first (the Network Path Warning): it
/// comes back after the others once the user agrees.
pub fn apply(app: &mut App, session: &Session) -> bool {
    let mut docs = Vec::new();
    let mut active = 0;
    for (i, t) in session.tabs.iter().enumerate() {
        if let Some(name) = &t.name {
            match crate::netpath::verdict(name, false) {
                crate::netpath::Verdict::Load => {}
                crate::netpath::Verdict::Skip => continue,
                crate::netpath::Verdict::Ask => {
                    let t = t.clone();
                    crate::netpath::ask(
                        name,
                        crate::netpath::Origin::Session,
                        move |app, _, load| {
                            if let Some(doc) = doc_of(app, &t).filter(|_| load) {
                                push(app, doc, t.untitled.clone(), t.sync.clone());
                            }
                        },
                    );
                    continue;
                }
            }
        }
        let Some(doc) = doc_of(app, t) else {
            continue;
        };
        if i <= session.active {
            active = docs.len();
        }
        docs.push((doc, t.untitled.clone(), t.sync.clone()));
    }
    if docs.is_empty() {
        return false;
    }
    app.tabs.clear();
    for (doc, untitled, sync) in docs {
        push(app, doc, untitled, sync);
    }
    app.activate(active.min(app.tabs.len() - 1));
    app.session.id = session.id.clone();
    true
}

fn print(app: &App) -> Vec<Print> {
    app.tabs
        .iter()
        .map(|t| {
            (
                t.id,
                t.doc.revision(),
                t.doc.is_dirty(),
                t.doc.path.clone(),
                t.doc.encoding,
                t.doc.eol as u8,
                t.doc.sel.caret,
                app.cloud.doc_id(t.id).map(str::to_owned),
            )
        })
        .collect()
}

/// Stores the session a moment after it stops changing. Returns true when
/// what is on screen is stored.
pub fn autosave(app: &mut App, ctx: &egui::Context) -> bool {
    if !app.session.persist {
        return false;
    }
    let print = print(app);
    let now = ctx.input(|i| i.time);
    let state = &mut app.session;
    if state.stored.as_ref() == Some(&(print.clone(), app.active)) {
        state.changed_at = None;
        return !state.failed;
    }
    // Preferences > Backup: unsaved text is stored every N seconds; a tab
    // opened, closed or saved is stored right away
    let text_only = state.stored.as_ref().is_some_and(|(old, active)| {
        *active == app.active
            && old.len() == print.len()
            && old.iter().zip(&print).all(|(a, b)| {
                a.0 == b.0 && a.2 == b.2 && a.3 == b.3 && a.4 == b.4 && a.5 == b.5 && a.7 == b.7
            })
    });
    let wait = if text_only && !crate::platform::IS_WEB {
        crate::file_prefs::snapshot_seconds(app).max(QUIET)
    } else {
        QUIET
    };
    let state = &mut app.session;
    let since = *state.changed_at.get_or_insert(now);
    if state.stored.is_some() && now - since < wait {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait - (now - since)));
        return false;
    }
    let ok = write(app, true);
    let state = &mut app.session;
    let first_failure = !ok && !state.failed;
    state.stored = Some((print, app.active));
    state.changed_at = None;
    state.failed = !ok;
    if first_failure {
        let text = if crate::platform::IS_WEB {
            "The open documents are too large for this browser's storage: save them before you leave"
        } else {
            "The session could not be stored: unsaved documents will not come back after a restart"
        };
        app.notify(ctx, text);
    }
    ok
}

/// Writes the session now. `open` tells whether the window should come
/// back at the next launch.
pub fn write(app: &App, open: bool) -> bool {
    if !app.session.persist {
        return false;
    }
    let mut session = snapshot(app);
    session.open = open;
    store(app, &session)
}

#[cfg(target_arch = "wasm32")]
fn store(_app: &App, session: &Session) -> bool {
    crate::platform::storage_set(KEY, &session.to_json())
}

#[cfg(not(target_arch = "wasm32"))]
fn store(app: &App, session: &Session) -> bool {
    app.session.desktop.save(session)
}

#[cfg(target_arch = "wasm32")]
fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> u64 {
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

/// The web app: brings back the documents of the last visit.
#[cfg(target_arch = "wasm32")]
pub fn restore(app: &mut App) {
    let id = app.session.id.clone();
    if let Some(session) =
        crate::platform::storage_get(KEY).and_then(|t| Session::from_json(&t, &id))
    {
        apply(app, &session);
        app.session.id = session.id;
    }
}
