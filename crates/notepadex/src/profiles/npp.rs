//! Import from an installed Notepad++, or from the folder of a portable
//! one: `config.xml`, `shortcuts.xml`, `stylers.xml`, `themes` and the
//! user-defined languages become a profile.

use super::bundle::{is_plain_xml_name, Bundle};
#[cfg(not(target_arch = "wasm32"))]
use super::import::Found;
use super::import::{Files, Imported};
use super::Part;
use crate::styler::Model;

const CONFIG: &str = "config.xml";
const SHORTCUTS: &str = "shortcuts.xml";
const STYLERS: &str = "stylers.xml";
const LANGUAGE: &str = "userDefineLang.xml";
/// The languages, with the tab settings each was given.
const LANGS: &str = "langs.xml";
/// The translation of the menus, when there is one.
const NATIVE_LANG: &str = crate::native_lang::NATIVE_LANG_XML;
const ALL: [&str; 6] = [CONFIG, SHORTCUTS, STYLERS, LANGUAGE, LANGS, NATIVE_LANG];

/// Whether a file picked by hand is one of Notepad++'s.
pub fn knows(name: &str) -> bool {
    ALL.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// Notepad++'s settings folders of this user.
#[cfg(not(target_arch = "wasm32"))]
pub fn find() -> Vec<Found> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    };
    let mut dirs = Vec::new();
    if cfg!(windows) {
        dirs.extend(var("APPDATA").map(|d| d.join("Notepad++")));
        for v in ["ProgramFiles", "ProgramFiles(x86)"] {
            // a portable one: its settings beside it
            let dir = var(v).map(|d| d.join("Notepad++"));
            dirs.extend(dir.filter(|d| d.join("doLocalConf.xml").is_file()));
        }
    } else if let Some(home) = var("HOME") {
        // in Wine
        let prefix = var("WINEPREFIX").unwrap_or_else(|| home.join(".wine"));
        let users = std::fs::read_dir(prefix.join("drive_c/users"));
        for user in users.into_iter().flatten().flatten() {
            dirs.push(user.path().join("AppData/Roaming/Notepad++"));
        }
    }
    dirs.into_iter()
        .filter(|d| d.join(CONFIG).is_file())
        .map(|d| Found {
            name: "Notepad++".into(),
            files: read_folder(&d),
            place: d.display().to_string(),
        })
        .collect()
}

/// The settings in a folder of Notepad++'s.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_folder(dir: &std::path::Path) -> Files {
    // Settings on cloud: the folder named there has them
    let cloud = std::fs::read_to_string(dir.join("cloud/choice"))
        .ok()
        .map(|t| std::path::PathBuf::from(t.trim()))
        .filter(|d| d.join(CONFIG).is_file());
    let dir = cloud.as_deref().unwrap_or(dir);
    let mut out = Files::new();
    for name in ALL {
        if let Some(t) = read_text(&dir.join(name)) {
            out.insert(name.into(), t);
        }
    }
    for sub in ["themes", "userDefineLangs"] {
        for e in std::fs::read_dir(dir.join(sub))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            if !is_plain_xml_name(&name) {
                continue;
            }
            if let Some(t) = read_text(&e.path()) {
                out.insert(format!("{sub}/{name}"), t);
            }
        }
    }
    out
}

/// A file as text: UTF-8, whatever else is in it.
#[cfg(not(target_arch = "wasm32"))]
fn read_text(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(
        String::from_utf8_lossy(&bytes)
            .trim_start_matches('\u{feff}')
            .to_string(),
    )
}

/// Where a value of Notepad++'s `config.xml` goes in the Preferences.
enum To {
    Check(&'static str, &'static str),
    /// A check box that says the opposite.
    Not(&'static str, &'static str),
    Text(&'static str, &'static str),
    /// A number that is the item of a list.
    Item(&'static str, &'static str),
    /// The item of a list for each value.
    Pick(&'static str, &'static str, &'static [(&'static str, usize)]),
    /// The page, the first radio button of the group, and the button of
    /// each value.
    Radio(
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
    ),
    /// A slider, and the numbers at its ends.
    Slider(&'static str, &'static str, i32, i32),
    /// A character, by its code.
    Char(&'static str, &'static str),
}
use To::*;

const GENERAL: &str = "General";
const TOOLBAR: &str = "Toolbar";
const TABS: &str = "Tab Bar";
const EDITING1: &str = "Editing 1";
const EDITING2: &str = "Editing 2";
const MARGINS: &str = "Margins/Border/Edge";
const NEW: &str = "New Document";
const HIGHLIGHT: &str = "Highlighting";
const SEARCHING: &str = "Searching";
const BACKUP: &str = "Backup";
const AUTOC: &str = "Auto-Completion";
const MULTI: &str = "Multi-Instance & Date";
const LARGE: &str = "Performance";
const PRINT: &str = "Print";
const MISC: &str = "MISC.";
const LINKS: &str = "Cloud & Link";

