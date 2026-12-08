//! The application's dialogs, built from the Notepad++ templates.

use crate::app::App;
use crate::dialog::{self, DialogState, DLU_X, DLU_Y};
use crate::resources;
use egui::{pos2, vec2, Align, Color32, FontId, Layout, Rect, Sense, Stroke};
use nex_core::SearchOptions;
use nex_rc::{Control, Dialog};

/// Preferences categories in Notepad++ order, with their sub-dialogs.
pub const PREFERENCE_PAGES: &[(&str, &str)] = &[
    ("General", "IDD_PREFERENCE_SUB_GENERAL"),
    ("Toolbar", "IDD_PREFERENCE_SUB_TOOLBAR"),
    ("Tab Bar", "IDD_PREFERENCE_SUB_TABBAR"),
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
    ("MISC.", "IDD_PREFERENCE_SUB_MISC"),
];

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

pub struct Dialogs {
    pub preferences_open: bool,
    preferences: DialogState,
    preference_pages: Vec<DialogState>,
    pub find_open: bool,
    pub find_tab: usize,
    pub find: DialogState,
    pub goto_open: bool,
    goto: DialogState,
    pub about_open: bool,
    about: Dialog,
    /// Other dialogs that are open: template name and control values.
    generic: Vec<(String, DialogState)>,
    message: Option<(String, String)>,
}

impl Dialogs {
    pub fn new() -> Self {
        let mut preferences = DialogState::default();
        let titles: Vec<&str> = PREFERENCE_PAGES.iter().map(|(t, _)| *t).collect();
        preferences.set_items("IDC_LIST_DLGTITLE", &titles);

        let mut find = DialogState::default();
        find.set_checked("IDWRAP", true);

        // The About box names this program instead of Notepad++.
        let mut about = resources::dialog("IDD_ABOUTBOX").clone();
        for c in &mut about.controls {
            if c.text.starts_with("Notepad++ v") {
                c.text = format!("{} v{}", crate::app::APP_NAME, env!("CARGO_PKG_VERSION"));
            }
        }

        Dialogs {
            preferences_open: false,
            preferences,
            preference_pages: vec![DialogState::default(); PREFERENCE_PAGES.len()],
            find_open: false,
            find_tab: 0,
            find,
            goto_open: false,
            goto: DialogState::default(),
            about_open: false,
            about,
            generic: Vec::new(),
            message: None,
        }
    }

    pub fn message(&mut self, title: impl Into<String>, text: impl Into<String>) {
        self.message = Some((title.into(), text.into()));
    }

    /// Opens a dialog that has no behaviour of its own yet.
    pub fn open_generic(&mut self, name: &str) {
        if !self.generic.iter().any(|(n, _)| n == name) {
            self.generic
                .push((name.to_string(), DialogState::default()));
        }
    }

    pub fn open_find(&mut self, tab: usize, seed: Option<String>) {
        self.find_open = true;
        self.find_tab = tab;
        self.find.focus = Some("IDFINDWHAT".to_string());
        if let Some(s) = seed.filter(|s| !s.is_empty() && !s.contains(['\n', '\r'])) {
            self.find.set_text("IDFINDWHAT", s);
        }
    }

    pub fn open_goto(&mut self) {
        self.goto_open = true;
        self.goto.focus = Some("ID_GOLINE_EDIT".to_string());
    }

    pub fn search_options(&self) -> SearchOptions {
        SearchOptions {
            match_case: self.find.checked("IDMATCHCASE"),
            whole_word: self.find.checked("IDWHOLEWORD"),
            wrap_around: self.find.checked("IDWRAP"),
            backward: self.find.checked("IDC_BACKWARDDIRECTION"),
        }
    }
}

fn all(_: &Control) -> bool {
    true
}

/// Finds the next match from the caret and selects it.
pub fn find_next(app: &mut App, ctx: &egui::Context, reverse: bool) -> bool {
    let needle = app.dialogs.find.text("IDFINDWHAT").to_string();
    if needle.is_empty() {
        return false;
    }
    let mut opts = app.dialogs.search_options();
    if reverse {
        opts.backward = !opts.backward;
    }
    let tab = app.tab();
    let from = if opts.backward {
        tab.doc.sel.start()
    } else {
        tab.doc.sel.end()
    };
    match nex_core::find(tab.doc.rope(), &needle, from, &opts) {
        Some((a, b)) => {
            tab.doc.select(a, b);
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            true
        }
        None => {
            app.notify(ctx, format!("Find: Can't find the text \"{needle}\""));
            false
        }
    }
}

