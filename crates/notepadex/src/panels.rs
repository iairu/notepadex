//! The docked panels of the View menu and toolbar: the Explorer (Folder as
//! Workspace, crate::explorer) and Document List on the left, Document Map and Function List on the
//! right, as Notepad++ docks them by default. Panels on the same side
//! share the dock and are switched with tabs at its bottom.

use crate::app::App;
use crate::dock::Place;
use crate::resources::cmd;
use crate::roles::roles;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    FolderAsWorkspace,
    DocumentList,
    DocumentMap,
    FunctionList,
    /// View > Project Panel 1 to 3 (0 to 2).
    Project(u8),
    /// Edit > Character Panel.
    Characters,
    /// Edit > Clipboard History.
    ClipboardHistory,
    /// Beyond Notepad++: View > Git > Git Panel.
    Git,
    /// Beyond Notepad++: View > Git > Pull Requests and Issues.
    GitHub,
    /// Beyond Notepad++: View > Markdown Preview.
    MarkdownPreview,
    /// Beyond Notepad++: View > Backlinks (crate::wiki).
    Backlinks,
    /// Beyond Notepad++: View > Graph View (crate::notes_graph).
    Graph,
    /// Beyond Notepad++: View > Tags (crate::notes_graph).
    Tags,
    /// Beyond Notepad++: View > Properties (crate::note_props).
    Properties,
    /// Beyond Notepad++: View > To-Do (crate::todo).
    Todo,
    /// Beyond Notepad++: View > Data Tree (crate::data_view).
    DataTree,
    /// Beyond Notepad++: View > Database (crate::database).
    Database,
    /// Beyond Notepad++: Search > Search by Meaning (crate::semantic).
    Semantic,
    /// Beyond Notepad++: Run > Tests > Test Explorer.
    Tests,
    /// Beyond Notepad++: Run > Profiler (crate::profiler).
    Profiler,
    /// Beyond Notepad++: Plugins > Lua Scripts > Show Script Console.
    ScriptConsole,
    /// Beyond Notepad++: the calls or types around a symbol
    /// (crate::hierarchy).
    Hierarchy,
    /// Beyond Notepad++: Run > HTTP Client > HTTP Response
    /// (crate::http_panel).
    Http,
    /// Beyond Notepad++: ? > Help Book (crate::help).
    Help,
    /// Beyond Notepad++: File > Collaborate > Shared Project
    /// (crate::collab).
    SharedProject,
    /// Beyond Notepad++: View > Agent Panel, when it is grouped with the
    /// other panels (crate::agent).
    Agent,
    /// Beyond Notepad++: a panel of a NotepadEX plugin, by number
    /// (crate::nexplugins).
    Plugin(u16),
    /// A panel of a Notepad++ plugin, by number (crate::npp::panels).
    #[cfg_attr(not(windows), allow(dead_code))]
    Npp(u16),
}

