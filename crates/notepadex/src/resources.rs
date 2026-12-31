//! The Notepad++ resources NotepadEX is built from: menus, dialog
//! templates, command identifiers, default shortcuts and toolbar icons.

use nex_rc::{Defines, Dialog, Menu, MenuItem, Resources};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

pub struct Npp {
    pub defines: Defines,
    pub resources: Resources,
    /// Symbolic names of the menu commands, by identifier.
    pub command_names: HashMap<i32, String>,
}

/// NotepadEX's own commands of the ? menu: About Notepad++ and About Zed,
/// the projects NotepadEX derives from, About UMLet, the inspiration of
/// its UML diagrams, and About Excalidraw and draw.io, whose files and
/// drawing it follows. Defined past the last command of
/// the ? menu (`IDM_ABOUT + 12`), in its range.
pub const IDM_ABOUT_NPP: i32 = cmd::IDM_ABOUT + 50;
pub const IDM_ABOUT_ZED: i32 = cmd::IDM_ABOUT + 51;
pub const IDM_ABOUT_UMLET: i32 = cmd::IDM_ABOUT + 53;
pub const IDM_ABOUT_DIAGRAMS: i32 = cmd::IDM_ABOUT + 54;
/// ? > Submit Feedback...: opens a new GitHub issue.
pub const IDM_SUBMIT_FEEDBACK: i32 = cmd::IDM_ABOUT + 52;
/// NotepadEX's own Tools > Integrations commands (see integrations.rs),
/// past the last command of the Tools menu (`IDM_TOOL + 12`), in its range.
pub const IDM_TOOL_INTEG_GIST: i32 = cmd::IDM_TOOL + 50;
pub const IDM_TOOL_INTEG_WEBHOOK: i32 = cmd::IDM_TOOL + 51;
pub const IDM_TOOL_INTEG_SETTINGS: i32 = cmd::IDM_TOOL + 52;
/// Tools > Integrations > Web Clipper (see clipper.rs).
pub const IDM_TOOL_INTEG_CLIPPER: i32 = cmd::IDM_TOOL + 53;
/// Encoding > Character sets > Western European > ISO 8859-10 (Nordic).
/// Notepad++ keeps this entry commented out, at `IDM_FORMAT_ENCODE + 18`,
/// because Windows has no converter for it; NotepadEX decodes it itself.
pub const IDM_FORMAT_ISO_8859_10: i32 = cmd::IDM_FORMAT_ENCODE + 18;
const NOTEPADEX_IDS: &str = concat!(
    "#define IDM_FORMAT_ISO_8859_10 (IDM_FORMAT_ENCODE + 18)\n",
    "#define IDM_ABOUT_NPP (IDM_ABOUT + 50)\n#define IDM_ABOUT_ZED (IDM_ABOUT + 51)\n#define IDM_ABOUT_UMLET (IDM_ABOUT + 53)\n",
    "#define IDM_ABOUT_DIAGRAMS (IDM_ABOUT + 54)\n",
    "#define IDM_SUBMIT_FEEDBACK (IDM_ABOUT + 52)\n",
    "#define IDM_TOOL_INTEG_GIST (IDM_TOOL + 50)\n",
    "#define IDM_TOOL_INTEG_WEBHOOK (IDM_TOOL + 51)\n",
    "#define IDM_TOOL_INTEG_SETTINGS (IDM_TOOL + 52)\n",
    "#define IDM_TOOL_INTEG_CLIPPER (IDM_TOOL + 53)\n",
    // the languages beyond Notepad++ (nex_core::lang), in the free numbers
    // before IDM_LANG_EXTERNAL (+ 165); new ones go to the end
    "#define IDM_LANG_HTTP (IDM_LANG + 100)\n",
    "#define IDM_LANG_ASTRO (IDM_LANG + 101)\n",
    "#define IDM_LANG_BICEP (IDM_LANG + 102)\n",
    "#define IDM_LANG_CLOJURE (IDM_LANG + 103)\n",
    "#define IDM_LANG_DART (IDM_LANG + 104)\n",
    "#define IDM_LANG_DOCKERFILE (IDM_LANG + 105)\n",
    "#define IDM_LANG_ELIXIR (IDM_LANG + 106)\n",
    "#define IDM_LANG_ELM (IDM_LANG + 107)\n",
    "#define IDM_LANG_FSHARP (IDM_LANG + 108)\n",
    "#define IDM_LANG_FISH (IDM_LANG + 109)\n",
    "#define IDM_LANG_GLEAM (IDM_LANG + 110)\n",
    "#define IDM_LANG_GLSL (IDM_LANG + 111)\n",
    "#define IDM_LANG_GRAPHQL (IDM_LANG + 112)\n",
    "#define IDM_LANG_GROOVY (IDM_LANG + 113)\n",
    "#define IDM_LANG_JULIA (IDM_LANG + 114)\n",
    "#define IDM_LANG_KOTLIN (IDM_LANG + 115)\n",
    "#define IDM_LANG_LESS (IDM_LANG + 116)\n",
    "#define IDM_LANG_MARKDOWN (IDM_LANG + 117)\n",
    "#define IDM_LANG_NIX (IDM_LANG + 118)\n",
    "#define IDM_LANG_ODIN (IDM_LANG + 119)\n",
    "#define IDM_LANG_PRISMA (IDM_LANG + 120)\n",
    "#define IDM_LANG_PROTO (IDM_LANG + 121)\n",
    "#define IDM_LANG_RST (IDM_LANG + 122)\n",
    "#define IDM_LANG_SCALA (IDM_LANG + 123)\n",
    "#define IDM_LANG_SCSS (IDM_LANG + 124)\n",
    "#define IDM_LANG_SOLIDITY (IDM_LANG + 125)\n",
    "#define IDM_LANG_STARLARK (IDM_LANG + 126)\n",
    "#define IDM_LANG_SVELTE (IDM_LANG + 127)\n",
    "#define IDM_LANG_TERRAFORM (IDM_LANG + 128)\n",
    "#define IDM_LANG_TYPST (IDM_LANG + 129)\n",
    "#define IDM_LANG_VUE (IDM_LANG + 130)\n",
    "#define IDM_LANG_WGSL (IDM_LANG + 131)\n",
    "#define IDM_LANG_ZIG (IDM_LANG + 132)\n",
    // Preferences > Integrations (see integrations.rs)
    "#define IDD_PREFERENCE_SUB_INTEGRATIONS 27200\n",
    "#define IDC_INTEG_MCP_GB_STATIC 27201\n",
    "#define IDC_INTEG_MCP_STATUS 27202\n",
    "#define IDC_INTEG_MCP_SETTINGS_BUTTON 27203\n",
    "#define IDC_INTEG_CLIENT_STATIC 27204\n",
    "#define IDC_INTEG_CLIENT_COMBO 27205\n",
    "#define IDC_INTEG_CLIENT_COPY_BUTTON 27206\n",
    "#define IDC_INTEG_CLIENT_HINT 27207\n",
    "#define IDC_INTEG_GIST_GB_STATIC 27208\n",
    "#define IDC_INTEG_GIST_TOKEN_STATIC 27209\n",
    "#define IDC_INTEG_GIST_TOKEN_EDIT 27210\n",
    "#define IDC_INTEG_GIST_NEWTOKEN_BUTTON 27211\n",
    "#define IDC_CHECK_INTEG_GIST_PUBLIC 27212\n",
    "#define IDC_INTEG_HOOK_GB_STATIC 27213\n",
    "#define IDC_INTEG_HOOK_SERVICE_STATIC 27214\n",
    "#define IDC_INTEG_HOOK_COMBO 27215\n",
    "#define IDC_INTEG_HOOK_TEST_BUTTON 27216\n",
    "#define IDC_INTEG_HOOK_URL_STATIC 27217\n",
    "#define IDC_INTEG_HOOK_URL_EDIT 27218\n",
    "#define IDC_INTEG_DROPBOX_GB_STATIC 27219\n",
    "#define IDC_INTEG_DROPBOX_STATUS 27220\n",
    "#define IDC_INTEG_DROPBOX_BUTTON 27221\n",
    "#define IDC_INTEG_STATUS 27222\n",
    "#define IDC_INTEG_API_GB_STATIC 27223\n",
    "#define IDC_INTEG_API_TOKEN_STATIC 27224\n",
    "#define IDC_INTEG_API_TOKEN_EDIT 27225\n",
    "#define IDC_INTEG_API_NEWTOKEN_BUTTON 27226\n",
    "#define IDC_INTEG_API_HINT_STATIC 27227\n",
    "#define IDC_INTEG_CHROME_GB_STATIC 27228\n",
    "#define IDC_INTEG_CHROME_STATIC 27229\n",
    "#define IDC_INTEG_CHROME_PATH_EDIT 27230\n",
    "#define IDC_INTEG_CHROME_BROWSE_BUTTON 27231\n",
    // Preferences > AI Agent (see agent/prefs_page.rs)
    "#define IDD_PREFERENCE_SUB_AGENT 27400\n",
    "#define IDC_AGENT_PROVIDER_GB_STATIC 27401\n",
    "#define IDC_AGENT_PROVIDER_STATIC 27402\n",
    "#define IDC_AGENT_PROVIDER_COMBO 27403\n",
    "#define IDC_AGENT_OPEN_BUTTON 27404\n",
    "#define IDC_AGENT_PROFILE_STATIC 27405\n",
    "#define IDC_AGENT_PROFILE_COMBO 27406\n",
    "#define IDC_CHECK_AGENT_THINKING 27407\n",
    "#define IDC_AGENT_CONN_GB_STATIC 27408\n",
    "#define IDC_AGENT_URL_STATIC 27409\n",
    "#define IDC_AGENT_URL_EDIT 27410\n",
    "#define IDC_AGENT_KEY_STATIC 27411\n",
    "#define IDC_AGENT_KEY_EDIT 27412\n",
    "#define IDC_AGENT_KEY_SAVE_BUTTON 27413\n",
    "#define IDC_AGENT_MODEL_STATIC 27414\n",
    "#define IDC_AGENT_MODEL_COMBO 27415\n",
    "#define IDC_AGENT_REFRESH_BUTTON 27416\n",
    "#define IDC_AGENT_CTX_STATIC 27417\n",
    "#define IDC_AGENT_CTX_EDIT 27418\n",
    "#define IDC_AGENT_CTX_UNIT_STATIC 27419\n",
    "#define IDC_AGENT_STATUS_STATIC 27420\n",
    "#define IDC_AGENT_CLI_GB_STATIC 27421\n",
    "#define IDC_AGENT_CLI_CMD_STATIC 27422\n",
    "#define IDC_AGENT_CLI_CMD_EDIT 27423\n",
    "#define IDC_AGENT_CLI_BROWSE_BUTTON 27424\n",
    "#define IDC_AGENT_CLI_NAME_STATIC 27425\n",
    "#define IDC_AGENT_CLI_NAME_EDIT 27426\n",
    "#define IDC_AGENT_CLI_ADD_BUTTON 27427\n",
    "#define IDC_AGENT_BEHAVIOR_GB_STATIC 27428\n",
    "#define IDC_AGENT_DOCK_GROUPED_CHECK 27429\n",
    "#define IDC_AGENT_NOTIFY_CHECK 27430\n",
    "#define IDC_AGENT_FONT_STATIC 27431\n",
    "#define IDC_AGENT_FONT_EDIT 27432\n",
    "#define IDC_AGENT_COMPACT_CHECK 27433\n",
    "#define IDC_AGENT_COMPACT_PCT_EDIT 27434\n",
    "#define IDC_AGENT_COMPACT_UNIT_STATIC 27435\n",
    "#define IDC_AGENT_RULES_CHECK 27436\n",
    "#define IDC_AGENT_EDIT_RULES_BUTTON 27437\n",
    "#define IDC_AGENT_UNSAFE_BUTTON 27438\n",
    "#define IDC_AGENT_KEEP_GB_STATIC 27439\n",
    "#define IDC_AGENT_KEEP_STATIC 27440\n",
    "#define IDC_AGENT_KEEP_EDIT 27441\n",
    "#define IDC_AGENT_KEEP_UNIT_STATIC 27442\n",
    // Preferences > Keymap (see keymap.rs and vim.rs)
    "#define IDD_PREFERENCE_SUB_KEYMAP 27900\n",
    "#define IDC_VIM_GB_STATIC 27901\n",
    "#define IDC_CHECK_VIM_ENABLE 27902\n",
    "#define IDC_CHECK_VIM_CTRLKEYS 27903\n",
    "#define IDC_CHECK_VIM_CLIPBOARD 27904\n",
    "#define IDC_CHECK_VIM_SMARTCASE 27905\n",
    "#define IDC_VIM_HINT_STATIC 27906\n",
    "#define IDC_KEYMAP_GB_STATIC 27907\n",
    "#define IDC_KEYMAP_STATIC 27908\n",
    "#define IDC_KEYMAP_COMBO 27909\n",
    "#define IDC_KEYMAP_APPLY_BUTTON 27910\n",
    "#define IDC_KEYMAP_INFO_STATIC 27911\n",
    "#define IDC_KEYMAP_MAPPER_BUTTON 27912\n",
    "#define IDC_KEYMAP_STATUS_STATIC 27913\n",
    "#define IDC_CHECK_HELIX_ENABLE 27914\n",
    "#define IDC_CHECK_WHICHKEY 27915\n",
    // Preferences > Fonts (see font_prefs.rs)
    "#define IDD_PREFERENCE_SUB_FONTS 28500\n",
    "#define IDC_FONTS_LIGATURES_GB_STATIC 28501\n",
    "#define IDC_CHECK_FONTS_LIGATURES 28502\n",
    "#define IDC_CHECK_FONTS_SPLIT 28503\n",
    "#define IDC_FONTS_FEATURES_STATIC 28504\n",
    "#define IDC_FONTS_FEATURES_EDIT 28505\n",
    "#define IDC_FONTS_FEATURES_NOTE 28506\n",
    "#define IDC_FONTS_FALLBACK_GB_STATIC 28507\n",
    "#define IDC_FONTS_FALLBACK_NOTE 28508\n",
    "#define IDC_FONTS_FALLBACK_EDIT 28509\n",
    "#define IDC_FONTS_FALLBACK_STATIC 28510\n",
    "#define IDC_FONTS_FALLBACK_COMBO 28511\n",
    "#define IDC_FONTS_FALLBACK_ADD_BUTTON 28512\n",
    "#define IDC_FONTS_RENDERING_GB_STATIC 28513\n",
    "#define IDC_CHECK_FONTS_EMOJI 28514\n",
    "#define IDC_CHECK_FONTS_SHARP 28515\n",
    "#define IDC_FONTS_SHARP_NOTE 28516\n",
    "#define IDC_FONTS_STATUS_STATIC 28517\n",
    "#define IDC_FONTS_EDITOR_GB_STATIC 28518\n",
    "#define IDC_CHECK_FONTS_OWN 28519\n",
    "#define IDC_FONTS_EDITOR_STATIC 28520\n",
    "#define IDC_FONTS_EDITOR_COMBO 28521\n",
    "#define IDC_FONTS_SIZE_STATIC 28522\n",
    "#define IDC_FONTS_SIZE_COMBO 28523\n",
    "#define IDC_FONTS_WEIGHT_STATIC 28524\n",
    "#define IDC_FONTS_WEIGHT_COMBO 28525\n",
    "#define IDC_FONTS_LINE_STATIC 28526\n",
    "#define IDC_FONTS_LINE_COMBO 28527\n",
    "#define IDC_FONTS_SPACING_STATIC 28528\n",
    "#define IDC_FONTS_SPACING_COMBO 28529\n",
    "#define IDC_CHECK_FONTS_BOLD 28530\n",
    "#define IDC_CHECK_FONTS_ITALIC 28531\n",
    "#define IDC_CHECK_FONTS_UNDERLINE 28532\n",
    "#define IDC_FONTS_PREVIEW_LIGHT 28533\n",
    "#define IDC_FONTS_PREVIEW_DARK 28534\n",
    // Preferences > Background Image (see backdrop.rs)
    "#define IDD_PREFERENCE_SUB_BACKDROP 28600\n",
    "#define IDC_BACKDROP_GB_STATIC 28601\n",
    "#define IDC_BACKDROP_PATH_STATIC 28602\n",
    "#define IDC_BACKDROP_PATH_EDIT 28603\n",
    "#define IDC_BACKDROP_BROWSE_BUTTON 28604\n",
    "#define IDC_BACKDROP_CLEAR_BUTTON 28605\n",
    "#define IDC_BACKDROP_NOTE 28606\n",
    "#define IDC_BACKDROP_OPACITY_STATIC 28607\n",
    "#define IDC_BACKDROP_OPACITY_SLIDER 28608\n",
    "#define IDC_BACKDROP_PERCENT_STATIC 28609\n",
    "#define IDC_BACKDROP_CORNER_STATIC 28610\n",
    "#define IDC_BACKDROP_CORNER_COMBO 28611\n",
    "#define IDC_BACKDROP_SIZE_STATIC 28612\n",
    "#define IDC_BACKDROP_SIZE_COMBO 28613\n",
    "#define IDC_BACKDROP_SIZE_NOTE 28614\n",
    "#define IDC_BACKDROP_STATUS_STATIC 28615\n",
    "#define IDC_TERMBACKDROP_GB_STATIC 28620\n",
    "#define IDC_TERMBACKDROP_PATH_STATIC 28621\n",
    "#define IDC_TERMBACKDROP_PATH_EDIT 28622\n",
    "#define IDC_TERMBACKDROP_BROWSE_BUTTON 28623\n",
    "#define IDC_TERMBACKDROP_CLEAR_BUTTON 28624\n",
    "#define IDC_TERMBACKDROP_NOTE 28625\n",
    "#define IDC_TERMBACKDROP_OPACITY_STATIC 28626\n",
    "#define IDC_TERMBACKDROP_OPACITY_SLIDER 28627\n",
    "#define IDC_TERMBACKDROP_PERCENT_STATIC 28628\n",
    "#define IDC_TERMBACKDROP_CORNER_STATIC 28629\n",
    "#define IDC_TERMBACKDROP_CORNER_COMBO 28630\n",
    "#define IDC_TERMBACKDROP_SIZE_STATIC 28631\n",
    "#define IDC_TERMBACKDROP_SIZE_COMBO 28632\n",
    "#define IDC_TERMBACKDROP_SIZE_NOTE 28633\n",
    "#define IDC_TERMBACKDROP_STATUS_STATIC 28634\n",
    "#define IDD_PREFERENCE_SUB_GRAPHICS 28700\n",
    "#define IDC_GRAPHICS_GB_STATIC 28701\n",
    "#define IDC_GRAPHICS_AREA_STATIC 28702\n",
    "#define IDC_GRAPHICS_TRY_BUTTON 28703\n",
    "#define IDC_GRAPHICS_TEST_BUTTON 28704\n",
    "#define IDC_FRAMERATE_GB_STATIC 28705\n",
    "#define IDC_FRAMERATE_STATIC 28706\n",
    "#define IDC_FRAMERATE_COMBO 28707\n",
    "#define IDC_FRAMERATE_NOTE 28708\n",
    "#define IDC_FRAMERATE_CUSTOM_STATIC 28709\n",
    "#define IDC_FRAMERATE_CUSTOM_SLIDER 28710\n",
    "#define IDC_FRAMERATE_CUSTOM_VALUE 28711\n",
    "#define IDC_FRAMERATE_BACKGROUND_STATIC 28712\n",
    "#define IDC_FRAMERATE_BACKGROUND_SLIDER 28713\n",
    "#define IDC_FRAMERATE_BACKGROUND_VALUE 28714\n",
    "#define IDC_CHECK_FPSCOUNTER 28715\n",
    // Preferences > Editing 1 (see editing_prefs.rs)
    "#define IDC_SMOOTHFONT_STATIC 28716\n",
    "#define IDC_COMBO_SMOOTHFONT 28717\n",
    // (see faded_text.rs)
    "#define IDC_FADEDTEXT_STATIC 28718\n",
    "#define IDC_COMBO_FADEDTEXT 28719\n",
    // Preferences > MCP Server (see mcp/mod.rs)
    "#define IDD_PREFERENCE_SUB_MCP 27000\n",
    "#define IDC_MCP_GB_STATIC 27001\n",
    "#define IDC_CHECK_MCP_ENABLE 27002\n",
    "#define IDC_MCP_PORT_STATIC 27003\n",
    "#define IDC_MCP_PORT_EDIT 27004\n",
    "#define IDC_CHECK_MCP_ALLOWEDIT 27005\n",
    "#define IDC_MCP_STATUS_STATIC 27006\n",
    "#define IDC_MCP_CONNECT_GB_STATIC 27007\n",
    "#define IDC_MCP_CLAUDECODE_STATIC 27008\n",
    "#define IDC_MCP_CLAUDECODE_EDIT 27009\n",
    "#define IDC_MCP_CLAUDEDESKTOP_STATIC 27010\n",
    "#define IDC_MCP_COPY_CODE_BUTTON 27011\n",
    "#define IDC_MCP_COPY_DESKTOP_BUTTON 27012\n",
    "#define IDC_MCP_NEW_KEY_BUTTON 27013\n",
    // Preferences > Title Bar (see window_prefs.rs)
    "#define IDD_PREFERENCE_SUB_TITLEBAR 27100\n",
    "#define IDC_TITLEBAR_GB_STATIC 27101\n",
    "#define IDC_CHECK_NATIVETITLEBAR 27102\n",
    "#define IDC_NATIVETITLEBAR_STATIC 27103\n",
    "#define IDC_PALETTE_GB_STATIC 27104\n",
    "#define IDC_CHECK_DISABLEPALETTE 27105\n",
    "#define IDC_DISABLEPALETTE_STATIC 27106\n",
    "#define IDC_CHECK_PALETTEICON 27328\n",
    // General > Menu and Keyboard Focus (see menu_bar.rs)
    "#define IDC_CHECK_AUTOHIDEMENUBAR 27329\n",
    "#define IDC_CHECK_ALTFOCUSMENUBAR 27330\n",
    "#define IDC_KEYBOARDFOCUS_GB_STATIC 27331\n",
    "#define IDC_CHECK_REFOCUSEDITOR 27332\n",
    // Toolbar > Customize (see toolbar/mod.rs)
    "#define IDC_TOOLBAR_CUSTOMIZE_BUTTON 27107\n",
    "#define IDC_CHECK_WRAPTOOLBAR 27334\n",
    // Highlighting > Rainbow Brackets, Auto-Completion > Language's own
    // pairs (see brackets.rs)
    "#define IDC_RAINBOW_GB_STATIC 27300\n",
    "#define IDC_CHECK_RAINBOWBRACKETS 27301\n",
    "#define IDC_CHECK_AUTOC_LANGPAIRS 27302\n",
    // MISC. > Disable all animations (see motion.rs)
    "#define IDC_CHECK_NOANIMATIONS 27303\n",
    // MISC. > Follow the system's reduced motion setting, Follow the
    // system's text size (see system_prefs.rs)
    "#define IDC_CHECK_FOLLOWMOTION 27336\n",
    "#define IDC_CHECK_FOLLOWTEXTSIZE 27337\n",
    // Dark Mode > High Contrast (see contrast.rs)
    "#define IDC_CONTRAST_GB_STATIC 27338\n",
    "#define IDC_RADIO_CONTRAST_SYSTEM 27339\n",
    "#define IDC_RADIO_CONTRAST_ON 27340\n",
    "#define IDC_RADIO_CONTRAST_OFF 27341\n",
    // MISC. > Disable smooth-scrolling, Middle-click scrolling (see
    // motion.rs, autoscroll.rs)
    "#define IDC_CHECK_NOSMOOTHSCROLL 27309\n",
    "#define IDC_CHECK_MIDDLECLICKSCROLL 27310\n",
    // MISC. > Scrolling (see scrolling.rs)
    "#define IDC_SCROLLROWS_STATIC 27323\n",
    "#define IDC_SCROLLROWS_EDIT 27324\n",
    "#define IDC_SCROLLCOLUMNS_STATIC 27325\n",
    "#define IDC_SCROLLCOLUMNS_EDIT 27326\n",
    "#define IDC_SCROLLSTEP_STATIC 27327\n",
    // MISC. > Command Line (see command_line_tools.rs)
    "#define IDC_CHECK_COMMANDLINETOOLS 27311\n",
    "#define IDC_COMMANDLINETOOLS_STATIC 27312\n",
    // MISC. > Terminal (see terminal/desktop.rs)
    "#define IDC_COMBO_TERMINALSHELL 27320\n",
    "#define IDC_TERMINALSHELL_STATIC 27321\n",
    // MISC. > Line Under the Caret (see line_notes.rs)
    "#define IDC_LINENOTES_STATIC 27940\n",
    "#define IDC_CHECK_SAYERRORS 27941\n",
    "#define IDC_CHECK_SAYSPELLING 27942\n",
    "#define IDC_CHECK_SAYCHANGES 27943\n",
    "#define IDC_CHECK_SAYBREAKPOINTS 27944\n",
    "#define IDC_CHECK_LINESOUNDS 27945\n",
    // Cloud & Link > Pictures in Documents (see doc_sources.rs)
    "#define IDC_WEBPICTURES_GB_STATIC 27313\n",
    "#define IDC_CHECK_WEBPICTURES 27314\n",
    // MISC. > Block code of other programs (see foreign.rs)
    "#define IDC_CHECK_BLOCKFOREIGN 27319\n",
    // MISC. > Keep copied passwords out of clipboard history (see conceal.rs)
    "#define IDC_CHECK_COPIEDSECRETS 27322\n",
    // Backup > Keep documents closed without saving (see closed_unsaved.rs)
    "#define IDC_CHECK_KEEPCLOSED 27315\n",
    // Find and Replace > Highlight all matches, Searching > the same and
    // the inline bar (see inline_find.rs)
    "#define IDC_CHECK_HIGHLIGHTALL 27919\n",
    "#define IDC_CHECK_HIGHLIGHTMATCHES 27920\n",
    "#define IDC_CHECK_INLINEFIND 27921\n",
    // Backup > Keep the undo history (see undo_history.rs)
    "#define IDC_CHECK_KEEPUNDO 27916\n",
    // Backup > Master Password... (see master_password.rs)
    "#define IDC_MASTERPASSWORD_BUTTON 27316\n",
    "#define IDC_MASTERPASSWORD_STATIC 27317\n",
    // Editing 1 > Enable sticky scroll by default (see sticky.rs)
    "#define IDC_CHECK_STICKYSCROLLBYDEFAULT 27318\n",
    // Editing 1 > Show who last changed the current line (see git.rs)
    "#define IDC_CHECK_INLINEBLAME 27333\n",
    // Highlighting > Incorrect Syntax (see syntax_errors.rs)
    "#define IDC_SYNTAXERRORS_GB_STATIC 27304\n",
    "#define IDC_CHECK_SYNTAXERRORS 27305\n",
    // Highlighting > Deceptive Characters (see deceptive.rs)
    "#define IDC_DECEPTIVECHARS_GB_STATIC 27917\n",
    "#define IDC_CHECK_DECEPTIVECHARS 27918\n",
    // Performance > Undo History (see prefs.rs)
    "#define IDC_STATIC_PERFORMANCE_UNDO 27306\n",
    "#define IDC_EDIT_PERFORMANCE_UNDO 27307\n",
    "#define IDC_STATIC_PERFORMANCE_UNDO_MB 27308\n",
);

