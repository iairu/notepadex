//! The buttons of the Find dialog (Find, Replace, Find in Files, Find in
//! Projects and Mark tabs), the Search results window with Search > Next/
//! Previous Search Result and Search Results Window, and Search >
//! Incremental Search.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::file_search::{Matcher, Progress};
use crate::find::{replacement_at, Query};
use crate::find_macro::{Button, FindStep};
use crate::hits::{FileHits, Hit};
use crate::macros::{Step, Times};
use crate::motion::UiExt as _;
use crate::multibuffer::Multibuffer;
use crate::quick_find::{
    self, Finder as TextFinder, Found, Goal, Job, Outcome, Replacements, Went,
};
use crate::resources::cmd::*;
use crate::roles::roles;
use crate::scroll_menu::ResponseExt as _;
use crate::search_ops::FIND_MARK_STYLE;
use egui::{Color32, FontId, Sense, Stroke, Ui};
use nex_core::SearchText;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;

// ----- search results -------------------------------------------------------

/// Whether a search is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Done,
    /// Find in Files at work: the number of its [`Running`].
    Running(u64),
    /// Stopped by the user: there may be more hits.
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Search {
    /// The header, when it is not a search's (language-server lists).
    pub title: Option<String>,
    pub needle: String,
    pub files: Vec<FileHits>,
    pub searched: usize,
    pub collapsed: bool,
    pub status: Status,
}

impl Search {
    pub fn hits(&self) -> usize {
        self.files.iter().map(FileHits::count).sum()
    }

    /// `Search "x" (3 hits in 1 file of 2 searched)`, as Notepad++ heads it.
    pub fn header(&self) -> String {
        if let Some(t) = &self.title {
            return t.clone();
        }
        let hits = self.hits();
        let files = self.files.len();
        format!(
            "Search \"{}\" ({} hit{} in {} file{} of {} searched{})",
            self.needle,
            hits,
            if hits == 1 { "" } else { "s" },
            files,
            if files == 1 { "" } else { "s" },
            self.searched,
            match self.status {
                Status::Done => "",
                Status::Running(_) => " so far",
                Status::Stopped => ", stopped",
            }
        )
    }
}

/// A line of the Search results window. They compare as they are listed: a
/// search, its first file, the hits of that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// `Search "x" (...)`
    Search(usize),
    /// `  path (n hits)`
    File(usize, usize),
    /// `\tLine n: text`
    Hit(usize, usize, usize),
}

impl Row {
    fn place(self) -> (usize, Option<usize>, Option<usize>) {
        match self {
            Row::Search(s) => (s, None, None),
            Row::File(s, f) => (s, Some(f), None),
            Row::Hit(s, f, h) => (s, Some(f), Some(h)),
        }
    }
}

impl PartialOrd for Row {
    fn partial_cmp(&self, other: &Row) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Row {
    fn cmp(&self, other: &Row) -> Ordering {
        self.place().cmp(&other.place())
    }
}

/// The lines of the Search results window. A common word gives millions:
/// only the headers are listed here, and how many hits follow each.
#[derive(Debug, Default)]
pub struct Rows {
    /// The headers in order, each with the number of its line.
    headers: Vec<(usize, Row)>,
    len: usize,
}

impl Rows {
    fn add(&mut self, header: Row, hits: usize) {
        self.headers.push((self.len, header));
        self.len += 1 + hits;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Line `i`.
    pub fn get(&self, i: usize) -> Option<Row> {
        self.range(i..self.len).next()
    }

    /// The number of line `row`; 0 when it is not there.
    fn position(&self, row: Row) -> usize {
        let (header, below) = match row {
            Row::Hit(s, f, h) => (Row::File(s, f), h + 1),
            header => (header, 0),
        };
        self.headers
            .binary_search_by(|(_, r)| r.cmp(&header))
            .map_or(0, |i| self.headers[i].0 + below)
            .min(self.len.saturating_sub(1))
    }

    /// The lines `range`, in order.
    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = Row> + '_ {
        let end = range.end.min(self.len);
        // the header at or before the first line
        let mut k = self
            .headers
            .partition_point(|(at, _)| *at <= range.start)
            .saturating_sub(1);
        (range.start..end).map(move |i| {
            if self.headers.get(k + 1).is_some_and(|(at, _)| *at <= i) {
                k += 1;
            }
            let (at, header) = self.headers[k];
            match header {
                Row::File(s, f) if i > at => Row::Hit(s, f, i - at - 1),
                header => header,
            }
        })
    }

    /// A number that is another one when other lines are listed.
    fn shape(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        self.len.hash(&mut h);
        self.headers.iter().for_each(|(at, _)| at.hash(&mut h));
        h.finish()
    }

    /// The last line below the header that is line `i`.
    fn last_below(&self, i: usize) -> usize {
        let k = self.headers.partition_point(|(at, _)| *at <= i) - 1;
        let next = match self.headers[k].1 {
            Row::Search(s) => self.headers.partition_point(|(_, r)| r.place().0 <= s),
            _ => k + 1,
        };
        self.headers.get(next).map_or(self.len, |(at, _)| *at) - 1
    }
}

/// One Search results window: the one of the Find dialog, or one made by
/// "Find in these search results...".
#[derive(Debug, Default)]
pub struct Finder {
    pub searches: Vec<Search>,
    /// The hit last gone to: search, file, hit.
    pub current: Option<(usize, usize, usize)>,
    /// The selection: anchor and caret lines. The same line twice is the
    /// caret alone.
    pub sel: Option<(Row, Row)>,
    /// Word wrap long lines.
    pub wrap: bool,
    /// Purge for every search.
    pub purge: bool,
    /// Made by "Find in these search results...": it can be closed for
    /// good, and keeps nothing.
    pub volatile: bool,
    /// "Edit search results": the hits of a search in editable excerpts
    /// of their files, shown instead of the lines while set.
    pub multibuffer: Option<Multibuffer>,
}

impl Finder {
    /// Every line, folded ones too, as Scintilla holds them.
    pub fn rows(&self) -> Rows {
        self.list_rows(true)
    }

    /// The lines not folded away.
    fn shown_rows(&self) -> Rows {
        self.list_rows(false)
    }

    fn list_rows(&self, folded: bool) -> Rows {
        let mut rows = Rows::default();
        for (s, search) in self.searches.iter().enumerate() {
            rows.add(Row::Search(s), 0);
            if search.collapsed && !folded {
                continue;
            }
            rows.headers.reserve(search.files.len());
            for (f, file) in search.files.iter().enumerate() {
                let below = folded || !file.collapsed;
                rows.add(Row::File(s, f), if below { file.hits.len() } else { 0 });
            }
        }
        rows
    }

    /// The text of a line, as Notepad++ writes it.
    pub fn row_text(&self, r: Row) -> String {
        match r {
            Row::Search(s) => self.searches[s].header(),
            Row::File(s, f) => {
                let file = &self.searches[s].files[f];
                let n = file.count();
                format!(
                    "  {} ({} hit{})",
                    file.name,
                    n,
                    if n == 1 { "" } else { "s" }
                )
            }
            Row::Hit(s, f, h) => {
                let hit = &self.searches[s].files[f].hits[h];
                format!("\tLine {}: {}", hit.line + 1, hit.text)
            }
        }
    }

    pub fn has_selection(&self) -> bool {
        self.sel.is_some_and(|(a, c)| a != c)
    }

    /// The lines of the selection, first and last (indices in
    /// [`Finder::rows`]); the caret's line when nothing is selected.
    fn sel_lines(&self, rows: &Rows) -> Option<(usize, usize)> {
        if rows.is_empty() {
            return None;
        }
        Some(match self.sel {
            Some((a, c)) => {
                let (a, c) = (rows.position(a), rows.position(c));
                (a.min(c), a.max(c))
            }
            None => (0, 0),
        })
    }

    /// Copy: the selected text, line by line.
    pub fn copy_verbatim(&self) -> Option<String> {
        if !self.has_selection() {
            return None;
        }
        let rows = self.rows();
        let (a, b) = self.sel_lines(&rows)?;
        Some(
            rows.range(a..b + 1)
                .map(|r| self.row_text(r))
                .collect::<Vec<_>>()
                .join("\r\n"),
        )
    }

    /// Copy Selected Line(s): the text of the found lines (without
    /// "Line n: "), each once; on a header line, every line under it.
    pub fn copy_lines(&self) -> Option<String> {
        let rows = self.rows();
        let (from, mut to) = self.sel_lines(&rows)?;
        let is_hit = |rows: &Rows, i| matches!(rows.get(i), Some(Row::Hit(..)));
        if (!self.has_selection() || from == to) && !is_hit(&rows, from) {
            to = rows.last_below(from);
            if !is_hit(&rows, to) {
                // a search with no hit: nothing to copy
                return None;
            }
        }
        let mut lines = String::new();
        let mut previous: Option<&Hit> = None;
        for r in rows.range(from..to + 1) {
            if let Row::Hit(s, f, h) = r {
                let hit = &self.searches[s].files[f].hits[h];
                if previous.is_none_or(|p| p.line != hit.line || p.text != hit.text) {
                    lines.push_str(&hit.text);
                    lines.push_str("\r\n");
                }
                previous = Some(hit);
            }
        }
        // (without a hit, an empty line)
        Some(if previous.is_none() {
            "\r\n".into()
        } else {
            lines
        })
    }

    /// The files of the selected lines (of every line with `all`), each
    /// once. A file's own line counts when it ends the selection.
    pub fn paths(&self, all: bool) -> Vec<String> {
        let rows = self.rows();
        let range = if all {
            (!rows.is_empty()).then(|| (0, rows.len() - 1))
        } else {
            self.sel_lines(&rows)
        };
        let Some((from, to)) = range else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        let mut last = None;
        for (i, r) in (from..).zip(rows.range(from..to + 1)) {
            let file = match r {
                Row::Hit(s, f, _) => Some((s, f)),
                Row::File(s, f) if i == to => Some((s, f)),
                _ => None,
            };
            // (hits come by the thousand for one file)
            let Some((s, f)) = file.filter(|_| file != last) else {
                continue;
            };
            last = file;
            let name = self.searches[s].files[f].full_path();
            if seen.insert(name.clone()) {
                out.push(name);
            }
        }
        out
    }

    /// Fold all / Unfold all.
    pub fn fold_all(&mut self, collapse: bool) {
        for s in &mut self.searches {
            s.collapsed = collapse;
            for f in &mut s.files {
                f.collapsed = collapse;
            }
        }
    }

    /// Select all.
    pub fn select_all(&mut self) {
        let rows = self.rows();
        if let (Some(a), Some(b)) = (rows.get(0), rows.get(rows.len().wrapping_sub(1))) {
            self.sel = Some((a, b));
        }
    }

    /// Clear all.
    pub fn clear(&mut self) {
        self.searches.clear();
        self.current = None;
        self.sel = None;
    }

    /// Delete: the caret's line goes, with every line under it for a
    /// header.
    pub fn delete_at_caret(&mut self) {
        let Some((_, caret)) = self.sel else {
            return;
        };
        let rows = self.rows();
        let line = rows.position(caret);
        if rows.get(line) != Some(caret) {
            return;
        }
        match caret {
            Row::Search(s) => {
                self.searches.remove(s);
            }
            Row::File(s, f) => {
                self.searches[s].files.remove(f);
            }
            Row::Hit(s, f, h) => {
                self.searches[s].files[f].hits.remove(h);
            }
        }
        self.current = None;
        // the caret stays on its line: the one that took the place
        let rows = self.rows();
        self.sel = rows
            .get(line.min(rows.len().saturating_sub(1)))
            .map(|r| (r, r));
    }
}

#[derive(Debug, Default)]
pub struct Results {
    /// The Search results window of the Find dialog.
    pub main: Finder,
    pub open: bool,
    /// Windows made by "Find in these search results...".
    pub others: Vec<Finder>,
    /// The window in front: 0 the main one, then the others.
    pub shown: usize,
    /// Find in Files at work.
    running: Option<Running>,
    /// Counts the runs of Find in Files.
    runs: u64,
    /// What waits for "Are you sure?", the first one asked.
    confirm: std::collections::VecDeque<Confirm>,
    /// Search > Incremental Search.
    pub incremental: Option<Incremental>,
    /// The inline Find bar while it is open (crate::inline_find).
    pub inline: Option<crate::inline_find::Bar>,
    /// Find in search results: the options of its last search, and the
    /// window it searches.
    find_in: Option<DialogState>,
    find_in_source: usize,
    /// An excerpt of the editable results had the keyboard last frame.
    mb_focus: bool,
    /// Searches of a large document may end later: a person started them.
    /// A macro, a script or a plugin goes on with what they found.
    pub patient: bool,
    going: Option<Going>,
    counting: Option<Counting>,
    marking: Option<Marking>,
    replacing: Option<Replacing>,
    listing: Option<Listing>,
}

impl Results {
    /// Window `k`: 0 the main one, then the others.
    pub fn finder(&self, k: usize) -> Option<&Finder> {
        match k {
            0 => Some(&self.main),
            k => self.others.get(k - 1),
        }
    }

    pub fn finder_mut(&mut self, k: usize) -> Option<&mut Finder> {
        match k {
            0 => Some(&mut self.main),
            k => self.others.get_mut(k - 1),
        }
    }
}

/// A Find in Files at work. Dropped, it stops.
#[derive(Debug)]
struct Running {
    number: u64,
    /// [`crate::dialogs::Dialogs::find_openings`] as it began: only the
    /// dialog it was started from closes at its end.
    openings: u64,
    needle: String,
    /// It is listed in the Search results window: from the first file on,
    /// so that a search of nothing leaves the window as it is.
    listed: bool,
    progress: std::sync::Arc<Progress>,
    #[cfg(not(target_arch = "wasm32"))]
    events: std::sync::mpsc::Receiver<crate::file_search::Event>,
    /// The files a worker searches, and whether every file is read.
    #[cfg(target_arch = "wasm32")]
    late: Vec<Late>,
    #[cfg(target_arch = "wasm32")]
    read: bool,
    #[cfg(target_arch = "wasm32")]
    order: crate::file_search::InOrder,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.progress.stop();
    }
}

/// Find Next, Find Previous or Incremental Search at work: it goes to the
/// match if the text and the selection are still those it began at.
#[derive(Debug)]
struct Going {
    job: Job<Went>,
    from: Begun,
    why: Why,
}

#[derive(Debug, Clone, PartialEq)]
struct Begun {
    lineage: u64,
    revision: u64,
    sel: (usize, usize),
}

