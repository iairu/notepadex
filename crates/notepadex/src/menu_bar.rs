//! When the menu bar is there and how the keyboard gets to it: Preferences >
//! General > Menu > Hide, Auto-hide and Focus on Alt press. Also Keyboard
//! Focus on the same page, which brings the keyboard back to the editor.
//!
//! egui moves within an open menu with the arrow keys. This module moves
//! along the bar, opens its menus and leaves them.

use crate::app::App;
use crate::window_prefs::General;
use egui::{
    Context, Event, FocusDirection, Id, Key, Modifiers, Popup, Rect, Response, Stroke, TextStyle,
    Ui,
};
use std::cell::RefCell;

/// How long the pointer rests at the top before the bar shows.
const SHOW_AFTER: f64 = 0.2;
/// How long the bar stays once the pointer has left it.
const HIDE_AFTER: f64 = 0.4;
/// The top edge of a window whose title bar the system draws.
const EDGE: f32 = 4.0;

/// A menu of the bar, as it was drawn last.
#[derive(Clone, Copy)]
struct Entry {
    button: Id,
    popup: Id,
    letter: Option<char>,
    open: bool,
}

#[derive(Default)]
struct Drawing {
    /// `Some` while the bar is drawn.
    entries: Option<Vec<Entry>>,
    /// The name of the menu that comes next, with its `&`.
    name: Option<String>,
    /// Underline the letters that open the menus.
    letters: bool,
    /// How deep in sub-menus the drawing is.
    depth: usize,
    /// A sub-menu is open.
    sub_menu: bool,
    /// The keyboard is on an entry that opens a sub-menu, so deep.
    on_sub_menu: Option<usize>,
}

thread_local! {
    static DRAWING: RefCell<Drawing> = RefCell::default();
}

/// The name of the menu drawn next, as in the resources ("&File").
pub fn name_next(name: &str) {
    DRAWING.with_borrow_mut(|d| {
        if d.entries.is_some() && d.depth == 0 {
            d.name = Some(name.to_string());
        }
    });
}

/// A menu button that is in no menu was drawn; `open`: with its menu.
pub fn drawn(ui: &Ui, button: &Response, open: bool) {
    let (name, letters) = DRAWING.with_borrow_mut(|d| {
        let name = d.name.take();
        if let Some(entries) = &mut d.entries {
            entries.push(Entry {
                button: button.id,
                popup: Popup::default_response_id(button),
                letter: name.as_deref().and_then(nex_rc::mnemonic),
                open,
            });
        }
        (name, d.letters)
    });
    if let Some(name) = name.filter(|_| letters) {
        underline(ui, button, &name);
    }
}

/// Draws the line under the letter that opens the menu `name`.
fn underline(ui: &Ui, button: &Response, name: &str) {
    let Some(at) = name.replace("&&", "\u{1}\u{1}").find('&') else {
        return;
    };
    let Some(letter) = name[at + 1..].chars().next() else {
        return;
    };
    let font = TextStyle::Button.resolve(ui.style());
    let width = |text: String| {
        let galley = ui
            .painter()
            .layout_no_wrap(text, font.clone(), egui::Color32::WHITE);
        galley.size()
    };
    let before = nex_rc::strip_mnemonic(&name[..at]);
    let from = width(before.clone()).x;
    let whole = width(nex_rc::strip_mnemonic(name));
    let to = width(format!("{before}{letter}")).x;
    let left = button.rect.center().x - whole.x / 2.0;
    ui.painter().hline(
        left + from..=left + to,
        button.rect.center().y + whole.y / 2.0 - 1.0,
        Stroke::new(1.0, ui.visuals().text_color()),
    );
}

/// Draws the entries of a sub-menu.
pub fn in_sub_menu<R>(add: impl FnOnce() -> R) -> R {
    DRAWING.with_borrow_mut(|d| {
        d.depth += 1;
        d.sub_menu = true;
    });
    let out = add();
    DRAWING.with_borrow_mut(|d| d.depth -= 1);
    out
}

