//! Plugins > DSpellCheck: the spell checker Notepad++ ships with, built
//! in. Misspelt words get a red wavy underline, a right click on one
//! offers its corrections, and the dictionaries are Hunspell's, one or
//! several languages at once (crate `nex-spell`).
//!
//! English (United States) comes with the program. Other languages are
//! downloaded from Plugins > DSpellCheck > Manage Dictionaries; the desktop
//! program keeps them in the settings folder (`dictionaries/`) and also
//! finds the Hunspell dictionaries already on the computer (Notepad++'s,
//! LibreOffice's or the system's). The web app downloads them again on
//! each visit (the browser's cache keeps them).
//!
//! In code only comments and strings are checked, by default; in text,
//! Markdown, LaTeX and HTML everything but code, links and tags is.
//!
//! Grammar and style, in the same menu and window, are crate::grammar's.

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use nex_core::lang::Language;
use nex_core::Document;
use nex_spell::{Options, Speller};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

pub const ID_AUTO: i32 = 22040;
pub const ID_NEXT: i32 = 22041;
pub const ID_PREV: i32 = 22042;
pub const ID_SELECT_ALL: i32 = 22043;
pub const ID_COPY_ALL: i32 = 22044;
pub const ID_MANAGE: i32 = 22045;
pub const ID_SETTINGS: i32 = 22046;
pub const ID_RELOAD: i32 = 22047;
pub const ID_ABOUT: i32 = 22048;
/// Change Current Language > the installed dictionaries, in order.
pub const ID_LANG_FIRST: i32 = 22060;
pub const ID_LANG_LAST: i32 = 22099;

/// The colour of the underline (DSpellCheck's default: red).
pub const SQUIGGLE: egui::Color32 = egui::Color32::from_rgb(0xE5, 0x1A, 0x1A);

const SETTINGS_FILE: &str = "spellcheck.json";
const USER_FILE: &str = "spellcheck-user.dic";
/// Lines checked above and below the ones on screen.
const MARGIN_LINES: usize = 10;

/// The right-clicked misspelt word: its char range and text.
pub type ContextWord = (usize, usize, String);

/// What a view shows of the spell checker.
#[derive(Debug, Clone, Default)]
pub struct SpellView {
    /// The misspelt words near the screen, as char ranges.
    pub misses: Vec<(usize, usize)>,
    /// What `misses` was worked out for.
    key: u64,
    /// The words of the lines checked last, also the one at the caret.
    checked: Checked,
    pub context: Option<ContextWord>,
}

/// The misspelt words of some lines, kept for when the text scrolls.
#[derive(Debug, Clone, Default)]
struct Checked {
    /// All it depends on but the lines.
    key: u64,
    lines: std::ops::Range<usize>,
    words: Vec<(usize, usize)>,
}

impl Checked {
    /// Moves on to `lines`, where `check` tells the words of those that are
    /// new. All are new when `key` is.
    fn move_to(
        &mut self,
        key: u64,
        lines: std::ops::Range<usize>,
        doc: &Document,
        mut check: impl FnMut(std::ops::Range<usize>, &mut Vec<(usize, usize)>),
    ) {
        let kept = self.lines.start.max(lines.start)..self.lines.end.min(lines.end);
        let mut words = Vec::new();
        if key != self.key || kept.is_empty() {
            check(lines.clone(), &mut words);
        } else {
            check(lines.start..kept.start, &mut words);
            let (from, to) = (doc.line_start(kept.start), doc.line_full_end(kept.end - 1));
            let old = self.words.iter().filter(|&&(a, _)| from <= a && a < to);
            words.extend(old);
            check(kept.end..lines.end, &mut words);
        }
        *self = Self { key, lines, words };
    }
}

impl SpellView {
    /// The misspelt word at `pos`.
    pub fn word_at(&self, doc: &Document, pos: usize) -> Option<ContextWord> {
        self.misses
            .iter()
            .find(|(a, b)| *a <= pos && pos <= *b)
            .map(|&(a, b)| (a, b, doc.slice(a, b)))
    }
}

/// Where an installed dictionary comes from.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub enum Source {
    Bundled,
    /// Downloaded into the settings folder: its `.aff` file.
    Downloaded(std::path::PathBuf),
    /// Found on the computer (Notepad++, LibreOffice, the system).
    System(std::path::PathBuf),
    /// Downloaded in this visit of the web app.
    Session,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub code: String,
    pub source: Source,
}

enum Arrival {
    Parsed(String, Result<Box<nex_spell::Dictionary>, String>),
    Fetched(String, Result<(Vec<u8>, Vec<u8>), String>),
}

/// The page of the Spell Check window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Dictionaries,
    Options,
    UserDictionary,
    /// Grammar and style (crate::grammar).
    Grammar,
}

/// The spell checker's settings and dictionaries.
pub struct State {
    /// Spell Check Document Automatically.
    pub auto: bool,
    /// The languages checked against (dictionary codes).
    pub languages: Vec<String>,
    pub opts: Options,
    /// In code, only comments and strings are checked.
    pub code_comments_only: bool,
    /// Suggestions in the context menu.
    pub suggestions: usize,
    speller: Speller,
    /// The languages loaded into `speller` or being loaded.
    loading: HashSet<String>,
    pub installed: Vec<Installed>,
    /// The web app's dictionaries of this visit: `.aff` and `.dic`.
    session: Vec<(String, Vec<u8>, Vec<u8>)>,
    inbox: Arc<Mutex<Vec<Arrival>>>,
    /// Languages downloading.
    pub downloading: HashSet<String>,
    /// Bumped whenever what counts as misspelt changes.
    generation: u64,
    suggesting: Option<Suggesting>,
    started: bool,
    /// The Spell Check window.
    pub window: Option<Page>,
    filter: String,
    user_text: String,
    /// The last error (a download or a dictionary that would not load).
    pub status: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            auto: true,
            languages: vec![nex_spell::BUNDLED.to_string()],
            opts: Options::default(),
            code_comments_only: true,
            suggestions: 5,
            speller: Speller::new(),
            loading: HashSet::new(),
            installed: Vec::new(),
            session: Vec::new(),
            inbox: Arc::default(),
            downloading: HashSet::new(),
            generation: 1,
            suggesting: None,
            started: false,
            window: None,
            filter: String::new(),
            user_text: String::new(),
            status: String::new(),
        }
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("spell::State")
            .field("auto", &self.auto)
            .field("languages", &self.languages)
            .finish()
    }
}