impl Begun {
    fn of(doc: &nex_core::Document) -> Begun {
        Begun {
            lineage: doc.lineage(),
            revision: doc.revision(),
            sel: (doc.sel.start(), doc.sel.end()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Why {
    Find {
        query: Query,
        backward: bool,
        wrap: bool,
    },
    Incremental,
    /// What is typed in the inline Find bar.
    Typed,
}

#[derive(Debug)]
struct Counting {
    job: Job<usize>,
    in_sel: bool,
}

/// Mark All, or "Highlight all" of Incremental Search.
#[derive(Debug)]
struct Marking {
    job: Job<(usize, nex_core::FoundMarks)>,
    how: Marks,
}

/// Find All: the documents searched, and those whose hits are still to come.
#[derive(Debug)]
struct Listing {
    needle: String,
    searched: usize,
    files: Vec<FileHits>,
    jobs: Vec<(usize, Job<crate::hits::Hits>)>,
}

/// Replace All.
#[derive(Debug)]
struct Replacing {
    job: Job<Result<Replacements, String>>,
    how: Replace,
}

#[derive(Debug, Clone)]
struct Replace {
    query: Query,
    with: String,
    /// The selection, in bytes; else the whole document.
    within: Option<(usize, usize)>,
    /// The document, and its text that is searched.
    lineage: u64,
    revision: u64,
}

#[derive(Debug, Clone, Copy)]
struct Marks {
    /// Those there are go first; with the bookmarks.
    purge: bool,
    bookmark: bool,
    /// Tell how many.
    tell: bool,
}

#[derive(Debug, Clone)]
enum Confirm {
    ReplaceInOpened(FindStep),
    /// A macro that replaces in other files: the question about it.
    Macro(Vec<Step>, Times, String),
}

#[derive(Debug, Clone, Default)]
pub struct Incremental {
    pub text: String,
    pub match_case: bool,
    pub highlight_all: bool,
    /// Where the caret was when the search began.
    start: usize,
    not_found: bool,
    focus: bool,
}

/// Lists places a language server found (references, calls, problems) in
/// the Search results panel, as a search would.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn show_results(app: &mut App, title: String, files: Vec<FileHits>) {
    let searched = files.len();
    let r = &mut app.find_results;
    let m = &mut r.main;
    for s in &mut m.searches {
        s.collapsed = true;
    }
    m.searches.insert(
        0,
        Search {
            title: Some(title),
            needle: String::new(),
            files,
            searched,
            collapsed: false,
            status: Status::Done,
        },
    );
    m.searches.truncate(20);
    m.current = None;
    m.sel = None;
    r.open = true;
    r.shown = 0;
}

/// A language server's list (references, problems) as editable excerpts
/// of its files, Zed's multibuffer: it is listed in the Search results
/// panel and shown there for editing. False when results being edited,
/// with edits not saved, stay in front: the list is then only listed.
pub fn show_results_editable(app: &mut App, title: String, files: Vec<FileHits>) -> bool {
    show_results(app, title, files);
    if app
        .find_results
        .main
        .multibuffer
        .as_ref()
        .is_some_and(Multibuffer::is_edited)
    {
        return false;
    }
    open_multibuffer(app, 0);
    true
}

fn add_search(app: &mut App, search: Search) {
    close_find_after(app, search.hits());
    list_search(app, search);
}

/// "Find dialog remains open after search that outputs to results window":
/// else the dialog closes once something was found.
fn close_find_after(app: &mut App, hits: usize) {
    if hits > 0 && !crate::prefs::searching(app).keep_find_open {
        app.dialogs.find_open = false;
    }
}

/// Puts a search on top of the Search results window.
fn list_search(app: &mut App, search: Search) {
    let r = &mut app.find_results;
    let m = &mut r.main;
    // Purge for every search
    if m.purge {
        m.clear();
    }
    for s in &mut m.searches {
        s.collapsed = true;
    }
    m.searches.insert(0, search);
    m.searches.truncate(20);
    m.current = None;
    m.sel = None;
    // the new search shows, unless results are being edited
    if m.multibuffer.as_ref().is_some_and(|mb| !mb.is_edited()) {
        m.multibuffer = None;
    }
    r.open = true;
    r.shown = 0;
}

// ----- the Find dialog --------------------------------------------------------

fn query(app: &App) -> Query {
    Query::from_dialog(&app.dialogs.find)
}

/// The char range searched: the selection with "In selection" (that of the
/// inline Find bar is its own), else all.
fn range(app: &mut App) -> (usize, usize, bool) {
    if let Some((a, b)) = crate::inline_find::scope(app) {
        return (a, b, true);
    }
    let in_sel = app.dialogs.find.checked("IDC_IN_SELECTION_CHECK");
    let doc = app.doc();
    if in_sel && !doc.sel.is_empty() {
        (doc.sel.start(), doc.sel.end(), true)
    } else {
        (0, doc.len_chars(), false)
    }
}

/// The query of the Find dialog; none when there is nothing to find, or it is
/// not valid.
fn ready(app: &mut App, ctx: &egui::Context) -> Option<Query> {
    let q = query(app);
    if q.text.is_empty() {
        return None;
    }
    if TextFinder::new(&q).is_err() {
        app.notify(ctx, "Find: Invalid Regular Expression");
        return None;
    }
    Some(q)
}

/// Finds the next match from the selection and selects it. In a large
/// document that may be done later: true then too.
pub fn find_next(app: &mut App, ctx: &egui::Context, reverse: bool) -> bool {
    let backward = app.dialogs.find.checked("IDC_BACKWARDDIRECTION") != reverse;
    let wrap = app.dialogs.find.checked("IDWRAP") && !app.macros.to_end;
    let Some(query) = ready(app, ctx) else {
        return false;
    };
    let why = Why::Find {
        query: query.clone(),
        backward,
        wrap,
    };
    let from = Begun::of(app.doc());
    // the key is held down: that search is at work
    let same = |g: &Going| g.from == from && g.why == why;
    if app.find_results.patient && app.find_results.going.as_ref().is_some_and(same) {
        return true;
    }
    let (lo, hi) = scope_bytes(app);
    let doc = app.doc();
    let (a, b) = (
        doc.char_to_offset(from.sel.0),
        doc.char_to_offset(from.sel.1),
    );
    let goal = Goal::Next {
        at: (a, b),
        within: (lo, hi),
        backward,
        wrap,
    };
    go(app, ctx, from, why, quick_find::Go { query, goal })
}

/// The bytes the inline Find bar searches, else the whole document.
fn scope_bytes(app: &mut App) -> (usize, usize) {
    let scope = crate::inline_find::scope(app);
    let doc = app.doc();
    match scope {
        Some((a, b)) => (doc.char_to_offset(a), doc.char_to_offset(b)),
        None => (0, doc.len_bytes()),
    }
}

/// Selects the first match from the start of the selection on, while the
/// text to find is typed in the inline bar. No match: the caret goes to
/// that start.
pub fn find_typed(app: &mut App, ctx: &egui::Context) {
    let q = query(app);
    let (lo, hi) = scope_bytes(app);
    let doc = app.doc();
    let from = Begun::of(doc);
    if q.text.is_empty() || TextFinder::new(&q).is_err() {
        app.find_results.going = None;
        app.doc().select(from.sel.0, from.sel.0);
        return;
    }
    let start = doc.char_to_offset(from.sel.0).clamp(lo, hi);
    app.find_results.patient = true;
    let goal = Goal::Typed {
        start,
        within: (lo, hi),
    };
    go(
        app,
        ctx,
        from,
        Why::Typed,
        quick_find::Go { query: q, goal },
    );
    app.find_results.patient = false;
}

/// Starts a search that goes to a match, in place of the one at work.
fn go(app: &mut App, ctx: &egui::Context, from: Begun, why: Why, work: quick_find::Go) -> bool {
    app.find_results.going = None;
    let now = !app.find_results.patient;
    let text = SearchText::new(app.doc());
    match quick_find::run(ctx, text, now, work, |_, went| went) {
        Outcome::Done(went) => arrive(app, ctx, &why, went),
        Outcome::Later(job) => {
            app.find_results.going = Some(Going { job, from, why });
            true
        }
    }
}

/// Selects what a search found, or tells that there is nothing.
fn arrive(app: &mut App, ctx: &egui::Context, why: &Why, went: Went) -> bool {
    if let Some(((a, b), _)) = went {
        let tab = app.tab();
        tab.doc.select(a, b);
        tab.view.reveal_caret = true;
        tab.view.desired_col = None;
    }
    if let Some(bar) = &mut app.find_results.inline {
        bar.not_found = went.is_none();
    }
    if *why == Why::Typed {
        if went.is_none() {
            let doc = app.doc();
            let start = doc.sel.start();
            doc.select(start, start);
        }
        return went.is_some();
    }
    let Why::Find {
        query, backward, ..
    } = why
    else {
        if let Some(inc) = &mut app.find_results.incremental {
            inc.not_found = went.is_none();
        }
        return went.is_some();
    };
    match went {
        Some((_, wrapped)) => {
            if wrapped {
                let text = if *backward {
                    "Find: Found the 1st occurrence from the bottom. The beginning of the document has been reached."
                } else {
                    "Find: Found the 1st occurrence from the top. The end of the document has been reached."
                };
                app.notify(ctx, text);
            } else if ctx.text_edit_focused() {
                // The keyboard stays in "Find what", so a screen reader does
                // not see that the caret of the editor moved.
                let doc = app.doc();
                let line = doc.line_of(doc.sel.start());
                let text = crate::a11y::shortened(&doc.line_text(line));
                crate::a11y::announce(ctx, format!("Line {}: {text}", line + 1));
            }
            true
        }
        None if app.macros.to_end => {
            app.macros.ended = true;
            false
        }
        None => {
            app.notify(ctx, format!("Find: Can't find the text \"{}\"", query.text));
            crate::prefs::beep(app);
            false
        }
    }
}

/// Takes what the searches of large documents found since the last frame.
fn receive_searches(app: &mut App, ctx: &egui::Context) {
    let r = &app.find_results;
    let waiting = |r: &Results| {
        let parts = [
            r.going.is_some(),
            r.counting.is_some(),
            r.marking.is_some(),
            r.replacing.is_some(),
            r.listing.is_some(),
        ];
        parts.into_iter().filter(|p| *p).count()
    };
    let before = waiting(r);
    if before == 0 {
        return;
    }
    if let Some(g) = app.find_results.going.take() {
        let there = Begun::of(app.doc()) == g.from;
        match g.job.poll() {
            Ok(None) if there => app.find_results.going = Some(g),
            Ok(Some(went)) if there => {
                arrive(app, ctx, &g.why, went);
            }
            _ => {}
        }
    }
    if let Some(c) = app.find_results.counting.take() {
        match c.job.poll() {
            Ok(None) => app.find_results.counting = Some(c),
            Ok(Some(n)) => tell_count(app, ctx, n, c.in_sel),
            Err(()) => {}
        }
    }
    if let Some(m) = app.find_results.marking.take() {
        match m.job.poll() {
            Ok(None) => app.find_results.marking = Some(m),
            Ok(Some((n, found))) => put_marks(app, ctx, n, found, m.how),
            Err(()) => {}
        }
    }
    if let Some(r) = app.find_results.replacing.take() {
        match r.job.poll() {
            Ok(None) => app.find_results.replacing = Some(r),
            Ok(Some(edits)) => put_replacements(app, ctx, edits, r.how),
            Err(()) => {}
        }
    }
    if let Some(l) = app.find_results.listing.take() {
        list(app, l);
    }
    if waiting(&app.find_results) < before {
        // this frame is drawn already
        ctx.request_repaint();
    }
}

/// The byte range searched, and whether it is the selection.
fn byte_range(app: &mut App) -> (usize, usize, bool) {
    let (lo, hi, in_sel) = range(app);
    let doc = app.doc();
    (doc.char_to_offset(lo), doc.char_to_offset(hi), in_sel)
}

pub fn count(app: &mut App, ctx: &egui::Context) {
    let (lo, hi, in_sel) = byte_range(app);
    let Some(query) = ready(app, ctx) else {
        return;
    };
    app.find_results.counting = None;
    let now = !app.find_results.patient;
    let text = SearchText::new(app.doc());
    let work = quick_find::Count {
        query,
        within: (lo, hi),
    };
    let outcome = quick_find::run(ctx, text, now, work, |_, n| n);
    match outcome {
        Outcome::Done(n) => tell_count(app, ctx, n, in_sel),
        Outcome::Later(job) => app.find_results.counting = Some(Counting { job, in_sel }),
    }
}

fn tell_count(app: &mut App, ctx: &egui::Context, n: usize, in_sel: bool) {
    let place = if in_sel { "selection" } else { "entire file" };
    let text = if n == 1 {
        format!("Count: 1 match in {place}")
    } else {
        format!("Count: {n} matches in {place}")
    };
    app.notify(ctx, text);
}

/// Replaces the selected match and finds the next one; whether there is one.
pub fn replace_current(app: &mut App, ctx: &egui::Context) -> bool {
    let q = query(app);
    if q.text.is_empty() {
        return false;
    }
    if app.tab().view.read_only {
        app.notify(
            ctx,
            "Replace: Cannot replace text. The current document is read only.",
        );
        return false;
    }
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let stop = app.dialogs.find.checked("IDC_REPLACEANDSTOP");
    let scope = crate::inline_find::scope(app);
    let doc = app.doc();
    let (a, b) = (doc.sel.start(), doc.sel.end());
    if scope.is_some_and(|(lo, hi)| a < lo || b > hi) {
        return find_next(app, ctx, false);
    }
    // a plain text is looked at where it is, without the whole document
    let plain = TextFinder::new(&q).ok().filter(TextFinder::is_plain);
    let r = if let Some(finder) = plain {
        let text = SearchText::new(doc);
        let (from, near) = finder.around(&text, doc.char_to_offset(a), doc.char_to_offset(b));
        let from = doc.offset_to_char(from);
        replacement_at(&q, &with, &near, a - from, b - from)
    } else {
        replacement_at(&q, &with, &doc.text(), a, b)
    };
    if let Some(r) = r {
        doc.replace_range(a, b, &r);
        let end = a + r.chars().count();
        doc.select(end, end);
        if stop {
            doc.select(a, end);
            return true;
        }
    }
    find_next(app, ctx, false)
}

/// Replaces every match in the range of tab `index`; the count.
fn replace_all_in(
    app: &mut App,
    index: usize,
    q: &Query,
    with: &str,
    lo: usize,
    hi: usize,
) -> Result<usize, String> {
    let finder = TextFinder::new(q)?;
    let doc = &mut app.tabs[index].doc;
    let (lo, hi) = (doc.char_to_offset(lo), doc.char_to_offset(hi));
    let text = SearchText::new(doc);
    let edits = finder.replacements(q, with, &text, lo, hi, &quick_find::Stop::default())?;
    drop(text);
    doc.replace_many(&edits);
    Ok(edits.len())
}

pub fn replace_all(app: &mut App, ctx: &egui::Context) {
    let query = query(app);
    if query.text.is_empty() {
        return;
    }
    if app.tab().view.read_only {
        app.notify(
            ctx,
            "Replace All: Cannot replace text. The current document is read only.",
        );
        return;
    }
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let (lo, hi, in_sel) = byte_range(app);
    let doc = app.doc();
    let how = Replace {
        query,
        with,
        within: in_sel.then_some((lo, hi)),
        lineage: doc.lineage(),
        revision: doc.revision(),
    };
    let text = SearchText::new(doc);
    start_replacing(app, ctx, text, how);
}

/// Whether Replace All is at work in a large document.
#[cfg(test)]
pub fn is_replacing(app: &App) -> bool {
    app.find_results.replacing.is_some()
}

/// Looks for what Replace All replaces in `text`, in a large document
/// while the window goes on.
fn start_replacing(app: &mut App, ctx: &egui::Context, text: SearchText, how: Replace) {
    app.find_results.replacing = None;
    if TextFinder::new(&how.query).is_err() {
        app.notify(ctx, "Replace All: Invalid Regular Expression");
        return;
    }
    let now = !app.find_results.patient;
    let work = quick_find::Replace {
        query: how.query.clone(),
        with: how.with.clone(),
        within: how.within,
    };
    let outcome = quick_find::run(ctx, text, now, work, |_, edits| edits);
    match outcome {
        Outcome::Done(edits) => put_replacements(app, ctx, edits, how),
        Outcome::Later(job) => app.find_results.replacing = Some(Replacing { job, how }),
    }
}

/// Replaces what was found, if its document is still open.
fn put_replacements(
    app: &mut App,
    ctx: &egui::Context,
    edits: Result<Replacements, String>,
    mut how: Replace,
) {
    let mut tabs = app.tabs.iter_mut();
    let Some(tab) = tabs.find(|t| t.doc.lineage() == how.lineage) else {
        return;
    };
    if tab.view.read_only {
        return;
    }
    let Ok(edits) = edits else {
        app.notify(ctx, "Replace All: Invalid Regular Expression");
        return;
    };
    if tab.doc.revision() != how.revision {
        // edited meanwhile: what was found is of another text
        if how.within.is_some() {
            app.notify(
                ctx,
                "Replace All: The text was changed meanwhile, so nothing was replaced",
            );
            return;
        }
        how.revision = tab.doc.revision();
        let text = SearchText::new(&tab.doc);
        app.find_results.patient = true;
        start_replacing(app, ctx, text, how);
        app.find_results.patient = false;
        return;
    }
    tab.doc.replace_many(&edits);
    let place = match how.within {
        Some(_) => "selection",
        None => "entire file",
    };
    app.notify(
        ctx,
        match edits.len() {
            1 => format!("Replace All: 1 occurrence was replaced in {place}"),
            n => format!("Replace All: {n} occurrences were replaced in {place}"),
        },
    );
}

fn replace_in_opened(app: &mut App, ctx: &egui::Context) {
    let q = query(app);
    // (it would be found between all the characters)
    if q.text.is_empty() {
        return;
    }
    if q.regex().is_err() {
        app.notify(ctx, "Replace in Opened Files: Invalid Regular Expression");
        return;
    }
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let mut total = 0;
    for i in 0..app.tabs.len() {
        if app.tabs[i].view.read_only || app.tabs[i].split.shadow {
            continue;
        }
        let len = app.tabs[i].doc.len_chars();
        total += replace_all_in(app, i, &q, &with, 0, len).unwrap_or(0);
    }
    app.notify(
        ctx,
        format!(
            "Replace in Opened Files: {total} occurrence{} replaced",
            if total == 1 { " was" } else { "s were" }
        ),
    );
}

/// Find All in Current Document / in All Opened Documents.
fn find_all(app: &mut App, ctx: &egui::Context, all_tabs: bool) {
    let q = query(app);
    if q.text.is_empty() {
        return;
    }
    if Matcher::new(&q).is_err() {
        app.notify(ctx, "Find: Invalid Regular Expression");
        return;
    }
    let one_per_line = crate::prefs::searching(app).one_entry_per_line;
    let indices: Vec<usize> = if all_tabs {
        (0..app.tabs.len())
            .filter(|&i| !app.tabs[i].split.shadow)
            .collect()
    } else {
        vec![app.active.min(app.tabs.len() - 1)]
    };
    let (lo, hi, in_sel) = byte_range(app);
    // other threads are only needed where the window has none to spare
    let now = !app.find_results.patient || !crate::platform::IS_WEB;
    let mut listing = Listing {
        needle: q.text.clone(),
        searched: indices.len(),
        files: Vec::new(),
        jobs: Vec::new(),
    };
    for &i in &indices {
        let tab = &app.tabs[i];
        let work = quick_find::List {
            query: q.clone(),
            within: (in_sel && !all_tabs).then_some((lo, hi)),
            one_per_line,
        };
        let text = SearchText::new(&tab.doc);
        let hits = match quick_find::run(ctx, text, now, work, |_, hits| hits) {
            Outcome::Done(hits) => hits,
            Outcome::Later(job) => {
                listing.jobs.push((listing.files.len(), job));
                Default::default()
            }
        };
        listing.files.push(FileHits {
            name: tab.full_name(),
            path: tab.doc.path.clone(),
            tab: Some(tab.id),
            hits,
            collapsed: false,
            notes: Vec::new(),
        });
    }
    app.find_results.listing = None;
    list(app, listing);
}

/// Lists what Find All found, or waits for the rest of it.
fn list(app: &mut App, mut listing: Listing) {
    let files = &mut listing.files;
    listing.jobs.retain(|(n, job)| match job.poll() {
        Ok(None) => true,
        Ok(Some(hits)) => {
            files[*n].hits = hits;
            false
        }
        Err(()) => false,
    });
    if !listing.jobs.is_empty() {
        app.find_results.listing = Some(listing);
        return;
    }
    listing.files.retain(|f| !f.hits.is_empty());
    let search = Search {
        title: None,
        needle: listing.needle,
        files: listing.files,
        searched: listing.searched,
        collapsed: false,
        status: Status::Done,
    };
    add_search(app, search);
}

pub fn mark_all(app: &mut App, ctx: &egui::Context) {
    let (lo, hi, _) = byte_range(app);
    let Some(query) = ready(app, ctx) else {
        return;
    };
    let how = Marks {
        purge: app.dialogs.find.checked("IDC_PURGE_CHECK"),
        bookmark: app.dialogs.find.checked("IDC_MARKLINE_CHECK"),
        tell: true,
    };
    mark(app, ctx, query, (lo, hi), how);
}

/// Marks every match in the bytes `within` of the document.
fn mark(app: &mut App, ctx: &egui::Context, query: Query, within: Found, how: Marks) {
    app.find_results.marking = None;
    let now = !app.find_results.patient;
    let text = SearchText::new(app.doc());
    let work = quick_find::Each { query, within };
    let marks =
        move |text: &SearchText, found: Vec<Found>| (found.len(), text.marks(&found, how.bookmark));
    let outcome = quick_find::run(ctx, text, now, work, marks);
    match outcome {
        Outcome::Done((n, found)) => put_marks(app, ctx, n, found, how),
        Outcome::Later(job) => app.find_results.marking = Some(Marking { job, how }),
    }
}

/// Puts the marks into the document that was searched, if it is open.
fn put_marks(
    app: &mut App,
    ctx: &egui::Context,
    n: usize,
    found: nex_core::FoundMarks,
    how: Marks,
) {
    let mut docs = app.tabs.iter_mut().map(|t| &mut t.doc);
    let Some(doc) = docs.find(|d| d.lineage() == found.lineage()) else {
        return;
    };
    if how.purge {
        doc.clear_marks(Some(FIND_MARK_STYLE));
        if how.bookmark {
            doc.clear_bookmarks();
        }
    }
    doc.put_marks(FIND_MARK_STYLE, found);
    if how.tell {
        app.notify(
            ctx,
            crate::said!("Mark: {n} match{}", if n == 1 { "" } else { "es" }),
        );
    }
}

fn copy_marked(app: &mut App, ctx: &egui::Context) {
    let doc = app.doc();
    let eol = doc.eol.as_str();
    let text: Vec<String> = doc
        .marks(FIND_MARK_STYLE)
        .into_iter()
        .map(|(a, b)| doc.slice(a, b))
        .collect();
    if !text.is_empty() {
        ctx.copy_text(text.join(eol));
    }
}

/// The Filters of Find in Files: names searched (`*.rs`), names left
/// out (`!*.min.js`) and folders left out (`!\\target`, `!+\\target`).
pub struct Filters {
    include: Vec<String>,
    exclude: Vec<String>,
    exclude_dirs: Vec<String>,
}

impl Filters {
    pub fn parse(filters: &str) -> Filters {
        let mut include = Vec::new();
        let mut exclude = Vec::new();
        let mut exclude_dirs = Vec::new();
        for f in filters.split([' ', ';']).filter(|f| !f.is_empty()) {
            if let Some(d) = f
                .strip_prefix("!+\\")
                .or(f.strip_prefix("!\\"))
                .or(f.strip_prefix("!+/"))
                .or(f.strip_prefix("!/"))
            {
                exclude_dirs.push(d.to_lowercase());
            } else if let Some(x) = f.strip_prefix('!') {
                exclude.push(x.to_lowercase());
            } else {
                include.push(f.to_lowercase());
            }
        }
        if include.is_empty() {
            include.push("*.*".into());
        }
        Filters {
            include,
            exclude,
            exclude_dirs,
        }
    }

    /// Whether a file named `name` is searched.
    pub fn file(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.include.iter().any(|p| wildcard(p, &name))
            && !self.exclude.iter().any(|p| wildcard(p, &name))
    }

    /// Whether the files in a folder named `name` are searched (`hidden`:
    /// "In hidden folders").
    pub fn folder(&self, name: &str, hidden: bool) -> bool {
        let name = name.to_lowercase();
        (hidden || !name.starts_with('.')) && !self.exclude_dirs.iter().any(|x| wildcard(x, &name))
    }
}

/// The files Find in Files searches: under `dir`, matching `filters`.
pub fn files_in(dir: &Path, filters: &str, recursive: bool, hidden: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    crate::file_search::walk(dir, &Filters::parse(filters), recursive, hidden, |p| {
        out.push(p);
        true
    });
    out
}

/// `*` and `?` wildcards; `*.*` matches names without a dot too.
pub fn wildcard(pattern: &str, name: &str) -> bool {
    if pattern == "*.*" || pattern == "*" {
        return true;
    }
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) => a == b && go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    go(&p, &n)
}

/// The files of the project panels checked in Find in Projects.
fn project_files(app: &App) -> Vec<PathBuf> {
    fn walk(n: &crate::tool_panels::Node, out: &mut Vec<PathBuf>) {
        match n {
            crate::tool_panels::Node::File { path } => out.push(path.clone()),
            crate::tool_panels::Node::Project { children, .. }
            | crate::tool_panels::Node::Folder { children, .. } => {
                for c in children {
                    walk(c, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (i, p) in app.project_panels.iter().enumerate() {
        if app
            .dialogs
            .find
            .checked(&format!("IDD_FINDINFILES_PROJECT{}_CHECK", i + 1))
        {
            for n in &p.projects {
                walk(n, &mut out);
            }
        }
    }
    out
}

fn filtered(app: &App, files: Vec<PathBuf>) -> Vec<PathBuf> {
    let filters = app
        .dialogs
        .find
        .text("IDD_FINDINFILES_FILTERS_COMBO")
        .to_lowercase();
    let pats: Vec<&str> = filters
        .split([' ', ';'])
        .filter(|f| !f.is_empty() && !f.starts_with('!'))
        .collect();
    files
        .into_iter()
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            pats.is_empty() || pats.iter().any(|f| wildcard(f, &name))
        })
        .collect()
}

/// The files of the Find in Files tab (or Find in Projects).
fn target_files(app: &App, projects: bool) -> Vec<PathBuf> {
    if projects {
        return filtered(app, project_files(app));
    }
    let dir = app
        .dialogs
        .find
        .text("IDD_FINDINFILES_DIR_COMBO")
        .to_string();
    if dir.is_empty() {
        return Vec::new();
    }
    files_in(
        Path::new(&dir),
        app.dialogs.find.text("IDD_FINDINFILES_FILTERS_COMBO"),
        app.dialogs.find.checked("IDD_FINDINFILES_RECURSIVE_CHECK"),
        app.dialogs
            .find
            .checked("IDD_FINDINFILES_INHIDDENDIR_CHECK"),
    )
}

/// The web app: does `then` once the folder of Find in Files is listed to
/// the bottom (dependencies are listed only now). An empty Directory is
/// the open folder. False without a folder to search.
#[cfg(target_arch = "wasm32")]
fn with_folder(app: &mut App, then: impl FnOnce(&mut App) + 'static) -> bool {
    let find = &mut app.dialogs.find;
    if find.text("IDD_FINDINFILES_DIR_COMBO").trim().is_empty() {
        if let Some(root) = app.panels.folders.first() {
            find.set_text("IDD_FINDINFILES_DIR_COMBO", root.display().to_string());
        }
    }
    let dir = PathBuf::from(find.text("IDD_FINDINFILES_DIR_COMBO"));
    if !nex_core::fs::is_dir(&dir) {
        return false;
    }
    let find = find.clone();
    crate::platform::web_fs::when_listed(&dir.clone(), move |app| {
        with_dialog(app, find, |app| {
            let _ = target_files(app, false);
            if nex_core::fs::scanning() {
                with_folder(app, then);
            } else {
                then(app);
            }
        });
    });
    true
}

fn read_text(path: &Path) -> Option<String> {
    text_of(nex_core::fs::read(path).ok()?)
}

/// Files larger than this are not searched.
pub const MAX_SEARCHED: u64 = 100 * 1024 * 1024;

/// The text Find in Files searches in a file's bytes: none for a binary
/// or password-protected file.
pub fn text_of(bytes: Vec<u8>) -> Option<String> {
    // binary files are left out, as Notepad++ does
    if bytes.len() as u64 > MAX_SEARCHED || nex_core::is_binary(&bytes) {
        return None;
    }
    // password-protected files: nothing to search without the password
    if nex_core::age::is_encrypted(&bytes) {
        return None;
    }
    Some(nex_core::decode_vec(bytes).0)
}

/// Find in Files / Find in Projects: in the background, the documents
/// already open searched as they are in the editor.
fn find_in_files(app: &mut App, ctx: &egui::Context, projects: bool) {
    let q = query(app);
    if q.text.is_empty() {
        return;
    }
    let Ok(matcher) = Matcher::new(&q) else {
        app.notify(ctx, "Find: Invalid Regular Expression");
        return;
    };
    #[cfg(target_arch = "wasm32")]
    {
        if !projects {
            let ctx2 = ctx.clone();
            if with_folder(app, move |app| {
                let files = target_files(app, false);
                search_in_browser(app, &ctx2, q, matcher, files);
            }) {
                app.notify(ctx, "Find in Files: searching...");
                return;
            }
        }
        // without a folder the open documents are what there is
        find_all(app, ctx, true);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use crate::file_search::{start, Request, Source};
        let source = if projects {
            Source::Files(target_files(app, true))
        } else {
            let find = &app.dialogs.find;
            let dir = PathBuf::from(find.text("IDD_FINDINFILES_DIR_COMBO"));
            let filters = find.text("IDD_FINDINFILES_FILTERS_COMBO").to_string();
            let recursive = find.checked("IDD_FINDINFILES_RECURSIVE_CHECK");
            let hidden = find.checked("IDD_FINDINFILES_INHIDDENDIR_CHECK");
            if dir.as_os_str().is_empty() {
                Source::Files(Vec::new())
            } else if let Some((server, path)) = nex_core::ssh::locate(&dir) {
                // a folder of a server: listed and read there (crate::remote)
                Source::Remote(crate::remote::Tree {
                    server,
                    path,
                    dir,
                    filters,
                    recursive,
                    hidden,
                })
            } else {
                Source::Folder {
                    dir,
                    filters,
                    recursive,
                    hidden,
                }
            }
        };
        // open documents: their text in the editor, unless Preferences >
        // Searching prefers what is on disk
        let on_disk = crate::prefs::searching(app).prefer_disk;
        let mut open = std::collections::HashMap::new();
        for t in app.tabs.iter().filter(|t| !t.split.shadow) {
            let Some(path) = t.doc.path.clone() else {
                continue;
            };
            if matches!(&source, Source::Folder { dir, .. } if !path.starts_with(dir)) {
                continue;
            }
            // (of two tabs of one file, the first)
            open.entry(path)
                .or_insert_with(|| (t.id, (!on_disk).then(|| t.doc.frozen_text())));
        }
        let remote = matches!(source, Source::Remote(_));
        let needle = q.text.clone();
        let request = Request {
            query: q,
            matcher,
            source,
            open,
            one_per_line: crate::prefs::searching(app).one_entry_per_line,
            index: crate::file_finder::index(app),
        };
        stop_search(app, ctx);
        let ctx2 = ctx.clone();
        let (progress, events) = start(request, move || ctx2.request_repaint());
        let number = app.find_results.runs + 1;
        app.find_results.runs = number;
        app.find_results.running = Some(Running {
            number,
            openings: app.dialogs.find_openings,
            needle,
            listed: false,
            progress,
            events,
        });
        if remote {
            // the server takes its time: the window says so
            list_running(app);
        }
        app.notify(ctx, "Find in Files: searching...");
    }
}

/// Lists the search at work in the Search results window.
fn list_running(app: &mut App) {
    let Some(run) = &mut app.find_results.running else {
        return;
    };
    run.listed = true;
    let search = Search {
        title: None,
        needle: run.needle.clone(),
        files: Vec::new(),
        searched: 0,
        collapsed: false,
        status: Status::Running(run.number),
    };
    list_search(app, search);
}

/// The search at work, as the Search results window lists it.
fn running_search(app: &mut App) -> Option<&mut Search> {
    let r = &mut app.find_results;
    let status = Status::Running(r.running.as_ref()?.number);
    r.main.searches.iter_mut().find(|s| s.status == status)
}

/// More files with hits of the search at work, and how far it is. A search
/// that was removed from the window ends.
fn show_found(app: &mut App, mut files: Vec<FileHits>) {
    let Some(run) = &app.find_results.running else {
        return;
    };
    let progress = run.progress.clone();
    if !run.listed {
        if progress.total() == 0 {
            return;
        }
        list_running(app);
    }
    match running_search(app) {
        Some(search) => {
            search.files.append(&mut files);
            search.searched = progress.searched();
        }
        None => app.find_results.running = None,
    }
}

/// The search at work is over: done, stopped or (`failed`) not possible.
fn end_search(app: &mut App, ctx: &egui::Context, status: Status, failed: Option<String>) {
    if failed.is_some() && app.find_results.running.as_ref().is_some_and(|r| !r.listed) {
        list_running(app);
    }
    let ended = running_search(app).map(|search| {
        search.status = status;
        search.title = failed.map(|e| format!("Find in Files failed: {e}"));
        (search.header(), search.hits())
    });
    let Some(run) = app.find_results.running.take() else {
        return;
    };
    if let Some((header, hits)) = ended {
        if run.openings == app.dialogs.find_openings {
            close_find_after(app, hits);
        }
        app.notify(ctx, header);
    } else if !run.listed && status == Status::Done {
        app.notify(ctx, "Find in Files: no file to search");
    }
}

/// Stops Find in Files; what it found stays.
fn stop_search(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    receive(app, ctx);
    end_search(app, ctx, Status::Stopped, None);
}

/// Whether Find in Files is at work: its button in the Find dialog stops
/// it then.
pub fn is_searching(app: &App) -> bool {
    app.find_results.running.is_some()
}

/// Waits for the search at work: another one of a macro would stop it, and
/// a replacement change what it reads.
#[cfg(not(target_arch = "wasm32"))]
fn wait_for_search(app: &mut App, ctx: &egui::Context) {
    use crate::file_search::Event;
    let mut files = Vec::new();
    let mut failed = None;
    let Some(run) = &app.find_results.running else {
        return;
    };
    for event in &run.events {
        match event {
            Event::Hits(f) => files.push(f),
            Event::Failed(e) => failed = Some(e),
        }
    }
    show_found(app, files);
    end_search(app, ctx, Status::Done, failed);
}

/// Takes what the search at work found since the last frame.
#[cfg(not(target_arch = "wasm32"))]
fn receive(app: &mut App, ctx: &egui::Context) {
    use crate::file_search::Event;
    use std::sync::mpsc::TryRecvError;
    let Some(run) = &app.find_results.running else {
        return;
    };
    let mut files = Vec::new();
    let mut failed = None;
    let over = loop {
        match run.events.try_recv() {
            Ok(Event::Hits(f)) => files.push(f),
            Ok(Event::Failed(e)) => failed = Some(e),
            Err(TryRecvError::Empty) => break false,
            Err(TryRecvError::Disconnected) => break true,
        }
    };
    show_found(app, files);
    if over {
        end_search(app, ctx, Status::Done, failed);
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Find in Files in a folder of the web app: the files are read and
/// searched a few at a time.
#[cfg(target_arch = "wasm32")]
fn search_in_browser(
    app: &mut App,
    ctx: &egui::Context,
    query: Query,
    matcher: Matcher,
    files: Vec<PathBuf>,
) {
    let on_disk = crate::prefs::searching(app).prefer_disk;
    let one_per_line = crate::prefs::searching(app).one_entry_per_line;
    stop_search(app, ctx);
    let number = app.find_results.runs + 1;
    app.find_results.runs = number;
    let progress = std::sync::Arc::new(Progress::default());
    progress.set_listed(files.len());
    app.find_results.running = Some(Running {
        number,
        openings: app.dialogs.find_openings,
        needle: query.text.clone(),
        listed: false,
        progress: progress.clone(),
        late: Vec::new(),
        read: false,
        order: Default::default(),
    });
    show_found(app, Vec::new());
    // files are read in no order
    let place: std::collections::HashMap<PathBuf, usize> = files
        .iter()
        .enumerate()
        .map(|(n, p)| (p.clone(), n))
        .collect();
    let (going, ctx) = (progress, ctx.clone());
    let wake = ctx.clone();
    crate::platform::web_fs::for_each_file_while(
        files,
        move || !going.is_stopped(),
        move |app, path, bytes| {
            let tab = app
                .tabs
                .iter()
                .find(|t| !t.split.shadow && t.doc.path.as_deref() == Some(path));
            let text = match tab {
                Some(t) if !on_disk => Some(t.doc.text()),
                _ => bytes.ok().and_then(text_of),
            }
            .unwrap_or_default();
            let mut file = FileHits {
                name: path.display().to_string(),
                path: Some(path.to_path_buf()),
                tab: tab.map(|t| t.id),
                hits: Default::default(),
                collapsed: false,
                notes: Vec::new(),
            };
            let (Some(n), Some(run)) = (place.get(path), &mut app.find_results.running) else {
                return;
            };
            let waiting: usize = run.late.iter().map(|l| l.size).sum();
            let size = text.len();
            if size > IN_WORKER && waiting + size <= MOST_WAITING && quick_find::can_wait() {
                let work = quick_find::List {
                    query: query.clone(),
                    within: None,
                    one_per_line,
                };
                let text = SearchText::file(&text);
                let job = quick_find::later(&wake, text, work, |_, hits| hits);
                run.late.push(Late {
                    n: *n,
                    file,
                    size,
                    job,
                });
                return;
            }
            file.hits = matcher.hits(&text, one_per_line);
            searched(app, *n, file);
        },
        move |app| {
            if let Some(run) = &mut app.find_results.running {
                run.read = true;
            }
            receive(app, &ctx);
        },
    );
}

/// Files over this many bytes are searched in a worker.
#[cfg(target_arch = "wasm32")]
const IN_WORKER: usize = 256 << 10;

/// The most bytes that wait for it: the page searches what is more than that
/// itself.
#[cfg(target_arch = "wasm32")]
const MOST_WAITING: usize = 64 << 20;

/// A file of Find in Files that is searched in a worker of the web app: the
/// one numbered `n`, with `size` bytes.
#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
struct Late {
    n: usize,
    file: FileHits,
    size: usize,
    job: Job<crate::hits::Hits>,
}

/// File `n` of the search at work is searched.
#[cfg(target_arch = "wasm32")]
fn searched(app: &mut App, n: usize, file: FileHits) {
    if let Some(run) = &mut app.find_results.running {
        let hits = (!file.hits.is_empty()).then_some(file);
        let found = run.order.done(n, hits, &run.progress);
        show_found(app, found);
    }
}

/// Takes what the workers found since the last frame.
#[cfg(target_arch = "wasm32")]
fn receive(app: &mut App, ctx: &egui::Context) {
    let Some(run) = &mut app.find_results.running else {
        return;
    };
    let mut found = Vec::new();
    for mut late in std::mem::take(&mut run.late) {
        match late.job.poll() {
            Ok(None) => run.late.push(late),
            Ok(Some(hits)) => {
                late.file.hits = hits;
                found.push((late.n, late.file));
            }
            Err(()) => found.push((late.n, late.file)),
        }
    }
    let over = run.read && run.late.is_empty();
    for (n, file) in found {
        searched(app, n, file);
    }
    if over {
        end_search(app, ctx, Status::Done, None);
    }
}

/// What Replace in Files (or in Projects) puts in, and where. None when
/// there is no folder.
fn replace_where(
    app: &mut App,
    ctx: &egui::Context,
    projects: bool,
) -> Option<(String, crate::replace_files::Where)> {
    use crate::replace_files::Where;
    let find = &app.dialogs.find;
    let with = find.text("IDREPLACEWITH").to_string();
    // the web app lists a folder as it is asked to
    let files = if projects || crate::platform::IS_WEB {
        let place = match projects {
            true => crate::native_lang::ui("the project files").into_owned(),
            false => find.text("IDD_FINDINFILES_DIR_COMBO").to_string(),
        };
        Where::Files(target_files(app, projects), place)
    } else {
        let dir = find.text("IDD_FINDINFILES_DIR_COMBO");
        if dir.is_empty() {
            app.notify(ctx, "Replace in Files: no folder to search");
            return None;
        }
        Where::Folder {
            dir: dir.into(),
            filters: find.text("IDD_FINDINFILES_FILTERS_COMBO").to_string(),
            recursive: find.checked("IDD_FINDINFILES_RECURSIVE_CHECK"),
            hidden: find.checked("IDD_FINDINFILES_INHIDDENDIR_CHECK"),
        }
    };
    Some((with, files))
}

/// Replace in Files (or in Projects): the window that lists the changes.
fn replace_in_files(app: &mut App, ctx: &egui::Context, projects: bool) {
    let button = if projects {
        Button::ReplaceInProjects
    } else {
        Button::ReplaceInFiles
    };
    let step = FindStep::from_dialog(&app.dialogs.find, button);
    if let Some((with, files)) = replace_where(app, ctx, projects) {
        crate::replace_files::start(app, ctx, with, files);
        // for the macro being recorded, once the changes are made
        app.replace_files.step = Some(step);
    }
}

/// Does `f` with other values in the Find dialog, then puts back what the
/// user has there.
fn with_dialog<R>(app: &mut App, find: DialogState, f: impl FnOnce(&mut App) -> R) -> R {
    let mine = std::mem::replace(&mut app.dialogs.find, find);
    let r = f(app);
    app.dialogs.find = mine;
    r
}

fn with_step<R>(app: &mut App, step: &FindStep, f: impl FnOnce(&mut App) -> R) -> R {
    let mut find = app.dialogs.find.clone();
    step.apply(&mut find);
    with_dialog(app, find, f)
}

/// Whether Replace All in All Opened Documents asks first.
pub fn asks_for_open_documents(app: &App) -> bool {
    app.dialogs.find.checked("IDC_CONFIRMREPLACEOPENDOCS")
}

/// Plays a search of a macro. What it asks was asked before the macro ran.
/// False when Find Next or Replace finds nothing.
pub fn play(app: &mut App, ctx: &egui::Context, step: &FindStep) -> bool {
    match step.button {
        Button::FindNext => with_step(app, step, |app| find_next(app, ctx, false)),
        Button::Replace => with_step(app, step, |app| replace_current(app, ctx)),
        _ => {
            with_step(app, step, |app| play_all(app, ctx, step));
            true
        }
    }
}

fn play_all(app: &mut App, ctx: &egui::Context, step: &FindStep) {
    #[cfg(not(target_arch = "wasm32"))]
    if step.button.in_folder() || step.button.in_projects() {
        wait_for_search(app, ctx);
    }
    match step.button {
        Button::FindNext | Button::Replace => {}
        Button::Count => count(app, ctx),
        Button::FindAllCurrent => find_all(app, ctx, false),
        Button::FindAllOpened => find_all(app, ctx, true),
        Button::ReplaceAll => replace_all(app, ctx),
        Button::ReplaceAllOpened => replace_in_opened(app, ctx),
        Button::FindInFiles => find_in_files(app, ctx, false),
        Button::FindInProjects => find_in_files(app, ctx, true),
        Button::ReplaceInFiles | Button::ReplaceInProjects => {
            if step.find.is_empty() || refuse_remote(app, ctx, step.button) {
                return;
            }
            let projects = step.button == Button::ReplaceInProjects;
            // the web app cannot wait for its files: it shows the changes
            #[cfg(target_arch = "wasm32")]
            {
                let ctx2 = ctx.clone();
                if projects || !with_folder(app, move |app| replace_in_files(app, &ctx2, false)) {
                    replace_in_files(app, ctx, projects);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some((with, files)) = replace_where(app, ctx, projects) {
                crate::replace_files::run_now(app, ctx, with, files);
            }
        }
        Button::MarkAll => mark_all(app, ctx),
        Button::ClearMarks => clear_marks(app),
    }
}

/// A script's `npp.search`: as [`play`], but it asks like the dialog does.
#[cfg(not(target_arch = "wasm32"))]
pub fn search(app: &mut App, ctx: &egui::Context, step: &FindStep) -> bool {
    if !step.asks(app) {
        return play(app, ctx, step);
    }
    if step.button == Button::ReplaceAllOpened {
        let ask = Confirm::ReplaceInOpened(step.clone());
        app.find_results.confirm.push_back(ask);
    } else {
        let projects = step.button == Button::ReplaceInProjects;
        with_step(app, step, |app| {
            if !refuse_remote(app, ctx, step.button) {
                replace_in_files(app, ctx, projects);
            }
        });
    }
    true
}

/// Asks before a macro that replaces in other files runs.
pub fn confirm_macro(app: &mut App, steps: Vec<Step>, times: Times, replaces: &[String]) {
    let text = format!(
        "This macro replaces all occurrences of\n\n{}\n\nAre you sure you want to run it?",
        replaces.join("\n")
    );
    app.find_results
        .confirm
        .push_back(Confirm::Macro(steps, times, text));
}

/// Replace in Files does not work in the folders of a server.
fn refuse_remote(app: &mut App, ctx: &egui::Context, button: Button) -> bool {
    let dir = app.dialogs.find.text("IDD_FINDINFILES_DIR_COMBO");
    let remote =
        button == Button::ReplaceInFiles && nex_core::ssh::locate(Path::new(dir)).is_some();
    if remote {
        app.notify(
            ctx,
            "Replace in Files is not available in remote folders yet: Find in Files lists the matches, and a file opened from them is saved to the server.",
        );
    }
    remote
}

fn clear_marks(app: &mut App) {
    app.find_results.marking = None;
    let bookmarks = app.dialogs.find.checked("IDC_MARKLINE_CHECK");
    let doc = app.doc();
    doc.clear_marks(Some(FIND_MARK_STYLE));
    if bookmarks {
        doc.clear_bookmarks();
    }
}

/// Records the button in the macro being recorded. Those that ask first
/// are recorded once the answer is yes.
fn record(app: &mut App, id: &str) {
    let button = match id {
        "IDOK" | "IDC_FINDNEXT" | "IDC_FINDPREV" => {
            let step = FindStep::next(&app.dialogs.find, id == "IDC_FINDPREV");
            app.macros.record_find(step);
            return;
        }
        "IDCCOUNTALL" => Button::Count,
        "IDC_FINDALL_CURRENTFILE" => Button::FindAllCurrent,
        "IDC_FINDALL_OPENEDFILES" => Button::FindAllOpened,
        "IDREPLACE" => Button::Replace,
        "IDREPLACEALL" => Button::ReplaceAll,
        // it is Stop now
        "IDD_FINDINFILES_FIND_BUTTON" if is_searching(app) => return,
        "IDD_FINDINFILES_FIND_BUTTON" if app.dialogs.find_tab == 3 => Button::FindInProjects,
        "IDD_FINDINFILES_FIND_BUTTON" => Button::FindInFiles,
        "IDCMARKALL" => Button::MarkAll,
        "IDC_CLEAR_ALL" => Button::ClearMarks,
        _ => return,
    };
    let step = FindStep::from_dialog(&app.dialogs.find, button);
    app.macros.record_find(step);
}

/// A button of the Find dialog. False when it is not one this module does.
pub fn dialog_button(app: &mut App, ctx: &egui::Context, id: &str) -> bool {
    let _doing = crate::freeze::doing(format!("Find dialog, {id}"));
    if app.macros.recording {
        record(app, id);
    }
    app.find_results.patient = true;
    let known = press(app, ctx, id);
    app.find_results.patient = false;
    known
}

fn press(app: &mut App, ctx: &egui::Context, id: &str) -> bool {
    match id {
        "IDOK" | "IDC_FINDNEXT" => {
            find_next(app, ctx, false);
        }
        "IDC_FINDPREV" => {
            find_next(app, ctx, true);
        }
        "IDCCOUNTALL" => count(app, ctx),
        "IDREPLACE" => {
            replace_current(app, ctx);
        }
        "IDREPLACEALL" => replace_all(app, ctx),
        "IDC_FINDALL_CURRENTFILE" => find_all(app, ctx, false),
        "IDC_FINDALL_OPENEDFILES" => find_all(app, ctx, true),
        // nothing to find: nothing to ask either
        "IDC_REPLACE_OPENEDFILES" if query(app).text.is_empty() => {}
        "IDC_REPLACE_OPENEDFILES" => {
            let step = FindStep::from_dialog(&app.dialogs.find, Button::ReplaceAllOpened);
            if asks_for_open_documents(app) {
                let ask = Confirm::ReplaceInOpened(step);
                app.find_results.confirm.push_back(ask);
            } else {
                app.macros.record_find(step);
                replace_in_opened(app, ctx);
            }
        }
        "IDD_FINDREPLACE_SWAP_BUTTON" => {
            let f = app.dialogs.find.text("IDFINDWHAT").to_string();
            let r = app.dialogs.find.text("IDREPLACEWITH").to_string();
            app.dialogs.find.set_text("IDFINDWHAT", r);
            app.dialogs.find.set_text("IDREPLACEWITH", f);
        }
        "IDD_FINDINFILES_BROWSE_BUTTON" => {
            crate::platform::pick_folder_then(app, ctx, |app, _, dir| {
                app.dialogs
                    .find
                    .set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
            });
        }
        "IDD_FINDINFILES_SETDIRFROMDOC_BUTTON" => {
            if let Some(dir) = app.tab().doc.path.as_ref().and_then(|p| p.parent()) {
                let dir = dir.display().to_string();
                app.dialogs.find.set_text("IDD_FINDINFILES_DIR_COMBO", dir);
            }
        }
        "IDD_FINDINFILES_FIND_BUTTON" if is_searching(app) => stop_search(app, ctx),
        "IDD_FINDINFILES_FIND_BUTTON" => {
            let projects = app.dialogs.find_tab == 3;
            find_in_files(app, ctx, projects);
        }
        "IDD_FINDINFILES_REPLACEINFILES" | "IDD_FINDINFILES_REPLACEINPROJECTS" => {
            let projects = id == "IDD_FINDINFILES_REPLACEINPROJECTS";
            let button = if projects {
                Button::ReplaceInProjects
            } else {
                Button::ReplaceInFiles
            };
            if refuse_remote(app, ctx, button) || query(app).text.is_empty() {
                return true;
            }
            #[cfg(target_arch = "wasm32")]
            if !projects {
                let ctx2 = ctx.clone();
                if with_folder(app, move |app| replace_in_files(app, &ctx2, false)) {
                    return true;
                }
            }
            replace_in_files(app, ctx, projects);
        }
        "IDCMARKALL" => mark_all(app, ctx),
        "IDC_CLEAR_ALL" => clear_marks(app),
        "IDC_COPY_MARKED_TEXT" => copy_marked(app, ctx),
        "IDD_RESIZE_TOGGLE_BUTTON" => {
            let small = app.dialogs.find.checked("#compact");
            app.dialogs.find.set_checked("#compact", !small);
        }
        _ => return false,
    }
    true
}

// ----- going through the results ----------------------------------------------

/// Opens the file of a hit of window `k` and selects the match.
fn go_to(app: &mut App, k: usize, s: usize, f: usize, h: usize) {
    let Some(file) = app
        .find_results
        .finder(k)
        .and_then(|x| x.searches.get(s))
        .and_then(|x| x.files.get(f))
    else {
        return;
    };
    let Some(hit) = file.hits.get(h).cloned() else {
        return;
    };
    let Some(i) = tab_of(&app.tabs, file.tab, file.path.as_ref()) else {
        // opened first (the web app takes a moment)
        if let Some(p) = file.path.clone() {
            app.open_path_then(&p.clone(), move |app| {
                if tab_of(&app.tabs, None, Some(&p)).is_some() {
                    go_to(app, k, s, f, h);
                }
            });
        }
        return;
    };
    app.activate(i);
    let tab = app.tab();
    let line = hit.line.min(tab.doc.len_lines().saturating_sub(1));
    let start = tab.doc.line_start(line);
    let end = tab.doc.line_end(line);
    tab.doc
        .select((start + hit.cols.0).min(end), (start + hit.cols.1).min(end));
    tab.view.reveal_caret = true;
    tab.view.focus = true;
    if let Some(finder) = app.find_results.finder_mut(k) {
        finder.current = Some((s, f, h));
        let r = Row::Hit(s, f, h);
        finder.sel = Some((r, r));
    }
}

/// Search > Next / Previous Search Result: through the hits of the latest
/// search.
fn step(app: &mut App, forward: bool) {
    let Some(search) = app.find_results.main.searches.first() else {
        return;
    };
    let files = &search.files;
    // the first hit of a file, or the last
    let of = |f: usize, last: bool| {
        let n = files[f].hits.len();
        (n > 0).then(|| (f, if last { n - 1 } else { 0 }))
    };
    let first = || (0..files.len()).find_map(|f| of(f, false));
    let last = || (0..files.len()).rev().find_map(|f| of(f, true));
    let at = match app.find_results.main.current {
        Some((0, f, h)) if files.get(f).is_some_and(|x| h < x.hits.len()) => Some((f, h)),
        _ => None,
    };
    let next = match at {
        Some((f, h)) if forward => (h + 1 < files[f].hits.len())
            .then_some((f, h + 1))
            .or_else(|| (f + 1..files.len()).find_map(|f| of(f, false)))
            .or_else(first),
        Some((f, h)) => h
            .checked_sub(1)
            .map(|h| (f, h))
            .or_else(|| (0..f).rev().find_map(|f| of(f, true)))
            .or_else(last),
        None if forward => first(),
        None => last(),
    };
    let Some((f, h)) = next else { return };
    go_to(app, 0, 0, f, h);
}

/// The Search menu's commands of this module. False for any other.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_SEARCH_GOTONEXTFOUND => step(app, true),
        IDM_SEARCH_GOTOPREVFOUND => step(app, false),
        IDM_FOCUS_ON_FOUND_RESULTS => {
            app.find_results.open = true;
            app.find_results.shown = 0;
        }
        IDM_SEARCH_FINDINCREMENT => {
            let caret = app.doc().sel.start();
            let seed = {
                let doc = app.doc();
                if doc.sel.is_empty() || doc.selected_text().contains('\n') {
                    String::new()
                } else {
                    doc.selected_text()
                }
            };
            app.find_results.incremental = Some(Incremental {
                text: seed,
                start: caret,
                focus: true,
                ..Default::default()
            });
        }
        _ => return false,
    }
    true
}

// ----- the context menu of the Search results window -----------------------------

/// The commands of the Search results window's context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinderCmd {
    FindInThese,
    CloseThis,
    FoldAll,
    UnfoldAll,
    Copy,
    CopyLines,
    CopyPaths,
    SelectAll,
    ClearAll,
    OpenAll,
    Wrap,
    Purge,
    EditResults,
}

/// The menu, as Notepad++'s Finder builds it: text, command (none for a
/// separator), enabled, checked.
pub fn finder_menu(f: &Finder) -> Vec<(&'static str, Option<FinderCmd>, bool, bool)> {
    use FinderCmd::*;
    let mut m = vec![(
        "Find in these search results...",
        Some(FindInThese),
        true,
        false,
    )];
    if f.volatile {
        m.push(("Close these search results", Some(CloseThis), true, false));
    }
    m.extend([
        ("", None, true, false),
        ("Fold all", Some(FoldAll), true, false),
        ("Unfold all", Some(UnfoldAll), true, false),
        ("", None, true, false),
        ("Copy", Some(Copy), f.has_selection(), false),
        ("Copy Selected Line(s)", Some(CopyLines), true, false),
        ("Copy Selected Pathname(s)", Some(CopyPaths), true, false),
        ("Select All", Some(SelectAll), true, false),
        ("Clear all", Some(ClearAll), !f.volatile, false),
        ("", None, true, false),
        ("Open Selected Pathname(s)", Some(OpenAll), true, false),
        ("", None, true, false),
        ("Word wrap long lines", Some(Wrap), true, f.wrap),
        (
            "Purge for every search",
            Some(Purge),
            !f.volatile,
            f.purge && !f.volatile,
        ),
        // NotepadEX: Zed's editable search results
        ("", None, true, false),
        (
            "Edit search results",
            Some(EditResults),
            !f.searches.is_empty() || f.multibuffer.is_some(),
            f.multibuffer.is_some(),
        ),
    ]);
    m
}

fn shortcut_of(cmd: FinderCmd) -> &'static str {
    match cmd {
        FinderCmd::Copy => "Ctrl+C",
        FinderCmd::SelectAll => "Ctrl+A",
        FinderCmd::EditResults => "Ctrl+E",
        _ => "",
    }
}

/// Draws the context menu of window `f`; the command picked.
fn show_finder_menu(ui: &mut Ui, f: &Finder) -> Option<FinderCmd> {
    let mut picked = None;
    for (text, cmd, enabled, checked) in finder_menu(f) {
        let Some(cmd) = cmd else {
            ui.separator();
            continue;
        };
        let mut b =
            egui::Button::new(text).shortcut_text(crate::shortcuts::shown(shortcut_of(cmd)));
        if checked {
            b = b.selected(true);
        }
        if ui.add_enabled(enabled, b).clicked() {
            picked = Some(cmd);
            ui.close();
        }
    }
    picked
}

/// Carries out a command of the context menu on window `k`.
pub fn finder_command(app: &mut App, ctx: &egui::Context, k: usize, cmd: FinderCmd) {
    let Some(f) = app.find_results.finder_mut(k) else {
        return;
    };
    match cmd {
        FinderCmd::FindInThese => open_find_in(app, k),
        FinderCmd::CloseThis => {
            if k > 0 {
                app.find_results.others.remove(k - 1);
                app.find_results.shown = 0;
            }
        }
        FinderCmd::FoldAll => f.fold_all(true),
        FinderCmd::UnfoldAll => f.fold_all(false),
        FinderCmd::Copy => {
            if let Some(text) = f.copy_verbatim() {
                ctx.copy_text(text);
            }
        }
        FinderCmd::CopyLines => {
            if let Some(text) = f.copy_lines() {
                ctx.copy_text(text);
            }
        }
        FinderCmd::CopyPaths => {
            let text: String = f.paths(false).iter().map(|p| format!("{p}\r\n")).collect();
            if !text.is_empty() {
                ctx.copy_text(text);
            }
        }
        FinderCmd::SelectAll => f.select_all(),
        FinderCmd::ClearAll => {
            if !f.volatile {
                f.clear();
            }
        }
        FinderCmd::OpenAll => {
            for p in f.paths(false) {
                open_result_file(app, &p);
            }
        }
        FinderCmd::Wrap => f.wrap = !f.wrap,
        FinderCmd::Purge => {
            if !f.volatile {
                f.purge = !f.purge;
            }
        }
        FinderCmd::EditResults => match &f.multibuffer {
            Some(mb) if mb.is_edited() => {
                app.notify(ctx, "Edit search results: save or discard the edits first")
            }
            Some(_) => f.multibuffer = None,
            None => open_multibuffer(app, k),
        },
    }
}

// ----- editable search results (Zed's multibuffer) ----------------------------------

/// "Edit search results": the search of the caret's line (the latest one
/// when there is no caret) in editable excerpts, from the files as they
/// are now: the editor's text for open documents.
fn open_multibuffer(app: &mut App, k: usize) {
    let Some(f) = app.find_results.finder(k) else {
        return;
    };
    let s = match f.sel.map(|(_, c)| c) {
        Some(Row::Search(s) | Row::File(s, _) | Row::Hit(s, _, _)) => s,
        None => 0,
    };
    let Some(search) = f.searches.get(s).cloned() else {
        return;
    };
    let paths = unopened(app, search.files.iter());
    crate::platform::with_files(app, paths, move |app| build_multibuffer(app, k, search));
}

/// The files of results that no tab holds.
fn unopened<'a>(app: &App, files: impl Iterator<Item = &'a FileHits>) -> Vec<PathBuf> {
    files
        .filter(|f| tab_of(&app.tabs, f.tab, f.path.as_ref()).is_none())
        .filter_map(|f| f.path.clone())
        .collect()
}

fn build_multibuffer(app: &mut App, k: usize, search: Search) {
    let tabs = &app.tabs;
    let mb = Multibuffer::build(&search, |file| {
        if let Some(i) = tab_of(tabs, file.tab, file.path.as_ref()) {
            return Some(tabs[i].doc.text());
        }
        file.path.as_deref().and_then(read_text)
    });
    if let Some(f) = app.find_results.finder_mut(k) {
        f.multibuffer = Some(mb);
    }
}

/// The tab of a result's file: by its id, else by its path.
fn tab_of(tabs: &[crate::app::Tab], id: Option<u64>, path: Option<&PathBuf>) -> Option<usize> {
    id.and_then(|id| tabs.iter().position(|t| t.id == id))
        .or_else(|| {
            let p = path?;
            tabs.iter()
                .position(|t| !t.split.shadow && t.doc.path.as_ref() == Some(p))
        })
}

/// Save all: the edits of every file go into it. An open file's tab takes
/// them as one undo step and is saved; a file that is not open is changed
/// on disk. A file whose excerpts are no longer in it keeps its edits
/// here, unsaved.
fn save_multibuffer(app: &mut App, ctx: &egui::Context, k: usize) {
    let Some(mb) = app
        .find_results
        .finder(k)
        .and_then(|f| f.multibuffer.as_ref())
    else {
        return;
    };
    let paths: Vec<PathBuf> = mb
        .edited_files()
        .into_iter()
        .filter_map(|i| mb.files[i].path.clone())
        .collect();
    let ctx = ctx.clone();
    crate::platform::with_files(app, paths, move |app| save_edited(app, &ctx, k));
}

/// Whether saving a file with a UTF-16 mark would lose bytes that are not
/// UTF-16 text, such as half a character at its end.
pub fn is_broken_utf16(bytes: &[u8]) -> bool {
    let marked = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    marked && {
        let (text, encoding) = nex_core::decode(bytes);
        nex_core::encode(&text, encoding) != bytes
    }
}

fn save_edited(app: &mut App, ctx: &egui::Context, k: usize) {
    let Some(mut mb) = app
        .find_results
        .finder_mut(k)
        .and_then(|f| f.multibuffer.take())
    else {
        return;
    };
    let mut saved = 0;
    let mut failed: Vec<String> = Vec::new();
    for file in mb.edited_files() {
        let info = mb.files[file].clone();
        // open in a tab or not
        let broken = |p| nex_core::fs::read(p).is_ok_and(|b| is_broken_utf16(&b));
        if info.path.as_deref().is_some_and(broken) {
            failed.push(info.name);
            continue;
        }
        match tab_of(&app.tabs, info.tab, info.path.as_ref()) {
            Some(i) => match mb.apply_to(file, &mut app.tabs[i].doc) {
                // a document without a file keeps the edits unsaved
                Ok(()) if app.tabs[i].doc.path.is_none() || app.save_tab(i, false) => saved += 1,
                Ok(()) => failed.push(info.name),
                Err(_) => failed.push(info.name),
            },
            None => {
                let ok = info.path.as_deref().is_some_and(|p| {
                    nex_core::Document::load(p).is_ok_and(|mut doc| {
                        // the excerpts follow the file only once it is written
                        let before = mb.clone();
                        let written = mb.apply_to(file, &mut doc).is_ok() && doc.save().is_ok();
                        if !written {
                            mb = before;
                        }
                        written
                    })
                });
                if ok {
                    saved += 1;
                } else {
                    failed.push(info.name);
                }
            }
        }
    }
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    mb.status = if failed.is_empty() {
        crate::said!("Saved {saved} file{}", plural(saved))
    } else {
        format!(
            "Saved {saved} file{}; not saved, as it changed since the search or cannot be written: {}",
            plural(saved),
            failed.join(", ")
        )
    };
    app.notify(ctx, mb.status.clone());
    if let Some(f) = app.find_results.finder_mut(k) {
        f.multibuffer = Some(mb);
    }
}

/// What the bar and the file lines of the editable results ask for.
enum MbAction {
    Save,
    Discard,
    Close,
    /// Go to a file, at a line (from 0).
    Open(usize, usize),
}

/// Draws the editable results: a bar, then each file's path and its
/// excerpts with their line numbers.
fn multibuffer_ui(
    ui: &mut Ui,
    mb: &mut Multibuffer,
    k: usize,
    t: crate::theme::Theme,
    focus: &mut bool,
) -> Option<MbAction> {
    let mut action = None;
    let edited = mb.edited_files();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(&mb.title)
                .monospace()
                .color(roles().changed),
        );
        let any = !edited.is_empty();
        if ui
            .add_enabled(
                any,
                egui::Button::new("Save all").shortcut_text(crate::shortcuts::shown("Ctrl+S")),
            )
            .clicked()
        {
            action = Some(MbAction::Save);
        }
        if ui
            .add_enabled(any, egui::Button::new("Discard edits"))
            .clicked()
        {
            action = Some(MbAction::Discard);
        }
        if ui
            .add_enabled(!any, egui::Button::new("Back to results"))
            .on_disabled_hover_text("Save or discard the edits first")
            .clicked()
        {
            action = Some(MbAction::Close);
        }
        let status = if any {
            let n = edited.len();
            crate::said!("{n} file{} edited", if n == 1 { "" } else { "s" })
        } else {
            mb.status.clone()
        };
        ui.label(egui::RichText::new(status).color(t.dim_text));
    });
    ui.separator();
    let font = FontId::monospace(12.0);
    let Multibuffer {
        files, excerpts, ..
    } = mb;
    egui::ScrollArea::both()
        .id_salt(("multibuffer", k))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut last_file = None;
            for (i, e) in excerpts.iter_mut().enumerate() {
                if last_file != Some(e.file) {
                    last_file = Some(e.file);
                    ui.add_space(4.0);
                    let dirty = if edited.contains(&e.file) { " ●" } else { "" };
                    let head = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(format!("{}{dirty}", files[e.file].name))
                                    .font(font.clone())
                                    .color(roles().good),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Open the file");
                    if head.clicked() {
                        let line = e.marks.first().map_or(e.first, |m| m.0);
                        action = Some(MbAction::Open(e.file, line));
                    }
                } else {
                    ui.label(
                        egui::RichText::new("      ⋯")
                            .font(font.clone())
                            .color(t.dim_text),
                    );
                }
                let lines = e.text.split('\n').count();
                // the line numbers, in a problem's colour on its lines
                let mut gutter = egui::text::LayoutJob::default();
                for j in 0..lines {
                    let line = e.first + j;
                    let color = note_severity(&e.notes, line)
                        .map_or(t.dim_text, crate::lsp_ui::severity_color);
                    let nl = if j + 1 < lines { "\n" } else { "" };
                    gutter.append(
                        &format!("{:>6}{nl}", line + 1),
                        0.0,
                        egui::TextFormat::simple(font.clone(), color),
                    );
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(gutter);
                    let (first, original, marks, notes) =
                        (e.first, &e.original, &e.marks, &e.notes);
                    let font2 = font.clone();
                    let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
                        let job =
                            excerpt_job(buf.as_str(), first, original, marks, notes, &font2, t);
                        ui.painter().layout_job(job)
                    };
                    let resp = ui.add(
                        egui::TextEdit::multiline(&mut e.text)
                            .id_salt(("multibuffer_excerpt", k, i))
                            .font(font.clone())
                            .code_editor()
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .desired_rows(1)
                            .desired_width(ui.available_width().max(200.0))
                            .layouter(&mut layouter),
                    );
                    if resp.has_focus() {
                        *focus = true;
                    }
                });
                // a problem's message under its excerpt, as Zed shows it
                for n in &e.notes {
                    let resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(format!("{:>6}   {}", n.line + 1, n.text))
                                    .font(font.clone())
                                    .color(crate::lsp_ui::severity_color(n.severity)),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Go to the problem");
                    if resp.clicked() {
                        action = Some(MbAction::Open(e.file, n.line));
                    }
                }
            }
            if excerpts.is_empty() {
                ui.label(egui::RichText::new("Nothing to edit").color(t.dim_text));
            }
        });
    action
}

