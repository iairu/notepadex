//! The application's dialogs, built from the Notepad++ templates.

use crate::app::App;
use crate::dialog::{self, DialogState, DLU_X, DLU_Y};
use crate::resources;
use crate::scroll_menu::UiExt as _;
use crate::theme::{Mode, Tone};
use egui::{pos2, vec2, Align, Layout, Rect};
use nex_rc::{Control, ControlKind, Dialog};

/// The list of the pages of Preferences.
const PAGE_LIST: &str = "IDC_LIST_DLGTITLE";

/// Preferences categories in Notepad++ order, with their sub-dialogs.
pub const PREFERENCE_PAGES: &[(&str, &str)] = &[
    ("General", "IDD_PREFERENCE_SUB_GENERAL"),
    ("Toolbar", "IDD_PREFERENCE_SUB_TOOLBAR"),
    ("Tab Bar", "IDD_PREFERENCE_SUB_TABBAR"),
    // NotepadEX's own page (not in Notepad++): see window_prefs.rs
    (
        crate::window_prefs::TITLE_BAR,
        "IDD_PREFERENCE_SUB_TITLEBAR",
    ),
    ("Editing 1", "IDD_PREFERENCE_SUB_EDITING"),
    ("Editing 2", "IDD_PREFERENCE_SUB_EDITING2"),
    ("Dark Mode", "IDD_PREFERENCE_SUB_DARKMODE"),
    (
        "Margins/Border/Edge",
        "IDD_PREFERENCE_SUB_MARGING_BORDER_EDGE",
    ),
    ("New Document", "IDD_PREFERENCE_SUB_NEWDOCUMENT"),
    ("Default Directory", "IDD_PREFERENCE_SUB_DEFAULTDIRECTORY"),
    (
        "Recent Files History",
        "IDD_PREFERENCE_SUB_RECENTFILESHISTORY",
    ),
    ("File Association", "IDD_REGEXT_BOX"),
    ("Language", "IDD_PREFERENCE_SUB_LANGUAGE"),
    ("Indentation", "IDD_PREFERENCE_SUB_INDENTATION"),
    ("Highlighting", "IDD_PREFERENCE_SUB_HIGHLIGHTING"),
    ("Print", "IDD_PREFERENCE_SUB_PRINT"),
    ("Searching", "IDD_PREFERENCE_SUB_SEARCHING"),
    ("Backup", "IDD_PREFERENCE_SUB_BACKUP"),
    ("Auto-Completion", "IDD_PREFERENCE_SUB_AUTOCOMPLETION"),
    ("Multi-Instance & Date", "IDD_PREFERENCE_SUB_MULTIINSTANCE"),
    ("Delimiter", "IDD_PREFERENCE_SUB_DELIMITER"),
    ("Performance", "IDD_PREFERENCE_SUB_PERFORMANCE"),
    ("Cloud & Link", "IDD_PREFERENCE_SUB_CLOUD_LINK"),
    ("Search Engine", "IDD_PREFERENCE_SUB_SEARCHENGINE"),
    // NotepadEX's own page (not in Notepad++): see mcp/mod.rs
    (crate::mcp::PAGE, "IDD_PREFERENCE_SUB_MCP"),
    // NotepadEX's own page (not in Notepad++): see
    // agent/prefs_page.rs
    (crate::agent::PAGE, "IDD_PREFERENCE_SUB_AGENT"),
    // NotepadEX's own page (not in Notepad++): see integrations.rs
    (crate::integrations::PAGE, "IDD_PREFERENCE_SUB_INTEGRATIONS"),
    // NotepadEX's own page (not in Notepad++): see keymap.rs
    (crate::keymap::PAGE, "IDD_PREFERENCE_SUB_KEYMAP"),
    // NotepadEX's own page (not in Notepad++): see font_prefs.rs
    (crate::font_prefs::PAGE, "IDD_PREFERENCE_SUB_FONTS"),
    // NotepadEX's own page (not in Notepad++): see backdrop.rs
    (crate::backdrop::PAGE, "IDD_PREFERENCE_SUB_BACKDROP"),
    // NotepadEX's own page (not in Notepad++): see gpu/mod.rs
    (crate::gpu::PAGE, "IDD_PREFERENCE_SUB_GRAPHICS"),
    ("MISC.", "IDD_PREFERENCE_SUB_MISC"),
];

/// One line of text for a control's caption.
pub fn caption(text: &str) -> String {
    let text = nex_rc::strip_mnemonic(text);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.trim_matches(':').trim().to_string()
}

/// The static text that labels a control without a caption of its own:
/// the nearest one on the same row to the left, else right above, else
/// to the right. Single letters and numbers ("S", "F", "0") are scale
/// marks, not labels.
fn label_for(dlg: &Dialog, c: &Control) -> Option<String> {
    let texts = || {
        dlg.controls.iter().filter(|t| {
            t.kind == ControlKind::Text
                && caption(&t.text)
                    .chars()
                    .filter(|ch| ch.is_alphabetic())
                    .count()
                    >= 2
        })
    };
    let same_row = |t: &&Control| t.y < c.y + c.h.min(14) && c.y < t.y + t.h;
    let left = texts()
        .filter(same_row)
        .filter(|t| t.x < c.x)
        .min_by_key(|t| c.x - t.x);
    let above = texts()
        .filter(|t| t.y < c.y && c.y - (t.y + t.h) <= 6 && t.x < c.x + c.w && c.x < t.x + t.w)
        .min_by_key(|t| c.y - t.y);
    let right = texts()
        .filter(same_row)
        .filter(|t| t.x >= c.x + c.w)
        .min_by_key(|t| t.x - c.x);
    left.or(above).or(right).map(|t| caption(&t.text))
}

/// Names for the controls whose meaning the template only shows by
/// position ("..." buttons, arrows, fields between two texts).
const SETTING_NAMES: &[(&str, &str)] = &[
    ("IDC_CARETBLINKRATE_SLIDER", "Blink rate"),
    ("IDC_BORDERWIDTH_SLIDER", "Width"),
    (
        "IDC_BUTTON_LAUNCHSTYLECONF_CRLF",
        "Custom Color: Style Configurator",
    ),
    ("IDC_BUTTON_NPC_NOTE", "Abbreviation: Note"),
    (
        "IDC_BUTTON_NPC_LAUNCHSTYLECONF",
        "Custom Color: Style Configurator",
    ),
    (
        "IDC_OPENSAVEDIR_ALWAYSON_RADIO",
        "Always use this directory",
    ),
    (
        "IDC_OPENSAVEDIR_ALWAYSON_EDIT",
        "Always use this directory: Path",
    ),
    (
        "IDD_OPENSAVEDIR_ALWAYSON_BROWSE_BUTTON",
        "Always use this directory: Browse",
    ),
    (
        "IDC_EDIT_CUSTOMIZELENGTHVAL",
        "Customize Maximum Length: Value",
    ),
    (
        "IDC_REGEXT_LANGEXT_LIST",
        "Extensions of the selected language",
    ),
    ("IDC_ADDFROMLANGEXT_BUTTON", "Register extension"),
    ("IDC_REMOVEEXT_BUTTON", "Unregister extension"),
    ("IDC_BUTTON_REMOVE", "Disable item"),
    ("IDC_BUTTON_RESTORE", "Enable item"),
    ("IDC_LIST_TABSETTNG", "Language"),
    ("IDC_EDIT_MT", "Top"),
    ("IDC_EDIT_ML", "Left"),
    ("IDC_EDIT_MR", "Right"),
    ("IDC_EDIT_MB", "Bottom"),
    ("IDC_COMBO_HFONTNAME", "Font name"),
    ("IDC_COMBO_HFONTSIZE", "Font size"),
    ("IDC_COMBO_FFONTNAME", "Font name"),
    ("IDC_COMBO_FFONTSIZE", "Font size"),
    ("IDC_EDIT_VIEWPANEL", "Variable settings"),
    (
        "IDC_FILLFINDWHAT_THRESHOLD_EDIT",
        "Max Characters to Auto-Fill Find Field from Selection",
    ),
    ("IDC_AUTOC_CHAR_SLIDER", "From Nth character"),
    ("IDC_MACHEDPAIROPEN_EDIT1", "Matched pair 1: Open"),
    ("IDC_MACHEDPAIRCLOSE_EDIT1", "Matched pair 1: Close"),
    ("IDC_MACHEDPAIROPEN_EDIT2", "Matched pair 2: Open"),
    ("IDC_MACHEDPAIRCLOSE_EDIT2", "Matched pair 2: Close"),
    ("IDC_MACHEDPAIROPEN_EDIT3", "Matched pair 3: Open"),
    ("IDC_MACHEDPAIRCLOSE_EDIT3", "Matched pair 3: Close"),
    ("IDC_WORDCHAR_CUSTOM_EDIT", "Characters to add"),
    ("IDC_EDIT_CLOSEDELIMITER", "Close"),
    ("IDC_CLOUDPATH_EDIT", "Cloud location path"),
    ("IDD_CLOUDPATH_BROWSE_BUTTON", "Cloud location path: Browse"),
    ("IDC_SEARCHENGINE_EDIT", "Custom search engine URL"),
    ("IDD_BACKUPDIR_BROWSE_BUTTON", "Directory: Browse"),
    ("IDC_RADIO_OTHERCP", "Code page"),
    ("IDC_COMBO_OTHERCP", "Code page"),
    ("IDC_COMBO_FILEUPDATECHOICE", "Mode"),
];

