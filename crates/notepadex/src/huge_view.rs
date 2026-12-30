//! Beyond Notepad++: files too large to load open at once and stay on the
//! disk. A file of 512 MB or more is shown by this view in place of the
//! editor: [`nex_core::huge::HugeDoc`] reads the lines on screen from the
//! file, keeps the edits in memory and writes a new file on Save.
//!
//! It has what a log or a dump needs: scrolling anywhere, line numbers,
//! Go to (a line, `+n`, `-n` or `50%`), Find with match case, whole word
//! and regular expressions, a count of the matches, Replace and Replace
//! All, typing, cut, copy, paste, undo and redo, word wrap, Encode in, and
//! View > Monitoring. Searches, Replace All and Save run in the background
//! and can be cancelled. Its language is highlighted, its blocks fold one
//! at a time, and macros are recorded and played ([`code`]). What needs the
//! whole text (Fold All, plugins...) needs "Open in Editor", which loads
//! the file as before.
//!
//! Unsaved changes are kept on the disk as they are made, and come back
//! after a crash ([`kept`]).
//!
//! The tab's document is a stand-in without text
//! ([`nex_core::Document::outside`]).

mod code;
#[cfg(not(target_arch = "wasm32"))]
pub mod kept;

pub(crate) use code::udl_colors;
pub use code::{play, run_macro};

use crate::app::App;
#[cfg(not(target_arch = "wasm32"))]
use crate::file_watch::Stamp;
use crate::wrap_bar::{self, Bar};
use code::Folds;
use egui::{pos2, vec2, Color32, Event, FontId, Key, Pos2, Rect, Sense, Stroke, Ui};
use nex_core::huge::{
    Codec, HugeDoc, Progress, Query, Replaced, Replacement, Saved, Select, Snapshot,
};
use nex_core::{is_word_char, Document};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Shows the file whole in the editor, or on demand here.
pub const CMD_ON_DEMAND: i32 = 917_000;
const CMD_FIND: i32 = 917_001;
const CMD_REPLACE: i32 = 917_002;
const CMD_FIND_NEXT: i32 = 917_003;
const CMD_FIND_PREV: i32 = 917_004;
const CMD_GOTO: i32 = 917_005;
const CMD_UNDO: i32 = 917_006;
const CMD_REDO: i32 = 917_007;
const CMD_CUT: i32 = 917_008;
const CMD_COPY: i32 = 917_009;
const CMD_DELETE: i32 = 917_010;
const CMD_SELECT_ALL: i32 = 917_011;
/// A command that needs the whole text.
const CMD_UNAVAILABLE: i32 = 917_012;
const CMD_FOLD: i32 = 917_013;
const CMD_UNFOLD: i32 = 917_014;
const CMD_UNFOLD_ALL: i32 = 917_015;

/// Files of this size and more are opened on demand.
pub const THRESHOLD: u64 = 512 * 1024 * 1024;
/// The most text Copy puts on the clipboard.
const MAX_COPY: u64 = 256 * 1024 * 1024;
/// The most matches Replace All replaces, and the most whose places are
/// kept for "3 of 120".
const MAX_MATCHES: u64 = 5_000_000;

pub fn handles(id: i32) -> bool {
    (CMD_ON_DEMAND..=CMD_UNFOLD_ALL).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [("Huge File: Open on Demand / in Editor", CMD_ON_DEMAND)]
        .into_iter()
        .map(|(t, id)| (t.to_string(), id))
}

#[derive(Default)]
pub struct Huge {
    /// Wakes the window when background work is done.
    ctx: egui::Context,
    views: HashMap<u64, View>,
    /// Files the user wants in the editor, and smaller ones here.
    in_editor: HashSet<PathBuf>,
    on_demand: HashSet<PathBuf>,
    /// Where the caret goes in a tab that has not been shown yet: a
    /// session's, or the command line's.
    restore: HashMap<u64, Place>,
    /// The unsaved changes on the disk.
    #[cfg(not(target_arch = "wasm32"))]
    kept: kept::State,
}

/// Where to put the caret of a file once it is open.
#[derive(Clone, Copy)]
pub enum Place {
    /// Anchor and caret, as byte offsets.
    Select(u64, u64),
    /// Line and column, from 0.
    Line(u64, usize),
    End,
}

// ----- work in the background ---------------------------------------------------

enum Done {
    Found(std::io::Result<Option<Range<u64>>>, u64),
    Replaced(std::io::Result<(Replaced, u64)>, u64),
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Saved(
        std::io::Result<Saved>,
        u64,
        Option<PathBuf>,
        Option<nex_core::huge::Stamp>,
    ),
}

struct Job {
    what: &'static str,
    progress: Arc<Progress>,
    done: Receiver<Done>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl Job {
    fn start(
        ctx: &egui::Context,
        what: &'static str,
        work: impl FnOnce(&Progress) -> Done + Send + 'static,
    ) -> Job {
        let progress = Arc::new(Progress::default());
        let (tx, done) = channel();
        let (p, ctx) = (progress.clone(), ctx.clone());
        crate::platform::on_thread(move || {
            let _ = tx.send(work(&p));
            ctx.request_repaint();
        });
        Job {
            what,
            progress,
            done,
        }
    }

    fn saves(&self) -> bool {
        self.what == "Saving"
    }
}

/// All matches of a query, counted in the background.
struct Count {
    /// The query and the document revision it was made for.
    key: (FindKey, u64),
    progress: Arc<Progress>,
    /// Where the first [`MAX_MATCHES`] begin, and how many there are.
    found: Arc<Mutex<(Vec<u64>, u64)>>,
    finished: Arc<AtomicBool>,
}

impl Drop for Count {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[derive(Clone, PartialEq, Default)]
struct FindKey {
    text: String,
    case: bool,
    word: bool,
    regex: bool,
    encoding: Option<nex_core::Encoding>,
}

#[derive(Default)]
struct Find {
    open: bool,
    replacing: bool,
    focus: bool,
    key: FindKey,
    with: String,
    /// The query made from `key`, or what is wrong with it.
    query: Option<(FindKey, Result<Query, String>)>,
    count: Option<Count>,
    /// The last search found nothing.
    missed: bool,
}

impl Find {
    fn query(&mut self, codec: Codec) -> Result<Query, String> {
        self.key.encoding = Some(codec.encoding);
        if self.query.as_ref().is_none_or(|(k, _)| *k != self.key) {
            let k = &self.key;
            let q = Query::new(&k.text, k.case, k.word, k.regex, codec);
            self.query = Some((k.clone(), q));
        }
        self.query.as_ref().unwrap().1.clone()
    }
}

// ----- rows ----------------------------------------------------------------------

/// A character on screen.
#[derive(Clone, Copy, Debug)]
struct Cell {
    /// From the start of the row, in bytes.
    at: u32,
    col: u32,
    width: u8,
    c: char,
}

/// A row on screen: a line, or a part of a long or wrapped one.
#[derive(Clone, Debug)]
struct Row {
    start: u64,
    /// Where its text ends (before the line break).
    end: u64,
    /// Whether a line begins here.
    line: bool,
    /// The line goes on in the next row.
    soft: bool,
    cells: Vec<Cell>,
    cols: usize,
}

impl Row {
    fn col_of(&self, pos: u64) -> usize {
        let at = pos.saturating_sub(self.start) as u32;
        let i = self.cells.partition_point(|c| c.at < at);
        self.cells.get(i).map_or(self.cols, |c| c.col as usize)
    }

    /// The position nearest to column `col` (a fraction is within a
    /// character).
    fn hit(&self, col: f32) -> u64 {
        let i = self
            .cells
            .partition_point(|c| c.col as f32 + c.width as f32 / 2.0 <= col);
        match (self.cells.get(i), self.cells.last()) {
            (Some(c), _) => self.start + c.at as u64,
            // the end of a part of a line is the start of the next row
            (None, Some(last)) if self.soft => self.start + last.at as u64,
            _ => self.end,
        }
    }
}

/// How rows are laid out: columns to a tab stop, and to wrap at.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Shape {
    tab: usize,
    wrap: Option<usize>,
}

/// The rows on screen of the row of the document that begins at `start`,
/// and where the next one begins.
fn lay_out(s: &Snapshot, start: u64, shape: Shape) -> (Vec<Row>, Option<u64>) {
    let (end, next) = s.row_end(start);
    let chars = s.codec().chars(&s.read(start..end));
    let limit = shape.wrap.unwrap_or(usize::MAX).max(8);
    let new_row = |at: u32, line: bool| Row {
        start: start + at as u64,
        end,
        line,
        soft: next == Some(end),
        cells: Vec::new(),
        cols: 0,
    };
    let mut rows: Vec<Row> = Vec::new();
    let mut row = new_row(0, s.is_line_start(start));
    for (at, c) in chars {
        let width_at = |col: usize| match c {
            '\t' => shape.tab - col % shape.tab,
            c if c.is_control() => 1,
            c => unicode_width::UnicodeWidthChar::width(c).unwrap_or(1),
        };
        let mut width = width_at(row.cols);
        if row.cols + width > limit && !row.cells.is_empty() {
            // back to the last space, when there is one
            let cut = row
                .cells
                .iter()
                .rposition(|c| c.c == ' ' || c.c == '\t')
                .map(|i| i + 1)
                .filter(|&i| i < row.cells.len() && c != ' ')
                .unwrap_or(row.cells.len());
            let moved = row.cells.split_off(cut);
            let base = (row.start - start) as u32;
            let first = moved.first().map_or(at, |c| base + c.at);
            let mut below = new_row(first, false);
            for c in moved {
                below.cells.push(Cell {
                    at: base + c.at - first,
                    col: below.cols as u32,
                    ..c
                });
                below.cols += c.width as usize;
            }
            row.cols = row
                .cells
                .last()
                .map_or(0, |c| c.col as usize + c.width as usize);
            row.end = start + first as u64;
            row.soft = true;
            rows.push(std::mem::replace(&mut row, below));
            width = width_at(row.cols);
        }
        row.cells.push(Cell {
            at: at - (row.start - start) as u32,
            col: row.cols as u32,
            width: width as u8,
            c,
        });
        row.cols += width;
    }
    rows.push(row);
    (rows, next)
}

/// The row on screen that shows `pos`.
fn row_of(s: &Snapshot, pos: u64, shape: Shape) -> Row {
    let (mut rows, _) = lay_out(s, s.row_start(pos), shape);
    let i = rows.partition_point(|r| r.start <= pos).max(1) - 1;
    rows.swap_remove(i)
}

fn row_after(s: &Snapshot, row: &Row, shape: Shape, folds: &Folds) -> Option<Row> {
    if row.soft {
        return Some(row_of(s, row.end, shape));
    }
    let (_, next) = s.row_end(s.row_start(row.start));
    let next = past_folds(s, next, folds)?;
    Some(lay_out(s, next, shape).0.swap_remove(0))
}

fn row_before(s: &Snapshot, row: &Row, shape: Shape, folds: &Folds) -> Option<Row> {
    (row.start > s.start()).then(|| row_of(s, folds.before(row.start - 1), shape))
}

/// The start of the next line that shows, given that of the next line.
fn past_folds(s: &Snapshot, next: Option<u64>, folds: &Folds) -> Option<u64> {
    let at = next?;
    let shown = folds.after(at);
    // a fold up to the end of the file has nothing after it
    (shown == at || shown < s.len()).then_some(shown)
}

// ----- the view ----------------------------------------------------------------------

/// The rows on screen and what they were made from.
struct Shown {
    key: (u64, u64, usize, Shape),
    rows: Vec<Row>,
    /// The number of the first row's line (from 0), when known.
    line: Option<u64>,
    /// The bytes on screen.
    range: Range<u64>,
    matches: Option<(FindKey, Vec<Range<u64>>)>,
}

struct View {
    /// The stand-in this was made for: another one after a reload.
    outside: u64,
    doc: Result<HugeDoc, String>,
    /// The start of the first row on screen, and the part of a row that was
    /// scrolled on top of it: it shows once there is a whole one.
    top: u64,
    above: f32,
    /// The first column on screen.
    left: f32,
    /// The column Up and Down keep to.
    goal: Option<usize>,
    /// Whether the text had the keyboard in the last frame.
    focused: bool,
    /// Scroll to the caret: as little as needed, or to the middle.
    reveal: Option<bool>,
    shown: Option<Shown>,
    goto: String,
    goto_focus: bool,
    /// A line to go to once the lines are counted that far.
    waiting: Option<(u64, usize)>,
    find: Find,
    job: Option<Job>,
    /// What a double click selected; dragging then goes by words.
    drag: Option<Range<u64>>,
    text_rows: usize,
    folds: Folds,
    /// The part around the rows on screen, read as code, and the colours of
    /// the rows.
    part: Option<code::Part>,
    colors: code::Colors,
    /// A character that was typed or put in by Replace and that the
    /// encoding cannot hold: to be told of.
    lost: Option<char>,
}

impl View {
    fn new(outside: u64, doc: Result<HugeDoc, String>) -> View {
        let top = doc.as_ref().map_or(0, |d| d.snapshot().start());
        View {
            outside,
            doc,
            top,
            above: 0.0,
            left: 0.0,
            goal: None,
            focused: false,
            reveal: None,
            shown: None,
            goto: String::new(),
            goto_focus: false,
            waiting: None,
            find: Find::default(),
            job: None,
            drag: None,
            text_rows: 1,
            folds: Folds::default(),
            part: None,
            colors: Vec::new(),
            lost: None,
        }
    }

