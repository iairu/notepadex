//! Beyond Notepad++: Search > Structural Search and Replace, which finds
//! code by its syntax instead of its text, as ast-grep does
//! ([`nex_syntax::structural`] has the patterns).
//!
//! The window searches the document, its selection, all open documents or
//! a folder, lists what it found, and with "Replace with" shows each change
//! before it is made: only the ticked ones are. Open documents are changed
//! in the editor (one undo step each, not saved), other files on disk. All
//! of it is undone together, like Replace in Files ([`crate::replace_files`]).

use crate::app::App;
use crate::find::to_chars;
use crate::hits::{FileHits, Hit};
use crate::motion::UiExt as _;
use crate::replace_files::{edit_file, edit_tab};
use egui::{Align2, Color32, FontId, Sense, Ui};
use fancy_regex::Regex;
use nex_syntax::structural::{edits, Edit, Match, Pattern, Template};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const TITLE: &str = "Structural Search and Replace";
pub const CMD_STRUCTURAL: i32 = 917_300;

/// Matches listed at most.
const MAX_MATCHES: usize = 10_000;
/// Larger files are not searched.
const MAX_BYTES: usize = 5 * 1024 * 1024;
/// Lines shown of the code before and after a change.
const MAX_LINES: usize = 12;
/// Typing pauses this long before the documents are searched (seconds).
const PAUSE: f64 = 0.25;

pub fn handles(id: i32) -> bool {
    id == CMD_STRUCTURAL
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    std::iter::once((format!("Search: {TITLE}"), CMD_STRUCTURAL))
}

/// Where to search.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    Document,
    Selection,
    Open,
    Folder,
}

impl Scope {
    const ALL: [Scope; 4] = [
        Scope::Document,
        Scope::Selection,
        Scope::Open,
        Scope::Folder,
    ];

    fn name(self) -> &'static str {
        match self {
            Scope::Document => "Current document",
            Scope::Selection => "Selection",
            Scope::Open => "All open documents",
            Scope::Folder => "Folder",
        }
    }
}

/// What the window is filled in with.
#[derive(Debug, Clone, Default, PartialEq)]
struct Query {
    pattern: String,
    conditions: String,
    /// The grammar chosen; none: the document's.
    grammar: Option<String>,
    scope: Scope,
    /// The folder searched, and the names of its files (`*.js !*.min.js`).
    folder: String,
    filters: String,
}

/// A text to search.
struct Target {
    name: String,
    path: Option<PathBuf>,
    tab: Option<u64>,
    /// None: it is read from the disk.
    text: Option<String>,
    grammar: String,
    /// Only matches within these bytes.
    within: Option<Range<usize>>,
}

struct Job {
    query: Query,
    /// The grammars searched, the asked one first, and their parsers.
    parsers: Vec<(String, nex_syntax::structural::Parser)>,
    targets: Vec<Target>,
    /// The folder to list, and the documents open from it.
    folder: Option<PathBuf>,
    stop: Arc<AtomicBool>,
}

/// A file with matches.
struct FileResult {
    name: String,
    path: Option<PathBuf>,
    tab: Option<u64>,
    text: String,
    grammar: String,
    matches: Vec<Match>,
    /// The changes, when replacing.
    edits: Vec<Edit>,
    /// Edits (or matches) that are not to be made, by their number.
    unticked: HashSet<usize>,
    collapsed: bool,
}

#[derive(Default)]
struct Results {
    files: Vec<FileResult>,
    patterns: HashMap<String, Pattern>,
    searched: usize,
    /// There were more than [`MAX_MATCHES`].
    cut: bool,
    given_up: usize,
    /// What the replacement last could not be, or was made for.
    template: Option<Result<String, String>>,
    lines: Vec<Line>,
}

/// A line of the list.
enum Line {
    File(usize),
    /// A line of a match or change: file, its number there, which line it
    /// is (0: with the box and the line number), and what it shows.
    Code {
        file: usize,
        item: usize,
        first: bool,
        number: usize,
        kind: Kind,
        text: String,
        /// Chars of `text` that matched.
        mark: Option<(usize, usize)>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Found,
    Before,
    After,
}

/// A search on its thread: where its results come from, and what stops it.
#[cfg(not(target_arch = "wasm32"))]
type Running = (
    std::sync::mpsc::Receiver<Result<Results, String>>,
    Arc<AtomicBool>,
);

#[derive(Default)]
pub struct Structural {
    open: bool,
    /// It is in front, so it has the keys.
    on_top: bool,
    /// Ctrl+Enter was pressed in it.
    find_now: bool,
    focus: bool,
    help: bool,
    query: Query,
    replacing: bool,
    with: String,
    results: Results,
    error: Option<String>,
    /// What was last done, until something is changed.
    done: Option<String>,
    /// That replacement, to be undone in [`crate::replace_files`].
    step: Option<u64>,
    /// The query and documents of the results, or of the search under way.
    searched: Option<(Query, u64)>,
    /// The query and documents last seen, and since when.
    seen: Option<(Query, u64, f64)>,
    #[cfg(not(target_arch = "wasm32"))]
    running: Option<Running>,
}

pub fn run(app: &mut App) {
    let doc = app.doc();
    let selected = (!doc.sel.is_empty())
        .then(|| doc.selected_text())
        .filter(|t| t.len() < 2000);
    let folder = default_folder(app);
    let s = &mut app.structural;
    if let Some(t) = selected {
        s.query.pattern = unindented(t.trim());
    }
    if s.query.folder.is_empty() {
        s.query.folder = folder;
    }
    if s.query.filters.is_empty() {
        s.query.filters = "*.*".into();
    }
    s.open = true;
    s.focus = true;
}

/// Code cut out of a document: its later lines without the indentation
/// they all have.
fn unindented(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let indent = text
        .lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    text.split('\n')
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                l
            } else {
                l.get(indent..).unwrap_or("")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn default_folder(app: &mut App) -> String {
    let path = app.doc().path.clone();
    crate::tasks::project_root(app, path.as_deref())
        .or_else(|| app.panels.folders.first().cloned())
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

// ----- the conditions -------------------------------------------------------

/// A line of "Where": `$NAME ~ regex`, `$NAME !~ regex`, `$NAME is kind`.
struct Condition {
    name: String,
    test: Test,
}

enum Test {
    Is(String),
    Regex(Regex, bool),
}

fn conditions(text: &str) -> Result<Vec<Condition>, String> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let wrong = || format!("\"{line}\": write $NAME ~ regex, $NAME !~ regex or $NAME is kind");
        let (name, rest) = line.split_once(char::is_whitespace).ok_or_else(wrong)?;
        let (op, value) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or_else(wrong)?;
        let value = value.trim();
        let test = match op {
            "is" => Test::Is(value.to_string()),
            "~" | "!~" => Test::Regex(
                Regex::new(value).map_err(|e| format!("\"{value}\": {e}"))?,
                op == "~",
            ),
            _ => return Err(wrong()),
        };
        if !name.starts_with('$') {
            return Err(wrong());
        }
        out.push(Condition {
            name: name.trim_start_matches('$').to_string(),
            test,
        });
    }
    Ok(out)
}

fn holds(c: &Condition, m: &Match, text: &str) -> bool {
    let Some(capture) = m.captures.iter().find(|x| x.name == c.name) else {
        return false;
    };
    let code = capture.range.clone().map_or("", |r| &text[r]);
    match &c.test {
        Test::Is(kind) => capture.kind == *kind,
        Test::Regex(re, yes) => re.is_match(code).unwrap_or(false) == *yes,
    }
}

// ----- the search -----------------------------------------------------------

/// The grammar of a language, as [`nex_syntax::Registry::parser_of`] knows
/// it.
fn grammar_of(lang: &nex_core::Language, file: Option<&str>) -> Option<String> {
    if let Some(name) = lang.name.strip_prefix("ext:") {
        return Some(name.to_lowercase());
    }
    nex_syntax::grammars::for_npp_language(lang, file).map(|g| g.name.to_string())
}

fn grammar_of_tab(app: &App, index: usize) -> Option<String> {
    let tab = &app.tabs[index];
    let file = tab
        .doc
        .path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());
    grammar_of(crate::lsp::language_of(app, index), file)
}