/// The worst severity of the messages on line `line`.
fn note_severity(notes: &[crate::multibuffer::Note], line: usize) -> Option<u8> {
    notes
        .iter()
        .filter(|n| n.line == line)
        .map(|n| n.severity)
        .min()
}

/// An excerpt's text, its matches in red on yellow on the lines still as
/// they were found; on a line with a problem, the problem's range is
/// underlined in its colour instead. Lines do not wrap, so the line
/// numbers stay beside their lines.
fn excerpt_job(
    text: &str,
    first: usize,
    original: &[String],
    marks: &[(usize, (usize, usize))],
    notes: &[crate::multibuffer::Note],
    font: &FontId,
    t: crate::theme::Theme,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let fmt = |c: Color32, bg: Color32| egui::TextFormat {
        font_id: font.clone(),
        color: c,
        background: bg,
        ..Default::default()
    };
    for (j, line) in text.split('\n').enumerate() {
        if j > 0 {
            job.append("\n", 0.0, fmt(t.text, Color32::TRANSPARENT));
        }
        let mut ranges: Vec<(usize, usize)> = if original.get(j).map(String::as_str) == Some(line) {
            marks
                .iter()
                .filter(|m| m.0 == first + j)
                .map(|m| m.1)
                .collect()
        } else {
            Vec::new()
        };
        ranges.sort_unstable();
        let mark = match note_severity(notes, first + j) {
            Some(s) => egui::TextFormat {
                underline: egui::Stroke::new(1.5, crate::lsp_ui::severity_line(s)),
                ..fmt(t.text, Color32::TRANSPARENT)
            },
            None => fmt(roles().on_found, roles().found),
        };
        let chars: Vec<char> = line.chars().collect();
        let mut at = 0;
        for (a, b) in ranges {
            let a = a.clamp(at, chars.len());
            let b = b.clamp(a, chars.len());
            job.append(
                &chars[at..a].iter().collect::<String>(),
                0.0,
                fmt(t.text, Color32::TRANSPARENT),
            );
            job.append(&chars[a..b].iter().collect::<String>(), 0.0, mark.clone());
            at = b;
        }
        job.append(
            &chars[at..].iter().collect::<String>(),
            0.0,
            fmt(t.text, Color32::TRANSPARENT),
        );
    }
    job
}