/// NotepadEX's own dialog templates, in the Notepad++ resource script
/// form: the Preferences pages of the MCP server and of the title bar,
/// placed and sized like the pages of `preference.rc` (Cloud & Link,
/// Search Engine; General for the title bar's centred column).
const NOTEPADEX_RC: &str = r#"
IDD_PREFERENCE_SUB_MCP DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "MCP Server (Model Context Protocol)",IDC_MCP_GB_STATIC,74,2,297,92,BS_CENTER
    CONTROL         "Enable the MCP server for Claude and other AI assistants",IDC_CHECK_MCP_ENABLE,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,15,270,10
    LTEXT           "Port:",IDC_MCP_PORT_STATIC,90,32,40,8
    EDITTEXT        IDC_MCP_PORT_EDIT,135,30,40,12,ES_NUMBER
    CONTROL         "Allow changes to documents (edit, save, run commands)",IDC_CHECK_MCP_ALLOWEDIT,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,48,270,10
    LTEXT           "",IDC_MCP_STATUS_STATIC,90,64,270,24

    GROUPBOX        "Connect Claude",IDC_MCP_CONNECT_GB_STATIC,74,99,297,100,BS_CENTER
    LTEXT           "Claude Code: run this command in a terminal",IDC_MCP_CLAUDECODE_STATIC,90,112,270,8
    EDITTEXT        IDC_MCP_CLAUDECODE_EDIT,90,123,270,12,ES_AUTOHSCROLL | ES_READONLY
    LTEXT           "Claude Desktop: Settings > Developer > Edit Config, then add the copied server to ""mcpServers"" in claude_desktop_config.json and restart Claude.",IDC_MCP_CLAUDEDESKTOP_STATIC,90,142,270,26
    PUSHBUTTON      "Copy Claude Code Command",IDC_MCP_COPY_CODE_BUTTON,90,175,105,14
    PUSHBUTTON      "Copy Claude Desktop Config",IDC_MCP_COPY_DESKTOP_BUTTON,200,175,105,14
    PUSHBUTTON      "New Key",IDC_MCP_NEW_KEY_BUTTON,310,175,50,14
