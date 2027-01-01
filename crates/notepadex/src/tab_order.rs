//! Tab and Shift+Tab, from one control to the next.
//!
//! egui goes round everything that asked for the keyboard, in the order in
//! which it was drawn: also handles that are only for the mouse, what is
//! scrolled out of sight or has no size, and a dialog's buttons before what
//! is above them, because those are drawn first. Here the keyboard goes to
//! what can be seen, in reading order, stays in the dialog it is in, scrolls
//! to where it goes, and what has it gets a line around it.

use egui::accesskit::{Action, ActionRequest, TreeId};
use egui::{
    Context, Event, FocusDirection, Id, Key, LayerId, Order, Rect, Stroke, StrokeKind, ViewportId,
    WidgetRect, WidgetRects,
};
use std::collections::{HashMap, HashSet};

/// A handle at most as thick is for the mouse: a splitter or a scroll bar.
const THIN: f32 = 12.0;
/// Frames in which a control that was scrolled to must have come into sight.
const FRAMES: u8 = 3;
/// Frames in which a new window takes the keyboard from the text.
const GIVE: u8 = 4;

/// A control that Tab stops at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub id: Id,
    pub rect: Rect,
    /// The part of it that can be seen.
    pub seen: Rect,
}

/// Where the keyboard is in one window.
#[derive(Debug, Default)]
struct Place {
    /// What has it, in which layer, and how many stops are before it.
    last: Option<(Id, LayerId, usize)>,
    /// Tab brought it there.
    by_tab: bool,
    /// It must be in sight after some frames, or it goes on in the direction.
    check: Option<(Id, FocusDirection, u8)>,
    /// What did not come into sight.
    unseen: HashSet<Id>,
    /// The windows inside the window, how long ago the user asked for
    /// something, and the one that got the keyboard as it opened.
    windows: Vec<LayerId>,
    asked: u8,
    opened: Option<LayerId>,
    /// Those that came by themselves ([`by_itself`]).
    alone: HashSet<LayerId>,
    /// The window that gets the keyboard, and for how many frames yet: the
    /// text takes it as a menu closes.
    give: Option<(LayerId, u8)>,
}

#[derive(Default)]
pub struct TabOrder(HashMap<ViewportId, Place>);

/// What a control said about itself in the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Said {
    /// It is only for the mouse.
    Skip,
    /// The row of a list, and whether it is the chosen one.
    Item(bool),
}

/// What the controls said, and in which pass.
type Notes = HashMap<Id, (u64, Said)>;

fn note(resp: &egui::Response, said: Said) {
    let pass = resp.ctx.cumulative_pass_nr();
    resp.ctx.data_mut(|d| {
        let all: &mut Notes = d.get_temp_mut_or_default(Id::unique("tab_order_notes"));
        if all.len() > 2000 {
            all.retain(|_, (p, _)| *p + 2 >= pass);
        }
        all.insert(resp.id, (pass, said));
    });
}

/// Tab does not stop at it: only the mouse uses it.
pub fn skip(resp: &egui::Response) {
    note(resp, Said::Skip);
}

/// The row of a list: Tab stops at one of the rows, the arrow keys go to the
/// others.
pub fn item(resp: &egui::Response, selected: bool) {
    note(resp, Said::Item(selected));
}

/// Whether it is the row of a list.
#[cfg(test)]
pub fn is_row(ctx: &Context, id: Id) -> bool {
    let notes: Option<Notes> = ctx.data(|d| d.get_temp(Id::unique("tab_order_notes")));
    notes.is_some_and(|n| matches!(n.get(&id), Some((_, Said::Item(_)))))
}

fn leave_id() -> Id {
    Id::unique("tab_order_leave")
}

fn first_id() -> Id {
    Id::unique("tab_order_first")
}

/// Something else wants Tab in the next frame, as a list under a field.
pub fn leave(ctx: &Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(leave_id(), pass));
}

/// The first control of the layer gets the keyboard in the next frame, unless
/// something has it by then: a dialog has opened. `None`: the layer in front.
pub fn first(ctx: &Context, layer: Option<LayerId>) {
    let id = first_id().with(ctx.viewport_id());
    ctx.data_mut(|d| d.insert_temp(id, layer));
    ctx.request_repaint();
}

/// The first control of a layer that is in sight: what was scrolled down
/// stays there.
fn first_of(ctx: &Context, layer: LayerId) -> Option<Id> {
    let all = order(ctx, false, layer, None);
    let screen = ctx.content_rect();
    let whole = |s: &&Stop| in_sight(s, screen) && s.seen.height() + 1.0 >= s.rect.height();
    all.iter().find(whole).or(all.first()).map(|s| s.id)
}