impl Panel {
    pub fn title(self) -> &'static str {
        match self {
            Panel::FolderAsWorkspace => "Explorer",
            Panel::DocumentList => "Document List",
            Panel::DocumentMap => "Document Map",
            Panel::FunctionList => "Function List",
            Panel::Project(0) => "Project Panel 1",
            Panel::Project(1) => "Project Panel 2",
            Panel::Project(_) => "Project Panel 3",
            Panel::Characters => "ASCII Codes Insertion Panel",
            Panel::ClipboardHistory => "Clipboard History",
            Panel::Git => "Git",
            Panel::GitHub => "Pull Requests",
            Panel::MarkdownPreview => crate::markdown::TITLE,
            Panel::Backlinks => crate::wiki::TITLE,
            Panel::Graph => crate::notes_graph::GRAPH_TITLE,
            Panel::Tags => crate::notes_graph::TAGS_TITLE,
            Panel::Properties => crate::note_props::TITLE,
            Panel::Todo => crate::todo::TITLE,
            Panel::DataTree => crate::data_view::TITLE,
            Panel::Database => crate::database::TITLE,
            Panel::Semantic => crate::semantic::TITLE,
            Panel::Tests => crate::test_explorer::TITLE,
            Panel::Profiler => crate::profiler::TITLE,
            Panel::ScriptConsole => crate::scripts::TITLE,
            Panel::Hierarchy => "Hierarchy",
            Panel::Http => crate::http_client::PANEL_TITLE,
            Panel::Help => crate::help::TITLE,
            Panel::Agent => crate::agent::TITLE,
            Panel::SharedProject => crate::collab::PANEL_TITLE,
            Panel::Plugin(n) => crate::nexplugins::panel_def(n).map_or("Plugin", |d| &d.title),
            Panel::Npp(n) => crate::npp::panels::def(n).map_or("Plugin", |d| &d.name),
        }
    }

    pub fn command(self) -> i32 {
        match self {
            Panel::FolderAsWorkspace => cmd::IDM_VIEW_FILEBROWSER,
            Panel::DocumentList => cmd::IDM_VIEW_DOCLIST,
            Panel::DocumentMap => cmd::IDM_VIEW_DOC_MAP,
            Panel::FunctionList => cmd::IDM_VIEW_FUNC_LIST,
            Panel::Project(n) => cmd::IDM_VIEW_PROJECT_PANEL_1 + n as i32,
            Panel::Characters => cmd::IDM_EDIT_CHAR_PANEL,
            Panel::ClipboardHistory => cmd::IDM_EDIT_CLIPBOARDHISTORY_PANEL,
            Panel::Git => crate::git::CMD_GIT_PANEL,
            Panel::GitHub => crate::git::CMD_GITHUB_PANEL,
            Panel::MarkdownPreview => crate::markdown::CMD_MARKDOWN_PREVIEW,
            Panel::Backlinks => crate::wiki::CMD_BACKLINKS,
            Panel::Graph => crate::notes_graph::CMD_GRAPH,
            Panel::Tags => crate::wiki::CMD_TAGS,
            Panel::Properties => crate::note_props::CMD_PROPERTIES,
            Panel::Todo => crate::todo::CMD_TODO,
            Panel::DataTree => crate::data_view::CMD_DATA_TREE,
            Panel::Database => crate::database::CMD_DATABASE,
            Panel::Semantic => crate::semantic::CMD_SEMANTIC,
            Panel::Tests => crate::test_explorer::CMD_TEST_EXPLORER,
            Panel::Profiler => crate::profiler::CMD_PANEL,
            Panel::ScriptConsole => crate::scripts::CMD_CONSOLE,
            Panel::Hierarchy => crate::lsp::CMD_LSP_HIERARCHY,
            Panel::Http => crate::http_client::CMD_PANEL,
            Panel::Help => crate::help::CMD_PANEL,
            Panel::Agent => crate::agent::CMD_AGENT_PANEL,
            Panel::SharedProject => crate::collab::CMD_PANEL,
            Panel::Plugin(n) => crate::nexplugins::panel_command(n),
            // its plugin opens it, with a command of its own
            Panel::Npp(_) => 0,
        }
    }

    /// Those of NotepadEX itself.
    pub(crate) const OWN: [Panel; 28] = [
        Panel::FolderAsWorkspace,
        Panel::DocumentList,
        Panel::DocumentMap,
        Panel::FunctionList,
        Panel::Project(0),
        Panel::Project(1),
        Panel::Project(2),
        Panel::Characters,
        Panel::ClipboardHistory,
        Panel::Git,
        Panel::GitHub,
        Panel::MarkdownPreview,
        Panel::Backlinks,
        Panel::Graph,
        Panel::Tags,
        Panel::Properties,
        Panel::Todo,
        Panel::DataTree,
        Panel::Database,
        Panel::Semantic,
        Panel::Tests,
        Panel::Profiler,
        Panel::ScriptConsole,
        Panel::Hierarchy,
        Panel::Http,
        Panel::Help,
        Panel::SharedProject,
        Panel::Agent,
    ];

    pub fn from_command(id: i32) -> Option<Panel> {
        Panel::OWN
            .into_iter()
            .find(|p| p.command() == id)
            .or_else(|| crate::nexplugins::panel_of_command(id))
    }

    /// The panel [`Panel::key`] names, but for those of Notepad++ plugins.
    pub fn from_key(key: &str) -> Option<Panel> {
        match key.strip_prefix("plugin.") {
            Some(_) => crate::nexplugins::panel_of_key(key),
            None => Panel::OWN.into_iter().find(|p| p.key() == key),
        }
    }

    /// Where the panel docks until it is moved: Notepad++'s left and
    /// right docks.
    pub fn default_place(self) -> Place {
        use nex_plugin_api::manifest::Place as Asked;
        if let Panel::Npp(n) = self {
            return crate::npp::panels::def(n).map_or(Place::Left, |d| d.place);
        }
        if let Panel::Plugin(n) = self {
            return match crate::nexplugins::panel_def(n).map(|d| d.place) {
                Some(Asked::Left) => Place::Left,
                Some(Asked::Bottom) => Place::Bottom,
                Some(Asked::Right) | None => Place::Right,
            };
        }
        if matches!(
            self,
            Panel::FolderAsWorkspace
                | Panel::DocumentList
                | Panel::Project(_)
                | Panel::Git
                | Panel::Tests
                | Panel::SharedProject
        ) {
            Place::Left
        } else if matches!(
            self,
            Panel::Database | Panel::ScriptConsole | Panel::Profiler
        ) {
            // wide rather than tall
            Place::Bottom
        } else {
            Place::Right
        }
    }

    /// Its name in the docking manager (and config.xml).
    pub fn key(self) -> String {
        match self {
            Panel::Project(n) => format!("project{}", n + 1),
            Panel::Plugin(n) => {
                crate::nexplugins::panel_def(n).map_or_else(String::new, |d| d.key.clone())
            }
            Panel::Npp(n) => crate::npp::panels::def(n).map_or_else(String::new, |d| d.key.clone()),
            p => format!("{p:?}").to_ascii_lowercase(),
        }
    }
}

/// The panel shown in each dock (left, right, top, bottom), in its first
/// and second half.
pub type Shown = [[Option<Panel>; 2]; 4];

#[derive(Debug, Default)]
pub struct Panels {
    /// Open panels in the order they were opened.
    pub open: Vec<Panel>,
    shown: Shown,
    /// Where every pane is docked, or floats.
    pub dock: crate::dock::Docking,
    /// Root folders of Folder as Workspace.
    pub folders: Vec<PathBuf>,
    /// Function List: Notepad++'s parsers and the tree.
    pub function_list: crate::function_list::ListState,
    /// Function List of a language without parser: the filter text.
    filter: String,
    /// Function List of a language without parser: sorted by name
    /// instead of by position.
    sorted: bool,
    by_patterns: std::collections::HashMap<u64, ByPatterns>,
    /// Folder as Workspace: the file operation asking its question.
    pub fs_edit: Option<crate::folder_ops::Edit>,
    /// Folder as Workspace: the watcher of the folders and what it read.
    pub watch: crate::folder_watch::FolderWatch,
    /// The Explorer's sections, tree and selection.
    pub explorer: crate::explorer::Explorer,
}

/// The panels that were open, and the ones shown in the docks.
#[derive(Default)]
pub struct PutAway {
    pub open: Vec<Panel>,
    shown: Shown,
}

impl Panels {
    pub fn is_open(&self, p: Panel) -> bool {
        self.open.contains(&p)
    }

