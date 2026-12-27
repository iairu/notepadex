//! Beyond Notepad++: View > Log Viewer, on top of View > Monitoring (tail
//! -f). The document's tab shows its file as a log:
//!
//! - lines are coloured by their level, and stack traces belong to the
//!   entry above them;
//! - filters hide the lines that do not match (or those that do), by text,
//!   regular expression, level and time;
//! - highlight rules of one's own colour matches or whole lines;
//! - "Go to" jumps to a time of day, a date, or some minutes on;
//! - other logs can be added, and are merged by their time stamps;
//! - a rotated log is followed into its new file without missing lines,
//!   and its older files (compressed ones too) can be loaded.
//!
//! While Monitoring is on, new lines are read from the end of the file by
//! a thread of its own (nex_log::tail); the document is not reloaded until
//! the text is shown again. Documents without a file, and files in the web
//! app, are shown as they are in the editor. The engine is the crate
//! nex-log; the drawing is in [`ui`].

#[cfg(not(target_arch = "wasm32"))]
mod rest;
mod ui;

pub use ui::{rules_window, show};

use crate::app::App;
use crate::workers::Making;
use nex_log::model::{self, LineId, Merged, Timeline};
use nex_log::parse::{self, Goto, Level};
use nex_log::rules::{Filter, Highlight, Pattern};
use nex_log::tail;
#[cfg(not(target_arch = "wasm32"))]
pub use rest::{pack, weight};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

pub const CMD_LOG_VIEWER: i32 = 918_400;
pub const CMD_HIGHLIGHT_RULES: i32 = 918_401;
pub const CMD_ADD_LOGS: i32 = 918_402;
pub const CMD_OLDER_FILES: i32 = 918_403;
pub const CMD_GOTO: i32 = 918_404;
pub const CMD_FIND: i32 = 918_405;
pub const CMD_FIND_NEXT: i32 = 918_406;
pub const CMD_FIND_PREV: i32 = 918_407;
pub const CMD_NEXT_ERROR: i32 = 918_408;
pub const CMD_PREV_ERROR: i32 = 918_409;
pub const CMD_CLEAR_FILTERS: i32 = 918_410;
pub const CMD_COPY: i32 = 918_411;
pub const CMD_SELECT_ALL: i32 = 918_412;

pub const TITLE: &str = "Log Viewer";
const CONFIG: &str = "logviewer.json";

/// Lines a new view is applied to in one step, and the time a frame takes
/// for such steps, in seconds.
const STEP: usize = 5_000;
const BUDGET: f64 = 0.010;
/// The same for the logs of tabs that are not on screen, all of them
/// together, and how long their news may wait.
const HIDDEN_BUDGET: f64 = 0.002;
#[cfg(not(target_arch = "wasm32"))]
const HIDDEN_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

pub fn handles(id: i32) -> bool {
    (CMD_LOG_VIEWER..=CMD_SELECT_ALL).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("View: Log Viewer", CMD_LOG_VIEWER),
        ("Log Viewer: Highlight Rules", CMD_HIGHLIGHT_RULES),
        ("Log Viewer: Add Logs", CMD_ADD_LOGS),
        ("Log Viewer: Load Older Files", CMD_OLDER_FILES),
        ("Log Viewer: Go to Time", CMD_GOTO),
        ("Log Viewer: Next Error", CMD_NEXT_ERROR),
        ("Log Viewer: Previous Error", CMD_PREV_ERROR),
        ("Log Viewer: Clear Filters", CMD_CLEAR_FILTERS),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

/// The Notepad++ command `id` as the log viewer has it, when the active tab
/// shows a log.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if app.logs.views.is_empty() || !active(app) {
        return None;
    }
    Some(match id {
        IDM_EDIT_COPY => CMD_COPY,
        IDM_EDIT_SELECTALL => CMD_SELECT_ALL,
        IDM_SEARCH_GOTOLINE => CMD_GOTO,
        IDM_SEARCH_FIND | IDM_SEARCH_FINDINCREMENT => CMD_FIND,
        IDM_SEARCH_FINDNEXT => CMD_FIND_NEXT,
        IDM_SEARCH_FINDPREV => CMD_FIND_PREV,
        _ => return None,
    })
}

// ----- settings -----------------------------------------------------------------

/// What is kept between runs, in logviewer.json.
#[derive(Debug, Clone, PartialEq)]
struct Settings {
    rules: Vec<Highlight>,
    /// Files named *.log open in the log viewer.
    open_logs: bool,
    /// The bars of the entries over time.
    timeline: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            rules: Vec::new(),
            open_logs: false,
            timeline: true,
        }
    }
}

impl Settings {
    fn from_json(text: &str) -> Settings {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        let on = |v: &Value, key: &str, or: bool| v[key].as_bool().unwrap_or(or);
        Settings {
            open_logs: on(&v, "openLogFiles", false),
            timeline: on(&v, "timeline", true),
            rules: v["rules"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| Highlight {
                    pattern: Pattern::new(
                        r["pattern"].as_str().unwrap_or_default(),
                        on(r, "regex", false),
                        on(r, "matchCase", false),
                    ),
                    enabled: on(r, "enabled", true),
                    whole_line: on(r, "wholeLine", false),
                    colour: r["colour"]
                        .as_str()
                        .and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
                        .unwrap_or(RULE_COLOURS[0])
                        & 0xFF_FFFF,
                })
                .collect(),
        }
    }