/// The name of a grammar for the user.
fn title(grammar: &str) -> String {
    match crate::formatters::zed_language(grammar) {
        "" => {
            let mut c = grammar.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default()
        }
        t => t.to_string(),
    }
}

/// The grammars to pick from, by name. Those of parts of documents are
/// not among them.
fn choices() -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &str)> = nex_syntax::grammars::all()
        .map(|g| g.name)
        .filter(|n| {
            ![
                "jsdoc",
                "regex",
                "markdown",
                "markdown-inline",
                "php_only",
                "diff",
            ]
            .contains(n)
        })
        .map(|n| (title(n), n))
        .collect();
    out.sort_by_key(|(t, _)| t.to_lowercase());
    out
}

fn job(app: &mut App, query: &Query) -> Result<Job, String> {
    let active = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let grammar = match &query.grammar {
        Some(g) => g.clone(),
        None => grammar_of_tab(app, active).ok_or(
            "The language of this document has no grammar to search with: pick a language",
        )?,
    };
    let mut parsers = Vec::new();
    for g in nex_syntax::grammars::family(&grammar) {
        if let Some((_, parser)) = app.syntax.parser_of(&g) {
            parsers.push((g, parser));
        }
    }
    if parsers.first().is_none_or(|(g, _)| *g != grammar) {
        return Err(format!("There is no grammar for {} here", title(&grammar)));
    }
    let known = |g: &str| parsers.iter().any(|(p, _)| p == g);
    let mut targets = Vec::new();
    for i in 0..app.tabs.len() {
        let tab = &app.tabs[i];
        let one = matches!(query.scope, Scope::Document | Scope::Selection);
        if tab.split.shadow || (one && i != active) || tab.doc.len_bytes() > MAX_BYTES {
            continue;
        }
        let own = grammar_of_tab(app, i);
        // a language that was picked is the current document's, whatever
        // that is
        let grammar = match own {
            Some(g) if known(&g) => g,
            _ if one => grammar.clone(),
            _ => continue,
        };
        let text = tab.doc.text();
        let within = (query.scope == Scope::Selection).then(|| {
            let sel = app.tabs[app.active.min(app.tabs.len() - 1)].doc.sel;
            crate::find::to_byte(&text, sel.start())..crate::find::to_byte(&text, sel.end())
        });
        targets.push(Target {
            name: tab.full_name(),
            path: tab.doc.path.clone(),
            tab: Some(tab.id),
            text: Some(text),
            grammar,
            within,
        });
    }
    let folder = if query.scope == Scope::Folder {
        let dir = PathBuf::from(query.folder.trim());
        if nex_core::ssh::locate(&dir).is_some() {
            return Err("Folders on a server are not searched by structure yet".into());
        }
        crate::drives::check(&dir)?;
        if !dir.is_dir() {
            return Err("Choose a folder to search".into());
        }
        Some(dir)
    } else {
        None
    };
    Ok(Job {
        query: query.clone(),
        parsers,
        targets,
        folder,
        stop: Arc::default(),
    })
}

/// The files of the folder to search: documents open from it as they are in
/// the editor, the others from the disk.
#[cfg(not(target_arch = "wasm32"))]
fn folder_targets(
    dir: &std::path::Path,
    filters: &str,
    known: &dyn Fn(&str) -> bool,
    open: Vec<Target>,
) -> Vec<Target> {
    let filters = crate::find_ops::Filters::parse(filters);
    let mut open: HashMap<PathBuf, Target> = open
        .into_iter()
        .filter_map(|t| Some((t.path.clone()?, t)))
        .collect();
    let mut out = Vec::new();
    for f in crate::file_finder::list_all(&[dir.to_path_buf()]) {
        let name = f
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let in_folder = f
            .path
            .strip_prefix(dir)
            .ok()
            .and_then(|r| r.parent())
            .is_none_or(|p| {
                p.components()
                    .all(|c| filters.folder(&c.as_os_str().to_string_lossy(), true))
            });
        if !in_folder || !filters.file(&name) {
            continue;
        }
        // tabs hold canonical paths
        let real = nex_core::fs::canonicalize(&f.path)
            .map(|p| nex_core::wsl::normalize(&p))
            .unwrap_or_else(|_| f.path.clone());
        if let Some(t) = open.remove(&real) {
            out.push(t);
            continue;
        }
        let Some(grammar) = grammar_of(nex_core::lang::detect(&f.path), Some(&name)) else {
            continue;
        };
        if known(&grammar) {
            out.push(Target {
                name: real.display().to_string(),
                path: Some(real),
                tab: None,
                text: None,
                grammar,
                within: None,
            });
        }
    }
    out
}