    pub fn place(&self, p: Panel) -> Place {
        self.dock.place(&p.key(), p.default_place())
    }

    /// Whether the panel can be seen: open, and the one shown in its dock
    /// (floating panels always are).
    pub(crate) fn visible(&self, p: Panel) -> bool {
        let place = self.place(p);
        self.is_open(p)
            && (place == Place::Float || self.shown_on(place, self.second(p)) == Some(p))
    }

    /// Whether an open panel is in front because it was picked, and not
    /// because the one before it was closed.
    pub(crate) fn picked(&self, p: Panel) -> bool {
        let place = self.place(p);
        place == Place::Float || self.shown[place.index()][self.second(p) as usize] == Some(p)
    }

    /// Whether the panel is in the second half of its dock.
    fn second(&self, p: Panel) -> bool {
        self.dock.is_second(&p.key())
    }

    /// Shows a panel, or hides it when it is the one shown in its dock.
    pub fn toggle(&mut self, p: Panel) {
        if self.visible(p) {
            self.close(p);
        } else {
            if !self.is_open(p) {
                self.open.push(p);
            }
            let place = self.place(p);
            if place != Place::Float {
                self.shown[place.index()][self.second(p) as usize] = Some(p);
            }
        }
    }

    /// Shows a panel, whether or not it is open.
    pub fn show(&mut self, p: Panel) {
        if !self.visible(p) {
            self.toggle(p);
        }
    }

    pub fn close(&mut self, p: Panel) {
        self.open.retain(|o| *o != p);
        for shown in self.shown.iter_mut().flatten() {
            if *shown == Some(p) {
                *shown = None;
            }
        }
    }

    /// The panels in front, as they were picked.
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// Other panels take the place of the open ones.
    pub fn set_open(&mut self, open: Vec<Panel>, shown: Shown) {
        self.open = open;
        self.shown = shown;
    }

    /// Closes every panel for a while (crate::zen).
    pub fn put_away(&mut self) -> PutAway {
        PutAway {
            open: std::mem::take(&mut self.open),
            shown: std::mem::take(&mut self.shown),
        }
    }

    /// The panels come back, before those opened meanwhile.
    pub fn put_back(&mut self, was: PutAway) {
        let since = std::mem::replace(&mut self.open, was.open);
        for p in since {
            if !self.is_open(p) {
                self.open.push(p);
            }
        }
        for (now, was) in self
            .shown
            .iter_mut()
            .flatten()
            .zip(was.shown.into_iter().flatten())
        {
            *now = now.or(was);
        }
    }

    /// The panel shown in half `second` of `side`: the one picked there,
    /// else the first open panel docked there.
    fn shown_on(&self, side: Place, second: bool) -> Option<Panel> {
        let here = |p: Panel| self.place(p) == side && self.second(p) == second;
        self.shown[side.index()][second as usize]
            .filter(|p| self.is_open(*p) && here(*p))
            .or_else(|| self.open.iter().copied().find(|p| here(*p)))
    }

    /// The open panel that the docking manager knows as `key`.
    pub fn with_key(&self, key: &str) -> Option<Panel> {
        self.open.iter().copied().find(|p| p.key() == key)
    }

    /// The open panels in half `second` of `side`, in the order opened.
    pub fn docked_in(&self, side: Place, second: bool) -> Vec<Panel> {
        self.open
            .iter()
            .copied()
            .filter(|p| self.place(*p) == side && self.second(*p) == second)
            .collect()
    }

    /// Adds a root folder to Folder as Workspace and shows it.
    pub fn add_folder(&mut self, dir: PathBuf) {
        if !self.folders.contains(&dir) {
            self.folders.push(dir);
        }
        // the folders' section shows them
        let folders = crate::explorer::Section::Folders.index();
        self.explorer.hidden[folders] = false;
        self.explorer.collapsed[folders] = false;
        if !self.visible(Panel::FolderAsWorkspace) {
            self.toggle(Panel::FolderAsWorkspace);
        }
    }
}

// ---- function list -------------------------------------------------------

/// A function (or class, section, heading) found in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub line: usize,
}

/// Words that look like calls in C-like code but are statements.
const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "sizeof", "do", "else", "new", "delete",
    "throw", "case", "foreach", "using", "lock", "fixed", "typeof", "when", "elif", "match",
];

fn ident_end(s: &str) -> usize {
    s.find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(s.len())
}

/// The name after `keyword ` at the start of `line` (after `prefixes`).
fn after_keyword<'a>(line: &'a str, keyword: &str, prefixes: &[&str]) -> Option<&'a str> {
    let mut rest = line.trim_start();
    loop {
        let before = rest;
        for p in prefixes {
            if let Some(r) = rest.strip_prefix(p) {
                if r.starts_with([' ', '\t', '(']) {
                    // "pub(crate)" and the like
                    rest = r.trim_start();
                    if let Some(r) = rest.strip_prefix('(') {
                        rest = r.split_once(')').map(|(_, r)| r).unwrap_or("").trim_start();
                    }
                }
            }
        }
        if rest == before {
            break;
        }
    }
    let r = rest.strip_prefix(keyword)?;
    if !r.starts_with([' ', '\t']) {
        return None;
    }
    let r = r.trim_start().trim_start_matches('*');
    let n = ident_end(r);
    (n > 0).then(|| &r[..n])
}

