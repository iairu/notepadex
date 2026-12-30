//! Preferences > New Document, Default Directory, Recent Files History,
//! File Association and Backup, and what they change: the settings of new
//! documents, the folder of the Open and Save dialogs, the recent files at
//! the end of the File menu, the file types that open in NotepadEX, the
//! session snapshot and the backup copy made when a file is saved.
//!
//! The values live in the pages' [`DialogState`]s like every other
//! Preferences page; the recent files, the last used folder and the
//! registered extensions are history, kept in `<config dir>/file_history.txt`.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::resources::cmd;
use crate::scroll_menu::UiExt as _;
use egui::Ui;
use nex_core::{Encoding, Eol, Language};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const NEW_DOCUMENT: &str = "New Document";
pub const DEFAULT_DIRECTORY: &str = "Default Directory";
pub const RECENT_FILES: &str = "Recent Files History";
pub const FILE_ASSOCIATION: &str = "File Association";
pub const BACKUP: &str = "Backup";

/// The menu commands of the recent files: `IDM_FILEMENU_LASTONE + 1 + i`,
/// as in Notepad++.
pub const ID_RECENT: i32 = cmd::IDM_FILEMENU_LASTONE + 1;

/// Whether a command opens an entry of the recent files.
pub fn is_recent(id: i32) -> bool {
    (ID_RECENT..ID_RECENT + MAX_RECENT as i32).contains(&id)
}

/// Notepad++'s largest "Max. number of entries".
pub const MAX_RECENT: usize = 30;

/// The file types of File Association, as Notepad++ groups them; the last
/// group ("customize") takes any extension typed in.
pub const EXTENSION_GROUPS: &[(&str, &[&str])] = &[
    ("Notepad", &[".txt", ".log"]),
    ("ms ini/inf", &[".ini", ".inf"]),
    (
        "c, c++, objc",
        &[
            ".h",
            ".hh",
            ".hpp",
            ".hxx",
            ".c",
            ".cpp",
            ".cxx",
            ".cc",
            ".m",
            ".mm",
            ".vcxproj",
            ".vcproj",
            ".props",
            ".vsprops",
            ".manifest",
        ],
    ),
    ("java, c#, pascal", &[".java", ".cs", ".pas", ".pp", ".inc"]),
    (
        "web script",
        &[
            ".html", ".htm", ".shtml", ".shtm", ".hta", ".asp", ".aspx", ".css", ".js", ".json",
            ".mjs", ".jsm", ".jsp", ".php", ".php3", ".php4", ".php5", ".phps", ".phpt", ".phtml",
            ".xml", ".xhtml", ".xht", ".xul", ".kml", ".xaml", ".xsml",
        ],
    ),
    (
        "public script",
        &[
            ".sh", ".bsh", ".bash", ".bat", ".cmd", ".nsi", ".nsh", ".lua", ".pl", ".pm", ".py",
        ],
    ),
    ("property script", &[".rc", ".as", ".mx", ".vb", ".vbs"]),
    (
        "fortran, TeX, SQL",
        &[".f", ".for", ".f90", ".f95", ".f2k", ".tex", ".sql"],
    ),
    ("misc", &[".nfo", ".mak"]),
    ("customize", &[]),
];

/// What these pages keep beyond their controls.
#[derive(Default)]
pub struct State {
    /// Recent files, the most recent first.
    pub recent: Vec<PathBuf>,
    /// When they were closed, in milliseconds since 1970: which comes back
    /// first, a recent file or a document closed without saving
    /// ([`crate::closed_unsaved`]).
    closed_at: HashMap<PathBuf, u64>,
    /// Recent Folder as Workspace folders, the most recent first
    /// (crate::file_finder).
    pub folders: Vec<PathBuf>,
    /// What was picked in the command palette.
    pub palette: crate::palette_rank::History,
    /// The folder the last Open or Save As dialog ended in.
    last_dir: Option<PathBuf>,
    /// Extensions registered with File Association.
    registered: Vec<String>,
    /// Untitled tabs the user renamed: their name no longer follows the
    /// first line.
    pub renamed: HashSet<u64>,
    /// The revision of each untitled tab whose first line was looked at.
    named_at: HashMap<u64, u64>,
    /// Preferences was open in the last frame.
    prefs_were_open: bool,
    loaded: bool,
}

impl State {
    /// The tab `id` closed.
    pub fn forget(&mut self, id: u64) {
        self.renamed.remove(&id);
        self.named_at.remove(&id);
    }
}

/// The user-defined languages that are in "Default language", once they are
/// known.
static USER_LANGUAGES: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

