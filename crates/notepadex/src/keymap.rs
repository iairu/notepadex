//! Preferences > Keymap (NotepadEX's own page): Vim and Helix modes (see
//! vim.rs and helix.rs), the which-key popup (which_key.rs) and keymap
//! presets (presets.rs). A preset gives the menu commands the keys of VS
//! Code, Zed, Sublime Text, JetBrains IDEs or Emacs, in shortcuts.xml like
//! any change of the Shortcut Mapper; "Notepad++" puts Notepad++'s keys
//! back. Macros and Run commands keep their keys. Two-key commands (VS
//! Code's Ctrl+K Ctrl+S, Emacs's Ctrl+X Ctrl+S...) are [`chord_frame`]'s.

mod presets;

use presets::{bindings, chord_table, prefixes, To};
pub use presets::{info, Cont, Preset, PRESETS};

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::resources;
use crate::shortcuts;
use egui::{Key, KeyboardShortcut, Modifiers};

pub const PAGE: &str = "Keymap";
const PRESET: &str = "IDC_KEYMAP_COMBO";
const APPLY: &str = "IDC_KEYMAP_APPLY_BUTTON";
const MAPPER: &str = "IDC_KEYMAP_MAPPER_BUTTON";
const INFO: &str = "IDC_KEYMAP_INFO_STATIC";
const STATUS: &str = "IDC_KEYMAP_STATUS_STATIC";

/// Command palette and Shortcut Mapper commands.
pub const CMD_VIM_TOGGLE: i32 = 913_130;
pub const CMD_KEYMAP_NPP: i32 = 913_131;
pub const CMD_KEYMAP_VSCODE: i32 = 913_132;
pub const CMD_KEYMAP_SUBLIME: i32 = 913_133;
/// Delete Line and Select Line, as VS Code and Sublime Text have them.
pub const CMD_DELETE_LINE: i32 = 913_134;
pub const CMD_SELECT_LINE: i32 = 913_135;
pub const CMD_KEYMAP_JETBRAINS: i32 = 913_136;
pub const CMD_KEYMAP_EMACS: i32 = 913_137;
pub const CMD_HELIX_TOGGLE: i32 = 913_138;
/// Opens the command palette (Emacs's Alt+X, Helix's space ?).
pub const CMD_COMMAND_PALETTE: i32 = 913_139;
pub const CMD_KEYMAP_ZED: i32 = 913_140;

pub fn handles(id: i32) -> bool {
    (CMD_VIM_TOGGLE..=CMD_KEYMAP_ZED).contains(&id)
}

/// The preset chosen on the page (it says which chords there are).
pub fn chosen(app: &App) -> Preset {
    Preset::from_index(crate::prefs::choice(
        app.dialogs.preference_page(PAGE),
        PRESET,
    ))
}

/// The which-key popup's lines for a chord's prefix.
pub fn chord_hints(p: Preset, prefix: &str) -> Vec<(String, String)> {
    chord_table(p, prefix)
        .iter()
        .map(|(c, _, what)| {
            let key = match c {
                Cont::Ctrl(c) => shortcuts::shown(&format!("Ctrl+{}", c.to_ascii_uppercase())),
                Cont::Plain(c) => c.to_string(),
            };
            (key, (*what).to_string())
        })
        .collect()
}

/// The chord being typed.
#[derive(Default)]
pub struct Chords {
    /// Its prefix ("Ctrl+X").
    pub pending: Option<&'static str>,
    /// The which-key popup: what it shows and since when (ctx time).
    pub popup: Option<(String, f64)>,
}

/// A key after a chord's prefix, with Ctrl held: a letter, a digit or a sign.
fn ctrl_char(key: Key) -> Option<char> {
    let name = key.symbol_or_name();
    let mut chars = name.chars();
    let c = chars.next()?;
    (chars.next().is_none() && c.is_ascii_graphic()).then(|| c.to_ascii_lowercase())
}

