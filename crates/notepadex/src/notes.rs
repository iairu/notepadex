//! Beyond Notepad++: daily notes, the scratchpad and New from Template, as in
//! Obsidian and Logseq.
//!
//! - File > Daily Notes > Today's Daily Note (`Ctrl+Alt+D`) opens the note
//!   named after today's date in the daily notes folder, made from the daily
//!   note template the first time.
//! - File > Scratchpad opens one document that keeps itself: every change is
//!   saved a moment later, so there is nothing to save or name.
//! - File > New from Template makes a new document from a template, a file
//!   in the templates folder. `{{date}}`, `{{time}}`, `{{title}}`,
//!   `{{filename}}` and `{{cursor}}` are filled in (see [`render`]).
//!
//! The desktop build keeps the notes as files: the daily notes in
//! `Documents/NotepadEX/Daily notes` (or the folder chosen in Daily Notes
//! Settings), the templates and the scratchpad in the settings folder. The
//! web app keeps them in the browser's storage, under `/NotepadEX/...`
//! paths; saving one of them writes it back there instead of downloading it.

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use std::path::{Path, PathBuf};

pub const CMD_DAILY_NOTE: i32 = 903_700;
pub const CMD_DAILY_YESTERDAY: i32 = 903_701;
pub const CMD_DAILY_TOMORROW: i32 = 903_702;
pub const CMD_DAILY_FOLDER: i32 = 903_703;
pub const CMD_DAILY_SETTINGS: i32 = 903_704;
pub const CMD_SCRATCHPAD: i32 = 903_705;
pub const CMD_NEW_FROM_TEMPLATE: i32 = 903_706;
pub const CMD_SAVE_AS_TEMPLATE: i32 = 903_707;
pub const CMD_TEMPLATES_FOLDER: i32 = 903_708;
/// New from Template > template `n` is `ID_TEMPLATE + n`.
pub const ID_TEMPLATE: i32 = 903_720;
pub const MAX_TEMPLATES: usize = 60;

/// The settings file, in the settings folder (browser storage on the web).
const SETTINGS_FILE: &str = "notes.ini";
/// The web app's notes: browser storage keys under this path.
const WEB_ROOT: &str = "/NotepadEX";
/// Web: the stored notes' paths, one a line (the storage can't be listed).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
const WEB_INDEX: &str = "notes-index.txt";
/// The scratchpad is saved this long after the last change.
const SCRATCH_SAVE_SECONDS: f64 = 1.0;

const DAILY_TEMPLATE: &str = "Daily note.md";
const TEMPLATES: &[(&str, &str)] = &[
    (
        DAILY_TEMPLATE,
        "# {{date:dddd, MMMM d, yyyy}}\n\n## Tasks\n\n- [ ] {{cursor}}\n\n## Notes\n\n",
    ),
    (
        "Meeting notes.md",
        "# {{cursor}}\n\nDate: {{date}} {{time}}\nAttendees: \n\n## Agenda\n\n- \n\n## Notes\n\n\n## Action items\n\n- [ ] \n",
    ),
    (
        "To-do list.md",
        "# To do, {{date}}\n\n- [ ] {{cursor}}\n- [ ] \n- [ ] \n",
    ),
];

pub fn handles(id: i32) -> bool {
    (CMD_DAILY_NOTE..=CMD_TEMPLATES_FOLDER).contains(&id)
        || (ID_TEMPLATE..ID_TEMPLATE + MAX_TEMPLATES as i32).contains(&id)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    let mut out = vec![
        ("File: Today's Daily Note", CMD_DAILY_NOTE),
        ("File: Yesterday's Daily Note", CMD_DAILY_YESTERDAY),
        ("File: Tomorrow's Daily Note", CMD_DAILY_TOMORROW),
        ("File: Daily Notes Settings", CMD_DAILY_SETTINGS),
        ("File: Scratchpad", CMD_SCRATCHPAD),
        (
            "File: New from Template: Manage Templates",
            CMD_NEW_FROM_TEMPLATE,
        ),
        ("File: Save as Template", CMD_SAVE_AS_TEMPLATE),
    ];
    if !crate::platform::IS_WEB {
        out.push(("File: Open Daily Notes Folder", CMD_DAILY_FOLDER));
        out.push(("File: Open Templates Folder", CMD_TEMPLATES_FOLDER));
    }
    out.into_iter().map(|(l, id)| (l.to_string(), id)).collect()
}

pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, Modifiers};
    match id {
        CMD_DAILY_NOTE => Some(egui::KeyboardShortcut::new(
            Modifiers::CTRL | Modifiers::ALT,
            Key::D,
        )),
        _ => None,
    }
}

// ----- settings ----------------------------------------------------------------