// ---- settings ------------------------------------------------------------

impl State {
    fn load_settings(&mut self) {
        if let Some(v) = crate::settings_json::stores::read(SETTINGS_FILE)
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        {
            let flag = |name: &str, default: bool| v[name].as_bool().unwrap_or(default);
            self.auto = flag("auto", self.auto);
            if let Some(langs) = v["languages"].as_array() {
                self.languages = langs
                    .iter()
                    .filter_map(|l| l.as_str().map(String::from))
                    .collect();
            }
            let o = &mut self.opts;
            o.ignore_numbers = flag("ignoreNumbers", o.ignore_numbers);
            o.ignore_capitalized = flag("ignoreCapitalized", o.ignore_capitalized);
            o.ignore_mixed_case = flag("ignoreMixedCase", o.ignore_mixed_case);
            o.ignore_all_caps = flag("ignoreAllCaps", o.ignore_all_caps);
            o.ignore_underscore = flag("ignoreUnderscore", o.ignore_underscore);
            if let Some(n) = v["minLength"].as_u64() {
                o.min_length = (n as usize).clamp(1, 10);
            }
            self.code_comments_only = flag("codeCommentsOnly", self.code_comments_only);
            if let Some(n) = v["suggestions"].as_u64() {
                self.suggestions = (n as usize).clamp(1, 15);
            }
        }
        let user = crate::app::read_config(USER_FILE).unwrap_or_default();
        self.speller.set_user_words(&user);
    }

    /// `settings.json` changed them.
    pub fn reload_settings(&mut self) {
        // the first frame reads them otherwise
        if self.started {
            self.load_settings();
            self.changed();
        }
    }

    fn save_settings(&self) {
        let o = &self.opts;
        let v = serde_json::json!({
            "auto": self.auto,
            "languages": self.languages,
            "ignoreNumbers": o.ignore_numbers,
            "ignoreCapitalized": o.ignore_capitalized,
            "ignoreMixedCase": o.ignore_mixed_case,
            "ignoreAllCaps": o.ignore_all_caps,
            "ignoreUnderscore": o.ignore_underscore,
            "minLength": o.min_length,
            "codeCommentsOnly": self.code_comments_only,
            "suggestions": self.suggestions,
        });
        let _ = crate::settings_json::stores::write(
            SETTINGS_FILE,
            &serde_json::to_string_pretty(&v).unwrap_or_default(),
        );
    }

    fn save_user_words(&self) {
        let mut text = self.speller.user_words().join("\n");
        text.push('\n');
        let _ = crate::app::write_config(USER_FILE, &text);
    }

    /// Something changed what counts as misspelt: the views work it out
    /// again.
    fn changed(&mut self) {
        self.generation += 1;
        self.suggesting = None;
    }

    /// Whether the views underline misspelt words.
    pub fn active(&self) -> bool {
        self.auto && self.speller.has_dictionaries()
    }

    pub fn is_installed(&self, code: &str) -> bool {
        self.installed.iter().any(|i| i.code == code)
    }

    /// Add to Dictionary.
    pub fn add_word(&mut self, word: &str) {
        self.speller.add_user_word(word);
        self.save_user_words();
        self.changed();
    }

    /// Ignore for Current Session.
    pub fn ignore_word(&mut self, word: &str) {
        self.speller.ignore(word);
        self.changed();
    }

    /// The corrections of `word` (worked out once for the context menu).
    pub fn suggestions_for(&mut self, ctx: &egui::Context, word: &str) -> Suggestions {
        if self.suggesting.as_ref().is_none_or(|s| s.word != word) {
            self.suggesting = Some(Suggesting::start(
                ctx,
                self.speller.suggester(),
                word,
                self.suggestions,
            ));
        }
        match &mut self.suggesting {
            Some(s) => s.now(ctx),
            None => Suggestions::TooLong,
        }
    }

    /// Turns language `code` on or off.
    pub fn toggle_language(&mut self, code: &str) {
        if let Some(i) = self.languages.iter().position(|l| l == code) {
            self.languages.remove(i);
            self.speller.remove_dictionary(code);
            self.loading.remove(code);
        } else {
            self.languages.push(code.to_string());
        }
        self.save_settings();
        self.changed();
    }
}

// ---- corrections ---------------------------------------------------------

/// What there is of the corrections of a word.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
pub enum Suggestions {
    Found(Vec<String>),
    /// They are still looked for.
    Soon,
    /// It took too long.
    TooLong,
}

/// The corrections of a word, looked for on a thread: with a damaged
/// dictionary that can take many seconds.
struct Suggesting {
    word: String,
    #[cfg(not(target_arch = "wasm32"))]
    from: std::sync::mpsc::Receiver<Vec<String>>,
    #[cfg(not(target_arch = "wasm32"))]
    since: std::time::Instant,
    found: Suggestions,
}

#[cfg(target_arch = "wasm32")]
impl Suggesting {
    /// (the web app has no threads)
    fn start(_: &egui::Context, by: nex_spell::Suggester, word: &str, max: usize) -> Self {
        Self {
            word: word.to_string(),
            found: Suggestions::Found(by.suggest(word, max)),
        }
    }