    fn to_json(&self) -> String {
        let rules: Vec<Value> = self
            .rules
            .iter()
            .map(|r| {
                json!({
                    "pattern": r.pattern.text,
                    "regex": r.pattern.regex,
                    "matchCase": r.pattern.match_case,
                    "enabled": r.enabled,
                    "wholeLine": r.whole_line,
                    "colour": format!("#{:06X}", r.colour),
                })
            })
            .collect();
        format!(
            "{:#}\n",
            json!({
                "openLogFiles": self.open_logs,
                "timeline": self.timeline,
                "rules": rules,
            })
        )
    }
}

/// The colours new highlight rules get, one after the other.
const RULE_COLOURS: [u32; 8] = [
    0xFFE066, 0x8CE99A, 0x74C0FC, 0xFFA8A8, 0xD0BFFF, 0xFFC078, 0x66D9E8, 0xFCC2D7,
];

// ----- state ----------------------------------------------------------------------

/// A place in the log: before character `col` of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pos {
    id: LineId,
    col: usize,
}

/// Where the lines of a source come from.
enum Origin {
    /// A file, read and followed by a thread.
    #[cfg(not(target_arch = "wasm32"))]
    File(tail::Follower),
    /// The text of an open document, taken at this revision.
    Text { tab: u64, revision: Option<u64> },
}

/// A document as it is in the editor: its tab, revision and text, whether
/// that is long, and when its file was changed.
type DocText = (u64, u64, nex_core::FrozenText, bool, i64);

/// A log of the view, next to its [`model::Source`].
struct Feed {
    name: String,
    path: Option<PathBuf>,
    origin: Origin,
    /// The text of a long document being read, and its revision.
    reading: Option<(u64, Making<nex_log::model::Batch>)>,
    loading: bool,
    /// Why the file cannot be read at the moment.
    missing: Option<String>,
    /// The lines new files began at after a rotation.
    marks: Vec<u32>,
    /// What its file had that is new while the view rests ([`rest`]).
    #[cfg(not(target_arch = "wasm32"))]
    waiting: rest::Waiting,
    /// Bytes left out at the start of a very large log.
    skipped: u64,
    /// The older files there are, and whether they were loaded.
    older: Vec<PathBuf>,
    with_older: bool,
    /// Its time shift as typed.
    shift: String,
}

/// The log view of one document.
struct View {
    /// Empty while the view rests.
    merged: Merged,
    #[cfg(not(target_arch = "wasm32"))]
    rest: Option<rest::Rest>,
    feeds: Vec<Feed>,
    follow: bool,
    /// The read-only state the document had, whether this view turned
    /// Monitoring on, and the file as the document has it.
    was_read_only: bool,
    auto_monitor: bool,
    stamp: Option<(std::time::SystemTime, u64)>,

    // what is shown
    levels: [bool; 7],
    filters: Vec<Filter>,
    /// The filter being typed.
    typed: String,
    regex: bool,
    match_case: bool,
    from: Option<i64>,
    until: Option<i64>,

    find: String,
    goto: String,
    focus_find: bool,
    focus_goto: bool,

    anchor: Option<Pos>,
    caret: Option<Pos>,
    /// The first row on screen (with a part of it), and the line it is:
    /// that stays in place while lines are added above or hidden.
    top: f64,
    top_line: Option<LineId>,
    x: f32,
    widest: f32,
    /// Some line does not fit in the width.
    wide: bool,
    /// The end of the log is on screen and stays there.
    at_end: bool,
    /// Rows there were when the end was left.
    rows_seen: usize,
    /// Scroll to this place.
    reveal: Option<Pos>,
    /// Rows that fit on screen.
    page: usize,

    timeline: Option<Timeline>,
    timeline_of: (u64, usize),
    timeline_next: f64,
    /// Where a drag over the timeline began.
    timeline_from: Option<i64>,
    /// The word the context menu is about.
    word: String,
    /// Its tab is on screen: the threads that read its files wake the
    /// window for new lines.
    on_screen: Arc<AtomicBool>,
}

impl View {
    fn new() -> View {
        View {
            merged: Merged::default(),
            #[cfg(not(target_arch = "wasm32"))]
            rest: None,
            feeds: Vec::new(),
            follow: false,
            was_read_only: false,
            auto_monitor: false,
            stamp: None,
            levels: [true; 7],
            filters: Vec::new(),
            typed: String::new(),
            regex: false,
            match_case: false,
            from: None,
            until: None,
            find: String::new(),
            goto: String::new(),
            focus_find: false,
            focus_goto: false,
            anchor: None,
            caret: None,
            top: 0.0,
            top_line: None,
            x: 0.0,
            widest: 0.0,
            wide: false,
            at_end: true,
            rows_seen: 0,
            reveal: None,
            page: 1,
            timeline: None,
            timeline_of: (u64::MAX, 0),
            timeline_next: 0.0,
            timeline_from: None,
            word: String::new(),
            on_screen: Arc::new(AtomicBool::new(true)),
        }
    }

    fn add(&mut self, feed: Feed) {
        #[cfg(not(target_arch = "wasm32"))]
        self.wake();
        self.merged.add_source();
        self.feeds.push(feed);
    }

    /// Lines were taken away: places in the log may no longer exist.
    fn forget_places(&mut self) {
        self.anchor = None;
        self.caret = None;
        self.top_line = None;
        self.reveal = None;
    }

    fn remove(&mut self, s: usize) {
        self.feeds.remove(s);
        self.merged.remove_source(s);
        self.forget_places();
    }

    /// The filters as they are set now, given to the engine.
    fn apply_view(&mut self) {
        let typed = Pattern::new(&self.typed, self.regex, self.match_case);
        let view = model::View {
            levels: self.levels,
            filters: self.filters.clone(),
            narrow: (!typed.is_empty()).then_some(typed),
            from: self.from,
            until: self.until,
        };
        self.merged.set_view(view);
    }