END

IDD_PREFERENCE_SUB_AGENT DIALOGEX 115, 10, 460, 240
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Model",IDC_AGENT_PROVIDER_GB_STATIC,74,2,297,94,BS_CENTER
    LTEXT           "Provider:",IDC_AGENT_PROVIDER_STATIC,90,14,45,8
    COMBOBOX        IDC_AGENT_PROVIDER_COMBO,140,12,140,120,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    PUSHBUTTON      "Open Panel",IDC_AGENT_OPEN_BUTTON,285,11,75,14
    LTEXT           "Address:",IDC_AGENT_URL_STATIC,90,30,45,8
    EDITTEXT        IDC_AGENT_URL_EDIT,140,28,220,12,ES_AUTOHSCROLL
    LTEXT           "API key:",IDC_AGENT_KEY_STATIC,90,46,45,8
    EDITTEXT        IDC_AGENT_KEY_EDIT,140,44,140,12,ES_AUTOHSCROLL | ES_PASSWORD
    PUSHBUTTON      "Save Key",IDC_AGENT_KEY_SAVE_BUTTON,285,43,75,14
    LTEXT           "Model:",IDC_AGENT_MODEL_STATIC,90,62,45,8
    COMBOBOX        IDC_AGENT_MODEL_COMBO,140,60,140,120,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    PUSHBUTTON      "Refresh",IDC_AGENT_REFRESH_BUTTON,285,59,75,14
    LTEXT           "",IDC_AGENT_STATUS_STATIC,90,77,270,17

    GROUPBOX        "Agent",IDC_AGENT_CONN_GB_STATIC,74,100,297,54,BS_CENTER
    LTEXT           "Profile:",IDC_AGENT_PROFILE_STATIC,90,111,45,8
    COMBOBOX        IDC_AGENT_PROFILE_COMBO,140,109,60,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Context:",IDC_AGENT_CTX_STATIC,215,111,38,8
    EDITTEXT        IDC_AGENT_CTX_EDIT,255,109,40,12,ES_NUMBER
    LTEXT           "tokens",IDC_AGENT_CTX_UNIT_STATIC,300,111,60,8
    CONTROL         "Let models think",IDC_CHECK_AGENT_THINKING,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,125,120,10
    CONTROL         "Condense at",IDC_AGENT_COMPACT_CHECK,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,215,125,70,10
    EDITTEXT        IDC_AGENT_COMPACT_PCT_EDIT,287,124,22,12,ES_NUMBER
    LTEXT           "% of the context",IDC_AGENT_COMPACT_UNIT_STATIC,312,126,56,8
    CONTROL         "Follow the rules files",IDC_AGENT_RULES_CHECK,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,139,120,10
    PUSHBUTTON      "Edit My Rules",IDC_AGENT_EDIT_RULES_BUTTON,215,137,72,14
    PUSHBUTTON      "Unsafe Options...",IDC_AGENT_UNSAFE_BUTTON,291,137,76,14

    GROUPBOX        "Panel",IDC_AGENT_BEHAVIOR_GB_STATIC,74,157,145,48,BS_CENTER
    CONTROL         "Group with panels (tabs)",IDC_AGENT_DOCK_GROUPED_CHECK,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,82,168,130,9
    CONTROL         "Say when it is done",IDC_AGENT_NOTIFY_CHECK,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,82,180,130,9
    LTEXT           "Text size:",IDC_AGENT_FONT_STATIC,82,193,45,8
    EDITTEXT        IDC_AGENT_FONT_EDIT,130,191,24,11,ES_NUMBER

    GROUPBOX        "Add an External Agent (ACP)",IDC_AGENT_CLI_GB_STATIC,224,157,147,48,BS_CENTER
    LTEXT           "Command:",IDC_AGENT_CLI_CMD_STATIC,230,171,38,8
    EDITTEXT        IDC_AGENT_CLI_CMD_EDIT,270,169,54,12,ES_AUTOHSCROLL
    PUSHBUTTON      "Browse...",IDC_AGENT_CLI_BROWSE_BUTTON,327,168,40,14
    LTEXT           "Name:",IDC_AGENT_CLI_NAME_STATIC,230,189,38,8
    EDITTEXT        IDC_AGENT_CLI_NAME_EDIT,270,187,54,12,ES_AUTOHSCROLL
    PUSHBUTTON      "Add",IDC_AGENT_CLI_ADD_BUTTON,327,186,40,14

    GROUPBOX        "External Agents in the Background",IDC_AGENT_KEEP_GB_STATIC,74,208,297,28,BS_CENTER
    LTEXT           "Keep running for",IDC_AGENT_KEEP_STATIC,82,220,62,8
    EDITTEXT        IDC_AGENT_KEEP_EDIT,146,218,28,12,ES_NUMBER
    LTEXT           "minutes after the last use, such as Inline Assist",IDC_AGENT_KEEP_UNIT_STATIC,179,220,185,8
