//! The settings of Preferences and the View menu, as sections of
//! `settings.json`.
//!
//! `config.xml` holds them by the ids of Notepad++'s controls
//! ([`crate::config`]); [`PREFS`] gives each a name people can read and says
//! how it is held. A control or a row of [`crate::config::VIEW`] that is not
//! in the tables gets a name made of its id ([`all`]), so a new setting is
//! in `settings.json` without being listed here; a row in the table gives it
//! a better one. [`NOT_HERE`] has the few that are left out, and why.

use std::sync::OnceLock;

use serde_json::Value;

use crate::config::{self, Values};
use crate::dialogs::PREFERENCE_PAGES;

/// How `config.xml` holds a value, and so what `settings.json` takes.
#[derive(Clone, Copy)]
pub enum As {
    /// `yes` or `no`.
    Bool,
    Text,
    Number(i64, i64),
    /// A trackbar kept as 0 to 100, of a number in this range.
    Percent(i64, i64),
    /// A trackbar kept as the number itself.
    Slider(i64, i64),
    /// `RRGGBB`; here `"#RRGGBB"`.
    Colour,
    /// Names joined by this character.
    List(char),
    /// One of some words, each kept as the radio button of that name. The
    /// first is the first of the group.
    Radio(&'static [(&'static str, &'static str)]),
    /// One of some words, kept as its index.
    Choice(&'static [&'static str]),
    /// One of some words, each a place of a trackbar.
    Steps(&'static [&'static str]),
    /// One of the names a list shows, kept as its index. A name that is not
    /// there may come later (a user-defined language).
    Name(fn() -> Vec<String>),
    /// JSON.
    Object,
}

/// A setting.
#[derive(Clone)]
pub struct Pref {
    pub section: &'static str,
    pub name: &'static str,
    /// In `config.xml` ([`Values`]).
    pub key: String,
    pub held: As,
    pub what: String,
    /// The Preferences page it is on, else the View menu.
    pub page: Option<&'static str>,
}

/// Name, control and how it is held.
type Row = (&'static str, &'static str, As);

use As::{Bool, Choice, Colour, List, Name, Number, Percent, Radio, Slider, Steps, Text};

const SYSTEM_TRAY: &[&str] = &["none", "minimize", "close", "minimize_and_close"];

/// As [`crate::backdrop::CORNERS`].
const CORNERS: &[&str] = &[
    "bottom_right",
    "bottom_left",
    "top_right",
    "top_left",
    "center",
];

