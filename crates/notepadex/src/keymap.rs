//! Preferences > Keymap (NotepadEX's own page): Vim and Helix modes (see
//! vim.rs and helix.rs), the which-key popup (which_key.rs) and keymap
//! presets. A preset gives the menu commands the keys of VS Code, Sublime
//! Text, JetBrains IDEs or Emacs, in shortcuts.xml like any change of the
//! Shortcut Mapper; "Notepad++" puts Notepad++'s keys back. Macros and Run
//! commands keep their keys. Emacs's two-key commands (Ctrl+X Ctrl+S...)
//! are [`chord_frame`]'s.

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

pub fn handles(id: i32) -> bool {
    (CMD_VIM_TOGGLE..=CMD_COMMAND_PALETTE).contains(&id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    NotepadPlusPlus,
    VsCode,
    Sublime,
    JetBrains,
    Emacs,
}

pub const PRESETS: [&str; 5] = [
    "Notepad++ (default)",
    "VS Code",
    "Sublime Text",
    "JetBrains (IntelliJ, PyCharm...)",
    "Emacs",
];

impl Preset {
    pub fn from_index(i: usize) -> Preset {
        match i {
            1 => Preset::VsCode,
            2 => Preset::Sublime,
            3 => Preset::JetBrains,
            4 => Preset::Emacs,
            _ => Preset::NotepadPlusPlus,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Preset::NotepadPlusPlus => "Notepad++",
            Preset::VsCode => "VS Code",
            Preset::Sublime => "Sublime Text",
            Preset::JetBrains => "JetBrains",
            Preset::Emacs => "Emacs",
        }
    }
}

/// The preset chosen on the page (Emacs turns on the Ctrl+X chords).
pub fn chosen(app: &App) -> Preset {
    Preset::from_index(crate::prefs::choice(
        app.dialogs.preference_page(PAGE),
        PRESET,
    ))
}

/// What a key of a preset goes to.
#[derive(Clone, Copy, Debug)]
enum To {
    /// A menu command, by its Notepad++ name.
    Menu(&'static str),
    /// One of NotepadEX's own commands.
    Id(i32),
    /// A Scintilla command of the Shortcut Mapper: "" frees its keys,
    /// a key is added to them.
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
            (Id(crate::zen::CMD_ZEN), ""),
            (Menu("IDM_VIEW_POSTIT"), ""),
            (Menu("IDM_FILE_RELOAD"), ""),
            (lsp(crate::lsp::CMD_LSP_DOCUMENT_SYMBOLS), "Ctrl+R"),
            (lsp(crate::lsp::CMD_LSP_WORKSPACE_SYMBOLS), "Ctrl+Shift+R"),
            (lsp(crate::lsp::CMD_LSP_DEFINITION), "F12"),
            (Sci("SCI_LINECUT"), ""),
            (Sci("SCI_LINEDELETE"), ""),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
        ],
        // IntelliJ IDEA's default keymap for Windows and Linux
        Preset::JetBrains => vec![
            (Menu("IDM_EDIT_DUP_LINE"), "Ctrl+D"),
            (Id(CMD_DELETE_LINE), "Ctrl+Y"),
            (Menu("IDM_EDIT_LINE_UP"), "Shift+Alt+Up"),
            (Menu("IDM_EDIT_LINE_DOWN"), "Shift+Alt+Down"),
            (Menu("IDM_EDIT_BLOCK_COMMENT"), "Ctrl+/"),
            (Menu("IDM_EDIT_STREAM_COMMENT"), "Ctrl+Shift+/"),
            (Menu("IDM_EDIT_BLOCK_UNCOMMENT"), ""),
            (Menu("IDM_EDIT_JOIN_LINES"), "Ctrl+Shift+J"),
            (Menu("IDM_EDIT_MULTISELECTNEXT"), "Alt+J"),
            (Menu("IDM_EDIT_MULTISELECTALL"), "Ctrl+Alt+Shift+J"),
            (Menu("IDM_SEARCH_GOTOMATCHINGBRACE"), "Ctrl+Shift+M"),
            (Id(crate::live_markdown::CMD_LIVE_MARKDOWN), ""),
            (Menu("IDM_SEARCH_REPLACE"), "Ctrl+R"),
            (Menu("IDM_FILE_RELOAD"), ""),
            (Menu("IDM_FILE_CLOSE"), "Ctrl+F4"),
            (Menu("IDM_EDIT_BLANKLINEBELOWCURRENT"), "Shift+Enter"),
            (Menu("IDM_EDIT_BLANKLINEABOVECURRENT"), "Ctrl+Alt+Enter"),
            (Menu("IDM_EDIT_UPPERCASE"), ""),
            (Menu("IDM_EDIT_INVERTCASE"), "Ctrl+Shift+U"),
            (Menu("IDM_VIEW_FILEBROWSER"), "Alt+1"),
            (Menu("IDM_VIEW_FOLD_1"), ""),
            (Menu("IDM_VIEW_FOLD_6"), ""),
            (Menu("IDM_EDIT_BEGINENDSELECT"), ""),
            (Menu("IDM_SEARCH_SELECTMATCHINGBRACES"), ""),
            (Menu("IDM_EDIT_LTR"), ""),
            (Menu("IDM_FILE_PRINT"), ""),
            (Menu("IDM_FILE_CLOSEALL"), ""),
            (Menu("IDM_SEARCH_TOGGLE_BOOKMARK"), "F11"),
            (Menu("IDM_VIEW_FULLSCREENTOGGLE"), ""),
            (Id(crate::file_finder::CMD_GO_TO_FILE), "Ctrl+Shift+N"),
            (Id(crate::navigation::CMD_GO_BACK), "Ctrl+Alt+Left"),
            (Id(crate::navigation::CMD_GO_FORWARD), "Ctrl+Alt+Right"),
            (Id(crate::terminal::CMD_TERMINAL), "Alt+F12"),
            (lsp(crate::lsp::CMD_LSP_DEFINITION), "Ctrl+B"),
            (lsp(crate::lsp::CMD_LSP_IMPLEMENTATION), "Ctrl+Alt+B"),
            (lsp(crate::lsp::CMD_LSP_TYPE_DEFINITION), "Ctrl+Shift+B"),
            (lsp(crate::lsp::CMD_LSP_REFERENCES), "Alt+F7"),
            (lsp(crate::lsp::CMD_LSP_RENAME), "Shift+F6"),
            (lsp(crate::lsp::CMD_LSP_FORMAT), "Ctrl+Alt+L"),
            (lsp(crate::lsp::CMD_LSP_ORGANIZE_IMPORTS), "Ctrl+Alt+O"),
            (lsp(crate::lsp::CMD_LSP_CODE_ACTIONS), "Alt+Enter"),
            (lsp(crate::lsp::CMD_LSP_SIGNATURE), "Ctrl+P"),
            (lsp(crate::lsp::CMD_LSP_DOCUMENT_SYMBOLS), "Ctrl+F12"),
            (
                lsp(crate::lsp::CMD_LSP_WORKSPACE_SYMBOLS),
                "Ctrl+Alt+Shift+N",
            ),
            (lsp(crate::lsp::CMD_LSP_EXPAND_SELECTION), "Ctrl+W"),
            (lsp(crate::lsp::CMD_LSP_SHRINK_SELECTION), "Ctrl+Shift+W"),
            (lsp(crate::lsp::CMD_LSP_PROBLEMS), "Alt+6"),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
            (Sci("SCI_LINEDELETE"), ""),
        ],
        // GNU Emacs's own keys; the two-key ones are in CTRL_X and ALT_G
        Preset::Emacs => vec![
            (Sci("SCI_CHARRIGHT"), "Ctrl+F"),
            (Sci("SCI_CHARLEFT"), "Ctrl+B"),
            (Sci("SCI_LINEDOWN"), "Ctrl+N"),
            (Sci("SCI_LINEUP"), "Ctrl+P"),
            (Sci("SCI_VCHOME"), "Ctrl+A"),
            (Sci("SCI_LINEEND"), "Ctrl+E"),
            (Sci("SCI_WORDRIGHT"), "Alt+F"),
            (Sci("SCI_WORDLEFT"), "Alt+B"),
            (Sci("SCI_DOCUMENTSTART"), "Alt+Shift+,"),
            (Sci("SCI_DOCUMENTEND"), "Alt+Shift+."),
            (Sci("SCI_PAGEDOWN"), "Ctrl+V"),
            (Sci("SCI_PAGEUP"), "Alt+V"),
            (Sci("SCI_CLEAR"), "Ctrl+D"),
            (Sci("SCI_DELWORDRIGHT"), "Alt+D"),
            (Sci("SCI_DELWORDLEFT"), "Alt+Backspace"),
            (Sci("SCI_DELLINERIGHT"), "Ctrl+K"),
            (Sci("SCI_LINETRANSPOSE"), "Ctrl+T"),
            (Sci("SCI_CUT"), "Ctrl+W"),
            (Sci("SCI_COPY"), "Alt+W"),
            (Sci("SCI_PASTE"), "Ctrl+Y"),
            (Sci("SCI_UNDO"), "Ctrl+/"),
            (Sci("SCI_SCROLLCARET"), "Ctrl+L"),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
            (Sci("SCI_SELECTALL"), ""),
            (Sci("SCI_REDO"), ""),
            (Menu("IDM_SEARCH_FINDINCREMENT"), "Ctrl+S"),
            (Menu("IDM_SEARCH_FIND"), "Ctrl+R"),
            (Menu("IDM_SEARCH_REPLACE"), "Alt+Shift+5"),
            (Menu("IDM_VIEW_UNFOLD_5"), ""),
            (Menu("IDM_EDIT_BLOCK_COMMENT"), "Alt+;"),
            (Menu("IDM_EDIT_UPPERCASE"), "Alt+U"),
            (Menu("IDM_EDIT_LOWERCASE"), "Alt+L"),
            (Menu("IDM_EDIT_PROPERCASE_FORCE"), "Alt+C"),
            (Menu("IDM_EDIT_REDO"), "Ctrl+Shift+/"),
            (Menu("IDM_EDIT_COLUMNMODE"), ""),
            (Menu("IDM_SEARCH_GOTOMATCHINGBRACE"), ""),
            (Menu("IDM_FILE_NEW"), ""),
            (Menu("IDM_FILE_PRINT"), ""),
            (Menu("IDM_FILE_SAVE"), ""),
            (Menu("IDM_FILE_RELOAD"), ""),
            (Menu("IDM_FILE_CLOSE"), ""),
            (Menu("IDM_EDIT_BLOCK_COMMENT_SET"), ""),
            (Menu("IDM_SEARCH_GOTOLINE"), ""),
            (Menu("IDM_EDIT_CUT"), ""),
            (Menu("IDM_EDIT_PASTE"), ""),
        ],
    }
}

