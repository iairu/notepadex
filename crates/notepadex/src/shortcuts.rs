//! Keyboard shortcuts as Notepad++ keeps them: shortcuts.xml with the
//! changed menu shortcuts, the macros, the Run menu commands and the
//! Scintilla keys; the Shortcut Mapper; Run > Validate shortcuts.xml.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::dialog_ops::{ID_USER_CMD, ID_USER_CMD_LIMIT};
use crate::find_macro;
use crate::macros::{Step, ID_MACRO, ID_MACRO_LIMIT};
use crate::resources::{self, cmd};
use egui::{Key, KeyboardShortcut, Modifiers};
use nex_rc::{strip_mnemonic, MenuItem};
use places::Place;
use when::{Scope, When};

pub mod mac;
pub mod places;
pub mod press;
pub mod when;

pub use mac::shown;

pub const FILE: &str = "shortcuts.xml";
/// The `moduleName` of the scripts among the plugin commands.
const SCRIPT_MODULE: &str = "NotepadEX Lua Scripts";

// ----- keys --------------------------------------------------------------------

/// Windows virtual-key codes and the keys they stand for, with the names
/// the Shortcut Mapper shows.
pub const KEYS: &[(u8, Key, &str)] = &[
    (0x08, Key::Backspace, "Backspace"),
    (0x09, Key::Tab, "Tab"),
    (0x0D, Key::Enter, "Enter"),
    (0x1B, Key::Escape, "Esc"),
    (0x20, Key::Space, "Spacebar"),
    (0x21, Key::PageUp, "Page up"),
    (0x22, Key::PageDown, "Page down"),
    (0x23, Key::End, "End"),
    (0x24, Key::Home, "Home"),
    (0x25, Key::ArrowLeft, "Left"),
    (0x26, Key::ArrowUp, "Up"),
    (0x27, Key::ArrowRight, "Right"),
    (0x28, Key::ArrowDown, "Down"),
    (0x2D, Key::Insert, "INS"),
    (0x2E, Key::Delete, "DEL"),
    (0x30, Key::Num0, "0"),
    (0x31, Key::Num1, "1"),
    (0x32, Key::Num2, "2"),
    (0x33, Key::Num3, "3"),
    (0x34, Key::Num4, "4"),
    (0x35, Key::Num5, "5"),
    (0x36, Key::Num6, "6"),
    (0x37, Key::Num7, "7"),
    (0x38, Key::Num8, "8"),
    (0x39, Key::Num9, "9"),
    (0x41, Key::A, "A"),
    (0x42, Key::B, "B"),
    (0x43, Key::C, "C"),
    (0x44, Key::D, "D"),
    (0x45, Key::E, "E"),
    (0x46, Key::F, "F"),
    (0x47, Key::G, "G"),
    (0x48, Key::H, "H"),
    (0x49, Key::I, "I"),
    (0x4A, Key::J, "J"),
    (0x4B, Key::K, "K"),
    (0x4C, Key::L, "L"),
    (0x4D, Key::M, "M"),
    (0x4E, Key::N, "N"),
    (0x4F, Key::O, "O"),
    (0x50, Key::P, "P"),
    (0x51, Key::Q, "Q"),
    (0x52, Key::R, "R"),
    (0x53, Key::S, "S"),
    (0x54, Key::T, "T"),
    (0x55, Key::U, "U"),
    (0x56, Key::V, "V"),
    (0x57, Key::W, "W"),
    (0x58, Key::X, "X"),
    (0x59, Key::Y, "Y"),
    (0x5A, Key::Z, "Z"),
    (0x6B, Key::Plus, "Num +"),
    (0x6D, Key::Minus, "Num -"),
    (0x6F, Key::Slash, "Num /"),
    (0x70, Key::F1, "F1"),
    (0x71, Key::F2, "F2"),
    (0x72, Key::F3, "F3"),
    (0x73, Key::F4, "F4"),
    (0x74, Key::F5, "F5"),
    (0x75, Key::F6, "F6"),
    (0x76, Key::F7, "F7"),
    (0x77, Key::F8, "F8"),
    (0x78, Key::F9, "F9"),
    (0x79, Key::F10, "F10"),
    (0x7A, Key::F11, "F11"),
    (0x7B, Key::F12, "F12"),
    (0xC0, Key::Backtick, "~"),
    (0xBD, Key::Minus, "-"),
    (0xBB, Key::Equals, "="),
    (0xDB, Key::OpenBracket, "["),
    (0xDD, Key::CloseBracket, "]"),
    (0xBA, Key::Semicolon, ";"),
    (0xDE, Key::Quote, "'"),
    (0xDC, Key::Backslash, "\\"),
    (0xBC, Key::Comma, ","),
    (0xBE, Key::Period, "."),
    (0xBF, Key::Slash, "/"),
];

pub fn key_of_vk(vk: u8) -> Option<Key> {
    KEYS.iter().find(|(v, _, _)| *v == vk).map(|(_, k, _)| *k)
}

/// The virtual-key code of a key; the main keyboard's when the numeric
/// pad has the same key.
pub fn vk_of_key(key: Key) -> Option<u8> {
    KEYS.iter()
        .rev()
        .find(|(_, k, _)| *k == key)
        .map(|(v, _, _)| *v)
}

pub fn key_name(key: Key) -> &'static str {
    KEYS.iter()
        .rev()
        .find(|(_, k, _)| *k == key)
        .map(|(_, _, n)| *n)
        .unwrap_or_else(|| key.name())
}

/// The names of the Shortcut dialog's key list, in Notepad++'s order;
/// the first is "no key".
pub fn key_choices() -> Vec<String> {
    let mut out = vec![String::new()];
    for (vk, _, name) in KEYS {
        // the numeric pad's keys come once, under the main keyboard's names,
        // which has no + of its own
        if matches!(vk, 0x6D | 0x6F) {
            continue;
        }
        out.push(name.to_string());
    }
    out
}

pub fn key_by_name(name: &str) -> Option<Key> {
    KEYS.iter().find(|(_, _, n)| *n == name).map(|(_, k, _)| *k)
}

pub fn modifiers(ctrl: bool, alt: bool, shift: bool) -> Modifiers {
    Modifiers {
        alt,
        ctrl,
        shift,
        mac_cmd: false,
        command: ctrl,
    }
}

/// "Ctrl+Alt+Shift+Key", as the menus and the Shortcut Mapper show it: with
/// Cmd on a Mac.
pub fn label(s: &KeyboardShortcut) -> String {
    if mac::on_control(s.modifiers, Some(s.logical_key)) {
        return format!("Control+{}", key_name(s.logical_key));
    }
    with_ctrl_as(mac::ctrl_name(s.modifiers, Some(s.logical_key)), s)
}

/// The same with Ctrl on every computer, as scripts and files have it.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn written(s: &KeyboardShortcut) -> String {
    with_ctrl_as("Ctrl", s)
}

fn with_ctrl_as(ctrl: &str, s: &KeyboardShortcut) -> String {
    let m = s.logical_key;
    let mut text = String::new();
    if s.modifiers.ctrl || s.modifiers.command {
        text += ctrl;
        text += "+";
    }
    if s.modifiers.alt {
        text += "Alt+";
    }
    if s.modifiers.shift {
        text += "Shift+";
    }
    text += key_name(m);
    text
}

// ----- the Scintilla keys ------------------------------------------------------