fn count_matches(app: &mut App) -> usize {
    let needle = app.dialogs.find.text("IDFINDWHAT").to_string();
    let opts = SearchOptions {
        wrap_around: false,
        backward: false,
        ..app.dialogs.search_options()
    };
    let doc = &app.tab().doc;
    let mut from = 0;
    let mut n = 0;
    while let Some((_, b)) = nex_core::find(doc.rope(), &needle, from, &opts) {
        n += 1;
        from = b;
    }
    n
}

fn replace_current(app: &mut App, ctx: &egui::Context) {
    let needle = app.dialogs.find.text("IDFINDWHAT").to_string();
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let opts = app.dialogs.search_options();
    let doc = app.doc();
    // Replace the selection when it is a match, then move to the next one.
    let (a, b) = (doc.sel.start(), doc.sel.end());
    let exact = SearchOptions {
        wrap_around: false,
        backward: false,
        ..opts
    };
    if a != b && nex_core::find(doc.rope(), &needle, a, &exact) == Some((a, b)) {
        doc.replace_range(a, b, &with);
    }
    find_next(app, ctx, false);
}

fn replace_all(app: &mut App, ctx: &egui::Context) {
    let needle = app.dialogs.find.text("IDFINDWHAT").to_string();
    if needle.is_empty() {
        return;
    }
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let with_len = with.chars().count();
    let opts = SearchOptions {
        wrap_around: false,
        backward: false,
        ..app.dialogs.search_options()
    };
    let doc = app.doc();
    let mut from = 0;
    let mut n = 0;
    doc.begin_undo_group();
    while let Some((a, b)) = nex_core::find(doc.rope(), &needle, from, &opts) {
        doc.replace_range(a, b, &with);
        from = a + with_len;
        n += 1;
    }
    doc.end_undo_group();
    let text = match n {
        0 => "Replace All: 0 occurrences were replaced in entire file".to_string(),
        1 => "Replace All: 1 occurrence was replaced in entire file".to_string(),
        n => format!("Replace All: {n} occurrences were replaced in entire file"),
    };
    app.notify(ctx, text);
}

fn show_find(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.find_open {
        return;
    }
    let dlg = resources::dialog("IDD_FIND_REPLACE_DLG");
    let tab = app.dialogs.find_tab;
    let visible = move |c: &Control| {
        FIND_COMMON.contains(&c.id_name.as_str()) || FIND_PER_TAB[tab].contains(&c.id_name.as_str())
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
        |ui, origin| {
            // tab strip across the top of the dialog
            let mut x = origin.x + 4.0;
            let font = FontId::proportional(dialog::FONT_SIZE);
            for (i, title) in FIND_TABS.iter().enumerate() {
                let galley =
                    ui.painter()
                        .layout_no_wrap(title.to_string(), font.clone(), Color32::BLACK);
                let rect = Rect::from_min_size(
                    pos2(x, origin.y + 3.0),
                    vec2(galley.size().x + 14.0, 20.0),
                );
                let resp = ui.interact(rect, ui.scope_id().with(("find_tab", i)), Sense::click());
                let fill = if i == tab {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0xE6, 0xE6, 0xE6)
                };
                ui.painter().rect_filled(rect, 0.0, fill);
                ui.painter().rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(1.0, Color32::from_gray(0xB8)),
                    egui::StrokeKind::Inside,
                );
                ui.painter()
                    .galley(rect.min + vec2(7.0, 3.0), galley, Color32::BLACK);
                if resp.clicked() {
                    new_tab = i;
                }
                x = rect.right() - 1.0;
            }
        },
    );
    app.dialogs.find_tab = new_tab;
    if events.submitted.as_deref() == Some("IDFINDWHAT") {
        // Enter in "Find what" is the default button: Find Next
        find_next(app, ctx, false);
        app.dialogs.find.focus = Some("IDFINDWHAT".to_string());
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        open = false;
    }
    match events.clicked.as_deref() {
        Some("IDOK") => {
            find_next(app, ctx, false);
        }
        Some("IDCCOUNTALL") => {
            let n = count_matches(app);
            let text = if n == 1 {
                "Count: 1 match in entire file".to_string()
            } else {
                format!("Count: {n} matches in entire file")
            };
            app.notify(ctx, text);
        }
        Some("IDREPLACE") => replace_current(app, ctx),
        Some("IDREPLACEALL") => replace_all(app, ctx),
        Some("IDCANCEL") => open = false,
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
        |_, _| {},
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
    if events.clicked.as_deref() == Some("IDCANCEL")
        || ctx.input(|i| i.key_pressed(egui::Key::Escape))
    {
        open = false;
    }
    if !open {
        app.dialogs.goto_open = false;
        app.dialogs.goto.set_text("ID_GOLINE_EDIT", "");
        app.tab().view.focus = true;
    }
}