    fn saving(&self) -> bool {
        self.job.as_ref().is_some_and(Job::saves)
    }

    fn select(&mut self, anchor: u64, caret: u64) {
        if let Ok(d) = &mut self.doc {
            d.sel = Select { anchor, caret };
        }
        self.goal = None;
        self.reveal = Some(false);
        self.waiting = None;
    }

    fn move_to(&mut self, pos: u64, extend: bool) {
        let anchor = match &self.doc {
            Ok(d) if extend => d.sel.anchor,
            _ => pos,
        };
        self.select(anchor, pos);
    }

    /// Replaces the selection (or `range`) with `text`.
    fn edit(&mut self, range: Option<Range<u64>>, text: &str, typing: bool) {
        if let Ok(d) = &mut self.doc {
            let range = range.unwrap_or(d.sel.range());
            nex_core::lost_characters(text, d.encoding(), |c| self.lost = Some(c));
            let len = d.snapshot().codec().encode(text).len() as u64;
            self.folds.follow(&range, len);
            d.replace(range, text, typing);
        }
        self.goal = None;
        self.reveal = Some(false);
    }

    /// Goes to a place, or notes it down until its line is counted.
    fn go(&mut self, place: Place) {
        let Ok(d) = &self.doc else { return };
        let s = d.snapshot().clone();
        match place {
            Place::Select(a, c) => self.select(s.snap(a), s.snap(c)),
            Place::End => self.select(s.len(), s.len()),
            Place::Line(line, col) => match s.line_start(line) {
                Some(at) => {
                    let row = row_of(&s, at, Shape { tab: 1, wrap: None });
                    let at = row.start
                        + row
                            .cells
                            .get(col)
                            .map_or(row.end - row.start, |c| c.at as u64);
                    self.select(at, at);
                }
                None => {
                    self.waiting = Some((line, col));
                    return;
                }
            },
        }
        self.reveal = Some(true);
    }

    /// What was typed into Go to: a line, `+n`, `-n` or a percentage.
    fn go_typed(&mut self) -> Result<(), &'static str> {
        const HELP: &str = "Go to: type a line, +n or -n, or a place such as 50%";
        let text: String = self
            .goto
            .chars()
            .filter(|c| !matches!(c, ' ' | ',' | '_'))
            .collect();
        let Ok(d) = &self.doc else { return Ok(()) };
        let s = d.snapshot().clone();
        if let Some(p) = text.strip_suffix('%') {
            let p: f64 = p.parse().map_err(|_| HELP)?;
            if !(0.0..=100.0).contains(&p) {
                return Err(HELP);
            }
            let at = s.row_start((s.len() as f64 * p / 100.0) as u64);
            self.go(Place::Select(at, at));
            return Ok(());
        }
        let n: u64 = text
            .trim_start_matches(['+', '-'])
            .parse()
            .map_err(|_| HELP)?;
        let here = || {
            s.line_of(d.sel.caret)
                .ok_or("The lines up to here are still being counted")
        };
        let line = match text.as_bytes()[0] {
            b'+' => here()?.saturating_add(n),
            b'-' => here()?.saturating_sub(n),
            _ => n.saturating_sub(1),
        };
        self.go(Place::Line(line, 0));
        Ok(())
    }

    // ----- find -----

    /// Looks for the text in the find bar, and counts it.
    fn find_next(&mut self, ctx: &egui::Context, backward: bool) {
        let Ok(d) = &self.doc else { return };
        if self.find.key.text.is_empty() {
            self.find.open = true;
            self.find.focus = true;
            return;
        }
        if self.saving() {
            return;
        }
        let snap = d.snapshot().clone();
        let Ok(query) = self.find.query(snap.codec()) else {
            return;
        };
        let (sel, revision) = (d.sel.range(), d.revision());
        self.find.missed = false;
        self.count(ctx);
        let from = if backward { sel.start } else { sel.end };
        self.job = Some(Job::start(ctx, "Searching", move |p| {
            Done::Found(snap.find(&query, from, backward, true, p), revision)
        }));
    }

    /// Counts the matches, unless that is done.
    fn count(&mut self, ctx: &egui::Context) {
        let Ok(d) = &self.doc else { return };
        let snap = d.snapshot().clone();
        let Ok(query) = self.find.query(snap.codec()) else {
            return;
        };
        let key = (self.find.key.clone(), d.revision());
        if self.find.count.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        let count = Count {
            key,
            progress: Default::default(),
            found: Default::default(),
            finished: Default::default(),
        };
        let (progress, found, finished) = (
            count.progress.clone(),
            count.found.clone(),
            count.finished.clone(),
        );
        let ctx = ctx.clone();
        crate::platform::on_thread(move || {
            let all = snap.find_all(&query, &progress, |starts| {
                let mut f = found.lock().unwrap_or_else(|e| e.into_inner());
                let room = (MAX_MATCHES as usize).saturating_sub(f.0.len());
                f.0.extend(&starts[..starts.len().min(room)]);
                f.1 += starts.len() as u64;
            });
            finished.store(all.is_ok(), Ordering::Release);
            ctx.request_repaint();
        });
        self.find.count = Some(count);
    }

    /// Whether the selection is a match of the find bar's text.
    fn on_match(&mut self) -> bool {
        let Ok(d) = &self.doc else { return false };
        let (s, sel) = (d.snapshot().clone(), d.sel.range());
        let Ok(q) = self.find.query(s.codec()) else {
            return false;
        };
        !sel.is_empty() && s.matches_near(&q, sel.clone()).contains(&sel)
    }

    /// Replaces the match that is selected and goes to the next one.
    fn replace(&mut self, ctx: &egui::Context) {
        if self.on_match() {
            let Ok(d) = &self.doc else { return };
            let (s, sel) = (d.snapshot().clone(), d.sel.range());
            let Ok(q) = self.find.query(s.codec()) else {
                return;
            };
            nex_core::lost_characters(&self.find.with, d.encoding(), |c| self.lost = Some(c));
            let with = Replacement::new(&self.find.with, &q, s.codec());
            let one = s.replace_all(&q, &with, sel.clone(), 1, &Progress::default());
            if let (Ok((new, 1)), Ok(d)) = (one, &mut self.doc) {
                let grown = d.snapshot().len();
                d.apply(new);
                self.folds.clear();
                // after what took the match's place
                let at = (sel.end + d.snapshot().len()).saturating_sub(grown);
                self.select(at, at);
            }
        }
        self.find_next(ctx, false);
    }

    fn replace_all(&mut self, ctx: &egui::Context) {
        let Ok(d) = &self.doc else { return };
        let (s, state) = (d.snapshot().clone(), d.state());
        let Ok(q) = self.find.query(s.codec()) else {
            return;
        };
        nex_core::lost_characters(&self.find.with, d.encoding(), |c| self.lost = Some(c));
        let with = Replacement::new(&self.find.with, &q, s.codec());
        self.job = Some(Job::start(ctx, "Replacing", move |p| {
            let all = s.start()..s.len();
            Done::Replaced(s.replace_all(&q, &with, all, MAX_MATCHES, p), state)
        }));
    }

    /// The word, or the run of other characters, at `pos`.
    fn word_at(&self, pos: u64) -> Range<u64> {
        let Ok(d) = &self.doc else { return pos..pos };
        let row = row_of(d.snapshot(), pos, Shape { tab: 1, wrap: None });
        let kind = |c: char| (is_word_char(c), c.is_whitespace());
        let at = (pos - row.start) as u32;
        let i = row.cells.partition_point(|c| c.at <= at).max(1) - 1;
        let Some(k) = row.cells.get(i).map(|c| kind(c.c)) else {
            return pos..pos;
        };
        let a = row.cells[..i]
            .iter()
            .rposition(|c| kind(c.c) != k)
            .map_or(0, |p| p + 1);
        let b = row.cells[i..]
            .iter()
            .position(|c| kind(c.c) != k)
            .map(|p| i + p);
        row.start + row.cells[a].at as u64
            ..b.map_or(row.end, |b| row.start + row.cells[b].at as u64)
    }

    fn word_move(&self, forward: bool) -> u64 {
        let Ok(d) = &self.doc else { return 0 };
        let s = d.snapshot();
        let mut pos = d.sel.caret;
        let blank = |r: &Range<u64>| s.text(r.clone()).trim().is_empty();
        if forward {
            let w = self.word_at(pos);
            if w.end <= pos {
                return s.next_char(pos);
            }
            pos = w.end;
            let after = self.word_at(pos);
            if after.start == pos && after.end > pos && blank(&after) {
                pos = after.end;
            }
        } else {
            let before = s.prev_char(pos);
            let row = row_of(s, before, Shape { tab: 1, wrap: None });
            if before >= row.end {
                return before;
            }
            let w = self.word_at(before);
            pos = w.start;
            if blank(&w) && pos > row.start {
                pos = self.word_at(s.prev_char(pos)).start;
            }
        }
        pos
    }

    /// Moves the caret `n` rows down (up when negative).
    fn move_rows(&mut self, n: i64, shape: Shape, extend: bool) {
        let Ok(d) = &self.doc else { return };
        let s = d.snapshot().clone();
        let mut row = row_of(&s, d.sel.caret, shape);
        let goal = self.goal.unwrap_or(row.col_of(d.sel.caret));
        for _ in 0..n.unsigned_abs() {
            let next = if n > 0 {
                row_after(&s, &row, shape, &self.folds)
            } else {
                row_before(&s, &row, shape, &self.folds)
            };
            match next {
                Some(r) => row = r,
                None => break,
            }
        }
        self.move_to(row.hit(goal as f32), extend);
        self.goal = Some(goal);
    }

    /// Scrolls by `rows` rows. A part of one is kept for the next time.
    fn scroll(&mut self, rows: f32, shape: Shape) {
        let Ok(d) = &self.doc else { return };
        let s = d.snapshot();
        let mut at = self.above + rows;
        let mut row = row_of(s, self.top, shape);
        // (at the nearest row, as in the editor)
        while at < -0.5 {
            match row_before(s, &row, shape, &self.folds) {
                Some(r) => (row, at) = (r, at + 1.0),
                None => at = 0.0,
            }
        }
        while at > 0.5 {
            match row_after(s, &row, shape, &self.folds) {
                Some(r) => (row, at) = (r, at - 1.0),
                None => at = 0.0,
            }
        }
        self.top = row.start;
        self.above = at;
    }