/// The function name of a C-like definition line: `type name(args) {`.
fn c_like(line: &str) -> Option<&str> {
    let t = line.trim();
    if t.starts_with(['#', '/', '*']) || t.ends_with(';') || !t.contains('(') {
        return None;
    }
    let open = t.find('(')?;
    let head = t[..open].trim_end();
    let start = head
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':' || c == '~'))
        .map(|i| i + 1)
        .unwrap_or(0);
    let name = &head[start..];
    let simple = name.rsplit("::").next().unwrap_or(name);
    // a definition has a return type or a qualified name before the name
    let has_type = start > 0 || name.contains("::");
    if name.is_empty()
        || !has_type
        || KEYWORDS.contains(&simple)
        || name.starts_with(|c: char| c.is_ascii_digit())
        || head[..start]
            .trim_end()
            .ends_with(['=', '.', ',', '(', '!', '&', '|', '+', '-'])
        || head[..start].contains("return")
    {
        return None;
    }
    // the body follows on this line or the next
    let after = t[open..].rsplit(')').next().unwrap_or("");
    let tail = after.trim();
    (tail.is_empty() || tail.starts_with('{') || tail.starts_with("const") || tail.starts_with(':'))
        .then_some(name)
}

/// Finds the symbols of `text` for a file named `name` (by extension).
/// A small stand-in for Notepad++'s parser files until the language
/// servers provide document symbols.
pub fn symbols(name: &str, text: &str) -> Vec<Symbol> {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut out = Vec::new();
    for (line, raw) in text.lines().enumerate() {
        let found: Option<String> = match ext.as_str() {
            "rs" => after_keyword(
                raw,
                "fn",
                &[
                    "pub", "const", "async", "unsafe", "extern", "\"C\"", "default",
                ],
            )
            .or_else(|| after_keyword(raw, "struct", &["pub"]))
            .or_else(|| after_keyword(raw, "enum", &["pub"]))
            .or_else(|| after_keyword(raw, "trait", &["pub"]))
            .map(str::to_string),
            "py" | "pyw" => after_keyword(raw, "def", &["async"])
                .or_else(|| after_keyword(raw, "class", &[]))
                .map(str::to_string),
            "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" => {
                after_keyword(raw, "function", &["export", "default", "async"])
                    .or_else(|| after_keyword(raw, "class", &["export", "default"]))
                    .map(str::to_string)
                    .or_else(|| {
                        // const name = (...) => / async function
                        let t = raw.trim_start();
                        let t = t.strip_prefix("export ").unwrap_or(t);
                        let t = ["const ", "let ", "var "]
                            .iter()
                            .find_map(|k| t.strip_prefix(k))?;
                        let n = ident_end(t);
                        let rest = t[n..].trim_start().strip_prefix('=')?.trim_start();
                        let rest = rest.strip_prefix("async").unwrap_or(rest).trim_start();
                        (n > 0
                            && (rest.starts_with('(') && raw.contains("=>")
                                || rest.starts_with("function")))
                        .then(|| t[..n].to_string())
                    })
            }
            "go" => {
                let t = raw.trim_start();
                t.strip_prefix("func ").and_then(|r| {
                    let r = r.trim_start();
                    // methods: func (r *T) Name(
                    let r = if r.starts_with('(') {
                        r.split_once(')')?.1.trim_start()
                    } else {
                        r
                    };
                    let n = ident_end(r);
                    (n > 0).then(|| r[..n].to_string())
                })
            }
            "php" => after_keyword(
                raw,
                "function",
                &[
                    "public",
                    "private",
                    "protected",
                    "static",
                    "abstract",
                    "final",
                ],
            )
            .or_else(|| after_keyword(raw, "class", &["abstract", "final"]))
            .map(str::to_string),
            "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "java" | "cs" | "kt"
            | "swift" | "m" => {
                after_keyword(raw, "class", &["public", "abstract", "final", "static"])
                    .filter(|_| !raw.trim_end().ends_with(';'))
                    .map(str::to_string)
                    .or_else(|| c_like(raw).map(str::to_string))
            }
            "ini" | "inf" | "cfg" | "toml" | "reg" => {
                let t = raw.trim();
                t.strip_prefix('[')
                    .and_then(|r| r.strip_suffix(']'))
                    .map(|s| s.trim().to_string())
            }
            "md" | "markdown" => {
                let t = raw.trim_start();
                let hashes = t.chars().take_while(|c| *c == '#').count();
                (1..=6).contains(&hashes).then_some(()).and_then(|_| {
                    let rest = &t[hashes..];
                    rest.starts_with(' ')
                        .then(|| format!("{}{}", "  ".repeat(hashes - 1), rest.trim()))
                })
            }
            "sh" | "bash" | "zsh" => {
                let t = raw.trim_start();
                after_keyword(t, "function", &[])
                    .map(str::to_string)
                    .or_else(|| {
                        let n = ident_end(t);
                        (n > 0 && t[n..].trim_start().starts_with("()")).then(|| t[..n].to_string())
                    })
            }
            _ => None,
        };
        if let Some(name) = found {
            out.push(Symbol { name, line });
        }
    }
    out
}

/// The symbols of document `index`, indented two spaces a level: the
/// outline of the syntax tree (zedex's outline queries) or of the
/// language server, else the function list's own patterns.
pub fn document_symbols(app: &mut App, index: usize) -> Vec<Symbol> {
    outline_symbols(app, index).unwrap_or_else(|| {
        let tab = &app.tabs[index];
        symbols(&tab.name(), &tab.doc.text())
    })
}

/// Those of the syntax tree or the language server.
fn outline_symbols(app: &mut App, index: usize) -> Option<Vec<Symbol>> {
    let (_, outline) = crate::breadcrumbs::outline(app, index)?;
    let doc = &app.tabs[index].doc;
    let symbol = |e: &crate::breadcrumbs::Entry| Symbol {
        name: format!("{}{}", "  ".repeat(e.depth), e.name()),
        line: doc.line_of(e.name_start),
    };
    Some(outline.iter().map(symbol).collect())
}

/// [`document_symbols`] for a panel, which asks in every frame: the
/// patterns read a text once, and a long one in the background. Until then
/// the panel has what was found before.
pub fn shown_symbols(app: &mut App, ctx: &egui::Context, index: usize) -> Vec<Symbol> {
    symbols_so_far(app, ctx, index).0
}

