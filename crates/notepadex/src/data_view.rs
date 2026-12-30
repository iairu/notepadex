//! Beyond Notepad++: View > Data Tree. JSON, YAML, TOML and XML documents
//! as a tree beside the text (crate `nex-data`): the caret and the selected
//! node follow each other, and an edit of the tree changes only its own
//! place in the text. Above the tree a JSONPath or XPath query finds nodes;
//! Edit > Structured Data formats, minifies, sorts and converts, and checks
//! the document against a JSON Schema.

mod ui;

use crate::app::App;
use nex_data::edit::{Op, SortBy};
use nex_data::{schema, Data, Format, Id, ParseError, Tree};
use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
pub use ui::{panel_ui, take_keys};

pub const CMD_DATA_TREE: i32 = 941_300;
const CMD_FORMAT: i32 = 941_301;
const CMD_MINIFY: i32 = 941_302;
const CMD_SORT: i32 = 941_303;
const CMD_TO_JSON: i32 = 941_304;
const CMD_TO_YAML: i32 = 941_305;
const CMD_TO_TOML: i32 = 941_306;
const CMD_TO_XML: i32 = 941_307;
const CMD_CHECK: i32 = 941_308;
const CMD_COPY_PATH: i32 = 941_309;

pub const TITLE: &str = "Data Tree";
pub const SUBMENU: &str = "Structured Data";

/// Edit > Structured Data; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Format", CMD_FORMAT),
    ("Minify", CMD_MINIFY),
    ("Sort Keys", CMD_SORT),
    ("", 0),
    ("Convert to JSON", CMD_TO_JSON),
    ("Convert to YAML", CMD_TO_YAML),
    ("Convert to TOML", CMD_TO_TOML),
    ("Convert to XML", CMD_TO_XML),
    ("", 0),
    ("Check Against Its Schema", CMD_CHECK),
    ("Copy Path at Caret", CMD_COPY_PATH),
];

pub fn handles(id: i32) -> bool {
    (CMD_DATA_TREE..=CMD_COPY_PATH).contains(&id)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    std::iter::once((format!("View: {TITLE}"), CMD_DATA_TREE))
        .chain(
            MENU.iter()
                .filter(|(_, id)| *id != 0)
                .map(|(t, id)| (format!("{SUBMENU}: {t}"), *id)),
        )
        .collect()
}

/// Documents up to this size are read as they are typed; larger ones after
/// a pause, away from the window's thread.
const SMALL: usize = 200_000;
/// Larger documents are not read until asked.
const LARGE: usize = 50_000_000;
const PAUSE: f64 = 0.4;
/// The most problems of a schema that are listed.
const MAX_PROBLEMS: usize = 1000;

/// What a tree was read from: tab, revision, format.
type Key = (u64, u64, Format);

/// A document that was read.
struct Loaded {
    key: Key,
    text: Arc<str>,
    tree: Arc<Tree>,
}

/// The schema the document is checked against.
#[derive(Clone)]
struct Schema {
    /// Its file or address, as shown.
    name: String,
    text: Arc<str>,
    base: Option<String>,
}

type CheckResult = (Key, Result<(Schema, Vec<schema::Problem>), String>);
type Parsed = (Key, Arc<str>, Result<Tree, ParseError>);

/// Where a schema comes from.
enum Source {
    /// Already at hand.
    Ready(Schema),
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    File(std::path::PathBuf),
    Url(String),
}

/// The names in a list of what the query or the schema found.
#[derive(Clone, Copy, PartialEq, Default)]
enum Shown {
    #[default]
    Nothing,
    Results,
    Problems,
}

#[derive(Default)]
pub struct DataView {
    tab: Option<u64>,
    /// The format picked instead of the one of the file.
    pick: Option<Format>,
    loaded: Option<Loaded>,
    reading: Option<(Key, Receiver<Parsed>)>,
    /// The revision seen last, and when.
    seen: (u64, f64),
    /// Read this one although it is large.
    read_large: bool,
    error: Option<(Key, ParseError)>,

