//! The errors of tasks (crate::tasks) in the editor: what a compiler, a
//! linter or a test run prints with a file and a line ([`read`]) is
//! underlined in that file, and is among the problems of Show Problems,
//! the status bar and the scroll bar.
//!
//! The output is read off the task's terminal while it runs, so that what
//! the terminal does with it (colours, progress bars, long lines) needs no
//! thought here. An underline follows the text as it is edited; one that is
//! edited itself goes, as the mistake may be put right. The others stay
//! until the task runs again, or Run > Clear Build Errors.
//!
//! Where a language server reports a problem of the same kind on the line,
//! the server's is shown: it knows the text as it is now.

mod read;

pub use read::{Reader, Rules};

use crate::app::App;
use crate::lsp_ui::{Squiggle, SyntaxMarks};
use crate::tasks::Resolved;
use nex_core::{ssh, Change, Document, TextState};
use nex_lsp::{Diagnostic, Range, Severity};
use read::{Found, Unit};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The output is read this often while there is more.
const EVERY: Duration = Duration::from_millis(300);
/// The last output of a task may come after it ended.
const LAST: Duration = Duration::from_secs(3);
/// How many folders above the task's are looked in.
const ABOVE: usize = 12;

/// An error in a file.
#[derive(Debug)]
struct Item {
    path: PathBuf,
    found: Found,
    /// It was edited, or cleared.
    gone: Cell<bool>,
    /// Where it is, once that is known: it moves with the text.
    range: Cell<Option<Range>>,
}

/// Where the files a task names are.
#[derive(Debug)]
enum Place {
    /// In one of these folders, the likeliest first.
    Here(Vec<PathBuf>),
    There(ssh::Server, Vec<String>),
}

/// A task that ran, and its errors.
struct Source {
    /// The run of tasks it belongs to.
    run: u64,
    terminal: u64,
    label: String,
    /// Another task of the same kind replaces its errors.
    kind: (Option<PathBuf>, String),
    screen: Option<Arc<Mutex<crate::terminal::Screen>>>,
    /// The screen's revision that was read.
    seen: Option<u64>,
    next: Instant,
    ended: Option<Instant>,
    /// It said that it is done for now ([`Rules::tells_end`]).
    rested: bool,
    rounds: u32,
    items: Vec<Rc<Item>>,
    /// The texts of the open files that it reads.
    texts: HashMap<u64, TextState>,
    place: Place,
    /// Where cargo's paths start.
    cargo: Place,
    /// The files of the paths it wrote.
    files: HashMap<(Option<String>, String, bool), Option<PathBuf>>,
}

/// The errors of one open document.
struct Shown {
    generation: u64,
    at: TextState,
    /// With their places in bytes.
    list: Vec<(Rc<Item>, std::ops::Range<usize>)>,
    marks: Arc<Vec<Squiggle>>,
}

#[derive(Default)]
pub struct BuildErrors {
    sources: Vec<Source>,
    /// Goes up when there are other errors.
    generation: u64,
    shown: HashMap<u64, Shown>,
}

// ---- a task starts, runs and ends ------------------------------------------------

/// The folder with the workspace's `Cargo.lock`, else the outermost
/// `Cargo.toml` around `dir`.
fn cargo_folder(dir: &Path) -> Option<PathBuf> {
    let from = dir.to_path_buf();
    crate::drives::ask(dir, move || cargo_folder_above(&from))?
}

fn cargo_folder_above(dir: &Path) -> Option<PathBuf> {
    let up = || dir.ancestors().take(ABOVE);
    up().find(|d| d.join("Cargo.lock").is_file())
        .or_else(|| up().filter(|d| d.join("Cargo.toml").is_file()).last())
        .map(Path::to_path_buf)
}