/// The prefix a key starts, unless the Shortcut Mapper (or Notepad++'s
/// keys, before the preset is applied) gives that key a command.
fn starts(app: &App, preset: Preset, key: Key, m: Modifiers) -> Option<&'static str> {
    let pressed = KeyboardShortcut::new(
        Modifiers {
            alt: m.alt,
            ctrl: m.ctrl || m.command,
            shift: m.shift,
            ..Modifiers::NONE
        },
        key,
    );
    prefixes(preset).iter().copied().find(|p| {
        parse_key(p) == Some(pressed)
            // Emacs's own were taken off the other commands
            && (preset == Preset::Emacs
                || !app.shortcuts.iter().any(|(k, _)| *k == pressed)
                    && !app
                        .scintilla_keys
                        .changed
                        .values()
                        .any(|k| k.contains(&pressed)))
    })
}

/// While a program is debugged, VS Code's, Zed's and JetBrains' keys step
/// through it (F11 is Full Screen otherwise).
fn debug_key(preset: Preset, key: Key, m: Modifiers) -> Option<i32> {
    use crate::debugger::{CMD_STEP_INTO, CMD_STEP_OUT, CMD_STEP_OVER};
    if m.ctrl || m.alt || m.command {
        return None;
    }
    match (preset, key, m.shift) {
        (Preset::VsCode | Preset::Zed, Key::F10, false) => Some(CMD_STEP_OVER),
        (Preset::VsCode | Preset::Zed, Key::F11, false) => Some(CMD_STEP_INTO),
        (Preset::VsCode | Preset::Zed, Key::F11, true) => Some(CMD_STEP_OUT),
        (Preset::JetBrains, Key::F8, false) => Some(CMD_STEP_OVER),
        (Preset::JetBrains, Key::F7, false) => Some(CMD_STEP_INTO),
        (Preset::JetBrains, Key::F8, true) => Some(CMD_STEP_OUT),
        _ => None,
    }
}

