//! The views of Notepad++: View > Move/Clone Current Document >
//! Move to Other View / Clone to Other View, Focus on Another View, and the
//! split of the editor area that shows them.
//!
//! Notepad++ has two views; NotepadEX has as many as wanted. The editor
//! area is a tree of splits (`Layout`): each split cuts its part of the area
//! in two, side by side or one above the other, and each leaf is a view. A
//! tab dragged to an edge of a view opens in a new view on that side of it
//! (`drop_target`, `drop_tab`); a tab dragged to an edge of the whole editor
//! area opens in a view along all of that edge. A tab that comes from another
//! window goes to the same places.
//!
//! Every tab belongs to one view (`TabView::view`). The main view is view
//! `MAIN`: its tabs come first in `App::tabs`, then those of the other views
//! in the order they are laid out. `App::active` is the tab of the view that
//! has the focus; every other view shows the tab it showed last
//! (`Views::shown`).
//!
//! Plugins know two views, as in Notepad++: the main view and the second
//! one. To them every view but the main one is the second view (`shown`,
//! `tabs_of`).
//!
//! A clone shows the same document as its twin, as in Notepad++. One of the
//! two tabs holds the document; the other (`shadow`) holds a stand-in, and
//! they swap when the focus goes to the stand-in. Each keeps its own
//! selection.

use std::collections::HashMap;

use crate::app::App;
use crate::resources::cmd::*;
use nex_core::{Document, Selection};
use nex_session::Layout as Stored;

/// A view: `MAIN`, or one opened later.
pub type ViewId = u32;

/// The main view, the one there always is.
pub const MAIN: ViewId = 0;

/// What view a tab is in, and its clone.
#[derive(Debug, Default, Clone)]
pub struct TabView {
    /// The view it is in.
    pub view: ViewId,
    /// The tab that shows the same document in another view.
    pub twin: Option<u64>,
    /// The document is a stand-in: the twin holds the real one.
    pub shadow: bool,
    /// The selection of this view while the twin holds the document.
    pub saved_sel: Option<Selection>,
}

impl TabView {
    /// In a view other than the main one: the second view, to plugins.
    pub fn is_sub(&self) -> bool {
        self.view != MAIN
    }
}

/// An edge of the editor area, or of a view.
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

    /// On the left or on top: the first of the two parts of a split.
    fn first(self) -> bool {
        matches!(self, Side::Left | Side::Top)
    }
}

/// How the views share the editor area.
#[derive(Debug, Clone, PartialEq)]
pub enum Layout {
    /// One view.
    View(ViewId),
    /// Two parts side by side, or one above the other (`stacked`).
    Split {
        stacked: bool,
        /// The first part's share of the width (of the height when
        /// `stacked`).
        ratio: f32,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}

/// A splitter between two parts of the editor area, as `Layout::place`
/// finds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Splitter {
    /// The way to its split from the top of the layout: false for the first
    /// part, true for the second.
    pub path: Vec<bool>,
    /// The handle.
    pub rect: egui::Rect,
    /// It is a horizontal bar between parts one above the other.
    pub stacked: bool,
    /// The part of the editor area the split cuts in two.
    pub area: egui::Rect,
}

