//! The stored session of the web app: every open document, saved or not, is
//! kept in the browser's storage and comes back on the next visit. It plays
//! the part of Notepad++'s `session.xml` and backup snapshots.
//!
//! Stored under the key [`KEY`] as JSON:
//!
//! ```json
//! { "version": 1, "active": 0, "tabs": [
//!   { "name": "notes.txt", "untitled": "", "text": "...", "encoding": "utf8",
//!     "eol": "lf", "dirty": true, "caret": 12, "sync": "0123456789abcdef" } ] }
//! ```
//!
//! `name` is null for a document that was never saved; `untitled` is then
//! its "new 1" tab name. `sync` is the document's id in Dropbox sync, null
//! when it is not synced.

use crate::app::App;
use crate::platform;
use nex_core::{Document, Encoding, Eol};
use serde_json::{json, Value};
use std::path::PathBuf;

pub const KEY: &str = "notepadex.session.v1";

/// Seconds without a change before the session is written.
const QUIET: f64 = 0.4;

/// What tells a document's stored state from its current one: tab id,
/// revision, dirty flag, name, encoding, line ending and sync id.
type Print = (u64, u64, bool, Option<PathBuf>, u8, u8, Option<String>);

/// What the session looked like when it was last stored.
#[derive(Default)]
pub struct Autosave {
    stored: Option<Vec<Print>>,
    stored_active: usize,
    /// Time of the last change that is not stored yet.
    changed_at: Option<f64>,
    /// The browser refused the last write.
    failed: bool,
}

fn encoding_name(e: Encoding) -> &'static str {
    match e {
        Encoding::Ansi => "ansi",
        Encoding::Utf8 => "utf8",
        Encoding::Utf8Bom => "utf8bom",
        Encoding::Utf16BeBom => "utf16be",
        Encoding::Utf16LeBom => "utf16le",
    }
}

fn encoding_from(name: &str) -> Encoding {
    match name {
        "ansi" => Encoding::Ansi,
        "utf8bom" => Encoding::Utf8Bom,
        "utf16be" => Encoding::Utf16BeBom,
        "utf16le" => Encoding::Utf16LeBom,
        _ => Encoding::Utf8,
    }
}

fn eol_name(e: Eol) -> &'static str {
    match e {
        Eol::Windows => "crlf",
        Eol::Unix => "lf",
        Eol::Mac => "cr",
    }
}

fn eol_from(name: &str) -> Eol {
    match name {
        "crlf" => Eol::Windows,
        "cr" => Eol::Mac,
        _ => Eol::Unix,
    }
}

/// The session as JSON text.
pub fn to_json(app: &App) -> String {
    let tabs: Vec<Value> = app
        .tabs
        .iter()
        .map(|t| {
            json!({
                "name": t.doc.path.as_ref().map(|p| p.display().to_string()),
                "untitled": t.untitled,
                "text": t.doc.text(),
                "encoding": encoding_name(t.doc.encoding),
                "eol": eol_name(t.doc.eol),
                "dirty": t.doc.is_dirty(),
                "caret": t.doc.sel.caret,
                "sync": app.cloud.doc_id(t.id),
            })
        })
        .collect();
    json!({ "version": 1, "active": app.active, "tabs": tabs }).to_string()
}

/// Replaces the open documents with those of `text`. Returns false, and
/// changes nothing, when `text` is not a session with at least one document.
pub fn apply_json(app: &mut App, text: &str) -> bool {
    let Ok(root) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    let Some(tabs) = root["tabs"].as_array().filter(|t| !t.is_empty()) else {
        return false;
    };
    app.tabs.clear();
    for t in tabs {
        let mut doc = Document::from_bytes(t["text"].as_str().unwrap_or("").as_bytes());
        doc.encoding = encoding_from(t["encoding"].as_str().unwrap_or(""));
        doc.eol = eol_from(t["eol"].as_str().unwrap_or(""));
        doc.path = t["name"].as_str().map(PathBuf::from);
        if t["dirty"].as_bool().unwrap_or(false) {
            doc.mark_dirty();
        }
        let caret = t["caret"].as_u64().unwrap_or(0) as usize;
        doc.set_caret(caret.min(doc.len_chars()), false);
        app.push_tab(doc, t["untitled"].as_str().unwrap_or("").to_string());
        if let (Some(sync), Some(tab)) = (t["sync"].as_str(), app.tabs.last()) {
            let id = tab.id;
            app.cloud.restore(id, sync);
        }
    }
    let active = root["active"].as_u64().unwrap_or(0) as usize;
    app.activate(active.min(app.tabs.len() - 1));
    true
}

/// Brings back the documents of the last visit.
pub fn restore(app: &mut App) {
    if let Some(text) = platform::storage_get(KEY) {
        apply_json(app, &text);
    }
}

/// Stores the session a moment after it stops changing. Returns true when
/// what is on screen is in the browser's storage.
pub fn autosave(app: &mut App, ctx: &egui::Context) -> bool {
    let print: Vec<Print> = app
        .tabs
        .iter()
        .map(|t| {
            (
                t.id,
                t.doc.revision(),
                t.doc.is_dirty(),
                t.doc.path.clone(),
                t.doc.encoding as u8,
                t.doc.eol as u8,
                app.cloud.doc_id(t.id).map(str::to_owned),
            )
        })
        .collect();
    let now = ctx.input(|i| i.time);
    let state = &mut app.autosave;
    if state.stored.as_ref() == Some(&print) && state.stored_active == app.active {
        state.changed_at = None;
        return !state.failed;
    }
    let since = *state.changed_at.get_or_insert(now);
    if state.stored.is_some() && now - since < QUIET {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(QUIET));
        return false;
    }
    let ok = platform::storage_set(KEY, &to_json(app));
    let state = &mut app.autosave;
    let first_failure = !ok && !state.failed;
    state.stored = Some(print);
    state.stored_active = app.active;
    state.changed_at = None;
    state.failed = !ok;
    if first_failure {
        app.notify(
            ctx,
            "The open documents are too large for this browser's storage: save them before you leave",
        );
    }
    ok
}
