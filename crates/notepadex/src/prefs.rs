//! What the Preferences pages Searching, Print, Multi-Instance & Date,
//! Performance, Cloud & Link, Search Engine and MISC. do: their Notepad++
//! defaults, which controls they grey out, their buttons, and typed
//! accessors the rest of the program reads them through.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};

/// A whole number typed in a field of a Preferences page, `default` when
/// it is empty or not a number, kept within `min..=max`.
pub fn number(page: &DialogState, id: &str, default: i64, min: i64, max: i64) -> i64 {
    page.text(id)
        .trim()
        .parse::<i64>()
        .map(|n| n.clamp(min, max))
        .unwrap_or(default)
}

/// Selected item of a drop-down list of a Preferences page.
pub fn choice(page: &DialogState, id: &str) -> usize {
    page.selected.get(id).copied().unwrap_or(0)
}

/// Notepad++'s defaults for the pages of this module, put into `d`.
pub fn defaults(title: &str, d: &mut DialogState) {
    crate::mcp::defaults(title, d);
    crate::agent::defaults(title, d);
    crate::integrations::defaults(title, d);
    crate::keymap::defaults(title, d);
    crate::font_prefs::defaults(title, d);
    crate::backdrop::defaults(title, d);
    crate::frame_rate::defaults(title, d);
    match title {
        "Searching" => {
            d.set_text("IDC_INSELECTION_THRESHOLD_EDIT", "1024");
            d.set_checked("IDC_CHECK_FILL_FIND_FIELD_WITH_SELECTED", true);
            d.set_text("IDC_FILLFINDWHAT_THRESHOLD_EDIT", "1024");
            d.set_checked("IDC_CHECK_FILL_FIND_FIELD_SELECT_CARET", true);
            d.set_checked("IDC_CHECK_SHOWONCEPERFOUNDLINE", true);
            d.set_checked(crate::inline_find::HIGHLIGHT, true);
        }
        "Print" => {
            d.set_checked("IDC_CHECK_PRINTLINENUM", true);
            // SC_PRINT_COLOURONWHITE
            d.texts.insert(
                "radio:IDC_RADIO_WYSIWYG".to_string(),
                "IDC_RADIO_NOBG".to_string(),
            );
            for id in ["IDC_EDIT_MT", "IDC_EDIT_ML", "IDC_EDIT_MR", "IDC_EDIT_MB"] {
                d.set_text(id, "0");
            }
            d.set_items(
                "IDC_COMBO_VARLIST",
                PRINT_VARIABLES.map(|(name, _)| name).as_slice(),
            );
            for id in ["IDC_COMBO_HFONTNAME", "IDC_COMBO_FFONTNAME"] {
                d.set_items(id, PRINT_FONTS);
            }
            for id in ["IDC_COMBO_HFONTSIZE", "IDC_COMBO_FFONTSIZE"] {
                d.set_items(id, PRINT_FONT_SIZES);
            }
            d.set_text("IDC_WHICHPART_STATIC", "Header Left part");
        }
        "Multi-Instance & Date" => {
            d.set_text("IDC_DATETIMEFORMAT_EDIT", "yyyy-MM-dd HH:mm:ss");
        }
        "Performance" => {
            d.set_checked("IDC_CHECK_PERFORMANCE_ENABLE", true);
            d.set_text("IDC_EDIT_PERFORMANCE_FILESIZE", "200");
            d.set_checked("IDC_CHECK_PERFORMANCE_DEACTIVATEWORDWRAP", true);
            d.set_text(UNDO_MB, DEFAULT_UNDO_MB.to_string());
        }
        "Cloud & Link" => {
            d.set_checked("IDC_CHECK_CLICKABLELINK_ENABLE", true);
            d.set_text("IDC_URISCHEMES_EDIT", URI_SCHEMES);
        }
        "Search Engine" => {
            d.texts.insert(
                "radio:IDC_SEARCHENGINE_DUCKDUCKGO_RADIO".to_string(),
                "IDC_SEARCHENGINE_GOOGLE_RADIO".to_string(),
            );
            d.set_text(
                "IDC_SEARCHENGINE_EDIT",
                "https://www.google.com/search?q=$(CURRENT_WORD)",
            );
        }
        "MISC." => {
            d.set_checked(crate::foreign::SETTING, true);
            d.set_items(
                "IDC_COMBO_FILEUPDATECHOICE",
                &[
                    "Enable for current file(s)",
                    "Enable for all opened files",
                    "Disable",
                ],
            );
            d.set_items(
                "IDC_COMBO_SYSTRAY_ACTION_CHOICE",
                &[
                    "No action on",
                    "Minimize to",
                    "Close to",
                    "Minimize / Close to",
                ],
            );
            d.set_items(crate::rendering::SETTING, &crate::rendering::MODES);
            d.selected.insert(crate::rendering::SETTING.to_string(), 1);
            d.set_items(
                "IDC_COMBO_AUTOUPDATE",
                &[
                    "Disable",
                    "Enable on NotepadEX startup",
                    "Enable on NotepadEX exit",
                ],
            );
            d.selected.insert("IDC_COMBO_AUTOUPDATE".to_string(), 1);
            d.set_checked("IDC_CHECK_ENABLEDOCSWITCHER", true);
            d.set_checked("IDC_CHECK_STYLEMRU", true);
            d.set_checked("IDC_CHECK_DETECTENCODING", true);
            d.set_checked(crate::autoscroll::SETTING, true);
            d.set_text(crate::scrolling::ROWS, "0");
            d.set_text(crate::scrolling::COLUMNS, "0");
            d.set_checked(crate::conceal::SETTING, true);
            for say in [
                crate::line_notes::ERRORS,
                crate::line_notes::SPELLING,
                crate::line_notes::CHANGES,
                crate::line_notes::BREAKPOINTS,
            ] {
                d.set_checked(say, true);
            }
            // nothing moves by itself until the user wants it to
            d.set_checked(crate::motion::SETTING, true);
            d.set_checked(crate::motion::NO_SMOOTH, true);
            d.set_checked(crate::motion::FOLLOW, true);
            d.set_checked(crate::interface_zoom::FOLLOW, true);
            d.set_checked("IDC_CHECK_SAVEALLCONFIRM", true);
        }
        _ => {}
    }
}

