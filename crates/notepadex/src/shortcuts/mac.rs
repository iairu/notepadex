//! On a Mac the shortcuts with Ctrl are pressed, and shown, with Cmd.
//!
//! A shortcut is declared with Ctrl everywhere (`tables::KEY_DEFS`, a
//! `default_key`, shortcuts.xml, a plugin): it is translated here, when a
//! key press is compared with it and when it is shown. Code that takes a key
//! itself asks for `Modifiers::COMMAND`, which is Cmd on a Mac and Ctrl
//! elsewhere; `Modifiers::CTRL` is the Control key itself.
//!
//! What macOS does with Cmd itself (Cmd+Tab, Cmd+H, Cmd+Q...) never reaches
//! the program: those shortcuts stay on Control. Control does the others
//! too, except in the terminal, where it is the shell's.
//!
//! Option types characters: with the row of digits those are `#`, `@`, `~`,
//! `{` and the like on many keyboards. So a shortcut that is Alt and a digit
//! is pressed, and shown, with Control ([`Characters`]), as in VS Code and
//! Zed on a Mac.

use egui::{Event, Key, KeyboardShortcut, Modifiers};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ON_MAC: AtomicBool = AtomicBool::new(false);

/// At start: whether the keyboard is a Mac's, also that of a browser.
/// (The tests have the keys of Windows wherever they run, see [`set`].)
pub fn start(ctx: &egui::Context) {
    if !cfg!(test) {
        set(ctx.os().is_mac());
    }
}

pub fn set(mac: bool) {
    ON_MAC.store(mac, Relaxed);
}

pub fn on() -> bool {
    ON_MAC.load(Relaxed)
}

fn wants_ctrl(m: Modifiers) -> bool {
    m.ctrl || m.command
}

/// Whether macOS keeps Cmd with this key for itself, so that the shortcut
/// stays on Control.
fn kept_by_system(m: Modifiers, key: Key) -> bool {
    match key {
        // the next program, Spotlight and input methods, Quit and Log Out,
        // Force Quit
        Key::Tab | Key::Space | Key::Q | Key::Escape => true,
        // the next window
        Key::Backtick => !m.alt,
        // Hide and Hide Others, Minimize and Minimize All
        Key::H | Key::M => !m.shift,
        // hides the Dock
        Key::D => m.alt && !m.shift,
        // screenshots
        Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6 => m.shift && !m.alt,
        // VoiceOver and the accessibility options
        Key::F5 => !m.shift,
        _ => false,
    }
}

/// Whether Ctrl or Cmd is held as `s` wants it. `shell`: the keyboard is in
/// the terminal, where Control is the shell's.
pub fn held(m: Modifiers, s: &KeyboardShortcut, shell: bool) -> bool {
    held_on(on(), m, s, shell)
}

fn held_on(mac: bool, m: Modifiers, s: &KeyboardShortcut, shell: bool) -> bool {
    let any = m.ctrl || m.command;
    if !mac || !wants_ctrl(s.modifiers) {
        return any == wants_ctrl(s.modifiers);
    }
    // (a browser says `command` for Control too)
    if kept_by_system(s.modifiers, s.logical_key) {
        m.ctrl && !m.mac_cmd
    } else if shell {
        m.mac_cmd && !m.ctrl
    } else {
        // both together are macOS's own, such as Lock Screen
        m.ctrl != m.mac_cmd
    }
}

fn is_digit(key: Key) -> bool {
    use Key::{Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9};
    matches!(
        key,
        Num0 | Num1 | Num2 | Num3 | Num4 | Num5 | Num6 | Num7 | Num8 | Num9
    )
}

/// Whether the shortcut is Alt and a digit, which is Control's on a Mac.
pub fn on_control(m: Modifiers, key: Option<Key>) -> bool {
    on() && m.alt && !m.shift && !wants_ctrl(m) && key.is_some_and(is_digit)
}

/// The keys of a Mac as the shortcuts have them, before anything looks at
/// them: what types a character with Option is no shortcut, and Control with
/// a digit is the shortcut's Alt with it.
#[derive(Default)]
pub struct Characters {
    /// The digits held with Control, by their place.
    held: Vec<(Option<Key>, Key)>,
}

