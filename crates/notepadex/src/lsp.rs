//! Language servers in the editor: the Language menu, the status bar's
//! language and server state, diagnostics, hover, completion and go to
//! definition.
//!
//! The servers themselves run in `nex-lsp`: programs on the desktop, web
//! workers in the web app. Every frame [`frame`] sends the documents that
//! changed, turns the server's answers into what the editor draws
//! (`crate::lsp_ui::LspView`) and acts on what the editor asked for.

use crate::app::App;
use crate::lsp_ui::{CompletionEntry, CompletionList, Squiggle};
use crate::scroll_menu::UiExt as _;
use nex_core::{lang, Document, Language};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Command palette entries (outside the Notepad++ command range).
pub const CMD_LSP_INSTALL: i32 = 900_100;
pub const CMD_LSP_RESTART: i32 = 900_101;
pub const CMD_LSP_DEFINITION: i32 = 900_102;
pub const CMD_LSP_CONFIG: i32 = 900_103;
pub const CMD_LSP_FIRST: i32 = 900_104;
pub const CMD_LSP_DECLARATION: i32 = 900_104;
pub const CMD_LSP_TYPE_DEFINITION: i32 = 900_105;
pub const CMD_LSP_IMPLEMENTATION: i32 = 900_106;
pub const CMD_LSP_REFERENCES: i32 = 900_107;
pub const CMD_LSP_RENAME: i32 = 900_108;
pub const CMD_LSP_CODE_ACTIONS: i32 = 900_109;
pub const CMD_LSP_ORGANIZE_IMPORTS: i32 = 900_110;
pub const CMD_LSP_FORMAT: i32 = 900_111;
pub const CMD_LSP_FORMAT_SELECTION: i32 = 900_112;
pub const CMD_LSP_SIGNATURE: i32 = 900_113;
pub const CMD_LSP_DOCUMENT_SYMBOLS: i32 = 900_114;
pub const CMD_LSP_WORKSPACE_SYMBOLS: i32 = 900_115;
pub const CMD_LSP_EXPAND_SELECTION: i32 = 900_116;
pub const CMD_LSP_SHRINK_SELECTION: i32 = 900_117;
pub const CMD_LSP_INCOMING_CALLS: i32 = 900_118;
pub const CMD_LSP_OUTGOING_CALLS: i32 = 900_119;
pub const CMD_LSP_SUPERTYPES: i32 = 900_120;
pub const CMD_LSP_SUBTYPES: i32 = 900_121;
pub const CMD_LSP_OPEN_LINK: i32 = 900_122;
pub const CMD_LSP_PROBLEMS: i32 = 900_123;
pub const CMD_LSP_TOGGLE_INLAY: i32 = 900_124;
pub const CMD_LSP_TOGGLE_SEMANTIC: i32 = 900_125;
pub const CMD_LSP_TOGGLE_LENS: i32 = 900_126;
pub const CMD_LSP_TOGGLE_FORMAT_ON_SAVE: i32 = 900_127;
pub const CMD_LSP_COLOR: i32 = 900_128;
pub const CMD_LSP_TOGGLE_LINKED: i32 = 900_129;
pub const CMD_LSP_TOGGLE_COLORS: i32 = 900_130;
/// Shows or hides the Hierarchy panel.
pub const CMD_LSP_HIERARCHY: i32 = 900_131;
/// Opens the Zed Extensions Manager with those for the language.
pub const CMD_LSP_FIND_EXTENSION: i32 = 900_132;
pub const CMD_LSP_LAST: i32 = 900_132;

/// The Plugins > Language Server menu, in order; `0` is a separator. The
/// command palette lists the same entries as "Language Server: ...".
pub const MENU: &[(&str, i32)] = &[
    ("Go to Definition", CMD_LSP_DEFINITION),
    ("Go to Declaration", CMD_LSP_DECLARATION),
    ("Go to Type Definition", CMD_LSP_TYPE_DEFINITION),
    ("Go to Implementation", CMD_LSP_IMPLEMENTATION),
    ("Find All References", CMD_LSP_REFERENCES),
    ("-", 0),
    ("Go to Symbol in Document...", CMD_LSP_DOCUMENT_SYMBOLS),
    ("Go to Symbol in Project...", CMD_LSP_WORKSPACE_SYMBOLS),
    ("Show Calls To", CMD_LSP_INCOMING_CALLS),
    ("Show Calls From", CMD_LSP_OUTGOING_CALLS),
    ("Show Supertypes", CMD_LSP_SUPERTYPES),
    ("Show Subtypes", CMD_LSP_SUBTYPES),
    ("Hierarchy Panel", CMD_LSP_HIERARCHY),
    ("-", 0),
    ("Rename Symbol...", CMD_LSP_RENAME),
    ("Code Actions...", CMD_LSP_CODE_ACTIONS),
    ("Organize Imports", CMD_LSP_ORGANIZE_IMPORTS),
    ("Format Document", CMD_LSP_FORMAT),
    ("Format Selection", CMD_LSP_FORMAT_SELECTION),
    ("Show Parameter Info", CMD_LSP_SIGNATURE),
    ("Expand Selection", CMD_LSP_EXPAND_SELECTION),
    ("Shrink Selection", CMD_LSP_SHRINK_SELECTION),
    ("Open Link at Caret", CMD_LSP_OPEN_LINK),
    ("Edit Color at Caret...", CMD_LSP_COLOR),
    ("-", 0),
    ("Show Problems", CMD_LSP_PROBLEMS),
    ("Inlay Hints", CMD_LSP_TOGGLE_INLAY),
    ("Semantic Highlighting", CMD_LSP_TOGGLE_SEMANTIC),
    ("Code Lenses", CMD_LSP_TOGGLE_LENS),
    ("Format on Save", CMD_LSP_TOGGLE_FORMAT_ON_SAVE),
    ("Linked Editing", CMD_LSP_TOGGLE_LINKED),
    ("Document Colors", CMD_LSP_TOGGLE_COLORS),
    ("-", 0),
    ("Install for This Language", CMD_LSP_INSTALL),
    ("Find in Zed Extensions...", CMD_LSP_FIND_EXTENSION),
    ("Restart", CMD_LSP_RESTART),
    ("Settings (lsp.json)", CMD_LSP_CONFIG),
];

/// Whether the menu and the palette list a command: the servers of the web
/// app are part of it, so it installs none.
fn listed(id: i32) -> bool {
    !crate::platform::IS_WEB || id != CMD_LSP_INSTALL
}

/// The palette's "Language Server: ..." entries.
pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    let commands = MENU.iter().filter(|(_, id)| *id != 0 && listed(*id));
    commands.map(|(t, id)| {
        (
            format!("Language Server: {}", t.trim_end_matches("...")),
            *id,
        )
    })
}

/// Plugins > Language Server, after the plugins Notepad++ ships with.
pub fn plugin_menu(ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button("Language Server", |ui| {
        for (title, id) in MENU.iter().filter(|(_, id)| listed(*id)) {
            if *id == 0 {
                ui.separator();
            } else if ui.button(*title).clicked() {
                *clicked = Some(*id);
            }
        }
    });
}

/// Documents above this size are not sent to servers.
const MAX_BYTES: usize = 50 << 20;
/// Of documents above this size, servers are not asked for what covers all
/// of the text (semantic colours, inlay hints, folds...): the answers would
/// be as large. Errors, completion, tooltips and going to definitions work.
const MAX_WHOLE: usize = 8 << 20;

