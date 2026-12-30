//! The documents while NotepadEX is locked: packed ([`crate::sleep`]) and
//! encrypted in memory ([`nex_core::Document::seal`]), with keys that only the
//! master password brings back.
//!
//! A document that something works on without the user stays as it is until
//! that is done ([`stays`]): one that is shared, that an agent may work on,
//! that is being saved, or that was not yet sent to the cloud or stored in
//! the session. Unsaved text that the session does not keep stays readable
//! all the time, because the memory has the only copy: nothing may depend on
//! a key that is somewhere else then.
//!
//! What works while NotepadEX is locked leaves the encrypted documents alone.
//! Where that is forgotten, the part of the program ends when it asks for the
//! text ([`nex_core::TextIsSealed`], [`crate::crash`]); it never gets a wrong
//! one.

use crate::app::App;
use egui::Context;
use nex_core::{Bed, TextKeys, TextKeysAgain};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Longer texts are packed on another thread.
const LONG: usize = 256 << 10;

pub(super) struct Texts {
    keys: TextKeys,
    /// The text being packed on another thread, and the tab it is of.
    packing: Option<(u64, Receiver<Bed>)>,
}

impl Texts {
    pub fn new(keys: TextKeys) -> Texts {
        Texts {
            keys,
            packing: None,
        }
    }

    /// Every frame of a locked window: encrypts what nothing works on.
    pub fn frame(&mut self, app: &mut App, ctx: &Context) {
        self.lay_down(app);
        let waits = |t: &crate::app::Tab| !t.doc.is_sealed() && !t.doc.is_outside();
        if !app.tabs.iter().any(|t| waits(t) && !t.split.shadow) {
            return;
        }
        let work = Work::of(app);
        for i in 0..app.tabs.len() {
            if !waits(&app.tabs[i]) || stays(app, i, &work) {
                continue;
            }
            crate::sleep::strip(app, i);
            let id = app.tabs[i].id;
            let doc = &mut app.tabs[i].doc;
            if doc.is_asleep() {
                doc.seal(&mut self.keys);
                continue;
            }
            if self.packing.is_some() && doc.len_bytes() > LONG {
                continue;
            }
            let long = doc.len_bytes() > LONG;
            let Some(packer) = doc.packer_unsaved() else {
                continue;
            };
            if !long {
                self.seal(app, i, packer.pack());
                continue;
            }
            let (send, done) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            crate::workers::run(move || {
                let _ = send.send(packer.pack());
                ctx.request_repaint();
            });
            self.packing = Some((id, done));
        }
        // (what is waited for may end without a frame)
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }

    fn lay_down(&mut self, app: &mut App) {
        let Some((id, done)) = &self.packing else {
            return;
        };
        let bed = match done.try_recv() {
            Err(TryRecvError::Empty) => return,
            bed => bed.ok(),
        };
        let i = app.tabs.iter().position(|t| t.id == *id);
        self.packing = None;
        if let (Some(i), Some(bed)) = (i, bed) {
            // (something may have begun to work on it meanwhile)
            if !stays(app, i, &Work::of(app)) {
                self.seal(app, i, bed);
            }
        }
    }

    fn seal(&mut self, app: &mut App, i: usize, bed: Bed) {
        let tab = &mut app.tabs[i];
        // a Notepad++ plugin's copy of the text
        if let Some(data) = app.npp.docs.get_mut(&tab.id) {
            data.unwatch(&tab.doc);
        }
        if let Some(bedding) = tab.doc.sleep(bed) {
            crate::sleep::clear_away(bedding);
            tab.doc.seal(&mut self.keys);
        }
    }
}

/// Opens the documents again. False when one cannot be: then NotepadEX must
/// stay locked.
pub(super) fn open(app: &mut App, mut keys: TextKeysAgain) -> bool {
    let mut all = app.tabs.iter_mut();
    all.all(|t| t.doc.unseal(&mut keys))
}

/// What goes on in the program.
struct Work {
    /// It may put its result into any document.
    anywhere: bool,
    /// The folders that agents work in.
    agents: Vec<PathBuf>,
    /// The tabs whose text the session has stored; None: there is no session.
    stored: Option<HashSet<u64>>,
}

impl Work {
    fn of(app: &App) -> Work {
        Work {
            anywhere: app.scripts.busy()
                || app.replace_files.busy()
                || app.http.busy()
                || app.dictation.on()
                || crate::opening::any(app)
                || crate::cloud::is_merging(app),
            agents: match app.agent.at_work() {
                true => crate::agent::tools::project_roots(app),
                false => Vec::new(),
            },
            stored: crate::session::stored_tabs(app),
        }
    }
}

/// Whether the document of tab `i` has to stay readable for now.
fn stays(app: &App, i: usize, work: &Work) -> bool {
    let tab = &app.tabs[i];
    let path = tab.doc.path.as_deref();
    let agents = !work.agents.is_empty()
        && path.is_none_or(|p| work.agents.iter().any(|dir| p.starts_with(dir)));
    let kept = match &work.stored {
        Some(stored) => stored.contains(&tab.id),
        // the file has it
        None => !tab.doc.is_dirty(),
    };
    work.anywhere
        || agents
        || !kept
        || crate::huge_view::shows(app, i)
        || crate::saving::of_tab(app, i)
        || crate::collab::is_shared(app, i)
        || crate::repl::has_kernel(app, tab.id)
        || crate::cloud::is_unsent(app, i)
}