/// Clickable Link Settings > URI customized schemes, as Notepad++ ships it.
pub const URI_SCHEMES: &str = "svn:// cvs:// git:// imap:// irc:// irc6:// ircs:// ldap:// ldaps:// news: telnet:// gopher:// ssh:// sftp:// smb:// skype: snmp:// spotify: steam:// sms: slack:// chrome:// bitcoin:";

/// Print > Header and Footer > Variable: its names and what "Add" inserts.
pub const PRINT_VARIABLES: [(&str, &str); 7] = [
    ("Full file name path", "$(FULL_CURRENT_PATH)"),
    ("File name", "$(FILE_NAME)"),
    ("File directory", "$(CURRENT_DIRECTORY)"),
    ("Page", "$(CURRENT_PRINTING_PAGE)"),
    ("Short date format", "$(SHORT_DATE)"),
    ("Long date format", "$(LONG_DATE)"),
    ("Time", "$(TIME)"),
];

/// Header and footer fonts: the first, empty, one is the editor's.
pub const PRINT_FONTS: &[&str] = &[
    "",
    "Arial",
    "Calibri",
    "Cambria",
    "Consolas",
    "Courier New",
    "Georgia",
    "Lucida Console",
    "Segoe UI",
    "Tahoma",
    "Times New Roman",
    "Trebuchet MS",
    "Verdana",
];
pub const PRINT_FONT_SIZES: &[&str] = &["", "6", "7", "8", "9", "10", "11", "12", "13", "14"];

/// Header and footer fields of the Print page with the names of their
/// group and part, for "Here display your variable settings".
const PRINT_PARTS: [(&str, &str); 6] = [
    ("IDC_EDIT_HLEFT", "Header Left part"),
    ("IDC_EDIT_HMIDDLE", "Header Middle part"),
    ("IDC_EDIT_HRIGHT", "Header Right part"),
    ("IDC_EDIT_FLEFT", "Footer Left part"),
    ("IDC_EDIT_FMIDDLE", "Footer Middle part"),
    ("IDC_EDIT_FRIGHT", "Footer Right part"),
];

/// What [`sync_page`] writes, which is not a setting to keep.
pub const COMPUTED: &[&str] = &[
    "IDD_DATETIMEFORMAT_RESULT_STATIC",
    "IDC_SETTINGSONCLOUD_WARNING_STATIC",
    "IDC_WHICHPART_STATIC",
    "IDC_EDIT_VIEWPANEL",
    // kept as "terminal.shell" in settings.json
    "IDC_COMBO_TERMINALSHELL",
    // kept as "view.inline_blame" in settings.json
    crate::editing_prefs::INLINE_BLAME,
    // kept as the file of the language (config.rs)
    "IDC_COMBO_LOCALIZATION",
    crate::mcp::COMPUTED[0],
    crate::mcp::COMPUTED[1],
    crate::integrations::COMPUTED[0],
    crate::integrations::COMPUTED[1],
    crate::integrations::COMPUTED[2],
    crate::integrations::COMPUTED[3],
    crate::font_prefs::STATUS,
    crate::font_prefs::EDITOR,
    crate::font_prefs::INSTALLED,
    crate::backdrop::EDITOR.percent,
    crate::backdrop::EDITOR.status,
    crate::backdrop::TERMINAL.percent,
    crate::backdrop::TERMINAL.status,
    crate::frame_rate::CUSTOM_VALUE,
    crate::frame_rate::BACKGROUND_VALUE,
    // kept in agent.json
    crate::agent::CONTROLS[0],
    crate::agent::CONTROLS[1],
    crate::agent::CONTROLS[2],
    crate::agent::CONTROLS[3],
    crate::agent::CONTROLS[4],
    crate::agent::CONTROLS[5],
    crate::agent::CONTROLS[6],
    crate::agent::CONTROLS[7],
    crate::agent::CONTROLS[8],
    crate::agent::CONTROLS[9],
    crate::agent::CONTROLS[10],
    crate::agent::CONTROLS[11],
    crate::agent::CONTROLS[12],
    crate::agent::CONTROLS[13],
    crate::agent::CONTROLS[14],
    crate::agent::CONTROLS[15],
    crate::agent::CONTROLS[16],
    // the system's PATH is the setting
    crate::command_line_tools::SETTING,
    crate::command_line_tools::STATUS,
];

pub fn grey(d: &mut DialogState, id: &str, off: bool) {
    let key = format!("{id}#disabled");
    if off {
        d.set_checked(&key, true);
    } else {
        d.checks.remove(&key);
    }
}

