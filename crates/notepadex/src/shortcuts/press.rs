//! The field of the Shortcut dialogs that takes a shortcut as it is pressed:
//! all its keys together. The boxes and the list under it show the same
//! shortcut, and are there for keys that cannot be pressed in a dialog (Tab,
//! Enter and Esc alone) or that the system keeps for itself.

use super::{chosen_key, key_name, modifiers, show_key, KEYS};
use crate::dialog::{accent, font, DialogEvents, DialogState, RADIUS};
use crate::resources;
use egui::{
    pos2, vec2, Align2, Event, FontId, Key, KeyboardShortcut, Modifiers, Rect, Sense, Stroke,
    StrokeKind, Ui,
};

/// The field, and the class of its control.
pub const FIELD: &str = "IDC_KEY_PRESS";
pub const CLASS: &str = "notepadexkeyfield";
/// Set while the shortcut shown was pressed or cleared and not used yet.
pub const PRESSED: &str = "#pressed";
/// The key pressed last is none that a shortcut can have.
const UNUSABLE: &str = "#unusable";

/// The height of the field's row, in dialog units.
const ROW: i32 = 24;

/// Puts the field over the boxes and the list of keys of a Shortcut dialog.
pub fn add_field(d: &mut nex_rc::Dialog) {
    let Some(top) = d.control("IDC_CTRL_CHECK").map(|c| c.y) else {
        return;
    };
    let (label, field) = match (d.control("IDC_NAME_STATIC"), d.control("IDC_NAME_EDIT")) {
        (Some(l), Some(e)) => ((l.x, l.w), (e.x, e.w)),
        _ => return,
    };
    for c in &mut d.controls {
        if c.y >= top {
            c.y += ROW;
        } else if c.id_name == "IDC_LIST_KEYS" {
            c.h += ROW;
        }
    }
    // the note at the bottom names the other command: up to two lines
    d.h += ROW + 8;
    let control = |kind, class: &str, id: &str, text: &str, (x, w), y, h| nex_rc::Control {
        kind,
        class: class.into(),
        text: text.into(),
        id_name: id.into(),
        id: 0,
        x,
        y,
        w,
        h,
        styles: vec!["SS_RIGHT".into()],
        not_styles: Vec::new(),
        ex_styles: Vec::new(),
    };
    let at = d
        .controls
        .iter()
        .position(|c| c.id_name == "IDC_CTRL_CHECK");
    let at = at.unwrap_or(d.controls.len());
    let text = nex_rc::ControlKind::Text;
    let own = nex_rc::ControlKind::Custom;
    d.controls.splice(
        at..at,
        [
            control(
                text,
                "",
                "IDC_KEY_PRESS_STATIC",
                "Shortcut:",
                label,
                top + 3,
                8,
            ),
            control(own, CLASS, FIELD, "", field, top - 1, 17),
        ],
    );
}

/// The Shortcut dialog of a new macro or Run command.
pub fn save_template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut d = resources::dialog(super::EDIT_KEY).clone();
        add_field(&mut d);
        d
    })
}

/// The dialog of a Scintilla command.
pub fn scintilla_template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut d = resources::dialog(super::EDIT_SCINT).clone();
        add_field(&mut d);
        d
    })
}

// ----- keys -------------------------------------------------------------------

/// The key a shortcut has for a press: that of the character, else, for the
/// characters Shift makes (`?`, `{`), the one of the key's place.
pub fn known(key: Key, physical: Option<Key>) -> Option<Key> {
    let has = |k: &Key| KEYS.iter().any(|(_, x, _)| x == k);
    // Shift+= is `+`, which is the numeric pad's
    if key == Key::Plus && physical == Some(Key::Equals) {
        return physical;
    }
    Some(key).filter(has).or(physical.filter(has))
}

