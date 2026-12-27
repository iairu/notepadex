//! Visual rows of a document: one per line, or several when View > Word
//! wrap breaks long lines at the edge of the window (Scintilla's
//! `SC_WRAP_WORD`: after a space when there is one, else anywhere).
//!
//! Positions are char offsets into the document; columns are visual
//! columns with tabs expanded.
//!
//! In a long document the window does not wait for all of it to be wrapped
//! ([`SOON`]): the lines around what is on screen are wrapped at once
//! ([`Layout::look`]), the others are guessed to take the rows they took
//! before, or one, until a [`Job`] in the background has wrapped them.

use crate::editing_prefs::WrapIndent;
use crate::editor::{col_of, columns};
use crate::proportional::Fit;
use nex_core::text::{Point, Rope};
use nex_core::Document;
use std::sync::{Arc, Mutex, Weak};

/// Bytes of text that are wrapped while the window waits. More are wrapped
/// in the background.
const SOON: usize = 1 << 20;
/// A longer line than this (characters) that is on screen before the
/// background is done breaks after so many characters until then, wherever
/// its words end.
const HUGE: usize = 256 << 10;
/// Rows above and below the caret and the first row on screen that are
/// wrapped at once: more than fit in the window, so that the text does not
/// move when the caret goes a page further.
const AROUND: usize = 200;

#[derive(Clone, Debug, Default)]
pub struct Layout {
    lines: usize,
    /// `None` when nothing wraps or hides: row `n` is line `n`.
    wrapped: Option<Wrapped>,
    /// Rows break at the window's edge (View > Word wrap).
    wraps: bool,
    /// View > Live Markdown Editing said how many rows the lines take.
    live: bool,
    /// Some lines are not wrapped yet: a [`Job`] has to do that.
    guessed: bool,
}

#[derive(Clone, Debug, Default)]
struct Wrapped {
    /// First row of each line, and the row count at the end.
    row_start: Vec<usize>,
    /// Per line: the char offsets (within the line) where its second,
    /// third, ... rows start.
    breaks: Vec<Vec<usize>>,
    /// Lines folded away or hidden (View > Hide Lines): no rows.
    hidden: Vec<bool>,
    /// Per line: how many columns in its second, third, ... rows start
    /// (Preferences > Editing 1 > Line Wrap). Empty when none do.
    indent: Vec<usize>,
    /// The very long lines ([`crate::long_line`]) and their characters.
    long: Vec<(usize, usize)>,
    /// Per line: the rows of a plugin's annotation under it
    /// (`SCI_ANNOTATIONSETTEXT`), after its text's rows. Empty when no
    /// line has one.
    notes: Vec<usize>,
    /// Per line: its breaks are a guess. Empty when none are.
    unknown: Vec<bool>,
}

/// What an earlier layout is good for.
#[derive(Clone, Copy, Debug)]
pub enum Kept {
    /// Its rows have the same width: only the lines of the change are
    /// wrapped again (none: the text is the same, and only what is around it
    /// is not).
    Rows(Option<nex_core::Change>),
    /// Its lines take about as many rows as they will now.
    Guess,
}

/// What the breaks of a line depend on, besides its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct How {
    pub width: usize,
    pub tab: usize,
    pub indent: WrapIndent,
    /// The room of a row, in a font that is not monospaced.
    pub fit: Option<Fit>,
}

/// How a line wraps.
#[derive(Debug, Default)]
struct Line {
    breaks: Vec<usize>,
    indent: usize,
    /// Its characters, when it is a very long one.
    long: Option<usize>,
}

impl How {
    /// Wraps the line `text`.
    fn wrap(&self, text: &str) -> Line {
        let How { width, tab, .. } = *self;
        // (it has at most as many characters as bytes)
        let chars = match text.len() > crate::syntax::LONG_LINE {
            true => text.chars().count(),
            false => 0,
        };
        let long = (chars > crate::syntax::LONG_LINE).then_some(chars);
        // most lines fit: that is told without a look at their columns
        let plain = text.bytes().all(|b| matches!(b, b' '..=b'~'));
        if plain && text.len() <= width && self.fit.is_none() {
            return Line {
                long,
                ..Default::default()
            };
        }
        let indent = self.indent_of(text);
        let breaks = match (self.fit, plain) {
            (Some(fit), _) => fit.breaks(text, indent, tab),
            (None, true) => plain_breaks(text.as_bytes(), width, indent),
            (None, false) => breaks_indented(text, width, indent, tab),
        };
        Line {
            indent: if breaks.is_empty() { 0 } else { indent },
            breaks,
            long,
        }
    }

    fn indent_of(&self, text: &str) -> usize {
        if self.indent == WrapIndent::Fixed {
            return 0;
        }
        // of a very long line only how it begins counts
        let end = text.char_indices().nth(crate::syntax::LONG_LINE);
        let head = &text[..end.map_or(text.len(), |(i, _)| i)];
        continuation_indent(head, self.width, self.tab, self.indent)
    }

    /// How a line of `chars` characters might wrap that is too long to be
    /// wrapped while the window waits.
    fn guess(&self, chars: usize) -> Line {
        let width = self.width.max(1);
        Line {
            breaks: (1..chars.div_ceil(width)).map(|n| n * width).collect(),
            indent: 0,
            long: Some(chars),
        }
    }
}

/// [`breaks_indented`] for a text of printable ASCII, whose characters all
/// take one column.
fn plain_breaks(text: &[u8], width: usize, indent: usize) -> Vec<usize> {
    let rest = width.saturating_sub(indent).max(1);
    let mut width = width.max(1);
    let mut out = Vec::new();
    let mut start = 0;
    // `i` is the first character that does not fit in the row
    while start + width < text.len() {
        let i = start + width;
        let space = text[start..i].iter().rposition(|b| *b == b' ');
        start = space.map_or(i, |s| start + s + 1);
        out.push(start);
        width = rest;
        // the word after the space may not fit either
        if i > start && i + 1 - start > width {
            start = i;
            out.push(start);
        }
    }
    out
}