    fn now(&mut self, _: &egui::Context) -> Suggestions {
        self.found.clone()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Suggesting {
    /// How long the menu looks for corrections.
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(3);
    /// Most words have theirs by then: the menu opens with them, and its
    /// items don't move under the pointer.
    const AT_ONCE: std::time::Duration = std::time::Duration::from_millis(60);
    /// A thread can't be stopped: no more than this many look at once.
    const THREADS: usize = 2;

    fn start(ctx: &egui::Context, by: nex_spell::Suggester, word: &str, max: usize) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static LOOKING: AtomicUsize = AtomicUsize::new(0);

        let (send, from) = std::sync::mpsc::channel();
        let mut it = Self {
            word: word.to_string(),
            from,
            since: std::time::Instant::now(),
            found: Suggestions::Soon,
        };
        if LOOKING.fetch_add(1, Ordering::AcqRel) >= Self::THREADS {
            LOOKING.fetch_sub(1, Ordering::AcqRel);
            it.found = Suggestions::TooLong;
            return it;
        }
        let (word, ctx, viewport) = (word.to_string(), ctx.clone(), ctx.viewport_id());
        let started = std::thread::Builder::new()
            .name("spelling suggestions".into())
            .stack_size(8 << 20)
            .spawn(move || {
                let found = nex_core::panics::quietly(|| by.suggest(&word, max));
                LOOKING.fetch_sub(1, Ordering::AcqRel);
                let _ = send.send(found.unwrap_or_default());
                ctx.request_repaint_of(viewport);
            });
        if started.is_err() {
            LOOKING.fetch_sub(1, Ordering::AcqRel);
            it.found = Suggestions::TooLong;
            return it;
        }
        if let Ok(found) = it.from.recv_timeout(Self::AT_ONCE) {
            it.found = Suggestions::Found(found);
        }
        it
    }

    fn now(&mut self, ctx: &egui::Context) -> Suggestions {
        // (also those that come after the limit)
        if let Ok(found) = self.from.try_recv() {
            self.found = Suggestions::Found(found);
        } else if self.found == Suggestions::Soon {
            match Self::LIMIT.checked_sub(self.since.elapsed()) {
                Some(left) => ctx.request_repaint_after(left),
                None => self.found = Suggestions::TooLong,
            }
        }
        self.found.clone()
    }
}

// ---- dictionaries --------------------------------------------------------

/// Where downloaded dictionaries go.
#[cfg(not(target_arch = "wasm32"))]
fn dictionary_dir() -> std::path::PathBuf {
    crate::app::config_dir().join("dictionaries")
}

/// Folders with Hunspell dictionaries of other programs.
#[cfg(not(target_arch = "wasm32"))]
fn system_dirs() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut dirs = Vec::new();
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            // DSpellCheck's dictionaries of Notepad++
            dirs.push(PathBuf::from(&appdata).join("Notepad++\\plugins\\Config\\Hunspell"));
        }
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(pf) = std::env::var_os(var) {
                let pf = PathBuf::from(pf);
                dirs.push(pf.join("Notepad++\\plugins\\Config\\Hunspell"));
                dirs.push(pf.join("LibreOffice\\share\\extensions\\dict-en"));
            }
        }
    } else if cfg!(target_os = "macos") {
        if let Some(home) = &home {
            dirs.push(home.join("Library/Spelling"));
        }
        dirs.push(PathBuf::from("/Library/Spelling"));
        dirs.push(PathBuf::from(
            "/Applications/LibreOffice.app/Contents/Resources/extensions/dict-en",
        ));
    } else {
        for d in [
            "/usr/share/hunspell",
            "/usr/share/myspell",
            "/usr/share/myspell/dicts",
            "/usr/local/share/hunspell",
        ] {
            dirs.push(PathBuf::from(d));
        }
        if let Some(home) = &home {
            dirs.push(home.join(".local/share/hunspell"));
        }
    }
    dirs
}

/// The dictionaries (`.aff` with a `.dic` beside it) in `dir`.
#[cfg(not(target_arch = "wasm32"))]
fn scan(dir: &std::path::Path) -> Vec<(String, std::path::PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("aff") {
            continue;
        }
        if !path.with_extension("dic").is_file() {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            if !stem.starts_with("hyph") && !stem.starts_with("th_") {
                out.push((stem.to_string(), path));
            }
        }
    }
    out
}