/// Whether servers are asked about all of `doc` at once.
pub(crate) fn asks_whole(doc: &Document) -> bool {
    doc.len_bytes() <= MAX_WHOLE
}

/// The text of `doc`, put together by who needs it: the servers' thread.
pub(crate) fn later(doc: &Document) -> nex_lsp::Text {
    let text = doc.frozen_text();
    nex_lsp::Text::later(move || text.into_text())
}

#[derive(Default)]
pub struct Lsp {
    /// Languages chosen in the Language menu, by tab id.
    pub chosen: HashMap<u64, &'static Language>,
    pub(crate) native: Option<Native>,
    /// The Hierarchy panel.
    pub(crate) hierarchy: crate::hierarchy::Tree,
}

impl Lsp {
    /// The tab `id` closed.
    pub fn forget(&mut self, id: u64) {
        self.chosen.remove(&id);
        if let Some(n) = &mut self.native {
            n.lenses.remove(&id);
        }
    }
}

/// Looks for the servers of the files of containers again, where none
/// runs: the container came up, or its commands installed some.
#[cfg(not(target_arch = "wasm32"))]
pub fn container_changed(app: &mut App, ctx: &egui::Context) {
    let tabs: Vec<u64> = app
        .tabs
        .iter()
        .filter(|t| {
            t.doc
                .path
                .as_deref()
                .and_then(nex_core::ssh::locate)
                .is_some_and(|(s, _)| s.is_container())
        })
        .map(|t| t.id)
        .filter(|t| !server_running(app, *t) && !resting(app, *t))
        .collect();
    for doc in tabs {
        native(app, ctx).manager.send(Command::Restart { doc });
    }
}

/// Whether a language server serves tab `tab`.
pub fn server_running(app: &App, tab: u64) -> bool {
    app.lsp.native.as_ref().is_some_and(|n| {
        matches!(
            n.states.get(&tab),
            Some(nex_lsp::ServerState::Running { .. })
        )
    })
}

/// Whether the language server of tab `tab` was stopped as nobody used it,
/// or starts after that: what it is asked is answered once it runs.
pub fn resting(app: &App, tab: u64) -> bool {
    let native = app.lsp.native.as_ref();
    native.is_some_and(|n| n.resting.contains(&tab))
}

/// Whether it is NotepadEX's own engine that serves tab `tab`.
pub fn builtin_running(app: &App, tab: u64) -> bool {
    app.lsp.native.as_ref().is_some_and(|n| {
        matches!(
            n.states.get(&tab),
            Some(nex_lsp::ServerState::Running { server })
                if server.starts_with(nex_lsp::builtin::ID)
        )
    })
}

pub fn is_word_char(c: char) -> bool {
    c == '$' || nex_core::is_word_char(c)
}

/// Start of the word that ends at `pos`.
pub fn word_start(doc: &Document, pos: usize) -> usize {
    let word = doc
        .rope()
        .reversed_chars_at(doc.char_to_offset(pos))
        .take_while(|c| is_word_char(*c))
        .count();
    pos - word
}

/// The language of a tab: the Language menu's choice, else detected from
/// the file name.
pub fn language_of(app: &App, index: usize) -> &'static Language {
    let tab = &app.tabs[index];
    if let Some(l) = app.lsp.chosen.get(&tab.id) {
        return l;
    }
    let path = tab.kind_path();
    if let Some(l) = app.udl.for_path(path) {
        return crate::udl::language(&l.name);
    }
    let detected = lang::detect(path);
    if detected.lang_type != nex_core::LangType::TEXT {
        return detected;
    }
    // a language that only a zedex extension knows
    match app.extensions.store.language_for_path(path) {
        Some(l) => extension_language(&l.name),
        None => detected,
    }
}

/// The `Language` of a language a zedex extension adds: NotepadEX's own when
/// it has it, else one made once per name ("Roc": `ext:roc`, "Roc file").
pub fn extension_language(name: &str) -> &'static Language {
    if let Some(l) = lang::by_zed_name(name) {
        return l;
    }
    use std::sync::{Mutex, OnceLock};
    static MADE: OnceLock<Mutex<HashMap<String, &'static Language>>> = OnceLock::new();
    let mut made = MADE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    made.entry(name.to_string()).or_insert_with(|| {
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        Box::leak(Box::new(Language {
            name: leak(format!("ext:{}", name.to_lowercase())),
            short_name: leak(name.to_string()),
            long_name: leak(format!("{name} file")),
            lang_type: nex_core::LangType::EXTERNAL,
            menu_id: None,
            extensions: &[],
            lsp_id: leak(name.to_lowercase().replace(' ', "")),
        }))
    })
}

/// The `nex_core::lang` name for a language named by an extension: a
/// Notepad++ language when one has that name, else `ext:<name>`.
pub fn language_name_for_extension(name: &str) -> String {
    extension_language(name).name.to_string()
}

/// Status bar text: the language's description, then the server's state.
pub fn status_text(app: &App) -> String {
    let index = app.active.min(app.tabs.len() - 1);
    let language = language_of(app, index);
    let server = app.lsp.native.as_ref().and_then(|n| {
        match n.states.get(&app.tabs[index].id)? {
            // the field beside it says where to get it
            ServerState::Missing { server, .. } if crate::zed_servers::field_shown(app) => {
                Some(crate::said!("{server} is not installed"))
            }
            state => describe(state, &n.progress),
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    let built = crate::build_errors::any(app);
    #[cfg(target_arch = "wasm32")]
    let built = false;
    let mut text = crate::native_lang::ui(language.long_name).into_owned();
    if let Some(s) = &server {
        text.push_str(&format!("    {s}"));
    }
    if server.is_some() || built {
        if let Some((e, w)) = crate::lsp_features::problem_counts(app) {
            text.push_str(&format!("    \u{2716} {e}  \u{26A0} {w}"));
        }
    }
    text
}

/// The Language menu shows the tab's language checked.
pub fn menu_checked(app: &App, id: i32) -> bool {
    let Some(name) = crate::resources::npp().command_names.get(&id) else {
        return false;
    };
    if !name.starts_with("IDM_LANG_") || app.tabs.is_empty() {
        return false;
    }
    let index = app.active.min(app.tabs.len() - 1);
    language_of(app, index).menu_id == Some(name.as_str())
}

/// Commands this module handles; false for any other.
pub fn run_command(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    let name = crate::resources::npp().command_names.get(&id).cloned();
    if let Some(language) = name.as_deref().and_then(lang::by_menu_id) {
        let tab = app.tab().id;
        app.lsp.chosen.insert(tab, language);
        return true;
    }
    native_command(app, ctx, id, name.as_deref())
}

/// Called once a frame, after the editor ran.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // a closed tab forgets its language
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.lsp.chosen.retain(|id, _| ids.contains(id));
    native_frame(app, ctx);
}

/// Fuzzy filter of completion candidates by what was typed: every typed
/// character in order, case ignored. Prefix matches come first, then the
/// server's order.
pub fn filter_completions<'a>(
    prefix: &str,
    items: impl Iterator<Item = (usize, &'a str, &'a str)>,
) -> Vec<usize> {
    let prefix = prefix.to_lowercase();
    let p: Vec<char> = prefix.chars().collect();
    let mut hits: Vec<(bool, &str, usize)> = items
        .filter_map(|(i, filter, sort)| {
            let f = filter.to_lowercase();
            let mut want = p.iter().peekable();
            for c in f.chars() {
                if want.peek() == Some(&&c) {
                    want.next();
                }
            }
            want.peek()
                .is_none()
                .then(|| (!f.starts_with(&prefix), sort, i))
        })
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, _, i)| i).collect()
}

