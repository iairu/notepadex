//! Preferences > Keymap (NotepadEX's own page): Vim mode (see vim.rs) and
//! keymap presets. A preset gives the menu commands the keys of VS Code
//! or Sublime Text, in shortcuts.xml like any change of the Shortcut
//! Mapper; "Notepad++" puts Notepad++'s keys back. Macros and Run
//! commands keep their keys.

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

pub fn handles(id: i32) -> bool {
    (CMD_VIM_TOGGLE..=CMD_SELECT_LINE).contains(&id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    NotepadPlusPlus,
    VsCode,
    Sublime,
}

pub const PRESETS: [&str; 3] = ["Notepad++ (default)", "VS Code", "Sublime Text"];

impl Preset {
    pub fn from_index(i: usize) -> Preset {
        match i {
            1 => Preset::VsCode,
            2 => Preset::Sublime,
            _ => Preset::NotepadPlusPlus,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Preset::NotepadPlusPlus => "Notepad++",
            Preset::VsCode => "VS Code",
            Preset::Sublime => "Sublime Text",
        }
    }
}

/// What a key of a preset goes to.
#[derive(Clone, Copy, Debug)]
enum To {
    /// A menu command, by its Notepad++ name.
    Menu(&'static str),
    /// One of NotepadEX's own commands.
    Id(i32),
    /// A Scintilla command of the Shortcut Mapper (its keys are freed).
    Sci(&'static str),
}

/// The keys of a preset: what changes from Notepad++'s. "" takes the
/// command's key away.
fn bindings(p: Preset) -> Vec<(To, &'static str)> {
    use To::*;
    let lsp = |id| Id(id);
    match p {
        Preset::NotepadPlusPlus => Vec::new(),
        Preset::VsCode => vec![
            (Menu("IDM_EDIT_DUP_LINE"), "Shift+Alt+Down"),
            (Menu("IDM_EDIT_LINE_UP"), "Alt+Up"),
            (Menu("IDM_EDIT_LINE_DOWN"), "Alt+Down"),
            (Id(CMD_DELETE_LINE), "Ctrl+Shift+K"),
            (Id(CMD_SELECT_LINE), "Ctrl+L"),
            (Menu("IDM_EDIT_BLOCK_COMMENT"), "Ctrl+/"),
            (Menu("IDM_EDIT_STREAM_COMMENT"), "Shift+Alt+A"),
            (Menu("IDM_EDIT_BLOCK_UNCOMMENT"), ""),
            (Menu("IDM_EDIT_MULTISELECTNEXT"), "Ctrl+D"),
            (Menu("IDM_EDIT_MULTISELECTALL"), "Ctrl+Shift+L"),
            (Menu("IDM_SEARCH_GOTOMATCHINGBRACE"), "Ctrl+Shift+\\"),
            (Menu("IDM_VIEW_FOLD_CURRENT"), "Ctrl+Shift+["),
            (Menu("IDM_VIEW_UNFOLD_CURRENT"), "Ctrl+Shift+]"),
            (Menu("IDM_EDIT_INS_TAB"), "Ctrl+]"),
            (Menu("IDM_EDIT_RMV_TAB"), "Ctrl+["),
            (Menu("IDM_EDIT_BLANKLINEBELOWCURRENT"), "Ctrl+Enter"),
            (Menu("IDM_EDIT_BLANKLINEABOVECURRENT"), "Ctrl+Shift+Enter"),
            (Menu("IDM_EDIT_AUTOCOMPLETE_CURRENTFILE"), "Ctrl+I"),
            (Menu("IDM_EDIT_SPLIT_LINES"), ""),
            (Menu("IDM_VIEW_FILEBROWSER"), "Ctrl+B"),
            (Menu("IDM_VIEW_WRAP"), "Alt+Z"),
            (Menu("IDM_VIEW_POSTIT"), ""),
            (Menu("IDM_SEARCH_NEXT_BOOKMARK"), ""),
            (Menu("IDM_SEARCH_PREV_BOOKMARK"), ""),
            (Id(crate::terminal::CMD_TERMINAL), "Ctrl+`"),
            (lsp(crate::lsp::CMD_LSP_DEFINITION), "F12"),
            (lsp(crate::lsp::CMD_LSP_REFERENCES), "Shift+F12"),
            (lsp(crate::lsp::CMD_LSP_RENAME), "F2"),
            (lsp(crate::lsp::CMD_LSP_FORMAT), "Shift+Alt+F"),
            (lsp(crate::lsp::CMD_LSP_CODE_ACTIONS), "Ctrl+."),
            (lsp(crate::lsp::CMD_LSP_DOCUMENT_SYMBOLS), "Ctrl+Shift+O"),
            (lsp(crate::lsp::CMD_LSP_WORKSPACE_SYMBOLS), "Ctrl+T"),
            (lsp(crate::lsp::CMD_LSP_EXPAND_SELECTION), "Shift+Alt+Right"),
            (lsp(crate::lsp::CMD_LSP_SHRINK_SELECTION), "Shift+Alt+Left"),
            (Sci("SCI_LINECUT"), ""),
            (Sci("SCI_LINEDELETE"), ""),
            (Sci("SCI_LINETRANSPOSE"), ""),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
        ],
        Preset::Sublime => vec![
            (Menu("IDM_EDIT_DUP_LINE"), "Ctrl+Shift+D"),
            (Id(CMD_DELETE_LINE), "Ctrl+Shift+K"),
            (Id(CMD_SELECT_LINE), "Ctrl+L"),
            (Menu("IDM_EDIT_BLOCK_COMMENT"), "Ctrl+/"),
            (Menu("IDM_EDIT_STREAM_COMMENT"), "Ctrl+Shift+/"),
            (Menu("IDM_EDIT_BLOCK_UNCOMMENT"), ""),
            (Menu("IDM_EDIT_MULTISELECTNEXT"), "Ctrl+D"),
            (Menu("IDM_EDIT_MULTISELECTALL"), "Alt+F3"),
            (Menu("IDM_SEARCH_GOTOMATCHINGBRACE"), "Ctrl+M"),
            (Menu("IDM_SEARCH_SELECTMATCHINGBRACES"), "Ctrl+Shift+M"),
            (Menu("IDM_SEARCH_MARK"), ""),
            (Menu("IDM_VIEW_FOLD_CURRENT"), "Ctrl+Shift+["),
            (Menu("IDM_VIEW_UNFOLD_CURRENT"), "Ctrl+Shift+]"),
            (Menu("IDM_EDIT_INS_TAB"), "Ctrl+]"),
            (Menu("IDM_EDIT_RMV_TAB"), "Ctrl+["),
            (Menu("IDM_EDIT_BLANKLINEBELOWCURRENT"), "Ctrl+Enter"),
            (Menu("IDM_EDIT_BLANKLINEABOVECURRENT"), "Ctrl+Shift+Enter"),
            (Menu("IDM_EDIT_AUTOCOMPLETE_CURRENTFILE"), ""),
            (Menu("IDM_SEARCH_FINDINCREMENT"), "Ctrl+I"),
            (Menu("IDM_EDIT_SPLIT_LINES"), ""),
            (Menu("IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING"), "F9"),
            (Menu("IDM_VIEW_DISTRACTIONFREE"), "Shift+F11"),
            (Menu("IDM_VIEW_POSTIT"), ""),
            (Menu("IDM_FILE_RELOAD"), ""),
            (lsp(crate::lsp::CMD_LSP_DOCUMENT_SYMBOLS), "Ctrl+R"),
            (lsp(crate::lsp::CMD_LSP_WORKSPACE_SYMBOLS), "Ctrl+Shift+R"),
            (lsp(crate::lsp::CMD_LSP_DEFINITION), "F12"),
            (Sci("SCI_LINECUT"), ""),
            (Sci("SCI_LINEDELETE"), ""),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
        ],
    }
}

/// What the page says a preset changes.
fn info(p: Preset) -> &'static str {
    match p {
        Preset::NotepadPlusPlus => "Notepad++'s own keys for every menu command and Scintilla command. Macros and Run commands keep theirs.",
        Preset::VsCode => "Ctrl+D next occurrence, Ctrl+Shift+L all occurrences, Ctrl+/ comment, Alt+Up/Down move line, Shift+Alt+Down duplicate, Ctrl+Shift+K delete line, Ctrl+L select line, Ctrl+B Folder as Workspace, Ctrl+` terminal, F12 definition, F2 rename, Shift+Alt+F format.",
        Preset::Sublime => "Ctrl+D next occurrence, Alt+F3 all occurrences, Ctrl+Shift+D duplicate, Ctrl+Shift+K delete line, Ctrl+L select line, Ctrl+/ comment, Ctrl+M matching bracket, Ctrl+R go to symbol, Ctrl+I incremental find, F9 sort lines, Shift+F11 distraction free.",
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
        "/" => Key::Slash,
        "\\" => Key::Backslash,
        "[" => Key::OpenBracket,
        "]" => Key::CloseBracket,
        "`" => Key::Backtick,
        "." => Key::Period,
        k => Key::from_name(k)?,
    };
    Some(KeyboardShortcut::new(m, key))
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
    app.scintilla_keys = shortcuts::ScintillaKeys::default();
    let known: std::collections::HashSet<i32> = commands.iter().map(|c| c.0).collect();
    let mut taken = Vec::new();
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
                shortcuts::set_key(app, id, key);
                if let Some(k) = key {
                    taken.push(k);
                }
            }
            To::Sci(name) => {
                if let Some(i) = shortcuts::SCINTILLA_KEYS
                    .iter()
                    .position(|(n, _, _)| *n == name)
                {
                    app.scintilla_keys.changed.insert(i, Vec::new());
                }
            }
        }
    }
    // the Scintilla commands lose the keys the preset gave menu commands
    for i in 0..shortcuts::SCINTILLA_KEYS.len() {
        let keys = app.scintilla_keys.keys(i);
        let kept: Vec<KeyboardShortcut> = keys
            .iter()
            .filter(|k| !taken.contains(k))
            .copied()
            .collect();
        if kept != keys {
            app.scintilla_keys.changed.insert(i, kept);
        }
    }
    shortcuts::save(app);
}