/// Before each frame of a page: greys out what its other controls turn
/// off and fills the texts the program writes, as Notepad++ does.
pub fn sync_page(title: &str, d: &mut DialogState) {
    match title {
        "Searching" => {
            let fill = d.checked("IDC_CHECK_FILL_FIND_FIELD_WITH_SELECTED");
            for id in [
                "IDC_FILLFINDWHAT_THRESHOLD_EDIT",
                "IDC_FILLFINDWHAT_THRESHOLD_STATIC",
                "IDC_CHECK_FILL_FIND_FIELD_SELECT_CARET",
            ] {
                grey(d, id, !fill);
            }
        }
        "Print" => {
            // the field last typed in or clicked shows below
            let part = d.text("#print_part").to_string();
            let (id, name) = PRINT_PARTS
                .iter()
                .find(|(id, _)| *id == part)
                .copied()
                .unwrap_or(PRINT_PARTS[0]);
            let value = d.text(id).to_string();
            d.set_text("IDC_WHICHPART_STATIC", name);
            d.set_text("IDC_EDIT_VIEWPANEL", value);
        }
        "Multi-Instance & Date" => {
            let format = match d.text("IDC_DATETIMEFORMAT_EDIT") {
                f if f.trim().is_empty() => "yyyy-MM-dd HH:mm:ss".to_string(),
                f => f.to_string(),
            };
            let now = crate::edit_ops::format_date_time(&format, crate::platform::clock_secs());
            d.set_text("IDD_DATETIMEFORMAT_RESULT_STATIC", now);
        }
        "Performance" => {
            let on = d.checked("IDC_CHECK_PERFORMANCE_ENABLE");
            for id in [
                "IDC_EDIT_PERFORMANCE_FILESIZE",
                "IDC_CHECK_PERFORMANCE_DEACTIVATEWORDWRAP",
                "IDC_CHECK_PERFORMANCE_ALLOWAUTOCOMPLETION",
                "IDC_CHECK_PERFORMANCE_ALLOWSMARTHILITE",
                "IDC_CHECK_PERFORMANCE_ALLOWBRACEMATCH",
                "IDC_CHECK_PERFORMANCE_ALLOWCLICKABLELINK",
            ] {
                grey(d, id, !on);
            }
        }
        "Cloud & Link" => {
            let cloud = d.radio("IDC_NOCLOUD_RADIO") == "IDC_WITHCLOUD_RADIO";
            grey(d, "IDC_CLOUDPATH_EDIT", !cloud);
            grey(d, "IDD_CLOUDPATH_BROWSE_BUTTON", !cloud);
            let warning = if !cloud {
                ""
            } else if cloud_dir_valid(d.text("IDC_CLOUDPATH_EDIT")) {
                "Please restart NotepadEX to take effect."
            } else {
                "Invalid path."
            };
            d.set_text("IDC_SETTINGSONCLOUD_WARNING_STATIC", warning);
            let links = d.checked("IDC_CHECK_CLICKABLELINK_ENABLE");
            for id in [
                "IDC_CHECK_CLICKABLELINK_NOUNDERLINE",
                "IDC_CHECK_CLICKABLELINK_FULLBOXMODE",
                "IDC_URISCHEMES_EDIT",
            ] {
                grey(d, id, !links);
                if !links && id != "IDC_URISCHEMES_EDIT" {
                    d.set_checked(id, false);
                }
            }
        }
        crate::mcp::PAGE => crate::mcp::sync_page(d),
        crate::integrations::PAGE => crate::integrations::sync_page(d),
        crate::keymap::PAGE => crate::keymap::sync_page(d),
        crate::font_prefs::PAGE => crate::font_prefs::sync_page(d),
        crate::backdrop::PAGE => crate::backdrop::sync_page(d),
        crate::gpu::PAGE => crate::frame_rate::sync_page(d),
        "Search Engine" => {
            let custom =
                d.radio("IDC_SEARCHENGINE_DUCKDUCKGO_RADIO") == "IDC_SEARCHENGINE_CUSTOM_RADIO";
            grey(d, "IDC_SEARCHENGINE_EDIT", !custom);
        }
        "MISC." => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::terminal::sync_prefs(d);
            let detect_off = choice(d, "IDC_COMBO_FILEUPDATECHOICE") == 2;
            grey(d, "IDC_CHECK_UPDATESILENTLY", detect_off);
            grey(d, "IDC_CHECK_UPDATEGOTOEOF", detect_off);
            let switcher = d.checked("IDC_CHECK_ENABLEDOCSWITCHER");
            grey(d, "IDC_CHECK_STYLEMRU", !switcher);
            if !switcher {
                d.set_checked("IDC_CHECK_STYLEMRU", false);
            }
            // part of it
            let still = d.checked(crate::motion::SETTING);
            grey(d, crate::motion::NO_SMOOTH, still);
            grey(d, crate::motion::FOLLOW, still);
            crate::rendering::sync_page(d);
            // the web app has no system tray and updates itself
            grey(
                d,
                "IDC_COMBO_SYSTRAY_ACTION_CHOICE",
                crate::platform::IS_WEB,
            );
            grey(d, "IDC_COMBO_AUTOUPDATE", crate::platform::IS_WEB);
            crate::command_line_tools::sync_page(d);
            d.visibility
                .insert(crate::foreign::SETTING.into(), cfg!(windows));
        }
        _ => {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn cloud_dir_valid(path: &str) -> bool {
    !path.trim().is_empty()
        && crate::drives::is_dir(std::path::Path::new(path.trim())) == Some(true)
}

#[cfg(target_arch = "wasm32")]
fn cloud_dir_valid(_path: &str) -> bool {
    false
}

/// What was clicked or changed on a page this frame.
pub fn page_events(app: &mut App, ctx: &egui::Context, title: &str, events: &DialogEvents) {
    let _ = ctx;
    match title {
        "Print" => {
            if let Some(id) = events.changed.as_deref() {
                if PRINT_PARTS.iter().any(|(p, _)| *p == id) {
                    let page = app.dialogs.preference_page_mut("Print");
                    page.set_text("#print_part", id);
                }
            }
            if events.clicked.as_deref() == Some("IDC_BUTTON_ADDVAR") {
                let page = app.dialogs.preference_page_mut("Print");
                let var = PRINT_VARIABLES
                    .get(choice(page, "IDC_COMBO_VARLIST"))
                    .map_or("", |(_, v)| v);
                let part = match page.text("#print_part") {
                    "" => PRINT_PARTS[0].0.to_string(),
                    p => p.to_string(),
                };
                let mut text = page.text(&part).to_string();
                text.push_str(var);
                page.set_text(&part, text);
                page.focus = Some(part);
            }
        }
        "Cloud & Link" =>
        {
            #[cfg(not(target_arch = "wasm32"))]
            if events.clicked.as_deref() == Some("IDD_CLOUDPATH_BROWSE_BUTTON") {
                if let Some(dir) = crate::platform::pick_folder() {
                    app.dialogs
                        .preference_page_mut("Cloud & Link")
                        .set_text("IDC_CLOUDPATH_EDIT", dir.display().to_string());
                }
            }
        }
        "MISC." => {
            symlink_warning(app, events);
            crate::command_line_tools::page_events(app, ctx, events);
            crate::foreign::page_events(app, events);
            #[cfg(not(target_arch = "wasm32"))]
            crate::terminal::prefs_events(app, ctx, events);
        }
        crate::mcp::PAGE => crate::mcp::page_events(app, ctx, events),
        crate::agent::PAGE => crate::agent::page_events(app, ctx, events),
        crate::integrations::PAGE => crate::integrations::page_events(app, ctx, events),
        crate::keymap::PAGE => crate::keymap::page_events(app, ctx, events),
        crate::font_prefs::PAGE => crate::font_prefs::page_events(app, events),
        crate::backdrop::PAGE => crate::backdrop::page_events(app, ctx, events),
        crate::gpu::PAGE => crate::gpu::page_events(app, events),
        _ => {}
    }
}

/// MISC. > "Allow loading symlinks in Folder as Workspace panel": a
/// warning the first time it is checked.
fn symlink_warning(app: &mut App, events: &DialogEvents) {
    let page = app.dialogs.preference_page_mut("MISC.");
    if events.changed.as_deref() != Some("IDC_CHECK_ALOOWSIMLINKFAW")
        || !page.checked("IDC_CHECK_ALOOWSIMLINKFAW")
        || page.checked("#symlink_warned")
    {
        return;
    }
    page.set_checked("#symlink_warned", true);
    app.dialogs.message(
        "Warning: Symlink Loading May Cause Freeze",
        "Enabling symlink loading in Folder as Workspace may cause NotepadEX to enter an infinite loop and freeze.\nThis can happen when directory symlinks resolve to parent folders or form circular references.\nProceed only if you understand the risks.",
    );
}

// ----- MISC. ------------------------------------------------------------------------

/// "Mute all sounds": otherwise the system's alert sound, where Notepad++
/// beeps (nothing found, no change to go to, the text direction already
/// set).
pub fn beep(app: &App) {
    if !app
        .dialogs
        .preference_page("MISC.")
        .checked("IDC_CHECK_MUTE_SOUNDS")
    {
        crate::platform::beep();
    }
}

/// A file that opens as something other than a document.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Special {
    Session,
    Workspace,
}

/// The extension typed in a MISC. field, without its dot; empty for none.
fn file_ext(app: &App, id: &str) -> String {
    let p = app.dialogs.preference_page("MISC.");
    p.text(id).trim().trim_start_matches('.').to_lowercase()
}

/// Session file ext. and Workspace file ext.: such a file is opened as a
/// session or in Project Panel 1.
pub fn special_file(app: &App, path: &std::path::Path) -> Option<Special> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if ext == file_ext(app, "IDC_EDIT_SESSIONFILEEXT") {
        Some(Special::Session)
    } else if ext == file_ext(app, "IDC_EDIT_WORKSPACEFILEEXT") {
        Some(Special::Workspace)
    } else {
        None
    }
}