/// Goes to line `line` of file `file` of the editable results.
fn open_mb_file(app: &mut App, k: usize, file: usize, line: usize) {
    let Some(info) = app
        .find_results
        .finder(k)
        .and_then(|f| f.multibuffer.as_ref())
        .and_then(|mb| mb.files.get(file))
        .cloned()
    else {
        return;
    };
    let Some(i) = tab_of(&app.tabs, info.tab, info.path.as_ref()) else {
        if let Some(p) = info.path.clone() {
            app.open_path_then(&p.clone(), move |app| {
                if tab_of(&app.tabs, None, Some(&p)).is_some() {
                    open_mb_file(app, k, file, line);
                }
            });
        }
        return;
    };
    app.activate(i);
    let tab = app.tab();
    let at = tab
        .doc
        .line_start(line.min(tab.doc.len_lines().saturating_sub(1)));
    tab.doc.select(at, at);
    tab.view.reveal_caret = true;
    tab.view.focus = true;
}

/// Opens a file of the results (or goes to its tab).
fn open_result_file(app: &mut App, name: &str) {
    if let Some(i) = app.tabs.iter().position(|t| {
        t.doc
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .as_deref()
            == Some(name)
            || (t.doc.path.is_none() && t.full_name() == name)
    }) {
        app.activate(i);
        return;
    }
    let path = std::path::Path::new(name);
    if nex_core::fs::is_absolute(path) {
        app.open_path(path);
    }
}

