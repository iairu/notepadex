//! The two views of Notepad++: View > Move/Clone Current Document >
//! Move to Other View / Clone to Other View, Focus on Another View, and the
//! split of the editor area that shows them side by side.
//!
//! Every tab belongs to the main view or to the second one (`TabView::sub`).
//! The tabs of the main view come first in `App::tabs`, the second view's
//! after them. `App::active` is the tab of the view that has the focus;
//! `Views::other` is the one the other view shows.
//!
//! A clone shows the same document as its twin, as in Notepad++. One of the
//! two tabs holds the document; the other (`shadow`) holds a stand-in, and
//! they swap when the focus goes to the stand-in. Each keeps its own
//! selection.

use crate::app::App;
use crate::resources::cmd::*;
use nex_core::{Document, Selection};

/// What view a tab is in, and its clone.
#[derive(Debug, Default, Clone)]
pub struct TabView {
    /// In the second view.
    pub sub: bool,
    /// The tab that shows the same document in the other view.
    pub twin: Option<u64>,
    /// The document is a stand-in: the twin holds the real one.
    pub shadow: bool,
    /// The selection of this view while the twin holds the document.
    pub saved_sel: Option<Selection>,
}

#[derive(Debug)]
pub struct Views {
    /// The tab the unfocused view shows.
    pub other: Option<u64>,
    /// The highest tab id seen: newer tabs open in the focused view.
    seen: u64,
    /// The focused view, as of the last frame.
    focused_sub: bool,
    /// Where the splitter is: the main view's share of the width.
    pub ratio: f32,
    /// The focused tab and its first line shown, as of the last frame
    /// (View > Synchronize Vertical Scrolling).
    pub last_top: Option<(u64, usize)>,
}

impl Default for Views {
    fn default() -> Self {
        Views {
            other: None,
            seen: 0,
            focused_sub: false,
            ratio: 0.5,
            last_top: None,
        }
    }
}

/// Puts the views in order: new tabs in the focused view, the main view's
/// tabs first, a view without tabs closed.
pub fn normalize(app: &mut App) {
    if app.tabs.is_empty() {
        return;
    }
    let focused = app.views.focused_sub;
    let seen = app.views.seen;
    for t in app.tabs.iter_mut().filter(|t| t.id > seen && seen > 0) {
        if t.split.twin.is_none() {
            t.split.sub = focused;
        }
    }
    app.views.seen = app.tabs.iter().map(|t| t.id).max().unwrap_or(0).max(seen);
    // twins whose other half is gone
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    for t in app.tabs.iter_mut() {
        if t.split.twin.is_some_and(|w| !ids.contains(&w)) {
            t.split.twin = None;
            t.split.shadow = false;
        }
    }
    // one view only: it is the main view
    if app.tabs.iter().all(|t| t.split.sub) {
        for t in app.tabs.iter_mut() {
            t.split.sub = false;
        }
    }
    if app
        .tabs
        .windows(2)
        .any(|w| w[0].split.sub && !w[1].split.sub)
    {
        let active = app.tabs[app.active.min(app.tabs.len() - 1)].id;
        app.tabs.sort_by_key(|t| t.split.sub);
        app.active = app.tabs.iter().position(|t| t.id == active).unwrap_or(0);
    }
    app.active = app.active.min(app.tabs.len() - 1);
    let sub = app.tabs[app.active].split.sub;
    app.views.focused_sub = sub;
    let other_ok = app
        .views
        .other
        .and_then(|id| app.tabs.iter().find(|t| t.id == id))
        .is_some_and(|t| t.split.sub != sub);
    if !other_ok {
        app.views.other = app.tabs.iter().find(|t| t.split.sub != sub).map(|t| t.id);
    }
}

pub fn is_split(app: &App) -> bool {
    app.tabs.iter().any(|t| t.split.sub)
}

/// The tab view `sub` shows.
pub fn shown(app: &App, sub: bool) -> Option<usize> {
    let active = app.active.min(app.tabs.len().saturating_sub(1));
    if app.tabs.get(active)?.split.sub == sub {
        return Some(active);
    }
    let id = app.views.other?;
    app.tabs.iter().position(|t| t.id == id)
}

/// The tab ids of the main view (false) or the second one (true).
pub fn tabs_of(app: &App, sub: bool) -> std::ops::Range<usize> {
    let k = app.tabs.iter().take_while(|t| !t.split.sub).count();
    if sub {
        k..app.tabs.len()
    } else {
        0..k
    }
}

