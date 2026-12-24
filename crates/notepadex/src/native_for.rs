//! Notepad++ plugins that do what NotepadEX does itself. Plugins Admin lists
//! them as built in and opens the feature instead of installing the DLL.
//!
//! Only plugins whose whole purpose is covered are here. One that also does
//! something NotepadEX does not (JSON Tools, NppFTP, NppExec, XML Tools...)
//! stays an ordinary plugin.

use crate::app::App;
use crate::resources::cmd;

/// What stands in for a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Native {
    /// Where it is, as the menus name it.
    pub place: &'static str,
    /// The command that opens it. None for a command that would change the
    /// document or move the caret: Plugins Admin only says where it is.
    pub command: Option<i32>,
}

/// Folder names of nppPluginList, and what does the same here.
const TABLE: &[(&[&str], &str, Option<i32>)] = &[
    // the plugins of the NPP Plug-Ins menu
    (
        &["mimeTools", "urlPlugin"],
        "NPP Plug-Ins > MIME Tools",
        None,
    ),
    (
        &["nppConverter"],
        "NPP Plug-Ins > Converter",
        Some(crate::bundled_plugins::ID_CONVERSION_PANEL),
    ),
    (&["NppExport"], "NPP Plug-Ins > NppExport", None),
    (
        &["HexEditor"],
        "NPP Plug-Ins > HEX-Editor",
        Some(crate::hex_view::CMD_VIEW_IN_HEX),
    ),
    (
        &["DSpellCheck"],
        "NPP Plug-Ins > DSpellCheck",
        Some(crate::spell::ID_SETTINGS),
    ),
    (
        &["LuaScript"],
        "NPP Plug-Ins > Lua Scripts",
        Some(crate::scripts::CMD_CONSOLE),
    ),
    // files
    (
        &["ComparePlus"],
        "View > Compare",
        Some(crate::compare::CMD_COMPARE_FILE),
    ),
    (
        &["Explorer"],
        "View > Folder as Workspace",
        Some(cmd::IDM_VIEW_FILEBROWSER),
    ),
    (
        &["FileFinder", "NavigateTo"],
        "File > Go to File",
        Some(crate::file_finder::CMD_GO_TO_FILE),
    ),
    (
        &["BigFiles", "HugeFiles"],
        "File > Open, which reads huge files from the disk as you go",
        Some(cmd::IDM_FILE_OPEN),
    ),
    (
        &["VirtualFolders"],
        "View > Project Panels",
        Some(cmd::IDM_VIEW_PROJECT_PANEL_1),
    ),
    (
        &["DocxReader"],
        "File > Import as Markdown",
        Some(crate::convert_ui::CMD_IMPORT),
    ),
    // data
    (
        &["CsvVisualEditor", "xsvViewer"],
        "View > CSV Table View",
        Some(crate::csv_view::CMD_TABLE_VIEW),
    ),
    (
        &[
            "NPPJSONViewer",
            "NppXmlTreeviewPlugin",
            "XMLNavigator",
            "NppXmlTree",
        ],
        "View > Data Tree",
        Some(crate::data_view::CMD_DATA_TREE),
    ),
    // notes
    (
        &[
            "NppMarkdownPanel",
            "AnotherMarkdown",
            "MahiMarkD++",
            "Markdown_with_Mermaid",
            "MarkdownReader",
            "MarkLens",
            "MermaidViewer",
            "NMD",
            "NppMarkdownNext",
            "NppOmniMark",
        ],
        "View > Markdown Preview",
        Some(crate::markdown::CMD_MARKDOWN_PREVIEW),
    ),
    (&["MarkdownTableEditor"], "Edit > Markdown Table", None),
    (
        &["NppTaskList"],
        "View > To-Do",
        Some(crate::todo::CMD_TODO),
    ),
    // code
    (
        &["GitSCM"],
        "View > Git > Git Panel",
        Some(crate::git::CMD_GIT_PANEL),
    ),
    (&["NppFormatter"], "Edit > Format > Format Document", None),
    (&["CommentToggler"], "Edit > Comment/Uncomment", None),
    (
        &["JsMapParser.NppPlugin"],
        "View > Function List",
        Some(cmd::IDM_VIEW_FUNC_LIST),
    ),
    (
        &["exec++"],
        "View > Terminal > Run Selection in Terminal",
        Some(crate::terminal::CMD_TERMINAL),
    ),
    (
        &["RestApiToText"],
        "Run > HTTP Client",
        Some(crate::http_client::CMD_NEW),
    ),
    // editing and the window
    (
        &["NppVim"],
        "Settings > Preferences > Keymap > Vim mode",
        Some(crate::keymap::CMD_VIM_TOGGLE),
    ),
    (
        &["VSCodeKeymapNpp"],
        "Settings > Preferences > Keymap > VS Code",
        Some(crate::keymap::CMD_KEYMAP_VSCODE),
    ),
    (
        &["NppMenuSearch"],
        "the command palette",
        Some(crate::keymap::CMD_COMMAND_PALETTE),
    ),
    (
        &["_CustomizeToolbar"],
        "Settings > Customize Toolbar",
        Some(crate::toolbar::CMD_CUSTOMIZE),
    ),
    (
        &["ScrollMarks", "Npp-Highlighter"],
        "View > Scroll Bar Marks",
        Some(crate::minimap::CMD_SCROLL_MARKS),
    ),
    (
        &["LocationNavigate"],
        "Go Back and Go Forward in the command palette",
        None,
    ),
    (
        &["TopMost"],
        "View > Always on Top",
        Some(cmd::IDM_VIEW_ALWAYSONTOP),
    ),
    (
        &["qkNppReverseLines"],
        "Edit > Line Operations > Reverse Line Order",
        None,
    ),
    (
        &["NppDocShare"],
        "File > Collaborate",
        Some(crate::collab::CMD_WINDOW),
    ),
];

/// The feature that does what the plugin in `folder` of nppPluginList does.
pub fn of(folder: &str) -> Option<Native> {
    let &(_, place, command) = TABLE
        .iter()
        .find(|(folders, ..)| folders.iter().any(|f| f.eq_ignore_ascii_case(folder)))?;
    Some(Native { place, command })
}

/// Opens the feature. One that is a switch and is on already stays on.
pub fn open(app: &mut App, ctx: &egui::Context, native: Native) {
    match native.command {
        Some(id) if !is_on(app, id) => app.run_command(ctx, id),
        _ => app.notify(ctx, format!("Built in: {}", native.place)),
    }
}

fn is_on(app: &mut App, command: i32) -> bool {
    match command {
        crate::keymap::CMD_VIM_TOGGLE => app
            .dialogs
            .preference_page_mut(crate::keymap::PAGE)
            .checked(crate::vim::VIM_ENABLE),
        id => app.command_checked(id),
    }
}
