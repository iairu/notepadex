//! Passwords and keys in what is shared: the user is asked before a document
//! with some goes to the others, and what is typed or pasted into a shared
//! one stays here until the user sends it or takes it out again.

use super::{share_tab, start, Open};
use crate::app::App;
use crate::leaks::{self, Act};
use nex_collab::wire::DocId;
use std::collections::HashSet;

/// Longer documents are not looked through while they are edited.
const MAX_BYTES: usize = 2 << 20;

/// What waits for the answer to [`ask`].
pub enum Waiting {
    /// Starting a session with this tab.
    Start(u64),
    /// Adding this tab to the session.
    Share(u64),
    /// Sharing this tab in the channel.
    #[cfg(not(target_arch = "wasm32"))]
    Channel(u64),
    /// Somebody wants to open this file of the shared folder.
    File(std::path::PathBuf),
}

/// What is known of a shared document.
#[derive(Default)]
pub struct Guard {
    /// The secrets the others have already.
    known: HashSet<String>,
    /// The revision that was looked through.
    revision: Option<u64>,
    /// The user said yes: it is not looked through any more.
    free: bool,
    /// The new ones, while the text waits for the user.
    held: Vec<String>,
}

impl Guard {
    pub fn is_holding(&self) -> bool {
        !self.held.is_empty()
    }
}

/// Whether the user has to be asked before tab `index` is shared; asks.
pub fn ask(app: &mut App, index: usize, of: impl FnOnce(u64) -> Waiting) -> bool {
    let tab = &app.tabs[index];
    let id = tab.id;
    if app.collab.cleared.contains(&id) {
        return false;
    }
    let found = leaks::describe(&tab.doc.text());
    if found.is_empty() {
        return false;
    }
    let name = tab.name();
    leaks::ask(app, name, found, Act::Collab(of(id)));
    true
}

/// The user's answer.
pub fn answered(app: &mut App, ctx: &egui::Context, w: Waiting, yes: bool) {
    let id = match w {
        Waiting::File(path) => return super::folder_allowed(app, ctx, path, yes),
        Waiting::Start(id) | Waiting::Share(id) => id,
        #[cfg(not(target_arch = "wasm32"))]
        Waiting::Channel(id) => id,
    };
    let Some(index) = app.tabs.iter().position(|t| t.id == id).filter(|_| yes) else {
        return;
    };
    app.collab.cleared.insert(id);
    match w {
        Waiting::Share(_) => share_tab(app, ctx, index),
        Waiting::Start(_) => {
            app.activate(index);
            start(app, ctx);
        }
        Waiting::File(_) => {}
        #[cfg(not(target_arch = "wasm32"))]
        Waiting::Channel(_) => {
            app.activate(index);
            super::channels::share_here(app, ctx);
        }
    }
}

/// Before tab `index` goes out as document `id`: whether something new in it
/// has to wait for the user. (What others wrote is in it only after that.)
pub fn holds(app: &mut App, id: DocId, index: usize) -> bool {
    let doc = &app.tabs[index].doc;
    let Some(g) = app.collab.open.get_mut(&id).map(|o| &mut o.guard) else {
        return false;
    };
    if g.free || doc.is_asleep() || doc.len_bytes() > MAX_BYTES {
        g.held.clear();
        return false;
    }
    if g.revision == Some(doc.revision()) {
        return g.is_holding();
    }
    let text = doc.text();
    let mut found = nex_core::leaks::find(&text);
    if g.revision.replace(doc.revision()).is_none() {
        // as it was shared
        g.known = found.into_iter().map(|l| text[l.range].into()).collect();
        return false;
    }
    found.retain(|l| !g.known.contains(&text[l.range.clone()]));
    g.held = leaks::describe_some(&text, &found);
    g.is_holding()
}

/// Others changed tab `index`: what is in it now they have.
pub fn received(app: &mut App, id: DocId, index: usize) {
    let doc = &app.tabs[index].doc;
    let Some(g) = app.collab.open.get_mut(&id).map(|o| &mut o.guard) else {
        return;
    };
    if g.free || doc.len_bytes() > MAX_BYTES {
        return;
    }
    g.known.extend(leaks::secrets(&doc.text()));
    g.revision = Some(doc.revision());
}

/// Every frame: says what waits, as long as it does.
pub fn window(app: &mut App, ctx: &egui::Context) {
    let mut send = None;
    {
        let open = app.collab.open.values();
        #[cfg(not(target_arch = "wasm32"))]
        let open = open.chain(app.collab.channels.open());
        let Some(o) = open.into_iter().find(|o| o.guard.is_holding()) else {
            return;
        };
        let name = app.tabs.iter().find(|t| t.id == o.tab).map(|t| t.name());
        crate::tab_order::by_itself(ctx, egui::Id::unique("collab_held"));
        egui::Window::new("Not sent yet")
            .id(egui::Id::unique("collab_held"))
            .collapsible(false)
            .resizable(false)
            // where it takes no click or key meant for the text
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
            .show(ctx, |ui| {
                ui.set_max_width(crate::narrow::width(ui.ctx(), 400.0));
                let text = format!(
                    "What you just wrote in \"{}\" seems to hold a password or key. Your changes go to the others once you take it out again, or send it anyway.",
                    name.unwrap_or_default()
                );
                ui.add(egui::Label::new(text).wrap());
                ui.add_space(6.0);
                leaks::list_ui(ui, &o.guard.held);
                ui.add_space(8.0);
                if ui.button("Send Anyway").clicked() {
                    send = Some(o.tab);
                }
            });
    }
    let Some(tab) = send else { return };
    let free = |o: &mut Open| {
        if o.tab == tab {
            o.guard.free = true;
            o.guard.held.clear();
        }
    };
    app.collab.open.values_mut().for_each(free);
    #[cfg(not(target_arch = "wasm32"))]
    app.collab.channels.open_mut().for_each(free);
    ctx.request_repaint();
}
