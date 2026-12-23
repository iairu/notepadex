//! Beyond Notepad++: `settings.json`, with per-language overrides, as Zed
//! has them.
//!
//! The same files the formatters read (crate::formatters): NotepadEX's
//! own `settings.json` in its settings folder, then the project's
//! `.zed/settings.json`. Each can set editor settings at the top level and
//! again for one language in `"languages"`:
//!
//! ```jsonc
//! {
//!   "tab_size": 4,
//!   "languages": {
//!     "Python": { "tab_size": 4, "hard_tabs": false },
//!     "Makefile": { "hard_tabs": true },
//!     "Markdown": { "soft_wrap": "preferred_line_length", "preferred_line_length": 80 }
//!   }
//! }
//! ```
//!
//! What applies to a document, last wins: Preferences (Indentation is
//! already per language there), the global file's top level, the
//! project's top level, the global file's block for the document's
//! language, the project's block for it, and then the file's
//! `.editorconfig`, which wins over every setting, as it does over
//! Preferences.
//!
//! A language block is found by Zed's name of the language ("C++",
//! "Shell Script"), by its Language menu name or by its `langs.xml` name
//! ("cpp"), without regard to case.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use nex_core::lang::Language;
use serde_json::Value;

use crate::app::App;

/// The settings `settings.json` can set, with what they do and the
/// Preferences page that has the setting they stand in for (empty for
/// none). The search field of Preferences finds them too.
pub const KEYS: &[(&str, &str, &str)] = &[
    (
        "tab_size",
        "Tab size and indent width, in columns",
        "Indentation",
    ),
    (
        "hard_tabs",
        "Indent with tab characters instead of spaces",
        "Indentation",
    ),
    (
        "auto_indent",
        "Keep the indent of the line above on a new line",
        "Indentation",
    ),
    (
        "soft_wrap",
        "Word wrap: \"none\", \"editor_width\", \"preferred_line_length\" or \"bounded\"",
        "",
    ),
    (
        "preferred_line_length",
        "The column soft wrap breaks lines at",
        "",
    ),
    (
        "show_whitespaces",
        "Show spaces and tabs: \"all\" or \"none\"",
        "",
    ),
    (
        "remove_trailing_whitespace_on_save",
        "Trim trailing spaces and tabs when saving",
        "",
    ),
    (
        "ensure_final_newline_on_save",
        "End the file with a line break when saving",
        "",
    ),
    (
        "use_autoclose",
        "Insert the closing bracket or quote as you type the opening one",
        "Auto-Completion",
    ),
    (
        "syntax_errors",
        "Underline incorrect syntax while typing",
        "Highlighting",
    ),
    (
        "buffer_font_features",
        "OpenType features of the editor's font: { \"calt\": false, \"ss01\": true }",
        "Fonts",
    ),
    (
        "buffer_font_fallbacks",
        "Fonts for the characters the editor's font lacks",
        "Fonts",
    ),
    (
        "gutter.line_numbers",
        "Show the line number margin",
        "Margins/Border/Edge",
    ),
    (
        "format_on_save",
        "Format the file when saving: \"on\" or \"off\"",
        "",
    ),
    (
        "formatter",
        "\"auto\", \"language_server\", \"prettier\" or an external command",
        "",
    ),
    (
        "terminal.shell_integration",
        "Mark each command and its result in the terminal",
        "",
    ),
    (
        "terminal.restore",
        "Bring the terminals back with the session",
        "",
    ),
    (
        "sleep_tabs_after",
        "Minutes after which a tab out of sight frees its memory (0: never)",
        "",
    ),
    (
        "languages",
        "Per-language overrides: { \"Python\": { \"tab_size\": 4 } }",
        "",
    ),
];

/// How `"soft_wrap"` wraps lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoftWrap {
    None,
    /// At the window edge.
    EditorWidth,
    /// At `preferred_line_length` (never past the window edge: NotepadEX
    /// wraps no text out of sight, so "bounded" is the same).
    LineLength,
}