/// A key after a chord's prefix: Ctrl+letter or a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cont {
    Ctrl(char),
    Plain(char),
}

/// Emacs's Ctrl+X commands.
const CTRL_X: &[(Cont, To, &str)] = &[
    (Cont::Ctrl('s'), To::Menu("IDM_FILE_SAVE"), "Save"),
    (Cont::Ctrl('w'), To::Menu("IDM_FILE_SAVEAS"), "Save as"),
    (Cont::Plain('s'), To::Menu("IDM_FILE_SAVEALL"), "Save all"),
    (Cont::Ctrl('f'), To::Menu("IDM_FILE_OPEN"), "Open a file"),
    (
        Cont::Plain('k'),
        To::Menu("IDM_FILE_CLOSE"),
        "Close the tab",
    ),
    (
        Cont::Plain('b'),
        To::Menu("IDM_WINDOW_WINDOWS"),
        "Switch tab",
    ),
    (Cont::Ctrl('c'), To::Menu("IDM_FILE_EXIT"), "Exit"),
    (
        Cont::Plain('h'),
        To::Menu("IDM_EDIT_SELECTALL"),
        "Select all",
    ),
    (Cont::Plain('u'), To::Menu("IDM_EDIT_UNDO"), "Undo"),
    (
        Cont::Plain('o'),
        To::Menu("IDM_VIEW_SWITCHTO_OTHER_VIEW"),
        "Other view",
    ),
    (
        Cont::Plain('2'),
        To::Menu("IDM_VIEW_CLONE_TO_ANOTHER_VIEW"),
        "Split",
    ),
    (
        Cont::Plain('d'),
        To::Menu("IDM_VIEW_FILEBROWSER"),
        "Explorer",
    ),
    (
        Cont::Plain('('),
        To::Menu("IDM_MACRO_STARTRECORDINGMACRO"),
        "Start a macro",
    ),
    (
        Cont::Plain(')'),
        To::Menu("IDM_MACRO_STOPRECORDINGMACRO"),
        "Stop the macro",
    ),
    (
        Cont::Plain('e'),
        To::Menu("IDM_MACRO_PLAYBACKRECORDEDMACRO"),
        "Run the macro",
    ),
    (Cont::Ctrl('u'), To::Menu("IDM_EDIT_UPPERCASE"), "Uppercase"),
    (Cont::Ctrl('l'), To::Menu("IDM_EDIT_LOWERCASE"), "Lowercase"),
    (Cont::Plain('g'), To::Id(crate::git::CMD_GIT_PANEL), "Git"),
];