/// Gives `each` the lines from `first` up to `end` of the text, without their
/// line endings, until it says false.
fn each_line(rope: &Rope, first: usize, end: usize, mut each: impl FnMut(usize, &str) -> bool) {
    let last = rope.max_point().row as usize;
    let end = end.min(last + 1);
    if first >= end {
        return;
    }
    let start_of = |line: usize| rope.point_to_offset(Point::new(line as u32, 0));
    let to = if end > last {
        rope.len()
    } else {
        start_of(end)
    };
    fn bare(text: &str) -> &str {
        text.strip_suffix('\r').unwrap_or(text)
    }
    let mut line = first;
    let mut text = String::new();
    for part in rope.chunks_in_range(start_of(first)..to) {
        let mut part = part;
        while let Some((a, b)) = part.split_once('\n') {
            text.push_str(a);
            if !each(line, bare(&text)) {
                return;
            }
            text.clear();
            line += 1;
            part = b;
        }
        text.push_str(part);
    }
    if line < end {
        each(line, bare(&text));
    }
}

/// A document being wrapped on another thread, which stops when the last
/// clone of this is gone.
#[derive(Debug, Clone)]
pub struct Job {
    /// The text it is of.
    pub at: nex_core::TextState,
    pub how: How,
    /// How the control characters show.
    pub repr: u8,
    made: Arc<Mutex<Option<Layout>>>,
}

impl Job {
    pub fn start(doc: &Document, how: How, repr: u8, wake: egui::Context) -> Job {
        let made: Arc<Mutex<Option<Layout>>> = Default::default();
        let (rope, to) = (doc.rope().clone(), Arc::downgrade(&made));
        crate::platform::on_thread(move || {
            let Some(layout) = Layout::of_all(&rope, how, &to) else {
                return;
            };
            if let Some(to) = to.upgrade() {
                *to.lock().unwrap_or_else(|e| e.into_inner()) = Some(layout);
                wake.request_repaint();
            }
        });
        Job {
            at: doc.text_state(),
            how,
            repr,
            made,
        }
    }