/// What one level of one file sets; `None` leaves the setting as the
/// levels before it have it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Overrides {
    pub tab_size: Option<usize>,
    pub hard_tabs: Option<bool>,
    pub auto_indent: Option<bool>,
    pub soft_wrap: Option<SoftWrap>,
    pub preferred_line_length: Option<u16>,
    pub show_whitespaces: Option<bool>,
    pub remove_trailing_whitespace_on_save: Option<bool>,
    pub ensure_final_newline_on_save: Option<bool>,
    pub use_autoclose: Option<bool>,
    pub syntax_errors: Option<bool>,
    pub line_numbers: Option<bool>,
}

impl Overrides {
    /// `other` on top of these.
    fn apply(&mut self, o: &Overrides) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f; } )* };
        }
        take!(
            tab_size,
            hard_tabs,
            auto_indent,
            soft_wrap,
            preferred_line_length,
            show_whitespaces,
            remove_trailing_whitespace_on_save,
            ensure_final_newline_on_save,
            use_autoclose,
            syntax_errors,
            line_numbers
        );
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        *self == Overrides::default()
    }
}

/// `"terminal"`: View > Terminal. Only the global file's counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct Terminal {
    pub shell_integration: bool,
    pub restore: bool,
}

impl Default for Terminal {
    fn default() -> Terminal {
        Terminal {
            shell_integration: true,
            restore: true,
        }
    }
}

fn parse_sleep(v: &Value) -> Result<Option<f64>, String> {
    match v.get("sleep_tabs_after") {
        None | Some(Value::Null) => Ok(None),
        Some(n) => match n.as_f64() {
            Some(n) if (0.0..=100_000.0).contains(&n) => Ok(Some(n)),
            _ => Err("\"sleep_tabs_after\" must be a number of minutes, or 0".into()),
        },
    }
}

fn parse_terminal(v: &Value) -> Result<Terminal, String> {
    let mut t = Terminal::default();
    match v.get("terminal") {
        None | Some(Value::Null) => {}
        Some(Value::Object(o)) => {
            for (key, to) in [
                ("shell_integration", &mut t.shell_integration),
                ("restore", &mut t.restore),
            ] {
                match o.get(key) {
                    None | Some(Value::Null) => {}
                    Some(Value::Bool(b)) => *to = *b,
                    Some(_) => return Err(format!("\"terminal.{key}\" must be true or false")),
                }
            }
        }
        Some(_) => return Err("\"terminal\" must be an object".into()),
    }
    Ok(t)
}

/// `"buffer_font_features"` and `"buffer_font_fallbacks"`: in place of
/// Preferences > Fonts. Only the global file's count.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fonts {
    pub features: Option<crate::font_features::Features>,
    pub fallbacks: Option<Vec<String>>,
}

fn parse_fonts(v: &Value) -> Result<Fonts, String> {
    let mut f = Fonts::default();
    match v.get("buffer_font_features") {
        None | Some(Value::Null) => {}
        Some(Value::Object(o)) => {
            let mut features = crate::font_features::Features::default();
            for (tag, value) in o {
                let n = match value {
                    Value::Bool(b) => Some(u16::from(*b)),
                    v => v.as_u64().and_then(|n| u16::try_from(n).ok()),
                };
                let n = n.ok_or(format!(
                    "\"buffer_font_features.{tag}\" must be true, false or a number"
                ))?;
                features
                    .set(tag, n)
                    .map_err(|e| format!("\"buffer_font_features\": {e}"))?;
            }
            f.features = Some(features);
        }
        Some(_) => return Err("\"buffer_font_features\" must be an object".into()),
    }
    let names = || Err("\"buffer_font_fallbacks\" must be a list of font names".to_string());
    match v.get("buffer_font_fallbacks") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            let list: Option<Vec<String>> =
                a.iter().map(|n| n.as_str().map(str::to_string)).collect();
            match list {
                Some(l) => f.fallbacks = Some(l),
                None => return names(),
            }
        }
        Some(_) => return names(),
    }
    Ok(f)
}

/// One `settings.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct File {
    /// `"sleep_tabs_after"`, in minutes. Only the global file's counts.
    pub sleep_tabs_after: Option<f64>,
    pub terminal: Terminal,
    pub fonts: Fonts,
    pub top: Overrides,
    /// By the name the file gives the language.
    pub languages: BTreeMap<String, Overrides>,
}