/// [`shown_symbols`], and whether they are those of the text as it is now.
pub fn symbols_so_far(app: &mut App, ctx: &egui::Context, index: usize) -> (Vec<Symbol>, bool) {
    if let Some(symbols) = outline_symbols(app, index) {
        return (symbols, true);
    }
    let tab = &app.tabs[index];
    let (doc, name) = (&tab.doc, tab.name());
    let key = (doc.lineage(), doc.revision(), name.clone());
    let all = &mut app.panels.by_patterns;
    if !all.contains_key(&tab.id) {
        all.retain(|id, _| app.tabs.iter().any(|t| t.id == *id));
    }
    let by = all.entry(tab.id).or_default();
    if let Some(made) = by.making.as_ref().and_then(|(_, m)| m.take()) {
        let of = by.making.take().map(|(k, _)| k);
        // (one that failed is not tried again for the same text)
        by.found = of.map(|k| (k, made.unwrap_or_default()));
    }
    if by.found.as_ref().is_none_or(|(k, _)| *k != key) && by.making.is_none() {
        if doc.len_bytes() <= crate::workers::SMALL {
            by.found = Some((key.clone(), symbols(&name, &doc.text())));
        } else {
            let text = doc.frozen_text();
            let work = move || symbols(&name, &text.into_text());
            by.making = Some((key.clone(), crate::workers::Making::start(ctx, work)));
        }
    }
    match &by.found {
        Some((k, symbols)) => (symbols.clone(), *k == key),
        None => (Vec::new(), false),
    }
}

/// The text of a tab (lineage and revision) and its name.
type PatternsOf = (u64, u64, String);

/// What [`shown_symbols`] found in a tab with the patterns, and what it
/// looks for.
#[derive(Debug, Default)]
struct ByPatterns {
    found: Option<(PatternsOf, Vec<Symbol>)>,
    making: Option<(PatternsOf, crate::workers::Making<Vec<Symbol>>)>,
}

// ---- drawing ---------------------------------------------------------------