fn show_preferences(app: &mut App, ctx: &egui::Context) {
    let d = &mut app.dialogs;
    if !d.preferences_open {
        return;
    }
    let dlg = resources::dialog("IDD_PREFERENCE_BOX");
    let page = d
        .preferences
        .selected
        .get("IDC_LIST_DLGTITLE")
        .copied()
        .unwrap_or(0);
    let sub = resources::dialog(PREFERENCE_PAGES[page].1);
    let page_state = &mut d.preference_pages[page];
    let mut open = true;
    let events = dialog::show_window(
        ctx,
        dlg,
        "Preferences",
        &mut open,
        &mut d.preferences,
        &all,
        |ui, origin| {
            // The sub-dialog is a child window at its own template position.
            let sub_origin = origin
                + vec2(
                    (sub.x as f32 * DLU_X).round(),
                    (sub.y as f32 * DLU_Y).round(),
                );
            dialog::show_controls(ui, sub, sub_origin, page_state, &all);
        },
    );
    if events.clicked.as_deref() == Some("IDC_BUTTON_CLOSE") {
        open = false;
    }
    d.preferences_open = open;
}

fn show_generic(app: &mut App, ctx: &egui::Context) {
    let mut closed = Vec::new();
    for (name, state) in &mut app.dialogs.generic {
        let dlg = resources::dialog(name);
        let mut open = true;
        let title = if dlg.caption.is_empty() {
            name.as_str()
        } else {
            dlg.caption.as_str()
        };
        let events = dialog::show_window(ctx, dlg, title, &mut open, state, &all, |_, _| {});
        if matches!(
            events.clicked.as_deref(),
            Some("IDCANCEL" | "IDOK" | "IDCLOSE")
        ) {
            open = false;
        }
        if !open {
            closed.push(name.clone());
        }
    }
    app.dialogs.generic.retain(|(n, _)| !closed.contains(n));
}

fn show_about(app: &mut App, ctx: &egui::Context) {
    let d = &mut app.dialogs;
    if !d.about_open {
        return;
    }
    let mut open = true;
    let mut state = DialogState::default();
    state.set_text(
        "IDC_BUILD_DATETIME",
        format!("Version {}", env!("CARGO_PKG_VERSION")),
    );
    let events = dialog::show_window(
        ctx,
        &d.about,
        "About NotepadEX",
        &mut open,
        &mut state,
        &all,
        |_, _| {},
    );
    if events.clicked.is_some() {
        open = false;
    }
    d.about_open = open;
}

fn show_message(app: &mut App, ctx: &egui::Context) {
    let Some((title, text)) = app.dialogs.message.clone() else {
        return;
    };
    let mut close = false;
    egui::Modal::new(egui::Id::unique("message_box")).show(ctx, |ui| {
        ui.set_min_width(300.0);
        ui.heading(title);
        ui.add_space(8.0);
        ui.label(text);
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_sized([75.0, 22.0], egui::Button::new("OK"))
                .clicked()
            {
                close = true;
            }
        });
    });
    if close {
        app.dialogs.message = None;
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    show_find(app, ctx);
    show_goto(app, ctx);
    show_preferences(app, ctx);
    show_about(app, ctx);
    show_generic(app, ctx);
    show_message(app, ctx);
}
