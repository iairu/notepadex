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
//!
//! The two views can sit side by side or one above the other, either one
//! first: a tab dragged to an edge of the editor area opens there in a view
//! of its own (`drop_target`, `drop_tab`).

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
    /// Where the splitter is: the first view's share of the width (of the
    /// height when `stacked`).
    pub ratio: f32,
    /// One view above the other rather than side by side.
    pub stacked: bool,
    /// The second view comes first: on the left, or on top when `stacked`.
    pub sub_first: bool,
    /// The editor area, as of the last frame.
    pub area: egui::Rect,
    /// The main view and the second one, as of the last frame (nothing when
    /// there is one view).
    pub panes: [egui::Rect; 2],
    /// The tab bars of the main view and of the second one, as of the last
    /// frame (nothing when they are not drawn in the views).
    pub bars: [egui::Rect; 2],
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
            stacked: false,
            sub_first: false,
            area: egui::Rect::NOTHING,
            panes: [egui::Rect::NOTHING; 2],
            bars: [egui::Rect::NOTHING; 2],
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

/// The view tab `tab` is in: 0 for the main view, 1 for the second.
pub fn view_of(tab: &crate::app::Tab) -> usize {
    tab.split.sub as usize
}

/// Tab `i` is the one its view shows.
pub fn is_shown(app: &App, i: usize) -> bool {
    app.tabs
        .get(i)
        .is_some_and(|t| shown(app, t.split.sub) == Some(i))
}

/// Puts the tabs of a session back in their views: `placement` gives the
/// view of each tab id (0 for the main view; any other for the second),
/// `shown` the tabs the views show and `focus` the tab with the focus.
/// Tabs it does not name stay where they are.
pub fn restore(app: &mut App, placement: &[(u64, usize)], shown: &[u64], focus: u64) {
    if app.tabs.is_empty() {
        return;
    }
    for &(id, view) in placement {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
            t.split.sub = view > 0;
        }
    }
    // the tabs are placed: they are not new tabs of the focused view
    app.views.seen = app.tabs.iter().map(|t| t.id).max().unwrap_or(0);
    let focus = app
        .tabs
        .iter()
        .position(|t| t.id == focus)
        .unwrap_or(app.active.min(app.tabs.len() - 1));
    let sub = app.tabs[focus].split.sub;
    app.active = focus;
    app.views.focused_sub = sub;
    app.views.other = shown
        .iter()
        .copied()
        .find(|id| app.tabs.iter().any(|t| t.id == *id && t.split.sub != sub));
    normalize(app);
    // the focused tab of a clone holds the document
    let i = app.active;
    if app.tabs[i].split.shadow {
        if let Some(j) = app.tabs[i]
            .split
            .twin
            .and_then(|w| app.tabs.iter().position(|t| t.id == w))
        {
            take_document(app, i, j);
        }
    }
    app.activate_raw(i);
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

/// An edge of the editor area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    /// Above or below rather than beside.
    fn stacked(self) -> bool {
        matches!(self, Side::Top | Side::Bottom)
    }

    /// On the left or on top: the first of the two views.
    fn first(self) -> bool {
        matches!(self, Side::Left | Side::Top)
    }
}

/// Where a dragged tab goes when it is dropped over the editor area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    /// Into a view of its own on that edge of the editor area.
    Side(Side),
    /// Into the main view (false) or the second one (true).
    Into(bool),
}

/// The views' rectangles in `area`: the first view's (left or top), the
/// splitter's and the second view's.
pub fn split_rects(area: egui::Rect, stacked: bool, ratio: f32) -> [egui::Rect; 3] {
    use egui::{pos2, Rect};
    if stacked {
        let y = area.top() + area.height() * ratio;
        [
            Rect::from_min_max(area.min, pos2(area.right(), y - 2.0)),
            Rect::from_min_max(pos2(area.left(), y - 2.0), pos2(area.right(), y + 2.0)),
            Rect::from_min_max(pos2(area.left(), y + 2.0), area.max),
        ]
    } else {
        let x = area.left() + area.width() * ratio;
        [
            Rect::from_min_max(area.min, pos2(x - 2.0, area.bottom())),
            Rect::from_min_max(pos2(x - 2.0, area.top()), pos2(x + 2.0, area.bottom())),
            Rect::from_min_max(pos2(x + 2.0, area.top()), area.max),
        ]
    }
}

/// The half of `area` on `side`.
fn half(area: egui::Rect, side: Side) -> egui::Rect {
    let [first, _, second] = split_rects(area, side.stacked(), 0.5);
    if side.first() {
        first
    } else {
        second
    }
}