    fn filtered(&self) -> bool {
        self.levels != [true; 7]
            || !self.typed.is_empty()
            || self.filters.iter().any(|f| f.enabled)
            || self.from.is_some()
            || self.until.is_some()
    }

    fn clear_filters(&mut self) {
        self.levels = [true; 7];
        self.typed.clear();
        self.filters.clear();
        self.from = None;
        self.until = None;
        self.apply_view();
    }

    /// Keeps a filter: only the lines with `text`, or all but them.
    fn keep_filter(&mut self, pattern: Pattern, exclude: bool) {
        if pattern.is_empty() || pattern.error().is_some() {
            return;
        }
        let f = Filter {
            pattern,
            exclude,
            enabled: true,
        };
        if !self.filters.contains(&f) {
            self.filters.push(f);
        }
    }

    fn select(&mut self, pos: Pos, extend: bool) {
        if !extend || self.anchor.is_none() {
            self.anchor = Some(pos);
        }
        self.caret = Some(pos);
    }

    /// Selects `a..b` of a line and scrolls to it.
    fn show_range(&mut self, id: LineId, a: usize, b: usize) {
        self.anchor = Some(Pos { id, col: a });
        self.caret = Some(Pos { id, col: b });
        self.reveal = Some(Pos { id, col: a });
        self.at_end = false;
        self.rows_seen = self.merged.visible().len();
    }

    /// The row the keyboard is at: the caret's, or the first on screen.
    fn row(&self) -> usize {
        match self.caret {
            Some(c) => self.merged.row_of(c.id),
            None => self.top.ceil() as usize,
        }
    }

