//! When the menu bar is there and how the keyboard gets to it: Preferences >
//! General > Menu > Hide, Auto-hide and Focus on Alt press. Also Keyboard
//! Focus on the same page, which brings the keyboard back to the editor.
//!
//! egui moves within an open menu with the arrow keys. This module moves
//! along the bar, opens its menus and leaves them, and has the letters: each
//! entry of an open menu has one, underlined, that chooses it
//! ([`crate::menu_letters`]).

use crate::app::App;
use crate::menu_letters::{self as letters, Menu, Press};
use crate::window_prefs::General;
use egui::containers::menu::MenuState;
use egui::{
    Context, Event, FocusDirection, Id, Key, LayerId, Modifiers, Popup, Rect, Response, Stroke,
    TextStyle, Ui,
};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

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
    /// The menus of the bar whose own names have no `&`, and their names
    /// with one.
    names: HashMap<String, String>,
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
    /// The open menus: how deep, where they are drawn, and the entry that
    /// opened them.
    menus: Vec<(usize, LayerId, Option<Id>)>,
    /// The entries that open sub-menus.
    sub_menus: Vec<Id>,
    /// Which character of an entry's text is the letter that chooses it, for
    /// those that have one of their own.
    marks: HashMap<String, usize>,
}

thread_local! {
    static DRAWING: RefCell<Drawing> = RefCell::default();
}

/// The name of the menu drawn next, as in the resources ("&File").
pub fn name_next(name: &str) {
    DRAWING.with_borrow_mut(|d| {
        if d.entries.is_some() && d.depth == 0 {
            d.name = Some(d.names.get(name).map_or(name, String::as_str).to_string());
        }
    });
}

/// One of NotepadEX's own menus in the bar ([`OWN_MENUS`]) is drawn next: the
/// text of its button.
pub fn own_name(title: &str) -> String {
    let name = crate::native_lang::ui(title);
    name_next(&name);
    let marked = DRAWING.with_borrow(|d| d.names.get(name.as_ref()).cloned());
    marked.map_or_else(|| name.to_string(), |m| nex_rc::strip_mnemonic(&m))
}

/// The menus beyond Notepad++, which its resources do not have.
const OWN_MENUS: [&str; 2] = [crate::extensions::MENU_TITLE, crate::agent::MENU_TITLE];

/// The names of the menus in the bar in the language in use, and the same
/// with an `&` for those that had none: NotepadEX's own, and those that a
/// translation of Notepad++ leaves without (Ukrainian).
fn names() -> Vec<(String, String)> {
    let menu = crate::resources::menu("IDR_M30_MENU");
    let mut names: Vec<String> = Vec::new();
    for item in &menu.items {
        if let nex_rc::MenuItem::Popup { text, .. } = item {
            let name = crate::native_lang::popup(text).into_owned();
            // (the template has the Language menu twice)
            // and "▼", the open documents, has no name
            if !names.contains(&name) && text != "▼" {
                names.push(name);
            }
        }
    }
    let theirs = names.len();
    names.extend(OWN_MENUS.map(|t| crate::native_lang::ui(t).into_owned()));
    let mut marked = letters::mark_all(&names);
    // where a letter is added behind the name, "ファイル(&F)", so is ours
    if names[..theirs].iter().any(|n| n.contains("(&")) {
        for (i, title) in OWN_MENUS.iter().enumerate().map(|(i, t)| (theirs + i, t)) {
            if names[i].is_ascii() || names[i].starts_with(|c: char| c.is_ascii_alphabetic()) {
                continue;
            }
            let used: Vec<char> = marked.iter().filter_map(|n| nex_rc::mnemonic(n)).collect();
            let mut free = title
                .chars()
                .filter(|c| c.is_ascii_alphabetic() && !used.contains(&c.to_ascii_lowercase()));
            if let Some(c) = free.next() {
                let c = c.to_ascii_uppercase();
                marked[i] = format!("{}(&{c})", names[i].replace('&', "&&"));
            }
        }
    }
    names.into_iter().zip(marked).collect()
}

/// An entry with the text `text` ("Save &As...") is drawn next.
pub fn entry(text: &str) {
    DRAWING.with_borrow_mut(|d| {
        if d.entries.is_none() || d.menus.is_empty() {
            return;
        }
        if let Some((label, at)) = letters::mark(text) {
            d.marks.insert(label, at);
        }
    });
}