/// Daily Notes Settings, kept in `notes.ini`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The daily notes folder; empty for the default one.
    pub folder: String,
    /// The note's name, a date picture (`yyyy-MM-dd`); `/` makes folders.
    pub format: String,
    /// The note's extension, without the dot.
    pub extension: String,
    /// The template of a new daily note (a name in the templates folder);
    /// empty for none.
    pub template: String,
    /// The example templates were written once.
    seeded: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            folder: String::new(),
            format: "yyyy-MM-dd".into(),
            extension: "md".into(),
            template: DAILY_TEMPLATE.into(),
            seeded: false,
        }
    }
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim().to_string();
            match k.trim() {
                "daily_folder" => s.folder = v,
                "daily_format" if !v.is_empty() => s.format = v,
                "daily_extension" => s.extension = v.trim_start_matches('.').to_string(),
                "daily_template" => s.template = v,
                "seeded" => s.seeded = v == "1",
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "daily_folder={}\ndaily_format={}\ndaily_extension={}\ndaily_template={}\nseeded={}\n",
            self.folder,
            self.format,
            self.extension,
            self.template,
            u8::from(self.seeded)
        )
    }

    pub fn load() -> Settings {
        crate::settings_json::stores::read(SETTINGS_FILE)
            .map(|t| Settings::parse(&t))
            .unwrap_or_default()
    }

    /// As [`Settings::load`], from another thread: for every frame.
    pub fn seen() -> Settings {
        crate::settings_json::stores::seen(SETTINGS_FILE)
            .map(|t| Settings::parse(&t))
            .unwrap_or_default()
    }

    fn store(&self) -> std::io::Result<()> {
        crate::settings_json::stores::write(SETTINGS_FILE, &self.to_text())
    }

    /// The daily notes folder in use.
    pub fn daily_dir(&self) -> PathBuf {
        let folder = Path::new(self.folder.trim());
        // the web app: a folder opened in it
        if folder.as_os_str().is_empty()
            || (crate::platform::IS_WEB && !nex_core::fs::covers(folder))
        {
            default_daily_dir()
        } else {
            folder.to_path_buf()
        }
    }

    /// The daily note of the day of `secs` (local seconds since 1970).
    pub fn daily_path(&self, secs: i64) -> PathBuf {
        daily_path(&self.daily_dir(), &self.format, &self.extension, secs)
    }
}

/// `dir/<format>.<ext>`: the date picture's `/` and `\` make folders, and
/// characters no file name may hold become `-`.
pub fn daily_path(dir: &Path, format: &str, extension: &str, secs: i64) -> PathBuf {
    let format = if format.trim().is_empty() {
        "yyyy-MM-dd"
    } else {
        format.trim()
    };
    let name = format_date(format, secs);
    let mut path = dir.to_path_buf();
    let parts: Vec<String> = name
        .split(['/', '\\'])
        .map(|p| {
            p.chars()
                .map(|c| {
                    if ":*?\"<>|".contains(c) || c.is_control() {
                        '-'
                    } else {
                        c
                    }
                })
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|p| !p.is_empty() && p != "." && p != "..")
        .collect();
    if parts.is_empty() {
        path.push(format_date("yyyy-MM-dd", secs));
    }
    for p in parts {
        path.push(p);
    }
    let extension = extension.trim().trim_start_matches('.');
    if !extension.is_empty() {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(extension);
        path.set_file_name(name);
    }
    path
}

// ----- where the notes are -------------------------------------------------------

fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The notes' own folder: `Documents/NotepadEX` (`/NotepadEX` on the web).
pub(crate) fn notes_root() -> PathBuf {
    if crate::platform::IS_WEB {
        return PathBuf::from(WEB_ROOT);
    }
    match home_dir() {
        Some(home) => home.join("Documents").join("NotepadEX"),
        None => crate::app::config_dir().join("notes"),
    }
}

pub fn default_daily_dir() -> PathBuf {
    notes_root().join("Daily notes")
}

pub fn templates_dir() -> PathBuf {
    if crate::platform::IS_WEB {
        notes_root().join("Templates")
    } else {
        crate::app::config_dir().join("templates")
    }
}

pub fn scratchpad_path() -> PathBuf {
    if crate::platform::IS_WEB {
        notes_root().join("Scratchpad.md")
    } else {
        crate::app::config_dir().join("scratchpad.md")
    }
}

/// True for a note the web app keeps in the browser's storage: saving it
/// writes it there instead of handing it over as a download.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn stored_in_browser(path: &Path) -> bool {
    crate::platform::IS_WEB && path.starts_with(WEB_ROOT)
}

// ----- reading and writing notes -------------------------------------------------

/// What tells whether a note in the browser's storage changed, in the form of
/// a file's time and size: a hash of its text and its length.
#[cfg(target_arch = "wasm32")]
pub fn stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let text = store::read(path)?;
    // (FNV-1a: the session keeps it)
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let time = std::time::Duration::from_nanos(hash >> 2);
    Some((std::time::SystemTime::UNIX_EPOCH + time, text.len() as u64))
}