/// Notepad++'s Scintilla commands with their message numbers and default
/// keys (Ctrl, Alt, Shift, virtual key). The editor reacts to the default
/// keys; other keys given in the Shortcut Mapper are passed on as the
/// first default key.
type KeyDef = (bool, bool, bool, u8);
#[rustfmt::skip]
pub const SCINTILLA_KEYS: &[(&str, u32, &[KeyDef])] = &[
    ("SCI_CUT", 2177, &[(true, false, false, b'X'), (false, false, true, 0x2E)]),
    ("SCI_COPY", 2178, &[(true, false, false, b'C'), (true, false, false, 0x2D)]),
    ("SCI_PASTE", 2179, &[(true, false, false, b'V'), (false, false, true, 0x2D)]),
    ("SCI_SELECTALL", 2013, &[(true, false, false, b'A')]),
    ("SCI_CLEAR", 2180, &[(false, false, false, 0x2E)]),
    ("SCI_CLEARALL", 2004, &[]),
    ("SCI_UNDO", 2176, &[(true, false, false, b'Z'), (false, true, false, 0x08)]),
    ("SCI_REDO", 2011, &[(true, false, false, b'Y'), (true, false, true, b'Z')]),
    ("SCI_NEWLINE", 2329, &[(false, false, false, 0x0D), (false, false, true, 0x0D)]),
    ("SCI_TAB", 2327, &[(false, false, false, 0x09)]),
    ("SCI_BACKTAB", 2328, &[(false, false, true, 0x09)]),
    ("SCI_FORMFEED", 2330, &[]),
    ("SCI_ZOOMIN", 2333, &[(true, false, false, 0x6B)]),
    ("SCI_ZOOMOUT", 2334, &[(true, false, false, 0x6D)]),
    ("SCI_SETZOOM", 2373, &[(true, false, false, 0x6F)]),
    ("SCI_SELECTIONDUPLICATE", 2469, &[(true, false, false, b'D')]),
    ("SCI_LINESJOIN", 2288, &[]),
    ("SCI_SCROLLCARET", 2169, &[]),
    ("SCI_EDITTOGGLEOVERTYPE", 2324, &[(false, false, false, 0x2D)]),
    ("SCI_MOVECARETINSIDEVIEW", 2401, &[]),
    ("SCI_LINEDOWN", 2300, &[(false, false, false, 0x28)]),
    ("SCI_LINEDOWNEXTEND", 2301, &[(false, false, true, 0x28)]),
    ("SCI_LINEDOWNRECTEXTEND", 2426, &[(false, true, true, 0x28)]),
    ("SCI_LINESCROLLDOWN", 2342, &[(true, false, false, 0x28)]),
    ("SCI_LINEUP", 2302, &[(false, false, false, 0x26)]),
    ("SCI_LINEUPEXTEND", 2303, &[(false, false, true, 0x26)]),
    ("SCI_LINEUPRECTEXTEND", 2427, &[(false, true, true, 0x26)]),
    ("SCI_LINESCROLLUP", 2343, &[(true, false, false, 0x26)]),
    ("SCI_PARADOWN", 2413, &[(true, false, false, 0xDD)]),
    ("SCI_PARADOWNEXTEND", 2414, &[(true, false, true, 0xDD)]),
    ("SCI_PARAUP", 2415, &[(true, false, false, 0xDB)]),
    ("SCI_PARAUPEXTEND", 2416, &[(true, false, true, 0xDB)]),
    ("SCI_CHARLEFT", 2304, &[(false, false, false, 0x25)]),
    ("SCI_CHARLEFTEXTEND", 2305, &[(false, false, true, 0x25)]),
    ("SCI_CHARLEFTRECTEXTEND", 2428, &[(false, true, true, 0x25)]),
    ("SCI_CHARRIGHT", 2306, &[(false, false, false, 0x27)]),
    ("SCI_CHARRIGHTEXTEND", 2307, &[(false, false, true, 0x27)]),
    ("SCI_CHARRIGHTRECTEXTEND", 2429, &[(false, true, true, 0x27)]),
    ("SCI_WORDLEFT", 2308, &[(true, false, false, 0x25)]),
    ("SCI_WORDLEFTEXTEND", 2309, &[(true, false, true, 0x25)]),
    ("SCI_WORDRIGHT", 2310, &[(true, false, false, 0x27)]),
    ("SCI_WORDRIGHTEXTEND", 2311, &[(true, false, true, 0x27)]),
    ("SCI_WORDLEFTEND", 2439, &[]),
    ("SCI_WORDLEFTENDEXTEND", 2440, &[]),
    ("SCI_WORDRIGHTEND", 2441, &[]),
    ("SCI_WORDRIGHTENDEXTEND", 2442, &[]),
    ("SCI_WORDPARTLEFT", 2390, &[(true, false, false, 0xBF)]),
    ("SCI_WORDPARTLEFTEXTEND", 2391, &[(true, false, true, 0xBF)]),
    ("SCI_WORDPARTRIGHT", 2392, &[(true, false, false, 0xDC)]),
    ("SCI_WORDPARTRIGHTEXTEND", 2393, &[(true, false, true, 0xDC)]),
    ("SCI_HOME", 2312, &[]),
    ("SCI_HOMEEXTEND", 2313, &[]),
    ("SCI_HOMERECTEXTEND", 2430, &[]),
    ("SCI_HOMEDISPLAY", 2345, &[(false, true, false, 0x24)]),
    ("SCI_HOMEDISPLAYEXTEND", 2346, &[]),
    ("SCI_HOMEWRAP", 2349, &[]),
    ("SCI_HOMEWRAPEXTEND", 2450, &[]),
    ("SCI_VCHOME", 2331, &[]),
    ("SCI_VCHOMEEXTEND", 2332, &[]),
    ("SCI_VCHOMERECTEXTEND", 2431, &[(false, true, true, 0x24)]),
    ("SCI_VCHOMEDISPLAY", 2652, &[]),
    ("SCI_VCHOMEDISPLAYEXTEND", 2653, &[]),
    ("SCI_VCHOMEWRAP", 2453, &[(false, false, false, 0x24)]),
    ("SCI_VCHOMEWRAPEXTEND", 2454, &[(false, false, true, 0x24)]),
    ("SCI_LINEEND", 2314, &[]),
    ("SCI_LINEENDWRAPEXTEND", 2452, &[(false, false, true, 0x23)]),
    ("SCI_LINEENDRECTEXTEND", 2432, &[(false, true, true, 0x23)]),
    ("SCI_LINEENDDISPLAY", 2347, &[(false, true, false, 0x23)]),
    ("SCI_LINEENDDISPLAYEXTEND", 2348, &[]),
    ("SCI_LINEENDWRAP", 2451, &[(false, false, false, 0x23)]),
    ("SCI_LINEENDEXTEND", 2315, &[]),
    ("SCI_DOCUMENTSTART", 2316, &[(true, false, false, 0x24)]),
    ("SCI_DOCUMENTSTARTEXTEND", 2317, &[(true, false, true, 0x24)]),
    ("SCI_DOCUMENTEND", 2318, &[(true, false, false, 0x23)]),
    ("SCI_DOCUMENTENDEXTEND", 2319, &[(true, false, true, 0x23)]),
    ("SCI_PAGEUP", 2320, &[(false, false, false, 0x21)]),
    ("SCI_PAGEUPEXTEND", 2321, &[(false, false, true, 0x21)]),
    ("SCI_PAGEUPRECTEXTEND", 2433, &[(false, true, true, 0x21)]),
    ("SCI_PAGEDOWN", 2322, &[(false, false, false, 0x22)]),
    ("SCI_PAGEDOWNEXTEND", 2323, &[(false, false, true, 0x22)]),
    ("SCI_PAGEDOWNRECTEXTEND", 2434, &[(false, true, true, 0x22)]),
    ("SCI_STUTTEREDPAGEUP", 2435, &[]),
    ("SCI_STUTTEREDPAGEUPEXTEND", 2436, &[]),
    ("SCI_STUTTEREDPAGEDOWN", 2437, &[]),
    ("SCI_STUTTEREDPAGEDOWNEXTEND", 2438, &[]),
    ("SCI_DELETEBACK", 2326, &[(false, false, false, 0x08), (false, false, true, 0x08)]),
    ("SCI_DELETEBACKNOTLINE", 2344, &[]),
    ("SCI_DELWORDLEFT", 2335, &[(true, false, false, 0x08)]),
    ("SCI_DELWORDRIGHT", 2336, &[(true, false, false, 0x2E)]),
    ("SCI_DELWORDRIGHTEND", 2518, &[]),
    ("SCI_DELLINELEFT", 2395, &[(true, false, true, 0x08)]),
    ("SCI_DELLINERIGHT", 2396, &[(true, false, true, 0x2E)]),
    ("SCI_LINEDELETE", 2338, &[(true, false, true, b'L')]),
    ("SCI_LINECUT", 2337, &[(true, false, false, b'L')]),
    ("SCI_LINECOPY", 2455, &[(true, false, true, b'X')]),
    ("SCI_LINETRANSPOSE", 2339, &[(true, false, false, b'T')]),
    ("SCI_LINEDUPLICATE", 2404, &[]),
    ("SCI_CANCEL", 2325, &[(false, false, false, 0x1B)]),
    ("SCI_SWAPMAINANCHORCARET", 2607, &[]),
    ("SCI_ROTATESELECTION", 2606, &[]),
    ("SCI_SCROLLTOSTART", 2628, &[]),
    ("SCI_SCROLLTOEND", 2629, &[]),
];

fn shortcut_of(ctrl: bool, alt: bool, shift: bool, vk: u8) -> Option<KeyboardShortcut> {
    Some(KeyboardShortcut::new(
        modifiers(ctrl, alt, shift),
        key_of_vk(vk)?,
    ))
}

pub fn scintilla_defaults(index: usize) -> Vec<KeyboardShortcut> {
    SCINTILLA_KEYS[index]
        .2
        .iter()
        .filter_map(|&(c, a, s, vk)| shortcut_of(c, a, s, vk))
        .collect()
}

/// What a key given to a Scintilla command does.
#[derive(Debug, Clone, Copy)]
enum Target {
    /// The same as this key, which the editor knows.
    Key(KeyboardShortcut),
    /// A menu command that does the same.
    Command(i32),
    /// Nothing: a default key taken away.
    Nothing,
}

/// Scintilla commands done by a menu command or another key: the clipboard
/// ones (the editor sees them as clipboard events, not keys) and those
/// without a default key.
fn equivalent(index: usize) -> Option<Target> {
    let command = |name: &str| resources::command_id(name).map(Target::Command);
    let key = |m: Modifiers, k: Key| Some(Target::Key(KeyboardShortcut::new(m, k)));
    match SCINTILLA_KEYS[index].0 {
        "SCI_CUT" => command("IDM_EDIT_CUT"),
        "SCI_COPY" => command("IDM_EDIT_COPY"),
        "SCI_PASTE" => command("IDM_EDIT_PASTE"),
        "SCI_CLEARALL" | "SCI_SELECTALL" => command("IDM_EDIT_SELECTALL"),
        "SCI_LINESJOIN" => command("IDM_EDIT_JOIN_LINES"),
        "SCI_LINEDUPLICATE" => command("IDM_EDIT_DUP_LINE"),
        "SCI_HOME" | "SCI_VCHOME" | "SCI_HOMEWRAP" | "SCI_VCHOMEDISPLAY" => {
            key(Modifiers::NONE, Key::Home)
        }
        "SCI_HOMEEXTEND"
        | "SCI_VCHOMEEXTEND"
        | "SCI_HOMEWRAPEXTEND"
        | "SCI_HOMEDISPLAYEXTEND"
        | "SCI_VCHOMEDISPLAYEXTEND" => key(Modifiers::SHIFT, Key::Home),
        "SCI_HOMERECTEXTEND" => key(Modifiers::SHIFT | Modifiers::ALT, Key::Home),
        "SCI_LINEEND" => key(Modifiers::NONE, Key::End),
        "SCI_LINEENDEXTEND" | "SCI_LINEENDDISPLAYEXTEND" => key(Modifiers::SHIFT, Key::End),
        "SCI_WORDLEFTEND" => key(Modifiers::CTRL, Key::ArrowLeft),
        "SCI_WORDLEFTENDEXTEND" => key(Modifiers::CTRL | Modifiers::SHIFT, Key::ArrowLeft),
        "SCI_WORDRIGHTEND" => key(Modifiers::CTRL, Key::ArrowRight),
        "SCI_WORDRIGHTENDEXTEND" => key(Modifiers::CTRL | Modifiers::SHIFT, Key::ArrowRight),
        "SCI_STUTTEREDPAGEUP" => key(Modifiers::NONE, Key::PageUp),
        "SCI_STUTTEREDPAGEUPEXTEND" => key(Modifiers::SHIFT, Key::PageUp),
        "SCI_STUTTEREDPAGEDOWN" => key(Modifiers::NONE, Key::PageDown),
        "SCI_STUTTEREDPAGEDOWNEXTEND" => key(Modifiers::SHIFT, Key::PageDown),
        "SCI_DELETEBACKNOTLINE" => key(Modifiers::NONE, Key::Backspace),
        "SCI_DELWORDRIGHTEND" => key(Modifiers::CTRL, Key::Delete),
        "SCI_SCROLLTOSTART" => key(Modifiers::CTRL, Key::Home),
        "SCI_SCROLLTOEND" => key(Modifiers::CTRL, Key::End),
        _ => None,
    }
}

/// The keys of the Scintilla commands, as the Shortcut Mapper changed them.
#[derive(Debug, Clone, Default)]
pub struct ScintillaKeys {
    /// Per command of [`SCINTILLA_KEYS`]: its keys, when they differ from
    /// the defaults.
    pub changed: std::collections::BTreeMap<usize, Vec<KeyboardShortcut>>,
}

impl ScintillaKeys {
    pub fn keys(&self, index: usize) -> Vec<KeyboardShortcut> {
        self.changed
            .get(&index)
            .cloned()
            .unwrap_or_else(|| scintilla_defaults(index))
    }

    /// Rewrites the key presses of this frame: a key given to a Scintilla
    /// command becomes the command's default key, which the editor knows;
    /// a default key taken away from its command does nothing, unless a
    /// menu command has it now (`taken`: the menu shortcuts).
    pub fn translate(
        &self,
        events: &mut Vec<egui::Event>,
        taken: &[(KeyboardShortcut, i32)],
    ) -> Vec<i32> {
        let mut commands = Vec::new();
        if self.changed.is_empty() {
            return commands;
        }
        let mut map: Vec<(KeyboardShortcut, Target)> = Vec::new();
        for (&i, keys) in &self.changed {
            let defaults = scintilla_defaults(i);
            for d in &defaults {
                if !keys.contains(d) && !taken.iter().any(|(s, _)| s == d) {
                    map.push((*d, Target::Nothing));
                }
            }
            let target = match equivalent(i) {
                Some(t) => t,
                None => match defaults.first() {
                    Some(first) => Target::Key(*first),
                    None => continue,
                },
            };
            for k in keys {
                if !defaults.contains(k) {
                    map.push((*k, target));
                }
            }
        }
        events.retain_mut(|e| {
            let egui::Event::Key {
                key,
                physical_key,
                modifiers,
                pressed,
                ..
            } = e
            else {
                return true;
            };
            // Ctrl+Shift+1 comes as Ctrl+Shift+!
            let shifted = press::known(*key, *physical_key).filter(|_| modifiers.shift);
            let found = map.iter().find(|(from, _)| {
                (from.logical_key == *key || shifted == Some(from.logical_key))
                    && mac::held(*modifiers, from, false)
                    && from.modifiers.alt == modifiers.alt
                    && from.modifiers.shift == modifiers.shift
            });
            match found {
                Some((_, Target::Key(to))) => {
                    *key = to.logical_key;
                    *modifiers = to.modifiers;
                    true
                }
                Some((_, Target::Command(id))) => {
                    if *pressed {
                        commands.push(*id);
                    }
                    false
                }
                Some((_, Target::Nothing)) => false,
                None => true,
            }
        });
        commands
    }
}