/// Every control of every Preferences page that holds a setting: page
/// index, control key and the label "Preferences: Page: Group: Setting".
pub fn preference_settings() -> Vec<(usize, String, String)> {
    let mut out: Vec<(usize, String, String)> = Vec::new();
    for (page, (title, name)) in PREFERENCE_PAGES.iter().enumerate() {
        let dlg = resources::dialog(name);
        for c in &dlg.controls {
            let (kind, toggle) = match c.kind {
                ControlKind::CheckBox | ControlKind::RadioButton => ("", true),
                ControlKind::PushButton | ControlKind::DefPushButton => ("", false),
                ControlKind::Edit => ("field", false),
                ControlKind::ComboBox | ControlKind::ListBox => ("list", false),
                ControlKind::Custom if c.class.eq_ignore_ascii_case("msctls_trackbar32") => {
                    ("slider", false)
                }
                _ => continue,
            };
            if c.not_styles.iter().any(|s| s == "WS_VISIBLE") {
                continue;
            }
            let own = caption(&c.text);
            let key = dialog::key(c);
            let given = SETTING_NAMES.iter().find(|(id, _)| *id == key);
            // "..." and "?" buttons are named by the text next to them
            let own_is_name = own.chars().any(char::is_alphanumeric) || (toggle && !own.is_empty());
            let name = match given {
                Some((_, name)) => name.to_string(),
                None if own_is_name => own,
                None => label_for(dlg, c).unwrap_or_default(),
            };
            // the smallest group box around the control
            let group = dlg
                .controls
                .iter()
                .filter(|g| g.kind == ControlKind::GroupBox && !caption(&g.text).is_empty())
                .filter(|g| {
                    let (cx, cy) = (c.x + c.w / 2, c.y + c.h.min(14) / 2);
                    g.x <= cx && cx < g.x + g.w && g.y <= cy && cy < g.y + g.h
                })
                .min_by_key(|g| g.w * g.h)
                .map(|g| caption(&g.text));
            let mut label = format!("Preferences: {title}");
            if let Some(group) = group.filter(|g| *g != name && g != title) {
                label += &format!(": {group}");
            }
            if !name.is_empty() {
                // "system tray" reads better as "System tray" in a list
                let mut chars = name.chars();
                let first = chars.next().map(|c| c.to_uppercase().to_string());
                label += &format!(": {}{}", first.unwrap_or_default(), chars.as_str());
            }
            if !kind.is_empty() {
                label += &format!(" ({kind})");
            } else if name.is_empty() {
                label += " (button)";
            }
            // tell apart what is still named alike
            let base = label.clone();
            let mut n = 2;
            while out.iter().any(|(_, _, l)| *l == label) {
                label = format!("{base} ({n})");
                n += 1;
            }
            out.push((page, key, label));
        }
    }
    out
}

/// [`preference_settings`] without "Preferences: Page: " in their labels,
/// by page: what the search field of Preferences looks through.
pub fn preference_labels() -> &'static [(usize, String, String)] {
    static LABELS: std::sync::OnceLock<Vec<(usize, String, String)>> = std::sync::OnceLock::new();
    LABELS.get_or_init(|| {
        preference_settings()
            .into_iter()
            .map(|(page, key, label)| {
                let rest = label.splitn(3, ": ").nth(2).unwrap_or(&label).to_string();
                (page, key, rest)
            })
            .collect()
    })
}

/// The label of a control of the page `title`, with its group.
pub fn preference_label(title: &str, id: &str) -> Option<String> {
    let page = PREFERENCE_PAGES.iter().position(|(t, _)| *t == title)?;
    let labels = preference_labels().iter();
    labels
        .filter(|(p, key, _)| *p == page && key == id)
        .map(|(.., label)| label.clone())
        .next()
}

/// The settings of Preferences that match `query` (lower case): every
/// word in the setting's label, its group or its page's name.
fn preference_hits(query: &str) -> Vec<crate::prefs_window::Hit> {
    if query.is_empty() {
        return Vec::new();
    }
    preference_labels()
        .iter()
        .filter(|(page, _, label)| {
            let title = crate::native_lang::title(PREFERENCE_PAGES[*page].0);
            // the page's name alone finds the page, not each of its settings
            !crate::prefs_window::super_matches(&title, query)
                && crate::prefs_window::super_matches(&format!("{title} {label}"), query)
                || crate::prefs_window::super_matches(label, query)
        })
        .map(|(page, key, label)| crate::prefs_window::Hit {
            page: *page,
            key: key.clone(),
            label: label.clone(),
        })
        .collect()
}

/// Light or dark, as chosen on the Dark Mode page; None follows the system.
fn mode_radio(page: &DialogState) -> Option<bool> {
    match page.radio(MODE_RADIOS).as_str() {
        "IDC_RADIO_DARKMODE_DARKMODE" => Some(true),
        "IDC_RADIO_DARKMODE_FOLLOWWINDOWS" => None,
        _ => Some(false),
    }
}

/// Index of "Dark Mode" in [`PREFERENCE_PAGES`] (found by its title, as
/// NotepadEX's own pages shift the others), and the first radio button
/// of its two groups.
fn dark_mode_page() -> usize {
    PREFERENCE_PAGES
        .iter()
        .position(|(t, _)| *t == crate::window_prefs::DARK_MODE)
        .expect("the Dark Mode page")
}
const MODE_RADIOS: &str = "IDC_RADIO_DARKMODE_LIGHTMODE";
const TONE_RADIOS: &str = "IDC_RADIO_DARKMODE_BLACK";

pub const FIND_TABS: &[&str] = &[
    "Find",
    "Replace",
    "Find in Files",
    "Find in Projects",
    "Mark",
];

const FIND_COMMON: &[&str] = &[
    "IDFINDWHAT_STATIC",
    "IDFINDWHAT",
    "IDWHOLEWORD",
    "IDMATCHCASE",
    "IDC_MODE_STATIC",
    "IDNORMAL",
    "IDEXTENDED",
    "IDREGEXP",
    "IDREDOTMATCHNL",
    "IDCANCEL",
    "IDC_TRANSPARENT_CHECK",
    "IDC_TRANSPARENT_GRPBOX",
    "IDC_TRANSPARENT_LOSSFOCUS_RADIO",
    "IDC_TRANSPARENT_ALWAYS_RADIO",
    "IDC_PERCENTAGE_SLIDER",
    "IDD_RESIZE_TOGGLE_BUTTON",
];
const FIND_PER_TAB: &[&[&str]] = &[
    // Find
    &[
        "IDC_BACKWARDDIRECTION",
        "IDWRAP",
        "IDOK",
        "IDC_2_BUTTONS_MODE",
        "IDCCOUNTALL",
        "IDC_FINDALL_CURRENTFILE",
        "IDC_FINDALL_OPENEDFILES",
        "IDC_IN_SELECTION_CHECK",
        "IDC_REPLACEINSELECTION",
        crate::inline_find::HIGHLIGHT_BOX,
    ],
    // Replace
    &[
        "IDC_BACKWARDDIRECTION",
        "IDWRAP",
        "IDOK",
        "IDC_2_BUTTONS_MODE",
        "ID_STATICTEXT_REPLACE",
        "IDREPLACEWITH",
        "IDD_FINDREPLACE_SWAP_BUTTON",
        "IDREPLACE",
        "IDC_REPLACEANDSTOP",
        "IDREPLACEALL",
        "IDC_REPLACE_OPENEDFILES",
        "IDC_CONFIRMREPLACEOPENDOCS",
        "IDC_IN_SELECTION_CHECK",
        "IDC_REPLACEINSELECTION",
        crate::inline_find::HIGHLIGHT_BOX,
    ],
    // Find in Files
    &[
        "ID_STATICTEXT_REPLACE",
        "IDREPLACEWITH",
        "IDD_FINDREPLACE_SWAP_BUTTON",
        "IDD_FINDINFILES_FILTERS_STATIC",
        "IDD_FINDINFILES_FILTERS_COMBO",
        "IDC_FIF_FILTER_TIP_STATIC",
        "IDD_FINDINFILES_DIR_STATIC",
        "IDD_FINDINFILES_DIR_COMBO",
        "IDD_FINDINFILES_BROWSE_BUTTON",
        "IDD_FINDINFILES_SETDIRFROMDOC_BUTTON",
        "IDD_FINDINFILES_RECURSIVE_CHECK",
        "IDD_FINDINFILES_INHIDDENDIR_CHECK",
        "IDD_FINDINFILES_FIND_BUTTON",
        "IDD_FINDINFILES_REPLACEINFILES",
    ],
    // Find in Projects
    &[
        "ID_STATICTEXT_REPLACE",
        "IDREPLACEWITH",
        "IDD_FINDREPLACE_SWAP_BUTTON",
        "IDD_FINDINFILES_FILTERS_STATIC",
        "IDD_FINDINFILES_FILTERS_COMBO",
        "IDC_FIF_FILTER_TIP_STATIC",
        "IDD_FINDINFILES_PROJECT1_CHECK",
        "IDD_FINDINFILES_PROJECT2_CHECK",
        "IDD_FINDINFILES_PROJECT3_CHECK",
        "IDD_FINDINFILES_FIND_BUTTON",
        "IDD_FINDINFILES_REPLACEINPROJECTS",
    ],
    // Mark
    &[
        "IDC_MARKLINE_CHECK",
        "IDC_PURGE_CHECK",
        "IDC_BACKWARDDIRECTION",
        "IDWRAP",
        "IDC_IN_SELECTION_CHECK",
        "IDC_REPLACEINSELECTION",
        "IDCMARKALL",
        "IDC_CLEAR_ALL",
        "IDC_COPY_MARKED_TEXT",
    ],
];