/// The session file extension for the Load and Save Session dialogs.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn session_ext(app: &App) -> String {
    match file_ext(app, "IDC_EDIT_SESSIONFILEEXT") {
        e if e.is_empty() => "xml".to_string(),
        e => e,
    }
}

/// State of this module between frames.
#[derive(Default)]
pub struct State {
    /// Tabs already seen to hold a large file.
    large_seen: std::collections::HashSet<u64>,
    /// A 2 GB+ file waiting for "Do you want to open it?".
    pub huge: Option<std::path::PathBuf>,
    /// The file the user agreed to open.
    pub huge_ok: Option<std::path::PathBuf>,
    /// Office files waiting for "Continue Without Protection".
    pub unprotected: crate::apart::office::Unprotected,
    /// The cloud folder last written to the cloud choice (None inside:
    /// no cloud); None until the page was first looked at.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    cloud_stored: Option<Option<String>>,
    /// Panels open at the last exit, to show on the first frame.
    panels: Option<Vec<i32>>,
}

/// Every frame: settings that live outside the program's own state, and
/// what a newly opened large file turns off.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(unix)]
    crate::command_line_tools::frame(app, ctx);
    let misc = app.dialogs.preference_page("MISC.");
    nex_core::set_detect_encoding(misc.checked("IDC_CHECK_DETECTENCODING"));
    let link = app.dialogs.preference_page("Cloud & Link");
    crate::links::set_schemes(link.text("IDC_URISCHEMES_EDIT"));
    let performance = app.dialogs.preference_page("Performance");
    nex_core::set_undo_limit(undo_limit(performance));
    // Performance > "Deactivate Word Wrap globally" when a large file opens
    for i in 0..app.tabs.len() {
        let id = app.tabs[i].id;
        if app.prefs_state.large_seen.contains(&id) {
            continue;
        }
        if let Some(large) = large_file(app, i) {
            app.prefs_state.large_seen.insert(id);
            if large.word_wrap_off {
                app.settings.word_wrap = false;
            }
        }
    }
    huge_file_question(app, ctx);
    crate::apart::office::question(app, ctx);
    restore_panels(app);
    #[cfg(not(target_arch = "wasm32"))]
    store_cloud_choice(app);
}