fn parse_level(v: &Value) -> Result<Overrides, String> {
    let mut o = Overrides::default();
    let bool_of = |key: &str| -> Result<Option<bool>, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(format!("\"{key}\" must be true or false")),
        }
    };
    let number_of = |key: &str, max: u64| -> Result<Option<u64>, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(n) => match n.as_u64() {
                Some(n) if (1..=max).contains(&n) => Ok(Some(n)),
                _ => Err(format!("\"{key}\" must be a number from 1 to {max}")),
            },
        }
    };
    o.tab_size = number_of("tab_size", 64)?.map(|n| n as usize);
    o.hard_tabs = bool_of("hard_tabs")?;
    o.auto_indent = bool_of("auto_indent")?;
    o.preferred_line_length = number_of(
        "preferred_line_length",
        crate::wrap_column::MAX_COLUMN as u64,
    )?
    .map(|n| n as u16);
    o.soft_wrap = match v.get("soft_wrap") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(match s.as_str() {
            "none" => SoftWrap::None,
            "editor_width" => SoftWrap::EditorWidth,
            "preferred_line_length" | "bounded" => SoftWrap::LineLength,
            other => return Err(format!("unknown \"soft_wrap\" value \"{other}\"")),
        }),
        Some(_) => return Err("\"soft_wrap\" must be a string".into()),
    };
    o.show_whitespaces = match v.get("show_whitespaces") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match s.as_str() {
            "all" => Some(true),
            "none" => Some(false),
            // Zed's "selection", "boundary" and "trailing" have no View
            // menu equivalent: View > Show Symbol decides
            "selection" | "boundary" | "trailing" => None,
            other => return Err(format!("unknown \"show_whitespaces\" value \"{other}\"")),
        },
        Some(_) => return Err("\"show_whitespaces\" must be a string".into()),
    };
    o.remove_trailing_whitespace_on_save = bool_of("remove_trailing_whitespace_on_save")?;
    o.ensure_final_newline_on_save = bool_of("ensure_final_newline_on_save")?;
    o.use_autoclose = bool_of("use_autoclose")?;
    o.syntax_errors = bool_of("syntax_errors")?;
    o.line_numbers = match v.get("gutter") {
        None | Some(Value::Null) => None,
        Some(Value::Object(g)) => match g.get("line_numbers") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err("\"gutter.line_numbers\" must be true or false".into()),
        },
        Some(_) => return Err("\"gutter\" must be an object".into()),
    };
    Ok(o)
}

/// Reads a `settings.json` (JSONC: comments and trailing commas) for the
/// editor settings. Keys it does not know are left to others (the
/// formatters) or ignored, as Zed's settings files hold many.
pub fn parse(text: &str) -> Result<File, String> {
    let stripped = crate::tasks::strip_jsonc(text);
    if stripped.trim().is_empty() {
        return Ok(File::default());
    }
    let v: Value = serde_json::from_str(&stripped).map_err(|e| e.to_string())?;
    if !v.is_object() {
        return Err("the settings must be an object".into());
    }
    let mut f = File {
        sleep_tabs_after: parse_sleep(&v)?,
        terminal: parse_terminal(&v)?,
        fonts: parse_fonts(&v)?,
        top: parse_level(&v)?,
        languages: BTreeMap::new(),
    };
    match v.get("languages") {
        None | Some(Value::Null) => {}
        Some(Value::Object(langs)) => {
            for (name, l) in langs {
                if !l.is_object() {
                    return Err(format!("languages: \"{name}\" must be an object"));
                }
                let o = parse_level(l).map_err(|e| format!("languages: {name}: {e}"))?;
                f.languages.insert(name.clone(), o);
            }
        }
        Some(_) => return Err("\"languages\" must be an object".into()),
    }
    Ok(f)
}

/// What applies to a document whose language goes by `names`: the top
/// levels of `files` (global first), then their blocks for the language.
pub fn effective(files: &[File], names: &[&str]) -> Overrides {
    let mut e = Overrides::default();
    for f in files {
        e.apply(&f.top);
    }
    for f in files {
        for (name, o) in &f.languages {
            if names
                .iter()
                .any(|n| !n.is_empty() && n.eq_ignore_ascii_case(name))
            {
                e.apply(o);
            }
        }
    }
    e
}