fn search(mut job: Job) -> Result<Results, String> {
    let conditions = conditions(&job.query.conditions)?;
    let mut out = Results::default();
    let mut first_error = None;
    for (g, parser) in &mut job.parsers {
        match Pattern::compile(parser, g, &job.query.pattern) {
            Ok(p) => {
                out.patterns.insert(g.to_string(), p);
            }
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    let Some(any) = out.patterns.values().next() else {
        return Err(first_error.unwrap_or_default());
    };
    for c in &conditions {
        if !any.vars().iter().any(|(n, _)| *n == c.name) {
            return Err(format!("Where: ${} is not in the pattern", c.name));
        }
    }
    let mut targets = std::mem::take(&mut job.targets);
    if let Some(dir) = &job.folder {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let known = |g: &str| out.patterns.contains_key(g);
            targets = folder_targets(dir, &job.query.filters, &known, targets);
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = dir;
            targets.clear();
        }
    }
    let mut total = 0;
    for t in targets {
        if job.stop.load(Ordering::Relaxed) || out.cut {
            break;
        }
        let Some(pattern) = out.patterns.get(&t.grammar) else {
            continue;
        };
        let text = match t.text {
            Some(text) => text,
            None => match t.path.as_deref().and_then(read) {
                Some((text, _)) => text,
                None => continue,
            },
        };
        out.searched += 1;
        if !pattern.may_match(&text) {
            continue;
        }
        let Some((_, parser)) = job.parsers.iter_mut().find(|(g, _)| *g == t.grammar) else {
            continue;
        };
        let mut found = pattern.find(parser, &text);
        out.given_up += found.given_up;
        found.matches.retain(|m| {
            t.within
                .as_ref()
                .is_none_or(|w| w.start <= m.range.start && m.range.end <= w.end)
                && conditions.iter().all(|c| holds(c, m, &text))
        });
        if total + found.matches.len() > MAX_MATCHES {
            found.matches.truncate(MAX_MATCHES - total);
            out.cut = true;
        }
        total += found.matches.len();
        if !found.matches.is_empty() {
            out.files.push(FileResult {
                name: t.name,
                path: t.path,
                tab: t.tab,
                text,
                grammar: t.grammar,
                matches: found.matches,
                edits: Vec::new(),
                unticked: HashSet::new(),
                collapsed: false,
            });
        }
    }
    Ok(out)
}

/// The text and encoding of a file, unless it is binary, encrypted, too
/// large or broken UTF-16, which would lose bytes when it is changed.
fn read(path: &std::path::Path) -> Option<(String, nex_core::Encoding)> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if nex_core::is_binary(&bytes)
        || nex_core::age::is_encrypted(&bytes)
        || crate::find_ops::is_broken_utf16(&bytes)
    {
        return None;
    }
    Some(nex_core::decode(&bytes))
}

fn eol_of(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        None if text.contains('\r') => "\r",
        _ => "\n",
    }
}

// ----- the list -------------------------------------------------------------

/// The whole lines that `range` is on.
fn lines_around(text: &str, range: &Range<usize>) -> Range<usize> {
    let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    // a change that takes the line end with it ends on the line before
    let last = if range.end > range.start && text[..range.end].ends_with('\n') {
        range.end - 1
    } else {
        range.end
    };
    let end = text[last..].find('\n').map_or(text.len(), |i| last + i);
    start..end
}

impl Results {
    /// Makes the changes for a replacement anew; none: only finding.
    fn set_replacement(&mut self, with: Option<&str>) {
        self.template = None;
        for f in &mut self.files {
            f.edits.clear();
            let Some(with) = with else { continue };
            match Template::new(with, &self.patterns[&f.grammar]) {
                Ok(t) => {
                    f.edits = edits(&f.text, &f.matches, &t, eol_of(&f.text));
                    self.template = Some(Ok(with.to_string()));
                }
                Err(e) => {
                    self.template = Some(Err(e));
                    break;
                }
            }
        }
        self.list();
    }

    fn replacing(&self) -> bool {
        matches!(self.template, Some(Ok(_)))
    }

    /// The lines of the list.
    fn list(&mut self) {
        let mut out = Vec::new();
        let replacing = self.replacing();
        for (file, f) in self.files.iter().enumerate() {
            out.push(Line::File(file));
            if f.collapsed {
                continue;
            }
            let ranges: Vec<Range<usize>> = if replacing {
                f.edits.iter().map(|e| e.range.clone()).collect()
            } else {
                f.matches.iter().map(|m| m.range.clone()).collect()
            };
            let (mut at, mut number) = (0, 1);
            for (item, range) in ranges.iter().enumerate() {
                let whole = lines_around(&f.text, range);
                number += f.text[at.min(whole.start)..whole.start]
                    .matches('\n')
                    .count();
                at = at.max(whole.start);
                let mut push = |code: &str, kind: Kind, mark: Option<(usize, usize)>| {
                    let count = code.split('\n').count();
                    for (i, l) in code.split('\n').enumerate() {
                        let cut = i + 1 == MAX_LINES && count > MAX_LINES;
                        out.push(Line::Code {
                            file,
                            item,
                            first: i == 0 && kind != Kind::After,
                            number: number + i,
                            kind,
                            text: if cut {
                                crate::said!("… {} more lines", count - i)
                            } else {
                                l.trim_end_matches('\r').replace('\t', "    ")
                            },
                            mark: mark.filter(|_| i == 0),
                        });
                        if cut {
                            break;
                        }
                    }
                };
                let before = &f.text[whole.clone()];
                if replacing {
                    let new = &f.edits[item].text;
                    push(before, Kind::Before, None);
                    let after = format!(
                        "{}{new}{}",
                        &f.text[whole.start..range.start],
                        f.text.get(range.end..whole.end).unwrap_or("")
                    );
                    if !(new.is_empty() && after.trim().is_empty()) {
                        push(&after, Kind::After, None);
                    }
                } else {
                    let line_end = before.find('\n').map_or(whole.end, |i| whole.start + i);
                    let chars = |a: usize, b: usize| {
                        f.text[a..b]
                            .chars()
                            .map(|c| if c == '\t' { 4 } else { 1 })
                            .sum::<usize>()
                    };
                    let a = chars(whole.start, range.start);
                    let b = a + chars(range.start, range.end.min(line_end));
                    push(&f.text[whole.start..line_end], Kind::Found, Some((a, b)));
                }
            }
        }
        self.lines = out;
    }

