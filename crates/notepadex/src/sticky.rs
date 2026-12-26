//! Beyond Notepad++: sticky scroll, as in Visual Studio Code. The headers
//! of the blocks around the first line on screen (the `impl`, the function,
//! the loop, a Markdown heading) stay pinned at the top of the editor while
//! the text scrolls under them. A click on one goes to it. View > Sticky
//! Scroll shows or hides them.
//!
//! The blocks are the document's folds ([`crate::fold::Levels`]), so every
//! language Notepad++ folds has them.

use crate::brackets::LangPairs;
use crate::fold::Levels;
use crate::wrap::Layout;
use nex_core::Document;

pub const CMD_STICKY_SCROLL: i32 = 917_400;
pub const TITLE: &str = "Sticky Scroll";

/// At most this many lines are pinned: the outermost ones.
pub const MAX_PINS: usize = 5;

/// How far above a `{` the start of its statement is looked for.
const REACH: usize = 60;

/// A block around a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// The line that is pinned for it.
    pub line: usize,
    /// The line that heads the fold: `line`, or below it when the `{`
    /// stands on a line of its own.
    pub header: usize,
}

/// A pinned line, `y` points below the top of the editor (less than its
/// slot, even negative, while the end of its block pushes it out).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pin {
    pub line: usize,
    pub y: f32,
}

fn indent_of(text: &str, tab: usize) -> usize {
    text.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .fold(0, |col, c| {
            if c == '\t' {
                (col / tab + 1) * tab
            } else {
                col + 1
            }
        })
}

/// The line goes on a statement begun above it.
fn continues(text: &str) -> bool {
    text.starts_with(['{', ')', ']', ':'])
        || text.starts_with("->")
        || text == "where"
        || text.starts_with("where ")
}

/// Does `line` end with `;` or `}`?
fn ends_statement(doc: &Document, line: usize) -> bool {
    let end = doc.line_end(line);
    let tail = doc.slice(doc.line_start(line).max(end.saturating_sub(200)), end);
    tail.trim_end().ends_with([';', '}'])
}

/// The line that names the block `header` heads: itself, or where its
/// statement starts (`fn f(` above `) -> T {`, the line above a lone `{`).
/// `None` for a block without a name, such as a comment.
fn named_line(doc: &Document, header: usize, lang: &LangPairs, tab: usize) -> Option<usize> {
    let full = crate::long_line::head(doc, header);
    let text = full.trim();
    let comment = |t: &str| {
        let starts = |c: &str| !c.is_empty() && t.starts_with(c);
        starts(lang.line_comment) || starts(lang.block_comment.0)
    };
    if comment(text) {
        // `//#region Name` is worth pinning, other comments are not
        return text.contains("region").then_some(header);
    }
    if !continues(text) {
        return text.chars().any(char::is_alphanumeric).then_some(header);
    }
    let indent = indent_of(&full, tab);
    for line in (header.saturating_sub(REACH)..header).rev() {
        let full = crate::long_line::head(doc, line);
        let text = full.trim();
        if text.is_empty() || comment(text) || indent_of(&full, tab) > indent {
            continue;
        }
        if continues(text) {
            continue;
        }
        // the statement before ended here: the block has no head of its own
        if ends_statement(doc, line) || !text.chars().any(char::is_alphanumeric) {
            return None;
        }
        return Some(line);
    }
    None
}

/// The blocks around `line` (the one it heads too), outermost first.
pub fn blocks_around(
    doc: &Document,
    levels: &Levels,
    line: usize,
    lang: &LangPairs,
    tab: usize,
) -> Vec<Block> {
    let Some(&at) = levels.level.get(line) else {
        return Vec::new();
    };
    let mut headers = Vec::new();
    if levels.is_header(line) {
        headers.push(line);
    }
    // each line less deep than all those after it holds them
    let mut depth = at;
    for h in (0..line).rev() {
        if depth == 0 {
            break;
        }
        if levels.level[h] < depth {
            depth = levels.level[h];
            if levels.is_header(h) {
                headers.push(h);
            }
        }
    }
    let mut out: Vec<Block> = Vec::new();
    for &header in headers.iter().rev() {
        let Some(line) = named_line(doc, header, lang, tab) else {
            continue;
        };
        // `items: [` and the `{` under it are one line
        if out.last().is_none_or(|b| b.line < line) {
            out.push(Block { line, header });
        }
    }
    out
}

/// How many lines may be pinned over `rows` rows of text.
pub fn limit(rows: usize) -> usize {
    MAX_PINS.min(rows / 4)
}