/// An entry that opens a sub-menu was drawn.
pub fn sub_menu_button(button: &Response) {
    if button.has_focus() {
        DRAWING.with_borrow_mut(|d| d.on_sub_menu = Some(d.depth));
    }
}

#[derive(Default)]
pub struct State {
    /// A bar that is hidden is shown, by a key.
    peek: bool,
    alt_down: bool,
    /// Alt went down and nothing else happened since.
    alt_alone: bool,
    /// The keyboard is in the bar.
    keys: bool,
    /// The menu whose button gets the keyboard when the bar is drawn.
    want: Option<usize>,
    /// Frames until the keyboard goes from the button into its open menu.
    enter: Option<u8>,
    entries: Vec<Entry>,
    sub_menu: bool,
    on_sub_menu: Option<usize>,
    /// Auto-hide: the pointer shows the bar.
    pointed: bool,
    /// When the pointer came to the top, or left the bar.
    since: Option<f64>,
    /// Where the bar was drawn over the window.
    rect: Option<Rect>,
    /// The window over the text that was clicked last.
    window: Option<egui::LayerId>,
    /// Frames without anything that has the keyboard.
    unfocused: u8,
}

impl State {
    /// Whether this is the button of a menu in the bar.
    #[cfg(test)]
    pub fn has_button(&self, id: Option<Id>) -> bool {
        self.entries.iter().any(|e| Some(e.button) == id)
    }

    fn open(&self) -> Option<usize> {
        self.entries.iter().position(|e| e.open)
    }
}

/// Whether a message box or a modal dialog is open, in a window or not.
fn modal_open(ctx: &Context) -> bool {
    crate::os_window::modal_open() || ctx.memory(|m| m.top_modal_layer().is_some())
}

/// Whether the keyboard is in the menu bar: the shortcuts wait.
pub fn has_keys(app: &App) -> bool {
    app.menu_bar_state.keys
}

/// Leaves the bar; the keyboard goes back to the document.
fn leave(app: &mut App) {
    let s = &mut app.menu_bar_state;
    s.keys = false;
    s.peek = false;
    s.want = None;
    s.enter = None;
    app.tab().view.focus = true;
}

/// Before anything else looks at the keys: those of the menu bar, while the
/// keyboard is in it.
pub fn take_keys(app: &mut App, ctx: &Context) {
    let blocked = app.palette.open || modal_open(ctx);
    let s = &mut app.menu_bar_state;
    if !s.keys {
        return;
    }
    let (front, pressed) = ctx.input(|i| (i.focused, i.pointer.any_pressed()));
    let open = s.open();
    if blocked || pressed || !front {
        // the pointer goes on, or another window
        s.keys = false;
        s.want = None;
        s.enter = None;
        if !front {
            Popup::close_all(ctx);
            leave(app);
        }
        return;
    }
    if s.want.is_some() {
        return; // not drawn yet
    }
    let key = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    if key(Key::Escape) {
        match open {
            Some(at) => {
                Popup::close_all(ctx);
                s.want = Some(at);
                s.enter = None;
            }
            None => leave(app),
        }
        return;
    }
    let focused = ctx.memory(|m| m.focused());
    let button = s.entries.iter().position(|e| Some(e.button) == focused);
    let Some(at) = button.or(open) else {
        // something else took the keyboard
        s.keys = false;
        s.peek = false;
        return;
    };
    let stay = || ctx.memory_mut(|m| m.move_focus(FocusDirection::None));

    // egui leaves the button of a menu that was just opened only by a key
    if let Some(n) = s.enter {
        if button.is_none() {
            s.enter = None;
        } else if n > 0 {
            s.enter = Some(n - 1);
            ctx.request_repaint();
        } else {
            s.enter = None;
            ctx.memory_mut(|m| m.move_focus(FocusDirection::Down));
        }
    }

    let n = s.entries.len();
    let left = button.is_some() || !s.sub_menu || s.on_sub_menu == Some(0);
    let right = button.is_some() || s.on_sub_menu.is_none();
    let to = if left && key(Key::ArrowLeft) {
        Some((at + n - 1) % n)
    } else if right && key(Key::ArrowRight) {
        Some((at + 1) % n)
    } else {
        None
    };
    if let Some(to) = to {
        stay();
        s.want = Some(to);
        if open.is_some() {
            Popup::open_id(ctx, s.entries[to].popup);
            s.enter = Some(2);
        }
        return;
    }
    let mut chosen = None;
    if button.is_some() {
        let down = key(Key::ArrowDown);
        let any = key(Key::ArrowUp) || key(Key::Enter) || key(Key::Space) || down;
        if any {
            stay();
            chosen = Some(at);
        }
    }
    // the letters open menus and are typed nowhere
    let typed = ctx.input_mut(|i| {
        let mut typed = None;
        i.events.retain(|e| match e {
            Event::Text(t) => {
                typed = t.chars().next().or(typed);
                false
            }
            _ => true,
        });
        typed
    });
    if let Some(c) = typed.filter(|_| open.is_none()) {
        let c = c.to_lowercase().next();
        chosen = s.entries.iter().position(|e| e.letter == c).or(chosen);
    }
    if let Some(at) = chosen {
        if open != Some(at) {
            Popup::open_id(ctx, s.entries[at].popup);
        }
        s.want = Some(at);
        s.enter = Some(2);
    }
}