    fn matches(&self) -> usize {
        self.files.iter().map(|f| f.matches.len()).sum()
    }

    /// Changes that are ticked, the matches they replace, and their files.
    fn ticked(&self) -> (usize, usize) {
        let mut n = 0;
        let mut files = 0;
        for f in &self.files {
            let m: usize = f
                .edits
                .iter()
                .enumerate()
                .filter(|(i, _)| !f.unticked.contains(i))
                .map(|(_, e)| e.count)
                .sum();
            n += m;
            files += usize::from(m > 0);
        }
        (n, files)
    }
}

/// The ticked changes.
fn chosen(f: &FileResult) -> Vec<(Range<usize>, String)> {
    f.edits
        .iter()
        .enumerate()
        .filter(|(i, _)| !f.unticked.contains(i))
        .map(|(_, e)| (e.range.clone(), e.text.clone()))
        .collect()
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

// ----- replacing ------------------------------------------------------------

fn replace_ticked(app: &mut App, ctx: &egui::Context) {
    if app.replace_files.changing() {
        app.notify(ctx, "Files are still being changed: try again in a moment");
        return;
    }
    let results = std::mem::take(&mut app.structural.results);
    let pattern = one_line(&app.structural.query.pattern);
    let log = crate::replace_files::structural_log(app, &pattern);
    let (mut matches, mut on_disk) = (0, 0);
    let mut undo = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for f in &results.files {
        let edits = chosen(f);
        if edits.is_empty() {
            continue;
        }
        // a document opened since the search is changed in the editor
        let tab = app.tabs.iter_mut().find(|t| {
            !t.split.shadow && (Some(t.id) == f.tab || (f.path.is_some() && t.doc.path == f.path))
        });
        let done = match (tab, &f.path) {
            (Some(tab), _) => edit_tab(tab, f.name.clone(), |text| {
                if text == f.text {
                    Ok(edits)
                } else {
                    Err("it was changed since the search".into())
                }
            })
            .map(|u| u.kept_in(&log)),
            (None, Some(path)) if f.tab.is_none() => {
                let r = edit_file(path, &f.name, &f.text, &edits, Some(&log));
                on_disk += usize::from(r.is_ok());
                r
            }
            _ => Err(crate::native_lang::ui("it was closed").into_owned()),
        };
        match done {
            Ok(u) => {
                matches += f
                    .edits
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !f.unticked.contains(i))
                    .map(|(_, e)| e.count)
                    .sum::<usize>();
                undo.push(u);
            }
            Err(e) => skipped.push(format!("{}: {e}", f.name)),
        }
    }
    let files = undo.len();
    let mut text = crate::said!(
        "Replaced {} in {}",
        plural(matches, "match", "matches"),
        plural(files, "file", "files")
    );
    if on_disk > 0 && on_disk < files {
        text += &format!(" ({on_disk} on disk, the open ones are not saved yet)");
    } else if files > on_disk {
        text += " (not saved yet)";
    }
    if let Some(first) = skipped.first() {
        text += &format!(
            ". Left out {}: {first}",
            plural(skipped.len(), "file", "files")
        );
    }
    let step = (files > 0).then(|| {
        let (id, not_kept) = app.replace_files.keep_structural(pattern, undo, log);
        text += &not_kept;
        id
    });
    let s = &mut app.structural;
    s.done = Some(text);
    s.step = step;
    s.searched = None;
    s.seen = None;
}

/// A pattern as it is named in a line of text.
fn one_line(pattern: &str) -> String {
    pattern.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The matches in the Search results window, where F4 goes through them.
fn show_in_results(app: &mut App) {
    let r = &app.structural.results;
    let files: Vec<FileHits> = r
        .files
        .iter()
        .map(|f| FileHits {
            name: f.name.clone(),
            path: f.path.clone(),
            tab: f.tab,
            hits: f.matches.iter().map(|m| hit(&f.text, &m.range)).collect(),
            collapsed: false,
            notes: Vec::new(),
        })
        .collect();
    let pattern = one_line(&app.structural.query.pattern);
    let title = format!(
        "Structural search \"{pattern}\" ({} in {} of {} searched)",
        plural(r.matches(), "hit", "hits"),
        plural(files.len(), "file", "files"),
        r.searched
    );
    crate::find_ops::show_results(app, title, files);
}

fn hit(text: &str, range: &Range<usize>) -> Hit {
    let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let line = text[start..end].trim_end_matches('\r');
    let end = start + line.len();
    let chars = |b: usize| text[start..b.clamp(start, end)].chars().count();
    Hit {
        line: text[..start].matches('\n').count(),
        cols: (chars(range.start), chars(range.end)),
        text: line.into(),
        more: Vec::new(),
    }
}

/// Selects a match in the editor, opening its file.
fn go_to(app: &mut App, file: usize, item: usize) {
    let r = &app.structural.results;
    let Some(f) = r.files.get(file) else { return };
    let m = match r.replacing() {
        true => f.edits.get(item).and_then(|e| f.matches.get(e.index)),
        false => f.matches.get(item),
    };
    let Some(m) = m else { return };
    let at = to_chars(&f.text, &[m.range.start, m.range.end]);
    let path = f.path.clone();
    let open = f
        .tab
        .and_then(|id| app.tabs.iter().position(|t| t.id == id))
        .or_else(|| {
            let i = app.tabs.iter().position(|t| t.doc.path == path)?;
            path.as_ref().map(|_| i)
        });
    let select = move |app: &mut App| {
        let tab = app.tab();
        let len = tab.doc.len_chars();
        tab.doc.select(at[0].min(len), at[1].min(len));
        tab.view.reveal_caret = true;
    };
    match (open, path) {
        (Some(i), _) => {
            app.activate(i);
            select(app);
        }
        (None, Some(p)) => app.open_path_then(&p, select),
        _ => {}
    }
}

// ----- the window -----------------------------------------------------------

/// The state of the documents that a search of `scope` depends on.
fn stamp(app: &App, scope: Scope) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let active = &app.tabs[app.active.min(app.tabs.len() - 1)];
    match scope {
        Scope::Folder => {}
        Scope::Open => {
            for t in app.tabs.iter().filter(|t| !t.split.shadow) {
                (t.id, t.doc.revision()).hash(&mut h);
            }
            active.id.hash(&mut h);
        }
        Scope::Document | Scope::Selection => {
            let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
            (active.id, app.tabs[i].doc.revision()).hash(&mut h);
            if scope == Scope::Selection {
                (active.doc.sel.start(), active.doc.sel.end()).hash(&mut h);
            }
        }
    }
    h.finish()
}