/// Where the paths a task in `cwd` writes start, and those cargo writes.
fn places(app: &App, cwd: Option<&Path>) -> (Place, Place) {
    let home = || std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let Some(cwd) = cwd
        .map(Path::to_path_buf)
        .or_else(|| home().map(Into::into))
    else {
        return (Place::Here(Vec::new()), Place::Here(Vec::new()));
    };
    if let Some((server, dir)) = ssh::locate(&cwd) {
        let root = ssh::root_of(&cwd)
            .and_then(|r| ssh::locate(&r))
            .map_or_else(|| dir.clone(), |r| r.1);
        let mut dirs = vec![dir.trim_end_matches('/').to_string()];
        while dirs.len() < ABOVE && dirs[dirs.len() - 1].len() > root.trim_end_matches('/').len() {
            let last = &dirs[dirs.len() - 1];
            let Some(i) = last.rfind('/') else { break };
            dirs.push(last[..i].to_string());
        }
        let cargo = dirs.iter().rev().cloned().collect();
        return (
            Place::There(server.clone(), dirs),
            Place::There(server, cargo),
        );
    }
    let file = cwd.join("x");
    let root = crate::tasks::known_root(app, &file).or_else(|| crate::tasks::find_root(&file));
    let root = root.unwrap_or_else(|| cwd.clone());
    let mut dirs: Vec<PathBuf> = cwd
        .ancestors()
        .take(ABOVE)
        .take_while(|d| d.starts_with(&root))
        .map(Path::to_path_buf)
        .collect();
    if dirs.is_empty() {
        dirs.push(cwd.clone());
    }
    dirs.extend(app.panels.folders.iter().cloned());
    let mut cargo: Vec<PathBuf> = cargo_folder(&cwd).into_iter().collect();
    cargo.extend(dirs.iter().cloned());
    (Place::Here(dirs), Place::Here(cargo))
}

/// What a task does, and where: tasks of cargo look at the same files.
fn kind_of(task: &Resolved) -> (Option<PathBuf>, String) {
    let line = crate::tasks::command_line(task, cfg!(windows));
    let program = line.split_whitespace().next().unwrap_or_default();
    if program == "cargo" {
        let dir = task.cwd.as_deref();
        let dir = dir.map(|d| cargo_folder(d).unwrap_or_else(|| d.to_path_buf()));
        return (dir, program.to_string());
    }
    (task.cwd.clone(), line)
}

/// `task` was started in task terminal `terminal`, as a part of `run`: the
/// errors it had go, and those it writes from now on are kept.
pub fn started(app: &mut App, run: u64, terminal: u64, task: &Resolved) -> Result<(), String> {
    let kind = kind_of(task);
    let e = &mut app.build_errors;
    e.sources
        .retain(|s| s.run == run || s.kind != kind && s.label != task.label);
    e.generation += 1;
    let rules = Rules::new(&task.problem_matcher);
    let wrong = rules.as_ref().err().cloned();
    let reader = Reader::new(Arc::new(rules.unwrap_or_default()));
    let Some(screen) = crate::terminal::task_screen(app, terminal) else {
        return Ok(());
    };
    screen.lock().expect("terminal").look_for_errors(reader);
    let (place, cargo) = places(app, task.cwd.as_deref());
    let texts = texts(app);
    app.build_errors.sources.push(Source {
        run,
        terminal,
        label: task.label.clone(),
        kind,
        screen: Some(screen),
        seen: None,
        next: Instant::now(),
        ended: None,
        rested: false,
        rounds: 0,
        items: Vec::new(),
        texts,
        place,
        cargo,
        files: HashMap::new(),
    });
    wrong.map_or(Ok(()), Err)
}

/// The texts of the open files as they are now.
fn texts(app: &App) -> HashMap<u64, TextState> {
    let files = app.tabs.iter().filter(|t| t.doc.path.is_some());
    files.map(|t| (t.id, t.doc.text_state())).collect()
}

/// Task terminal `terminal` ended.
pub fn ended(app: &mut App, terminal: u64) {
    let sources = &mut app.build_errors.sources;
    if let Some(s) = sources.iter_mut().find(|s| s.terminal == terminal) {
        s.ended = Some(Instant::now());
        s.next = Instant::now();
    }
}

/// Whether a task that goes on running is done for now.
pub fn rested(app: &App, terminal: u64) -> bool {
    let mut sources = app.build_errors.sources.iter();
    sources.any(|s| s.terminal == terminal && s.rested)
}

/// Run > Clear Build Errors.
pub fn clear(app: &mut App) {
    let e = &mut app.build_errors;
    let items = e.sources.iter().flat_map(|s| &s.items);
    items.for_each(|i| i.gone.set(true));
    e.generation += 1;
}

pub fn any(app: &App) -> bool {
    let sources = &app.build_errors.sources;
    sources.iter().flat_map(|s| &s.items).any(|i| !i.gone.get())
}