// ----- shortcuts.xml -----------------------------------------------------------

/// What a shortcuts.xml holds.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Parsed {
    /// Menu commands whose shortcut differs from the default (None: no key).
    pub internal: Vec<(i32, Option<KeyboardShortcut>)>,
    pub macros: Vec<(String, Option<KeyboardShortcut>, Vec<Step>)>,
    pub user: Vec<(String, Option<KeyboardShortcut>, String)>,
    /// The scripts of Plugins > Lua Scripts that have a key, by name.
    pub scripts: Vec<(String, KeyboardShortcut)>,
    /// Scintilla commands (by message number) and their keys.
    pub scintilla: Vec<(u32, Vec<KeyboardShortcut>)>,
    /// The keys that apply in one place only (NotepadEX's own).
    pub places: Vec<places::Stored>,
}

fn yes(v: Option<&str>) -> bool {
    v == Some("yes")
}

fn key_attrs(node: roxmltree::Node) -> Option<KeyboardShortcut> {
    let vk: u8 = node.attribute("Key")?.parse().ok()?;
    if vk == 0 {
        return None;
    }
    shortcut_of(
        yes(node.attribute("Ctrl")),
        yes(node.attribute("Alt")),
        yes(node.attribute("Shift")),
        vk,
    )
}

fn attrs_of(s: Option<&KeyboardShortcut>) -> String {
    let (c, a, sh, vk) = match s {
        Some(s) => (
            s.modifiers.ctrl || s.modifiers.command,
            s.modifiers.alt,
            s.modifiers.shift,
            vk_of_key(s.logical_key).unwrap_or(0),
        ),
        None => (false, false, false, 0),
    };
    let yn = |b: bool| if b { "yes" } else { "no" };
    format!(
        "Ctrl=\"{}\" Alt=\"{}\" Shift=\"{}\" Key=\"{vk}\"",
        yn(c),
        yn(a),
        yn(sh)
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        // a plain one would be read as a space
        .replace('\t', "&#x09;")
        .replace('\n', "&#x0A;")
        .replace('\r', "&#x0D;")
        .replace(|c| !crate::good_copies::fits_xml(c), "")
}

/// The Scintilla messages that stand for keys in a recorded macro.
const MACRO_KEYS: &[(u32, Key, bool, bool)] = &[
    // message, key, ctrl, shift
    (2300, Key::ArrowDown, false, false),
    (2301, Key::ArrowDown, false, true),
    (2302, Key::ArrowUp, false, false),
    (2303, Key::ArrowUp, false, true),
    (2304, Key::ArrowLeft, false, false),
    (2305, Key::ArrowLeft, false, true),
    (2306, Key::ArrowRight, false, false),
    (2307, Key::ArrowRight, false, true),
    (2308, Key::ArrowLeft, true, false),
    (2309, Key::ArrowLeft, true, true),
    (2310, Key::ArrowRight, true, false),
    (2311, Key::ArrowRight, true, true),
    (2312, Key::Home, false, false),
    (2313, Key::Home, false, true),
    (2314, Key::End, false, false),
    (2315, Key::End, false, true),
    (2316, Key::Home, true, false),
    (2317, Key::Home, true, true),
    (2318, Key::End, true, false),
    (2319, Key::End, true, true),
    (2320, Key::PageUp, false, false),
    (2321, Key::PageUp, false, true),
    (2322, Key::PageDown, false, false),
    (2323, Key::PageDown, false, true),
    (2324, Key::Insert, false, false),
    (2325, Key::Escape, false, false),
    (2326, Key::Backspace, false, false),
    (2327, Key::Tab, false, false),
    (2328, Key::Tab, false, true),
    (2329, Key::Enter, false, false),
    (2331, Key::Home, false, false),
    (2332, Key::Home, false, true),
    (2335, Key::Backspace, true, false),
    (2336, Key::Delete, true, false),
    (2180, Key::Delete, false, false),
];

/// A macro step as Notepad++ writes it: type, message, wParam, lParam,
/// sParam. A search is several of them.
fn step_actions(step: &Step) -> Vec<(u8, u32, i64, i64, String)> {
    vec![match step {
        Step::Find(f) => {
            return find_macro::actions(f)
                .into_iter()
                .map(|(m, l, s)| (find_macro::ACTION_TYPE, m, 0, l, s.to_string()))
                .collect()
        }
        Step::Command(id) => (2, 0, *id as i64, 0, String::new()),
        Step::Text(t) | Step::Paste(t) => (1, 2170, 0, 0, t.clone()),
        Step::Cut => (0, 2177, 0, 0, String::new()),
        Step::Key(key, m) => {
            let found = MACRO_KEYS.iter().find(|(_, k, c, s)| {
                k == key && *c == (m.ctrl || m.command) && *s == m.shift && !m.alt
            });
            match found {
                Some((msg, ..)) => (0, *msg, 0, 0, String::new()),
                // a key Scintilla has no message for: NotepadEX's own type
                None => {
                    let vk = vk_of_key(*key).unwrap_or(0) as i64;
                    let mods =
                        (m.ctrl || m.command) as i64 | (m.alt as i64) << 1 | (m.shift as i64) << 2;
                    (9, 0, vk, mods, String::new())
                }
            }
        }
    }]
}

fn action_step(kind: u8, message: u32, w: i64, l: i64, s: &str) -> Option<Step> {
    match (kind, message) {
        (2, _) => Some(Step::Command(w as i32)),
        (1, 2170) | (1, 2001) => Some(Step::Text(s.to_string())),
        (0, 2177) => Some(Step::Cut),
        (9, _) => {
            let key = key_of_vk(w as u8)?;
            Some(Step::Key(
                key,
                modifiers(l & 1 != 0, l & 2 != 0, l & 4 != 0),
            ))
        }
        (_, msg) => MACRO_KEYS
            .iter()
            .find(|(m, ..)| *m == msg)
            .map(|&(_, k, c, sh)| Step::Key(k, modifiers(c, false, sh))),
    }
}

pub fn parse(xml: &str) -> Result<Parsed, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if root.tag_name().name() != "NotepadPlus" {
        return Err("the root element is not <NotepadPlus>".into());
    }
    let mut out = Parsed::default();
    for section in root.children().filter(|n| n.is_element()) {
        for node in section.children().filter(|n| n.is_element()) {
            match (section.tag_name().name(), node.tag_name().name()) {
                ("InternalCommands", "Shortcut") => {
                    if let Some(id) = node.attribute("id").and_then(|v| v.parse().ok()) {
                        out.internal.push((id, key_attrs(node)));
                    }
                }
                ("Macros", "Macro") => {
                    let name = node.attribute("name").unwrap_or_default().to_string();
                    let mut search = find_macro::Reader::default();
                    let steps = node
                        .children()
                        .filter(|a| a.has_tag_name("Action"))
                        .filter_map(|a| {
                            let n = |k: &str| a.attribute(k).and_then(|v| v.parse().ok());
                            let kind = n("type").unwrap_or(0) as u8;
                            let message = n("message").unwrap_or(0) as u32;
                            let (w, l) = (n("wParam").unwrap_or(0), n("lParam").unwrap_or(0));
                            let s = a.attribute("sParam").unwrap_or_default();
                            if kind == find_macro::ACTION_TYPE {
                                return search.read(message, l, s).map(Step::Find);
                            }
                            action_step(kind, message, w, l, s)
                        })
                        .collect();
                    out.macros.push((name, key_attrs(node), steps));
                }
                ("UserDefinedCommands", "Command") => {
                    out.user.push((
                        node.attribute("name").unwrap_or_default().to_string(),
                        key_attrs(node),
                        node.text().unwrap_or_default().trim().to_string(),
                    ));
                }
                ("PluginCommands", "PluginCommand")
                    if node.attribute("moduleName") == Some(SCRIPT_MODULE) =>
                {
                    if let (Some(name), Some(key)) = (node.attribute("script"), key_attrs(node)) {
                        out.scripts.push((name.to_string(), key));
                    }
                }
                ("ScintillaKeys", "ScintKey") => {
                    let Some(id) = node.attribute("ScintID").and_then(|v| v.parse().ok()) else {
                        continue;
                    };
                    let mut keys: Vec<KeyboardShortcut> = key_attrs(node).into_iter().collect();
                    for next in node.children().filter(|n| n.has_tag_name("NextKey")) {
                        keys.extend(key_attrs(next));
                    }
                    out.scintilla.push((id, keys));
                }
                (places::SECTION, places::ELEMENT) => {
                    out.places.extend(places::Stored::read(node));
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

pub fn write(p: &Parsed) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n");
    s += "    <InternalCommands>\n";
    for (id, key) in &p.internal {
        s += &format!(
            "        <Shortcut id=\"{id}\" {} />\n",
            attrs_of(key.as_ref())
        );
    }
    s += "    </InternalCommands>\n    <Macros>\n";
    for (name, key, steps) in &p.macros {
        s += &format!(
            "        <Macro name=\"{}\" {}>\n",
            escape(name),
            attrs_of(key.as_ref())
        );
        for step in steps {
            for (t, m, w, l, sp) in step_actions(step) {
                s += &format!(
                    "            <Action type=\"{t}\" message=\"{m}\" wParam=\"{w}\" lParam=\"{l}\" sParam=\"{}\" />\n",
                    escape(&sp)
                );
            }
        }
        s += "        </Macro>\n";
    }
    s += "    </Macros>\n    <UserDefinedCommands>\n";
    for (name, key, command) in &p.user {
        s += &format!(
            "        <Command name=\"{}\" {}>{}</Command>\n",
            escape(name),
            attrs_of(key.as_ref()),
            escape(command)
        );
    }
    s += "    </UserDefinedCommands>\n";
    if p.scripts.is_empty() {
        s += "    <PluginCommands />\n";
    } else {
        s += "    <PluginCommands>\n";
        for (name, key) in &p.scripts {
            s += &format!(
                "        <PluginCommand moduleName=\"{SCRIPT_MODULE}\" script=\"{}\" {} />\n",
                escape(name),
                attrs_of(Some(key))
            );
        }
        s += "    </PluginCommands>\n";
    }
    s += "    <ScintillaKeys>\n";
    for (id, keys) in &p.scintilla {
        let first = keys.first();
        s += &format!(
            "        <ScintKey ScintID=\"{id}\" menuCmdID=\"0\" {}",
            attrs_of(first)
        );
        if keys.len() > 1 {
            s += ">\n";
            for k in &keys[1..] {
                s += &format!("            <NextKey {} />\n", attrs_of(Some(k)));
            }
            s += "        </ScintKey>\n";
        } else {
            s += " />\n";
        }
    }
    s += "    </ScintillaKeys>\n";
    if !p.places.is_empty() {
        s += &format!("    <{}>\n", places::SECTION);
        for b in &p.places {
            s += &b.write();
        }
        s += &format!("    </{}>\n", places::SECTION);
    }
    s += "</NotepadPlus>\n";
    s
}

// ----- the app's shortcuts -------------------------------------------------------

/// The menu commands that have a shortcut by default, as KEY_DEFS lists
/// them: id, default key, the Shortcut Mapper's name.
pub fn menu_commands() -> Vec<(i32, Option<KeyboardShortcut>, String)> {
    let mut titles = std::collections::HashMap::new();
    collect(&resources::menu("IDR_M30_MENU").items, &mut titles, "");
    let mut out = Vec::new();
    for (vk, command, ctrl, alt, shift, name) in crate::tables::KEY_DEFS {
        let Some(id) = resources::command_id(command) else {
            continue;
        };
        // its key is the command palette's here (App::new)
        let key = crate::app::vk_name_to_key(vk)
            .filter(|_| *command != "IDM_MACRO_PLAYBACKRECORDEDMACRO")
            .map(|k| KeyboardShortcut::new(modifiers(*ctrl, *alt, *shift), k));
        let name = name
            .map(str::to_string)
            .or_else(|| titles.get(&id).map(|(t, _)| t.clone()))
            .unwrap_or_else(|| command.to_string());
        out.push((id, key, name));
    }
    let known: std::collections::HashSet<i32> = out.iter().map(|c| c.0).collect();
    for (id, key, name, _) in extra_commands() {
        if !known.contains(&id) {
            out.push((id, key, name));
        }
    }
    out
}

/// The commands beyond Notepad++ (agent, Git, terminal, language servers,
/// formatters...): id, default key, name, category, as the command palette
/// names them ("Category: Name").
pub fn extra_commands() -> Vec<(i32, Option<KeyboardShortcut>, String, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for e in crate::app::palette_extras() {
        let crate::palette::Action::Command(id) = e.action else {
            continue;
        };
        // Notepad++'s own commands (also in the context menus) are in KEY_DEFS
        if id < 900_000 || !seen.insert(id) {
            continue;
        }
        let (category, name) = e.label.split_once(": ").unwrap_or(("", e.label.as_str()));
        #[cfg(not(target_arch = "wasm32"))]
        let dictation = crate::dictation::default_key(id).or_else(|| crate::away::default_key(id));
        #[cfg(target_arch = "wasm32")]
        let dictation = None;
        out.push((
            id,
            crate::agent::default_key(id)
                .or(dictation)
                .or_else(|| crate::navigation::default_key(id))
                .or_else(|| crate::notes::default_key(id))
                .or_else(|| crate::help::default_key(id))
                .or_else(|| crate::todo::default_key(id))
                .or_else(|| crate::live_markdown::default_key(id))
                .or_else(|| crate::ai_complete::default_key(id))
                .or_else(|| crate::repl::default_key(id))
                .or_else(|| crate::hex_view::default_key(id))
                .or_else(|| crate::pdf_view::default_key(id))
                .or_else(|| crate::zen::default_key(id))
                .or_else(|| crate::panel_keys::default_key(id))
                .or_else(|| crate::interface_zoom::default_key(id)),
            name.to_string(),
            category.to_string(),
        ));
    }
    out
}

/// The top menu (category) of every command, for the Shortcut Mapper.
pub fn categories() -> std::collections::HashMap<i32, String> {
    let mut titles = std::collections::HashMap::new();
    collect(&resources::menu("IDR_M30_MENU").items, &mut titles, "");
    let mut out: std::collections::HashMap<i32, String> =
        titles.into_iter().map(|(id, (_, c))| (id, c)).collect();
    for (id, _, _, category) in extra_commands() {
        out.entry(id).or_insert(category);
    }
    out
}

fn collect(
    items: &[MenuItem],
    out: &mut std::collections::HashMap<i32, (String, String)>,
    category: &str,
) {
    for item in items {
        match item {
            MenuItem::Item { text, id, .. } => {
                out.entry(*id).or_insert_with(|| {
                    (
                        strip_mnemonic(crate::native_lang::english_name(text))
                            .trim_end_matches("...")
                            .to_string(),
                        category.to_string(),
                    )
                });
            }
            MenuItem::Popup { text, items } => {
                let c = if category.is_empty() {
                    strip_mnemonic(crate::native_lang::english_name(text))
                } else {
                    category.to_string()
                };
                collect(items, out, &c)
            }
            MenuItem::Separator => {}
        }
    }
}

/// The key of a command, if it has one.
pub fn key_of(app: &App, id: i32) -> Option<KeyboardShortcut> {
    app.shortcuts
        .iter()
        .find(|(_, i)| *i == id)
        .map(|(s, _)| *s)
}

/// Gives a command a key, or takes its key away.
pub fn set_key(app: &mut App, id: i32, key: Option<KeyboardShortcut>) {
    app.shortcuts.retain(|(_, i)| *i != id);
    match key {
        Some(k) => app.bind_shortcut(k, id, label(&k)),
        None => {
            app.shortcut_text.remove(&id);
        }
    }
    // the most specific shortcuts first, so Ctrl+Shift+S wins over Ctrl+S
    app.shortcuts.sort_by_key(|(s, _)| {
        std::cmp::Reverse(s.modifiers.alt as u8 + s.modifiers.ctrl as u8 + s.modifiers.shift as u8)
    });
}

/// The state of the app as a shortcuts.xml.
pub fn current(app: &App) -> Parsed {
    let mut p = Parsed::default();
    for (id, default, _) in menu_commands() {
        let now = key_of(app, id);
        let shown = app.shortcut_text.contains_key(&id);
        // cut/copy/paste keep their keys in the editor, without a binding
        if now != default && !(now.is_none() && shown) {
            p.internal.push((id, now));
        }
    }
    for (i, (name, steps)) in app.macros.saved.iter().enumerate() {
        p.macros.push((
            name.clone(),
            key_of(app, ID_MACRO + i as i32),
            steps.clone(),
        ));
    }
    for (i, (name, command)) in app.user_commands.iter().enumerate() {
        p.user.push((
            name.clone(),
            key_of(app, ID_USER_CMD + i as i32),
            command.clone(),
        ));
    }
    for (id, name) in app.scripts.entries() {
        if let Some(key) = key_of(app, id) {
            p.scripts.push((name, key));
        }
    }
    for (&i, keys) in &app.scintilla_keys.changed {
        p.scintilla.push((SCINTILLA_KEYS[i].1, keys.clone()));
    }
    p.places = places::stored(app);
    p
}

/// Writes shortcuts.xml.
pub fn save(app: &App) {
    let xml = write(&current(app));
    if let Err(e) = crate::app::write_config(FILE, &xml) {
        eprintln!("{FILE}: {e}");
        crate::good_copies::note(format!("The shortcuts and macros were not saved: {e}"));
    }
}

/// The macro Notepad++ comes with.
fn default_macros() -> Vec<(String, Option<KeyboardShortcut>, Vec<Step>)> {
    vec![(
        "Trim Trailing Space and Save".into(),
        Some(KeyboardShortcut::new(
            Modifiers::ALT | Modifiers::SHIFT,
            Key::S,
        )),
        vec![
            Step::Command(cmd::IDM_EDIT_TRIMTRAILING),
            Step::Command(cmd::IDM_FILE_SAVE),
        ],
    )]
}

/// At start: shortcuts.xml if there is one, Notepad++'s defaults if not.
pub fn load(app: &mut App) {
    let parsed = crate::good_copies::read_config(FILE).and_then(|x| parse(&x).ok());
    let parsed = parsed.unwrap_or_else(|| Parsed {
        macros: default_macros(),
        user: crate::dialog_ops::DEFAULT_USER_COMMANDS
            .iter()
            .map(|(n, c, k)| {
                (
                    n.to_string(),
                    Some(KeyboardShortcut::new(Modifiers::ALT, *k)),
                    c.to_string(),
                )
            })
            .collect(),
        ..Default::default()
    });
    apply(app, parsed);
}

/// Another shortcuts.xml took the place of the one the window has: the
/// default keys first, then what the file changes.
pub fn reload(app: &mut App) {
    let defaults: std::collections::HashMap<i32, Option<KeyboardShortcut>> = menu_commands()
        .into_iter()
        .map(|(id, key, _)| (id, key))
        .collect();
    for (id, _) in current(app).internal {
        set_key(app, id, defaults.get(&id).copied().flatten());
    }
    load(app);
}

/// Takes the shortcuts, macros and Run commands of a shortcuts.xml.
pub fn apply(app: &mut App, p: Parsed) {
    for (id, key) in p.internal {
        set_key(app, id, key);
    }
    for i in 0..app.macros.saved.len() {
        set_key(app, ID_MACRO + i as i32, None);
    }
    for i in 0..app.user_commands.len() {
        set_key(app, ID_USER_CMD + i as i32, None);
    }
    for (id, _) in app.scripts.entries() {
        set_key(app, id, None);
    }
    app.macros.saved.clear();
    app.user_commands.clear();
    for (i, (name, key, steps)) in p.macros.into_iter().enumerate() {
        app.macros.saved.push((name, steps));
        set_key(app, ID_MACRO + i as i32, key);
    }
    for (i, (name, key, command)) in p.user.into_iter().enumerate() {
        app.user_commands.push((name, command));
        set_key(app, ID_USER_CMD + i as i32, key);
    }
    for (name, key) in p.scripts {
        if let Some(id) = app.scripts.id_of(&name) {
            set_key(app, id, Some(key));
        }
    }
    app.scintilla_keys = ScintillaKeys::default();
    for (msg, keys) in p.scintilla {
        if let Some(i) = SCINTILLA_KEYS.iter().position(|(_, m, _)| *m == msg) {
            if keys != scintilla_defaults(i) {
                app.scintilla_keys.changed.insert(i, keys);
            }
        }
    }
    places::take(app, p.places);
}

/// Run > Validate shortcuts.xml: what is wrong in the file, if anything.
pub fn validate(xml: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let doc = match roxmltree::Document::parse(xml) {
        Ok(d) => d,
        Err(e) => return vec![format!("The file is not valid XML: {e}")],
    };
    let root = doc.root_element();
    if root.tag_name().name() != "NotepadPlus" {
        problems.push("The root element must be <NotepadPlus>.".into());
        return problems;
    }
    let known: std::collections::HashSet<i32> = menu_commands().iter().map(|c| c.0).collect();
    let mut seen: std::collections::HashMap<String, String> = Default::default();
    let mut check_key = |node: roxmltree::Node, what: String, problems: &mut Vec<String>| {
        // a key in one place is another than the same key everywhere
        let place = match node.attribute("when") {
            Some(w) => Scope::parse(w).ok(),
            None => node
                .attribute("place")
                .and_then(Place::from_id)
                .map(Scope::Place),
        };
        let place = place
            .filter(|_| node.has_tag_name(places::ELEMENT))
            .map(|p| format!(" ({})", p.title()))
            .unwrap_or_default();
        for attr in ["Ctrl", "Alt", "Shift"] {
            if let Some(v) = node.attribute(attr) {
                if v != "yes" && v != "no" {
                    problems.push(format!("{what}: {attr}=\"{v}\" must be \"yes\" or \"no\"."));
                }
            }
        }
        match node.attribute("Key").map(|k| k.parse::<u8>()) {
            None => problems.push(format!("{what}: the Key attribute is missing.")),
            Some(Err(_)) => problems.push(format!("{what}: Key is not a key code.")),
            Some(Ok(0)) => {}
            Some(Ok(vk)) if key_of_vk(vk).is_none() => {
                problems.push(format!("{what}: key code {vk} is not supported."))
            }
            Some(Ok(_)) => {
                if let Some(k) = key_attrs(node) {
                    let l = label(&k) + &place;
                    if let Some(other) = seen.insert(l.clone(), what.clone()) {
                        problems.push(format!("{what}: {l} is also the shortcut of {other}."));
                    }
                }
            }
        }
    };
    for section in root.children().filter(|n| n.is_element()) {
        let sname = section.tag_name().name();
        if !matches!(
            sname,
            "InternalCommands"
                | "Macros"
                | "UserDefinedCommands"
                | "PluginCommands"
                | "ScintillaKeys"
                | places::SECTION
        ) {
            problems.push(crate::said!("Unknown section <{sname}>."));
            continue;
        }
        for node in section.children().filter(|n| n.is_element()) {
            let line = doc.text_pos_at(node.range().start).row;
            match (sname, node.tag_name().name()) {
                ("InternalCommands", "Shortcut") => {
                    let id = node.attribute("id").and_then(|v| v.parse::<i32>().ok());
                    match id {
                        Some(id) if known.contains(&id) => check_key(
                            node,
                            crate::said!("Line {line}: command {id}"),
                            &mut problems,
                        ),
                        Some(id) => {
                            problems.push(format!("Line {line}: {id} is not a menu command."))
                        }
                        None => problems.push(format!("Line {line}: the id attribute is missing.")),
                    }
                }
                ("Macros", "Macro") | ("UserDefinedCommands", "Command") => {
                    let name = node.attribute("name").unwrap_or_default();
                    if name.is_empty() {
                        problems.push(format!("Line {line}: the name attribute is empty."));
                    }
                    check_key(node, crate::said!("Line {line}: \"{name}\""), &mut problems);
                    if sname == "UserDefinedCommands" && node.text().unwrap_or("").trim().is_empty()
                    {
                        problems.push(format!("Line {line}: \"{name}\" has no command."));
                    }
                }
                ("PluginCommands", "PluginCommand") => {
                    if let Some(name) = node.attribute("script") {
                        check_key(node, crate::said!("Line {line}: \"{name}\""), &mut problems);
                    }
                }
                ("ScintillaKeys", "ScintKey") => {
                    let id = node
                        .attribute("ScintID")
                        .and_then(|v| v.parse::<u32>().ok());
                    if !id.is_some_and(|id| SCINTILLA_KEYS.iter().any(|(_, m, _)| *m == id)) {
                        problems.push(format!("Line {line}: unknown ScintID."));
                    }
                    check_key(node, format!("Line {line}: Scintilla key"), &mut problems);
                }
                (places::SECTION, places::ELEMENT) => {
                    if let Some(w) = node.attribute("when") {
                        let wrong = match When::parse(w) {
                            Ok(w) => w.unknown(),
                            Err(e) => Some(e),
                        };
                        if let Some(e) = wrong {
                            problems.push(crate::said!("Line {line}: when=\"{w}\": {e}"));
                        }
                    } else if node.attribute("place").and_then(Place::from_id).is_none() {
                        problems.push(format!(
                            "Line {line}: place must be one of {}.",
                            Place::ALL.map(Place::id).join(", ")
                        ));
                    }
                    let command = ["id", "macro", "run", "script"]
                        .iter()
                        .find_map(|a| node.attribute(*a));
                    match command {
                        Some(c) => {
                            check_key(node, crate::said!("Line {line}: \"{c}\""), &mut problems)
                        }
                        None => problems.push(format!("Line {line}: no command is named.")),
                    }
                }
                (_, tag) => problems.push(format!("Line {line}: unexpected <{tag}> in <{sname}>.")),
            }
        }
    }
    problems
}

pub fn run_validate(app: &mut App) {
    match crate::app::read_config(FILE) {
        None => app.dialogs.message(
            "Validate shortcuts.xml",
            "There is no shortcuts.xml yet: the shortcuts are NotepadEX's defaults.",
        ),
        Some(xml) => {
            let problems = validate(&xml);
            if problems.is_empty() {
                app.dialogs
                    .message("Validate shortcuts.xml", "shortcuts.xml is valid.");
            } else {
                app.dialogs.message(
                    "Validate shortcuts.xml",
                    format!("shortcuts.xml has problems:\n\n{}", problems.join("\n")),
                );
            }
        }
    }
}

// ----- Shortcut Mapper -----------------------------------------------------------

pub const MAPPER: &str = "IDD_SHORTCUTMAPPER_DLG";
pub const EDIT_KEY: &str = "IDD_SHORTCUT_DLG";
pub const EDIT_SCINT: &str = "IDD_SHORTCUTSCINT_DLG";
const TABS: &str = "IDC_BABYGRID_TABBAR";
pub const GRID: &str = "#grid";
/// The tab of the plugins' commands: the scripts are there.
pub const PLUGIN_TAB: usize = 3;
const TAB_NAMES: [&str; 5] = [
    "Main menu",
    "Macros",
    "Run commands",
    "Plugin commands",
    "Scintilla commands",
];

/// The Shortcut Mapper's template, with the grid that Notepad++ makes at
/// run time between the tabs and the information box.
pub fn mapper_template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut d = resources::dialog(MAPPER).clone();
        // from under the tabs (and the filter, when it is above) to the
        // description
        let info = d.control("IDC_BABYGRID_INFO").cloned();
        let (x, y, w, h) = match info {
            Some(info) => {
                let top = d
                    .controls
                    .iter()
                    .filter(|c| c.y < info.y && c.id_name != "IDC_BABYGRID_INFO")
                    .map(|c| c.y + c.h)
                    .max()
                    .unwrap_or(0)
                    + 4;
                (info.x, top, info.w, info.y - 4 - top)
            }
            None => (4, 20, 442, 260),
        };
        d.controls.push(nex_rc::Control {
            kind: nex_rc::ControlKind::Custom,
            class: "SysListView32".into(),
            text: String::new(),
            id_name: GRID.into(),
            id: 0,
            x,
            y,
            w,
            h,
            styles: vec!["LVS_REPORT".into(), "LVS_SINGLESEL".into()],
            not_styles: Vec::new(),
            ex_styles: Vec::new(),
        });
        d
    })
}

/// Notepad++'s Shortcut dialog with rows for the place the key works in and
/// for a condition.
pub fn key_template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        const ROW: i32 = 18;
        const ROWS: i32 = 3 * ROW + 2;
        let mut d = resources::dialog(EDIT_KEY).clone();
        let top = d.control("IDOK").map_or(66, |c| c.y);
        let (label, list) = match (d.control("IDC_NAME_STATIC"), d.control("IDC_NAME_EDIT")) {
            (Some(l), Some(e)) => ((l.x, l.w), (e.x, e.w)),
            _ => ((10, 43), (56, 118)),
        };
        for c in d.controls.iter_mut().filter(|c| c.y >= top) {
            c.y += ROWS;
        }
        d.h += ROWS;
        let control =
            |kind, id: &str, text: &str, (x, w): (i32, i32), y, styles: &[&str]| nex_rc::Control {
                kind,
                class: String::new(),
                text: text.into(),
                id_name: id.into(),
                id: 0,
                x,
                y,
                w,
                h: match kind {
                    nex_rc::ControlKind::ComboBox => 120,
                    nex_rc::ControlKind::Edit => 12,
                    _ => 8,
                },
                styles: styles.iter().map(|s| s.to_string()).collect(),
                not_styles: Vec::new(),
                ex_styles: Vec::new(),
            };
        d.controls.push(control(
            nex_rc::ControlKind::Text,
            "IDC_KEY_PLACE_STATIC",
            "&Works in:",
            label,
            top + 1,
            &["SS_RIGHT"],
        ));
        d.controls.push(control(
            nex_rc::ControlKind::ComboBox,
            PLACE_COMBO,
            "",
            list,
            top - 1,
            &["CBS_DROPDOWNLIST", "WS_VSCROLL", "WS_TABSTOP"],
        ));
        d.controls.push(control(
            nex_rc::ControlKind::Text,
            "IDC_KEY_WHEN_STATIC",
            "C&ondition:",
            label,
            top + ROW + 1,
            &["SS_RIGHT"],
        ));
        d.controls.push(control(
            nex_rc::ControlKind::Edit,
            WHEN_EDIT,
            "",
            list,
            top + ROW - 1,
            &["ES_AUTOHSCROLL", "WS_TABSTOP"],
        ));
        d.controls.push(control(
            nex_rc::ControlKind::Text,
            "IDC_KEY_WHEN_ADD_STATIC",
            "A&dd:",
            label,
            top + 2 * ROW + 1,
            &["SS_RIGHT"],
        ));
        d.controls.push(control(
            nex_rc::ControlKind::ComboBox,
            WHEN_COMBO,
            "",
            list,
            top + 2 * ROW - 1,
            &["CBS_DROPDOWNLIST", "WS_VSCROLL", "WS_TABSTOP"],
        ));
        // what is wrong with the condition, where the warnings are
        if let Some(note) = d.control("IDC_CONFLICT_STATIC").cloned() {
            d.controls.push(nex_rc::Control {
                text: String::new(),
                id_name: WHEN_NOTE.into(),
                ..note
            });
        }
        press::add_field(&mut d);
        d
    })
}