/// The dialog that opens in the layer gets the keyboard, whatever has it.
pub fn take(ctx: &Context, layer: LayerId) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("tab_order_take"), Some(layer)));
    ctx.request_repaint();
}

fn alone_id() -> Id {
    Id::unique("tab_order_alone")
}

/// The window `id`, drawn next, comes by itself, in a corner: it leaves the
/// keyboard to the text, also when the user clicked there just before.
pub fn by_itself(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        let all: &mut HashSet<Id> = d.get_temp_mut_or_default(alone_id());
        all.insert(id);
    });
}

/// Whether Tab stops at the control, by what it is.
fn stops(w: &WidgetRect) -> bool {
    let size = w.rect.size();
    let (short, long) = (size.min_elem(), size.max_elem());
    if !w.enabled || !w.sense.is_focusable() || !w.rect.is_finite() || short < 3.0 {
        return false;
    }
    if w.sense.senses_drag() {
        // a splitter; a corner to resize by, which no click is for either
        let handle = short <= THIN && long >= 4.0 * short;
        return !handle && (w.sense.senses_click() || long >= 3.0 * short);
    }
    true
}

/// `a` comes before all of `rest` when read: above, or left in its row.
fn before(a: Rect, rest: Rect) -> bool {
    a.bottom() <= rest.top() + 1.0 || a.right() <= rest.left() + 1.0
}

/// The title of a window with one, by which it is dragged.
fn title(widgets: &WidgetRects, layer: LayerId) -> Option<&WidgetRect> {
    // (so egui calls it)
    widgets.get(layer.id.with("__title_click"))
}

/// One `Ui` or control, with what is in it.
struct Node {
    own: Option<Stop>,
    /// The parts of the stops that can be seen.
    seen: Rect,
    /// Also what is scrolled away.
    all: Rect,
    children: Vec<usize>,
}

impl Node {
    fn new() -> Self {
        Node {
            own: None,
            seen: Rect::NOTHING,
            all: Rect::NOTHING,
            children: Vec::new(),
        }
    }

    fn place(&self) -> Rect {
        match self.seen.is_positive() {
            true => self.seen,
            false => self.all,
        }
    }
}

/// Whether `a` and `b` are in one row.
fn beside(a: Rect, b: Rect) -> bool {
    let both = a.bottom().min(b.bottom()) - a.top().max(b.top());
    both >= 0.5 * a.height().min(b.height())
}

/// Whether one is above the other, as in a column.
fn in_column(a: Rect, b: Rect) -> bool {
    a.left() < b.right() && b.left() < a.right()
}

/// Controls that a dialog puts wherever it likes, in the order in which it
/// draws them: column by column or group by group. One that is drawn later
/// than its neighbours goes to where it is seen.
fn in_place(children: &[usize], nodes: &[Node]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for c in children {
        let own = nodes[*c].place();
        let place = |i: usize| nodes[i].place();
        // back up, and not to the next column
        let stray = out.last().is_some_and(|p| {
            let last = place(*p);
            own.bottom() <= last.top() + 1.0 && own.left() < last.right()
                || beside(own, last) && own.right() <= last.left() + 1.0
        });
        if !stray {
            out.push(*c);
            continue;
        }
        let left_of = |i: &usize| beside(place(*i), own) && place(*i).left() < own.left();
        let nearest = |max: f32| {
            let all = (0..out.len()).filter(|i| left_of(&out[*i]));
            all.map(|i| (own.left() - place(out[i]).right(), i))
                .filter(|(gap, _)| *gap < max)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, i)| i + 1)
        };
        let above = || {
            let all = (0..out.len()).filter(|i| {
                let r = place(out[*i]);
                r.bottom() <= own.top() + 1.0 && in_column(r, own)
            });
            let mut at = all.max_by(|a, b| {
                let bottom = |i: &usize| place(out[*i]).bottom();
                bottom(a).total_cmp(&bottom(b))
            })?;
            // (after what is right of it)
            while out.get(at + 1).is_some_and(|n| {
                beside(place(*n), place(out[at])) && place(*n).left() > place(out[at]).left()
            }) {
                at += 1;
            }
            Some(at + 1)
        };
        let top = || {
            let all = out.iter().all(|i| place(*i).top() + 1.0 >= own.bottom());
            all.then_some(0)
        };
        let below = || {
            let mut all = out.iter();
            all.position(|i| {
                let r = place(*i);
                r.top() + 1.0 >= own.bottom() && in_column(r, own)
            })
        };
        let at = nearest(60.0)
            .or_else(above)
            .or_else(|| nearest(f32::INFINITY))
            .or_else(top)
            .or_else(below)
            .unwrap_or(out.len());
        out.insert(at, *c);
    }
    out
}

