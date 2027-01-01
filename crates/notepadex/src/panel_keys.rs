//! The panels by keyboard: F6 goes from the text to the panels one after
//! the other and back, Shift+F6 the other way, and Ctrl+F6 moves the panel
//! that has the keyboard: the arrow keys dock it on a side, Shift with them
//! resizes it. View > Panels has these and the same steps one by one.
//!
//! The panel that has the keyboard has the orange line of the active tab
//! over its caption. The line of the tab is pale meanwhile.
//!
//! Within a panel the arrow keys and Tab go from one control to the next, as
//! everywhere in egui, but they do not leave the panel, and what they reach
//! has a line around it. Esc goes back to the text.
//!
//! A panel that the user opens, by a key, a menu, the toolbar or the command
//! palette, gets the keyboard ([`before_command`]). One that comes by itself
//! does not: at the start, with a profile, or for the output of what runs.
//!
//! A click anywhere in a panel gives it the keyboard as well ([`click`]),
//! next to what the click does. Where nothing under the pointer takes it, the
//! panel itself has it ([`State::hold`]): its keys do nothing by themselves,
//! and the arrow keys and Tab go on to its controls. What the click opens in
//! the text, or a window that it opens, has the keyboard instead.
//!
//! Every pane has its caption from the docking manager (crate::dock), which
//! notes here what it draws. A control belongs to the pane whose `Ui` it is
//! in, however deep.

use crate::app::App;
use crate::dock::{Docking, Place};
use crate::native_lang::ui as tr;
use crate::panels::Panel;
use crate::roles::roles;
use egui::{vec2, Align2, Context, Event, FocusDirection, FontId, Id, Key};
use egui::{KeyboardShortcut, LayerId, Modifiers, Popup, Rect, Stroke, StrokeKind};
use std::collections::HashMap;

pub const CMD_NEXT: i32 = 917_600;
pub const CMD_PREVIOUS: i32 = 917_601;
pub const CMD_MOVE: i32 = 917_602;
pub const CMD_NEXT_TAB: i32 = 917_603;
pub const CMD_LEFT: i32 = 917_604;
pub const CMD_RIGHT: i32 = 917_605;
pub const CMD_TOP: i32 = 917_606;
pub const CMD_BOTTOM: i32 = 917_607;
pub const CMD_FLOAT: i32 = 917_608;
pub const CMD_SIDE_BY_SIDE: i32 = 917_609;
pub const CMD_CLOSE: i32 = 917_610;

pub const TITLE: &str = "Panels";

/// View > Panels; 0 is a line between them.
pub const MENU: [(i32, &str); 13] = [
    (CMD_NEXT, "Go to Next Panel"),
    (CMD_PREVIOUS, "Go to Previous Panel"),
    (CMD_NEXT_TAB, "Go to Next Tab of the Panel"),
    (0, ""),
    (CMD_MOVE, "Move or Resize Panel..."),
    (CMD_LEFT, "Dock Panel Left"),
    (CMD_RIGHT, "Dock Panel Right"),
    (CMD_TOP, "Dock Panel Top"),
    (CMD_BOTTOM, "Dock Panel Bottom"),
    (CMD_FLOAT, "Unpin Panel (Float)"),
    (CMD_SIDE_BY_SIDE, "Panel Side by Side"),
    (0, ""),
    (CMD_CLOSE, "Close Panel"),
];

/// How high the line of the active tab, and of the panel that has the
/// keyboard, is.
pub const LINE: f32 = 3.0;

/// How far a key moves or resizes a panel.
const STEP: f32 = 24.0;
/// Frames in which a panel that moves or opens is waited for.
const TRIES: u8 = 6;

pub fn handles(id: i32) -> bool {
    id != 0 && MENU.iter().any(|(c, _)| *c == id)
}

pub fn default_key(id: i32) -> Option<KeyboardShortcut> {
    let modifiers = match id {
        CMD_NEXT => Modifiers::NONE,
        CMD_PREVIOUS => Modifiers::SHIFT,
        CMD_MOVE => Modifiers::CTRL,
        CMD_NEXT_TAB => Modifiers::CTRL | Modifiers::SHIFT,
        _ => return None,
    };
    Some(KeyboardShortcut::new(modifiers, Key::F6))
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    let all = MENU.into_iter().filter(|(id, _)| *id != 0);
    all.map(|(id, title)| (format!("View: {}", title.trim_end_matches("...")), id))
}

/// A pane as it was drawn.
#[derive(Clone, Debug)]
pub struct Pane {
    pub key: String,
    pub title: String,
    pub place: Place,
    /// Which half of its dock it is in, if it can be in one.
    pub second: Option<bool>,
    pub rect: Rect,
    pub layer: LayerId,
    /// The `Ui` that everything in it is in.
    pub root: Id,
}