    /// The selection's ends as (row, column), the first one first.
    fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, c) = (self.anchor?, self.caret?);
        let place = |p: Pos| (self.merged.row_of(p.id), p.col);
        let (a, c) = (place(a), place(c));
        (a != c).then(|| (a.min(c), a.max(c)))
    }

    /// The selected text; the caret's line when nothing is selected.
    fn selected_text(&self) -> String {
        let rows = self.merged.visible();
        let Some((a, b)) = self.selection() else {
            return self
                .caret
                .and_then(|c| self.merged.row_of_shown(c.id))
                .map(|r| format!("{}\n", self.merged.text(rows[r])))
                .unwrap_or_default();
        };
        let mut out = String::new();
        for (row, id) in rows.iter().enumerate().take(b.0 + 1).skip(a.0) {
            let text = self.merged.text(*id);
            let from = if row == a.0 { byte_at(text, a.1) } else { 0 };
            let to = if row == b.0 {
                byte_at(text, b.1)
            } else {
                text.len()
            };
            out.push_str(&text[from.min(to)..to]);
            if row < b.0 {
                out.push('\n');
            }
        }
        out
    }

    /// Finds the text of the find box in the shown lines, after the caret
    /// (or before it), around the end. Returns whether there is one.
    fn find_again(&mut self, forward: bool) -> bool {
        let pattern = Pattern::new(&self.find, false, false);
        let rows = self.merged.visible();
        if rows.is_empty() {
            return false;
        }
        let start = self.row().min(rows.len() - 1);
        // the columns of the selection: a match there was found before
        let (from, to) = match (self.anchor, self.caret) {
            (Some(a), Some(c)) if a.id == c.id => (a.col.min(c.col), a.col.max(c.col)),
            (_, Some(c)) => (c.col, c.col),
            _ => (0, 0),
        };
        let n = rows.len();
        for i in 0..=n {
            let row = if forward {
                (start + i) % n
            } else {
                (start + n - i % n) % n
            };
            let id = rows[row];
            let text = self.merged.text(id);
            let matches = pattern.find_all(text);
            let col = |b: usize| text[..b].chars().count();
            let fits = |m: &(usize, usize)| match (i, forward) {
                (0, true) => col(m.0) >= to,
                (0, false) => col(m.1) <= from,
                _ => true,
            };
            let hit = if forward {
                matches.iter().find(|m| fits(m))
            } else {
                matches.iter().rev().find(|m| fits(m))
            };
            if let Some(&(a, b)) = hit {
                let (a, b) = (col(a), col(b));
                self.show_range(id, a, b);
                return true;
            }
        }
        false
    }

    /// Goes to the next entry that is an error, or the one before.
    fn next_error(&mut self, forward: bool) -> bool {
        let rows = self.merged.visible();
        let is =
            |id: &LineId| self.merged.level(*id) >= Level::Error && !self.merged.continues(*id);
        let row = self.row().min(rows.len());
        let started = self.caret.is_some();
        let hit = if forward {
            let from = (row + started as usize).min(rows.len());
            rows[from..].iter().find(|id| is(id))
        } else {
            rows[..row].iter().rev().find(|id| is(id))
        };
        let Some(&id) = hit else {
            return false;
        };
        self.show_range(id, 0, 0);
        true
    }

    /// The first and the last time shown.
    fn span(&self) -> Option<(i64, i64)> {
        let rows = self.merged.visible();
        let first = rows.iter().find_map(|id| self.merged.time(*id))?;
        let last = rows.iter().rev().find_map(|id| self.merged.time(*id))?;
        Some((first, last))
    }

    fn go_to_time(&mut self, time: i64) {
        let rows = self.merged.visible();
        if rows.is_empty() {
            return;
        }
        let id = rows[self.merged.row_at(time).min(rows.len() - 1)];
        self.show_range(id, 0, 0);
    }

    /// Goes to what was typed: a time, or a line number of the first log.
    fn go_to(&mut self, zone: i64) -> Result<(), String> {
        let Some(goto) = parse::parse_goto(&self.goto, zone) else {
            return Err(
                "Go to: type a time such as 15:30, 2026-12-22 15:30 or +5m, or a line number"
                    .into(),
            );
        };
        if let Goto::Line(n) = goto {
            // in the log the caret is in
            let source = self.caret.map_or(0, |c| c.id.source);
            let len = self
                .merged
                .sources
                .get(source as usize)
                .map_or(0, model::Source::len);
            let rows = self.merged.visible();
            if len == 0 || rows.is_empty() {
                return Err("Go to: there are no lines".into());
            }
            let id = LineId {
                source,
                line: (n.clamp(1, len) - 1) as u32,
            };
            let shown = rows[self.merged.row_of(id).min(rows.len() - 1)];
            self.show_range(shown, 0, 0);
            return Ok(());
        }
        let Some((first, last)) = self.span() else {
            return Err("Go to: no time stamps were found in this log".into());
        };
        let rows = self.merged.visible();
        let now = rows
            .get(self.row().min(rows.len() - 1))
            .and_then(|id| self.merged.time(*id))
            .unwrap_or(first);
        let time = match goto {
            Goto::Time(t) => t,
            Goto::Relative(d) => now.saturating_add(d),
            Goto::Clock(c) => clock_on_day(c, now, first, last, zone * parse::SECOND),
            Goto::Line(_) => return Ok(()),
        };
        self.go_to_time(time);
        if time > last {
            return Err("Go to: the log ends before that time".into());
        }
        if time < first {
            return Err("Go to: the log begins after that time".into());
        }
        Ok(())
    }

    /// Takes in what the threads read and the documents' changes, until
    /// `over` says that the time is up. Returns whether some may be left.
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut, unused_variables))]
    #[cfg_attr(target_arch = "wasm32", allow(clippy::ptr_arg))]
    fn pump(
        &mut self,
        ctx: &egui::Context,
        texts: &[DocText],
        zone: i64,
        notes: &mut Vec<String>,
        over: &dyn Fn() -> bool,
    ) -> bool {
        let mut cleared = false;
        let mut left = false;
        for (s, feed) in self.feeds.iter_mut().enumerate() {
            match &mut feed.origin {
                #[cfg(not(target_arch = "wasm32"))]
                Origin::File(follower) => loop {
                    if over() {
                        left = true;
                        break;
                    }
                    let event = feed.waiting.next();
                    let Some(event) = event.or_else(|| follower.events.try_recv().ok()) else {
                        break;
                    };
                    match event {
                        tail::Event::Lines {
                            batch,
                            replace_last,
                        } => self.merged.append(s, &batch, replace_last),
                        tail::Event::Loaded { skipped } => {
                            feed.loading = false;
                            feed.skipped = skipped;
                        }
                        tail::Event::Rotated => {
                            feed.marks.push(self.merged.sources[s].len() as u32);
                            if let Some(p) = &feed.path {
                                feed.older = tail::rotated_files(p);
                            }
                            notes.push(format!(
                                "{} was rotated: now following the new file",
                                feed.name
                            ));
                        }
                        tail::Event::Missing(why) => feed.missing = Some(why),
                        tail::Event::Back => feed.missing = None,
                    }
                },
                Origin::Text { tab, revision } => {
                    let Some((_, rev, text, long, modified)) = texts.iter().find(|t| t.0 == *tab)
                    else {
                        continue;
                    };
                    let made = match feed.reading.as_ref().map(|(_, m)| m.take()) {
                        Some(None) => continue,
                        Some(Some(batch)) => feed
                            .reading
                            .take()
                            .map(|(rev, _)| (rev, batch.unwrap_or_default())),
                        None => None,
                    };
                    let (rev, batch) = match made {
                        // (of an older text: the newer one follows)
                        Some(made) => made,
                        None => {
                            let (text, modified) = (text.clone(), *modified);
                            let read = move || tail::parse_text(&text.into_text(), modified, zone);
                            if *long {
                                feed.reading = Some((*rev, Making::start(ctx, read)));
                                continue;
                            }
                            (*rev, read())
                        }
                    };
                    self.merged.clear_source(s);
                    self.merged.append(s, &batch, false);
                    *revision = Some(rev);
                    feed.loading = false;
                    cleared = true;
                }
            }
        }
        if cleared {
            self.forget_places();
        }
        left
    }
}

/// A time of day on the day of `near`, or on the first or last day of the
/// log when that is outside of it.
fn clock_on_day(clock: i64, near: i64, first: i64, last: i64, zone: i64) -> i64 {
    let on = |t: i64| (t + zone).div_euclid(parse::DAY) * parse::DAY + clock - zone;
    [near, last, first]
        .into_iter()
        .map(on)
        .find(|t| (first..=last).contains(t))
        .unwrap_or_else(|| on(near))
}

/// The byte of character `col` of a text, or its end.
fn byte_at(text: &str, col: usize) -> usize {
    text.char_indices().nth(col).map_or(text.len(), |(i, _)| i)
}

/// The word at character `col`: letters, digits and what joins them in
/// names, addresses and paths.
fn word_at(text: &str, col: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@' | '$');
    let mut a = col.min(chars.len());
    if a == chars.len() || !part(chars[a]) {
        if a > 0 && part(chars[a - 1]) {
            a -= 1;
        } else {
            return (a, (a + 1).min(chars.len()));
        }
    }
    let mut b = a;
    while a > 0 && part(chars[a - 1]) {
        a -= 1;
    }
    while b < chars.len() && part(chars[b]) {
        b += 1;
    }
    // a sentence's full stop is not of the word
    while b > a + 1 && matches!(chars[b - 1], '.' | '-') {
        b -= 1;
    }
    (a, b)
}