// ----- Cloud & Link: settings on cloud ----------------------------------------------------

/// The file in the local settings folder that names the cloud folder, as
/// Notepad++'s `cloud\\choice`.
#[cfg(not(target_arch = "wasm32"))]
const CLOUD_CHOICE: &str = "cloud/choice";

/// The cloud folder chosen for the settings, whether it is there or not.
#[cfg(not(target_arch = "wasm32"))]
fn cloud_choice(local: &std::path::Path) -> Option<std::path::PathBuf> {
    let text = std::fs::read_to_string(local.join(CLOUD_CHOICE)).ok()?;
    Some(text.trim())
        .filter(|t| !t.is_empty())
        .map(|t| t.into())
}

/// The cloud folder chosen for the settings, when it exists.
#[cfg(windows)]
pub fn cloud_dir(local: &std::path::Path) -> Option<std::path::PathBuf> {
    cloud_choice(local).filter(|dir| crate::drives::is_dir(dir) == Some(true))
}

/// How long the start waits for the drive with the settings. One that wakes
/// up needs a few seconds; one that is gone would hold it up for minutes.
#[cfg(not(target_arch = "wasm32"))]
const START_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

/// The settings folder that did not answer when NotepadEX started.
#[cfg(not(target_arch = "wasm32"))]
static SILENT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Whether `dir`, which is to have the settings, is there. Asked once, by
/// the start.
#[cfg(not(target_arch = "wasm32"))]
pub fn answers_at_start(
    dir: &std::path::Path,
    look: impl FnOnce(&std::path::Path) -> bool + Send + 'static,
) -> bool {
    let asked = dir.to_path_buf();
    let there = crate::drives::in_time(dir, START_PATIENCE, move || look(&asked));
    if there.is_none() {
        let _ = SILENT.set(dir.to_path_buf());
    }
    there == Some(true)
}

/// The cloud folder this start takes its settings from: the one that was
/// chosen, if its drive answers.
#[cfg(not(target_arch = "wasm32"))]
pub fn cloud_at_start(local: &std::path::Path) -> Option<std::path::PathBuf> {
    cloud_choice(local).filter(|dir| answers_at_start(dir, |d| d.is_dir()))
}

/// Tells the user that these are not the settings they chose.
#[cfg(not(target_arch = "wasm32"))]
pub fn tell_silent(app: &mut App) {
    if let Some(dir) = SILENT.get() {
        let text = format!(
            "The drive with the settings folder \"{}\" does not answer.\n\n\
             This window uses the settings on this computer. Start NotepadEX again when the \
             drive is back to use the others.",
            dir.display()
        );
        app.dialogs.message("Settings folder not available", text);
    }
}

/// Writes or removes the cloud choice when the page changes it. The
/// settings files go along to a new cloud folder that has none yet.
#[cfg(not(target_arch = "wasm32"))]
fn store_cloud_choice(app: &mut App) {
    let p = app.dialogs.preference_page("Cloud & Link");
    let want = if p.radio("IDC_NOCLOUD_RADIO") == "IDC_WITHCLOUD_RADIO" {
        let path = p.text("IDC_CLOUDPATH_EDIT").trim().to_string();
        cloud_dir_valid(&path).then_some(path)
    } else {
        None
    };
    if app.prefs_state.cloud_stored.as_ref() == Some(&want) {
        return;
    }
    let cloud = p.radio("IDC_NOCLOUD_RADIO") == "IDC_WITHCLOUD_RADIO";
    let shown = std::path::PathBuf::from(p.text("IDC_CLOUDPATH_EDIT").trim());
    let first = app.prefs_state.cloud_stored.is_none();
    app.prefs_state.cloud_stored = Some(want.clone());
    let local = crate::app::local_config_dir();
    let file = local.join(CLOUD_CHOICE);
    // (it stays chosen while its drive is away)
    if cloud && cloud_choice(&local) == Some(shown) {
        return;
    }
    match want {
        Some(dir) => {
            let _ = std::fs::create_dir_all(local.join("cloud"));
            let _ = nex_core::safe_write::write(&file, &dir);
            // the settings files, unless the folder has its own
            if let Ok(entries) = std::fs::read_dir(crate::app::config_dir()) {
                for e in entries.flatten() {
                    let to = std::path::Path::new(&dir).join(e.file_name());
                    if e.path().is_file() && !to.exists() {
                        let _ = std::fs::copy(e.path(), to);
                    }
                }
            }
        }
        None if !first => {
            let _ = std::fs::remove_file(&file);
        }
        None => {}
    }
}

// ----- Performance -------------------------------------------------------------------