/// Writes a note (web: to the browser's storage).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn store_text(path: &Path, text: &str) -> std::io::Result<()> {
    store::write(path, text)
}

/// Opens a file that may be missing, made with `text` then (web: in the
/// browser's storage).
pub fn open_or_make(app: &mut App, path: &Path, text: &str) {
    if !store::exists(path) {
        let _ = store::write(path, text);
    }
    open_note(app, path, |_| ());
}

/// A note's text; none when there is no such note.
pub fn read_text(path: &Path) -> Option<String> {
    store::read(path)
}

pub fn exists(path: &Path) -> bool {
    store::exists(path)
}

#[cfg(not(target_arch = "wasm32"))]
mod store {
    use std::path::{Path, PathBuf};

    pub fn read(path: &Path) -> Option<String> {
        std::fs::read(path)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        nex_core::safe_write::write(path, text)
    }

    /// The files of `dir`, by name.
    pub fn list(dir: &Path) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|r| {
                r.flatten()
                    .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                    .map(|e| e.path())
                    .filter(|p| {
                        !p.file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        out
    }
}

#[cfg(target_arch = "wasm32")]
mod store {
    use std::path::{Path, PathBuf};

    fn key(path: &Path) -> String {
        format!("notes{}", path.display())
    }

    fn index() -> Vec<PathBuf> {
        crate::app::read_config(super::WEB_INDEX)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .collect()
    }

    // the notes in a folder the user opened are its files

    pub fn read(path: &Path) -> Option<String> {
        if nex_core::fs::covers(path) {
            let bytes = nex_core::fs::read(path).ok()?;
            return Some(String::from_utf8_lossy(&bytes).into_owned());
        }
        crate::app::read_config(&key(path))
    }

    pub fn exists(path: &Path) -> bool {
        nex_core::fs::exists(path) || read(path).is_some()
    }

    pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
        if nex_core::fs::covers(path) {
            if let Some(dir) = path.parent() {
                nex_core::fs::create_dir_all(dir)?;
            }
            return nex_core::fs::write(path, text.as_bytes());
        }
        crate::app::write_config(&key(path), text)?;
        let mut all = index();
        if !all.iter().any(|p| p == path) {
            all.push(path.to_path_buf());
            let text: Vec<String> = all.iter().map(|p| p.display().to_string()).collect();
            crate::app::write_config(super::WEB_INDEX, &(text.join("\n") + "\n"))?;
        }
        Ok(())
    }

    pub fn list(dir: &Path) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = index()
            .into_iter()
            .filter(|p| p.parent() == Some(dir))
            .collect();
        out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        out
    }
}

/// The templates, by name. The examples are written the first time.
pub fn templates() -> Vec<PathBuf> {
    let mut s = Settings::load();
    let dir = templates_dir();
    let mut new = Vec::new();
    if !s.seeded {
        let to = dir.clone();
        // (without the menu waiting for the disk)
        crate::later::run(move || {
            for (name, text) in TEMPLATES {
                let path = to.join(name);
                if !store::exists(&path) {
                    let _ = store::write(&path, text);
                }
            }
        });
        new.extend(TEMPLATES.iter().map(|(name, _)| dir.join(name)));
        s.seeded = true;
        let _ = s.store();
    }
    let listed = dir.clone();
    let mut all = crate::drives::ask(&dir, move || store::list(&listed)).unwrap_or_default();
    all.extend(new);
    all.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    all.dedup();
    all.into_iter().take(MAX_TEMPLATES).collect()
}

pub fn template_label(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ----- templates -----------------------------------------------------------------

/// A template filled in: the text, and where the caret goes (`{{cursor}}`),
/// in chars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub cursor: Option<usize>,
}

/// A date picture of Windows (`yyyy-MM-dd`, as Edit > Insert > Date Time
/// takes) or of Obsidian and moment.js (`YYYY-MM-DD`).
pub fn format_date(picture: &str, secs: i64) -> String {
    let picture: String = picture
        .chars()
        .map(|c| match c {
            'Y' => 'y',
            'D' => 'd',
            c => c,
        })
        .collect();
    crate::edit_ops::format_date_time(&picture, secs)
}