/// The log views of the open documents, by tab id.
#[derive(Default)]
pub struct Logs {
    views: HashMap<u64, View>,
    settings: Settings,
    loaded: bool,
    /// Tabs already checked against "Open .log files in the log viewer".
    seen: HashSet<u64>,
    /// Tabs of a session that are shown as logs from the next frame on.
    restore: HashSet<u64>,
    /// The Highlight Rules window: the settings being edited.
    dialog: Option<Settings>,
}

impl Logs {
    /// Whether the document of tab `id` is shown as a log.
    pub fn is_on(&self, id: u64) -> bool {
        self.views.contains_key(&id)
    }

    /// Whether tab `id` is shown as a log, or will be once the session is
    /// back.
    pub fn is_log(&self, id: u64) -> bool {
        self.is_on(id) || self.restore.contains(&id)
    }

    /// Tab `id` is of a session, which had it as a log or not: "Open .log
    /// files in the log viewer" does not decide again.
    pub fn restore(&mut self, id: u64, log: bool) {
        self.seen.insert(id);
        if log && !self.is_on(id) {
            self.restore.insert(id);
        }
    }

    /// Whether a document shown as a log is read-only by itself, not only
    /// for the view.
    pub fn own_read_only(&self, id: u64) -> Option<bool> {
        self.views.get(&id).map(|v| v.was_read_only)
    }

    /// Whether the document of tab `id`, shown as a log, is read-only and
    /// monitored by itself, not only for the view. None: it is no log.
    pub fn own_state(&self, id: u64) -> Option<(bool, bool)> {
        self.views.get(&id).map(|v| {
            let monitoring = v.follow && !v.auto_monitor;
            (v.was_read_only || monitoring, monitoring)
        })
    }

    /// The document comes back to tab `id` from its clone, with what was
    /// set there: it has that when the log is closed. False: it is no log.
    pub fn set_own_state(&mut self, id: u64, read_only: bool, monitoring: bool) -> bool {
        let Some(v) = self.views.get_mut(&id) else {
            return false;
        };
        v.was_read_only = read_only && !monitoring;
        v.auto_monitor = v.follow && !monitoring;
        true
    }
}

impl Logs {
    /// `settings.json` changed them: read again when they are needed.
    pub fn reload_settings(&mut self) {
        self.loaded = false;
    }
}

#[cfg(test)]
pub fn default_text() -> String {
    Settings::default().to_json()
}

fn load_settings(app: &mut App) {
    if !app.logs.loaded {
        app.logs.loaded = true;
        if let Some(text) = crate::settings_json::stores::read(CONFIG) {
            app.logs.settings = Settings::from_json(&text);
        }
    }
}

fn save_settings(app: &mut App, ctx: &egui::Context) {
    if let Err(e) = crate::settings_json::stores::write(CONFIG, &app.logs.settings.to_json()) {
        app.notify(
            ctx,
            format!("The log viewer's settings could not be saved: {e}"),
        );
    }
}

/// Whether tab `index` is shown as a log.
pub fn shows(app: &App, index: usize) -> bool {
    app.tabs.get(index).is_some_and(|t| app.logs.is_on(t.id))
}

fn active_doc(app: &App) -> usize {
    crate::views::document_index(app, app.active.min(app.tabs.len() - 1))
}

/// Whether the active tab is shown as a log.
pub fn active(app: &App) -> bool {
    !app.tabs.is_empty() && shows(app, active_doc(app))
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_LOG_VIEWER && active(app)
}

/// The local time zone, in seconds east of UTC.
fn zone() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::platform::utc_offset_secs()
    }
    #[cfg(target_arch = "wasm32")]
    {
        -(js_sys::Date::new_0().get_timezone_offset() * 60.0) as i64
    }
}

