//! Visual rows of a document: one per line, or several when View > Word
//! wrap breaks long lines at the edge of the window (Scintilla's
//! `SC_WRAP_WORD`: after a space when there is one, else anywhere).
//!
//! Positions are char offsets into the document; columns are visual
//! columns with tabs expanded.

use crate::editor::{col_of, offset_at_col};
use nex_core::Document;

#[derive(Debug, Default)]
pub struct Layout {
    lines: usize,
    /// `None` when nothing wraps: row `n` is line `n`.
    wrapped: Option<Wrapped>,
}

#[derive(Debug, Default)]
struct Wrapped {
    /// First row of each line, and the row count at the end.
    row_start: Vec<usize>,
    /// Per line: the char offsets (within the line) where its second,
    /// third, ... rows start.
    breaks: Vec<Vec<usize>>,
}

/// Where a line of `text` breaks for rows of `width` columns.
pub fn breaks(text: &str, width: usize, tab: usize) -> Vec<usize> {
    let width = width.max(1);
    let mut out = Vec::new();
    let (mut seg_start, mut seg_col) = (0usize, 0usize);
    // just after the last space of the current row: the preferred break
    let mut after_space: Option<(usize, usize)> = None;
    let mut col = 0;
    for (i, c) in text.chars().enumerate() {
        let next = if c == '\t' {
            (col / tab + 1) * tab
        } else {
            col + 1
        };
        if next - seg_col > width && i > seg_start {
            let (at, at_col) = match after_space {
                Some((o, oc)) if o > seg_start && o <= i => (o, oc),
                _ => (i, col),
            };
            out.push(at);
            (seg_start, seg_col) = (at, at_col);
            after_space = None;
            // the words after the space may not fit either
            if next - seg_col > width && i > seg_start {
                out.push(i);
                (seg_start, seg_col) = (i, col);
            }
        }
        if c == ' ' || c == '\t' {
            after_space = Some((i + 1, next));
        }
        col = next;
    }
    out
}

impl Layout {
    /// Lays out `doc` for rows of `wrap` columns (`None`: no wrapping).
    pub fn new(doc: &Document, wrap: Option<usize>, tab: usize) -> Layout {
        let lines = doc.len_lines();
        let Some(width) = wrap else {
            return Layout {
                lines,
                wrapped: None,
            };
        };
        let mut w = Wrapped {
            row_start: Vec::with_capacity(lines + 1),
            breaks: Vec::with_capacity(lines),
        };
        let mut row = 0;
        for line in 0..lines {
            let b = breaks(&doc.line_text(line), width, tab);
            w.row_start.push(row);
            row += 1 + b.len();
            w.breaks.push(b);
        }
        w.row_start.push(row);
        Layout {
            lines,
            wrapped: Some(w),
        }
    }

    pub fn is_wrapped(&self) -> bool {
        self.wrapped.is_some()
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

    /// How many rows `line` takes.
    pub fn row_count(&self, line: usize) -> usize {
        match &self.wrapped {
            Some(w) => 1 + w.breaks[line].len(),
            None => 1,
        }
    }

    /// The line shown on `row`, and which of its rows that is.
    pub fn line_of_row(&self, row: usize) -> (usize, usize) {
        match &self.wrapped {
            Some(w) => {
                let line = w.row_start.partition_point(|&r| r <= row).saturating_sub(1);
                let line = line.min(self.lines - 1);
                (line, (row - w.row_start[line]).min(w.breaks[line].len()))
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
        let text = doc.line_text(line);
        let off = pos - doc.line_start(line);
        let seg = match &self.wrapped {
            Some(w) => w.breaks[line].partition_point(|&b| b <= off),
            None => 0,
        };
        let (start, _) = self.segment(line, seg, text.chars().count());
        (
            self.row_of_line(line) + seg,
            col_of(&text, off, tab) - col_of(&text, start, tab),
        )
    }

    /// The position nearest to column `col` of `row`.
    pub fn pos_at(&self, doc: &Document, row: usize, col: usize, tab: usize) -> usize {
        let (line, seg) = self.line_of_row(row);
        let text = doc.line_text(line);
        let len = text.chars().count();
        let (start, end) = self.segment(line, seg, len);
        let off = offset_at_col(&text, col_of(&text, start, tab) + col, tab);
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

        let flat = Layout::new(&doc, None, 4);
        assert!(!flat.is_wrapped());
        assert_eq!(flat.rows(), 3);
        assert_eq!(flat.locate(&doc, w + 2, 4), (1, 8));
        assert_eq!(flat.pos_at(&doc, 1, 8, 4), w + 2);
    }
}