/// Fills in a template's placeholders, as Obsidian's core Templates do:
///
/// - `{{date}}`, `{{time}}`, `{{datetime}}`: the date (`yyyy-MM-dd`), the
///   time (`HH:mm`), both; `{{date:dddd d MMMM}}` takes its own picture.
/// - `{{yesterday}}`, `{{tomorrow}}`: the day before and after, which
///   link daily notes together.
/// - `{{title}}`: the file name without its extension; `{{filename}}`:
///   with it.
/// - `{{cursor}}`: where the caret goes (the first one).
///
/// The date of a daily note is its own day, so `secs` is that day.
/// Anything else between `{{` and `}}` stays as it is.
pub fn render(template: &str, file_name: &str, secs: i64) -> Rendered {
    let mut text = String::new();
    let mut cursor = None;
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        text.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            text.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let inner = &after[..close];
        let (name, picture) = match inner.split_once(':') {
            Some((n, p)) => (n.trim().to_ascii_lowercase(), Some(p.trim())),
            None => (inner.trim().to_ascii_lowercase(), None),
        };
        let date = |default: &str, secs: i64| format_date(picture.unwrap_or(default), secs);
        let value = match name.as_str() {
            "date" => Some(date("yyyy-MM-dd", secs)),
            "time" => Some(date("HH:mm", secs)),
            "datetime" => Some(date("yyyy-MM-dd HH:mm", secs)),
            "yesterday" => Some(date("yyyy-MM-dd", secs - 86_400)),
            "tomorrow" => Some(date("yyyy-MM-dd", secs + 86_400)),
            "title" => Some(
                Path::new(file_name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file_name.to_string()),
            ),
            "filename" => Some(file_name.to_string()),
            "cursor" => {
                if cursor.is_none() {
                    cursor = Some(text.chars().count());
                }
                Some(String::new())
            }
            _ => None,
        };
        match value {
            Some(v) => text.push_str(&v),
            None => text.push_str(&rest[open..open + 2 + close + 2]),
        }
        rest = &after[close + 2..];
    }
    text.push_str(rest);
    Rendered { text, cursor }
}

// ----- the commands --------------------------------------------------------------

/// The windows of this module.
#[derive(Debug, Default)]
pub struct Notes {
    /// Daily Notes Settings, while open: the settings being edited.
    settings: Option<Settings>,
    /// The New from Template window is open.
    templates_open: bool,
    /// Save as Template: the name asked for, while asked.
    save_as: Option<String>,
    /// The scratchpad has had unsaved changes since this time (egui time).
    scratch_dirty_since: Option<f64>,
    /// An error to show in the open window.
    error: Option<String>,
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_DAILY_NOTE => open_daily(app, ctx, 0),
        CMD_DAILY_YESTERDAY => open_daily(app, ctx, -1),
        CMD_DAILY_TOMORROW => open_daily(app, ctx, 1),
        CMD_DAILY_FOLDER => {
            let dir = Settings::load().daily_dir();
            show_folder(app, ctx, &dir);
        }
        CMD_DAILY_SETTINGS => {
            app.notes.settings = Some(Settings::load());
            app.notes.error = None;
        }
        CMD_SCRATCHPAD => open_scratchpad(app, ctx),
        CMD_NEW_FROM_TEMPLATE => {
            app.notes.templates_open = true;
            app.notes.error = None;
        }
        CMD_SAVE_AS_TEMPLATE => {
            let name = app.tab().name();
            app.notes.save_as = Some(name);
            app.notes.error = None;
        }
        CMD_TEMPLATES_FOLDER => {
            let _ = templates();
            crate::later::finish(crate::later::COMMAND);
            show_folder(app, ctx, &templates_dir());
        }
        _ => {
            let i = (id - ID_TEMPLATE) as usize;
            if let Some(path) = templates().get(i) {
                new_from_template(app, ctx, path);
            }
        }
    }
}

/// Open Daily Notes / Templates Folder: the folder in Folder as Workspace.
fn show_folder(app: &mut App, ctx: &egui::Context, dir: &Path) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        app.notify(ctx, crate::said!("Can't make \"{}\": {e}", dir.display()));
        return;
    }
    app.panels.add_folder(dir.to_path_buf());
}

/// Opens a note, from disk or (web) from the browser's storage, and does
/// `then` with it in front, which can be a little later. Returns false when
/// the browser has no such note; a file that can't be read says so itself.
pub(crate) fn open_note(app: &mut App, path: &Path, then: impl FnOnce(&mut App) + 'static) -> bool {
    if crate::platform::IS_WEB && !nex_core::fs::covers(path) {
        let Some(text) = store::read(path) else {
            return false;
        };
        let open = |t: &crate::app::Tab| t.doc.path.as_deref() == Some(path);
        match app.tabs.iter().position(open) {
            Some(i) => app.activate(i),
            None => {
                app.open_bytes(&path.display().to_string(), text.as_bytes());
                // another tab of the browser may change it
                if let Some(id) = app.tabs.iter().find(|t| open(t)).map(|t| t.id) {
                    app.watch.synced(id, path.to_path_buf());
                }
            }
        }
        then(app);
    } else {
        app.open_path_then(path, then);
    }
    true
}