impl State {
    /// Looks for the installed dictionaries again.
    pub fn rescan(&mut self) {
        let mut found = vec![Installed {
            code: nex_spell::BUNDLED.to_string(),
            source: Source::Bundled,
        }];
        let mut add = |code: String, source: Source| {
            if !found.iter().any(|i| i.code == code) {
                found.push(Installed { code, source });
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            for (code, path) in scan(&dictionary_dir()) {
                add(code, Source::Downloaded(path));
            }
            for dir in system_dirs() {
                for (code, path) in scan(&dir) {
                    add(code, Source::System(path));
                }
            }
        }
        for (code, _, _) in &self.session {
            add(code.clone(), Source::Session);
        }
        found.sort_by_key(|i| dictionary_name(&i.code).to_lowercase());
        self.installed = found;
    }

    /// Loads the dictionaries of the chosen languages that are installed
    /// and not loaded yet.
    fn load_missing(&mut self, ctx: &egui::Context) {
        let wanted: Vec<String> = self
            .languages
            .iter()
            .filter(|l| !self.loading.contains(*l))
            .cloned()
            .collect();
        for code in wanted {
            let Some(inst) = self.installed.iter().find(|i| i.code == code).cloned() else {
                continue;
            };
            self.loading.insert(code.clone());
            let inbox = self.inbox.clone();
            let ctx = ctx.clone();
            let session = self
                .session
                .iter()
                .find(|(c, _, _)| *c == code)
                .map(|(_, a, d)| (a.clone(), d.clone()));
            let job = move || {
                let parsed = match &inst.source {
                    Source::Bundled => {
                        let (aff, dic) = nex_spell::bundled_files();
                        nex_spell::parse_text(&aff, &dic)
                    }
                    Source::Downloaded(aff) | Source::System(aff) => {
                        match (std::fs::read(aff), std::fs::read(aff.with_extension("dic"))) {
                            (Ok(a), Ok(d)) => nex_spell::parse(&a, &d),
                            (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
                        }
                    }
                    Source::Session => match &session {
                        Some((a, d)) => nex_spell::parse(a, d),
                        None => Err("not downloaded".into()),
                    },
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Arrival::Parsed(code, parsed.map(Box::new)));
                }
                ctx.request_repaint();
            };
            // a large dictionary takes a moment to read: not on the
            // window's thread, where there are threads
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(job);
            #[cfg(target_arch = "wasm32")]
            job();
        }
    }

    /// Downloads language `code` (Manage Dictionaries > Download).
    pub fn download(&mut self, ctx: &egui::Context, code: &str) {
        let Some(entry) = nex_spell::catalog_entry(code) else {
            return;
        };
        if !self.downloading.insert(code.to_string()) {
            return;
        }
        self.status.clear();
        let aff_url = nex_spell::download_url(entry, "aff");
        let dic_url = nex_spell::download_url(entry, "dic");
        let inbox = self.inbox.clone();
        let ctx = ctx.clone();
        let code = code.to_string();
        let deliver = move |result: Result<(Vec<u8>, Vec<u8>), String>| {
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Arrival::Fetched(code, result));
            }
            ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            use std::io::Read as _;
            let agent = ureq::AgentBuilder::new()
                .timeout(std::time::Duration::from_secs(60))
                .build();
            let get = |url: &str| -> Result<Vec<u8>, String> {
                let resp = agent.get(url).call().map_err(|e| e.to_string())?;
                let mut bytes = Vec::new();
                resp.into_reader()
                    .take(64 << 20)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                Ok(bytes)
            };
            deliver(get(&aff_url).and_then(|a| Ok((a, get(&dic_url)?))));
        });
        #[cfg(target_arch = "wasm32")]
        crate::platform::fetch_pair(&aff_url, &dic_url, move |r| {
            deliver(r.ok_or_else(|| "the download failed".to_string()))
        });
    }

    /// Removes a downloaded dictionary.
    pub fn remove(&mut self, code: &str) {
        if let Some(Installed {
            source: Source::Downloaded(aff),
            ..
        }) = self.installed.iter().find(|i| i.code == code)
        {
            let _ = std::fs::remove_file(aff.with_extension("dic"));
            let _ = std::fs::remove_file(aff);
        }
        self.session.retain(|(c, _, _)| c != code);
        if self.languages.iter().any(|l| l == code) {
            self.toggle_language(code);
        }
        self.rescan();
    }

    /// What arrived from the threads and the network.
    fn take_arrivals(&mut self) {
        let arrivals: Vec<Arrival> = match self.inbox.lock() {
            Ok(mut inbox) => inbox.drain(..).collect(),
            Err(_) => return,
        };
        for a in arrivals {
            match a {
                Arrival::Parsed(code, Ok(dict)) => {
                    // still wanted?
                    if self.languages.contains(&code) && self.loading.contains(&code) {
                        self.speller.add_dictionary(&code, *dict);
                        self.changed();
                    }
                }
                Arrival::Parsed(code, Err(e)) => {
                    self.status = format!(
                        "The {} dictionary could not be read: {e}",
                        dictionary_name(&code)
                    );
                }
                Arrival::Fetched(code, Ok((aff, dic))) => {
                    self.downloading.remove(&code);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let dir = dictionary_dir();
                        let written = std::fs::create_dir_all(&dir)
                            .and_then(|_| std::fs::write(dir.join(format!("{code}.aff")), &aff))
                            .and_then(|_| std::fs::write(dir.join(format!("{code}.dic")), &dic));
                        if let Err(e) = written {
                            self.status = format!("Could not save the dictionary: {e}");
                            continue;
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        self.session.retain(|(c, _, _)| *c != code);
                        self.session.push((code.clone(), aff, dic));
                    }
                    self.rescan();
                    // a language downloaded is a language wanted
                    if !self.languages.contains(&code) {
                        self.languages.push(code);
                        self.save_settings();
                    }
                    self.changed();
                }
                Arrival::Fetched(code, Err(e)) => {
                    self.downloading.remove(&code);
                    self.status = format!(
                        "Could not download the {} dictionary: {e}",
                        dictionary_name(&code)
                    );
                }
            }
        }
    }

    /// Reload Dictionaries: every dictionary and the user dictionary
    /// read again.
    pub fn reload(&mut self) {
        self.speller = Speller::new();
        self.loading.clear();
        let user = crate::app::read_config(USER_FILE).unwrap_or_default();
        self.speller.set_user_words(&user);
        self.rescan();
        self.changed();
    }
}

/// Every frame: settings on the first, dictionaries as they arrive, the
/// Spell Check window.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.spell;
    if !s.started {
        s.started = true;
        s.load_settings();
        s.rescan();
        // the web app downloads the chosen languages again
        let missing: Vec<String> = s
            .languages
            .iter()
            .filter(|l| !s.is_installed(l) && nex_spell::catalog_entry(l).is_some())
            .cloned()
            .collect();
        if crate::platform::IS_WEB && s.auto {
            for code in missing {
                s.download(ctx, &code);
            }
        }
    }
    s.take_arrivals();
    if s.auto {
        s.load_missing(ctx);
    }
    show_window(app, ctx);
}

// ---- what is checked -----------------------------------------------------

/// How a language is checked.
enum Mode {
    /// Everything but these ranges of each line.
    Except(Vec<Vec<(usize, usize)>>),
    /// Only these ranges of each line (comments and strings).
    Only(Vec<Vec<(usize, usize)>>),
    All,
    Nothing,
}

/// Languages of prose: checked through, but for code, links and markup.
pub(crate) fn is_prose(language: &Language) -> bool {
    if language.name.starts_with("udl:") {
        return true;
    }
    matches!(
        language.name,
        "normal" | "markdown" | "html" | "latex" | "tex" | "txt2tags" | "rst" | "asciidoc"
    ) || matches!(
        language.lsp_id,
        "markdown" | "latex" | "tex" | "html" | "restructuredtext" | "asciidoc" | "typst" | "org"
    )
}

/// Highlight names that are not prose, in a prose language.
pub(crate) fn not_prose(capture: &str) -> bool {
    let c = capture.split("|#").next().unwrap_or(capture);
    [
        "literal",
        "raw",
        "uri",
        "url",
        "link_url",
        "tag",
        "attribute",
        "keyword",
        "function",
        "operator",
        "number",
        "constant",
        "property",
        "variable",
        "label",
        "escape",
    ]
    .iter()
    .any(|k| c.contains(k))
}

/// Comments and strings, in code.
/// In the code of a notebook only comments, and so its Markdown: its texts
/// are data, names and labels.
fn comment(capture: &str) -> bool {
    capture.starts_with("comment") && comment_or_string(capture)
}

fn comment_or_string(capture: &str) -> bool {
    let c = capture.split("|#").next().unwrap_or(capture);
    (c.starts_with("comment") || c.starts_with("string") || c.contains("docstring"))
        && !c.contains("regex")
        && !c.contains("escape")
        && !c.contains("special")
}