END

IDD_PREFERENCE_SUB_INTEGRATIONS DIALOGEX 115, 10, 460, 280
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "AI Assistants (MCP)",IDC_INTEG_MCP_GB_STATIC,74,2,297,60,BS_CENTER
    LTEXT           "",IDC_INTEG_MCP_STATUS,90,13,190,18
    PUSHBUTTON      "MCP Server...",IDC_INTEG_MCP_SETTINGS_BUTTON,285,13,75,14
    LTEXT           "Connect:",IDC_INTEG_CLIENT_STATIC,90,37,40,8
    COMBOBOX        IDC_INTEG_CLIENT_COMBO,135,35,145,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    PUSHBUTTON      "Copy Setup",IDC_INTEG_CLIENT_COPY_BUTTON,285,34,75,14
    LTEXT           "",IDC_INTEG_CLIENT_HINT,90,50,270,8

    GROUPBOX        "GitHub Gist",IDC_INTEG_GIST_GB_STATIC,74,65,297,38,BS_CENTER
    LTEXT           "Token:",IDC_INTEG_GIST_TOKEN_STATIC,90,77,40,8
    EDITTEXT        IDC_INTEG_GIST_TOKEN_EDIT,135,75,145,12,ES_AUTOHSCROLL | ES_PASSWORD
    PUSHBUTTON      "Create Token...",IDC_INTEG_GIST_NEWTOKEN_BUTTON,285,74,75,14
    CONTROL         "Public gists (secret when unchecked)",IDC_CHECK_INTEG_GIST_PUBLIC,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,90,190,10

    GROUPBOX        "Chat Webhook",IDC_INTEG_HOOK_GB_STATIC,74,106,297,44,BS_CENTER
    LTEXT           "Service:",IDC_INTEG_HOOK_SERVICE_STATIC,90,118,40,8
    COMBOBOX        IDC_INTEG_HOOK_COMBO,135,116,145,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    PUSHBUTTON      "Send Test",IDC_INTEG_HOOK_TEST_BUTTON,285,115,75,14
    LTEXT           "URL:",IDC_INTEG_HOOK_URL_STATIC,90,134,40,8
    EDITTEXT        IDC_INTEG_HOOK_URL_EDIT,135,132,225,12,ES_AUTOHSCROLL

    GROUPBOX        "Cloud Sync",IDC_INTEG_DROPBOX_GB_STATIC,74,153,297,29,BS_CENTER
    LTEXT           "",IDC_INTEG_DROPBOX_STATUS,90,166,190,8
    PUSHBUTTON      "Cloud Sync...",IDC_INTEG_DROPBOX_BUTTON,285,163,75,14

    GROUPBOX        "Extension Downloads (GitHub)",IDC_INTEG_API_GB_STATIC,74,185,297,38,BS_CENTER
    LTEXT           "Token:",IDC_INTEG_API_TOKEN_STATIC,90,197,40,8
    EDITTEXT        IDC_INTEG_API_TOKEN_EDIT,135,195,145,12,ES_AUTOHSCROLL | ES_PASSWORD
    PUSHBUTTON      "Create Token...",IDC_INTEG_API_NEWTOKEN_BUTTON,285,194,75,14
    LTEXT           "Optional. Without one, GitHub answers 60 requests an hour.",IDC_INTEG_API_HINT_STATIC,90,211,270,8

    GROUPBOX        "Google Chrome",IDC_INTEG_CHROME_GB_STATIC,74,226,297,29,BS_CENTER
    LTEXT           "Program:",IDC_INTEG_CHROME_STATIC,90,239,40,8
    EDITTEXT        IDC_INTEG_CHROME_PATH_EDIT,135,237,145,12,ES_AUTOHSCROLL
    PUSHBUTTON      "Browse...",IDC_INTEG_CHROME_BROWSE_BUTTON,285,236,75,14

    LTEXT           "",IDC_INTEG_STATUS,74,259,297,18
END

IDD_PREFERENCE_SUB_KEYMAP DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Modal Editing",IDC_VIM_GB_STATIC,74,2,297,96,BS_CENTER
    CONTROL         "&Enable Vim mode (Normal, Insert, Visual and : commands)",IDC_CHECK_VIM_ENABLE,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,13,270,10
    CONTROL         "Enable &Helix mode (select first, then act; space, g and m menus)",IDC_CHECK_HELIX_ENABLE,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,25,270,10
    CONTROL         "Let Vim and Helix use &Ctrl keys (Ctrl+D, Ctrl+U, Ctrl+F, Ctrl+B...)",IDC_CHECK_VIM_CTRLKEYS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,37,270,10
    CONTROL         "Yank and put use the system clip&board",IDC_CHECK_VIM_CLIPBOARD,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,49,270,10
    CONTROL         "&Search ignores case unless the pattern has capitals",IDC_CHECK_VIM_SMARTCASE,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,61,270,10
    CONTROL         "Show the keys that can &follow a prefix (which-key popup)",IDC_CHECK_WHICHKEY,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,90,73,270,10
    LTEXT           "Esc or Ctrl+[ goes back to Normal mode and the status bar shows the mode.",IDC_VIM_HINT_STATIC,90,86,270,8

    GROUPBOX        "Keymap Preset",IDC_KEYMAP_GB_STATIC,74,101,297,100,BS_CENTER
    LTEXT           "Keymap:",IDC_KEYMAP_STATIC,90,115,40,8
    COMBOBOX        IDC_KEYMAP_COMBO,135,113,145,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    PUSHBUTTON      "&Apply",IDC_KEYMAP_APPLY_BUTTON,285,112,75,14
    LTEXT           "",IDC_KEYMAP_INFO_STATIC,90,130,270,46
    PUSHBUTTON      "Shortcut &Mapper...",IDC_KEYMAP_MAPPER_BUTTON,90,181,90,14
    LTEXT           "",IDC_KEYMAP_STATUS_STATIC,185,181,175,18
END

IDD_PREFERENCE_SUB_FONTS DIALOGEX 115, 10, 400, 348
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Editor Font",IDC_FONTS_EDITOR_GB_STATIC,0,0,400,127,BS_CENTER
    CONTROL         "&Use this font with every theme",IDC_CHECK_FONTS_OWN,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,8,15,146,10
    LTEXT           "Font:",IDC_FONTS_EDITOR_STATIC,8,32,28,8
    COMBOBOX        IDC_FONTS_EDITOR_COMBO,38,30,116,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Size:",IDC_FONTS_SIZE_STATIC,8,48,28,8
    COMBOBOX        IDC_FONTS_SIZE_COMBO,38,46,44,80,CBS_DROPDOWN | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Weight:",IDC_FONTS_WEIGHT_STATIC,8,64,28,8
    COMBOBOX        IDC_FONTS_WEIGHT_COMBO,38,62,116,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    CONTROL         "&Bold",IDC_CHECK_FONTS_BOLD,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,8,79,38,10
    CONTROL         "&Italic",IDC_CHECK_FONTS_ITALIC,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,50,79,40,10
    CONTROL         "U&nderline",IDC_CHECK_FONTS_UNDERLINE,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,94,79,60,10
    LTEXT           "Line height:",IDC_FONTS_LINE_STATIC,8,95,58,8
    COMBOBOX        IDC_FONTS_LINE_COMBO,70,93,84,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Letter spacing:",IDC_FONTS_SPACING_STATIC,8,111,58,8
    COMBOBOX        IDC_FONTS_SPACING_COMBO,70,109,84,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    CONTROL         "",IDC_FONTS_PREVIEW_LIGHT,"FontPreview",WS_BORDER,162,15,230,52
    CONTROL         "",IDC_FONTS_PREVIEW_DARK,"FontPreview",WS_BORDER,162,70,230,52

    GROUPBOX        "Ligatures and OpenType Features",IDC_FONTS_LIGATURES_GB_STATIC,0,134,400,72,BS_CENTER
    CONTROL         "Draw &ligatures (=> != >=) when the editor's font has them",IDC_CHECK_FONTS_LIGATURES,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,8,149,384,10
    CONTROL         "Show the single &characters while the caret is on a ligature",IDC_CHECK_FONTS_SPLIT,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,20,162,372,10
    LTEXT           "Features:",IDC_FONTS_FEATURES_STATIC,8,177,40,8
    EDITTEXT        IDC_FONTS_FEATURES_EDIT,52,175,340,12,ES_AUTOHSCROLL
    LTEXT           "Such as ss01, zero, cv05=2 or -calt. The font decides which ones there are.",IDC_FONTS_FEATURES_NOTE,52,191,340,8

    GROUPBOX        "Fallback Fonts",IDC_FONTS_FALLBACK_GB_STATIC,0,213,400,60,BS_CENTER
    LTEXT           "Characters the editor's font lacks come from the first of these that has them, separated by commas:",IDC_FONTS_FALLBACK_NOTE,8,228,384,8
    EDITTEXT        IDC_FONTS_FALLBACK_EDIT,8,239,384,12,ES_AUTOHSCROLL
    LTEXT           "Installed:",IDC_FONTS_FALLBACK_STATIC,8,257,40,8
    COMBOBOX        IDC_FONTS_FALLBACK_COMBO,52,255,220,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    PUSHBUTTON      "&Add",IDC_FONTS_FALLBACK_ADD_BUTTON,278,254,50,14

    GROUPBOX        "Rendering",IDC_FONTS_RENDERING_GB_STATIC,0,280,400,50,BS_CENTER
    CONTROL         "&Emoji in colour",IDC_CHECK_FONTS_EMOJI,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,8,295,384,10
    CONTROL         "&Sharp text: fit letters and columns to the pixels of the screen",IDC_CHECK_FONTS_SHARP,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,8,308,384,10
    LTEXT           "Editing 1 > Enable smooth font turns this off.",IDC_FONTS_SHARP_NOTE,20,320,372,8

    LTEXT           "",IDC_FONTS_STATUS_STATIC,0,336,400,8