fn unix_seconds(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The feed of a file on disk.
#[cfg(not(target_arch = "wasm32"))]
fn file_feed(
    ctx: &egui::Context,
    path: &Path,
    with_older: bool,
    follow: bool,
    on_screen: &Arc<AtomicBool>,
) -> Feed {
    let older = tail::rotated_files(path);
    let history = if with_older {
        older.clone()
    } else {
        Vec::new()
    };
    let (ctx, on_screen) = (ctx.clone(), on_screen.clone());
    let follower = tail::Follower::start(
        tail::Tail::new(path.to_path_buf(), history, zone()),
        follow,
        move || {
            if on_screen.load(Relaxed) {
                ctx.request_repaint();
            } else {
                // many logs written to all the time: a frame for all
                ctx.request_repaint_after(HIDDEN_WAIT);
            }
        },
    );
    Feed {
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        path: Some(path.to_path_buf()),
        origin: Origin::File(follower),
        reading: None,
        loading: true,
        missing: None,
        marks: Vec::new(),
        #[cfg(not(target_arch = "wasm32"))]
        waiting: Default::default(),
        skipped: 0,
        older,
        with_older,
        shift: String::new(),
    }
}

/// The feed of tab `index`: its file, or its text when that is not the same
/// (unsaved changes, a password, no file at all).
fn tab_feed(
    app: &App,
    ctx: &egui::Context,
    index: usize,
    follow: bool,
    on_screen: &Arc<AtomicBool>,
) -> Feed {
    let tab = &app.tabs[index];
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = file_of(app, index) {
        return file_feed(ctx, &p, false, follow, on_screen);
    }
    let _ = (ctx, follow, on_screen);
    Feed {
        name: tab.name(),
        path: tab.doc.path.clone(),
        origin: Origin::Text {
            tab: tab.id,
            revision: None,
        },
        reading: None,
        loading: true,
        missing: None,
        marks: Vec::new(),
        #[cfg(not(target_arch = "wasm32"))]
        waiting: Default::default(),
        skipped: 0,
        older: Vec::new(),
        with_older: false,
        shift: String::new(),
    }
}

/// The file that holds the text of tab `index`.
fn file_of(app: &App, index: usize) -> Option<PathBuf> {
    let doc = &app.tabs[index].doc;
    if crate::platform::IS_WEB || doc.is_dirty() || doc.is_encrypted() {
        return None;
    }
    doc.path
        .clone()
        .filter(|p| crate::drives::is_file(p) == Some(true))
}

/// Shows the document of tab `index` as a log.
fn open(app: &mut App, ctx: &egui::Context, index: usize) {
    // the text of a huge file is not in the document
    let doc = &app.tabs[index].doc;
    if doc.is_outside() && doc.is_dirty() {
        app.notify(ctx, "Save the file first");
        return;
    }
    let file = file_of(app, index);
    let mut view = View::new();
    let tab = &mut app.tabs[index];
    view.was_read_only = tab.view.read_only && !tab.view.monitoring;
    if let Some(p) = &file {
        view.stamp = if tab.view.monitoring {
            tab.view.monitor_stamp
        } else {
            crate::drives::stamp(p)
        };
        if !tab.view.monitoring {
            tab.view.monitoring = true;
            tab.view.monitor_stamp = view.stamp;
            view.auto_monitor = true;
        }
    }
    view.follow = tab.view.monitoring;
    tab.view.read_only = true;
    tab.view.focus = true;
    let id = tab.id;
    let feed = tab_feed(app, ctx, index, view.follow, &view.on_screen);
    view.add(feed);
    app.logs.views.insert(id, view);
}

/// Shows the text of tab `index` again, as the file has it now, at the line
/// that was selected.
fn close(app: &mut App, index: usize) {
    let id = app.tabs[index].id;
    let Some(view) = app.logs.views.remove(&id) else {
        return;
    };
    let tab = &mut app.tabs[index];
    if view.auto_monitor {
        tab.view.monitoring = false;
    }
    tab.view.read_only = view.was_read_only || tab.view.monitoring;
    tab.view.focus = true;
    // Monitoring reloads the document when this is not the file's
    tab.view.monitor_stamp = view.stamp;
    let is_file = view.feeds.first().is_some_and(|f| {
        !matches!(f.origin, Origin::Text { .. }) && f.path.is_some() && f.path == tab.doc.path
    });
    let now = tab.doc.path.as_deref().and_then(crate::drives::stamp);
    if is_file && !tab.view.monitoring && now.is_some() && now != view.stamp {
        crate::file_watch::reload(app, index, true);
    }
    // the lines of the first log are those of the document while its file
    // is read from the start and was not replaced
    let same = view
        .feeds
        .first()
        .is_some_and(|f| f.skipped == 0 && !f.with_older && f.marks.is_empty());
    if let Some(c) = view.caret.filter(|c| same && c.id.source == 0) {
        if crate::huge_view::shows(app, index) {
            let line = crate::huge_view::Place::Line(c.id.line as u64, 0);
            crate::huge_view::place(app, index, line);
            return;
        }
        let tab = &mut app.tabs[index];
        if (c.id.line as usize) < tab.doc.len_lines() {
            let at = tab.doc.line_start(c.id.line as usize);
            tab.doc.set_caret(at, false);
            tab.view.reveal_caret = true;
        }
    }
}

/// Adds files to the active view; those it has already are left out.
#[cfg(not(target_arch = "wasm32"))]
fn add_files(app: &mut App, ctx: &egui::Context, files: &[PathBuf]) {
    let id = app.tabs[active_doc(app)].id;
    if let Some(view) = app.logs.views.get_mut(&id) {
        for f in files {
            if !view.feeds.iter().any(|x| x.path.as_ref() == Some(f)) {
                let feed = file_feed(ctx, f, false, view.follow, &view.on_screen);
                view.add(feed);
            }
        }
    }
}

/// Adds the document of tab `index` to the view of tab `to`.
fn add_tab(app: &mut App, ctx: &egui::Context, to: u64, index: usize) {
    let view = app.logs.views.get(&to);
    let Some((follow, on_screen)) = view.map(|v| (v.follow, v.on_screen.clone())) else {
        return;
    };
    let feed = tab_feed(app, ctx, index, follow, &on_screen);
    if let Some(view) = app.logs.views.get_mut(&to) {
        view.add(feed);
    }
}

/// Reads log `s` of a view again, its older files first.
#[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
fn load_older(view: &mut View, ctx: &egui::Context, s: usize) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = view.feeds[s].path.clone() {
        let shift = std::mem::take(&mut view.feeds[s].shift);
        view.feeds[s] = Feed {
            shift,
            ..file_feed(ctx, &path, true, view.follow, &view.on_screen)
        };
        view.merged.clear_source(s);
        view.forget_places();
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    load_settings(app);
    if id == CMD_HIGHLIGHT_RULES {
        app.logs.dialog = Some(app.logs.settings.clone());
        return;
    }
    if app.tabs.is_empty() {
        return;
    }
    let index = active_doc(app);
    let tab_id = app.tabs[index].id;
    if id == CMD_LOG_VIEWER {
        if app.logs.is_on(tab_id) {
            close(app, index);
        } else {
            open(app, ctx, index);
        }
        return;
    }
    if !app.logs.is_on(tab_id) {
        // the other commands begin with the view
        open(app, ctx, index);
    }
    if id == CMD_ADD_LOGS {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(files) = rfd::FileDialog::new()
            .set_title("Add Logs")
            .add_filter("Logs", &["log", "txt", "out", "err", "json", "jsonl"])
            .add_filter("All files", &["*"])
            .pick_files()
        {
            add_files(app, ctx, &files);
        }
        #[cfg(target_arch = "wasm32")]
        app.notify(ctx, "Open the other log first, then pick it under Add Log");
        return;
    }
    let Some(view) = app.logs.views.get_mut(&tab_id) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    view.wake();
    let mut note = None;
    match id {
        CMD_OLDER_FILES => {
            let with: Vec<usize> = (0..view.feeds.len())
                .filter(|&s| !view.feeds[s].older.is_empty() && !view.feeds[s].with_older)
                .collect();
            if with.is_empty() {
                note = Some("No older files of this log were found in its folder".to_string());
            }
            for s in with {
                load_older(view, ctx, s);
            }
        }
        CMD_GOTO => view.focus_goto = true,
        CMD_FIND => {
            if let Some((a, b)) = view.selection() {
                if a.0 == b.0 {
                    view.find = view.selected_text();
                }
            }
            view.focus_find = true;
        }
        CMD_FIND_NEXT | CMD_FIND_PREV if view.find.is_empty() => view.focus_find = true,
        CMD_FIND_NEXT | CMD_FIND_PREV => {
            if !view.find_again(id == CMD_FIND_NEXT) {
                note = Some(format!("Find: \"{}\" is not in the lines shown", view.find));
            }
        }
        CMD_NEXT_ERROR | CMD_PREV_ERROR => {
            if !view.next_error(id == CMD_NEXT_ERROR) {
                note = Some(if id == CMD_NEXT_ERROR {
                    "No error after this line".into()
                } else {
                    "No error before this line".into()
                });
            }
        }
        CMD_CLEAR_FILTERS => view.clear_filters(),
        CMD_COPY => {
            let text = view.selected_text();
            if !text.is_empty() {
                ctx.copy_text(text);
            }
        }
        CMD_SELECT_ALL => {
            let rows = view.merged.visible();
            if let (Some(&a), Some(&b)) = (rows.first(), rows.last()) {
                let end = view.merged.text(b).chars().count();
                view.anchor = Some(Pos { id: a, col: 0 });
                view.caret = Some(Pos { id: b, col: end });
            }
        }
        _ => {}
    }
    if let Some(n) = note {
        app.notify(ctx, n);
    }
}

/// Whether a file of this name is a log: `app.log`, `app.log.1`.
fn is_log_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".log")
        || n.split_once(".log.")
            .is_some_and(|(_, tag)| tag.starts_with(|c: char| c.is_ascii_digit()))
}