impl Layout {
    /// The views, left to right and top to bottom.
    pub fn views(&self) -> Vec<ViewId> {
        fn walk(l: &Layout, out: &mut Vec<ViewId>) {
            match l {
                Layout::View(v) => out.push(*v),
                Layout::Split { first, second, .. } => {
                    walk(first, out);
                    walk(second, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, &mut out);
        out
    }

    fn find_mut(&mut self, v: ViewId) -> Option<&mut Layout> {
        match self {
            Layout::View(w) if *w == v => Some(self),
            Layout::View(_) => None,
            Layout::Split { first, second, .. } => {
                // two steps, for the borrow checker
                if first.views().contains(&v) {
                    first.find_mut(v)
                } else {
                    second.find_mut(v)
                }
            }
        }
    }

    /// Cuts view `at` (all of the layout for None) in two, `new` taking the
    /// half on `side`. False when there is no view `at`.
    pub fn insert(&mut self, at: Option<ViewId>, side: Side, new: ViewId) -> bool {
        let node = match at {
            Some(v) => match self.find_mut(v) {
                Some(n) => n,
                None => return false,
            },
            None => self,
        };
        let old = Box::new(std::mem::replace(node, Layout::View(new)));
        let added = Box::new(Layout::View(new));
        let (first, second) = if side.first() {
            (added, old)
        } else {
            (old, added)
        };
        *node = Layout::Split {
            stacked: side.stacked(),
            ratio: 0.5,
            first,
            second,
        };
        true
    }

    /// Takes view `v` away, the part beside it taking its place. The last
    /// view stays.
    pub fn remove(&mut self, v: ViewId) -> bool {
        let Layout::Split { first, second, .. } = self else {
            return false;
        };
        if **first == Layout::View(v) {
            *self = std::mem::replace(second, Layout::View(MAIN));
            return true;
        }
        if **second == Layout::View(v) {
            *self = std::mem::replace(first, Layout::View(MAIN));
            return true;
        }
        first.remove(v) || second.remove(v)
    }

    /// View `from` is called `to` from now on.
    pub fn rename(&mut self, from: ViewId, to: ViewId) {
        if let Some(Layout::View(v)) = self.find_mut(from) {
            *v = to;
        }
    }

    /// Where the views and the splitters between them are in `area`.
    pub fn place(&self, area: egui::Rect) -> (Vec<(ViewId, egui::Rect)>, Vec<Splitter>) {
        fn walk(
            l: &Layout,
            area: egui::Rect,
            path: &mut Vec<bool>,
            views: &mut Vec<(ViewId, egui::Rect)>,
            splitters: &mut Vec<Splitter>,
        ) {
            match l {
                Layout::View(v) => views.push((*v, area)),
                Layout::Split {
                    stacked,
                    ratio,
                    first,
                    second,
                } => {
                    let [a, handle, b] = split_rects(area, *stacked, *ratio);
                    splitters.push(Splitter {
                        path: path.clone(),
                        rect: handle,
                        stacked: *stacked,
                        area,
                    });
                    path.push(false);
                    walk(first, a, path, views, splitters);
                    path.pop();
                    path.push(true);
                    walk(second, b, path, views, splitters);
                    path.pop();
                }
            }
        }
        let (mut views, mut splitters) = (Vec::new(), Vec::new());
        walk(self, area, &mut Vec::new(), &mut views, &mut splitters);
        (views, splitters)
    }

    /// The same splits with other names for the views.
    fn to_stored(&self, number: &impl Fn(ViewId) -> usize) -> Stored {
        match self {
            Layout::View(v) => Stored::View(number(*v)),
            Layout::Split {
                stacked,
                ratio,
                first,
                second,
            } => Stored::Split {
                stacked: *stacked,
                ratio: *ratio,
                first: Box::new(first.to_stored(number)),
                second: Box::new(second.to_stored(number)),
            },
        }
    }

    fn from_stored(stored: &Stored, id: &impl Fn(usize) -> ViewId) -> Layout {
        match stored {
            Stored::View(n) => Layout::View(id(*n)),
            Stored::Split {
                stacked,
                ratio,
                first,
                second,
            } => Layout::Split {
                stacked: *stacked,
                ratio: *ratio,
                first: Box::new(Layout::from_stored(first, id)),
                second: Box::new(Layout::from_stored(second, id)),
            },
        }
    }

    /// `now`, which is this layout without some of its views, with view `v`
    /// in its place too. The splits there keep their sizes. None when `now`
    /// was laid out in another way since.
    fn with_view(&self, now: &Layout, v: ViewId) -> Option<Layout> {
        /// The part of the result that `plan` is; None when none of its
        /// views is there. Err: `now` is something else.
        fn part(plan: &Layout, now: Option<&Layout>, v: ViewId) -> Result<Option<Layout>, ()> {
            let (stacked, planned, a, b) = match plan {
                Layout::View(w) => {
                    return match now {
                        None => Ok((*w == v).then_some(Layout::View(v))),
                        Some(now) if now == plan => Ok(Some(plan.clone())),
                        Some(_) => Err(()),
                    }
                }
                Layout::Split {
                    stacked,
                    ratio,
                    first,
                    second,
                } => (*stacked, *ratio, first, second),
            };
            let there = now.map(Layout::views).unwrap_or_default();
            let has = |l: &Layout| l.views().iter().any(|w| there.contains(w));
            let (in_a, in_b, ratio) = match (has(a), has(b), now) {
                (
                    true,
                    true,
                    Some(Layout::Split {
                        stacked: s,
                        ratio,
                        first,
                        second,
                    }),
                ) if *s == stacked => (Some(&**first), Some(&**second), *ratio),
                (true, false, now) => (now, None, planned),
                (false, true, now) => (None, now, planned),
                (false, false, None) => (None, None, planned),
                _ => return Err(()),
            };
            Ok(match (part(a, in_a, v)?, part(b, in_b, v)?) {
                (Some(first), Some(second)) => Some(Layout::Split {
                    stacked,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (one, other) => one.or(other),
            })
        }
        part(self, Some(now), v).ok().flatten()
    }

    /// Moves the splitter at `path` (see `Splitter::path`).
    pub fn set_ratio(&mut self, path: &[bool], to: f32) {
        let mut node = self;
        for &second_part in path {
            match node {
                Layout::Split { first, second, .. } => {
                    node = if second_part { second } else { first };
                }
                Layout::View(_) => return,
            }
        }
        if let Layout::Split { ratio, .. } = node {
            *ratio = to.clamp(0.1, 0.9);
        }
    }
}

/// A view on screen, as of the last frame.
#[derive(Debug, Clone, Copy)]
pub struct Pane {
    pub view: ViewId,
    /// The view, its tab bar included.
    pub rect: egui::Rect,
    /// Its tab bar (nothing when the views do not draw their own).
    pub bar: egui::Rect,
}

/// The layout of the session that was opened. A view closes when it has no
/// tab: this tells where it was, for the files that come later.
#[derive(Debug)]
struct Plan {
    layout: Layout,
    /// The views by their numbers in the session.
    views: Vec<(usize, ViewId)>,
}

impl Plan {
    /// `now` with view `v` where the session had it, or else on the right.
    fn put(&self, now: &mut Layout, v: ViewId) {
        if now.views().contains(&v) {
            return;
        }
        match self.layout.with_view(now, v) {
            Some(l) if l.views().contains(&v) => *now = l,
            _ => {
                now.insert(None, Side::Right, v);
            }
        }
    }
}

#[derive(Debug)]
pub struct Views {
    /// How the views share the editor area.
    pub layout: Layout,
    plan: Option<Plan>,
    /// The tab each view showed last.
    shown: HashMap<ViewId, u64>,
    /// The views, the one focused last first.
    recent: Vec<ViewId>,
    /// The id of the next view opened.
    next: ViewId,
    /// The highest tab id seen: newer tabs open in the focused view.
    seen: u64,
    /// The focused view, as of the last frame.
    focused: ViewId,
    /// The editor area, as of the last frame.
    pub area: egui::Rect,
    /// The views on screen, as of the last frame.
    pub panes: Vec<Pane>,
    /// The focused tab and its first line shown, as of the last frame
    /// (View > Synchronize Vertical Scrolling).
    pub last_top: Option<(u64, usize)>,
    /// The same for how far it was scrolled sideways, in columns.
    pub last_left: Option<(u64, f32)>,
    /// The tabs side by side in the last frame.
    pub side_by_side: Vec<u64>,
}

impl Default for Views {
    fn default() -> Self {
        Views {
            layout: Layout::View(MAIN),
            plan: None,
            shown: HashMap::new(),
            recent: vec![MAIN],
            next: MAIN + 1,
            seen: 0,
            focused: MAIN,
            area: egui::Rect::NOTHING,
            panes: Vec::new(),
            last_top: None,
            last_left: None,
            side_by_side: Vec::new(),
        }
    }
}

/// Puts the views in order: new tabs in the focused view, the main view's
/// tabs first and those of the others in their order on screen, a view
/// without tabs closed.
pub fn normalize(app: &mut App) {
    if app.tabs.is_empty() {
        return;
    }
    let focused = app.views.focused;
    let seen = app.views.seen;
    for t in app.tabs.iter_mut().filter(|t| t.id > seen && seen > 0) {
        if t.split.twin.is_none() {
            t.split.view = focused;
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
    // a tab of a view that is not there goes to the focused one
    let views = app.views.layout.views();
    let home = if views.contains(&focused) {
        focused
    } else {
        views[0]
    };
    for t in app.tabs.iter_mut() {
        if !views.contains(&t.split.view) {
            t.split.view = home;
        }
    }
    // a view without tabs closes
    for v in views {
        if !app.tabs.iter().any(|t| t.split.view == v) {
            app.views.layout.remove(v);
        }
    }
    // the main view is always there: the first view left becomes it
    let views = app.views.layout.views();
    if !views.contains(&MAIN) {
        let v = views[0];
        app.views.layout.rename(v, MAIN);
        // (the main view of the session gets the other id, should its files
        // come later)
        if let Some(plan) = &mut app.views.plan {
            let swap = |w: ViewId| match w {
                MAIN => v,
                w if w == v => MAIN,
                w => w,
            };
            let was = plan.layout.to_stored(&|w| w as usize);
            plan.layout = Layout::from_stored(&was, &|w| swap(w as ViewId));
            for (_, w) in &mut plan.views {
                *w = swap(*w);
            }
        }
        for t in app.tabs.iter_mut().filter(|t| t.split.view == v) {
            t.split.view = MAIN;
        }
        if let Some(id) = app.views.shown.remove(&v) {
            app.views.shown.insert(MAIN, id);
        }
        for r in app.views.recent.iter_mut().filter(|r| **r == v) {
            *r = MAIN;
        }
    }
    let views = app.views.layout.views();
    let key = |v: ViewId| {
        if v == MAIN {
            0
        } else {
            1 + views.iter().position(|w| *w == v).unwrap_or(views.len())
        }
    };
    if app
        .tabs
        .windows(2)
        .any(|w| key(w[0].split.view) > key(w[1].split.view))
    {
        let active = app.tabs[app.active.min(app.tabs.len() - 1)].id;
        app.tabs.sort_by_key(|t| key(t.split.view));
        app.active = app.tabs.iter().position(|t| t.id == active).unwrap_or(0);
    }
    app.active = app.active.min(app.tabs.len() - 1);
    let tab = &app.tabs[app.active];
    let (v, id) = (tab.split.view, tab.id);
    app.views.focused = v;
    app.views.shown.insert(v, id);
    app.views.shown.retain(|w, _| views.contains(w));
    app.views.recent.retain(|w| *w != v && views.contains(w));
    app.views.recent.insert(0, v);
}

/// The views as sessions number them: 0 for the main view, then the
/// others left to right and top to bottom.
fn numbered(app: &App) -> Vec<ViewId> {
    let mut views = vec![MAIN];
    views.extend(app.views.layout.views().into_iter().filter(|v| *v != MAIN));
    views
}

/// The view tab `i` is in, as sessions number them: 0 for the main view,
/// 1 and up for the others, left to right and top to bottom.
pub fn view_of(app: &App, i: usize) -> usize {
    let v = app.tabs[i].split.view;
    numbered(app).iter().position(|w| *w == v).unwrap_or(0)
}

/// Tab `i` is the one its view shows.
pub fn is_shown(app: &App, i: usize) -> bool {
    app.tabs
        .get(i)
        .is_some_and(|t| shown_in(app, t.split.view) == Some(i))
}

/// The window takes the layout of a session, which its tabs then go into with
/// [`restore`].
pub fn lay_out(app: &mut App, stored: Option<&Stored>) {
    app.views.plan = None;
    let Some(stored) = stored else {
        return;
    };
    let mut views = Vec::new();
    for n in stored.views() {
        let id = if n == 0 {
            MAIN
        } else {
            app.views.next += 1;
            app.views.next - 1
        };
        views.push((n, id));
    }
    let id = |n: usize| views.iter().find(|x| x.0 == n).map_or(MAIN, |x| x.1);
    let layout = Layout::from_stored(stored, &id);
    app.views.plan = Some(Plan { layout, views });
}

/// One view, with all the tabs. There are no clones.
pub fn join_all(app: &mut App) {
    app.views.plan = None;
    app.views.layout = Layout::View(MAIN);
    app.views.shown.clear();
    app.views.focused = MAIN;
    for t in app.tabs.iter_mut() {
        t.split.view = MAIN;
    }
}

/// The layout for the session, with the number of each view in it. `late` are
/// the views (by their numbers in the session that was opened) of documents
/// that are not there yet: they keep their places. No layout when there is
/// one view.
pub fn stored(app: &App, late: &[usize]) -> (Vec<(ViewId, usize)>, Option<Stored>) {
    let mut layout = app.views.layout.clone();
    let plan = app.views.plan.as_ref().filter(|_| !late.is_empty());
    let mut numbers = Vec::new();
    if let Some(plan) = plan {
        for (n, v) in &plan.views {
            if late.contains(n) {
                plan.put(&mut layout, *v);
            }
            numbers.push((*v, *n));
        }
    }
    let mut next = numbers.iter().map(|x| x.1 + 1).max().unwrap_or(0);
    let mut others = layout.views();
    others.sort_by_key(|v| *v != MAIN);
    for v in others {
        if !numbers.iter().any(|x| x.0 == v) {
            numbers.push((v, next));
            next += 1;
        }
    }
    let number = |v| numbers.iter().find(|x| x.0 == v).map_or(0, |x| x.1);
    let stored = matches!(layout, Layout::Split { .. }).then(|| layout.to_stored(&number));
    (numbers, stored)
}

/// Puts the tabs of a session back in their views: `placement` gives the
/// view of each tab id, as `view_of` numbers them (a view the window does
/// not have opens on the right), `shown` the tabs the views show and
/// `focus` the tab with the focus. Tabs it does not name stay where they
/// are. `planned`: the numbers are those of the layout given to [`lay_out`].
pub fn restore(
    app: &mut App,
    placement: &[(u64, usize)],
    shown: &[u64],
    focus: u64,
    planned: bool,
) {
    if app.tabs.is_empty() {
        return;
    }
    // only the tab with the focus takes the keyboard, not every new one that
    // its view shows
    for t in app.tabs.iter_mut() {
        if placement.iter().any(|p| p.0 == t.id) {
            t.view.focus = false;
        }
    }
    let mut placement = placement.to_vec();
    if let Some(plan) = app.views.plan.as_ref().filter(|_| planned) {
        placement.retain(|&(id, n)| {
            let Some(&(_, v)) = plan.views.iter().find(|x| x.0 == n) else {
                return true;
            };
            plan.put(&mut app.views.layout, v);
            if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                t.split.view = v;
            }
            false
        });
    }
    let mut views = numbered(app);
    let wanted = placement.iter().map(|p| p.1).max().unwrap_or(0);
    while views.len() <= wanted {
        // side by side, all as wide
        let k = views.len() as f32;
        let v = new_view(app, None, Side::Right);
        if let Layout::Split { ratio, .. } = &mut app.views.layout {
            *ratio = k / (k + 1.0);
        }
        views.push(v);
    }
    for (id, n) in placement {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
            t.split.view = views[n];
        }
    }
    // the tabs are placed: they are not new tabs of the focused view
    app.views.seen = app.tabs.iter().map(|t| t.id).max().unwrap_or(0);
    for id in shown {
        if let Some(t) = app.tabs.iter().find(|t| t.id == *id) {
            app.views.shown.insert(t.split.view, *id);
        }
    }
    let focus = app
        .tabs
        .iter()
        .position(|t| t.id == focus)
        .unwrap_or(app.active.min(app.tabs.len() - 1));
    app.active = focus;
    app.views.focused = app.tabs[focus].split.view;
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

/// There is more than one view.
pub fn is_split(app: &App) -> bool {
    app.tabs.iter().any(|t| t.split.is_sub())
}

/// The views, left to right and top to bottom.
pub fn view_ids(app: &App) -> Vec<ViewId> {
    app.views.layout.views()
}

/// The tabs of view `v`.
pub fn tabs_in(app: &App, v: ViewId) -> std::ops::Range<usize> {
    let Some(start) = app.tabs.iter().position(|t| t.split.view == v) else {
        return app.tabs.len()..app.tabs.len();
    };
    let n = app.tabs[start..]
        .iter()
        .take_while(|t| t.split.view == v)
        .count();
    start..start + n
}

/// The tab view `v` shows.
pub fn shown_in(app: &App, v: ViewId) -> Option<usize> {
    let active = app.active.min(app.tabs.len().saturating_sub(1));
    if app.tabs.get(active)?.split.view == v {
        return Some(active);
    }
    let last = app.views.shown.get(&v).and_then(|id| {
        app.tabs
            .iter()
            .position(|t| t.id == *id && t.split.view == v)
    });
    last.or_else(|| Some(tabs_in(app, v).start).filter(|i| *i < app.tabs.len()))
}

/// The tab the main view (false) or the second one (true) shows, as
/// plugins know them: the second view is the focused one when that is not
/// the main view, else the one focused last.
pub fn shown(app: &App, sub: bool) -> Option<usize> {
    if !sub {
        return shown_in(app, MAIN);
    }
    let active = app.active.min(app.tabs.len().saturating_sub(1));
    if app.tabs.get(active)?.split.is_sub() {
        return Some(active);
    }
    let v = app
        .views
        .recent
        .iter()
        .copied()
        .find(|v| *v != MAIN && app.tabs.iter().any(|t| t.split.view == *v))
        .or_else(|| app.tabs.iter().map(|t| t.split.view).find(|v| *v != MAIN))?;
    shown_in(app, v)
}

/// The tabs of the main view (false) or of the second one (true), as
/// plugins know them: every view but the main one is the second view.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn tabs_of(app: &App, sub: bool) -> std::ops::Range<usize> {
    let k = app.tabs.iter().take_while(|t| !t.split.is_sub()).count();
    if sub {
        k..app.tabs.len()
    } else {
        0..k
    }
}

/// Before the focus goes from tab `from` to tab `to`: the view of `from`
/// keeps showing it, and a clone takes the document from its twin.
pub fn before_activate(app: &mut App, from: usize, to: usize) {
    // (from the same tab too: a tab beside it closed, and it is used now)
    if from >= app.tabs.len() || to >= app.tabs.len() {
        return;
    }
    if app.tabs[from].split.view != app.tabs[to].split.view {
        app.views
            .shown
            .insert(app.tabs[from].split.view, app.tabs[from].id);
        app.views.focused = app.tabs[to].split.view;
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
    std::mem::swap(&mut a.view.folds_at, &mut b.view.folds_at);
    // these belong to the document; only the tab that has it follows the file
    a.view.watching = std::mem::take(&mut b.view.watching);
    // (a tab that shows it as a log goes on doing that, and follows the file)
    let (read_only, monitoring) = match app.logs.own_state(b.id) {
        Some(own) => own,
        None => (b.view.read_only, std::mem::take(&mut b.view.monitoring)),
    };
    if app.logs.set_own_state(a.id, read_only, monitoring) {
        a.view.monitoring |= monitoring;
    } else {
        a.view.read_only = read_only;
        a.view.monitoring = monitoring;
    }
    a.view.monitor_stamp = b.view.monitor_stamp;
    app.watch.moved(b.id, a.id);
    app.huge.moved(b.id, a.id);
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

/// The document tab `i` shows, for drawing: a stand-in shows its twin's.
pub fn document_index(app: &App, i: usize) -> usize {
    match app.tabs[i].split.twin {
        Some(w) if app.tabs[i].split.shadow => app.tabs.iter().position(|t| t.id == w).unwrap_or(i),
        _ => i,
    }
}

/// Opens a new view on `side` of view `at` (of the whole editor area for
/// None). It closes again unless a tab goes into it.
fn new_view(app: &mut App, at: Option<ViewId>, side: Side) -> ViewId {
    let v = app.views.next;
    app.views.next += 1;
    app.views.layout.insert(at, side, v);
    v
}

/// "The other view" of view `v`, for Move/Clone to Other View: the view
/// focused last before it, or a new one on the right.
fn other_view(app: &mut App, v: ViewId) -> ViewId {
    let views = app.views.layout.views();
    let other = app
        .views
        .recent
        .iter()
        .copied()
        .find(|w| *w != v && views.contains(w))
        .or_else(|| views.iter().copied().find(|w| *w != v));
    match other {
        Some(w) => w,
        None => new_view(app, None, Side::Right),
    }
}

/// Moves the focused tab `i` to view `w`. When its clone is there already,
/// it closes instead and the clone takes the focus.
fn move_to_view(app: &mut App, i: usize, w: ViewId) {
    if app.tabs[i].split.view == w {
        return;
    }
    let id = app.tabs[i].id;
    if let Some(twin) = app.tabs[i].split.twin {
        if let Some(j) = app
            .tabs
            .iter()
            .position(|t| t.id == twin && t.split.view == w)
        {
            before_activate(app, i, j);
            app.activate_raw(j);
            app.remove_tab(id);
            normalize(app);
            return;
        }
    }
    app.tabs[i].split.view = w;
    app.active = i;
    app.views.focused = w;
    normalize(app);
}

/// The commands of View > Move/Clone Current Document and Focus on Another
/// View. False for any other command.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_VIEW_GOTO_ANOTHER_VIEW => {
            let i = app.active.min(app.tabs.len() - 1);
            let v = app.tabs[i].split.view;
            // its clone's view, if it has one
            let twin_view = app.tabs[i]
                .split
                .twin
                .and_then(|w| app.tabs.iter().find(|t| t.id == w).map(|t| t.split.view));
            let w = match twin_view {
                Some(w) => w,
                None => other_view(app, v),
            };
            move_to_view(app, i, w);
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
            let view = other_view(app, app.tabs[i].split.view);
            let mut stand_in = Document::new();
            stand_in.path = app.tabs[i].doc.path.clone();
            stand_in.encoding = app.tabs[i].doc.encoding;
            let untitled = app.tabs[i].untitled.clone();
            let from_id = app.tabs[i].id;
            app.push_tab(stand_in, untitled);
            let j = app.tabs.len() - 1;
            app.tabs[j].split = TabView {
                view,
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
            // the next view, left to right and top to bottom
            let v = app.tabs[app.active.min(app.tabs.len() - 1)].split.view;
            let views = app.views.layout.views();
            let k = views.iter().position(|w| *w == v).unwrap_or(0);
            let next = views[(k + 1) % views.len()];
            if next != v {
                if let Some(j) = shown_in(app, next) {
                    app.activate(j);
                }
            }
        }
        _ => return false,
    }
    true
}

/// Where a dragged tab goes when it is dropped over the editor area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    /// Into a new view on that side of a view (of the whole editor area
    /// for None).
    Split(Option<ViewId>, Side),
    /// Into that view.
    Into(ViewId),
}

/// The rectangles of a split of `area`: the first part's (left or top),
/// the splitter's and the second part's.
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

/// The edge of `area` that `p` is nearest, and how near: 0 on the edge, 1
/// as far as `bx` from the left or right or `by` from the top or bottom.
fn nearest_edge(area: egui::Rect, p: egui::Pos2, bx: f32, by: f32) -> (f32, Side) {
    [
        ((p.x - area.left()) / bx, Side::Left),
        ((area.right() - p.x) / bx, Side::Right),
        ((p.y - area.top()) / by, Side::Top),
        ((area.bottom() - p.y) / by, Side::Bottom),
    ]
    .into_iter()
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .expect("four edges")
}

/// How near, in points, to an edge of the whole editor area a tab is
/// dropped to open in a view along all of that edge.
const AREA_EDGE: f32 = 16.0;

/// Where tab `id`, dragged to `p`, would go if dropped there, and the part
/// of the editor area it would then take (shown while it is dragged). A tab
/// of another window has no `id` here.
pub fn drop_target(app: &App, id: Option<u64>, p: egui::Pos2) -> Option<(Drop, egui::Rect)> {
    let area = app.views.area;
    if !area.contains(p) || area.width() < 80.0 || area.height() < 80.0 {
        return None;
    }
    // the view the tab is in
    let v = match id {
        Some(id) => Some(app.tabs.iter().find(|t| t.id == id)?.split.view),
        None => None,
    };
    let alone = v.is_some_and(|v| tabs_in(app, v).len() <= 1);
    let split = is_split(app);
    // over another view's tab bar: into that view
    if let Some(pane) = app
        .views
        .panes
        .iter()
        .find(|pane| Some(pane.view) != v && pane.bar.contains(p))
    {
        return Some((Drop::Into(pane.view), pane.rect));
    }
    // at an edge of the editor area: a view along all of that edge
    if split {
        let (d, side) = nearest_edge(area, p, AREA_EDGE, AREA_EDGE);
        if d < 1.0 {
            return Some((Drop::Split(None, side), half(area, side)));
        }
    }
    // the view under the pointer
    let pane = app
        .views
        .panes
        .iter()
        .copied()
        .find(|pane| pane.rect.contains(p))
        .unwrap_or(Pane {
            view: v.unwrap_or(app.views.focused),
            rect: area,
            bar: egui::Rect::NOTHING,
        });
    let rect = pane.rect;
    // near one of its edges: a new view on that side of it
    if rect.width() >= 80.0 && rect.height() >= 80.0 {
        let bx = (rect.width() * 0.25).min(120.0);
        let by = (rect.height() * 0.25).min(100.0);
        let (d, side) = nearest_edge(rect, p, bx, by);
        if d < 1.0 {
            // the only tab of its view goes nowhere new beside itself
            if Some(pane.view) == v && alone {
                return None;
            }
            return Some((Drop::Split(Some(pane.view), side), half(rect, side)));
        }
    }
    // over another view: into it
    (Some(pane.view) != v).then_some((Drop::Into(pane.view), rect))
}

/// Drops tab `id` where `drop_target` said: into another view, or into a
/// new view on a side of a view or of the editor area.
pub fn drop_tab(app: &mut App, id: u64, drop: Drop) {
    let Some(i) = app.tabs.iter().position(|t| t.id == id) else {
        return;
    };
    let v = app.tabs[i].split.view;
    let w = match drop {
        Drop::Into(w) => w,
        Drop::Split(at, side) => {
            if at == Some(v) && tabs_in(app, v).len() <= 1 {
                return;
            }
            if at.is_some_and(|w| !app.views.layout.views().contains(&w)) {
                return;
            }
            new_view(app, at, side)
        }
    };
    app.activate(i);
    let i = app.tabs.iter().position(|t| t.id == id).unwrap_or(i);
    move_to_view(app, i, w);
    // a new view that took nothing closes
    normalize(app);
}

/// Development hook (`NOTEPADEX_SPLITS=right,bottom,left`): for each side,
/// the last tab of the main view goes into a new view on that side of the
/// focused view, as if dragged there.
pub fn dev_splits(app: &mut App, spec: &str) {
    normalize(app);
    for word in spec.split(',') {
        let side = match word.trim() {
            "left" => Side::Left,
            "right" => Side::Right,
            "top" => Side::Top,
            "bottom" => Side::Bottom,
            _ => continue,
        };
        let main = tabs_in(app, MAIN);
        if main.len() < 2 {
            break;
        }
        let id = app.tabs[main.end - 1].id;
        let at = app.views.focused;
        drop_tab(app, id, Drop::Split(Some(at), side));
    }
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

    #[test]
    fn views_split_in_both_directions() {
        // [0 | 1] then 1 cut into 1 above 2, then 2 cut with 3 on its left
        let mut l = Layout::View(MAIN);
        assert!(l.insert(None, Side::Right, 1));
        assert!(l.insert(Some(1), Side::Bottom, 2));
        assert!(l.insert(Some(2), Side::Left, 3));
        assert!(!l.insert(Some(9), Side::Left, 4));
        assert_eq!(l.views(), vec![0, 1, 3, 2]);
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 200.0));
        let (views, splitters) = l.place(area);
        assert_eq!(splitters.len(), 3);
        let at = |v| views.iter().find(|(w, _)| *w == v).unwrap().1;
        assert_eq!(at(0).left(), 0.0);
        assert!(at(1).left() > 200.0 && at(1).bottom() < 100.0);
        assert!(at(3).top() > 100.0 && at(3).right() < 300.0);
        assert!(at(2).top() > 100.0 && at(2).left() > 300.0);
        // the splitter between 3 and 2 moves only them
        let s = splitters.iter().find(|s| s.path == [true, true]).unwrap();
        assert!(!s.stacked);
        l.set_ratio(&s.path, 0.25);
        let (views, _) = l.place(area);
        let at2 = views.iter().find(|(w, _)| *w == 2).unwrap().1;
        assert!(at2.left() < 260.0);
        assert_eq!(views.iter().find(|(w, _)| *w == 0).unwrap().1, at(0));
    }

    #[test]
    fn a_removed_view_leaves_its_place_to_its_neighbour() {
        let mut l = Layout::View(MAIN);
        l.insert(None, Side::Right, 1);
        l.insert(Some(1), Side::Bottom, 2);
        assert!(l.remove(1));
        assert_eq!(l.views(), vec![0, 2]);
        assert!(l.remove(0));
        assert_eq!(l, Layout::View(2));
        // the last view stays
        assert!(!l.remove(2));
        l.rename(2, MAIN);
        assert_eq!(l, Layout::View(MAIN));
    }

    #[test]
    fn a_view_comes_back_to_its_place() {
        // 0 beside (1 above (2 beside 3))
        let mut plan = Layout::View(MAIN);
        plan.insert(None, Side::Right, 1);
        plan.insert(Some(1), Side::Bottom, 2);
        plan.insert(Some(2), Side::Right, 3);
        plan.set_ratio(&[], 0.3);
        plan.set_ratio(&[true, true], 0.7);
        // whatever the order they come in
        for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1], [1, 3, 0, 2]] {
            let mut now = Layout::View(order[0]);
            for v in &order[1..] {
                now = plan.with_view(&now, *v).unwrap();
            }
            assert_eq!(now, plan);
        }
        // a splitter moved meanwhile stays there
        let mut now = plan.clone();
        now.remove(2);
        now.set_ratio(&[], 0.6);
        let back = plan.with_view(&now, 2).unwrap();
        plan.set_ratio(&[], 0.6);
        assert_eq!(back, plan);
        // laid out in another way since
        let mut other = Layout::View(MAIN);
        other.insert(None, Side::Bottom, 1);
        assert_eq!(plan.with_view(&other, 2), None);
        other.insert(None, Side::Bottom, 9);
        assert_eq!(plan.with_view(&other, 2), None);
    }

    #[test]
    fn the_nearest_edge_wins() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 200.0));
        assert_eq!(
            nearest_edge(area, pos2(5.0, 100.0), 100.0, 50.0).1,
            Side::Left
        );
        assert_eq!(
            nearest_edge(area, pos2(200.0, 195.0), 100.0, 50.0).1,
            Side::Bottom
        );
        assert!(nearest_edge(area, pos2(200.0, 100.0), 100.0, 50.0).0 >= 1.0);
    }
}