END

IDD_PREFERENCE_SUB_BACKDROP DIALOGEX 115, 10, 400, 246
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Behind the Text of the Editor",IDC_BACKDROP_GB_STATIC,0,0,400,119,BS_CENTER
    LTEXT           "Picture:",IDC_BACKDROP_PATH_STATIC,8,17,40,8
    EDITTEXT        IDC_BACKDROP_PATH_EDIT,52,15,234,12,ES_AUTOHSCROLL
    PUSHBUTTON      "&Browse...",IDC_BACKDROP_BROWSE_BUTTON,290,14,54,14
    PUSHBUTTON      "&Clear",IDC_BACKDROP_CLEAR_BUTTON,348,14,44,14
    LTEXT           "Such as a PNG with a transparent background. SVG, WebP, JPEG, GIF, BMP and ICO work too.",IDC_BACKDROP_NOTE,52,32,340,8
    LTEXT           "Opacity:",IDC_BACKDROP_OPACITY_STATIC,8,50,40,8
    CONTROL         "",IDC_BACKDROP_OPACITY_SLIDER,"msctls_trackbar32",TBS_BOTH | TBS_NOTICKS | WS_TABSTOP,52,48,140,12
    LTEXT           "",IDC_BACKDROP_PERCENT_STATIC,198,50,40,8
    LTEXT           "Position:",IDC_BACKDROP_CORNER_STATIC,8,68,40,8
    COMBOBOX        IDC_BACKDROP_CORNER_COMBO,52,66,100,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Size:",IDC_BACKDROP_SIZE_STATIC,8,86,40,8
    COMBOBOX        IDC_BACKDROP_SIZE_COMBO,52,84,100,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Never larger than the text area.",IDC_BACKDROP_SIZE_NOTE,160,86,232,8

    LTEXT           "",IDC_BACKDROP_STATUS_STATIC,8,110,384,8

    GROUPBOX        "Behind the Text of the Terminal",IDC_TERMBACKDROP_GB_STATIC,0,126,400,119,BS_CENTER
    LTEXT           "Picture:",IDC_TERMBACKDROP_PATH_STATIC,8,143,40,8
    EDITTEXT        IDC_TERMBACKDROP_PATH_EDIT,52,141,234,12,ES_AUTOHSCROLL
    PUSHBUTTON      "Bro&wse...",IDC_TERMBACKDROP_BROWSE_BUTTON,290,140,54,14
    PUSHBUTTON      "Clea&r",IDC_TERMBACKDROP_CLEAR_BUTTON,348,140,44,14
    LTEXT           "Each terminal shows it. The same kinds of files work as for the editor.",IDC_TERMBACKDROP_NOTE,52,158,340,8
    LTEXT           "Opacity:",IDC_TERMBACKDROP_OPACITY_STATIC,8,176,40,8
    CONTROL         "",IDC_TERMBACKDROP_OPACITY_SLIDER,"msctls_trackbar32",TBS_BOTH | TBS_NOTICKS | WS_TABSTOP,52,174,140,12
    LTEXT           "",IDC_TERMBACKDROP_PERCENT_STATIC,198,176,40,8
    LTEXT           "Position:",IDC_TERMBACKDROP_CORNER_STATIC,8,194,40,8
    COMBOBOX        IDC_TERMBACKDROP_CORNER_COMBO,52,192,100,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Size:",IDC_TERMBACKDROP_SIZE_STATIC,8,212,40,8
    COMBOBOX        IDC_TERMBACKDROP_SIZE_COMBO,52,210,100,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Never larger than the terminal.",IDC_TERMBACKDROP_SIZE_NOTE,160,212,232,8

    LTEXT           "",IDC_TERMBACKDROP_STATUS_STATIC,8,236,384,8
END

IDD_PREFERENCE_SUB_GRAPHICS DIALOGEX 115, 10, 400, 313
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Draw the Window With",IDC_GRAPHICS_GB_STATIC,0,0,400,200,BS_CENTER
    LTEXT           "",IDC_GRAPHICS_AREA_STATIC,8,14,384,158
    PUSHBUTTON      "&Restart and Try It",IDC_GRAPHICS_TRY_BUTTON,8,178,90,14
    PUSHBUTTON      "&Test Again",IDC_GRAPHICS_TEST_BUTTON,104,178,70,14
    GROUPBOX        "Frame Rate",IDC_FRAMERATE_GB_STATIC,0,207,400,106,BS_CENTER
    LTEXT           "&Draw the window:",IDC_FRAMERATE_STATIC,8,224,100,8
    COMBOBOX        IDC_FRAMERATE_COMBO,112,222,190,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Variable: only when something changes. Automatic: 60 times a second while Power Mode Effects or Pixel Cats are on.",IDC_FRAMERATE_NOTE,8,239,384,8
    LTEXT           "&Customizable rate:",IDC_FRAMERATE_CUSTOM_STATIC,8,255,100,8
    CONTROL         "",IDC_FRAMERATE_CUSTOM_SLIDER,"msctls_trackbar32",TBS_BOTH | WS_TABSTOP,112,253,190,12
    LTEXT           "",IDC_FRAMERATE_CUSTOM_VALUE,310,255,82,8
    LTEXT           "In the &background:",IDC_FRAMERATE_BACKGROUND_STATIC,8,276,100,8
    CONTROL         "",IDC_FRAMERATE_BACKGROUND_SLIDER,"msctls_trackbar32",TBS_BOTH | WS_TABSTOP,112,274,190,12
    LTEXT           "",IDC_FRAMERATE_BACKGROUND_VALUE,310,276,82,8
    CONTROL         "&Show FPS counter on editor",IDC_CHECK_FPSCOUNTER,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,8,296,384,10
END

IDD_PREFERENCE_SUB_TITLEBAR DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Title Bar",IDC_TITLEBAR_GB_STATIC,134,3,186,54,BS_CENTER
    CONTROL         "&Use the system's title bar",IDC_CHECK_NATIVETITLEBAR,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,140,15,174,10
    LTEXT           "The operating system draws the window's title, frame and buttons in place of NotepadEX's own title bar.",IDC_NATIVETITLEBAR_STATIC,140,28,174,24

    GROUPBOX        "Command Palette",IDC_PALETTE_GB_STATIC,134,63,186,82,BS_CENTER
    CONTROL         "&Disable",IDC_CHECK_DISABLEPALETTE,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,140,75,174,10
    LTEXT           "Ctrl+Shift+P and the title bar's search box no longer open it. Go to Symbol and Slash Commands keep their lists, and every command stays in the menus.",IDC_DISABLEPALETTE_STATIC,140,88,174,34
    CONTROL         "&Move to an icon in the title bar",IDC_CHECK_PALETTEICON,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,140,130,174,10
END
"#;

/// NotepadEX's own controls on Notepad++'s pages, placed in the free room
/// of their templates: they join the controls of the dialog of the same
/// name.
const NOTEPADEX_CONTROLS_RC: &str = r#"
IDD_PREFERENCE_SUB_GENERAL DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    CONTROL         "Auto-hide (show it when the pointer is at the top of the window, or with Alt or F10)",IDC_CHECK_AUTOHIDEMENUBAR,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,326,57,130,10
    CONTROL         "Focus on Alt press (then use the arrow keys, Enter and the underlined letters)",IDC_CHECK_ALTFOCUSMENUBAR,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,326,72,130,10
    GROUPBOX        "Keyboard Focus",IDC_KEYBOARDFOCUS_GB_STATIC,134,180,186,24,BS_CENTER
    CONTROL         "Return to the editor when nothing is focused",IDC_CHECK_REFOCUSEDITOR,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,140,190,174,10
END

IDD_PREFERENCE_SUB_TOOLBAR DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    PUSHBUTTON      "Customize Buttons...",IDC_TOOLBAR_CUSTOMIZE_BUTTON,28,38,100,14
    CONTROL         "Wrap icons onto more lines when the window is too narrow",IDC_CHECK_WRAPTOOLBAR,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,28,190,300,10
END

IDD_PREFERENCE_SUB_EDITING DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    CONTROL         "Enable sticky scroll by default for each document",IDC_CHECK_STICKYSCROLLBYDEFAULT,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,173,161,270,10
    LTEXT           "Smooth font:",IDC_SMOOTHFONT_STATIC,173,175,60,8
    COMBOBOX        IDC_COMBO_SMOOTHFONT,235,173,110,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "Show saved or committed text in partial opacity:",IDC_FADEDTEXT_STATIC,173,191,160,8
    COMBOBOX        IDC_COMBO_FADEDTEXT,337,189,106,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    CONTROL         "Show who last changed the current line (Git blame)",IDC_CHECK_INLINEBLAME,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,20,189,150,10
END