/// Every frame, after Vim and Helix and before the shortcuts: the chords of
/// the preset (VS Code's Ctrl+K, Emacs's Ctrl+X...), the debugger's keys,
/// and for Emacs Alt+X (the command palette) and Ctrl+V (Page Down) which
/// the window gives as a paste.
pub fn chord_frame(app: &mut App, ctx: &egui::Context, commands: &mut Vec<i32>) {
    let preset = chosen(app);
    let emacs = preset == Preset::Emacs;
    if crate::debugger::is_live(app) {
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match debug_key(preset, *key, *modifiers) {
                    Some(id) => {
                        commands.push(id);
                        false
                    }
                    None => true,
                },
                _ => true,
            });
        });
    }
    if prefixes(preset).is_empty() {
        app.chords.pending = None;
        return;
    }
    // in the editor, or with nothing else taking the keys
    let editor = !app.tabs.is_empty() && {
        let id = app.tabs[app.active.min(app.tabs.len() - 1)].id;
        ctx.memory(|m| m.has_focus(egui::Id::unique(("editor", id))))
    };
    let free = ctx.memory(|m| m.focused().is_none()) || crate::panel_keys::idle(ctx);
    if !editor && !free {
        app.chords.pending = None;
        return;
    }
    // (on a Mac Cmd+X, Cmd+C and Cmd+V stay the clipboard's in Emacs's keys
    // too, and its own are pressed with Control)
    let mac = shortcuts::mac::on();
    let (ctrl, shift) = ctx.input(|i| {
        let m = i.modifiers;
        (m.ctrl || m.command && !mac, m.shift)
    });
    let mut events = ctx.input_mut(|i| std::mem::take(&mut i.events));
    let mut kept = Vec::with_capacity(events.len());
    let mut note = None;
    for ev in events.drain(..) {
        use egui::Event as E;
        let Some(prefix) = app.chords.pending else {
            match &ev {
                E::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if starts(app, preset, *key, *modifiers).is_some() => {
                    app.chords.pending = starts(app, preset, *key, *modifiers);
                }
                E::Cut if emacs && ctrl && !shift => app.chords.pending = Some("Ctrl+X"),
                E::Key {
                    key: Key::X,
                    pressed: true,
                    modifiers,
                    ..
                } if emacs && modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                    commands.push(CMD_COMMAND_PALETTE);
                }
                E::Key {
                    key: Key::V,
                    pressed: true,
                    modifiers,
                    ..
                } if emacs && mac && *modifiers == Modifiers::CTRL => kept.push(page_down()),
                // Ctrl+V: Page Down
                E::Paste(_) if emacs && ctrl && !shift => kept.push(page_down()),
                _ => kept.push(ev),
            }
            continue;
        };
        let cont = match &ev {
            E::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if *key == Key::Escape {
                    app.chords.pending = None;
                    continue;
                }
                // (Control with a digit comes as Alt with it on a Mac)
                let digit = shortcuts::mac::on_control(*modifiers, Some(*key));
                if modifiers.ctrl || modifiers.command || digit {
                    match ctrl_char(*key) {
                        // Ctrl+G cancels, as in Emacs
                        Some('g') if emacs => {
                            app.chords.pending = None;
                            note = Some(shortcuts::shown(&format!("{prefix} Ctrl+G: cancelled")));
                            continue;
                        }
                        Some(c) => Cont::Ctrl(c),
                        None => continue,
                    }
                } else {
                    // the character comes as text
                    continue;
                }
            }
            E::Cut => Cont::Ctrl('x'),
            E::Copy => Cont::Ctrl('c'),
            E::Paste(_) => Cont::Ctrl('v'),
            E::Text(t) => match t.chars().next() {
                Some(c) => Cont::Plain(c),
                None => continue,
            },
            E::Key { .. } => continue,
            _ => {
                kept.push(ev);
                continue;
            }
        };
        app.chords.pending = None;
        let found = chord_table(preset, prefix)
            .iter()
            .find(|(c, _, _)| *c == cont);
        let id = found.and_then(|(_, to, _)| match to {
            To::Menu(name) => resources::command_id(name),
            To::Id(id) => Some(*id),
            To::Sci(_) => None,
        });
        // a Scintilla command runs by its own key
        let own = found.and_then(|(_, to, _)| match to {
            To::Sci(name) => shortcuts::SCINTILLA_KEYS
                .iter()
                .position(|(n, _, _)| n == name)
                .and_then(|i| shortcuts::scintilla_defaults(i).first().copied()),
            _ => None,
        });
        match id {
            Some(id) => commands.push(id),
            None if own.is_some() => kept.extend(own.map(|k| E::Key {
                key: k.logical_key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers {
                    command: k.modifiers.ctrl,
                    ..k.modifiers
                },
            })),
            None => {
                let key = match cont {
                    Cont::Ctrl(c) => format!("Ctrl+{}", c.to_ascii_uppercase()),
                    Cont::Plain(c) => c.to_string(),
                };
                note = Some(shortcuts::shown(&format!("{prefix} {key} is undefined")));
            }
        }
    }
    ctx.input_mut(|i| {
        kept.append(&mut i.events);
        i.events = kept;
    });
    if let Some(n) = note {
        app.notify(ctx, n);
    }
}