/// The lines to pin when the text is scrolled by `scroll` points.
#[allow(clippy::too_many_arguments)]
pub fn pins(
    doc: &Document,
    levels: &Levels,
    lay: &Layout,
    scroll: f32,
    row_h: f32,
    max: usize,
    lang: &LangPairs,
    tab: usize,
) -> Vec<Pin> {
    let mut out: Vec<Pin> = Vec::new();
    let end = lay.rows() as f32 * row_h;
    for slot in 0..max {
        // the line that would be hidden by this slot, and its block at
        // this depth
        let top = scroll + slot as f32 * row_h;
        if top >= end {
            break;
        }
        let under = lay.line_of_row((top / row_h + 0.001) as usize).0;
        let blocks = blocks_around(doc, levels, under, lang, tab);
        let Some(b) = blocks.get(slot) else {
            break;
        };
        if out.iter().zip(&blocks).any(|(p, b)| p.line != b.line) {
            break;
        }
        let last = levels.last_child(b.header);
        let bottom = (lay.row_of_line(last) + lay.row_count(last)) as f32 * row_h;
        let head = lay.row_of_line(b.line) as f32 * row_h;
        if head >= top - 0.01 || bottom <= top {
            break;
        }
        // the end of the block pushes its header out
        let push = (bottom - top - row_h).min(0.0);
        out.push(Pin {
            line: b.line,
            y: slot as f32 * row_h + push,
        });
        if push < 0.0 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_core::LangType;

    const RUST: &str = "\
impl Point {
    fn long(
        a: u8,
    ) -> u8 {
        if a > 1 {
            one();
            two();
        }
        a
    }

    fn next()
    {
        three();
    }
}
/* note
   more */
fn end() {
}
";

    fn doc(text: &str) -> (Document, Levels) {
        let mut d = Document::new();
        d.insert(text);
        (d, crate::fold::levels_of(LangType::RUST, text))
    }

    fn lang() -> LangPairs {
        LangPairs {
            line_comment: "//",
            block_comment: ("/*", "*/"),
            ..Default::default()
        }
    }

    /// Many selected lines were typed over: the levels are still those of
    /// the text before.
    #[test]
    fn levels_of_a_longer_text() {
        let (_, levels) = doc(RUST);
        let mut short = Document::new();
        short.insert("impl Point {\n    fn long(\n");
        for wrap in [None, Some(80)] {
            let lay = Layout::new(&short, wrap, 4);
            pins(&short, &levels, &lay, 10.0, 10.0, 3, &lang(), 4);
        }
    }

    #[test]
    fn blocks_are_named_by_their_statement() {
        let (d, l) = doc(RUST);
        let around = |line| {
            blocks_around(&d, &l, line, &lang(), 4)
                .iter()
                .map(|b| b.line)
                .collect::<Vec<_>>()
        };
        // `) -> u8 {` heads the fold, `fn long(` names it
        assert_eq!(around(5), [0, 1, 4]);
        // a `{` on its own line
        assert_eq!(around(13), [0, 11]);
        // comments are not pinned
        assert!(around(17).is_empty());
        // out of every block
        assert_eq!(around(18), [18]);
        assert!(around(99).is_empty());
    }

    #[test]
    fn headers_pin_once_scrolled_past_and_are_pushed_out() {
        let (d, l) = doc(RUST);
        let lay = Layout::new(&d, None, 4);
        let at = |rows: f32| {
            pins(&d, &l, &lay, rows * 10.0, 10.0, 5, &lang(), 4)
                .iter()
                .map(|p| (p.line, p.y))
                .collect::<Vec<_>>()
        };
        // at the top everything is in its own place
        assert!(at(0.0).is_empty());
        assert_eq!(at(0.5), [(0, 0.0)]);
        // the `if` of row 4 is where its slot would be: only its parents
        assert_eq!(at(2.0), [(0, 0.0), (1, 10.0)]);
        assert_eq!(at(3.0), [(0, 0.0), (1, 10.0), (4, 20.0)]);
        // `long` ends on row 9: half of its slot is past it
        assert_eq!(at(8.5), [(0, 0.0), (1, 5.0)]);
        assert_eq!(at(9.0), [(0, 0.0)]);
        // the last row of `impl`
        assert_eq!(at(15.5), [(0, -5.0)]);
        assert!(at(16.0).is_empty());
        assert!(at(500.0).is_empty());
    }

    #[test]
    fn few_rows_pin_fewer_lines() {
        assert_eq!(limit(3), 0);
        assert_eq!(limit(9), 2);
        assert_eq!(limit(60), MAX_PINS);
    }
}