IDD_PREFERENCE_SUB_HIGHLIGHTING DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Rainbow Brackets",IDC_RAINBOW_GB_STATIC,61,145,337,30,BS_CENTER
    CONTROL         "Colour nested brackets by depth",IDC_CHECK_RAINBOWBRACKETS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,67,158,325,10
    GROUPBOX        "Incorrect Syntax",IDC_SYNTAXERRORS_GB_STATIC,61,177,165,26,BS_CENTER
    CONTROL         "Underline incorrect syntax while typing",IDC_CHECK_SYNTAXERRORS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,67,188,155,10
    GROUPBOX        "Deceptive Characters",IDC_DECEPTIVECHARS_GB_STATIC,233,177,165,26,BS_CENTER
    CONTROL         "Mark hidden and look-alike characters",IDC_CHECK_DECEPTIVECHARS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,239,188,155,10
END

IDD_PREFERENCE_SUB_AUTOCOMPLETION DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    CONTROL         " Language's own pairs",IDC_CHECK_AUTOC_LANGPAIRS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,238,192,130,10
END

IDD_PREFERENCE_SUB_PERFORMANCE DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    LTEXT           "Undo memory per document:",IDC_STATIC_PERFORMANCE_UNDO,79,162,118,8
    EDITTEXT        IDC_EDIT_PERFORMANCE_UNDO,201,160,24,12,ES_RIGHT | ES_NUMBER
    LTEXT           "MB   (1 - 4096, 0: no limit)",IDC_STATIC_PERFORMANCE_UNDO_MB,228,162,140,8
END

IDD_PREFERENCE_SUB_SEARCHING DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    CONTROL         "Highlight all matches in the text while Find or Replace is open",IDC_CHECK_HIGHLIGHTMATCHES,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,37,184,350,10
    CONTROL         "Find and Replace inline, in a small bar over the text instead of the dialog",IDC_CHECK_INLINEFIND,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,37,195,350,10
END

IDD_FIND_REPLACE_DLG DIALOGEX 0, 0, 412, 194
STYLE DS_SETFONT | DS_FIXEDSYS | WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME
FONT 8, "MS Shell Dlg", 0, 0, 0x0
BEGIN
    CONTROL         "Highlight all matches",IDC_CHECK_HIGHLIGHTALL,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,190,70,100,10
END

IDD_PREFERENCE_SUB_BACKUP DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    CONTROL         "Keep documents closed without saving for 7 days, encrypted",IDC_CHECK_KEEPCLOSED,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,85,92,270,10
    CONTROL         "Keep the undo history of open documents after a restart, encrypted",IDC_CHECK_KEEPUNDO,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,85,101,270,10
    PUSHBUTTON      "Master Password...",IDC_MASTERPASSWORD_BUTTON,85,186,90,14
    LTEXT           "Encrypts unsaved text and saved passwords, also without a system keyring.",IDC_MASTERPASSWORD_STATIC,181,189,200,8
END

IDD_PREFERENCE_SUB_DARKMODE DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "High Contrast",IDC_CONTRAST_GB_STATIC,37,165,380,32,BS_CENTER
    CONTROL         "Follow the system",IDC_RADIO_CONTRAST_SYSTEM,"Button",BS_AUTORADIOBUTTON | WS_GROUP,45,178,100,10
    CONTROL         "On",IDC_RADIO_CONTRAST_ON,"Button",BS_AUTORADIOBUTTON,150,178,60,10
    CONTROL         "Off",IDC_RADIO_CONTRAST_OFF,"Button",BS_AUTORADIOBUTTON,215,178,60,10
END

IDD_PREFERENCE_SUB_CLOUD_LINK DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    GROUPBOX        "Pictures in Documents",IDC_WEBPICTURES_GB_STATIC,89,186,268,19,BS_CENTER
    CONTROL         "Show web pictures without asking",IDC_CHECK_WEBPICTURES,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,95,194,256,10
END

IDD_PREFERENCE_SUB_MISC DIALOGEX 115, 10, 460, 205
STYLE DS_SETFONT | DS_FIXEDSYS | DS_CONTROL | WS_CHILD
FONT 8, "MS Shell Dlg", 0, 0, 0x1
BEGIN
    CONTROL         "Disable all animations",IDC_CHECK_NOANIMATIONS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,270,160,144,10
    CONTROL         "Disable smooth-scrolling",IDC_CHECK_NOSMOOTHSCROLL,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,270,173,144,10
    CONTROL         "Follow the system's reduced motion setting",IDC_CHECK_FOLLOWMOTION,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,270,140,188,10
    CONTROL         "Follow the system's text size",IDC_CHECK_FOLLOWTEXTSIZE,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,270,150,188,10
    CONTROL         "Middle-click scrolling",IDC_CHECK_MIDDLECLICKSCROLL,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,270,186,144,10
    LTEXT           "Rows per wheel notch:",IDC_SCROLLROWS_STATIC,37,160,90,8
    EDITTEXT        IDC_SCROLLROWS_EDIT,130,158,24,12,ES_RIGHT | ES_NUMBER
    LTEXT           "Columns per notch sideways:",IDC_SCROLLCOLUMNS_STATIC,37,173,90,8
    EDITTEXT        IDC_SCROLLCOLUMNS_EDIT,130,171,24,12,ES_RIGHT | ES_NUMBER
    LTEXT           "1 - 1000. 0: as set in Windows, 3 on other systems. Touchpads scroll faster with larger numbers.",IDC_SCROLLSTEP_STATIC,160,160,100,24
    CONTROL         "Block code of other programs",IDC_CHECK_BLOCKFOREIGN,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,270,100,144,10
    CONTROL         "Keep copied passwords out of clipboard history",IDC_CHECK_COPIEDSECRETS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,270,196,188,9
    CONTROL         "Install the notepadex and nex commands",IDC_CHECK_COMMANDLINETOOLS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,37,186,200,10
    LTEXT           "",IDC_COMMANDLINETOOLS_STATIC,49,197,200,8
    LTEXT           "Default shell:",IDC_TERMINALSHELL_STATIC,270,115,50,8
    COMBOBOX        IDC_COMBO_TERMINALSHELL,322,113,110,80,CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP
    LTEXT           "A screen reader says these when the caret comes to a line that has them.",IDC_LINENOTES_STATIC,37,206,300,8
    CONTROL         "Errors and warnings",IDC_CHECK_SAYERRORS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,37,216,100,10
    CONTROL         "Spelling and grammar",IDC_CHECK_SAYSPELLING,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,140,216,100,10
    CONTROL         "Changed lines",IDC_CHECK_SAYCHANGES,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,243,216,80,10
    CONTROL         "Breakpoints and bookmarks",IDC_CHECK_SAYBREAKPOINTS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,326,216,120,10
    CONTROL         "Play a sound for them, also without a screen reader",IDC_CHECK_LINESOUNDS,"Button",BS_AUTOCHECKBOX | WS_TABSTOP,37,228,300,10
END
"#;

/// Adds [`NOTEPADEX_CONTROLS_RC`] to the dialogs of `resources`.
fn add_notepadex_controls(resources: &mut Resources, defines: &Defines) {
    let extra = match nex_rc::parse(NOTEPADEX_CONTROLS_RC, defines) {
        Ok(r) => r,
        Err(e) => panic!("NotepadEX controls: {e}"),
    };
    for d in extra.dialogs {
        if let Some(o) = resources.dialogs.iter_mut().find(|o| o.name == d.name) {
            o.controls.extend(d.controls);
        }
    }
}

/// NotepadEX's layouts of the Notepad++ dialogs: the same controls on one
/// grid, grouped in cards (generated by tools/gen_modern_dialogs.py).
const MODERN_RC: &str = include_str!("../../../resources/notepadex/modern.rc");

/// The template of a dialog as Notepad++ lays it out, before NotepadEX's
/// layout takes its place.
#[cfg(test)]
pub fn original_dialog(name: &str) -> Option<Dialog> {
    let npp = npp();
    let mut all = Resources::default();
    for (_, text) in SCRIPTS {
        all.extend(nex_rc::parse(text, &npp.defines).ok()?);
    }
    all.extend(nex_rc::parse(NOTEPADEX_RC, &npp.defines).ok()?);
    add_notepadex_controls(&mut all, &npp.defines);
    all.dialog(name).cloned()
}

/// The dialogs NotepadEX lays out itself.
#[cfg(test)]
pub fn modern_dialogs() -> Vec<String> {
    let npp = npp();
    nex_rc::parse(MODERN_RC, &npp.defines)
        .unwrap()
        .dialogs
        .into_iter()
        .map(|d| d.name)
        .collect()
}

const WINDOWS_IDS: &str = "#define IDOK 1\n#define IDCANCEL 2\n#define IDABORT 3\n#define IDRETRY 4\n#define IDIGNORE 5\n#define IDYES 6\n#define IDNO 7\n#define IDCLOSE 8\n#define IDHELP 9\n#define IDC_STATIC -1\n";

pub fn npp() -> &'static Npp {
    static NPP: OnceLock<Npp> = OnceLock::new();
    NPP.get_or_init(|| {
        let mut defines = Defines::new();
        defines.load(WINDOWS_IDS);
        // resource.h and menuCmdID.h first: the other headers build on them.
        let core = |name: &str| name == "resource.h" || name == "menuCmdID.h";
        for (_, text) in HEADERS.iter().filter(|(n, _)| core(n)) {
            defines.load(text);
        }
        for (_, text) in HEADERS.iter().filter(|(n, _)| !core(n)) {
            defines.load(text);
        }
        defines.load(NOTEPADEX_IDS);
        let mut resources = Resources::default();
        for (name, text) in SCRIPTS {
            match nex_rc::parse(text, &defines) {
                Ok(r) => resources.extend(r),
                Err(e) => panic!("{name}: {e}"),
            }
        }
        match nex_rc::parse(NOTEPADEX_RC, &defines) {
            Ok(r) => resources.extend(r),
            Err(e) => panic!("NotepadEX dialogs: {e}"),
        }
        add_notepadex_controls(&mut resources, &defines);
        // NotepadEX's layouts take the place of the Notepad++ ones
        match nex_rc::parse(MODERN_RC, &defines) {
            Ok(r) => {
                for d in r.dialogs {
                    match resources.dialogs.iter_mut().find(|o| o.name == d.name) {
                        Some(o) => *o = d,
                        None => resources.dialogs.push(d),
                    }
                }
            }
            Err(e) => panic!("modern.rc: {e}"),
        }
        rebrand(&mut resources, &defines);
        let mut command_names = HashMap::new();
        for name in defines.names().filter(|n| n.starts_with("IDM_")) {
            if let Some(v) = defines.int(name) {
                command_names
                    .entry(v as i32)
                    .or_insert_with(|| name.to_string());
            }
        }
        Npp {
            defines,
            resources,
            command_names,
        }
    })
}