/// The children of a `Ui`, as they are read. They are drawn in this order but
/// for the first ones: a panel at the bottom or at the right is drawn before
/// what fills the rest, and a row that is filled from the right begins with
/// its last.
fn read(children: &[usize], nodes: &[Node]) -> Vec<usize> {
    let mut rests = vec![Rect::NOTHING; children.len() + 1];
    for i in (0..children.len()).rev() {
        rests[i] = rests[i + 1].union(nodes[children[i]].place());
    }
    let (mut out, mut later) = (Vec::new(), Vec::new());
    for (i, c) in children.iter().enumerate() {
        let (own, rest) = (nodes[*c].place(), rests[i + 1]);
        if i + 1 == children.len() || before(own, rest) {
            out.push(*c);
        } else if before(rest, own) {
            later.push(*c);
        } else {
            out.extend(in_place(&children[i..], nodes));
            break;
        }
    }
    out.extend(later.iter().rev());
    out
}

/// The stops of a layer in reading order, `keep` among them whatever it is.
pub fn order(ctx: &Context, now: bool, layer: LayerId, keep: Option<Id>) -> Vec<Stop> {
    let mut notes = Notes::new();
    ctx.data(|d| {
        if let Some(all) = d.get_temp::<Notes>(Id::unique("tab_order_notes")) {
            notes = all;
        }
    });
    ctx.viewport(|v| {
        let widgets = match now {
            true => &v.this_pass.widgets,
            false => &v.prev_pass.widgets,
        };
        one_of_each_list(in_order(widgets, layer, keep, &notes), keep, &notes)
    })
}

/// Of the rows of a list only the one that has the keyboard, the chosen one
/// or the first.
fn one_of_each_list(all: Vec<Stop>, keep: Option<Id>, notes: &Notes) -> Vec<Stop> {
    let row = |s: &Stop| match notes.get(&s.id) {
        Some((_, Said::Item(on))) => Some(*on),
        _ => None,
    };
    let mut out = Vec::new();
    let mut rest = &all[..];
    while let Some(first) = rest.first() {
        let n = rest.iter().take_while(|s| row(s).is_some()).count();
        let (list, after) = rest.split_at(n.max(1));
        rest = after;
        let kept = list.iter().find(|s| Some(s.id) == keep);
        let chosen = || list.iter().find(|s| row(s) == Some(true));
        out.push(*kept.or_else(chosen).unwrap_or(first));
    }
    out
}