/// The program is started again within a test.
#[cfg(test)]
pub fn forget_user_languages() {
    *USER_LANGUAGES.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The entries of "Default language" now.
pub fn default_languages() -> Vec<String> {
    let user = USER_LANGUAGES.lock().unwrap_or_else(|e| e.into_inner());
    language_names(user.as_deref().unwrap_or_default())
}

/// Puts the user-defined languages into "Default language" when there are
/// others than before.
pub fn fill_default_languages(app: &mut App) {
    let user = || app.udl.langs.iter().skip(1).map(|l| l.name.as_str());
    let first = {
        let mut held = USER_LANGUAGES.lock().unwrap_or_else(|e| e.into_inner());
        if held
            .as_ref()
            .is_some_and(|h| user().eq(h.iter().map(String::as_str)))
        {
            return;
        }
        let first = held.is_none();
        *held = Some(user().map(str::to_string).collect());
        first
    };
    let names = default_languages();
    let p = app.dialogs.preference_page_mut(NEW_DOCUMENT);
    const LIST: &str = "IDC_COMBO_DEFAULTLANG";
    let at = p.selected.get(LIST).copied().unwrap_or(0);
    // config.xml counts in the list that has them
    if !first {
        let old = p.items.get(LIST).cloned().unwrap_or_default();
        let moved = |at: usize| {
            let name = old.get(at);
            name.and_then(|o| names.iter().position(|n| n == o))
                .unwrap_or(0)
        };
        if moved(at) != at {
            p.selected.insert(LIST.into(), moved(at));
        }
        crate::profiles::renumber(&format!("Preferences/{NEW_DOCUMENT}/Select/{LIST}"), moved);
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    p.set_items(LIST, &names);
    // settings.json may name one of them
    app.config.look_again();
}

// ----- defaults --------------------------------------------------------------

/// The languages of "Default language": Normal text first, then the
/// others sorted as the drop-down list sorts them, user languages included.
pub fn language_names(user: &[String]) -> Vec<String> {
    let mut names: Vec<String> = nex_core::lang::LANGUAGES
        .iter()
        .filter(|l| l.lang_type != nex_core::LangType::TEXT && l.menu_id.is_some())
        .map(|l| l.short_name.to_string())
        .chain(user.iter().cloned())
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names.insert(0, nex_core::lang::normal_text().short_name.to_string());
    names
}

/// Notepad++'s defaults (`NppGUI`) for the pages of this module.
pub fn defaults(page: &str, d: &mut DialogState) {
    match page {
        NEW_DOCUMENT => {
            // Notepad++ makes Windows line endings; elsewhere the system's
            let eol = match Eol::platform_default() {
                Eol::Windows => "IDC_RADIO_F_WIN",
                _ => "IDC_RADIO_F_UNIX",
            };
            d.texts.insert("radio:IDC_RADIO_F_WIN".into(), eol.into());
            d.texts.insert(
                "radio:IDC_RADIO_ANSI".into(),
                "IDC_RADIO_UTF8_NO_BOM".into(),
            );
            d.set_checked("IDC_CHECK_OPENANSIASUTF8", true);
            let sets: Vec<&str> = nex_core::CHARACTER_SETS
                .iter()
                .map(|(_, _, n)| *n)
                .collect();
            d.set_items("IDC_COMBO_OTHERCP", &sets);
            d.set_enabled("IDC_COMBO_OTHERCP", false);
            let names = language_names(&[]);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            d.set_items("IDC_COMBO_DEFAULTLANG", &names);
        }
        DEFAULT_DIRECTORY => {
            d.set_enabled("IDC_OPENSAVEDIR_ALWAYSON_EDIT", false);
            d.set_enabled("IDD_OPENSAVEDIR_ALWAYSON_BROWSE_BUTTON", false);
        }
        RECENT_FILES => {
            d.set_text("IDC_EDIT_MAXNBFILEVAL", "10");
            d.texts.insert(
                "radio:IDC_RADIO_ONLYFILENAME".into(),
                "IDC_RADIO_FULLFILENAMEPATH".into(),
            );
            d.set_text("IDC_EDIT_CUSTOMIZELENGTHVAL", "100");
            d.set_enabled("IDC_EDIT_CUSTOMIZELENGTHVAL", false);
        }
        FILE_ASSOCIATION => {
            let groups: Vec<&str> = EXTENSION_GROUPS.iter().map(|(g, _)| *g).collect();
            d.set_items("IDC_REGEXT_LANG_LIST", &groups);
            d.set_items("IDC_REGEXT_LANGEXT_LIST", &[]);
            d.set_items("IDC_REGEXT_REGISTEREDEXTS_LIST", &[]);
            // no selection until one is clicked
            d.selected.insert("IDC_REGEXT_LANG_LIST".into(), usize::MAX);
            d.selected
                .insert("IDC_REGEXT_LANGEXT_LIST".into(), usize::MAX);
            d.selected
                .insert("IDC_REGEXT_REGISTEREDEXTS_LIST".into(), usize::MAX);
            d.set_enabled("IDC_ADDFROMLANGEXT_BUTTON", false);
            d.set_enabled("IDC_REMOVEEXT_BUTTON", false);
            if associations_supported() {
                // registered for this user: no administrator needed
                d.visibility
                    .insert("IDC_ADMINMUSTBEONMSG_STATIC".into(), false);
            } else {
                d.set_text(
                    "IDC_ADMINMUSTBEONMSG_STATIC",
                    "File types are associated in the system settings on this platform.",
                );
                for id in [
                    "IDC_REGEXT_LANG_LIST",
                    "IDC_REGEXT_LANGEXT_LIST",
                    "IDC_REGEXT_REGISTEREDEXTS_LIST",
                ] {
                    d.set_enabled(id, false);
                }
            }
        }
        BACKUP => {
            d.set_checked("IDC_CHECK_REMEMBERSESSION", true);
            d.set_checked("IDC_BACKUPDIR_RESTORESESSION_CHECK", true);
            d.set_checked("IDC_CHECK_KEEPCLOSED", true);
            d.set_checked("IDC_CHECK_KEEPUNDO", true);
            // the web app keeps its text in the browser
            for id in ["IDC_MASTERPASSWORD_BUTTON", "IDC_MASTERPASSWORD_STATIC"] {
                d.visibility.insert(id.into(), !crate::platform::IS_WEB);
            }
            d.set_text("IDC_BACKUPDIR_RESTORESESSION_EDIT", "7");
            d.set_text("IDD_BACKUPDIR_RESTORESESSION_PATH_EDIT", snapshot_path());
            d.set_enabled("IDC_BACKUPDIR_CHECK", false);
            d.set_enabled("IDC_BACKUPDIR_EDIT", false);
            d.set_enabled("IDD_BACKUPDIR_BROWSE_BUTTON", false);
        }
        _ => {}
    }
}

/// Where the session snapshot is kept, for the read-only "Backup path".
fn snapshot_path() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(dir) = nex_session::store::config_dir() {
        let mut path = dir.join("sessions").display().to_string();
        path.push(std::path::MAIN_SEPARATOR);
        return path;
    }
    "the browser's storage".into()
}

// ----- reading the pages -----------------------------------------------------

fn page<'a>(app: &'a App, title: &str) -> &'a DialogState {
    app.dialogs.preference_page(title)
}

fn number(s: &DialogState, id: &str, min: usize, max: usize, default: usize) -> usize {
    s.text(id)
        .trim()
        .parse::<usize>()
        .map(|n| n.clamp(min, max))
        .unwrap_or(default)
}

/// The line ending of new documents.
pub fn new_eol(app: &App) -> Eol {
    match page(app, NEW_DOCUMENT).radio("IDC_RADIO_F_WIN").as_str() {
        "IDC_RADIO_F_UNIX" => Eol::Unix,
        "IDC_RADIO_F_MAC" => Eol::Mac,
        _ => Eol::Windows,
    }
}