/// The entries of a menu that opened from a button in no menu are drawn next.
pub fn in_menu(layer: LayerId) {
    DRAWING.with_borrow_mut(|d| {
        if d.entries.is_some() && d.depth == 0 {
            d.menus.push((0, layer, None));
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

/// Draws the entries of the sub-menu that `button` opened.
pub fn in_sub_menu<R>(layer: LayerId, button: Id, add: impl FnOnce() -> R) -> R {
    DRAWING.with_borrow_mut(|d| {
        d.depth += 1;
        d.sub_menu = true;
        d.menus.push((d.depth, layer, Some(button)));
    });
    let out = add();
    DRAWING.with_borrow_mut(|d| d.depth -= 1);
    out
}

/// An entry that opens a sub-menu was drawn.
pub fn sub_menu_button(button: &Response) {
    DRAWING.with_borrow_mut(|d| {
        if d.entries.is_some() {
            d.sub_menus.push(button.id);
        }
        if button.has_focus() {
            d.on_sub_menu = Some(d.depth);
        }
    });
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
    /// The open menus, the deepest one last.
    menus: Vec<Menu>,
    /// What had the keyboard when the bar was drawn last.
    focused: Option<Id>,
    /// The letters of the bar, also while it is hidden.
    known: Vec<char>,
    /// Letters typed that wait for the menu they are meant for.
    typed: VecDeque<Press>,
    /// The entry whose sub-menu gets the keyboard, and frames to wait for it.
    entering: Option<(Id, u8)>,
    /// The widget of a panel that had the keyboard before the bar.
    back: Option<Id>,
}

impl State {
    /// Whether this is the button of a menu in the bar.
    #[cfg(test)]
    pub fn has_button(&self, id: Option<Id>) -> bool {
        self.entries.iter().any(|e| Some(e.button) == id)
    }

    /// The letters and the texts of the entries of the open menus.
    #[cfg(test)]
    pub fn letters(&self) -> Vec<Vec<(String, Option<char>)>> {
        let of = |m: &Menu| {
            let entry = |e: &letters::Entry| (e.label.clone(), e.letter);
            m.entries.iter().map(entry).collect()
        };
        self.menus.iter().map(of).collect()
    }

    /// Whether a menu of the bar can be seen, which takes what is typed.
    #[cfg(test)]
    pub fn shows_menu(&self, ctx: &Context) -> bool {
        let seen = |m: &Menu| ctx.memory(|mem| mem.areas().visible_last_frame(&m.layer));
        self.open().is_some() && self.menus.iter().any(seen)
    }

    /// The letters of the menus in the bar.
    #[cfg(test)]
    pub fn bar_letters(&self) -> Vec<Option<char>> {
        self.entries.iter().map(|e| e.letter).collect()
    }

    /// The keyboard is not in the bar any more.
    fn stop(&mut self) {
        self.keys = false;
        self.want = None;
        self.enter = None;
        self.entering = None;
        self.typed.clear();
    }

    /// The keyboard goes into the bar.
    fn start(&mut self, ctx: &Context) {
        self.stop();
        self.keys = true;
        self.back = crate::panel_keys::in_panel(ctx);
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

/// The keyboard goes from what has it to the document.
pub fn to_document(app: &mut App, ctx: &Context) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    app.tab().view.focus = true;
}

/// Leaves the bar; the keyboard goes back to the panel or the document.
fn leave(app: &mut App, ctx: &Context) {
    let s = &mut app.menu_bar_state;
    s.stop();
    s.peek = false;
    let back = s.back.take();
    match back.filter(|id| ctx.viewport(|v| v.prev_pass.widgets.contains(*id))) {
        Some(id) => ctx.memory_mut(|m| m.request_focus(id)),
        None => to_document(app, ctx),
    }
}

/// Before anything else looks at the keys: those of the menu bar, while the
/// keyboard is in it.
pub fn take_keys(app: &mut App, ctx: &Context) {
    let blocked = app.palette.open || modal_open(ctx);
    let s = &mut app.menu_bar_state;
    if !s.keys {
        // a menu opened with the mouse takes the keys as well
        if blocked || s.open().is_none() || !menu_key(ctx) {
            return;
        }
        s.start(ctx);
    }
    let (front, pressed) = ctx.input(|i| (i.focused, i.pointer.any_pressed()));
    let open = s.open();
    if blocked || pressed || !front {
        // the pointer goes on, or another window
        s.stop();
        if !front {
            Popup::close_all(ctx);
            leave(app, ctx);
        }
        return;
    }
    let typed = take_letters(ctx);
    s.typed.extend(typed);
    if s.want.is_some() {
        return; // not drawn yet
    }
    let key = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    if key(Key::Escape) {
        s.typed.clear();
        s.entering = None;
        // a sub-menu: back to the entry it opened from
        let was = s.focused;
        let deep = s.menus.iter().rposition(|m| m.has(was)).unwrap_or(0);
        if let (Some(menu), Some(button)) = (
            deep.checked_sub(1).map(|i| &s.menus[i]),
            s.menus.get(deep).and_then(|m| m.button),
        ) {
            MenuState::from_id(ctx, menu.layer.id, |m| m.open_item = None);
            ctx.memory_mut(|m| m.request_focus(button));
            return;
        }
        match open {
            Some(at) => {
                Popup::close_all(ctx);
                s.want = Some(at);
                s.enter = None;
            }
            None => leave(app, ctx),
        }
        return;
    }
    let focused = ctx.memory(|m| m.focused());
    let button = s.entries.iter().position(|e| Some(e.button) == focused);
    let Some(at) = button.or(open) else {
        // something else took the keyboard
        s.stop();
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
    if open.is_some() {
        // the first and the last entry; from the text, which has the keyboard
        // still, also the arrow keys
        let ends = [Key::Home, Key::End].map(key);
        let outside = button.is_none() && !s.menus.iter().any(|m| m.has(focused));
        let arrows = [Key::ArrowDown, Key::ArrowUp].map(|k| outside && key(k));
        let menu = s.menus.iter().rfind(|m| m.has(focused)).or(s.menus.last());
        let entries = menu.map(|m| m.entries.as_slice()).unwrap_or_default();
        let to = if ends[0] || arrows[0] {
            entries.first()
        } else if ends[1] || arrows[1] {
            entries.last()
        } else {
            None
        };
        if let Some(e) = to {
            stay();
            s.enter = None;
            ctx.memory_mut(|m| m.request_focus(e.id));
        }
        choose(s, ctx, focused);
    } else if let Some(c) = s.typed.pop_front() {
        let at = s.entries.iter().position(|e| e.letter == Some(c.letter));
        chosen = at.or(chosen);
        if at.is_none() {
            s.typed.clear();
        }
    }
    if let Some(at) = chosen {
        if open != Some(at) {
            Popup::open_id(ctx, s.entries[at].popup);
        }
        s.want = Some(at);
        s.enter = Some(2);
    }
}

/// Whether a key for an open menu was pressed: a letter, or one that moves in
/// it.
fn menu_key(ctx: &Context) -> bool {
    use Key::*;
    ctx.input(|i| {
        i.events.iter().any(|e| match e {
            Event::Text(_) => true,
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let moves = [ArrowDown, ArrowUp, ArrowLeft, ArrowRight, Home, End];
                modifiers.is_none() && moves.contains(key)
            }
            _ => false,
        })
    })
}

/// Takes the letters that were typed out of the events: they choose entries
/// and are typed nowhere. With Alt held down they are no text.
fn take_letters(ctx: &Context) -> Vec<Press> {
    ctx.input_mut(|i| {
        let shift = i.modifiers.shift;
        let text = i.events.iter().any(|e| matches!(e, Event::Text(_)));
        let mut typed = Vec::new();
        i.events.retain(|e| match e {
            Event::Text(t) => {
                // (a space is a key of its own, which chooses)
                let c = t.chars().next().filter(|c| !c.is_whitespace());
                typed.extend(c.map(|c| Press::new(c, shift)));
                false
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if !text && modifiers.alt && !modifiers.ctrl && !modifiers.command => {
                let c = letters::of_key(*key);
                typed.extend(c.map(|c| Press::new(c, false)));
                c.is_none()
            }
            _ => true,
        });
        typed
    })
}

/// The next letter that was typed chooses an entry of the menu that has the
/// keyboard: the entry runs, or its sub-menu opens.
fn choose(s: &mut State, ctx: &Context, focused: Option<Id>) {
    if s.typed.is_empty() {
        return;
    }
    if let Some((button, left)) = &mut s.entering {
        // its sub-menu does not have the keyboard yet
        if focused == Some(*button) && *left > 0 {
            *left -= 1;
            ctx.request_repaint();
            return;
        }
        s.entering = None;
    }
    let menu = s.menus.iter().rfind(|m| m.has(focused));
    let Some(menu) = menu.or(s.menus.last()).filter(|m| m.is_ready()) else {
        ctx.request_repaint();
        return; // not drawn yet
    };
    let Some(press) = s.typed.pop_front() else {
        return;
    };
    let Some((entry, run)) = letters::find(&menu.entries, focused, press) else {
        s.typed.clear();
        return;
    };
    s.enter = None;
    ctx.memory_mut(|m| {
        m.move_focus(FocusDirection::None);
        m.request_focus(entry.id);
    });
    if run {
        s.entering = entry.sub_menu.then_some((entry.id, 6));
        ctx.input_mut(|i| {
            i.events.push(Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            })
        });
    }
    ctx.request_repaint();
}

/// Alt with the letter of a menu opens it, unless a shortcut or what has the
/// keyboard took the key.
fn alt_letter(app: &mut App, ctx: &Context, hidden: bool) {
    // (Option types characters)
    if crate::shortcuts::mac::on() || app.menu_bar_state.keys || crate::terminal::has_focus(ctx) {
        return;
    }
    let pressed = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if modifiers.alt && !modifiers.ctrl && !modifiers.command && !modifiers.shift => {
                letters::of_key(*key)
            }
            _ => None,
        })
    });
    let Some(letter) = pressed else {
        return;
    };
    let s = &mut app.menu_bar_state;
    if s.known.is_empty() {
        // hidden since the start
        let names = names();
        s.known
            .extend(names.iter().filter_map(|(_, n)| nex_rc::mnemonic(n)));
    }
    if !s.known.contains(&letter) {
        return;
    }
    s.start(ctx);
    s.peek = hidden;
    s.want = Some(0);
    s.typed.push_back(Press::new(letter, false));
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            !matches!(e, Event::Text(_))
                && !matches!(e, Event::Key { key, .. } if letters::of_key(*key) == Some(letter))
        })
    });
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
            i.key_pressed(Key::F10) && i.modifiers.is_none(),
            i.key_pressed(Key::Escape),
        )
    });
    // (the shell's, in the terminal)
    let f10 = f10 && !crate::terminal::has_focus(ctx);
    let mut tapped = false;
    if alt {
        // (only the frame Alt goes down in starts it)
        let first = !std::mem::replace(&mut s.alt_down, true);
        s.alt_alone = !other && (first || s.alt_alone);
    } else {
        s.alt_down = false;
        tapped = (std::mem::take(&mut s.alt_alone) || at_once) && !other;
    }
    if (tapped || f10) && s.keys {
        Popup::close_all(ctx);
        leave(app, ctx);
    } else if tapped && general.alt_focuses_menu || f10 && !(hidden && s.peek) {
        s.start(ctx);
        s.peek = hidden;
        s.want = Some(0);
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
        alt_letter(app, &ctx, general.menu_hidden());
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
        app.menu_bar_state.menus.clear();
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
        if s.keys {
            s.stop();
            s.back = None;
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

/// The window has no bars now (Distraction Free Mode). The menu that this was
/// chosen from is not open any more, or it would take what is typed.
pub fn gone(app: &mut App) {
    let s = &mut app.menu_bar_state;
    s.stop();
    s.back = None;
    s.peek = false;
    s.entries.clear();
    s.menus.clear();
}

fn draw(app: &mut App, ui: &mut Ui, right_shortcuts: bool) -> Option<i32> {
    let before = DRAWING.replace(Drawing {
        entries: Some(Vec::new()),
        names: names().into_iter().collect(),
        letters: app.menu_bar_state.keys,
        ..Default::default()
    });
    let picked = app.menu_bar(ui, right_shortcuts);
    let drawing = DRAWING.replace(before);
    let s = &mut app.menu_bar_state;
    s.entries = drawing.entries.unwrap_or_default();
    s.known.clear();
    s.known.extend(s.entries.iter().filter_map(|e| e.letter));
    let mut menus = drawing.menus;
    menus.sort_by_key(|(depth, ..)| *depth);
    s.menus.clear();
    for (_, layer, button) in menus {
        let menu = Menu::drawn(ui.ctx(), layer, button, &drawing.marks, &drawing.sub_menus);
        if s.keys {
            menu.underline(ui.ctx());
        }
        s.menus.push(menu);
    }
    s.focused = ui.memory(|m| m.focused());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_lang;

    /// Each menu has a letter in every language, and ours one that no other
    /// menu has.
    #[test]
    fn every_menu_has_a_letter() {
        let mut wrong = Vec::new();
        for (_, file) in native_lang::languages() {
            native_lang::set(Some(file));
            let all = names();
            let letter = |n: &(String, String)| nex_rc::mnemonic(&n.1);
            let letters: Vec<_> = all.iter().map(letter).collect();
            let ours = all.len() - OWN_MENUS.len();
            for (i, (name, marked)) in all.iter().enumerate() {
                let same = letters.iter().filter(|l| **l == letters[i]).count();
                if letters[i].is_none() || i >= ours && same > 1 {
                    wrong.push(format!("{file}: {name} ({marked})"));
                }
            }
            println!("{file}: {} {}", all[ours].1, all[ours + 1].1);
            let is = |a: &str, b: &str| (all[ours].1.as_str(), all[ours + 1].1.as_str()) == (a, b);
            let right = match file {
                native_lang::ENGLISH => is("&Zed Extensions", "&Agents"),
                "japanese.xml" => is("&Zed 拡張機能", "エージェント(&A)"),
                _ => true,
            };
            if !right {
                wrong.push(format!("{file}: {:?}", &all[ours..]));
            }
        }
        native_lang::set(None);
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