fn real_name(path: &Path) -> Option<PathBuf> {
    let p = path.to_path_buf();
    crate::drives::ask(path, move || std::fs::canonicalize(&p).ok())?
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (real_name(a), real_name(b)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
}

/// Puts the caret at `pos` (chars) in the active document.
fn place_caret(app: &mut App, pos: Option<usize>) {
    if app.tabs.is_empty() {
        return;
    }
    let tab = app.tab();
    if let Some(pos) = pos {
        let pos = pos.min(tab.doc.len_chars());
        tab.doc.set_caret(pos, false);
    }
    tab.view.reveal_caret = true;
    tab.view.focus = true;
}

/// The daily note of the day of `secs`, made from the template when there is
/// none, and where the caret goes in a new one. An error names the file.
pub fn make_daily(
    settings: &Settings,
    secs: i64,
) -> Result<(PathBuf, Option<usize>), (PathBuf, std::io::Error)> {
    let path = settings.daily_path(secs);
    if store::exists(&path) {
        return Ok((path, None));
    }
    let template = if settings.template.trim().is_empty() {
        String::new()
    } else {
        let _ = templates(); // the examples, the first time
        crate::later::finish(crate::later::COMMAND);
        store::read(&templates_dir().join(settings.template.trim())).unwrap_or_default()
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let rendered = render(&template, &name, secs);
    match store::write(&path, &rendered.text) {
        Ok(()) => {
            let end = rendered.text.chars().count();
            Ok((path, Some(rendered.cursor.unwrap_or(end))))
        }
        Err(e) => Err((path, e)),
    }
}

/// Today's (`days` 0), yesterday's (-1) or tomorrow's (1) daily note:
/// opened, or made from the daily note template first.
pub fn open_daily(app: &mut App, ctx: &egui::Context, days: i64) {
    let settings = Settings::load();
    let secs = crate::platform::clock_secs() + days * 86_400;
    // the web app: the folder may have to be allowed and listed first
    #[cfg(target_arch = "wasm32")]
    {
        let dir = settings.daily_dir();
        if crate::platform::web_fs::locked(&dir)
            || (nex_core::fs::covers(&dir) && nex_core::fs::scanning())
        {
            let ctx = ctx.clone();
            crate::platform::web_fs::when_listed(&dir, move |app| open_daily(app, &ctx, days));
            return;
        }
    }
    let (path, cursor) = match make_daily(&settings, secs) {
        Ok(made) => made,
        Err((path, e)) => {
            app.dialogs.message(
                "Daily note",
                format!(
                    "Can't make the daily note \"{}\":\n{e}\n\nChoose another folder in File > Daily Notes > Daily Notes Settings.",
                    path.display()
                ),
            );
            return;
        }
    };
    if !open_note(app, &path, move |app| place_caret(app, cursor)) {
        app.notify(ctx, crate::said!("Can't open \"{}\"", path.display()));
    }
}

/// File > Scratchpad: the one document that saves itself.
pub fn open_scratchpad(app: &mut App, ctx: &egui::Context) {
    let path = scratchpad_path();
    if !store::exists(&path) {
        if let Err(e) = store::write(&path, "") {
            app.notify(ctx, format!("Can't make the scratchpad: {e}"));
            return;
        }
    }
    if !open_note(app, &path, |app| place_caret(app, None)) {
        app.notify(ctx, "Can't open the scratchpad");
    }
}

/// A new document holding the template filled in, its language taken from
/// the template's extension.
pub fn new_from_template(app: &mut App, ctx: &egui::Context, template: &Path) {
    // (the examples may be on their way to the disk)
    crate::later::finish(crate::later::COMMAND);
    let Some(text) = store::read(template) else {
        app.notify(ctx, crate::said!("Can't read \"{}\"", template.display()));
        return;
    };
    app.new_document();
    let name = app.tab().name();
    let rendered = render(&text, &name, crate::platform::clock_secs());
    let lang = nex_core::lang::detect(template);
    let tab = app.tab();
    tab.doc.insert(&rendered.text);
    let id = tab.id;
    if !std::ptr::eq(lang, nex_core::lang::normal_text()) {
        app.lsp.chosen.insert(id, lang);
    }
    let end = rendered.text.chars().count();
    place_caret(app, Some(rendered.cursor.unwrap_or(end)));
}

/// Save as Template: the active document's text as template `name`.
fn save_as_template(app: &mut App, name: &str) -> Result<PathBuf, String> {
    let name: String = name
        .trim()
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_matches('.').trim().to_string();
    if name.is_empty() {
        return Err("Give the template a name.".into());
    }
    let _ = templates();
    let path = templates_dir().join(&name);
    let text = app.tab().doc.text();
    store::write(&path, &text).map_err(|e| e.to_string())?;
    Ok(path)
}

// ----- the menu ------------------------------------------------------------------

/// File > New from Template, Daily Notes and Scratchpad, after New.
pub fn file_menu(
    app: &App,
    ui: &mut egui::Ui,
    clicked: &mut Option<i32>,
    shortcut: &dyn Fn(i32) -> Option<String>,
) {
    let item = |ui: &mut egui::Ui, text: &str, id: i32, clicked: &mut Option<i32>| {
        let mut button = egui::Button::new(text);
        if let Some(s) = shortcut(id) {
            button = button.shortcut_text(s);
        }
        if ui.add(button).clicked() {
            *clicked = Some(id);
        }
    };
    let _ = app;
    ui.scroll_menu_button("New from Template", |ui| {
        let list = templates();
        if list.is_empty() {
            ui.add_enabled(false, egui::Button::new("No templates"));
        }
        for (i, path) in list.iter().enumerate() {
            if ui
                .button(template_label(path))
                .on_hover_text(path.display().to_string())
                .clicked()
            {
                *clicked = Some(ID_TEMPLATE + i as i32);
            }
        }
        ui.separator();
        item(ui, "Save as Template...", CMD_SAVE_AS_TEMPLATE, clicked);
        item(ui, "Manage Templates...", CMD_NEW_FROM_TEMPLATE, clicked);
        if !crate::platform::IS_WEB {
            item(ui, "Open Templates Folder", CMD_TEMPLATES_FOLDER, clicked);
        }
    });
    ui.scroll_menu_button("Daily Notes", |ui| {
        item(ui, "Today's Daily Note", CMD_DAILY_NOTE, clicked);
        item(ui, "Yesterday's Daily Note", CMD_DAILY_YESTERDAY, clicked);
        item(ui, "Tomorrow's Daily Note", CMD_DAILY_TOMORROW, clicked);
        ui.separator();
        if !crate::platform::IS_WEB {
            item(ui, "Open Daily Notes Folder", CMD_DAILY_FOLDER, clicked);
        }
        item(ui, "Daily Notes Settings...", CMD_DAILY_SETTINGS, clicked);
    });
    item(ui, "Scratchpad", CMD_SCRATCHPAD, clicked);
    #[cfg(not(target_arch = "wasm32"))]
    {
        use crate::quick_note::{CMD_QUICK_NOTE, CMD_SETTINGS};
        // its key is one of the system, not of the Shortcut Mapper
        let mut button = egui::Button::new("Quick Note");
        if let Some(s) = shortcut(CMD_QUICK_NOTE).or_else(|| app.quick_note.shortcut()) {
            button = button.shortcut_text(s);
        }
        if ui.add(button).clicked() {
            *clicked = Some(CMD_QUICK_NOTE);
        }
        item(ui, "Quick Note Settings...", CMD_SETTINGS, clicked);
    }
}

// ----- once a frame --------------------------------------------------------------

pub fn frame(app: &mut App, ctx: &egui::Context) {
    autosave_scratchpad(app, ctx);
    settings_window(app, ctx);
    templates_window(app, ctx);
    save_as_window(app, ctx);
}

/// The scratchpad saves itself a moment after each change.
fn autosave_scratchpad(app: &mut App, ctx: &egui::Context) {
    let scratch = scratchpad_path();
    let index = app.tabs.iter().position(|t| {
        t.doc.is_dirty()
            && t.doc
                .path
                .as_deref()
                .is_some_and(|d| d.file_name() == scratch.file_name() && same_file(d, &scratch))
    });
    let index = index.filter(|i| !crate::saving::of_tab(app, *i));
    let Some(index) = index else {
        app.notes.scratch_dirty_since = None;
        return;
    };
    let now = ctx.input(|i| i.time);
    let since = *app.notes.scratch_dirty_since.get_or_insert(now);
    if now - since < SCRATCH_SAVE_SECONDS && now >= since {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(SCRATCH_SAVE_SECONDS));
        return;
    }
    app.notes.scratch_dirty_since = None;
    let tab = &app.tabs[index];
    let Some(path) = tab.doc.path.clone() else {
        return;
    };
    // (on another thread, as every save)
    #[cfg(not(target_arch = "wasm32"))]
    if crate::drives::is_elsewhere(&path) {
        crate::saving::start_by_itself(app, index, true, false);
        return;
    }
    // changed by another program: Save asks what to do
    if let Some(held) = app.watch.held(tab.id, &path) {
        let now = crate::app::file_stamp(&path);
        if now.is_some() && now != held {
            return;
        }
    }
    if let Err(e) = save_quietly(app, index) {
        app.notify(ctx, format!("Can't save the scratchpad: {e}"));
    }
}

/// Saves the note in tab `index` as it is, without questions.
pub(crate) fn save_quietly(app: &mut App, index: usize) -> std::io::Result<()> {
    let tab = &mut app.tabs[index];
    let Some(path) = tab.doc.path.clone() else {
        return Ok(());
    };
    if crate::platform::IS_WEB {
        store::write(&path, &tab.doc.text())?;
        tab.doc.mark_saved_as(&path);
    } else {
        tab.doc.save()?;
    }
    // what is on disk now is our own writing
    let id = tab.id;
    app.watch.synced(id, path);
    Ok(())
}

/// File > Daily Notes > Daily Notes Settings.
fn settings_window(app: &mut App, ctx: &egui::Context) {
    let Some(mut s) = app.notes.settings.take() else {
        return;
    };
    let mut open = true;
    let mut done = false;
    let mut browse = false;
    let names: Vec<String> = templates()
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    let secs = crate::platform::clock_secs();
    if crate::os_window::escaped(ctx, egui::Id::unique("notes_daily_settings")) {
        open = false;
    }
    egui::Window::new("Daily Notes Settings")
        .id(egui::Id::unique("notes_daily_settings"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .show(ctx, |ui| {
            egui::Grid::new("notes_daily_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Folder:");
                    if crate::platform::has_folders() {
                        ui.horizontal(|ui| {
                            let hint = if crate::platform::IS_WEB {
                                "Kept in this browser".to_string()
                            } else {
                                default_daily_dir().display().to_string()
                            };
                            ui.add(
                                egui::TextEdit::singleline(&mut s.folder)
                                    .hint_text(hint)
                                    .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                            );
                            if ui.button("...").on_hover_text("Browse").clicked() {
                                browse = true;
                            }
                        });
                    } else {
                        ui.label("Kept in this browser");
                    }
                    ui.end_row();
                    ui.label("File name:");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut s.format).desired_width(160.0));
                        ui.label(".");
                        ui.add(egui::TextEdit::singleline(&mut s.extension).desired_width(50.0));
                    });
                    ui.end_row();
                    ui.label("");
                    crate::narrow::weak(
                        ui,
                        "yyyy MM dd: year, month, day; / makes folders (yyyy/MM/yyyy-MM-dd)",
                    );
                    ui.end_row();
                    ui.label("Template:");
                    let shown = if s.template.is_empty() {
                        "(none)".to_string()
                    } else {
                        template_label(Path::new(&s.template))
                    };
                    egui::ComboBox::from_id_salt("notes_daily_template")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut s.template, String::new(), "(none)");
                            for n in &names {
                                ui.selectable_value(
                                    &mut s.template,
                                    n.clone(),
                                    template_label(Path::new(n)),
                                );
                            }
                        });
                    ui.end_row();
                    ui.label("Today's note:");
                    crate::narrow::path(ui, s.daily_path(secs).display().to_string());
                    ui.end_row();
                });
            if let Some(e) = &app.notes.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    match s.store() {
                        Ok(()) => done = true,
                        Err(e) => app.notes.error = Some(e.to_string()),
                    }
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
    if open && !done {
        app.notes.settings = Some(s);
        if browse {
            crate::platform::pick_folder_then(app, ctx, |app, _, dir| {
                if let Some(s) = &mut app.notes.settings {
                    s.folder = dir.display().to_string();
                }
            });
        }
    } else {
        app.notes.error = None;
    }
}