/// A panel being moved by keys, and how all of them were.
#[derive(Clone, Debug)]
struct Moving {
    key: String,
    places: String,
    sizes: String,
}

#[derive(Debug, Default)]
pub struct State {
    /// The panes drawn so far in this frame, and those of the last one.
    drawn: Vec<Pane>,
    panes: Vec<Pane>,
    /// The pane that has the keyboard, and the control in it that does.
    focused: Option<(String, Id)>,
    /// The pane that had it last: the one the commands of the menu are about.
    last: Option<String>,
    /// What had the keyboard in each pane.
    controls: HashMap<String, Id>,
    /// The pane that gets the keyboard, and frames to wait for it.
    want: Option<(String, u8)>,
    /// The user opens a panel: the panes there were before, and frames to
    /// wait for the new one.
    opening: Option<(Vec<String>, u8)>,
    /// The pane to get the keyboard was just opened: what is in it may come
    /// some frames later, or take the keyboard by itself.
    new: bool,
    /// The keyboard was moved by keys: what has it is marked.
    by_keys: bool,
    /// The pane that the pointer pressed last, unless it pressed something
    /// else since. The menus of a pane count as the pane.
    pressed: Option<String>,
    /// That click is not over yet.
    clicking: bool,
    /// The pane in `want` was clicked: no button of it gets the keyboard.
    by_click: bool,
    /// What a panel did in this frame gives the keyboard to the text.
    to_text: bool,
    /// The document that is to have it and does not take it: a board or a
    /// picture, which has its keys while nothing else has the keyboard.
    waits: Option<u64>,
    /// A control to scroll to.
    reveal: Option<Id>,
    /// A pane to close, as its own button does.
    pub close: Option<String>,
    moving: Option<Moving>,
}

/// Whether control `id` is in the `Ui` `root`.
pub fn is_in(widgets: &egui::WidgetRects, id: Id, root: Id) -> bool {
    let mut at = id;
    // (nothing is nested as deep)
    for _ in 0..200 {
        if at == root {
            return true;
        }
        match widgets.get(at) {
            Some(w) if w.parent_id != at => at = w.parent_id,
            _ => return false,
        }
    }
    false
}

/// A control that can have the keyboard.
struct Control {
    id: Id,
    rect: Rect,
    /// The part of it that can be seen.
    seen: Rect,
    click: bool,
}

/// The controls of a pane.
fn controls(widgets: &egui::WidgetRects, pane: &Pane) -> Vec<Control> {
    let all = widgets.get_layer(pane.layer);
    all.filter(|w| w.enabled && w.sense.is_focusable() && is_in(widgets, w.id, pane.root))
        .map(|w| Control {
            id: w.id,
            rect: w.rect,
            seen: w.interact_rect,
            click: w.sense.senses_click(),
        })
        .collect()
}

impl State {
    /// Whether pane `key` has the keyboard.
    pub fn is(&self, key: &str) -> bool {
        self.focused.as_ref().is_some_and(|(k, _)| k == key)
    }

    /// Whether a panel has the keyboard, and not the document.
    pub fn any(&self) -> bool {
        self.focused.is_some()
    }

    /// The pane that has the keyboard.
    #[cfg(test)]
    pub fn key(&self) -> Option<&str> {
        self.focused.as_ref().map(|(k, _)| k.as_str())
    }

    /// Where pane `key` is.
    #[cfg(test)]
    pub fn rect(&self, key: &str) -> Option<Rect> {
        self.pane(key).map(|p| p.rect)
    }

    #[cfg(test)]
    pub fn width(&self, key: &str) -> f32 {
        self.pane(key).map_or(0.0, |p| p.rect.width())
    }

    /// A pane's caption is drawn: what follows in its `Ui` is the pane.
    pub fn begin(&mut self, ctx: &Context, pane: Pane) {
        self.keep_tab(ctx);
        self.drawn.push(pane);
    }

    /// After a pane is drawn: Tab on its last control goes to its first one.
    /// What is drawn next would get the keyboard otherwise, in the frame in
    /// which Tab is pressed: the text would have a tab typed into it.
    pub fn keep_tab(&self, ctx: &Context) {
        let Some((key, id)) = &self.focused else {
            return;
        };
        let pressed = ctx.input(|i| {
            let tab = |e: &Event| {
                matches!(e, Event::Key { key: Key::Tab, pressed: true, modifiers, .. }
                    if modifiers.is_none())
            };
            i.events.iter().any(tab)
        });
        if !pressed || ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let Some(pane) = self.drawn.last().filter(|p| p.key == *key) else {
            return;
        };
        let first = ctx.viewport(|v| {
            let widgets = &v.this_pass.widgets;
            // (it was in the pane and gave the keyboard away)
            widgets.get(*id)?;
            controls(widgets, pane).first().map(|c| c.id)
        });
        if let Some(first) = first {
            ctx.memory_mut(|m| {
                // egui has the keyboard ready for the next one that asks
                m.interested_in_focus(Id::unique("panel_keys_nobody"), pane.layer);
                m.request_focus(first);
            });
        }
    }