/// `GUIConfig` name, attribute ("": the text in the element), and where it
/// goes. What [`crate::config::VIEW`] has under the same name is taken as
/// it is.
const TABLE: &[(&str, &str, To)] = &[
    ("MenuBar", "", Not(GENERAL, "IDC_CHECK_HIDEMENUBAR")),
    ("StatusBar", "", Not(GENERAL, "IDC_CHECK_HIDESTATUSBAR")),
    (
        "MISC",
        "hideMenuRightShortcuts",
        Check(GENERAL, "IDC_CHECK_HIDERIGHTSHORTCUTSOFMENUBAR"),
    ),
    ("ToolBar", "visible", Not(TOOLBAR, "IDC_CHECK_HIDE")),
    (
        "ToolBar",
        "",
        Radio(
            TOOLBAR,
            "IDC_RADIO_SMALLICON",
            &[
                ("small", "IDC_RADIO_SMALLICON"),
                ("large", "IDC_RADIO_BIGICON"),
                ("small2", "IDC_RADIO_SMALLICON2"),
                ("large2", "IDC_RADIO_BIGICON2"),
                ("standard", "IDC_RADIO_STANDARD"),
            ],
        ),
    ),
    (
        "ToolBar",
        "fluentMono",
        Radio(
            TOOLBAR,
            "IDC_RADIO_COMPLETE",
            &[("yes", "IDC_RADIO_COMPLETE"), ("no", "IDC_RADIO_PARTIAL")],
        ),
    ),
    (
        "ToolBar",
        "fluentColor",
        Radio(
            TOOLBAR,
            "IDC_RADIO_RED",
            &[
                ("0", "IDC_RADIO_DEFAULTCOLOR"),
                ("1", "IDC_RADIO_RED"),
                ("2", "IDC_RADIO_GREEN"),
                ("3", "IDC_RADIO_BLUE"),
                ("4", "IDC_RADIO_PURPLE"),
                ("5", "IDC_RADIO_CYAN"),
                ("6", "IDC_RADIO_OLIVE"),
                ("7", "IDC_RADIO_YELLOW"),
                ("8", "IDC_RADIO_ACCENTCOLOR"),
                ("9", "IDC_RADIO_CUSTOMCOLOR"),
            ],
        ),
    ),
    ("TabBar", "hide", Check(TABS, "IDC_CHECK_TAB_HIDE")),
    ("TabBar", "vertical", Check(TABS, "IDC_CHECK_TAB_VERTICAL")),
    (
        "TabBar",
        "multiLine",
        Check(TABS, "IDC_CHECK_TAB_MULTILINE"),
    ),
    ("TabBar", "dragAndDrop", Not(TABS, "IDC_CHECK_LOCK")),
    (
        "TabBar",
        "doubleClick2Close",
        Check(TABS, "IDC_CHECK_DBCLICK2CLOSE"),
    ),
    (
        "TabBar",
        "quitOnEmpty",
        Check(TABS, "IDC_CHECK_TAB_LAST_EXIT"),
    ),
    ("TabBar", "reduce", Check(TABS, "IDC_CHECK_REDUCE")),
    (
        "TabBar",
        "drawInactiveTab",
        Check(TABS, "IDC_CHECK_DRAWINACTIVE"),
    ),
    ("TabBar", "drawTopBar", Check(TABS, "IDC_CHECK_ORANGE")),
    (
        "TabBar",
        "closeButton",
        Check(TABS, "IDC_CHECK_ENABLETABCLOSE"),
    ),
    ("TabBar", "pinButton", Check(TABS, "IDC_CHECK_ENABLETABPIN")),
    (
        "TabBar",
        "showOnlyPinnedButton",
        Check(TABS, "IDC_CHECK_SHOWONLYPINNEDBUTTON"),
    ),
    (
        "TabBar",
        "buttonsOninactiveTabs",
        Check(TABS, "IDC_CHECK_INACTTABDRAWBUTTON"),
    ),
    (
        "TabBar",
        "tabCompactLabelLen",
        Text(TABS, "IDC_EDIT_TABCOMPACTLABELLEN"),
    ),
    (
        "ScintillaPrimaryView",
        "currentLineIndicator",
        Radio(
            EDITING1,
            "IDC_RADIO_CLM_NONE",
            &[
                ("0", "IDC_RADIO_CLM_NONE"),
                ("1", "IDC_RADIO_CLM_HILITE"),
                ("2", "IDC_RADIO_CLM_FRAME"),
            ],
        ),
    ),
    (
        "ScintillaPrimaryView",
        "currentLineFrameWidth",
        Slider(EDITING1, "IDC_CARETLINEFRAME_WIDTH_SLIDER", 1, 6),
    ),
    ("Caret", "width", Item(EDITING1, "IDC_WIDTH_COMBO")),
    (
        "Caret",
        "blinkRate",
        Slider(EDITING1, "IDC_CARETBLINKRATE_SLIDER", 50, 2500),
    ),
    (
        "ScintillaPrimaryView",
        "lineWrapMethod",
        Radio(
            EDITING1,
            "IDC_RADIO_LWDEF",
            &[
                ("default", "IDC_RADIO_LWDEF"),
                ("aligned", "IDC_RADIO_LWALIGN"),
                ("indent", "IDC_RADIO_LWINDENT"),
            ],
        ),
    ),
    (
        "ScintillaPrimaryView",
        "smoothFont",
        // not smooth is as Windows is set
        Pick(
            EDITING1,
            crate::editing_prefs::SMOOTH_FONT,
            &[("no", 0), ("yes", 2)],
        ),
    ),
    (
        "ScintillaPrimaryView",
        "virtualSpace",
        Check(EDITING1, "IDC_CHECK_VIRTUALSPACE"),
    ),
    (
        "MISC",
        "enableFoldCmdToggable",
        Check(EDITING1, "IDC_CHECK_FOLDINGTOGGLE"),
    ),
    (
        "ScintillaPrimaryView",
        "rightClickKeepsSelection",
        Check(EDITING1, "IDC_CHECK_RIGHTCLICKKEEPSSELECTION"),
    ),
    (
        "ScintillaPrimaryView",
        "lineCopyCutWithoutSelection",
        Check(EDITING1, "IDC_CHECK_LINECUTCOPYWITHOUTSELECTION"),
    ),
    (
        "ScintillaPrimaryView",
        "selectedTextForegroundSingleColor",
        Check(EDITING1, "IDC_CHECK_SELECTEDTEXTSINGLECOLOR"),
    ),
    (
        "ScintillaPrimaryView",
        "scrollBeyondLastLine",
        Check(EDITING1, "IDC_CHECK_SCROLLBEYONDLASTLINE"),
    ),
    (
        "ScintillaPrimaryView",
        "disableAdvancedScrolling",
        Check(EDITING1, "IDC_CHECK_DISABLEADVANCEDSCROLL"),
    ),
    (
        "ScintillaPrimaryView",
        "disableSelectedTextDragDrop",
        Check(EDITING1, "IDC_CHECK_DISABLESELECTEDTEXTDRAGDROP"),
    ),
    (
        "ScintillaPrimaryView",
        "Wrap",
        Check(EDITING1, "IDC_CHECK_WORDWRAPBYDEFAULT"),
    ),
    (
        "ScintillaPrimaryView",
        "multiSelection",
        Check(EDITING2, "IDC_CHECK_MULTISELECTION"),
    ),
    (
        "ScintillaPrimaryView",
        "columnSel2MultiEdit",
        Check(EDITING2, "IDC_CHECK_COLUMN2MULTIEDITING"),
    ),
    (
        "ScintillaPrimaryView",
        "eolMode",
        Radio(
            EDITING2,
            "IDC_RADIO_ROUNDCORNER_CRLF",
            &[
                ("0", "IDC_RADIO_PLAINTEXT_CRLF"),
                ("1", "IDC_RADIO_ROUNDCORNER_CRLF"),
                ("2", "IDC_RADIO_PLAINTEXT_CRLF"),
                ("3", "IDC_RADIO_ROUNDCORNER_CRLF"),
            ],
        ),
    ),
    (
        "ScintillaPrimaryView",
        "npcMode",
        Radio(
            EDITING2,
            "IDC_RADIO_NPC_ABBREVIATION",
            &[
                ("1", "IDC_RADIO_NPC_ABBREVIATION"),
                ("2", "IDC_RADIO_NPC_CODEPOINT"),
            ],
        ),
    ),
    (
        "ScintillaPrimaryView",
        "npcCustomColor",
        Check(EDITING2, "IDC_CHECK_NPC_COLOR"),
    ),
    (
        "ScintillaPrimaryView",
        "npcIncludeCcUniEOL",
        Check(EDITING2, "IDC_CHECK_NPC_INCLUDECCUNIEOL"),
    ),
    (
        "ScintillaPrimaryView",
        "npcNoInputC0",
        Check(EDITING2, "IDC_CHECK_NPC_NOINPUTC0"),
    ),
    (
        "ScintillaPrimaryView",
        "folderMarkStyle",
        Radio(
            MARGINS,
            "IDC_RADIO_SIMPLE",
            &[
                ("simple", "IDC_RADIO_SIMPLE"),
                ("arrow", "IDC_RADIO_ARROW"),
                ("circle", "IDC_RADIO_CIRCLE"),
                ("box", "IDC_RADIO_BOX"),
                ("none", "IDC_RADIO_FOLDMARGENONE"),
            ],
        ),
    ),
    (
        "ScintillaPrimaryView",
        "borderWidth",
        Slider(MARGINS, "IDC_BORDERWIDTH_SLIDER", 0, 30),
    ),
    (
        "ScintillaPrimaryView",
        "borderEdge",
        Not(MARGINS, "IDC_CHECK_NOEDGE"),
    ),
    (
        "ScintillaPrimaryView",
        "edgeMultiColumnPos",
        Text(MARGINS, "IDC_COLUMNPOS_EDIT"),
    ),
    (
        "ScintillaPrimaryView",
        "isEdgeBgMode",
        Check(MARGINS, "IDC_CHECK_EDGEBGMODE"),
    ),
    (
        "ScintillaPrimaryView",
        "lineNumberMargin",
        Check(MARGINS, "IDC_CHECK_LINENUMBERMARGE"),
    ),
    (
        "ScintillaPrimaryView",
        "lineNumberDynamicWidth",
        Radio(
            MARGINS,
            "IDC_RADIO_DYNAMIC",
            &[("yes", "IDC_RADIO_DYNAMIC"), ("no", "IDC_RADIO_CONSTANT")],
        ),
    ),
    (
        "ScintillaPrimaryView",
        "paddingLeft",
        Slider(MARGINS, "IDC_PADDINGLEFT_SLIDER", 0, 30),
    ),
    (
        "ScintillaPrimaryView",
        "paddingRight",
        Slider(MARGINS, "IDC_PADDINGRIGHT_SLIDER", 0, 30),
    ),
    (
        "ScintillaPrimaryView",
        "distractionFreeDivPart",
        Slider(MARGINS, "IDC_DISTRACTIONFREE_SLIDER", 3, 9),
    ),
    (
        "ScintillaPrimaryView",
        "bookMarkMargin",
        Check(MARGINS, "IDC_CHECK_BOOKMARKMARGE"),
    ),
    (
        "NewDocDefaultSettings",
        "format",
        Radio(
            NEW,
            "IDC_RADIO_F_WIN",
            &[
                ("0", "IDC_RADIO_F_WIN"),
                ("1", "IDC_RADIO_F_MAC"),
                ("2", "IDC_RADIO_F_UNIX"),
            ],
        ),
    ),
    (
        "NewDocDefaultSettings",
        "encoding",
        Radio(
            NEW,
            "IDC_RADIO_ANSI",
            &[
                ("0", "IDC_RADIO_ANSI"),
                ("1", "IDC_RADIO_UTF8"),
                ("2", "IDC_RADIO_UTF16BIG"),
                ("3", "IDC_RADIO_UTF16SMALL"),
                ("4", "IDC_RADIO_UTF8_NO_BOM"),
            ],
        ),
    ),
    (
        "NewDocDefaultSettings",
        "openAnsiAsUTF8",
        Check(NEW, "IDC_CHECK_OPENANSIASUTF8"),
    ),
    (
        "NewDocDefaultSettings",
        "addNewDocumentOnStartup",
        Check(NEW, "IDC_CHECK_ADDNEWDOCONSTARTUP"),
    ),
    (
        "NewDocDefaultSettings",
        "useContentAsTabName",
        Check(NEW, "IDC_CHECK_USECONTENTASTABNAME"),
    ),
    (
        "openSaveDir",
        "value",
        Radio(
            "Default Directory",
            "IDC_OPENSAVEDIR_FOLLOWCURRENT_RADIO",
            &[
                ("0", "IDC_OPENSAVEDIR_FOLLOWCURRENT_RADIO"),
                ("1", "IDC_OPENSAVEDIR_REMEMBERLAST_RADIO"),
                ("2", "IDC_OPENSAVEDIR_ALWAYSON_RADIO"),
            ],
        ),
    ),
    (
        "openSaveDir",
        "defaultDirPath",
        Text("Default Directory", "IDC_OPENSAVEDIR_ALWAYSON_EDIT"),
    ),
    (
        "MISC",
        "isFolderDroppedOpenFiles",
        Check(
            "Default Directory",
            "IDC_OPENSAVEDIR_CHECK_DROPFOLDEROPENFILES",
        ),
    ),
    (
        "CheckHistoryFiles",
        "",
        Not("Recent Files History", "IDC_CHECK_DONTCHECKHISTORY"),
    ),
    (
        "langsExcluded",
        "langMenuCompact",
        Check("Language", "IDC_CHECK_LANGMENUCOMPACT"),
    ),
    (
        "MISC",
        "backSlashIsEscapeCharacterForSql",
        Check("Language", "IDC_CHECK_BACKSLASHISESCAPECHARACTERFORSQL"),
    ),
    (
        "MaintainIndent",
        "",
        Radio(
            "Indentation",
            "IDC_RADIO_AUTOINDENT_NONE",
            &[
                ("0", "IDC_RADIO_AUTOINDENT_NONE"),
                ("no", "IDC_RADIO_AUTOINDENT_NONE"),
                ("1", "IDC_RADIO_AUTOINDENT_ADVANCED"),
                ("yes", "IDC_RADIO_AUTOINDENT_ADVANCED"),
                ("2", "IDC_RADIO_AUTOINDENT_BASIC"),
            ],
        ),
    ),
    (
        "MarkAll",
        "matchCase",
        Check(HIGHLIGHT, "IDC_CHECK_MARKALLCASESENSITIVE"),
    ),
    (
        "MarkAll",
        "wholeWordOnly",
        Check(HIGHLIGHT, "IDC_CHECK_MARKALLWHOLEWORDONLY"),
    ),
    (
        "TagsMatchHighLight",
        "",
        Check(HIGHLIGHT, "IDC_CHECK_ENABLTAGSMATCHHILITE"),
    ),
    (
        "TagsMatchHighLight",
        "TagAttrHighLight",
        Check(HIGHLIGHT, "IDC_CHECK_ENABLTAGATTRHILITE"),
    ),
    (
        "TagsMatchHighLight",
        "HighLightNonHtmlZone",
        Check(HIGHLIGHT, "IDC_CHECK_HIGHLITENONEHTMLZONE"),
    ),
    (
        "SmartHighLight",
        "",
        Check(HIGHLIGHT, "IDC_CHECK_ENABLSMARTHILITE"),
    ),
    (
        "SmartHighLight",
        "matchCase",
        Check(HIGHLIGHT, "IDC_CHECK_SMARTHILITECASESENSITIVE"),
    ),
    (
        "SmartHighLight",
        "wholeWordOnly",
        Check(HIGHLIGHT, "IDC_CHECK_SMARTHILITEWHOLEWORDONLY"),
    ),
    (
        "SmartHighLight",
        "useFindSettings",
        Check(HIGHLIGHT, "IDC_CHECK_SMARTHILITEUSEFINDSETTINGS"),
    ),
    (
        "SmartHighLight",
        "onAnotherView",
        Check(HIGHLIGHT, "IDC_CHECK_SMARTHILITEANOTHERRVIEW"),
    ),
    (
        "Print",
        "lineNumber",
        Check(PRINT, "IDC_CHECK_PRINTLINENUM"),
    ),
    (
        "Print",
        "printOption",
        Radio(
            PRINT,
            "IDC_RADIO_WYSIWYG",
            &[
                ("0", "IDC_RADIO_WYSIWYG"),
                ("1", "IDC_RADIO_INVERT"),
                ("2", "IDC_RADIO_BW"),
                ("3", "IDC_RADIO_NOBG"),
            ],
        ),
    ),
    (
        "Print",
        "formFeedPageBreak",
        Check(PRINT, "IDC_CHECK_PRINTFORMFEED"),
    ),
    ("Print", "headerLeft", Text(PRINT, "IDC_EDIT_HLEFT")),
    ("Print", "headerMiddle", Text(PRINT, "IDC_EDIT_HMIDDLE")),
    ("Print", "headerRight", Text(PRINT, "IDC_EDIT_HRIGHT")),
    ("Print", "footerLeft", Text(PRINT, "IDC_EDIT_FLEFT")),
    ("Print", "footerMiddle", Text(PRINT, "IDC_EDIT_FMIDDLE")),
    ("Print", "footerRight", Text(PRINT, "IDC_EDIT_FRIGHT")),
    ("Print", "margeLeft", Text(PRINT, "IDC_EDIT_ML")),
    ("Print", "margeTop", Text(PRINT, "IDC_EDIT_MT")),
    ("Print", "margeRight", Text(PRINT, "IDC_EDIT_MR")),
    ("Print", "margeBottom", Text(PRINT, "IDC_EDIT_MB")),
    (
        "Searching",
        "inSelectionAutocheckThreshold",
        Text(SEARCHING, "IDC_INSELECTION_THRESHOLD_EDIT"),
    ),
    (
        "Searching",
        "fillFindWhatThreshold",
        Text(SEARCHING, "IDC_FILLFINDWHAT_THRESHOLD_EDIT"),
    ),
    (
        "Searching",
        "fillDirFieldFromActiveDoc",
        Check(SEARCHING, "IDC_CHECK_FILL_DIR_FIELD_FROM_ACTIVE_DOC"),
    ),
    (
        "Searching",
        "fillFindFieldWithSelected",
        Check(SEARCHING, "IDC_CHECK_FILL_FIND_FIELD_WITH_SELECTED"),
    ),
    (
        "Searching",
        "fillFindFieldSelectCaret",
        Check(SEARCHING, "IDC_CHECK_FILL_FIND_FIELD_SELECT_CARET"),
    ),
    (
        "Searching",
        "monospacedFontFindDlg",
        Check(SEARCHING, "IDC_CHECK_MONOSPACEDFONT_FINDDLG"),
    ),
    (
        "Searching",
        "findDlgAlwaysVisible",
        Check(SEARCHING, "IDC_CHECK_FINDDLG_ALWAYS_VISIBLE"),
    ),
    (
        "FinderConfig",
        "showOnlyOneEntryPerFoundLine",
        Check(SEARCHING, "IDC_CHECK_SHOWONCEPERFOUNDLINE"),
    ),
    (
        "FinderConfig",
        "FiF_ignoreunsavedChangesInOpenedFiles",
        Check(SEARCHING, "IDC_CHECK_FIF_IGNOREOPENEDFILES"),
    ),
    (
        "RememberLastSession",
        "",
        Check(BACKUP, "IDC_CHECK_REMEMBERSESSION"),
    ),
    (
        "KeepSessionAbsentFileEntries",
        "",
        Check(BACKUP, "IDC_CHECK_KEEPABSENTFILESINSESSION"),
    ),
    (
        "Backup",
        "action",
        Radio(
            BACKUP,
            "IDC_RADIO_BKNONE",
            &[
                ("0", "IDC_RADIO_BKNONE"),
                ("1", "IDC_RADIO_BKSIMPLE"),
                ("2", "IDC_RADIO_BKVERBOSE"),
            ],
        ),
    ),
    (
        "Backup",
        "isSnapshotMode",
        Check(BACKUP, "IDC_BACKUPDIR_RESTORESESSION_CHECK"),
    ),
    (
        "Backup",
        "useCustumDir",
        Check(BACKUP, "IDC_BACKUPDIR_CHECK"),
    ),
    ("Backup", "dir", Text(BACKUP, "IDC_BACKUPDIR_EDIT")),
    (
        "auto-completion",
        "autoCBrief",
        Check(AUTOC, "IDD_AUTOC_BRIEF_CHECK"),
    ),
    (
        "auto-completion",
        "funcParams",
        Check(AUTOC, "IDD_FUNC_CHECK"),
    ),
    (
        "auto-completion",
        "insertSelectedItemUseTAB",
        Check(AUTOC, "IDD_AUTOC_USETAB"),
    ),
    (
        "auto-completion",
        "insertSelectedItemUseENTER",
        Check(AUTOC, "IDD_AUTOC_USEENTER"),
    ),
    (
        "auto-completion",
        "autoCIgnoreNumbers",
        Check(AUTOC, "IDD_AUTOC_IGNORENUMBERS"),
    ),
    (
        "auto-completion",
        "triggerFromNbChar",
        // the slider keeps the number itself
        Slider(AUTOC, "IDC_AUTOC_CHAR_SLIDER", 0, 100),
    ),
    (
        "auto-insert",
        "parentheses",
        Check(AUTOC, "IDD_AUTOCPARENTHESES_CHECK"),
    ),
    (
        "auto-insert",
        "brackets",
        Check(AUTOC, "IDD_AUTOCBRACKET_CHECK"),
    ),
    (
        "auto-insert",
        "curlyBrackets",
        Check(AUTOC, "IDD_AUTOCCURLYBRACKET_CHECK"),
    ),
    (
        "auto-insert",
        "doubleQuotes",
        Check(AUTOC, "IDD_AUTOC_DOUBLEQUOTESCHECK"),
    ),
    (
        "auto-insert",
        "quotes",
        Check(AUTOC, "IDD_AUTOC_QUOTESCHECK"),
    ),
    (
        "auto-insert",
        "htmlXmlTag",
        Check(AUTOC, "IDD_AUTOCTAG_CHECK"),
    ),
    (
        "multiInst",
        "setting",
        Radio(
            MULTI,
            "IDC_MONOINST_RADIO",
            &[
                ("0", "IDC_MONOINST_RADIO"),
                ("1", "IDC_SESSIONININST_RADIO"),
                ("2", "IDC_MULTIINST_RADIO"),
            ],
        ),
    ),
    (
        "multiInst",
        "clipboardHistory",
        Check(MULTI, "IDC_CHECK_CLIPBOARDHISTORY"),
    ),
    (
        "multiInst",
        "documentList",
        Check(MULTI, "IDC_CHECK_DOCLIST"),
    ),
    (
        "multiInst",
        "characterPanel",
        Check(MULTI, "IDC_CHECK_CHARPANEL"),
    ),
    (
        "multiInst",
        "folderAsWorkspace",
        Check(MULTI, "IDC_CHECK_FILEBROWSER"),
    ),
    (
        "multiInst",
        "projectPanels",
        Check(MULTI, "IDC_CHECK_PROJECTPANEL"),
    ),
    ("multiInst", "documentMap", Check(MULTI, "IDC_CHECK_DOCMAP")),
    // (as Notepad++ spells it)
    (
        "multiInst",
        "fuctionList",
        Check(MULTI, "IDC_CHECK_FUNCLIST"),
    ),
    (
        "multiInst",
        "pluginPanels",
        Check(MULTI, "IDC_CHECK_PLUGINPANEL"),
    ),
    (
        "insertDateTime",
        "customizedFormat",
        Text(MULTI, "IDC_DATETIMEFORMAT_EDIT"),
    ),
    (
        "insertDateTime",
        "reverseDefaultOrder",
        Check(MULTI, "IDD_DATETIMEFORMAT_REVERSEORDER_CHECK"),
    ),
    (
        "wordCharList",
        "useDefault",
        Radio(
            "Delimiter",
            "IDC_RADIO_WORDCHAR_DEFAULT",
            &[
                ("yes", "IDC_RADIO_WORDCHAR_DEFAULT"),
                ("no", "IDC_RADIO_WORDCHAR_CUSTOM"),
            ],
        ),
    ),
    (
        "wordCharList",
        "charsAdded",
        Text("Delimiter", "IDC_WORDCHAR_CUSTOM_EDIT"),
    ),
    (
        "delimiterSelection",
        "leftmostDelimiter",
        Char("Delimiter", "IDC_EDIT_OPENDELIMITER"),
    ),
    (
        "delimiterSelection",
        "rightmostDelimiter",
        Char("Delimiter", "IDC_EDIT_CLOSEDELIMITER"),
    ),
    (
        "delimiterSelection",
        "delimiterSelectionOnEntireDocument",
        Check("Delimiter", "IDD_SEVERALLINEMODEON_CHECK"),
    ),
    (
        "largeFileRestriction",
        "isEnabled",
        Check(LARGE, "IDC_CHECK_PERFORMANCE_ENABLE"),
    ),
    (
        "largeFileRestriction",
        "fileSizeMB",
        Text(LARGE, "IDC_EDIT_PERFORMANCE_FILESIZE"),
    ),
    (
        "largeFileRestriction",
        "allowAutoCompletion",
        Check(LARGE, "IDC_CHECK_PERFORMANCE_ALLOWAUTOCOMPLETION"),
    ),
    (
        "largeFileRestriction",
        "allowBraceMatch",
        Check(LARGE, "IDC_CHECK_PERFORMANCE_ALLOWBRACEMATCH"),
    ),
    (
        "largeFileRestriction",
        "allowSmartHilite",
        Check(LARGE, "IDC_CHECK_PERFORMANCE_ALLOWSMARTHILITE"),
    ),
    (
        "largeFileRestriction",
        "allowClickableLink",
        Check(LARGE, "IDC_CHECK_PERFORMANCE_ALLOWCLICKABLELINK"),
    ),
    (
        "largeFileRestriction",
        "deactivateWordWrap",
        Check(LARGE, "IDC_CHECK_PERFORMANCE_DEACTIVATEWORDWRAP"),
    ),
    (
        "largeFileRestriction",
        "suppress2GBWarning",
        Check(LARGE, "IDC_CHECK_PERFORMANCE_SUPPRESS2GBWARNING"),
    ),
    (
        "uriCustomizedSchemes",
        "",
        Text(LINKS, "IDC_URISCHEMES_EDIT"),
    ),
    (
        "searchEngine",
        "searchEngineChoice",
        Radio(
            "Search Engine",
            "IDC_SEARCHENGINE_DUCKDUCKGO_RADIO",
            &[
                ("0", "IDC_SEARCHENGINE_CUSTOM_RADIO"),
                ("1", "IDC_SEARCHENGINE_DUCKDUCKGO_RADIO"),
                ("2", "IDC_SEARCHENGINE_GOOGLE_RADIO"),
                ("4", "IDC_SEARCHENGINE_YAHOO_RADIO"),
                ("5", "IDC_SEARCHENGINE_STACKOVERFLOW_RADIO"),
            ],
        ),
    ),
    (
        "searchEngine",
        "searchEngineCustom",
        Text("Search Engine", "IDC_SEARCHENGINE_EDIT"),
    ),
    ("TaskList", "", Check(MISC, "IDC_CHECK_ENABLEDOCSWITCHER")),
    ("MRU", "", Check(MISC, "IDC_CHECK_STYLEMRU")),
    (
        "MISC",
        "docPeekOnTab",
        Check(MISC, "IDC_CHECK_ENABLEDOCPEEKER"),
    ),
    (
        "MISC",
        "docPeekOnMap",
        Check(MISC, "IDC_CHECK_ENABLEDOCPEEKONMAP"),
    ),
    (
        "MISC",
        "writeTechnologyEngine",
        Item(MISC, crate::rendering::SETTING),
    ),
    ("MISC", "muteSounds", Check(MISC, "IDC_CHECK_MUTE_SOUNDS")),
    (
        "MISC",
        "isFawSymlinkAllowed",
        Check(MISC, "IDC_CHECK_ALOOWSIMLINKFAW"),
    ),
    (
        "TrayIcon",
        "",
        Item(MISC, "IDC_COMBO_SYSTRAY_ACTION_CHOICE"),
    ),
    (
        "DetectEncoding",
        "",
        Check(MISC, "IDC_CHECK_DETECTENCODING"),
    ),
    ("titleBar", "short", Check(MISC, "IDC_CHECK_SHORTTITLE")),
    (
        "SaveAllConfirm",
        "",
        Check(MISC, "IDC_CHECK_SAVEALLCONFIRM"),
    ),
    ("sessionExt", "", Text(MISC, "IDC_EDIT_SESSIONFILEEXT")),
    ("workspaceExt", "", Text(MISC, "IDC_EDIT_WORKSPACEFILEEXT")),
];