/// The encoding of new documents.
pub fn new_encoding(app: &App) -> Encoding {
    let p = page(app, NEW_DOCUMENT);
    match p.radio("IDC_RADIO_ANSI").as_str() {
        "IDC_RADIO_UTF8_NO_BOM" => Encoding::Utf8,
        "IDC_RADIO_UTF8" => Encoding::Utf8Bom,
        "IDC_RADIO_UTF16BIG" => Encoding::Utf16BeBom,
        "IDC_RADIO_UTF16SMALL" => Encoding::Utf16LeBom,
        "IDC_RADIO_OTHERCP" => {
            let i = p.selected.get("IDC_COMBO_OTHERCP").copied().unwrap_or(0);
            match nex_core::CHARACTER_SETS.get(i) {
                Some((_, cp, _)) => Encoding::CodePage(*cp),
                None => Encoding::Ansi,
            }
        }
        _ => Encoding::Ansi,
    }
}

/// The language of new documents; None for Normal text.
pub fn new_language(app: &App) -> Option<&'static Language> {
    let p = page(app, NEW_DOCUMENT);
    let i = p
        .selected
        .get("IDC_COMBO_DEFAULTLANG")
        .copied()
        .unwrap_or(0);
    let name = p.items.get("IDC_COMBO_DEFAULTLANG")?.get(i)?;
    if i == 0 {
        return None;
    }
    if app.udl.langs.iter().any(|l| l.name == *name) {
        return Some(crate::udl::language(name));
    }
    nex_core::lang::LANGUAGES
        .iter()
        .find(|l| l.short_name == name.as_str())
}

/// The settings of a new document: line ending, encoding and language.
pub fn setup_new_document(app: &mut App) {
    let (eol, encoding, language) = (new_eol(app), new_encoding(app), new_language(app));
    let tab = app.tab();
    tab.doc.eol = eol;
    tab.doc.encoding = encoding;
    let id = tab.id;
    if let Some(l) = language {
        app.lsp.chosen.insert(id, l);
    }
}

/// "Always open a new document in addition at startup".
pub fn new_document_at_startup(app: &App) -> bool {
    page(app, NEW_DOCUMENT).checked("IDC_CHECK_ADDNEWDOCONSTARTUP")
}

/// A file just opened that holds only ASCII is ANSI, unless new documents
/// are UTF-8 and "Apply to opened ANSI files" is on (Notepad++'s rule).
pub fn opened_encoding(app: &App, doc: &mut nex_core::Document) {
    if doc.encoding != Encoding::Utf8 || doc.len_bytes() != doc.len_chars() {
        return;
    }
    let p = page(app, NEW_DOCUMENT);
    let as_utf8 = p.radio("IDC_RADIO_ANSI") == "IDC_RADIO_UTF8_NO_BOM"
        && p.checked("IDC_CHECK_OPENANSIASUTF8");
    if !as_utf8 {
        doc.encoding = Encoding::Ansi;
    }
}

/// "Remember current session for next launch".
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn remember_session(app: &App) -> bool {
    page(app, BACKUP).checked("IDC_CHECK_REMEMBERSESSION")
}

/// "Enable session snapshot and periodic backup": unsaved changes are kept
/// in the session and quitting does not ask about them.
pub fn snapshot_mode(app: &App) -> bool {
    let p = page(app, BACKUP);
    crate::platform::IS_WEB
        || (p.checked("IDC_CHECK_REMEMBERSESSION")
            && p.checked("IDC_BACKUPDIR_RESTORESESSION_CHECK"))
}

/// Seconds between two snapshots of a changing session.
pub fn snapshot_seconds(app: &App) -> f64 {
    number(
        page(app, BACKUP),
        "IDC_BACKUPDIR_RESTORESESSION_EDIT",
        1,
        86_400,
        7,
    ) as f64
}

/// "Remember inaccessible files from past session".
pub fn keep_absent_files(app: &App) -> bool {
    page(app, BACKUP).checked("IDC_CHECK_KEEPABSENTFILESINSESSION")
}

/// "Open all files of folder instead of launching Folder as Workspace on
/// folder dropping".
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn drop_folder_opens_files(app: &App) -> bool {
    page(app, DEFAULT_DIRECTORY).checked("IDC_OPENSAVEDIR_CHECK_DROPFOLDEROPENFILES")
}

// ----- Default Directory -----------------------------------------------------

/// The folder the Open and Save As dialogs start in.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn dialog_dir(app: &mut App) -> Option<PathBuf> {
    let p = page(app, DEFAULT_DIRECTORY);
    match p.radio("IDC_OPENSAVEDIR_FOLLOWCURRENT_RADIO").as_str() {
        "IDC_OPENSAVEDIR_REMEMBERLAST_RADIO" => {
            load(app);
            app.file_prefs.last_dir.clone()
        }
        "IDC_OPENSAVEDIR_ALWAYSON_RADIO" => {
            let dir = expand_vars(p.text("IDC_OPENSAVEDIR_ALWAYSON_EDIT").trim());
            (!dir.is_empty()).then(|| PathBuf::from(dir))
        }
        _ => app
            .tab()
            .doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf),
    }
}

/// The Open or Save As dialog ended on `path`: its folder is the last used.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn used_path(app: &mut App, path: &Path) {
    let dir = if crate::drives::is_dir(path) == Some(true) {
        Some(path.to_path_buf())
    } else {
        path.parent().map(Path::to_path_buf)
    };
    if let Some(dir) = dir {
        load(app);
        if app.file_prefs.last_dir.as_ref() != Some(&dir) {
            app.file_prefs.last_dir = Some(dir);
            store(app);
        }
    }
}

/// `%NAME%` (and `$NAME` outside Windows) replaced by the environment
/// variable, as Notepad++ expands the default directory.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn expand_vars(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match std::env::var(&after[..end]) {
                Ok(v) => {
                    out.push_str(&v);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    if !cfg!(windows) {
        if let Some(home) = out.strip_prefix("~/") {
            if let Ok(h) = std::env::var("HOME") {
                out = format!("{h}/{home}");
            }
        }
    }
    out
}