/// Before the focus goes from tab `from` to tab `to`: the other view keeps
/// showing `from`, and a clone takes the document from its twin.
pub fn before_activate(app: &mut App, from: usize, to: usize) {
    if from >= app.tabs.len() || to >= app.tabs.len() || from == to {
        return;
    }
    if app.tabs[from].split.sub != app.tabs[to].split.sub {
        app.views.other = Some(app.tabs[from].id);
        app.views.focused_sub = app.tabs[to].split.sub;
    }
    if !app.tabs[to].split.shadow {
        return;
    }
    let Some(twin) = app.tabs[to].split.twin else {
        return;
    };
    let Some(j) = app.tabs.iter().position(|t| t.id == twin) else {
        return;
    };
    take_document(app, to, j);
}

/// Moves the document from tab `j` to its twin `i`, each keeping its own
/// selection.
fn take_document(app: &mut App, i: usize, j: usize) {
    let sel = app.tabs[j].doc.sel;
    app.tabs[j].split.saved_sel = Some(sel);
    let (a, b) = if i < j {
        let (l, r) = app.tabs.split_at_mut(j);
        (&mut l[i], &mut r[0])
    } else {
        let (l, r) = app.tabs.split_at_mut(i);
        (&mut r[0], &mut l[j])
    };
    std::mem::swap(&mut a.doc, &mut b.doc);
    std::mem::swap(&mut a.view.folds, &mut b.view.folds);
    a.split.shadow = false;
    b.split.shadow = true;
    if let Some(sel) = a.split.saved_sel.take() {
        let len = a.doc.len_chars();
        a.doc.select(sel.anchor.min(len), sel.caret.min(len));
    }
    a.view.layout = None;
    b.view.layout = None;
}

/// A tab closes: its clone, if it has one, keeps the document.
pub fn before_remove(app: &mut App, i: usize) {
    let Some(twin) = app.tabs[i].split.twin else {
        return;
    };
    let Some(j) = app.tabs.iter().position(|t| t.id == twin) else {
        return;
    };
    if app.tabs[j].split.shadow {
        take_document(app, j, i);
    }
    app.tabs[j].split.twin = None;
    app.tabs[j].split.shadow = false;
}

/// A tab whose twin still shows the document closes without asking.
pub fn has_twin(app: &App, i: usize) -> bool {
    app.tabs[i]
        .split
        .twin
        .is_some_and(|w| app.tabs.iter().any(|t| t.id == w))
}

/// The document view `sub` shows, for drawing: a stand-in shows its twin's.
pub fn document_index(app: &App, i: usize) -> usize {
    match app.tabs[i].split.twin {
        Some(w) if app.tabs[i].split.shadow => app.tabs.iter().position(|t| t.id == w).unwrap_or(i),
        _ => i,
    }
}

/// The commands of View > Move/Clone Current Document and Focus on Another
/// View. False for any other command.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_VIEW_GOTO_ANOTHER_VIEW => {
            let i = app.active.min(app.tabs.len() - 1);
            if let Some(twin) = app.tabs[i].split.twin {
                // its clone is there already: the move closes this one
                if let Some(j) = app.tabs.iter().position(|t| t.id == twin) {
                    let id = app.tabs[i].id;
                    before_activate(app, i, j);
                    app.activate_raw(j);
                    app.remove_tab(id);
                    normalize(app);
                    return true;
                }
            }
            let sub = !app.tabs[i].split.sub;
            // the view it leaves shows its next tab
            let id = app.tabs[i].id;
            let left = app
                .tabs
                .iter()
                .filter(|t| t.split.sub != sub && t.id != id)
                .map(|t| t.id)
                .next();
            app.tabs[i].split.sub = sub;
            app.views.other = left;
            app.views.focused_sub = sub;
            normalize(app);
        }
        IDM_VIEW_CLONE_TO_ANOTHER_VIEW => {
            let i = app.active.min(app.tabs.len() - 1);
            if let Some(twin) = app.tabs[i].split.twin {
                if let Some(j) = app.tabs.iter().position(|t| t.id == twin) {
                    before_activate(app, i, j);
                    app.activate_raw(j);
                    return true;
                }
            }
            let sub = !app.tabs[i].split.sub;
            let mut stand_in = Document::new();
            stand_in.path = app.tabs[i].doc.path.clone();
            stand_in.encoding = app.tabs[i].doc.encoding;
            let untitled = app.tabs[i].untitled.clone();
            let from_id = app.tabs[i].id;
            app.push_tab(stand_in, untitled);
            let j = app.tabs.len() - 1;
            app.tabs[j].split = TabView {
                sub,
                twin: Some(from_id),
                shadow: true,
                saved_sel: Some(app.tabs[i].doc.sel),
            };
            app.tabs[i].split.twin = Some(app.tabs[j].id);
            app.active = i;
            before_activate(app, i, j);
            app.activate_raw(j);
            normalize(app);
        }
        IDM_VIEW_SWITCHTO_OTHER_VIEW => {
            if let Some(j) = shown(app, !app.tabs[app.active.min(app.tabs.len() - 1)].split.sub) {
                app.activate(j);
            }
        }
        _ => return false,
    }
    true
}