/// Once a frame: reads what the tasks wrote.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if app.build_errors.sources.is_empty() && app.build_errors.shown.is_empty() {
        return;
    }
    let mut e = std::mem::take(&mut app.build_errors);
    let now = Instant::now();
    for s in &mut e.sources {
        let Some(screen) = s.screen.clone() else {
            continue;
        };
        let mut screen = screen.lock().expect("terminal");
        if s.seen != Some(screen.revision) {
            let left = s.next.saturating_duration_since(now);
            if !left.is_zero() {
                ctx.request_repaint_after(left);
                continue;
            }
            s.next = now + EVERY;
            s.seen = Some(screen.revision);
            let read = screen.errors();
            drop(screen);
            if let Some(read) = read {
                if s.take(app, read) {
                    e.generation += 1;
                    ctx.request_repaint();
                }
            }
        } else if s.ended.is_some_and(|t| t.elapsed() > LAST) {
            s.screen = None;
        }
    }
    e.sources
        .retain(|s| s.screen.is_some() || !s.items.is_empty());
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    e.shown.retain(|id, _| open.contains(id));
    app.build_errors = e;
}

impl Source {
    /// Takes the errors read so far; whether they are others.
    fn take(&mut self, app: &App, read: Reader) -> bool {
        self.rested = read.ended;
        if read.rounds != self.rounds {
            self.rounds = read.rounds;
            self.items.clear();
            self.texts = texts(app);
        }
        type Key = (PathBuf, usize, Option<usize>, u8);
        let key =
            |path: &Path, f: &Found| -> Key { (path.to_path_buf(), f.line, f.column, f.severity) };
        let mut old: HashMap<Key, Vec<Rc<Item>>> = HashMap::new();
        let before = self.items.len();
        for i in self.items.drain(..) {
            old.entry(key(&i.path, &i.found)).or_default().push(i);
        }
        let mut same = 0;
        let mut seen = HashSet::new();
        for f in read.found {
            let Some(path) = self.file(app, &f) else {
                continue;
            };
            // a library and its tests have the same errors
            let k = key(&path, &f);
            if !seen.insert((k.clone(), f.message.clone())) {
                continue;
            }
            let was = old.get(&k);
            let item = match was.and_then(|l| l.iter().find(|i| i.found == f)) {
                Some(i) => {
                    same += 1;
                    i.clone()
                }
                None => Rc::new(Item {
                    gone: Cell::new(was.is_some_and(|l| l.iter().any(|i| i.gone.get()))),
                    path,
                    found: f,
                    range: Cell::new(None),
                }),
            };
            self.items.push(item);
        }
        same != before || before != self.items.len()
    }

    /// The file an error is in, if it is there.
    fn file(&mut self, app: &App, f: &Found) -> Option<PathBuf> {
        let k = (f.dir.clone(), f.path.clone(), f.cargo);
        if let Some(p) = self.files.get(&k) {
            return p.clone();
        }
        let place = if f.cargo { &self.cargo } else { &self.place };
        let path = find(app, place, f.dir.as_deref(), &f.path);
        self.files.insert(k, path.clone());
        path
    }
}

/// `path` without `.` and `..`.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The file a task calls `path`, written while make was in `dir`.
fn find(app: &App, place: &Place, dir: Option<&str>, path: &str) -> Option<PathBuf> {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let open = |p: &Path| {
        let mut tabs = app.tabs.iter();
        tabs.any(|t| t.doc.path.as_deref() == Some(p))
    };
    match place {
        Place::Here(dirs) => {
            let mut bases = dirs.clone();
            if let Some(d) = dir {
                let d = Path::new(d);
                let d = dirs.first().map_or(d.to_path_buf(), |b| b.join(d));
                bases.insert(0, d);
            }
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let found = crate::terminal::resolve_path(path, &bases, home.as_deref())?;
            let found = plain(&found);
            if open(&found) {
                return Some(found);
            }
            if crate::drives::is_file(&found) != Some(true) {
                return None;
            }
            // an open file may go by another name (a link)
            let same =
                |p: &Path| p.file_name() == found.file_name() && crate::notes::same_file(p, &found);
            let mut paths = app.tabs.iter().filter_map(|t| t.doc.path.as_deref());
            let known = paths.find(|p| same(p)).map(Path::to_path_buf);
            Some(known.unwrap_or(found))
        }
        Place::There(server, dirs) => {
            let mut names: Vec<String> = Vec::new();
            if path.starts_with('/') {
                names.push(path.to_string());
            } else {
                names.extend(dir.map(|d| format!("{d}/{path}")));
                names.extend(dirs.iter().map(|d| format!("{d}/{path}")));
            }
            let mut files = names
                .iter()
                .map(|n| ssh::local_of(server, &plain_there(n)))
                .collect::<Vec<_>>();
            let there = |p: &PathBuf| {
                open(p) || nex_core::container::mounted_from(p).is_some_and(|p| p.is_file())
            };
            let i = files.iter().position(there).unwrap_or(0);
            (!files.is_empty()).then(|| files.swap_remove(i))
        }
    }
}