/// Whether the press `e` is `s` by the place of its key only: Ctrl+Shift+1
/// comes as Ctrl+Shift+`!`.
pub fn is_shifted(e: &Event, s: &KeyboardShortcut) -> bool {
    let Event::Key {
        key,
        physical_key,
        pressed: true,
        modifiers: m,
        ..
    } = e
    else {
        return false;
    };
    m.shift
        && s.modifiers.shift
        && m.alt == s.modifiers.alt
        && super::mac::held(*m, s, false)
        && *key != s.logical_key
        && known(*key, *physical_key) == Some(s.logical_key)
}

/// Whether `s` is what typing a character is: it could not be typed any more.
pub fn types_text(s: &KeyboardShortcut) -> bool {
    let m = s.modifiers;
    let moves = matches!(
        s.logical_key,
        Key::Backspace
            | Key::Tab
            | Key::Enter
            | Key::Escape
            | Key::PageUp
            | Key::PageDown
            | Key::End
            | Key::Home
            | Key::ArrowLeft
            | Key::ArrowUp
            | Key::ArrowRight
            | Key::ArrowDown
            | Key::Insert
            | Key::Delete
    );
    let name = key_name(s.logical_key);
    let function = name.len() > 1 && name.starts_with('F');
    !(m.ctrl || m.command || m.alt || moves || function)
}

/// What the field remembers from one frame to the next.
#[derive(Clone, Copy, Default)]
struct Memory {
    /// Copy came with these held: Ctrl+C, or Ctrl+Insert on Windows. Which
    /// one is known when the key is let go.
    copied: Option<Modifiers>,
    /// The press of V or Insert was seen: nothing comes of it when the
    /// clipboard is empty.
    seen: bool,
    /// The keys still held are those of the shortcut shown.
    done: bool,
}

#[derive(Default, Debug, PartialEq)]
struct Taken {
    /// The shortcut pressed; `Err`: a key that none can have.
    key: Option<Result<KeyboardShortcut, ()>>,
    /// Enter alone: OK.
    accept: bool,
}

/// Takes the keys out of `events`. Tab and Shift+Tab go on to the next
/// control and Esc closes the dialog, as in every other field.
fn take(events: &mut Vec<Event>, held: Modifiers, memory: &mut Memory) -> Taken {
    let mut out = Taken::default();
    let shortcut = |m: Modifiers, k| {
        Some(Ok(KeyboardShortcut::new(
            modifiers(m.ctrl || m.command, m.alt, m.shift),
            k,
        )))
    };
    let ctrl = held.ctrl || held.command;
    events.retain(|e| {
        match e {
            Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat,
                modifiers: m,
            } => {
                let alone = !(m.ctrl || m.command || m.alt);
                if *key == Key::Escape || *key == Key::Tab && alone {
                    return true;
                }
                memory.seen |= matches!(key, Key::V | Key::Insert);
                if *repeat {
                    // held since before, or still
                } else if *key == Key::Enter && !m.any() {
                    out.accept = true;
                } else {
                    out.key = match known(*key, *physical_key) {
                        Some(k) => shortcut(*m, k),
                        None => Some(Err(())),
                    };
                }
                false
            }
            // the window gives the clipboard's keys as what they do
            Event::Copy => {
                if ctrl {
                    let insert = held.shift || held.alt;
                    out.key = shortcut(held, if insert { Key::Insert } else { Key::C });
                    memory.copied = Some(held);
                }
                false
            }
            Event::Cut => {
                if held.shift {
                    out.key = shortcut(held, Key::Delete);
                } else if ctrl {
                    out.key = shortcut(held, Key::X);
                }
                false
            }
            Event::Paste(_) | Event::PasteImage(_) => {
                memory.seen = true;
                if held.shift {
                    out.key = shortcut(held, Key::Insert);
                } else if ctrl {
                    out.key = shortcut(held, Key::V);
                }
                false
            }
            Event::Key {
                key: key @ (Key::V | Key::Insert | Key::C),
                pressed: false,
                modifiers: m,
                ..
            } => {
                let copied = memory.copied.take();
                let seen = std::mem::take(&mut memory.seen);
                if let (Key::Insert, Some(m)) = (key, copied) {
                    out.key = shortcut(m, Key::Insert);
                } else if !seen
                    && (*key == Key::V && m.command_only() || *key == Key::Insert && m.shift)
                {
                    out.key = shortcut(*m, *key);
                }
                false
            }
            Event::Text(_) => false,
            _ => true,
        }
    });
    out
}