// ----- reading the files ---------------------------------------------------------

/// How long a read file or a found project root is trusted before its
/// time stamp is looked at again.
const RECHECK: Duration = Duration::from_millis(1500);

struct Read {
    modified: Option<SystemTime>,
    checked: Instant,
    parsed: Rc<Result<File, String>>,
}

struct Found {
    checked: Instant,
    overrides: Overrides,
}

#[derive(Default)]
struct Cache {
    files: HashMap<PathBuf, Read>,
    /// By document path and language name.
    docs: HashMap<(Option<PathBuf>, &'static str), Found>,
    /// What the project of a document sets, by its path.
    projects: HashMap<PathBuf, Project>,
}

/// A project's `settings.json`. It is read on another thread: the project
/// can be on a drive that takes long to answer.
#[derive(Default)]
struct Project {
    file: Option<File>,
    checked: Option<Instant>,
    reading: Option<Receiver<Option<File>>>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

/// The file at `path`, read again when its time stamp changed.
fn read(cache: &mut Cache, path: &Path) -> Rc<Result<File, String>> {
    let now = Instant::now();
    if let Some(r) = cache.files.get(path) {
        if now.duration_since(r.checked) < RECHECK {
            return r.parsed.clone();
        }
    }
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some(r) = cache.files.get_mut(path) {
        if r.modified == modified {
            r.checked = now;
            return r.parsed.clone();
        }
    }
    let parsed = Rc::new(match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        // no file: nothing set
        Err(_) => Ok(File::default()),
    });
    cache.files.insert(
        path.to_path_buf(),
        Read {
            modified,
            checked: now,
            parsed: parsed.clone(),
        },
    );
    parsed
}

/// What the project of the document `path` sets, as last read. The first
/// time the window waits for it a moment.
fn project(app: &App, path: &Path) -> Option<File> {
    let mut p = CACHE
        .with(|c| c.borrow_mut().projects.remove(path))
        .unwrap_or_default();
    if p.reading.is_none() && p.checked.is_none_or(|t| t.elapsed() >= RECHECK) {
        let (send, reading) = channel();
        let (path, root) = (path.to_path_buf(), crate::tasks::known_root(app, path));
        let wake = app.opening.wake().filter(|_| p.checked.is_none());
        std::thread::spawn(move || {
            #[cfg(test)]
            crate::opening::tests::be_slow(&path);
            let _ = send.send(read_project(
                root.or_else(|| crate::tasks::find_root(&path)),
            ));
            if let Some(ctx) = wake {
                ctx.request_repaint();
            }
        });
        if p.checked.is_none() {
            let patience = app.opening.patience(crate::opening::PATIENCE);
            if let Ok(file) = reading.recv_timeout(patience) {
                p.file = file;
                p.checked = Some(Instant::now());
            }
        }
        if p.checked.is_none_or(|t| t.elapsed() >= RECHECK) {
            p.checked = Some(Instant::now());
            p.reading = Some(reading);
        }
    }
    match p.reading.as_ref().map(|r| r.try_recv()) {
        None | Some(Err(TryRecvError::Empty)) => {}
        Some(answer) => {
            p.file = answer.unwrap_or_default();
            p.checked = Some(Instant::now());
            p.reading = None;
        }
    }
    let file = p.file.clone();
    CACHE.with(|c| c.borrow_mut().projects.insert(path.to_path_buf(), p));
    file
}

fn read_project(root: Option<PathBuf>) -> Option<File> {
    let text = std::fs::read_to_string(project_file(&root?)).ok()?;
    parse(&text).ok()
}

/// The global file's `"terminal"` settings.
#[cfg(not(target_arch = "wasm32"))]
pub fn terminal() -> Terminal {
    CACHE.with(|c| {
        let f = read(&mut c.borrow_mut(), &global_file());
        f.as_ref().as_ref().map(|f| f.terminal).unwrap_or_default()
    })
}

/// Minutes after which a tab out of sight sleeps (crate::sleep); `None`:
/// never.
#[cfg(not(target_arch = "wasm32"))]
pub fn sleep_tabs_after() -> Option<f64> {
    let set = CACHE.with(|c| {
        let f = read(&mut c.borrow_mut(), &global_file());
        f.as_ref().as_ref().ok().and_then(|f| f.sleep_tabs_after)
    });
    Some(set.unwrap_or(10.0)).filter(|minutes| *minutes > 0.0)
}

/// The global file's font settings.
pub fn fonts() -> Fonts {
    if crate::platform::IS_WEB {
        return Fonts::default();
    }
    CACHE.with(|c| {
        let f = read(&mut c.borrow_mut(), &global_file());
        f.as_ref()
            .as_ref()
            .map(|f| f.fonts.clone())
            .unwrap_or_default()
    })
}

/// The settings file of the project `root`.
fn project_file(root: &Path) -> PathBuf {
    root.join(".zed").join("settings.json")
}

pub fn global_file() -> PathBuf {
    crate::app::config_dir().join(crate::profiles::resolve("settings.json"))
}

/// Reads the files again at the next look: another profile was picked.
pub fn forget() {
    CACHE.with(|c| *c.borrow_mut() = Cache::default());
}

/// The names a `"languages"` block can give `language`: Zed's, the
/// Language menu's and `langs.xml`'s.
fn names_of(language: &Language, file: Option<&str>) -> [&'static str; 3] {
    let zed = nex_syntax::grammars::for_npp_language(language, file)
        .map(|g| crate::formatters::zed_language(g.name))
        .unwrap_or("");
    [zed, language.short_name, language.name]
}

/// What `settings.json` sets for the document of tab `index`, in
/// `language`. Read at most every [`RECHECK`] per document.
pub fn for_tab(app: &App, index: usize, language: &'static Language) -> Overrides {
    if crate::platform::IS_WEB {
        return Overrides::default();
    }
    let Some(tab) = app.tabs.get(index) else {
        return Overrides::default();
    };
    let path = tab.doc.path.clone();
    let key = (path.clone(), language.name);
    let now = Instant::now();
    let cached = CACHE.with(|c| {
        c.borrow()
            .docs
            .get(&key)
            .filter(|f| now.duration_since(f.checked) < RECHECK)
            .map(|f| f.overrides)
    });
    if let Some(o) = cached {
        return o;
    }
    let project = path.as_deref().and_then(|p| project(app, p));
    let file = path
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str());
    let names = names_of(language, file);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let global = read(&mut c, &global_file()).as_ref().as_ref().ok().cloned();
        let files: Vec<File> = global.into_iter().chain(project).collect();
        let overrides = effective(&files, &names);
        c.docs.insert(
            key,
            Found {
                checked: now,
                overrides,
            },
        );
        overrides
    })
}