#[allow(clippy::too_many_arguments)]
fn mode(
    syntax: &mut crate::syntax::Syntax,
    code_comments_only: bool,
    tab_id: u64,
    language: &Language,
    doc: &Document,
    first: usize,
    last: usize,
) -> Mode {
    if language.name.starts_with("udl:") {
        return Mode::All;
    }
    let ranges = |syntax: &mut crate::syntax::Syntax, wanted: fn(&str) -> bool| {
        if syntax.patient {
            syntax.capture_ranges(tab_id, language, doc, first, last, wanted)
        } else {
            syntax.capture_ranges_soon(tab_id, language, doc, first..last, wanted)
        }
    };
    if is_prose(language) {
        return match ranges(syntax, not_prose) {
            Some(r) => Mode::Except(r),
            // it may be code
            None if syntax.loading() => Mode::Nothing,
            None => Mode::All,
        };
    }
    if !code_comments_only {
        return Mode::All;
    }
    let wanted = match crate::repl::notebook_of(doc) {
        Some(_) => comment,
        None => comment_or_string,
    };
    match ranges(syntax, wanted) {
        Some(r) => Mode::Only(r),
        None => Mode::Nothing,
    }
}

/// The misspelt words of lines `first..last`, as char ranges of the
/// document.
#[allow(clippy::too_many_arguments)]
fn misses_in(
    spell: &mut State,
    syntax: &mut crate::syntax::Syntax,
    tab_id: u64,
    language: &Language,
    doc: &Document,
    first: usize,
    last: usize,
    out: &mut Vec<(usize, usize)>,
) {
    let last = last.min(doc.len_lines());
    if first >= last {
        return;
    }
    let mode = mode(
        syntax,
        spell.code_comments_only,
        tab_id,
        language,
        doc,
        first,
        last,
    );
    if matches!(mode, Mode::Nothing) {
        return;
    }
    let opts = spell.opts;
    for line in first..last {
        let k = line - first;
        let ranges = match &mode {
            Mode::Only(r) => {
                let r = r.get(k).map(Vec::as_slice).unwrap_or(&[]);
                if r.is_empty() {
                    continue;
                }
                Some((true, r))
            }
            Mode::Except(r) => Some((false, r.get(k).map(Vec::as_slice).unwrap_or(&[]))),
            _ => None,
        };
        let start = doc.line_start(line);
        // no prose, and too much to check while it is typed in
        if doc.line_end(line) - start > crate::syntax::LONG_LINE {
            continue;
        }
        let text = doc.line_text(line);
        for (a, b) in spell.speller.misspelt(&text, &opts) {
            let keep = match ranges {
                Some((true, r)) => r.iter().any(|&(x, y)| x <= a && b <= y),
                Some((false, r)) => !r.iter().any(|&(x, y)| a < y && x < b),
                None => true,
            };
            if keep {
                out.push((start + a, start + b));
            }
        }
    }
}

fn hash_of(parts: impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(parts)
}

/// Before view `index` (showing tab `doc_index`'s document) is drawn: the
/// misspelt words around the lines on screen.
pub fn prepare(app: &mut App, index: usize, doc_index: usize, language: &Language, large: bool) {
    let App {
        spell,
        syntax,
        tabs,
        ..
    } = app;
    if !spell.active() || large {
        if index < tabs.len() {
            let v = &mut tabs[index].view.spell;
            v.misses.clear();
            v.key = 0;
            v.checked = Checked::default();
        }
        return;
    }
    let (Some(tab), Some(doc_tab)) = (tabs.get(index), tabs.get(doc_index)) else {
        return;
    };
    let doc = &doc_tab.doc;
    let (top, bottom) = tab.view.visible_lines;
    let bottom = if bottom <= top { top + 80 } else { bottom };
    let first = top.saturating_sub(MARGIN_LINES);
    let last = (bottom + MARGIN_LINES).min(doc.len_lines());
    let caret = doc.sel.caret;
    let text = hash_of((
        doc.revision(),
        syntax.trees(doc_tab.id),
        syntax.loaded(),
        syntax.enabled,
        spell.generation,
        language.name,
        doc_tab.id,
    ));
    let key = hash_of((text, first, last, caret));
    if key == tab.view.spell.key {
        return;
    }
    let mut checked = tab.view.spell.checked.clone();
    checked.move_to(text, first..last, doc, |lines, out| {
        let (first, last) = (lines.start, lines.end);
        misses_in(spell, syntax, doc_tab.id, language, doc, first, last, out);
    });
    // the word being typed is not underlined until the caret leaves it
    let mut misses = checked.words.clone();
    misses.retain(|&(a, b)| !(a < caret && caret == b));
    let v = &mut tabs[index].view.spell;
    v.misses = misses;
    v.key = key;
    v.checked = checked;
}

// ---- commands ------------------------------------------------------------

/// Every misspelt word of the active document (Find All, Next, Previous).
fn all_misses(app: &mut App) -> Vec<(usize, usize)> {
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let App {
        spell,
        syntax,
        tabs,
        ..
    } = app;
    let tab = &tabs[index];
    let mut out = Vec::new();
    let lines = tab.doc.len_lines();
    let mut first = 0;
    syntax.patient = true;
    while first < lines {
        let last = (first + 1000).min(lines);
        misses_in(
            spell, syntax, tab.id, language, &tab.doc, first, last, &mut out,
        );
        first = last;
    }
    syntax.patient = false;
    out
}

fn ensure_ready(app: &mut App) -> bool {
    if app.spell.speller.has_dictionaries() {
        return true;
    }
    app.dialogs.message(
        "DSpellCheck",
        if app.spell.languages.is_empty() {
            "No language is chosen. Choose one in Plugins > DSpellCheck > Change Current Language."
        } else {
            "The dictionaries are still loading. Try again in a moment."
        },
    );
    false
}