impl To {
    /// The key and value in NotepadEX's `config.xml`; None for a value that
    /// is not one of Notepad++'s.
    fn put(&self, v: &str) -> Option<(String, String)> {
        let on = matches!(v, "yes" | "show" | "1" | "true");
        let off = matches!(v, "no" | "hide" | "0" | "false");
        let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
        Some(match self {
            Check(p, id) if on || off => (format!("Preferences/{p}/Check/{id}"), yes(on)),
            Not(p, id) if on || off => (format!("Preferences/{p}/Check/{id}"), yes(off)),
            Check(..) | Not(..) => return None,
            Text(p, id) => (format!("Preferences/{p}/Text/{id}"), v.to_string()),
            Item(p, id) => {
                let n: usize = v.parse().ok()?;
                (format!("Preferences/{p}/Select/{id}"), n.to_string())
            }
            Pick(p, id, items) => {
                let (_, n) = items.iter().find(|(value, _)| *value == v)?;
                (format!("Preferences/{p}/Select/{id}"), n.to_string())
            }
            Radio(p, first, ids) => {
                let (_, id) = ids.iter().find(|(value, _)| *value == v)?;
                (
                    format!("Preferences/{p}/Text/radio:{first}"),
                    id.to_string(),
                )
            }
            Slider(p, id, min, max) => {
                let n = v.parse::<i32>().ok()?.clamp(*min, *max);
                let at = (n - min) as f32 * 100.0 / (max - min) as f32;
                (format!("Preferences/{p}/Slider/{id}"), format!("{at}"))
            }
            Char(p, id) => {
                let c = v.parse().ok().and_then(char::from_u32)?;
                (format!("Preferences/{p}/Text/{id}"), c.to_string())
            }
        })
    }
}

