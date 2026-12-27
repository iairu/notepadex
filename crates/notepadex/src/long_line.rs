//! The columns of very long lines (a minified file, JSON on one line).
//!
//! What the editor draws and where the caret stands goes by visual columns
//! ([`crate::editor::col_of`]), which are counted from the start of the line.
//! For a line of a megabyte that takes milliseconds, many times a frame. So
//! such a line is measured once, in blocks of [`BLOCK`] bytes, and a key press
//! measures only the block it is in again. What is asked for is then found
//! from the start of a block, and the text of the line is never copied whole.
//!
//! Lines of up to [`LONG_LINE`] characters are read as they are.

use crate::editor::{char_col_of, col_of, columns, offset_at_col, Representations};
use crate::proportional::{Advances, Piece};
use crate::syntax::LONG_LINE;
use nex_core::{Change, Document, TextState};
use std::cell::RefCell;
use std::sync::Arc;

/// Bytes of a block, about: it is made longer to not cut an emoji, and grows
/// to twice this before it is split.
const BLOCK: usize = 1024;
/// Lines remembered: those on screen of a few documents.
const KEPT: usize = 256;

/// The measures of a piece of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Block {
    bytes: usize,
    chars: usize,
    /// Its columns ([`col_of`]).
    cols: Width,
    /// The same as the status bar counts them ([`char_col_of`]).
    char_cols: Width,
    /// How wide it is in a font that is not monospaced, when asked for.
    wide: Option<Piece>,
}

/// How wide a piece of a line is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Width {
    /// Columns up to its first tab, or all of them.
    before: usize,
    /// Columns after its first tab, when it has one: they do not depend on
    /// where the piece begins.
    after: Option<usize>,
}

impl Width {
    fn of(text: &str, width: impl Fn(&str) -> usize) -> Width {
        match text.split_once('\t') {
            Some((a, b)) => Width {
                before: width(a),
                after: Some(width(b)),
            },
            None => Width {
                before: width(text),
                after: None,
            },
        }
    }

    /// The column after the piece when it begins at `col`.
    fn end(&self, col: usize, tab: usize) -> usize {
        match self.after {
            Some(after) => ((col + self.before) / tab + 1) * tab + after,
            None => col + self.before,
        }
    }
}

impl Block {
    fn new(text: &str, tab: usize, advances: Option<&Advances>) -> Block {
        Block {
            bytes: text.len(),
            chars: text.chars().count(),
            cols: Width::of(text, |s| col_of(s, usize::MAX, tab)),
            char_cols: Width::of(text, |s| char_col_of(s, usize::MAX, tab)),
            wide: advances.map(|a| Piece::new(a, text, tab)),
        }
    }
}

/// Where a block starts in its line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct At {
    byte: usize,
    char: usize,
    col: usize,
    char_col: usize,
    x: f64,
}

/// A measured line.
#[derive(Clone, Debug, PartialEq)]
struct Measured {
    /// The font its blocks are measured in, if in any.
    advances: Option<&'static Advances>,
    blocks: Vec<Block>,
    /// Where each block starts, and the end of the line.
    starts: Vec<At>,
}

impl Measured {
    fn new(
        doc: &Document,
        line: usize,
        tab: usize,
        advances: Option<&'static Advances>,
    ) -> Measured {
        let (a, b) = bytes_of(doc, line);
        let mut m = Measured {
            advances,
            blocks: blocks(doc, a, b, tab, advances),
            starts: Vec::new(),
        };
        m.add_up(tab);
        m
    }

    fn add_up(&mut self, tab: usize) {
        let mut at = At::default();
        self.starts.clear();
        self.starts.push(at);
        for b in &self.blocks {
            at = At {
                byte: at.byte + b.bytes,
                char: at.char + b.chars,
                col: b.cols.end(at.col, tab),
                char_col: b.char_cols.end(at.char_col, tab),
                x: (self.advances.zip(b.wide)).map_or(0.0, |(a, w)| w.end(a, at.x, tab)),
            };
            self.starts.push(at);
        }
    }