fn in_order(widgets: &WidgetRects, layer: LayerId, keep: Option<Id>, notes: &Notes) -> Vec<Stop> {
    let all: Vec<&WidgetRect> = widgets.get_layer(layer).collect();
    // Escape closes a window, and nothing drags it by keys: its title and the
    // button in it are no stops, as on Windows
    let title = title(widgets, layer);
    // (without a title to drag, by its place: the last thing drawn)
    let whole = all.iter().fold(Rect::NOTHING, |r, w| r.union(w.rect));
    let last = all.iter().rev().find(|w| stops(w)).map(|w| w.id);
    let closes = |w: &WidgetRect| {
        layer.order == Order::Middle
            && last == Some(w.id)
            && (w.rect.size() - egui::vec2(14.0, 14.0)).length() < 2.0
            && w.rect.top() < whole.top() + 30.0
            && w.rect.right() > whole.right() - 30.0
    };
    let in_title = |w: &WidgetRect| {
        closes(w) || title.is_some_and(|t| t.id == w.id || t.parent_id == w.parent_id)
    };
    let skipped = |w: &WidgetRect| matches!(notes.get(&w.id), Some((_, Said::Skip)));
    let mut found: Vec<&WidgetRect> = all
        .iter()
        .copied()
        .filter(|w| Some(w.id) == keep || stops(w) && !in_title(w) && !skipped(w))
        .collect();
    if found.is_empty() {
        // a window that only says something
        found.extend(all.iter().filter(|w| stops(w) && !w.sense.senses_drag()));
    }
    // of two in the same place, a click gets to the one drawn last
    let same = |a: Rect, b: Rect| a.min.distance(b.min) < 1.5 && a.max.distance(b.max) < 1.5;
    let under: HashSet<Id> = found
        .iter()
        .enumerate()
        .filter(|(i, w)| {
            let over = |o: &&WidgetRect| {
                same(w.rect, o.rect) && o.sense.senses_click() | !w.sense.senses_click()
            };
            Some(w.id) != keep && found[i + 1..].iter().any(over)
        })
        .map(|(_, w)| w.id)
        .collect();
    found.retain(|w| !under.contains(&w.id));

    // the tree of what they are in
    let mut nodes = vec![Node::new()];
    let mut at: HashMap<Id, usize> = HashMap::new();
    for w in found {
        // (up to what is there already, or to the top)
        let mut path = vec![w.id];
        let mut up = w.parent_id;
        while path.len() < 200 && !path.contains(&up) && !at.contains_key(&up) {
            match widgets.get(up).filter(|p| p.layer_id == layer) {
                Some(p) => {
                    path.push(up);
                    up = p.parent_id;
                }
                None => break,
            }
        }
        let mut parent = at.get(&up).copied().unwrap_or(0);
        for id in path.into_iter().rev() {
            parent = *at.entry(id).or_insert_with(|| {
                nodes.push(Node::new());
                let new = nodes.len() - 1;
                nodes[parent].children.push(new);
                new
            });
        }
        nodes[parent].own = Some(Stop {
            id: w.id,
            rect: w.rect,
            seen: w.interact_rect,
        });
    }
    // (a child always comes after its parent)
    for i in (0..nodes.len()).rev() {
        let own = nodes[i].own;
        let mut all = own.map_or(Rect::NOTHING, |s| s.rect);
        let mut seen = own.map_or(Rect::NOTHING, |s| s.seen);
        if !seen.is_positive() {
            seen = Rect::NOTHING;
        }
        for c in &nodes[i].children {
            all = all.union(nodes[*c].all);
            seen = seen.union(nodes[*c].seen);
        }
        (nodes[i].all, nodes[i].seen) = (all, seen);
    }
    let mut out = Vec::new();
    let mut open = vec![0];
    while let Some(i) = open.pop() {
        out.extend(nodes[i].own);
        open.extend(read(&nodes[i].children, &nodes).into_iter().rev());
    }
    out
}

/// The layer that Tab goes round in: a list or menu that hangs open, the
/// layer of what has the keyboard, the dialog in front, or the window.
pub fn layer(ctx: &Context, focused: Option<Id>) -> LayerId {
    let filled = |l: &LayerId| ctx.viewport(|v| v.prev_pass.widgets.get_layer(*l).any(stops));
    let top = |order| ctx.memory(|m| m.areas().top_layer_id(order)).filter(filled);
    let own =
        focused.and_then(|id| ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.layer_id)));
    if egui::Popup::is_any_open(ctx) {
        if let Some(own) = own.filter(|l| l.order == Order::Foreground) {
            return own;
        }
        if let Some(list) = top(Order::Foreground) {
            return list;
        }
    }
    own.or_else(|| ctx.memory(|m| m.top_modal_layer()).filter(filled))
        .or_else(|| top(Order::Middle))
        .unwrap_or_else(LayerId::background)
}

/// Puts the keyboard at `to`, as egui does for Tab: a field selects its text.
fn go(ctx: &Context, layer: LayerId, to: Id, direction: FocusDirection) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
        if direction == FocusDirection::Next {
            m.move_focus(direction);
            m.interested_in_focus(to, layer);
        } else {
            // it gives it to the one that asked last
            m.move_focus(FocusDirection::None);
            m.interested_in_focus(to, layer);
            m.move_focus(FocusDirection::Previous);
            m.interested_in_focus(Id::unique("tab_order_nobody"), layer);
        }
        m.move_focus(FocusDirection::None);
    });
}

/// Scrolls to `id`, as egui does when a screen reader asks for it.
fn reveal(ctx: &Context, id: Id) {
    ctx.input_mut(|i| {
        i.events.push(Event::AccessKitActionRequest(ActionRequest {
            action: Action::ScrollIntoView,
            target_tree: TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        }))
    });
}

fn in_sight(s: &Stop, screen: Rect) -> bool {
    let seen = s.seen.intersect(screen).size();
    seen.min_elem() >= 2.0
}