/// A Windows `COLORREF`, as Notepad++ writes it, as `RRGGBB`.
fn colour(v: &str) -> Option<String> {
    let c: u32 = v.parse().ok()?;
    Some(format!(
        "{:02X}{:02X}{:02X}",
        c & 0xFF,
        (c >> 8) & 0xFF,
        (c >> 16) & 0xFF
    ))
}

/// The attributes of the customized dark mode colours, in the order of
/// [`crate::theme::CUSTOM_COLOURS`].
const DARK_COLOURS: [&str; 12] = [
    "customColorMain",
    "customColorActive",
    "customColorMenuHotTrack",
    "customColorTop",
    "customColorError",
    "customColorText",
    "customColorDarkText",
    "customColorDisabledText",
    "customColorLinkText",
    "customColorEdge",
    "customColorHotEdge",
    "customColorDisabledEdge",
];

/// Makes a profile of Notepad++'s files.
pub fn convert(name: &str, files: &Files) -> Result<Imported, String> {
    let mut b = Bundle {
        name: name.to_string(),
        colour: Some(0x4F9D69),
        ..Bundle::default()
    };
    let mut taken = Vec::new();
    let mut left = Vec::new();
    let mut forced = Vec::new();
    if let Some(text) = files.get(CONFIG) {
        let doc = roxmltree::Document::parse(text).map_err(|e| format!("{CONFIG}: {e}"))?;
        forced = config(&doc, &mut b, &mut left);
        b.parts.insert(Part::Preferences);
        b.parts.insert(Part::Theme);
        // Notepad++'s own colours, not an extension's theme
        b.extensions.built_in = true;
        taken.push(match b.config.len() {
            1 => "1 preference".to_string(),
            n => format!("{n} preferences"),
        });
    }
    if let Some(text) = files.get(LANGS) {
        match tab_settings(text) {
            Ok(tabs) => {
                b.parts.insert(Part::Preferences);
                for (language, indent) in tabs {
                    b.config.insert(
                        format!("Preferences/Indentation/Text/#tab:{language}"),
                        indent,
                    );
                }
                taken.push("The tab settings of each language".into());
            }
            Err(e) => left.push(format!("{LANGS}: {e}")),
        }
    }
    if let Some(text) = files.get(NATIVE_LANG) {
        match translation(text) {
            Some((name, file)) => {
                b.parts.insert(Part::Preferences);
                b.config
                    .insert("GUIConfig/NotepadEXView/localization".into(), file.into());
                taken.push(format!("The language of the menus, {name}"));
            }
            None => left.push(format!("{NATIVE_LANG}: a translation that is not here")),
        }
    }
    if let Some(text) = files.get(SHORTCUTS) {
        let p = crate::shortcuts::parse(text).map_err(|e| format!("{SHORTCUTS}: {e}"))?;
        b.parts.insert(Part::Shortcuts);
        b.files.insert(SHORTCUTS.into(), text.clone());
        taken.push(format!(
            "{} changed shortcuts, {} macros and {} Run commands",
            p.internal.len() + p.scintilla.len(),
            p.macros.len(),
            p.user.len()
        ));
    }
    if let Some(text) = files.get(STYLERS) {
        let xml = with_forced(text, &forced).map_err(|e| format!("{STYLERS}: {e}"))?;
        b.parts.insert(Part::Theme);
        b.extensions.built_in = true;
        b.files.insert(STYLERS.into(), xml);
        taken.push("Fonts and colours of the Style Configurator".into());
    }
    for (name, text) in files {
        let Some(file) = name.strip_prefix("themes/") else {
            continue;
        };
        let Ok(xml) = with_forced(text, &forced) else {
            left.push(format!("{name}: not a theme"));
            continue;
        };
        if file == "DarkModeDefault.xml" {
            b.files.insert("stylersDark.xml".into(), xml);
        } else {
            b.themes.insert(file.to_string(), xml);
        }
    }
    // the picked theme is one NotepadEX has: what Global override forces
    // needs a copy of it
    let picked = b.files.get(crate::syntax::CHOICE_FILE).cloned();
    if let Some(name) = picked.filter(|_| !forced.is_empty()) {
        let file = format!("{name}.xml");
        let here = || crate::syntax::themes().into_iter().find(|t| t.name == name);
        if !b.themes.contains_key(&file) {
            let xml = here().and_then(|t| t.xml().ok());
            if let Some(xml) = xml.and_then(|x| with_forced(&x, &forced).ok()) {
                let own = format!("{name} (Notepad++)");
                b.themes.insert(format!("{own}.xml"), xml);
                b.files.insert(crate::syntax::CHOICE_FILE.into(), own);
            }
        }
    }
    match b.themes.len() {
        0 => {}
        1 => taken.push("1 theme".into()),
        n => taken.push(format!("{n} themes")),
    }
    let mut languages = 0;
    for (name, text) in files {
        if name != LANGUAGE && !name.starts_with("userDefineLangs/") {
            continue;
        }
        match crate::udl::parse(text) {
            Ok(langs) => {
                languages += langs.len();
                b.languages.insert(name.clone(), text.clone());
            }
            Err(e) => left.push(format!("{name}: {e}")),
        }
    }
    match languages {
        0 => {}
        1 => taken.push("1 user-defined language".into()),
        n => taken.push(format!("{n} user-defined languages")),
    }
    if b.parts.is_empty() && b.languages.is_empty() {
        return Err("There are no settings of Notepad++ here.".into());
    }
    Ok(Imported {
        bundle: b,
        taken,
        left,
    })
}