/// Emacs's Alt+G commands.
const ALT_G: &[(Cont, To, &str)] = &[
    (
        Cont::Plain('g'),
        To::Menu("IDM_SEARCH_GOTOLINE"),
        "Go to line",
    ),
    (
        Cont::Plain('n'),
        To::Menu("IDM_SEARCH_GOTONEXTFOUND"),
        "Next search result",
    ),
    (
        Cont::Plain('p'),
        To::Menu("IDM_SEARCH_GOTOPREVFOUND"),
        "Previous search result",
    ),
];

fn chord_table(prefix: &str) -> &'static [(Cont, To, &'static str)] {
    match prefix {
        "Ctrl+X" => CTRL_X,
        "Alt+G" => ALT_G,
        _ => &[],
    }
}

/// The which-key popup's lines for a chord's prefix.
pub fn chord_hints(prefix: &str) -> Vec<(String, String)> {
    chord_table(prefix)
        .iter()
        .map(|(c, _, what)| {
            let key = match c {
                Cont::Ctrl(c) => format!("Ctrl+{}", c.to_ascii_uppercase()),
                Cont::Plain(c) => c.to_string(),
            };
            (key, (*what).to_string())
        })
        .collect()
}

/// The Emacs keymap's chord being typed.
#[derive(Default)]
pub struct Chords {
    /// Its prefix ("Ctrl+X").
    pub pending: Option<&'static str>,
    /// The which-key popup: what it shows and since when (ctx time).
    pub popup: Option<(String, f64)>,
}