impl Place {
    /// The stop `steps` after or before what has the keyboard.
    fn next(&self, ctx: &Context, focused: Option<Id>, back: bool) -> Option<(LayerId, Stop)> {
        // what had it is gone: on from its place
        let gone = self.last.filter(|(id, l, _)| {
            focused.is_none()
                && ctx.viewport(|v| {
                    let all = &v.prev_pass.widgets;
                    !all.contains(*id) && all.get_layer(*l).any(stops)
                })
        });
        let layer = gone.map_or_else(|| layer(ctx, focused), |(_, l, _)| l);
        let mut all = order(ctx, false, layer, focused);
        if let Some(root) = focused.and_then(|id| crate::panel_keys::panel_of(ctx, id)) {
            all.retain(|s| {
                ctx.viewport(|v| crate::panel_keys::is_in(&v.prev_pass.widgets, s.id, root))
            });
        }
        all.retain(|s| Some(s.id) == focused || !self.unseen.contains(&s.id));
        let n = all.len();
        if n == 0 {
            return None;
        }
        let at = match focused.and_then(|id| all.iter().position(|s| s.id == id)) {
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None => match gone {
                Some((_, _, i)) if back => (i.min(n) + n - 1) % n,
                Some((_, _, i)) => i % n,
                None if back => n - 1,
                None => 0,
            },
        };
        Some((layer, all[at]))
    }

    /// From `focused` to the next, or back.
    fn step(&mut self, ctx: &Context, focused: Option<Id>, back: bool) {
        let Some((layer, to)) = self.next(ctx, focused, back) else {
            return;
        };
        let direction = match back {
            true => FocusDirection::Previous,
            false => FocusDirection::Next,
        };
        go(ctx, layer, to.id, direction);
        self.by_tab = true;
        self.check = None;
        if to.seen.height() + 1.0 < to.rect.height() || to.seen.width() + 1.0 < to.rect.width() {
            reveal(ctx, to.id);
            self.check = Some((to.id, direction, FRAMES));
        }
        ctx.request_repaint();
    }
}

/// How often Tab was pressed, and whether with Shift.
fn pressed(events: &[Event]) -> (usize, bool) {
    let mut out = (0, false);
    for e in events {
        if let Event::Key {
            key: Key::Tab,
            pressed: true,
            modifiers,
            ..
        } = e
        {
            if modifiers.is_none() || modifiers.shift_only() {
                out = (out.0 + 1, modifiers.shift_only());
            }
        }
    }
    out
}

/// Whether what has the keyboard lets Tab go. Afterwards nothing has it
/// (`go` follows), or it has it as before.
fn lets_go(ctx: &Context, id: Id) -> bool {
    ctx.memory_mut(|m| {
        m.surrender_focus(id);
        // it gets it only where egui took the key as a step to the next
        let nobody = Id::unique("tab_order_nobody");
        m.interested_in_focus(nobody, LayerId::background());
        let free = m.focused().is_some();
        if !free {
            m.request_focus(id);
        }
        free
    })
}

/// What keeps Tab for itself and has the keyboard most of the time: asking
/// it (`lets_go`) would end what an input method is at.
fn is_text(ctx: &Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp(Id::unique("tab_order_text"))) == Some(id)
}

/// Notes that `id` has the keyboard and keeps Tab.
pub fn keeps(ctx: &Context, id: Id) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("tab_order_text"), id));
}

fn closed_id() -> Id {
    Id::unique("tab_order_closed")
}

/// Whether a window that had the keyboard has closed: the text gets it back.
pub fn closed(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(closed_id()))
        .is_some()
}