    fn pane(&self, key: &str) -> Option<&Pane> {
        self.panes.iter().find(|p| p.key == key)
    }

    /// The pane that a command is about: the one that has the keyboard, else
    /// the one that had it last, else the first.
    fn target(&self) -> Option<&Pane> {
        let focused = self.focused.as_ref().and_then(|(k, _)| self.pane(k));
        focused
            .or_else(|| self.last.as_ref().and_then(|k| self.pane(k)))
            .or(self.panes.first())
    }

    fn ask(&mut self, key: &str) {
        self.want = Some((key.to_string(), TRIES));
        self.new = false;
        self.by_click = false;
        self.by_keys = true;
    }

    /// Pane `key` was clicked, or its tab, and gets the keyboard.
    pub fn clicked(&mut self, key: &str) {
        self.want = Some((key.to_string(), TRIES));
        self.new = false;
        self.by_click = true;
        self.pressed = Some(key.to_string());
    }

    /// Pane `key` itself, which has the keyboard after a click on nothing in
    /// it. It is only there meanwhile, so no Tab stops at it.
    pub fn hold(&self, ui: &egui::Ui, key: &str, title: &str, caption: Rect) {
        let id = holder(key);
        // (a menu has the keyboard for a while)
        let noted = self.focused.as_ref().is_some_and(|(_, c)| *c == id);
        let wanted = noted || ui.memory(|m| m.has_focus(id));
        // (a pane that was just unpinned is drawn at both places once)
        let drawn = || ui.ctx().viewport(|v| v.this_pass.widgets.contains(id));
        if wanted && !drawn() {
            let resp = ui.interact(caption, id, egui::Sense::focusable_noninteractive());
            let role = egui::accesskit::Role::Group;
            resp.widget_info(|| egui::WidgetInfo::labeled(role, true, tr(title)));
        }
    }
}

/// Whether command `id` is there to open a panel, and not to run something
/// that shows its output in one.
fn opens_panel(id: i32) -> bool {
    use crate::resources::cmd;
    Panel::from_command(id).is_some()
        || crate::nexplugins::handles(id)
        || crate::npp::handles(id)
        || crate::notes_graph::handles(id)
        || matches!(
            id,
            cmd::IDM_FILE_CONTAININGFOLDERASWORKSPACE
                | crate::cloud::CMD_CLOUD_SESSIONS
                | crate::collab::CMD_TERMINAL
                | crate::debugger::CMD_DEBUGGER
                | crate::debugger::CMD_WATCH
                | crate::debugger::CMD_MEMORY
                | crate::debugger::CMD_DISASSEMBLY
                | crate::git::CMD_GITHUB_NEW_PULL
                | crate::git::CMD_GITHUB_OF_BRANCH
                | crate::git::CMD_GIT_HISTORY
                | crate::git::CMD_GIT_STASHES
                | crate::git::CMD_GIT_TAGS
                | crate::git::CMD_GIT_WORKTREES
                | crate::lsp::CMD_LSP_INCOMING_CALLS
                | crate::lsp::CMD_LSP_OUTGOING_CALLS
                | crate::lsp::CMD_LSP_SUPERTYPES
                | crate::lsp::CMD_LSP_SUBTYPES
                | crate::terminal::CMD_TERMINAL
                | crate::todo::CMD_CALENDAR
        )
}

/// Before a command that the user picked runs: the panel that it opens gets
/// the keyboard.
pub fn before_command(app: &mut App, id: i32) {
    if id == crate::resources::cmd::IDM_FOCUS_ON_FOUND_RESULTS {
        app.panels.dock.focus.ask("search_results");
    } else if opens_panel(id) {
        opening(app);
    }
}

/// The user opens a panel, and it gets the keyboard once it is there.
pub fn opening(app: &mut App) {
    let state = &mut app.panels.dock.focus;
    let before = state.panes.iter().map(|p| p.key.clone()).collect();
    state.opening = Some((before, TRIES));
}

/// Looks for the panel that the user opens.
fn opened(app: &mut App, ctx: &Context) {
    let Some((before, tries)) = app.panels.dock.focus.opening.take() else {
        return;
    };
    let new = app.panels.dock.focus.panes.iter().find(|p| {
        // (where one was closed, the panel behind it is no new one)
        !before.contains(&p.key)
            && app
                .panels
                .with_key(&p.key)
                .is_none_or(|p| app.panels.picked(p))
    });
    let new = new.map(|p| p.key.clone());
    let state = &mut app.panels.dock.focus;
    if let Some(key) = new {
        // not to the button that closed it
        state.controls.remove(&key);
        state.ask(&key);
        state.new = true;
    } else if tries > 0 {
        state.opening = Some((before, tries - 1));
        ctx.request_repaint();
    }
}