/// A text of the Notepad++ resources as NotepadEX shows it: the program
/// is NotepadEX, so "Notepad++" becomes "NotepadEX" in every menu, dialog
/// and message. Notepad++ itself is credited in ? > About Notepad++.
pub fn rebrand_text(text: &str) -> String {
    if !text.contains("Notepad++") && !text.contains("notepad++") {
        return text.to_string();
    }
    text
        // the collection is Notepad++'s, not NotepadEX's: no name at all
        .replace(
            "Notepad++ User Defined Languages Collection",
            "User Defined Languages Collection",
        )
        .replace("Notepad++", crate::app::APP_NAME)
        .replace("notepad++.exe", "notepadex.exe")
        .replace("notepad++", "notepadex")
}

/// Puts the languages beyond Notepad++ in a Language menu: the long one, or
/// the compact one with a submenu for each letter.
fn add_languages(menu: &mut Vec<MenuItem>, defines: &Defines) {
    fn text(item: &MenuItem) -> String {
        match item {
            MenuItem::Item { text, .. } | MenuItem::Popup { text, .. } => text.to_lowercase(),
            MenuItem::Separator => String::new(),
        }
    }
    /// Before the first greater one of `list`, or at the end.
    fn insert(list: &mut Vec<MenuItem>, item: MenuItem) {
        let at = list.iter().position(|i| text(i) > text(&item));
        list.insert(at.unwrap_or(list.len()), item);
    }
    /// The entries of the languages: between the first two separators.
    fn entries(menu: &[MenuItem]) -> std::ops::Range<usize> {
        let mut at = (0..menu.len()).filter(|&i| matches!(menu[i], MenuItem::Separator));
        let start = at.next().map_or(0, |i| i + 1);
        start..at.next().unwrap_or(menu.len())
    }
    let compact = menu
        .iter()
        .any(|i| matches!(i, MenuItem::Popup { text, .. } if text == "A"));
    for l in nex_core::lang::LANGUAGES {
        let Some(id_name) = l.menu_id else { continue };
        if l.lang_type != nex_core::LangType::EXTERNAL {
            continue;
        }
        let id = defines.int(id_name).expect("the language's command") as i32;
        let new = MenuItem::Item {
            text: l.short_name.into(),
            id_name: id_name.into(),
            id,
            flags: Vec::new(),
        };
        let letter = l.short_name[..1].to_uppercase();
        // where the letter's entries are, or would be
        let all = entries(menu);
        let first = all
            .clone()
            .find(|&i| text(&menu[i]) >= letter.to_lowercase())
            .unwrap_or(all.end);
        let count = menu[first..all.end]
            .iter()
            .take_while(|i| text(i).starts_with(&letter.to_lowercase()))
            .count();
        if !compact {
            let mut list: Vec<_> = menu.drain(first..first + count).collect();
            insert(&mut list, new);
            menu.splice(first..first, list);
        } else if let (1, Some(MenuItem::Popup { items, .. })) = (count, menu.get_mut(first)) {
            insert(items, new);
        } else if count == 0 {
            menu.insert(first, new);
        } else {
            // the letter's only entry so far moves to a submenu
            let mut items: Vec<_> = menu.drain(first..first + count).collect();
            insert(&mut items, new);
            menu.insert(
                first,
                MenuItem::Popup {
                    text: letter,
                    items,
                },
            );
        }
    }
}

/// Rebrands the menus and dialogs, points the About box at NotepadEX's
/// website, adds the About pages of the projects it derives from or follows
/// to the ? menu and makes GitHub issues its support (Support, Submit Feedback...).
fn rebrand(resources: &mut Resources, defines: &Defines) {
    fn items(list: &mut [MenuItem]) {
        for item in list.iter_mut() {
            match item {
                // Folder as Workspace is the Explorer (crate::explorer)
                MenuItem::Item { text, id, .. } if *id == cmd::IDM_VIEW_FILEBROWSER => {
                    *text = "Explorer (Folder as Wor&kspace)".into()
                }
                MenuItem::Item { text, .. } => *text = rebrand_text(text),
                MenuItem::Popup { text, items: sub } => {
                    *text = rebrand_text(text);
                    items(sub);
                }
                MenuItem::Separator => {}
            }
        }
    }
    for menu in &mut resources.menus {
        items(&mut menu.items);
        if menu.name != "IDR_M30_MENU" {
            continue;
        }
        for item in menu.items.iter_mut() {
            if let MenuItem::Popup { text, items } = item {
                if text == "&Language" {
                    add_languages(items, defines);
                }
            }
        }
        let help = menu.items.iter_mut().find_map(|i| match i {
            MenuItem::Popup { text, items } if text == "&?" => Some(items),
            _ => None,
        });
        if let Some(help) = help {
            let at = help
                .iter()
                .position(|i| matches!(i, MenuItem::Item { id, .. } if *id == cmd::IDM_ABOUT))
                .map_or(help.len(), |p| p + 1);
            let item = |text: &str, id_name: &str, id: i32| MenuItem::Item {
                text: text.into(),
                id_name: id_name.into(),
                id,
                flags: Vec::new(),
            };
            help.insert(
                at,
                item(
                    "About Excalidraw and draw.io",
                    "IDM_ABOUT_DIAGRAMS",
                    IDM_ABOUT_DIAGRAMS,
                ),
            );
            help.insert(at, item("About UMLet", "IDM_ABOUT_UMLET", IDM_ABOUT_UMLET));
            help.insert(at, item("About Zed", "IDM_ABOUT_ZED", IDM_ABOUT_ZED));
            help.insert(at, item("About Notepad++", "IDM_ABOUT_NPP", IDM_ABOUT_NPP));
            // GitHub issues are NotepadEX's support: the forum entry leads
            // there, and Submit Feedback opens a new issue.
            let forum = help
                .iter_mut()
                .position(|i| matches!(i, MenuItem::Item { id, .. } if *id == cmd::IDM_FORUM));
            if let Some(p) = forum {
                if let MenuItem::Item { text, .. } = &mut help[p] {
                    *text = format!("{} Support (GitHub Issues)", crate::app::APP_NAME);
                }
                help.insert(
                    p + 1,
                    item(
                        "Submit Feedback...",
                        "IDM_SUBMIT_FEEDBACK",
                        IDM_SUBMIT_FEEDBACK,
                    ),
                );
            }
        }
        // Encoding > Character sets > Western European > ISO 8859-10, where
        // Notepad++ has it commented out: after ISO 8859-1
        let western = menu
            .items
            .iter_mut()
            .find_map(|i| match i {
                MenuItem::Popup { text, items } if text == "E&ncoding" => Some(items),
                _ => None,
            })
            .and_then(|enc| {
                enc.iter_mut().find_map(|i| match i {
                    MenuItem::Popup { text, items } if text == "Character sets" => Some(items),
                    _ => None,
                })
            })
            .and_then(|sets| {
                sets.iter_mut().find_map(|i| match i {
                    MenuItem::Popup { text, items } if text == "Western European" => Some(items),
                    _ => None,
                })
            });
        if let Some(western) = western {
            let at = western
                .iter()
                .position(
                    |i| matches!(i, MenuItem::Item { id, .. } if *id == cmd::IDM_FORMAT_ISO_8859_1),
                )
                .map_or(0, |p| p + 1);
            western.insert(
                at,
                MenuItem::Item {
                    text: "ISO 8859-10".into(),
                    id_name: "IDM_FORMAT_ISO_8859_10".into(),
                    id: IDM_FORMAT_ISO_8859_10,
                    flags: Vec::new(),
                },
            );
        }
        // Tools > Integrations (see integrations.rs)
        let tools = menu.items.iter_mut().find_map(|i| match i {
            MenuItem::Popup { text, items } if text == "T&ools" => Some(items),
            _ => None,
        });
        if let Some(tools) = tools {
            let item = |text: &str, id_name: &str, id: i32| MenuItem::Item {
                text: text.into(),
                id_name: id_name.into(),
                id,
                flags: Vec::new(),
            };
            tools.push(MenuItem::Separator);
            tools.push(MenuItem::Popup {
                text: "&Integrations".into(),
                items: vec![
                    item(
                        "Share as GitHub &Gist",
                        "IDM_TOOL_INTEG_GIST",
                        IDM_TOOL_INTEG_GIST,
                    ),
                    item(
                        "Send to Chat &Webhook",
                        "IDM_TOOL_INTEG_WEBHOOK",
                        IDM_TOOL_INTEG_WEBHOOK,
                    ),
                    item(
                        "Web &Clipper...",
                        "IDM_TOOL_INTEG_CLIPPER",
                        IDM_TOOL_INTEG_CLIPPER,
                    ),
                    MenuItem::Separator,
                    item(
                        "Integration &Settings...",
                        "IDM_TOOL_INTEG_SETTINGS",
                        IDM_TOOL_INTEG_SETTINGS,
                    ),
                ],
            });
        }
    }
    for dlg in &mut resources.dialogs {
        dlg.caption = rebrand_text(&dlg.caption);
        for c in &mut dlg.controls {
            if c.text == "https://notepad-plus-plus.org/" {
                c.text = crate::view_ops::HOME_PAGE.to_string();
            }
            c.text = rebrand_text(&c.text);
        }
    }
}

pub fn dialog(name: &str) -> &'static Dialog {
    npp()
        .resources
        .dialog(name)
        .unwrap_or_else(|| panic!("dialog {name} is missing from the resources"))
}

pub fn menu(name: &str) -> &'static Menu {
    npp()
        .resources
        .menu(name)
        .unwrap_or_else(|| panic!("menu {name} is missing from the resources"))
}

pub fn command_id(name: &str) -> Option<i32> {
    thread_local! {
        // the ones asked for: the toolbar and the menus ask in every frame,
        // and most are sums of other names
        static KNOWN: RefCell<HashMap<String, Option<i32>>> = RefCell::default();
    }
    KNOWN.with_borrow_mut(|known| {
        if let Some(id) = known.get(name) {
            return *id;
        }
        let id = npp().defines.int(name).map(|v| v as i32);
        known.insert(name.to_string(), id);
        id
    })
}

pub fn icon_bytes(path: &str) -> Option<&'static [u8]> {
    ICONS.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