    /// Where block `i` starts, and its text: none after the last.
    fn block(&self, doc: &Document, line: usize, i: usize) -> (At, String) {
        let (at, next) = (self.starts[i], self.starts[(i + 1).min(self.blocks.len())]);
        let start = doc.line_start(line);
        (at, doc.slice(start + at.char, start + next.char))
    }

    fn end(&self) -> At {
        self.starts.last().copied().unwrap_or_default()
    }

    /// The line after `change`, which was all inside of it. False when it
    /// does not add up.
    fn edit(&mut self, doc: &Document, line: usize, change: &Change, tab: usize) -> bool {
        let (a, b) = bytes_of(doc, line);
        let len = self.end().byte;
        let Some(from) = change.start.checked_sub(a) else {
            return false;
        };
        let Some(to) = change.old_end.checked_sub(a).filter(|to| *to <= len) else {
            return false;
        };
        if change.new_end + (len - to) != b {
            return false;
        }
        // the block before the change also when it is at the start of one:
        // its first character may be part of an emoji now
        let first = self.starts.partition_point(|s| s.byte < from).max(1) - 1;
        let last = self.starts.partition_point(|s| s.byte < to).max(first + 1);
        let (start, end) = (self.starts[first].byte, self.starts[last].byte);
        let end = end - to + (change.new_end - a);
        let new = blocks(doc, a + start, a + end, tab, self.advances);
        self.blocks.splice(first..last, new);
        self.add_up(tab);
        self.end().byte == b - a
    }
}

/// The bytes of a line, without its line ending.
fn bytes_of(doc: &Document, line: usize) -> (usize, usize) {
    (
        doc.char_to_offset(doc.line_start(line)),
        doc.char_to_offset(doc.line_end(line)),
    )
}

/// The blocks of bytes `a..b` of the document.
fn blocks(
    doc: &Document,
    a: usize,
    b: usize,
    tab: usize,
    advances: Option<&Advances>,
) -> Vec<Block> {
    let rope = doc.rope();
    let mut out = Vec::with_capacity((b - a) / BLOCK + 1);
    let mut at = a;
    let mut text = String::with_capacity(2 * BLOCK);
    while at < b {
        let mut end = b;
        if b - at >= 2 * BLOCK {
            end = rope.ceil_char_boundary(at + BLOCK);
            // not within an emoji
            for c in rope.chars_at(end) {
                if end >= b || nex_core::emoji::starts_anew(c) {
                    break;
                }
                end += c.len_utf8();
            }
            end = end.min(b);
        }
        text.clear();
        text.extend(rope.chunks_in_range(at..end));
        out.push(Block::new(&text, tab, advances));
        at = end;
    }
    out
}

struct Entry {
    state: TextState,
    line: usize,
    tab: usize,
    repr: u8,
    measured: Arc<Measured>,
}