/// [`plain`] for a path of a server.
fn plain_there(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    format!("/{}", out.join("/"))
}

// ---- in the text ------------------------------------------------------------------

/// Where in line `line` (from 0) of `doc` an error is, in chars of the
/// document.
fn locate(doc: &Document, f: &Found, line: usize) -> (usize, usize) {
    let line = line.min(doc.len_lines().saturating_sub(1));
    let start = doc.line_start(line);
    let text: Vec<char> = doc.line_text(line).trim_end().chars().collect();
    let indent = text.iter().take_while(|c| c.is_whitespace()).count();
    let is_word = |i: usize| {
        text.get(i)
            .is_some_and(|c: &char| c.is_alphanumeric() || *c == '_')
    };
    // `n` units of `size` into the line
    let into = |n: usize, size: &dyn Fn(usize, char) -> usize| {
        let mut at = 0;
        let mut i = 0;
        while i < text.len() && at < n {
            at += size(at, text[i]);
            i += 1;
        }
        i
    };
    let Some(column) = f.column.map(|c| c.saturating_sub(1)) else {
        return (start + indent, start + text.len());
    };
    let place = |column: usize| match f.unit {
        Unit::Chars => column,
        Unit::AfterIndent => indent + column,
        Unit::Utf16 => into(column, &|_, c| c.len_utf16()),
        Unit::Bytes => {
            let bytes = into(column, &|_, c| c.len_utf8());
            if !text[..indent].contains(&'\t') {
                return bytes;
            }
            // gcc counts a tab as up to 8, clang and Go as 1: names start
            // where the error is, not in the middle
            let wide = into(column, &|at, c| if c == '\t' { 8 - at % 8 } else { 1 });
            let starts = |i: usize| i < text.len() && !(i > 0 && is_word(i) && is_word(i - 1));
            if starts(wide) && !starts(bytes) {
                wide
            } else {
                bytes
            }
        }
    };
    // past the end: the last character
    let from = place(column).min(text.len().saturating_sub(1));
    let to = match (f.end, f.len) {
        (Some((l, c)), _) if l == f.line => place(c.saturating_sub(1)),
        (Some(_), _) | (_, Some(usize::MAX)) => text.len(),
        (_, Some(n)) => from + n,
        _ => (from..).find(|i| !is_word(*i)).unwrap_or(from),
    };
    let to = to.min(text.len()).max((from + 1).min(text.len()));
    (start + from, start + to)
}

impl Item {
    /// Its place in `doc`, of which it was found in the text `of`; `None`
    /// when that line was edited since.
    fn place(&self, doc: &Document, of: Option<&TextState>) -> Option<(usize, usize)> {
        if let Some(r) = self.range.get() {
            let at = |p| crate::lsp::from_lsp(doc, p);
            return Some((at(r.start), at(r.end)));
        }
        let line = self.found.line.saturating_sub(1);
        let line = match of.and_then(|of| doc.change_since(of)) {
            Some(c) => c.line_now(line)?,
            None => line,
        };
        Some(locate(doc, &self.found, line))
    }

    fn severity(&self) -> Severity {
        match self.found.severity {
            1 => Severity::Error,
            2 => Severity::Warning,
            _ => Severity::Information,
        }
    }

    fn diagnostic(&self, label: &str, range: Range) -> Diagnostic {
        Diagnostic {
            range,
            severity: self.severity(),
            message: self.found.message.clone(),
            source: Some(label.to_string()),
            code: self.found.code.clone(),
            unnecessary: false,
            deprecated: false,
            related: Vec::new(),
        }
    }
}