    /// Makes the rows on screen, from `top`.
    fn show_rows(&mut self, shape: Shape) {
        if self.reveal.is_some() {
            self.unfold_caret();
        }
        let Ok(d) = &self.doc else { return };
        let s = d.snapshot();
        // those that fit, and what shows of one more at either end
        let whole = self.text_rows.max(1);
        let count = whole + 2;
        // the caret into view
        if let Some(middle) = self.reveal.take() {
            let caret = row_of(s, d.sel.caret, shape);
            let up = |mut row: Row, n: usize| {
                for _ in 0..n {
                    match row_before(s, &row, shape, &self.folds) {
                        Some(r) => row = r,
                        None => break,
                    }
                }
                row.start
            };
            let mut seen = false;
            if caret.start == self.top {
                self.above = 0.0;
                seen = true;
            } else if caret.start > self.top {
                let mut row = row_of(s, self.top, shape);
                for _ in 1..whole {
                    match row_after(s, &row, shape, &self.folds) {
                        Some(r) => row = r,
                        None => break,
                    }
                    if row.start >= caret.start {
                        seen = true;
                        break;
                    }
                }
            }
            if !seen {
                let below = caret.start > self.top;
                self.above = 0.0;
                self.top = if middle {
                    up(caret, whole / 2)
                } else if below {
                    up(caret, whole - 1)
                } else {
                    caret.start
                };
            }
        }
        // what is on the way in can be anywhere after an edit
        self.top = row_of(s, self.folds.before(self.top.min(s.len())), shape).start;
        loop {
            let key = (d.revision(), self.top, count, shape);
            if let Some(shown) = &mut self.shown {
                if shown.key == key {
                    if shown.line.is_none() {
                        shown.line = s.line_of(self.top);
                    }
                    return;
                }
            }
            let mut rows: Vec<Row> = Vec::with_capacity(count);
            let mut start = Some(s.row_start(self.top));
            while let (Some(at), true) = (start, rows.len() < count) {
                let (more, next) = lay_out(s, at, shape);
                rows.extend(more.into_iter().filter(|r| r.start >= self.top));
                start = past_folds(s, next, &self.folds);
            }
            // no empty space after the last row
            if start.is_none() && rows.len() < whole {
                let mut first = rows[0].clone();
                for _ in rows.len()..whole {
                    match row_before(s, &first, shape, &self.folds) {
                        Some(r) => first = r,
                        None => break,
                    }
                }
                if first.start < self.top {
                    self.top = first.start;
                    self.above = 0.0;
                    continue;
                }
            }
            rows.truncate(count);
            self.shown = Some(Shown {
                key,
                line: s.line_of(self.top),
                range: self.top..rows.last().map_or(self.top, |r| r.end),
                rows,
                matches: None,
            });
            return;
        }
    }

    /// The selected text for the clipboard, or why not.
    fn copy(&self) -> Result<Option<String>, String> {
        let Ok(d) = &self.doc else { return Ok(None) };
        let sel = d.sel.range();
        if sel.is_empty() {
            return Ok(None);
        }
        if sel.end - sel.start > MAX_COPY {
            return Err(format!(
                "The selection is {}, too much for the clipboard (the limit is {})",
                size_text(sel.end - sel.start),
                size_text(MAX_COPY)
            ));
        }
        Ok(Some(d.snapshot().text(sel)))
    }
}

/// "5.0 GB".
fn size_text(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes as f64 >= GB {
        format!("{:.1} GB", bytes as f64 / GB)
    } else {
        crate::image_view::file_size(bytes as usize)
    }
}

/// "12,345,678".
fn number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Huge {
    /// The files the user wants in the editor, and those on demand, however
    /// large they are.
    pub fn wanted(&self) -> (HashSet<PathBuf>, HashSet<PathBuf>) {
        (self.in_editor.clone(), self.on_demand.clone())
    }

    /// Whether the user wants `path` on demand (true) or in the editor
    /// (false). None: its size decides.
    pub fn choice(&self, path: &std::path::Path) -> Option<bool> {
        if self.on_demand.contains(path) {
            return Some(true);
        }
        self.in_editor.contains(path).then_some(false)
    }

    pub fn choose(&mut self, path: &std::path::Path, on_demand: bool) {
        let (to, from) = if on_demand {
            (&mut self.on_demand, &mut self.in_editor)
        } else {
            (&mut self.in_editor, &mut self.on_demand)
        };
        from.remove(path);
        to.insert(path.to_path_buf());
    }

    /// How unsaved changes are encrypted changed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_anew(&mut self) {
        self.kept.write_anew();
    }

    /// The document of tab `from` belongs to tab `to` now.
    pub fn moved(&mut self, from: u64, to: u64) {
        if let Some(v) = self.views.remove(&from) {
            self.views.insert(to, v);
        }
        if let Some(place) = self.restore.remove(&from) {
            self.restore.insert(to, place);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.kept.moved(from, to);
    }
}

// ----- the tabs ------------------------------------------------------------------------

/// Whether tab `index` shows a file on demand.
pub fn shows(app: &App, index: usize) -> bool {
    app.tabs.get(index).is_some_and(|t| t.doc.is_outside())
}

fn active_doc(app: &App) -> usize {
    crate::views::document_index(app, app.active.min(app.tabs.len() - 1))
}

/// Whether the active tab shows one (and not View > Log Viewer).
pub fn active(app: &App) -> bool {
    !app.tabs.is_empty()
        && shows(app, active_doc(app))
        && !crate::log_viewer::shows(app, active_doc(app))
}

/// Puts the caret of tab `index` at `place` when it is shown.
pub fn place(app: &mut App, index: usize, place: Place) {
    let id = app.tabs[index].id;
    match app.huge.views.get_mut(&id) {
        Some(v) => v.go(place),
        None => {
            app.huge.restore.insert(id, place);
        }
    }
}

/// Anchor and caret of tab `index`, for the session.
pub fn selection(app: &App, index: usize) -> (usize, usize) {
    let id = app.tabs[index].id;
    let sel = match (app.huge.views.get(&id), app.huge.restore.get(&id)) {
        (Some(View { doc: Ok(d), .. }), _) => (d.sel.anchor, d.sel.caret),
        (_, Some(Place::Select(a, c))) => (*a, *c),
        _ => (0, 0),
    };
    (sel.0 as usize, sel.1 as usize)
}

/// Whether the file of tab `index` can be read now. Nothing here reads it
/// while its drive does not answer: the window would wait for that.
fn answers(app: &App, index: usize) -> bool {
    let path = app.tabs[index].doc.path.as_deref();
    path.is_none_or(crate::drives::answered_lately)
}

/// The document of tab `index`, opened when it is first shown and again
/// after a reload.
fn ensure(app: &mut App, index: usize) {
    let tab = &app.tabs[index];
    let (id, Some(outside)) = (tab.id, tab.doc.outside_id()) else {
        return;
    };
    let old = app.huge.views.remove(&id);
    if let Some(v) = old {
        if v.outside == outside {
            app.huge.views.insert(id, v);
            return;
        }
        // reloaded: the same place, as far as it is still there
        if let Ok(d) = &v.doc {
            app.huge
                .restore
                .entry(id)
                .or_insert(Place::Select(d.sel.anchor, d.sel.caret));
        }
    }
    let path = tab.doc.path.clone().unwrap_or_default();
    let charset = app.editorconfig.get(&path).charset;
    let doc = HugeDoc::open(&path, charset).map_err(|e| e.to_string());
    let mut view = View::new(outside, doc);
    if let Some(place) = app.huge.restore.remove(&id) {
        view.go(place);
    }
    let doc = &mut app.tabs[index].doc;
    if let Ok(d) = &view.doc {
        doc.encoding = d.encoding();
        doc.eol = d.eol;
    }
    app.huge.views.insert(id, view);
}

/// The file did not reach its server: tab `index` can be saved again.
#[cfg(not(target_arch = "wasm32"))]
pub fn mark_unsaved(app: &mut App, index: usize) {
    let id = app.tabs[index].id;
    if let Some(Ok(d)) = app.huge.views.get_mut(&id).map(|v| &mut v.doc) {
        d.mark_unsaved();
    }
}

/// The tab's star follows the document.
fn sync(doc: &mut Document, huge: &HugeDoc) {
    doc.encoding = huge.encoding();
    if huge.is_dirty() && !doc.is_dirty() {
        doc.mark_dirty();
    } else if !huge.is_dirty() && doc.is_dirty() {
        doc.mark_clean();
    }
}

/// The caret and the size, for the status bar.
pub fn status(app: &App) -> Option<(String, String)> {
    if !active(app) || !answers(app, active_doc(app)) {
        return None;
    }
    let v = app.huge.views.get(&app.tabs[active_doc(app)].id)?;
    let d = v.doc.as_ref().ok()?;
    let s = d.snapshot();
    let caret = d.sel.caret;
    // the row of the caret is on screen most of the time
    let on_screen = v
        .shown
        .iter()
        .flat_map(|x| &x.rows)
        .find(|r| r.start <= caret && caret <= r.end);
    let col = match (on_screen, &v.shown) {
        (Some(r), _) => r.col_of(caret),
        (None, Some(x)) => row_of(s, caret, x.key.3).col_of(caret),
        (None, None) => 0,
    };
    let line = s
        .line_of(caret)
        .map_or("...".into(), |l| (l + 1).to_string());
    let sel = d.sel.range();
    let end = if sel.is_empty() {
        crate::said!("Pos : {}", caret + 1)
    } else {
        crate::said!("Sel : {}", sel.end - sel.start)
    };
    let lines = match s.lines() {
        Some(n) => n.to_string(),
        None => format!("counting {:.0}%", s.counted() * 100.0),
    };
    Some((
        crate::said!("Ln : {line}    Col : {}    {end}", col + 1),
        crate::said!("length : {}    lines : {lines}", s.len()),
    ))
}

// ----- saving ----------------------------------------------------------------------------

/// Whether tab `index` is being saved.
pub fn saving(app: &App, index: usize) -> bool {
    app.tabs
        .get(index)
        .and_then(|t| app.huge.views.get(&t.id))
        .is_some_and(View::saving)
}

/// Starts to save tab `index`; the tab is clean once that is done. False
/// when nothing began.
#[cfg(not(target_arch = "wasm32"))]
pub fn save(app: &mut App, index: usize, ask: bool) -> bool {
    let index = crate::views::document_index(app, index);
    ensure(app, index);
    if saving(app, index) {
        return true;
    }
    let Some(own) = app.tabs[index].doc.path.clone() else {
        return false;
    };
    let path = if ask {
        match ask_path(app, index, "Save As") {
            Some(p) => p,
            None => return false,
        }
    } else {
        own.clone()
    };
    // (the Save As dialog has asked already)
    let held = match ask {
        true => None,
        false => app.watch.held(app.tabs[index].id, &path),
    };
    start_save(app, index, path.clone(), Some(path), held)
}

/// Saves tab `index` over its file, which another program changed: the
/// user has seen that it did, when the file had `stamp`.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_over(app: &mut App, index: usize, path: PathBuf, stamp: Stamp) -> bool {
    start_save(app, index, path.clone(), Some(path), Some(stamp))
}

/// Why nothing was saved: another program changed the file, which has this
/// stamp now.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct Changed(Stamp);

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Another program changed the file.")
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::error::Error for Changed {}

#[cfg(target_arch = "wasm32")]
pub fn save(_: &mut App, _: usize, _: bool) -> bool {
    false
}