/// Every frame: takes in new lines, forgets closed tabs, and opens new
/// `.log` files as logs when that is chosen.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    load_settings(app);
    if app.logs.settings.open_logs {
        for i in 0..app.tabs.len() {
            let t = &app.tabs[i];
            let id = t.id;
            if t.split.shadow || !app.logs.seen.insert(id) {
                continue;
            }
            let name = app.tabs[i]
                .doc
                .path
                .as_deref()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned());
            if name.is_some_and(|n| is_log_name(&n)) && !app.logs.is_on(id) {
                open(app, ctx, i);
            }
        }
    }
    for id in std::mem::take(&mut app.logs.restore) {
        match app.tabs.iter().position(|t| t.id == id) {
            // the text is in its clone: a log once it is used
            Some(i) if app.tabs[i].split.shadow => {
                app.logs.restore.insert(id);
            }
            Some(i) if !app.logs.is_on(id) => {
                // (that is no reason for it to take the keyboard)
                let focus = app.tabs[i].view.focus;
                open(app, ctx, i);
                app.tabs[i].view.focus = focus;
            }
            _ => {}
        }
    }
    if app.logs.views.is_empty() {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.logs.views.retain(|id, _| ids.contains(id));
    app.logs.seen.retain(|id| ids.contains(id));
    let zone = zone();
    let mut notes = Vec::new();
    for tab in &mut app.tabs {
        let Some(view) = app.logs.views.get_mut(&tab.id) else {
            continue;
        };
        // the text is behind the log: it is not to be edited unseen
        tab.view.read_only = true;
        if view.follow != tab.view.monitoring {
            view.follow = tab.view.monitoring;
            // switched by the user: stays so when the view is closed
            view.auto_monitor = false;
            #[cfg(not(target_arch = "wasm32"))]
            for f in &view.feeds {
                if let Origin::File(follower) = &f.origin {
                    follower.set_follow(view.follow);
                }
            }
        }
    }
    // the documents shown as they are in the editor, when they changed
    let mut wanted: HashMap<u64, Option<u64>> = HashMap::new();
    for view in app.logs.views.values() {
        #[cfg(not(target_arch = "wasm32"))]
        if view.rests() {
            continue;
        }
        for f in &view.feeds {
            #[cfg_attr(target_arch = "wasm32", allow(irrefutable_let_patterns))]
            if let Origin::Text { tab, revision } = f.origin {
                wanted.insert(tab, revision);
            }
        }
    }
    let texts: Vec<DocText> = app
        .tabs
        .iter()
        .filter(|t| {
            wanted
                .get(&t.id)
                .is_some_and(|rev| *rev != Some(t.doc.revision()))
        })
        .map(|t| {
            let modified = t
                .doc
                .path
                .as_deref()
                .and_then(crate::drives::stamp)
                .map_or_else(now, |s| unix_seconds(s.0));
            let long = t.doc.len_bytes() > crate::workers::SMALL;
            let text = t.doc.frozen_text();
            (t.id, t.doc.revision(), text, long, modified)
        })
        .collect();
    // the logs on screen first; the others share a little time, so that
    // many of them do not hold up the typing
    let shown: HashSet<u64> = (app.views.layout.views().into_iter())
        .filter_map(|v| crate::views::shown_in(app, v))
        .map(|i| app.tabs[crate::views::document_index(app, i)].id)
        .collect();
    let mut more = false;
    for (on_screen, budget) in [(true, BUDGET), (false, HIDDEN_BUDGET)] {
        let started = now_precise(ctx);
        let over = || now_precise(ctx) - started > budget;
        for (id, view) in &mut app.logs.views {
            if shown.contains(id) != on_screen {
                continue;
            }
            view.on_screen.store(on_screen, Relaxed);
            #[cfg(not(target_arch = "wasm32"))]
            if !view.go_on_resting(ctx) {
                continue;
            }
            more |= view.pump(ctx, &texts, zone, &mut notes, &over);
            // (what is not taken in now is in the next frame)
            loop {
                if over() {
                    more |= view.merged.progress() < 1.0;
                    break;
                }
                if !view.merged.work(STEP) {
                    break;
                }
            }
        }
    }
    if more {
        ctx.request_repaint();
    }
    for n in notes {
        app.notify(ctx, n);
    }
}