/// The controls of the Preferences pages.
const PREFS: &[(&str, &str, &[Row])] = &[
    (
        "general",
        "General",
        &[
            ("hide_menu_bar", "IDC_CHECK_HIDEMENUBAR", Bool),
            (
                "auto_hide_menu_bar",
                crate::window_prefs::AUTO_HIDE_MENU,
                Bool,
            ),
            (
                "alt_focuses_menu_bar",
                crate::window_prefs::ALT_FOCUSES_MENU,
                Bool,
            ),
            ("refocus_editor", crate::window_prefs::REFOCUS, Bool),
            (
                "hide_menu_bar_buttons",
                "IDC_CHECK_HIDERIGHTSHORTCUTSOFMENUBAR",
                Bool,
            ),
            ("hide_status_bar", "IDC_CHECK_HIDESTATUSBAR", Bool),
            (
                "dialog_font_size",
                "IDC_COMBO_DIALOG_FONT_SIZE",
                Choice(&crate::window_prefs::FONT_SIZES),
            ),
            ("dialog_font", crate::window_prefs::FONT_CHOSEN, Text),
        ],
    ),
    (
        "toolbar",
        "Toolbar",
        &[
            ("hide", "IDC_CHECK_HIDE", Bool),
            ("wrap", crate::window_prefs::WRAP_TOOLBAR, Bool),
            (
                "icons",
                "IDC_RADIO_SMALLICON",
                Radio(&[
                    ("fluent_small", "IDC_RADIO_SMALLICON"),
                    ("fluent_large", "IDC_RADIO_BIGICON"),
                    ("filled_fluent_small", "IDC_RADIO_SMALLICON2"),
                    ("filled_fluent_large", "IDC_RADIO_BIGICON2"),
                    ("standard_small", "IDC_RADIO_STANDARD"),
                ]),
            ),
            (
                "colorization",
                "IDC_RADIO_COMPLETE",
                Radio(&[
                    ("complete", "IDC_RADIO_COMPLETE"),
                    ("partial", "IDC_RADIO_PARTIAL"),
                ]),
            ),
            (
                "color",
                "IDC_RADIO_RED",
                Radio(&[
                    ("red", "IDC_RADIO_RED"),
                    ("green", "IDC_RADIO_GREEN"),
                    ("blue", "IDC_RADIO_BLUE"),
                    ("purple", "IDC_RADIO_PURPLE"),
                    ("cyan", "IDC_RADIO_CYAN"),
                    ("olive", "IDC_RADIO_OLIVE"),
                    ("yellow", "IDC_RADIO_YELLOW"),
                    ("default", "IDC_RADIO_DEFAULTCOLOR"),
                    ("system_accent", "IDC_RADIO_ACCENTCOLOR"),
                    ("custom", "IDC_RADIO_CUSTOMCOLOR"),
                ]),
            ),
            ("custom_color", crate::window_prefs::TOOLBAR_PICKER, Colour),
        ],
    ),
    (
        "tab_bar",
        "Tab Bar",
        &[
            ("hide", "IDC_CHECK_TAB_HIDE", Bool),
            ("vertical", "IDC_CHECK_TAB_VERTICAL", Bool),
            ("multi_line", "IDC_CHECK_TAB_MULTILINE", Bool),
            ("lock", "IDC_CHECK_LOCK", Bool),
            ("double_click_closes", "IDC_CHECK_DBCLICK2CLOSE", Bool),
            ("exit_on_last_tab", "IDC_CHECK_TAB_LAST_EXIT", Bool),
            (
                "max_label_length",
                "IDC_EDIT_TABCOMPACTLABELLEN",
                Number(0, 257),
            ),
            ("reduce", "IDC_CHECK_REDUCE", Bool),
            ("alternate_icons", "IDC_CHECK_TAB_ALTICONS", Bool),
            ("inactive_tab_color", "IDC_CHECK_DRAWINACTIVE", Bool),
            ("active_tab_bar", "IDC_CHECK_ORANGE", Bool),
            ("close_button", "IDC_CHECK_ENABLETABCLOSE", Bool),
            ("pin_button", "IDC_CHECK_ENABLETABPIN", Bool),
            ("only_pinned_button", "IDC_CHECK_SHOWONLYPINNEDBUTTON", Bool),
            (
                "buttons_on_inactive_tabs",
                "IDC_CHECK_INACTTABDRAWBUTTON",
                Bool,
            ),
        ],
    ),
    (
        "title_bar",
        crate::window_prefs::TITLE_BAR,
        &[
            ("system", crate::window_prefs::NATIVE_TITLEBAR, Bool),
            (
                "disable_command_palette",
                crate::window_prefs::DISABLE_PALETTE,
                Bool,
            ),
            (
                "command_palette_icon",
                crate::window_prefs::PALETTE_ICON,
                Bool,
            ),
        ],
    ),
    (
        "editing",
        "Editing 1",
        &[
            (
                "current_line",
                "IDC_RADIO_CLM_NONE",
                Radio(&[
                    ("none", "IDC_RADIO_CLM_NONE"),
                    ("highlight", "IDC_RADIO_CLM_HILITE"),
                    ("frame", "IDC_RADIO_CLM_FRAME"),
                ]),
            ),
            (
                "current_line_frame_width",
                "IDC_CARETLINEFRAME_WIDTH_SLIDER",
                Percent(1, 6),
            ),
            (
                "caret_width",
                "IDC_WIDTH_COMBO",
                Choice(&["0", "1", "2", "3", "block", "block_after"]),
            ),
            (
                "caret_blink_rate",
                "IDC_CARETBLINKRATE_SLIDER",
                Percent(50, 2500),
            ),
            (
                "wrap_indent",
                "IDC_RADIO_LWDEF",
                Radio(&[
                    ("default", "IDC_RADIO_LWDEF"),
                    ("aligned", "IDC_RADIO_LWALIGN"),
                    ("indent", "IDC_RADIO_LWINDENT"),
                ]),
            ),
            (
                "smooth_font",
                crate::editing_prefs::SMOOTH_FONT,
                Choice(crate::editing_prefs::SMOOTH_FONT_NAMES),
            ),
            (
                "partial_opacity_text",
                crate::faded_text::LIST,
                Choice(crate::faded_text::NAMES),
            ),
            ("virtual_space", "IDC_CHECK_VIRTUALSPACE", Bool),
            ("fold_commands_toggle", "IDC_CHECK_FOLDINGTOGGLE", Bool),
            (
                "right_click_keeps_selection",
                "IDC_CHECK_RIGHTCLICKKEEPSSELECTION",
                Bool,
            ),
            (
                "cut_copy_line_without_selection",
                "IDC_CHECK_LINECUTCOPYWITHOUTSELECTION",
                Bool,
            ),
            (
                "selected_text_color",
                "IDC_CHECK_SELECTEDTEXTSINGLECOLOR",
                Bool,
            ),
            (
                "scroll_beyond_last_line",
                "IDC_CHECK_SCROLLBEYONDLASTLINE",
                Bool,
            ),
            (
                "disable_advanced_scrolling",
                "IDC_CHECK_DISABLEADVANCEDSCROLL",
                Bool,
            ),
            (
                "disable_drag_and_drop",
                "IDC_CHECK_DISABLESELECTEDTEXTDRAGDROP",
                Bool,
            ),
            ("word_wrap_by_default", "IDC_CHECK_WORDWRAPBYDEFAULT", Bool),
            (
                "sticky_scroll_by_default",
                "IDC_CHECK_STICKYSCROLLBYDEFAULT",
                Bool,
            ),
        ],
    ),
    (
        "editing",
        "Editing 2",
        &[
            ("multi_editing", "IDC_CHECK_MULTISELECTION", Bool),
            (
                "column_selection_to_multi_editing",
                "IDC_CHECK_COLUMN2MULTIEDITING",
                Bool,
            ),
            (
                "eol_appearance",
                "IDC_RADIO_ROUNDCORNER_CRLF",
                Radio(&[
                    ("default", "IDC_RADIO_ROUNDCORNER_CRLF"),
                    ("plain_text", "IDC_RADIO_PLAINTEXT_CRLF"),
                ]),
            ),
            ("eol_custom_color", "IDC_CHECK_WITHCUSTOMCOLOR_CRLF", Bool),
            (
                "non_printing_appearance",
                "IDC_RADIO_NPC_ABBREVIATION",
                Radio(&[
                    ("abbreviation", "IDC_RADIO_NPC_ABBREVIATION"),
                    ("codepoint", "IDC_RADIO_NPC_CODEPOINT"),
                ]),
            ),
            ("non_printing_custom_color", "IDC_CHECK_NPC_COLOR", Bool),
            (
                "non_printing_for_control_characters",
                "IDC_CHECK_NPC_INCLUDECCUNIEOL",
                Bool,
            ),
            (
                "prevent_control_characters",
                "IDC_CHECK_NPC_NOINPUTC0",
                Bool,
            ),
        ],
    ),
    (
        "dark_mode",
        crate::window_prefs::DARK_MODE,
        &[
            (
                "mode",
                "IDC_RADIO_DARKMODE_LIGHTMODE",
                Radio(&[
                    ("light", "IDC_RADIO_DARKMODE_LIGHTMODE"),
                    ("dark", "IDC_RADIO_DARKMODE_DARKMODE"),
                    ("system", "IDC_RADIO_DARKMODE_FOLLOWWINDOWS"),
                ]),
            ),
            (
                "high_contrast",
                crate::contrast::RADIOS,
                Radio(&[
                    ("system", crate::contrast::RADIOS),
                    ("on", crate::contrast::ON),
                    ("off", crate::contrast::OFF),
                ]),
            ),
            (
                "tone",
                "IDC_RADIO_DARKMODE_BLACK",
                Radio(&[
                    ("black", "IDC_RADIO_DARKMODE_BLACK"),
                    ("red", "IDC_RADIO_DARKMODE_RED"),
                    ("green", "IDC_RADIO_DARKMODE_GREEN"),
                    ("blue", "IDC_RADIO_DARKMODE_BLUE"),
                    ("purple", "IDC_RADIO_DARKMODE_PURPLE"),
                    ("cyan", "IDC_RADIO_DARKMODE_CYAN"),
                    ("olive", "IDC_RADIO_DARKMODE_OLIVE"),
                    ("custom", "IDC_RADIO_DARKMODE_CUSTOMIZED"),
                ]),
            ),
            ("background", "IDD_CUSTOMIZED_COLOR1_STATIC#picker", Colour),
            (
                "hot_background",
                "IDD_CUSTOMIZED_COLOR2_STATIC#picker",
                Colour,
            ),
            (
                "softer_background",
                "IDD_CUSTOMIZED_COLOR3_STATIC#picker",
                Colour,
            ),
            (
                "pure_background",
                "IDD_CUSTOMIZED_COLOR4_STATIC#picker",
                Colour,
            ),
            (
                "error_background",
                "IDD_CUSTOMIZED_COLOR5_STATIC#picker",
                Colour,
            ),
            ("text", "IDD_CUSTOMIZED_COLOR6_STATIC#picker", Colour),
            ("darker_text", "IDD_CUSTOMIZED_COLOR7_STATIC#picker", Colour),
            (
                "disabled_text",
                "IDD_CUSTOMIZED_COLOR8_STATIC#picker",
                Colour,
            ),
            ("edge", "IDD_CUSTOMIZED_COLOR9_STATIC#picker", Colour),
            ("link", "IDD_CUSTOMIZED_COLOR10_STATIC#picker", Colour),
            ("hot_edge", "IDD_CUSTOMIZED_COLOR11_STATIC#picker", Colour),
            (
                "disabled_edge",
                "IDD_CUSTOMIZED_COLOR12_STATIC#picker",
                Colour,
            ),
        ],
    ),
    (
        "margins",
        "Margins/Border/Edge",
        &[
            (
                "fold_style",
                "IDC_RADIO_SIMPLE",
                Radio(&[
                    ("simple", "IDC_RADIO_SIMPLE"),
                    ("arrow", "IDC_RADIO_ARROW"),
                    ("circle", "IDC_RADIO_CIRCLE"),
                    ("box", "IDC_RADIO_BOX"),
                    ("none", "IDC_RADIO_FOLDMARGENONE"),
                ]),
            ),
            ("border_width", "IDC_BORDERWIDTH_SLIDER", Percent(0, 30)),
            ("no_edge", "IDC_CHECK_NOEDGE", Bool),
            ("vertical_edges", "IDC_COLUMNPOS_EDIT", Text),
            ("vertical_edge_background", "IDC_CHECK_EDGEBGMODE", Bool),
            (
                "change_history_margin",
                "IDC_CHECK_CHANGHISTORYMARGIN",
                Bool,
            ),
            (
                "change_history_in_text",
                "IDC_CHECK_CHANGHISTORYINDICATOR",
                Bool,
            ),
            ("line_numbers", "IDC_CHECK_LINENUMBERMARGE", Bool),
            (
                "line_number_width",
                "IDC_RADIO_DYNAMIC",
                Radio(&[
                    ("dynamic", "IDC_RADIO_DYNAMIC"),
                    ("constant", "IDC_RADIO_CONSTANT"),
                ]),
            ),
            ("bookmarks", "IDC_CHECK_BOOKMARKMARGE", Bool),
            ("padding_left", "IDC_PADDINGLEFT_SLIDER", Percent(0, 30)),
            ("padding_right", "IDC_PADDINGRIGHT_SLIDER", Percent(0, 30)),
            (
                "distraction_free",
                "IDC_DISTRACTIONFREE_SLIDER",
                Percent(3, 9),
            ),
        ],
    ),
    (
        "new_document",
        "New Document",
        &[
            (
                "line_ending",
                "IDC_RADIO_F_WIN",
                Radio(&[
                    ("windows", "IDC_RADIO_F_WIN"),
                    ("unix", "IDC_RADIO_F_UNIX"),
                    ("macintosh", "IDC_RADIO_F_MAC"),
                ]),
            ),
            (
                "encoding",
                "IDC_RADIO_ANSI",
                Radio(&[
                    ("ansi", "IDC_RADIO_ANSI"),
                    ("utf-8", "IDC_RADIO_UTF8_NO_BOM"),
                    ("utf-8-bom", "IDC_RADIO_UTF8"),
                    ("utf-16-be-bom", "IDC_RADIO_UTF16BIG"),
                    ("utf-16-le-bom", "IDC_RADIO_UTF16SMALL"),
                    ("code_page", "IDC_RADIO_OTHERCP"),
                ]),
            ),
            (
                "code_page",
                "IDC_COMBO_OTHERCP",
                Name(|| {
                    let sets = nex_core::CHARACTER_SETS.iter();
                    sets.map(|(_, _, n)| n.to_string()).collect()
                }),
            ),
            ("open_ansi_as_utf8", "IDC_CHECK_OPENANSIASUTF8", Bool),
            (
                "language",
                "IDC_COMBO_DEFAULTLANG",
                Name(crate::file_prefs::default_languages),
            ),
            ("open_at_startup", "IDC_CHECK_ADDNEWDOCONSTARTUP", Bool),
            (
                "first_line_as_tab_name",
                "IDC_CHECK_USECONTENTASTABNAME",
                Bool,
            ),
        ],
    ),
    (
        "default_directory",
        "Default Directory",
        &[
            (
                "open_save",
                "IDC_OPENSAVEDIR_FOLLOWCURRENT_RADIO",
                Radio(&[
                    ("follow_document", "IDC_OPENSAVEDIR_FOLLOWCURRENT_RADIO"),
                    ("last_used", "IDC_OPENSAVEDIR_REMEMBERLAST_RADIO"),
                    ("always", "IDC_OPENSAVEDIR_ALWAYSON_RADIO"),
                ]),
            ),
            ("path", "IDC_OPENSAVEDIR_ALWAYSON_EDIT", Text),
            (
                "folder_drop_opens_files",
                "IDC_OPENSAVEDIR_CHECK_DROPFOLDEROPENFILES",
                Bool,
            ),
        ],
    ),
    (
        "recent_files",
        "Recent Files History",
        &[
            ("dont_check_at_launch", "IDC_CHECK_DONTCHECKHISTORY", Bool),
            (
                "max_entries",
                "IDC_EDIT_MAXNBFILEVAL",
                Number(0, crate::file_prefs::MAX_RECENT as i64),
            ),
            ("in_submenu", "IDC_CHECK_INSUBMENU", Bool),
            (
                "display",
                "IDC_RADIO_ONLYFILENAME",
                Radio(&[
                    ("file_name", "IDC_RADIO_ONLYFILENAME"),
                    ("full_path", "IDC_RADIO_FULLFILENAMEPATH"),
                    ("max_length", "IDC_RADIO_CUSTOMIZELENTH"),
                ]),
            ),
            ("max_length", "IDC_EDIT_CUSTOMIZELENGTHVAL", Number(1, 259)),
        ],
    ),
    (
        "language_menu",
        "Language",
        &[
            ("compact", "IDC_CHECK_LANGMENUCOMPACT", Bool),
            ("disabled_languages", "#disabled_langs", List('\n')),
            (
                "sql_backslash_escapes",
                "IDC_CHECK_BACKSLASHISESCAPECHARACTERFORSQL",
                Bool,
            ),
        ],
    ),
    (
        "indentation",
        "Indentation",
        &[(
            "auto_indent",
            "IDC_RADIO_AUTOINDENT_NONE",
            Radio(&[
                ("none", "IDC_RADIO_AUTOINDENT_NONE"),
                ("basic", "IDC_RADIO_AUTOINDENT_BASIC"),
                ("advanced", "IDC_RADIO_AUTOINDENT_ADVANCED"),
            ]),
        )],
    ),
    (
        "highlighting",
        "Highlighting",
        &[
            (
                "style_all_match_case",
                "IDC_CHECK_MARKALLCASESENSITIVE",
                Bool,
            ),
            (
                "style_all_whole_word",
                "IDC_CHECK_MARKALLWHOLEWORDONLY",
                Bool,
            ),
            ("matching_tags", "IDC_CHECK_ENABLTAGSMATCHHILITE", Bool),
            ("tag_attributes", "IDC_CHECK_ENABLTAGATTRHILITE", Bool),
            (
                "comment_php_asp_zones",
                "IDC_CHECK_HIGHLITENONEHTMLZONE",
                Bool,
            ),
            ("smart_highlighting", "IDC_CHECK_ENABLSMARTHILITE", Bool),
            (
                "smart_highlighting_other_view",
                "IDC_CHECK_SMARTHILITEANOTHERRVIEW",
                Bool,
            ),
            (
                "smart_highlighting_match_case",
                "IDC_CHECK_SMARTHILITECASESENSITIVE",
                Bool,
            ),
            (
                "smart_highlighting_whole_word",
                "IDC_CHECK_SMARTHILITEWHOLEWORDONLY",
                Bool,
            ),
            (
                "smart_highlighting_find_settings",
                "IDC_CHECK_SMARTHILITEUSEFINDSETTINGS",
                Bool,
            ),
            ("rainbow_brackets", "IDC_CHECK_RAINBOWBRACKETS", Bool),
            ("syntax_errors", "IDC_CHECK_SYNTAXERRORS", Bool),
            ("deceptive_characters", "IDC_CHECK_DECEPTIVECHARS", Bool),
        ],
    ),
    (
        "print",
        "Print",
        &[
            ("line_numbers", "IDC_CHECK_PRINTLINENUM", Bool),
            ("form_feed_breaks_page", "IDC_CHECK_PRINTFORMFEED", Bool),
            (
                "colors",
                "IDC_RADIO_WYSIWYG",
                Radio(&[
                    ("wysiwyg", "IDC_RADIO_WYSIWYG"),
                    ("invert", "IDC_RADIO_INVERT"),
                    ("black_on_white", "IDC_RADIO_BW"),
                    ("no_background", "IDC_RADIO_NOBG"),
                ]),
            ),
            ("margin_top", "IDC_EDIT_MT", Number(0, 1000)),
            ("margin_left", "IDC_EDIT_ML", Number(0, 1000)),
            ("margin_right", "IDC_EDIT_MR", Number(0, 1000)),
            ("margin_bottom", "IDC_EDIT_MB", Number(0, 1000)),
            ("header_left", "IDC_EDIT_HLEFT", Text),
            ("header_middle", "IDC_EDIT_HMIDDLE", Text),
            ("header_right", "IDC_EDIT_HRIGHT", Text),
            (
                "header_font",
                "IDC_COMBO_HFONTNAME",
                Choice(crate::prefs::PRINT_FONTS),
            ),
            (
                "header_font_size",
                "IDC_COMBO_HFONTSIZE",
                Choice(crate::prefs::PRINT_FONT_SIZES),
            ),
            ("header_bold", "IDC_CHECK_HBOLD", Bool),
            ("header_italic", "IDC_CHECK_HITALIC", Bool),
            ("footer_left", "IDC_EDIT_FLEFT", Text),
            ("footer_middle", "IDC_EDIT_FMIDDLE", Text),
            ("footer_right", "IDC_EDIT_FRIGHT", Text),
            (
                "footer_font",
                "IDC_COMBO_FFONTNAME",
                Choice(crate::prefs::PRINT_FONTS),
            ),
            (
                "footer_font_size",
                "IDC_COMBO_FFONTSIZE",
                Choice(crate::prefs::PRINT_FONT_SIZES),
            ),
            ("footer_bold", "IDC_CHECK_FBOLD", Bool),
            ("footer_italic", "IDC_CHECK_FITALIC", Bool),
        ],
    ),
    (
        "searching",
        "Searching",
        &[
            (
                "in_selection_min_size",
                "IDC_INSELECTION_THRESHOLD_EDIT",
                Number(0, 1024),
            ),
            (
                "fill_directory_from_document",
                "IDC_CHECK_FILL_DIR_FIELD_FROM_ACTIVE_DOC",
                Bool,
            ),
            (
                "fill_find_with_selection",
                "IDC_CHECK_FILL_FIND_FIELD_WITH_SELECTED",
                Bool,
            ),
            (
                "fill_find_max_characters",
                "IDC_FILLFINDWHAT_THRESHOLD_EDIT",
                Number(1, 2047),
            ),
            (
                "fill_find_with_word_under_caret",
                "IDC_CHECK_FILL_FIND_FIELD_SELECT_CARET",
                Bool,
            ),
            (
                "monospaced_find_dialog",
                "IDC_CHECK_MONOSPACEDFONT_FINDDLG",
                Bool,
            ),
            (
                "find_dialog_stays_open",
                "IDC_CHECK_FINDDLG_ALWAYS_VISIBLE",
                Bool,
            ),
            ("highlight_all_matches", "IDC_CHECK_HIGHLIGHTMATCHES", Bool),
            ("inline_find", "IDC_CHECK_INLINEFIND", Bool),
            ("one_entry_per_line", "IDC_CHECK_SHOWONCEPERFOUNDLINE", Bool),
            (
                "prefer_files_on_disk",
                "IDC_CHECK_FIF_IGNOREOPENEDFILES",
                Bool,
            ),
        ],
    ),
    (
        "backup",
        "Backup",
        &[
            ("remember_session", "IDC_CHECK_REMEMBERSESSION", Bool),
            ("snapshot", "IDC_BACKUPDIR_RESTORESESSION_CHECK", Bool),
            (
                "snapshot_seconds",
                "IDC_BACKUPDIR_RESTORESESSION_EDIT",
                Number(1, 86_400),
            ),
            (
                "keep_missing_files",
                "IDC_CHECK_KEEPABSENTFILESINSESSION",
                Bool,
            ),
            ("keep_closed_unsaved", "IDC_CHECK_KEEPCLOSED", Bool),
            ("keep_undo_history", "IDC_CHECK_KEEPUNDO", Bool),
            (
                "on_save",
                "IDC_RADIO_BKNONE",
                Radio(&[
                    ("none", "IDC_RADIO_BKNONE"),
                    ("simple", "IDC_RADIO_BKSIMPLE"),
                    ("verbose", "IDC_RADIO_BKVERBOSE"),
                ]),
            ),
            ("use_directory", "IDC_BACKUPDIR_CHECK", Bool),
            ("directory", "IDC_BACKUPDIR_EDIT", Text),
        ],
    ),
    (
        "auto_completion",
        "Auto-Completion",
        &[
            ("enabled", "IDD_AUTOC_ENABLECHECK", Bool),
            (
                "source",
                "IDD_AUTOC_FUNCRADIO",
                Radio(&[
                    ("functions", "IDD_AUTOC_FUNCRADIO"),
                    ("words", "IDD_AUTOC_WORDRADIO"),
                    ("functions_and_words", "IDD_AUTOC_BOTHRADIO"),
                ]),
            ),
            ("brief_list", "IDD_AUTOC_BRIEF_CHECK", Bool),
            ("parameter_hints", "IDD_FUNC_CHECK", Bool),
            ("from_character", "IDC_AUTOC_CHAR_SLIDER", Slider(1, 9)),
            ("insert_with_tab", "IDD_AUTOC_USETAB", Bool),
            ("insert_with_enter", "IDD_AUTOC_USEENTER", Bool),
            ("ignore_numbers", "IDD_AUTOC_IGNORENUMBERS", Bool),
            ("close_parentheses", "IDD_AUTOCPARENTHESES_CHECK", Bool),
            ("close_brackets", "IDD_AUTOCBRACKET_CHECK", Bool),
            ("close_curly_brackets", "IDD_AUTOCCURLYBRACKET_CHECK", Bool),
            ("close_double_quotes", "IDD_AUTOC_DOUBLEQUOTESCHECK", Bool),
            ("close_quotes", "IDD_AUTOC_QUOTESCHECK", Bool),
            ("close_tags", "IDD_AUTOCTAG_CHECK", Bool),
            ("pair_1_open", "IDC_MACHEDPAIROPEN_EDIT1", Text),
            ("pair_1_close", "IDC_MACHEDPAIRCLOSE_EDIT1", Text),
            ("pair_2_open", "IDC_MACHEDPAIROPEN_EDIT2", Text),
            ("pair_2_close", "IDC_MACHEDPAIRCLOSE_EDIT2", Text),
            ("pair_3_open", "IDC_MACHEDPAIROPEN_EDIT3", Text),
            ("pair_3_close", "IDC_MACHEDPAIRCLOSE_EDIT3", Text),
            ("language_pairs", "IDC_CHECK_AUTOC_LANGPAIRS", Bool),
        ],
    ),
    (
        "instances",
        "Multi-Instance & Date",
        &[
            (
                "mode",
                "IDC_MONOINST_RADIO",
                Radio(&[
                    ("single", "IDC_MONOINST_RADIO"),
                    ("multiple", "IDC_MULTIINST_RADIO"),
                    ("per_session", "IDC_SESSIONININST_RADIO"),
                ]),
            ),
            (
                "restore_clipboard_history",
                "IDC_CHECK_CLIPBOARDHISTORY",
                Bool,
            ),
            ("restore_document_list", "IDC_CHECK_DOCLIST", Bool),
            ("restore_character_panel", "IDC_CHECK_CHARPANEL", Bool),
            ("restore_folder_as_workspace", "IDC_CHECK_FILEBROWSER", Bool),
            ("restore_project_panels", "IDC_CHECK_PROJECTPANEL", Bool),
            ("restore_document_map", "IDC_CHECK_DOCMAP", Bool),
            ("restore_function_list", "IDC_CHECK_FUNCLIST", Bool),
            ("restore_plugin_panels", "IDC_CHECK_PLUGINPANEL", Bool),
        ],
    ),
    (
        "date_time",
        "Multi-Instance & Date",
        &[
            (
                "reverse_order",
                "IDD_DATETIMEFORMAT_REVERSEORDER_CHECK",
                Bool,
            ),
            ("custom_format", "IDC_DATETIMEFORMAT_EDIT", Text),
        ],
    ),
    (
        "delimiter",
        "Delimiter",
        &[
            (
                "word_characters",
                "IDC_RADIO_WORDCHAR_DEFAULT",
                Radio(&[
                    ("default", "IDC_RADIO_WORDCHAR_DEFAULT"),
                    ("add", "IDC_RADIO_WORDCHAR_CUSTOM"),
                ]),
            ),
            ("added_word_characters", "IDC_WORDCHAR_CUSTOM_EDIT", Text),
            ("open", "IDC_EDIT_OPENDELIMITER", Text),
            ("close", "IDC_EDIT_CLOSEDELIMITER", Text),
            ("several_lines", "IDD_SEVERALLINEMODEON_CHECK", Bool),
        ],
    ),
    (
        "performance",
        "Performance",
        &[
            ("restrict_large_files", "IDC_CHECK_PERFORMANCE_ENABLE", Bool),
            (
                "large_file_mb",
                "IDC_EDIT_PERFORMANCE_FILESIZE",
                Number(1, 2046),
            ),
            (
                "no_word_wrap",
                "IDC_CHECK_PERFORMANCE_DEACTIVATEWORDWRAP",
                Bool,
            ),
            (
                "allow_auto_completion",
                "IDC_CHECK_PERFORMANCE_ALLOWAUTOCOMPLETION",
                Bool,
            ),
            (
                "allow_smart_highlighting",
                "IDC_CHECK_PERFORMANCE_ALLOWSMARTHILITE",
                Bool,
            ),
            (
                "allow_brace_match",
                "IDC_CHECK_PERFORMANCE_ALLOWBRACEMATCH",
                Bool,
            ),
            (
                "allow_links",
                "IDC_CHECK_PERFORMANCE_ALLOWCLICKABLELINK",
                Bool,
            ),
            (
                "suppress_2gb_warning",
                "IDC_CHECK_PERFORMANCE_SUPPRESS2GBWARNING",
                Bool,
            ),
            (
                "undo_memory_mb",
                "IDC_EDIT_PERFORMANCE_UNDO",
                Number(0, 4096),
            ),
        ],
    ),
    (
        "links",
        "Cloud & Link",
        &[
            ("clickable", "IDC_CHECK_CLICKABLELINK_ENABLE", Bool),
            ("no_underline", "IDC_CHECK_CLICKABLELINK_NOUNDERLINE", Bool),
            ("full_box", "IDC_CHECK_CLICKABLELINK_FULLBOXMODE", Bool),
            ("schemes", "IDC_URISCHEMES_EDIT", List(' ')),
            ("show_web_pictures", "IDC_CHECK_WEBPICTURES", Bool),
        ],
    ),
    (
        "search_engine",
        "Search Engine",
        &[
            (
                "engine",
                "IDC_SEARCHENGINE_DUCKDUCKGO_RADIO",
                Radio(&[
                    ("duckduckgo", "IDC_SEARCHENGINE_DUCKDUCKGO_RADIO"),
                    ("google", "IDC_SEARCHENGINE_GOOGLE_RADIO"),
                    ("yahoo", "IDC_SEARCHENGINE_YAHOO_RADIO"),
                    ("stack_overflow", "IDC_SEARCHENGINE_STACKOVERFLOW_RADIO"),
                    ("custom", "IDC_SEARCHENGINE_CUSTOM_RADIO"),
                ]),
            ),
            ("custom_url", "IDC_SEARCHENGINE_EDIT", Text),
        ],
    ),
    (
        "mcp_server",
        crate::mcp::PAGE,
        &[
            ("enabled", "IDC_CHECK_MCP_ENABLE", Bool),
            ("port", "IDC_MCP_PORT_EDIT", Number(1024, 65535)),
            ("allow_changes", "IDC_CHECK_MCP_ALLOWEDIT", Bool),
        ],
    ),
    (
        "integrations",
        crate::integrations::PAGE,
        &[
            ("public_gists", "IDC_CHECK_INTEG_GIST_PUBLIC", Bool),
            (
                "webhook_service",
                crate::integrations::HOOK_SERVICE,
                Choice(&["slack", "discord", "mattermost", "google_chat", "other"]),
            ),
        ],
    ),
    (
        "keymap",
        crate::keymap::PAGE,
        &[
            ("vim", "IDC_CHECK_VIM_ENABLE", Bool),
            ("helix", "IDC_CHECK_HELIX_ENABLE", Bool),
            ("ctrl_keys", "IDC_CHECK_VIM_CTRLKEYS", Bool),
            ("system_clipboard", "IDC_CHECK_VIM_CLIPBOARD", Bool),
            ("smart_case_search", "IDC_CHECK_VIM_SMARTCASE", Bool),
            ("which_key", "IDC_CHECK_WHICHKEY", Bool),
        ],
    ),
    (
        "fonts",
        crate::font_prefs::PAGE,
        &[
            ("custom_editor_font", crate::font_prefs::OWN, Bool),
            ("editor_font", crate::font_prefs::CHOSEN, Text),
            ("editor_font_size", crate::font_prefs::SIZE, Number(4, 72)),
            ("editor_font_bold", crate::font_prefs::BOLD, Bool),
            ("editor_font_italic", crate::font_prefs::ITALIC, Bool),
            ("editor_font_underline", crate::font_prefs::UNDERLINE, Bool),
            (
                "editor_font_weight",
                crate::font_prefs::WEIGHT,
                Choice(crate::font_prefs::WEIGHTS),
            ),
            (
                "line_height",
                crate::font_prefs::LINE,
                Choice(crate::font_prefs::LINES),
            ),
            (
                "letter_spacing",
                crate::font_prefs::SPACING,
                Choice(crate::font_prefs::SPACINGS),
            ),
            ("ligatures", "IDC_CHECK_FONTS_LIGATURES", Bool),
            ("split_ligature_at_caret", "IDC_CHECK_FONTS_SPLIT", Bool),
            ("color_emoji", "IDC_CHECK_FONTS_EMOJI", Bool),
            ("sharp_text", "IDC_CHECK_FONTS_SHARP", Bool),
        ],
    ),
    (
        "background_image",
        crate::backdrop::PAGE,
        &[
            ("path", crate::backdrop::EDITOR.path, Text),
            ("opacity", crate::backdrop::EDITOR.opacity, Slider(0, 100)),
            ("position", crate::backdrop::EDITOR.corner, Choice(CORNERS)),
            (
                "size",
                crate::backdrop::EDITOR.size,
                Choice(crate::backdrop::SIZES),
            ),
        ],
    ),
    (
        "terminal_background_image",
        crate::backdrop::PAGE,
        &[
            ("path", crate::backdrop::TERMINAL.path, Text),
            ("opacity", crate::backdrop::TERMINAL.opacity, Slider(0, 100)),
            (
                "position",
                crate::backdrop::TERMINAL.corner,
                Choice(CORNERS),
            ),
            (
                "size",
                crate::backdrop::TERMINAL.size,
                Choice(crate::backdrop::SIZES),
            ),
        ],
    ),
    (
        "frame_rate",
        crate::gpu::PAGE,
        &[
            (
                "mode",
                crate::frame_rate::SETTING,
                Choice(crate::frame_rate::NAMES),
            ),
            (
                "custom",
                crate::frame_rate::CUSTOM,
                Steps(crate::frame_rate::STEPS),
            ),
            (
                "background",
                crate::frame_rate::BACKGROUND,
                Steps(crate::frame_rate::STEPS),
            ),
            ("show_counter", crate::frame_rate::COUNTER, Bool),
        ],
    ),
    (
        "misc",
        "MISC.",
        &[
            (
                "detect_file_changes",
                "IDC_COMBO_FILEUPDATECHOICE",
                Choice(&["current_file", "all_files", "off"]),
            ),
            ("update_silently", "IDC_CHECK_UPDATESILENTLY", Bool),
            (
                "scroll_to_end_after_update",
                "IDC_CHECK_UPDATEGOTOEOF",
                Bool,
            ),
            ("document_switcher", "IDC_CHECK_ENABLEDOCSWITCHER", Bool),
            ("switcher_most_recent_first", "IDC_CHECK_STYLEMRU", Bool),
            ("peek_on_tab", "IDC_CHECK_ENABLEDOCPEEKER", Bool),
            ("peek_on_document_map", "IDC_CHECK_ENABLEDOCPEEKONMAP", Bool),
            (
                "system_tray",
                "IDC_COMBO_SYSTRAY_ACTION_CHOICE",
                Choice(SYSTEM_TRAY),
            ),
            (
                "rendering_mode",
                crate::rendering::SETTING,
                Choice(crate::rendering::NAMES),
            ),
            (
                "auto_update",
                "IDC_COMBO_AUTOUPDATE",
                Choice(&["off", "on_startup", "on_exit"]),
            ),
            ("mute_sounds", "IDC_CHECK_MUTE_SOUNDS", Bool),
            ("say_errors", "IDC_CHECK_SAYERRORS", Bool),
            ("say_spelling", "IDC_CHECK_SAYSPELLING", Bool),
            ("say_changes", "IDC_CHECK_SAYCHANGES", Bool),
            ("say_breakpoints", "IDC_CHECK_SAYBREAKPOINTS", Bool),
            ("line_sounds", "IDC_CHECK_LINESOUNDS", Bool),
            ("detect_encoding", "IDC_CHECK_DETECTENCODING", Bool),
            ("short_title", "IDC_CHECK_SHORTTITLE", Bool),
            ("confirm_save_all", "IDC_CHECK_SAVEALLCONFIRM", Bool),
            ("symlinks_in_workspace", "IDC_CHECK_ALOOWSIMLINKFAW", Bool),
            ("workspace_extension", "IDC_EDIT_WORKSPACEFILEEXT", Text),
            ("session_extension", "IDC_EDIT_SESSIONFILEEXT", Text),
            ("disable_animations", "IDC_CHECK_NOANIMATIONS", Bool),
            ("disable_smooth_scrolling", "IDC_CHECK_NOSMOOTHSCROLL", Bool),
            ("follow_system_reduced_motion", crate::motion::FOLLOW, Bool),
            (
                "follow_system_text_size",
                crate::interface_zoom::FOLLOW,
                Bool,
            ),
            (
                "scroll_rows",
                crate::scrolling::ROWS,
                Number(0, crate::scrolling::MOST as i64),
            ),
            (
                "scroll_columns",
                crate::scrolling::COLUMNS,
                Number(0, crate::scrolling::MOST as i64),
            ),
            (
                "middle_click_scrolling",
                "IDC_CHECK_MIDDLECLICKSCROLL",
                Bool,
            ),
            ("block_foreign_code", "IDC_CHECK_BLOCKFOREIGN", Bool),
            (
                "copied_passwords_not_in_history",
                crate::conceal::SETTING,
                Bool,
            ),
        ],
    ),
];