/// Notepad++'s defaults (`NppGUI`) for the Preferences pages whose
/// values the commands read.
fn preference_defaults(page: &str) -> DialogState {
    let mut d = DialogState::default();
    match page {
        "Highlighting" => {
            d.set_checked("IDC_CHECK_MARKALLWHOLEWORDONLY", true);
            d.set_checked("IDC_CHECK_ENABLSMARTHILITE", true);
            d.set_checked("IDC_CHECK_SMARTHILITEWHOLEWORDONLY", true);
            d.set_checked("IDC_CHECK_SMARTHILITEUSEFINDSETTINGS", false);
        }
        // Notepad++'s defaults: function and word completion from the
        // first character, TAB and ENTER insert, hints on input
        "Auto-Completion" => {
            d.set_checked("IDD_AUTOC_ENABLECHECK", true);
            d.texts.insert(
                "radio:IDD_AUTOC_FUNCRADIO".to_string(),
                "IDD_AUTOC_BOTHRADIO".to_string(),
            );
            d.set_checked("IDD_AUTOC_USETAB", true);
            d.set_checked("IDD_AUTOC_USEENTER", true);
            d.set_checked("IDD_FUNC_CHECK", true);
        }
        crate::window_prefs::GENERAL
        | crate::window_prefs::TOOLBAR
        | crate::window_prefs::TAB_BAR
        | crate::window_prefs::DARK_MODE => crate::window_prefs::defaults(page, &mut d),
        _ => {}
    }
    crate::prefs::defaults(page, &mut d);
    crate::file_prefs::defaults(page, &mut d);
    crate::lang_prefs::defaults(page, &mut d);
    d
}

pub struct Dialogs {
    pub preferences_open: bool,
    preferences: DialogState,
    preference_pages: Vec<DialogState>,
    /// The page, and the control on it, something asked to show; for the
    /// looks of Preferences that are sorted otherwise (crate::prefs_styles).
    pub preference_asked: Option<(usize, Option<String>)>,
    pub find_open: bool,
    /// How often it was opened: a search that ends later than that leaves
    /// the dialog as it is.
    pub find_openings: u64,
    pub find_tab: usize,
    pub find: DialogState,
    pub goto_open: bool,
    goto: DialogState,
    /// The About boxes that are open: NotepadEX, Notepad++ and Zed.
    pub about_open: [bool; 5],
    about: [Dialog; 5],
    /// Other dialogs that are open: template name and control values.
    generic: Vec<(String, DialogState)>,
    message: Option<(String, String)>,
    pub run_macro_open: bool,
    run_macro: DialogState,
    pub save_macro_open: bool,
    save_macro: DialogState,
    /// Set when the shortcut dialog saves a Run command (this command line)
    /// rather than the recorded macro.
    save_run_command: Option<String>,
    pub column_editor_open: bool,
    column_editor: DialogState,
}

impl Dialogs {
    pub fn new() -> Self {
        let mut preferences = DialogState::default();
        let titles: Vec<&str> = PREFERENCE_PAGES.iter().map(|(t, _)| *t).collect();
        preferences.set_items("IDC_LIST_DLGTITLE", &titles);

        let mut find = DialogState::default();
        find.set_checked("IDWRAP", true);
        find.set_checked("IDC_CONFIRMREPLACEOPENDOCS", true);
        // the box has no text of its own
        find.set_text(
            "IDC_CONFIRMREPLACEOPENDOCS#tip",
            "Confirm \"Replace All in All Opened Documents\" action",
        );

        let about = About::ALL.map(about_dialog);

        Dialogs {
            preference_asked: None,
            preferences_open: false,
            preferences,
            preference_pages: (0..PREFERENCE_PAGES.len())
                .map(|page| {
                    if let Some(d) = crate::editing_prefs::defaults(PREFERENCE_PAGES[page].0) {
                        d
                    } else {
                        preference_defaults(PREFERENCE_PAGES[page].0)
                    }
                })
                .collect(),
            find_open: false,
            find_openings: 0,
            find_tab: 0,
            find,
            goto_open: false,
            goto: DialogState::default(),
            run_macro_open: false,
            run_macro: {
                let mut s = DialogState::default();
                s.set_text("IDC_M_RUN_TIMES", "1");
                s
            },
            save_macro_open: false,
            save_macro: DialogState::default(),
            save_run_command: None,
            column_editor_open: false,
            column_editor: {
                // Notepad++ starts on "Number to Insert", decimal, with
                // the number fields empty
                let mut s = DialogState::default();
                s.texts.insert(
                    "radio:IDC_COL_TEXT_RADIO".to_string(),
                    "IDC_COL_NUM_RADIO".to_string(),
                );
                s.set_items("IDC_COL_LEADING_COMBO", &["None", "Zeros", "Spaces"]);
                s.set_items("IDC_COL_HEXUC_COMBO", &["a-f", "A-F"]);
                s
            },
            about_open: [false; 5],
            about,
            generic: Vec::new(),
            message: None,
        }
    }

    pub fn message(&mut self, title: impl Into<String>, text: impl Into<String>) {
        self.message = Some((title.into(), text.into()));
    }

    /// A message is shown, or waits to be.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn has_message(&self) -> bool {
        self.message.is_some()
    }

    /// The message, which is then shown no longer.
    #[cfg(test)]
    pub fn take_message(&mut self) -> Option<(String, String)> {
        self.message.take()
    }

    /// The same, below what a message of this title says already.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn message_more(&mut self, title: &str, text: String) {
        match &mut self.message {
            Some((t, shown)) if t == title => {
                shown.push_str("\n\n");
                shown.push_str(&text);
            }
            _ => self.message(title, text),
        }
    }

    /// Edit > Column Editor...
    pub fn open_column_editor(&mut self) {
        self.column_editor_open = true;
        let field = if self.column_editor.radio("IDC_COL_TEXT_RADIO") == "IDC_COL_TEXT_RADIO" {
            "IDC_COL_TEXT_EDIT"
        } else {
            "IDC_COL_INITNUM_EDIT"
        };
        self.column_editor.focus = Some(field.to_string());
    }

    /// Opens a dialog drawn from its template; its behaviour is in
    /// `dialog_ops`. Returns its state, to fill in the fields.
    pub fn open_generic(&mut self, name: &str) -> &mut DialogState {
        let i = match self.generic.iter().position(|(n, _)| n == name) {
            Some(i) => i,
            None => {
                self.generic
                    .push((name.to_string(), DialogState::default()));
                self.generic.len() - 1
            }
        };
        &mut self.generic[i].1
    }

    /// The state of an open template dialog.
    pub fn generic_state(&mut self, name: &str) -> Option<&mut DialogState> {
        self.generic
            .iter_mut()
            .find(|(n, _)| n == name)
            .map(|(_, s)| s)
    }

    pub fn close_generic(&mut self, name: &str) {
        self.generic.retain(|(n, _)| n != name);
    }

    /// Whether `s` is a key of the Find dialog's field, which has the
    /// keyboard: Ctrl+Enter finds backwards there.
    pub fn find_takes(&self, s: &egui::KeyboardShortcut) -> bool {
        let m = s.modifiers;
        self.find_open
            && self.find.text(dialog::FIELD) == "IDFINDWHAT"
            && s.logical_key == egui::Key::Enter
            && (m.ctrl || m.command)
            && !m.alt
    }

    pub fn open_find(&mut self, tab: usize, seed: Option<String>) {
        self.find_open = true;
        self.find_openings += 1;
        self.find_tab = tab;
        self.find.focus = Some("IDFINDWHAT".to_string());
        if let Some(s) = seed.filter(|s| !s.is_empty() && !s.contains(['\n', '\r'])) {
            self.find.set_text("IDFINDWHAT", s);
        }
    }

    /// The values of a Preferences page, by its title in
    /// [`PREFERENCE_PAGES`].
    pub fn preference_page(&self, title: &str) -> &DialogState {
        let page = PREFERENCE_PAGES
            .iter()
            .position(|(t, _)| *t == title)
            .expect("a Preferences page");
        &self.preference_pages[page]
    }

    /// Development hook (NOTEPADEX_PREFS): sets Preferences controls, as
    /// `Page/ID=on|off`, `Page/radio:FIRST=ID`, `Page/sel:ID=n` or
    /// `Page/ID=text`, separated by `;`; `open=Page` opens Preferences there.
    pub fn set_preferences(&mut self, spec: &str) {
        for entry in spec.split(';').filter(|e| !e.trim().is_empty()) {
            // "open=Page": Preferences open on that page
            if let Some(page) = entry.strip_prefix("open=") {
                if let Some(i) = PREFERENCE_PAGES.iter().position(|(t, _)| *t == page) {
                    self.open_preference(i, None, 0.0);
                }
                continue;
            }
            // "search=text": that text in the search field; "reveal=ID":
            // that setting scrolled to and flashed
            if let Some(text) = entry.strip_prefix("search=") {
                self.preferences.set_text("#filter", text);
                continue;
            }
            if let Some(id) = entry.strip_prefix("reveal=") {
                self.preferences.set_text("#reveal", id);
                continue;
            }
            let Some((page, rest)) = entry.split_once('/') else {
                continue;
            };
            let Some((key, value)) = rest.split_once('=') else {
                continue;
            };
            let Some(i) = PREFERENCE_PAGES.iter().position(|(t, _)| *t == page.trim()) else {
                continue;
            };
            let d = &mut self.preference_pages[i];
            if key.starts_with("radio:") {
                d.texts.insert(key.to_string(), value.to_string());
            } else if let Some(id) = key.strip_prefix("sel:") {
                d.selected
                    .insert(id.to_string(), value.parse().unwrap_or(0));
            } else if value == "on" || value == "off" {
                d.set_checked(key, value == "on");
            } else {
                d.set_text(key, value);
            }
        }
    }

    /// Every Preferences page, in [`PREFERENCE_PAGES`] order.
    pub fn preference_pages(&self) -> &[DialogState] {
        &self.preference_pages
    }

    pub fn preference_pages_mut(&mut self) -> &mut [DialogState] {
        &mut self.preference_pages
    }

    pub fn preference_page_mut(&mut self, title: &str) -> &mut DialogState {
        let page = PREFERENCE_PAGES
            .iter()
            .position(|(t, _)| *t == title)
            .expect("a Preferences page");
        &mut self.preference_pages[page]
    }

    /// The title of the Preferences page shown, while they are open.
    pub fn preference_shown(&self) -> Option<&'static str> {
        let page = self.preferences.selected.get("IDC_LIST_DLGTITLE");
        let page = page.copied().unwrap_or(0);
        let shown = self.preferences_open.then(|| PREFERENCE_PAGES.get(page));
        shown.flatten().map(|(title, _)| *title)
    }

    /// Opens Preferences on `page` and points at one of its controls.
    pub fn open_preference(&mut self, page: usize, control: Option<String>, now: f64) {
        self.preferences_open = true;
        self.preference_asked = Some((page, control.clone()));
        self.preferences
            .selected
            .insert(PAGE_LIST.to_string(), page);
        self.preference_pages[page].highlight = control.map(|c| (c, now + 3.0));
    }

    /// The theme chosen on the Dark Mode page. `system_dark` answers
    /// "Follow Windows".
    pub fn theme_mode(&self, system_dark: bool) -> Mode {
        let page = &self.preference_pages[dark_mode_page()];
        if self.high_contrast() {
            // the contrast theme of Windows is light or dark itself
            let system = crate::contrast::follows(page).then(crate::system_prefs::contrast_dark);
            let dark = system.flatten().unwrap_or_else(|| match mode_radio(page) {
                Some(dark) => dark,
                None => system_dark,
            });
            return if dark {
                Mode::Dark(Tone::Black)
            } else {
                Mode::Light
            };
        }
        if !mode_radio(page).unwrap_or(system_dark) {
            return Mode::Light;
        }
        Mode::Dark(match page.radio(TONE_RADIOS).as_str() {
            "IDC_RADIO_DARKMODE_RED" => Tone::Red,
            "IDC_RADIO_DARKMODE_GREEN" => Tone::Green,
            "IDC_RADIO_DARKMODE_BLUE" => Tone::Blue,
            "IDC_RADIO_DARKMODE_PURPLE" => Tone::Purple,
            "IDC_RADIO_DARKMODE_CYAN" => Tone::Cyan,
            "IDC_RADIO_DARKMODE_OLIVE" => Tone::Olive,
            "IDC_RADIO_DARKMODE_CUSTOMIZED" => {
                Tone::Customized(crate::window_prefs::custom_colours(page))
            }
            _ => Tone::Black,
        })
    }

    /// Whether everything is drawn in high contrast.
    pub fn high_contrast(&self) -> bool {
        crate::contrast::wanted(&self.preference_pages[dark_mode_page()])
    }

    /// Picks radio buttons of the Dark Mode page (by identifier).
    pub fn set_theme_radios(&mut self, mode: Option<&str>, tone: Option<&str>) {
        let page = &mut self.preference_pages[dark_mode_page()];
        for (group, value) in [(MODE_RADIOS, mode), (TONE_RADIOS, tone)] {
            if let Some(value) = value {
                page.texts
                    .insert(format!("radio:{group}"), value.to_string());
            }
        }
    }

    /// Macro > Run a Macro Multiple Times...
    pub fn open_run_macro(&mut self, names: &[String]) {
        self.run_macro_open = true;
        let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        self.run_macro.set_items("IDC_MACRO_COMBO", &names);
        let sel = self
            .run_macro
            .selected
            .entry("IDC_MACRO_COMBO".into())
            .or_default();
        *sel = (*sel).min(names.len().saturating_sub(1));
        self.run_macro.focus = Some("IDC_M_RUN_TIMES".to_string());
    }

    /// Macro > Save Current Recorded Macro...: the Shortcut dialog.
    /// Run > Run... > Save...: a name and shortcut for the command line.
    pub fn open_save_run_command(&mut self, command: String) {
        self.open_save_macro();
        self.save_run_command = Some(command);
    }

    pub fn open_save_macro(&mut self) {
        self.save_macro_open = true;
        self.save_run_command = None;
        let mut s = DialogState::default();
        let keys = crate::shortcuts::key_choices();
        let keys: Vec<&str> = keys.iter().map(|s| s.as_str()).collect();
        s.set_items("IDC_KEY_COMBO", &keys);
        s.focus = Some("IDC_NAME_EDIT".to_string());
        self.save_macro = s;
    }

    pub fn open_goto(&mut self) {
        self.goto_open = true;
        self.goto.focus = Some("ID_GOLINE_EDIT".to_string());
    }
}