/// File > Save a Copy As.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_copy(app: &mut App) {
    let index = active_doc(app);
    ensure(app, index);
    if saving(app, index) {
        return;
    }
    if let Some(path) = ask_path(app, index, "Save a Copy As") {
        // the document itself, chosen as its own copy
        if app.tabs[index].doc.path.as_ref() == Some(&path) {
            start_save(app, index, path.clone(), Some(path), None);
        } else {
            start_save(app, index, path, None, None);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub fn save_copy(_: &mut App) {}

#[cfg(not(target_arch = "wasm32"))]
fn ask_path(app: &App, index: usize, title: &str) -> Option<PathBuf> {
    let own = app.tabs[index].doc.path.as_ref();
    let folder = own.and_then(|p| p.parent()).map(PathBuf::from);
    crate::save_name::ask(app, index, title, folder)
}

/// Writes the document to `path`. `becomes`: the document's file from then
/// on (not for a copy). `held`: the stamp the file has when nobody else
/// changed it, if that is known.
#[cfg(not(target_arch = "wasm32"))]
fn start_save(
    app: &mut App,
    index: usize,
    path: PathBuf,
    becomes: Option<PathBuf>,
    held: Option<Stamp>,
) -> bool {
    // Preferences > Backup: Backup on save, in the background too
    let backup = becomes
        .as_ref()
        .and_then(|p| crate::file_prefs::backup(app, p));
    let id = app.tabs[index].id;
    // the changes are kept until the file has them
    let saving = becomes.as_ref().and_then(|_| kept::saving(app, id));
    let Some(v) = app.huge.views.get_mut(&id) else {
        return false;
    };
    let Ok(d) = &mut v.doc else { return false };
    d.save_begins();
    let (snap, state) = (d.snapshot().clone(), d.state());
    if let Some(p) = &becomes {
        crate::sftp::is_written(&mut app.sftp, p);
    }
    v.job = Some(Job::start(&app.huge.ctx, "Saving", move |p| {
        let now = held.and_then(|_| crate::app::file_stamp(&path));
        if now.is_some() && held != Some(now) {
            let changed = std::io::Error::other(Changed(now));
            return Done::Saved(Err(changed), state, becomes, None);
        }
        let backed_up = match backup.as_ref().and_then(|b| b.place()) {
            Some(to) => nex_core::safe_write::copy(&path, to).map_err(|e| {
                std::io::Error::other(format!(
                    "The previous version could not be backed up to \"{}\": {e}",
                    to.display()
                ))
            }),
            None => Ok(()),
        };
        let mut stamp = None;
        let ready = |s| {
            stamp = Some(s);
            if let Some(saving) = saving {
                saving.ready(s);
            }
        };
        let saved = backed_up.and_then(|()| snap.save_telling(&path, p, ready));
        Done::Saved(saved, state, becomes, stamp)
    }));
    true
}

/// Takes the results of the background work.
fn finish_jobs(app: &mut App, ctx: &egui::Context) {
    for i in 0..app.tabs.len() {
        let id = app.tabs[i].id;
        let Some(v) = app.huge.views.get_mut(&id) else {
            continue;
        };
        if let (Some(c), Ok(d)) = (v.lost.take(), &v.doc) {
            let encoding = d.encoding().display_name();
            app.notify(
                ctx,
                format!(
                    "The encoding of this file, {encoding}, cannot hold \"{c}\": it is a \"?\" now"
                ),
            );
            // (the view is borrowed from the app again)
            ctx.request_repaint();
            continue;
        }
        let Some(job) = &v.job else { continue };
        let done = match job.done.try_recv() {
            Ok(done) => done,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                continue;
            }
            Err(_) => {
                // the thread is gone without a word
                v.job = None;
                app.stop_closing();
                continue;
            }
        };
        let cancelled = job.progress.cancelled();
        v.job = None;
        #[cfg(not(target_arch = "wasm32"))]
        if let Done::Saved(Err(_), _, Some(path), _) = &done {
            crate::sftp::not_written(&mut app.sftp, path);
        }
        let Ok(d) = &mut v.doc else { continue };
        let mut note = None;
        match done {
            Done::Found(Ok(Some(m)), revision) if d.revision() == revision => {
                v.select(m.start, m.end);
                v.reveal = Some(true);
            }
            Done::Found(Ok(None), _) => {
                v.find.missed = true;
                note = Some(format!("Find: Can't find the text \"{}\"", v.find.key.text));
            }
            Done::Found(..) => {}
            Done::Replaced(Ok((_, 0)), _) => {
                note = Some("Replace All: 0 occurrences were replaced".into())
            }
            Done::Replaced(Ok((new, n)), state) if d.state() == state => {
                d.apply(new);
                v.folds.clear();
                v.reveal = Some(true);
                note = Some(format!(
                    "Replace All: {} occurrences were replaced",
                    number(n)
                ));
            }
            Done::Replaced(Ok(_), _) => {
                note = Some("Replace All: the text changed meanwhile, nothing was replaced".into())
            }
            Done::Replaced(Err(_), _) if cancelled => {
                note = Some("Replace All was cancelled, nothing was replaced".into())
            }
            Done::Replaced(Err(e), _) => app.dialogs.message("Replace All", e.to_string()),
            Done::Saved(Ok(saved), state, becomes, stamp) => {
                saved_file(app, ctx, i, saved, (state, stamp), becomes);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Done::Saved(Err(e), _, Some(path), _)
                if e.get_ref().is_some_and(|e| e.is::<Changed>()) =>
            {
                let changed = e.get_ref().and_then(|e| e.downcast_ref::<Changed>());
                let stamp = changed.and_then(|c| c.0);
                crate::overwrite::ask(app, i, path, false, stamp, None, false);
            }
            Done::Saved(Err(e), ..) => {
                app.stop_closing();
                if cancelled {
                    note = Some("Saving was cancelled, the file is unchanged".into());
                } else {
                    let name = app.tabs[i].full_name();
                    app.dialogs
                        .message("Save failed", format!("Cannot save file \"{name}\".\n{e}"));
                }
            }
        }
        if let Some(View { doc: Ok(d), .. }) = app.huge.views.get(&id) {
            sync(&mut app.tabs[i].doc, d);
        }
        if let Some(n) = note {
            app.notify(ctx, n);
        }
    }
}

/// Tab `index` was written: the file is the document's from now on.
fn saved_file(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    saved: Saved,
    (state, stamp): (u64, Option<nex_core::huge::Stamp>),
    becomes: Option<PathBuf>,
) {
    let id = app.tabs[index].id;
    let Some(path) = becomes else {
        match saved {
            Saved::Done => app.notify(ctx, "The copy was saved"),
            Saved::Waiting(temp) => app.dialogs.message(
                "Save failed",
                format!(
                    "The file is in use. The copy was saved as \"{}\".",
                    temp.display()
                ),
            ),
        }
        return;
    };
    let Some(mut v) = app.huge.views.remove(&id) else {
        return;
    };
    match saved {
        Saved::Done => {
            if let Ok(d) = &mut v.doc {
                d.mark_saved(state, &path, stamp);
            }
        }
        // the file has to be closed before the new one takes its place
        Saved::Waiting(temp) => {
            let mut doc = Err("The file could not be opened again".to_string());
            std::mem::swap(&mut doc, &mut v.doc);
            v.find.count = None;
            v.shown = None;
            if let Ok(d) = doc {
                match d.move_to(&temp, &path) {
                    Ok(d) => v.doc = Ok(d),
                    Err(e) => {
                        app.stop_closing();
                        v.doc = Err(e.to_string());
                        app.dialogs.message("Save failed", e.to_string());
                        app.huge.views.insert(id, v);
                        return;
                    }
                }
            }
        }
    }
    app.huge.views.insert(id, v);
    app.tabs[index].doc.path = Some(path.clone());
    // it stays on demand when it became smaller than that
    app.huge.on_demand.insert(path.clone());
    app.watch.synced(id, path);
    crate::sftp::saved(app, index);
    app.notify(ctx, "Saved");
}

/// Every frame: background work, and documents of closed tabs.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    app.huge.ctx = ctx.clone();
    #[cfg(not(target_arch = "wasm32"))]
    kept::bring_back(app, ctx);
    if app.huge.views.is_empty() && app.huge.restore.is_empty() {
        #[cfg(not(target_arch = "wasm32"))]
        kept::frame(app, ctx);
        return;
    }
    let ids: HashSet<u64> = app
        .tabs
        .iter()
        .filter(|t| t.doc.is_outside())
        .map(|t| t.id)
        .collect();
    app.huge.views.retain(|id, _| ids.contains(id));
    app.huge.restore.retain(|id, _| ids.contains(id));
    finish_jobs(app, ctx);
    #[cfg(not(target_arch = "wasm32"))]
    kept::frame(app, ctx);
}

/// View > Monitoring of huge files: their new end is read, not all of it.
pub fn monitor(app: &mut App) {
    for i in 0..app.tabs.len() {
        let tab = &app.tabs[i];
        if !tab.view.monitoring || !tab.doc.is_outside() || app.logs.is_on(tab.id) {
            continue;
        }
        let stamp = tab.doc.path.as_deref().and_then(crate::drives::facts);
        let stamp = stamp.and_then(|f| f.stamp);
        if stamp.is_some() && stamp != tab.view.monitor_stamp && answers(app, i) {
            app.tabs[i].view.monitor_stamp = stamp;
            follow(app, i);
            // read already, should monitoring be turned off
            if let Some(path) = app.tabs[i].doc.path.clone() {
                app.watch.synced(app.tabs[i].id, path);
            }
        }
    }
}

/// View > Monitoring: tab `index`'s file changed. Shows its end.
pub fn follow(app: &mut App, index: usize) {
    let tab = &mut app.tabs[index];
    let Some(v) = app.huge.views.get_mut(&tab.id) else {
        return;
    };
    let Ok(d) = &v.doc else { return };
    if d.is_dirty() {
        return;
    }
    match d.grown() {
        Some(new) => {
            v.doc = Ok(new);
            v.go(Place::End);
        }
        // another file took its place: begins anew
        None => {
            let path = tab.doc.path.clone().unwrap_or_default();
            tab.doc = Document::outside(&path);
            app.huge.restore.insert(tab.id, Place::End);
        }
    }
}

// ----- commands --------------------------------------------------------------------------

/// The Notepad++ command `id` as this view has it, when the active tab
/// shows a file on demand.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if !active(app) {
        return None;
    }
    Some(match id {
        IDM_EDIT_UNDO => CMD_UNDO,
        IDM_EDIT_REDO => CMD_REDO,
        IDM_EDIT_CUT => CMD_CUT,
        IDM_EDIT_COPY => CMD_COPY,
        IDM_EDIT_DELETE => CMD_DELETE,
        IDM_EDIT_SELECTALL => CMD_SELECT_ALL,
        IDM_SEARCH_FIND | IDM_SEARCH_FINDINCREMENT => CMD_FIND,
        IDM_SEARCH_REPLACE => CMD_REPLACE,
        IDM_SEARCH_FINDNEXT => CMD_FIND_NEXT,
        IDM_SEARCH_FINDPREV => CMD_FIND_PREV,
        IDM_SEARCH_GOTOLINE => CMD_GOTO,
        // about the tab or the file, not its text
        IDM_EDIT_PASTE
        | IDM_EDIT_TOGGLEREADONLY
        | IDM_EDIT_TOGGLESYSTEMREADONLY
        | IDM_EDIT_SETREADONLYFORALLDOCS
        | IDM_EDIT_CLEARREADONLYFORALLDOCS
        | IDM_EDIT_FULLPATHTOCLIP
        | IDM_EDIT_FILENAMETOCLIP
        | IDM_EDIT_CURRENTDIRTOCLIP
        | IDM_EDIT_COPY_ALL_NAMES
        | IDM_EDIT_COPY_ALL_PATHS
        | IDM_MACRO_STARTRECORDINGMACRO
        | IDM_MACRO_STOPRECORDINGMACRO
        | IDM_MACRO_PLAYBACKRECORDEDMACRO
        | IDM_MACRO_SAVECURRENTMACRO
        | IDM_MACRO_RUNMULTIMACRODLG
        | IDC_EDIT_TOGGLEMACRORECORDING
        | IDM_EDIT_CHAR_PANEL
        | IDM_EDIT_CLIPBOARDHISTORY_PANEL
        | IDM_OPEN_ALL_RECENT_FILE
        | IDM_CLEAN_RECENT_FILE_LIST
        | IDM_EDIT_CHANGESEARCHENGINE
        | IDM_SEARCH_FINDINFILES
        | IDM_FORMAT_ANSI
        | IDM_FORMAT_AS_UTF_8 => return None,
        // Encode in > Character sets (encode() below)
        id if crate::view_ops::character_set(id).is_some() => return None,
        // Edit, Search and Encoding: they work on the text in memory
        id if (IDM_EDIT..IDM_VIEW).contains(&id) || (IDM_FORMAT..IDM_LANG).contains(&id) => {
            CMD_UNAVAILABLE
        }
        IDM_FILE_PRINT | IDM_FILE_PRINTNOW => CMD_UNAVAILABLE,
        IDM_VIEW_FOLD_CURRENT => CMD_FOLD,
        IDM_VIEW_UNFOLD_CURRENT => CMD_UNFOLD,
        IDM_VIEW_UNFOLDALL => CMD_UNFOLD_ALL,
        IDM_VIEW_FOLDALL
        | IDM_VIEW_HIDELINES
        | IDM_VIEW_FOLD_1..=IDM_VIEW_FOLD_8
        | IDM_VIEW_UNFOLD_1..=IDM_VIEW_UNFOLD_8 => CMD_UNAVAILABLE,
        id if crate::hex_view::handles(id)
            || crate::compare::handles(id)
            || crate::structural::handles(id)
            || crate::formatters::handles(id)
            || crate::print_ui::handles(id)
            || crate::convert_ui::exports(id)
            || crate::encryption::handles(id) =>
        {
            CMD_UNAVAILABLE
        }
        _ => return None,
    })
}