/// Section, name, `GUIConfig` row, how it is held and what it does.
type ViewRow = (&'static str, &'static str, &'static str, As, &'static str);

const SCI: &str = "ScintillaPrimaryView";

/// The settings of [`config::VIEW`].
const VIEW: &[ViewRow] = &[
    (
        "general",
        "preferences_style",
        "NotepadEXView/preferencesStyle",
        Choice(crate::prefs_styles::STYLES),
        "The editor whose settings window Preferences looks and is sorted like",
    ),
    (
        "general",
        "localization",
        "NotepadEXView/localization",
        Text,
        "The language of the menus and dialogs, by its file: \"german.xml\"",
    ),
    (
        "toolbar",
        "buttons",
        "NotepadEXToolbar/buttons",
        List('|'),
        "The buttons of the toolbar, as Customize Toolbar writes them; empty: the default ones",
    ),
    (
        "toolbar",
        "hidden_plugins",
        "NotepadEXToolbar/hiddenPlugins",
        List('|'),
        "Plugins whose buttons are not on the toolbar",
    ),
    (
        "toolbar",
        "removed_plugin_buttons",
        "NotepadEXToolbar/removedPluginButtons",
        List('|'),
        "Plugin buttons taken off the toolbar",
    ),
    (
        "search_results",
        "word_wrap",
        "FinderConfig/wrappedLines",
        Bool,
        "Wrap long lines in the Search results",
    ),
    (
        "search_results",
        "purge_before_search",
        "FinderConfig/purgeBeforeEverySearch",
        Bool,
        "Empty the Search results before every search",
    ),
    (
        "searching",
        "confirm_replace_in_all_documents",
        "Searching/confirmReplaceInAllOpenDocs",
        Bool,
        "Ask before Replace All in All Opened Documents",
    ),
    (
        "view",
        "sort_function_list",
        "MISC/sortFunctionList",
        Bool,
        "Sort the Function List by name",
    ),
    ("view", "word_wrap", "Wrap", Bool, "View > Word wrap"),
    (
        "view",
        "wrap_column",
        "wrapColumn",
        Number(0, crate::wrap_column::MAX_COLUMN as i64),
        "View > Word Wrap Column; 0: the edge of the window",
    ),
    (
        "view",
        "wrap_column_ruler",
        "wrapColumnRuler",
        Bool,
        "Show a line at the word wrap column",
    ),
    (
        "view",
        "center_wrapped_text",
        "wrapColumnCenter",
        Bool,
        "Center the text wrapped at the word wrap column; the line numbers stay at the left",
    ),
    (
        "view",
        "show_white_space",
        "whiteSpaceShow",
        Bool,
        "View > Show Symbol > Show Space and Tab",
    ),
    (
        "view",
        "show_end_of_line",
        "eolShow",
        Bool,
        "View > Show Symbol > Show End of Line",
    ),
    (
        "view",
        "show_non_printing_characters",
        "npcShow",
        Bool,
        "View > Show Symbol > Show Non-Printing Characters",
    ),
    (
        "view",
        "show_control_characters",
        "ccShow",
        Bool,
        "View > Show Symbol > Show Control Characters & Unicode EOL",
    ),
    (
        "view",
        "indent_guides",
        "indentGuideLine",
        Bool,
        "View > Show Symbol > Show Indent Guide",
    ),
    (
        "view",
        "wrap_symbol",
        "wrapSymbolShow",
        Bool,
        "View > Show Symbol > Show Wrap Symbol",
    ),
    (
        "view",
        "synchronize_zoom",
        "zoomSync",
        Bool,
        "Zoom both views together",
    ),
    (
        "view",
        "zoom",
        "zoom",
        Number(-10, 20),
        "Points added to the size of the text",
    ),
    (
        "view",
        "terminal_zoom",
        "NotepadEXView/terminalZoom",
        Number(-7, 20),
        "Points added to the size of the terminals' text",
    ),
    (
        "view",
        "interface_zoom",
        "NotepadEXView/interfaceZoom",
        Number(50, 300),
        "View > Interface Zoom, in percent: menus, tabs, panels and dialogs",
    ),
    (
        "view",
        "synchronize_vertical_scrolling",
        "NotepadEXView/syncScrollV",
        Bool,
        "View > Synchronize Vertical Scrolling",
    ),
    (
        "view",
        "synchronize_horizontal_scrolling",
        "NotepadEXView/syncScrollH",
        Bool,
        "View > Synchronize Horizontal Scrolling",
    ),
    (
        "view",
        "run_affected_tests_on_save",
        "NotepadEXView/testsOnSave",
        Bool,
        "Run > Tests > Run Affected Tests on Save",
    ),
    (
        "view",
        "image_viewer",
        "NotepadEXView/imageViewer",
        Bool,
        "Open images in the image viewer",
    ),
    (
        "view",
        "pdf_panel",
        "NotepadEXView/pdfPanel",
        Text,
        "The panel with the contents, comments and thumbnails of a PDF: \"yes\", \"no\" or \"auto\"",
    ),
    (
        "view",
        "pdf_panel_shows",
        "NotepadEXView/pdfPanelShows",
        Choice(&["contents", "comments", "thumbnails"]),
        "What that panel shows",
    ),
    (
        "view",
        "pdf_pages",
        "NotepadEXView/pdfSpread",
        Choice(&["one", "two", "cover"]),
        "How the pages of a PDF lie: one under another, two side by side, or two after a cover",
    ),
    (
        "view",
        "pdf_text_cursor",
        "NotepadEXView/pdfTextCursor",
        Bool,
        "The arrow keys move a cursor through the text of a PDF",
    ),
    (
        "view",
        "pdf_paper",
        "NotepadEXView/pdfPaper",
        Choice(&["original", "sepia", "dark"]),
        "The colours of the pages of a PDF",
    ),
    (
        "view",
        "pdf_viewer",
        "NotepadEXView/pdfViewer",
        Bool,
        "Open PDF files in the PDF viewer",
    ),
    (
        "view",
        "live_markdown",
        "NotepadEXView/liveMarkdown",
        Bool,
        "View > Live Markdown Editing",
    ),
    (
        "view",
        "live_markdown_wrap",
        "NotepadEXView/liveMarkdownWrap",
        Bool,
        "Wrap lines in live Markdown",
    ),
    (
        "view",
        "live_markdown_bar",
        "NotepadEXView/liveMarkdownBar",
        Bool,
        "Show the formatting bar of live Markdown",
    ),
    (
        "view",
        "breadcrumbs",
        "NotepadEXView/breadcrumbs",
        Bool,
        "View > Breadcrumbs",
    ),
    (
        "view",
        "sticky_scroll",
        "NotepadEXView/stickyScroll",
        Bool,
        "View > Sticky Scroll",
    ),
    (
        "view",
        "minimap",
        "NotepadEXView/minimap",
        Bool,
        "View > Minimap",
    ),
    (
        "view",
        "scroll_bar_marks",
        "NotepadEXView/scrollBarMarks",
        Bool,
        "View > Scroll Bar Marks",
    ),
    (
        "view",
        "compare_modern_look",
        "NotepadEXView/compareModern",
        Bool,
        "View > Compare > Modern Look",
    ),
    (
        "view",
        "compare_unified",
        "NotepadEXView/compareUnified",
        Bool,
        "View > Compare > Unified View",
    ),
    (
        "view",
        "compare_hide_unchanged",
        "NotepadEXView/compareHideUnchanged",
        Bool,
        "View > Compare > Hide Unchanged Lines",
    ),
    (
        "view",
        "hide_passwords",
        "NotepadEXView/hideSecrets",
        Bool,
        "View > Hide Passwords and Keys",
    ),
    (
        "view",
        "typewriter",
        "NotepadEXView/typewriter",
        Bool,
        "View > Typewriter Mode",
    ),
    (
        "view",
        "pixel_cats",
        "NotepadEXView/pixelCats",
        Choice(crate::pixel_cats::LOOKS),
        "Plugins > Pixel Cats",
    ),
    (
        "view",
        "pixel_cats_run",
        "NotepadEXView/pixelCatsRun",
        Bool,
        "Plugins > Pixel Cats > Let Them Run",
    ),
    (
        "view",
        "pixel_cats_calm",
        "NotepadEXView/pixelCatsCalm",
        Bool,
        "Plugins > Pixel Cats > Change Less Often",
    ),
    (
        "view",
        "power_mode",
        "NotepadEXView/powerMode",
        Bool,
        "Plugins > Power Mode Effects > Turn On Power Mode",
    ),
    (
        "view",
        "power_mode_shake",
        "NotepadEXView/powerModeShake",
        Bool,
        "Plugins > Power Mode Effects > Screen Shake",
    ),
    (
        "view",
        "power_mode_sparks",
        "NotepadEXView/powerModeSparks",
        Bool,
        "Plugins > Power Mode Effects > Sparks",
    ),
    (
        "view",
        "power_mode_explosions",
        "NotepadEXView/powerModeExplosions",
        Bool,
        "Plugins > Power Mode Effects > Explosions on Delete",
    ),
    (
        "view",
        "power_mode_shockwaves",
        "NotepadEXView/powerModeShockwaves",
        Bool,
        "Plugins > Power Mode Effects > Shockwaves on New Line",
    ),
    (
        "view",
        "power_mode_flames",
        "NotepadEXView/powerModeFlames",
        Bool,
        "Plugins > Power Mode Effects > Flames",
    ),
    (
        "view",
        "power_mode_fireworks",
        "NotepadEXView/powerModeFireworks",
        Bool,
        "Plugins > Power Mode Effects > Fireworks",
    ),
    (
        "view",
        "power_mode_confetti",
        "NotepadEXView/powerModeConfetti",
        Bool,
        "Plugins > Power Mode Effects > Confetti on Save",
    ),
    (
        "view",
        "power_mode_combo",
        "NotepadEXView/powerModeCombo",
        Bool,
        "Plugins > Power Mode Effects > Combo Counter",
    ),
    (
        "view",
        "power_mode_fiesta",
        "NotepadEXView/powerModeFiesta",
        Bool,
        "Plugins > Power Mode Effects > Fiesta Opening",
    ),
    (
        "view",
        "inline_blame",
        "NotepadEXView/gitInlineBlame",
        Bool,
        "View > Git > Inline Blame",
    ),
    (
        "view",
        "git_panel",
        "NotepadEXView/gitPanel",
        As::Object,
        "What the Git Panel shows, and Git Settings",
    ),
    (
        "view",
        "graph",
        "NotepadEXView/graph",
        As::Object,
        "What the Graph View shows, and how",
    ),
];