/// Files and folders dropped onto the window, as Notepad++ takes them:
/// files are opened; folders open as workspaces, or all their files are
/// opened with "Open all files of folder" on, after a question when they
/// are many. Folders and files together
/// are refused in the workspace mode.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn open_dropped(app: &mut App, paths: Vec<PathBuf>) {
    let open_all = drop_folder_opens_files(app);
    // (they can be on a slow drive)
    let look = move || {
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
            paths.into_iter().partition(|p| p.is_dir());
        let which = crate::drag_open::Which {
            hidden: true,
            links: true,
        };
        let mut all = Vec::new();
        for f in folders.iter().filter(|_| open_all) {
            all.extend(crate::drag_open::files_in(f, which));
        }
        (folders, files, all)
    };
    crate::opening::aside(app, look, move |app, (folders, files, mut all)| {
        if open_all || folders.is_empty() {
            all.extend(files);
            crate::drag_open::open_or_ask(app, all);
        } else if !files.is_empty() {
            app.dialogs.message(
                "Invalid action",
                "You can only drop files or folders but not both, because you're in dropping Folder as Project mode.\n\
                 You have to enable \"Open all files of folder instead of launching Folder as Workspace on folder dropping\" \
                 in \"Default Directory\" section of Preferences dialog to make this operation work.",
            );
        } else {
            for f in folders {
                crate::file_finder::add_folder(app, f);
            }
        }
    });
}

// ----- Recent Files History -------------------------------------------------

fn max_recent(app: &App) -> usize {
    number(
        page(app, RECENT_FILES),
        "IDC_EDIT_MAXNBFILEVAL",
        0,
        MAX_RECENT,
        10,
    )
}

/// A file was closed: it goes to the top of the recent files.
pub fn closed(app: &mut App, path: &Path) {
    if crate::platform::IS_WEB || app.tabs.iter().any(|t| t.doc.path.as_deref() == Some(path)) {
        return;
    }
    load(app);
    let max = max_recent(app);
    if max == 0 {
        return;
    }
    let recent = &mut app.file_prefs.recent;
    recent.retain(|p| p != path);
    recent.insert(0, path.to_path_buf());
    recent.truncate(max);
    let now = crate::session::now_ms();
    app.file_prefs.closed_at.insert(path.to_path_buf(), now);
    store(app);
}

/// A file was opened: it leaves the recent files.
pub fn opened(app: &mut App, path: &Path) {
    load(app);
    let before = app.file_prefs.recent.len();
    app.file_prefs.recent.retain(|p| p != path);
    if app.file_prefs.recent.len() != before {
        store(app);
    }
}

/// The text of a recent file's menu entry: its number, then the file as
/// Display asks (name only, full path, or the path shortened with "...").
pub fn recent_label(app: &App, index: usize, path: &Path) -> String {
    let p = page(app, RECENT_FILES);
    let full = path.display().to_string();
    let shown = match p.radio("IDC_RADIO_ONLYFILENAME").as_str() {
        "IDC_RADIO_ONLYFILENAME" => path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(full),
        "IDC_RADIO_CUSTOMIZELENTH" => {
            compact_path(&full, number(p, "IDC_EDIT_CUSTOMIZELENGTHVAL", 1, 259, 100))
        }
        _ => full,
    };
    format!("{}: {shown}", index + 1)
}

/// A path cut to `max` characters with "..." in the middle, keeping the
/// file name, like Windows' `PathCompactPathEx`.
pub fn compact_path(path: &str, max: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max {
        return path.to_string();
    }
    let sep = chars
        .iter()
        .rposition(|c| *c == '\\' || *c == '/')
        .unwrap_or(0);
    let name: String = chars[sep..].iter().collect();
    let name_len = chars.len() - sep;
    if name_len + 3 >= max {
        // only the file name fits, and maybe not all of it
        let name: String = chars[sep + usize::from(sep > 0 || chars[0] == '/')..]
            .iter()
            .collect();
        let n = name.chars().count();
        if n <= max {
            return name;
        }
        let keep = max.saturating_sub(3);
        return name.chars().take(keep).collect::<String>()
            + &"...".chars().take(max - keep).collect::<String>();
    }
    let head: String = chars[..max - 3 - name_len].iter().collect();
    format!("{head}...{name}")
}

/// The recent files at the end of the File menu, before Exit: in the menu
/// itself or in a Recent Files submenu.
pub fn recent_menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    let recent = &app.file_prefs.recent;
    let unsaved = crate::closed_unsaved::any(app);
    if recent.is_empty() && !unsaved {
        return;
    }
    let entries = |ui: &mut Ui, clicked: &mut Option<i32>| {
        for (id, text) in [
            (
                cmd::IDM_FILE_RESTORELASTCLOSEDFILE,
                "Restore Recent Closed File",
            ),
            (cmd::IDM_OPEN_ALL_RECENT_FILE, "Open All Recent Files"),
            (cmd::IDM_CLEAN_RECENT_FILE_LIST, "Empty Recent Files List"),
        ] {
            if recent.is_empty() && id != cmd::IDM_FILE_RESTORELASTCLOSEDFILE {
                continue;
            }
            let mut button = egui::Button::new(text);
            if let Some(s) = app.shortcut_text.get(&id) {
                button = button.shortcut_text(s.as_str());
            }
            if ui.add(button).clicked() {
                *clicked = Some(id);
            }
        }
        crate::closed_unsaved::menu(app, ui, clicked);
        if recent.is_empty() {
            return;
        }
        ui.separator();
        for (i, path) in recent.iter().enumerate() {
            let label = recent_label(app, i, path);
            if ui
                .button(label)
                .on_hover_text(path.display().to_string())
                .clicked()
            {
                *clicked = Some(ID_RECENT + i as i32);
            }
        }
    };
    if page(app, RECENT_FILES).checked("IDC_CHECK_INSUBMENU") {
        ui.scroll_menu_button("Recent Files", |ui| entries(ui, clicked));
    } else {
        entries(ui, clicked);
    }
    ui.separator();
}

/// The file closed last, and when (0 when that is not known).
pub fn last_closed(app: &App) -> Option<(PathBuf, u64)> {
    let s = &app.file_prefs;
    let path = s.recent.first()?.clone();
    let at = s.closed_at.get(&path).copied().unwrap_or(0);
    Some((path, at))
}