/// The commands of Plugins > DSpellCheck. False for any other command.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    match id {
        ID_AUTO => {
            let s = &mut app.spell;
            s.auto = !s.auto;
            s.save_settings();
            s.changed();
        }
        ID_NEXT | ID_PREV => {
            if !ensure_ready(app) {
                return true;
            }
            let misses = all_misses(app);
            let doc = app.doc();
            let sel = doc.sel;
            let found = if id == ID_NEXT {
                misses
                    .iter()
                    .find(|(a, _)| *a >= sel.end().max(sel.caret) && *a != sel.start())
                    .or(misses.first())
            } else {
                misses
                    .iter()
                    .rev()
                    .find(|(_, b)| *b <= sel.start() && *b != sel.end())
                    .or(misses.last())
            };
            match found {
                Some(&(a, b)) => {
                    doc.select(a, b);
                    app.tab().view.reveal_caret = true;
                }
                None => app
                    .dialogs
                    .message("DSpellCheck", "No misspelt words were found."),
            }
        }
        ID_SELECT_ALL => {
            if !ensure_ready(app) {
                return true;
            }
            let misses = all_misses(app);
            let Some((&(a, b), rest)) = misses.split_first() else {
                app.dialogs
                    .message("DSpellCheck", "No misspelt words were found.");
                return true;
            };
            let sel = |a: usize, b: usize| nex_core::Selection {
                anchor: a,
                caret: b,
            };
            let others = rest.iter().map(|&(a, b)| sel(a, b)).collect();
            app.doc().set_selections(sel(a, b), others);
            app.tab().view.reveal_caret = true;
        }
        ID_COPY_ALL => {
            if !ensure_ready(app) {
                return true;
            }
            let misses = all_misses(app);
            let doc = app.doc();
            let mut words: Vec<String> = Vec::new();
            for (a, b) in misses {
                let w = doc.slice(a, b);
                if !words.contains(&w) {
                    words.push(w);
                }
            }
            ctx.copy_text(words.join("\n"));
        }
        ID_MANAGE => app.spell.window = Some(Page::Dictionaries),
        ID_SETTINGS => app.spell.window = Some(Page::Options),
        ID_RELOAD => {
            app.spell.reload();
            app.notify(ctx, "The dictionaries were read again");
        }
        ID_ABOUT => app.dialogs.message(
            "DSpellCheck",
            "DSpellCheck for NotepadEX\n\nSpell checking with Hunspell dictionaries, as the \
             DSpellCheck plugin of Notepad++, built in and written in Rust.\n\nEnglish (United \
             States) is included (SCOWL word list). Other languages download from \
             wooorm/dictionaries.",
        ),
        ID_LANG_FIRST..=ID_LANG_LAST => {
            let i = (id - ID_LANG_FIRST) as usize;
            if let Some(code) = app.spell.installed.get(i).map(|i| i.code.clone()) {
                app.spell.toggle_language(&code);
            }
        }
        _ => return false,
    }
    true
}

/// Whether a DSpellCheck command shows a check mark.
pub fn checked(state: &State, id: i32) -> bool {
    match id {
        ID_AUTO => state.auto,
        ID_LANG_FIRST..=ID_LANG_LAST => state
            .installed
            .get((id - ID_LANG_FIRST) as usize)
            .is_some_and(|i| state.languages.contains(&i.code)),
        _ => false,
    }
}

fn check(on: bool, title: &str) -> String {
    if on {
        format!("✔ {title}")
    } else {
        title.to_string()
    }
}

/// Languages in the menu, and in the command palette.
const MENU_LANGUAGES: usize = (ID_LANG_LAST - ID_LANG_FIRST + 1) as usize;

/// The name of a dictionary, in the language of the interface.
fn dictionary_name(code: &str) -> String {
    crate::native_lang::ui(&nex_spell::display_name(code)).into_owned()
}

/// Change Current Language, for the command palette.
pub fn palette_languages(state: &State) -> impl Iterator<Item = (String, i32)> + '_ {
    let path = "Plugins: DSpellCheck: Change Current Language";
    (ID_LANG_FIRST..=ID_LANG_LAST)
        .zip(&state.installed)
        .map(move |(id, inst)| {
            let name = dictionary_name(&inst.code);
            (format!("{path}: {name}"), id)
        })
}

/// Plugins > DSpellCheck.
pub fn menu(
    state: &State,
    ui: &mut egui::Ui,
    entries: &[(i32, &str)],
    on: &dyn Fn(i32) -> bool,
    shortcut: &dyn Fn(i32) -> Option<String>,
    clicked: &mut Option<i32>,
) {
    ui.scroll_menu_button("DSpellCheck", |ui| {
        for (id, title) in entries {
            if *title == "-" {
                ui.separator();
                continue;
            }
            if *id == ID_MANAGE {
                ui.scroll_menu_button("Change Current Language", |ui| {
                    // the on/off switch beside the languages it applies to
                    if ui
                        .button(check(state.auto, "Spell Check Enabled"))
                        .clicked()
                    {
                        *clicked = Some(ID_AUTO);
                    }
                    ui.separator();
                    for (i, inst) in state.installed.iter().enumerate().take(MENU_LANGUAGES) {
                        let id = ID_LANG_FIRST + i as i32;
                        let name = dictionary_name(&inst.code);
                        if ui.button(check(checked(state, id), &name)).clicked() {
                            *clicked = Some(id);
                        }
                    }
                    ui.separator();
                    if ui.button("More Languages...").clicked() {
                        *clicked = Some(ID_MANAGE);
                    }
                });
            }
            let mut button = egui::Button::new(check(checked(state, *id) || on(*id), title));
            if let Some(s) = shortcut(*id) {
                button = button.shortcut_text(s);
            }
            if ui.add(button).clicked() {
                *clicked = Some(*id);
            }
        }
    });
}

/// What the editor's context menu asks of the spell checker.
pub enum Action {
    Replace(usize, usize, String),
    Ignore(String),
    Add(String),
}

/// The head of the editor's context menu over a misspelt word: its
/// corrections, Ignore and Add to Dictionary.
pub fn context_items(state: &mut State, ui: &mut egui::Ui, word: &ContextWord) -> Option<Action> {
    let (a, b, text) = word;
    let mut action = None;
    let (suggestions, note) = match state.suggestions_for(ui.ctx(), text) {
        Suggestions::Found(found) if found.is_empty() => (found, "No suggestions"),
        Suggestions::Found(found) => (found, ""),
        Suggestions::Soon => (Vec::new(), "Looking for suggestions..."),
        Suggestions::TooLong => (Vec::new(), "No suggestions: looking took too long"),
    };
    if !note.is_empty() {
        ui.add_enabled(false, egui::Button::new(note));
    }
    for s in suggestions {
        if ui.button(egui::RichText::new(&s).strong()).clicked() {
            action = Some(Action::Replace(*a, *b, s));
            ui.close();
        }
    }
    ui.separator();
    if ui
        .button(format!("Ignore \"{text}\" for Current Session"))
        .clicked()
    {
        action = Some(Action::Ignore(text.clone()));
        ui.close();
    }
    if ui.button(format!("Add \"{text}\" to Dictionary")).clicked() {
        action = Some(Action::Add(text.clone()));
        ui.close();
    }
    ui.separator();
    action
}