/// Undo History > Undo memory per document, in MB (NotepadEX's own).
const UNDO_MB: &str = "IDC_EDIT_PERFORMANCE_UNDO";
const DEFAULT_UNDO_MB: i64 = (nex_core::DEFAULT_UNDO_LIMIT / 1024 / 1024) as i64;

/// The bytes the undo history of a document may take; 0 for no limit.
fn undo_limit(p: &DialogState) -> usize {
    // (4096 MB are more than a 32-bit usize holds, in the web app)
    (number(p, UNDO_MB, DEFAULT_UNDO_MB, 0, 4096) as usize).saturating_mul(1024 * 1024)
}

/// What Performance > Large File Restriction leaves on in a large file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Large {
    pub word_wrap_off: bool,
    pub auto_completion: bool,
    pub smart_highlight: bool,
    pub brace_match: bool,
    pub links: bool,
}

/// Some when the document of tab `index` is a large file: the restriction
/// is on and the document is at least "Define Large File Size". Unlike
/// in Notepad++ it is still highlighted ([`crate::syntax_window`]).
pub fn large_file(app: &App, index: usize) -> Option<Large> {
    let p = app.dialogs.preference_page("Performance");
    if !p.checked("IDC_CHECK_PERFORMANCE_ENABLE") {
        return None;
    }
    let mb = number(p, "IDC_EDIT_PERFORMANCE_FILESIZE", 200, 1, 2046) as usize;
    let tab = app.tabs.get(index)?;
    if tab.doc.len_bytes() < mb * 1024 * 1024 {
        return None;
    }
    Some(Large {
        word_wrap_off: p.checked("IDC_CHECK_PERFORMANCE_DEACTIVATEWORDWRAP"),
        auto_completion: p.checked("IDC_CHECK_PERFORMANCE_ALLOWAUTOCOMPLETION"),
        smart_highlight: p.checked("IDC_CHECK_PERFORMANCE_ALLOWSMARTHILITE"),
        brace_match: p.checked("IDC_CHECK_PERFORMANCE_ALLOWBRACEMATCH"),
        links: p.checked("IDC_CHECK_PERFORMANCE_ALLOWCLICKABLELINK"),
    })
}

/// Whether a file of 2 GB or more opens without a question: "Suppress
/// warning when opening ≥2GB files", or the user just agreed to it.
pub fn big_files_open(app: &App) -> bool {
    app.prefs_state.huge_ok.is_some()
        || app
            .dialogs
            .preference_page("Performance")
            .checked("IDC_CHECK_PERFORMANCE_SUPPRESS2GBWARNING")
}

fn huge_file_question(app: &mut App, ctx: &egui::Context) {
    let Some(path) = app.prefs_state.huge.clone() else {
        return;
    };
    let mut answer = None;
    crate::a11y::modal(ctx, egui::Id::unique("huge_file"), |ui| {
        ui.set_max_width(crate::narrow::width(ui.ctx(), 400.0));
        ui.strong("Opening huge file warning");
        ui.add_space(4.0);
        ui.label(
            "Opening a huge file of 2GB+ could take several minutes.\nDo you want to open it?",
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Yes").clicked() {
                answer = Some(true);
            }
            if ui.button("No").clicked() {
                answer = Some(false);
            }
        });
    });
    if let Some(yes) = answer {
        app.prefs_state.huge = None;
        if yes {
            app.prefs_state.huge_ok = Some(path.clone());
            app.open_path(&path);
        }
    }
}

// ----- Cloud & Link -------------------------------------------------------------------

/// Clickable Link Settings, off in a large file unless allowed.
pub fn link_style(app: &App, large: Option<Large>) -> crate::links::LinkStyle {
    use crate::links::LinkStyle;
    let p = app.dialogs.preference_page("Cloud & Link");
    if !p.checked("IDC_CHECK_CLICKABLELINK_ENABLE") || large.is_some_and(|l| !l.links) {
        return LinkStyle::Off;
    }
    match (
        p.checked("IDC_CHECK_CLICKABLELINK_NOUNDERLINE"),
        p.checked("IDC_CHECK_CLICKABLELINK_FULLBOXMODE"),
    ) {
        (false, false) => LinkStyle::Underline,
        (true, false) => LinkStyle::NoUnderline,
        (false, true) => LinkStyle::UnderlineBox,
        (true, true) => LinkStyle::NoUnderlineBox,
    }
}

/// The "Save" box of File > Save All.
pub const SAVE_ALL: &str = "IDD_DOSAVEALLBOX";

/// File > Save All: asks first with "Enable Save All confirm dialog".
pub fn save_all_confirm(app: &mut App) {
    if !app
        .dialogs
        .preference_page("MISC.")
        .checked("IDC_CHECK_SAVEALLCONFIRM")
    {
        save_all(app);
        return;
    }
    let s = app.dialogs.open_generic(SAVE_ALL);
    s.set_text(
        "IDC_DOSAVEALLTEXT",
        "Are you sure you want to save all modified documents?\n\nChoose \"Always yes\" if you don't want to see this dialog again.\nYou can re-activate this dialog in Preferences later.",
    );
}

pub fn save_all(app: &mut App) {
    for i in 0..app.tabs.len() {
        // (one that waits for an answer does not hold up the others)
        if app.tabs[i].doc.is_dirty()
            && !app.save_in_background(i, false)
            && !crate::lossy_save::asks(app, i)
        {
            break;
        }
    }
}