/// File menu commands of the recent files. Returns false for others.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        cmd::IDM_FILE_RESTORELASTCLOSEDFILE => {
            load(app);
            crate::closed_unsaved::restore_last(app);
        }
        cmd::IDM_OPEN_ALL_RECENT_FILE => {
            load(app);
            let recent = app.file_prefs.recent.clone();
            crate::opening::open_all(app, recent);
        }
        cmd::IDM_CLEAN_RECENT_FILE_LIST => {
            app.file_prefs.recent.clear();
            store(app);
        }
        _ if (ID_RECENT..ID_RECENT + MAX_RECENT as i32).contains(&id) => {
            let i = (id - ID_RECENT) as usize;
            if let Some(path) = app.file_prefs.recent.get(i).cloned() {
                app.open_path(&path);
            }
        }
        _ => return false,
    }
    true
}

/// A file that was to be opened is not there: a recent file then leaves the
/// list, as Notepad++ offers to do, and true is returned.
pub fn gone(app: &mut App, path: &Path) -> bool {
    load(app);
    if !app.file_prefs.recent.iter().any(|p| p == path) {
        return false;
    }
    app.file_prefs.recent.retain(|p| p != path);
    store(app);
    app.dialogs.message(
        "Open file",
        format!(
            "\"{}\" doesn't exist anymore.\nIt is removed from the recent files.",
            path.display()
        ),
    );
    true
}

// ----- the history file ------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
fn history_file() -> Option<PathBuf> {
    Some(nex_session::store::config_dir()?.join("file_history.txt"))
}

#[cfg(target_arch = "wasm32")]
fn history_file() -> Option<PathBuf> {
    None
}

/// The history in its stored form, one `kind=value` per line.
pub fn history_text(s: &State) -> String {
    let mut out = String::new();
    if let Some(d) = &s.last_dir {
        out += &format!("lastdir={}\n", d.display());
    }
    for p in &s.recent {
        out += &format!("recent={}\n", p.display());
        if let Some(at) = s.closed_at.get(p) {
            out += &format!("closed={at} {}\n", p.display());
        }
    }
    for f in &s.folders {
        out += &format!("folder={}\n", f.display());
    }
    for e in &s.registered {
        out += &format!("assoc={e}\n");
    }
    for line in s.palette.lines() {
        out += &format!("palette={line}\n");
    }
    out
}

pub fn parse_history(text: &str, s: &mut State) {
    // (older versions wrote `\\?\C:\x`)
    let plain = |v: &str| nex_core::fs::plain(PathBuf::from(v));
    for line in text.lines() {
        match line.split_once('=') {
            Some(("lastdir", v)) if !v.is_empty() => s.last_dir = Some(plain(v)),
            Some(("recent", v)) if !v.is_empty() => s.recent.push(plain(v)),
            Some(("closed", v)) => {
                if let Some((at, path)) = v.split_once(' ') {
                    if let Ok(at) = at.parse() {
                        s.closed_at.insert(plain(path), at);
                    }
                }
            }
            Some(("folder", v)) if !v.is_empty() => s.folders.push(plain(v)),
            Some(("palette", v)) => s.palette.read(v),
            Some(("assoc", v)) if !v.is_empty() => s.registered.push(v.to_string()),
            _ => {}
        }
    }
}

/// Reads the history once. Files that are gone leave it, unless "Don't
/// check at launch time" is on.
pub fn load(app: &mut App) {
    if app.file_prefs.loaded {
        return;
    }
    app.file_prefs.loaded = true;
    if let Some(text) = history_file().and_then(|f| std::fs::read_to_string(f).ok()) {
        parse_history(&text, &mut app.file_prefs);
    }
    let check = !page(app, RECENT_FILES).checked("IDC_CHECK_DONTCHECKHISTORY");
    let max = max_recent(app);
    app.file_prefs.recent.truncate(max);
    if check {
        drop_gone(app);
    }
    #[cfg(windows)]
    {
        crate::platform::update_association_icons(app.file_prefs.registered.clone());
        crate::platform::leave_scripts_to_windows();
    }
}

/// Takes the files that are gone out of the recent files. One can be on a
/// network drive whose server does not answer for minutes: another thread
/// looks, and all are listed until it knows.
fn drop_gone(app: &mut App) {
    let s = &app.file_prefs;
    if s.recent.is_empty() {
        return;
    }
    let listed: Vec<_> = (s.recent.iter())
        .map(|p| (p.clone(), s.closed_at.get(p).copied()))
        .collect();
    let look = move || -> HashMap<PathBuf, Option<u64>> {
        listed.into_iter().filter(|(p, _)| !there(p)).collect()
    };
    crate::opening::aside(app, look, |app, gone| {
        let s = &mut app.file_prefs;
        let closed_at = &s.closed_at;
        // (one that was closed meanwhile is there again)
        s.recent.retain(|p| {
            gone.get(p)
                .is_none_or(|at| *at != closed_at.get(p).copied())
        });
    });
}

fn there(path: &Path) -> bool {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    crate::opening::tests::be_slow(path);
    path.exists()
}

pub fn store(app: &App) {
    if let Some(file) = history_file() {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = nex_core::safe_write::write_quick(file, history_text(&app.file_prefs));
    }
}

// ----- Backup on save ---------------------------------------------------------

/// How "Backup on save" copies a file about to be overwritten by Save:
/// `name.bak` next to it, or `nppBackup/name.YYYY-MM-DD_HHMMSS.bak` for the
/// verbose backup; both in the custom directory when one is set.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub struct Backup {
    path: PathBuf,
    target: PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
impl Backup {
    /// Makes the copy, on whichever thread saves. Fails with where it
    /// should have gone, for the user to be asked.
    pub fn copy(&self) -> Result<(), PathBuf> {
        match self.place() {
            // (the backup before it is there until this one is whole)
            Some(to) => nex_core::safe_write::copy(&self.path, to).map_err(|_| self.target.clone()),
            None => Ok(()),
        }
    }