/// Carries out what the context menu asked for.
pub fn apply(state: &mut State, doc: &mut Document, action: Action) {
    match action {
        Action::Replace(a, b, text) => {
            // the word may have changed since the menu opened
            if b <= doc.len_chars() {
                doc.begin_undo_group();
                doc.replace_range(a, b, &text);
                doc.end_undo_group();
            }
            state.changed();
        }
        Action::Ignore(w) => state.ignore_word(&w),
        Action::Add(w) => state.add_word(&w),
    }
}

// ---- the Spell Check window ---------------------------------------------

fn show_window(app: &mut App, ctx: &egui::Context) {
    let Some(page) = app.spell.window else {
        return;
    };
    let mut open = true;
    let App {
        spell: s, grammar, ..
    } = app;
    let mut page_now = page;
    crate::os_window::simple(ctx, "dspellcheck", "DSpellCheck", 560.0, &mut open, |ui| {
        ui.horizontal(|ui| {
            for (p, name) in [
                (Page::Dictionaries, "Dictionaries"),
                (Page::Options, "Options"),
                (Page::UserDictionary, "User Dictionary"),
                (Page::Grammar, "Grammar and Style"),
            ] {
                if ui.selectable_label(page_now == p, name).clicked() {
                    if p == Page::UserDictionary {
                        s.user_text = s.speller.user_words().join("\n");
                    }
                    page_now = p;
                }
            }
        });
        ui.separator();
        match page_now {
            Page::Dictionaries => dictionaries_page(s, ui, ctx),
            Page::Options => options_page(s, ui),
            Page::UserDictionary => user_page(s, ui),
            Page::Grammar => crate::grammar::page(grammar, ui, &s.languages),
        }
        if !s.status.is_empty() {
            ui.separator();
            ui.colored_label(ui.visuals().warn_fg_color, &s.status);
        }
    });
    app.spell.window = open.then_some(page_now);
}