    /// The layout, once. It has no rows yet, only the breaks of the lines:
    /// [`Layout::updated`] makes them.
    pub fn done(&self) -> Option<Layout> {
        self.made.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Where a line of `text` breaks for rows of `width` columns.
#[cfg(test)]
pub fn breaks(text: &str, width: usize, tab: usize) -> Vec<usize> {
    breaks_indented(text, width, 0, tab)
}

/// Where a line of `text` breaks for rows of `width` columns when the
/// rows after the first start `indent` columns in.
pub fn breaks_indented(text: &str, width: usize, indent: usize, tab: usize) -> Vec<usize> {
    let mut out = Vec::new();
    break_rows(text.chars(), (0, 0), width, indent, tab, |at| {
        out.push(at);
        true
    });
    out
}

/// Gives `row` where each row starts of the text `chars`, which itself starts
/// a row, at char `from.0` and column `from.1` of its line, until it says
/// false.
fn break_rows(
    chars: impl Iterator<Item = char>,
    from: (usize, usize),
    width: usize,
    indent: usize,
    tab: usize,
    mut row: impl FnMut(usize) -> bool,
) {
    let first_width = width.max(1);
    let rest_width = width.saturating_sub(indent).max(1);
    let mut width = if from.0 == 0 { first_width } else { rest_width };
    let (mut seg_start, mut seg_col) = from;
    // just after the last space of the current row: the preferred break
    let mut after_space: Option<(usize, usize)> = None;
    for (i, (c, col, next)) in (from.0..).zip(columns(chars, from.1, tab)) {
        if next - seg_col > width && i > seg_start {
            let (at, at_col) = match after_space {
                Some((o, oc)) if o > seg_start && o <= i => (o, oc),
                _ => (i, col),
            };
            if !row(at) {
                return;
            }
            (seg_start, seg_col) = (at, at_col);
            width = rest_width;
            after_space = None;
            // the words after the space may not fit either
            if next - seg_col > width && i > seg_start {
                if !row(i) {
                    return;
                }
                (seg_start, seg_col) = (i, col);
            }
        }
        if c == ' ' || c == '\t' {
            after_space = Some((i + 1, next));
        }
    }
}

/// How a very long line wrapped before a change inside of it.
struct Before {
    line: usize,
    /// Its characters.
    len: usize,
    breaks: Vec<usize>,
    indent: usize,
    change: nex_core::Change,
}

impl Before {
    /// Where the line breaks now: only the rows from the change on, up to one
    /// that starts where a row did before, are made again.
    fn breaks(&self, doc: &Document, how: How) -> Vec<usize> {
        let How { width, tab, .. } = how;
        let line = self.line;
        let start = doc.line_start(line);
        let len = crate::long_line::len(doc, line);
        let char_at = |byte: usize| doc.offset_to_char(byte).saturating_sub(start);
        let (from, to) = (char_at(self.change.start), char_at(self.change.new_end));
        // a row before the change may end later now, when its last word got
        // shorter
        let same = self.breaks.partition_point(|&b| b <= from);
        let mut out = self.breaks[..same.saturating_sub(3)].to_vec();
        let at = out.last().copied().unwrap_or(0);
        let tabs = crate::long_line::has_tab(doc, line, tab);
        let mut rest = None;
        let text = doc.rope().chars_at(doc.char_to_offset(start + at));
        let col = crate::long_line::col(doc, line, at, tab);
        let row = |b| {
            out.push(b);
            if b >= to && !tabs {
                if let Ok(i) = self.breaks.binary_search(&(self.len.wrapping_sub(len - b))) {
                    rest = Some(i + 1);
                    return false;
                }
            }
            true
        };
        let text = text.take(len - at);
        match how.fit {
            Some(fit) => fit.break_rows(text, (at, col), self.indent, tab, row),
            None => break_rows(text, (at, col), width, self.indent, tab, row),
        }
        if let Some(rest) = rest {
            let moved = self.breaks[rest..].iter().map(|b| len - (self.len - b));
            out.extend(moved);
        }
        out
    }
}

/// Columns the rows after the first of a wrapped line start at: under
/// its first character ("Aligned"), or one indent level further
/// ("Indent"). Never more than half the row.
fn continuation_indent(text: &str, width: usize, tab: usize, how: WrapIndent) -> usize {
    let lead = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    let mut ind = if lead == text.chars().count() {
        0 // a line of blanks
    } else {
        col_of(text, lead, tab)
    };
    if how == WrapIndent::Indent {
        ind += tab;
    }
    ind.min(width / 2)
}

impl Wrapped {
    /// Notes how `line` wraps, which is not among the very long lines.
    fn set(&mut self, line: usize, new: Line) {
        self.breaks[line] = new.breaks;
        if new.indent > 0 && self.indent.len() <= line {
            self.indent.resize(line + 1, 0);
        }
        if let Some(i) = self.indent.get_mut(line) {
            *i = new.indent;
        }
        if let Some(u) = self.unknown.get_mut(line) {
            *u = false;
        }
        self.long.extend(new.long.map(|len| (line, len)));
    }

    /// Adds up the rows of the lines.
    fn count_rows(&mut self) {
        let mut starts = std::mem::take(&mut self.row_start);
        starts.clear();
        starts.reserve(self.breaks.len() + 1);
        let mut row = 0;
        for (line, b) in self.breaks.iter().enumerate() {
            starts.push(row);
            if !self.is_hidden(line) {
                row += 1 + b.len() + self.notes(line);
            }
        }
        starts.push(row);
        self.row_start = starts;
    }

    /// Brings the lines to where they are after `change`. How the very long
    /// line wrapped that all of it is in, if that helps to wrap it again.
    fn follow(
        &mut self,
        doc: &Document,
        tab: usize,
        change: &nex_core::Change,
        guessed: bool,
    ) -> Option<Before> {
        let first = change.start_point.0;
        let ends = (change.old_end_point.0, change.new_end_point.0);
        let mut before = None;
        let guess = |w: &Wrapped, l: usize| w.unknown.get(l).copied().unwrap_or(false);
        for (l, len) in std::mem::take(&mut self.long) {
            if let Some(now) = change.line_now(l) {
                self.long.push((now, len));
            } else if ends == (l, l) && !guess(self, l) {
                // (with a tab, or cut by its length, all rows after the
                // change are made again)
                if len <= HUGE || !guessed && !crate::long_line::has_tab(doc, l, tab) {
                    before = Some(Before {
                        line: l,
                        len,
                        breaks: std::mem::take(&mut self.breaks[l]),
                        indent: self.indent.get(l).copied().unwrap_or(0),
                        change: *change,
                    });
                }
            }
        }
        // (as many lines as before: each takes about the rows it took)
        if ends.0 != ends.1 {
            change.move_lines(&mut self.breaks, |_| Vec::new());
            // (the list ends with the last line that has an indent)
            if self.indent.len() > first {
                let len = self.indent.len().max(ends.0 + 1);
                self.indent.resize(len, 0);
                change.move_lines(&mut self.indent, |_| 0);
            }
            change.move_lines(&mut self.unknown, |_| false);
        }
        before
    }

    fn is_hidden(&self, line: usize) -> bool {
        self.hidden.get(line).copied().unwrap_or(false)
    }

    fn notes(&self, line: usize) -> usize {
        if self.is_hidden(line) {
            0
        } else {
            self.notes.get(line).copied().unwrap_or(0)
        }
    }
}

impl Layout {
    /// Lays out `doc` for rows of `wrap` columns (`None`: no wrapping).
    #[cfg(test)]
    pub fn new(doc: &Document, wrap: Option<usize>, tab: usize) -> Layout {
        Layout::with_hidden(doc, wrap, tab, &[])
    }

    /// Lays out `doc`, leaving out the lines `hidden` marks (folded or
    /// hidden lines take no rows).
    #[cfg(test)]
    pub fn with_hidden(doc: &Document, wrap: Option<usize>, tab: usize, hidden: &[bool]) -> Layout {
        Layout::with_indent(doc, wrap, tab, hidden, WrapIndent::Fixed)
    }

    /// Lays out `doc` like [`Layout::with_hidden`], with the rows after
    /// the first of a wrapped line indented as `indent` says.
    #[cfg(test)]
    pub fn with_indent(
        doc: &Document,
        wrap: Option<usize>,
        tab: usize,
        hidden: &[bool],
        indent: WrapIndent,
    ) -> Layout {
        Layout::with_notes(doc, wrap, tab, hidden, indent, &Default::default())
    }

    /// Lays out `doc` like [`Layout::with_indent`], with `notes[line]`
    /// rows under each line that has a plugin's annotation.
    pub fn with_notes(
        doc: &Document,
        wrap: Option<usize>,
        tab: usize,
        hidden: &[bool],
        indent: WrapIndent,
        notes: &std::collections::BTreeMap<usize, usize>,
    ) -> Layout {
        Layout::updated(None, doc, wrap, tab, hidden, indent, notes, None, true)
    }

    /// Lays out `doc` like [`Layout::with_notes`]. `old` is a layout of it
    /// from before, and what that is good for.
    ///
    /// `live`: View > Live Markdown Editing says how many rows a line takes,
    /// and which lines (from, to) it made anew.
    ///
    /// Unless `at_once`, more than [`SOON`] is not wrapped here but guessed
    /// ([`Layout::is_guessed`]).
    #[allow(clippy::too_many_arguments)]
    pub fn updated(
        old: Option<(Arc<Layout>, Kept)>,
        doc: &Document,
        wrap: Option<usize>,
        tab: usize,
        hidden: &[bool],
        indent: WrapIndent,
        notes: &std::collections::BTreeMap<usize, usize>,
        live: Option<(&crate::live_markdown::Rows, &[(usize, usize)])>,
        at_once: bool,
    ) -> Layout {
        Layout::fitted(
            old, doc, wrap, None, tab, hidden, indent, notes, live, at_once,
        )
    }

    /// [`Layout::updated`] for text in a font that is not monospaced, when
    /// `fit` has the room of its rows.
    #[allow(clippy::too_many_arguments)]
    pub fn fitted(
        old: Option<(Arc<Layout>, Kept)>,
        doc: &Document,
        wrap: Option<usize>,
        fit: Option<Fit>,
        tab: usize,
        hidden: &[bool],
        indent: WrapIndent,
        notes: &std::collections::BTreeMap<usize, usize>,
        live: Option<(&crate::live_markdown::Rows, &[(usize, usize)])>,
        at_once: bool,
    ) -> Layout {
        let lines = doc.len_lines();
        let hides = hidden.iter().take(lines).any(|h| *h);
        let notes: Vec<usize> = match notes.range(..lines).next_back() {
            Some((&last, _)) => {
                let mut v = vec![0; last + 1];
                for (&l, &n) in notes.range(..lines) {
                    v[l] = n;
                }
                v
            }
            None => Vec::new(),
        };
        if wrap.is_none() && !hides && notes.is_empty() && live.is_none() {
            return Layout {
                lines,
                ..Default::default()
            };
        }
        let at_once = at_once || live.is_some();
        let mut w = Wrapped::default();
        // the lines to wrap (from, up to)
        let mut todo: Vec<(usize, usize)> = Vec::new();
        // the very long line that all of the change is in
        let mut before: Option<Before> = None;
        let mut guessed = false;
        if wrap.is_some() {
            let old = old.filter(|(o, _)| o.wraps && o.live == live.is_some());
            let kept = old.as_ref().map(|(_, kept)| *kept);
            if let Some((old, _)) = old {
                // the last one to hold it, unless something else draws it too
                let old = Arc::try_unwrap(old).unwrap_or_else(|shared| (*shared).clone());
                guessed = old.guessed;
                w = old.wrapped.unwrap_or_default();
            }
            match kept {
                Some(Kept::Rows(change)) => {
                    if let Some(change) = change {
                        before = w.follow(doc, tab, &change, guessed);
                        before = before.filter(|_| live.is_none());
                        todo.push((change.start_point.0, change.new_end_point.0 + 1));
                    }
                    for &(a, b) in live.iter().flat_map(|(_, anew)| anew.iter()) {
                        todo.push((a, b.saturating_add(1)));
                    }
                    if at_once && guessed {
                        todo.push((0, lines));
                    }
                }
                Some(Kept::Guess) if !at_once => {
                    w.long.clear();
                    todo.push((0, lines));
                }
                _ => {
                    w = Wrapped::default();
                    todo.push((0, lines));
                }
            }
            if matches!(kept, Some(Kept::Rows(_))) && w.breaks.len() != lines {
                w = Wrapped::default();
                before = None;
                todo = vec![(0, lines)];
            }
            w.breaks.resize_with(lines, Vec::new);
            w.indent.truncate(lines);
        } else {
            w.breaks.resize_with(lines, Vec::new);
        }
        w.notes = notes;
        w.hidden = if hides || live.is_some() {
            (0..lines)
                .map(|l| {
                    hidden.get(l).copied().unwrap_or(false)
                        || live.is_some_and(|(rows, _)| rows.hides(l))
                })
                .collect()
        } else {
            Vec::new()
        };
        for t in &mut todo {
            t.1 = t.1.min(lines);
        }
        todo.retain(|(a, b)| a < b);
        todo.sort_unstable();
        // (each line once)
        let mut from = 0;
        for t in &mut todo {
            t.0 = t.0.max(from);
            from = from.max(t.1);
        }
        todo.retain(|(a, b)| a < b);
        for &(a, b) in &todo {
            w.long.retain(|(l, _)| !(a..b).contains(l));
        }
        if let Some((rows, _)) = live.filter(|_| wrap.is_some()) {
            for line in todo.iter().flat_map(|&(a, b)| a..b) {
                let (breaks, indent) = match w.is_hidden(line) {
                    true => Default::default(),
                    false => rows.breaks(line, &doc.line_text(line), wrap, tab),
                };
                w.set(
                    line,
                    Line {
                        breaks,
                        indent,
                        long: None,
                    },
                );
            }
        } else if let Some(width) = wrap {
            let how = How {
                width,
                tab,
                indent,
                fit,
            };
            let rope = doc.rope();
            // (a change inside of a very long line is known to be quick)
            if let Some(b) = before.filter(|b| todo == [(b.line, b.line + 1)]) {
                let line = b.line;
                let ind = how.indent_of(&crate::long_line::head(doc, line));
                if crate::long_line::is_long(doc, line) && b.indent == ind {
                    let breaks = b.breaks(doc, how);
                    let long = Some(crate::long_line::len(doc, line));
                    w.set(
                        line,
                        Line {
                            indent: if breaks.is_empty() { 0 } else { ind },
                            breaks,
                            long,
                        },
                    );
                    todo.clear();
                }
            }
            let start = |line: usize| match line < lines {
                true => rope.point_to_offset(Point::new(line as u32, 0)),
                false => rope.len(),
            };
            let much = || {
                todo.iter()
                    .map(|&(a, b)| start(b) - start(a))
                    .sum::<usize>()
                    > SOON
            };
            if !at_once && much() {
                w.unknown.resize(lines, false);
                for &(a, b) in &todo {
                    w.unknown[a..b].fill(true);
                    // (their breaks stay, as a guess)
                }
                guessed = true;
            } else {
                for (a, b) in todo {
                    each_line(rope, a, b, |line, text| {
                        w.set(line, how.wrap(text));
                        true
                    });
                }
                guessed &= !at_once;
            }
        }
        if !guessed {
            w.unknown = Vec::new();
        }
        w.count_rows();
        Layout {
            lines,
            wrapped: Some(w),
            wraps: wrap.is_some(),
            live: live.is_some(),
            guessed,
        }
    }

    /// The breaks of all lines of a text; `None` once nobody waits for them.
    fn of_all(rope: &Rope, how: How, wanted: &Weak<Mutex<Option<Layout>>>) -> Option<Layout> {
        let lines = rope.max_point().row as usize + 1;
        let mut w = Wrapped::default();
        w.breaks.resize_with(lines, Vec::new);
        w.indent.reserve(match how.indent {
            WrapIndent::Fixed => 0,
            _ => lines,
        });
        let mut stopped = false;
        each_line(rope, 0, lines, |line, text| {
            w.set(line, how.wrap(text));
            stopped = line % 1024 == 0 && wanted.strong_count() == 0;
            !stopped
        });
        (!stopped).then_some(Layout {
            lines,
            wrapped: Some(w),
            wraps: true,
            ..Default::default()
        })
    }

    /// Some lines are not wrapped yet, and what is known of their rows is a
    /// guess.
    pub fn is_guessed(&self) -> bool {
        self.guessed
    }

    /// Whether one of the lines `a..b` is not wrapped yet.
    pub fn guesses(&self, a: usize, b: usize) -> bool {
        let unknown = self.wrapped.as_ref().map(|w| &w.unknown);
        unknown.is_some_and(|u| u.iter().take(b).skip(a).any(|u| *u))
    }

    /// Wraps the lines that are not wrapped yet around the lines `at`: those
    /// of [`AROUND`] rows above and below. The layout with them, when there
    /// were any.
    pub fn look(self: &Arc<Layout>, doc: &Document, how: How, at: &[usize]) -> Option<Arc<Layout>> {
        let w = self.wrapped.as_ref().filter(|w| !w.unknown.is_empty())?;
        let mut found: std::collections::BTreeMap<usize, Line> = Default::default();
        // the rows of `line`, which is wrapped if need be
        let mut rows = |line: usize| {
            if w.is_hidden(line) {
                return 0;
            }
            let breaks = match w.unknown.get(line) {
                Some(true) => {
                    let wrapped = || match crate::long_line::len(doc, line) {
                        n if n > HUGE => how.guess(n),
                        _ => how.wrap(&doc.line_text(line)),
                    };
                    found.entry(line).or_insert_with(wrapped).breaks.len()
                }
                _ => w.breaks[line].len(),
            };
            1 + breaks + w.notes(line)
        };
        for &line in at {
            let line = line.min(self.lines - 1);
            let mut seen = 0;
            for l in (0..line).rev() {
                seen += rows(l);
                if seen >= AROUND {
                    break;
                }
            }
            seen = 0;
            for l in line..self.lines {
                // (the line itself may be all that is on screen)
                seen += rows(l);
                if seen >= AROUND {
                    break;
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        let mut lay = (**self).clone();
        let w = lay.wrapped.as_mut()?;
        for (line, wrapped) in found {
            w.set(line, wrapped);
        }
        w.count_rows();
        Some(Arc::new(lay))
    }

    /// How many rows further down `row` of this layout is in `new`, another
    /// layout of the same text.
    pub fn moved(&self, new: &Layout, row: usize) -> isize {
        let (line, seg) = self.line_of_row(row);
        let now = new.row_of_line(line) + seg.min(new.row_count(line).saturating_sub(1));
        now as isize - (self.row_of_line(line) + seg) as isize
    }

    /// How many columns in row `seg` of `line` starts (rows after the
    /// first of a wrapped line may be indented).
    pub fn indent(&self, line: usize, seg: usize) -> usize {
        match &self.wrapped {
            Some(w) if seg > 0 => w.indent.get(line).copied().unwrap_or(0),
            _ => 0,
        }
    }

    /// Rows break at the window's edge.
    pub fn is_wrapped(&self) -> bool {
        self.wraps
    }

    pub fn rows(&self) -> usize {
        match &self.wrapped {
            Some(w) => w.row_start[self.lines],
            None => self.lines,
        }
    }

    /// The first row of `line`.
    pub fn row_of_line(&self, line: usize) -> usize {
        match &self.wrapped {
            Some(w) => w.row_start[line.min(self.lines)],
            None => line,
        }
    }

    /// How many rows of a plugin's annotation are under `line`, after the
    /// rows of its text.
    pub fn note_rows(&self, line: usize) -> usize {
        match &self.wrapped {
            Some(w) => w.notes(line),
            None => 0,
        }
    }

    /// Row `row` is a row of the annotation under a line: no text, no
    /// caret.
    pub fn is_note_row(&self, row: usize) -> bool {
        let (line, _) = self.line_of_row(row);
        row >= self.row_of_line(line) + self.row_count(line) && row < self.rows()
    }

    /// The nearest row with text to `row` going `down` (or up): an
    /// annotation's rows are passed over.
    pub fn text_row(&self, row: usize, down: bool) -> usize {
        if !self.is_note_row(row) {
            return row;
        }
        let (line, _) = self.line_of_row(row);
        let end = self.row_of_line(line) + self.row_count(line) + self.note_rows(line);
        if down && end < self.rows() {
            end
        } else {
            self.row_of_line(line) + self.row_count(line).saturating_sub(1)
        }
    }

    /// How many rows of text `line` takes (an annotation's rows not
    /// counted). None after the last line: what is known of the blocks may be
    /// of the text before the last key.
    pub fn row_count(&self, line: usize) -> usize {
        match &self.wrapped {
            Some(w) if w.is_hidden(line) => 0,
            Some(w) => w.breaks.get(line).map_or(0, |b| 1 + b.len()),
            None => 1,
        }
    }

    /// The line shown on `row`, and which of its rows that is.
    pub fn line_of_row(&self, row: usize) -> (usize, usize) {
        match &self.wrapped {
            Some(w) => {
                let mut line = w.row_start.partition_point(|&r| r <= row).saturating_sub(1);
                line = line.min(self.lines - 1);
                // past the last row: the last line that is shown
                while line > 0 && w.is_hidden(line) {
                    line -= 1;
                }
                (
                    line,
                    row.saturating_sub(w.row_start[line])
                        .min(w.breaks[line].len()),
                )
            }
            None => (row.min(self.lines - 1), 0),
        }
    }

    /// Char offsets (within the line) of row `seg` of `line`; `len` is
    /// the line's length.
    pub fn segment(&self, line: usize, seg: usize, len: usize) -> (usize, usize) {
        match &self.wrapped {
            Some(w) => {
                let b = &w.breaks[line];
                let start = if seg == 0 { 0 } else { b[seg - 1] };
                // (what is guessed may be further than the line goes)
                (start.min(len), b.get(seg).map_or(len, |b| *b.min(&len)))
            }
            None => (0, len),
        }
    }

    /// Row and column (within the row) of position `pos`.
    pub fn locate(&self, doc: &Document, pos: usize, tab: usize) -> (usize, usize) {
        let line = doc.line_of(pos);
        let col_at = |off| crate::long_line::col(doc, line, off, tab);
        let off = pos - doc.line_start(line);
        let seg = match &self.wrapped {
            Some(w) => w.breaks[line].partition_point(|&b| b <= off),
            None => 0,
        };
        let (start, _) = self.segment(line, seg, crate::long_line::len(doc, line));
        (
            self.row_of_line(line) + seg,
            col_at(off) - col_at(start) + self.indent(line, seg),
        )
    }

    /// The position nearest to column `col` of `row`.
    pub fn pos_at(&self, doc: &Document, row: usize, col: usize, tab: usize) -> usize {
        let (line, seg) = self.line_of_row(row);
        let len = crate::long_line::len(doc, line);
        let (start, end) = self.segment(line, seg, len);
        let col = col.saturating_sub(self.indent(line, seg));
        let col = crate::long_line::col(doc, line, start, tab) + col;
        let off = crate::long_line::offset_at(doc, line, col, tab);
        // A row that continues on the next one ends before its break: the
        // break position itself is shown at the start of the next row.
        let last = if seg + 1 < self.row_count(line) {
            end.saturating_sub(1).max(start)
        } else {
            end
        };
        doc.line_start(line) + off.clamp(start, last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_updated_layout_is_the_one_made_anew() {
        let line = "    some words that wrap, and \t a tab\n";
        let mut doc = Document::from_bytes(line.repeat(30).as_bytes());
        let none = Default::default();
        let make = |old, doc: &Document| {
            let ind = WrapIndent::Same;
            Layout::updated(old, doc, Some(12), 4, &[], ind, &none, None, true)
        };
        let mut lay = std::sync::Arc::new(make(None, &doc));
        let mut seed = 7usize;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % n
        };
        for step in 0..500 {
            let then = doc.text_state();
            // one or two edits between two layouts, or an undo
            for _ in 0..1 + random(2) {
                if random(6) == 0 {
                    doc.undo();
                    continue;
                }
                let a = random(doc.len_chars() + 1);
                let b = (a + random(60)).min(doc.len_chars());
                let b = if random(2) == 0 { a } else { b };
                let text = ["x", "\n", "", "  long enough to wrap\nand more\n", "é "][random(5)];
                doc.replace_range(a, b, text);
            }
            if let Some(change) = doc.change_since(&then) {
                lay = std::sync::Arc::new(make(Some((lay, Kept::Rows(Some(change)))), &doc));
            }
            let fresh = make(None, &doc);
            assert_eq!(lay.lines, fresh.lines, "step {step}");
            let (a, b) = (
                lay.wrapped.as_ref().unwrap(),
                fresh.wrapped.as_ref().unwrap(),
            );
            assert_eq!(a.row_start, b.row_start, "step {step}");
            assert_eq!(a.breaks, b.breaks, "step {step}");
            for l in 0..lay.lines {
                assert_eq!(lay.indent(l, 1), fresh.indent(l, 1), "step {step}");
            }
        }
    }

    /// Numbers that look random, the same in every run.
    fn dice(mut seed: usize) -> impl FnMut(usize) -> usize {
        move |n| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % n
        }
    }

    #[test]
    fn plain_text_breaks_as_any_other() {
        let mut random = dice(3);
        for step in 0..20_000 {
            let len = random(60);
            let spaces = 2 + random(12);
            let text: String = (0..len)
                .map(|_| if random(spaces) == 0 { ' ' } else { 'x' })
                .collect();
            let (width, indent) = (random(14), random(9));
            assert_eq!(
                plain_breaks(text.as_bytes(), width, indent),
                breaks_indented(&text, width, indent, 4),
                "step {step}: {text:?} in {width} columns, {indent} further in"
            );
        }
    }

    #[test]
    fn a_line_is_read_from_the_rope_as_from_the_document() {
        for text in [
            "",
            "\n",
            "one",
            "one\r\ntwo\r\n",
            "a\n\n\r\nb\r",
            &"a line of some length\r\n".repeat(200),
        ] {
            let doc = Document::from_bytes(text.as_bytes());
            let n = doc.len_lines();
            for (a, b) in [(0, n), (0, 1), (n - 1, n), (n / 2, n), (n / 3, n / 2)] {
                let mut seen = Vec::new();
                each_line(doc.rope(), a, b, |l, t| {
                    seen.push((l, t.to_owned()));
                    true
                });
                let want: Vec<_> = (a..b).map(|l| (l, doc.line_text(l))).collect();
                assert_eq!(seen, want);
            }
        }
    }

    const HOW: How = How {
        width: 30,
        tab: 4,
        indent: WrapIndent::Same,
        fit: None,
    };

    fn make(old: Option<(Arc<Layout>, Kept)>, doc: &Document, at_once: bool) -> Arc<Layout> {
        let (none, how) = (Default::default(), HOW);
        let (wrap, ind) = (Some(how.width), how.indent);
        let lay = Layout::updated(old, doc, wrap, how.tab, &[], ind, &none, None, at_once);
        Arc::new(lay)
    }

    fn job(doc: &Document) -> Arc<Layout> {
        let wanted = Default::default();
        let lay = Layout::of_all(doc.rope(), HOW, &Arc::downgrade(&wanted));
        Arc::new(lay.expect("it is waited for"))
    }

    fn same(a: &Layout, b: &Layout) {
        assert_eq!((a.lines, a.guessed), (b.lines, b.guessed));
        let (v, w) = (a.wrapped.as_ref().unwrap(), b.wrapped.as_ref().unwrap());
        assert!(v.row_start == w.row_start && v.breaks == w.breaks);
        for l in 0..a.lines {
            assert_eq!(a.indent(l, 1), b.indent(l, 1), "line {l}");
        }
        let sorted = |w: &Wrapped| {
            let mut long = w.long.clone();
            long.sort();
            long
        };
        assert_eq!(sorted(v), sorted(w));
    }

    /// A text that is too long to be wrapped while the window waits.
    fn much() -> String {
        let mut random = dice(5);
        let mut text = String::new();
        while text.len() < 2 * SOON {
            text.push_str(["", "  ", "\t", "    "][random(4)]);
            for _ in 0..random(20) {
                text.push_str(["word ", "longer ", "日本", "é ", "\t"][random(5)]);
            }
            text.push('\n');
        }
        text
    }

    #[test]
    fn a_long_text_is_guessed_then_wrapped() {
        let mut doc = Document::from_bytes(much().as_bytes());
        let whole = make(None, &doc, true);
        let first = make(None, &doc, false);
        assert!(first.is_guessed() && !whole.is_guessed());
        assert_eq!(first.rows(), doc.len_lines());
        // around a line it is as it will be
        let mid = doc.len_lines() / 2;
        assert!(first.guesses(mid, mid + 1));
        let looked = first.look(&doc, HOW, &[mid]).unwrap();
        assert!(!looked.guesses(mid - 20, mid + 20) && looked.is_guessed());
        assert!(looked.look(&doc, HOW, &[mid]).is_none());
        for l in mid - 20..mid + 20 {
            assert_eq!(looked.row_count(l), whole.row_count(l));
            let n = doc.line_start(l + 1) - doc.line_start(l);
            let segs = |lay: &Layout| -> Vec<_> {
                (0..lay.row_count(l))
                    .map(|s| lay.segment(l, s, n))
                    .collect()
            };
            assert_eq!(segs(&looked), segs(&whole));
        }
        // the row on top of the screen stays there
        let row = looked.row_of_line(mid);
        let moved = looked.moved(&whole, row);
        assert_eq!(row as isize + moved, whole.row_of_line(mid) as isize);
        // what the background made
        same(
            &make(Some((job(&doc), Kept::Rows(None))), &doc, false),
            &whole,
        );
        // and with edits made in the meantime, near and far apart
        let (made, then) = (job(&doc), doc.text_state());
        doc.replace_range(9, 12, "some words\nand a line\n");
        let change = Kept::Rows(doc.change_since(&then));
        let lay = make(Some((made, change)), &doc, false);
        same(&lay, &make(None, &doc, true));
        let then = doc.text_state();
        doc.replace_range(5, 5, "x");
        doc.replace_range(doc.len_chars() - 5, doc.len_chars(), "\ny");
        let change = Kept::Rows(doc.change_since(&then));
        let far = make(Some((lay, change)), &doc, false);
        assert!(far.is_guessed());
        assert!(far.look(&doc, HOW, &[0]).is_some());
        // an edit of what is guessed
        let then = doc.text_state();
        doc.replace_range(50, 60, "\n\n");
        let change = Kept::Rows(doc.change_since(&then));
        let edited = make(Some((far, change)), &doc, false);
        assert!(edited.is_guessed());
        same(
            &make(Some((edited, Kept::Rows(None))), &doc, true),
            &make(None, &doc, true),
        );
    }

    #[test]
    fn a_guess_is_never_outside_of_the_text() {
        let doc = Document::from_bytes(much().as_bytes());
        let old = make(None, &doc, true);
        // another text on the same lines
        let new = "x\n".repeat(SOON);
        let new = Document::from_bytes(new.as_bytes());
        let lay = make(Some((old, Kept::Guess)), &new, false);
        assert!(lay.is_guessed());
        for line in 0..200 {
            for seg in 0..lay.row_count(line) {
                let (a, b) = lay.segment(line, seg, 1);
                assert!(a <= b && b <= 1);
            }
            let row = lay.row_of_line(line);
            assert!(lay.pos_at(&new, row, 9, 4) <= new.line_end(line));
            lay.locate(&new, new.line_end(line), 4);
        }
    }

    #[test]
    fn a_huge_line_is_cut_until_it_is_wrapped() {
        let text = "some words of a line ".repeat(3 * SOON / 21);
        let mut doc = Document::from_bytes(text.as_bytes());
        let lay = make(None, &doc, false);
        let looked = lay.look(&doc, HOW, &[0]).unwrap();
        assert!(looked.is_guessed());
        assert_eq!(looked.rows(), doc.len_chars().div_ceil(HOW.width));
        let whole = make(Some((job(&doc), Kept::Rows(None))), &doc, false);
        same(&whole, &make(None, &doc, true));
        // a key in it wraps the rows after it, not the line
        let then = doc.text_state();
        doc.replace_range(SOON, SOON, "x");
        let change = Kept::Rows(doc.change_since(&then));
        let typed = make(Some((whole, change)), &doc, false);
        assert!(!typed.is_guessed());
        same(&typed, &make(None, &doc, true));
    }

    #[test]
    fn breaks_after_spaces() {
        assert_eq!(breaks("", 10, 4), Vec::<usize>::new());
        assert_eq!(breaks("short", 10, 4), Vec::<usize>::new());
        // "hello world again" at 8 columns: "hello " "world " "again"
        assert_eq!(breaks("hello world again", 8, 4), vec![6, 12]);
        // no space: break anywhere
        assert_eq!(breaks("abcdefghij", 4, 4), vec![4, 8]);
        // a word longer than a row after a space
        assert_eq!(breaks("ab cdefghijk", 4, 4), vec![3, 7, 11]);
        // tabs count their full width
        assert_eq!(breaks("\t\tx", 6, 4), vec![1]);
    }

    #[test]
    fn aligned_rows_start_under_the_text() {
        let doc = Document::from_bytes(b"    aaaa bbbb cccc dddd");
        let lay = Layout::with_indent(&doc, Some(12), 4, &[], WrapIndent::Same);
        assert!(lay.rows() > 1);
        assert_eq!(lay.indent(0, 0), 0);
        assert_eq!(lay.indent(0, 1), 4);
        // a position on the second row is found at its indented column
        let (row, col) = lay.locate(&doc, 13, 4);
        assert_eq!(row, 1);
        assert_eq!(lay.pos_at(&doc, row, col, 4), 13);
        let lay = Layout::with_indent(&doc, Some(12), 4, &[], WrapIndent::Indent);
        assert_eq!(lay.indent(0, 1), 6); // 4 + 4, at most half the row
    }

    #[test]
    fn rows_and_positions() {
        let doc = Document::from_bytes(b"one\nhello world again\nx");
        let lay = Layout::new(&doc, Some(8), 4);
        assert!(lay.is_wrapped());
        assert_eq!(lay.rows(), 5);
        assert_eq!(lay.row_of_line(1), 1);
        assert_eq!(lay.row_count(1), 3);
        assert_eq!(lay.line_of_row(0), (0, 0));
        assert_eq!(lay.line_of_row(3), (1, 2));
        assert_eq!(lay.line_of_row(4), (2, 0));
        assert_eq!(lay.line_of_row(99), (2, 0));
        // "world" starts row 2 at column 0
        let w = doc.line_start(1) + 6;
        assert_eq!(lay.locate(&doc, w, 4), (2, 0));
        assert_eq!(lay.locate(&doc, w + 2, 4), (2, 2));
        assert_eq!(lay.pos_at(&doc, 2, 2, 4), w + 2);
        // past the end of a continued row: before its break
        assert_eq!(lay.pos_at(&doc, 1, 40, 4), w - 1);
        // past the end of the last row: the end of the line
        assert_eq!(lay.pos_at(&doc, 3, 40, 4), doc.line_end(1));

        // line 1 hidden: lines 0 and 2 on rows 0 and 1
        let hid = Layout::with_hidden(&doc, None, 4, &[false, true, false]);
        assert!(!hid.is_wrapped());
        assert_eq!(hid.rows(), 2);
        assert_eq!(hid.line_of_row(1), (2, 0));
        assert_eq!(hid.row_count(1), 0);
        assert_eq!(hid.row_of_line(2), 1);
        // the last line hidden
        let end = Layout::with_hidden(&doc, None, 4, &[false, false, true]);
        assert_eq!(end.rows(), 2);
        assert_eq!(end.line_of_row(1), (1, 0));
        assert_eq!(end.line_of_row(5), (1, 0));

        let flat = Layout::new(&doc, None, 4);
        assert!(!flat.is_wrapped());
        assert_eq!(flat.rows(), 3);
        assert_eq!(flat.locate(&doc, w + 2, 4), (1, 8));
        assert_eq!(flat.pos_at(&doc, 1, 8, 4), w + 2);
    }

    #[test]
    fn annotation_rows_take_no_caret() {
        let doc = Document::from_bytes(b"one\ntwo\nthree");
        let notes: std::collections::BTreeMap<usize, usize> = [(0, 2)].into_iter().collect();
        let lay = Layout::with_notes(&doc, None, 4, &[], WrapIndent::Fixed, &notes);
        // line 0, its two annotation rows, then lines 1 and 2
        assert_eq!(lay.rows(), 5);
        assert_eq!(lay.row_count(0), 1);
        assert_eq!(lay.note_rows(0), 2);
        assert_eq!(lay.row_of_line(1), 3);
        assert!(!lay.is_note_row(0));
        assert!(lay.is_note_row(1) && lay.is_note_row(2));
        assert!(!lay.is_note_row(3));
        // a click on the annotation is on its line
        assert_eq!(lay.line_of_row(2), (0, 0));
        assert_eq!(lay.pos_at(&doc, 2, 1, 4), 1);
        // up and down pass over it
        assert_eq!(lay.text_row(1, true), 3);
        assert_eq!(lay.text_row(2, false), 0);
        assert_eq!(lay.locate(&doc, doc.line_start(1), 4), (3, 0));
        // a hidden line hides its annotation too
        let hid = Layout::with_notes(
            &doc,
            None,
            4,
            &[true, false, false],
            WrapIndent::Fixed,
            &notes,
        );
        assert_eq!(hid.rows(), 2);
        assert_eq!(hid.note_rows(0), 0);
        // an annotation under the last line
        let last: std::collections::BTreeMap<usize, usize> = [(2, 1)].into_iter().collect();
        let end = Layout::with_notes(&doc, None, 4, &[], WrapIndent::Fixed, &last);
        assert_eq!(end.rows(), 4);
        assert!(end.is_note_row(3));
        assert_eq!(end.text_row(3, true), 2);
    }
}