    /// Where the copy goes, its folder made; None without a file to copy.
    pub fn place(&self) -> Option<&Path> {
        if !self.path.is_file() {
            return None;
        }
        if let Some(dir) = self.target.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Some(&self.target)
    }
}

/// What "Backup on save" asks for when `path` is saved now, if anything.
/// Does not look at the disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn backup(app: &App, path: &Path) -> Option<Backup> {
    let p = page(app, BACKUP);
    let verbose = match p.radio("IDC_RADIO_BKNONE").as_str() {
        "IDC_RADIO_BKSIMPLE" => false,
        "IDC_RADIO_BKVERBOSE" => true,
        _ => return None,
    };
    let custom = expand_vars(p.text("IDC_BACKUPDIR_EDIT").trim());
    let dir = if p.checked("IDC_BACKUPDIR_CHECK") && !custom.is_empty() {
        PathBuf::from(custom)
    } else {
        let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
        if verbose {
            parent.join("nppBackup")
        } else {
            parent
        }
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let target = if verbose {
        dir.join(format!(
            "{name}.{}.bak",
            stamp(crate::platform::clock_secs())
        ))
    } else {
        dir.join(format!("{name}.bak"))
    };
    Some(Backup {
        path: path.to_path_buf(),
        target,
    })
}

/// "2026-12-11 14:03:22", local time.
pub fn when(timestamp_ms: i64) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let offset = crate::platform::utc_offset_secs();
    #[cfg(target_arch = "wasm32")]
    let offset = 0;
    let s = stamp(timestamp_ms.div_euclid(1000) + offset);
    // YYYY-MM-DD_HHMMSS
    match s.split_once('_') {
        Some((d, t)) if t.len() == 6 => format!("{d} {}:{}:{}", &t[..2], &t[2..4], &t[4..]),
        _ => s,
    }
}

/// `YYYY-MM-DD_HHMMSS` of a local time in seconds since 1970.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn stamp(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil date from days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

// ----- File Association -------------------------------------------------------

/// Whether this platform lets NotepadEX register file types.
pub fn associations_supported() -> bool {
    !crate::platform::IS_WEB && (cfg!(windows) || cfg!(target_os = "linux"))
}

fn refresh_association_lists(app: &mut App) {
    load(app);
    let registered = app.file_prefs.registered.clone();
    let p = app.dialogs.preference_page_mut(FILE_ASSOCIATION);
    let mut sorted = registered.clone();
    sorted.sort_by_key(|e| e.to_lowercase());
    let items: Vec<&str> = sorted.iter().map(String::as_str).collect();
    p.set_items("IDC_REGEXT_REGISTEREDEXTS_LIST", &items);
    let group = p
        .selected
        .get("IDC_REGEXT_LANG_LIST")
        .copied()
        .unwrap_or(usize::MAX);
    let customize = group == EXTENSION_GROUPS.len() - 1;
    p.visibility
        .insert("IDC_REGEXT_LANGEXT_LIST".into(), !customize);
    p.visibility.insert("IDC_CUSTOMEXT_EDIT".into(), customize);
    let offered: Vec<&str> = EXTENSION_GROUPS
        .get(group)
        .map(|(_, exts)| {
            exts.iter()
                .copied()
                .filter(|e| !registered.iter().any(|r| r.eq_ignore_ascii_case(e)))
                .collect()
        })
        .unwrap_or_default();
    p.set_items("IDC_REGEXT_LANGEXT_LIST", &offered);
}

fn register(app: &mut App, ext: &str) {
    let ext = ext.trim().to_lowercase();
    if ext.len() < 2 || app.file_prefs.registered.contains(&ext) {
        return;
    }
    match crate::platform::associate(&ext, true) {
        Ok(()) => {
            app.file_prefs.registered.push(ext);
            store(app);
        }
        Err(e) => app.dialogs.message(
            "File Association",
            format!("{ext} could not be registered.\n{e}"),
        ),
    }
}

fn unregister(app: &mut App, ext: &str) {
    match crate::platform::associate(ext, false) {
        Ok(()) => {
            app.file_prefs.registered.retain(|r| r != ext);
            store(app);
        }
        Err(e) => app.dialogs.message(
            "File Association",
            format!("{ext} could not be unregistered.\n{e}"),
        ),
    }
}

fn file_association_event(app: &mut App, ev: &DialogEvents) {
    let selected = |app: &App, id: &str| -> Option<String> {
        let p = page(app, FILE_ASSOCIATION);
        let i = *p.selected.get(id)?;
        p.items.get(id)?.get(i).cloned()
    };
    let add = ev.clicked.as_deref() == Some("IDC_ADDFROMLANGEXT_BUTTON")
        || ev.submitted.as_deref() == Some("IDC_REGEXT_LANGEXT_LIST")
        || ev.submitted.as_deref() == Some("IDC_CUSTOMEXT_EDIT");
    let remove = ev.clicked.as_deref() == Some("IDC_REMOVEEXT_BUTTON")
        || ev.submitted.as_deref() == Some("IDC_REGEXT_REGISTEREDEXTS_LIST");
    let group = page(app, FILE_ASSOCIATION)
        .selected
        .get("IDC_REGEXT_LANG_LIST")
        .copied();
    let customize = group == Some(EXTENSION_GROUPS.len() - 1);
    if add {
        let ext = if customize {
            Some(
                page(app, FILE_ASSOCIATION)
                    .text("IDC_CUSTOMEXT_EDIT")
                    .to_string(),
            )
        } else {
            selected(app, "IDC_REGEXT_LANGEXT_LIST")
        };
        if let Some(ext) = ext {
            register(app, &ext);
        }
        let p = app.dialogs.preference_page_mut(FILE_ASSOCIATION);
        p.set_text("IDC_CUSTOMEXT_EDIT", "");
        p.selected
            .insert("IDC_REGEXT_LANGEXT_LIST".into(), usize::MAX);
        p.set_enabled("IDC_ADDFROMLANGEXT_BUTTON", false);
    }
    if remove {
        if let Some(ext) = selected(app, "IDC_REGEXT_REGISTEREDEXTS_LIST") {
            unregister(app, &ext);
        }
        let p = app.dialogs.preference_page_mut(FILE_ASSOCIATION);
        p.selected
            .insert("IDC_REGEXT_REGISTEREDEXTS_LIST".into(), usize::MAX);
        p.set_enabled("IDC_REMOVEEXT_BUTTON", false);
    }
    let p = app.dialogs.preference_page_mut(FILE_ASSOCIATION);
    match ev.changed.as_deref() {
        Some("IDC_REGEXT_LANG_LIST") => {
            p.selected
                .insert("IDC_REGEXT_LANGEXT_LIST".into(), usize::MAX);
            p.set_enabled("IDC_ADDFROMLANGEXT_BUTTON", false);
        }
        Some("IDC_REGEXT_LANGEXT_LIST") => p.set_enabled("IDC_ADDFROMLANGEXT_BUTTON", true),
        Some("IDC_REGEXT_REGISTEREDEXTS_LIST") => p.set_enabled("IDC_REMOVEEXT_BUTTON", true),
        Some("IDC_CUSTOMEXT_EDIT") => {
            // a first letter typed gets its dot
            let text = p.text("IDC_CUSTOMEXT_EDIT").to_string();
            let text = if text.chars().count() == 1 && !text.starts_with('.') {
                format!(".{text}")
            } else {
                text
            };
            let ok = text.chars().count() > 1;
            p.set_text("IDC_CUSTOMEXT_EDIT", text);
            p.set_enabled("IDC_ADDFROMLANGEXT_BUTTON", ok);
        }
        _ => {}
    }
    refresh_association_lists(app);
}