fn all(_: &Control) -> bool {
    true
}

/// Finds the next match from the selection and selects it.
pub fn find_next(app: &mut App, ctx: &egui::Context, reverse: bool) -> bool {
    crate::find_ops::find_next(app, ctx, reverse)
}

/// The layouts of the Find dialog, one for each tab (NotepadEX's own,
/// resources/notepadex/modern.rc), under the dialog's name.
const FIND_LAYOUTS: [&str; 5] = ["FIND", "REPLACE", "FINDINFILES", "FINDINPROJECTS", "MARK"];

fn find_template(tab: usize) -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<Vec<nex_rc::Dialog>> = std::sync::OnceLock::new();
    let all = T.get_or_init(|| {
        FIND_LAYOUTS
            .iter()
            .map(|l| {
                let name = format!("IDD_FIND_REPLACE_DLG__{l}");
                let mut d = resources::npp()
                    .resources
                    .dialog(&name)
                    .cloned()
                    .unwrap_or_else(|| resources::dialog("IDD_FIND_REPLACE_DLG").clone());
                d.name = "IDD_FIND_REPLACE_DLG".into();
                d
            })
            .collect()
    });
    &all[tab.min(all.len() - 1)]
}

fn show_find(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.find_open {
        return;
    }
    let tab = app.dialogs.find_tab;
    let dlg = find_template(tab);
    // the ▲ ▼ buttons in place of Find Next and Backward direction
    let two_buttons = app.dialogs.find.checked("IDC_2_BUTTONS_MODE") && tab <= 1;
    let compact = app.dialogs.find.checked("#compact");
    let monospace = crate::prefs::searching(app).monospace;
    let searching = crate::find_ops::is_searching(app);
    let highlight = crate::inline_find::highlights_all(app);
    {
        let f = &mut app.dialogs.find;
        f.texts.remove(dialog::FIELD);
        f.set_checked(crate::inline_find::HIGHLIGHT_BOX, highlight);
        // Find All of Find in Files stops the search at work
        if searching {
            f.set_text("IDD_FINDINFILES_FIND_BUTTON#label", "Stop");
        } else {
            f.texts.remove("IDD_FINDINFILES_FIND_BUTTON#label");
        }
        f.set_checked("#monospace", monospace);
        f.set_text("IDC_FINDPREV#label", "▲");
        f.set_text("IDC_FINDNEXT#label", "▼ Find Next");
        f.set_text(
            "IDD_RESIZE_TOGGLE_BUTTON#label",
            if compact { "˅" } else { "˄" },
        );
        if compact {
            f.set_text("#height_dlu", "128");
        } else {
            f.texts.remove("#height_dlu");
        }
        // Transparency: on losing focus (the pointer away) or always
        let see_through = f.checked("IDC_TRANSPARENT_CHECK")
            && (f.radio("IDC_TRANSPARENT_LOSSFOCUS_RADIO") == "IDC_TRANSPARENT_ALWAYS_RADIO"
                || !f.checked("#hovered"));
        let level = f
            .sliders
            .get("IDC_PERCENTAGE_SLIDER")
            .copied()
            .unwrap_or(50.0);
        if see_through {
            f.set_text(
                "#opacity",
                format!("{}", (1.0 - level / 125.0).clamp(0.2, 1.0)),
            );
        } else {
            f.texts.remove("#opacity");
        }
    }
    let visible = move |c: &Control| {
        let id = c.id_name.as_str();
        if two_buttons && matches!(id, "IDOK" | "IDC_BACKWARDDIRECTION") {
            return false;
        }
        if two_buttons && matches!(id, "IDC_FINDPREV" | "IDC_FINDNEXT") {
            return true;
        }
        if compact && c.y > 125 && id != "IDD_RESIZE_TOGGLE_BUTTON" {
            return false;
        }
        FIND_COMMON.contains(&id) || FIND_PER_TAB[tab].contains(&id)
    };
    let mut open = true;
    let mut new_tab = tab;
    let events = dialog::show_window(
        ctx,
        dlg,
        FIND_TABS[tab],
        &mut open,
        &mut app.dialogs.find,
        &visible,
        |ui, origin, dlg| {
            // tab strip across the top of the dialog
            let strip = Rect::from_min_max(
                pos2(origin.x + 8.0, origin.y + 2.0),
                pos2(origin.x + dialog::size_px(dlg).x - 8.0, origin.y + 25.0),
            );
            let labels: Vec<String> = FIND_TABS
                .iter()
                .map(|t| crate::native_lang::title(t).into_owned())
                .collect();
            if let Some(i) = dialog::tabs(ui, strip, &labels, tab, "find_tab") {
                new_tab = i;
            }
        },
    );
    app.dialogs.find_tab = new_tab;
    let now = app.dialogs.find.checked(crate::inline_find::HIGHLIGHT_BOX);
    if now != highlight {
        crate::inline_find::set_highlights_all(app, now);
        ctx.request_repaint();
    }
    if events.submitted.as_deref() == Some("IDFINDWHAT") {
        // Enter in "Find what" is the default button: Find Next
        crate::find_ops::dialog_button(app, ctx, "IDOK");
        app.dialogs.find.focus = Some("IDFINDWHAT".to_string());
    }
    if events.submitted_back.as_deref() == Some("IDFINDWHAT") {
        // Ctrl+Enter: the other way than Enter
        crate::find_ops::dialog_button(app, ctx, "IDC_FINDPREV");
    }
    if events.escape {
        open = false;
    }
    match events.clicked.as_deref() {
        Some("IDCANCEL") => open = false,
        Some(id) if crate::find_ops::dialog_button(app, ctx, id) => {}
        Some(other) => {
            let label = dlg
                .control(other)
                .map(|c| nex_rc::strip_mnemonic(&c.text))
                .unwrap_or_default();
            app.notify(
                ctx,
                format!("\"{}\" is not implemented yet", label.replace('\n', " ")),
            );
        }
        None => {}
    }
    if !open {
        app.dialogs.find_open = false;
        app.tab().view.focus = true;
    }
}