/// What the tables above leave out on purpose. A control id, or a
/// `GUIConfig` row.
const NOT_HERE: &[&str] = &[
    // whether the setup was there (crate::setup)
    "NotepadEXView/setupDone",
    // whether a message was shown (crate::frame_rate)
    "NotepadEXView/powerUseTold",
    // whether the system's text size counted already (crate::interface_zoom)
    "NotepadEXView/zoomKnowsSystem",
    // what the Print window was set to the last time (crate::print_setup)
    "NotepadEXView/printing",
    // where the window was, not a setting
    "NotepadEXView/panels",
    "NotepadEXView/explorer",
    "NotepadEXView/explorerFolders",
    "NotepadEXView/docking",
    // which font each Markdown file has, and those chosen lately
    "NotepadEXView/markdownFonts",
    "NotepadEXView/markdownRecentFonts",
    "NotepadEXView/helpPage",
    "DockingManager/",
    "DockingManager/openPluginPanels",
    // done to the system at once, which keeps it
    "IDC_CHECK_COMMANDLINETOOLS",
    // "terminal.shell"
    "IDC_COMBO_TERMINALSHELL",
    // "format_on_save"
    "NotepadEXView/formatOnSave",
    // "tab_size", "hard_tabs" and "backspace_unindents", also per language
    "IDC_LIST_TABSETTNG",
    "IDC_CHECK_DEFAULTTABVALUE",
    "IDC_EDIT_TABSIZEVAL",
    "IDC_RADIO_USINGTAB",
    "IDC_CHECK_BACKSPACEUNINDENT",
    // "buffer_font_features" and "buffer_font_fallbacks"
    "IDC_FONTS_FEATURES_EDIT",
    "IDC_FONTS_FALLBACK_EDIT",
    // lists to pick from, not kept
    "IDC_FONTS_FALLBACK_COMBO",
    "IDC_LIST_ENABLEDLANG",
    "IDC_LIST_DISABLEDLANG",
    "IDC_COMBO_VARLIST",
    "IDC_INTEG_CLIENT_COMBO",
    "IDC_KEYMAP_COMBO",
    // the registry's
    "IDC_REGEXT_LANG_LIST",
    "IDC_REGEXT_LANGEXT_LIST",
    "IDC_REGEXT_REGISTEREDEXTS_LIST",
    // shown, not set
    "IDD_BACKUPDIR_RESTORESESSION_PATH_EDIT",
    "IDC_MCP_CLAUDECODE_EDIT",
    // where settings.json itself is found
    "IDC_NOCLOUD_RADIO",
    "IDC_CLOUDPATH_EDIT",
    // secrets
    "IDC_INTEG_GIST_TOKEN_EDIT",
    "IDC_INTEG_HOOK_URL_EDIT",
    "IDC_INTEG_API_TOKEN_EDIT",
    // kept with them
    "IDC_INTEG_CHROME_PATH_EDIT",
    // other forms of rows above
    "IDC_COMBO_LOCALIZATION",
    "IDC_COMBO_DIALOG_FONT_NAME",
    crate::font_prefs::EDITOR,
    crate::font_prefs::SIZE,
];