/// File > New from Template > Manage Templates: the templates to start a
/// document from or to edit.
fn templates_window(app: &mut App, ctx: &egui::Context) {
    if !app.notes.templates_open {
        return;
    }
    let mut open = true;
    let mut action: Option<(bool, PathBuf)> = None; // (edit, template)
    let mut folder = false;
    let list = templates();
    if crate::os_window::escaped(ctx, egui::Id::unique("notes_templates")) {
        open = false;
    }
    egui::Window::new("New from Template")
        .id(egui::Id::unique("notes_templates"))
        .open(&mut open)
        .collapsible(false)
        .default_width(380.0)
        .show(ctx, |ui| {
            ui.label("Start a new document from a template:");
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    if list.is_empty() {
                        ui.weak(
                            "No templates yet: Save as Template keeps the current document as one.",
                        );
                    }
                    for path in &list {
                        ui.horizontal(|ui| {
                            if ui
                                .button(template_label(path))
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                action = Some((false, path.clone()));
                            }
                            if ui.small_button("Edit").clicked() {
                                action = Some((true, path.clone()));
                            }
                        });
                    }
                });
            ui.separator();
            ui.weak(
                "Placeholders: {{date}} {{time}} {{datetime}} {{date:dddd d MMMM yyyy}} \
                 {{yesterday}} {{tomorrow}} {{title}} {{filename}} {{cursor}}",
            );
            if !crate::platform::IS_WEB && ui.button("Open Templates Folder").clicked() {
                folder = true;
            }
        });
    if !open {
        app.notes.templates_open = false;
    }
    if folder {
        show_folder(app, ctx, &templates_dir());
    }
    match action {
        Some((false, path)) => {
            app.notes.templates_open = false;
            new_from_template(app, ctx, &path);
        }
        Some((true, path)) => {
            app.notes.templates_open = false;
            open_note(app, &path, |app| place_caret(app, None));
        }
        None => {}
    }
}