/// What has the keyboard when pane `key` itself does.
fn holder(key: &str) -> Id {
    Id::unique(("panel_keys_holder", key))
}

/// Whether a panel itself has the keyboard, and none of its controls.
pub fn idle(ctx: &Context) -> bool {
    let noted: Option<Option<String>> = ctx.data(|d| d.get_temp(idle_id()));
    let key = noted.flatten();
    key.is_some_and(|k| ctx.memory(|m| m.has_focus(holder(&k))))
}

fn idle_id() -> Id {
    Id::unique("panel_keys_idle")
}

fn noted_id() -> Id {
    Id::unique("panel_keys_focused")
}

fn roots_id() -> Id {
    Id::unique("panel_keys_roots")
}

/// The panels that were drawn: their layers and their `Ui`s.
type Roots = Vec<(LayerId, Id)>;

/// The layers of the panels.
pub fn layers(ctx: &Context) -> Vec<LayerId> {
    let roots: Option<std::sync::Arc<Roots>> = ctx.data(|d| d.get_temp(roots_id()));
    let all = roots.iter().flat_map(|r| r.iter());
    all.map(|(l, _)| *l).collect()
}

/// The `Ui` of the panel that control `id` is in.
pub fn panel_of(ctx: &Context, id: Id) -> Option<Id> {
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return None;
    }
    let roots: std::sync::Arc<Roots> = ctx.data(|d| d.get_temp(roots_id()))?;
    ctx.viewport(|v| {
        let mut all = roots.iter().map(|(_, r)| *r);
        all.find(|r| {
            let has = |w: &egui::WidgetRects| w.contains(id) && is_in(w, id, *r);
            has(&v.this_pass.widgets) || has(&v.prev_pass.widgets)
        })
    })
}

/// The control of a panel that has the keyboard.
pub fn in_panel(ctx: &Context) -> Option<Id> {
    let noted: Option<Id> = ctx.data(|d| d.get_temp(noted_id()))?;
    noted.filter(|id| ctx.memory(|m| m.has_focus(*id)))
}

/// Before anything else looks at the keys. `free`: no dialog, list or menu
/// has them.
pub fn take_keys(app: &mut App, ctx: &Context, free: bool, commands: &mut Vec<i32>) {
    if ctx.input(|i| i.pointer.any_pressed()) {
        app.panels.dock.focus.by_keys = false;
        app.panels.dock.focus.moving = None;
    }
    if !free {
        app.panels.dock.focus.moving = None;
        return;
    }
    if app.panels.dock.focus.moving.is_some() {
        move_by_keys(app, ctx);
        return;
    }
    // the shell gets every key but these
    if crate::terminal::has_focus(ctx) {
        for (id, _) in MENU {
            if let Some(s) = crate::shortcuts::key_of(app, id) {
                if ctx.input_mut(|i| crate::app::consume_exactly(i, &s)) {
                    commands.push(id);
                }
            }
        }
    }
    stay_in_pane(&mut app.panels.dock.focus, ctx);
    reveal(&mut app.panels.dock.focus, ctx);
}

/// The arrow keys and Shift+Tab went out of the panel at the end of the last
/// frame: back into it, before anything is drawn.
fn stay_in_pane(state: &mut State, ctx: &Context) {
    let Some((key, was)) = &state.focused else {
        return;
    };
    let (now, via) = ctx.memory(|m| (m.focused(), m.focused_via()));
    let (Some(now), Some(via), Some(pane)) = (now, via, state.pane(key)) else {
        return;
    };
    if now == *was || via == FocusDirection::None || Popup::is_any_open(ctx) {
        return;
    }
    let to = ctx.viewport(|v| {
        let widgets = &v.prev_pass.widgets;
        if is_in(widgets, now, pane.root) {
            return None;
        }
        match via {
            FocusDirection::Previous => controls(widgets, pane).last().map(|c| c.id),
            _ => Some(*was),
        }
    });
    state.by_keys = true;
    if let Some(to) = to {
        ctx.memory_mut(|m| m.request_focus(to));
    }
}

/// Scrolls to the control that got the keyboard, as egui does when a screen
/// reader asks for it.
fn reveal(state: &mut State, ctx: &Context) {
    use egui::accesskit::{Action, ActionRequest, TreeId};
    let Some(id) = state.reveal.take() else {
        return;
    };
    ctx.input_mut(|i| {
        i.events.push(Event::AccessKitActionRequest(ActionRequest {
            action: Action::ScrollIntoView,
            target_tree: TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        }))
    });
}