/// Descriptions for the settings whose label does not say enough.
const WHAT: &[(&str, &str)] = &[
    (
        "general.dialog_font",
        "The font of the menus and dialogs; empty: the built-in one",
    ),
    (
        "fonts.custom_editor_font",
        "The editor's font, size and style are those below, whatever the theme says",
    ),
    (
        "fonts.editor_font",
        "The editor's font with \"custom_editor_font\"; empty: the built-in one",
    ),
    (
        "fonts.letter_spacing",
        "Pixels added between the characters of the editor",
    ),
    (
        "background_image.path",
        "The picture behind the text of the editor, such as a PNG with a transparent background; empty: none",
    ),
    (
        "background_image.opacity",
        "How much of the picture shows, in percent",
    ),
    (
        "background_image.size",
        "The size of the picture, in percent of its own; it is never larger than the text area",
    ),
    (
        "terminal_background_image.path",
        "The picture behind the text of the terminal panel, such as a PNG with a transparent background; empty: none",
    ),
    (
        "terminal_background_image.opacity",
        "How much of the picture shows, in percent",
    ),
    (
        "terminal_background_image.size",
        "The size of the picture, in percent of its own; it is never larger than the terminal",
    ),
    (
        "toolbar.custom_color",
        "The colour of the icons with \"color\": \"custom\"",
    ),
    (
        "editing.current_line_frame_width",
        "The width of the frame around the current line, in pixels",
    ),
    (
        "editing.caret_width",
        "The width of the caret, in pixels, or a block",
    ),
    (
        "editing.caret_blink_rate",
        "Half a blink of the caret, in milliseconds; 2500: no blinking",
    ),
    (
        "editing.wrap_indent",
        "Where the wrapped part of a line starts",
    ),
    (
        "margins.border_width",
        "The gap around the editor, in pixels",
    ),
    (
        "margins.vertical_edges",
        "The columns of the vertical edges: \"80 120\"",
    ),
    (
        "margins.padding_left",
        "The space left of the text, in pixels",
    ),
    (
        "margins.padding_right",
        "The space right of the text, in pixels",
    ),
    (
        "margins.distraction_free",
        "The width of the text in Distraction Free Mode; 3 is the narrowest",
    ),
    (
        "language_menu.disabled_languages",
        "Languages taken out of the Language menu, by their langs.xml names",
    ),
    (
        "misc.rendering_mode",
        "What draws the letters on Windows; \"directwrite_directx\" also draws the window with DirectX, after a restart",
    ),
    ("auto_completion.source", "What auto-completion suggests"),
    (
        "auto_completion.from_character",
        "Suggest from this character of a word on",
    ),
    (
        "new_document.code_page",
        "The code page with \"encoding\": \"code_page\"",
    ),
    (
        "delimiter.word_characters",
        "Whether \"added_word_characters\" are part of a word",
    ),
    (
        "links.schemes",
        "Schemes that make a link, beside http and mailto",
    ),
    ("print.margin_top", "The top margin, in millimetres"),
    ("print.margin_left", "The left margin, in millimetres"),
    ("print.margin_right", "The right margin, in millimetres"),
    ("print.margin_bottom", "The bottom margin, in millimetres"),
    (
        "backup.snapshot_seconds",
        "Seconds between two snapshots of what is not saved",
    ),
];