// ----- Find in these search results (IDD_FINDINFINDER_DLG) -----------------------

pub const FIND_IN: &str = "IDD_FINDINFINDER_DLG";

/// "Find in these search results...": the dialog, with the options of the
/// last time.
fn open_find_in(app: &mut App, k: usize) {
    let saved = app.find_results.find_in.clone();
    app.find_results.find_in_source = k;
    let s = app.dialogs.open_generic(FIND_IN);
    *s = saved.unwrap_or_default();
    s.focus = Some("IDFINDWHAT_FIFOLDER".into());
    enable_find_in(s);
}

/// Whole word is greyed out for a regular expression; ". matches newline"
/// is for regular expressions only.
fn enable_find_in(s: &mut DialogState) {
    let regex = s.radio("IDNORMAL_FIFOLDER") == "IDREGEXP_FIFOLDER";
    if regex {
        s.set_checked("IDWHOLEWORD_FIFOLDER", false);
    }
    s.set_enabled("IDWHOLEWORD_FIFOLDER", !regex);
    s.set_enabled("IDREDOTMATCHNL_FIFOLDER", regex);
}

fn find_in_query(s: &DialogState) -> Query {
    let mode = match s.radio("IDNORMAL_FIFOLDER").as_str() {
        "IDEXTENDED_FIFOLDER" => crate::find::Mode::Extended,
        "IDREGEXP_FIFOLDER" => crate::find::Mode::Regex,
        _ => crate::find::Mode::Normal,
    };
    Query {
        text: s.text("IDFINDWHAT_FIFOLDER").to_string(),
        mode,
        match_case: s.checked("IDMATCHCASE_FIFOLDER"),
        whole_word: s.checked("IDWHOLEWORD_FIFOLDER") && mode != crate::find::Mode::Regex,
        dot_newline: s.checked("IDREDOTMATCHNL_FIFOLDER"),
    }
}