/// The tab settings in `langs.xml`, by language, as the Indentation page
/// keeps them; empty: the default ones.
fn tab_settings(xml: &str) -> Result<Vec<(&'static str, String)>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for n in doc.descendants().filter(|n| n.has_tag_name("Language")) {
        let Some(l) = n.attribute("name").and_then(nex_core::lang::by_name) else {
            continue;
        };
        let tabs = n
            .attribute("tabSettings")
            .and_then(|t| t.parse::<i32>().ok())
            .filter(|t| *t > 0 && *t & 0x7F != 0);
        let indent = tabs.map(|t| {
            format!(
                "{} {} {}",
                (t & 0x7F).min(99),
                if t & 0x80 != 0 { "space" } else { "tab" },
                if n.attribute("backspaceUnindent") == Some("yes") {
                    "unindent"
                } else {
                    "-"
                }
            )
        });
        out.push((l.name, indent.unwrap_or_default()));
    }
    Ok(out)
}

/// The translation in `nativeLang.xml`: its name, and the file it has here.
fn translation(xml: &str) -> Option<(&'static str, &'static str)> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let root = doc
        .descendants()
        .find(|n| n.has_tag_name("Native-Langue"))?;
    let file = root.attribute("filename")?;
    crate::native_lang::languages()
        .into_iter()
        .find(|(_, f)| f.eq_ignore_ascii_case(file))
}