/// Seconds since 1970.
fn now() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        unix_seconds(std::time::SystemTime::now())
    }
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() / 1000.0) as i64
    }
}

/// A clock that runs within a frame, in seconds.
fn now_precise(_ctx: &egui::Context) -> f64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() / 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(text: &str) -> View {
        let mut v = View::new();
        v.merged.add_source();
        v.merged.append(0, &tail::parse_text(text, 0, 0), false);
        while v.merged.work(100) {}
        v
    }

    fn work(v: &mut View) {
        v.apply_view();
        while v.merged.work(100) {}
    }

    const LOG: &str = "2026-12-21 23:00:00 INFO start\n\
                       2026-12-21 23:30:00 ERROR boom\n  at frame\n\
                       2026-12-22 08:00:00 INFO česky start\n\
                       2026-12-22 09:00:00 ERROR again\n";

    fn at(v: &View) -> usize {
        v.caret.unwrap().id.line as usize
    }

    #[test]
    fn settings_are_kept() {
        let s = Settings {
            rules: vec![Highlight {
                pattern: Pattern::new("a\"b", true, false),
                enabled: false,
                whole_line: true,
                colour: 0x00FF10,
            }],
            open_logs: true,
            timeline: false,
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json("nonsense"), Settings::default());
    }

    #[test]
    fn goes_to_times_and_lines() {
        let mut v = view(LOG);
        let mut go = |t: &str| {
            v.goto = t.into();
            (v.go_to(0).is_ok(), at(&v))
        };
        assert_eq!(go("23:15"), (true, 1));
        assert_eq!(go("08:30"), (true, 4), "the next day has that time");
        assert_eq!(go("-1h"), (true, 3));
        assert_eq!(go("2026-12-22"), (true, 3));
        assert_eq!(go("2"), (true, 1));
        assert_eq!(go("2027-01-01"), (false, 4));
        assert!(!go("soon").0);
        let mut v = view("no times here");
        v.goto = "10:00".into();
        assert!(v.go_to(0).is_err());
    }

    #[test]
    fn finds_text_and_errors() {
        let mut v = view(LOG);
        v.find = "START".into();
        assert!(v.find_again(true));
        assert_eq!((at(&v), v.selected_text()), (0, "start".into()));
        assert!(v.find_again(true));
        assert_eq!((at(&v), v.selected_text()), (3, "start".into()));
        assert!(v.find_again(true));
        assert_eq!(at(&v), 0, "around the end");
        assert!(v.find_again(false));
        assert_eq!(at(&v), 3);
        assert!(v.next_error(false));
        assert_eq!(at(&v), 1);
        assert!(!v.next_error(false));
        assert!(v.next_error(true));
        assert_eq!(at(&v), 4);
        v.find = "nowhere".into();
        assert!(!v.find_again(true));
    }

    #[test]
    fn filters_and_selection() {
        let mut v = view(LOG);
        v.keep_filter(Pattern::new("start", false, false), true);
        work(&mut v);
        assert_eq!(v.merged.visible().len(), 3);
        let rows = v.merged.visible();
        v.anchor = Some(Pos {
            id: rows[1],
            col: 5,
        });
        v.caret = Some(Pos {
            id: rows[0],
            col: 26,
        });
        assert_eq!(v.selected_text(), "boom\n  at ");
        v.typed = "again".into();
        work(&mut v);
        assert_eq!(v.merged.visible().len(), 1);
        assert!(v.filtered());
        v.clear_filters();
        work(&mut v);
        assert_eq!(v.merged.visible().len(), 5);
        assert!(!v.filtered());
    }

    #[test]
    fn words() {
        let t = "GET /a/b.html from 10.0.0.1.";
        assert_eq!(word_at(t, 6), (4, 13));
        assert_eq!(word_at(t, 13), (4, 13));
        assert_eq!(word_at(t, 20), (19, 27));
        assert_eq!(word_at("", 0), (0, 0));
        assert_eq!(word_at("a  b", 2), (2, 3));
    }

    #[test]
    fn log_names() {
        assert!(is_log_name("App.LOG") && is_log_name("app.log.1"));
        assert!(!is_log_name("app.txt") && !is_log_name("a.logger"));
    }
}