thread_local! {
    /// The lines measured last, the latest at the end.
    static LINES: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

/// The measures of `line`, when it is a very long one.
fn measured(doc: &Document, line: usize, tab: usize) -> Option<Arc<Measured>> {
    measured_in(doc, line, tab, None)
}

/// The same, with how wide it is in a font that is not monospaced.
fn measured_in(
    doc: &Document,
    line: usize,
    tab: usize,
    advances: Option<&'static Advances>,
) -> Option<Arc<Measured>> {
    if !is_long(doc, line) {
        return None;
    }
    let tab = tab.max(1);
    let repr = Representations::current().bits();
    LINES.with_borrow_mut(|lines| {
        let state = doc.text_state();
        if lines
            .iter()
            .any(|e| doc.lineage() == e.lineage() && !doc.is_state(&e.state))
        {
            lines.retain_mut(|e| e.lineage() != doc.lineage() || e.bring_up_to_date(doc, &state));
        }
        let known = lines.iter().position(|e| {
            (e.line, e.tab, e.repr) == (line, tab, repr)
                && (advances.is_none() || e.measured.advances == advances)
                && doc.is_state(&e.state)
        });
        let entry = match known {
            Some(i) => lines.remove(i),
            None => Entry {
                state,
                line,
                tab,
                repr,
                measured: Arc::new(Measured::new(doc, line, tab, advances)),
            },
        };
        if lines.len() >= KEPT {
            lines.remove(0);
        }
        let m = entry.measured.clone();
        lines.push(entry);
        Some(m)
    })
}

impl Entry {
    fn lineage(&self) -> u64 {
        self.state.lineage()
    }

    /// Follows the line to the text as it is now (`state`); false when it
    /// has to be measured anew.
    fn bring_up_to_date(&mut self, doc: &Document, state: &TextState) -> bool {
        if doc.is_state(&self.state) {
            return true;
        }
        let Some(change) = doc.change_since(&self.state) else {
            return false;
        };
        let rows = (
            change.start_point.0,
            change.old_end_point.0,
            change.new_end_point.0,
        );
        let there = match change.line_now(self.line) {
            Some(now) => {
                self.line = now;
                true
            }
            None => {
                rows == (self.line, self.line, self.line)
                    // (other widths of control characters: measured anew)
                    && self.repr == Representations::current().bits()
                    && Arc::make_mut(&mut self.measured).edit(doc, self.line, &change, self.tab)
            }
        };
        self.state = state.clone();
        there
    }
}

/// Is `line` a very long one, of more than [`LONG_LINE`] characters?
pub fn is_long(doc: &Document, line: usize) -> bool {
    // (asked for every line on screen in each frame)
    doc.is_line_longer(line, LONG_LINE)
}

/// How many characters `line` has.
pub fn len(doc: &Document, line: usize) -> usize {
    doc.line_end(line) - doc.line_start(line)
}

/// [`col_of`] for char offset `offset` of `line` of the document.
pub fn col(doc: &Document, line: usize, offset: usize, tab: usize) -> usize {
    let Some(m) = measured(doc, line, tab) else {
        return col_of(&doc.line_text(line), offset, tab);
    };
    let end = m.end();
    if offset >= end.char {
        return end.col;
    }
    let at = m.starts[m.starts.partition_point(|s| s.char <= offset).max(1) - 1];
    if offset == at.char {
        return at.col;
    }
    // (one more: it may widen the last)
    let from = doc.line_start(line) + at.char;
    let text = doc.slice(from, from + offset - at.char + 1);
    columns(text.chars(), at.col, tab)
        .take(offset - at.char)
        .last()
        .map_or(at.col, |(_, _, next)| next)
}

/// How many columns `line` takes.
pub fn cols(doc: &Document, line: usize, tab: usize) -> usize {
    col(doc, line, usize::MAX, tab)
}

/// Whether the very long `line` has a tab.
pub fn has_tab(doc: &Document, line: usize, tab: usize) -> bool {
    measured(doc, line, tab).is_none_or(|m| m.blocks.iter().any(|b| b.cols.after.is_some()))
}

/// The text of `line`, or how it begins when it is a very long one.
pub fn head(doc: &Document, line: usize) -> String {
    doc.line_head(line, LONG_LINE)
}

/// [`char_col_of`] for char offset `offset` of `line` of the document.
pub fn char_col(doc: &Document, line: usize, offset: usize, tab: usize) -> usize {
    let Some(m) = measured(doc, line, tab) else {
        return char_col_of(&doc.line_text(line), offset, tab);
    };
    let at = m.starts[m.starts.partition_point(|s| s.char <= offset).max(1) - 1];
    let from = doc.line_start(line) + at.char;
    let to = (from + offset - at.char).min(doc.line_end(line));
    let mut col = at.char_col;
    for c in doc.slice(from, to).chars() {
        col = if c == '\t' {
            (col / tab + 1) * tab
        } else {
            col + 1
        };
    }
    col
}

/// [`offset_at_col`] for `line` of the document.
pub fn offset_at(doc: &Document, line: usize, col: usize, tab: usize) -> usize {
    let Some(m) = measured(doc, line, tab) else {
        return offset_at_col(&doc.line_text(line), col, tab);
    };
    let end = m.end();
    if col >= end.col {
        return end.char;
    }
    let i = m.starts.partition_point(|s| s.col <= col).max(1) - 1;
    let (at, next) = (m.starts[i], m.starts[(i + 1).min(m.starts.len() - 1)]);
    let start = doc.line_start(line);
    let text = doc.slice(start + at.char, start + next.char);
    let mut cells = columns(text.chars(), at.col, tab).enumerate();
    while let Some((n, (_, cur, next))) = cells.next() {
        if col < next {
            return at.char
                + if col - cur > (next - cur) / 2 {
                    n + 1 + cells.take_while(|(_, (_, a, b))| a == b).count()
                } else {
                    n
                };
        }
    }
    next.char
}

/// Where column `col` of `line` is in a font that is not monospaced, in
/// points from its start.
pub fn x_at(doc: &Document, line: usize, col: usize, tab: usize, a: &'static Advances) -> f64 {
    let Some(m) = measured_in(doc, line, tab, Some(a)) else {
        let text = doc.line_text(line);
        return crate::proportional::x_in(a, text.chars(), (0, 0.0), col, tab);
    };
    let i = m.starts.partition_point(|s| s.col <= col).max(1) - 1;
    let (at, text) = m.block(doc, line, i);
    crate::proportional::x_in(a, text.chars(), (at.col, at.x), col, tab)
}

/// The column at `x` of `line` in such a font, with how far into it that is.
pub fn col_at(doc: &Document, line: usize, x: f64, tab: usize, a: &'static Advances) -> f64 {
    let Some(m) = measured_in(doc, line, tab, Some(a)) else {
        let text = doc.line_text(line);
        return crate::proportional::col_in(a, text.chars(), (0, 0.0), x, tab);
    };
    let i = m.starts.partition_point(|s| s.x <= x).max(1) - 1;
    let (at, text) = m.block(doc, line, i);
    crate::proportional::col_in(a, text.chars(), (at.col, at.x), x, tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random, the same in every run.
    struct Dice(u64);
    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    const PIECES: [&str; 12] = [
        "{\"id\": 1, \"name\": \"item\"}, ",
        "a",
        " ",
        "\t",
        "日本語",
        "é",
        "e\u{301}",
        "👩\u{200D}💻",
        "🇸🇰",
        "1\u{FE0F}\u{20E3}",
        "❤\u{FE0F}",
        "\u{1}",
    ];

    fn text(dice: &mut Dice, chars: usize, kinds: usize) -> String {
        let mut s = String::new();
        while s.chars().count() < chars {
            for _ in 0..50 {
                s.push_str(PIECES[dice.below(kinds)]);
            }
        }
        s
    }

    /// All that is asked of a line is as when it is read whole.
    fn check(doc: &Document, line: usize, dice: &mut Dice, advances: &'static Advances) {
        let text = doc.line_text(line);
        let n = text.chars().count();
        assert!(is_long(doc, line));
        assert_eq!(cols(doc, line, 4), col_of(&text, n, 4));
        for _ in 0..12 {
            let off = dice.below(n + 2);
            assert_eq!(col(doc, line, off, 4), col_of(&text, off, 4), "at {off}");
            let status = char_col_of(&text, off, 4);
            assert_eq!(char_col(doc, line, off, 4), status, "at {off}");
            let c = dice.below(cols(doc, line, 4) + 3);
            let at = offset_at_col(&text, c, 4);
            assert_eq!(offset_at(doc, line, c, 4), at, "column {c}");
        }
        // in a font that is not monospaced
        for _ in 0..3 {
            use crate::proportional::{col_in, x_in};
            let c = dice.below(cols(doc, line, 4) + 3);
            let x = x_at(doc, line, c, 4, advances);
            let want = x_in(advances, text.chars(), (0, 0.0), c, 4);
            assert!((x - want).abs() < 0.01, "column {c} at {x}, not {want}");
            let back = col_at(doc, line, x + 0.02, 4, advances);
            let want = col_in(advances, text.chars(), (0, 0.0), x + 0.02, 4);
            assert!((back - want).abs() < 0.1, "at {x}: {back}, not {want}");
        }
        let state = doc.text_state();
        LINES.with_borrow(|lines| {
            let e = lines.iter().find(|e| e.state == state && e.line == line);
            let blocks = &e.expect("it was asked for").measured.blocks;
            assert!(blocks.len() <= 2 + text.len() / 100, "{}", blocks.len());
        });
    }

    #[test]
    fn a_long_line_measures_as_a_short_one() {
        let mut dice = Dice(7);
        let advances = crate::proportional::some_font();
        for kinds in [1, 3, 4, 7, PIECES.len()] {
            let long = text(&mut dice, 30_000, kinds);
            let mut doc = Document::from_bytes(format!("one\r\n{long}\r\nthree").as_bytes());
            check(&doc, 1, &mut dice, advances);
            for round in 0..60 {
                let (a, b) = (doc.line_start(1), doc.line_end(1));
                let at = a + dice.below(b - a + 1);
                let to = (at + dice.below(5) * dice.below(30)).min(b);
                let piece = PIECES[dice.below(kinds)].repeat(dice.below(3));
                match round % 5 {
                    0 => drop(doc.undo()),
                    // the ends of the line
                    1 => doc.replace_range(a, a, &piece),
                    2 => doc.replace_range(b, b, &piece),
                    _ => doc.replace_range(at, to, &piece),
                }
                check(&doc, 1, &mut dice, advances);
            }
            // another line above it
            doc.replace_range(0, 0, "zero\r\n");
            check(&doc, 2, &mut dice, advances);
            // it is cut in two, and put together again
            let middle = doc.line_start(2) + 4_000;
            doc.replace_range(middle, middle, "\r\n");
            check(&doc, 3, &mut dice, advances);
            doc.undo();
            check(&doc, 2, &mut dice, advances);
        }
    }

    #[test]
    fn typing_in_a_long_line_makes_no_small_blocks() {
        let mut doc = Document::from_bytes("x".repeat(30_000).as_bytes());
        cols(&doc, 0, 4);
        for i in 0..5_000 {
            doc.replace_range(9_000 + i, 9_000 + i, "y");
            assert_eq!(cols(&doc, 0, 4), 30_001 + i);
        }
        let blocks = measured(&doc, 0, 4).expect("it is long").blocks.len();
        assert!(blocks <= 36, "{blocks}");
    }

    #[test]
    fn a_long_line_wraps_again_as_from_the_start() {
        use crate::editing_prefs::WrapIndent;
        use crate::wrap::Layout;
        let mut dice = Dice(11);
        let fit = crate::proportional::Fit::new(crate::proportional::some_font(), 400.0);
        for (kinds, fit) in [
            (1, None),
            (3, None),
            (4, None),
            (PIECES.len(), None),
            (3, Some(fit)),
            (PIECES.len(), Some(fit)),
        ] {
            for indent in [WrapIndent::Fixed, WrapIndent::Same] {
                let long = text(&mut dice, 30_000, kinds);
                let mut doc = Document::from_bytes(format!("  one\n  {long}\nthree").as_bytes());
                let none = Default::default();
                let lay = |old, doc: &Document| {
                    let wrap = Some(60);
                    Layout::fitted(old, doc, wrap, fit, 4, &[], indent, &none, None, true)
                };
                let mut last = lay(None, &doc);
                for _ in 0..80 {
                    let state = doc.text_state();
                    let (a, b) = (doc.line_start(1), doc.line_end(1));
                    let at = a + dice.below(b - a + 1);
                    let to = (at + dice.below(4) * dice.below(100)).min(b);
                    let piece = PIECES[dice.below(kinds)].repeat(dice.below(3));
                    doc.replace_range(at, to, &piece);
                    let Some(change) = doc.change_since(&state) else {
                        continue;
                    };
                    last = lay(
                        Some((Arc::new(last), crate::wrap::Kept::Rows(Some(change)))),
                        &doc,
                    );
                    let fresh = lay(None, &doc);
                    assert_eq!(last.rows(), fresh.rows());
                    let n = len(&doc, 1);
                    for seg in 0..fresh.row_count(1) {
                        assert_eq!(last.segment(1, seg, n), fresh.segment(1, seg, n), "{seg}");
                    }
                }
            }
        }
    }
}