/// Alt pressed and released alone, and F10.
fn toggle(app: &mut App, ctx: &Context, general: &General) {
    let hidden = general.menu_hidden();
    // Alt itself is a key as well
    let is_alt = |k: &Key| matches!(k, Key::AltLeft | Key::AltRight);
    let s = &mut app.menu_bar_state;
    let (alt, at_once, other, f10, escape) = ctx.input(|i| {
        // a key held down counts even when a shortcut took its event
        // (Alt+Left is Go Back, not Alt and then Left)
        let other = i.keys_down.iter().any(|k| !is_alt(k))
            || !i.focused
            || i.modifiers.ctrl
            || i.modifiers.shift
            || i.events.iter().any(|e| {
                matches!(e, Event::Key { key, pressed: true, .. } if !is_alt(key))
                    || matches!(
                        e,
                        Event::Text(_)
                        | Event::PointerButton { pressed: true, .. }
                        | Event::MouseWheel { .. }
                        // Alt+Tab: Alt is let go in another window
                        | Event::WindowFocused(false)
                    )
                    // AltGr is Ctrl and Alt
                    || matches!(e, Event::ModifiersChanged(m) if m.ctrl || m.shift)
            });
        // a frame that took long has both the press and the release
        let is = |e: &Event, down: bool| {
            matches!(e, Event::Key { key, pressed, repeat: false, .. }
                if is_alt(key) && *pressed == down)
        };
        let went_down = i.events.iter().position(|e| is(e, true));
        let at_once = went_down.is_some_and(|at| i.events[at..].iter().any(|e| is(e, false)));
        (
            i.modifiers.alt,
            at_once,
            other,
            i.key_pressed(Key::F10),
            i.key_pressed(Key::Escape),
        )
    });
    let mut tapped = false;
    if alt {
        // (only the frame Alt goes down in starts it)
        let first = !std::mem::replace(&mut s.alt_down, true);
        s.alt_alone = !other && (first || s.alt_alone);
    } else {
        s.alt_down = false;
        tapped = (std::mem::take(&mut s.alt_alone) || at_once) && !other;
    }
    if tapped && s.keys {
        Popup::close_all(ctx);
        leave(app);
    } else if tapped && general.alt_focuses_menu {
        s.keys = true;
        s.peek = hidden;
        s.want = Some(0);
        s.enter = None;
    } else if hidden && (tapped || f10) {
        s.peek = !s.peek;
    } else if escape && !s.keys {
        s.peek = false;
    }
}