impl Place {
    fn give(&mut self, ctx: &Context) {
        let taken: Option<Option<LayerId>> =
            ctx.data_mut(|d| d.remove_temp(Id::unique("tab_order_take")));
        if let Some(layer) = taken.flatten() {
            self.give = Some((layer, GIVE));
        }
        let Some((layer, frames)) = self.give.take() else {
            return;
        };
        let focused = ctx.memory(|m| m.focused());
        let own = |id| ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.layer_id));
        if focused.and_then(own) != Some(layer) {
            if let Some(id) = focused {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            // (at first the window can say itself which control gets it)
            if frames < GIVE {
                if let Some(first) = first_of(ctx, layer) {
                    ctx.memory_mut(|m| m.request_focus(first));
                }
            }
        }
        if frames > 1 {
            self.give = Some((layer, frames - 1));
            ctx.request_repaint();
        }
    }

    /// A window that opens after a click or a command gets the keyboard, as a
    /// window of its own does, and not one that comes while the user types.
    fn windows(&mut self, ctx: &Context, focused: Option<Id>) {
        let typing = focused.is_some_and(|id| is_text(ctx, id));
        let asked = ctx.input(|i| {
            i.pointer.any_released()
                || i.events.iter().any(|e| match e {
                    Event::Key { key, modifiers, .. } => {
                        modifiers.command
                            || modifiers.ctrl
                            || modifiers.alt
                            || *key >= Key::F1 && *key <= Key::F12
                            || *key == Key::Enter && !typing
                    }
                    _ => false,
                })
        });
        self.asked = if asked {
            8
        } else {
            self.asked.saturating_sub(1)
        };
        let modal = ctx.memory(|m| m.top_modal_layer());
        let floats = crate::panel_keys::layers(ctx);
        // (whatever else lies over the document is of another order)
        let now: Vec<LayerId> = ctx.viewport(|v| {
            let all = v.this_pass.widgets.layer_ids();
            let windows = all.filter(|l| l.order == Order::Middle || Some(*l) == modal);
            windows.filter(|l| !floats.contains(l)).collect()
        });
        let own = |id| ctx.viewport(|v| v.this_pass.widgets.get(id).map(|w| w.layer_id));
        let before = std::mem::take(&mut self.windows);
        let alone: HashSet<Id> = ctx.data_mut(|d| d.remove_temp(alone_id()).unwrap_or_default());
        for l in now.iter().filter(|l| !before.contains(l)) {
            if alone.contains(&l.id) {
                self.alone.insert(*l);
                continue;
            }
            if self.asked == 0 && Some(*l) != modal {
                continue;
            }
            self.opened = Some(*l);
            self.give = Some((*l, GIVE));
            ctx.request_repaint();
        }
        if self.opened.is_some_and(|l| !now.contains(&l)) {
            // to the window under it, or to the text
            self.opened = now.iter().rfind(|l| !self.alone.contains(*l)).copied();
            if focused.and_then(own).is_none() {
                match self.opened {
                    Some(under) => first(ctx, Some(under)),
                    None => ctx.data_mut(|d| {
                        d.insert_temp(closed_id(), true);
                    }),
                }
                ctx.request_repaint();
            }
        }
        // one that came by itself was answered with a click: back to the text
        let all = self.alone.len();
        self.alone.retain(|l| now.contains(l));
        if self.alone.len() < all && self.opened.is_none() && focused.and_then(own).is_none() {
            ctx.data_mut(|d| d.insert_temp(closed_id(), true));
            ctx.request_repaint();
        }
        self.windows = now;
    }
}

impl egui::Plugin for TabOrder {
    fn debug_name(&self) -> &'static str {
        "notepadex tab order"
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let place = self.0.entry(ctx.viewport_id()).or_default();
        place.give(ctx);
        let focused = ctx.memory(|m| m.focused());
        let opened = first_id().with(ctx.viewport_id());
        if let Some(layer) = ctx.data_mut(|d| d.remove_temp::<Option<LayerId>>(opened)) {
            let layer = layer.unwrap_or_else(|| self::layer(ctx, None));
            let first = first_of(ctx, layer);
            if let Some(first) = first.filter(|_| focused.is_none()) {
                ctx.memory_mut(|m| m.request_focus(first));
            }
        }
        let (times, back) = ctx.input(|i| pressed(&i.events));
        if times == 0 {
            // the arrow keys went to something that is not there
            place.arrows(ctx);
            place.look(ctx);
            return;
        }
        let left: Option<u64> = ctx.data(|d| d.get_temp(leave_id()));
        if left.is_some_and(|p| p + 1 >= ctx.cumulative_pass_nr())
            || focused.is_some_and(|id| is_text(ctx, id) || !lets_go(ctx, id))
        {
            return;
        }
        let mut from = focused;
        for _ in 0..times {
            place.step(ctx, from, back);
            from = ctx.memory(|m| m.focused());
        }
        // whatever has it now does not type a tab
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let tab = matches!(e, Event::Key { key: Key::Tab, pressed: true, modifiers, .. }
                    if modifiers.is_none() || modifiers.shift_only());
                !tab
            })
        });
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let place = self.0.entry(ctx.viewport_id()).or_default();
        if ctx.input(|i| i.pointer.any_pressed()) {
            place.by_tab = false;
            place.check = None;
        }
        let focused = ctx.memory(|m| m.focused());
        place.windows(ctx, focused);
        let Some(id) = focused else {
            return;
        };
        let Some(w) = ctx.viewport(|v| v.this_pass.widgets.get(id).copied()) else {
            return;
        };
        if place.last.is_none_or(|(l, _, _)| l != id) {
            let all = order(ctx, true, w.layer_id, Some(id));
            let before = all.iter().position(|s| s.id == id).unwrap_or(0);
            place.last = Some((id, w.layer_id, before));
        }
        if !place.by_tab || is_text(ctx, id) || crate::panel_keys::panel_of(ctx, id).is_some() {
            return;
        }
        // (a page or a list shows it by itself)
        let seen = w.interact_rect;
        if seen.is_positive() && seen.height() < 0.4 * ctx.content_rect().height() {
            let color = ctx.global_style().visuals.selection.stroke.color;
            ctx.layer_painter(w.layer_id)
                .with_clip_rect(ctx.content_rect())
                .rect_stroke(seen, 2.0, Stroke::new(1.0, color), StrokeKind::Outside);
        }
    }
}