fn start(app: &mut App, ctx: &egui::Context) {
    let query = app.structural.query.clone();
    let stamp = stamp(app, query.scope);
    stop(app);
    let made = job(app, &query);
    let s = &mut app.structural;
    s.searched = Some((query, stamp));
    match made {
        Err(e) => finish(s, Err(e)),
        #[cfg(target_arch = "wasm32")]
        Ok(job) => {
            let _ = ctx;
            finish(s, search(job));
        }
        #[cfg(not(target_arch = "wasm32"))]
        Ok(job) => {
            if s.replacing {
                crate::undo_log::warm_up();
            }
            let (tx, rx) = std::sync::mpsc::channel();
            s.running = Some((rx, job.stop.clone()));
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(search(job));
                ctx.request_repaint();
            });
        }
    }
}

/// Gives up the search under way.
fn stop(app: &mut App) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((_, stop)) = app.structural.running.take() {
        stop.store(true, Ordering::Relaxed);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = app;
}

fn finish(s: &mut Structural, found: Result<Results, String>) {
    s.error = None;
    s.results = found.unwrap_or_else(|e| {
        s.error = Some(e);
        Results::default()
    });
    let with = s.replacing.then_some(s.with.as_str());
    s.results.set_replacement(with);
}

/// Searches when the window was filled in or the documents were changed: at
/// once when they were a moment ago, a folder only when asked to.
fn follow(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((rx, _)) = &app.structural.running {
        use std::sync::mpsc::TryRecvError;
        let found = match rx.try_recv() {
            Ok(found) => Some(found),
            Err(TryRecvError::Disconnected) => {
                Some(Err(crate::native_lang::ui("The search failed").into_owned()))
            }
            Err(TryRecvError::Empty) => None,
        };
        if let Some(found) = found {
            app.structural.running = None;
            finish(&mut app.structural, found);
        }
    }
    let now = ctx.input(|i| i.time);
    let stamp = stamp(app, app.structural.query.scope);
    let s = &mut app.structural;
    let is = |q: &Query, st: u64| *q == s.query && st == stamp;
    if s.searched.as_ref().is_some_and(|(q, st)| is(q, *st)) {
        return;
    }
    let since = match &s.seen {
        Some((q, st, t)) if is(q, *st) => *t,
        _ => {
            s.seen = Some((s.query.clone(), stamp, now));
            now
        }
    };
    if s.query.pattern.trim().is_empty() {
        s.results = Results::default();
        s.error = None;
        return;
    }
    if s.query.scope == Scope::Folder {
        // results of something else would be misleading
        if s.searched.is_some() {
            stop(app);
            let s = &mut app.structural;
            s.searched = None;
            s.results = Results::default();
            s.error = None;
        }
        return;
    }
    if now - since < PAUSE {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(PAUSE - (now - since)));
        return;
    }
    start(app, ctx);
}

enum Act {
    Search,
    Replace,
    Undo,
    Show,
    GoTo(usize, usize),
    Relist,
}

/// Ctrl+Enter in the window finds; taken before the shortcuts, where it
/// completes a word.
pub fn keys(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.structural;
    if s.open && s.on_top {
        s.find_now = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
    }
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.structural.open {
        return;
    }
    follow(app, ctx);
    let mut s = std::mem::take(&mut app.structural);
    if s.step.is_some_and(|id| !app.replace_files.remembers(id)) {
        // it was undone
        s.step = None;
        s.done = None;
    }
    let undo = s.step.is_some_and(|id| app.replace_files.undoes(id));
    let before = (s.query.clone(), s.replacing, s.with.clone());
    let language = {
        let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
        grammar_of_tab(app, i)
    };
    let mut open = true;
    let mut act = None;
    let look = Look {
        font: app.settings.font_style.font(
            ctx.global_style().text_styles[&egui::TextStyle::Body].size,
            false,
        ),
        dark: app.theme.is_dark(),
        dim: app.theme.dim_text,
        text: app.theme.text,
        accent: app.theme.accent,
    };
    let shown = egui::Window::new(TITLE)
        .id(egui::Id::unique("structural_search"))
        .open(&mut open)
        .collapsible(false)
        .default_pos([120.0, 120.0])
        .default_size([680.0, 520.0])
        .min_width(480.0)
        .min_height(320.0)
        .show(ctx, |ui| {
            window(ui, &mut s, language.as_deref(), undo, &look, &mut act)
        });
    s.on_top = shown.is_some_and(|w| ctx.top_layer_id() == Some(w.response.layer_id));
    if s.on_top && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        open = false;
    }
    if (s.query.clone(), s.replacing, s.with.clone()) != before {
        s.done = None;
        if s.query == before.0 {
            let with = s.replacing.then_some(s.with.as_str());
            s.results.set_replacement(with);
        }
    }
    s.open = open;
    app.structural = s;
    if !open {
        stop(app);
        app.structural.searched = None;
        app.structural.results = Results::default();
        app.tab().view.focus = true;
        return;
    }
    app.structural.find_now = false;
    match act {
        Some(Act::Search) => start(app, ctx),
        Some(Act::Replace) => replace_ticked(app, ctx),
        Some(Act::Undo) => crate::replace_files::run(app, ctx, crate::replace_files::CMD_UNDO),
        Some(Act::Show) => show_in_results(app),
        Some(Act::GoTo(f, i)) => go_to(app, f, i),
        Some(Act::Relist) => app.structural.results.list(),
        None => {}
    }
}

struct Look {
    font: FontId,
    dark: bool,
    dim: Color32,
    text: Color32,
    accent: Color32,
}

const HELP: &[(&str, &str)] = &[
    ("$NAME", "any one expression, name or statement"),
    ("$$$NAME", "any number of them, or none"),
    ("$$NAME", "any one, operators too: $A $$OP $B"),
    ("$_", "any one, each time another"),
    ("\\$NAME", "the text $NAME itself"),
];