// ----- the pages' controls ------------------------------------------------------

/// Greys out what the other controls of a page make meaningless, as
/// Notepad++ does.
pub fn update_enabled(p: &mut DialogState, title: &str) {
    match title {
        NEW_DOCUMENT => {
            let enc = p.radio("IDC_RADIO_ANSI");
            p.set_enabled("IDC_CHECK_OPENANSIASUTF8", enc == "IDC_RADIO_UTF8_NO_BOM");
            p.set_enabled("IDC_COMBO_OTHERCP", enc == "IDC_RADIO_OTHERCP");
        }
        DEFAULT_DIRECTORY => {
            let always =
                p.radio("IDC_OPENSAVEDIR_FOLLOWCURRENT_RADIO") == "IDC_OPENSAVEDIR_ALWAYSON_RADIO";
            p.set_enabled("IDC_OPENSAVEDIR_ALWAYSON_EDIT", always);
            p.set_enabled("IDD_OPENSAVEDIR_ALWAYSON_BROWSE_BUTTON", always);
        }
        RECENT_FILES => {
            let custom = p.radio("IDC_RADIO_ONLYFILENAME") == "IDC_RADIO_CUSTOMIZELENTH";
            p.set_enabled("IDC_EDIT_CUSTOMIZELENGTHVAL", custom);
        }
        BACKUP => {
            let remember = p.checked("IDC_CHECK_REMEMBERSESSION");
            if !remember {
                p.set_checked("IDC_BACKUPDIR_RESTORESESSION_CHECK", false);
            }
            let snapshot = p.checked("IDC_BACKUPDIR_RESTORESESSION_CHECK");
            p.set_enabled("IDC_BACKUPDIR_RESTORESESSION_CHECK", remember);
            p.set_enabled("IDC_BACKUPDIR_RESTORESESSION_EDIT", snapshot);
            p.set_enabled("IDC_CHECK_KEEPUNDO", snapshot && !crate::platform::IS_WEB);
            p.set_enabled("IDD_BACKUPDIR_RESTORESESSION_PATH_EDIT", snapshot);
            let backup = p.radio("IDC_RADIO_BKNONE") != "IDC_RADIO_BKNONE";
            let custom = backup && p.checked("IDC_BACKUPDIR_CHECK");
            p.set_enabled("IDC_BACKUPDIR_CHECK", backup);
            p.set_enabled("IDC_BACKUPDIR_EDIT", custom);
            p.set_enabled("IDD_BACKUPDIR_BROWSE_BUTTON", custom);
        }
        _ => {}
    }
}

/// Something was done on a Preferences page.
pub fn page_event(app: &mut App, title: &str, ev: &DialogEvents) {
    let browse = match (title, ev.clicked.as_deref()) {
        (DEFAULT_DIRECTORY, Some("IDD_OPENSAVEDIR_ALWAYSON_BROWSE_BUTTON")) => {
            Some("IDC_OPENSAVEDIR_ALWAYSON_EDIT")
        }
        (BACKUP, Some("IDD_BACKUPDIR_BROWSE_BUTTON")) => Some("IDC_BACKUPDIR_EDIT"),
        _ => None,
    };
    if let Some(field) = browse {
        if let Some(dir) = crate::platform::pick_folder() {
            app.dialogs
                .preference_page_mut(title)
                .set_text(field, dir.display().to_string());
        }
    }
    match title {
        FILE_ASSOCIATION => file_association_event(app, ev),
        RECENT_FILES if ev.changed.as_deref() == Some("IDC_EDIT_MAXNBFILEVAL") => {
            load(app);
            let max = max_recent(app);
            if app.file_prefs.recent.len() > max {
                app.file_prefs.recent.truncate(max);
                store(app);
            }
        }
        _ => {}
    }
    update_enabled(app.dialogs.preference_page_mut(title), title);
}

/// Called once per frame.
pub fn poll(app: &mut App) {
    fill_default_languages(app);
    let open = app.dialogs.preferences_open;
    if open && !app.file_prefs.prefs_were_open {
        // the lists that depend on what is loaded now
        refresh_association_lists(app);
        for title in [NEW_DOCUMENT, DEFAULT_DIRECTORY, RECENT_FILES, BACKUP] {
            update_enabled(app.dialogs.preference_page_mut(title), title);
        }
    }
    app.file_prefs.prefs_were_open = open;
    if !app.file_prefs.loaded && !crate::platform::IS_WEB {
        load(app);
    }
    first_line_names(app);
}