/// Sections that are this device's or let others in: not part of a profile
/// that is given to someone else.
pub const PRIVATE: &[&str] = &["mcp_server", "integrations"];

impl As {
    /// The `config.xml` name of a control held this way.
    fn key(&self, page: &str, id: &str) -> String {
        let (kind, mark) = match self {
            Bool => ("Check", ""),
            Text | Number(..) | Colour | List(_) | As::Object => ("Text", ""),
            Radio(_) => ("Text", "radio:"),
            Choice(_) | Name(_) => ("Select", ""),
            Percent(..) | Slider(..) | Steps(_) => ("Slider", ""),
        };
        format!("Preferences/{page}/{kind}/{mark}{id}")
    }

    /// What it can be set to, in words.
    pub fn takes(&self) -> String {
        let quoted = |words: &mut dyn Iterator<Item = &'static str>| {
            words
                .map(|w| Value::from(w).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            Bool => "true or false".into(),
            Text => "a text".into(),
            Number(a, b) | Percent(a, b) | Slider(a, b) => format!("a number from {a} to {b}"),
            Colour => "a colour: \"#RRGGBB\"".into(),
            List(_) => "a list of texts".into(),
            Radio(words) => format!("one of {}", quoted(&mut words.iter().map(|w| w.0))),
            Choice(words) | Steps(words) => {
                format!("one of {}", quoted(&mut words.iter().copied()))
            }
            Name(_) => "one of the names in the list of Preferences".into(),
            As::Object => "an object".into(),
        }
    }