fn show_goto(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.goto_open {
        return;
    }
    let dlg = resources::dialog("IDD_GOLINE");
    let by_offset = app.dialogs.goto.radio("IDC_RADIO_GOTOLINE") == "IDC_RADIO_GOTOOFFSET";
    let (here, last) = {
        let doc = &app.tab().doc;
        if by_offset {
            (doc.sel.caret, doc.len_chars())
        } else {
            (doc.line_of(doc.sel.caret) + 1, doc.len_lines())
        }
    };
    app.dialogs
        .goto
        .set_text("ID_CURRLINE_EDIT", here.to_string());
    // ID_LASTLINE is a static text; show the limit through a patched copy.
    let mut patched = dlg.clone();
    for c in &mut patched.controls {
        if c.id_name == "ID_LASTLINE" {
            c.text = last.to_string();
        }
    }
    let mut open = true;
    let events = dialog::show_window(
        ctx,
        &patched,
        "Go To...",
        &mut open,
        &mut app.dialogs.goto,
        &all,
        |_, _, _| {},
    );
    if events.clicked.as_deref() == Some("IDOK") || events.submitted.is_some() {
        let digits: String = app
            .dialogs
            .goto
            .text("ID_GOLINE_EDIT")
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse::<usize>() {
            let tab = app.tab();
            let pos = if by_offset {
                n.min(tab.doc.len_chars())
            } else {
                tab.doc.line_start(n.max(1) - 1)
            };
            tab.doc.set_caret(pos, false);
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            open = false;
        }
    }
    if events.clicked.as_deref() == Some("IDCANCEL") || events.escape {
        open = false;
    }
    if !open {
        app.dialogs.goto_open = false;
        app.dialogs.goto.set_text("ID_GOLINE_EDIT", "");
        app.tab().view.focus = true;
    }
}

/// A Preferences page's template, with the colour pickers Notepad++ adds
/// to it at run time (`move2CtrlLeft`: 25 px, 5 px left of a text).
pub fn preference_template(name: &str) -> &'static Dialog {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, &'static Dialog>>> = OnceLock::new();
    let pickers: Vec<(String, &str)> = match name {
        "IDD_PREFERENCE_SUB_TOOLBAR" => {
            vec![(
                crate::window_prefs::TOOLBAR_PICKER.to_string(),
                "IDC_STATIC",
            )]
        }
        "IDD_PREFERENCE_SUB_DARKMODE" => crate::theme::CUSTOM_COLOURS
            .iter()
            .map(|(_, label)| (crate::window_prefs::picker(label), *label))
            .collect(),
        _ => return resources::dialog(name),
    };
    let cache = CACHE.get_or_init(Default::default);
    let mut cache = cache.lock().unwrap();
    if let Some(d) = cache.get(name) {
        return d;
    }
    let mut d = resources::dialog(name).clone();
    for (id, next_to) in pickers {
        let Some(t) = d.controls.iter().find(|c| c.id_name == next_to).cloned() else {
            continue;
        };
        let (w, h) = ((25.0 / DLU_X).round() as i32, (25.0 / DLU_Y).round() as i32);
        d.controls.push(nex_rc::Control {
            kind: ControlKind::Custom,
            class: "ColourPicker".into(),
            text: String::new(),
            id_name: id,
            id: 0,
            x: t.x - (5.0 / DLU_X).round() as i32 - w,
            y: t.y + t.h / 2 - h / 2,
            w,
            h,
            styles: Vec::new(),
            not_styles: Vec::new(),
            ex_styles: Vec::new(),
        });
    }
    let d: &'static Dialog = Box::leak(Box::new(d));
    cache.insert(name.to_string(), d);
    d
}

/// Preferences in the look that was chosen.
fn show_preferences(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.preferences_open {
        return;
    }
    if crate::prefs_styles::show(app, ctx) {
        return;
    }
    if app.dialogs.preference_asked.take().is_some() {
        crate::prefs_window::show_page(ctx);
    }
    let page = app
        .dialogs
        .preferences
        .selected
        .get(PAGE_LIST)
        .copied()
        .unwrap_or(0);
    sync_preference_page(app, ctx, page);
    let previews = font_preview(app, ctx, page);
    let (d, gpu) = (&mut app.dialogs, &mut app.gpu);
    // the pages' names in the language of the localization
    let titles: Vec<String> = PREFERENCE_PAGES
        .iter()
        .map(|(t, _)| crate::native_lang::title(t).into_owned())
        .collect();
    d.preferences
        .items
        .insert(PAGE_LIST.to_string(), titles.clone());
    let page_state = &mut d.preference_pages[page];
    let mut open = true;
    let mut drawn = PageDrawn::default();
    let width = crate::prefs_window::narrow_page(ctx);
    let page_height = preference_page_height(ctx, page, page_state, width);
    let query = crate::prefs_window::query(&d.preferences);
    let hits = preference_hits(&query);
    let json_hits = if crate::platform::IS_WEB {
        Vec::new()
    } else {
        crate::settings_json::search(&query)
    };
    // the controls of this page to mark
    let marked: Vec<&str> = hits
        .iter()
        .filter(|h| h.page == page)
        .map(|h| h.key.as_str())
        .collect();
    let outcome = crate::prefs_window::show(
        ctx,
        &mut open,
        &mut d.preferences,
        &titles,
        page_height,
        &hits,
        &json_hits,
        |ui, origin, reveal| {
            drawn = draw_preference_page(
                ui,
                origin,
                page,
                page_state,
                previews.as_ref(),
                &marked,
                reveal,
                width,
            );
            crate::gpu::page(gpu, ui, origin, page, width);
        },
    );
    app.dialogs.preferences_open = open && !outcome.close;
    after_preference_page(app, ctx, page, drawn);
    if outcome.setup {
        crate::setup::open(app, ctx);
    }
    if outcome.list_settings {
        crate::settings_json::list::open(app, ctx);
    }
    if outcome.open_settings_json {
        crate::settings_json::edit_global(app, ctx);
    }
}

/// Before a page of Preferences is drawn: fills its lists, shows what
/// applies and greys out what does not.
pub fn sync_preference_page(app: &mut App, ctx: &egui::Context, page: usize) {
    let system_dark = ctx.system_theme() != Some(egui::Theme::Light);
    // the tones are those of the usual contrast
    let tones = app.dialogs.theme_mode(system_dark) != Mode::Light && !app.dialogs.high_contrast();
    let title = PREFERENCE_PAGES[page].0;
    let page_state = &mut app.dialogs.preference_pages[page];
    if title == crate::window_prefs::GENERAL {
        fill_font_names(page_state, ctx);
        crate::native_lang::fill_combo(page_state);
    }
    if title == crate::font_prefs::PAGE {
        crate::font_prefs::sync_fonts(page_state, &app.syntax.editor_font(), ctx);
    }
    crate::prefs::sync_page(title, page_state);
    crate::file_prefs::update_enabled(page_state, title);
    crate::window_prefs::sync_enabled(title, page_state, tones);
    crate::lang_prefs::sync_page(title, page_state);
}

/// The Fonts page's preview of the editor's font.
pub fn font_preview(
    app: &App,
    ctx: &egui::Context,
    page: usize,
) -> Option<crate::font_preview::Preview> {
    (PREFERENCE_PAGES[page].0 == crate::font_prefs::PAGE).then(|| {
        crate::font_preview::Preview::new(
            ctx,
            &app.syntax,
            &app.theme,
            &app.extensions.store,
            app.settings.font_style,
            app.editor_font_base,
        )
    })
}

/// The template of a page of Preferences; on a phone, arranged in `width`
/// dialog units.
fn page_template(
    ctx: &egui::Context,
    page: usize,
    state: &DialogState,
    width: Option<i32>,
) -> std::borrow::Cow<'static, Dialog> {
    use std::borrow::Cow;
    let (title, name) = PREFERENCE_PAGES[page];
    let whole = match crate::lang_prefs::template(title, state) {
        Some(moved) => Cow::Owned(moved),
        None => Cow::Borrowed(preference_template(name)),
    };
    let Some(width) = width else { return whole };
    // its list is not made of controls: only what is below it is arranged
    if title == crate::gpu::PAGE {
        return Cow::Owned(crate::frame_rate::arrange_page(ctx, &whole, state, width));
    }
    let hidden = crate::lang_prefs::hidden(state);
    let visible = |c: &Control| !hidden.contains(&c.id_name);
    Cow::Owned(crate::narrow::arrange(ctx, &whole, state, &visible, width))
}

pub fn preference_page_height(
    ctx: &egui::Context,
    page: usize,
    state: &DialogState,
    width: Option<i32>,
) -> f32 {
    dialog::size_px(&page_template(ctx, page, state, width)).y
}

/// What was done on a page of Preferences in a frame.
#[derive(Default)]
pub struct PageDrawn {
    events: dialog::DialogEvents,
    /// Dark Mode > Reset's menu: the tone whose colours to take.
    reset_to: Option<Tone>,
}

impl PageDrawn {
    /// As if the control `id` had been changed on its page.
    pub fn changed(id: &str) -> PageDrawn {
        PageDrawn {
            events: dialog::DialogEvents {
                changed: Some(id.to_string()),
                ..Default::default()
            },
            reset_to: None,
        }
    }
}