impl egui::Plugin for Characters {
    fn debug_name(&self) -> &'static str {
        "notepadex characters of Option"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        if on() {
            self.settle(&mut input.events, crate::platform::IS_WEB);
        }
    }
}

impl Characters {
    /// The text comes after its key, and before it in a `browser`.
    fn settle(&mut self, events: &mut Vec<Event>, browser: bool) {
        let types: Vec<bool> = events
            .iter()
            .map(|e| matches!(e, Event::Text(t) if !t.is_empty() && t.chars().all(|c| c.is_ascii_graphic())))
            .collect();
        let mut at = 0;
        events.retain_mut(|e| {
            let i = at;
            at += 1;
            if matches!(e, Event::WindowFocused(false)) {
                self.held.clear();
            }
            let Event::Key {
                key,
                physical_key,
                pressed,
                modifiers: m,
                ..
            } = e
            else {
                return true;
            };
            if !*pressed {
                // it goes up under the name it went down with
                if let Some(n) = self.held.iter().position(|(p, _)| p == physical_key) {
                    *key = self.held.swap_remove(n).1;
                }
                return true;
            }
            let digit = Some(*key)
                .filter(|k| is_digit(*k))
                .or(physical_key.filter(|k| is_digit(*k)));
            if m.alt && !m.ctrl && !m.command && !m.mac_cmd {
                let typed = if browser {
                    i > 0 && types[i - 1]
                } else {
                    types.get(i + 1) == Some(&true)
                };
                return !typed && (m.shift || digit.is_none());
            }
            if let Some(digit) = digit {
                if m.ctrl && !m.mac_cmd && !m.alt && !m.shift {
                    self.held.retain(|(p, _)| p != physical_key);
                    self.held.push((*physical_key, digit));
                    *key = digit;
                    *m = Modifiers::ALT;
                }
            }
            true
        });
    }
}

/// Takes the press of `s` out of the events, as egui's `consume_shortcut`
/// does: more keys may be held than the shortcut has.
pub fn consume(i: &mut egui::InputState, s: &KeyboardShortcut) -> bool {
    if !on() || !wants_ctrl(s.modifiers) {
        return i.consume_shortcut(s);
    }
    let mut taken = false;
    i.events.retain(|e| {
        let egui::Event::Key {
            key,
            pressed: true,
            modifiers: m,
            ..
        } = e
        else {
            return true;
        };
        let hit = *key == s.logical_key
            && (m.alt || !s.modifiers.alt)
            && (m.shift || !s.modifiers.shift)
            && held(*m, s, false);
        taken |= hit;
        !hit
    });
    taken
}

/// The name of the key that `m` with `key` has for Ctrl.
pub fn ctrl_name(m: Modifiers, key: Option<Key>) -> &'static str {
    if on() && !key.is_some_and(|k| kept_by_system(m, k)) {
        "Cmd"
    } else {
        "Ctrl"
    }
}

/// A text for the user with its shortcuts as they are on this computer:
/// "Find (Ctrl+F)" is "Find (Cmd+F)" on a Mac, in the language of the
/// interface.
pub fn shown(text: &str) -> String {
    let translated = crate::native_lang::texts::exact(text);
    let text = translated.as_deref().unwrap_or(text);
    if on() {
        with_cmd(text)
    } else {
        text.to_string()
    }
}

/// The same for a text that may be a translated one.
pub fn shown_cow(text: std::borrow::Cow<'_, str>) -> std::borrow::Cow<'_, str> {
    if on() && ["Ctrl", "CTRL", "Alt+"].iter().any(|k| text.contains(k)) {
        with_cmd(&text).into()
    } else {
        text
    }
}

fn with_cmd(text: &str) -> String {
    let text = digits_on_control(text);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.to_ascii_lowercase().find("ctrl") {
        let (before, found) = rest.split_at(at);
        let (word, after) = found.split_at(4);
        out.push_str(before);
        let name = match word {
            "Ctrl" => Some("Cmd"),
            "CTRL" => Some("CMD"),
            _ => None,
        };
        let apart = !out.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        let kept = after.strip_prefix('+').is_some_and(names_kept);
        out.push_str(name.filter(|_| apart && !kept).unwrap_or(word));
        rest = after;
    }
    out + rest
}

/// "Alt+1" is "Control+1", unless more keys are held.
fn digits_on_control(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("Alt+") {
        let (before, found) = rest.split_at(at);
        let after = &found[4..];
        out.push_str(before);
        let alone = !out.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '+');
        let digit = after.starts_with(|c: char| c.is_ascii_digit());
        out.push_str(if alone && digit { "Control+" } else { "Alt+" });
        rest = after;
    }
    out + rest
}