/// The buttons of the Find in search results dialog.
pub fn handle_find_in(
    app: &mut App,
    ctx: &egui::Context,
    state: &mut DialogState,
    events: &DialogEvents,
) -> bool {
    enable_find_in(state);
    let go = events.clicked.as_deref() == Some("IDOK")
        || events.submitted.as_deref() == Some("IDFINDWHAT_FIFOLDER");
    if !go {
        return false;
    }
    app.find_results.find_in = Some(state.clone());
    app.dialogs.close_generic(FIND_IN);
    let source = app.find_results.find_in_source;
    find_in_finder(app, ctx, source, &find_in_query(state), {
        state.checked("IDC_MATCHLINENUM_CHECK_FIFOLDER")
    });
    true
}

/// Searches the files of window `source` (with `only_found_lines`, the
/// lines it lists alone); the hits go to a new Search results window.
fn find_in_finder(
    app: &mut App,
    ctx: &egui::Context,
    source: usize,
    q: &Query,
    only_found_lines: bool,
) {
    if q.text.is_empty() {
        return;
    }
    let Ok(matcher) = Matcher::new(q) else {
        app.notify(ctx, "Find: Invalid Regular Expression");
        return;
    };
    let Some(src) = app.find_results.finder(source) else {
        return;
    };
    // the files, each once, with the lines found in them
    let mut files: Vec<(&FileHits, HashSet<usize>)> = Vec::new();
    let mut place = HashMap::new();
    for file in src.searches.iter().flat_map(|s| &s.files) {
        let at = *place.entry(file.full_path()).or_insert(files.len());
        if at == files.len() {
            files.push((file, HashSet::new()));
        }
        files[at].1.extend(file.hits.iter().map(|h| h.line));
    }
    let searching = crate::prefs::searching(app);
    let mut out = Vec::new();
    let searched = files.len();
    for (file, lines) in files {
        let tab = app.tabs.iter().find(|t| {
            Some(t.id) == file.tab
                || (file.path.is_some() && t.doc.path.as_ref() == file.path.as_ref())
        });
        let text = match tab {
            Some(t) if !searching.prefer_disk || t.doc.path.is_none() => Some(t.doc.text()),
            _ => file.path.as_deref().and_then(read_text),
        };
        let Some(text) = text else { continue };
        let mut hits = matcher.hits(&text, searching.one_entry_per_line);
        if only_found_lines {
            hits.retain(|h| lines.contains(&h.line));
        }
        if hits.is_empty() {
            continue;
        }
        out.push(FileHits {
            name: file.name.clone(),
            path: file.path.clone(),
            tab: tab.map(|t| t.id),
            hits,
            collapsed: false,
            notes: Vec::new(),
        });
    }
    let search = Search {
        title: None,
        needle: q.text.clone(),
        files: out,
        searched,
        collapsed: false,
        status: Status::Done,
    };
    let r = &mut app.find_results;
    let finder = Finder {
        searches: vec![search],
        wrap: r.main.wrap,
        volatile: true,
        ..Default::default()
    };
    r.others.push(finder);
    r.shown = r.others.len();
}

// ----- drawing -------------------------------------------------------------------

/// The work of each frame: Find in Files results, the confirmation of
/// Replace All in All Opened Documents.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    receive_searches(app, ctx);
    receive(app, ctx);
    if let Some(confirm) = app.find_results.confirm.front().cloned() {
        let mut answer = None;
        crate::a11y::modal(ctx, egui::Id::unique("replace_confirm"), |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 360.0));
            let text = match &confirm {
                Confirm::Macro(_, _, text) => text.clone(),
                Confirm::ReplaceInOpened(_) => {
                    "Are you sure you want to replace all occurrences in all open documents?"
                        .to_string()
                }
            };
            ui.label(text);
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
            app.find_results.confirm.pop_front();
            if yes {
                match confirm {
                    Confirm::ReplaceInOpened(step) => {
                        app.macros.record_find(step.clone());
                        with_step(app, &step, |app| replace_in_opened(app, ctx));
                    }
                    Confirm::Macro(steps, times, _) => app.run_steps(ctx, &steps, times),
                }
            }
        }
    }
}

/// The id that has the keyboard while the Search results window has it.
pub fn focus_id() -> egui::Id {
    egui::Id::unique("search_results_focus")
}

/// Keys of the Search results window while it has the keyboard, before
/// the shortcuts of the menus take them: Ctrl+A, Ctrl+C, Delete and Enter.
pub fn finder_keys(app: &mut App, ctx: &egui::Context) {
    let k = app.find_results.shown;
    // the editable results: Ctrl+S saves every file, before File > Save
    if std::mem::take(&mut app.find_results.mb_focus) {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            save_multibuffer(app, ctx, k);
        }
        return;
    }
    if !ctx.memory(|m| m.has_focus(focus_id())) {
        return;
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::E)) {
        finder_command(app, ctx, k, FinderCmd::EditResults);
    }
    let (select_all, copy, delete, enter) = ctx.input_mut(|i| {
        let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
        i.events.retain(|e| !matches!(e, egui::Event::Copy));
        (
            i.consume_key(egui::Modifiers::COMMAND, egui::Key::A),
            copy,
            i.consume_key(egui::Modifiers::NONE, egui::Key::Delete),
            i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
        )
    });
    if select_all {
        finder_command(app, ctx, k, FinderCmd::SelectAll);
    }
    if copy {
        finder_command(app, ctx, k, FinderCmd::Copy);
    }
    if delete {
        if let Some(f) = app.find_results.finder_mut(k) {
            f.delete_at_caret();
        }
    }
    if enter {
        if let Some(Row::Hit(s, f, h)) = app
            .find_results
            .finder(k)
            .and_then(|f| f.sel)
            .map(|(_, c)| c)
        {
            go_to(app, k, s, f, h);
        }
    }
}