/// Moves the errors along with a change that made the text of `doc`. One
/// that it touches goes.
fn follow(list: &mut Vec<(Rc<Item>, std::ops::Range<usize>)>, c: &Change, doc: &Document) {
    // lines put in above it leave it as it is
    let whole_lines = c.start == c.old_end
        && c.new_end > c.start
        && doc.rope().bytes_in_range(c.new_end - 1..c.new_end).next() == Some(b"\n");
    list.retain_mut(|(item, r)| {
        if r.end < c.start {
            return true;
        }
        if r.start > c.old_end || r.start == c.old_end && whole_lines {
            let by = |at: usize| at - c.old_end + c.new_end;
            *r = by(r.start)..by(r.end);
            return true;
        }
        item.gone.set(true);
        false
    });
}

impl BuildErrors {
    /// The errors in `doc` of tab `id`.
    fn update(&mut self, id: u64, doc: &Document) -> Arc<Vec<Squiggle>> {
        let Some(path) = doc.path.as_deref() else {
            return Default::default();
        };
        if self.sources.is_empty() {
            self.shown.remove(&id);
            return Default::default();
        }
        let mut old = self.shown.remove(&id);
        if let Some(s) = &mut old {
            let same = doc.is_state(&s.at);
            if same && s.generation == self.generation {
                let marks = s.marks.clone();
                self.shown.extend(old.map(|s| (id, s)));
                return marks;
            }
            if !same {
                match doc.change_since(&s.at) {
                    Some(c) => follow(&mut s.list, &c, doc),
                    // another text: they are looked for by their lines
                    None => s.list.clear(),
                }
            }
        }
        let known: HashMap<*const Item, std::ops::Range<usize>> = old
            .iter()
            .flat_map(|s| &s.list)
            .map(|(i, r)| (Rc::as_ptr(i), r.clone()))
            .collect();
        let mut list = Vec::new();
        let mut marks = Vec::new();
        for s in &self.sources {
            for item in s.items.iter().filter(|i| i.path == path && !i.gone.get()) {
                let bytes = match known.get(&Rc::as_ptr(item)) {
                    Some(r) => r.clone(),
                    None => match item.place(doc, s.texts.get(&id)) {
                        Some((a, b)) => doc.char_to_offset(a)..doc.char_to_offset(b),
                        None => {
                            item.gone.set(true);
                            continue;
                        }
                    },
                };
                let (start, end) = (doc.byte_to_pos(bytes.start), doc.byte_to_pos(bytes.end));
                let range = Range {
                    start: crate::lsp::to_lsp(doc, start),
                    end: crate::lsp::to_lsp(doc, end),
                };
                item.range.set(Some(range));
                marks.push(Squiggle {
                    start,
                    end,
                    severity: item.found.severity,
                    message: crate::lsp_features::diagnostic_tip(&item.diagnostic(&s.label, range)),
                    unnecessary: false,
                    deprecated: false,
                });
                list.push((item.clone(), bytes));
            }
        }
        let marks = Arc::new(marks);
        self.shown.insert(
            id,
            Shown {
                generation: self.generation,
                at: doc.text_state(),
                list,
                marks: marks.clone(),
            },
        );
        marks
    }
}

/// Every frame, before tab `index` is drawn with the document of tab
/// `doc_index`.
pub fn prepare(app: &mut App, index: usize, doc_index: usize) {
    let tab = &app.tabs[doc_index];
    let all = app.build_errors.update(tab.id, &tab.doc);
    let mut hidden = Vec::new();
    if !all.is_empty() && !tab.view.lsp.squiggles.is_empty() {
        let last = tab.doc.len_chars();
        let line = |s: &Squiggle| (tab.doc.line_of(s.start.min(last)), s.severity);
        let server: HashSet<_> = tab.view.lsp.squiggles.iter().map(line).collect();
        hidden = (0..all.len())
            .filter(|i| server.contains(&line(&all[*i])))
            .collect();
    }
    app.tabs[index].view.lsp.build = SyntaxMarks { all, hidden };
}

// ---- in the list ------------------------------------------------------------------

/// What language servers report, by file.
pub type Reported<'a> = &'a dyn Fn(&Path) -> HashSet<(u32, u8)>;