// ----- the field --------------------------------------------------------------

/// The names of the keys, as they are drawn.
fn caps(m: Modifiers, key: Option<Key>) -> Vec<&'static str> {
    let alt = if super::mac::on_control(m, key) {
        "Control"
    } else {
        "Alt"
    };
    let held = [
        (m.ctrl || m.command, super::mac::ctrl_name(m, key)),
        (m.alt, alt),
        (m.shift, "Shift"),
    ];
    let held = held.iter().filter(|(on, _)| *on).map(|(_, n)| *n);
    held.chain(key.map(key_name)).collect()
}

/// Shows the field in `r`. A shortcut pressed goes to the boxes and the list
/// of the dialog.
pub fn show(ui: &mut Ui, r: Rect, k: &str, state: &mut DialogState, events: &mut DialogEvents) {
    let id = ui.scope_id().with(("press", k));
    let resp = ui.interact(r, id, Sense::click());
    if resp.clicked() {
        resp.request_focus();
    }
    if state.focus.as_deref() == Some(k) {
        resp.request_focus();
        // (a window's first frame only measures it)
        if ui.is_visible() && !ui.is_sizing_pass() {
            state.focus = None;
        }
    }
    let focused = resp.has_focus();
    let held = ui.input(|i| i.modifiers);
    let mut memory: Memory = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        let taken = ui.input_mut(|i| take(&mut i.events, held, &mut memory));
        if let Some(key) = taken.key {
            state.set_checked(UNUSABLE, key.is_err());
            if let Ok(key) = key {
                show_key(state, Some(&key));
                crate::a11y::announce(ui.ctx(), super::label(&key));
                state.set_checked(PRESSED, true);
                events.changed = Some(k.to_string());
            }
            memory.done = true;
        }
        if taken.accept {
            events.clicked = Some("IDOK".into());
        }
        memory.done &= held.any();
    } else {
        memory = Memory::default();
        state.set_checked(UNUSABLE, false);
    }
    ui.data_mut(|d| d.insert_temp(id, memory));

    let chosen = chosen_key(state);
    let waiting = focused && held.any() && !memory.done;
    let visuals = ui.visuals().clone();
    let stroke = if focused {
        Stroke::new(1.5, accent(&visuals))
    } else if resp.hovered() {
        visuals.widgets.hovered.bg_stroke
    } else {
        visuals.widgets.inactive.bg_stroke
    };
    ui.painter().rect(
        r,
        RADIUS,
        visuals.extreme_bg_color,
        stroke,
        StrokeKind::Inside,
    );

    // the button that takes the shortcut away
    let clear = Rect::from_min_max(pos2(r.right() - r.height(), r.top()), r.max);
    if chosen.is_some() && !waiting {
        let x = ui.interact(clear, id.with("clear"), Sense::click());
        crate::a11y::button(&x, "Clear the shortcut");
        let colour = if x.hovered() || x.has_focus() {
            visuals.strong_text_color()
        } else {
            visuals.weak_text_color()
        };
        let (c, d) = (clear.center(), 3.5);
        for s in [-1.0, 1.0] {
            let ends = [c + vec2(-d, -d * s), c + vec2(d, d * s)];
            ui.painter().line_segment(ends, Stroke::new(1.3, colour));
        }
        if x.on_hover_text("Clear the shortcut").clicked() {
            show_key(state, None);
            state.set_checked(PRESSED, true);
            state.set_checked(UNUSABLE, false);
            events.changed = Some(k.to_string());
            ui.memory_mut(|m| m.request_focus(id));
        }
    }

    let font = font();
    let caps = if waiting {
        caps(held, None)
    } else if state.checked(UNUSABLE) {
        Vec::new()
    } else {
        chosen.map_or(Vec::new(), |s| caps(s.modifiers, Some(s.logical_key)))
    };
    let painter = ui.painter().with_clip_rect(r);
    if caps.is_empty() {
        let hint = if state.checked(UNUSABLE) {
            "This key cannot be used"
        } else if focused {
            "Press the keys together"
        } else {
            "Click, then press the keys"
        };
        let at = pos2(r.left() + 6.0, r.center().y);
        painter.text(
            at,
            Align2::LEFT_CENTER,
            hint,
            font,
            visuals.weak_text_color(),
        );
    } else {
        draw_caps(&painter, r, &caps, waiting, font, &visuals);
    }

    let said = match chosen {
        Some(s) => format!(
            "Shortcut {}: press other keys to change it",
            super::label(&s)
        ),
        None => "No shortcut: press the keys together to set it".to_string(),
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
    resp.on_hover_text(
        "Press all keys of the shortcut together. Tab, Enter and Esc alone can be chosen below.",
    );
}