impl Place {
    /// After an arrow key: egui goes to the nearest control in the
    /// direction, whatever it is. Back from one that is no stop.
    fn arrows(&mut self, ctx: &Context) {
        let (now, via) = ctx.memory(|m| (m.focused(), m.focused_via()));
        let (Some(now), Some(via), Some((was, layer, _))) = (now, via, self.last) else {
            return;
        };
        use FocusDirection::{Down, Left, Right, Up};
        if now == was || !matches!(via, Up | Down | Left | Right) {
            return;
        }
        let ok = ctx.viewport(|v| {
            let all = &v.prev_pass.widgets;
            !all.contains(was)
                || all.get(now).is_some_and(|w| {
                    w.layer_id == layer && stops(w) && w.interact_rect.is_positive()
                })
        });
        if ok {
            self.by_tab = true;
        } else {
            ctx.memory_mut(|m| m.request_focus(was));
        }
    }

    /// Goes on from a control that did not come into sight.
    fn look(&mut self, ctx: &Context) {
        let Some((id, direction, frames)) = self.check.take() else {
            return;
        };
        if !ctx.memory(|m| m.has_focus(id)) {
            return;
        }
        let screen = ctx.content_rect();
        let seen = ctx.viewport(|v| {
            let w = v.prev_pass.widgets.get(id);
            w.map(|w| Stop {
                id,
                rect: w.rect,
                seen: w.interact_rect,
            })
        });
        if seen.is_some_and(|s| in_sight(&s, screen)) {
            self.unseen.remove(&id);
        } else if frames > 0 {
            self.check = Some((id, direction, frames - 1));
            ctx.request_repaint();
        } else {
            self.unseen.insert(id);
            self.step(ctx, Some(id), direction == FocusDirection::Previous);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Align, Layout, Modifiers, Panel, RawInput, Sense, Ui};

    struct Test {
        ctx: Context,
    }

    impl Test {
        fn new() -> Self {
            let ctx = Context::default();
            ctx.add_plugin(TabOrder::default());
            Test { ctx }
        }

        fn frame(&self, tab: Option<Modifiers>, draw: &mut dyn FnMut(&mut Ui)) -> Option<Id> {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                events: tab
                    .map(|modifiers| Event::Key {
                        key: Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    })
                    .into_iter()
                    .collect(),
                ..Default::default()
            };
            let mut out = self.ctx.run_ui(input, |ui| draw(ui));
            out.textures_delta.clear();
            self.ctx.memory(|m| m.focused())
        }

        /// The names of what has the keyboard after each Tab.
        fn walk(
            &self,
            times: usize,
            m: Modifiers,
            draw: &mut dyn FnMut(&mut Ui, &mut Names),
        ) -> String {
            let mut names = Names::new();
            let mut out = Vec::new();
            for _ in 0..2 {
                self.frame(None, &mut |ui| draw(ui, &mut names));
            }
            for _ in 0..times {
                self.frame(Some(m), &mut |ui| draw(ui, &mut names));
                let mut now = None;
                for _ in 0..6 {
                    now = self.frame(None, &mut |ui| draw(ui, &mut names));
                }
                let name = now.and_then(|id| names.get(&id).cloned());
                out.push(name.unwrap_or(format!("{now:?}")));
            }
            out.join(" ")
        }
    }

    type Names = HashMap<Id, String>;

    fn button(ui: &mut Ui, names: &mut Names, name: &str) {
        let id = ui.button(name).id;
        names.insert(id, name.into());
    }