/// Encoding > ANSI, UTF-8 and the character sets: how the bytes are read.
/// False when `id` is none of them.
pub fn encode(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    use crate::resources::cmd::*;
    use nex_core::Encoding;
    if !active(app) {
        return false;
    }
    let encoding = match id {
        IDM_FORMAT_ANSI => Encoding::Ansi,
        IDM_FORMAT_AS_UTF_8 => Encoding::Utf8,
        id => match crate::view_ops::character_set(id) {
            Some(cp) => Encoding::CodePage(cp),
            None => return false,
        },
    };
    let index = active_doc(app);
    ensure(app, index);
    let Some(v) = app.huge.views.get_mut(&app.tabs[index].id) else {
        return true;
    };
    if let Ok(d) = &mut v.doc {
        if d.set_encoding(encoding) {
            sync(&mut app.tabs[index].doc, d);
        } else {
            app.notify(
                ctx,
                "This file says which encoding it is in (byte order mark)",
            );
        }
    }
    true
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if app.tabs.is_empty() {
        return;
    }
    let index = active_doc(app);
    if id == CMD_ON_DEMAND {
        switch(app, ctx, index);
        return;
    }
    if id == CMD_UNAVAILABLE {
        app.notify(
            ctx,
            "This command needs the whole text: \"Open in Editor\" loads the file into memory",
        );
        return;
    }
    if !shows(app, index) {
        return;
    }
    if !answers(app, index) {
        app.notify(ctx, "The drive of this file does not answer");
        return;
    }
    ensure(app, index);
    if matches!(id, CMD_FOLD | CMD_UNFOLD | CMD_UNFOLD_ALL) {
        code::fold_command(app, ctx, index, id);
        return;
    }
    let read_only = app.tabs[app.active.min(app.tabs.len() - 1)].view.read_only;
    let tab = &mut app.tabs[index];
    let Some(v) = app.huge.views.get_mut(&tab.id) else {
        return;
    };
    let edits = matches!(id, CMD_UNDO | CMD_REDO | CMD_CUT | CMD_DELETE);
    let mut note = None;
    if read_only && edits {
        note = Some("The document is read-only".to_string());
    } else {
        match id {
            CMD_FIND | CMD_REPLACE => {
                // the selected text, as Notepad++ takes it
                if let Ok(d) = &v.doc {
                    let sel = d.sel.range();
                    if !sel.is_empty() && sel.end - sel.start < 1024 {
                        let text = d.snapshot().text(sel);
                        if !text.contains(['\n', '\r']) && !v.find.key.regex {
                            v.find.key.text = text;
                        }
                    }
                }
                v.find.open = true;
                v.find.replacing = id == CMD_REPLACE;
                v.find.focus = true;
            }
            CMD_FIND_NEXT | CMD_FIND_PREV => v.find_next(ctx, id == CMD_FIND_PREV),
            CMD_GOTO => v.goto_focus = true,
            CMD_UNDO | CMD_REDO => {
                if let Ok(d) = &mut v.doc {
                    if if id == CMD_UNDO { d.undo() } else { d.redo() } {
                        // what changed is not told
                        v.folds.clear();
                        v.goal = None;
                        v.reveal = Some(false);
                    }
                }
            }
            CMD_COPY | CMD_CUT => match v.copy() {
                Ok(Some(text)) => {
                    ctx.copy_text(text);
                    if id == CMD_CUT {
                        v.edit(None, "", false);
                    }
                }
                Ok(None) => {}
                Err(e) => note = Some(e),
            },
            CMD_DELETE => delete(v, true, false),
            CMD_SELECT_ALL => {
                if let Ok(d) = &mut v.doc {
                    d.sel = Select {
                        anchor: d.snapshot().start(),
                        caret: d.snapshot().len(),
                    };
                }
            }
            _ => {}
        }
    }
    if let Ok(d) = &v.doc {
        sync(&mut tab.doc, d);
    }
    if let Some(n) = note {
        app.notify(ctx, n);
    }
}

/// Deletes the selection, or a character or word beside the caret.
fn delete(v: &mut View, forward: bool, word: bool) {
    let Ok(d) = &v.doc else { return };
    let (caret, s) = (d.sel.caret, d.snapshot());
    let range = if !d.sel.is_empty() {
        d.sel.range()
    } else {
        let to = match (word, forward) {
            (true, _) => v.word_move(forward),
            (_, true) => s.next_char(caret),
            (_, false) => s.prev_char(caret),
        };
        caret.min(to)..caret.max(to)
    };
    if !range.is_empty() {
        v.edit(Some(range), "", false);
    }
}

/// "Open in Editor": loads the file, and the other way round.
fn switch(app: &mut App, ctx: &egui::Context, index: usize) {
    let doc = &app.tabs[index].doc;
    let Some(path) = doc.path.clone() else {
        app.notify(ctx, "Only a file on this computer can be opened on demand");
        return;
    };
    if crate::drives::refuses(app, &path) {
        return;
    }
    if !path.is_file() {
        app.notify(ctx, "Only a file on this computer can be opened on demand");
        return;
    }
    let doc = &app.tabs[index].doc;
    if doc.is_dirty() || saving(app, index) {
        app.notify(ctx, "Save the file first");
        return;
    }
    if doc.is_outside() {
        // the editing core counts in 32 bits
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        if size >= 2 << 30 {
            app.dialogs.message(
                "Open in Editor",
                format!(
                    "The file is {}. The editor can load files of up to 2 GB.",
                    size_text(size)
                ),
            );
            return;
        }
        app.huge.choose(&path, false);
    } else {
        app.huge.choose(&path, true);
    }
    if !crate::file_watch::reload(app, index, false) {
        app.notify(ctx, "The file could not be read");
        return;
    }
    // the keyboard goes on in the other view
    let active = app.active.min(app.tabs.len() - 1);
    app.tabs[active].view.focus = true;
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_ON_DEMAND && active(app)
}

// ----- drawing -----------------------------------------------------------------------------

const BAR: f32 = 14.0;

/// Draws tab `index`'s document in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    if !answers(app, index) {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let painter = ui.painter_at(full);
        painter.rect_filled(full, 0.0, app.settings.colors.bg);
        painter.text(
            full.center(),
            egui::Align2::CENTER_CENTER,
            "The drive of this file does not answer. It is shown again when it does.",
            FontId::proportional(14.0),
            app.theme.dim_text,
        );
        return;
    }
    ensure(app, index);
    let ctx = ui.ctx().clone();
    let tab_id = app.tabs[index].id;
    let t = app.theme;
    let colors = app.settings.colors;
    let is_active = active_doc(app) == index;
    let active_tab = app.active.min(app.tabs.len() - 1);
    let read_only = is_active && app.tabs[active_tab].view.read_only;
    let take_focus = is_active && std::mem::take(&mut app.tabs[active_tab].view.focus);
    let language = crate::lsp::language_of(app, index);
    let mut settings = app.settings;
    crate::lang_prefs::editor_settings(app, index, language, &mut settings);
    let font = mono_font(ui, app.settings.font_style, app.settings.font_size);

    let mut command = None;
    let mut notes: Vec<String> = Vec::new();
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, colors.bg);

    let Some(v) = app.huge.views.get_mut(&tab_id) else {
        return;
    };
    if let Err(e) = &v.doc {
        painter.text(
            full.center(),
            egui::Align2::CENTER_CENTER,
            format!("This file could not be opened: {e}"),
            FontId::proportional(14.0),
            t.dim_text,
        );
        return;
    }
    let focus_id = egui::Id::unique(("huge_view", tab_id));
    if take_focus && !v.find.focus && !v.goto_focus {
        ui.memory_mut(|m| m.request_focus(focus_id));
    }
    // a click on the toolbar or a menu takes the keyboard from the text and
    // gives it to nothing: it comes back
    if v.focused
        && is_active
        && ctx.memory(|m| m.focused().is_none())
        && !crate::os_window::modal_open()
        && !ctx.input(|i| i.pointer.any_down())
    {
        ui.memory_mut(|m| m.request_focus(focus_id));
    }
    // before the bars: the Enter that leaves Go to is not typed as well
    let focused = ui.memory(|m| m.has_focus(focus_id));
    // still wanted while nothing else has it
    v.focused = is_active && (focused || v.focused && ctx.memory(|m| m.focused().is_none()));

    // ----- the bars above the text -----
    let below = |ui: &Ui, name: &str, at: Pos2| Bar::new(ui, name, at, full.width(), 28.0, 2.0);
    let info = below(ui, "huge_info", full.min);
    let mut header = info.rect;
    let find = v.find.open.then(|| {
        let bar = below(ui, "huge_find", header.left_bottom());
        header |= bar.rect;
        bar
    });
    let replace = (v.find.open && v.find.replacing).then(|| {
        let bar = below(ui, "huge_replace", header.left_bottom());
        header |= bar.rect;
        bar
    });
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    info_bar(v, info, ui, tab_id, focus_id, &mut command, &mut notes);
    if let Some(bar) = find {
        find_bar(v, bar, ui, &t, tab_id, focus_id);
    }
    if let Some(bar) = replace {
        wrap_bar::single(bar, ui, |ui| {
            replace_bar(v, ui, tab_id, read_only, &mut notes)
        });
    }

    // ----- the lines counted since the last frame -----
    if let Ok(d) = &mut v.doc {
        d.settle();
        if d.snapshot().counted() < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    if let Some((line, col)) = v.waiting {
        v.go(Place::Line(line, col));
    }

    // ----- where things are -----
    let (cw, rh) = ui.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
    let rh = rh.ceil() + 1.0;
    let Ok(d) = &v.doc else { return };
    let digits = d.snapshot().lines_estimate().to_string().len().max(4);
    // the marks of the folds at its right
    let folding = language.name != "normal";
    let marks = if folding { (rh * 0.8).round() } else { 0.0 };
    let margin = (digits as f32 + 1.5) * cw + marks;
    let wrapped = settings.word_wrap;
    let area = Rect::from_min_max(pos2(full.left(), header.bottom() + 1.0), full.max);
    let text = Rect::from_min_max(
        pos2(area.left() + margin + cw * 0.5, area.top()),
        area.max - vec2(BAR, if wrapped { 0.0 } else { BAR }),
    );
    if text.width() < cw * 8.0 || text.height() < rh {
        return;
    }
    let cols = (text.width() / cw) as usize;
    let shape = Shape {
        tab: settings.tab_width.max(1),
        wrap: wrapped.then_some(cols),
    };
    if wrapped {
        v.left = 0.0;
    }
    v.text_rows = (text.height() / rh) as usize;

    // ----- keys -----
    let resp = ui.interact(text, focus_id, Sense::click_and_drag());
    crate::a11y::rename(&resp, "Text of a huge file");
    if focused {
        crate::tab_order::keeps(ui.ctx(), focus_id);
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                focus_id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            )
        });
        let mods = ui.input(|i| i.modifiers);
        for ev in ui.input(|i| i.events.clone()) {
            keys(
                v,
                mods,
                ev,
                shape,
                &settings,
                read_only,
                &mut command,
                &mut notes,
            );
        }
    }

    // ----- scrolling -----
    if ui.rect_contains_pointer(area) {
        let page = vec2(cols as f32, v.text_rows as f32);
        let steps = crate::scrolling::take(ui, [!wrapped, true], vec2(cw, rh), page).by;
        if steps.y != 0.0 {
            v.scroll(steps.y, shape);
        }
        if steps.x != 0.0 {
            v.left = (v.left + steps.x).max(0.0);
        }
    }
    vertical_bar(v, ui, &t, area, shape, tab_id);

    // the caret's column into view
    if v.reveal.is_some() && !wrapped {
        if let Ok(d) = &v.doc {
            let col = row_of(d.snapshot(), d.sel.caret, shape).col_of(d.sel.caret) as f32;
            let width = cols as f32 - 1.0;
            if col < v.left {
                v.left = (col - 4.0).max(0.0);
            } else if col > v.left + width {
                v.left = col - width + 4.0_f32.min(width);
            }
        }
    }
    v.show_rows(shape);
    let udl = code::udl_of_name(&app.udl, language);
    // a click on the mark of a block folds or unfolds it
    if folding {
        let area = Rect::from_min_max(
            pos2(area.left() + margin - marks, area.top()),
            pos2(area.left() + margin, area.bottom()),
        );
        let resp = ui.interact(area, focus_id.with("folds"), Sense::click());
        if let (true, Some(p), Some(shown)) =
            (resp.clicked(), resp.interact_pointer_pos(), &v.shown)
        {
            let i = ((p.y - area.top()) / rh).max(0.0) as usize;
            let header = shown.rows.get(i).map(|r| r.start);
            let header = header.filter(|at| v.part.as_ref().is_some_and(|p| p.is_header(*at)));
            if let Some(at) = header {
                notes.extend(v.toggle_fold(at, language, udl.as_ref()).err());
                v.show_rows(shape);
            }
        }
    }
    code::prepare(
        v,
        &mut app.syntax,
        udl.as_ref(),
        app.extensions.store.theme(),
        tab_id,
        language,
        &app.tabs[index].doc,
    );
    if !wrapped {
        horizontal_bar(v, ui, &t, area, cols, tab_id);
    }

    // ----- the mouse -----
    mouse(v, ui, &resp, text, (cw, rh), focus_id);
    let picked = std::cell::Cell::new(None);
    resp.context_menu(|ui| {
        use crate::resources::cmd::*;
        let has_sel = v.doc.as_ref().is_ok_and(|d| !d.sel.is_empty());
        let (undo, redo) = v
            .doc
            .as_ref()
            .map_or((false, false), |d| (d.can_undo(), d.can_redo()));
        let item = |ui: &mut Ui, on: bool, label: &str, id: i32| {
            if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                picked.set(Some(id));
                ui.close();
            }
        };
        item(ui, undo && !read_only, "Undo", IDM_EDIT_UNDO);
        item(ui, redo && !read_only, "Redo", IDM_EDIT_REDO);
        ui.separator();
        item(ui, has_sel && !read_only, "Cut", IDM_EDIT_CUT);
        item(ui, has_sel, "Copy", IDM_EDIT_COPY);
        item(ui, !read_only, "Paste", IDM_EDIT_PASTE);
        item(ui, !read_only, "Delete", IDM_EDIT_DELETE);
        item(ui, true, "Select All", IDM_EDIT_SELECTALL);
        ui.separator();
        item(ui, true, "Find...", IDM_SEARCH_FIND);
        item(ui, !read_only, "Replace...", IDM_SEARCH_REPLACE);
        item(ui, true, "Go to...", IDM_SEARCH_GOTOLINE);
    });
    command = picked.get().or(command);

    // ----- the text -----
    let look = Look {
        font,
        cw,
        rh,
        margin: Rect::from_min_max(area.min, pos2(area.left() + margin, area.bottom())),
        marks,
        text,
        focused,
        whitespace: settings.show_whitespace,
    };
    draw(v, ui, &colors, &look);

    if let Ok(d) = &v.doc {
        sync(&mut app.tabs[index].doc, d);
    }
    for n in notes {
        app.notify(&ctx, n);
    }
    if let Some(id) = command {
        if !is_active {
            app.activate(index);
        }
        app.pending_commands.push(id);
    }
}