/// Draws the controls of a page of Preferences, after
/// [`sync_preference_page`]. [`after_preference_page`] does what they ask.
pub fn draw_preference_page(
    ui: &mut egui::Ui,
    origin: egui::Pos2,
    page: usize,
    state: &mut DialogState,
    preview: Option<&crate::font_preview::Preview>,
    marked: &[&str],
    reveal: Option<&crate::prefs_window::Reveal>,
    width: Option<i32>,
) -> PageDrawn {
    let title = PREFERENCE_PAGES[page].0;
    let sub = &*page_template(ui.ctx(), page, state, width);
    let hidden = crate::lang_prefs::hidden(state);
    let visible =
        |c: &Control| !hidden.contains(&c.id_name) && (width.is_none() || crate::narrow::placed(c));
    let events = dialog::show_controls(ui, sub, origin, state, &visible);
    if let Some(p) = preview {
        p.show(ui, sub, origin);
    }
    mark_settings(ui, sub, origin, marked, reveal, &visible);
    let reset_to = (title == crate::window_prefs::DARK_MODE)
        .then(|| reset_menu(ui, sub, origin, state))
        .flatten();
    PageDrawn { events, reset_to }
}

/// Does what the buttons and changed controls of a page ask for.
pub fn after_preference_page(app: &mut App, ctx: &egui::Context, page: usize, drawn: PageDrawn) {
    let title = PREFERENCE_PAGES[page].0;
    let PageDrawn {
        events: page_events,
        mut reset_to,
    } = drawn;
    let page_state = &mut app.dialogs.preference_pages[page];
    match title {
        crate::window_prefs::DARK_MODE => {
            // Reset: the black tone's colours; its menu: another tone's
            if page_events.clicked.as_deref() == Some("IDD_CUSTOMIZED_RESET_BUTTON") {
                reset_to = Some(Tone::Black);
            }
            if let Some(tone) = reset_to {
                crate::window_prefs::set_custom_colours(page_state, tone.colours());
            }
        }
        crate::window_prefs::TOOLBAR
            if page_events.clicked.as_deref() == Some("IDC_TOOLBAR_CUSTOMIZE_BUTTON") =>
        {
            app.bar.window.open = true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        "Backup" if page_events.clicked.as_deref() == Some(crate::master_password::BUTTON) => {
            // its window is in the main one, which this one may cover
            app.master_password.open();
            app.dialogs.preferences_open = false;
        }
        crate::window_prefs::GENERAL
            if page_events.changed.as_deref() == Some("IDC_COMBO_DIALOG_FONT_NAME") =>
        {
            let name = crate::font_prefs::picked(page_state, crate::window_prefs::FONT_LIST);
            page_state.set_text(crate::window_prefs::FONT_CHOSEN, name);
        }
        _ => {}
    }
    if title == crate::window_prefs::GENERAL
        && page_events.changed.as_deref() == Some(crate::native_lang::COMBO)
    {
        if let Some(file) = crate::native_lang::chosen(&app.dialogs.preference_pages()[page]) {
            app.localization = file.to_string();
            crate::native_lang::set(Some(file));
        }
    }
    crate::lang_prefs::page_events(app, title, &page_events);
    if !crate::editing_prefs::handle(app, ctx, title, &page_events) {
        crate::prefs::page_events(app, ctx, title, &page_events);
    }
    crate::file_prefs::page_event(app, title, &page_events);
}

/// Marks the controls of the page that match the search (`marked`), and
/// scrolls to the one revealed and flashes it.
fn mark_settings(
    ui: &mut egui::Ui,
    sub: &Dialog,
    origin: egui::Pos2,
    marked: &[&str],
    reveal: Option<&crate::prefs_window::Reveal>,
    visible: &dyn Fn(&Control) -> bool,
) {
    let now = ui.input(|i| i.time);
    for c in sub.controls.iter().filter(|c| visible(c)) {
        let key = dialog::key(c);
        let revealed = reveal.filter(|r| r.key == key);
        if revealed.is_none() && !marked.contains(&key.as_str()) {
            continue;
        }
        let mut rect = Rect::from_min_size(
            origin + vec2((c.x as f32 * DLU_X).round(), (c.y as f32 * DLU_Y).round()),
            vec2((c.w as f32 * DLU_X).round(), (c.h as f32 * DLU_Y).round()),
        );
        // a drop-down list's height in the template is its open list's
        if c.kind == ControlKind::ComboBox {
            rect.set_height((13.0 * DLU_Y).round());
        }
        let flash = match revealed {
            Some(r) => {
                if r.scroll {
                    ui.scroll_to_rect(rect, Some(Align::Center));
                }
                if crate::motion::off() {
                    crate::prefs_window::mark(ui, rect, 1.0);
                    continue;
                }
                let t = ((now - r.since) / crate::prefs_window::FLASH_SECS).clamp(0.0, 1.0);
                // two pulses that fade out
                ((1.0 - t) * (0.5 + 0.5 * (t * std::f64::consts::TAU * 2.0).cos())) as f32
            }
            None => 0.0,
        };
        crate::prefs_window::mark(ui, rect, flash);
    }
}

/// The arrow of the Reset split button: a menu of the tones whose colours
/// to start from.
fn reset_menu(
    ui: &mut egui::Ui,
    sub: &Dialog,
    origin: egui::Pos2,
    state: &DialogState,
) -> Option<Tone> {
    let button = sub
        .controls
        .iter()
        .find(|c| c.id_name == "IDD_CUSTOMIZED_RESET_BUTTON")?;
    let r = Rect::from_min_size(
        origin
            + vec2(
                (button.x as f32 * DLU_X).round(),
                (button.y as f32 * DLU_Y).round(),
            ),
        vec2(
            (button.w as f32 * DLU_X).round(),
            (button.h as f32 * DLU_Y).round(),
        ),
    );
    let arrow = Rect::from_min_max(pos2(r.right() - 16.0, r.top()), r.max);
    let enabled = !state.checked("IDD_CUSTOMIZED_RESET_BUTTON#disabled");
    let mut picked = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(arrow), |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().button_padding = vec2(2.0, 0.0);
            ui.scroll_menu_button("⏷", |ui| {
                for (label, tone) in [
                    ("Black", Tone::Black),
                    ("Red", Tone::Red),
                    ("Green", Tone::Green),
                    ("Blue", Tone::Blue),
                    ("Purple", Tone::Purple),
                    ("Cyan", Tone::Cyan),
                    ("Olive", Tone::Olive),
                ] {
                    if ui.button(label).clicked() {
                        picked = Some(tone);
                    }
                }
            });
        });
    });
    picked
}

/// General > Dialog Font > Name: the built-in font, then those installed,
/// once they are known; the chosen one selected.
fn fill_font_names(page: &mut DialogState, ctx: &egui::Context) {
    let chosen = page.text(crate::window_prefs::FONT_CHOSEN).to_string();
    crate::font_prefs::fill(page, crate::window_prefs::FONT_LIST, &chosen, ctx);
}

fn show_generic(app: &mut App, ctx: &egui::Context) {
    let names: Vec<String> = app.dialogs.generic.iter().map(|(n, _)| n.clone()).collect();
    for name in names {
        let Some(mut state) = app.dialogs.generic_state(&name).map(std::mem::take) else {
            continue;
        };
        let dlg = crate::dialog_ops::template(&name).unwrap_or_else(|| resources::dialog(&name));
        let hidden = crate::dialog_ops::hidden(&name, &state);
        let visible = |c: &Control| !hidden.contains(&c.id_name);
        let mut open = true;
        let title = crate::dialog_ops::title(&name, &state).unwrap_or_else(|| {
            if dlg.caption.is_empty() {
                name.clone()
            } else {
                dlg.caption.clone()
            }
        });
        let mut events = dialog::show_window(
            ctx,
            dlg,
            &title,
            &mut open,
            &mut state,
            &visible,
            |_, _, _| {},
        );
        // Escape in the dialog's own window is Cancel, as in Notepad++
        if events.escape && events.clicked.is_none() {
            events.clicked = Some("IDCANCEL".to_string());
        }
        let handled = crate::dialog_ops::handle(app, ctx, &name, &mut state, &events);
        if !handled
            && matches!(
                events.clicked.as_deref(),
                Some("IDCANCEL" | "IDOK" | "IDCLOSE")
            )
        {
            open = false;
        }
        if events.clicked.as_deref() == Some("IDCANCEL") {
            open = false;
        }
        match app.dialogs.generic_state(&name) {
            Some(slot) if open => *slot = state,
            _ => {
                app.dialogs.close_generic(&name);
                crate::dialog_ops::closed(app, &name);
            }
        }
    }
}

// ----- About boxes ------------------------------------------------------------

/// The About boxes of the ? menu: NotepadEX itself, the two projects it
/// derives from, and UMLet, which its diagrams follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    NotepadEx = 0,
    NotepadPlusPlus = 1,
    Zed = 2,
    Umlet = 3,
    Diagrams = 4,
}

impl About {
    const ALL: [About; 5] = [
        About::NotepadEx,
        About::NotepadPlusPlus,
        About::Zed,
        About::Umlet,
        About::Diagrams,
    ];
}

pub const NOTEPAD_PLUS_PLUS_HOME: &str = "https://notepad-plus-plus.org/";
pub const ZED_HOME: &str = "https://zed.dev/";
pub const UMLET_HOME: &str = "https://www.umlet.com/";
pub const EXCALIDRAW_HOME: &str = "https://excalidraw.com/";

pub struct AboutPage {
    pub title: &'static str,
    /// Name and version, where Notepad++ shows "Notepad++ v8.9.9.1".
    pub name: String,
    pub home: &'static str,
    /// Title of the licence frame.
    pub licence_title: &'static str,
    pub licence: String,
}