/// Whether the bar that hides itself shows now. `top` is the title bar, or
/// the top edge of the window with a height of 0.
fn revealed(app: &mut App, ctx: &Context, top: Rect, blocked: bool) -> bool {
    let touch = app.touch;
    let s = &mut app.menu_bar_state;
    let strip = if top.height() > 0.0 {
        // the window's own buttons are no way to the menus
        crate::chrome::without_buttons(top, ctx.zoom_factor())
    } else {
        top.with_max_y(top.top() + EDGE)
    };
    let (now, at, down, pressed) = ctx.input(|i| {
        let p = &i.pointer;
        (i.time, p.latest_pos(), p.any_down(), p.any_pressed())
    });
    let open = s.open().is_some();
    let over = at.is_some_and(|p| s.rect.is_some_and(|r| r.expand(EDGE).contains(p)));
    let at_top = at.is_some_and(|p| strip.contains(p));
    if pressed && !over && !open {
        // a finger rests nowhere: it taps the title bar
        s.peek = touch && at_top && !s.peek;
    }
    // what the pointer does now that is not what is shown, for a while
    let near = !blocked
        && if s.pointed {
            at_top || over || open
        } else {
            at_top && !down
        };
    if near == s.pointed {
        s.since = None;
    } else {
        let since = *s.since.get_or_insert(now);
        let wait = if near { SHOW_AFTER } else { HIDE_AFTER };
        let left = wait - (now - since);
        if left <= 0.0 {
            s.pointed = near;
            s.since = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
    }
    s.pointed || s.peek || s.keys || open
}

/// Draws the menu bar where it belongs now. `top`: the title bar.
pub fn show(app: &mut App, ui: &mut Ui, top: Rect, panel: egui::Frame, commands: &mut Vec<i32>) {
    let general = General::read(app.dialogs.preference_page(crate::window_prefs::GENERAL));
    let ctx = ui.ctx().clone();
    let blocked = app.palette.open || modal_open(&ctx);
    if blocked {
        app.menu_bar_state.alt_alone = false;
    } else {
        toggle(app, &ctx, &general);
    }
    if !general.menu_hidden() {
        app.menu_bar_state.peek = false;
    }
    let shown = if general.auto_hide_menu {
        revealed(app, &ctx, top, blocked)
    } else {
        !general.hide_menu || app.menu_bar_state.peek
    };
    if !general.auto_hide_menu || !shown {
        app.menu_bar_state.rect = None;
    }
    if !shown {
        app.menu_bar_state.entries.clear();
        return;
    }
    let frame = panel.inner_margin(egui::Margin::symmetric(2, 1));
    let right = !general.hide_right_shortcuts;
    let picked = if general.auto_hide_menu {
        // over the window: the text stays where it is
        let line = app.theme.line;
        let shown = egui::Area::new(Id::unique("menu_bar_over"))
            .order(egui::Order::Foreground)
            .fixed_pos(top.left_bottom())
            .constrain(false)
            .show(&ctx, |ui| {
                ui.set_width(top.width());
                let picked = frame.show(ui, |ui| draw(app, ui, right)).inner;
                let rect = ui.min_rect();
                let y = rect.bottom() - 0.5;
                ui.painter()
                    .hline(rect.x_range(), y, Stroke::new(1.0, line));
                picked
            });
        app.menu_bar_state.rect = Some(shown.response.rect);
        shown.inner
    } else {
        egui::Panel::top("menu_bar")
            .frame(frame)
            .show(ui, |ui| draw(app, ui, right))
            .inner
    };
    if picked.is_some() {
        let s = &mut app.menu_bar_state;
        s.peek = false;
        s.pointed = false;
        s.since = None;
        if std::mem::take(&mut s.keys) {
            // the command finds the keyboard in the document, and may give
            // it to what it opens; the key that chose it is not typed there
            Popup::close_all(&ctx);
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)))
            });
            let editor = Id::unique(("editor", app.tab().id));
            ctx.memory_mut(|m| m.request_focus(editor));
        }
    }
    commands.extend(picked);
}