/// After the panes and the document are drawn: who has the keyboard now.
pub fn frame(app: &mut App, ctx: &Context) {
    let floats = |app: &App, p: &Pane| app.panels.dock.float_of(&p.key);
    let mut panes = std::mem::take(&mut app.panels.dock.focus.drawn);
    for p in panes.iter_mut().filter(|p| p.place == Place::Float) {
        p.rect = floats(app, p).unwrap_or(p.rect);
    }
    app.panels.dock.focus.close = None;
    let roots: Roots = panes.iter().map(|p| (p.layer, p.root)).collect();
    ctx.data_mut(|d| d.insert_temp(roots_id(), std::sync::Arc::new(roots)));
    let away = app.palette.open || crate::menu_bar::has_keys(app) || Popup::is_any_open(ctx);
    let had = app.panels.dock.focus.focused.clone();
    let id = ctx.memory(|m| m.focused());
    let now = ctx.viewport(|v| {
        let widgets = &v.this_pass.widgets;
        let id = id?;
        let pane = panes.iter().find(|p| is_in(widgets, id, p.root))?;
        Some((pane.key.clone(), id))
    });
    let state = &mut app.panels.dock.focus;
    state.panes = panes;
    // a menu or a list has it for a while
    let now = now.or_else(|| had.clone().filter(|(k, _)| away && state.pane(k).is_some()));
    let changed = now != had;
    if let Some((key, id)) = &now {
        state.last = Some(key.clone());
        // (F6 comes back to the control before)
        if *id != holder(key) {
            state.controls.insert(key.clone(), *id);
        }
    }
    state.focused = now;
    if changed {
        let itself = state.focused.as_ref().filter(|(k, id)| *id == holder(k));
        let itself = itself.map(|(k, _)| k.clone());
        ctx.data_mut(|d| {
            d.insert_temp(noted_id(), state.focused.as_ref().map(|(_, id)| *id));
            d.insert_temp(idle_id(), itself);
        });
        let title = state.focused.as_ref().and_then(|(k, _)| state.pane(k));
        if let Some(p) = title.filter(|p| had.as_ref().is_none_or(|(k, _)| *k != p.key)) {
            crate::a11y::announce_change(ctx, "panel", &p.title);
        }
        if state.by_keys {
            hidden_part(state, ctx);
        }
        ctx.request_repaint();
    }
    let tab = app.tab();
    let waits = tab.view.focus.then_some(tab.id);
    app.panels.dock.focus.waits = waits;
    click(app, ctx, id);
    let state = &mut app.panels.dock.focus;
    // its control is gone, with its panel or by Esc: the text has it again
    let left = had.is_some() && state.focused.is_none() && state.want.is_none() && !away;
    let nobody = id.is_none_or(|id| ctx.viewport(|v| !v.this_pass.widgets.contains(id)));
    if left && nobody && !crate::os_window::modal_open() {
        let (closed, escape) = {
            let key = had.as_ref().map(|(k, _)| k.as_str()).unwrap_or_default();
            let escape = ctx.input(|i| i.key_pressed(Key::Escape));
            (state.pane(key).is_none(), escape)
        };
        if closed || escape {
            crate::menu_bar::to_document(app, ctx);
        }
    }
    opened(app, ctx);
    give(app, ctx);
    paint(app, ctx);
}

/// Between the panels and the text. egui takes the keyboard from what was not
/// clicked, also when the click gave it to the text just now.
pub fn before_text(app: &mut App) {
    let tab = app.tab();
    let wanted = tab.view.focus.then_some(tab.id);
    let state = &mut app.panels.dock.focus;
    state.to_text = wanted.is_some() && wanted != state.waits;
}

/// The pane at `p`, but for its borders, which resize it.
fn pane_at(panes: &[Pane], ctx: &Context, p: egui::Pos2) -> Option<String> {
    let layer = ctx.layer_id_at(p)?;
    let pane = panes
        .iter()
        .find(|pane| pane.layer == layer && pane.rect.contains(p))?;
    let other = ctx.dragged_id().is_some_and(|id| {
        ctx.viewport(|v| {
            let widgets = &v.this_pass.widgets;
            widgets.contains(id) && !is_in(widgets, id, pane.root)
        })
    });
    (!other).then(|| pane.key.clone())
}