/// Yes, Always yes or No in the Save All box.
pub fn save_all_box(app: &mut App, events: &DialogEvents) -> bool {
    let Some(id) = events.clicked.as_deref() else {
        return false;
    };
    match id {
        "IDYES" | "IDRETRY" | "IDNO" => {
            app.dialogs.close_generic(SAVE_ALL);
            if id == "IDRETRY" {
                app.dialogs
                    .preference_page_mut("MISC.")
                    .set_checked("IDC_CHECK_SAVEALLCONFIRM", false);
            }
            if id != "IDNO" {
                save_all(app);
            }
            true
        }
        _ => false,
    }
}

// ----- Searching ------------------------------------------------------------------

/// Preferences > Searching.
#[derive(Debug, Clone, Copy)]
pub struct Searching {
    /// Minimum size of the selection that checks "In selection" when the
    /// Find dialog opens; 0 leaves the box alone.
    pub in_selection_threshold: usize,
    pub fill_dir_from_doc: bool,
    pub fill_with_selection: bool,
    /// Longest selection that fills "Find what".
    pub fill_max: usize,
    pub select_word_at_caret: bool,
    pub monospace: bool,
    pub keep_find_open: bool,
    pub one_entry_per_line: bool,
    pub prefer_disk: bool,
}

pub fn searching(app: &App) -> Searching {
    let p = app.dialogs.preference_page("Searching");
    Searching {
        in_selection_threshold: number(p, "IDC_INSELECTION_THRESHOLD_EDIT", 1024, 0, 1024) as usize,
        fill_dir_from_doc: p.checked("IDC_CHECK_FILL_DIR_FIELD_FROM_ACTIVE_DOC"),
        fill_with_selection: p.checked("IDC_CHECK_FILL_FIND_FIELD_WITH_SELECTED"),
        fill_max: number(p, "IDC_FILLFINDWHAT_THRESHOLD_EDIT", 1024, 1, 2047) as usize,
        select_word_at_caret: p.checked("IDC_CHECK_FILL_FIND_FIELD_SELECT_CARET"),
        monospace: p.checked("IDC_CHECK_MONOSPACEDFONT_FINDDLG"),
        keep_find_open: p.checked("IDC_CHECK_FINDDLG_ALWAYS_VISIBLE"),
        one_entry_per_line: p.checked("IDC_CHECK_SHOWONCEPERFOUNDLINE"),
        prefer_disk: p.checked("IDC_CHECK_FIF_IGNOREOPENEDFILES"),
    }
}

/// What "Find what" is filled with: the selection or the word at the caret,
/// as Preferences > Searching asks.
pub fn find_seed(s: &Searching, doc: &nex_core::Document) -> Option<String> {
    if !s.fill_with_selection {
        None
    } else if !doc.sel.is_empty() {
        Some(doc.selected_text())
    } else if s.select_word_at_caret {
        let (a, b) = doc.word_at(doc.sel.caret);
        Some(doc.slice(a, b).trim().to_string())
    } else {
        None
    }
    .filter(|t| t.chars().count() <= s.fill_max)
}

/// Whether the selection is large enough to be searched alone.
pub fn checks_in_selection(s: &Searching, doc: &nex_core::Document) -> bool {
    let selected = doc.sel.end() - doc.sel.start();
    s.in_selection_threshold != 0 && !doc.has_multiple() && selected >= s.in_selection_threshold
}

/// Search > Find, Replace, Find in Files and Mark: opens the Find dialog
/// on `tab`, filled as Preferences > Searching asks.
pub fn open_find(app: &mut App, tab: usize) {
    let s = searching(app);
    let doc = &app.tab().doc;
    let seed = find_seed(&s, doc);
    let in_selection = checks_in_selection(&s, doc);
    let dir = doc
        .path
        .as_ref()
        .and_then(|p| p.parent())
        .map(|d| d.display().to_string());
    app.dialogs.open_find(tab, seed);
    let find = &mut app.dialogs.find;
    if s.in_selection_threshold != 0 {
        find.set_checked("IDC_IN_SELECTION_CHECK", in_selection);
    }
    if tab == 2 && s.fill_dir_from_doc {
        if let Some(dir) = dir {
            find.set_text("IDD_FINDINFILES_DIR_COMBO", dir);
        }
    }
}

// ----- Multi-Instance & Date ---------------------------------------------------------

/// The Panel State checkbox of a panel.
fn panel_checkbox(p: crate::panels::Panel) -> &'static str {
    use crate::panels::Panel;
    match p {
        Panel::ClipboardHistory => "IDC_CHECK_CLIPBOARDHISTORY",
        Panel::DocumentList => "IDC_CHECK_DOCLIST",
        Panel::Characters => "IDC_CHECK_CHARPANEL",
        Panel::FolderAsWorkspace => "IDC_CHECK_FILEBROWSER",
        Panel::Project(_) => "IDC_CHECK_PROJECTPANEL",
        Panel::DocumentMap => "IDC_CHECK_DOCMAP",
        Panel::FunctionList => "IDC_CHECK_FUNCLIST",
        // NotepadEX's own panels go with the plugins' panels
        Panel::Git
        | Panel::GitHub
        | Panel::MarkdownPreview
        | Panel::Agent
        | Panel::DataTree
        | Panel::Database
        | Panel::Semantic
        | Panel::Tests
        | Panel::Profiler
        | Panel::ScriptConsole
        | Panel::Hierarchy
        | Panel::Backlinks
        | Panel::Graph
        | Panel::Tags
        | Panel::Properties
        | Panel::Http
        | Panel::Help
        | Panel::SharedProject
        | Panel::Plugin(_)
        | Panel::Npp(_)
        | Panel::Todo => "IDC_CHECK_PLUGINPANEL",
    }
}