fn page_down() -> egui::Event {
    egui::Event::Key {
        key: Key::PageDown,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

/// "Ctrl+Shift+K" as a shortcut.
pub fn parse_key(spec: &str) -> Option<KeyboardShortcut> {
    if spec.is_empty() {
        return None;
    }
    let mut m = Modifiers::NONE;
    let parts: Vec<&str> = spec.split('+').collect();
    // "Ctrl++" would be the plus key; not used
    let (key, mods) = parts.split_last()?;
    for p in mods {
        match *p {
            "Ctrl" => m |= Modifiers::CTRL,
            "Shift" => m |= Modifiers::SHIFT,
            "Alt" => m |= Modifiers::ALT,
            _ => return None,
        }
    }
    let key = match *key {
        "Up" => Key::ArrowUp,
        "Down" => Key::ArrowDown,
        "Left" => Key::ArrowLeft,
        "Right" => Key::ArrowRight,
        "Enter" => Key::Enter,
        "Backspace" => Key::Backspace,
        "/" => Key::Slash,
        ";" => Key::Semicolon,
        "," => Key::Comma,
        "\\" => Key::Backslash,
        "[" => Key::OpenBracket,
        "]" => Key::CloseBracket,
        "`" => Key::Backtick,
        "." => Key::Period,
        k => Key::from_name(k)?,
    };
    Some(KeyboardShortcut::new(m, key))
}

/// What a preset changes from Notepad++'s keys.
#[derive(Default)]
struct Layout {
    /// The menu commands' keys.
    menu: Vec<(i32, Option<KeyboardShortcut>)>,
    /// The Scintilla commands' keys, by their place in `SCINTILLA_KEYS`.
    sci: std::collections::BTreeMap<usize, Vec<KeyboardShortcut>>,
}

/// Each key goes to one command: one the preset gives to a command leaves
/// the commands that had it in Notepad++, and so do the keys that start its
/// two-key commands.
fn layout(p: Preset) -> Layout {
    let commands = shortcuts::menu_commands();
    let known: std::collections::HashSet<i32> = commands.iter().map(|c| c.0).collect();
    let mut out = Layout::default();
    let mut taken = Vec::new();
    let mut sci_given = Vec::new();
    for (to, spec) in bindings(p) {
        let key = parse_key(spec);
        match to {
            To::Menu(_) | To::Id(_) => {
                let id = match to {
                    To::Menu(name) => resources::command_id(name),
                    To::Id(id) => Some(id),
                    To::Sci(_) => None,
                };
                let Some(id) = id.filter(|i| known.contains(i)) else {
                    continue;
                };
                out.menu.push((id, key));
                taken.extend(key);
            }
            To::Sci(name) => {
                if let Some(i) = shortcuts::SCINTILLA_KEYS
                    .iter()
                    .position(|(n, _, _)| *n == name)
                {
                    // a key joins the command's own keys
                    let keys = match key {
                        Some(k) => {
                            let mut keys = out
                                .sci
                                .remove(&i)
                                .unwrap_or_else(|| shortcuts::scintilla_defaults(i));
                            if !keys.contains(&k) {
                                keys.push(k);
                            }
                            sci_given.push((i, k));
                            keys
                        }
                        None => Vec::new(),
                    };
                    out.sci.insert(i, keys);
                }
            }
        }
    }
    let mut start: Vec<KeyboardShortcut> =
        prefixes(p).iter().filter_map(|k| parse_key(k)).collect();
    if p == Preset::Emacs {
        start.extend(parse_key("Alt+X"));
    }
    // the menu commands that had those keys
    let named: Vec<i32> = out.menu.iter().map(|m| m.0).collect();
    for (id, key, _) in &commands {
        let given = |k: &KeyboardShortcut| {
            taken.contains(k) || start.contains(k) || sci_given.iter().any(|g| g.1 == *k)
        };
        // the clipboard keeps its keys: the editor asks for them itself
        let clipboard = ["IDM_EDIT_CUT", "IDM_EDIT_COPY", "IDM_EDIT_PASTE"]
            .iter()
            .any(|n| resources::command_id(n) == Some(*id));
        if key.as_ref().is_some_and(given) && !named.contains(id) && !clipboard {
            out.menu.push((*id, None));
        }
    }
    // the Scintilla commands that had them
    for i in 0..shortcuts::SCINTILLA_KEYS.len() {
        let keys = out
            .sci
            .get(&i)
            .cloned()
            .unwrap_or_else(|| shortcuts::scintilla_defaults(i));
        let kept: Vec<KeyboardShortcut> = keys
            .iter()
            .filter(|k| {
                !taken.contains(k)
                    && !start.contains(k)
                    && !sci_given.iter().any(|(j, g)| g == *k && *j != i)
            })
            .copied()
            .collect();
        if kept != keys {
            out.sci.insert(i, kept);
        }
    }
    out
}

/// Some commands and their keys in preset `p`, to tell the presets apart.
pub fn examples(p: Preset) -> Vec<(&'static str, String)> {
    let menu = layout(p).menu;
    let commands = shortcuts::menu_commands();
    let some = [
        ("IDM_EDIT_LINE_UP", "Move line up"),
        ("IDM_EDIT_BLOCK_COMMENT", "Toggle comment"),
        ("IDM_SETTING_PREFERENCE", "Preferences"),
        ("IDM_SEARCH_GOTOLINE", "Go to line"),
        ("IDM_FILE_OPEN", "Open a file"),
    ];
    some.iter()
        .filter_map(|(name, what)| {
            let id = resources::command_id(name)?;
            let key = match menu.iter().rev().find(|m| m.0 == id) {
                Some((_, key)) => *key,
                None => commands.iter().find(|c| c.0 == id)?.1,
            };
            Some((*what, shortcuts::label(&key?)))
        })
        .collect()
}

/// Gives the menu commands the keys of preset `p`, and saves
/// shortcuts.xml.
pub fn apply(app: &mut App, p: Preset) {
    let commands = shortcuts::menu_commands();
    // Notepad++'s keys first, for the commands whose key was changed
    let changed = shortcuts::current(app).internal;
    for (id, _) in changed {
        let default = commands.iter().find(|c| c.0 == id).and_then(|c| c.1);
        shortcuts::set_key(app, id, default);
    }
    let layout = layout(p);
    for (id, key) in layout.menu {
        shortcuts::set_key(app, id, key);
    }
    app.scintilla_keys = shortcuts::ScintillaKeys::default();
    app.scintilla_keys.changed.extend(layout.sci);
    shortcuts::save(app);
}

/// Applies a preset and shows it as the one chosen on the page.
pub fn choose(app: &mut App, p: Preset) {
    apply(app, p);
    app.dialogs
        .preference_page_mut(PAGE)
        .selected
        .insert(PRESET.to_string(), p.index());
}

/// Vim mode on or off, as Preferences > Keymap has it. Helix mode goes when
/// Vim's comes.
pub fn set_vim(app: &mut App, on: bool) {
    let page = app.dialogs.preference_page_mut(PAGE);
    page.set_checked(crate::vim::VIM_ENABLE, on);
    if on {
        page.set_checked(crate::helix::HELIX_ENABLE, false);
    }
}

// ----- the page ------------------------------------------------------------

/// The page's defaults: Vim mode off, Notepad++'s keys.
pub fn defaults(title: &str, d: &mut DialogState) {
    if title == PAGE {
        d.set_items(PRESET, &PRESETS);
        d.set_checked(crate::vim::VIM_CTRL, true);
        d.set_checked(crate::vim::VIM_SMARTCASE, true);
        d.set_checked(crate::which_key::WHICH_KEY, true);
        d.set_text(INFO, info(Preset::NotepadPlusPlus));
    }
}

/// Before each frame of the page.
pub fn sync_page(d: &mut DialogState) {
    d.set_items(PRESET, &PRESETS);
    let p = Preset::from_index(crate::prefs::choice(d, PRESET));
    d.set_text(INFO, crate::native_lang::ui(info(p)));
    let vim = d.checked(crate::vim::VIM_ENABLE);
    let on = vim || d.checked(crate::helix::HELIX_ENABLE);
    for id in [crate::vim::VIM_CTRL, crate::vim::VIM_CLIPBOARD] {
        crate::prefs::grey(d, id, !on);
    }
    crate::prefs::grey(d, crate::vim::VIM_SMARTCASE, !vim);
}

/// The page's buttons.
pub fn page_events(app: &mut App, ctx: &egui::Context, events: &DialogEvents) {
    // Vim and Helix take turns
    let page = app.dialogs.preference_page_mut(PAGE);
    for id in [events.clicked.as_deref(), events.changed.as_deref()]
        .into_iter()
        .flatten()
    {
        if id == crate::vim::VIM_ENABLE && page.checked(id) {
            page.set_checked(crate::helix::HELIX_ENABLE, false);
        } else if id == crate::helix::HELIX_ENABLE && page.checked(id) {
            page.set_checked(crate::vim::VIM_ENABLE, false);
        }
    }
    match events.clicked.as_deref() {
        Some(APPLY) => {
            let p = Preset::from_index(crate::prefs::choice(
                app.dialogs.preference_page(PAGE),
                PRESET,
            ));
            apply(app, p);
            let note = format!(
                "{} keys applied. The Shortcut Mapper shows and changes every key.",
                p.name()
            );
            app.dialogs
                .preference_page_mut(PAGE)
                .set_text(STATUS, &note);
            app.notify(ctx, note);
        }
        Some(MAPPER) => {
            app.dialogs.preferences_open = false;
            shortcuts::open_mapper(app, 0);
        }
        _ => {}
    }
}

// ----- the commands ----------------------------------------------------------

pub fn palette_entries() -> Vec<(String, i32)> {
    vec![
        ("Settings: Toggle Vim Mode".into(), CMD_VIM_TOGGLE),
        ("Settings: Keymap: Notepad++".into(), CMD_KEYMAP_NPP),
        ("Settings: Keymap: VS Code".into(), CMD_KEYMAP_VSCODE),
        ("Settings: Keymap: Sublime Text".into(), CMD_KEYMAP_SUBLIME),
        ("Settings: Keymap: JetBrains".into(), CMD_KEYMAP_JETBRAINS),
        ("Settings: Keymap: Emacs".into(), CMD_KEYMAP_EMACS),
        ("Settings: Keymap: Zed".into(), CMD_KEYMAP_ZED),
        ("View: Show All Commands".into(), CMD_COMMAND_PALETTE),
        ("Settings: Toggle Helix Mode".into(), CMD_HELIX_TOGGLE),
        ("Edit: Delete Line".into(), CMD_DELETE_LINE),
        ("Edit: Select Line".into(), CMD_SELECT_LINE),
    ]
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_VIM_TOGGLE | CMD_HELIX_TOGGLE => {
            let (this, other, name) = if id == CMD_VIM_TOGGLE {
                (crate::vim::VIM_ENABLE, crate::helix::HELIX_ENABLE, "Vim")
            } else {
                (crate::helix::HELIX_ENABLE, crate::vim::VIM_ENABLE, "Helix")
            };
            let page = app.dialogs.preference_page_mut(PAGE);
            let on = !page.checked(this);
            page.set_checked(this, on);
            if on {
                page.set_checked(other, false);
            }
            let state = if on { "on" } else { "off" };
            app.notify(ctx, format!("{name} mode {state}"));
        }
        CMD_COMMAND_PALETTE => {
            if !app.palette_disabled() {
                app.palette.show(">");
            }
        }
        CMD_KEYMAP_NPP | CMD_KEYMAP_VSCODE | CMD_KEYMAP_SUBLIME | CMD_KEYMAP_JETBRAINS
        | CMD_KEYMAP_EMACS | CMD_KEYMAP_ZED => {
            let p = match id {
                CMD_KEYMAP_VSCODE => Preset::VsCode,
                CMD_KEYMAP_SUBLIME => Preset::Sublime,
                CMD_KEYMAP_JETBRAINS => Preset::JetBrains,
                CMD_KEYMAP_EMACS => Preset::Emacs,
                CMD_KEYMAP_ZED => Preset::Zed,
                _ => Preset::NotepadPlusPlus,
            };
            choose(app, p);
            app.notify(ctx, crate::said!("{} keys applied", p.name()));
        }
        CMD_DELETE_LINE | CMD_SELECT_LINE => {
            if app.tabs.is_empty() {
                return;
            }
            let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
            if id == CMD_DELETE_LINE && app.tabs[index].view.read_only {
                return;
            }
            let doc = &mut app.tabs[index].doc;
            if id == CMD_DELETE_LINE {
                delete_line(doc);
            } else {
                select_line(doc);
            }
            app.tab().view.reveal_caret = true;
        }
        _ => {}
    }
}

/// Deletes the lines of the selection (VS Code's Ctrl+Shift+K).
pub fn delete_line(doc: &mut nex_core::Document) {
    let sel = doc.sel;
    let l1 = doc.line_of(sel.start());
    let mut l2 = doc.line_of(sel.end());
    if l2 > l1 && sel.end() == doc.line_start(l2) {
        l2 -= 1;
    }
    let col = sel.caret - doc.line_start(doc.line_of(sel.caret));
    doc.begin_undo_group();
    let last = doc.len_lines() - 1;
    if l2 >= last && l1 > 0 {
        let s = doc.line_end(l1 - 1);
        doc.replace_range(s, doc.len_chars(), "");
    } else {
        doc.replace_range(doc.line_start(l1), doc.line_full_end(l2), "");
    }
    doc.end_undo_group();
    let l = l1.min(doc.len_lines() - 1);
    let p = (doc.line_start(l) + col).min(doc.line_end(l));
    doc.set_caret(p, false);
}

/// Selects the caret's line, or one more line (Ctrl+L).
pub fn select_line(doc: &mut nex_core::Document) {
    let sel = doc.sel;
    if sel.is_empty() {
        let l = doc.line_of(sel.caret);
        doc.select(doc.line_start(l), doc.line_full_end(l));
    } else {
        // a selection that ends at a line start takes in that line too
        let l1 = doc.line_of(sel.start());
        let l2 = doc.line_of(sel.end());
        doc.select(doc.line_start(l1), doc.line_full_end(l2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_parse() {
        let k = parse_key("Ctrl+Shift+K").unwrap();
        assert_eq!(k.logical_key, Key::K);
        assert!(k.modifiers.ctrl && k.modifiers.shift && !k.modifiers.alt);
        assert_eq!(parse_key("Ctrl+/").unwrap().logical_key, Key::Slash);
        assert_eq!(parse_key("Shift+F12").unwrap().logical_key, Key::F12);
        assert_eq!(parse_key("Ctrl+`").unwrap().logical_key, Key::Backtick);
        assert!(parse_key("").is_none());
        for p in [
            Preset::VsCode,
            Preset::Sublime,
            Preset::JetBrains,
            Preset::Emacs,
            Preset::Zed,
        ] {
            for (to, spec) in bindings(p) {
                assert!(spec.is_empty() || parse_key(spec).is_some(), "{spec}");
                match to {
                    To::Menu(name) => assert!(resources::command_id(name).is_some(), "{name}"),
                    To::Sci(name) => assert!(
                        shortcuts::SCINTILLA_KEYS.iter().any(|(n, _, _)| *n == name),
                        "{name}"
                    ),
                    To::Id(_) => {}
                }
            }
            // one key, one command
            let mut seen = std::collections::HashSet::new();
            for (_, spec) in bindings(p) {
                if !spec.is_empty() {
                    assert!(seen.insert(spec), "{spec} twice");
                }
            }
        }
    }

    /// After a preset, no key is left on two commands, in the menus or of
    /// Scintilla, and none is one that starts a two-key command.
    #[test]
    fn presets_leave_no_clash() {
        let clipboard: Vec<i32> = ["IDM_EDIT_CUT", "IDM_EDIT_COPY", "IDM_EDIT_PASTE"]
            .iter()
            .filter_map(|n| resources::command_id(n))
            .collect();
        let commands = shortcuts::menu_commands();
        for i in 1..PRESETS.len() {
            let p = Preset::from_index(i);
            assert_eq!(p.index(), i);
            let layout = layout(p);
            let mut keys: std::collections::HashMap<i32, KeyboardShortcut> = commands
                .iter()
                .filter_map(|(id, key, _)| Some((*id, (*key)?)))
                .collect();
            for (id, key) in &layout.menu {
                match key {
                    Some(k) => keys.insert(*id, *k),
                    None => keys.remove(id),
                };
            }
            // every key of the preset is on a command that exists
            for (to, spec) in bindings(p) {
                let id = match to {
                    To::Menu(name) => resources::command_id(name),
                    To::Id(id) => Some(id),
                    To::Sci(_) => continue,
                };
                let there = id.is_some_and(|id| commands.iter().any(|c| c.0 == id));
                assert!(there, "{p:?}: {to:?} ({spec}) can have no key");
            }
            let starts: Vec<KeyboardShortcut> =
                prefixes(p).iter().filter_map(|k| parse_key(k)).collect();
            let mut seen = std::collections::HashMap::new();
            for (id, k) in keys.iter().filter(|(id, _)| !clipboard.contains(id)) {
                let name = &commands.iter().find(|c| c.0 == *id).unwrap().2;
                assert!(!starts.contains(k), "{p:?}: {k:?} on {name}");
                if let Some(other) = seen.insert(*k, name) {
                    panic!("{p:?}: {k:?} on {name} and {other}");
                }
            }
            for (i, (name, _, _)) in shortcuts::SCINTILLA_KEYS.iter().enumerate() {
                let own = shortcuts::scintilla_defaults(i);
                for k in layout.sci.get(&i).unwrap_or(&own) {
                    assert!(!starts.contains(k), "{p:?}: {k:?} on {name}");
                    // Undo, Select All... are in the menus too, by the same key
                    if !own.contains(k) || layout.sci.contains_key(&i) {
                        assert!(!seen.contains_key(k), "{p:?}: {k:?} on {name} and a menu");
                    }
                }
            }
        }
    }

    #[test]
    fn chords_resolve() {
        for i in 0..PRESETS.len() {
            let p = Preset::from_index(i);
            for prefix in prefixes(p) {
                let table = chord_table(p, prefix);
                assert!(!table.is_empty() && parse_key(prefix).is_some());
                for (c, to, _) in table {
                    if let To::Menu(name) = to {
                        assert!(resources::command_id(name).is_some(), "{name}");
                    }
                    if let To::Sci(name) = to {
                        let i = shortcuts::SCINTILLA_KEYS.iter().position(|k| k.0 == *name);
                        assert!(!shortcuts::scintilla_defaults(i.unwrap()).is_empty());
                    }
                    assert_eq!(table.iter().filter(|x| x.0 == *c).count(), 1, "{c:?}");
                }
                assert_eq!(chord_hints(p, prefix).len(), table.len());
            }
        }
        for (key, c) in [
            (Key::S, 's'),
            (Key::Num0, '0'),
            (Key::OpenBracket, '['),
            (Key::Slash, '/'),
            (Key::Backslash, '\\'),
        ] {
            assert_eq!(ctrl_char(key), Some(c));
        }
        assert_eq!(ctrl_char(Key::F1), None);
    }

    #[test]
    fn line_commands() {
        let mut d = nex_core::Document::from_bytes(b"a\nb\nc");
        d.set_caret(2, false);
        delete_line(&mut d);
        assert_eq!(d.text(), "a\nc");
        let mut d = nex_core::Document::from_bytes(b"a\nb\nc");
        select_line(&mut d);
        assert_eq!((d.sel.start(), d.sel.end()), (0, 2));
        select_line(&mut d);
        assert_eq!((d.sel.start(), d.sel.end()), (0, 4));
    }

    #[test]
    fn page_template() {
        let dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_KEYMAP");
        for id in [
            crate::vim::VIM_ENABLE,
            crate::vim::VIM_CTRL,
            crate::vim::VIM_CLIPBOARD,
            crate::vim::VIM_SMARTCASE,
            crate::helix::HELIX_ENABLE,
            crate::which_key::WHICH_KEY,
            PRESET,
            APPLY,
            MAPPER,
        ] {
            assert!(dlg.controls.iter().any(|c| c.id_name == id), "{id}");
        }
        assert!(crate::dialogs::PREFERENCE_PAGES
            .iter()
            .any(|(t, d)| *t == PAGE && *d == "IDD_PREFERENCE_SUB_KEYMAP"));
    }
}