/// A settings file was saved from the editor: read it again at once, and
/// say in the status bar what is wrong with it until it is saved right.
pub fn saved(app: &mut App, path: &Path) {
    if path.file_name().is_none_or(|n| n != "settings.json") {
        return;
    }
    CACHE.with(|c| *c.borrow_mut() = Cache::default());
    let error = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse(&text).err());
    let ours = |m: &str| m.starts_with(ERROR_PREFIX);
    match error {
        Some(e) => {
            app.status_message = Some((
                format!("{ERROR_PREFIX}{}: {e}", path.display()),
                f64::INFINITY,
            ))
        }
        None if app.status_message.as_ref().is_some_and(|(m, _)| ours(m)) => {
            app.status_message = None
        }
        None => {}
    }
}

const ERROR_PREFIX: &str = "Settings not applied: ";

// ----- applying them ---------------------------------------------------------------

/// `base` (Preferences > Indentation for the language) with `tab_size`
/// and `hard_tabs`.
pub fn indent(o: &Overrides, base: crate::typing::Indent) -> crate::typing::Indent {
    let mut i = base;
    if let Some(n) = o.tab_size {
        i.size = n;
    }
    if let Some(hard) = o.hard_tabs {
        i.spaces = !hard;
    }
    i
}

/// The rest of the overrides, on the editor's settings for one document.
/// A file's `.editorconfig` `max_line_length` still wins over
/// `preferred_line_length` (crate::wrap_column).
pub fn apply_editor(o: &Overrides, s: &mut crate::editor::EditorSettings) {
    if let Some(on) = o.auto_indent {
        if !on {
            s.auto_indent = crate::typing::AutoIndent::None;
        } else if s.auto_indent == crate::typing::AutoIndent::None {
            s.auto_indent = crate::typing::AutoIndent::Advanced;
        }
    }
    match o.soft_wrap {
        Some(SoftWrap::None) => s.word_wrap = false,
        Some(SoftWrap::EditorWidth) => {
            s.word_wrap = true;
            s.wrap.column = 0;
        }
        Some(SoftWrap::LineLength) => {
            s.word_wrap = true;
            // Zed's default preferred_line_length
            s.wrap.column = o.preferred_line_length.unwrap_or(80);
        }
        None => {}
    }
    if let Some(on) = o.show_whitespaces {
        s.show_whitespace = on;
    }
    if o.use_autoclose == Some(false) {
        let p = &mut s.pairs;
        p.parentheses = false;
        p.brackets = false;
        p.curly = false;
        p.double_quotes = false;
        p.quotes = false;
        p.close_tag = None;
        p.custom = [None; 3];
        p.language = None;
    }
    if let Some(on) = o.line_numbers {
        s.prefs.line_numbers = on;
    }
}