/// The toolbar bitmaps of "Standard icons" (`.bmp`).
pub fn bitmap_bytes(path: &str) -> Option<&'static [u8]> {
    BITMAPS.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NotepadEX's layouts keep every control of the Notepad++ templates,
    /// with its identifier, kind, class, text and styles.
    #[test]
    fn modern_layouts_keep_every_control() {
        let ours = modern_dialogs();
        assert!(ours.len() >= 26);
        for name in &ours {
            // the Find dialog has a layout for each tab: NAME__TAB
            let base = name.split("__").next().unwrap_or(name);
            let Some(original) = original_dialog(base) else {
                continue;
            };
            let modern = dialog(name);
            let sig = |d: &Dialog| {
                let mut v: Vec<String> = d
                    .controls
                    .iter()
                    // (Smooth font is a list in place of the check box)
                    .filter(|c| {
                        !matches!(c.id_name.as_str(), "IDC_STATIC" | "IDC_CHECK_SMOOTHFONT")
                    })
                    .map(|c| {
                        // a label may be aligned anew
                        let styles: Vec<&String> = c
                            .styles
                            .iter()
                            .filter(|s| !matches!(s.as_str(), "SS_RIGHT" | "SS_CENTER" | "SS_LEFT"))
                            .collect();
                        format!(
                            "{} {:?} {} {:?} {:?}",
                            c.id_name, c.kind, c.class, styles, c.not_styles
                        )
                    })
                    .collect();
                v.sort();
                v
            };
            assert_eq!(sig(&original), sig(modern), "{name}");
        }
    }

    /// In NotepadEX's layouts no two controls overlap (but for those drawn
    /// on purpose over another, and group boxes around theirs) and every
    /// control is inside its dialog.
    /// Controls in one place that are never shown together.
    fn share_place(dialog: &str, a: &str, b: &str) -> bool {
        let pair =
            |f: &dyn Fn(&str) -> bool, g: &dyn Fn(&str) -> bool| (f(a) && g(b)) || (f(b) && g(a));
        match dialog {
            // the global overrides in the place of a language's keywords
            "IDD_STYLER_DLG" => pair(&|s| s.starts_with("IDC_GLOBAL_"), &|s| {
                s.contains("KEYWORDS") || s == "IDC_PLUSSYMBOL_STATIC"
            }),
            // each tab has its buttons
            "IDD_PLUGINSADMIN_DLG" => {
                let right = [
                    "IDC_PLUGINADM_INSTALL",
                    "IDC_PLUGINADM_UPDATE",
                    "IDC_PLUGINADM_REMOVE",
                ];
                let left = ["IDC_PLUGINADM_ACTIVATE", "IDC_PLUGINADM_DEACTIVATE"];
                (right.contains(&a) && right.contains(&b))
                    || (left.contains(&a) && left.contains(&b))
            }
            _ => false,
        }
    }

    #[test]
    fn modern_layouts_do_not_overlap() {
        use nex_rc::ControlKind;
        for name in modern_dialogs() {
            if name.contains("__") {
                // the Find dialog's: dialogs.rs tests them tab by tab
                continue;
            }
            let d = dialog(&name);
            let shown: Vec<_> = d
                .controls
                .iter()
                .filter(|c| c.kind != ControlKind::GroupBox)
                .filter(|c| !c.not_styles.iter().any(|s| s == "WS_VISIBLE"))
                .collect();
            let rect = |c: &nex_rc::Control| {
                let h = if c.kind == ControlKind::ComboBox {
                    12
                } else {
                    c.h
                };
                (c.x, c.y, c.x + c.w, c.y + h)
            };
            for c in &d.controls {
                let (x0, y0, x1, y1) = rect(c);
                assert!(
                    x0 >= 0 && y0 >= 0 && x1 <= d.w && y1 <= d.h,
                    "{name}: {} is outside the dialog",
                    c.id_name
                );
            }
            for (i, a) in shown.iter().enumerate() {
                for b in &shown[i + 1..] {
                    let (ax0, ay0, ax1, ay1) = rect(a);
                    let (bx0, by0, bx1, by1) = rect(b);
                    let overlap = ax0 < bx1 && bx0 < ax1 && ay0 < by1 && by0 < ay1;
                    assert!(
                        !overlap || share_place(&name, &a.id_name, &b.id_name),
                        "{name}: {} {:?} overlaps {} {:?}",
                        a.id_name,
                        (a.x, a.y, a.w, a.h),
                        b.id_name,
                        (b.x, b.y, b.w, b.h)
                    );
                }
            }
        }
    }

    #[test]
    fn rebranded() {
        fn walk(items: &[MenuItem], out: &mut Vec<(String, i32)>) {
            for i in items {
                match i {
                    MenuItem::Item { text, id, .. } => out.push((text.clone(), *id)),
                    MenuItem::Popup { text, items } => {
                        out.push((text.clone(), 0));
                        walk(items, out);
                    }
                    MenuItem::Separator => {}
                }
            }
        }
        let n = npp();
        let mut texts = Vec::new();
        for m in &n.resources.menus {
            walk(&m.items, &mut texts);
        }
        for d in &n.resources.dialogs {
            texts.push((d.caption.clone(), 0));
            texts.extend(d.controls.iter().map(|c| (c.text.clone(), 0)));
        }
        for (t, id) in &texts {
            if *id != IDM_ABOUT_NPP {
                assert!(!t.to_lowercase().contains("notepad++"), "{t}");
            }
        }
        let find = |id: i32| texts.iter().find(|(_, i)| *i == id).unwrap().0.clone();
        assert_eq!(find(cmd::IDM_ABOUT), "About NotepadEX");
        assert_eq!(find(IDM_ABOUT_NPP), "About Notepad++");
        assert_eq!(find(IDM_ABOUT_ZED), "About Zed");
        assert_eq!(find(IDM_ABOUT_UMLET), "About UMLet");
        assert_eq!(find(IDM_ABOUT_DIAGRAMS), "About Excalidraw and draw.io");
        assert_eq!(find(cmd::IDM_HOMESWEETHOME), "NotepadEX Home");
        assert_eq!(find(cmd::IDM_FORUM), "NotepadEX Support (GitHub Issues)");
        assert_eq!(find(IDM_SUBMIT_FEEDBACK), "Submit Feedback...");
        // Submit Feedback follows Support in the ? menu
        let at = |id: i32| texts.iter().position(|(_, i)| *i == id).unwrap();
        assert_eq!(at(IDM_SUBMIT_FEEDBACK), at(cmd::IDM_FORUM) + 1);
        // ISO 8859-10, commented out in Notepad++, follows ISO 8859-1
        assert_eq!(find(IDM_FORMAT_ISO_8859_10), "ISO 8859-10");
        assert_eq!(
            at(IDM_FORMAT_ISO_8859_10),
            at(cmd::IDM_FORMAT_ISO_8859_1) + 1
        );
        // the new commands take no identifier of Notepad++
        assert_eq!(find(IDM_TOOL_INTEG_GIST), "Share as GitHub &Gist");
        for id in [
            IDM_ABOUT_NPP,
            IDM_ABOUT_ZED,
            IDM_ABOUT_UMLET,
            IDM_ABOUT_DIAGRAMS,
            IDM_SUBMIT_FEEDBACK,
            IDM_TOOL_INTEG_GIST,
            IDM_TOOL_INTEG_WEBHOOK,
            IDM_TOOL_INTEG_SETTINGS,
        ] {
            let names: Vec<_> = n
                .defines
                .names()
                .filter(|m| m.starts_with("IDM_") && n.defines.int(m) == Some(id as _))
                .collect();
            assert_eq!(names.len(), 1, "{names:?}");
        }
        let about = dialog("IDD_ABOUTBOX");
        assert!(about
            .controls
            .iter()
            .any(|c| c.text == "https://www.notepadex.com/"));
    }

    #[test]
    fn language_menus_have_every_language() {
        let mut menus = Vec::new();
        for i in &menu("IDR_M30_MENU").items {
            if let MenuItem::Popup { text, items } = i {
                if text == "&Language" {
                    menus.push(items);
                }
            }
        }
        assert_eq!(menus.len(), 2);
        let title = |i: &MenuItem| match i {
            MenuItem::Item { text, .. } | MenuItem::Popup { text, .. } => text.clone(),
            MenuItem::Separator => "-".to_string(),
        };
        let long: Vec<String> = menus[0].iter().map(title).collect();
        let short: Vec<String> = menus[1].iter().map(title).collect();
        assert_eq!(
            short.concat(),
            "None (Normal Text)-ABCDEFGHIJKLMNOPRSTVWGSLXMLYAMLZig-User Defined LanguageUser-Defined"
        );
        let after = |a: &str, b: &str| {
            let at = long.iter().position(|t| t == a).unwrap();
            assert_eq!(long[at + 1], b);
        };
        after("Makefile", "Markdown");
        after("Markdown", "Matlab");
        after("KIXtart", "Kotlin");
        after("YAML", "Zig");
        let mut ids = std::collections::HashSet::new();
        for l in nex_core::lang::LANGUAGES {
            let Some(name) = l.menu_id else { continue };
            let id = command_id(name).unwrap_or_else(|| panic!("{name}"));
            assert!(ids.insert(id), "{name}");
            assert_eq!(npp().command_names[&id], name);
            fn has(items: &[MenuItem], id: i32) -> usize {
                let one = |i: &MenuItem| match i {
                    MenuItem::Item { id: other, .. } => (*other == id) as usize,
                    MenuItem::Popup { items, .. } => has(items, id),
                    MenuItem::Separator => 0,
                };
                items.iter().map(one).sum()
            }
            for m in &menus {
                assert_eq!(has(m, id), 1, "{name}");
            }
        }
    }

    #[test]
    fn resources_load() {
        let n = npp();
        // Notepad++'s 70, NotepadEX's own Preferences > MCP Server,
        // AI Agent, Integrations, Title Bar, Keymap, Fonts, Background
        // Image and Graphics, and the layouts of the Find dialog's 5 tabs
        assert_eq!(n.resources.dialogs.len(), 83);
        assert_eq!(cmd::IDM_FILE_NEW, 41001);
        assert_eq!(n.command_names[&41001], "IDM_FILE_NEW");
        assert!(dialog("IDD_PREFERENCE_BOX").w == 580);
        for (c, icon, dis) in crate::tables::TOOLBAR {
            if !c.is_empty() {
                assert!(command_id(c).is_some(), "{c}");
                assert!(
                    icon_bytes(icon).is_some() && icon_bytes(dis).is_some(),
                    "{icon}"
                );
            }
        }
        for (c, bmp) in crate::tables::TOOLBAR_STANDARD {
            assert!(command_id(c).is_some(), "{c}");
            assert!(bitmap_bytes(bmp).is_some(), "{bmp}");
        }
        // every Fluent icon also comes filled, and in the dark mode set
        for (c, icon, dis) in crate::tables::TOOLBAR {
            if !c.is_empty() {
                for p in [icon, dis] {
                    for q in [
                        p.replace("/regular/", "/filled/"),
                        p.replace("light/", "dark/"),
                    ] {
                        assert!(icon_bytes(&q).is_some(), "{q}");
                    }
                }
            }
        }
        for (_, c, ..) in crate::tables::KEY_DEFS {
            assert!(command_id(c).is_some(), "{c}");
        }
    }
}
