//! Preferences > MISC.: the Document Switcher (Ctrl+Tab), its MRU order,
//! and the Document Peeker (a look at a document from its tab, as a tip
//! or in the Document Map).

use crate::app::App;
use egui::{Align2, FontId, Sense};

#[derive(Default)]
pub struct Switcher {
    /// Tab ids, the most recently used first.
    mru: Vec<u64>,
    /// The switcher on screen: its documents and the highlighted row.
    open: Option<(Vec<u64>, usize)>,
    /// The tab under the pointer, which the Document Map shows with
    /// "Peek on document map".
    pub peek_map: Option<u64>,
}

/// The MISC. options of this module.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub switcher: bool,
    pub mru: bool,
    pub peek_on_tab: bool,
    pub peek_on_map: bool,
}

pub fn options(app: &App) -> Options {
    let p = app.dialogs.preference_page("MISC.");
    Options {
        switcher: p.checked("IDC_CHECK_ENABLEDOCSWITCHER"),
        mru: p.checked("IDC_CHECK_ENABLEDOCSWITCHER") && p.checked("IDC_CHECK_STYLEMRU"),
        peek_on_tab: p.checked("IDC_CHECK_ENABLEDOCPEEKER"),
        peek_on_map: p.checked("IDC_CHECK_ENABLEDOCPEEKONMAP"),
    }
}

/// Tabs that are documents of their own (not a split view's stand-in).
fn documents(app: &App) -> Vec<u64> {
    app.tabs
        .iter()
        .filter(|t| !t.split.shadow)
        .map(|t| t.id)
        .collect()
}

/// IDC_NEXT_DOC / IDC_PREV_DOC (Ctrl+Tab, Ctrl+Shift+Tab).
pub fn step(app: &mut App, forward: bool) {
    let o = options(app);
    let docs = documents(app);
    if docs.len() < 2 {
        return;
    }
    if !o.switcher {
        // straight to the next or previous tab
        let here = app.tabs[app.active.min(app.tabs.len() - 1)].id;
        let at = docs.iter().position(|&d| d == here).unwrap_or(0);
        let to = if forward {
            (at + 1) % docs.len()
        } else {
            (at + docs.len() - 1) % docs.len()
        };
        activate_id(app, docs[to]);
        return;
    }
    let s = &mut app.switcher;
    match &mut s.open {
        Some((list, row)) => {
            *row = if forward {
                (*row + 1) % list.len()
            } else {
                (*row + list.len() - 1) % list.len()
            };
        }
        None => {
            let list: Vec<u64> = if o.mru {
                let mut l: Vec<u64> = s
                    .mru
                    .iter()
                    .copied()
                    .filter(|id| docs.contains(id))
                    .collect();
                l.extend(
                    docs.iter()
                        .filter(|id| !l.contains(id))
                        .copied()
                        .collect::<Vec<_>>(),
                );
                l
            } else {
                docs
            };
            let here = app.tabs[app.active.min(app.tabs.len() - 1)].id;
            let at = list.iter().position(|&d| d == here).unwrap_or(0);
            let row = if forward {
                (at + 1) % list.len()
            } else {
                (at + list.len() - 1) % list.len()
            };
            app.switcher.open = Some((list, row));
        }
    }
}

/// The tabs shown so far, the one shown now first.
pub fn by_use(app: &App) -> Vec<u64> {
    app.switcher.mru.clone()
}

fn activate_id(app: &mut App, id: u64) {
    if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
        app.activate(i);
    }
}

/// Every frame: keeps the MRU order and shows the switcher while Ctrl is
/// held.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if let Some(here) = app.tabs.get(app.active).map(|t| t.id) {
        let mru = &mut app.switcher.mru;
        if mru.first() != Some(&here) {
            mru.retain(|&id| id != here);
            mru.insert(0, here);
        }
        let open: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
        mru.retain(|id| open.contains(id));
    }
    let Some((list, row)) = app.switcher.open.clone() else {
        crate::a11y::forget_change(ctx, "switcher");
        return;
    };
    let (ctrl, escape) = ctx.input(|i| {
        (
            i.modifiers.ctrl || i.modifiers.command,
            i.key_pressed(egui::Key::Escape),
        )
    });
    if escape {
        app.switcher.open = None;
        return;
    }
    if !ctrl {
        app.switcher.open = None;
        activate_id(app, list[row]);
        return;
    }
    let t = app.theme;
    let font = FontId::proportional(13.0);
    let mut picked = None;
    egui::Area::new(egui::Id::unique("doc_switcher"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(260.0);
                for (i, id) in list.iter().enumerate() {
                    let Some(tab) = app.tabs.iter().find(|t| t.id == *id) else {
                        continue;
                    };
                    let name = format!(
                        "{}{}",
                        if tab.doc.is_dirty() { "*" } else { "" },
                        tab.name()
                    );
                    let resp = ui.add_sized(
                        [ui.available_width(), 20.0],
                        egui::Button::selectable(
                            i == row,
                            egui::RichText::new(name).font(font.clone()).color(t.text),
                        )
                        .sense(Sense::click()),
                    );
                    if i == row {
                        // screen readers: the document Ctrl+Tab is on
                        crate::a11y::announce_change(ui.ctx(), "switcher", &tab.name());
                    }
                    if resp.clicked() {
                        picked = Some(*id);
                    }
                }
            });
        });
    if let Some(id) = picked {
        app.switcher.open = None;
        activate_id(app, id);
    }
    ctx.request_repaint();
}

/// The tip of a tab: its full name, or with "Peek on tab" the beginning of
/// the document.
pub fn tab_tip(resp: egui::Response, tab: &crate::app::Tab, peek: bool) {
    if !peek {
        resp.on_hover_text(tab.full_name());
        return;
    }
    resp.on_hover_ui(|ui| {
        ui.strong(tab.full_name());
        let lines = tab.doc.len_lines().min(30);
        let text: Vec<String> = (0..lines)
            .map(|l| {
                let line = tab.doc.line_text(l);
                let line = line.trim_end_matches(['\r', '\n']);
                line.chars().take(100).collect()
            })
            .collect();
        ui.label(egui::RichText::new(text.join("\n")).monospace().size(10.0));
    });
}