// ----- editing them ----------------------------------------------------------------

/// What a new `settings.json` starts with.
pub const TEMPLATE: &str = r#"// NotepadEX settings, in Zed's settings.json form. They apply on top of
// Settings > Preferences; a "languages" block applies to one language only,
// and a file's .editorconfig wins over both. A project's own
// .zed/settings.json applies on top of this file.
{
  // "tab_size": 4,
  // "hard_tabs": false,
  // "auto_indent": true,
  // "soft_wrap": "none",            // "editor_width", "preferred_line_length"
  // "preferred_line_length": 80,
  // "show_whitespaces": "none",     // "all"
  // "remove_trailing_whitespace_on_save": true,
  // "ensure_final_newline_on_save": true,
  // "use_autoclose": true,
  // "syntax_errors": true,
  // "gutter": { "line_numbers": true },
  // "buffer_font_features": { "calt": true, "ss01": false },
  // "buffer_font_fallbacks": ["Noto Sans Mono", "Noto Sans JP"],
  // "format_on_save": "off",
  // "formatter": "auto",
  // "sleep_tabs_after": 10,         // minutes, 0: never
  // "terminal": { "shell_integration": true, "restore": true },
  "languages": {
    // "Python": { "tab_size": 4, "format_on_save": "on" },
    // "Makefile": { "hard_tabs": true },
    // "Markdown": { "soft_wrap": "preferred_line_length", "preferred_line_length": 80 }
  }
}
"#;

/// Opens NotepadEX's own `settings.json`, made from [`TEMPLATE`] the
/// first time.
pub fn edit_global(app: &mut App, ctx: &egui::Context) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "settings.json is not read in the web app");
        return;
    }
    let path = global_file();
    if !path.exists() {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(&path, TEMPLATE) {
            app.notify(ctx, format!("{}: {e}", path.display()));
            return;
        }
    }
    app.open_path(&path);
}