fn window(
    ui: &mut Ui,
    s: &mut Structural,
    language: Option<&str>,
    undo: bool,
    look: &Look,
    act: &mut Option<Act>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Language:");
        let own = match language {
            Some(g) => crate::said!("{} (this document)", title(g)),
            None => crate::native_lang::ui("This document's").into_owned(),
        };
        let chosen = s.query.grammar.as_deref().map_or(own.clone(), title);
        let r = egui::ComboBox::from_id_salt("structural-language")
            .selected_text(chosen)
            .width(180.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut s.query.grammar, None, own);
                for (title, g) in choices() {
                    ui.selectable_value(&mut s.query.grammar, Some(g.to_string()), title);
                }
            });
        crate::a11y::rename(&r.response, "Language");
        ui.add_space(8.0);
        ui.label("Search in:");
        let r = egui::ComboBox::from_id_salt("structural-scope")
            .selected_text(s.query.scope.name())
            .width(150.0)
            .show_ui(ui, |ui| {
                for scope in Scope::ALL {
                    if scope != Scope::Folder || !crate::platform::IS_WEB {
                        ui.selectable_value(&mut s.query.scope, scope, scope.name());
                    }
                }
            });
        crate::a11y::rename(&r.response, "Search in");
        ui.toggle_value(&mut s.help, "Pattern help");
    });
    if s.query.scope == Scope::Folder {
        ui.horizontal(|ui| {
            ui.label("Folder:");
            let width = (ui.available_width() - 230.0).max(120.0);
            let r = ui.add(egui::TextEdit::singleline(&mut s.query.folder).desired_width(width));
            crate::a11y::rename(&r, "Folder");
            if ui.button("…").on_hover_text("Choose a folder").clicked() {
                if let Some(p) = pick_folder() {
                    s.query.folder = p.display().to_string();
                }
            }
            ui.label("Files:");
            let r = ui
                .add(egui::TextEdit::singleline(&mut s.query.filters).desired_width(130.0))
                .on_hover_text("Names of files, as in Find in Files: *.ts !*.test.ts !\\vendor");
            crate::a11y::rename(&r, "Files");
        });
    }
    if s.help {
        egui::Grid::new("structural-help")
            .num_columns(2)
            .show(ui, |ui| {
                for (code, what) in HELP {
                    ui.label(egui::RichText::new(*code).font(look.font.clone()));
                    ui.label(*what);
                    ui.end_row();
                }
            });
        ui.label("A name used twice is the same code both times. Spaces, line breaks and comments do not matter.");
        ui.separator();
    }
    ui.label("Find code like:");
    let field = |ui: &mut Ui, name: &str, text: &mut String, hint: &str, rows: usize| {
        let r = egui::ScrollArea::vertical()
            .id_salt(name)
            .max_height(110.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(text)
                        .font(look.font.clone())
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(rows)
                        .hint_text(hint),
                )
            })
            .inner;
        crate::a11y::rename(&r, name);
        r
    };
    let r = field(
        ui,
        "Find code like",
        &mut s.query.pattern,
        "foo($A, $$$REST)",
        2,
    );
    if std::mem::take(&mut s.focus) {
        r.request_focus();
    }
    ui.checkbox(&mut s.replacing, "Replace with:");
    if s.replacing {
        field(ui, "Replace with", &mut s.with, "bar($$$REST, $A)", 2);
    }
    ui.collapsing("Only where", |ui| {
        field(ui, "Only where", &mut s.query.conditions, "$A ~ ^get", 1);
        ui.weak("One on each line: $A ~ regex, $A !~ regex, $A is identifier");
    });

    #[cfg(not(target_arch = "wasm32"))]
    let running = s.running.is_some();
    #[cfg(target_arch = "wasm32")]
    let running = false;
    ui.horizontal_wrapped(|ui| {
        if s.query.scope == Scope::Folder {
            let ready = !s.query.pattern.trim().is_empty() && !running;
            let find = ui
                .add_enabled(ready, egui::Button::new("Find All"))
                .on_hover_text(crate::shortcuts::shown("Ctrl+Enter"));
            if find.clicked() || (ready && s.find_now) {
                *act = Some(Act::Search);
            }
        }
        let some = !s.results.files.is_empty() && !running;
        if ui
            .add_enabled(some, egui::Button::new("Show in Search Results"))
            .on_hover_text("List them in the Search results panel, where F4 goes to the next one")
            .clicked()
        {
            *act = Some(Act::Show);
        }
        if s.replacing {
            let (n, files) = s.results.ticked();
            let button = egui::Button::new(match n {
                0 => crate::native_lang::ui("Replace").into_owned(),
                n => crate::said!(
                    "Replace {} in {}",
                    plural(n, "match", "matches"),
                    plural(files, "file", "files")
                ),
            });
            if ui
                .add_enabled(n > 0 && !running, button)
                .on_hover_text("Make the ticked changes")
                .clicked()
            {
                *act = Some(Act::Replace);
            }
        }
        if undo && s.done.is_some() {
            let r = ui.button("Undo").on_hover_text(
                "Take back the replacement in all its files. Also: Search > Undo Structural Replace",
            );
            if r.clicked() {
                *act = Some(Act::Undo);
            }
        }
        if running {
            ui.busy();
        }
    });
    let on_disk = |f: &FileResult| f.tab.is_none() && f.unticked.len() < f.edits.len();
    if s.replacing && s.done.is_none() && s.results.files.iter().any(on_disk) {
        let text = "Files that are not open are saved at once. You can undo this until NotepadEX is closed.";
        ui.add(egui::Label::new(egui::RichText::new(text).weak()).wrap());
    }
    let wrong = s.error.as_ref().or(match &s.results.template {
        Some(Err(e)) => Some(e),
        _ => None,
    });
    if let Some(e) = wrong {
        ui.colored_label(ui.visuals().error_fg_color, e);
    } else if let Some(done) = &s.done {
        ui.label(done);
    } else if s.searched.is_some() && !running {
        let r = &s.results;
        let mut text = crate::said!(
            "{} in {} ({} searched)",
            plural(r.matches(), "match", "matches"),
            plural(r.files.len(), "file", "files"),
            r.searched
        );
        if r.cut {
            text += &format!(". Only the first {MAX_MATCHES} are listed");
        }
        if r.given_up > 0 {
            text += &format!(
                ". {} took too long to compare",
                plural(r.given_up, "place", "places")
            );
        }
        crate::a11y::announce_change(ui.ctx(), "structural", &text);
        ui.label(text);
    }
    ui.separator();
    list_ui(ui, &mut s.results, look, act);
}