/// The languages hidden from the Language menu (`langsExcluded`), by their
/// names there: a bit for each number of Notepad++'s `LangType`, eight to an
/// attribute.
fn hidden_languages(n: &roxmltree::Node) -> Vec<&'static str> {
    let off = |t: u32| {
        n.attribute(format!("gr{}", t / 8).as_str())
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|bits| bits & (1 << (t % 8)) != 0)
    };
    let ids: Vec<i32> = nex_core::lang::LANGUAGES
        .iter()
        .filter(|l| off(l.lang_type as u32))
        .filter_map(|l| crate::resources::command_id(l.menu_id?))
        .collect();
    crate::lang_prefs::menu_languages()
        .iter()
        .filter(|(_, id)| ids.contains(id))
        .map(|(name, _)| name.as_str())
        .collect()
}

/// `config.xml`. Returns what Global override forces.
fn config(
    doc: &roxmltree::Document,
    b: &mut Bundle,
    left: &mut Vec<String>,
) -> Vec<(&'static str, String)> {
    let mut forced = Vec::new();
    let all: Vec<roxmltree::Node> = doc
        .descendants()
        .filter(|n| n.has_tag_name("GUIConfig"))
        .collect();
    let find = |name: &str| all.iter().find(|n| n.attribute("name") == Some(name));
    for (name, attribute, to) in TABLE {
        let Some(node) = find(name) else { continue };
        let value = if attribute.is_empty() {
            node.text().map(str::trim)
        } else {
            node.attribute(*attribute)
        };
        if let Some((k, v)) = value.and_then(|v| to.put(v)) {
            b.config.insert(k, v);
        }
    }
    // the View menu's settings have Notepad++'s names
    for s in crate::config::VIEW {
        if s.gui_config == "NotepadEXView" || s.gui_config == "DockingManager" {
            continue;
        }
        if let Some(v) = find(s.gui_config).and_then(|n| n.attribute(s.attribute)) {
            b.config.insert(
                format!("GUIConfig/{}/{}", s.gui_config, s.attribute),
                v.into(),
            );
        }
    }
    let mut set = |k: &str, v: String| {
        b.config.insert(k.to_string(), v);
    };
    let flag = |n: &roxmltree::Node, a: &str| n.attribute(a) == Some("yes");
    if let Some(n) = find("ScintillaPrimaryView") {
        // 0 off, 1 margin, 2 text, 3 both
        if let Some(c) = n
            .attribute("isChangeHistoryEnabled")
            // (before 8.4.8)
            .map(|v| if v == "yes" { "1" } else { v })
            .and_then(|v| v.parse::<u32>().ok())
        {
            let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
            set(
                &format!("Preferences/{MARGINS}/Check/IDC_CHECK_CHANGHISTORYMARGIN"),
                yes(c & 1 != 0),
            );
            set(
                &format!("Preferences/{MARGINS}/Check/IDC_CHECK_CHANGHISTORYINDICATOR"),
                yes(c & 2 != 0),
            );
        }
        // its shape is in the table; from 2 on in a colour of its own
        if let Some(mode) = n.attribute("eolMode").and_then(|v| v.parse::<u32>().ok()) {
            set(
                &format!("Preferences/{EDITING2}/Check/IDC_CHECK_WITHCUSTOMCOLOR_CRLF"),
                if mode >= 2 { "yes" } else { "no" }.into(),
            );
        }
    }
    if let Some(n) = find("NewDocDefaultSettings") {
        let page = format!("Preferences/{NEW}");
        // a code page is over the encoding
        let sets = nex_core::CHARACTER_SETS;
        let at = n
            .attribute("codepage")
            .and_then(|c| c.parse::<u16>().ok())
            .and_then(|c| sets.iter().position(|s| s.1 == c));
        if let Some(at) = at {
            set(
                &format!("{page}/Text/radio:IDC_RADIO_ANSI"),
                "IDC_RADIO_OTHERCP".into(),
            );
            set(&format!("{page}/Select/IDC_COMBO_OTHERCP"), at.to_string());
        }
        let number = n.attribute("lang").and_then(|v| v.parse::<u32>().ok());
        b.new_language = match n.attribute("udl").filter(|u| !u.is_empty()) {
            Some(own) if number == Some(nex_core::LangType::USER as u32) => Some(own.to_string()),
            _ => nex_core::lang::LANGUAGES
                .iter()
                .find(|l| Some(l.lang_type as u32) == number && l.menu_id.is_some())
                .filter(|l| l.lang_type != nex_core::LangType::TEXT)
                .map(|l| l.short_name.to_string()),
        };
    }
    // 0 off, 1 plain, 2 underlined, 3 plain and 4 underlined with a box
    if let Some(style) = find("URL")
        .and_then(|n| n.text())
        .and_then(|t| t.trim().parse::<u32>().ok())
        .filter(|n| *n <= 4)
    {
        for (id, on) in [
            ("IDC_CHECK_CLICKABLELINK_ENABLE", style != 0),
            (
                "IDC_CHECK_CLICKABLELINK_NOUNDERLINE",
                matches!(style, 1 | 3),
            ),
            ("IDC_CHECK_CLICKABLELINK_FULLBOXMODE", style >= 3),
        ] {
            set(
                &format!("Preferences/{LINKS}/Check/{id}"),
                if on { "yes" } else { "no" }.into(),
            );
        }
    }
    if let Some(n) = find("Print") {
        for (what, at) in [("header", "H"), ("footer", "F")] {
            for (a, id, list) in [
                ("FontName", "NAME", crate::prefs::PRINT_FONTS),
                ("FontSize", "SIZE", crate::prefs::PRINT_FONT_SIZES),
            ] {
                let v = n.attribute(format!("{what}{a}").as_str()).unwrap_or("");
                match list.iter().position(|f| f.eq_ignore_ascii_case(v)) {
                    Some(i) => set(
                        &format!("Preferences/{PRINT}/Select/IDC_COMBO_{at}FONT{id}"),
                        i.to_string(),
                    ),
                    None if v == "0" => {}
                    None => left.push(format!("The font of the printed {what}: {v}")),
                }
            }
            // 1 bold, 2 italic
            let style = n
                .attribute(format!("{what}FontStyle").as_str())
                .and_then(|v| v.parse::<u32>().ok());
            for (bit, id) in [(1, "BOLD"), (2, "ITALIC")] {
                if let Some(style) = style {
                    set(
                        &format!("Preferences/{PRINT}/Check/IDC_CHECK_{at}{id}"),
                        if style & bit != 0 { "yes" } else { "no" }.into(),
                    );
                }
            }
        }
    }
    if let Some(n) = find("langsExcluded") {
        let off = hidden_languages(n);
        if !off.is_empty() {
            set("Preferences/Language/Text/#disabled_langs", off.join("\n"));
        }
    }
    if let Some(n) = find("TabSetting") {
        let size = n
            .attribute("size")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(4)
            .clamp(1, 99);
        set(
            "Preferences/Indentation/Text/#tab:default",
            format!(
                "{size} {} {}",
                if flag(n, "replaceBySpace") {
                    "space"
                } else {
                    "tab"
                },
                if flag(n, "backspaceUnindent") {
                    "unindent"
                } else {
                    "-"
                }
            ),
        );
    }
    if let Some(n) = find("auto-completion") {
        let action = n.attribute("autoCAction").unwrap_or("3");
        let on = if action == "0" { "no" } else { "yes" };
        set(
            &format!("Preferences/{AUTOC}/Check/IDD_AUTOC_ENABLECHECK"),
            on.into(),
        );
        let id = match action {
            "1" => "IDD_AUTOC_FUNCRADIO",
            "2" => "IDD_AUTOC_WORDRADIO",
            _ => "IDD_AUTOC_BOTHRADIO",
        };
        set(
            &format!("Preferences/{AUTOC}/Text/radio:IDD_AUTOC_FUNCRADIO"),
            id.into(),
        );
    }
    if let Some(n) = find("auto-insert") {
        for (i, pair) in n
            .children()
            .filter(|c| c.has_tag_name("UserDefinePair"))
            .take(3)
            .enumerate()
        {
            let i = i + 1;
            for (a, id) in [
                ("open", format!("IDC_MACHEDPAIROPEN_EDIT{i}")),
                ("close", format!("IDC_MACHEDPAIRCLOSE_EDIT{i}")),
            ] {
                let c = pair
                    .attribute(a)
                    .and_then(|v| v.parse().ok())
                    .and_then(char::from_u32);
                if let Some(c) = c {
                    set(&format!("Preferences/{AUTOC}/Text/{id}"), c.to_string());
                }
            }
        }
    }
    if let Some(v) = find("Auto-detection").and_then(|n| n.text()) {
        let v = v.trim();
        let choice = match v {
            "no" => "2",
            v if v.ends_with("Old") => "1",
            _ => "0",
        };
        set(
            &format!("Preferences/{MISC}/Select/IDC_COMBO_FILEUPDATECHOICE"),
            choice.into(),
        );
        for (id, on) in [
            ("IDC_CHECK_UPDATESILENTLY", v.starts_with("auto")),
            ("IDC_CHECK_UPDATEGOTOEOF", v.contains("pdate2End")),
        ] {
            let on = if on { "yes" } else { "no" };
            set(&format!("Preferences/{MISC}/Check/{id}"), on.into());
        }
    }
    if let Some(n) = find("Backup") {
        // milliseconds there, seconds here
        if let Some(ms) = n
            .attribute("snapshotBackupTiming")
            .and_then(|v| v.parse::<u32>().ok())
        {
            set(
                &format!("Preferences/{BACKUP}/Text/IDC_BACKUPDIR_RESTORESESSION_EDIT"),
                (ms / 1000).max(1).to_string(),
            );
        }
    }
    if let Some(c) = find("ToolBar")
        .and_then(|n| n.attribute("fluentCustomColor"))
        .and_then(colour)
    {
        set(
            &format!(
                "Preferences/{TOOLBAR}/Text/{}",
                crate::window_prefs::TOOLBAR_PICKER
            ),
            c,
        );
    }
    if let Some(n) = find("DialogFont") {
        let size = n.attribute("size").unwrap_or_default();
        let sizes = crate::window_prefs::FONT_SIZES;
        if let Some(i) = sizes.iter().position(|s| *s == size) {
            set(
                &format!("Preferences/{GENERAL}/Select/IDC_COMBO_DIALOG_FONT_SIZE"),
                i.to_string(),
            );
        }
        if let Some(f) = n.attribute("fontName").filter(|f| !f.is_empty()) {
            // MS Shell Dlg is Windows' own name for its dialog font
            if !f.starts_with("MS Shell Dlg") {
                set(
                    &format!(
                        "Preferences/{GENERAL}/Text/{}",
                        crate::window_prefs::FONT_CHOSEN
                    ),
                    f.to_string(),
                );
            }
        }
    }
    let history = doc.descendants().find(|n| n.has_tag_name("History"));
    if let Some(n) = history {
        let page = "Preferences/Recent Files History";
        if let Some(v) = n.attribute("nbMaxFile") {
            set(&format!("{page}/Text/IDC_EDIT_MAXNBFILEVAL"), v.into());
        }
        if let Some(v) = n.attribute("inSubMenu") {
            set(&format!("{page}/Check/IDC_CHECK_INSUBMENU"), v.into());
        }
        if let Some(v) = n
            .attribute("customLength")
            .and_then(|v| v.parse::<i32>().ok())
        {
            let id = match v {
                0 => "IDC_RADIO_ONLYFILENAME",
                v if v < 0 => "IDC_RADIO_FULLFILENAMEPATH",
                _ => "IDC_RADIO_CUSTOMIZELENTH",
            };
            set(
                &format!("{page}/Text/radio:IDC_RADIO_ONLYFILENAME"),
                id.into(),
            );
            if v > 0 {
                set(
                    &format!("{page}/Text/IDC_EDIT_CUSTOMIZELENGTHVAL"),
                    v.to_string(),
                );
            }
        }
    }
    // dark mode, and the theme of the mode
    let mut dark = false;
    let mut theme = None;
    if let Some(n) = find("DarkMode") {
        dark = flag(n, "enable");
        let page = "Preferences/Dark Mode/Text";
        let tone = match n.attribute("colorTone").unwrap_or("0") {
            "1" => "IDC_RADIO_DARKMODE_RED",
            "2" => "IDC_RADIO_DARKMODE_GREEN",
            "3" => "IDC_RADIO_DARKMODE_BLUE",
            "4" => "IDC_RADIO_DARKMODE_PURPLE",
            "5" => "IDC_RADIO_DARKMODE_CYAN",
            "6" => "IDC_RADIO_DARKMODE_OLIVE",
            "32" => "IDC_RADIO_DARKMODE_CUSTOMIZED",
            _ => "IDC_RADIO_DARKMODE_BLACK",
        };
        set(
            &format!("{page}/radio:IDC_RADIO_DARKMODE_BLACK"),
            tone.into(),
        );
        for (a, (_, label)) in DARK_COLOURS.iter().zip(crate::theme::CUSTOM_COLOURS) {
            if let Some(c) = n.attribute(*a).and_then(colour) {
                set(&format!("{page}/{}", crate::window_prefs::picker(label)), c);
            }
        }
        let mode = if flag(n, "enableWindowsMode") {
            "IDC_RADIO_DARKMODE_FOLLOWWINDOWS"
        } else if dark {
            "IDC_RADIO_DARKMODE_DARKMODE"
        } else {
            "IDC_RADIO_DARKMODE_LIGHTMODE"
        };
        set(
            &format!("{page}/radio:IDC_RADIO_DARKMODE_LIGHTMODE"),
            mode.into(),
        );
        // following Windows, each mode has its default theme here
        if !flag(n, "enableWindowsMode") {
            theme = n.attribute(if dark {
                "darkThemeName"
            } else {
                "lightThemeName"
            });
        }
    } else {
        set(
            "Preferences/Dark Mode/Text/radio:IDC_RADIO_DARKMODE_LIGHTMODE",
            "IDC_RADIO_DARKMODE_LIGHTMODE".into(),
        );
    }
    // before 8.4.1: the path of the picked theme
    let old = find("stylerTheme")
        .and_then(|n| n.attribute("path"))
        .map(|p| p.rsplit(['\\', '/']).next().unwrap_or(p));
    let theme = theme.or(old.filter(|t| *t != STYLERS));
    if let Some(t) = theme
        .and_then(|t| t.strip_suffix(".xml"))
        .filter(|t| !t.is_empty() && !(dark && *t == "DarkModeDefault"))
    {
        if is_plain_xml_name(&format!("{t}.xml")) {
            b.files
                .insert(crate::syntax::CHOICE_FILE.into(), t.to_string());
        }
    }
    if let Some(n) = find("globalOverride") {
        for (a, to) in [
            ("fg", "fgColorOverride"),
            ("bg", "bgColorOverride"),
            ("font", "fontNameOverride"),
            ("fontSize", "fontSizeOverride"),
            ("bold", "boldOverride"),
            ("italic", "italicOverride"),
            ("underline", "underlineOverride"),
        ] {
            if flag(n, a) {
                forced.push((to, "yes".to_string()));
            }
        }
    }
    if doc
        .descendants()
        .any(|n| n.has_tag_name("Project") && n.attributes().len() > 0)
    {
        left.push("The project panels".into());
    }
    forced
}