impl App {
    /// The docked windows at the bottom: Incremental Search and the Search
    /// results.
    pub fn find_panels_ui(&mut self, ui: &mut Ui) {
        if self.find_results.incremental.is_some() {
            egui::Panel::bottom("incremental_search")
                .frame(egui::Frame::new().fill(self.theme.bg))
                .show(ui, |ui| self.incremental_ui(ui));
        }
        // the windows shown: the main one when open, then the others
        let windows: Vec<usize> = (0..=self.find_results.others.len())
            .filter(|&k| k > 0 || self.find_results.open)
            .collect();
        if windows.is_empty() {
            return;
        }
        if !windows.contains(&self.find_results.shown) {
            self.find_results.shown = windows[0];
        }
        let k = self.find_results.shown;
        let t = self.theme;
        let mut close = false;
        let mut go = None;
        let mut cmd = None;
        let mut pick_tab = None;
        let mut mb_action = None;
        let mut mb_focus = false;
        let mut stop = false;
        let place = self
            .panels
            .dock
            .place("search_results", crate::dock::Place::Bottom);
        let mut dock = std::mem::take(&mut self.panels.dock);
        dock.show(ui, "search_results", place, 180.0, t.bg, |ui, dock| {
            let finder = self.find_results.finder(k).expect("a window");
            let total: usize = finder.searches.first().map_or(0, |s| s.hits());
            let title = format!("Search results - ({total} hits)");
            if dock.caption(ui, "search_results", &title, place, &t).close {
                close = true;
            }
            if let Some(run) = self
                .find_results
                .running
                .as_ref()
                .filter(|r| k == 0 && r.listed)
            {
                egui::Panel::top("search_results_progress")
                    .frame(egui::Frame::new().fill(t.soft_bg).inner_margin(2.0))
                    .show(ui, |ui| stop = progress_ui(ui, run));
            }
            // several windows: their tabs at the bottom, as Notepad++
            // docks them together
            if windows.len() > 1 {
                egui::Panel::bottom("search_results_tabs")
                    .frame(egui::Frame::new().fill(t.soft_bg))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for &w in &windows {
                                if ui.selectable_label(w == k, "Search results").clicked() {
                                    pick_tab = Some(w);
                                }
                            }
                        });
                    });
            }
            // "Edit search results": the excerpts instead of the lines
            if let Some(mb) = self
                .find_results
                .finder_mut(k)
                .and_then(|f| f.multibuffer.as_mut())
            {
                mb_action = multibuffer_ui(ui, mb, k, t, &mut mb_focus);
                return;
            }
            let finder = self.find_results.finder(k).expect("a window");
            let area = ui.available_rect_before_wrap();
            // the window's own background: it takes the keyboard and
            // the context menu where no line is
            let bg = ui.interact(area, focus_id(), Sense::click());
            if bg.clicked() {
                bg.request_focus();
            }
            bg.scroll_context_menu(|ui| cmd = show_finder_menu(ui, finder));
            let finder = self.find_results.finder_mut(k).expect("a window");
            let font = FontId::monospace(12.0);
            let current = finder.current;
            let selected = finder
                .sel
                .filter(|(a, c)| a != c)
                .map(|(a, c)| (a.min(c), a.max(c)));
            let caret = finder.sel.map(|(_, c)| c);
            let wrap = finder.wrap;
            let mut clicked: Option<(Row, bool)> = None;
            let mut toggle: Option<Row> = None;
            let mut menu_on: Option<Row> = None;
            let shift = ui.input(|i| i.modifiers.shift);
            let sel_bg = t.selection;
            let focused = ui.memory(|m| m.has_focus(focus_id()));
            let scroll = if wrap {
                egui::ScrollArea::vertical()
            } else {
                egui::ScrollArea::both()
            };
            let scroll = scroll
                .id_salt(("search_results", k))
                .auto_shrink([false, false]);
            let finder = self.find_results.finder(k).expect("a window");
            let shown = finder.shown_rows();
            let in_sel = |r: Row| selected.is_some_and(|(a, b)| (a..=b).contains(&r));
            let text_of = |row: Row| -> egui::WidgetText {
                match row {
                    Row::Search(s) => {
                        let search = &finder.searches[s];
                        let bg = if in_sel(row) {
                            sel_bg
                        } else {
                            roles().search_row
                        };
                        egui::WidgetText::from(
                            egui::RichText::new(format!(
                                "{} {}",
                                if search.collapsed { "⊞" } else { "⊟" },
                                search.header()
                            ))
                            .font(font.clone())
                            .color(roles().changed)
                            .background_color(bg),
                        )
                    }
                    Row::File(s, f) => {
                        let file = &finder.searches[s].files[f];
                        let n = file.count();
                        let mut text = egui::RichText::new(format!(
                            "  {} {} ({} hit{})",
                            if file.collapsed { "⊞" } else { "⊟" },
                            file.name,
                            n,
                            if n == 1 { "" } else { "s" }
                        ))
                        .font(font.clone())
                        .color(roles().good);
                        if in_sel(row) {
                            text = text.background_color(sel_bg);
                        }
                        text.into()
                    }
                    Row::Hit(s, f, h) => {
                        let line_bg = if in_sel(row) {
                            sel_bg
                        } else {
                            Color32::TRANSPARENT
                        };
                        hit_job(&finder.searches[s].files[f].hits[h], &font, t, line_bg).into()
                    }
                }
            };
            let mut draw = |ui: &mut Ui, row: Row, text: egui::WidgetText| {
                let resp = ui.add(egui::Label::new(text).sense(Sense::click()));
                if let Row::Hit(s, f, h) = row {
                    if current == Some((s, f, h)) {
                        ui.painter().rect_stroke(
                            resp.rect,
                            0.0,
                            Stroke::new(1.0, t.text),
                            egui::StrokeKind::Outside,
                        );
                    }
                    if resp.double_clicked() {
                        go = Some((s, f, h));
                    }
                }
                mark_caret(ui, &resp, caret == Some(row) && focused, t.text);
                row_events(
                    &resp,
                    row,
                    shift,
                    &mut clicked,
                    &mut toggle,
                    &mut menu_on,
                    finder,
                    &mut cmd,
                );
            };
            if wrap {
                let growing = k == 0 && self.find_results.running.is_some();
                let measure = |r: Row| match r {
                    Row::Hit(s, f, h) => {
                        let text = &finder.searches[s].files[f].hits[h].text;
                        text.len().min(LONGEST) + LINE_PREFIX
                    }
                    Row::File(s, f) => finder.searches[s].files[f].name.len() + LINE_PREFIX,
                    Row::Search(s) => finder.searches[s].needle.len() + 2 * LINE_PREFIX,
                };
                let id = egui::Id::unique(("search_results_wrapped", k));
                show_wrapped(
                    ui,
                    scroll,
                    id,
                    &font,
                    &shown,
                    growing,
                    measure,
                    |ui, row| {
                        let text = text_of(row);
                        draw(ui, row, text);
                    },
                );
            } else {
                // every line is as high as the next: only those in view
                // are laid out, however many there are
                let height = ui.ctx().fonts_mut(|f| f.row_height(&font));
                // the widest line seen so far: scrolling down does not
                // change how far the lines scroll sideways
                let id = egui::Id::unique(("search_results_width", k));
                let mut width: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
                if shown.is_empty() {
                    width = 0.0;
                }
                scroll.show_rows(ui, height, shown.len(), |ui, range| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.set_min_width(width);
                    for row in shown.range(range) {
                        draw(ui, row, text_of(row));
                    }
                    width = ui.min_rect().width();
                });
                ui.data_mut(|d| d.insert_temp(id, width));
            }
            if let Some(row) = menu_on {
                // a right click leaves the selection as it is; the
                // caret goes there when nothing is selected
                let finder = self.find_results.finder_mut(k).expect("a window");
                if !finder.has_selection() {
                    finder.sel = Some((row, row));
                }
            }
            if let Some((row, extend)) = clicked {
                bg.request_focus();
                let finder = self.find_results.finder_mut(k).expect("a window");
                finder.sel = match (extend, finder.sel) {
                    (true, Some((anchor, _))) => Some((anchor, row)),
                    _ => Some((row, row)),
                };
            }
            if let Some(row) = toggle {
                let finder = self.find_results.finder_mut(k).expect("a window");
                match row {
                    Row::Search(s) => {
                        let x = &mut finder.searches[s].collapsed;
                        *x = !*x;
                    }
                    Row::File(s, f) => {
                        let x = &mut finder.searches[s].files[f].collapsed;
                        *x = !*x;
                    }
                    Row::Hit(..) => {}
                }
            }
        });
        self.panels.dock = dock;
        let ctx = ui.ctx().clone();
        self.find_results.mb_focus = mb_focus;
        match mb_action {
            Some(MbAction::Save) => save_multibuffer(self, &ctx, k),
            Some(MbAction::Discard) => {
                if let Some(mb) = self
                    .find_results
                    .finder_mut(k)
                    .and_then(|f| f.multibuffer.as_mut())
                {
                    mb.discard();
                }
            }
            Some(MbAction::Close) => {
                if let Some(f) = self.find_results.finder_mut(k) {
                    f.multibuffer = None;
                }
            }
            Some(MbAction::Open(file, line)) => open_mb_file(self, k, file, line),
            None => {}
        }
        if stop {
            stop_search(self, &ctx);
        }
        if let Some(c) = cmd {
            finder_command(self, &ctx, k, c);
        }
        if let Some(w) = pick_tab {
            self.find_results.shown = w;
        }
        if close {
            if k == 0 {
                self.find_results.open = false;
            } else {
                self.find_results.others.remove(k - 1);
            }
            self.find_results.shown = 0;
        }
        if let Some((s, f, h)) = go {
            go_to(self, k, s, f, h);
        }
    }

    fn incremental_ui(&mut self, ui: &mut Ui) {
        let Some(mut inc) = self.find_results.incremental.take() else {
            return;
        };
        let mut close = false;
        let mut step: Option<bool> = None;
        let mut changed = false;
        ui.horizontal(|ui| {
            if ui.button("✕").on_hover_text("Close").clicked() {
                close = true;
            }
            ui.label("Find :");
            let mut edit = egui::TextEdit::singleline(&mut inc.text).desired_width(220.0);
            if inc.not_found {
                edit = edit.background_color(roles().not_found);
            }
            let resp = ui.add(edit);
            if inc.focus {
                resp.request_focus();
                inc.focus = false;
            }
            changed |= resp.changed();
            if resp.has_focus() || resp.lost_focus() {
                let (enter, shift, esc) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::Enter),
                        i.modifiers.shift,
                        i.key_pressed(egui::Key::Escape),
                    )
                });
                if esc {
                    close = true;
                } else if enter {
                    step = Some(!shift);
                    resp.request_focus();
                }
            }
            if ui.button("<").on_hover_text("Find Previous").clicked() {
                step = Some(false);
            }
            if ui.button(">").on_hover_text("Find Next").clicked() {
                step = Some(true);
            }
            changed |= ui
                .checkbox(&mut inc.highlight_all, "Highlight all")
                .changed();
            changed |= ui.checkbox(&mut inc.match_case, "Match case").changed();
        });
        if close {
            self.find_results.marking = None;
            self.find_results.going = None;
            self.doc().clear_marks(Some(FIND_MARK_STYLE));
            self.tab().view.focus = true;
            return;
        }
        if changed || step.is_some() {
            self.search_incremental(ui.ctx(), &inc, step, changed);
            return;
        }
        self.find_results.incremental = Some(inc);
    }

    /// Goes to a match of Incremental Search: from where it began while the
    /// text is typed, else the one after or before the selection (`step`).
    fn search_incremental(
        &mut self,
        ctx: &egui::Context,
        inc: &Incremental,
        step: Option<bool>,
        changed: bool,
    ) {
        let q = Query::plain(&inc.text, inc.match_case, false);
        let some = !inc.text.is_empty() && TextFinder::new(&q).is_ok();
        self.find_results.incremental = Some(Incremental {
            not_found: inc.not_found && !inc.text.is_empty(),
            ..inc.clone()
        });
        self.find_results.patient = true;
        if changed {
            self.find_results.marking = None;
            if some && inc.highlight_all {
                let how = Marks {
                    purge: true,
                    bookmark: false,
                    tell: false,
                };
                let len = self.doc().len_bytes();
                mark(self, ctx, q.clone(), (0, len), how);
            } else {
                self.doc().clear_marks(Some(FIND_MARK_STYLE));
            }
        }
        if some {
            let doc = self.doc();
            let from = Begun::of(doc);
            let start = doc.char_to_offset(match step {
                None => inc.start.min(doc.len_chars()),
                // past the match that is selected
                Some(true) => (from.sel.0 + 1).min(doc.len_chars()),
                Some(false) => from.sel.0,
            });
            let back = step == Some(false);
            let goal = Goal::Step { start, back };
            let work = quick_find::Go { query: q, goal };
            go(self, ctx, from, Why::Incremental, work);
        } else {
            self.find_results.going = None;
            let s = inc.start;
            self.doc().select(s, s);
        }
        self.find_results.patient = false;
    }
}

/// Find in Files at work: the Stop button and how far it is. True when
/// Stop is clicked.
fn progress_ui(ui: &mut Ui, run: &Running) -> bool {
    let p = &run.progress;
    let (searched, total) = (p.searched(), p.total());
    ui.horizontal(|ui| {
        let stop = ui
            .button("Stop")
            .on_hover_text("Stop searching and keep what was found")
            .clicked();
        ui.busy();
        ui.label(if total == 0 {
            "Fetching the files from the server...".to_string()
        } else if p.is_listed() {
            format!("Searching: {searched} of {total} files")
        } else {
            format!("Searching: {searched} files so far")
        });
        stop
    })
    .inner
}

/// What a click does on a line: the caret (Shift: the selection) goes
/// there, a header folds or unfolds, a right click opens the menu.
#[allow(clippy::too_many_arguments)]
fn row_events(
    resp: &egui::Response,
    row: Row,
    shift: bool,
    clicked: &mut Option<(Row, bool)>,
    toggle: &mut Option<Row>,
    menu_on: &mut Option<Row>,
    finder: &Finder,
    cmd: &mut Option<FinderCmd>,
) {
    if resp.clicked() {
        *clicked = Some((row, shift));
        if !shift && !matches!(row, Row::Hit(..)) {
            *toggle = Some(row);
        }
    }
    if resp.secondary_clicked() {
        *menu_on = Some(row);
    }
    resp.scroll_context_menu(|ui| {
        if let Some(c) = show_finder_menu(ui, finder) {
            *cmd = Some(c);
        }
    });
}

/// The caret's line, while the window has the keyboard: a dotted frame.
fn mark_caret(ui: &Ui, resp: &egui::Response, on: bool, color: Color32) {
    if on {
        ui.painter().rect_stroke(
            resp.rect,
            0.0,
            Stroke::new(1.0, color.gamma_multiply(0.5)),
            egui::StrokeKind::Inside,
        );
    }
}

/// Chars of a found line that are shown, as many as in Notepad++
/// (`SC_SEARCHRESULT_LINEBUFFERMAXLENGTH`). Copy gives the whole line.
const LONGEST: usize = 2048;
/// About the chars before a line's text.
const LINE_PREFIX: usize = 20;

/// About how high the lines of a wrapped list are, in lines of text: known
/// without laying them out. Kept from frame to frame.
#[derive(Clone, Default)]
struct Heights {
    /// What they were made for: the chars across, and the lines.
    of: (usize, u64),
    len: usize,
    /// The height before every [`Heights::BLOCK`]th line, and of all.
    before: std::sync::Arc<Vec<u64>>,
}

impl Heights {
    const BLOCK: usize = 256;

    fn new(of: (usize, u64), rows: &Rows, height: impl Fn(Row) -> usize) -> Heights {
        let mut before = Vec::with_capacity(rows.len() / Heights::BLOCK + 2);
        let mut sum = 0;
        for (i, r) in rows.range(0..rows.len()).enumerate() {
            if i % Heights::BLOCK == 0 {
                before.push(sum);
            }
            sum += height(r) as u64;
        }
        before.push(sum);
        Heights {
            of,
            len: rows.len(),
            before: before.into(),
        }
    }

    fn all(&self) -> u64 {
        self.before.last().copied().unwrap_or(0)
    }

    /// Whether they will do for a list `len` lines long that gets more
    /// lines every moment: worked out for each of them, they would hold up
    /// the search.
    fn near(&self, len: usize) -> bool {
        self.len <= len && len - self.len <= self.len / 4
    }