    /// A value of `settings.json` as `config.xml` holds it. `Ok(None)`: a
    /// name that is not known now.
    pub fn stored(&self, v: &Value) -> Result<Option<String>, String> {
        let wrong = || self.takes();
        let number = |a: i64, b: i64| {
            let n = v.as_i64().or_else(|| {
                let f = v.as_f64()?;
                (f.fract() == 0.0).then_some(f as i64)
            });
            n.filter(|n| (a..=b).contains(n)).ok_or_else(wrong)
        };
        let word = || v.as_str().map(str::trim).ok_or_else(wrong);
        Ok(Some(match self {
            Bool => match v.as_bool().ok_or_else(wrong)? {
                true => "yes".into(),
                false => "no".into(),
            },
            Text => v.as_str().ok_or_else(wrong)?.to_string(),
            Number(a, b) => number(*a, *b)?.to_string(),
            Slider(a, b) => format!("{}", number(*a, *b)? as f32),
            Percent(a, b) => {
                let n = number(*a, *b)?;
                format!("{}", (n - a) as f32 * 100.0 / (b - a) as f32)
            }
            Colour => {
                let hex = word()?.trim_start_matches('#').to_ascii_uppercase();
                if hex.len() != 6 || u32::from_str_radix(&hex, 16).is_err() {
                    return Err(wrong());
                }
                hex
            }
            List(sep) => {
                let items = v.as_array().ok_or_else(wrong)?;
                let items: Option<Vec<&str>> = items.iter().map(Value::as_str).collect();
                let items = items.ok_or_else(wrong)?;
                if items.iter().any(|i| i.contains(*sep)) {
                    return Err(wrong());
                }
                items.join(&sep.to_string())
            }
            Radio(words) => {
                let w = word()?;
                let found = words.iter().find(|(name, _)| name.eq_ignore_ascii_case(w));
                found.ok_or_else(wrong)?.1.to_string()
            }
            Choice(words) | Steps(words) => {
                // "caret_width": 2 is as good as "2"
                let w = match v {
                    Value::Number(n) => n.to_string(),
                    // "smooth_font" was a check box
                    Value::Bool(on) if *words == crate::editing_prefs::SMOOTH_FONT_NAMES => {
                        words[if *on { 2 } else { 0 }].to_string()
                    }
                    _ => word()?.to_string(),
                };
                let i = words.iter().position(|name| name.eq_ignore_ascii_case(&w));
                i.ok_or_else(wrong)?.to_string()
            }
            Name(names) => {
                let w = word()?;
                let names = names();
                match names.iter().position(|name| name.eq_ignore_ascii_case(w)) {
                    Some(i) => i.to_string(),
                    None => return Ok(None),
                }
            }
            As::Object => {
                if !v.is_object() {
                    return Err(wrong());
                }
                v.to_string()
            }
        }))
    }

    /// What `config.xml` holds, for `settings.json`. None: it says nothing
    /// a setting could be, such as a number field while it is typed in.
    pub fn shown(&self, stored: Option<&str>) -> Option<Value> {
        let Some(s) = stored else {
            // a control that is as it was drawn
            return Some(match self {
                Bool => false.into(),
                Radio(words) => words.first()?.0.into(),
                Choice(words) | Steps(words) => (*words.first()?).into(),
                Name(names) => names().first()?.as_str().into(),
                Slider(a, _) | Percent(a, _) => (*a).into(),
                List(_) => Value::Array(Vec::new()),
                As::Object => Value::Object(Default::default()),
                Text => "".into(),
                Number(..) | Colour => return None,
            });
        };
        let within = |n: i64, a: i64, b: i64| (a..=b).contains(&n).then(|| Value::from(n));
        match self {
            Bool => Some(config::is_true(s).into()),
            Text => Some(s.into()),
            Number(a, b) => within(s.trim().parse().ok()?, *a, *b),
            Slider(a, b) => within(s.parse::<f32>().ok()?.round() as i64, *a, *b),
            Percent(a, b) => {
                let at = s.parse::<f32>().ok()? / 100.0 * (b - a) as f32;
                within((*a as f32 + at).round() as i64, *a, *b)
            }
            Colour => {
                let hex = s.trim().trim_start_matches('#');
                (hex.len() == 6 && u32::from_str_radix(hex, 16).is_ok())
                    .then(|| format!("#{}", hex.to_ascii_uppercase()).into())
            }
            List(sep) => Some(
                s.split(*sep)
                    .filter(|i| !i.is_empty())
                    .map(Value::from)
                    .collect::<Vec<_>>()
                    .into(),
            ),
            Radio(words) => Some(words.iter().find(|(_, id)| *id == s)?.0.into()),
            Choice(words) | Steps(words) => Some((*words.get(s.parse::<usize>().ok()?)?).into()),
            Name(names) => Some(names().get(s.parse::<usize>().ok()?)?.as_str().into()),
            As::Object => serde_json::from_str(s).ok().filter(Value::is_object),
        }
    }
}

/// `"Editing 1"` as a section, `IDC_CHECK_FOO_BAR` as a name.
fn snake(s: &str) -> String {
    let mut out = String::new();
    let mut small = false;
    for c in s.chars() {
        if c.is_ascii_uppercase() && small {
            out.push('_');
        }
        small = c.is_ascii_lowercase() || c.is_ascii_digit();
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// The section of a page: the one its rows are in, or one of its title.
fn section_of(page: &'static str) -> &'static str {
    match PREFS.iter().find(|(_, p, _)| *p == page) {
        Some((section, ..)) => section,
        None => leak(snake(page)),
    }
}

fn row_key(row: &str) -> String {
    if row.contains('/') {
        format!("GUIConfig/{row}")
    } else {
        format!("GUIConfig/{SCI}/{row}")
    }
}

/// The settings that are in the tables, without a description: what a look
/// at the file needs, before there is a window.
fn listed() -> &'static [Pref] {
    static LISTED: OnceLock<Vec<Pref>> = OnceLock::new();
    LISTED.get_or_init(|| {
        let pages = PREFS.iter().flat_map(|(section, page, rows)| {
            rows.iter().map(move |(name, id, held)| Pref {
                section,
                name,
                key: held.key(page, id),
                held: *held,
                what: String::new(),
                page: Some(page),
            })
        });
        let view = VIEW.iter().map(|(section, name, row, held, what)| Pref {
            section,
            name,
            key: row_key(row),
            held: *held,
            what: what.to_string(),
            page: None,
        });
        pages.chain(view).collect()
    })
}

/// The settings that are not in the tables: named after their ids.
fn unlisted() -> &'static [Pref] {
    static UNLISTED: OnceLock<Vec<Pref>> = OnceLock::new();
    UNLISTED.get_or_init(|| {
        let mut out: Vec<Pref> = Vec::new();
        let known = |key: &str| listed().iter().any(|p| p.key == key);
        let left_out = |id: &str| NOT_HERE.contains(&id);
        for (title, name) in PREFERENCE_PAGES {
            let dlg = crate::resources::dialog(name);
            for c in crate::dialog::settings(dlg) {
                let held = match &c.held {
                    crate::dialog::Held::Check => Bool,
                    crate::dialog::Held::Text => Text,
                    crate::dialog::Held::Selected => Number(0, 100_000),
                    crate::dialog::Held::Slider => Slider(0, 100),
                    crate::dialog::Held::Radio(ids) => {
                        let words: Vec<(&'static str, &'static str)> = ids
                            .iter()
                            .map(|id| (leak(plain(id)), leak(id.clone())))
                            .collect();
                        Radio(Box::leak(words.into_boxed_slice()))
                    }
                };
                let mut key = held.key(title, &c.id);
                if matches!(c.held, crate::dialog::Held::Selected) {
                    key = key.replacen("/Text/", "/Select/", 1);
                }
                let taken = known(&key) || crate::prefs::COMPUTED.contains(&c.id.as_str());
                if taken || left_out(&c.id) {
                    continue;
                }
                out.push(Pref {
                    section: section_of(title),
                    name: leak(plain(&c.id)),
                    key,
                    held,
                    what: String::new(),
                    page: Some(title),
                });
            }
        }
        for s in config::VIEW {
            let row = format!("{}/{}", s.gui_config, s.attribute);
            let key = format!("GUIConfig/{row}");
            let state = NOT_HERE
                .iter()
                .any(|n| *n == row || n.ends_with('/') && row.starts_with(n));
            if known(&key) || state {
                continue;
            }
            out.push(Pref {
                section: "view",
                name: leak(snake(s.attribute)),
                key,
                // told by its value; see `Pref::held_now`
                held: Text,
                what: String::new(),
                page: None,
            });
        }
        out
    })
}

/// `IDC_CHECK_FOO_BAR` as `foo_bar`.
fn plain(id: &str) -> String {
    let words = id.split('_').filter(|w| {
        !matches!(
            *w,
            "IDC" | "IDD" | "CHECK" | "EDIT" | "COMBO" | "RADIO" | "SLIDER" | "LIST"
        )
    });
    words.collect::<Vec<_>>().join("_").to_ascii_lowercase()
}

/// Every setting of Preferences and the View menu, with what it does.
pub fn all() -> &'static [Pref] {
    static ALL: OnceLock<Vec<Pref>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out: Vec<Pref> = listed().iter().chain(unlisted()).cloned().collect();
        for p in &mut out {
            if p.what.is_empty() {
                p.what = what(p);
            }
        }
        out
    })
}