pub fn about_page(which: About) -> AboutPage {
    let app = crate::app::APP_NAME;
    match which {
        About::NotepadEx => AboutPage {
            title: "About NotepadEX",
            name: format!("{app} v{}", env!("CARGO_PKG_VERSION")),
            home: crate::view_ops::HOME_PAGE,
            licence_title: "GNU General Public Licence",
            licence: format!(
                "{app} is a derivative work of Notepad++ (by Don HO and \
                 contributors) and of Zed (by Zed Industries), recreated in Rust. \
                 See ? > About Notepad++ and ? > About Zed. Its diagrams are \
                 inspired by UMLet, Excalidraw and draw.io: see ? > About UMLet \
                 and ? > About Excalidraw and draw.io.\r\n\r\n\
                 This program is free software; you can redistribute it and/or \
                 modify it under the terms of the GNU General Public License as \
                 published by the Free Software Foundation; either version 3 of \
                 the License, or (at your option) any later version.\r\n\r\n\
                 This program is distributed in the hope that it will be useful, \
                 but WITHOUT ANY WARRANTY; without even the implied warranty of \
                 MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU \
                 General Public License for more details: \
                 https://www.gnu.org/licenses/gpl-3.0.html\r\n\r\n\
                 Source code: {}",
                crate::view_ops::PROJECT_PAGE
            ),
        },
        About::NotepadPlusPlus => AboutPage {
            title: "About Notepad++",
            name: resources::npp()
                .defines
                .string("NOTEPAD_PLUS_VERSION")
                .unwrap_or_else(|| "Notepad++".into()),
            home: NOTEPAD_PLUS_PLUS_HOME,
            licence_title: "GNU General Public Licence",
            licence: format!(
                "{app} derives from Notepad++: its menus, dialogs, commands, \
                 settings, themes and language definitions are those of \
                 Notepad++, whose resources {app} is built from.\r\n\r\n\
                 Notepad++ is Copyright (C) Don HO and the Notepad++ \
                 contributors. Notepad++ is free software; you may redistribute \
                 and/or modify it under the terms of the GNU General Public \
                 License as published by the Free Software Foundation; version 3, \
                 with the clarifications and exceptions of its COPYING file.\r\n\r\n\
                 It is distributed in the hope that it will be useful, but \
                 WITHOUT ANY WARRANTY; without even the implied warranty of \
                 MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.\r\n\r\n\
                 Source code: https://github.com/notepad-plus-plus/notepad-plus-plus"
            ),
        },
        About::Zed => AboutPage {
            title: "About Zed",
            name: "Zed (zedex fork)".into(),
            home: ZED_HOME,
            licence_title: "GNU GPL v3 and Apache License 2.0",
            licence: format!(
                "{app} derives from Zed: its text buffer, rope and undo history \
                 come from the editing core of zedex (a fork of Zed), as do its \
                 Tree-sitter grammars and queries and its extension format.\r\n\r\n\
                 Zed is Copyright (C) Zed Industries, Inc. and the Zed \
                 contributors. Its editor crates (text, rope, language, editor \
                 and most others) are licensed under the GNU General Public \
                 License, version 3 or (at your option) any later version; GPUI, \
                 sum_tree and other library crates under the Apache License, \
                 Version 2.0; Zed's collaboration server under the GNU Affero \
                 General Public License v3. Each crate's Cargo.toml names its \
                 licence.\r\n\r\n\
                 Zed is distributed WITHOUT ANY WARRANTY; without even the implied \
                 warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.\r\n\r\n\
                 Source code: https://github.com/zed-industries/zed and \
                 https://github.com/iairu/zedex"
            ),
        },
        About::Umlet => AboutPage {
            title: "About UMLet",
            name: "UMLet".into(),
            home: UMLET_HOME,
            licence_title: "GNU General Public Licence",
            licence: format!(
                "UMLet is the inspiration for {app}'s diagrams: the palettes of \
                 elements, describing an element in plain text, and the .uxf \
                 files, which both programs open. The code that reads, draws and \
                 edits them in {app} is its own; none of UMLet's is in it.\r\n\r\n\
                 UMLet, 2001+, GNU GPL 3.0.\r\n\
                 Developed by M. Auer and A. Fuernweger. Former developers: \
                 T. Bretterbauer, J. Th\u{f6}ndel, E. Bl\u{fc}melhuber, J. Poelz, \
                 L. Meyer and T. Tschurtschenthaler.\r\n\r\n\
                 UMLet is free software under the GNU General Public License, \
                 version 3. It is distributed WITHOUT ANY WARRANTY; without even \
                 the implied warranty of MERCHANTABILITY or FITNESS FOR A \
                 PARTICULAR PURPOSE.\r\n\r\n\
                 Source code: https://github.com/umlet/umlet"
            ),
        },
        About::Diagrams => AboutPage {
            title: "About Excalidraw and draw.io",
            name: "Excalidraw, draw.io".into(),
            home: EXCALIDRAW_HOME,
            licence_title: "MIT License, Apache License 2.0",
            licence: format!(
                "{app} opens, draws and saves the files of Excalidraw and of \
                 draw.io with code of its own in Rust. The parts that make a \
                 drawing look as it does there are ported from the projects \
                 below. {app} is not affiliated with them or endorsed by them.\r\n\r\n\
                 Excalidraw, Copyright (c) 2020 Excalidraw, MIT License. \
                 https://github.com/excalidraw/excalidraw\r\n\r\n\
                 Rough.js, Copyright (c) 2019 Preet Shihn, MIT License. \
                 https://github.com/rough-stuff/rough\r\n\r\n\
                 perfect-freehand, Copyright (c) 2021 Stephen Ruiz Ltd, MIT \
                 License. https://github.com/steveruizok/perfect-freehand\r\n\r\n\
                 Excalifont, the font of hand-drawn text, by Excalidraw, SIL \
                 Open Font License 1.1.\r\n\r\n\
                 draw.io and mxGraph, Copyright (c) 2006-2020 JGraph Ltd and \
                 2020-2025 JGraph Holdings Ltd, Apache License, Version 2.0. \
                 https://github.com/jgraph/drawio. Its icon libraries, \
                 stencils and templates are not part of {app}.\r\n\r\n\
                 The full licences are in {app}'s source code, in \
                 crates/nex-diagram: {}\r\n\r\n{}",
                crate::view_ops::PROJECT_PAGE,
                // the notice of the three MIT projects
                include_str!("../../nex-diagram/LICENSE-excalidraw.txt")
                    .split_once("Permission is")
                    .map(|(_, l)| format!("MIT License: Permission is{l}"))
                    .unwrap_or_default()
            ),
        },
    }
}

/// The About box template, with the name, version and home page of
/// `which`. The home address is a link.
fn about_dialog(which: About) -> Dialog {
    let page = about_page(which);
    let mut d = resources::dialog("IDD_ABOUTBOX").clone();
    d.name = format!("{}#{}", d.name, which as usize);
    let version = resources::npp()
        .defines
        .string("NOTEPAD_PLUS_VERSION")
        .map(|v| resources::rebrand_text(&v));
    for c in &mut d.controls {
        if Some(&c.text) == version.as_ref() {
            c.text = page.name.clone();
        } else if c.id_name == "IDC_HOME_ADDR" {
            c.text = page.home.to_string();
            c.styles.push("SS_NOTIFY".into());
        } else if c.kind == ControlKind::GroupBox {
            c.text = page.licence_title.to_string();
        }
    }
    d
}

fn show_about(app: &mut App, ctx: &egui::Context) {
    for which in About::ALL {
        let i = which as usize;
        if !app.dialogs.about_open[i] {
            continue;
        }
        let page = about_page(which);
        let mut open = true;
        let mut state = DialogState::default();
        if which == About::NotepadEx {
            state.set_text(
                "IDC_BUILD_DATETIME",
                crate::said!("Version {}", env!("CARGO_PKG_VERSION")),
            );
            let bits = if cfg!(target_pointer_width = "64") {
                "(64-bit)"
            } else {
                "(32-bit)"
            };
            state.set_text("IDC_VERSION_BIT", bits);
        } else {
            state.set_text("IDC_VERSION_BIT", " ");
            state.visibility.insert("IDC_BUILD_DATETIME".into(), false);
        }
        state.set_text("IDC_LICENCE_EDIT", page.licence.clone());
        let events = dialog::show_window(
            ctx,
            &app.dialogs.about[i],
            page.title,
            &mut open,
            &mut state,
            &all,
            |_, _, _| {},
        );
        match events.clicked.as_deref() {
            Some("IDC_HOME_ADDR") => {
                if let Err(e) = crate::platform::open_url(ctx, page.home) {
                    app.notify(ctx, format!("{}: {e}", page.home));
                }
            }
            Some(_) => open = false,
            None => open &= !events.escape,
        }
        app.dialogs.about_open[i] = open;
    }
}

fn show_message(app: &mut App, ctx: &egui::Context) {
    let Some((title, text)) = &app.dialogs.message else {
        return;
    };
    let shown = |t: &str| crate::native_lang::ui(t).into_owned();
    let (title, text) = (shown(title), shown(text));
    let mut close = false;
    let native = crate::os_window::native(ctx);
    let body = |ui: &mut egui::Ui, close: &mut bool| {
        ui.set_min_width(crate::narrow::width(ui.ctx(), 300.0));
        if !native {
            ui.heading(&title);
            ui.add_space(8.0);
        }
        // screen readers: the message with the title as the box opens
        if !native {
            crate::a11y::dialog(ui, &title, true);
        }
        crate::a11y::describe_dialog(ui, &text, native);
        ui.label(&text);
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_sized([75.0, 22.0], egui::Button::new("OK"))
                .clicked()
            {
                *close = true;
            }
        });
    };
    if native {
        // a message box: modal, in a window of its own with the title
        let style = ctx.global_style();
        let frame = egui::Frame::central_panel(&style)
            .fill(style.visuals.window_fill)
            .inner_margin(14);
        let mut spec =
            crate::os_window::Spec::new("message-box", title.clone(), egui::vec2(340.0, 90.0));
        spec.modal = true;
        spec.auto_height = true;
        let mut open = true;
        let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 340.0));
            body(ui, &mut close);
            // Enter is OK, as in a Windows message box
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                close = true;
            }
        });
        close |= !open || shown.escape;
    } else {
        crate::a11y::modal(ctx, egui::Id::unique("message_box"), |ui| {
            body(ui, &mut close)
        });
        close |= ctx.input(|i| i.key_pressed(egui::Key::Escape));
    }
    if close {
        app.dialogs.message = None;
    }
}