/// File > New from Template > Save as Template: asks the template's name.
fn save_as_window(app: &mut App, ctx: &egui::Context) {
    let Some(mut name) = app.notes.save_as.take() else {
        return;
    };
    let mut open = true;
    let mut done = false;
    let mut save = false;
    if crate::os_window::escaped(ctx, egui::Id::unique("notes_save_template")) {
        open = false;
    }
    egui::Window::new("Save as Template")
        .id(egui::Id::unique("notes_save_template"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label("Template name:");
            let r = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .desired_width(crate::narrow::field(ui.ctx(), 280.0)),
            );
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                save = true;
            }
            ui.weak("The extension (.md, .html...) gives new documents their language.");
            if let Some(e) = &app.notes.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
    if save {
        match save_as_template(app, &name) {
            Ok(path) => {
                done = true;
                app.notify(
                    ctx,
                    format!("Saved the template \"{}\"", template_label(&path)),
                );
            }
            Err(e) => app.notes.error = Some(e),
        }
    }
    if open && !done {
        app.notes.save_as = Some(name);
    } else {
        app.notes.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-18 09:05:07 (a Friday), local seconds since 1970.
    const SECS: i64 = 1_797_584_707;

    #[test]
    fn dates() {
        assert_eq!(format_date("yyyy-MM-dd", SECS), "2026-12-18");
        assert_eq!(format_date("YYYY-MM-DD", SECS), "2026-12-18");
        assert_eq!(format_date("dddd, MMMM d", SECS), "Friday, December 18");
        assert_eq!(format_date("HH:mm", SECS), "09:05");
    }

    #[test]
    fn placeholders() {
        let r = render(
            "# {{title}}\n{{date}} {{time}} ({{filename}})\n{{ cursor }}x{{cursor}}",
            "2026-12-18.md",
            SECS,
        );
        assert_eq!(r.text, "# 2026-12-18\n2026-12-18 09:05 (2026-12-18.md)\nx");
        assert_eq!(
            r.cursor,
            Some(
                "# 2026-12-18\n2026-12-18 09:05 (2026-12-18.md)\n"
                    .chars()
                    .count()
            )
        );
        let r = render(
            "{{date:dddd d MMMM yyyy}} [[{{yesterday}}]] [[{{tomorrow:YYYY/MM/DD}}]] {{datetime}}",
            "n",
            SECS,
        );
        assert_eq!(
            r.text,
            "Friday 18 December 2026 [[2026-12-17]] [[2026/12/19]] 2026-12-18 09:05"
        );
        assert_eq!(r.cursor, None);
    }

    #[test]
    fn unknown_placeholders_stay() {
        let r = render("{{weather}} {{date", "a.txt", SECS);
        assert_eq!(r.text, "{{weather}} {{date");
        let r = render("ü {{cursor}}é", "a.txt", SECS);
        assert_eq!(r.text, "ü é");
        assert_eq!(r.cursor, Some(2));
    }

    #[test]
    fn daily_paths() {
        let dir = Path::new("notes");
        assert_eq!(
            daily_path(dir, "yyyy-MM-dd", "md", SECS),
            dir.join("2026-12-18.md")
        );
        assert_eq!(
            daily_path(dir, "yyyy/MM/yyyy-MM-dd", ".txt", SECS),
            dir.join("2026").join("12").join("2026-12-18.txt")
        );
        // no escaping the folder, no characters a file name can't have
        assert_eq!(
            daily_path(dir, "../'a:b' yyyy", "", SECS),
            dir.join("a-b 2026")
        );
        assert_eq!(daily_path(dir, "", "md", SECS), dir.join("2026-12-18.md"));
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            folder: "/home/me/Daily".into(),
            format: "yyyy/MM/dd".into(),
            extension: "txt".into(),
            template: String::new(),
            seeded: true,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(Settings::parse(""), Settings::default());
    }

    #[test]
    fn example_templates_render() {
        for (name, text) in TEMPLATES {
            let r = render(text, name, SECS);
            assert!(!r.text.contains("{{"), "{name}");
            assert!(r.cursor.is_some(), "{name}");
        }
    }

    #[test]
    fn commands() {
        for (_, id) in palette_entries() {
            assert!(handles(id));
        }
        assert!(handles(ID_TEMPLATE + MAX_TEMPLATES as i32 - 1));
        assert!(!handles(ID_TEMPLATE + MAX_TEMPLATES as i32));
        let key = default_key(CMD_DAILY_NOTE).unwrap();
        // no Notepad++ command has Ctrl+Alt+D
        for (vk, _, ctrl, alt, shift, _) in crate::tables::KEY_DEFS {
            assert!(!(*vk == "VK_D" && *ctrl && *alt && !*shift));
        }
        let _ = key;
    }
}