impl App {
    /// The left and right docks, around the editor.
    pub fn panels_ui(&mut self, ui: &mut Ui) {
        // a panel just docked is the one shown on its side
        if let Some((key, place)) = self.panels.dock.docked.take() {
            let p = self.panels.open.iter().copied().find(|p| p.key() == key);
            if let (Some(p), true) = (p, place != Place::Float) {
                let second = self.panels.second(p) as usize;
                self.panels.shown[place.index()][second] = Some(p);
            }
        }
        // the docks of the sides: in each half the panel shown, and tabs
        // at the bottom for the others docked there
        for side in Place::SIDES {
            let halves = [
                self.panels.shown_on(side, false),
                self.panels.shown_on(side, true),
            ];
            let Some(shown) = halves[0].or(halves[1]) else {
                continue;
            };
            let here = [
                self.panels.docked_in(side, false),
                self.panels.docked_in(side, true),
            ];
            let size = match (side, shown) {
                (_, Panel::Npp(_)) => self.npp.docking.size(side.index()),
                (Place::Top | Place::Bottom, Panel::Http | Panel::Help) => 280.0,
                (Place::Top | Place::Bottom, Panel::Database | Panel::Profiler) => 320.0,
                (_, Panel::Database) => 460.0,
                (Place::Top | Place::Bottom, _) => 200.0,
                (_, Panel::DocumentMap) => 140.0,
                (_, Panel::Characters | Panel::Semantic) => 300.0,
                (_, Panel::Properties) => 320.0,
                (_, Panel::MarkdownPreview | Panel::Http | Panel::Help) => 420.0,
                (_, Panel::Git) => 260.0,
                (_, Panel::GitHub) => 460.0,
                (_, Panel::Agent) => 380.0,
                (_, Panel::Tests) => 320.0,
                (_, Panel::FolderAsWorkspace | Panel::SharedProject) => 250.0,
                _ => 220.0,
            };
            let fill = self.theme.bg;
            let mut dock = std::mem::take(&mut self.panels.dock);
            dock.show(ui, side.name(), side, size, fill, |ui, dock| {
                let body = ui.max_rect();
                dock.bodies[side.index()] = Some(body);
                let [Some(a), Some(b)] = halves else {
                    let second = halves[0].is_none();
                    self.panel_body(ui, dock, shown, side, second, &here[second as usize]);
                    return;
                };
                // side by side: the two halves and the bar between them
                let (ra, rb) = crate::dock::split_rect(body, side, dock.ratio(side));
                let tall = matches!(side, Place::Left | Place::Right);
                let gap = if tall { vec2(0.0, 2.0) } else { vec2(2.0, 0.0) };
                let ra = Rect::from_min_max(ra.min, ra.max - gap);
                let rb = Rect::from_min_max(rb.min + gap, rb.max);
                for (r, p, second) in [(ra, a, false), (rb, b, true)] {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                        ui.set_clip_rect(r.intersect(ui.clip_rect()));
                        self.panel_body(ui, dock, p, side, second, &here[second as usize]);
                    });
                }
                let bar = Rect::from_min_max(
                    ra.max
                        - if tall {
                            vec2(ra.width(), 0.0)
                        } else {
                            vec2(0.0, ra.height())
                        },
                    rb.min
                        + if tall {
                            vec2(rb.width(), 0.0)
                        } else {
                            vec2(0.0, rb.height())
                        },
                );
                let resp = ui.interact(
                    bar.expand(2.0),
                    ui.scope_id().with(("dock_split", side.name())),
                    Sense::DRAG,
                );
                let t = self.theme;
                let line = if resp.hovered() || resp.dragged() {
                    ui.ctx().set_cursor_icon(if tall {
                        egui::CursorIcon::ResizeVertical
                    } else {
                        egui::CursorIcon::ResizeHorizontal
                    });
                    t.accent
                } else {
                    t.line
                };
                ui.painter().rect_filled(bar, 0.0, line);
                if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                    let ratio = if tall {
                        (p.y - body.top()) / body.height().max(1.0)
                    } else {
                        (p.x - body.left()) / body.width().max(1.0)
                    };
                    dock.set_ratio(side, ratio);
                }
            });
            dock.moved |= std::mem::take(&mut self.panels.dock.moved);
            self.panels.dock = dock;
        }
        // the floating panels, each a window of its own
        let floating: Vec<Panel> = self
            .panels
            .open
            .iter()
            .copied()
            .filter(|p| self.panels.place(*p) == Place::Float)
            // those of Notepad++ plugins float in windows of Windows
            .filter(|p| !matches!(p, Panel::Npp(_)))
            .collect();
        for p in floating {
            let fill = self.theme.bg;
            let mut dock = std::mem::take(&mut self.panels.dock);
            dock.show(ui, &p.key(), Place::Float, 320.0, fill, |ui, dock| {
                self.panel_body(ui, dock, p, Place::Float, false, &[p]);
            });
            self.panels.dock = dock;
        }
    }

    /// A panel in its dock or window: the caption, the panel, and the tabs
    /// of the other panels docked with it.
    fn panel_body(
        &mut self,
        ui: &mut Ui,
        dock: &mut crate::dock::Docking,
        shown: Panel,
        place: Place,
        second: bool,
        here: &[Panel],
    ) {
        let t = self.theme;
        let half = (place != Place::Float).then_some(second);
        let title = match shown {
            Panel::Npp(n) => crate::npp::panels::caption(n),
            p => p.title().to_owned(),
        };
        let caption = dock.caption_in(ui, &shown.key(), &title, place, half, &t);
        if caption.close {
            self.panels.close(shown);
            return;
        }
        if shown == Panel::FolderAsWorkspace {
            crate::explorer::caption_menu(self, ui, caption.bar);
        }
        let tabs_h = if here.len() > 1 { 24.0 } else { 0.0 };
        let body = Rect::from_min_max(
            ui.cursor().min,
            pos2(ui.max_rect().right(), ui.max_rect().bottom() - tabs_h),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            crate::crash::area(ui, shown.title(), |ui| match shown {
                Panel::DocumentList => self.document_list_ui(ui),
                Panel::FolderAsWorkspace => self.explorer_ui(ui),
                Panel::DocumentMap => self.document_map_ui(ui),
                Panel::FunctionList => self.function_list_ui(ui),
                Panel::Project(n) => self.project_panel_ui(ui, n as usize),
                Panel::Characters => self.char_panel_ui(ui),
                Panel::ClipboardHistory => self.clipboard_history_ui(ui),
                Panel::Git => {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(6, 0))
                        .show(ui, |ui| crate::git::panel_ui(self, ui));
                }
                Panel::GitHub => {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(6, 0))
                        .show(ui, |ui| crate::git::github::panel_ui(self, ui));
                }
                Panel::MarkdownPreview => crate::markdown::panel_ui(self, ui),
                Panel::Backlinks => crate::wiki::panel_ui(self, ui),
                Panel::Graph => crate::notes_graph::graph_ui(self, ui),
                Panel::Tags => crate::notes_graph::tags_ui(self, ui),
                Panel::Properties => crate::note_props::panel_ui(self, ui),
                Panel::Todo => crate::todo::panel_ui(self, ui),
                Panel::DataTree => crate::data_view::panel_ui(self, ui),
                Panel::Database => crate::database::panel_ui(self, ui),
                Panel::Semantic => crate::semantic::panel_ui(self, ui),
                Panel::Tests => crate::test_explorer::panel_ui(self, ui),
                Panel::Profiler => crate::profiler::panel_ui(self, ui),
                Panel::ScriptConsole => crate::scripts::panel_ui(self, ui),
                Panel::Hierarchy => crate::hierarchy::panel_ui(self, ui),
                Panel::Http => crate::http_panel::panel_ui(self, ui),
                Panel::Help => crate::help::panel_ui(self, ui),
                Panel::Agent => crate::agent::panel_ui(self, ui),
                Panel::SharedProject => crate::collab::panel_ui(self, ui),
                Panel::Plugin(_) => crate::nexplugins::panel_ui(self, ui, shown),
                Panel::Npp(n) => crate::npp::panel_ui(self, ui, n),
            });
        });
        if place == Place::Float {
            // a window takes the room its panel asks for
            ui.allocate_rect(body, Sense::hover());
        }
        if here.len() > 1 {
            let strip = Rect::from_min_max(
                pos2(ui.max_rect().left(), ui.max_rect().bottom() - tabs_h),
                ui.max_rect().right_bottom(),
            );
            ui.painter()
                .hline(strip.x_range(), strip.top(), Stroke::new(1.0, t.line));
            let mut x = strip.left() + 2.0;
            for &p in here {
                let font = FontId::proportional(11.5);
                let g = ui.painter().layout_no_wrap(
                    crate::native_lang::ui(p.title()).into_owned(),
                    font,
                    t.text,
                );
                let r = Rect::from_min_size(
                    pos2(x, strip.top()),
                    vec2(g.size().x + 12.0, tabs_h - 2.0),
                );
                let resp =
                    ui.interact(r, ui.scope_id().with(("dock_tab", p.key())), Sense::click());
                crate::a11y::tab(&resp, p.title(), p == shown);
                let fill = if p == shown {
                    t.ctrl_bg
                } else if resp.hovered() {
                    t.hot_bg
                } else {
                    t.bg
                };
                ui.painter().rect_filled(r, 0.0, fill);
                ui.painter().galley(r.min + vec2(6.0, 4.0), g, t.text);
                if resp.clicked() {
                    self.panels.shown[place.index()][second as usize] = Some(p);
                    dock.focus.clicked(&p.key());
                }
                x = r.right() + 1.0;
            }
        }
    }

    fn document_list_ui(&mut self, ui: &mut Ui) {
        let t = self.theme;
        let mut activate = None;
        // header: Name | Ext.
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        let ext_w = 48.0;
        let font = FontId::proportional(12.0);
        ui.painter().text(
            head.left_center() + vec2(22.0, 0.0),
            Align2::LEFT_CENTER,
            crate::native_lang::ui("Name"),
            font.clone(),
            t.dim_text,
        );
        ui.painter().text(
            pos2(head.right() - ext_w, head.center().y),
            Align2::LEFT_CENTER,
            crate::native_lang::ui("Ext."),
            font.clone(),
            t.dim_text,
        );
        ui.painter()
            .hline(head.x_range(), head.bottom(), Stroke::new(1.0, t.line));
        egui::ScrollArea::vertical()
            .id_salt("doclist")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, tab) in self.tabs.iter().enumerate() {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                    crate::a11y::item(&resp, &tab.name(), i == self.active);
                    if i == self.active {
                        ui.painter().rect_filled(r, 0.0, t.selection);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 0.0, t.hot_bg);
                    }
                    // saved / unsaved, as on the tabs
                    let icon =
                        Rect::from_center_size(r.left_center() + vec2(11.0, 0.0), vec2(10.0, 10.0));
                    let colour = if tab.doc.is_dirty() {
                        roles().bad
                    } else {
                        roles().changed
                    };
                    // the file's icon of the extension icon theme, if any
                    if let Some(theme) = self.extensions.store.icon_theme() {
                        let r = Rect::from_center_size(icon.center(), vec2(16.0, 16.0));
                        crate::file_icons::paint_file(ui, theme, Path::new(&tab.name()), r, &t);
                        let view = &tab.view;
                        let state = (tab.doc.is_dirty(), view.read_only, view.monitoring);
                        let behind = if i == self.active {
                            t.selection
                        } else if resp.hovered() {
                            t.hot_bg
                        } else {
                            t.bg
                        };
                        crate::file_icons::badge(ui.painter(), r, state, behind);
                    } else {
                        ui.painter().rect_filled(icon, 1.5, colour);
                    }
                    let name = tab.name();
                    let (stem, ext) = match name.rsplit_once('.') {
                        Some((s, e)) if !s.is_empty() && tab.doc.path.is_some() => {
                            (s.to_string(), format!(".{e}"))
                        }
                        _ => (name.clone(), String::new()),
                    };
                    let clip = Rect::from_min_max(r.min, pos2(r.right() - ext_w - 4.0, r.bottom()));
                    ui.painter().with_clip_rect(clip).text(
                        r.left_center() + vec2(22.0, 0.0),
                        Align2::LEFT_CENTER,
                        stem,
                        font.clone(),
                        t.text,
                    );
                    ui.painter().text(
                        pos2(r.right() - ext_w, r.center().y),
                        Align2::LEFT_CENTER,
                        ext,
                        font.clone(),
                        t.text,
                    );
                    if resp.on_hover_text(tab.full_name()).clicked() {
                        activate = Some(i);
                    }
                }
            });
        if let Some(i) = activate {
            self.activate(i);
        }
    }

    /// View > Document Map: the miniature the editor's minimap shows, as
    /// wide as the panel (crate::minimap).
    fn document_map_ui(&mut self, ui: &mut Ui) {
        use crate::minimap::{marks, paint, Geometry};
        let area = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(area, Sense::click_and_drag());
        // MISC. > "Peek on document map": the document of the tab under
        // the pointer
        let peeked = self
            .switcher
            .peek_map
            .and_then(|id| self.tabs.iter().position(|t| t.id == id));
        let index = peeked.unwrap_or(self.active.min(self.tabs.len() - 1));
        // a clone shows its twin's document
        let doc_index = crate::views::document_index(self, index);
        let mut view = std::mem::take(&mut self.tabs[index].view);
        let doc = &self.tabs[doc_index].doc;
        let doc_tab = view
            .map
            .tab_width()
            .unwrap_or(self.settings.tab_width.max(1));
        // the rows of the editor's last frame, unless the document has
        // changed since then
        let lay = view
            .layout
            .as_ref()
            .filter(|(key, _)| key.0 == doc.revision())
            .map(|(_, lay)| lay.clone())
            .unwrap_or_else(|| {
                let notes = Default::default();
                let wrap = Default::default();
                std::sync::Arc::new(crate::wrap::Layout::with_notes(
                    doc,
                    None,
                    doc_tab,
                    &[],
                    wrap,
                    &notes,
                ))
            });
        let geo = Geometry::new(area, view.map.pos, ui.ctx().pixels_per_point());
        let marks = marks(doc, &mut view);
        paint(
            ui.painter(),
            &geo,
            doc,
            &lay,
            &view.map.cache,
            &marks,
            &self.settings.colors,
            doc_tab,
            resp.hovered() || view.map.panel_drag.is_some(),
        );
        view.map.cache.drawn = false;
        view.map.panel_height = Some(area.height());
        if peeked.is_none() {
            let pos = view.map.pos;
            if let Some(row) = geo.interact(&resp, pos, &mut view.map.panel_drag) {
                view.map.scroll_to = Some(row);
                ui.ctx().request_repaint();
            }
        }
        self.tabs[index].view = view;
    }

    /// The Function List of a language Notepad++ has no parser for:
    /// NotepadEX's outline (syntax tree, language server or patterns).
    pub(crate) fn function_list_outline_ui(&mut self, ui: &mut Ui, index: usize) {
        let t = self.theme;
        let caret_line = {
            let doc = &self.tabs[index].doc;
            doc.line_of(doc.sel.caret)
        };
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.panels.filter)
                    .hint_text("Search")
                    .desired_width((ui.available_width() - 44.0).max(20.0)),
            );
            let sort = if self.panels.sorted { "↕" } else { "A↓" };
            if ui
                .button(sort)
                .on_hover_text(if self.panels.sorted {
                    "Order of appearance"
                } else {
                    "Sort"
                })
                .clicked()
            {
                self.panels.sorted = !self.panels.sorted;
            }
        });
        let mut list = shown_symbols(self, ui.ctx(), index);
        let filter = self.panels.filter.to_lowercase();
        list.retain(|s| filter.is_empty() || s.name.to_lowercase().contains(&filter));
        // the function the caret is in: the last one above it
        // (the first of several on that line: a server's outline nests a
        // struct's fields on its line)
        let current = list
            .iter()
            .filter(|s| s.line <= caret_line)
            .map(|s| s.line)
            .max()
            .and_then(|l| list.iter().find(|s| s.line == l).cloned());
        if self.panels.sorted {
            list.sort_by_key(|s| s.name.trim_start().to_lowercase());
        }
        let mut go = None;
        egui::ScrollArea::vertical()
            .id_salt("funclist")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if list.is_empty() {
                    ui.weak("No functions found");
                }
                for s in &list {
                    let selected = current.as_ref() == Some(s);
                    let resp = ui.add(egui::Button::selectable(selected, s.name.as_str()).fill(
                        if selected {
                            t.selection
                        } else {
                            Color32::TRANSPARENT
                        },
                    ));
                    if resp
                        .on_hover_text(crate::said!("Line {}", s.line + 1))
                        .clicked()
                    {
                        go = Some(s.line);
                    }
                }
            });
        if let Some(line) = go {
            let tab = &mut self.tabs[index];
            let pos = tab.doc.line_start(line);
            tab.doc.set_caret(pos, false);
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            tab.view.focus = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(file: &str, text: &str) -> Vec<String> {
        symbols(file, text).into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn finds_functions() {
        assert_eq!(
            names(
                "a.rs",
                "pub fn one() {}\nfn two<T>(x: T) {}\npub(crate) async fn three() {}\nstruct S;\n// fn no()\nlet f = fun();"
            ),
            ["one", "two", "three", "S"]
        );
        assert_eq!(
            names("a.py", "def f(x):\n  async def g():\nclass C:\nx = def_y"),
            ["f", "g", "C"]
        );
        assert_eq!(
            names("a.c", "int main(int argc, char **argv)\n{\n  if (x) {\n  return foo(1);\n}\nstatic void Cls::run() const {\nint decl(void);"),
            ["main", "Cls::run"]
        );
        assert_eq!(
            names(
                "a.js",
                "function a() {}\nexport const b = (x) => x;\nconst c = 3;\nclass D {}"
            ),
            ["a", "b", "D"]
        );
        assert_eq!(
            names("a.go", "func main() {\nfunc (r *T) Get() int {"),
            ["main", "Get"]
        );
        assert_eq!(names("a.ini", "[core]\nx=1\n[ui]"), ["core", "ui"]);
        assert_eq!(names("a.md", "# Title\ntext\n## Part"), ["Title", "  Part"]);
        assert!(names("a.txt", "fn x() {}").is_empty());
        assert_eq!(symbols("a.rs", "\nfn x() {}")[0].line, 1);
    }

    #[test]
    fn docks() {
        let mut p = Panels::default();
        p.toggle(Panel::DocumentList);
        p.toggle(Panel::FolderAsWorkspace);
        assert_eq!(p.shown[0][0], Some(Panel::FolderAsWorkspace));
        // the shown panel's command hides it; the other one shows again
        p.toggle(Panel::FolderAsWorkspace);
        assert_eq!(p.shown_on(Place::Left, false), Some(Panel::DocumentList));
        assert!(!p.is_open(Panel::FolderAsWorkspace));
        p.toggle(Panel::DocumentMap);
        assert_eq!(p.shown_on(Place::Right, false), Some(Panel::DocumentMap));
        // moved to the bottom, it leaves the right dock
        p.dock.set_place(&Panel::DocumentMap.key(), Place::Bottom);
        assert_eq!(p.shown_on(Place::Right, false), None);
        assert_eq!(p.shown_on(Place::Bottom, false), Some(Panel::DocumentMap));
        // floating, it is shown on its own and its command hides it
        p.dock.set_place(&Panel::DocumentList.key(), Place::Float);
        assert!(p.visible(Panel::DocumentList));
        p.toggle(Panel::DocumentList);
        assert!(!p.is_open(Panel::DocumentList));
        // side by side: both panels of the left dock are seen at once
        p.toggle(Panel::FolderAsWorkspace);
        p.toggle(Panel::Git);
        p.dock.set_half(&Panel::Git.key(), Place::Left, true);
        assert_eq!(p.shown_on(Place::Left, true), Some(Panel::Git));
        assert_eq!(
            p.shown_on(Place::Left, false),
            Some(Panel::FolderAsWorkspace)
        );
        assert!(p.visible(Panel::Git) && p.visible(Panel::FolderAsWorkspace));
        assert_eq!(p.docked_in(Place::Left, true), [Panel::Git]);
        // its command hides it; the other half stays
        p.toggle(Panel::Git);
        assert!(!p.is_open(Panel::Git));
        assert!(p.visible(Panel::FolderAsWorkspace));
        assert_eq!(
            Panel::from_command(cmd::IDM_VIEW_FUNC_LIST),
            Some(Panel::FunctionList)
        );
    }
}