/// Every frame, after Vim and Helix and before the shortcuts: Emacs's
/// Ctrl+X and Alt+G chords, Alt+X (the command palette), and Ctrl+V
/// (Page Down) which the window gives as a paste.
pub fn chord_frame(app: &mut App, ctx: &egui::Context, commands: &mut Vec<i32>) {
    if chosen(app) != Preset::Emacs {
        app.chords.pending = None;
        return;
    }
    // in the editor, or with nothing else taking the keys
    let editor = !app.tabs.is_empty() && {
        let id = app.tabs[app.active.min(app.tabs.len() - 1)].id;
        ctx.memory(|m| m.has_focus(egui::Id::unique(("editor", id))))
    };
    if !editor && ctx.memory(|m| m.focused().is_some()) {
        app.chords.pending = None;
        return;
    }
    let (ctrl, shift) = ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
    let mut events = ctx.input_mut(|i| std::mem::take(&mut i.events));
    let mut kept = Vec::with_capacity(events.len());
    let mut note = None;
    for ev in events.drain(..) {
        use egui::Event as E;
        let Some(prefix) = app.chords.pending else {
            match &ev {
                E::Key {
                    key: Key::X,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.ctrl && !modifiers.alt && !modifiers.shift => {
                    app.chords.pending = Some("Ctrl+X");
                }
                E::Cut if ctrl && !shift => app.chords.pending = Some("Ctrl+X"),
                E::Key {
                    key: Key::G,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                    app.chords.pending = Some("Alt+G");
                }
                E::Key {
                    key: Key::X,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.alt && !modifiers.ctrl && !modifiers.shift => {
                    commands.push(CMD_COMMAND_PALETTE);
                }
                // Ctrl+V: Page Down
                E::Paste(_) if ctrl && !shift => kept.push(E::Key {
                    key: Key::PageDown,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }),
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
                if modifiers.ctrl || modifiers.command {
                    match crate::vim::ctrl_char(*key) {
                        // Ctrl+G cancels, as in Emacs
                        Some('g') => {
                            app.chords.pending = None;
                            note = Some(format!("{prefix} Ctrl+G: cancelled"));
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
        let found = chord_table(prefix).iter().find(|(c, _, _)| *c == cont);
        let id = found.and_then(|(_, to, _)| match to {
            To::Menu(name) => resources::command_id(name),
            To::Id(id) => Some(*id),
            To::Sci(_) => None,
        });
        match id {
            Some(id) => commands.push(id),
            None => {
                let key = match cont {
                    Cont::Ctrl(c) => format!("Ctrl+{}", c.to_ascii_uppercase()),
                    Cont::Plain(c) => c.to_string(),
                };
                note = Some(format!("{prefix} {key} is undefined"));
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

/// What the page says a preset changes.
fn info(p: Preset) -> &'static str {
    match p {
        Preset::NotepadPlusPlus => "Notepad++'s own keys for every menu command and Scintilla command. Macros and Run commands keep theirs.",
        Preset::VsCode => "Ctrl+D next occurrence, Ctrl+Shift+L all occurrences, Ctrl+/ comment, Alt+Up/Down move line, Shift+Alt+Down duplicate, Ctrl+Shift+K delete line, Ctrl+L select line, Ctrl+B Folder as Workspace, Ctrl+` terminal, F12 definition, F2 rename, Shift+Alt+F format.",
        Preset::Sublime => "Ctrl+D next occurrence, Alt+F3 all occurrences, Ctrl+Shift+D duplicate, Ctrl+Shift+K delete line, Ctrl+L select line, Ctrl+/ comment, Ctrl+M matching bracket, Ctrl+R go to symbol, Ctrl+I incremental find, F9 sort lines, Shift+F11 distraction free.",
        Preset::JetBrains => "Ctrl+D duplicate, Ctrl+Y delete line, Ctrl+W expand selection, Alt+J next occurrence, Ctrl+/ comment, Shift+Alt+Up/Down move line, Ctrl+B definition, Alt+F7 usages, Shift+F6 rename, Ctrl+Alt+L reformat, Alt+Enter actions, Ctrl+Shift+N go to file, Ctrl+F4 close.",
        Preset::Emacs => "Ctrl+F/B/N/P move, Ctrl+A/E line start/end, Alt+F/B words, Ctrl+K kill line, Ctrl+W cut, Alt+W copy, Ctrl+Y paste, Ctrl+/ undo, Ctrl+S search, Alt+X commands; Ctrl+X Ctrl+S save, Ctrl+X Ctrl+F open, Ctrl+X k close, Ctrl+X b switch, Alt+G G go to line.",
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
                    // a key joins the command's own keys
                    let keys = match key {
                        Some(k) => {
                            let mut keys = app.scintilla_keys.keys(i);
                            if !keys.contains(&k) {
                                keys.push(k);
                            }
                            sci_given.push((i, k));
                            keys
                        }
                        None => Vec::new(),
                    };
                    app.scintilla_keys.changed.insert(i, keys);
                }
            }
        }
    }
    // the other Scintilla commands lose the keys the preset gave these,
    // and every one the keys that start Emacs's chords
    let prefixes: Vec<KeyboardShortcut> = if p == Preset::Emacs {
        ["Ctrl+X", "Alt+G", "Alt+X"]
            .iter()
            .filter_map(|k| parse_key(k))
            .collect()
    } else {
        Vec::new()
    };
    for i in 0..shortcuts::SCINTILLA_KEYS.len() {
        let keys = app.scintilla_keys.keys(i);
        let kept: Vec<KeyboardShortcut> = keys
            .iter()
            .filter(|k| !prefixes.contains(k) && !sci_given.iter().any(|(j, g)| g == *k && *j != i))
            .copied()
            .collect();
        if kept != keys {
            app.scintilla_keys.changed.insert(i, kept);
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
        | CMD_KEYMAP_EMACS => {
            let i = match id {
                CMD_KEYMAP_JETBRAINS => 3,
                CMD_KEYMAP_EMACS => 4,
                _ => (id - CMD_KEYMAP_NPP) as usize,
            };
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
        for p in [
            Preset::VsCode,
            Preset::Sublime,
            Preset::JetBrains,
            Preset::Emacs,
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

    /// After a preset, no key is left on two menu commands, and the keys
    /// the preset gives Scintilla commands are off the menu commands.
    #[test]
    fn presets_leave_no_clash() {
        for p in [Preset::JetBrains, Preset::Emacs] {
            let mut keys: std::collections::HashMap<i32, KeyboardShortcut> =
                std::collections::HashMap::new();
            for (id, key, _) in shortcuts::menu_commands() {
                if let Some(k) = key {
                    keys.insert(id, k);
                }
            }
            let mut sci = Vec::new();
            for (to, spec) in bindings(p) {
                let key = parse_key(spec);
                let id = match to {
                    To::Menu(name) => resources::command_id(name),
                    To::Id(id) => Some(id),
                    To::Sci(_) => {
                        sci.extend(key);
                        None
                    }
                };
                if let Some(id) = id {
                    match key {
                        Some(k) => keys.insert(id, k),
                        None => keys.remove(&id),
                    };
                }
            }
            // the clipboard commands keep their keys in the editor anyway
            let clipboard: Vec<i32> = ["IDM_EDIT_CUT", "IDM_EDIT_COPY", "IDM_EDIT_PASTE"]
                .iter()
                .filter_map(|n| resources::command_id(n))
                .collect();
            let mut seen: std::collections::HashMap<KeyboardShortcut, i32> =
                std::collections::HashMap::new();
            for (id, k) in &keys {
                if clipboard.contains(id) {
                    continue;
                }
                if let Some(other) = seen.insert(*k, *id) {
                    panic!("{p:?}: {k:?} on {id} and {other}");
                }
                assert!(
                    !sci.contains(k),
                    "{p:?}: {k:?} on {id} and a Scintilla command"
                );
            }
        }
    }

    #[test]
    fn chords_resolve() {
        for prefix in ["Ctrl+X", "Alt+G"] {
            let table = chord_table(prefix);
            assert!(!table.is_empty());
            for (c, to, _) in table {
                if let To::Menu(name) = to {
                    assert!(resources::command_id(name).is_some(), "{name}");
                }
                assert_eq!(table.iter().filter(|x| x.0 == *c).count(), 1, "{c:?}");
            }
            assert_eq!(chord_hints(prefix).len(), table.len());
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