/// The `settings.json` keys that hold every word of `query` (lower case)
/// in their name or what they do: (key, what it does).
pub fn search(query: &str) -> Vec<(&'static str, &'static str)> {
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    KEYS.iter()
        .filter(|(key, what, page)| {
            let hay =
                format!("{key} {} {what} {page}", key.replace(['_', '.'], " ")).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .map(|(k, w, _)| (*k, *w))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typing::Indent;

    #[test]
    fn parses_top_level_and_languages() {
        let f = parse(
            r#"// comment
            {
              "tab_size": 2,
              "hard_tabs": false,
              "soft_wrap": "preferred_line_length",
              "preferred_line_length": 100,
              "gutter": { "line_numbers": false },
              "formatter": "prettier", // not ours: ignored here
              "languages": {
                "Makefile": { "hard_tabs": true },
                "Python": { "tab_size": 4, "show_whitespaces": "all", },
              },
            }"#,
        )
        .unwrap();
        assert_eq!(f.top.tab_size, Some(2));
        assert_eq!(f.top.hard_tabs, Some(false));
        assert_eq!(f.top.soft_wrap, Some(SoftWrap::LineLength));
        assert_eq!(f.top.preferred_line_length, Some(100));
        assert_eq!(f.top.line_numbers, Some(false));
        assert_eq!(f.languages["Makefile"].hard_tabs, Some(true));
        assert_eq!(f.languages["Python"].tab_size, Some(4));
        assert_eq!(f.languages["Python"].show_whitespaces, Some(true));
    }

    #[test]
    fn reads_the_fonts() {
        let f = parse(
            r#"{ "buffer_font_features": { "calt": false, "cv05": 2 },
                 "buffer_font_fallbacks": ["A", "B"] }"#,
        )
        .unwrap()
        .fonts;
        let want = crate::font_features::Features::parse("-calt, cv05=2").unwrap();
        assert_eq!(f.features, Some(want));
        assert_eq!(f.fallbacks, Some(vec!["A".to_string(), "B".to_string()]));
        assert!(parse(r#"{ "buffer_font_features": { "ligatures": true } }"#).is_err());
        assert!(parse(r#"{ "buffer_font_fallbacks": "A" }"#).is_err());
    }

    #[test]
    fn rejects_wrong_values() {
        assert!(parse(r#"{ "tab_size": 0 }"#).is_err());
        assert!(parse(r#"{ "tab_size": "4" }"#).is_err());
        assert!(parse(r#"{ "hard_tabs": "yes" }"#).is_err());
        assert!(parse(r#"{ "soft_wrap": "sometimes" }"#).is_err());
        assert!(parse(r#"{ "languages": { "Rust": 4 } }"#).is_err());
        assert!(parse(r#"[1, 2]"#).is_err());
        assert_eq!(parse("  // nothing\n").unwrap(), File::default());
    }

    #[test]
    fn language_blocks_win_and_later_files_win() {
        let global = parse(
            r#"{ "tab_size": 8, "use_autoclose": false,
                 "languages": { "Python": { "tab_size": 4 }, "cpp": { "hard_tabs": true } } }"#,
        )
        .unwrap();
        let project =
            parse(r#"{ "tab_size": 2, "languages": { "python": { "hard_tabs": false } } }"#)
                .unwrap();
        let files = [global, project];
        // a language of neither block: the project's top level wins
        let e = effective(&files, &["Rust", "Rust", "rust"]);
        assert_eq!(e.tab_size, Some(2));
        assert_eq!(e.use_autoclose, Some(false));
        assert_eq!(e.hard_tabs, None);
        // the global block for Python wins over the project's top level
        let e = effective(&files, &["Python", "Python", "python"]);
        assert_eq!(e.tab_size, Some(4));
        assert_eq!(e.hard_tabs, Some(false));
        // found by the langs.xml name too
        let e = effective(&files, &["C++", "C++", "cpp"]);
        assert_eq!(e.hard_tabs, Some(true));
        // an empty name finds nothing
        assert!(effective(
            &[parse(r#"{"languages":{"":{"tab_size":3}}}"#).unwrap()],
            &[""]
        )
        .is_empty());
    }

    #[test]
    fn indent_overrides() {
        let base = Indent {
            size: 4,
            spaces: false,
            backspace_unindents: true,
        };
        assert_eq!(indent(&Overrides::default(), base), base);
        let o = Overrides {
            tab_size: Some(2),
            hard_tabs: Some(false),
            ..Default::default()
        };
        let i = indent(&o, base);
        assert_eq!((i.size, i.spaces, i.backspace_unindents), (2, true, true));
    }

    #[test]
    fn finds_keys() {
        let keys: Vec<&str> = search("tab").iter().map(|(k, _)| *k).collect();
        assert!(keys.contains(&"tab_size") && keys.contains(&"hard_tabs"));
        assert_eq!(search("line numbers")[0].0, "gutter.line_numbers");
        assert!(search("").is_empty());
        assert!(search("nothing like this").is_empty());
    }

    #[test]
    fn template_parses() {
        let f = parse(TEMPLATE).unwrap();
        assert!(f.top.is_empty() && f.languages.is_empty());
    }
}