/// A click on a pane gives it the keyboard. `id` has it now.
fn click(app: &mut App, ctx: &Context, id: Option<Id>) {
    let (pressed, clicked, down, at) = ctx.input(|i| {
        let p = &i.pointer;
        (
            p.any_pressed(),
            p.any_click(),
            p.any_down(),
            p.interact_pos(),
        )
    });
    let area = app.views.area;
    let busy = app.palette.open || crate::os_window::modal_open();
    let state = &mut app.panels.dock.focus;
    if let Some(p) = at.filter(|_| pressed) {
        let over = ctx.layer_id_at(p).map(|l| l.order);
        if let Some(key) = pane_at(&state.panes, ctx, p) {
            state.pressed = Some(key);
        } else if over != Some(egui::Order::Foreground) {
            // (that is a menu, of the pane if the pane was pressed before)
            state.pressed = None;
            // a drag in a board or a diagram is no click for egui
            let held = id.filter(|id| state.panes.iter().any(|p| holder(&p.key) == *id));
            let document = area.contains(p) && over == Some(egui::Order::Background);
            if let Some(id) = held.filter(|_| document) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        state.clicking = state.pressed.is_some();
    }
    if !state.clicking {
        return;
    }
    state.clicking = down;
    if busy || state.want.is_some() {
        return;
    }
    if state.to_text {
        if id.is_none() {
            app.tab().view.focus = true;
        }
        return;
    }
    let Some(key) = state.pressed.clone() else {
        return;
    };
    // The press takes the keyboard from what is elsewhere. Later it only gets
    // what nobody has: a click may have given it to the text or to a field.
    let on_pane = at.is_some_and(|p| pane_at(&state.panes, ctx, p).is_some());
    let takes = pressed && !clicked && on_pane && !state.is(&key);
    if takes || id.is_none() {
        state.clicked(&key);
    }
}

/// Notes that the control with the keyboard is scrolled to, unless all of it
/// can be seen.
fn hidden_part(state: &mut State, ctx: &Context) {
    let Some((_, id)) = &state.focused else {
        return;
    };
    let hidden = ctx.viewport(|v| {
        let w = v.this_pass.widgets.get(*id);
        w.is_some_and(|w| w.interact_rect.height() + 1.0 < w.rect.height())
    });
    if hidden {
        state.reveal = Some(*id);
    }
}

/// Gives the keyboard to the pane that is to have it, once it is drawn.
fn give(app: &mut App, ctx: &Context) {
    let input = app.agent.input_id;
    // (a list to choose from came with the panel)
    let list = app.palette.open || crate::os_window::modal_open();
    let state = &mut app.panels.dock.focus;
    let Some((key, tries)) = state.want.take() else {
        return;
    };
    let new = state.new;
    if new && (list || state.is(&key)) {
        return;
    }
    ctx.request_repaint();
    let to = state.pane(&key).and_then(|pane| {
        let all = ctx.viewport(|v| controls(&v.this_pass.widgets, pane));
        let has = |id: &Id| all.iter().any(|c| c.id == *id);
        let main = [
            Some(crate::explorer::tree_id()),
            Some(crate::find_ops::focus_id()),
            Some(crate::terminal::focus_id()),
            Some(crate::terminal::shared_focus_id()),
            input,
        ];
        if state.by_click {
            // (the prompt of the agent is clicked to type in it)
            let mut main = main.into_iter().flatten().filter(|id| Some(*id) != input);
            return Some(main.find(has).unwrap_or(holder(&key)));
        }
        // where it was, what the panel is about, or its first control
        let was = state.controls.get(&key).copied().filter(has);
        was.or_else(|| main.into_iter().flatten().find(has))
            .or_else(|| {
                let caption = pane.rect.top() + crate::dock::CAPTION_H;
                let mut own = all
                    .iter()
                    .filter(|c| c.rect.top() >= caption - 1.0 && c.seen.is_positive());
                own.find(|c| c.click).map(|c| c.id)
            })
            // a button of its caption, when nothing else comes
            .or_else(|| {
                let any = all.iter().filter(|_| !new || tries == 0);
                any.into_iter().find(|c| c.click).map(|c| c.id)
            })
    });
    match to {
        Some(id) => ctx.memory_mut(|m| m.request_focus(id)),
        None if tries > 0 => state.want = Some((key, tries - 1)),
        None => {}
    }
}

/// The line around the control that has the keyboard, and what the keys do
/// while a panel is moved.
fn paint(app: &App, ctx: &Context) {
    let state = &app.panels.dock.focus;
    let t = &app.theme;
    if let Some((key, id)) = state.focused.as_ref().filter(|_| state.by_keys) {
        let pane = state.pane(key);
        let seen = ctx.viewport(|v| v.this_pass.widgets.get(*id).map(|w| w.interact_rect));
        if let (Some(pane), Some(r)) = (pane, seen) {
            // (a tree, a list or the terminal shows it by itself)
            let whole = r.height() > 0.5 * pane.rect.height() && r.height() > 60.0;
            if r.is_positive() && !whole {
                ctx.layer_painter(pane.layer)
                    .with_clip_rect(pane.rect)
                    .rect_stroke(r, 2.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
            }
        }
    }
    let Some(moving) = &state.moving else {
        return;
    };
    let top = LayerId::new(egui::Order::Tooltip, Id::unique("panel_keys_hint"));
    let painter = ctx.layer_painter(top);
    if let Some(p) = state.pane(&moving.key) {
        let line = Stroke::new(2.0, roles().focus);
        painter.rect_stroke(p.rect, 0.0, line, StrokeKind::Inside);
    }
    let lines = [
        ("Arrow keys", "Dock the panel on that side"),
        ("Shift+Arrow keys", "Resize"),
        ("Space", "Unpin (Float)"),
        ("Ctrl+Arrow keys", "Move the floating panel"),
        ("Tab", "Side by Side"),
        ("Enter", "Done"),
        ("Esc", "As it was"),
    ];
    let font = FontId::proportional(13.0);
    let lay = |s: &str, c| painter.layout_no_wrap(s.to_string(), font.clone(), c);
    let rows: Vec<_> = lines
        .iter()
        .map(|(k, what)| (lay(&tr(k), t.accent), lay(&tr(what), t.text)))
        .collect();
    let first = rows.iter().map(|r| r.0.size().x).fold(0.0, f32::max);
    let second = rows.iter().map(|r| r.1.size().x).fold(0.0, f32::max);
    let row = rows.iter().map(|r| r.0.size().y).fold(0.0, f32::max) + 4.0;
    let size = vec2(first + 16.0 + second, row * rows.len() as f32) + vec2(24.0, 16.0);
    // beside the panel rather than over it
    let screen = ctx.content_rect().shrink(40.0);
    let places = [
        Align2::CENTER_CENTER,
        Align2::CENTER_BOTTOM,
        Align2::CENTER_TOP,
        Align2::LEFT_CENTER,
        Align2::RIGHT_CENTER,
    ];
    let covered = |r: &Rect| {
        let both = state.pane(&moving.key).map(|p| p.rect.intersect(*r));
        both.filter(|b| b.is_positive()).map_or(0.0, |b| b.area())
    };
    let r = places
        .map(|a| a.align_size_within_rect(size, screen))
        .into_iter()
        .min_by(|a, b| covered(a).total_cmp(&covered(b)))
        .unwrap_or(screen);
    painter.rect_filled(r, 4.0, t.bg);
    painter.rect_stroke(r, 4.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    let mut at = r.min + vec2(12.0, 10.0);
    for (k, what) in rows {
        painter.galley(at, k, t.accent);
        painter.galley(at + vec2(first + 16.0, 0.0), what, t.text);
        at.y += row;
    }
}

/// Whether command `id` can be chosen.
pub fn enabled(app: &App, id: i32) -> bool {
    let state = &app.panels.dock.focus;
    match id {
        CMD_SIDE_BY_SIDE => state
            .target()
            .is_some_and(|p| p.second.is_some() && p.place != Place::Float),
        CMD_NEXT_TAB => state.target().is_some_and(|p| tabs(app, p).len() > 1),
        _ => !state.panes.is_empty(),
    }
}

pub fn checked(app: &App, id: i32) -> bool {
    let Some(pane) = app.panels.dock.focus.target() else {
        return false;
    };
    match id {
        CMD_SIDE_BY_SIDE => pane.second == Some(true),
        _ => side_of(id) == Some(pane.place),
    }
}

fn side_of(id: i32) -> Option<Place> {
    match id {
        CMD_LEFT => Some(Place::Left),
        CMD_RIGHT => Some(Place::Right),
        CMD_TOP => Some(Place::Top),
        CMD_BOTTOM => Some(Place::Bottom),
        CMD_FLOAT => Some(Place::Float),
        _ => None,
    }
}

/// The panels that share the tabs of `pane`.
fn tabs(app: &App, pane: &Pane) -> Vec<Panel> {
    match (app.panels.with_key(&pane.key), pane.second) {
        (Some(_), Some(second)) if pane.place != Place::Float => {
            app.panels.docked_in(pane.place, second)
        }
        _ => Vec::new(),
    }
}

pub fn run(app: &mut App, ctx: &Context, id: i32) {
    match id {
        CMD_NEXT => go(app, ctx, true),
        CMD_PREVIOUS => go(app, ctx, false),
        _ => {}
    }
    let Some(pane) = app.panels.dock.focus.target().cloned() else {
        return;
    };
    match id {
        CMD_NEXT_TAB => {
            let tabs = tabs(app, &pane);
            let Some(at) = tabs.iter().position(|p| p.key() == pane.key) else {
                return;
            };
            let next = tabs[(at + 1) % tabs.len()];
            app.panels.show(next);
            app.panels.dock.focus.ask(&next.key());
        }
        CMD_MOVE => {
            let dock = &mut app.panels.dock;
            dock.focus.moving = Some(Moving {
                key: pane.key.clone(),
                places: dock.value(),
                sizes: dock.sizes_value(),
            });
            dock.focus.ask(&pane.key);
        }
        CMD_SIDE_BY_SIDE => side_by_side(&mut app.panels.dock, &pane),
        CMD_CLOSE => app.panels.dock.focus.close = Some(pane.key),
        _ => {
            if let Some(place) = side_of(id) {
                dock(&mut app.panels.dock, ctx, &pane, place);
            }
        }
    }
    ctx.request_repaint();
}

/// To the next pane from left to right and from top to bottom, the document
/// among them.
fn go(app: &mut App, ctx: &Context, forward: bool) {
    let area = app.views.area;
    let state = &mut app.panels.dock.focus;
    let mut stops: Vec<(Rect, Option<&str>)> = state
        .panes
        .iter()
        .map(|p| (p.rect, Some(p.key.as_str())))
        .collect();
    stops.push((area, None));
    stops.sort_by(|(a, _), (b, _)| {
        let (a, b) = (a.min, b.min);
        a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
    });
    let now = state.focused.as_ref().map(|(k, _)| k.as_str());
    let at = stops.iter().position(|(_, k)| *k == now).unwrap_or(0);
    let step = if forward { 1 } else { stops.len() - 1 };
    match stops[(at + step) % stops.len()].1.map(str::to_string) {
        Some(key) => state.ask(&key),
        None => crate::menu_bar::to_document(app, ctx),
    }
}

/// Docks a pane or unpins it. It keeps the keyboard.
fn dock(docking: &mut Docking, ctx: &Context, pane: &Pane, place: Place) {
    if place == Place::Float {
        docking.float_rect(ctx, &pane.key, 320.0);
    }
    docking.set_place(&pane.key, place);
    docking.focus.ask(&pane.key);
}

fn side_by_side(docking: &mut Docking, pane: &Pane) {
    if let (Some(second), true) = (pane.second, pane.place != Place::Float) {
        docking.set_half(&pane.key, pane.place, !second);
        docking.focus.ask(&pane.key);
    }
}

/// The keys while a panel is moved: all of them are its.
fn move_by_keys(app: &mut App, ctx: &Context) {
    let mut keys = Vec::new();
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            if let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = e
            {
                keys.push((*key, *modifiers));
            }
            !matches!(
                e,
                Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_)
            )
        })
    });
    if keys.is_empty() {
        return;
    }
    ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
    ctx.request_repaint();
    let docking = &mut app.panels.dock;
    for (key, m) in keys {
        let Some(moving) = docking.focus.moving.clone() else {
            return;
        };
        let Some(pane) = docking.focus.pane(&moving.key).cloned() else {
            docking.focus.moving = None;
            return;
        };
        let ctrl = m.ctrl || m.command;
        let arrow = match key {
            Key::ArrowLeft => Some((Place::Left, vec2(-STEP, 0.0))),
            Key::ArrowRight => Some((Place::Right, vec2(STEP, 0.0))),
            Key::ArrowUp => Some((Place::Top, vec2(0.0, -STEP))),
            Key::ArrowDown => Some((Place::Bottom, vec2(0.0, STEP))),
            _ => None,
        };
        match (arrow, key) {
            (Some((_, by)), _) if m.shift => {
                docking.resize(
                    ctx,
                    &pane,
                    app.panels.open.iter().any(|p| p.key() == pane.key),
                    by,
                );
                docking.focus.ask(&pane.key);
            }
            (Some((_, by)), _) if ctrl => {
                if pane.place == Place::Float {
                    let screen = ctx.content_rect();
                    // its caption stays in the window
                    let room = Rect::from_min_max(
                        screen.min,
                        (screen.max - vec2(80.0, crate::dock::CAPTION_H)).max(screen.min),
                    );
                    let min = room.clamp(pane.rect.min + by);
                    docking.set_float(&pane.key, Rect::from_min_size(min, pane.rect.size()));
                }
            }
            (Some((side, _)), _) => dock(docking, ctx, &pane, side),
            (_, Key::Space) => dock(docking, ctx, &pane, Place::Float),
            (_, Key::Tab) => side_by_side(docking, &pane),
            (_, Key::Enter | Key::F6) => {
                docking.focus.moving = None;
                docking.focus.ask(&pane.key);
            }
            (_, Key::Escape) => {
                docking.focus.moving = None;
                docking.go_back(&moving.places, &moving.sizes);
                docking.focus.ask(&pane.key);
            }
            _ => {}
        }
    }
}