// ---- the servers ------------------------------------------------------

use nex_lsp::{Command, CompletionItem, Config, Event, LspManager, Position, ServerState};

struct Synced {
    path: PathBuf,
    language: &'static Language,
    revision: u64,
    len: usize,
    dirty: bool,
    /// Its text there is packed ([`rest`]).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    resting: bool,
}

struct Completion {
    tab: u64,
    request: u64,
    word_start: usize,
    items: Vec<CompletionItem>,
    /// What was typed of the word when `shown` was made of `items`.
    shown_for: Option<String>,
    /// Indices into `items` of what is shown.
    shown: Vec<usize>,
    /// The labels extensions are making for `items`.
    labels: Option<crate::ext_labels::LabelSlot>,
    /// Their labels, by item, once made.
    styled: Vec<Option<crate::lsp_ui::StyledLabel>>,
    /// The servers answered.
    arrived: bool,
    /// The servers know more: typing on asks again.
    incomplete: bool,
    /// Items whose documentation and imports were asked for, and whether
    /// they came.
    resolved: HashMap<usize, bool>,
}

pub(crate) struct Native {
    pub(crate) manager: LspManager,
    /// Everything beyond completion, hover and definition.
    pub(crate) features: crate::lsp_features::State,
    /// The code lenses last shown, by tab.
    pub(crate) lenses: HashMap<u64, Vec<nex_lsp::features::CodeLens>>,
    config_path: Option<PathBuf>,
    /// The user chose Install for This Language: a failure is told in a
    /// dialog.
    install_asked: bool,
    /// The language servers enabled extensions declare, as last merged
    /// into the configuration.
    extension_servers: ExtensionServers,
    /// The folders of Folder as Workspace the servers know of.
    folders: Vec<PathBuf>,
    synced: HashMap<u64, Synced>,
    pub(crate) states: HashMap<u64, ServerState>,
    /// Tabs whose server rests, or starts after that. What it said last is
    /// still shown.
    resting: HashSet<u64>,
    /// When the servers were last told what is on screen, by the clock of
    /// [`crate::away::used_ms`], and what that was.
    #[cfg(not(target_arch = "wasm32"))]
    in_use: (u64, HashSet<u64>),
    progress: HashMap<String, String>,
    completion: Option<Completion>,
    hover: Option<(u64, u64, usize)>,
    definition: Option<(u64, u64)>,
}

fn describe(state: &ServerState, progress: &HashMap<String, String>) -> Option<String> {
    Some(match state {
        ServerState::NoServer => return None,
        ServerState::Running { server } => match progress.get(server) {
            Some(p) => format!("{server}: {p}"),
            None => server.clone(),
        },
        ServerState::Starting { server } => format!("{server}: starting…"),
        ServerState::Installing { server } => format!("{server}: installing…"),
        ServerState::Resting { server } => format!("{server}: resting"),
        ServerState::Missing {
            server,
            installable: true,
            ..
        } => crate::shortcuts::shown(&format!(
            "{server} is not installed: Ctrl+Shift+P, \"Install for This Language\""
        )),
        ServerState::Missing { hint, .. } => format!("No language server: {hint}"),
        ServerState::Failed { server, error } => crate::said!(
            "{server} failed: {error}{}",
            crate::fence::hint(nex_fence::Kind::Server, server)
        ),
        ServerState::Untrusted { server } => format!("{server}: the folder is not trusted"),
    })
}

/// `%APPDATA%\NotepadEX`, `~/Library/Application Support/NotepadEX` or
/// `$XDG_CONFIG_HOME/notepadex` (where nex-sync keeps its settings too).
#[cfg(not(target_arch = "wasm32"))]
pub fn config_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    // -settingsDir (and tests)
    if let Some(dir) = var("NOTEPADEX_CONFIG_DIR") {
        return Some(dir);
    }
    if cfg!(windows) {
        Some(var("APPDATA")?.join("NotepadEX"))
    } else if cfg!(target_os = "macos") {
        Some(var("HOME")?.join("Library/Application Support/NotepadEX"))
    } else {
        let base = var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?;
        Some(base.join("notepadex"))
    }
}

/// Server name, the languages (`nex_core::lang` names) it serves, and
/// for an extension with Wasm code, the extension and its name of the
/// first language.
type ExtensionServers = Vec<(
    String,
    Vec<String>,
    Option<(crate::ext_host::ExtensionInfo, String)>,
)>;

fn extension_servers(app: &App) -> ExtensionServers {
    app.extensions
        .store
        .language_servers()
        .into_iter()
        .map(|(ext, server, languages)| {
            (
                server.to_string(),
                languages
                    .iter()
                    .map(|l| language_name_for_extension(l))
                    .collect(),
                ext.manifest.has_wasm.then(|| {
                    (
                        crate::ext_host::info(ext),
                        languages.first().cloned().unwrap_or_default(),
                    )
                }),
            )
        })
        .collect()
}

/// Adds the servers zedex extensions declare. As in zedex, the extension's
/// Wasm code gives the command line (it may download the server first);
/// an extension without code runs a program of the server's name. A
/// `command` in `lsp.json` wins over both.
fn merge_extension_servers(config: &mut Config, servers: &ExtensionServers) {
    let mut launcher = HashMap::new();
    for (server, languages, wasm) in servers {
        let entry = config.servers.entry(server.clone()).or_default();
        if let Some(w) = wasm {
            entry.extension = true;
            launcher.insert(server.clone(), w.clone());
        } else if entry.command.is_none() && nex_lsp::servers::by_id(server).is_none() {
            entry.command = Some(server.clone());
        }
        for l in languages {
            if !entry.languages.contains(l) {
                entry.languages.push(l.clone());
            }
        }
    }
    if !launcher.is_empty() {
        config.launcher = Some(nex_lsp::config::Launcher(std::sync::Arc::new(
            crate::ext_host::Launcher { servers: launcher },
        )));
    }
}

/// The Python environments and the toolchains the projects use.
#[derive(Clone, Default)]
struct Chosen {
    python: Vec<(PathBuf, nex_lsp::python::PythonEnv)>,
    toolchains: Vec<(PathBuf, nex_lsp::toolchain::Toolchain)>,
}