fn draw(app: &mut App, ui: &mut Ui, right_shortcuts: bool) -> Option<i32> {
    let before = DRAWING.replace(Drawing {
        entries: Some(Vec::new()),
        letters: app.menu_bar_state.keys,
        ..Default::default()
    });
    let picked = app.menu_bar(ui, right_shortcuts);
    let drawing = DRAWING.replace(before);
    let s = &mut app.menu_bar_state;
    s.entries = drawing.entries.unwrap_or_default();
    s.sub_menu = drawing.sub_menu;
    s.on_sub_menu = drawing.on_sub_menu;
    if let Some(e) = s.want.take().and_then(|at| s.entries.get(at)) {
        ui.memory_mut(|m| m.request_focus(e.button));
        ui.ctx().request_repaint();
    }
    picked
}

/// General > Keyboard Focus. A click on a panel, a button or nothing at all
/// takes the keyboard from the text and gives it to nothing; what is typed
/// then would be lost.
///
/// Just before the text is drawn, which takes the keyboard in the same frame:
/// a frame later it would take it from a dialog that opened meanwhile.
pub fn refocus(app: &mut App, ctx: &Context) {
    let on = app
        .dialogs
        .preference_page(crate::window_prefs::GENERAL)
        .checked(crate::window_prefs::REFOCUS);
    // a window drawn over the text keeps the keyboard until a click elsewhere
    if let Some(p) = ctx.input(|i| {
        let press = i.pointer.any_pressed();
        i.pointer.interact_pos().filter(|_| press)
    }) {
        let layer = ctx.layer_id_at(p);
        app.menu_bar_state.window = layer.filter(|l| l.order == egui::Order::Middle);
    }
    let on_window = app
        .menu_bar_state
        .window
        .is_some_and(|l| ctx.memory(|m| m.areas().is_visible(&l)));
    let free = on
        && ctx.memory(|m| m.focused().is_none())
        && ctx.input(|i| i.focused && !i.pointer.any_down())
        && !app.menu_bar_state.keys
        && !app.palette.open
        && !Popup::is_any_open(ctx)
        && !modal_open(ctx)
        && !crate::os_window::any_embedded(ctx)
        && !on_window
        && shows_text(app)
        // text selected elsewhere is copied from there
        && !ctx
            .plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection();
    let s = &mut app.menu_bar_state;
    if !free {
        s.unfocused = 0;
        return;
    }
    // a field that opens takes the keyboard a frame later
    s.unfocused += 1;
    if s.unfocused >= 3 {
        s.unfocused = 0;
        app.tab().view.focus = true;
    }
    ctx.request_repaint();
}

/// Whether the active document is shown as text or bytes. The other views
/// (pictures, boards, diagrams, tables) have their keys while nothing else
/// has the keyboard.
pub fn shows_text(app: &App) -> bool {
    if app.tabs.is_empty() {
        return false;
    }
    let tab = app.active.min(app.tabs.len() - 1);
    let doc = crate::views::document_index(app, tab);
    !(app.compares.contains_key(&app.tabs[tab].id)
        || crate::folder_compare::shows(app, tab)
        || crate::help::shows(app, tab)
        || crate::log_viewer::shows(app, doc)
        || crate::huge_view::shows(app, doc)
        || crate::image_view::shows(app, doc)
        || crate::canvas::shows(app, doc)
        || crate::umlet::shows(app, doc)
        || crate::diagram::shows(app, doc)
        || crate::kanban::shows(app, doc)
        || crate::pdf_view::shows(app, doc)
        || crate::csv_view::shows(app, tab))
}
