//! The keymap presets: the keys of Notepad++, VS Code, Sublime Text,
//! JetBrains IDEs, Emacs and Zed, and their two-key commands (chords).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    #[default]
    NotepadPlusPlus,
    VsCode,
    Sublime,
    JetBrains,
    Emacs,
    Zed,
}

/// As the page lists them. The place in the list is what config.xml keeps,
/// so new ones go to the end.
pub const PRESETS: [&str; 6] = [
    "Notepad++ (default)",
    "VS Code",
    "Sublime Text",
    "JetBrains (IntelliJ, PyCharm...)",
    "Emacs",
    "Zed",
];

impl Preset {
    pub fn from_index(i: usize) -> Preset {
        match i {
            1 => Preset::VsCode,
            2 => Preset::Sublime,
            3 => Preset::JetBrains,
            4 => Preset::Emacs,
            5 => Preset::Zed,
            _ => Preset::NotepadPlusPlus,
        }
    }
    pub fn index(self) -> usize {
        match self {
            Preset::NotepadPlusPlus => 0,
            Preset::VsCode => 1,
            Preset::Sublime => 2,
            Preset::JetBrains => 3,
            Preset::Emacs => 4,
            Preset::Zed => 5,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Preset::NotepadPlusPlus => "Notepad++",
            Preset::VsCode => "VS Code",
            Preset::Sublime => "Sublime Text",
            Preset::JetBrains => "JetBrains",
            Preset::Emacs => "Emacs",
            Preset::Zed => "Zed",
        }
    }
}