/// The editor's font, when its characters are all as wide; else the
/// built-in one: the rows are drawn on a grid.
fn mono_font(ui: &Ui, style: crate::editor_font::Style, size: f32) -> FontId {
    let font = style.font(size.max(6.0), false);
    let even =
        ui.fonts_mut(|f| (f.glyph_width(&font, 'i') - f.glyph_width(&font, 'W')).abs() < 0.01);
    if even {
        font
    } else {
        FontId::monospace(size.max(6.0))
    }
}

/// The size, what goes on in the background, and Go to.
fn info_bar(
    v: &mut View,
    mut bar: Bar,
    ui: &mut Ui,
    tab_id: u64,
    focus_id: egui::Id,
    command: &mut Option<i32>,
    notes: &mut Vec<String>,
) {
    let Ok(d) = &v.doc else { return };
    let s = d.snapshot();
    bar.left(ui, |ui| {
        ui.label(crate::said!("Huge file  ·  {}", size_text(s.len())))
            .on_hover_text("Read from the disk as you go; only your changes are in memory");
        match s.lines() {
            Some(1) => ui.weak("·  1 line"),
            Some(n) => ui.weak(format!("·  {} lines", number(n))),
            None => ui.weak(crate::said!(
                "·  counting lines, {:.0}%",
                s.counted() * 100.0
            )),
        };
        if v.waiting.is_some() {
            ui.weak("·  going there once it is counted");
        }
        if let Some(job) = &v.job {
            ui.separator();
            ui.weak(job.what);
            ui.add(
                egui::ProgressBar::new(job.progress.fraction())
                    .desired_width(120.0)
                    .desired_height(10.0),
            );
            if ui.small_button("Cancel").clicked() {
                job.progress.cancel();
            }
        }
    });
    bar.right(ui, |ui| {
        if ui
            .button("Open in Editor")
            .on_hover_text("Load the whole file into memory (up to 2 GB), with every feature")
            .clicked()
        {
            *command = Some(CMD_ON_DEMAND);
        }
        if ui
            .selectable_label(v.find.open, "Find")
            .on_hover_text(crate::shortcuts::shown("Find (Ctrl+F), Replace (Ctrl+H)"))
            .clicked()
        {
            if v.find.open {
                v.find.open = false;
            } else {
                *command = Some(CMD_FIND);
            }
        }
        ui.separator();
        let r = ui.add(
            egui::TextEdit::singleline(&mut v.goto)
                .id(egui::Id::unique(("huge_goto", tab_id)))
                .desired_width(140.0)
                .hint_text("Go to line or 50%"),
        );
        if std::mem::take(&mut v.goto_focus) {
            r.request_focus();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !v.goto.trim().is_empty() {
            match v.go_typed() {
                Ok(()) => ui.memory_mut(|m| m.request_focus(focus_id)),
                Err(e) => notes.push(e.into()),
            }
        }
    });
    bar.done(ui);
}

fn find_bar(
    v: &mut View,
    mut bar: Bar,
    ui: &mut Ui,
    t: &crate::theme::Theme,
    tab_id: u64,
    focus_id: egui::Id,
) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique(("huge_find", tab_id));
    bar.left(ui, |ui| {
        let r = ui.add(
            egui::TextEdit::singleline(&mut v.find.key.text)
                .id(id)
                .desired_width(260.0)
                .hint_text("Find"),
        );
        if std::mem::take(&mut v.find.focus) {
            r.request_focus();
            if let Some(mut state) = egui::TextEdit::load_state(&ctx, id) {
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(v.find.key.text.chars().count()),
                );
                state.cursor.set_char_range(Some(all));
                state.store(&ctx, id);
            }
        }
        let mut changed = r.changed();
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            v.find_next(&ctx, ui.input(|i| i.modifiers.shift));
            ui.memory_mut(|m| m.request_focus(id));
        }
        let k = &mut v.find.key;
        for (on, label, about) in [
            (&mut k.case, "Aa", "Match case"),
            (&mut k.word, "W", "Match whole word only"),
            (
                &mut k.regex,
                ".*",
                "Regular expression ($1 in Replace is a group)",
            ),
        ] {
            if ui
                .selectable_label(*on, label)
                .on_hover_text(about)
                .clicked()
            {
                *on = !*on;
                changed = true;
            }
        }
        if changed {
            v.find.missed = false;
            if v.job.as_ref().is_some_and(|j| j.what == "Searching") {
                v.job = None;
            }
        }
        if ui
            .small_button("⏶")
            .on_hover_text("Find Previous (Shift+F3)")
            .clicked()
        {
            v.find_next(&ctx, true);
        }
        if ui
            .small_button("⏷")
            .on_hover_text("Find Next (F3)")
            .clicked()
        {
            v.find_next(&ctx, false);
        }
        if v.find.key.text.is_empty() {
            v.find.count = None;
        } else if let Ok(d) = &v.doc {
            let (codec, at, revision) = (d.snapshot().codec(), d.sel.range().start, d.revision());
            match v.find.query(codec) {
                Err(e) => {
                    ui.colored_label(t.error, e);
                }
                Ok(_) if v.find.missed => {
                    ui.colored_label(t.error, "No matches");
                }
                Ok(_) => {
                    let key = (v.find.key.clone(), revision);
                    match &v.find.count {
                        Some(c) if c.key == key => {
                            let finished = c.finished.load(Ordering::Acquire);
                            let f = c.found.lock().unwrap_or_else(|e| e.into_inner());
                            let mut text = match f.0.binary_search(&at) {
                                Ok(i) => format!("{} of {}", number(i as u64 + 1), number(f.1)),
                                Err(_) => crate::said!("{} matches", number(f.1)),
                            };
                            if !finished {
                                text.push_str(&format!(
                                    "  ({:.0}%)",
                                    c.progress.fraction() * 100.0
                                ));
                                ctx.request_repaint_after(Duration::from_millis(100));
                            }
                            ui.weak(text);
                        }
                        // of another text: stops counting
                        _ => v.find.count = None,
                    }
                }
            }
        }
    });
    bar.right(ui, |ui| {
        let close = ui.small_button("✖").on_hover_text("Close (Esc)").clicked();
        if close || ui.input(|i| i.key_pressed(Key::Escape)) {
            v.find.open = false;
            v.find.count = None;
            if v.job.as_ref().is_some_and(|j| j.what == "Searching") {
                v.job = None;
            }
            ui.memory_mut(|m| m.request_focus(focus_id));
        }
    });
    bar.done(ui);
}

fn replace_bar(v: &mut View, ui: &mut Ui, tab_id: u64, read_only: bool, notes: &mut Vec<String>) {
    let ctx = ui.ctx().clone();
    ui.add(
        egui::TextEdit::singleline(&mut v.find.with)
            .id(egui::Id::unique(("huge_replace", tab_id)))
            .desired_width(260.0)
            .hint_text("Replace with"),
    );
    let ready = !read_only && !v.find.key.text.is_empty() && v.job.is_none();
    if ui
        .add_enabled(ready, egui::Button::new("Replace"))
        .clicked()
    {
        v.replace(&ctx);
    }
    if ui
        .add_enabled(ready, egui::Button::new("Replace All"))
        .clicked()
    {
        v.replace_all(&ctx);
    }
    if read_only && ui.weak("The document is read-only").clicked() {
        notes.push("The document is read-only".into());
    }
}