/// Whether `keys`, what follows "Ctrl+", begins with one that macOS keeps.
fn names_kept(mut keys: &str) -> bool {
    let mut m = Modifiers::NONE;
    loop {
        if let Some(r) = keys.strip_prefix("Alt+") {
            (m.alt, keys) = (true, r);
        } else if let Some(r) = keys.strip_prefix("Shift+") {
            (m.shift, keys) = (true, r);
        } else {
            break;
        }
    }
    let end = keys
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(keys.len());
    let key = match &keys[..end] {
        "" if keys.starts_with(['`', '~']) => Some(Key::Backtick),
        "" => None,
        "TAB" => Some(Key::Tab),
        "Spacebar" => Some(Key::Space),
        name => super::key_by_name(name).or_else(|| Key::from_name(name)),
    };
    key.is_some_and(|k| kept_by_system(m, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: Modifiers = Modifiers {
        mac_cmd: true,
        ..Modifiers::COMMAND
    };
    const CONTROL: Modifiers = Modifiers::CTRL;

    fn key(m: Modifiers, k: Key) -> KeyboardShortcut {
        KeyboardShortcut::new(m, k)
    }

    #[test]
    fn cmd_is_ctrl_on_a_mac() {
        // however the shortcut was declared
        for m in [Modifiers::CTRL, super::super::modifiers(true, false, false)] {
            let save = key(m, Key::S);
            assert!(held_on(true, CMD, &save, false));
            assert!(held_on(true, CONTROL, &save, false));
            assert!(!held_on(true, Modifiers::NONE, &save, false));
            assert!(!held_on(true, CMD | CONTROL, &save, false));
            // Control is the shell's in the terminal
            assert!(held_on(true, CMD, &save, true));
            assert!(!held_on(true, CONTROL, &save, true));
            // macOS's own
            let replace = key(m, Key::H);
            assert!(held_on(true, CONTROL, &replace, true));
            assert!(!held_on(true, CMD, &replace, false));
        }
        let plain = key(Modifiers::NONE, Key::F3);
        assert!(held_on(true, Modifiers::NONE, &plain, false));
        assert!(!held_on(true, CMD, &plain, false));
        // a browser on a Mac
        let control = Modifiers::CTRL | Modifiers::COMMAND;
        assert!(held_on(true, control, &key(CONTROL, Key::Q), false));
        assert!(!held_on(true, control, &key(CONTROL, Key::C), true));
        // elsewhere
        assert!(held_on(false, control, &key(CONTROL, Key::S), true));
        assert!(!held_on(false, control, &plain, false));
    }

    #[test]
    fn texts_with_keys() {
        for (text, mac) in [
            (
                "Find (Ctrl+F), Replace (Ctrl+H)",
                "Find (Cmd+F), Replace (Ctrl+H)",
            ),
            ("Ctrl+Shift+P", "Cmd+Shift+P"),
            ("Ctrl+Alt+Shift+H", "Cmd+Alt+Shift+H"),
            (
                "Document Switcher (Ctrl+TAB)",
                "Document Switcher (Ctrl+TAB)",
            ),
            ("Ctrl+Shift+Tab, Ctrl+Space", "Ctrl+Shift+Tab, Ctrl+Space"),
            ("Ctrl+` or Ctrl+Home", "Ctrl+` or Cmd+Home"),
            ("Ctrl+Minus Ctrl+Num -", "Cmd+Minus Cmd+Num -"),
            ("Ctrl+Mouse Wheel Up", "Cmd+Mouse Wheel Up"),
            ("(Ctrl + Mouse double click)", "(Cmd + Mouse double click)"),
            ("Ctrl+click", "Cmd+click"),
            ("Without Ctrl or Alt", "Without Cmd or Alt"),
            ("&CTRL", "&CMD"),
            ("key_ctrl Ctrls ctrl", "key_ctrl Ctrls ctrl"),
            ("Ctrl+클릭, Ctrl", "Cmd+클릭, Cmd"),
            ("Ctrl+Shift+3 Ctrl+3", "Ctrl+Shift+3 Cmd+3"),
            ("Alt+1 to 9 tabs", "Control+1 to 9 tabs"),
            (
                "Shift+Alt+2 Ctrl+Alt+3 Alt+F1",
                "Shift+Alt+2 Cmd+Alt+3 Alt+F1",
            ),
        ] {
            assert_eq!(with_cmd(text), mac);
        }
    }

    #[test]
    fn option_types_characters() {
        let press = |key, physical, modifiers| Event::Key {
            key,
            physical_key: Some(physical),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let text = |t: &str| Event::Text(t.into());
        let settle_in = |browser, mut events: Vec<Event>| {
            Characters::default().settle(&mut events, browser);
            events
        };
        let settle = |events| settle_in(false, events);
        const ALT: Modifiers = Modifiers::ALT;
        const BOTH: Modifiers = Modifiers::ALT.plus(Modifiers::SHIFT);
        for (key, place, m, t) in [
            (Key::Num3, Key::Num3, ALT, "#"),
            (Key::OpenCurlyBracket, Key::Num8, ALT, "{"),
            (Key::Num2, Key::Num2, ALT, "™"),
            (Key::L, Key::L, ALT, "@"),
            (Key::Backslash, Key::Num7, BOTH, "\\"),
        ] {
            let key = press(key, place, m);
            assert_eq!(settle(vec![key.clone(), text(t)]), [text(t)]);
            assert_eq!(settle_in(true, vec![text(t), key]), [text(t)]);
        }
        // a dead key comes without its character
        assert_eq!(settle(vec![press(Key::Num1, Key::Num1, ALT)]), []);
        // these stay shortcuts
        for e in [
            press(Key::Z, Key::Z, ALT),
            press(Key::ArrowUp, Key::ArrowUp, ALT),
            press(Key::Num2, Key::Num2, BOTH),
            press(Key::Num2, Key::Num2, CMD),
            press(Key::Num2, Key::Num2, CMD | ALT),
        ] {
            assert_eq!(settle(vec![e.clone()]), [e]);
        }
        // the digits of a Slovak keyboard need Shift: the key of 1 is `+`
        let mut keys = Characters::default();
        let mut events = vec![press(Key::Plus, Key::Num1, CONTROL)];
        keys.settle(&mut events, false);
        assert_eq!(events, [press(Key::Num1, Key::Num1, ALT)]);
        let up = |key| Event::Key {
            key,
            physical_key: Some(Key::Num1),
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut events = vec![up(Key::Plus)];
        keys.settle(&mut events, false);
        assert_eq!(events, [up(Key::Num1)]);
        assert!(keys.held.is_empty());
    }

    /// No command loses its key because two are the same on a Mac, and the
    /// keys that macOS keeps are few.
    #[test]
    fn few_menu_commands_stay_on_control() {
        let mut stay: Vec<String> = super::super::menu_commands()
            .into_iter()
            .filter_map(|(_, k, _)| k)
            .filter(|k| wants_ctrl(k.modifiers) && kept_by_system(k.modifiers, k.logical_key))
            .map(|k| super::super::written(&k))
            .collect();
        stay.sort();
        stay.dedup();
        println!("{stay:?}");
        for key in ["Ctrl+H", "Ctrl+M", "Ctrl+Q", "Ctrl+Shift+Q", "Ctrl+Tab"] {
            assert!(stay.iter().any(|k| k == key), "{key}: {stay:?}");
        }
        assert!(stay.len() < 15, "{stay:?}");
    }
}