/// The open panels, kept in config.xml: their command ids.
pub fn panels_value(app: &App) -> String {
    app.panels
        .open
        .iter()
        // Zen Mode gives them back when it ends
        .chain(&app.zen.panels.open)
        // their plugins open these (crate::nexplugins, crate::npp)
        .filter(|p| {
            use crate::panels::Panel;
            // (the agent would ask its servers for models at every start)
            !matches!(p, Panel::Plugin(_) | Panel::Npp(_) | Panel::Agent)
        })
        .map(|p| p.command().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn panels_restore(app: &mut App, value: &str) {
    app.prefs_state.panels = Some(
        value
            .split_whitespace()
            .filter_map(|v| v.parse().ok())
            .collect(),
    );
}

/// Without a session or in multi-instance mode, a panel comes back only if
/// it is checked under "Panel State and [-nosession]".
fn panels_restricted(app: &App) -> bool {
    let page = app.dialogs.preference_page("Multi-Instance & Date");
    !app.session.persist || page.radio("IDC_MONOINST_RADIO") != "IDC_MONOINST_RADIO"
}

/// Whether the panels of Notepad++ plugins open at the last exit come back.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn plugin_panels_kept(app: &App) -> bool {
    let page = app.dialogs.preference_page("Multi-Instance & Date");
    !panels_restricted(app) || page.checked("IDC_CHECK_PLUGINPANEL")
}

/// Whether a panel open at the last exit comes back at the start.
pub fn panel_kept(app: &App, p: crate::panels::Panel) -> bool {
    let page = app.dialogs.preference_page("Multi-Instance & Date");
    !panels_restricted(app) || page.checked(panel_checkbox(p))
}

/// The same for NotepadEX's own panels: they go with the plugins' panels.
pub fn own_panels_kept(app: &App) -> bool {
    panel_kept(app, crate::panels::Panel::Agent)
}

impl State {
    /// The panels of config.xml do not come back: the workspace has its own
    /// (crate::workspace_panels).
    pub fn no_panels(&mut self) {
        self.panels = None;
    }
}

/// The first frame: the panels open at the last exit come back. Without a
/// session (-nosession) or in multi-instance mode, only those checked under
/// "Panel State and [-nosession]" do, as in Notepad++.
fn restore_panels(app: &mut App) {
    let Some(ids) = app.prefs_state.panels.take() else {
        return;
    };
    let page = app.dialogs.preference_page("Multi-Instance & Date");
    let restricted = panels_restricted(app);
    let wanted: Vec<crate::panels::Panel> = ids
        .into_iter()
        .filter_map(crate::panels::Panel::from_command)
        .filter(|p| !restricted || page.checked(panel_checkbox(*p)))
        .collect();
    for p in wanted {
        if !app.panels.is_open(p) {
            app.panels.toggle(p);
        }
    }
}

/// Another profile was picked: its panels take the place of the open ones.
pub fn replace_panels(app: &mut App) {
    for p in app.panels.open.clone() {
        // the profile does not say which of the plugins' were open
        if !matches!(p, crate::panels::Panel::Npp(_)) {
            app.panels.close(p);
        }
    }
    restore_panels(app);
}

/// "Reverse default date time order (short & long formats)".
pub fn reverse_date_order(app: &App) -> bool {
    app.dialogs
        .preference_page("Multi-Instance & Date")
        .checked("IDD_DATETIMEFORMAT_REVERSEORDER_CHECK")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_fall_back_and_clamp() {
        let mut d = DialogState::default();
        assert_eq!(number(&d, "x", 7, 0, 10), 7);
        d.set_text("x", " 42 ");
        assert_eq!(number(&d, "x", 7, 0, 10), 10);
        d.set_text("x", "abc");
        assert_eq!(number(&d, "x", 7, 0, 10), 7);
    }

    #[test]
    fn the_undo_limit_is_in_megabytes() {
        // a settings file from before the setting has no such text
        let mut d = DialogState::default();
        assert_eq!(undo_limit(&d), nex_core::DEFAULT_UNDO_LIMIT);
        defaults("Performance", &mut d);
        assert_eq!(undo_limit(&d), nex_core::DEFAULT_UNDO_LIMIT);
        d.set_text(UNDO_MB, "2");
        assert_eq!(undo_limit(&d), 2 * 1024 * 1024);
        d.set_text(UNDO_MB, "0");
        assert_eq!(undo_limit(&d), 0);
    }

    #[test]
    fn pages_grey_out_dependent_controls() {
        let mut d = DialogState::default();
        defaults("MISC.", &mut d);
        sync_page("MISC.", &mut d);
        assert!(!d.checked("IDC_CHECK_UPDATESILENTLY#disabled"));
        assert!(!d.checked("IDC_COMBO_AUTOUPDATE#disabled"));
        d.selected.insert("IDC_COMBO_FILEUPDATECHOICE".into(), 2);
        d.set_checked("IDC_CHECK_ENABLEDOCSWITCHER", false);
        sync_page("MISC.", &mut d);
        assert!(d.checked("IDC_CHECK_UPDATESILENTLY#disabled"));
        assert!(d.checked("IDC_CHECK_STYLEMRU#disabled"));
        assert!(!d.checked("IDC_CHECK_STYLEMRU"));

        let mut s = DialogState::default();
        defaults("Searching", &mut s);
        s.set_checked("IDC_CHECK_FILL_FIND_FIELD_WITH_SELECTED", false);
        sync_page("Searching", &mut s);
        assert!(s.checked("IDC_FILLFINDWHAT_THRESHOLD_EDIT#disabled"));
    }
}