#[allow(clippy::too_many_arguments)]
fn keys(
    v: &mut View,
    m: egui::Modifiers,
    ev: Event,
    shape: Shape,
    settings: &crate::editor::EditorSettings,
    read_only: bool,
    command: &mut Option<i32>,
    notes: &mut Vec<String>,
) {
    let mut typed = |v: &mut View, text: &str, typing: bool| {
        if read_only {
            notes.push("The document is read-only".into());
        } else {
            v.edit(None, text, typing);
        }
    };
    let Ok(d) = &v.doc else { return };
    let (caret, sel) = (d.sel.caret, d.sel.range());
    match ev {
        Event::Text(s) => {
            if !((m.ctrl || m.command) && !m.alt) {
                typed(v, &s, true);
            }
        }
        Event::Ime(egui::ImeEvent::Commit(s)) => typed(v, &s, true),
        Event::Paste(s) => {
            // line breaks as the document has them
            let eol = d.eol.as_str();
            let s = s
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\n', eol);
            typed(v, &s, false);
        }
        Event::Copy => *command = Some(CMD_COPY),
        Event::Cut => *command = Some(CMD_CUT),
        Event::Key {
            key,
            pressed: true,
            modifiers: m,
            ..
        } => {
            let s = d.snapshot();
            let ext = m.shift;
            let page = v.text_rows.max(2) as i64 - 1;
            match key {
                Key::Z if m.command && !m.alt => {
                    *command = Some(if m.shift { CMD_REDO } else { CMD_UNDO })
                }
                Key::Y if m.command && !m.alt && !m.shift => *command = Some(CMD_REDO),
                Key::A if m.command && !m.alt && !m.shift => *command = Some(CMD_SELECT_ALL),
                Key::ArrowLeft if m.command => v.move_to(v.word_move(false), ext),
                Key::ArrowRight if m.command => v.move_to(v.word_move(true), ext),
                Key::ArrowLeft if !ext && !sel.is_empty() => v.move_to(sel.start, false),
                Key::ArrowRight if !ext && !sel.is_empty() => v.move_to(sel.end, false),
                Key::ArrowLeft => v.move_to(s.prev_char(caret), ext),
                Key::ArrowRight => v.move_to(s.next_char(caret), ext),
                Key::ArrowUp if m.command => v.scroll(-1.0, shape),
                Key::ArrowDown if m.command => v.scroll(1.0, shape),
                Key::ArrowUp => v.move_rows(-1, shape, ext),
                Key::ArrowDown => v.move_rows(1, shape, ext),
                Key::PageUp => v.move_rows(-page, shape, ext),
                Key::PageDown => v.move_rows(page, shape, ext),
                Key::Home if m.command => v.move_to(s.start(), ext),
                Key::End if m.command => v.move_to(s.len(), ext),
                Key::Home => {
                    // to the text, then to the margin
                    let row = row_of(s, caret, shape);
                    let text = row
                        .cells
                        .iter()
                        .find(|c| !c.c.is_whitespace())
                        .map_or(row.start, |c| row.start + c.at as u64);
                    v.move_to(if caret == text { row.start } else { text }, ext);
                }
                Key::End => {
                    let row = row_of(s, caret, shape);
                    v.move_to(row.hit(f32::MAX), ext);
                }
                Key::Enter if !m.command && !m.alt => {
                    let mut text = d.eol.as_str().to_string();
                    if settings.auto_indent != crate::typing::AutoIndent::None {
                        let row = row_of(s, sel.start, Shape { tab: 1, wrap: None });
                        text.extend(
                            row.cells
                                .iter()
                                .take_while(|c| {
                                    row.start + (c.at as u64) < sel.start
                                        && matches!(c.c, ' ' | '\t')
                                })
                                .map(|c| c.c),
                        );
                    }
                    typed(v, &text, false);
                }
                Key::Tab if m.is_none() => {
                    let text = if settings.indent.spaces {
                        let size = settings.indent.size.max(1);
                        let col = row_of(s, sel.start, shape).col_of(sel.start);
                        " ".repeat(size - col % size)
                    } else {
                        "\t".into()
                    };
                    typed(v, &text, true);
                }
                Key::Backspace | Key::Delete if !m.alt => {
                    // Shift+Delete is Cut
                    if key == Key::Delete && m.shift_only() {
                        *command = Some(CMD_CUT);
                    } else if read_only {
                        notes.push("The document is read-only".into());
                    } else {
                        delete(v, key == Key::Delete, m.command);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn mouse(
    v: &mut View,
    ui: &Ui,
    resp: &egui::Response,
    text: Rect,
    (cw, rh): (f32, f32),
    focus_id: egui::Id,
) {
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    if resp.is_pointer_button_down_on() || resp.clicked() {
        ui.memory_mut(|m| m.request_focus(focus_id));
    }
    let primary = ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released());
    let (Some(p), true) = (resp.interact_pointer_pos(), primary) else {
        v.drag = None;
        return;
    };
    let Some(shown) = &v.shown else { return };
    let at = |p: egui::Pos2| {
        let y = (p.y - text.top()) / rh;
        let i = (y.max(0.0) as usize).min(shown.rows.len().saturating_sub(1));
        shown.rows[i].hit((p.x - text.left()) / cw + v.left)
    };
    let hit = at(p);
    // a quick drag has moved on in the frame of its press
    let pressed = ui.input(|i| i.pointer.press_origin()).map_or(hit, at);
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.triple_clicked() {
        let Ok(d) = &v.doc else { return };
        let s = d.snapshot();
        let row = s.row_start(hit);
        let (end, next) = s.row_end(row);
        v.select(row, next.unwrap_or(end));
        return;
    }
    if resp.double_clicked() {
        let w = v.word_at(hit);
        v.select(w.start, w.end);
        v.drag = Some(w);
        return;
    }
    if ui.input(|i| i.pointer.primary_pressed()) {
        v.move_to(pressed, shift);
        v.move_to(hit, shift || pressed != hit);
        v.reveal = None;
        v.drag = Some(pressed..pressed);
    } else if v.drag.is_some() && resp.dragged() {
        // past the edge: scrolls, faster further out
        let out = (p.y - text.bottom()).max(0.0) - (text.top() - p.y).max(0.0);
        if out != 0.0 {
            if let Some(shape) = v.shown.as_ref().map(|s| s.key.3) {
                v.scroll((out / rh).clamp(-20.0, 20.0), shape);
            }
            ui.ctx().request_repaint();
        }
        if v.doc.as_ref().is_ok_and(|d| d.sel.caret != hit) {
            v.move_to(hit, true);
            v.reveal = None;
        }
    }
}

/// The bar at the right: its thumb is where the text on screen is in the
/// file, by bytes, so it needs no count of the lines.
fn vertical_bar(
    v: &mut View,
    ui: &Ui,
    t: &crate::theme::Theme,
    area: Rect,
    shape: Shape,
    tab_id: u64,
) {
    let track = Rect::from_min_max(pos2(area.right() - BAR, area.top()), area.max);
    let Ok(d) = &v.doc else { return };
    let s = d.snapshot().clone();
    let seen = v
        .shown
        .as_ref()
        .map_or(0, |x| x.range.end.saturating_sub(x.range.start));
    let span = (s.len() - s.start()).saturating_sub(seen);
    let part = seen as f64 / (s.len().max(1)) as f64;
    let thumb = (track.height() * part as f32).clamp(24.0, track.height());
    let room = track.height() - thumb;
    let resp = ui.interact(
        track,
        egui::Id::unique(("huge_scroll", tab_id)),
        Sense::click_and_drag(),
    );
    if let (Some(p), true, true) = (resp.interact_pointer_pos(), room > 0.0, span > 0) {
        let at = ((p.y - track.top() - thumb / 2.0) / room).clamp(0.0, 1.0) as f64;
        let to = s.start() + (span as f64 * at) as u64;
        v.top = if at >= 1.0 {
            row_of(&s, s.len(), shape).start
        } else {
            row_of(&s, to, shape).start
        };
        v.above = 0.0;
        v.reveal = None;
    }
    let at = if span == 0 {
        0.0
    } else {
        ((v.top - s.start()) as f64 / span as f64).min(1.0) as f32
    };
    bar_thumb(
        ui,
        t,
        track,
        Rect::from_min_size(
            pos2(track.left() + 2.0, track.top() + room * at),
            vec2(BAR - 4.0, thumb),
        ),
        &resp,
    );
}

fn horizontal_bar(
    v: &mut View,
    ui: &Ui,
    t: &crate::theme::Theme,
    area: Rect,
    cols: usize,
    tab_id: u64,
) {
    let track = Rect::from_min_max(
        pos2(area.left(), area.bottom() - BAR),
        area.max - vec2(BAR, 0.0),
    );
    let widest = v
        .shown
        .iter()
        .flat_map(|s| &s.rows)
        .map(|r| r.cols)
        .max()
        .unwrap_or(0) as f32
        + 2.0;
    let most = (widest - cols as f32).max(0.0);
    v.left = v.left.min(most);
    let thumb = (track.width() * cols as f32 / widest.max(cols as f32)).max(24.0);
    let room = track.width() - thumb;
    let resp = ui.interact(
        track,
        egui::Id::unique(("huge_scroll_x", tab_id)),
        Sense::click_and_drag(),
    );
    if most == 0.0 {
        ui.painter().rect_filled(track, 0.0, t.bg);
        return;
    }
    if let Some(p) = resp.interact_pointer_pos() {
        let at = ((p.x - track.left() - thumb / 2.0) / room.max(1.0)).clamp(0.0, 1.0);
        v.left = (most * at).round();
    }
    bar_thumb(
        ui,
        t,
        track,
        Rect::from_min_size(
            pos2(track.left() + room * v.left / most, track.top() + 2.0),
            vec2(thumb, BAR - 4.0),
        ),
        &resp,
    );
}

fn bar_thumb(ui: &Ui, t: &crate::theme::Theme, track: Rect, thumb: Rect, resp: &egui::Response) {
    ui.painter().rect_filled(track, 0.0, t.bg);
    let strength = if resp.dragged() || resp.hovered() {
        0.7
    } else {
        0.4
    };
    ui.painter()
        .rect_filled(thumb, 4.0, t.dim_text.gamma_multiply(strength));
}

struct Look {
    font: FontId,
    cw: f32,
    rh: f32,
    margin: Rect,
    /// The width of the fold marks, at the right of the margin.
    marks: f32,
    text: Rect,
    focused: bool,
    whitespace: bool,
}

fn draw(v: &mut View, ui: &Ui, colors: &crate::theme::EditorColors, look: &Look) {
    let &Look { cw, rh, text, .. } = look;
    let codec = match &v.doc {
        Ok(d) => d.snapshot().codec(),
        Err(_) => return,
    };
    let query = (v.find.open && !v.find.key.text.is_empty())
        .then(|| v.find.query(codec).ok())
        .flatten();
    let (Ok(d), Some(shown)) = (&v.doc, &mut v.shown) else {
        return;
    };
    match query {
        Some(q) => {
            if shown.matches.as_ref().is_none_or(|(k, _)| *k != v.find.key) {
                let found = d.snapshot().matches_near(&q, shown.range.clone());
                shown.matches = Some((v.find.key.clone(), found));
            }
        }
        None => shown.matches = None,
    }
    let matches = shown.matches.as_ref().map_or(&[][..], |(_, m)| m);
    let match_color = crate::roles::roles().match_tint;
    let sel = d.sel.range();
    let caret = d.sel.caret;
    let margin = ui.painter_at(look.margin);
    margin.rect_filled(look.margin, 0.0, colors.margin_bg);
    let painter = ui.painter_at(text);
    let x_of = |col: usize| text.left() + (col as f32 - v.left) * cw;
    let mut line = shown.line;
    for (i, row) in shown.rows.iter().enumerate() {
        let y = text.top() + i as f32 * rh;
        if y > text.bottom() {
            break;
        }
        if i > 0 && row.line {
            line = if v.folds.is_empty() {
                line.map(|l| l + 1)
            } else {
                d.snapshot().line_of(row.start)
            };
        }
        if row.line && v.part.as_ref().is_some_and(|p| p.is_header(row.start)) {
            let folded = v.folds.begins(code::next_line(d.snapshot(), row.start));
            fold_mark(&margin, look, y, folded, colors);
            if folded {
                // as in the editor: a line under what is folded
                painter.hline(
                    text.x_range(),
                    y + rh - 0.5,
                    Stroke::new(1.0, colors.fold_fg),
                );
            }
        }
        if row.line {
            if let Some(l) = line {
                margin.text(
                    pos2(look.margin.right() - look.marks - cw * 0.5, y),
                    egui::Align2::RIGHT_TOP,
                    l + 1,
                    look.font.clone(),
                    colors.margin_fg,
                );
            }
        }
        let has_caret = row.start <= caret && (caret < row.end || (caret == row.end && !row.soft));
        if has_caret && sel.is_empty() {
            painter.rect_filled(
                Rect::from_min_size(pos2(text.left(), y), vec2(text.width(), rh)),
                0.0,
                colors.current_line,
            );
        }
        let mark = |r: &Range<u64>, color: Color32, past_end: bool| {
            if r.start > row.end || r.end < row.start || r.is_empty() {
                return;
            }
            let a = x_of(row.col_of(r.start.max(row.start)));
            let mut b = x_of(if r.end >= row.end {
                row.cols
            } else {
                row.col_of(r.end)
            });
            // the line break is selected too
            if past_end && r.end > row.end && !row.soft {
                b += cw;
            }
            if b > a {
                painter.rect_filled(Rect::from_min_max(pos2(a, y), pos2(b, y + rh)), 0.0, color);
            }
        };
        let near = matches.partition_point(|m| m.end <= row.start);
        for m in matches[near..].iter().take_while(|m| m.start < row.end) {
            mark(m, match_color, false);
        }
        mark(&sel, colors.selection, true);

        // the columns on screen: ASCII in one go, the rest one by one
        let first = v.left.floor() as usize;
        let cols = (text.width() / cw) as usize + 2;
        let from = row.cells.partition_point(|c| (c.col as usize) < first);
        let mut run = String::with_capacity(cols);
        // where its colours begin
        let mut inks: Vec<(usize, Color32)> = vec![(0, colors.fg)];
        let mut next = v.colors.partition_point(|(r, _)| r.end <= row.start);
        let mut spaces = String::new();
        for c in &row.cells[from..] {
            let col = c.col as usize - first;
            if col >= cols {
                break;
            }
            let at = row.start + c.at as u64;
            while v.colors.get(next).is_some_and(|(r, _)| r.end <= at) {
                next += 1;
            }
            let color = match v.colors.get(next) {
                Some((r, p)) if r.contains(&at) => p.color,
                _ => colors.fg,
            };
            if c.c.is_ascii_graphic() {
                run.extend(std::iter::repeat_n(' ', col.saturating_sub(run.len())));
                if inks.last().is_some_and(|i| i.1 != color) {
                    inks.push((run.len(), color));
                }
                run.push(c.c);
            } else if c.c == ' ' || c.c == '\t' {
                if look.whitespace {
                    let at = spaces.chars().count();
                    spaces.extend(std::iter::repeat_n(' ', col.saturating_sub(at)));
                    spaces.push(if c.c == ' ' { '·' } else { '→' });
                }
            } else {
                let (shown, color) = if c.c.is_control() || c.c == char::REPLACEMENT_CHARACTER {
                    ('¿', colors.whitespace)
                } else {
                    (c.c, color)
                };
                painter.text(
                    pos2(x_of(c.col as usize), y),
                    egui::Align2::LEFT_TOP,
                    shown,
                    look.font.clone(),
                    color,
                );
            }
        }
        for (s, inks) in [(run, inks), (spaces, vec![(0, colors.whitespace)])] {
            if s.is_empty() {
                continue;
            }
            // one layout for the row, whatever its colours
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = f32::INFINITY;
            for (i, (from, color)) in inks.iter().enumerate() {
                let to = inks.get(i + 1).map_or(s.len(), |n| n.0);
                let format = egui::TextFormat::simple(look.font.clone(), *color);
                job.append(&s[*from..to], 0.0, format);
            }
            let galley = painter.layout_job(job);
            painter.galley(pos2(x_of(first), y), galley, colors.fg);
        }
        if has_caret {
            let x = x_of(row.col_of(caret));
            let bar = Rect::from_min_size(pos2(x, y), vec2(2.0, rh));
            if look.focused {
                painter.rect_filled(bar, 0.0, colors.caret);
                ui.output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Normal,
                        rect: text,
                        cursor_rect: bar.intersect(text),
                        should_interrupt_composition: false,
                    });
                });
            } else {
                painter.rect_filled(bar, 0.0, colors.caret.gamma_multiply(0.4));
            }
        }
    }
}

/// The mark of a block in the margin: a box with a minus, or a plus when
/// it is folded.
fn fold_mark(
    painter: &egui::Painter,
    look: &Look,
    y: f32,
    folded: bool,
    colors: &crate::theme::EditorColors,
) {
    let size = (look.marks * 0.6).round();
    let center = pos2(look.margin.right() - look.marks / 2.0, y + look.rh / 2.0).round();
    let stroke = Stroke::new(1.0, colors.fold_fg);
    let square = Rect::from_center_size(center, vec2(size, size));
    painter.rect(
        square,
        0.0,
        colors.fold_fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let arm = (size / 2.0 - 2.0).max(1.0);
    painter.hline(center.x - arm..=center.x + arm, center.y, stroke);
    if folded {
        painter.vline(center.x, center.y - arm..=center.y + arm, stroke);
    }
}

/// What a tab shows, for the interface tests.
#[cfg(test)]
pub struct Seen {
    pub rows: Vec<String>,
    /// How many runs of text have a colour.
    pub colors: usize,
    /// The rows that head a block.
    pub headers: Vec<usize>,
}

#[cfg(test)]
pub fn seen(app: &App, index: usize) -> Seen {
    let v = &app.huge.views[&app.tabs[index].id];
    let s = v.doc.as_ref().unwrap().snapshot();
    let rows = &v.shown.as_ref().unwrap().rows;
    let heads = |r: &Row| v.part.as_ref().is_some_and(|p| p.is_header(r.start));
    Seen {
        rows: rows.iter().map(|r| s.text(r.start..r.end)).collect(),
        colors: v.colors.len(),
        headers: (0..rows.len()).filter(|i| heads(&rows[*i])).collect(),
    }
}

/// Whether the text of the active tab's huge file has the keyboard.
pub fn has_focus(app: &App) -> bool {
    let id = app.tabs[active_doc(app)].id;
    active(app) && app.huge.views.get(&id).is_some_and(|v| v.focused)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    const PLAIN: Shape = Shape { tab: 4, wrap: None };

    /// A file that goes away with the test.
    struct TempFile(PathBuf);

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A view of a file that holds `text`.
    fn view(text: &str) -> (TempFile, View) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("nex-huge-{}-{n}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        let file = TempFile(path.clone());
        let doc = HugeDoc::open(&path, None).map_err(|e| e.to_string());
        let mut v = View::new(0, doc);
        // counted in the background
        while snapshot(&v).lines().is_none() {
            std::thread::sleep(Duration::from_millis(1));
            v.doc.as_mut().unwrap().settle();
        }
        (file, v)
    }

    fn snapshot(v: &View) -> Snapshot {
        v.doc.as_ref().unwrap().snapshot().clone()
    }

    fn caret(v: &View) -> u64 {
        v.doc.as_ref().unwrap().sel.caret
    }

    fn shown(v: &View) -> Vec<String> {
        let s = snapshot(v);
        let rows = &v.shown.as_ref().unwrap().rows;
        rows.iter().map(|r| s.text(r.start..r.end)).collect()
    }

    #[test]
    fn rows_have_columns() {
        let (_file, v) = view("a\tb\u{65e5}c\nnext");
        let (rows, next) = lay_out(&snapshot(&v), 0, PLAIN);
        assert_eq!(rows.len(), 1);
        assert_eq!(next, Some(8));
        let row = &rows[0];
        assert!(row.line && !row.soft);
        // the tab goes to column 4, the wide character takes two
        let cols: Vec<u32> = row.cells.iter().map(|c| c.col).collect();
        assert_eq!(cols, [0, 1, 4, 5, 7]);
        assert_eq!(row.cols, 8);
        assert_eq!((row.col_of(2), row.col_of(6), row.col_of(7)), (4, 7, 8));
        assert_eq!((row.hit(0.2), row.hit(5.4), row.hit(99.0)), (0, 3, 7));
    }

    #[test]
    fn wraps_at_words() {
        let (_file, v) = view("one two three four\nx");
        let s = snapshot(&v);
        let shape = Shape {
            tab: 4,
            wrap: Some(9),
        };
        let (rows, _) = lay_out(&s, 0, shape);
        let text: Vec<String> = rows.iter().map(|r| s.text(r.start..r.end)).collect();
        assert_eq!(text, ["one two ", "three ", "four"]);
        assert!(rows[0].line && !rows[1].line);
        // the rows follow each other both ways
        let second = row_of(&s, 9, shape);
        assert_eq!(second.start, 8);
        assert_eq!(
            row_after(&s, &second, shape, &Folds::default())
                .unwrap()
                .start,
            14
        );
        assert_eq!(
            row_before(&s, &second, shape, &Folds::default())
                .unwrap()
                .start,
            0
        );
        let last = row_of(&s, 19, shape);
        assert_eq!(
            row_before(&s, &last, shape, &Folds::default())
                .unwrap()
                .start,
            14
        );
        assert!(row_after(&s, &last, shape, &Folds::default()).is_none());
    }

    #[test]
    fn words() {
        let (_file, mut v) = view("let foo_1 = bar;\nend");
        assert_eq!(v.word_at(5), 4..9);
        assert_eq!(v.word_at(3), 3..4);
        let mut stops = Vec::new();
        for _ in 0..4 {
            v.move_to(v.word_move(true), false);
            stops.push(caret(&v));
        }
        assert_eq!(stops, [4, 10, 12, 15]);
        v.move_to(v.word_move(false), false);
        assert_eq!(caret(&v), 12);
    }

    #[test]
    fn goes_to_what_was_typed() {
        let text: String = (1..=1000).map(|i| format!("{i:03}\n")).collect();
        let (_file, mut v) = view(&text);
        let mut go = |to: &str| {
            v.goto = to.into();
            v.go_typed().map(|_| {
                let s = snapshot(&v);
                s.line_of(caret(&v)).unwrap() + 1
            })
        };
        assert_eq!(go("500"), Ok(500));
        assert_eq!(go("+10"), Ok(510));
        assert_eq!(go("-20"), Ok(490));
        assert_eq!(go("1,000"), Ok(1000));
        assert_eq!(go("50%"), Ok(501));
        assert_eq!(go("0%"), Ok(1));
        for wrong in ["", "+", "abc", "120%"] {
            assert!(go(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn keeps_the_caret_on_screen() {
        let text: String = (0..100).map(|i| format!("{i:02}\n")).collect();
        let (_file, mut v) = view(&text);
        v.text_rows = 10;
        v.show_rows(PLAIN);
        assert_eq!(shown(&v)[0], "00");
        // as little as needed
        v.move_rows(10, PLAIN, false);
        v.show_rows(PLAIN);
        assert_eq!(shown(&v)[0], "01");
        // to the middle
        v.go(Place::Line(50, 1));
        v.show_rows(PLAIN);
        assert_eq!(shown(&v)[0], "45");
        assert_eq!(caret(&v), 151);
        // no further than the end
        v.scroll(500.0, PLAIN);
        v.show_rows(PLAIN);
        assert_eq!(shown(&v).last().unwrap(), "");
        assert_eq!(shown(&v)[0], "91");
        // whole rows: a part of one is kept until there is more
        v.scroll(-1.25, PLAIN);
        v.show_rows(PLAIN);
        assert_eq!((shown(&v)[0].as_str(), v.above), ("90", -0.25));
        v.scroll(-0.5, PLAIN);
        v.show_rows(PLAIN);
        assert_eq!((shown(&v)[0].as_str(), v.above), ("89", 0.25));
    }

    #[test]
    fn edits_and_undoes() {
        let (_file, mut v) = view("one two\n");
        v.select(4, 7);
        v.edit(None, "2", true);
        delete(&mut v, false, false);
        assert_eq!(snapshot(&v).text(0..5), "one \n");
        delete(&mut v, false, true);
        assert_eq!(snapshot(&v).text(0..1), "\n");
        let d = v.doc.as_mut().unwrap();
        while d.undo() {}
        assert_eq!(d.snapshot().text(0..8), "one two\n");
        assert!(!d.is_dirty());
    }

    #[test]
    fn writes_sizes() {
        assert_eq!(size_text(5 << 30), "5.0 GB");
        assert_eq!(number(7), "7");
        assert_eq!(number(52_794_723), "52,794,723");
        assert_eq!(number(100_000), "100,000");
    }
}
