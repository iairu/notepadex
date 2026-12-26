//! Undo goes on after a restart: the undo steps of the open documents are
//! stored with the session, those of saved files too.
//!
//! * `nex_core` makes parts of them, of which only the last one is written
//!   again while somebody types (its `document/history/stored.rs`), and
//!   `nex_session` keeps each in a file beside the texts of the session.
//! * They hold text that was deleted, maybe on purpose. So they are only
//!   stored encrypted ([`crate::vault`]): without a credential store or a
//!   master password there are none.
//! * Those of a password-protected document are encrypted with its password,
//!   like its unsaved text, and only stored along with that: a file without
//!   changes is not in the session before its password is entered.
//! * At the start the documents open without them. They are read on another
//!   thread, and go before what was typed meanwhile. Those of a file that
//!   another program changed do not fit its text, and are dropped.
//!
//! Preferences > Backup turns this off. Not in the web app, which has no
//! key, and not for documents that others edit too.

use crate::app::App;
use nex_core::{HistoryPlace, StoredHistory};
use std::sync::mpsc::Receiver;

/// A document whose steps are not back yet.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Waiting {
    tab: u64,
    /// The files with them, which the session goes on naming until then.
    files: Vec<String>,
    /// Taken when they are being read.
    place: Option<HistoryPlace>,
}

type Read = (u64, Option<(StoredHistory, HistoryPlace)>);

#[derive(Default)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct State {
    waiting: Vec<Waiting>,
    reading: Vec<Receiver<Read>>,
}

fn is_on(app: &App) -> bool {
    crate::file_prefs::snapshot_mode(app)
        && app
            .dialogs
            .preference_page(crate::file_prefs::BACKUP)
            .checked("IDC_CHECK_KEEPUNDO")
}

/// Whether the steps of document `i` are to be stored, now or once they are
/// back.
pub fn is_kept(app: &App, i: usize) -> bool {
    let doc = &app.tabs[i].doc;
    !crate::platform::IS_WEB && is_on(app) && (!doc.is_encrypted() || doc.is_dirty())
}

/// Document `i` of a session was opened, whose steps are in `files`.
pub fn opened(app: &mut App, i: usize, files: &[String]) {
    if files.is_empty() || !is_kept(app, i) {
        return;
    }
    let tab = &app.tabs[i];
    if let Some(place) = tab.doc.history_place() {
        app.undo_history.waiting.push(Waiting {
            tab: tab.id,
            files: files.to_vec(),
            place: Some(place),
        });
    }
}

/// The files of a tab whose steps are not back yet.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn waiting(app: &App, tab: u64) -> Option<&[String]> {
    let mut all = app.undo_history.waiting.iter();
    all.find(|w| w.tab == tab).map(|w| &w.files[..])
}

/// Every frame, before the session is stored.
#[cfg(not(target_arch = "wasm32"))]
pub fn frame(app: &mut App, ctx: &egui::Context) {
    begin(app, ctx);
    let mut read = Vec::new();
    app.undo_history.reading.retain(|answers| loop {
        match answers.try_recv() {
            Ok(it) => read.push(it),
            Err(e) => break e == std::sync::mpsc::TryRecvError::Empty,
        }
    });
    for (tab, history) in read {
        app.undo_history.waiting.retain(|w| w.tab != tab);
        let doc = app.tabs.iter_mut().find(|t| t.id == tab);
        if let (Some(t), Some((history, place))) = (doc, history) {
            t.doc.bring_back_history(history, &place);
        }
    }
    // (a thread that ended early)
    if app.undo_history.reading.is_empty() {
        app.undo_history.waiting.retain(|w| w.place.is_some());
    }
}

/// Reads the steps of the documents that were opened since the last frame.
#[cfg(not(target_arch = "wasm32"))]
fn begin(app: &mut App, ctx: &egui::Context) {
    let waiting = &mut app.undo_history.waiting;
    let tabs = &app.tabs;
    let mut new: Vec<_> = waiting
        .iter_mut()
        .filter_map(|w| {
            let doc = &tabs.iter().find(|t| t.id == w.tab)?.doc;
            let password = doc.encryption().cloned();
            Some((w.tab, w.files.clone(), password, w.place.take()?))
        })
        .collect();
    if new.is_empty() {
        return;
    }
    // the one in front first
    let front = app.tabs.get(app.active).map(|t| t.id);
    new.sort_by_key(|n| Some(n.0) != front);
    let Some(store) = app.session.desktop.store() else {
        return;
    };
    let id = app.session.id.clone();
    let (send, answers) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let thread = std::thread::Builder::new().name("undo steps".into());
    let begun = thread.spawn(move || {
        for (tab, files, password, place) in new {
            let sealed = password.is_some();
            let parts = files.iter().map(|f| store.read_history(&id, f, sealed));
            let open = |parts: Vec<Vec<u8>>| match &password {
                Some(e) => nex_core::age::decrypt_all(&parts, e.password()).ok(),
                None => Some(parts),
            };
            let history = parts
                .collect::<Option<Vec<_>>>()
                .and_then(open)
                .and_then(|parts| StoredHistory::read(&parts))
                .filter(|history| history.fits(&place));
            if send.send((tab, history.map(|h| (h, place)))).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    if begun.is_ok() {
        app.undo_history.reading.push(answers);
    }
}