/// "Ctrl + Shift + K", each key in a box of its own.
fn draw_caps(
    painter: &egui::Painter,
    r: Rect,
    caps: &[&str],
    waiting: bool,
    font: FontId,
    visuals: &egui::Visuals,
) {
    let text = visuals.text_color();
    let mut x = r.left() + 5.0;
    for (i, cap) in caps.iter().enumerate() {
        if i > 0 {
            let at = pos2(x + 5.0, r.center().y);
            painter.text(at, Align2::CENTER_CENTER, "+", font.clone(), text);
            x += 10.0;
        }
        let g = painter.layout_no_wrap(cap.to_string(), font.clone(), text);
        let size = vec2((g.size().x + 10.0).max(20.0), g.size().y + 4.0);
        let cap = Rect::from_center_size(pos2(x + size.x / 2.0, r.center().y), size);
        painter.rect(
            cap,
            RADIUS - 1.0,
            visuals.widgets.inactive.weak_bg_fill,
            visuals.widgets.inactive.bg_stroke,
            StrokeKind::Inside,
        );
        painter.galley(cap.center() - g.size() / 2.0, g, text);
        x = cap.right();
    }
    if waiting {
        let at = pos2(x + 5.0, r.center().y);
        painter.text(at, Align2::LEFT_CENTER, "+ ...", font, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;

    fn press(key: Key, physical: Key, m: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(physical),
            pressed: true,
            repeat: false,
            modifiers: m,
        }
    }

    fn release(key: Key, m: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: false,
            repeat: false,
            modifiers: m,
        }
    }

    /// What the field shows after `events`, with `m` held.
    fn pressed(events: &[Event], m: Modifiers) -> String {
        let mut memory = Memory::default();
        let mut shown = String::new();
        for e in events {
            let mut one = vec![e.clone()];
            let t = take(&mut one, m, &mut memory);
            assert!(one.is_empty(), "{e:?}");
            match t.key {
                Some(Ok(s)) => shown = super::super::label(&s),
                Some(Err(())) => shown = "unusable".into(),
                None => {}
            }
        }
        shown
    }

    #[test]
    fn shortcuts_as_they_are_pressed() {
        let ctrl = modifiers(true, false, false);
        let shift = modifiers(false, false, true);
        let both = modifiers(true, false, true);
        let alt = modifiers(false, true, false);
        let one = |k, p, m| pressed(&[press(k, p, m)], m);
        assert_eq!(one(Key::K, Key::K, both), "Ctrl+Shift+K");
        assert_eq!(one(Key::F5, Key::F5, NONE), "F5");
        assert_eq!(one(Key::ArrowUp, Key::ArrowUp, alt), "Alt+Up");
        assert_eq!(one(Key::Delete, Key::Delete, NONE), "DEL");
        assert_eq!(one(Key::Tab, Key::Tab, ctrl), "Ctrl+Tab");
        assert_eq!(one(Key::Enter, Key::Enter, shift), "Shift+Enter");
        // the characters Shift makes
        assert_eq!(one(Key::Exclamationmark, Key::Num1, both), "Ctrl+Shift+1");
        assert_eq!(one(Key::Plus, Key::Equals, both), "Ctrl+Shift+=");
        // a layout with + on the key of 1, and the numeric pad
        assert_eq!(one(Key::Plus, Key::Num1, ctrl), "Ctrl+Num +");
        assert_eq!(one(Key::F20, Key::F20, NONE), "unusable");
    }

    #[test]
    fn underscore_is_the_minus_key() {
        let ctrl = modifiers(true, false, false);
        let both = modifiers(true, false, true);
        let one = |character, k, m| {
            let mut events = [press(k, k, m)];
            eframe::shifted_minus(character, &mut events);
            pressed(&events, m)
        };
        // Slovak, Czech and German keyboards have - where a US one has /
        assert_eq!(one("_", Key::Slash, both), "Ctrl+Shift+-");
        assert_eq!(one("_", Key::Minus, both), "Ctrl+Shift+-");
        assert_eq!(one("?", Key::Slash, both), "Ctrl+Shift+/");
        // a French one has _ on 8
        assert_eq!(one("_", Key::Num8, ctrl), "Ctrl+8");
        // typed, the character comes after its key
        let shift = modifiers(false, false, true);
        let mut events = [
            press(Key::Slash, Key::Slash, shift),
            Event::Text("_".into()),
        ];
        eframe::shifted_minus("_", &mut events);
        assert_eq!(events[0], press(Key::Minus, Key::Slash, shift));
    }

    #[test]
    fn the_clipboards_keys() {
        let ctrl = modifiers(true, false, false);
        let shift = modifiers(false, false, true);
        assert_eq!(pressed(&[Event::Copy], ctrl), "Ctrl+C");
        assert_eq!(
            pressed(&[Event::Copy, release(Key::C, ctrl)], ctrl),
            "Ctrl+C"
        );
        assert_eq!(
            pressed(&[Event::Copy, release(Key::Insert, ctrl)], ctrl),
            "Ctrl+INS"
        );
        assert_eq!(pressed(&[Event::Cut], ctrl), "Ctrl+X");
        assert_eq!(pressed(&[Event::Cut], shift), "Shift+DEL");
        assert_eq!(pressed(&[Event::Paste("a".into())], ctrl), "Ctrl+V");
        assert_eq!(pressed(&[Event::Paste("a".into())], shift), "Shift+INS");
        // an empty clipboard: only the key let go is seen
        assert_eq!(pressed(&[release(Key::V, ctrl)], ctrl), "Ctrl+V");
        // the key of another shortcut let go
        assert_eq!(pressed(&[release(Key::V, NONE)], NONE), "");
        assert_eq!(pressed(&[Event::Copy], NONE), "");
    }

    #[test]
    fn keys_of_the_dialog() {
        let shift = modifiers(false, false, true);
        for (k, m) in [(Key::Tab, NONE), (Key::Tab, shift), (Key::Escape, NONE)] {
            let mut events = vec![press(k, k, m)];
            let t = take(&mut events, m, &mut Memory::default());
            assert_eq!((t, events.len()), (Taken::default(), 1), "{k:?}");
        }
        let mut events = vec![press(Key::Enter, Key::Enter, NONE)];
        let t = take(&mut events, NONE, &mut Memory::default());
        assert!(t.accept && t.key.is_none() && events.is_empty());
    }

    #[test]
    fn what_types_text() {
        let s = |m, k| types_text(&KeyboardShortcut::new(m, k));
        assert!(s(NONE, Key::A) && s(NONE, Key::Space) && s(NONE, Key::Period));
        assert!(s(modifiers(false, false, true), Key::F));
        assert!(!s(NONE, Key::F1) && !s(NONE, Key::Delete));
        assert!(!s(modifiers(true, false, false), Key::A));
    }

    /// Every key that can be pressed is in the list too.
    #[test]
    fn all_keys_can_be_shown() {
        let choices = super::super::key_choices();
        for (_, k, _) in KEYS {
            assert!(choices.iter().any(|c| c == key_name(*k)), "{k:?}");
        }
    }
}