/// What a key of a preset goes to.
#[derive(Clone, Copy, Debug)]
pub enum To {
    /// A menu command, by its Notepad++ name.
    Menu(&'static str),
    /// One of NotepadEX's own commands.
    Id(i32),
    /// A Scintilla command of the Shortcut Mapper: "" frees its keys,
    /// a key is added to them.
    Sci(&'static str),
}

/// The keys of a preset: what changes from Notepad++'s. "" takes the
/// command's key away. A command that is not listed keeps its Notepad++ key
/// unless the preset gives that key to another.
pub fn bindings(p: Preset) -> Vec<(To, &'static str)> {
    use To::*;
    let lsp = |id| Id(id);
    match p {
        Preset::NotepadPlusPlus => Vec::new(),
        Preset::VsCode => vec![
            (Sci("SCI_LINEDUPLICATE"), "Shift+Alt+Down"),
            (Menu("IDM_EDIT_LINE_UP"), "Alt+Up"),
            (Menu("IDM_EDIT_LINE_DOWN"), "Alt+Down"),
            (Id(super::CMD_DELETE_LINE), "Ctrl+Shift+K"),
            (Id(super::CMD_SELECT_LINE), "Ctrl+L"),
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
            (Menu("IDM_EDIT_JOIN_LINES"), ""),
            (Menu("IDM_EDIT_MULTISELECTUNDO"), "Ctrl+U"),
            (Menu("IDM_SEARCH_MARK"), ""),
            (Menu("IDM_FILE_SAVEAS"), "Ctrl+Shift+S"),
            (Menu("IDM_FILE_CLOSEALL"), ""),
            (Menu("IDM_SETTING_PREFERENCE"), "Ctrl+,"),
            (Id(super::CMD_COMMAND_PALETTE), "F1"),
            (Menu("IDM_VIEW_CLONE_TO_ANOTHER_VIEW"), "Ctrl+\\"),
            (Menu("IDM_VIEW_TAB1"), "Alt+1"),
            (Menu("IDM_VIEW_TAB2"), "Alt+2"),
            (Menu("IDM_VIEW_TAB3"), "Alt+3"),
            (Menu("IDM_VIEW_TAB4"), "Alt+4"),
            (Menu("IDM_VIEW_TAB5"), "Alt+5"),
            (Menu("IDM_VIEW_TAB6"), "Alt+6"),
            (Menu("IDM_VIEW_TAB7"), "Alt+7"),
            (Menu("IDM_VIEW_TAB8"), "Alt+8"),
            (Menu("IDM_VIEW_TAB9"), "Alt+9"),
            (Menu("IDM_VIEW_SWITCHTO_FILEBROWSER"), "Ctrl+Shift+E"),
            (Id(crate::file_finder::CMD_OPEN_RECENT_FOLDER), "Ctrl+R"),
            (Id(crate::git::CMD_GIT_PANEL), "Ctrl+Shift+G"),
            (Id(crate::debugger::CMD_DEBUGGER), "Ctrl+Shift+D"),
            (Id(crate::extensions::CMD_EXT_MANAGER), "Ctrl+Shift+X"),
            (Id(crate::markdown::CMD_MARKDOWN_PREVIEW), "Ctrl+Shift+V"),
            (Id(crate::agent::CMD_AGENT_PANEL), "Ctrl+Alt+I"),
            (Id(crate::tasks::CMD_TASK_SPAWN), "Ctrl+Shift+B"),
            (Id(crate::terminal::CMD_TERMINAL_NEW), "Ctrl+Shift+`"),
            (Id(crate::debugger::CMD_CONTINUE), "F5"),
            (Id(crate::debugger::CMD_STOP), "Shift+F5"),
            (Id(crate::debugger::CMD_BREAKPOINT), "F9"),
            (lsp(crate::lsp::CMD_LSP_PROBLEMS), "Ctrl+Shift+M"),
            (lsp(crate::lsp::CMD_LSP_IMPLEMENTATION), "Ctrl+F12"),
            (lsp(crate::lsp::CMD_LSP_ORGANIZE_IMPORTS), "Shift+Alt+O"),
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
            (Sci("SCI_LINEDUPLICATE"), "Ctrl+Shift+D"),
            (Id(super::CMD_DELETE_LINE), "Ctrl+Shift+K"),
            (Id(super::CMD_SELECT_LINE), "Ctrl+L"),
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
            (Menu("IDM_FILE_CLOSEALL"), ""),
            (Menu("IDM_FILE_SAVEAS"), "Ctrl+Shift+S"),
            (Menu("IDM_EDIT_MULTISELECTUNDO"), "Ctrl+U"),
            (Menu("IDM_SETTING_PREFERENCE"), "Ctrl+,"),
            (Menu("IDM_VIEW_CLONE_TO_ANOTHER_VIEW"), "Shift+Alt+2"),
            (Menu("IDM_VIEW_SWITCHTO_FILEBROWSER"), "Ctrl+0"),
            (Menu("IDM_VIEW_TAB1"), "Alt+1"),
            (Menu("IDM_VIEW_TAB2"), "Alt+2"),
            (Menu("IDM_VIEW_TAB3"), "Alt+3"),
            (Menu("IDM_VIEW_TAB4"), "Alt+4"),
            (Menu("IDM_VIEW_TAB5"), "Alt+5"),
            (Menu("IDM_VIEW_TAB6"), "Alt+6"),
            (Menu("IDM_VIEW_TAB7"), "Alt+7"),
            (Menu("IDM_VIEW_TAB8"), "Alt+8"),
            (Menu("IDM_VIEW_TAB9"), "Alt+9"),
            (Id(crate::navigation::CMD_GO_BACK), "Alt+Minus"),
            (Id(crate::navigation::CMD_GO_FORWARD), "Shift+Alt+Minus"),
            (Id(crate::terminal::CMD_TERMINAL), "Ctrl+`"),
            (Id(crate::tasks::CMD_TASK_SPAWN), "Ctrl+B"),
            (lsp(crate::lsp::CMD_LSP_REFERENCES), "Shift+F12"),
            (
                lsp(crate::lsp::CMD_LSP_EXPAND_SELECTION),
                "Ctrl+Shift+Space",
            ),
            (Menu("IDM_EDIT_FUNCCALLTIP"), ""),
            (lsp(crate::lsp::CMD_LSP_DOCUMENT_SYMBOLS), "Ctrl+R"),
            (lsp(crate::lsp::CMD_LSP_WORKSPACE_SYMBOLS), "Ctrl+Shift+R"),
            (lsp(crate::lsp::CMD_LSP_DEFINITION), "F12"),
            (Sci("SCI_LINECUT"), ""),
            (Sci("SCI_LINEDELETE"), ""),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
        ],
        // IntelliJ IDEA's default keymap for Windows and Linux
        Preset::JetBrains => vec![
            (Sci("SCI_LINEDUPLICATE"), "Ctrl+D"),
            (Id(super::CMD_DELETE_LINE), "Ctrl+Y"),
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
            (Id(crate::panel_keys::CMD_PREVIOUS), ""),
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
            (Menu("IDM_VIEW_FUNC_LIST"), "Alt+7"),
            (Id(crate::git::CMD_GIT_PANEL), "Alt+9"),
            (Id(crate::debugger::CMD_DEBUGGER), "Alt+5"),
            (Id(crate::debugger::CMD_BREAKPOINT), "Ctrl+F8"),
            (Menu("IDM_EDIT_BLOCK_COMMENT_SET"), ""),
            (Menu("IDM_SETTING_PREFERENCE"), "Ctrl+Alt+S"),
            (Id(super::CMD_COMMAND_PALETTE), "Ctrl+Shift+A"),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
            (Sci("SCI_LINEDELETE"), ""),
        ],
        // Zed's default keymap for Windows and Linux; its two-key commands
        // are in ZED_CTRL_K and ZED_ALT_G
        Preset::Zed => vec![
            (Sci("SCI_LINEDUPLICATE"), "Shift+Alt+Down"),
            (Menu("IDM_EDIT_LINE_UP"), "Alt+Up"),
            (Menu("IDM_EDIT_LINE_DOWN"), "Alt+Down"),
            (Id(super::CMD_DELETE_LINE), "Ctrl+Shift+K"),
            (Id(super::CMD_SELECT_LINE), "Ctrl+L"),
            (Menu("IDM_EDIT_BLOCK_COMMENT"), "Ctrl+/"),
            (Menu("IDM_EDIT_STREAM_COMMENT"), "Shift+Alt+A"),
            (Menu("IDM_EDIT_BLOCK_UNCOMMENT"), ""),
            (Menu("IDM_EDIT_MULTISELECTNEXT"), "Ctrl+D"),
            (Menu("IDM_EDIT_MULTISELECTALL"), "Ctrl+Shift+L"),
            (Menu("IDM_EDIT_MULTISELECTUNDO"), "Ctrl+U"),
            (Menu("IDM_SEARCH_GOTOMATCHINGBRACE"), "Ctrl+Shift+\\"),
            (Menu("IDM_SEARCH_MARK"), ""),
            (Menu("IDM_VIEW_FOLD_CURRENT"), "Ctrl+Shift+["),
            (Menu("IDM_VIEW_UNFOLD_CURRENT"), "Ctrl+Shift+]"),
            (Menu("IDM_EDIT_INS_TAB"), "Ctrl+]"),
            (Menu("IDM_EDIT_RMV_TAB"), "Ctrl+["),
            (Menu("IDM_EDIT_BLANKLINEBELOWCURRENT"), "Ctrl+Enter"),
            (Menu("IDM_EDIT_BLANKLINEABOVECURRENT"), "Ctrl+Shift+Enter"),
            (
                Menu("IDM_EDIT_AUTOCOMPLETE_CURRENTFILE"),
                "Ctrl+Shift+Space",
            ),
            (Menu("IDM_EDIT_SPLIT_LINES"), ""),
            (Menu("IDM_EDIT_JOIN_LINES"), ""),
            (Menu("IDM_FILE_SAVEAS"), "Ctrl+Shift+S"),
            (Menu("IDM_FILE_CLOSEALL"), ""),
            (Menu("IDM_FILE_EXIT"), "Ctrl+Q"),
            (Menu("IDM_SETTING_PREFERENCE"), "Ctrl+,"),
            (Id(super::CMD_COMMAND_PALETTE), "F1"),
            (Menu("IDM_VIEW_CLONE_TO_ANOTHER_VIEW"), "Ctrl+\\"),
            (Menu("IDM_VIEW_TAB1"), "Alt+1"),
            (Menu("IDM_VIEW_TAB2"), "Alt+2"),
            (Menu("IDM_VIEW_TAB3"), "Alt+3"),
            (Menu("IDM_VIEW_TAB4"), "Alt+4"),
            (Menu("IDM_VIEW_TAB5"), "Alt+5"),
            (Menu("IDM_VIEW_TAB6"), "Alt+6"),
            (Menu("IDM_VIEW_TAB7"), "Alt+7"),
            (Menu("IDM_VIEW_TAB8"), "Alt+8"),
            (Menu("IDM_VIEW_TAB9"), "Alt+9"),
            (Menu("IDM_VIEW_TAB_END"), "Alt+0"),
            (Menu("IDM_VIEW_POSTIT"), ""),
            (Menu("IDM_SEARCH_NEXT_BOOKMARK"), ""),
            (Menu("IDM_SEARCH_PREV_BOOKMARK"), ""),
            (Menu("IDM_VIEW_FILEBROWSER"), "Ctrl+B"),
            (Menu("IDM_VIEW_SWITCHTO_FILEBROWSER"), "Ctrl+Shift+E"),
            (Menu("IDM_VIEW_FUNC_LIST"), "Ctrl+Shift+B"),
            (Id(crate::file_finder::CMD_OPEN_RECENT_FOLDER), "Ctrl+R"),
            (Id(crate::git::CMD_GIT_PANEL), "Ctrl+Shift+G"),
            (Id(crate::git::CMD_GIT_SWITCH_BRANCH), "Shift+Alt+B"),
            (Id(crate::git::CMD_GIT_WORKTREES), "Shift+Alt+W"),
            (Id(crate::git::CMD_GIT_NEXT_CHANGE), "Alt+."),
            (Id(crate::git::CMD_GIT_PREV_CHANGE), "Alt+,"),
            (Id(crate::debugger::CMD_DEBUGGER), "Ctrl+Shift+D"),
            (Id(crate::debugger::CMD_CONTINUE), "F5"),
            (Id(crate::debugger::CMD_STOP), "Shift+F5"),
            (Id(crate::debugger::CMD_BREAKPOINT), "F9"),
            (Id(crate::debugger::CMD_LOGPOINT), "Shift+F9"),
            (Id(crate::extensions::CMD_EXT_MANAGER), "Ctrl+Shift+X"),
            (Id(crate::markdown::CMD_MARKDOWN_PREVIEW), "Ctrl+Shift+V"),
            (Id(crate::agent::CMD_AGENT_PANEL), "Ctrl+Shift+/"),
            (Id(crate::tasks::CMD_TASK_RERUN), "Alt+T"),
            (Id(crate::tasks::CMD_TASK_SPAWN), "Shift+Alt+T"),
            (Id(crate::terminal::CMD_TERMINAL), "Ctrl+`"),
            (Id(crate::terminal::CMD_TERMINAL_NEW), "Ctrl+Shift+`"),
            (lsp(crate::lsp::CMD_LSP_PROBLEMS), "Ctrl+Shift+M"),
            (lsp(crate::lsp::CMD_LSP_DEFINITION), "F12"),
            (lsp(crate::lsp::CMD_LSP_IMPLEMENTATION), "Ctrl+F12"),
            (lsp(crate::lsp::CMD_LSP_REFERENCES), "Shift+Alt+F12"),
            (lsp(crate::lsp::CMD_LSP_RENAME), "F2"),
            (lsp(crate::lsp::CMD_LSP_FORMAT), "Shift+Alt+F"),
            (lsp(crate::lsp::CMD_LSP_ORGANIZE_IMPORTS), "Shift+Alt+O"),
            (lsp(crate::lsp::CMD_LSP_CODE_ACTIONS), "Ctrl+."),
            (lsp(crate::lsp::CMD_LSP_SIGNATURE), "Ctrl+I"),
            (lsp(crate::lsp::CMD_LSP_DOCUMENT_SYMBOLS), "Ctrl+Shift+O"),
            (lsp(crate::lsp::CMD_LSP_WORKSPACE_SYMBOLS), "Ctrl+T"),
            (lsp(crate::lsp::CMD_LSP_EXPAND_SELECTION), "Shift+Alt+Right"),
            (lsp(crate::lsp::CMD_LSP_SHRINK_SELECTION), "Shift+Alt+Left"),
            (Sci("SCI_LINECUT"), ""),
            (Sci("SCI_LINEDELETE"), ""),
            (Sci("SCI_LINETRANSPOSE"), ""),
            (Sci("SCI_SELECTIONDUPLICATE"), ""),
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
            (Sci("SCI_REDO"), "Ctrl+Shift+/"),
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

/// The key, what it runs and what the which-key popup calls it.
pub type Chord = (Cont, To, &'static str);

/// Emacs's Ctrl+X commands.
const CTRL_X: &[Chord] = &[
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
const ALT_G: &[Chord] = &[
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

/// VS Code's Ctrl+K commands.
const CODE_CTRL_K: &[Chord] = &[
    (
        Cont::Ctrl('c'),
        To::Menu("IDM_EDIT_BLOCK_COMMENT_SET"),
        "Comment the lines",
    ),
    (
        Cont::Ctrl('u'),
        To::Menu("IDM_EDIT_BLOCK_UNCOMMENT"),
        "Uncomment the lines",
    ),
    (Cont::Ctrl('0'), To::Menu("IDM_VIEW_FOLDALL"), "Fold all"),
    (
        Cont::Ctrl('j'),
        To::Menu("IDM_VIEW_UNFOLDALL"),
        "Unfold all",
    ),
    (Cont::Ctrl('1'), To::Menu("IDM_VIEW_FOLD_1"), "Fold level 1"),
    (Cont::Ctrl('2'), To::Menu("IDM_VIEW_FOLD_2"), "Fold level 2"),
    (Cont::Ctrl('3'), To::Menu("IDM_VIEW_FOLD_3"), "Fold level 3"),
    (Cont::Ctrl('4'), To::Menu("IDM_VIEW_FOLD_4"), "Fold level 4"),
    (Cont::Ctrl('5'), To::Menu("IDM_VIEW_FOLD_5"), "Fold level 5"),
    (Cont::Ctrl('6'), To::Menu("IDM_VIEW_FOLD_6"), "Fold level 6"),
    (Cont::Ctrl('7'), To::Menu("IDM_VIEW_FOLD_7"), "Fold level 7"),
    (Cont::Ctrl('8'), To::Menu("IDM_VIEW_FOLD_8"), "Fold level 8"),
    (Cont::Ctrl('['), To::Menu("IDM_VIEW_FOLD_CURRENT"), "Fold"),
    (
        Cont::Ctrl(']'),
        To::Menu("IDM_VIEW_UNFOLD_CURRENT"),
        "Unfold",
    ),
    (
        Cont::Ctrl('d'),
        To::Menu("IDM_EDIT_MULTISELECTSSKIP"),
        "Skip to the next occurrence",
    ),
    (
        Cont::Ctrl('x'),
        To::Menu("IDM_EDIT_TRIMTRAILING"),
        "Trim trailing spaces",
    ),
    (
        Cont::Ctrl('f'),
        To::Id(crate::lsp::CMD_LSP_FORMAT_SELECTION),
        "Format the selection",
    ),
    (
        Cont::Ctrl('s'),
        To::Menu("IDM_SETTING_SHORTCUT_MAPPER"),
        "Keyboard shortcuts",
    ),
    (
        Cont::Ctrl('t'),
        To::Menu("IDM_LANGSTYLE_CONFIG_DLG"),
        "Colour theme",
    ),
    (
        Cont::Ctrl('o'),
        To::Menu("IDM_FILE_OPENFOLDERASWORKSPACE"),
        "Open a folder",
    ),
    (Cont::Ctrl('w'), To::Menu("IDM_FILE_CLOSEALL"), "Close all"),
    (Cont::Plain('w'), To::Menu("IDM_FILE_CLOSEALL"), "Close all"),
    (
        Cont::Plain('u'),
        To::Menu("IDM_FILE_CLOSEALL_UNCHANGED"),
        "Close all unchanged",
    ),
    (Cont::Plain('s'), To::Menu("IDM_FILE_SAVEALL"), "Save all"),
    (
        Cont::Plain('p'),
        To::Menu("IDM_EDIT_FULLPATHTOCLIP"),
        "Copy the path",
    ),
    (
        Cont::Plain('r'),
        To::Menu("IDM_FILE_OPEN_FOLDER"),
        "Show in the file manager",
    ),
    (
        Cont::Plain('v'),
        To::Id(crate::markdown::CMD_MARKDOWN_PREVIEW),
        "Markdown preview",
    ),
    (Cont::Plain('z'), To::Id(crate::zen::CMD_ZEN), "Zen mode"),
    (
        Cont::Plain('d'),
        To::Id(crate::compare::CMD_COMPARE_SAVED),
        "Compare with the saved file",
    ),
    (
        Cont::Ctrl('\\'),
        To::Menu("IDM_VIEW_CLONE_TO_ANOTHER_VIEW"),
        "Split",
    ),
];

/// Zed's Ctrl+K commands.
const ZED_CTRL_K: &[Chord] = &[
    (
        Cont::Ctrl('c'),
        To::Menu("IDM_EDIT_BLOCK_COMMENT"),
        "Toggle comments",
    ),
    (
        Cont::Ctrl('/'),
        To::Menu("IDM_EDIT_STREAM_COMMENT"),
        "Block comment",
    ),
    (Cont::Ctrl('0'), To::Menu("IDM_VIEW_FOLDALL"), "Fold all"),
    (
        Cont::Ctrl('j'),
        To::Menu("IDM_VIEW_UNFOLDALL"),
        "Unfold all",
    ),
    (Cont::Ctrl('1'), To::Menu("IDM_VIEW_FOLD_1"), "Fold level 1"),
    (Cont::Ctrl('2'), To::Menu("IDM_VIEW_FOLD_2"), "Fold level 2"),
    (Cont::Ctrl('3'), To::Menu("IDM_VIEW_FOLD_3"), "Fold level 3"),
    (Cont::Ctrl('4'), To::Menu("IDM_VIEW_FOLD_4"), "Fold level 4"),
    (Cont::Ctrl('5'), To::Menu("IDM_VIEW_FOLD_5"), "Fold level 5"),
    (Cont::Ctrl('6'), To::Menu("IDM_VIEW_FOLD_6"), "Fold level 6"),
    (Cont::Ctrl('7'), To::Menu("IDM_VIEW_FOLD_7"), "Fold level 7"),
    (Cont::Ctrl('8'), To::Menu("IDM_VIEW_FOLD_8"), "Fold level 8"),
    (Cont::Ctrl('['), To::Menu("IDM_VIEW_FOLD_CURRENT"), "Fold"),
    (
        Cont::Ctrl(']'),
        To::Menu("IDM_VIEW_UNFOLD_CURRENT"),
        "Unfold",
    ),
    (
        Cont::Ctrl('d'),
        To::Menu("IDM_EDIT_MULTISELECTSSKIP"),
        "Skip to the next occurrence",
    ),
    (
        Cont::Ctrl('b'),
        To::Id(crate::git::CMD_GIT_INLINE_BLAME),
        "Blame this line",
    ),
    (
        Cont::Ctrl('f'),
        To::Id(crate::lsp::CMD_LSP_FORMAT_SELECTION),
        "Format the selection",
    ),
    (
        Cont::Ctrl('h'),
        To::Id(crate::lsp::CMD_LSP_INCOMING_CALLS),
        "Incoming calls",
    ),
    (
        Cont::Ctrl('s'),
        To::Menu("IDM_SETTING_SHORTCUT_MAPPER"),
        "Keymap",
    ),
    (
        Cont::Ctrl('t'),
        To::Menu("IDM_LANGSTYLE_CONFIG_DLG"),
        "Theme",
    ),
    (
        Cont::Ctrl('o'),
        To::Menu("IDM_FILE_OPENFOLDERASWORKSPACE"),
        "Open a folder",
    ),
    (Cont::Ctrl('w'), To::Menu("IDM_FILE_CLOSEALL"), "Close all"),
    (Cont::Plain('w'), To::Menu("IDM_FILE_CLOSEALL"), "Close all"),
    (
        Cont::Plain('e'),
        To::Menu("IDM_FILE_CLOSEALL_TOLEFT"),
        "Close the tabs to the left",
    ),
    (
        Cont::Plain('t'),
        To::Menu("IDM_FILE_CLOSEALL_TORIGHT"),
        "Close the tabs to the right",
    ),
    (
        Cont::Plain('u'),
        To::Menu("IDM_FILE_CLOSEALL_UNCHANGED"),
        "Close all unchanged",
    ),
    (Cont::Plain('s'), To::Menu("IDM_FILE_SAVEALL"), "Save all"),
    (
        Cont::Plain('p'),
        To::Menu("IDM_EDIT_FULLPATHTOCLIP"),
        "Copy the path",
    ),
    (
        Cont::Plain('r'),
        To::Menu("IDM_FILE_OPEN_FOLDER"),
        "Show in the file manager",
    ),
    (
        Cont::Plain('v'),
        To::Id(crate::markdown::CMD_MARKDOWN_PREVIEW),
        "Markdown preview",
    ),
    (Cont::Plain('z'), To::Menu("IDM_VIEW_WRAP"), "Word wrap"),
    (Cont::Ctrl('z'), To::Menu("IDM_VIEW_WRAP"), "Word wrap"),
];

/// Zed's Alt+G commands.
const ZED_ALT_G: &[Chord] = &[
    (
        Cont::Plain('b'),
        To::Id(crate::git::CMD_GIT_BLAME_FILE),
        "Blame",
    ),
    (
        Cont::Plain('m'),
        To::Id(crate::git::CMD_GIT_PANEL),
        "Changed files",
    ),
    (
        Cont::Plain('r'),
        To::Id(crate::git::CMD_GIT_DIFF_FILE),
        "Review the changes",
    ),
];

/// Sublime Text's Ctrl+K commands.
const SUBLIME_CTRL_K: &[Chord] = &[
    (
        Cont::Ctrl('u'),
        To::Menu("IDM_EDIT_UPPERCASE"),
        "Upper case",
    ),
    (
        Cont::Ctrl('l'),
        To::Menu("IDM_EDIT_LOWERCASE"),
        "Lower case",
    ),
    (
        Cont::Ctrl('k'),
        To::Sci("SCI_DELLINERIGHT"),
        "Delete to the line end",
    ),
    (
        Cont::Ctrl('d'),
        To::Menu("IDM_EDIT_MULTISELECTSSKIP"),
        "Skip to the next occurrence",
    ),
    (
        Cont::Ctrl('b'),
        To::Menu("IDM_VIEW_FILEBROWSER"),
        "Side bar",
    ),
    (Cont::Ctrl('t'), To::Menu("IDM_VIEW_FOLD_CURRENT"), "Fold"),
    (
        Cont::Ctrl('0'),
        To::Menu("IDM_VIEW_UNFOLDALL"),
        "Unfold all",
    ),
    (
        Cont::Ctrl('j'),
        To::Menu("IDM_VIEW_UNFOLDALL"),
        "Unfold all",
    ),
    (Cont::Ctrl('1'), To::Menu("IDM_VIEW_FOLD_1"), "Fold level 1"),
    (Cont::Ctrl('2'), To::Menu("IDM_VIEW_FOLD_2"), "Fold level 2"),
    (Cont::Ctrl('3'), To::Menu("IDM_VIEW_FOLD_3"), "Fold level 3"),
    (Cont::Ctrl('4'), To::Menu("IDM_VIEW_FOLD_4"), "Fold level 4"),
    (Cont::Ctrl('5'), To::Menu("IDM_VIEW_FOLD_5"), "Fold level 5"),
    (Cont::Ctrl('6'), To::Menu("IDM_VIEW_FOLD_6"), "Fold level 6"),
    (Cont::Ctrl('7'), To::Menu("IDM_VIEW_FOLD_7"), "Fold level 7"),
    (Cont::Ctrl('8'), To::Menu("IDM_VIEW_FOLD_8"), "Fold level 8"),
];

/// The keys that start a preset's two-key commands.
pub fn prefixes(p: Preset) -> &'static [&'static str] {
    match p {
        Preset::Emacs => &["Ctrl+X", "Alt+G"],
        Preset::Zed => &["Ctrl+K", "Alt+G"],
        Preset::VsCode | Preset::Sublime => &["Ctrl+K"],
        Preset::NotepadPlusPlus | Preset::JetBrains => &[],
    }
}

pub fn chord_table(p: Preset, prefix: &str) -> &'static [Chord] {
    match (p, prefix) {
        (Preset::Emacs, "Ctrl+X") => CTRL_X,
        (Preset::Emacs, "Alt+G") => ALT_G,
        (Preset::VsCode, "Ctrl+K") => CODE_CTRL_K,
        (Preset::Zed, "Ctrl+K") => ZED_CTRL_K,
        (Preset::Zed, "Alt+G") => ZED_ALT_G,
        (Preset::Sublime, "Ctrl+K") => SUBLIME_CTRL_K,
        _ => &[],
    }
}

/// What the page says a preset changes.
pub fn info(p: Preset) -> &'static str {
    match p {
        Preset::NotepadPlusPlus => "Notepad++'s own keys for every menu command and Scintilla command. Macros and Run commands keep theirs.",
        Preset::VsCode => "Ctrl+D next occurrence, Ctrl+Shift+L all occurrences, Ctrl+/ comment, Alt+Up/Down move line, Shift+Alt+Down duplicate, Ctrl+Shift+K delete line, Ctrl+B Folder as Workspace, Ctrl+` terminal, F12 definition, F2 rename, Ctrl+, Preferences, F1 commands; Ctrl+K S save all, Ctrl+K Ctrl+0 fold all, Ctrl+K Z Zen mode.",
        Preset::Sublime => "Ctrl+D next occurrence, Alt+F3 all occurrences, Ctrl+Shift+D duplicate, Ctrl+Shift+K delete line, Ctrl+L select line, Ctrl+/ comment, Ctrl+M matching bracket, Ctrl+R go to symbol, Ctrl+I incremental find, F9 sort lines, Shift+F11 distraction free, Alt+1 to 9 tabs; Ctrl+K Ctrl+U uppercase, Ctrl+K Ctrl+B side bar.",
        Preset::JetBrains => "Ctrl+D duplicate, Ctrl+Y delete line, Ctrl+W expand selection, Alt+J next occurrence, Ctrl+/ comment, Shift+Alt+Up/Down move line, Ctrl+B definition, Alt+F7 usages, Shift+F6 rename, Ctrl+Alt+L reformat, Alt+Enter actions, Ctrl+Shift+N go to file, Ctrl+F4 close.",
        Preset::Zed => "Ctrl+P go to file, Ctrl+Shift+P commands, Ctrl+D next occurrence, Ctrl+/ comment, Alt+Up/Down move line, Ctrl+Shift+K delete line, Ctrl+B Folder as Workspace, Ctrl+Shift+G Git, Ctrl+` terminal, F12 definition, Alt+1 to 9 tabs; Ctrl+K S save all, Ctrl+K Ctrl+0 fold all, Ctrl+K Z word wrap, Alt+G B blame.",
        Preset::Emacs => "Ctrl+F/B/N/P move, Ctrl+A/E line start/end, Alt+F/B words, Ctrl+K kill line, Ctrl+W cut, Alt+W copy, Ctrl+Y paste, Ctrl+/ undo, Ctrl+S search, Alt+X commands; Ctrl+X Ctrl+S save, Ctrl+X Ctrl+F open, Ctrl+X k close, Ctrl+X b switch, Alt+G G go to line.",
    }
}