impl Chosen {
    #[cfg(not(target_arch = "wasm32"))]
    fn of(app: &App) -> Chosen {
        Chosen {
            python: app.python_env.applied.clone(),
            toolchains: app.toolchains.applied.clone(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn of(_app: &App) -> Chosen {
        Chosen::default()
    }

    fn put_in(self, config: &mut Config) {
        config.python = self.python;
        config.toolchains = self.toolchains;
    }
}

/// `lsp.json`: a file of the settings folder; in the web app a document
/// kept in the browser's storage.
fn config_path() -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        config_dir().map(|d| d.join("lsp.json"))
    }
    #[cfg(target_arch = "wasm32")]
    {
        Some(crate::notes::notes_root().join("lsp.json"))
    }
}

fn load_config(path: Option<&PathBuf>) -> (Config, Option<String>) {
    let (mut config, error) = read_config(path);
    config.trust = Some(nex_lsp::config::Trust(std::sync::Arc::new(
        crate::trust::is_trusted,
    )));
    // the built-in engine offers the words of Notepad++'s langs.model too
    config.keywords = Some(nex_lsp::config::KeywordSource(std::sync::Arc::new(
        |lang| {
            let lists = crate::styler::language_model(lang).map(|(_, l)| l);
            let words = |(_, w): (String, String)| {
                let w: Vec<String> = w.split_whitespace().map(str::to_string).collect();
                w
            };
            lists.into_iter().flatten().flat_map(words).collect()
        },
    )));
    (config, error)
}

#[cfg(target_arch = "wasm32")]
fn read_config(path: Option<&PathBuf>) -> (Config, Option<String>) {
    let text = path.and_then(|p| crate::notes::read_text(p));
    match text.map(|t| Config::parse(&t)) {
        Some(Ok(c)) => (c, None),
        Some(Err(e)) => (Config::default(), Some(crate::said!("lsp.json: {e}"))),
        None => (Config::default(), None),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_config(path: Option<&PathBuf>) -> (Config, Option<String>) {
    let (mut config, error) = match path.map(|p| Config::load(p)) {
        Some(Ok(c)) => (c, None),
        Some(Err(e)) => (Config::default(), Some(crate::said!("lsp.json: {e}"))),
        None => (Config::default(), None),
    };
    config.install_dir = config_dir().map(|d| d.join("lsp-servers"));
    // longer than it takes to tell the servers that they are used
    #[cfg(not(test))]
    if let Some(minutes) = config.rest_minutes.as_mut().filter(|m| **m > 0.0) {
        *minutes = minutes.max(1.0);
    }
    (config, error)
}

/// The settings that say what may be installed.
pub(crate) fn install_config(app: &mut App, ctx: &egui::Context) -> Config {
    load_config(native(app, ctx).config_path.as_ref()).0
}

pub(crate) fn to_lsp(doc: &Document, pos: usize) -> Position {
    let (line, character) = doc.pos_to_utf16(pos.min(doc.len_chars()));
    Position {
        line: line as u32,
        character: character as u32,
    }
}

pub(crate) fn from_lsp(doc: &Document, p: Position) -> usize {
    doc.utf16_to_pos(p.line as usize, p.character as usize)
}

pub(crate) fn native<'a>(app: &'a mut App, ctx: &egui::Context) -> &'a mut Native {
    let servers = extension_servers(app);
    let chosen = Chosen::of(app);
    app.lsp.native.get_or_insert_with(|| {
        let config_path = config_path();
        let (mut config, _) = load_config(config_path.as_ref());
        merge_extension_servers(&mut config, &servers);
        chosen.clone().put_in(&mut config);
        let ctx = ctx.clone();
        let mut features = crate::lsp_features::State::default();
        features.options = crate::lsp_features::Options::from_config(&config);
        Native {
            features,
            lenses: HashMap::new(),
            manager: LspManager::new(config, move || ctx.request_repaint()),
            config_path,
            install_asked: false,
            extension_servers: servers,
            folders: Vec::new(),
            synced: HashMap::new(),
            states: HashMap::new(),
            resting: HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            in_use: Default::default(),
            progress: HashMap::new(),
            completion: None,
            hover: None,
            definition: None,
        }
    })
}

/// The Edit menu's command that does the same as one of this menu: it asks
/// the language server too, and knows other formatters.
fn edit_command(id: i32) -> Option<i32> {
    Some(match id {
        CMD_LSP_FORMAT => crate::formatters::CMD_FORMAT,
        CMD_LSP_FORMAT_SELECTION => crate::formatters::CMD_FORMAT_SELECTION,
        CMD_LSP_TOGGLE_FORMAT_ON_SAVE => crate::formatters::CMD_FORMAT_ON_SAVE,
        _ => return None,
    })
}

fn native_command(app: &mut App, ctx: &egui::Context, id: i32, name: Option<&str>) -> bool {
    if let Some(id) = edit_command(id) {
        crate::formatters::run(app, ctx, id);
        return true;
    }
    let tab = app.tab().id;
    if matches!(id, CMD_LSP_INSTALL | CMD_LSP_RESTART | CMD_LSP_DEFINITION) {
        let n = native(app, ctx);
        let why = match n.states.get(&tab) {
            None | Some(ServerState::NoServer) => {
                Some("There is no language server for this language".to_string())
            }
            Some(ServerState::Running { .. }) if id == CMD_LSP_INSTALL => {
                Some("The language server of this language is installed already".to_string())
            }
            Some(state) if id == CMD_LSP_DEFINITION => match state {
                ServerState::Running { .. } => None,
                // this very command wakes it
                ServerState::Resting { server } => Some(format!("{server}: starting…")),
                state => describe(state, &n.progress),
            },
            Some(_) => None,
        };
        if let Some(why) = why {
            app.notify(ctx, why);
            return true;
        }
    }
    match id {
        CMD_LSP_FIND_EXTENSION => crate::zed_servers::find_for_document(app),
        CMD_LSP_INSTALL => {
            native(app, ctx).install_asked = true;
            native(app, ctx).manager.send(Command::Install { doc: tab });
        }
        CMD_LSP_RESTART => {
            native(app, ctx).manager.send(Command::Restart { doc: tab });
        }
        CMD_LSP_DEFINITION => {
            let caret = app.doc().sel.caret;
            app.tab().view.lsp.definition_at = Some(caret);
        }
        CMD_LSP_CONFIG => {
            let Some(path) = native(app, ctx).config_path.clone() else {
                return true;
            };
            crate::notes::open_or_make(app, &path, CONFIG_TEMPLATE);
        }
        _ if crate::lsp_features::command(app, ctx, id) => {}
        _ if name == Some("IDM_EDIT_AUTOCOMPLETE") => {
            let running = matches!(
                native(app, ctx).states.get(&tab),
                Some(ServerState::Running { .. })
            );
            if !running {
                return false;
            }
            let caret = app.doc().sel.caret;
            request_completion(app, ctx, caret, None);
        }
        _ => return false,
    }
    true
}

const CONFIG_TEMPLATE: &str = r#"{
  "// enabled": "false turns all language servers off",
  "servers": {
    "// example-disable": { "enabled": false },
    "// example-custom": { "command": "/path/to/server", "args": ["--stdio"], "languages": ["tcl"] }
  },
  "// rest_after": "minutes without use after which a server is stopped until you return (30; 0: never)",
  "languages": {
    "// python": ["pylsp"]
  }
}
"#;

fn request_completion(app: &mut App, ctx: &egui::Context, caret: usize, trigger: Option<char>) {
    app.tab().view.lsp.completion_closed = false;
    let tab = app.tab().id;
    let doc = &app.tab().doc;
    let pos = to_lsp(doc, caret);
    let start = word_start(doc, caret);
    let n = native(app, ctx);
    let request = n.manager.request_id();
    n.manager.send(Command::Completion {
        doc: tab,
        request,
        pos,
        trigger,
    });
    // the list for a word stays up while a longer one is on its way
    let old = n
        .completion
        .take()
        .filter(|c| c.tab == tab && c.word_start == start);
    let (items, styled, resolved) = match old {
        Some(c) => (c.items, c.styled, c.resolved),
        None => Default::default(),
    };
    n.completion = Some(Completion {
        tab,
        request,
        word_start: start,
        items,
        shown: Vec::new(),
        shown_for: None,
        labels: None,
        styled,
        arrived: false,
        incomplete: false,
        resolved,
    });
}