/// "Use the first line of document as untitled tab name".
fn first_line_names(app: &mut App) {
    if !page(app, NEW_DOCUMENT).checked("IDC_CHECK_USECONTENTASTABNAME") {
        return;
    }
    for i in 0..app.tabs.len() {
        let t = &app.tabs[i];
        if t.doc.path.is_some() || app.file_prefs.renamed.contains(&t.id) {
            continue;
        }
        let revision = t.doc.revision();
        if app.file_prefs.named_at.insert(t.id, revision) == Some(revision) {
            continue;
        }
        let name = tab_name_from(&t.doc.line_text(0));
        if name.is_empty() || name == t.untitled {
            continue;
        }
        if app.tabs.iter().any(|o| o.name() == name) {
            continue;
        }
        app.tabs[i].untitled = name;
    }
}

/// A first line made a tab name: trimmed, without the characters a file
/// name cannot hold, at most 63 characters (Notepad++'s `normalizeTabName`).
pub fn tab_name_from(line: &str) -> String {
    let clean: String = line
        .trim()
        .chars()
        .filter(|c| !"\\/:*?\"<>|\t\r\n".contains(*c))
        .take(63)
        .collect();
    clean.trim().to_string()
}

/// `mimeapps.list` with `app` made (or no longer) the default application
/// of `mime` under `[Default Applications]`.
// Used on Linux only.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn set_mime_default(text: &str, mime: &str, app: &str, register: bool) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let start = lines
        .iter()
        .position(|l| l.trim() == "[Default Applications]");
    let start = match start {
        Some(i) => i,
        None => {
            if !register {
                return text.to_string();
            }
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Default Applications]".into());
            lines.len() - 1
        }
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |i| start + 1 + i);
    let key = format!("{mime}=");
    let found = (start + 1..end).find(|&i| lines[i].starts_with(&key));
    match (found, register) {
        (Some(i), true) => lines[i] = format!("{key}{app};"),
        (None, true) => lines.insert(end, format!("{key}{app};")),
        (Some(i), false) => {
            let rest: Vec<&str> = lines[i][key.len()..]
                .split(';')
                .filter(|a| !a.is_empty() && *a != app)
                .collect();
            if rest.is_empty() {
                lines.remove(i);
            } else {
                lines[i] = format!("{key}{};", rest.join(";"));
            }
        }
        (None, false) => {}
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compacts_paths_like_windows() {
        assert_eq!(compact_path("C:\\a\\b.txt", 20), "C:\\a\\b.txt");
        assert_eq!(
            compact_path("C:\\Users\\me\\Documents\\notes.txt", 20),
            "C:\\User...\\notes.txt"
        );
        assert_eq!(compact_path("/home/me/very/long/file.txt", 12), "file.txt");
        assert_eq!(
            compact_path("/x/abcdefghijklmnop.txt", 10).chars().count(),
            10
        );
    }

    #[test]
    fn mimeapps_defaults() {
        let t = set_mime_default("", "text/x-python", "notepadex.desktop", true);
        assert_eq!(
            t,
            "[Default Applications]\ntext/x-python=notepadex.desktop;\n"
        );
        let t = set_mime_default(&t, "text/x-python", "notepadex.desktop", false);
        assert_eq!(t, "[Default Applications]\n");
        let t = set_mime_default(
            "[Added Associations]\na=b;\n[Default Applications]\ntext/plain=gedit.desktop;\n",
            "text/plain",
            "notepadex.desktop",
            true,
        );
        assert!(t.contains("text/plain=notepadex.desktop;"));
        assert!(t.contains("a=b;"));
    }

    #[test]
    fn verbose_backup_stamp() {
        assert_eq!(stamp(0), "1970-01-01_000000");
        assert_eq!(stamp(1_700_000_000), "2023-11-14_221320");
    }

    #[test]
    fn tab_names_from_first_lines() {
        assert_eq!(tab_name_from("  My: notes?  "), "My notes");
        assert_eq!(tab_name_from(""), "");
        assert_eq!(tab_name_from(&"x".repeat(100)).len(), 63);
    }

    #[test]
    fn history_of_older_versions() {
        let mut s = State::default();
        let text = concat!(
            "recent=\\\\?\\C:\\notes\\a.drawio\n",
            "closed=5 \\\\?\\C:\\notes\\a.drawio\n",
            "folder=\\\\?\\UNC\\srv\\share\n"
        );
        parse_history(text, &mut s);
        assert_eq!(s.recent, [Path::new(r"C:\notes\a.drawio")]);
        assert_eq!(s.closed_at.get(&s.recent[0]), Some(&5));
        assert_eq!(s.folders, [Path::new(r"\\srv\share")]);
    }

    #[test]
    fn history_with_the_old_name_of_the_plugins_menu() {
        let mut old = crate::palette_rank::History::default();
        old.add("NPP Plug-Ins: Converter: ASCII -> HEX");
        let mut back = crate::palette_rank::History::default();
        old.lines().for_each(|l| back.read(&l));
        let places = back.places();
        assert!(places.contains_key("Plugins: Converter: ASCII -> HEX"));
    }

    #[test]
    fn history_round_trips() {
        let mut palette = crate::palette_rank::History::default();
        palette.add("Help: About Zed");
        palette.add("File: Save As...");
        let s = State {
            palette,
            last_dir: Some(PathBuf::from("/tmp")),
            recent: vec![PathBuf::from("/a.txt"), PathBuf::from("/b c.txt")],
            registered: vec![".txt".into()],
            folders: vec![PathBuf::from("/src/project")],
            ..Default::default()
        };
        let mut back = State::default();
        parse_history(&history_text(&s), &mut back);
        assert_eq!(back.last_dir, s.last_dir);
        assert_eq!(back.recent, s.recent);
        assert_eq!(back.folders, s.folders);
        assert_eq!(back.registered, s.registered);
        assert_eq!(back.palette, s.palette);
    }

    #[test]
    fn expands_environment_variables() {
        std::env::set_var("NEX_TEST_DIR", "/tmp/x");
        assert_eq!(expand_vars("%NEX_TEST_DIR%/y"), "/tmp/x/y");
        assert_eq!(expand_vars("100%"), "100%");
    }

    #[test]
    fn default_language_list_starts_with_normal_text() {
        let names = language_names(&["Zeta".into()]);
        assert_eq!(names[0], "Normal text");
        assert!(names.contains(&"Zeta".to_string()));
        assert!(!names.contains(&"Internal Search".to_string()));
    }
}