    /// Nodes opened or closed other than their depth has it.
    toggled: HashSet<u64>,
    /// Expand All or Collapse All.
    all: Option<bool>,
    rows: Vec<ui::Row>,
    rows_key: Option<Key>,
    /// The positions of the selected node, see `Tree::positions`.
    selected: Option<Vec<usize>>,
    /// What to select once the edited text is read.
    select_next: Option<Vec<usize>>,
    reveal: bool,
    /// The caret the selection was last taken from.
    caret: Option<(u64, usize)>,
    editing: Option<ui::Editing>,
    /// The keys pressed for the tree in this frame.
    keys: Vec<(egui::Modifiers, egui::Key)>,

    query: String,
    /// The query and tree the results are of.
    ran: Option<(String, Key)>,
    results: Vec<Id>,
    query_error: Option<String>,
    /// The rows the results are in.
    found: HashSet<Id>,
    /// What an XPath like count() came to.
    value: Option<String>,

    schema: Option<Schema>,
    checking: Option<Receiver<CheckResult>>,
    checked: Option<Key>,
    problems: Vec<schema::Problem>,
    problem_nodes: HashSet<Id>,
    shown: Shown,
    /// The last thing that could not be done.
    refused: Option<String>,
}

/// The format of the document of tab `index`: by its language and
/// extension, else by how its text begins.
fn detect(app: &App, index: usize) -> Option<Format> {
    let ext = crate::csv_view::extension(app, index).unwrap_or_default();
    match ext.as_str() {
        "json" | "jsonc" | "json5" | "jsonl" | "ndjson" | "geojson" | "webmanifest" | "ipynb"
        | "har" | "canvas" => return Some(Format::Json),
        "yaml" | "yml" => return Some(Format::Yaml),
        "toml" => return Some(Format::Toml),
        "xml" => return Some(Format::Xml),
        _ => {}
    }
    match crate::lsp::language_of(app, index).name {
        "json" | "json5" => return Some(Format::Json),
        "yaml" => return Some(Format::Yaml),
        "toml" => return Some(Format::Toml),
        "xml" => return Some(Format::Xml),
        "normal" | "" => {}
        _ if app.tabs[index].doc.path.is_some() => return None,
        _ => {}
    }
    let doc = &app.tabs[index].doc;
    sniff(&doc.slice(0, 1000))
}

fn sniff(start: &str) -> Option<Format> {
    let t = start.trim_start();
    match t.chars().next()? {
        '{' => Some(Format::Json),
        // `[section]` is TOML (or an INI file), `[1` and `[{` are JSON
        '[' => {
            let rest = t[1..].trim_start();
            let json = rest.starts_with(['{', '[', '"', ']', '-'])
                || rest.starts_with(|c: char| c.is_ascii_digit())
                || ["true", "false", "null"]
                    .iter()
                    .any(|w| rest.starts_with(w));
            json.then_some(Format::Json)
        }
        '<' if t.starts_with("<?xml")
            || t[1..].starts_with(|c: char| c.is_alphabetic())
                && !t.to_ascii_lowercase().starts_with("<html") =>
        {
            Some(Format::Xml)
        }
        '-' if t.starts_with("---\n") || t.starts_with("---\r") => Some(Format::Yaml),
        _ => None,
    }
}

fn active_index(app: &App) -> usize {
    crate::views::document_index(app, app.active.min(app.tabs.len() - 1))
}

/// One step of indentation, as Preferences > Indentation and EditorConfig
/// have it for the document.
fn indent_unit(app: &App) -> String {
    let i = crate::lang_prefs::active_indent(app);
    if i.spaces {
        " ".repeat(i.size.clamp(1, 16))
    } else {
        "\t".into()
    }
}

impl DataView {
    /// The tree, when it is that of the document as it is now.
    fn fresh(&self, revision: u64) -> Option<&Loaded> {
        self.loaded.as_ref().filter(|l| l.key.1 == revision)
    }