fn native_frame(app: &mut App, ctx: &egui::Context) {
    // documents only start servers once there is one worth starting
    let wanted = app
        .tabs
        .iter()
        .enumerate()
        .any(|(i, t)| t.doc.path.is_some() && language_of(app, i).name != "normal");
    if !wanted && app.lsp.native.is_none() {
        return;
    }
    // extensions enabled or disabled since: servers start over
    let servers = extension_servers(app);
    let chosen = Chosen::of(app);
    let n = native(app, ctx);
    if n.extension_servers != servers {
        let (mut config, _) = load_config(n.config_path.as_ref());
        merge_extension_servers(&mut config, &servers);
        chosen.put_in(&mut config);
        n.manager.send(Command::SetConfig(config));
        n.extension_servers = servers;
    }
    sync_documents(app, ctx);
    #[cfg(not(target_arch = "wasm32"))]
    tell_in_use(app);
    crate::lsp_features::take_late(app, ctx);
    let events = native(app, ctx).manager.poll();
    for e in events {
        apply_event(app, ctx, e);
    }
    editor_requests(app, ctx);
    completion_labels(app);
    refresh_completion(app, ctx);
    crate::lsp_features::frame(app, ctx);
}

/// Milliseconds of work after which the servers are told of it again.
#[cfg(not(target_arch = "wasm32"))]
const TELL_EVERY: u64 = if cfg!(test) { 1 } else { 15_000 };

/// Tells the servers which documents are on screen while somebody works:
/// those of other documents rest after a while, and all do when nobody is
/// there.
#[cfg(not(target_arch = "wasm32"))]
fn tell_in_use(app: &mut App) {
    if app.away.locked() {
        return;
    }
    let used = crate::away::used_ms();
    let shown = crate::sleep::shown(app);
    let Some(n) = app.lsp.native.as_mut() else {
        return;
    };
    // (the clock may be set back)
    let again = used.abs_diff(n.in_use.0) >= TELL_EVERY;
    if again || shown != n.in_use.1 {
        let docs = shown.iter().copied().collect();
        n.manager.send(Command::InUse(docs));
        n.in_use = (used, shown);
    }
}

/// About how many bytes the text of tab `id` takes that the servers are
/// spoken to with, unless it is packed.
#[cfg(not(target_arch = "wasm32"))]
pub fn weight(app: &App, id: u64) -> usize {
    let synced = app.lsp.native.as_ref().and_then(|n| n.synced.get(&id));
    synced.filter(|s| !s.resting).map_or(0, |s| s.len)
}

/// Has that text packed: nobody looks at the tab (crate::sleep).
#[cfg(not(target_arch = "wasm32"))]
pub fn rest(app: &mut App, id: u64) {
    let Some(n) = app.lsp.native.as_mut() else {
        return;
    };
    if let Some(s) = n.synced.get_mut(&id).filter(|s| !s.resting) {
        s.resting = true;
        n.manager.send(Command::Rest { doc: id });
    }
}