/// Opens the Shortcut Mapper on a tab (Settings > Shortcut Mapper opens
/// the first, Macro and Run menus their own).
pub fn open_mapper(app: &mut App, tab: usize) {
    let s = app.dialogs.open_generic(MAPPER);
    *s = DialogState::default();
    s.set_items(TABS, &TAB_NAMES);
    s.selected.insert(TABS.into(), tab);
    fill(app);
}

/// One row of the grid: name, shortcut text, category, and what it is.
#[derive(Clone)]
struct Row {
    name: String,
    keys: String,
    category: String,
    what: Entry,
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Menu(i32),
    Macro(usize),
    User(usize),
    Scint(usize),
    /// A script of Plugins > Lua Scripts, by its command.
    Script(i32),
    /// A command of a NotepadEX plugin, by number.
    Plugin(i32),
}

/// The keys of a command as the grid shows them, the ones that apply in
/// one place behind `everywhere`: "Ctrl+N, Ctrl+T (Terminal)".
fn keys_text(app: &App, id: i32, everywhere: Option<String>) -> String {
    let own = app.place_keys.iter().filter(|b| b.id == id);
    let own = own.map(|b| format!("{} ({})", label(&b.key), b.place.title()));
    everywhere
        .into_iter()
        .chain(own)
        .collect::<Vec<_>>()
        .join(", ")
}