fn show_run_macro(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.run_macro_open {
        return;
    }
    let dlg = resources::dialog("IDD_RUN_MACRO_DLG");
    let mut open = true;
    let events = dialog::show_window(
        ctx,
        dlg,
        &dlg.caption,
        &mut open,
        &mut app.dialogs.run_macro,
        &all,
        |_, _, _| {},
    );
    let state = &app.dialogs.run_macro;
    if events.clicked.as_deref() == Some("IDOK") || events.submitted.is_some() {
        let index = state.selected.get("IDC_MACRO_COMBO").copied().unwrap_or(0);
        let times = if state.radio("IDC_M_RUN_MULTI") == "IDC_M_RUN_EOF" {
            crate::macros::Times::UntilEnd
        } else {
            let n = state.text("IDC_M_RUN_TIMES").trim().parse().unwrap_or(1);
            crate::macros::Times::Count(n)
        };
        open = false;
        app.run_macro(ctx, index, times);
    }
    if events.clicked.as_deref() == Some("IDCANCEL") || events.escape {
        open = false;
    }
    if !open {
        app.dialogs.run_macro_open = false;
        app.tab().view.focus = true;
    }
}

fn show_save_macro(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.save_macro_open {
        return;
    }
    let dlg = crate::shortcuts::press::save_template();
    let mut open = true;
    // the two warnings share a place and show only when they apply
    let visible = |c: &Control| {
        !matches!(
            c.id_name.as_str(),
            "IDC_WARNING_STATIC" | "IDC_CONFLICT_STATIC"
        )
    };
    let events = dialog::show_window(
        ctx,
        dlg,
        &dlg.caption,
        &mut open,
        &mut app.dialogs.save_macro,
        &visible,
        |_, _, _| {},
    );
    if events.clicked.as_deref() == Some("IDOK") || events.submitted.is_some() {
        let s = &app.dialogs.save_macro;
        let name = s.text("IDC_NAME_EDIT").trim().to_string();
        if name.is_empty() {
            app.notify(ctx, "Save Macro: give the macro a name");
        } else {
            let key_index = s.selected.get("IDC_KEY_COMBO").copied().unwrap_or(0);
            let key_name = s.items["IDC_KEY_COMBO"][key_index].clone();
            let (ctrl, alt, shift) = (
                s.checked("IDC_CTRL_CHECK"),
                s.checked("IDC_ALT_CHECK"),
                s.checked("IDC_SHIFT_CHECK"),
            );
            let key = crate::shortcuts::key_by_name(&key_name).map(|k| {
                egui::KeyboardShortcut::new(crate::shortcuts::modifiers(ctrl, alt, shift), k)
            });
            if let Some(command) = app.dialogs.save_run_command.take() {
                crate::dialog_ops::add_user_command(app, name, command, key);
            } else {
                let id = crate::macros::ID_MACRO + app.macros.saved.len() as i32;
                app.macros.saved.push((name, app.macros.current.clone()));
                crate::shortcuts::set_key(app, id, key);
                crate::shortcuts::save(app);
            }
            open = false;
        }
    }
    if events.clicked.as_deref() == Some("IDCANCEL") || events.escape {
        open = false;
    }
    if !open {
        app.dialogs.save_macro_open = false;
        app.tab().view.focus = true;
    }
}

/// What the Column Editor's fields ask for, or the field that is wrong.
fn column_insert(s: &DialogState) -> Result<crate::editor::ColumnInsert, &'static str> {
    use crate::editor::{ColumnInsert, Leading};
    if s.radio("IDC_COL_TEXT_RADIO") == "IDC_COL_TEXT_RADIO" {
        return Ok(ColumnInsert::Text(s.text("IDC_COL_TEXT_EDIT").to_string()));
    }
    let base = match s.radio("IDC_COL_DEC_RADIO").as_str() {
        "IDC_COL_HEX_RADIO" => 16,
        "IDC_COL_OCT_RADIO" => 8,
        "IDC_COL_BIN_RADIO" => 2,
        _ => 10,
    };
    let num = |id: &'static str| u64::from_str_radix(s.text(id).trim(), base).map_err(|_| id);
    let lead = match s
        .selected
        .get("IDC_COL_LEADING_COMBO")
        .copied()
        .unwrap_or(0)
    {
        1 => Leading::Zeros,
        2 => Leading::Spaces,
        _ => Leading::None,
    };
    Ok(ColumnInsert::Numbers {
        initial: num("IDC_COL_INITNUM_EDIT")?,
        step: num("IDC_COL_INCREASENUM_EDIT")?,
        repeat: num("IDC_COL_REPEATNUM_EDIT")?,
        base,
        upper: s.selected.get("IDC_COL_HEXUC_COMBO").copied() == Some(1),
        lead,
    })
}

fn show_column_editor(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.column_editor_open {
        return;
    }
    let dlg = resources::dialog("IDD_COLUMNEDIT");
    let mut open = true;
    let events = dialog::show_window(
        ctx,
        dlg,
        &dlg.caption,
        &mut open,
        &mut app.dialogs.column_editor,
        &all,
        |_, _, _| {},
    );
    if events.clicked.as_deref() == Some("IDOK") || events.submitted.is_some() {
        match column_insert(&app.dialogs.column_editor) {
            Ok(what) => {
                let tab_width = crate::lang_prefs::active_tab_width(app).max(1);
                let tab = app.tab();
                if tab.view.read_only {
                    app.notify(ctx, "The document is read-only");
                } else {
                    crate::editor::column_insert(&mut tab.doc, &mut tab.view, &what, tab_width);
                    tab.view.reveal_caret = true;
                }
                open = false;
            }
            Err(field) => {
                // Notepad++ flashes the field that holds no number
                let now = ctx.input(|i| i.time);
                let editor = &mut app.dialogs.column_editor;
                editor.highlight = Some((field.to_string(), now + 1.5));
                editor.focus = Some(field.to_string());
            }
        }
    }
    if events.clicked.as_deref() == Some("IDCANCEL") || events.escape {
        open = false;
    }
    if !open {
        app.dialogs.column_editor_open = false;
        app.tab().view.focus = true;
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    show_column_editor(app, ctx);
    show_run_macro(app, ctx);
    show_save_macro(app, ctx);
    show_find(app, ctx);
    show_goto(app, ctx);
    show_preferences(app, ctx);
    show_about(app, ctx);
    show_generic(app, ctx);
    show_message(app, ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On each tab of the Find dialog the controls it shows do not overlap
    /// and are inside the dialog; the fold hides Search Mode and
    /// Transparency but not the button that unfolds it.
    #[test]
    fn find_tabs_do_not_overlap() {
        for (tab, per_tab) in FIND_PER_TAB.iter().enumerate() {
            let d = find_template(tab);
            assert_eq!(d.name, "IDD_FIND_REPLACE_DLG");
            let shown: Vec<&Control> = d
                .controls
                .iter()
                .filter(|c| c.kind != nex_rc::ControlKind::GroupBox)
                .filter(|c| {
                    let id = c.id_name.as_str();
                    FIND_COMMON.contains(&id) || per_tab.contains(&id)
                })
                .collect();
            let rect = |c: &Control| {
                let h = if c.kind == nex_rc::ControlKind::ComboBox {
                    12
                } else {
                    c.h
                };
                (c.x, c.y, c.x + c.w, c.y + h)
            };
            for (i, a) in shown.iter().enumerate() {
                let (ax0, ay0, ax1, ay1) = rect(a);
                assert!(ax1 <= d.w && ay1 <= d.h, "tab {tab}: {} outside", a.id_name);
                for b in &shown[i + 1..] {
                    let (bx0, by0, bx1, by1) = rect(b);
                    assert!(
                        !(ax0 < bx1 && bx0 < ax1 && ay0 < by1 && by0 < ay1),
                        "tab {tab}: {} overlaps {}",
                        a.id_name,
                        b.id_name
                    );
                }
            }
            let fold = |id: &str| d.control(id).map(|c| c.y > 125).unwrap_or(false);
            assert!(fold("IDC_MODE_STATIC") && fold("IDC_TRANSPARENT_GRPBOX"));
            let toggle = d.control("IDD_RESIZE_TOGGLE_BUTTON").unwrap();
            assert!(
                toggle.y + toggle.h <= 128,
                "tab {tab}: the fold hides its button"
            );
            for id in per_tab.iter().chain(FIND_COMMON) {
                if !fold(id) && *id != "IDD_RESIZE_TOGGLE_BUTTON" {
                    let c = d.control(id).unwrap();
                    assert!(
                        c.y + c.h.min(21) <= 128,
                        "tab {tab}: {id} is under the fold"
                    );
                }
            }
        }
    }

    #[test]
    fn settings_are_named_and_unique() {
        let all = preference_settings();
        let mut labels: Vec<&str> = all.iter().map(|s| s.2.as_str()).collect();
        let n = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), n);
        // nothing needed a number or a bare "(button)" to be told apart
        assert!(!all
            .iter()
            .any(|s| s.2.ends_with("(2)") || s.2.ends_with("(button)")));
        // every page has settings, and each key names a control of its page
        for (page, (_, name)) in PREFERENCE_PAGES.iter().enumerate() {
            assert!(all.iter().any(|s| s.0 == page), "{name}");
        }
        for (page, key, _) in &all {
            let dlg = resources::dialog(PREFERENCE_PAGES[*page].1);
            assert!(dlg.controls.iter().any(|c| dialog::key(c) == *key));
        }
        let has = |l: &str| all.iter().any(|s| s.2 == l);
        assert!(has(
            "Preferences: Editing 1: Caret Settings: Blink rate (slider)"
        ));
        assert!(has(
            "Preferences: Print: Margin Setting (Unit:mm): Bottom (field)"
        ));
        assert!(has("Preferences: MISC.: Application: Mute all sounds"));
        if std::env::var_os("PRINT_SETTINGS").is_some() {
            for s in &all {
                eprintln!("{}", s.2);
            }
        }
    }
}