    /// The line at height `y`, and how much of it is above `y` (0 to 1).
    fn at(&self, y: f64, rows: &Rows, height: impl Fn(Row) -> usize) -> (usize, f32) {
        let whole = y.max(0.0) as u64;
        let block = self.before.partition_point(|b| *b <= whole).max(1) - 1;
        let from = block * Heights::BLOCK;
        let mut top = self.before.get(block).copied().unwrap_or(0);
        for (i, r) in (from..).zip(rows.range(from..rows.len())) {
            let high = height(r) as u64;
            if top + high > whole {
                return (i, ((y - top as f64) / high as f64).clamp(0.0, 1.0) as f32);
            }
            top += high;
        }
        (rows.len(), 0.0)
    }
}

/// The lines wrapped, each as high as it needs to be. Only those in view
/// are laid out: how far the list is scrolled says at which line it
/// begins, by [`Heights`]. A long list can be scrolled until its last line
/// is on top, since the heights are not exact. `growing`: a search adds to
/// them.
#[allow(clippy::too_many_arguments)]
fn show_wrapped(
    ui: &mut Ui,
    scroll: egui::ScrollArea,
    id: egui::Id,
    font: &FontId,
    rows: &Rows,
    growing: bool,
    chars: impl Fn(Row) -> usize,
    mut draw: impl FnMut(&mut Ui, Row),
) {
    /// As many are laid out all at once.
    const FEW: usize = 500;
    if rows.len() <= FEW {
        scroll.show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for row in rows.range(0..rows.len()) {
                draw(ui, row);
            }
        });
        return;
    }
    let (high, wide) = ui
        .ctx()
        .fonts_mut(|f| (f.row_height(font), f.glyph_width(font, '0')));
    let high = high + ui.spacing().item_spacing.y;
    let across = ((ui.available_width() / wide) as usize).max(10);
    let height = |r: Row| chars(r).div_ceil(across).max(1);
    let of = (across, rows.shape());
    let heights = ui
        .data(|d| d.get_temp::<Heights>(id))
        .filter(|h| h.of == of || (growing && h.of.0 == across && h.near(rows.len())))
        .unwrap_or_else(|| Heights::new(of, rows, height));
    ui.data_mut(|d| d.insert_temp(id, heights.clone()));
    scroll.show_viewport(ui, |ui, view| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let all = heights.all() + rows.len().saturating_sub(heights.len) as u64;
        let all = all as f64 * f64::from(high) + f64::from(view.height() - high);
        ui.set_height(all as f32);
        let (first, above) = heights.at(f64::from(view.min.y / high), rows, height);
        let place = egui::Rect::from_min_size(
            ui.max_rect().min + egui::vec2(0.0, view.min.y),
            egui::vec2(ui.available_width(), view.height()),
        );
        // the first line is laid out twice: once to know how high it is
        let id = id.with("first");
        let mut lines = rows.range(first..rows.len());
        let Some(row) = lines.next() else { return };
        let was: f32 = ui
            .data(|d| d.get_temp::<(usize, usize, f32)>(id))
            .filter(|w| (w.0, w.1) == (first, across))
            .map_or(high, |w| w.2);
        let top = place.min - egui::vec2(0.0, above * was);
        let area = egui::Rect::from_min_max(top, place.max);
        // (a child that takes no room: the list's height is set already)
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(area));
        draw(ui, row);
        let now = ui.cursor().top() - top.y;
        if (now - was).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, (first, across, now)));
            ui.ctx().request_discard("the height of a wrapped line");
        }
        for row in lines {
            if ui.cursor().top() > place.max.y {
                break;
            }
            draw(ui, row);
        }
    });
}

/// `\tLine n: text`, the matches in red on yellow.
fn hit_job(
    hit: &Hit,
    font: &FontId,
    t: crate::theme::Theme,
    line_bg: Color32,
) -> egui::text::LayoutJob {
    let prefix = format!("\tLine {}: ", hit.line + 1);
    let mut job = egui::text::LayoutJob::default();
    let fmt = |c: Color32, bg: Color32| egui::TextFormat {
        font_id: font.clone(),
        color: c,
        background: bg,
        ..Default::default()
    };
    // (a line of a minified file can be megabytes)
    let mut chars: Vec<char> = hit.text.chars().take(LONGEST + 1).collect();
    if chars.len() > LONGEST {
        chars.truncate(LONGEST - 3);
        chars.extend("...".chars());
    }
    job.append(&prefix, 0.0, fmt(t.dim_text, line_bg));
    let mut ranges: Vec<(usize, usize)> = std::iter::once(hit.cols)
        .chain(hit.more.iter().copied())
        .collect();
    ranges.sort_unstable();
    let mut at = 0;
    for (a, b) in ranges {
        let a = a.clamp(at, chars.len());
        let b = b.clamp(a, chars.len());
        job.append(
            &chars[at..a].iter().collect::<String>(),
            0.0,
            fmt(t.text, line_bg),
        );
        job.append(
            &chars[a..b].iter().collect::<String>(),
            0.0,
            fmt(roles().on_found, roles().found),
        );
        at = b;
    }
    job.append(
        &chars[at..].iter().collect::<String>(),
        0.0,
        fmt(t.text, line_bg),
    );
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wildcard("*.rs", "main.rs"));
        assert!(!wildcard("*.rs", "main.rsx"));
        assert!(wildcard("*.*", "Makefile"));
        assert!(wildcard("ma?n.*", "main.c"));
    }

    #[test]
    fn searches_utf16_files_but_not_binary_ones() {
        use nex_core::Encoding;
        for encoding in [Encoding::Utf16LeBom, Encoding::Utf16BeBom] {
            let bytes = nex_core::encode("one naïve line", encoding);
            assert_eq!(text_of(bytes).as_deref(), Some("one naïve line"));
        }
        assert_eq!(text_of(b"MZ\x90\0\x03\0\0\0one".to_vec()), None);
    }

    #[test]
    fn header_counts() {
        let s = Search {
            title: None,
            needle: "x".into(),
            files: vec![FileHits {
                name: "a".into(),
                path: None,
                tab: None,
                hits: vec![
                    Hit {
                        line: 0,
                        cols: (0, 1),
                        text: "x".into(),
                        more: Vec::new(),
                    },
                    Hit {
                        line: 1,
                        cols: (0, 1),
                        text: "x".into(),
                        more: Vec::new(),
                    },
                ]
                .into(),
                collapsed: false,
                notes: Vec::new(),
            }],
            searched: 3,
            collapsed: false,
            status: Status::Done,
        };
        assert_eq!(s.header(), "Search \"x\" (2 hits in 1 file of 3 searched)");
    }

    fn finder() -> Finder {
        let hit = |line: usize, text: &str| Hit {
            line,
            cols: (0, 1),
            text: text.into(),
            more: Vec::new(),
        };
        let file = |name: &str, hits: Vec<Hit>| FileHits {
            name: name.into(),
            path: Some(PathBuf::from(name)),
            tab: None,
            hits: hits.into(),
            collapsed: false,
            notes: Vec::new(),
        };
        Finder {
            searches: vec![
                Search {
                    title: None,
                    needle: "x".into(),
                    files: vec![
                        file("/a.txt", vec![hit(0, "x1"), hit(0, "x1"), hit(4, "x2")]),
                        file("/b.txt", vec![hit(2, "x3")]),
                    ],
                    searched: 2,
                    collapsed: false,
                    status: Status::Done,
                },
                Search {
                    title: None,
                    needle: "y".into(),
                    files: vec![],
                    searched: 2,
                    collapsed: true,
                    status: Status::Done,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn finder_copies_like_notepad_plus_plus() {
        let mut f = finder();
        // caret on the search line: every found line under it, once each
        f.sel = Some((Row::Search(0), Row::Search(0)));
        assert_eq!(f.copy_lines().as_deref(), Some("x1\r\nx2\r\nx3\r\n"));
        assert_eq!(f.copy_verbatim(), None);
        // caret on a file: that file's lines
        f.sel = Some((Row::File(0, 1), Row::File(0, 1)));
        assert_eq!(f.copy_lines().as_deref(), Some("x3\r\n"));
        // a search without hits: nothing
        f.sel = Some((Row::Search(1), Row::Search(1)));
        assert_eq!(f.copy_lines(), None);
        // a selection: the lines in it
        f.sel = Some((Row::Hit(0, 0, 2), Row::Hit(0, 1, 0)));
        assert_eq!(f.copy_lines().as_deref(), Some("x2\r\nx3\r\n"));
        assert_eq!(
            f.copy_verbatim().as_deref(),
            Some("\tLine 5: x2\r\n  /b.txt (1 hit)\r\n\tLine 3: x3")
        );
    }

    #[test]
    fn finder_paths() {
        let mut f = finder();
        assert_eq!(f.paths(true), vec!["/a.txt", "/b.txt"]);
        // a file's own line counts only at the end of the selection
        f.sel = Some((Row::Search(0), Row::File(0, 0)));
        assert_eq!(f.paths(false), vec!["/a.txt"]);
        f.sel = Some((Row::File(0, 1), Row::Search(0)));
        assert_eq!(f.paths(false), vec!["/a.txt", "/b.txt"]);
        f.sel = Some((Row::Search(1), Row::File(0, 1)));
        assert_eq!(f.paths(false), vec!["/b.txt"]);
        f.sel = Some((Row::Hit(0, 1, 0), Row::Hit(0, 1, 0)));
        assert_eq!(f.paths(false), vec!["/b.txt"]);
    }

    #[test]
    fn finder_fold_select_delete_clear() {
        let mut f = finder();
        f.fold_all(true);
        assert!(f.searches.iter().all(|s| s.collapsed));
        assert!(f.searches[0].files.iter().all(|x| x.collapsed));
        f.fold_all(false);
        assert!(!f.searches[1].collapsed && !f.searches[0].files[0].collapsed);
        f.select_all();
        assert_eq!(f.sel, Some((Row::Search(0), Row::Search(1))));
        assert!(f.has_selection());
        f.sel = Some((Row::Hit(0, 0, 2), Row::Hit(0, 0, 2)));
        f.delete_at_caret();
        assert_eq!(f.searches[0].files[0].hits.len(), 2);
        assert_eq!(f.sel, Some((Row::File(0, 1), Row::File(0, 1))));
        f.delete_at_caret();
        assert_eq!(f.searches[0].files.len(), 1);
        f.clear();
        assert!(f.searches.is_empty() && f.sel.is_none());
    }

    /// The lines worked out from the headers are those of a full list.
    #[test]
    fn rows_are_not_listed_one_by_one() {
        let mut f = finder();
        let search = f.searches[0].clone();
        f.searches.push(search);
        let file = f.searches[0].files[1].clone();
        f.searches[2].files.insert(1, file);
        f.searches[2].files[1].collapsed = true;
        for folded in [true, false] {
            let mut all = Vec::new();
            for (s, search) in f.searches.iter().enumerate() {
                all.push(Row::Search(s));
                if search.collapsed && !folded {
                    continue;
                }
                for (n, file) in search.files.iter().enumerate() {
                    all.push(Row::File(s, n));
                    if folded || !file.collapsed {
                        all.extend((0..file.hits.len()).map(|h| Row::Hit(s, n, h)));
                    }
                }
            }
            let rows = f.list_rows(folded);
            assert_eq!(rows.len(), all.len());
            assert!(all.is_sorted());
            for a in 0..=all.len() {
                assert_eq!(rows.get(a), all.get(a).copied());
                for b in a..=all.len() {
                    assert_eq!(rows.range(a..b).collect::<Vec<_>>(), all[a..b]);
                }
            }
            for (i, r) in all.iter().enumerate() {
                assert_eq!(rows.position(*r), i);
            }
        }
        let rows = f.rows();
        // the first search, its first file, the search without files
        let last = |r: Row| rows.get(rows.last_below(rows.position(r)));
        assert_eq!(last(Row::Search(0)), Some(Row::Hit(0, 1, 0)));
        assert_eq!(last(Row::File(0, 0)), Some(Row::Hit(0, 0, 2)));
        assert_eq!(last(Row::Search(1)), Some(Row::Search(1)));
        assert_eq!(last(Row::Search(2)), Some(Row::Hit(2, 2, 0)));
        assert!(Finder::default().rows().get(0).is_none());
    }

    #[test]
    fn heights_say_which_line_is_on_top() {
        let mut f = finder();
        let hits = f.searches[0].files[0].hits.to_vec();
        f.searches[0].files[0].hits = hits.iter().cycle().take(5000).cloned().collect();
        let rows = f.rows();
        let height = |r: Row| match r {
            Row::Hit(_, _, h) => h % 3 + 1,
            _ => 1,
        };
        let heights = Heights::new((80, rows.shape()), &rows, height);
        let mut top = 0;
        for (i, r) in rows.range(0..rows.len()).enumerate() {
            let high = height(r);
            assert_eq!(heights.at(top as f64, &rows, height), (i, 0.0));
            let (line, above) = heights.at(top as f64 + high as f64 / 2.0, &rows, height);
            assert_eq!((line, above), (i, 0.5));
            top += high;
        }
        assert_eq!(heights.all(), top as u64);
        assert!(heights.near(rows.len()) && heights.near(rows.len() + 1000));
        assert!(!heights.near(rows.len() - 1) && !heights.near(rows.len() * 2));
        assert_eq!(heights.at(top as f64 + 9.0, &rows, height).0, rows.len());
    }

    #[test]
    fn a_very_long_line_is_shown_in_part() {
        let hit = Hit {
            line: 0,
            cols: (1, 3),
            text: "\u{17e}".repeat(1_000_000).into(),
            more: vec![(900_000, 900_002)],
        };
        let theme = crate::theme::Theme::new(crate::theme::Mode::Light);
        let job = hit_job(&hit, &FontId::monospace(12.0), theme, Color32::TRANSPARENT);
        let shown = job.text.strip_prefix("\tLine 1: ").unwrap();
        assert_eq!(shown.chars().count(), LONGEST);
        assert!(shown.ends_with("\u{17e}..."));
    }

    #[test]
    fn finder_menu_follows_the_window() {
        let mut f = finder();
        let titles: Vec<&str> = finder_menu(&f).iter().map(|m| m.0).collect();
        assert_eq!(
            titles,
            [
                "Find in these search results...",
                "",
                "Fold all",
                "Unfold all",
                "",
                "Copy",
                "Copy Selected Line(s)",
                "Copy Selected Pathname(s)",
                "Select All",
                "Clear all",
                "",
                "Open Selected Pathname(s)",
                "",
                "Word wrap long lines",
                "Purge for every search",
                "",
                "Edit search results",
            ]
        );
        f.volatile = true;
        f.purge = true;
        let m = finder_menu(&f);
        assert_eq!(m[1].0, "Close these search results");
        let clear = m.iter().find(|x| x.0 == "Clear all").unwrap();
        assert!(!clear.2);
        let purge = m.iter().find(|x| x.0 == "Purge for every search").unwrap();
        assert!(!purge.2 && !purge.3);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn files_with_filters() {
        let dir = std::env::temp_dir().join(format!("nex_fif_{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("sub"));
        let _ = std::fs::create_dir_all(dir.join(".hid"));
        for f in ["a.rs", "b.txt", "sub/c.rs", ".hid/d.rs"] {
            let _ = std::fs::write(dir.join(f), "x");
        }
        let names = |v: Vec<PathBuf>| -> Vec<String> {
            v.iter()
                .map(|p| {
                    p.strip_prefix(&dir)
                        .unwrap()
                        .display()
                        .to_string()
                        .replace('\\', "/")
                })
                .collect()
        };
        assert_eq!(names(files_in(&dir, "*.rs", false, false)), ["a.rs"]);
        assert_eq!(
            names(files_in(&dir, "*.rs", true, false)),
            ["a.rs", "sub/c.rs"]
        );
        assert_eq!(names(files_in(&dir, "*.* !*.txt", true, true)).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