fn pick_folder() -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        rfd::FileDialog::new()
            .set_title("Folder to search")
            .pick_folder()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

fn list_ui(ui: &mut Ui, r: &mut Results, look: &Look, act: &mut Option<Act>) {
    let replacing = r.replacing();
    let height = ui.fonts_mut(|f| f.row_height(&look.font)).max(16.0) + 2.0;
    let digits = |n: usize| n.to_string().len().max(3);
    let widest = r.lines.iter().map(|l| match l {
        Line::Code { number, .. } => digits(*number),
        Line::File(_) => 3,
    });
    let char_width = ui.fonts_mut(|f| f.glyph_width(&look.font, '0'));
    let gutter = 26.0 + char_width * (widest.max().unwrap_or(3) + 1) as f32;
    let tint = |kind| {
        let (r, g, b, a) = match (kind, look.dark) {
            (Kind::Before, true) => (0xE0, 0x50, 0x50, 0x38),
            (Kind::Before, false) => (0xE0, 0x30, 0x30, 0x26),
            (Kind::After, true) => (0x40, 0xC0, 0x60, 0x30),
            (Kind::After, false) => (0x20, 0xA0, 0x40, 0x22),
            (Kind::Found, _) => return Color32::TRANSPARENT,
        };
        Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    let Results { files, lines, .. } = r;
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show_rows(ui, height, lines.len(), |ui, rows| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in rows {
                match &lines[i] {
                    Line::File(k) => {
                        let f = &mut files[*k];
                        ui.horizontal(|ui| {
                            ui.set_height(height);
                            let arrow = if f.collapsed { "▶" } else { "▼" };
                            let r = ui.add(egui::Button::new(arrow).frame(false).small());
                            crate::a11y::button(&r, "Fold");
                            if r.clicked() {
                                f.collapsed = !f.collapsed;
                                *act = Some(Act::Relist);
                            }
                            if replacing {
                                let mut all = f.unticked.is_empty();
                                let some = !all && f.unticked.len() < f.edits.len();
                                let r = ui.add(
                                    egui::Checkbox::without_text(&mut all).indeterminate(some),
                                );
                                crate::a11y::rename(&r, &f.name);
                                if r.changed() {
                                    f.unticked = match all {
                                        true => HashSet::new(),
                                        false => (0..f.edits.len()).collect(),
                                    };
                                }
                            }
                            let n = plural(f.matches.len(), "match", "matches");
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("{} ({n})", f.name)).strong(),
                                )
                                .extend(),
                            );
                        });
                    }
                    Line::Code {
                        file,
                        item,
                        first,
                        number,
                        kind,
                        text,
                        mark,
                    } => {
                        let galley = {
                            let format = |bg| egui::TextFormat {
                                font_id: look.font.clone(),
                                color: look.text,
                                background: bg,
                                ..Default::default()
                            };
                            let mut job = egui::text::LayoutJob::default();
                            let (a, b) = mark.unwrap_or((0, 0));
                            let at = |n| crate::find::to_byte(text, n);
                            let (a, b) = (at(a), at(b));
                            let bg = look.accent.gamma_multiply(0.35);
                            job.append(&text[..a], 0.0, format(Color32::TRANSPARENT));
                            job.append(&text[a..b], 0.0, format(bg));
                            job.append(&text[b..], 0.0, format(Color32::TRANSPARENT));
                            job.wrap.max_width = f32::INFINITY;
                            ui.fonts_mut(|f| f.layout_job(job))
                        };
                        let width = (gutter + 16.0 + galley.size().x).max(ui.available_width());
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
                        let p = ui.painter();
                        p.rect_filled(rect, 0.0, tint(*kind));
                        if resp.hovered() {
                            p.rect_filled(rect, 0.0, look.dim.gamma_multiply(0.15));
                        }
                        let sign = match kind {
                            Kind::Found => "",
                            Kind::Before => "-",
                            Kind::After => "+",
                        };
                        let y = rect.center().y;
                        let x = rect.left() + gutter;
                        if *kind != Kind::After {
                            p.text(
                                egui::pos2(x, y),
                                Align2::RIGHT_CENTER,
                                number,
                                look.font.clone(),
                                look.dim,
                            );
                        }
                        p.text(
                            egui::pos2(x + 4.0, y),
                            Align2::LEFT_CENTER,
                            sign,
                            look.font.clone(),
                            look.text,
                        );
                        p.galley(
                            egui::pos2(x + 16.0, y - galley.size().y / 2.0),
                            galley,
                            look.text,
                        );
                        crate::a11y::item(&resp, &format!("{number}: {sign} {text}"), false);
                        let mut on_box = false;
                        if replacing && *first {
                            let f = &mut files[*file];
                            let mut on = !f.unticked.contains(item);
                            let place = egui::Rect::from_min_size(
                                rect.min + egui::vec2(4.0, 0.0),
                                egui::vec2(20.0, height),
                            );
                            let r = ui.place(place, egui::Checkbox::without_text(&mut on));
                            crate::a11y::rename(&r, &format!("Replace in line {number}"));
                            on_box = r.hovered();
                            if r.changed() {
                                if on {
                                    f.unticked.remove(item);
                                } else {
                                    f.unticked.insert(*item);
                                }
                            }
                        }
                        if resp.clicked() && !on_box {
                            *act = Some(Act::GoTo(*file, *item));
                        }
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search_in(query: Query, grammar: &str, targets: Vec<Target>) -> Result<Results, String> {
        let mut registry = nex_syntax::Registry::new();
        let parsers = nex_syntax::grammars::family(grammar)
            .into_iter()
            .map(|g| (g.clone(), registry.parser_of(&g).unwrap().1))
            .collect();
        let folder = (query.scope == Scope::Folder).then(|| PathBuf::from(&query.folder));
        search(Job {
            query,
            parsers,
            targets,
            folder,
            stop: Arc::default(),
        })
    }

    fn document(text: &str) -> Target {
        Target {
            name: "new 1".into(),
            path: None,
            tab: Some(1),
            text: Some(text.into()),
            grammar: "javascript".into(),
            within: None,
        }
    }

    fn query(pattern: &str, conditions: &str) -> Query {
        Query {
            pattern: pattern.into(),
            conditions: conditions.into(),
            filters: "*.*".into(),
            ..Default::default()
        }
    }

    fn found(r: &Results) -> Vec<&str> {
        r.files
            .iter()
            .flat_map(|f| f.matches.iter().map(|m| &f.text[m.range.clone()]))
            .collect()
    }

    #[test]
    fn conditions_narrow_the_matches() {
        let text = "f(getA); f(setA); f(1);";
        let all = |c: &str| search_in(query("f($X)", c), "javascript", vec![document(text)]);
        assert_eq!(found(&all("").unwrap()).len(), 3);
        assert_eq!(found(&all("$X ~ ^get").unwrap()), ["f(getA)"]);
        assert_eq!(
            found(&all("$X !~ ^get\n$X is identifier").unwrap()),
            ["f(setA)"]
        );
        for wrong in ["$X", "$X = a", "X ~ a", "$X ~ (", "$Y ~ a"] {
            assert!(all(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_in_the_selection() {
        let mut d = document("f(1); f(2); f(3);");
        d.within = Some(4..12);
        let r = search_in(query("f($X)", ""), "javascript", vec![d]).unwrap();
        assert_eq!(found(&r), ["f(2)"]);
    }

    #[test]
    fn lists_changes_line_by_line() {
        let text = "a();\n\tf(1, \n\t2); f(3);\n";
        let mut r = search_in(query("f($$$X)", ""), "javascript", vec![document(text)]).unwrap();
        r.set_replacement(None);
        let show = |r: &Results| -> Vec<String> {
            r.lines
                .iter()
                .map(|l| match l {
                    Line::File(_) => "file".into(),
                    Line::Code {
                        number, kind, text, ..
                    } => format!(
                        "{number}{}{text}",
                        match kind {
                            Kind::Found => ":",
                            Kind::Before => "-",
                            Kind::After => "+",
                        }
                    ),
                })
                .collect()
        };
        assert_eq!(show(&r), ["file", "2:    f(1, ", "3:    2); f(3);"]);
        r.set_replacement(Some("g($$$X)"));
        assert_eq!(
            show(&r)[..5],
            [
                "file",
                "2-    f(1, ",
                "3-    2); f(3);",
                "2+    g(1, ",
                "3+    2); f(3);"
            ]
        );
        assert_eq!(r.ticked(), (2, 1));
        r.files[0].unticked.insert(0);
        assert_eq!(r.ticked(), (1, 1));
        let new = crate::replace_files::make(&r.files[0].text, &chosen(&r.files[0])).0;
        assert_eq!(new, "a();\n\tf(1, \n\t2); g(3);\n");
        r.set_replacement(Some("g($Y)"));
        assert!(!r.replacing() && r.ticked() == (0, 0));
    }

    #[test]
    fn searches_and_changes_a_folder() {
        let dir = std::env::temp_dir().join(format!("nex-structural-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::create_dir_all(dir.join("vendor")).unwrap();
        let dir = nex_core::fs::canonicalize(&dir).unwrap();
        let write = |n: &str, b: &[u8]| std::fs::write(dir.join(n), b).unwrap();
        write("a.js", b"\xEF\xBB\xBFf(1);\r\nf(2);\r\n");
        write("b.ts", b"let x: number = f(1);\n");
        write("c.py", b"f(1)\n");
        write("open.js", b"f(1);\n");
        write("skip.min.js", b"f(1);\n");
        write("node_modules/d.js", b"f(1);\n");
        write("vendor/e.js", b"f(1);\n");
        let mut open = document("f(7);\n");
        open.path = Some(dir.join("open.js"));
        let q = Query {
            scope: Scope::Folder,
            folder: dir.display().to_string(),
            filters: "*.* !*.min.js !\\vendor".into(),
            ..query("f($X)", "")
        };
        let mut r = search_in(q, "javascript", vec![open, document("f(8)")]).unwrap();
        assert_eq!(found(&r), ["f(1)", "f(2)", "f(1)", "f(7)"]);
        assert_eq!(r.searched, 3);
        r.set_replacement(Some("g($X,\n  0)"));
        let replace =
            |n: &str, f: &FileResult| edit_file(&dir.join(n), &f.name, &f.text, &chosen(f), None);
        let undo = replace("a.js", &r.files[0]).unwrap();
        // the BOM and the line ends stay
        assert_eq!(
            std::fs::read(dir.join("a.js")).unwrap(),
            b"\xEF\xBB\xBFg(1,\r\n  0);\r\ng(2,\r\n  0);\r\n"
        );
        // and undo gives back every byte
        crate::replace_files::take_back(&undo).unwrap();
        assert_eq!(
            std::fs::read(dir.join("a.js")).unwrap(),
            b"\xEF\xBB\xBFf(1);\r\nf(2);\r\n"
        );
        // changed since it was searched
        write("b.ts", b"f(2);\n");
        assert!(replace("b.ts", &r.files[1]).is_err());
        assert_eq!(std::fs::read(dir.join("b.ts")).unwrap(), b"f(2);\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn searches_and_changes_utf16_files() {
        use nex_core::Encoding;
        let dir = std::env::temp_dir().join(format!("nex-structural-16-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = nex_core::fs::canonicalize(&dir).unwrap();
        let files = [
            ("a.js", Encoding::Utf16LeBom),
            ("b.js", Encoding::Utf16BeBom),
        ];
        for (name, encoding) in files {
            std::fs::write(dir.join(name), nex_core::encode("f(1); // é\r\n", encoding)).unwrap();
        }
        // not text: left out, so that nothing in them is lost
        std::fs::write(dir.join("binary.js"), b"f(1);\0").unwrap();
        let mut broken = nex_core::encode("f(1);", Encoding::Utf16LeBom);
        broken.push(b'x');
        std::fs::write(dir.join("broken.js"), &broken).unwrap();
        let q = Query {
            scope: Scope::Folder,
            folder: dir.display().to_string(),
            ..query("f($X)", "")
        };
        let mut r = search_in(q, "javascript", Vec::new()).unwrap();
        assert_eq!(found(&r), ["f(1)", "f(1)"]);
        r.set_replacement(Some("g($X)"));
        for ((name, encoding), f) in files.into_iter().zip(&r.files) {
            edit_file(&dir.join(name), &f.name, &f.text, &chosen(f), None).unwrap();
            assert_eq!(
                std::fs::read(dir.join(name)).unwrap(),
                nex_core::encode("g(1); // é\r\n", encoding),
                "{name}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selected_code_is_unindented() {
        assert_eq!(
            unindented("if a {\r\n        b();\r\n\r\n    }"),
            "if a {\n    b();\n\n}"
        );
    }
}
