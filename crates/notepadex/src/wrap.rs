//! Visual rows of a document: one per line, or several when View > Word
//! wrap breaks long lines at the edge of the window (Scintilla's
//! `SC_WRAP_WORD`: after a space when there is one, else anywhere).
//!
//! Positions are char offsets into the document; columns are visual
//! columns with tabs expanded.

use crate::editing_prefs::WrapIndent;
use crate::editor::{col_of, columns};
use nex_core::Document;

#[derive(Debug, Default)]
pub struct Layout {
    lines: usize,
    /// `None` when nothing wraps or hides: row `n` is line `n`.
    wrapped: Option<Wrapped>,
    /// Rows break at the window's edge (View > Word wrap).
    wraps: bool,
}

#[derive(Debug, Default)]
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
    fn breaks(&self, doc: &Document, width: usize, tab: usize) -> Vec<usize> {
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
        break_rows(
            text.take(len - at),
            (at, col),
            width,
            self.indent,
            tab,
            |b| {
                out.push(b);
                if b >= to && !tabs {
                    if let Ok(i) = self.breaks.binary_search(&(self.len.wrapping_sub(len - b))) {
                        rest = Some(i + 1);
                        return false;
                    }
                }
                true
            },
        );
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
        Layout::updated(None, doc, wrap, tab, hidden, indent, notes, None)
    }

    /// Lays out `doc` like [`Layout::with_notes`]. `old` is its layout, for
    /// the same width and tabs, from before a change: only the lines that
    /// changed are wrapped again (no change: the text is the same, and only
    /// what is around it is not).
    ///
    /// `live`: View > Live Markdown Editing says how many rows a line takes,
    /// and which lines (from, to) it made anew.
    #[allow(clippy::too_many_arguments)]
    pub fn updated(
        old: Option<(std::sync::Arc<Layout>, Option<nex_core::Change>)>,
        doc: &Document,
        wrap: Option<usize>,
        tab: usize,
        hidden: &[bool],
        indent: WrapIndent,
        notes: &std::collections::BTreeMap<usize, usize>,
        live: Option<(&crate::live_markdown::Rows, &[(usize, usize)])>,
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
                wrapped: None,
                wraps: false,
            };
        }
        // how the lines that did not change wrap; `None` for the others
        let mut kept: Vec<Option<(Vec<usize>, usize)>> = Vec::new();
        // of the very long ones: those that did not change, and the one that
        // all of the change is in
        let mut long: Vec<(usize, usize)> = Vec::new();
        let mut before: Option<Before> = None;
        if let Some((old, change)) = old.filter(|(o, _)| wrap.is_some() && o.wraps) {
            // the last one to hold it, unless something else draws it too
            let old = std::sync::Arc::try_unwrap(old).map_or_else(
                |shared| match &shared.wrapped {
                    Some(w) => (w.breaks.clone(), w.indent.clone(), w.long.clone()),
                    None => Default::default(),
                },
                |own| {
                    own.wrapped
                        .map(|w| (w.breaks, w.indent, w.long))
                        .unwrap_or_default()
                },
            );
            let (mut breaks, indent, was_long) = old;
            for (l, len) in was_long {
                match change.map_or(Some(l), |c| c.line_now(l)) {
                    Some(now) => long.push((now, len)),
                    None => {
                        let inside = change.filter(|c| {
                            let ends = (c.old_end_point.0, c.new_end_point.0);
                            c.start_point.0 == l && ends == (l, l)
                        });
                        if let (Some(change), true) = (inside, live.is_none()) {
                            before = Some(Before {
                                line: l,
                                len,
                                breaks: std::mem::take(&mut breaks[l]),
                                indent: indent.get(l).copied().unwrap_or(0),
                                change,
                            });
                        }
                    }
                }
            }
            kept = breaks
                .into_iter()
                .enumerate()
                .map(|(l, b)| {
                    let same = change.is_none_or(|c| c.line_now(l).is_some());
                    same.then(|| (b, indent.get(l).copied().unwrap_or(0)))
                })
                .collect();
            if let Some(change) = change {
                change.move_lines(&mut kept, |_| None);
            }
            for &(a, b) in live.iter().flat_map(|(_, anew)| anew.iter()) {
                let b = b.saturating_add(1).min(kept.len());
                if let Some(k) = kept.get_mut(a..b) {
                    k.fill(None);
                }
            }
        }
        let mut w = Wrapped {
            row_start: Vec::with_capacity(lines + 1),
            breaks: Vec::with_capacity(lines),
            hidden: if hides || live.is_some() {
                (0..lines)
                    .map(|l| {
                        hidden.get(l).copied().unwrap_or(false)
                            || live.is_some_and(|(rows, _)| rows.hides(l))
                    })
                    .collect()
            } else {
                Vec::new()
            },
            indent: Vec::new(),
            long,
            notes,
        };
        let indents = wrap.is_some() && indent != WrapIndent::Fixed;
        let mut row = 0;
        for line in 0..lines {
            let known = kept.get_mut(line).and_then(Option::take);
            let b = match wrap {
                Some(_) if live.is_some() && known.is_none() => {
                    let (rows, _) = live.expect("checked");
                    let (b, ind) = if w.is_hidden(line) {
                        Default::default()
                    } else {
                        rows.breaks(line, &doc.line_text(line), wrap, tab)
                    };
                    if ind > 0 && !b.is_empty() {
                        w.indent.resize(line + 1, 0);
                        w.indent[line] = ind;
                    }
                    b
                }
                Some(_) if known.is_some() => {
                    let (b, ind) = known.unwrap_or_default();
                    if ind > 0 {
                        w.indent.resize(line + 1, 0);
                        w.indent[line] = ind;
                    }
                    b
                }
                Some(width) => {
                    let is_long = crate::long_line::is_long(doc, line);
                    let ind = if indents {
                        let text = crate::long_line::head(doc, line);
                        continuation_indent(&text, width, tab, indent)
                    } else {
                        0
                    };
                    let b = match before.take_if(|b| b.line == line) {
                        Some(before) if is_long && before.indent == ind => {
                            before.breaks(doc, width, tab)
                        }
                        _ => breaks_indented(&doc.line_text(line), width, ind, tab),
                    };
                    if is_long {
                        w.long.push((line, crate::long_line::len(doc, line)));
                    }
                    if ind > 0 && !b.is_empty() {
                        w.indent.resize(line + 1, 0);
                        w.indent[line] = ind;
                    }
                    b
                }
                None => Vec::new(),
            };
            w.row_start.push(row);
            if !w.is_hidden(line) {
                row += 1 + b.len() + w.notes(line);
            }
            w.breaks.push(b);
        }
        w.row_start.push(row);
        Layout {
            lines,
            wrapped: Some(w),
            wraps: wrap.is_some(),
        }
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
                (start, b.get(seg).copied().unwrap_or(len))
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
            Layout::updated(old, doc, Some(12), 4, &[], WrapIndent::Same, &none, None)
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
                lay = std::sync::Arc::new(make(Some((lay, Some(change))), &doc));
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