    fn took(&mut self, parsed: Parsed) {
        let (key, text, tree) = parsed;
        match tree {
            Ok(tree) => {
                self.error = None;
                self.loaded = Some(Loaded {
                    key,
                    text,
                    tree: Arc::new(tree),
                });
                if let Some(p) = self.select_next.take() {
                    self.selected = Some(p);
                    self.reveal = true;
                }
                self.problems.clear();
                self.problem_nodes.clear();
            }
            Err(e) => {
                self.error = Some((key, e));
                self.select_next = None;
            }
        }
    }
}

/// Reads the document again when it changed.
fn refresh(app: &mut App, ctx: &egui::Context, index: usize) {
    let format = app.data_view.pick.or_else(|| detect(app, index));
    let tab = &app.tabs[index];
    let (id, revision) = (tab.id, tab.doc.revision());
    let dv = &mut app.data_view;
    if let Some((_, rx)) = &dv.reading {
        match rx.try_recv() {
            Ok(p) => {
                dv.reading = None;
                if p.0 .0 == id && Some(p.0 .2) == format {
                    dv.took(p);
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => dv.reading = None,
        }
    }
    let Some(format) = format else {
        dv.loaded = None;
        dv.error = None;
        return;
    };
    let key = (id, revision, format);
    let have = |k: &Key| *k == key;
    if dv.loaded.as_ref().is_some_and(|l| have(&l.key))
        || dv.error.as_ref().is_some_and(|e| have(&e.0))
        || dv.reading.is_some()
    {
        return;
    }
    let size = tab.doc.len_bytes();
    if size > LARGE && !dv.read_large {
        return;
    }
    let now = ctx.input(|i| i.time);
    if size <= SMALL {
        let text: Arc<str> = tab.doc.text().into();
        let tree = nex_data::parse(&text, format);
        dv.took((key, text, tree));
        return;
    }
    if dv.seen.0 != revision {
        dv.seen = (revision, now);
    }
    let first = dv.loaded.is_none();
    let wait = dv.seen.1 + PAUSE - now;
    if !first && wait > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        return;
    }
    let text = tab.doc.frozen_text();
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    let work = move || {
        let text: Arc<str> = text.into_text().into();
        let tree = nex_data::parse(&text, format);
        let _ = tx.send((key, text, tree));
        ctx.request_repaint();
    };
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(work);
    #[cfg(target_arch = "wasm32")]
    work();
    dv.reading = Some((key, rx));
}

/// Replaces bytes of the text the tree was read from.
fn change(app: &mut App, index: usize, change: &nex_data::edit::Change) {
    let doc = &mut app.tabs[index].doc;
    let start = doc.offset_to_char(change.range.start);
    let end = doc.offset_to_char(change.range.end);
    doc.replace_range(start, end, &change.text);
}

/// Does `op` to the document; then selects the node at `select`.
fn apply(app: &mut App, index: usize, op: &Op, select: Option<Vec<usize>>) -> bool {
    app.data_view.refused = None;
    if app.tabs[index].view.read_only {
        app.data_view.refused = Some("The document is read-only".into());
        return false;
    }
    let revision = app.tabs[index].doc.revision();
    let Some(l) = app.data_view.fresh(revision) else {
        app.data_view.refused = Some("The tree is not up to date with the text yet".into());
        return false;
    };
    match nex_data::edit::apply(&l.text, &l.tree, op) {
        Ok(c) => {
            if !c.range.is_empty() || !c.text.is_empty() {
                change(app, index, &c);
            }
            app.data_view.select_next = select;
            let tab = &app.tabs[index];
            // the edit moves the caret; the selection is not to follow it
            app.data_view.caret = Some((tab.id, tab.doc.sel.caret));
            true
        }
        Err(e) => {
            app.data_view.refused = Some(e);
            false
        }
    }
}

/// The document a command is about, read now.
struct Now {
    index: usize,
    text: String,
    tree: Tree,
    /// Only the selection, which is a document of its own: its characters.
    part: Option<(usize, usize)>,
}

fn read_now(app: &mut App) -> Result<Now, String> {
    let index = active_index(app);
    let tab = &app.tabs[index];
    // JSON or XML selected in any text, such as a log
    if tab.doc.any_selected() && !tab.doc.has_multiple() {
        let (a, b) = (tab.doc.sel.start(), tab.doc.sel.end());
        if a > 0 || b < tab.doc.len_chars() {
            let text = tab.doc.slice(a, b);
            let tree = sniff(&text).and_then(|f| nex_data::parse(&text, f).ok());
            if let Some(tree) = tree {
                return Ok(Now {
                    index,
                    text,
                    tree,
                    part: Some((a, b)),
                });
            }
        }
    }
    let own = app.data_view.tab == Some(tab.id);
    let format = app
        .data_view
        .pick
        .filter(|_| own)
        .or_else(|| detect(app, index))
        .ok_or("This is not a JSON, YAML, TOML or XML document")?;
    let text = app.tabs[index].doc.text();
    let tree = nex_data::parse(&text, format).map_err(|e| {
        let line = text[..e.offset.min(text.len())].matches('\n').count() + 1;
        crate::said!("Line {line}: {e}")
    })?;
    Ok(Now {
        index,
        text,
        tree,
        part: None,
    })
}

/// Lays the document (or the selection) out anew.
fn relayout(app: &mut App, minify: bool) -> Result<(), String> {
    let now = read_now(app)?;
    if app.tabs[now.index].view.read_only {
        return Err("The document is read-only".into());
    }
    let unit = indent_unit(app);
    let mut new = if minify {
        nex_data::layout::minify(&now.text, &now.tree)?
    } else {
        nex_data::layout::format(&now.text, &now.tree, &unit)?
    };
    let doc = &mut app.tabs[now.index].doc;
    if let Some((a, b)) = now.part {
        if !now.text.ends_with('\n') {
            new.truncate(new.trim_end_matches(['\r', '\n']).len());
        }
        doc.replace_range(a, b, &new);
        doc.select(a, a + new.chars().count());
        return Ok(());
    }
    let line = doc.line_of(doc.sel.caret);
    let c = nex_data::edit::Change::between(&now.text, &new);
    if c.range.is_empty() && c.text.is_empty() {
        return Ok(());
    }
    change(app, now.index, &c);
    let tab = &mut app.tabs[now.index];
    let at = tab
        .doc
        .line_start(line.min(tab.doc.len_lines().saturating_sub(1)));
    tab.doc.set_caret(at, false);
    tab.view.reveal_caret = true;
    Ok(())
}

fn sort_keys(app: &mut App) -> Result<(), String> {
    let now = read_now(app)?;
    if app.tabs[now.index].view.read_only {
        return Err("The document is read-only".into());
    }
    let op = Op::Sort {
        id: match now.tree.format {
            Format::Xml => root_element(&now.tree),
            _ => now.tree.root,
        },
        by: SortBy::Key,
        descending: false,
        deep: true,
    };
    let c = nex_data::edit::apply(&now.text, &now.tree, &op)?;
    match now.part {
        Some((a, b)) => {
            let new = c.apply(&now.text);
            let doc = &mut app.tabs[now.index].doc;
            doc.replace_range(a, b, &new);
            doc.select(a, a + new.chars().count());
        }
        None => change(app, now.index, &c),
    }
    Ok(())
}

fn root_element(tree: &Tree) -> Id {
    tree.node(tree.root)
        .children
        .iter()
        .copied()
        .find(|c| tree.node(*c).kind == nex_data::Kind::Element)
        .unwrap_or(tree.root)
}

/// Converts a node into a new document.
fn convert(app: &mut App, tree: &Tree, id: Id, to: Format) -> Result<(), String> {
    let index = active_index(app);
    let unit = match indent_unit(app) {
        u if u.starts_with('\t') && to == Format::Yaml => "  ".into(),
        u => u,
    };
    let c = nex_data::convert::convert(tree, id, to, &unit)?;
    let name = app.tabs[index].name();
    let stem = std::path::Path::new(&name)
        .file_stem()
        .map_or(name.clone(), |s| s.to_string_lossy().to_string());
    open_new(app, &format!("{stem}.{}", to.extension()), &c.text, to);
    if !c.notes.is_empty() {
        app.dialogs.message(
            crate::said!("Converted to {}", to.name()),
            c.notes.join("\n"),
        );
    }
    Ok(())
}

fn open_new(app: &mut App, name: &str, text: &str, format: Format) {
    app.new_document();
    let tab = app.tab();
    tab.doc.insert(text);
    tab.doc.set_caret(0, false);
    tab.untitled = name.to_string();
    tab.view.focus = true;
    let id = tab.id;
    if let Some(l) = nex_core::lang::by_name(format.extension()) {
        app.lsp.chosen.insert(id, l);
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let done = match id {
        CMD_DATA_TREE => {
            app.panels.toggle(crate::panels::Panel::DataTree);
            Ok(())
        }
        CMD_FORMAT => relayout(app, false),
        CMD_MINIFY => relayout(app, true),
        CMD_SORT => sort_keys(app),
        CMD_TO_JSON | CMD_TO_YAML | CMD_TO_TOML | CMD_TO_XML => {
            let to = Format::ALL[(id - CMD_TO_JSON) as usize];
            read_now(app).and_then(|now| {
                if now.tree.format == to {
                    return Err(format!("The document is {} already", to.name()));
                }
                convert(app, &now.tree, now.tree.root, to)
            })
        }
        CMD_CHECK => check_named(app, ctx),
        CMD_COPY_PATH => read_now(app).map(|now| {
            let doc = &app.tabs[now.index].doc;
            let from = now.part.map_or(0, |p| doc.char_to_offset(p.0));
            let at = doc.char_to_offset(doc.sel.caret) - from;
            let path = now.tree.path(now.tree.node_at(at));
            ctx.copy_text(path.clone());
            app.notify(ctx, crate::said!("Copied {path}"));
        }),
        _ => Ok(()),
    };
    if let Err(e) = done {
        app.dialogs.message(SUBMENU, e);
    }
}

// ----- schema --------------------------------------------------------------------

/// Checks the document against the schema it names, unless its language
/// server does that.
fn check_named(app: &mut App, ctx: &egui::Context) -> Result<(), String> {
    let index = active_index(app);
    let now = read_now(app)?;
    if now.tree.format == Format::Xml {
        return Err(
            "XML documents are checked against their XSD or DTD by the XML language server (Plugins > Language Server)".into(),
        );
    }
    if !app.panels.is_open(crate::panels::Panel::DataTree) {
        app.panels.toggle(crate::panels::Panel::DataTree);
    }
    let named = schema::named(&now.text, &now.tree).ok_or(
        "The document names no schema. Pick one with Schema in the Data Tree, or name it:\n\n\
         JSON: \"$schema\": \"file or address\"\n\
         YAML: # yaml-language-server: $schema=file or address\n\
         TOML: #:schema file or address",
    )?;
    if crate::lsp::server_running(app, app.tabs[index].id) {
        return Err(format!(
            "The language server of this document already checks it against {named}: its problems are marked in the text."
        ));
    }
    let source = locate(app, index, &named)?;
    enter(app, index);
    refresh(app, ctx, index);
    start_check(app, ctx, index, source);
    Ok(())
}

/// Where a schema a document names is. A document is not to be trusted with
/// other computers' files (crate::netpath), only with web addresses.
fn locate(app: &App, index: usize, named: &str) -> Result<Source, String> {
    if named.starts_with("https://") || named.starts_with("http://") {
        return Ok(Source::Url(named.to_string()));
    }
    // an open document of that name serves in the web app too
    let base = std::path::Path::new(named).file_name();
    let open = app
        .tabs
        .iter()
        .find(|t| t.doc.path.as_deref().and_then(|p| p.file_name()) == base || t.untitled == named);
    if crate::platform::IS_WEB {
        return match open {
            Some(t) => Ok(ready(t.name(), t.doc.text(), None)),
            None => Err(format!(
                "Open {named} too: the web app can't read it itself"
            )),
        };
    }
    let path = named.strip_prefix("file://").unwrap_or(named);
    if crate::netpath::is_unc_path(path) || crate::netpath::is_unc_file_url(named) {
        return Err(format!(
            "The schema {named} is on another computer: pick it with Schema > Choose File"
        ));
    }
    let dir = app.tabs[index]
        .doc
        .path
        .as_deref()
        .and_then(|p| p.parent())
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    Ok(Source::File(dir.join(path)))
}

fn ready(name: String, text: String, base: Option<String>) -> Source {
    Source::Ready(Schema {
        name,
        text: text.into(),
        base,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn download(url: &str) -> Result<String, String> {
    use std::io::Read;
    let resp = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .get(url)
        .set("User-Agent", "NotepadEX")
        .call()
        .map_err(|e| e.to_string())?;
    let mut text = String::new();
    resp.into_reader()
        .take(16 << 20)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

/// Reads what a schema refers to: from the web, and from the disk only for
/// a schema that is on the disk itself.
#[cfg(not(target_arch = "wasm32"))]
fn fetcher(local: bool) -> schema::Fetch {
    Arc::new(move |uri| {
        if uri.starts_with("http://") || uri.starts_with("https://") {
            return download(uri);
        }
        match file_of(uri) {
            Some(p) if local => std::fs::read_to_string(p).map_err(|e| e.to_string()),
            _ => Err("not allowed".into()),
        }
    })
}

#[cfg(target_arch = "wasm32")]
fn fetcher(_local: bool) -> schema::Fetch {
    Arc::new(|_| Err("the web app can't fetch what a schema refers to".into()))
}

/// `file:///dir/a%20b.json`
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn file_url(path: &std::path::Path) -> String {
    let p = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !p.starts_with('/') {
        out.push('/');
    }
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn file_of(url: &str) -> Option<std::path::PathBuf> {
    let p = url.strip_prefix("file://")?;
    if crate::netpath::is_unc_file_url(url) {
        return None;
    }
    let mut out = Vec::new();
    let b = p.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| p.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let p = String::from_utf8(out).ok()?;
    // /C:/dir
    let drive = p.len() > 2 && p.as_bytes()[2] == b':';
    Some(std::path::PathBuf::from(if drive { &p[1..] } else { &p }))
}

fn start_check(app: &mut App, ctx: &egui::Context, index: usize, source: Source) {
    let revision = app.tabs[index].doc.revision();
    let dv = &mut app.data_view;
    let Some(l) = dv.fresh(revision) else {
        dv.refused = Some("The document has to be readable before it can be checked".into());
        return;
    };
    let (key, tree) = (l.key, l.tree.clone());
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    let finish = move |schema: Result<Schema, String>| {
        let result = schema.and_then(|s| {
            let local = s.base.as_deref().is_some_and(|b| b.starts_with("file:"));
            let found = schema::check(
                &tree,
                &s.text,
                s.base.as_deref(),
                fetcher(local),
                MAX_PROBLEMS,
            )?;
            Ok((s, found))
        });
        let _ = tx.send((key, result));
        ctx.request_repaint();
    };
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(move || {
        finish(match source {
            Source::Ready(s) => Ok(s),
            Source::File(p) => std::fs::read_to_string(&p)
                .map(|text| Schema {
                    name: p.display().to_string(),
                    text: text.into(),
                    base: Some(file_url(&std::path::absolute(&p).unwrap_or(p))),
                })
                .map_err(|e| format!("The schema can't be opened: {e}")),
            Source::Url(url) => download(&url)
                .map(|text| Schema {
                    name: url.clone(),
                    text: text.into(),
                    base: Some(url),
                })
                .map_err(|e| format!("The schema can't be downloaded: {e}")),
        });
    });
    #[cfg(target_arch = "wasm32")]
    match source {
        Source::Ready(s) => finish(Ok(s)),
        Source::File(_) => {}
        Source::Url(url) => wasm_bindgen_futures::spawn_local(async move {
            let text = fetch_text(&url).await;
            finish(text.map(|text| Schema {
                name: url.clone(),
                text: text.into(),
                base: Some(url),
            }));
        }),
    }
    dv.checking = Some(rx);
}

#[cfg(target_arch = "wasm32")]
async fn fetch_text(url: &str) -> Result<String, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window().ok_or("no window")?;
    let blocked = "The schema can't be downloaded (its site may not allow it)";
    let resp = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|_| blocked)?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| blocked)?;
    if !resp.ok() {
        return Err(format!(
            "The schema can't be downloaded: HTTP {}",
            resp.status()
        ));
    }
    let buf = resp.array_buffer().map_err(|_| blocked)?;
    let buf = JsFuture::from(buf).await.map_err(|_| blocked)?;
    String::from_utf8(js_sys::Uint8Array::new(&buf).to_vec())
        .map_err(|_| "The schema is not a text".into())
}

/// Takes in a finished check, and checks again after the document changed.
fn poll_check(app: &mut App, ctx: &egui::Context, index: usize) {
    let dv = &mut app.data_view;
    if let Some(rx) = &dv.checking {
        match rx.try_recv() {
            Ok((key, result)) => {
                dv.checking = None;
                match result {
                    Ok((schema, problems)) => {
                        let first = dv.schema.is_none();
                        dv.schema = Some(schema);
                        if dv.loaded.as_ref().is_some_and(|l| l.key == key) {
                            dv.problem_nodes = problems.iter().map(|p| p.node).collect();
                            dv.problems = problems;
                            dv.checked = Some(key);
                        }
                        if first {
                            dv.shown = Shown::Problems;
                        }
                    }
                    Err(e) => {
                        dv.refused = Some(e);
                        dv.schema = None;
                    }
                }
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => dv.checking = None,
        }
    }
    let revision = app.tabs[index].doc.revision();
    let stale = dv
        .fresh(revision)
        .is_some_and(|l| Some(l.key) != dv.checked);
    if let (Some(s), true) = (dv.schema.clone(), stale) {
        start_check(app, ctx, index, Source::Ready(s));
    }
}

/// Starts over when another document is shown.
fn enter(app: &mut App, index: usize) {
    let id = app.tabs[index].id;
    if app.data_view.tab != Some(id) {
        let query = std::mem::take(&mut app.data_view.query);
        app.data_view = DataView {
            tab: Some(id),
            query,
            ..Default::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_the_format() {
        assert_eq!(sniff(" {\"a\""), Some(Format::Json));
        assert_eq!(sniff("[1, 2]"), Some(Format::Json));
        assert_eq!(sniff("[section]\nkey"), None);
        assert_eq!(sniff("<?xml version"), Some(Format::Xml));
        assert_eq!(sniff("<a><b/></a>"), Some(Format::Xml));
        assert_eq!(sniff("<html><body>"), None);
        assert_eq!(sniff("---\na: 1"), Some(Format::Yaml));
        assert_eq!(sniff("plain text"), None);
        assert_eq!(sniff(""), None);
    }

    #[test]
    fn file_urls_come_back() {
        for (path, url) in [
            ("/dir/a b.json", "file:///dir/a%20b.json"),
            ("C:/dir/ä.json", "file:///C:/dir/%C3%A4.json"),
        ] {
            assert_eq!(file_url(std::path::Path::new(path)), url);
            assert_eq!(file_of(url), Some(std::path::PathBuf::from(path)));
        }
        assert_eq!(file_of("file://server/share/a.json"), None);
    }

    #[test]
    fn commands_are_in_the_menus() {
        for (_, id) in MENU.iter().filter(|(_, id)| *id != 0) {
            assert!(handles(*id));
        }
        assert_eq!(palette_entries().len(), 10);
    }
}