/// A theme with what `globalOverride` forces, which NotepadEX keeps in the
/// theme itself.
fn with_forced(xml: &str, forced: &[(&'static str, String)]) -> Result<String, String> {
    let mut m = Model::parse(xml)?;
    if m.globals.is_empty() {
        return Err("no styles".into());
    }
    if forced.is_empty() {
        return Ok(xml.to_string());
    }
    if let Some(s) = m.globals.iter_mut().find(|s| s.name() == "Global override") {
        for (a, v) in forced {
            s.set(a, v.clone());
        }
    }
    Ok(m.write())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_of_controls_that_exist() {
        for (name, attribute, to) in TABLE {
            let (page, ids): (&str, Vec<&str>) = match to {
                Check(p, id) | Not(p, id) | Text(p, id) | Item(p, id) | Char(p, id) => {
                    (p, vec![id])
                }
                Slider(p, id, _, _) | Pick(p, id, _) => (p, vec![id]),
                Radio(p, first, ids) => (
                    p,
                    std::iter::once(*first)
                        .chain(ids.iter().map(|(_, id)| *id))
                        .collect(),
                ),
            };
            let (_, dialog) = crate::dialogs::PREFERENCE_PAGES
                .iter()
                .find(|(t, _)| *t == page)
                .unwrap_or_else(|| panic!("{page}"));
            let d = crate::resources::dialog(dialog);
            for id in ids {
                assert!(d.control(id).is_some(), "{name} {attribute}: {id}");
            }
        }
    }

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus>
  <History nbMaxFile="15" inSubMenu="yes" customLength="-1" />
  <GUIConfigs>
    <GUIConfig name="ToolBar" visible="no" fluentColor="4" fluentCustomColor="255" fluentMono="yes">large</GUIConfig>
    <GUIConfig name="StatusBar">hide</GUIConfig>
    <GUIConfig name="TabSetting" replaceBySpace="yes" size="2" backspaceUnindent="yes" />
    <GUIConfig name="Auto-detection">autoUpdate2EndOld</GUIConfig>
    <GUIConfig name="MaintainIndent">2</GUIConfig>
    <GUIConfig name="Caret" width="3" blinkRate="2500" />
    <GUIConfig name="Backup" action="1" snapshotBackupTiming="9000" />
    <GUIConfig name="globalOverride" font="yes" bold="no" />
    <GUIConfig name="auto-completion" autoCAction="2" triggerFromNbChar="3" />
    <GUIConfig name="auto-insert" parentheses="yes"><UserDefinePair open="60" close="62" /></GUIConfig>
    <GUIConfig name="ScintillaPrimaryView" lineNumberMargin="hide" Wrap="yes" folderMarkStyle="arrow"
      isChangeHistoryEnabled="2" edgeMultiColumnPos="80 120 " zoom="3" whiteSpaceShow="show" />
    <GUIConfig name="DarkMode" enable="yes" colorTone="32" customColorMain="2105376" customColorError="176"
      darkThemeName="Obsidian.xml" lightThemeName="" />
  </GUIConfigs>
</NotepadPlus>"#;

    fn files() -> Files {
        [
            (CONFIG, SAMPLE),
            (STYLERS, nex_syntax::npp_style::DEFAULT_THEME),
            ("themes/Obsidian.xml", nex_syntax::npp_style::DARK_THEME),
            ("themes/broken.xml", "<x"),
            (
                SHORTCUTS,
                r#"<NotepadPlus><InternalCommands><Shortcut id="41006" Ctrl="yes" Alt="no" Shift="no" Key="83" /></InternalCommands></NotepadPlus>"#,
            ),
            (
                LANGUAGE,
                r#"<NotepadPlus><UserLang name="Mine" ext="mine"><Settings /><KeywordLists /><Styles /></UserLang></NotepadPlus>"#,
            ),
        ]
        .iter()
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect()
    }

    #[test]
    fn a_settings_folder() {
        let i = convert("Notepad++", &files()).unwrap();
        let b = &i.bundle;
        let get = |k: &str| b.config.get(k).unwrap_or_else(|| panic!("{k}")).as_str();
        for (key, value) in [
            ("Preferences/Toolbar/Check/IDC_CHECK_HIDE", "yes"),
            (
                "Preferences/Toolbar/Text/radio:IDC_RADIO_SMALLICON",
                "IDC_RADIO_BIGICON",
            ),
            (
                "Preferences/Toolbar/Text/radio:IDC_RADIO_RED",
                "IDC_RADIO_PURPLE",
            ),
            ("Preferences/Toolbar/Text/IDC_TOOLBAR_CUSTOMCOLOR", "FF0000"),
            ("Preferences/General/Check/IDC_CHECK_HIDESTATUSBAR", "yes"),
            (
                "Preferences/Indentation/Text/#tab:default",
                "2 space unindent",
            ),
            (
                "Preferences/Indentation/Text/radio:IDC_RADIO_AUTOINDENT_NONE",
                "IDC_RADIO_AUTOINDENT_BASIC",
            ),
            ("Preferences/MISC./Select/IDC_COMBO_FILEUPDATECHOICE", "1"),
            ("Preferences/MISC./Check/IDC_CHECK_UPDATESILENTLY", "yes"),
            ("Preferences/MISC./Check/IDC_CHECK_UPDATEGOTOEOF", "yes"),
            ("Preferences/Editing 1/Select/IDC_WIDTH_COMBO", "3"),
            (
                "Preferences/Editing 1/Slider/IDC_CARETBLINKRATE_SLIDER",
                "100",
            ),
            (
                "Preferences/Backup/Text/IDC_BACKUPDIR_RESTORESESSION_EDIT",
                "9",
            ),
            (
                "Preferences/Auto-Completion/Text/radio:IDD_AUTOC_FUNCRADIO",
                "IDD_AUTOC_WORDRADIO",
            ),
            (
                "Preferences/Auto-Completion/Slider/IDC_AUTOC_CHAR_SLIDER",
                "3",
            ),
            (
                "Preferences/Auto-Completion/Text/IDC_MACHEDPAIROPEN_EDIT1",
                "<",
            ),
            (
                "Preferences/Margins/Border/Edge/Check/IDC_CHECK_LINENUMBERMARGE",
                "no",
            ),
            (
                "Preferences/Margins/Border/Edge/Check/IDC_CHECK_CHANGHISTORYINDICATOR",
                "yes",
            ),
            ("GUIConfig/ScintillaPrimaryView/zoom", "3"),
            ("GUIConfig/ScintillaPrimaryView/whiteSpaceShow", "show"),
            (
                "Preferences/Dark Mode/Text/radio:IDC_RADIO_DARKMODE_LIGHTMODE",
                "IDC_RADIO_DARKMODE_DARKMODE",
            ),
            (
                "Preferences/Dark Mode/Text/IDD_CUSTOMIZED_COLOR5_STATIC#picker",
                "B00000",
            ),
            (
                "Preferences/Recent Files History/Text/IDC_EDIT_MAXNBFILEVAL",
                "15",
            ),
        ] {
            assert_eq!(get(key), value, "{key}");
        }
        for key in b.config.keys() {
            assert!(crate::config::is_known_key(key), "{key}");
        }
        assert_eq!(b.files[crate::syntax::CHOICE_FILE], "Obsidian");
        // Global override's font is forced in the theme itself
        let m = Model::parse(&b.files[STYLERS]).unwrap();
        let over = m.globals.iter().find(|s| s.name() == "Global override");
        assert_eq!(over.unwrap().get("fontNameOverride"), Some("yes"));
        assert_eq!(b.themes.keys().collect::<Vec<_>>(), ["Obsidian.xml"]);
        assert_eq!(b.languages.len(), 1);
        assert_eq!(i.left, ["themes/broken.xml: not a theme"]);
        assert!(convert("x", &Files::new()).is_err());
    }
}