/// The errors by file, but those `reported` has on their line.
pub fn problems(app: &mut App, reported: Reported) -> BTreeMap<PathBuf, Vec<Diagnostic>> {
    let e = &mut app.build_errors;
    // (a sleeping one has not changed)
    for t in app.tabs.iter().filter(|t| !t.doc.is_asleep()) {
        e.update(t.id, &t.doc);
    }
    let mut files: BTreeMap<PathBuf, Vec<(&str, &Rc<Item>)>> = BTreeMap::new();
    for s in &e.sources {
        for i in s.items.iter().filter(|i| !i.gone.get()) {
            files.entry(i.path.clone()).or_default().push((&s.label, i));
        }
    }
    files
        .into_iter()
        .map(|(path, items)| {
            let server = reported(&path);
            // the columns need the text
            let doc = items.iter().any(|(_, i)| i.range.get().is_none()).then(|| {
                let bytes = std::fs::read(&path).unwrap_or_default();
                Document::from_bytes(&bytes)
            });
            let list = items
                .into_iter()
                .map(|(label, i)| {
                    let range = i.range.get().unwrap_or_else(|| {
                        let doc = doc.as_ref().expect("read for it");
                        let (a, b) = locate(doc, &i.found, i.found.line.saturating_sub(1));
                        Range {
                            start: crate::lsp::to_lsp(doc, a),
                            end: crate::lsp::to_lsp(doc, b),
                        }
                    });
                    i.diagnostic(label, range)
                })
                .filter(|d| !server.contains(&(d.range.start.line, d.severity as u8)))
                .collect::<Vec<_>>();
            (path, list)
        })
        .filter(|(_, list)| !list.is_empty())
        .collect()
}

/// How many errors and warnings there are, for the status bar.
pub fn counts(app: &App, reported: Reported) -> (usize, usize) {
    let (mut errors, mut warnings) = (0, 0);
    let mut servers: HashMap<&Path, HashSet<(u32, u8)>> = HashMap::new();
    for i in app.build_errors.sources.iter().flat_map(|s| &s.items) {
        if i.gone.get() {
            continue;
        }
        let line = match i.range.get() {
            Some(r) => r.start.line,
            None => i.found.line.saturating_sub(1) as u32,
        };
        let server = servers.entry(&i.path).or_insert_with(|| reported(&i.path));
        if server.contains(&(line, i.found.severity)) {
            continue;
        }
        match i.found.severity {
            1 => errors += 1,
            2 => warnings += 1,
            _ => {}
        }
    }
    (errors, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(line: usize, column: usize, unit: Unit) -> Found {
        Found {
            line,
            column: (column > 0).then_some(column),
            unit,
            severity: 1,
            ..Default::default()
        }
    }

    #[test]
    fn places_in_the_text() {
        let doc = Document::from_bytes("fn é() {\n\tlet é = föö;\n    x = = 1\n\n}".as_bytes());
        let at = |f: Found| {
            let (a, b) = locate(&doc, &f, f.line - 1);
            doc.slice(a, b)
        };
        assert_eq!(at(found(2, 10, Unit::Chars)), "föö");
        assert_eq!(at(found(2, 11, Unit::Bytes)), "föö");
        // gcc, with the tab as 8
        assert_eq!(at(found(2, 17, Unit::Bytes)), "föö");
        assert_eq!(at(found(3, 5, Unit::AfterIndent)), "=");
        // no column: the line without its indentation
        assert_eq!(at(found(3, 0, Unit::Chars)), "x = = 1");
        // past the end: the last character
        assert_eq!(at(found(2, 90, Unit::Chars)), ";");
        assert_eq!(at(found(4, 1, Unit::Chars)), "");
        assert_eq!(at(found(99, 1, Unit::Chars)), "}");
        let mut f = found(3, 5, Unit::Chars);
        f.len = Some(3);
        assert_eq!(at(f.clone()), "x =");
        f.len = Some(usize::MAX);
        assert_eq!(at(f.clone()), "x = = 1");
        f.end = Some((3, 6));
        assert_eq!(at(f), "x");
    }

    #[test]
    fn plain_paths() {
        assert_eq!(plain(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(plain_there("/a/./b/../c"), "/a/c");
    }

    #[test]
    fn cargo_names_files_from_the_workspace() {
        let dir = std::env::temp_dir().join(format!("nex-build-{}", std::process::id()));
        let inner = dir.join("crates/a");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("Cargo.toml"), "").unwrap();
        assert_eq!(cargo_folder(&inner), Some(inner.clone()));
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        assert_eq!(cargo_folder(&inner), Some(dir.clone()));
        std::fs::write(inner.join("Cargo.lock"), "").unwrap();
        assert_eq!(cargo_folder(&inner), Some(inner));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