/// The view tab `i` would be in after it goes into a view of its own on
/// `side`: false for the main view, true for the second one. None when that
/// changes nothing (its view is alone and on that side already) or cannot
/// be done (the only tab of the only view).
fn side_view(app: &App, i: usize, side: Side) -> Option<bool> {
    let v = app.tabs[i].split.sub;
    let alone = tabs_of(app, v).len() <= 1;
    if !is_split(app) {
        return (!alone).then_some(true);
    }
    if !alone {
        return Some(!v);
    }
    // its view only moves to that side
    let sub_first = side.first() == v;
    let same = app.views.stacked == side.stacked() && app.views.sub_first == sub_first;
    (!same).then_some(v)
}

/// Where tab `id`, dragged to `p`, would go if dropped there, and the part
/// of the editor area it would then take (shown while it is dragged).
pub fn drop_target(app: &App, id: u64, p: egui::Pos2) -> Option<(Drop, egui::Rect)> {
    let area = app.views.area;
    if !area.contains(p) || area.width() < 80.0 || area.height() < 80.0 {
        return None;
    }
    let i = app.tabs.iter().position(|t| t.id == id)?;
    let v = app.tabs[i].split.sub;
    let split = is_split(app);
    // over the other view's tab bar: into that view
    if split && app.views.bars[!v as usize].contains(p) {
        return Some((Drop::Into(!v), app.views.panes[!v as usize]));
    }
    // near an edge: a view of its own there
    let bx = (area.width() * 0.25).min(120.0);
    let by = (area.height() * 0.25).min(100.0);
    let edges = [
        ((p.x - area.left()) / bx, Side::Left),
        ((area.right() - p.x) / bx, Side::Right),
        ((p.y - area.top()) / by, Side::Top),
        ((area.bottom() - p.y) / by, Side::Bottom),
    ];
    let (d, side) = edges
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("four edges");
    if d < 1.0 {
        return side_view(app, i, side).map(|_| (Drop::Side(side), half(area, side)));
    }
    // over the other view: into it
    if split && app.views.panes[!v as usize].contains(p) {
        return Some((Drop::Into(!v), app.views.panes[!v as usize]));
    }
    None
}

/// Drops tab `id` where `drop_target` said: into the other view, or into a
/// view of its own on an edge of the editor area, the other view taking the
/// rest.
pub fn drop_tab(app: &mut App, id: u64, drop: Drop) {
    let Some(i) = app.tabs.iter().position(|t| t.id == id) else {
        return;
    };
    let v = app.tabs[i].split.sub;
    let was_split = is_split(app);
    let side = match drop {
        Drop::Into(w) => {
            if w != v {
                app.activate(i);
                run(app, IDM_VIEW_GOTO_ANOTHER_VIEW);
            }
            return;
        }
        Drop::Side(side) => side,
    };
    let Some(w) = side_view(app, i, side) else {
        return;
    };
    app.activate(i);
    if w != v {
        run(app, IDM_VIEW_GOTO_ANOTHER_VIEW);
    }
    if !is_split(app) {
        return;
    }
    // the view that now shows it (a clone already there kept the document)
    let w = app.tabs[app.active.min(app.tabs.len() - 1)].split.sub;
    let stacked = side.stacked();
    let sub_first = side.first() == w;
    if !was_split || stacked != app.views.stacked || sub_first != app.views.sub_first {
        app.views.ratio = 0.5;
    }
    app.views.stacked = stacked;
    app.views.sub_first = sub_first;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Rect};

    #[test]
    fn split_rects_follow_the_orientation() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 200.0));
        let [a, h, b] = split_rects(area, false, 0.25);
        assert_eq!(a.right(), 98.0);
        assert_eq!(h.center().x, 100.0);
        assert_eq!(b.left(), 102.0);
        assert_eq!(b.height(), 200.0);
        let [a, _, b] = split_rects(area, true, 0.5);
        assert_eq!(a.bottom(), 98.0);
        assert_eq!(b.top(), 102.0);
        assert_eq!(b.width(), 400.0);
    }

    #[test]
    fn halves_are_on_their_side() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 200.0));
        assert_eq!(half(area, Side::Left).left(), 0.0);
        assert_eq!(half(area, Side::Right).right(), 400.0);
        assert!(half(area, Side::Right).left() > 200.0);
        assert_eq!(half(area, Side::Top).top(), 0.0);
        assert!(half(area, Side::Bottom).top() > 100.0);
        assert!(Side::Top.stacked() && Side::Top.first());
        assert!(!Side::Right.stacked() && !Side::Right.first());
    }
}