type TabInfo = (u64, Option<PathBuf>, &'static Language, u64, usize, bool);

fn sync_documents(app: &mut App, ctx: &egui::Context) {
    let tabs: Vec<TabInfo> = (0..app.tabs.len())
        .map(|i| {
            let t = &app.tabs[i];
            (
                t.id,
                // not a huge file: its text is not in memory, and not a
                // diagram, unless it is shown as text
                t.doc.path.clone().filter(|_| {
                    !t.doc.is_outside()
                        && !crate::umlet::shows(app, i)
                        && !crate::diagram::shows(app, i)
                }),
                language_of(app, i),
                t.doc.revision(),
                t.doc.len_chars(),
                t.doc.is_dirty(),
            )
        })
        .collect();
    let mut reload_config = false;
    let chosen = Chosen::of(app);
    native(app, ctx);
    let n = app.lsp.native.as_mut().expect("started");
    // files in an opened folder are checked with their project, others
    // by themselves
    if n.folders != app.panels.folders {
        n.folders = app.panels.folders.clone();
        n.manager.send(Command::SetFolders(n.folders.clone()));
    }
    let changed = app.panels.watch.take_files();
    if !changed.is_empty() {
        n.manager.send(Command::FilesChanged(changed));
    }
    // closed tabs
    let open: Vec<u64> = tabs.iter().map(|t| t.0).collect();
    let gone: Vec<u64> = n
        .synced
        .keys()
        .filter(|id| !open.contains(id))
        .copied()
        .collect();
    for id in gone {
        n.synced.remove(&id);
        n.states.remove(&id);
        n.resting.remove(&id);
        n.manager.send(Command::Close { doc: id });
    }
    for (id, path, language, revision, len, dirty) in tabs {
        let Some(path) = path.filter(|_| language.name != "normal") else {
            if n.synced.remove(&id).is_some() {
                n.states.remove(&id);
                n.resting.remove(&id);
                n.manager.send(Command::Close { doc: id });
            }
            continue;
        };
        let doc = &app.tabs.iter().find(|t| t.id == id).unwrap().doc;
        if doc.len_bytes() > MAX_BYTES {
            continue;
        }
        match n.synced.get_mut(&id) {
            Some(s) if s.path == path && std::ptr::eq(s.language, language) => {
                if s.revision != revision || s.len != len {
                    s.revision = revision;
                    s.len = len;
                    s.resting = false;
                    n.manager.send(Command::Change {
                        doc: id,
                        text: later(doc),
                    });
                }
                if s.dirty && !dirty {
                    n.manager.send(Command::Saved { doc: id });
                    if n.config_path.as_ref() == Some(&path) {
                        reload_config = true;
                    }
                }
                s.dirty = dirty;
            }
            _ => {
                n.synced.insert(
                    id,
                    Synced {
                        path: path.clone(),
                        language,
                        revision,
                        len,
                        dirty,
                        resting: false,
                    },
                );
                n.manager.send(Command::Open {
                    doc: id,
                    path,
                    language,
                    text: later(doc),
                });
            }
        }
    }
    if reload_config {
        let (mut config, error) = load_config(n.config_path.as_ref());
        merge_extension_servers(&mut config, &n.extension_servers);
        chosen.put_in(&mut config);
        n.features.options = crate::lsp_features::Options::from_config(&config);
        n.manager.send(Command::SetConfig(config));
        if let Some(e) = error {
            app.notify(ctx, e);
        }
    }
}

/// Starts the servers again with the Python environments and toolchains
/// now chosen (`crate::python_env`, `crate::toolchains`), and by the new
/// permissions of extensions; nothing when none runs yet.
pub(crate) fn reload_config(app: &mut App, ctx: &egui::Context) {
    let chosen = Chosen::of(app);
    let Some(n) = app.lsp.native.as_mut() else {
        return;
    };
    let (mut config, error) = load_config(n.config_path.as_ref());
    merge_extension_servers(&mut config, &n.extension_servers);
    chosen.put_in(&mut config);
    n.features.options = crate::lsp_features::Options::from_config(&config);
    n.manager.send(Command::SetConfig(config));
    if let Some(e) = error {
        app.notify(ctx, e);
    }
}

fn apply_event(app: &mut App, ctx: &egui::Context, e: Event) {
    let find = |app: &App, id: u64| app.tabs.iter().position(|t| t.id == id);
    match e {
        Event::Diagnostics { doc, items } => {
            let Some(i) = find(app, doc) else { return };
            let mut items = items;
            if let Some(n) = crate::repl::fields::known(app, i) {
                items.retain(|d| {
                    let (a, b) = (d.range.start.line, d.range.end.line);
                    !n.expected(d.code.as_deref(), a as usize, b as usize)
                });
            }
            let places = app.tabs[i].doc.places();
            let at = move |p: Position| places.utf16_to_pos(p.line as usize, p.character as usize);
            let count = items.len();
            let squiggles = move || -> Vec<Squiggle> {
                items
                    .into_iter()
                    .map(|d| Squiggle {
                        start: at(d.range.start),
                        end: at(d.range.end),
                        severity: d.severity as u8,
                        message: crate::lsp_features::diagnostic_tip(&d),
                        unnecessary: d.unnecessary,
                        deprecated: d.deprecated,
                    })
                    .collect()
            };
            // of a text that changed meanwhile the server says it again
            crate::lsp_features::behind(
                app,
                ctx,
                (doc, "diagnostics"),
                count,
                squiggles,
                |v, s| {
                    v.squiggles = s;
                    v.squiggles_made += 1;
                },
            );
        }
        Event::Status { doc, state } => {
            let n = native(app, ctx);
            let rested = match state {
                ServerState::Resting { .. } => true,
                ServerState::Starting { .. } => n.resting.contains(&doc),
                _ => false,
            };
            if rested {
                n.resting.insert(doc);
                // all of it is asked for again
                n.features.server_changed(doc);
            } else {
                n.resting.remove(&doc);
            }
            if rested {
                // the colours, hints and folds stay until there are new ones
                if let Some(i) = find(app, doc) {
                    let l = &mut app.tabs[i].view.lsp;
                    if l.completion.as_ref().is_some_and(|c| !c.local) {
                        l.completion = None;
                    }
                }
            } else if !matches!(state, ServerState::Running { .. }) {
                if let Some(i) = find(app, doc) {
                    let l = &mut app.tabs[i].view.lsp;
                    // (not NotepadEX's own list: crate::autocomplete)
                    if l.completion.as_ref().is_some_and(|c| !c.local) {
                        l.completion = None;
                    }
                    l.virtual_text.clear();
                    l.highlights.clear();
                    l.semantic = None;
                    l.folding = None;
                    l.linked = None;
                    l.colors.clear();
                }
                crate::lsp_features::drop_late(app, ctx, doc);
            }
            if let ServerState::Installing { server } = &state {
                crate::lsp_features::drop_offer(app, ctx, server);
            }
            native(app, ctx).states.insert(doc, state);
        }
        Event::Progress { server, message } => {
            let n = native(app, ctx);
            match message {
                Some(m) if !m.is_empty() => {
                    n.progress.insert(server, m);
                }
                _ => {
                    n.progress.remove(&server);
                }
            }
        }
        Event::Question {
            question,
            server,
            text,
            choices,
        } => crate::lsp_features::question(app, ctx, question, server, text, choices),
        Event::Untrusted { folder, server } => {
            crate::trust::held(&folder, &format!("the language server {server}"))
        }
        Event::AskInstall { server, offer } => {
            use crate::lsp_features::Offered;
            crate::lsp_features::ask_install(app, ctx, Offered::Server(server), &offer, false);
        }
        Event::Message { server, text } => app.notify(ctx, format!("{server}: {text}")),
        Event::Installed { server, result } => match result {
            Ok(()) => {
                native(app, ctx).install_asked = false;
                crate::lsp_features::drop_offer(app, ctx, &server);
                app.notify(ctx, crate::said!("{server} installed"));
            }
            Err(e) if std::mem::take(&mut native(app, ctx).install_asked) => app.dialogs.message(
                "Language server",
                format!("{server} could not be installed.\n{e}"),
            ),
            // the first file of a language fetches its server by itself: a
            // dialog for that would take the click or the key that the user
            // is about to give to something else
            Err(e) => {
                let e = e.lines().last().unwrap_or_default();
                app.notify(ctx, format!("{server} could not be installed: {e}"));
            }
        },
        Event::Completion {
            doc,
            request,
            mut items,
            incomplete,
        } => {
            let wanted = |n: &Native| {
                n.completion
                    .as_ref()
                    .is_some_and(|c| c.tab == doc && c.request == request)
            };
            if !wanted(native(app, ctx)) {
                return;
            }
            // it knows fewer functions than the language's list
            if builtin_running(app, doc) && app.tab().id == doc {
                let start = native(app, ctx).completion.as_ref().map(|c| c.word_start);
                crate::autocomplete::add_functions(app, start.unwrap_or(0), &mut items);
            }
            // nor the tables of the connected database
            if app.tab().id == doc {
                let start = native(app, ctx).completion.as_ref().map(|c| c.word_start);
                crate::database::add_names(app, start.unwrap_or(0), &mut items);
                crate::snippets::add_to(app, start.unwrap_or(usize::MAX), &mut items);
            }
            let labels = find(app, doc)
                .and_then(|i| crate::ext_labels::for_completions(app, i, &items, ctx));
            if let Some(c) = native(app, ctx).completion.as_mut() {
                c.labels = labels;
                c.styled = Vec::new();
                c.items = items;
                c.shown_for = None;
                c.arrived = true;
                c.incomplete = incomplete;
                c.resolved.clear();
            }
        }
        Event::Hover { doc, request, text } => {
            let Some((tab, r, pos)) = native(app, ctx).hover else {
                return;
            };
            if tab != doc || r != request {
                return;
            }
            let Some(i) = find(app, doc) else { return };
            let t = &mut app.tabs[i];
            t.view.lsp.hover = text.map(|text| {
                let (a, b) = t.doc.word_at(pos);
                (a, b.max(a + 1), text)
            });
        }
        Event::Definition {
            doc,
            request,
            locations,
        } => {
            if native(app, ctx).definition != Some((doc, request)) {
                return;
            }
            let Some(loc) = locations.into_iter().next() else {
                app.notify(ctx, "No definition found");
                return;
            };
            let at = nex_lsp::Range {
                start: loc.range.start,
                end: loc.range.start,
            };
            crate::lsp_features::go_to(app, &loc.path, at);
        }
        Event::Answer {
            request, answer, ..
        } => {
            crate::lsp_features::answer(app, ctx, request, answer);
        }
        Event::ApplyEdit { label, edit } => crate::lsp_features::server_edit(app, ctx, label, edit),
        // it may have been in the middle of reporting progress
        Event::Stopped { server, .. } => {
            native(app, ctx).progress.remove(&server);
        }
        Event::Triggers { doc, triggers } => {
            native(app, ctx).features.triggers.insert(doc, triggers);
        }
        Event::FileDiagnostics {
            server,
            path,
            items,
        } => crate::lsp_features::file_diagnostics(app, ctx, server, path, items),
        Event::Refresh => crate::lsp_features::refresh(app, ctx),
        Event::ShowDocument { path, selection } => {
            crate::lsp_features::show_document(app, path, selection)
        }
    }
}

fn editor_requests(app: &mut App, ctx: &egui::Context) {
    let index = app.active.min(app.tabs.len() - 1);
    let tab_id = app.tabs[index].id;
    let running = matches!(
        native(app, ctx).states.get(&tab_id),
        Some(ServerState::Running { .. })
    );
    let view = &mut app.tabs[index].view.lsp;
    let (hover_at, typed, accept, definition_at) = (
        view.hover_at.take(),
        view.typed.take(),
        view.accept.take(),
        view.definition_at.take(),
    );
    // other tabs keep no stale requests
    for t in &mut app.tabs {
        let l = &mut t.view.lsp;
        l.hover_at = None;
        l.typed = None;
        l.accept = None;
        l.definition_at = None;
    }
    if !running {
        return;
    }
    if let Some(i) = accept {
        accept_completion(app, ctx, i);
    }
    if let Some(c) = typed {
        crate::lsp_features::typed(app, ctx, index, c);
        let caret = app.tabs[index].doc.sel.caret;
        // a complete list is only filtered while the word grows
        let open = native(app, ctx)
            .completion
            .as_ref()
            .is_some_and(|c| c.tab == tab_id && !c.incomplete);
        let trigger = native(app, ctx)
            .features
            .triggers
            .get(&tab_id)
            .is_some_and(|t| t.completion.contains(&c) && !c.is_whitespace())
            .then_some(c);
        let doc = &app.tabs[index].doc;
        let before = |n: usize| {
            if caret >= n {
                doc.slice(caret - n, caret)
            } else {
                String::new()
            }
        };
        let access = c == '.' || before(2) == "::" || before(2) == "->";
        let word = is_word_char(c) && !c.is_ascii_digit();
        if trigger.is_some() || access || (!open && word) {
            request_completion(app, ctx, caret, trigger);
        } else if !is_word_char(c) {
            native(app, ctx).completion = None;
            app.tabs[index].view.lsp.completion = None;
        }
    }
    if let Some(pos) = hover_at {
        let p = to_lsp(&app.tabs[index].doc, pos);
        let n = native(app, ctx);
        let request = n.manager.request_id();
        n.hover = Some((tab_id, request, pos));
        n.manager.send(Command::Hover {
            doc: tab_id,
            request,
            pos: p,
        });
    }
    if let Some(pos) = definition_at {
        let p = to_lsp(&app.tabs[index].doc, pos);
        let n = native(app, ctx);
        let request = n.manager.request_id();
        n.definition = Some((tab_id, request));
        n.manager.send(Command::Definition {
            doc: tab_id,
            request,
            pos: p,
        });
    }
}

/// Colours the labels extensions made for the completions, once they are
/// made.
fn completion_labels(app: &mut App) {
    let Some(c) = app.lsp.native.as_mut().and_then(|n| n.completion.as_mut()) else {
        return;
    };
    let Some(labels) = c.labels.as_ref().and_then(crate::ext_labels::take) else {
        return;
    };
    c.labels = None;
    let tab = c.tab;
    let Some(index) = app.tabs.iter().position(|t| t.id == tab) else {
        return;
    };
    let styled = crate::ext_labels::style(app, index, &labels);
    if let Some(c) = app.lsp.native.as_mut().and_then(|n| n.completion.as_mut()) {
        if c.tab == tab && c.items.len() == styled.len() {
            c.styled = styled;
        }
    }
}

/// Keeps the shown completion list in step with the caret and what was
/// typed since the request.
fn refresh_completion(app: &mut App, ctx: &egui::Context) {
    let index = app.active.min(app.tabs.len() - 1);
    let Some(n) = app.lsp.native.as_mut() else {
        return;
    };
    let tab = &mut app.tabs[index];
    if std::mem::take(&mut tab.view.lsp.completion_closed) {
        n.completion = None;
    }
    // NotepadEX's own list (crate::autocomplete) is not a server's to close
    let clear = |view: &mut crate::lsp_ui::LspView| {
        if view.completion.as_ref().is_some_and(|c| !c.local) {
            view.completion = None;
        }
    };
    let Some(c) = n.completion.as_mut() else {
        clear(&mut tab.view.lsp);
        return;
    };
    let caret = tab.doc.sel.caret;
    if c.tab != tab.id
        || caret < c.word_start
        || tab.doc.line_of(caret) != tab.doc.line_of(c.word_start)
        || !tab.doc.sel.is_empty()
    {
        n.completion = None;
        clear(&mut tab.view.lsp);
        return;
    }
    let prefix = tab.doc.slice(c.word_start, caret);
    if prefix.chars().any(|ch| !is_word_char(ch)) {
        n.completion = None;
        tab.view.lsp.completion = None;
        return;
    }
    // thousands of entries: only looked through when something changed
    if c.shown_for.as_ref() != Some(&prefix) {
        c.shown = filter_completions(
            &prefix,
            c.items
                .iter()
                .enumerate()
                .map(|(i, it)| (i, it.filter_text.as_str(), it.sort_text.as_str())),
        );
        c.shown.truncate(500);
        c.shown_for = Some(prefix);
    }
    if c.shown.is_empty() {
        // nothing fits: it does not come back when letters are deleted
        if c.arrived {
            n.completion = None;
        }
        tab.view.lsp.completion = None;
        return;
    }
    let selected = tab
        .view
        .lsp
        .completion
        .as_ref()
        .map_or(0, |l| l.selected)
        .min(c.shown.len() - 1);
    let index_of_selected = c.shown[selected];
    let item = &c.items[index_of_selected];
    let parts = [item.detail.as_deref(), item.documentation.as_deref()];
    let doc = parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    // the server says the rest about the entry looked at
    let resolve = (item.resolvable && !c.resolved.contains_key(&index_of_selected)).then(|| {
        c.resolved.insert(index_of_selected, false);
        (c.tab, c.request, item.clone())
    });
    tab.view.lsp.completion = Some(CompletionList {
        entries: c
            .shown
            .iter()
            .map(|&i| {
                let it = &c.items[i];
                let styled = c.styled.get(i).cloned().flatten();
                CompletionEntry {
                    label: it.label.clone(),
                    // the label shows what the detail said
                    detail: if styled.is_some() {
                        None
                    } else {
                        it.detail.clone()
                    },
                    kind: it.kind,
                    styled,
                    deprecated: it.deprecated,
                }
            })
            .collect(),
        selected,
        word_start: c.word_start,
        local: false,
        doc: (!doc.trim().is_empty()).then_some(doc),
    });
    if let Some((tab, request, item)) = resolve {
        crate::lsp_features::resolve_completion(app, ctx, tab, (request, index_of_selected), item);
    }
}

/// The rest of completion `index` of list `request` came.
pub(crate) fn completion_resolved(
    app: &mut App,
    (request, index): (u64, usize),
    full: CompletionItem,
) {
    let c = app.lsp.native.as_mut().and_then(|n| n.completion.as_mut());
    let Some(c) = c.filter(|c| c.request == request) else {
        return;
    };
    if let Some(item) = c.items.get_mut(index) {
        item.detail = full.detail.or(item.detail.take());
        item.documentation = full.documentation.or(item.documentation.take());
        if !full.additional_edits.is_empty() {
            item.additional_edits = full.additional_edits;
        }
        c.resolved.insert(index, true);
    }
}

fn accept_completion(app: &mut App, ctx: &egui::Context, shown_index: usize) {
    let Some(c) = native(app, ctx).completion.take() else {
        return;
    };
    let Some(&index) = c.shown.get(shown_index) else {
        return;
    };
    let Some(item) = c.items.get(index).cloned() else {
        return;
    };
    let tab = app.tab();
    let tab_id = tab.id;
    let caret = tab.doc.sel.caret;
    let (start, end) = match item.range {
        Some(r) => {
            let a = from_lsp(&tab.doc, r.start).min(caret);
            (a, from_lsp(&tab.doc, r.end).max(caret))
        }
        None => (c.word_start.min(caret), caret),
    };
    // its import comes later when it is not known yet
    let late = item.resolvable
        && item.additional_edits.is_empty()
        && c.resolved.get(&index) != Some(&true);
    let line = to_lsp(&tab.doc, start).line;
    let (indent, _) = crate::lang_prefs::active_indent_and_tab(app);
    let tab = app.tab();
    tab.doc.begin_undo_group();
    if let (Some(body), false) = (&item.snippet, tab.doc.has_multiple()) {
        let t = nex_core::snippet::Template::parse(body);
        crate::snippets::insert(&mut tab.doc, &mut tab.view, (start, end), &t, indent);
    } else if tab.doc.has_multiple() {
        crate::snippets::replace_word(&mut tab.doc, start, end, &item.insert_text);
    } else {
        let linked = crate::lsp_ui::linked_begin(&mut tab.doc, &tab.view.lsp);
        tab.doc.replace_range(start, end, &item.insert_text);
        crate::lsp_ui::linked_end(&mut tab.doc, &mut tab.view.lsp, linked);
    }
    if !item.additional_edits.is_empty() {
        // an import is above the word: what was typed did not move it
        let edits: Vec<_> = item
            .additional_edits
            .iter()
            .filter(|e| from_lsp(&tab.doc, e.range.end) <= start)
            .cloned()
            .collect();
        crate::lsp_features::apply_beside(&mut tab.doc, &edits);
    }
    tab.doc.end_undo_group();
    tab.view.lsp.completion = None;
    tab.view.reveal_caret = true;
    tab.view.focus = true;
    crate::lsp_features::completion_accepted(app, ctx, tab_id, line, item, late);
}

/// The palette's `@` / `#` row `i` was chosen.
pub fn go_to_palette_symbol(app: &mut App, ctx: &egui::Context, i: usize) {
    crate::lsp_features::go_to_palette_symbol(app, ctx, i);
}

/// Semantic tokens over the syntax colours of lines `first..last`: the
/// runs under a token are cut and the token gets its highlight's colour.
pub fn overlay_semantic(
    runs: &mut Vec<Vec<crate::syntax::Run>>,
    first: usize,
    last: usize,
    spans: &[crate::lsp_ui::SemanticSpan],
    mut paint: impl FnMut(&str) -> Option<crate::syntax::Paint>,
) {
    use crate::syntax::Run;
    let mut cache: HashMap<&str, Option<crate::syntax::Paint>> = HashMap::new();
    let from = spans.partition_point(|s| s.line < first);
    for s in spans[from..].iter().take_while(|s| s.line < last) {
        let Some(p) = *cache.entry(s.capture).or_insert_with(|| paint(s.capture)) else {
            continue;
        };
        let i = s.line - first;
        if runs.len() <= i {
            runs.resize_with(i + 1, Vec::new);
        }
        let line = &mut runs[i];
        let mut out: Vec<Run> = Vec::with_capacity(line.len() + 2);
        for r in line.drain(..) {
            if r.end <= s.start || r.start >= s.end {
                out.push(r);
                continue;
            }
            if r.start < s.start {
                out.push(Run { end: s.start, ..r });
            }
            if r.end > s.end {
                out.push(Run { start: s.end, ..r });
            }
        }
        out.push(Run {
            start: s.start,
            end: s.end,
            paint: p,
        });
        out.sort_by_key(|r| r.start);
        *line = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_filter() {
        let items = [
            ("println", "b"),
            ("print", "a"),
            ("sprint", "c"),
            ("other", "d"),
        ];
        let got = filter_completions(
            "pri",
            items.iter().enumerate().map(|(i, (f, s))| (i, *f, *s)),
        );
        // prefix matches by sort text, then the fuzzy one
        assert_eq!(got, [1, 0, 2]);
        assert_eq!(
            filter_completions("", items.iter().enumerate().map(|(i, (f, s))| (i, *f, *s))).len(),
            4
        );
    }

    #[test]
    fn extension_languages() {
        assert_eq!(language_name_for_extension("PHP"), "php");
        assert_eq!(language_name_for_extension("C++"), "cpp");
        assert_eq!(language_name_for_extension("Elixir"), "elixir");
        assert_eq!(language_name_for_extension("Vue.js"), "vue");
        assert_eq!(language_name_for_extension("Roc"), "ext:roc");
        let l = extension_language("Roc");
        assert_eq!(l.long_name, "Roc file");
        assert!(std::ptr::eq(l, extension_language("Roc")));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn extension_servers_join_the_config() {
        let mut c = Config::default();
        let servers = vec![
            (
                "roc_language_server".to_string(),
                vec!["ext:roc".to_string()],
                None,
            ),
            ("phpactor".to_string(), vec!["php".to_string()], None),
            (
                "gleam".to_string(),
                vec!["gleam".to_string()],
                Some((
                    nex_ext_host::ExtensionInfo {
                        id: "gleam".into(),
                        name: "Gleam".into(),
                        version: "1".into(),
                        dir: "/x".into(),
                        exec: vec![],
                    },
                    "Gleam".to_string(),
                )),
            ),
        ];
        merge_extension_servers(&mut c, &servers);
        assert_eq!(c.candidates("ext:roc"), ["roc_language_server"]);
        assert_eq!(
            c.servers["roc_language_server"].command.as_deref(),
            Some("roc_language_server")
        );
        // a built-in server keeps its own command line
        assert!(c.servers["phpactor"].command.is_none());
        assert_eq!(c.candidates("php")[0], "phpactor");
        // a server with Wasm code starts through the extension
        assert!(c.servers["gleam"].extension);
        assert!(c.servers["gleam"].command.is_none());
        assert!(matches!(
            c.resolve_server("gleam").unwrap().launch,
            nex_lsp::config::Launch::Extension { .. }
        ));
    }

    #[test]
    fn semantic_overlay() {
        use crate::syntax::{Paint, Run};
        let p = |n: u8| Paint {
            color: egui::Color32::from_gray(n),
            bold: false,
            italic: false,
            underline: false,
        };
        let mut runs = vec![
            vec![Run {
                start: 0,
                end: 10,
                paint: p(1),
            }],
            vec![],
        ];
        let spans = [
            crate::lsp_ui::SemanticSpan {
                line: 0,
                start: 2,
                end: 4,
                capture: "function",
            },
            crate::lsp_ui::SemanticSpan {
                line: 1,
                start: 0,
                end: 3,
                capture: "type",
            },
            crate::lsp_ui::SemanticSpan {
                line: 2,
                start: 0,
                end: 3,
                capture: "type",
            },
        ];
        overlay_semantic(&mut runs, 0, 2, &spans, |_| Some(p(9)));
        let cuts: Vec<(usize, usize)> = runs[0].iter().map(|r| (r.start, r.end)).collect();
        assert_eq!(cuts, [(0, 2), (2, 4), (4, 10)]);
        assert_eq!(runs[0][1].paint, p(9));
        assert_eq!(runs[1].len(), 1);
        assert_eq!(runs.len(), 2);
    }

    #[test]
    fn words() {
        let d = Document::from_bytes(b"foo.bar_1");
        assert_eq!(word_start(&d, 9), 4);
        assert_eq!(word_start(&d, 3), 0);
        assert_eq!(word_start(&d, 4), 4);
    }
}