fn dictionaries_page(s: &mut State, ui: &mut egui::Ui, ctx: &egui::Context) {
    if ui
        .checkbox(&mut s.auto, "Enable spell checking")
        .on_hover_text("Off: no underlines, whatever languages are ticked below.")
        .changed()
    {
        s.save_settings();
        s.changed();
    }
    ui.separator();
    ui.label("Tick the languages to check against. A word is right when any of them has it.");
    ui.horizontal(|ui| {
        ui.label("Filter:");
        ui.text_edit_singleline(&mut s.filter);
    });
    // the installed ones first, then the catalog
    let mut rows: Vec<(String, Option<Source>)> = s
        .installed
        .iter()
        .map(|i| (i.code.clone(), Some(i.source.clone())))
        .collect();
    for e in nex_spell::CATALOG {
        if !rows.iter().any(|(c, _)| c.eq_ignore_ascii_case(e.code)) {
            rows.push((e.code.to_string(), None));
        }
    }
    let filter = s.filter.to_lowercase();
    rows.retain(|(code, _)| {
        filter.is_empty()
            || code.to_lowercase().contains(&filter)
            || dictionary_name(code)
                .to_lowercase()
                .contains(&filter)
    });
    let mut toggle = None;
    let mut download = None;
    let mut remove = None;
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            egui::Grid::new("dspellcheck-dicts")
                .striped(true)
                .num_columns(4)
                .show(ui, |ui| {
                    for (code, source) in &rows {
                        let mut on = s.languages.contains(code);
                        let name = dictionary_name(code);
                        let box_ =
                            ui.add_enabled(source.is_some(), egui::Checkbox::new(&mut on, name));
                        if box_.changed() {
                            toggle = Some(code.clone());
                        }
                        ui.weak(code.as_str());
                        let where_ = match source {
                            Some(Source::Bundled) => "Included",
                            Some(Source::Downloaded(_)) => "Downloaded",
                            Some(Source::System(_)) => "On this computer",
                            Some(Source::Session) => "Downloaded",
                            None if s.downloading.contains(code) => "Downloading...",
                            None => "",
                        };
                        ui.label(where_);
                        match source {
                            None if !s.downloading.contains(code) => {
                                if ui.button("Download").clicked() {
                                    download = Some(code.clone());
                                }
                            }
                            Some(Source::Downloaded(_) | Source::Session) => {
                                if ui.button("Remove").clicked() {
                                    remove = Some(code.clone());
                                }
                            }
                            _ => {
                                ui.label("");
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    if let Some(code) = toggle {
        s.toggle_language(&code);
    }
    if let Some(code) = download {
        s.download(ctx, &code);
    }
    if let Some(code) = remove {
        s.remove(&code);
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Reload Dictionaries").clicked() {
            s.reload();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if ui.button("Open Dictionaries Folder").clicked() {
            let dir = dictionary_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = crate::platform::open_with_system(&dir.display().to_string());
        }
    });
    ui.weak(
        "Dictionaries come from wooorm/dictionaries (Hunspell format); each keeps its own license.",
    );
}

fn options_page(s: &mut State, ui: &mut egui::Ui) {
    let mut changed = false;
    changed |= ui
        .checkbox(&mut s.auto, "Spell check document automatically")
        .changed();
    changed |= ui
        .checkbox(
            &mut s.code_comments_only,
            "In code, check only comments and strings",
        )
        .changed();
    ui.add_space(6.0);
    ui.label("Ignore words:");
    let o = &mut s.opts;
    changed |= ui
        .checkbox(&mut o.ignore_numbers, "having numbers")
        .changed();
    changed |= ui
        .checkbox(&mut o.ignore_capitalized, "starting with a capital letter")
        .changed();
    changed |= ui
        .checkbox(
            &mut o.ignore_mixed_case,
            "having capital letters not only at the start",
        )
        .changed();
    changed |= ui
        .checkbox(&mut o.ignore_all_caps, "in ALL CAPITALS")
        .changed();
    changed |= ui.checkbox(&mut o.ignore_underscore, "having _").changed();
    ui.horizontal(|ui| {
        ui.label("shorter than");
        changed |= ui
            .add(egui::DragValue::new(&mut o.min_length).range(1..=10))
            .changed();
        ui.label("letters");
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Suggestions in the context menu:");
        changed |= ui
            .add(egui::DragValue::new(&mut s.suggestions).range(1..=15))
            .changed();
    });
    if changed {
        s.save_settings();
        s.changed();
    }
}

fn user_page(s: &mut State, ui: &mut egui::Ui) {
    ui.label("Words added to the dictionary, one a line:");
    egui::ScrollArea::vertical()
        .max_height(300.0)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut s.user_text)
                    .desired_width(f32::INFINITY)
                    .desired_rows(14),
            );
        });
    ui.horizontal(|ui| {
        if ui.button("Save").clicked() {
            s.speller.set_user_words(&s.user_text);
            s.save_user_words();
            s.changed();
        }
        if ui.button("Clear Ignored Words").clicked() {
            s.speller.clear_ignored();
            s.changed();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_sort_prose_from_code() {
        assert!(comment_or_string("comment"));
        assert!(comment_or_string("comment.doc"));
        assert!(comment_or_string("string|#6"));
        assert!(!comment_or_string("string.regex"));
        assert!(!comment_or_string("keyword"));
        assert!(not_prose("text.literal"));
        assert!(not_prose("tag|#1"));
        assert!(!not_prose("text.emphasis"));
    }

    /// In a long note the code is found in the background: typing does not
    /// wait, and what is found in the end is the same.
    #[test]
    fn a_long_note_is_not_waited_for() {
        let mut syntax = crate::syntax::Syntax::new();
        let lang = nex_core::lang::by_name("markdown").unwrap();
        let part = "Some *text* with `code`, a [link](https://example.com) and more.\n\n";
        let mut doc = Document::from_bytes(part.repeat(1_000).as_bytes());
        syntax.wait(lang, &doc);
        let lines = 980..1_060;
        let soon = |s: &mut crate::syntax::Syntax, doc: &Document| {
            s.capture_ranges_soon(1, lang, doc, lines.clone(), not_prose)
        };
        soon(&mut syntax, &doc);
        for typed in ["x", "`", "y", "`", "\n", "**b**"] {
            let at = doc.line_start(1_000) + 4;
            doc.set_caret(at, false);
            doc.insert(typed);
            assert!(soon(&mut syntax, &doc).is_some());
        }
        let mut fresh = crate::syntax::Syntax::new();
        fresh.wait(lang, &doc);
        fresh.patient = true;
        let expected = {
            // (the first look is at a part of the note)
            fresh.capture_ranges(2, lang, &doc, lines.start, lines.end, not_prose);
            while fresh.poll() {
                std::thread::yield_now();
            }
            fresh.capture_ranges(2, lang, &doc, lines.start, lines.end, not_prose)
        };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        // asked again only when there is more to tell, as `prepare` does
        let mut seen = None;
        loop {
            let trees = Some(syntax.trees(1));
            if trees != seen {
                seen = trees;
                if soon(&mut syntax, &doc) == expected {
                    break;
                }
            }
            assert!(std::time::Instant::now() < until, "other ranges");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(expected.unwrap().iter().any(|l| !l.is_empty()));
    }

    #[test]
    fn languages_of_prose() {
        let normal = nex_core::lang::normal_text();
        assert!(is_prose(normal));
        let rust = nex_core::lang::LANGUAGES
            .iter()
            .find(|l| l.name == "rust")
            .unwrap();
        assert!(!is_prose(rust));
    }

    #[test]
    fn menu_commands_have_titles() {
        for id in [
            ID_AUTO,
            ID_NEXT,
            ID_PREV,
            ID_SELECT_ALL,
            ID_COPY_ALL,
            ID_MANAGE,
            ID_SETTINGS,
            ID_RELOAD,
            ID_ABOUT,
        ] {
            assert!(crate::bundled_plugins::title(id).is_some(), "{id}");
        }
    }

    #[test]
    fn scrolling_checks_only_the_new_lines() {
        let mut doc = Document::new();
        // each line has one word, which starts it
        doc.insert(&"word\n".repeat(100));
        let mut kept = Checked::default();
        let mut go = |key: u64, lines: std::ops::Range<usize>| {
            let mut asked = Vec::new();
            kept.move_to(key, lines.clone(), &doc, |new, out| {
                out.extend(new.clone().map(|l| (l * 5, l * 5 + 4)));
                asked.extend(new);
            });
            let all: Vec<_> = lines.map(|l| (l * 5, l * 5 + 4)).collect();
            assert_eq!(kept.words, all);
            asked
        };
        assert_eq!(go(1, 10..20), (10..20).collect::<Vec<_>>());
        assert_eq!(go(1, 13..23), [20, 21, 22]);
        assert_eq!(go(1, 11..21), [11, 12]);
        assert_eq!(go(1, 9..23), [9, 10, 21, 22]);
        assert!(go(1, 12..15).is_empty());
        assert_eq!(go(1, 98..101), [98, 99, 100]);
        assert_eq!(go(2, 98..101), [98, 99, 100]);
    }

    #[test]
    fn context_menu_corrects_a_word() {
        let mut state = State::default();
        let (aff, dic) = nex_spell::bundled_files();
        state
            .speller
            .add_dictionary("en_US", nex_spell::parse_text(&aff, &dic).unwrap());
        let mut doc = Document::new();
        doc.insert("A sentense here.");
        let mut misses = Vec::new();
        let opts = state.opts;
        for (a, b) in state.speller.misspelt(&doc.line_text(0), &opts) {
            misses.push((a, b));
        }
        assert_eq!(misses, [(2, 10)]);
        let view = SpellView {
            misses,
            ..Default::default()
        };
        let word = view.word_at(&doc, 5).unwrap();
        assert_eq!(word.2, "sentense");
        // (looked for on a thread)
        let ctx = egui::Context::default();
        let mut found = state.suggestions_for(&ctx, &word.2);
        while found == Suggestions::Soon {
            std::thread::sleep(std::time::Duration::from_millis(10));
            found = state.suggestions_for(&ctx, &word.2);
        }
        assert!(
            matches!(&found, Suggestions::Found(f) if f.contains(&"sentence".to_string())),
            "{found:?}"
        );
        apply(
            &mut state,
            &mut doc,
            Action::Replace(2, 10, "sentence".into()),
        );
        assert_eq!(doc.text(), "A sentence here.");
        apply(&mut state, &mut doc, Action::Ignore("qwzx".into()));
        assert!(state.speller.check("qwzx"));
    }
}