/// What a setting does: its label in Preferences, with its group.
fn what(p: &Pref) -> String {
    let path = format!("{}.{}", p.section, p.name);
    if let Some((_, what)) = WHAT.iter().find(|(k, _)| *k == path) {
        return what.to_string();
    }
    let Some((title, _, id)) = config::split_preference(&p.key) else {
        return format!("View: {}", p.name.replace('_', " "));
    };
    if id.ends_with("#picker") {
        return format!(
            "The colour \"{}\" of the custom tone",
            p.name.replace('_', " ")
        );
    }
    let id = id.strip_prefix("radio:").unwrap_or(id);
    let label = crate::dialogs::preference_label(title, id).unwrap_or_default();
    // of a group of radio buttons, the group
    match (&p.held, label.rsplit_once(": ")) {
        (Radio(_), Some((group, _))) => group.to_string(),
        _ if label.is_empty() => p.name.replace('_', " "),
        _ => label,
    }
}

fn find<'a>(root: &'a Value, p: &Pref) -> Option<&'a Value> {
    root.get(p.section)?.get(p.name).filter(|v| !v.is_null())
}

/// How a value of `settings.json` goes into a setting. A View setting that
/// is not in the table has no kind of its own.
pub fn stored(p: &Pref, v: &Value) -> Result<Option<String>, String> {
    let bare = p.page.is_none() && matches!(p.held, Text) && p.name != "localization";
    match v {
        Value::Bool(_) if bare => Bool.stored(v),
        Value::Number(n) if bare => Ok(Some(n.to_string())),
        _ => p.held.stored(v),
    }
}

/// What `settings.json` sets, as [`crate::config`] holds it.
pub fn overlay(root: &Value) -> Values {
    each(root)
        .filter_map(|(p, v)| Some((p.key.clone(), stored(p, v).ok()??)))
        .collect()
}

/// The settings `root` sets, with their values.
fn each(root: &Value) -> impl Iterator<Item = (&'static Pref, &Value)> {
    // the ids of the controls are looked at only for a name that is in no
    // table: they are not read yet when the first window is made
    let named = |section: &str, name: &str| {
        listed()
            .iter()
            .any(|p| p.section == section && p.name == name)
    };
    let more = root.as_object().is_some_and(|o| {
        o.iter().any(|(section, v)| {
            let ours = section == "view" || listed().iter().any(|p| p.section == section);
            let page = || PREFERENCE_PAGES.iter().any(|(t, _)| snake(t) == *section);
            (ours || page())
                && v.as_object()
                    .is_some_and(|v| v.keys().any(|name| !named(section, name)))
        })
    });
    let rest: &'static [Pref] = if more { unlisted() } else { &[] };
    listed()
        .iter()
        .chain(rest)
        .filter_map(move |p| Some((p, find(root, p)?)))
}

pub fn check(root: &Value) -> Result<(), String> {
    for section in listed().iter().map(|p| p.section) {
        if root
            .get(section)
            .is_some_and(|v| !v.is_null() && !v.is_object())
        {
            return Err(format!("\"{section}\" must be an object"));
        }
    }
    for (p, v) in each(root) {
        stored(p, v).map_err(|e| format!("\"{}.{}\" must be {e}", p.section, p.name))?;
    }
    Ok(())
}

/// The setting `key` of `config.xml` and its value `stored`, for
/// `settings.json`. A value that is no setting now gives none.
pub fn for_file(key: &str, stored: Option<&str>) -> Option<(Vec<&'static str>, Value)> {
    let p = listed().iter().chain(unlisted()).find(|p| p.key == key)?;
    Some((vec![p.section, p.name], shown(p, stored)?))
}

/// The value of a setting, as `settings.json` has it.
pub fn shown(p: &Pref, stored: Option<&str>) -> Option<Value> {
    if p.page.is_none() && matches!(p.held, Text) {
        match stored {
            Some("yes" | "show") => return Some(true.into()),
            Some("no" | "hide") => return Some(false.into()),
            _ => {}
        }
    }
    p.held.shown(stored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;

    #[test]
    fn every_setting_has_a_name_of_its_own() {
        let mut names = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for p in all() {
            let name = format!("{}.{}", p.section, p.name);
            assert!(!p.name.is_empty() && !p.what.is_empty(), "{name}");
            assert!(names.insert(name.clone()), "{name} is there twice");
            assert!(keys.insert(&p.key), "{} is there twice", p.key);
            assert!(
                config::is_known_key(&p.key),
                "{name}: {} is no setting",
                p.key
            );
            assert!(
                !super::super::KEYS.iter().any(|(k, ..)| *k == name),
                "{name}"
            );
        }
        for s in super::super::stores::STORES {
            assert!(!all().iter().any(|p| p.section == s.section));
        }
    }

    /// The words are those of the pages, and the names left out are there.
    #[test]
    fn the_tables_fit_the_pages() {
        let dialogs = crate::dialogs::Dialogs::new();
        for p in listed() {
            let Some((title, _, id)) = config::split_preference(&p.key) else {
                continue;
            };
            let page = dialogs.preference_page(title);
            let name = format!("{}.{}", p.section, p.name);
            match p.held {
                Choice(words) => assert_eq!(page.items[id].len(), words.len(), "{name}"),
                Name(names) => assert_eq!(page.items[id], names(), "{name}"),
                Radio(words) => {
                    let first = id.strip_prefix("radio:").unwrap();
                    let (_, dlg) = PREFERENCE_PAGES.iter().find(|(t, _)| *t == title).unwrap();
                    let groups = crate::dialog::settings(crate::resources::dialog(dlg));
                    let group = groups.iter().find(|c| c.id == first).expect(first);
                    let crate::dialog::Held::Radio(ids) = &group.held else {
                        panic!("{first}");
                    };
                    let ours: Vec<&str> = words.iter().map(|w| w.1).collect();
                    assert_eq!(ids, &ours, "{name}");
                }
                _ => {}
            }
        }
    }

    /// Every value the pages start with can be written and read back.
    #[test]
    fn the_defaults_come_back() {
        let values = config::dialog_values(&crate::dialogs::Dialogs::new());
        for p in all().iter().filter(|p| p.page.is_some()) {
            let was = values.get(&p.key).map(String::as_str);
            let Some(v) = shown(p, was) else {
                panic!("{}.{}: {was:?}", p.section, p.name);
            };
            let back = p.held.stored(&v).unwrap().unwrap();
            assert_eq!(shown(p, Some(&back)), Some(v), "{}.{}", p.section, p.name);
        }
    }

    #[test]
    fn values_are_taken_over() {
        let root = json!({
            "dark_mode": { "mode": "Light", "text": "#aabbcc" },
            "editing": { "caret_width": 3, "caret_blink_rate": 50 },
            "links": { "schemes": ["a://", "b:"] },
            "view": { "minimap": false, "zoom": 2 },
            "tab_bar": { "show": true, "hide": null },
            "languages": {}
        });
        check(&root).unwrap();
        let v = overlay(&root);
        let of = |k: &str| v.get(k).map(String::as_str);
        assert_eq!(
            of("Preferences/Dark Mode/Text/radio:IDC_RADIO_DARKMODE_LIGHTMODE"),
            Some("IDC_RADIO_DARKMODE_LIGHTMODE")
        );
        assert_eq!(
            of("Preferences/Dark Mode/Text/IDD_CUSTOMIZED_COLOR6_STATIC#picker"),
            Some("AABBCC")
        );
        assert_eq!(
            of("Preferences/Editing 1/Select/IDC_WIDTH_COMBO"),
            Some("3")
        );
        assert_eq!(
            of("Preferences/Editing 1/Slider/IDC_CARETBLINKRATE_SLIDER"),
            Some("0")
        );
        assert_eq!(
            of("Preferences/Cloud & Link/Text/IDC_URISCHEMES_EDIT"),
            Some("a:// b:")
        );
        assert_eq!(of("GUIConfig/NotepadEXView/minimap"), Some("no"));
        assert_eq!(of("GUIConfig/ScintillaPrimaryView/zoom"), Some("2"));
        assert_eq!(v.len(), 7);
    }

    #[test]
    fn wrong_values_say_what_is_right() {
        for (root, says) in [
            (
                json!({ "view": { "zoom": 99 } }),
                "\"view.zoom\" must be a number from -10 to 20",
            ),
            (json!({ "view": 1 }), "\"view\" must be an object"),
            (
                json!({ "backup": { "on_save": "often" } }),
                "\"backup.on_save\" must be one of \"none\", \"simple\", \"verbose\"",
            ),
            (
                json!({ "general": { "hide_menu_bar": "yes" } }),
                "true or false",
            ),
        ] {
            let e = check(&root).unwrap_err();
            assert!(e.contains(says), "{e}");
        }
        // half typed into its field: nothing to write
        let port = "Preferences/MCP Server/Text/IDC_MCP_PORT_EDIT";
        assert_eq!(for_file(port, Some("39")), None);
        assert_eq!(
            for_file(port, Some("4000")),
            Some((vec!["mcp_server", "port"], json!(4000)))
        );
    }

    #[test]
    fn a_new_control_has_a_name() {
        assert_eq!(plain("IDC_CHECK_FOO_BAR"), "foo_bar");
        assert_eq!(snake("Margins/Border/Edge"), "margins_border_edge");
        assert_eq!(snake("gitInlineBlame"), "git_inline_blame");
    }
}