    /// The buttons at the bottom are drawn first and from the right.
    fn dialog(ui: &mut Ui, names: &mut Names) {
        Panel::top("t").show(ui, |ui| button(ui, names, "top"));
        Panel::bottom("b").show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for n in ["Help", "Cancel", "OK"] {
                    button(ui, names, n);
                }
            });
        });
        Panel::left("l").resizable(true).show(ui, |ui| {
            for n in ["l1", "l2"] {
                button(ui, names, n);
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            // nothing for the keyboard: a handle, a point, one switched off
            let at = ui.max_rect();
            ui.interact(
                Rect::from_min_size(at.min, vec2(6.0, 200.0)),
                Id::unique("bar"),
                Sense::click_and_drag(),
            );
            ui.interact(
                Rect::from_min_size(at.min, vec2(0.0, 0.0)),
                Id::unique("point"),
                Sense::click(),
            );
            ui.add_enabled(false, egui::Button::new("off"));
            for n in ["c1", "c2"] {
                button(ui, names, n);
            }
        });
    }

    #[test]
    fn reading_order() {
        let t = Test::new();
        assert_eq!(
            t.walk(9, Modifiers::NONE, &mut dialog),
            "top l1 l2 c1 c2 OK Cancel Help top"
        );
        let t = Test::new();
        assert_eq!(
            t.walk(9, Modifiers::SHIFT, &mut dialog),
            "Help Cancel OK c2 c1 l2 l1 top Help"
        );
    }

    #[test]
    fn two_columns_in_one_ui() {
        let mut draw = |ui: &mut Ui, names: &mut Names| {
            for (n, x, y) in [
                ("a1", 0.0, 0.0),
                ("a2", 0.0, 30.0),
                ("a3", 0.0, 60.0),
                ("b1", 200.0, 0.0),
                ("b2", 200.0, 30.0),
            ] {
                let at = Rect::from_min_size(pos2(x, y), vec2(50.0, 20.0));
                let id = ui.put(at, egui::Button::new(n)).id;
                names.insert(id, n.into());
            }
        };
        let t = Test::new();
        assert_eq!(t.walk(5, Modifiers::NONE, &mut draw), "a1 a2 a3 b1 b2");
    }

    #[test]
    fn scrolls_to_it_and_skips_what_never_shows() {
        let mut offset = 0.0;
        let mut draw = |ui: &mut Ui, names: &mut Names| {
            button(ui, names, "first");
            // off the window, and nothing scrolls there
            let at = Rect::from_min_size(pos2(900.0, 10.0), vec2(50.0, 20.0));
            ui.interact(at, Id::unique("away"), Sense::click());
            let area = egui::ScrollArea::vertical().max_height(60.0);
            let out = area.show(ui, |ui| {
                for n in 0..10 {
                    button(ui, names, &format!("s{n}"));
                }
            });
            offset = out.state.clamped_offset().y;
        };
        let t = Test::new();
        assert_eq!(
            t.walk(12, Modifiers::NONE, &mut draw),
            "first s0 s1 s2 s3 s4 s5 s6 s7 s8 s9 first"
        );
        let t = Test::new();
        t.walk(11, Modifiers::NONE, &mut draw);
        assert!(offset > 50.0, "{offset}");
    }

    #[test]
    fn goes_on_from_what_is_gone() {
        let t = Test::new();
        let mut names = Names::new();
        let mut draw = |ui: &mut Ui, all: &[&str]| {
            for n in all {
                let id = ui.push_id(n, |ui| ui.button(*n).id).inner;
                names.insert(id, n.to_string());
            }
        };
        let tab = Some(Modifiers::NONE);
        let all = ["a", "b", "c", "d"];
        t.frame(None, &mut |ui| draw(ui, &all));
        for _ in 0..2 {
            t.frame(tab, &mut |ui| draw(ui, &all));
        }
        for _ in 0..3 {
            t.frame(None, &mut |ui| draw(ui, &["a", "c", "d"]));
        }
        let now = t.frame(tab, &mut |ui| draw(ui, &["a", "c", "d"]));
        assert_eq!(
            now.and_then(|id| names.get(&id).cloned()).as_deref(),
            Some("c")
        );
    }

    #[test]
    fn a_field_that_types_tabs_keeps_them() {
        let t = Test::new();
        let mut text = String::new();
        let id = Id::unique("code");
        let mut draw = |ui: &mut Ui| {
            ui.add(egui::TextEdit::multiline(&mut text).id(id).lock_focus(true));
            let _ = ui.button("next");
        };
        t.frame(None, &mut draw);
        t.ctx.memory_mut(|m| m.request_focus(id));
        t.frame(None, &mut draw);
        t.frame(None, &mut draw);
        assert_eq!(t.frame(Some(Modifiers::NONE), &mut draw), Some(id));
        assert_eq!(text, "\t");
    }
}