fn key_text(app: &App, id: i32) -> String {
    keys_text(app, id, key_of(app, id).map(|k| label(&k)))
}

fn rows(app: &App, tab: usize) -> Vec<Row> {
    match tab {
        0 => {
            let cats = categories();
            menu_commands()
                .into_iter()
                .map(|(id, _, name)| Row {
                    name,
                    keys: keys_text(app, id, app.shortcut_text.get(&id).cloned()),
                    category: cats.get(&id).cloned().unwrap_or_default(),
                    what: Entry::Menu(id),
                })
                .collect()
        }
        1 => app
            .macros
            .saved
            .iter()
            .enumerate()
            .map(|(i, (name, _))| Row {
                name: name.clone(),
                keys: key_text(app, ID_MACRO + i as i32),
                category: String::new(),
                what: Entry::Macro(i),
            })
            .collect(),
        2 => app
            .user_commands
            .iter()
            .enumerate()
            .map(|(i, (name, _))| Row {
                name: name.clone(),
                keys: key_text(app, ID_USER_CMD + i as i32),
                category: String::new(),
                what: Entry::User(i),
            })
            .collect(),
        PLUGIN_TAB => {
            app.scripts
                .entries()
                .into_iter()
                .map(|(id, name)| Row {
                    name,
                    keys: key_text(app, id),
                    category: "Lua Scripts".into(),
                    what: Entry::Script(id),
                })
                .chain(crate::nexplugins::mapper_commands(app).into_iter().map(
                    |(id, name, plugin)| Row {
                        name,
                        keys: key_of(app, id).map(|k| label(&k)).unwrap_or_default(),
                        category: plugin,
                        what: Entry::Plugin(id),
                    },
                ))
                .collect()
        }
        4 => (0..SCINTILLA_KEYS.len())
            .map(|i| Row {
                name: SCINTILLA_KEYS[i].0.to_string(),
                keys: app
                    .scintilla_keys
                    .keys(i)
                    .iter()
                    .map(label)
                    .collect::<Vec<_>>()
                    .join(" or "),
                category: String::new(),
                what: Entry::Scint(i),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A key and where it applies; None: everywhere. The same key everywhere
/// and in one place is no conflict: there the place's goes first.
type PlacedKey = (Option<Scope>, KeyboardShortcut);

/// Every key in use, with where it is used, for the conflict report.
fn all_keys(app: &App) -> Vec<(PlacedKey, String, Entry)> {
    let mut out = Vec::new();
    for tab in [0, 1, 2, PLUGIN_TAB, 4] {
        for (i, r) in rows(app, tab).into_iter().enumerate() {
            let keys = entry_keys(app, r.what);
            for k in keys {
                let shown = match &k.0 {
                    Some(p) => format!("{}, {}", label(&k.1), p.title()),
                    None => label(&k.1),
                };
                let line = format!("{} | {}   {}  ( {shown} )", TAB_NAMES[tab], i + 1, r.name);
                out.push((k, line, r.what));
            }
        }
    }
    out
}

fn entry_id(e: Entry) -> Option<i32> {
    match e {
        Entry::Menu(id) => Some(id),
        Entry::Macro(i) => Some(ID_MACRO + i as i32),
        Entry::User(i) => Some(ID_USER_CMD + i as i32),
        Entry::Script(id) => Some(id),
        Entry::Plugin(id) => Some(id),
        Entry::Scint(_) => None,
    }
}

fn entry_keys(app: &App, e: Entry) -> Vec<PlacedKey> {
    match e {
        Entry::Scint(i) => app
            .scintilla_keys
            .keys(i)
            .into_iter()
            .map(|k| (None, k))
            .collect(),
        other => entry_id(other)
            .into_iter()
            .flat_map(|id| {
                let own = app.place_keys.iter().filter(move |b| b.id == id);
                let own = own.map(|b| (Some(b.place.clone()), b.key));
                key_of(app, id).map(|k| (None, k)).into_iter().chain(own)
            })
            .collect(),
    }
}

/// Whether a command can have a key in one place only: not a Scintilla
/// command, which is the editor's, nor a plugin's, which keeps its key.
fn has_places(e: Entry) -> bool {
    !matches!(e, Entry::Scint(_) | Entry::Plugin(_))
}

const PLACE_COMBO: &str = "IDC_KEY_PLACE_COMBO";
/// The condition, and what can be added to it.
const WHEN_EDIT: &str = "IDC_KEY_WHEN_EDIT";
const WHEN_COMBO: &str = "IDC_KEY_WHEN_COMBO";
const WHEN_NOTE: &str = "IDC_KEY_WHEN_NOTE_STATIC";
const WHEN_ROWS: [&str; 4] = [
    "IDC_KEY_WHEN_STATIC",
    WHEN_EDIT,
    "IDC_KEY_WHEN_ADD_STATIC",
    WHEN_COMBO,
];
/// The rows of the list of places before the conditions: Everywhere and
/// the places. The command's conditions follow, then one for a new one.
const FIRST_WHEN: usize = 1 + Place::ALL.len();

/// The row chosen in the key dialog's list of places.
fn chosen_place(s: &DialogState) -> usize {
    s.selected.get(PLACE_COMBO).copied().unwrap_or(0)
}

/// Where the key dialog keeps the key of a row of the list of places while
/// another one shows, and the condition of a row.
fn place_slot(row: usize) -> String {
    format!("#key:{row}")
}

fn when_slot(row: usize) -> String {
    format!("#when:{row}")
}

/// Where the key of a row of the list of places works: None for everywhere,
/// and what is wrong with a condition.
fn row_scope(s: &DialogState, row: usize) -> Result<Option<Scope>, String> {
    if row < FIRST_WHEN {
        let place = row.checked_sub(1).map(|i| Place::ALL[i]);
        return Ok(place.map(Scope::Place));
    }
    let scope = Scope::parse(s.text(&when_slot(row)))?;
    match &scope {
        Scope::When(w) => match w.unknown() {
            Some(e) => Err(e),
            None => Ok(Some(scope)),
        },
        Scope::Place(_) => Ok(Some(scope)),
    }
}

/// Shows the condition of the row chosen; the places have none.
fn show_when(s: &mut DialogState, row: usize) {
    let text = s.text(&when_slot(row)).to_string();
    s.set_text(WHEN_EDIT, text);
    s.selected.insert(WHEN_COMBO.into(), 0);
    for id in WHEN_ROWS {
        crate::prefs::grey(s, id, row < FIRST_WHEN);
    }
}

fn encode_choice(k: Option<KeyboardShortcut>) -> String {
    k.map(|k| encode_key(&k)).unwrap_or_default()
}

/// Fills the grid of the open Shortcut Mapper for its tab and filter.
fn fill(app: &mut App) {
    let Some(s) = app.dialogs.generic_state(MAPPER) else {
        return;
    };
    let tab = s.selected.get(TABS).copied().unwrap_or(0);
    let filter = s.text("IDC_BABYGRID_FILTER").to_lowercase();
    let all = rows(app, tab);
    let keys = all_keys(app);
    let mut shown = Vec::new();
    let mut red = std::collections::BTreeSet::new();
    for (i, r) in all.iter().enumerate() {
        if !filter.is_empty()
            && !r.name.to_lowercase().contains(&filter)
            && !r.keys.to_lowercase().contains(&filter)
            && !r.category.to_lowercase().contains(&filter)
            && !crate::native_lang::name(&r.name)
                .to_lowercase()
                .contains(&filter)
            && !crate::native_lang::name(&r.category)
                .to_lowercase()
                .contains(&filter)
        {
            continue;
        }
        let mine = entry_keys(app, r.what);
        if mine
            .iter()
            .any(|k| keys.iter().any(|(o, _, e)| o == k && *e != r.what))
        {
            red.insert(shown.len());
        }
        shown.push((i, r.clone()));
    }
    let cols: &[&str] = match tab {
        0 => &["Name", "Shortcut", "Category"],
        3 => &["Name", "Shortcut", "Plugin"],
        _ => &["Name", "Shortcut"],
    };
    let widths: &[&str] = match tab {
        0 | 3 => &["5", "3", "2"],
        _ => &["6", "4"],
    };
    let Some(s) = app.dialogs.generic_state(MAPPER) else {
        return;
    };
    s.set_items(&format!("{GRID}#cols"), cols);
    s.set_items(&format!("{GRID}#widths"), widths);
    let lines: Vec<String> = shown
        .iter()
        .map(|(_, r)| match tab {
            0 | PLUGIN_TAB => {
                let (name, category) = (
                    crate::native_lang::name(&r.name),
                    crate::native_lang::name(&r.category),
                );
                format!("{name}\t{}\t{category}", r.keys)
            }
            _ => format!("{}\t{}", crate::native_lang::name(&r.name), r.keys),
        })
        .collect();
    s.items.insert(GRID.into(), lines);
    s.items.insert(
        "#rows".into(),
        shown.iter().map(|(i, _)| i.to_string()).collect(),
    );
    s.multi.insert(format!("{GRID}#red"), red);
}

fn selected_entry(app: &App, s: &DialogState) -> Option<Entry> {
    let tab = s.selected.get(TABS).copied().unwrap_or(0);
    let row = *s.multi.get(GRID)?.iter().next()?;
    let index: usize = s.items.get("#rows")?.get(row)?.parse().ok()?;
    rows(app, tab).get(index).map(|r| r.what)
}

fn info(app: &App, e: Option<Entry>) -> String {
    let Some(e) = e else {
        return String::new();
    };
    let mine = entry_keys(app, e);
    if mine.is_empty() {
        return String::new();
    }
    let conflicts: Vec<String> = all_keys(app)
        .into_iter()
        .filter(|(k, _, o)| mine.contains(k) && *o != e)
        .map(|(_, t, _)| t)
        .collect();
    if conflicts.is_empty() {
        "No shortcut conflicts for this item.".into()
    } else {
        conflicts.join("\n")
    }
}

/// The name of an entry and the dialog that changes its keys.
fn open_editor(app: &mut App, e: Entry) {
    let (name, editable) = match e {
        Entry::Menu(id) => (
            menu_commands()
                .into_iter()
                .find(|c| c.0 == id)
                .map(|c| c.2)
                .unwrap_or_default(),
            false,
        ),
        Entry::Macro(i) => (app.macros.saved[i].0.clone(), true),
        Entry::User(i) => (app.user_commands[i].0.clone(), true),
        Entry::Scint(i) => (SCINTILLA_KEYS[i].0.to_string(), false),
        Entry::Script(id) => (
            app.scripts
                .entries()
                .into_iter()
                .find(|(i, _)| *i == id)
                .map(|(_, n)| n)
                .unwrap_or_default(),
            false,
        ),
        Entry::Plugin(id) => (
            crate::nexplugins::mapper_commands(app)
                .into_iter()
                .find(|c| c.0 == id)
                .map(|c| c.1)
                .unwrap_or_default(),
            false,
        ),
    };
    let keys = entry_keys(app, e);
    let examples = when::examples(app);
    let template = if matches!(e, Entry::Scint(_)) {
        EDIT_SCINT
    } else {
        EDIT_KEY
    };
    let s = app.dialogs.open_generic(template);
    *s = DialogState::default();
    let choices = key_choices();
    let refs: Vec<&str> = choices.iter().map(|c| c.as_str()).collect();
    s.set_items("IDC_KEY_COMBO", &refs);
    s.set_text("IDC_NAME_EDIT", name);
    s.set_text("#editable", if editable { "1" } else { "" });
    // the keys can be pressed at once
    s.focus = Some(press::FIELD.into());
    s.set_text("#entry", encode_entry(e));
    if let Entry::Scint(_) = e {
        let labels: Vec<String> = keys.iter().map(|(_, k)| label(k)).collect();
        let refs: Vec<&str> = labels.iter().map(|c| c.as_str()).collect();
        s.set_items("IDC_LIST_KEYS", &refs);
        s.items.insert(
            "#keys".into(),
            keys.iter().map(|(_, k)| encode_key(k)).collect(),
        );
        show_key(s, keys.first().map(|(_, k)| k));
        return;
    }
    s.set_text("#places", if has_places(e) { "1" } else { "" });
    let mut titles = vec![crate::native_lang::ui("Everywhere").into_owned()];
    titles.extend(Place::ALL.map(|p| p.title().to_string()));
    let mut first = None;
    for (scope, k) in &keys {
        let row = match scope {
            None => 0,
            Some(Scope::Place(p)) => 1 + Place::ALL.iter().position(|o| o == p).unwrap_or(0),
            Some(Scope::When(w)) => {
                titles.push(w.to_string());
                s.set_text(&when_slot(titles.len() - 1), w.to_string());
                titles.len() - 1
            }
        };
        s.set_text(&place_slot(row), encode_key(k));
        // a command with a key in one place only shows that one
        first.get_or_insert(row);
    }
    titles.push("On a condition...".into());
    let refs: Vec<&str> = titles.iter().map(|t| t.as_str()).collect();
    s.set_items(PLACE_COMBO, &refs);
    let first = first.unwrap_or(0);
    s.selected.insert(PLACE_COMBO.into(), first);
    s.set_text("#place", first.to_string());
    let mut add = vec!["Choose..."];
    add.extend(examples.iter().map(|e| e.as_str()));
    s.set_items(WHEN_COMBO, &add);
    show_when(s, first);
    show_key(s, keys.first().map(|(_, k)| k));
}

/// The dialog of a menu command, as a double click in the grid opens it.
#[cfg(test)]
pub fn open_command(app: &mut App, id: i32) {
    open_editor(app, Entry::Menu(id));
}

fn show_key(s: &mut DialogState, k: Option<&KeyboardShortcut>) {
    let (c, a, sh, name) = match k {
        Some(k) => (
            k.modifiers.ctrl || k.modifiers.command,
            k.modifiers.alt,
            k.modifiers.shift,
            key_name(k.logical_key).to_string(),
        ),
        None => (false, false, false, String::new()),
    };
    s.set_checked("IDC_CTRL_CHECK", c);
    s.set_checked("IDC_ALT_CHECK", a);
    s.set_checked("IDC_SHIFT_CHECK", sh);
    let index = s
        .items
        .get("IDC_KEY_COMBO")
        .and_then(|items| items.iter().position(|i| *i == name))
        .unwrap_or(0);
    s.selected.insert("IDC_KEY_COMBO".into(), index);
}

fn chosen_key(s: &DialogState) -> Option<KeyboardShortcut> {
    let i = s.selected.get("IDC_KEY_COMBO").copied().unwrap_or(0);
    let name = s.items.get("IDC_KEY_COMBO")?.get(i)?;
    let key = key_by_name(name)?;
    Some(KeyboardShortcut::new(
        modifiers(
            s.checked("IDC_CTRL_CHECK"),
            s.checked("IDC_ALT_CHECK"),
            s.checked("IDC_SHIFT_CHECK"),
        ),
        key,
    ))
}

fn encode_entry(e: Entry) -> String {
    match e {
        Entry::Menu(id) => format!("m{id}"),
        Entry::Macro(i) => format!("a{i}"),
        Entry::User(i) => format!("u{i}"),
        Entry::Scint(i) => format!("s{i}"),
        Entry::Script(id) => format!("l{id}"),
        Entry::Plugin(id) => format!("p{id}"),
    }
}

fn decode_entry(s: &str) -> Option<Entry> {
    let (k, n) = s.split_at_checked(1)?;
    let n: i64 = n.parse().ok()?;
    Some(match k {
        "m" => Entry::Menu(n as i32),
        "a" => Entry::Macro(n as usize),
        "u" => Entry::User(n as usize),
        "s" => Entry::Scint(n as usize),
        "l" => Entry::Script(n as i32),
        "p" => Entry::Plugin(n as i32),
        _ => return None,
    })
}

fn encode_key(k: &KeyboardShortcut) -> String {
    let m = &k.modifiers;
    format!(
        "{}{}{}{}",
        (m.ctrl || m.command) as u8,
        m.alt as u8,
        m.shift as u8,
        vk_of_key(k.logical_key).unwrap_or(0)
    )
}

fn decode_key(s: &str) -> Option<KeyboardShortcut> {
    let b = s.as_bytes();
    if b.len() < 4 {
        return None;
    }
    shortcut_of(
        b[0] == b'1',
        b[1] == b'1',
        b[2] == b'1',
        s[3..].parse().ok()?,
    )
}

/// Controls of the key dialogs hidden until they apply.
pub fn hidden(name: &str, s: &DialogState) -> Vec<&'static str> {
    if name != EDIT_KEY && name != EDIT_SCINT {
        return Vec::new();
    }
    let mut out = vec!["IDC_WARNING_STATIC", "IDC_CONFLICT_STATIC"];
    if name == EDIT_KEY && s.text("#places") != "1" {
        out.extend(["IDC_KEY_PLACE_STATIC", PLACE_COMBO]);
        out.extend(WHEN_ROWS);
    }
    if s.text("#note") != "when" {
        out.push(WHEN_NOTE);
    }
    match s.text("#note") {
        "warning" => out.retain(|c| *c != "IDC_WARNING_STATIC"),
        "conflict" => out.retain(|c| *c != "IDC_CONFLICT_STATIC"),
        _ => {}
    }
    out
}

/// Sets entry `e`'s keys and saves shortcuts.xml.
fn assign(app: &mut App, e: Entry, keys: Vec<KeyboardShortcut>) {
    match e {
        Entry::Scint(i) => {
            if keys == scintilla_defaults(i) {
                app.scintilla_keys.changed.remove(&i);
            } else {
                app.scintilla_keys.changed.insert(i, keys);
            }
        }
        // kept with the plugin, not in shortcuts.xml
        Entry::Plugin(id) => crate::nexplugins::set_key(app, id, keys.first().copied()),
        other => {
            if let Some(id) = entry_id(other) {
                set_key(app, id, keys.first().copied());
            }
        }
    }
    save(app);
}

pub fn handle(app: &mut App, name: &str, s: &mut DialogState, ev: &DialogEvents) -> bool {
    match name {
        MAPPER => mapper(app, s, ev),
        EDIT_KEY | EDIT_SCINT => key_dialog(app, name, s, ev),
        _ => false,
    }
}

fn mapper(app: &mut App, s: &mut DialogState, ev: &DialogEvents) -> bool {
    let entry = selected_entry(app, s);
    let mut refill = matches!(ev.changed.as_deref(), Some(TABS | "IDC_BABYGRID_FILTER"));
    if ev.changed.as_deref() == Some(TABS) {
        s.multi.insert(GRID.into(), Default::default());
    }
    match ev.clicked.as_deref() {
        Some("IDC_BABYGRID_FILTER_CLEAR") => {
            s.set_text("IDC_BABYGRID_FILTER", "");
            refill = true;
        }
        Some("IDM_BABYGRID_MODIFY") => {
            if let Some(e) = entry {
                open_editor(app, e);
            }
        }
        Some("IDM_BABYGRID_CLEAR") => {
            if let Some(e) = entry {
                if let Some(id) = entry_id(e).filter(|_| has_places(e)) {
                    app.place_keys.retain(|b| b.id != id);
                }
                assign(app, e, Vec::new());
                refill = true;
            }
        }
        Some("IDM_BABYGRID_DELETE") => match entry {
            Some(Entry::Macro(i)) => {
                delete_macro(app, i);
                s.multi.insert(GRID.into(), Default::default());
                refill = true;
            }
            Some(Entry::User(i)) => {
                delete_user_command(app, i);
                s.multi.insert(GRID.into(), Default::default());
                refill = true;
            }
            _ => {}
        },
        _ => {}
    }
    if ev.submitted.as_deref() == Some(GRID) {
        if let Some(e) = entry {
            open_editor(app, e);
        }
    }
    // the key dialog may have changed something: always in step
    let _ = refill;
    let tab_sel = (
        s.selected.get(TABS).copied().unwrap_or(0),
        s.text("IDC_BABYGRID_FILTER").to_string(),
    );
    if let Some(slot) = app.dialogs.generic_state(MAPPER) {
        slot.selected.insert(TABS.into(), tab_sel.0);
        slot.set_text("IDC_BABYGRID_FILTER", tab_sel.1);
    }
    fill(app);
    if let Some(slot) = app.dialogs.generic_state(MAPPER) {
        for k in [
            GRID.to_string(),
            format!("{GRID}#cols"),
            format!("{GRID}#widths"),
            "#rows".into(),
        ] {
            if let Some(v) = slot.items.get(&k).cloned() {
                s.items.insert(k, v);
            }
        }
        if let Some(red) = slot.multi.get(&format!("{GRID}#red")).cloned() {
            s.multi.insert(format!("{GRID}#red"), red);
        }
    }
    // Delete is for macros and Run commands only
    let deletable = matches!(entry, Some(Entry::Macro(_) | Entry::User(_)));
    s.set_text("#deletable", if deletable { "1" } else { "" });
    let text = info(app, selected_entry(app, s));
    s.set_text("IDC_BABYGRID_INFO", text);
    if ev.clicked.as_deref() == Some("IDOK") {
        app.dialogs.close_generic(MAPPER);
        return true;
    }
    false
}

/// Adds what was picked in the list under the condition to it.
fn add_to_when(s: &mut DialogState) {
    let i = s.selected.insert(WHEN_COMBO.into(), 0).unwrap_or(0);
    let picked = s.items.get(WHEN_COMBO).and_then(|v| v.get(i)).cloned();
    let Some(picked) = picked.filter(|_| i > 0) else {
        return;
    };
    let text = s.text(WHEN_EDIT).trim().to_string();
    let both = match (When::parse(&text), When::parse(&picked)) {
        _ if text.is_empty() => picked,
        (Ok(a), Ok(b)) => a.and(b).to_string(),
        _ => format!("{text} && {picked}"),
    };
    s.set_text(WHEN_EDIT, both);
    s.focus = Some(WHEN_EDIT.into());
}

fn key_dialog(app: &mut App, name: &str, s: &mut DialogState, ev: &DialogEvents) -> bool {
    let Some(e) = decode_entry(s.text("#entry")) else {
        return false;
    };
    // another place was picked: its key shows, the other one is kept
    let place = chosen_place(s);
    let shown: usize = s.text("#place").parse().unwrap_or(0);
    if name == EDIT_KEY {
        if place != shown {
            let key = chosen_key(s);
            s.set_text(&place_slot(shown), encode_choice(key));
            let next = decode_key(s.text(&place_slot(place)));
            show_key(s, next.as_ref());
            s.set_text("#place", place.to_string());
            show_when(s, place);
            if place >= FIRST_WHEN && s.text(WHEN_EDIT).is_empty() {
                s.focus = Some(WHEN_EDIT.into());
            }
        } else if place >= FIRST_WHEN {
            if ev.changed.as_deref() == Some(WHEN_COMBO) {
                add_to_when(s);
            }
            let text = s.text(WHEN_EDIT).to_string();
            s.set_text(&when_slot(place), text);
        }
    }
    let key = chosen_key(s);
    let scope = if name == EDIT_KEY {
        row_scope(s, place)
    } else {
        Ok(None)
    };
    // the note under the fields: a conflict, or that no key disables it
    let conflict = key.and_then(|k| {
        let scope = scope.as_ref().ok()?;
        let all = all_keys(app).into_iter();
        all.filter(|(o, _, other)| o.1 == k && o.0 == *scope && *other != e)
            .map(|(_, text, _)| text)
            .next()
    });
    // (in one place only, a letter alone is as good as any key)
    let everywhere = name == EDIT_KEY && scope == Ok(None);
    let typed = everywhere && key.is_some_and(|k| press::types_text(&k));
    let note = if let Err(e) = &scope {
        let empty = s.text(WHEN_EDIT).trim().is_empty();
        let example = "For example: language == Python".to_string();
        s.set_text(WHEN_NOTE, if empty { example } else { e.clone() });
        "when"
    } else if let Some(other) = &conflict {
        s.set_text(
            "IDC_CONFLICT_STATIC",
            format!("CONFLICT FOUND! Used by {}", used_by(other)),
        );
        "conflict"
    } else if typed {
        s.set_text(
            "IDC_WARNING_STATIC",
            mac::shown("Without Ctrl or Alt, you could not type this key any more."),
        );
        "warning"
    } else if key.is_none() {
        s.texts.remove("IDC_WARNING_STATIC");
        "warning"
    } else {
        ""
    };
    s.set_text("#note", note);
    if name == EDIT_SCINT {
        let mut keys: Vec<KeyboardShortcut> = s
            .items
            .get("#keys")
            .map(|v| v.iter().filter_map(|k| decode_key(k)).collect())
            .unwrap_or_default();
        let sel = s.selected.get("IDC_LIST_KEYS").copied().unwrap_or(0);
        let mut changed_list = false;
        let pressed = s.checked(press::PRESSED);
        if ev.clicked.is_some() || ev.changed.as_deref() == Some("IDC_LIST_KEYS") {
            s.set_checked(press::PRESSED, false);
        }
        match ev.clicked.as_deref() {
            // a shortcut pressed counts without Add or Apply
            Some("IDOK") if pressed && key.is_none_or(|k| !keys.contains(&k)) => match key {
                Some(k) if sel < keys.len() => keys[sel] = k,
                Some(k) => keys.push(k),
                None if sel < keys.len() => drop(keys.remove(sel)),
                None => {}
            },
            Some("IDC_BUTTON_ADD") => {
                if let Some(k) = key {
                    if !keys.contains(&k) {
                        keys.push(k);
                        changed_list = true;
                    }
                }
            }
            Some("IDC_BUTTON_RMVE") => {
                if sel < keys.len() {
                    keys.remove(sel);
                    changed_list = true;
                }
            }
            Some("IDC_BUTTON_APPLY") if sel < keys.len() => {
                match key {
                    Some(k) => keys[sel] = k,
                    None => {
                        keys.remove(sel);
                    }
                }
                changed_list = true;
            }
            _ => {}
        }
        if ev.changed.as_deref() == Some("IDC_LIST_KEYS") {
            show_key(s, keys.get(sel));
        }
        if changed_list {
            let labels: Vec<String> = keys.iter().map(label).collect();
            let refs: Vec<&str> = labels.iter().map(|c| c.as_str()).collect();
            s.set_items("IDC_LIST_KEYS", &refs);
            s.items
                .insert("#keys".into(), keys.iter().map(encode_key).collect());
        }
        if ev.clicked.as_deref() == Some("IDOK") {
            assign(app, e, keys);
            app.dialogs.close_generic(name);
            return true;
        }
        return false;
    }
    if ev.clicked.as_deref() == Some("IDOK") {
        s.set_text(&place_slot(place), encode_choice(key));
        let mut own = Vec::new();
        for row in 1..s.items.get(PLACE_COMBO).map_or(0, Vec::len) {
            let Some(k) = decode_key(s.text(&place_slot(row))) else {
                continue;
            };
            match row_scope(s, row) {
                Ok(Some(scope)) => own.push((scope, k)),
                Ok(None) => {}
                // the dialog stays, with that condition and what is wrong
                Err(_) => {
                    s.selected.insert(PLACE_COMBO.into(), row);
                    s.set_text("#place", row.to_string());
                    show_key(s, Some(&k));
                    show_when(s, row);
                    s.focus = Some(WHEN_EDIT.into());
                    return true;
                }
            }
        }
        let new_name = s.text("IDC_NAME_EDIT").trim().to_string();
        if s.text("#editable") == "1" && !new_name.is_empty() {
            match e {
                Entry::Macro(i) => app.macros.saved[i].0 = new_name,
                Entry::User(i) => app.user_commands[i].0 = new_name,
                _ => {}
            }
        }
        if let Some(id) = entry_id(e).filter(|_| has_places(e)) {
            app.place_keys.retain(|b| b.id != id);
            for (scope, k) in own {
                places::set(app, id, scope, Some(k));
            }
        }
        let everywhere = decode_key(s.text(&place_slot(0)));
        assign(app, e, everywhere.into_iter().collect());
        app.dialogs.close_generic(name);
        return true;
    }
    false
}

/// The command in a line of the conflict report.
fn used_by(line: &str) -> &str {
    let name = line.split_once("   ").map_or(line, |(_, rest)| rest);
    name.rsplit_once("  (")
        .map_or(name, |(name, _)| name)
        .trim()
}

fn delete_macro(app: &mut App, index: usize) {
    if index >= app.macros.saved.len() {
        return;
    }
    let keys: Vec<_> = (0..app.macros.saved.len())
        .map(|i| key_of(app, ID_MACRO + i as i32))
        .collect();
    for i in 0..keys.len() {
        set_key(app, ID_MACRO + i as i32, None);
    }
    app.macros.saved.remove(index);
    places::removed(app, ID_MACRO, index);
    for (n, k) in keys
        .into_iter()
        .enumerate()
        .filter(|(i, _)| *i != index)
        .map(|(_, k)| k)
        .enumerate()
    {
        set_key(app, ID_MACRO + n as i32, k);
    }
    save(app);
}

fn delete_user_command(app: &mut App, index: usize) {
    if index >= app.user_commands.len() {
        return;
    }
    let keys: Vec<_> = (0..app.user_commands.len())
        .map(|i| key_of(app, ID_USER_CMD + i as i32))
        .collect();
    for i in 0..keys.len() {
        set_key(app, ID_USER_CMD + i as i32, None);
    }
    app.user_commands.remove(index);
    places::removed(app, ID_USER_CMD, index);
    for (n, k) in keys
        .into_iter()
        .enumerate()
        .filter(|(i, _)| *i != index)
        .map(|(_, k)| k)
        .enumerate()
    {
        set_key(app, ID_USER_CMD + n as i32, k);
    }
    save(app);
}

/// Whether an id belongs to a macro or Run command (their shortcuts are
/// kept in shortcuts.xml).
#[allow(dead_code)]
pub fn is_dynamic(id: i32) -> bool {
    (ID_MACRO..ID_MACRO_LIMIT).contains(&id) || (ID_USER_CMD..ID_USER_CMD_LIMIT).contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let p = Parsed {
            places: vec![
                places::Stored {
                    place: Place::Terminal.into(),
                    key: shortcut_of(true, false, false, 75).unwrap(),
                    command: places::Command::Macro("A & \"B\"".into()),
                },
                places::Stored {
                    place: Scope::parse("Editor && language == \"Shell Script\"").unwrap(),
                    key: shortcut_of(true, false, false, 75).unwrap(),
                    command: places::Command::Id(41001),
                },
            ],
            internal: vec![
                (
                    41001,
                    Some(KeyboardShortcut::new(
                        Modifiers::CTRL | Modifiers::ALT,
                        Key::N,
                    )),
                ),
                (41002, None),
            ],
            macros: vec![(
                "M & <x>".into(),
                Some(KeyboardShortcut::new(
                    Modifiers::ALT | Modifiers::SHIFT,
                    Key::S,
                )),
                vec![
                    Step::Command(42024),
                    Step::Text("a\"b".into()),
                    Step::Key(Key::Enter, Modifiers::NONE),
                    Step::Key(Key::ArrowLeft, Modifiers::CTRL | Modifiers::SHIFT),
                    Step::Key(Key::F5, Modifiers::ALT),
                    Step::Cut,
                ],
            )],
            user: vec![(
                "Wiki".into(),
                Some(KeyboardShortcut::new(Modifiers::ALT, Key::F3)),
                "https://x/?q=$(CURRENT_WORD)&a=1".into(),
            )],
            scripts: vec![(
                "text/a & b.lua".into(),
                KeyboardShortcut::new(Modifiers::CTRL | Modifiers::ALT, Key::B),
            )],
            scintilla: vec![(
                2177,
                vec![
                    KeyboardShortcut::new(Modifiers::CTRL, Key::X),
                    KeyboardShortcut::new(Modifiers::CTRL, Key::K),
                ],
            )],
        };
        let xml = write(&p);
        let back = parse(&xml).unwrap();
        // Ctrl keys come back with `command` set, as the app binds them
        let norm = |p: &Parsed| format!("{:?}", write(p));
        assert_eq!(norm(&back), norm(&p));
        assert_eq!(back.macros[0].2.len(), 6);
        assert!(validate(&xml).is_empty(), "{:?}", validate(&xml));
    }

    #[test]
    fn validation() {
        assert!(!validate("<x>").is_empty());
        let bad = r#"<NotepadPlus><InternalCommands><Shortcut id="1" Ctrl="maybe" Alt="no" Shift="no" Key="78"/></InternalCommands>
<UserDefinedCommands><Command name="a" Ctrl="no" Alt="yes" Shift="no" Key="114">x</Command><Command name="b" Ctrl="no" Alt="yes" Shift="no" Key="114">y</Command></UserDefinedCommands></NotepadPlus>"#;
        let problems = validate(bad);
        assert!(problems.iter().any(|p| p.contains("not a menu command")));
        assert!(problems.iter().any(|p| p.contains("also the shortcut")));
        let when = |w: &str| {
            validate(&format!(
                r#"<NotepadPlus><PlaceShortcuts><PlaceShortcut when="{w}" id="41001" Ctrl="yes" Alt="no" Shift="no" Key="78"/></PlaceShortcuts></NotepadPlus>"#
            ))
        };
        assert!(when("Editor &amp;&amp; language == Python").is_empty());
        assert_eq!(when("Editor &amp;&amp;").len(), 1);
        assert_eq!(when("Edtior").len(), 1);
    }

    #[test]
    fn agent_commands_in_mapper() {
        let all = menu_commands();
        for id in [
            crate::agent::CMD_INLINE_ASSIST,
            crate::agent::CMD_AGENT_PANEL,
        ] {
            let (_, key, _) = all.iter().find(|c| c.0 == id).expect("in the mapper");
            assert!(key.is_some());
        }
        assert_eq!(
            categories()
                .get(&crate::agent::CMD_AGENT_SETTINGS)
                .map(String::as_str),
            Some("Agents")
        );
    }

    #[test]
    fn key_names() {
        assert_eq!(key_of_vk(0x41), Some(Key::A));
        assert_eq!(vk_of_key(Key::Minus), Some(0xBD));
        assert_eq!(
            label(&KeyboardShortcut::new(
                Modifiers::CTRL | Modifiers::SHIFT,
                Key::ArrowUp
            )),
            "Ctrl+Shift+Up"
        );
    }

    /// A macro as Notepad++ 8 saves it.
    #[test]
    fn searches_of_notepad_plus_plus_macros() {
        let xml = r#"<NotepadPlus><Macros><Macro name="Tidy" Ctrl="no" Alt="no" Shift="no" Key="0">
<Action type="3" message="1700" wParam="0" lParam="0" sParam="" />
<Action type="3" message="1601" wParam="0" lParam="0" sParam="a&#x09;b" />
<Action type="3" message="1625" wParam="0" lParam="2" sParam="" />
<Action type="3" message="1602" wParam="0" lParam="0" sParam="" />
<Action type="3" message="1702" wParam="0" lParam="770" sParam="" />
<Action type="3" message="1701" wParam="0" lParam="1609" sParam="" />
<Action type="0" message="2300" wParam="0" lParam="0" sParam="" />
</Macro></Macros></NotepadPlus>"#;
        let p = parse(xml).unwrap();
        let steps = &p.macros[0].2;
        assert_eq!(steps.len(), 2);
        let Step::Find(f) = &steps[0] else {
            panic!("{steps:?}")
        };
        assert_eq!(f.button, find_macro::Button::ReplaceAll);
        assert_eq!(f.find, "a\tb");
        assert_eq!(f.mode, crate::find::Mode::Regex);
        assert_eq!(f.options(), ["case", "wrap"]);
        // and written as it was
        let line = |x: &str| -> Vec<String> {
            x.lines()
                .filter(|l| l.contains("<Action"))
                .map(|l| l.trim().to_string())
                .collect()
        };
        assert_eq!(line(&write(&p)), line(xml));
    }

    #[test]
    fn pasted_lines_stay_lines() {
        let p = Parsed {
            macros: vec![("m".into(), None, vec![Step::Text("a\r\n\tb".into())])],
            ..Default::default()
        };
        assert_eq!(parse(&write(&p)).unwrap(), p);
    }
}