// ----- the page ------------------------------------------------------------

/// The page's defaults: Vim mode off, Notepad++'s keys.
pub fn defaults(title: &str, d: &mut DialogState) {
    if title == PAGE {
        d.set_items(PRESET, &PRESETS);
        d.set_checked(crate::vim::VIM_CTRL, true);
        d.set_checked(crate::vim::VIM_SMARTCASE, true);
        d.set_text(INFO, info(Preset::NotepadPlusPlus));
    }
}

/// Before each frame of the page.
pub fn sync_page(d: &mut DialogState) {
    d.set_items(PRESET, &PRESETS);
    let p = Preset::from_index(crate::prefs::choice(d, PRESET));
    d.set_text(INFO, crate::native_lang::ui(info(p)));
    let on = d.checked(crate::vim::VIM_ENABLE);
    for id in [
        crate::vim::VIM_CTRL,
        crate::vim::VIM_CLIPBOARD,
        crate::vim::VIM_SMARTCASE,
    ] {
        crate::prefs::grey(d, id, !on);
    }
}

/// The page's buttons.
pub fn page_events(app: &mut App, ctx: &egui::Context, events: &DialogEvents) {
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
        ("Edit: Delete Line".into(), CMD_DELETE_LINE),
        ("Edit: Select Line".into(), CMD_SELECT_LINE),
    ]
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_VIM_TOGGLE => {
            let page = app.dialogs.preference_page_mut(PAGE);
            let on = !page.checked(crate::vim::VIM_ENABLE);
            page.set_checked(crate::vim::VIM_ENABLE, on);
            app.notify(ctx, if on { "Vim mode on" } else { "Vim mode off" });
        }
        CMD_KEYMAP_NPP | CMD_KEYMAP_VSCODE | CMD_KEYMAP_SUBLIME => {
            let i = (id - CMD_KEYMAP_NPP) as usize;
            let p = Preset::from_index(i);
            apply(app, p);
            app.dialogs
                .preference_page_mut(PAGE)
                .selected
                .insert(PRESET.to_string(), i);
            app.notify(ctx, format!("{} keys applied", p.name()));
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
        for p in [Preset::VsCode, Preset::Sublime] {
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
