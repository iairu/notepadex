//! Highlighting a part of a large document. Parsing all of it would take
//! seconds and many times its size in memory, so a [`Window`] around the
//! lines on screen is parsed alone, as if it were a small document.
//!
//! What a part means depends on what comes before it, so the window starts
//! at a line that is likely to stand on its own: the least indented one,
//! outside of block comments. For languages whose text only makes sense
//! inside something ("a": 1 in JSON, the code of a PHP file), a few
//! characters are put before it ([`lead`]). Where it is known what a part is
//! in ([`nex_syntax::sections`]), that is put around it.

use crate::fold_lang::{self, Method};
use crate::fold_scan;
use nex_core::LangType;
#[cfg(not(target_arch = "wasm32"))]
use nex_syntax::sections::Start;
use std::borrow::Cow;
use std::ops::Range;

/// Bytes parsed before the lines on screen, for the context.
pub const BEHIND: usize = 64 << 10;
/// Bytes parsed after them, so that scrolling does not parse at once again.
pub const AHEAD: usize = 64 << 10;
/// The same while all of a smaller document is being parsed in the
/// background: this part is waited for, and only shows until that is done.
pub const NEAR: usize = 8 << 10;
/// The same on each side where it is known where things begin.
#[cfg(not(target_arch = "wasm32"))]
const BESIDE: usize = 12 << 10;
/// Bytes that are coloured at most. More than that on screen is lines so
/// long that only a small part of them shows.
pub const LONGEST: usize = 1 << 20;

/// A part of a document that is parsed: bytes of the document's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub start: usize,
    pub end: usize,
    /// What is parsed before the part.
    pub lead: Cow<'static, str>,
    /// What is parsed after it.
    pub tail: String,
}

impl Window {
    /// Whether it can colour `range` of a document of `len` bytes.
    pub fn covers(&self, range: &Range<usize>) -> bool {
        self.start <= range.start && range.end <= self.end
    }

    /// Where byte `at` of the document is in the parsed text.
    pub fn inside(&self, at: usize) -> usize {
        at - self.start + self.lead.len()
    }

    /// Where byte `at` of the parsed text is in the document.
    pub fn outside(&self, at: usize) -> usize {
        at.saturating_sub(self.lead.len()) + self.start
    }

    /// A change of the document inside the window as one of the parsed
    /// text. `row` and `column` are where the window starts.
    pub fn change(&self, c: &nex_core::Change, row: usize, column: usize) -> nex_core::Change {
        let rows = self.lead.matches('\n').count();
        let line = self.lead.rfind('\n').map_or(0, |i| i + 1);
        let before = self.lead.len() - line;
        let point = |(r, c): (usize, usize)| match r - row {
            0 => (rows, c - column + before),
            r => (rows + r, c),
        };
        nex_core::Change {
            start: self.inside(c.start),
            old_end: self.inside(c.old_end),
            new_end: self.inside(c.new_end),
            start_point: point(c.start_point),
            old_end_point: point(c.old_end_point),
            new_end_point: point(c.new_end_point),
        }
    }

    /// Follows a change of the text. False when the window has to be
    /// chosen again: its start was changed, or it grew too long.
    pub fn follow(&mut self, change: &nex_core::Change) -> bool {
        if change.start >= self.end && change.old_end > self.end {
            return true;
        }
        if change.old_end < self.start {
            self.start = change.offset_now(self.start);
            self.end = change.offset_now(self.end);
            return true;
        }
        if change.start < self.start || change.old_end > self.end {
            return false;
        }
        self.end = self.end - change.old_end + change.new_end;
        self.end - self.start <= 2 * LONGEST
    }

    /// [`follow`](Self::follow) for many edits at once: byte ranges of the
    /// document before and after them, in order. Those inside the window, as
    /// ranges of the parsed text; `None` when it has to be chosen again.
    #[allow(clippy::type_complexity)]
    pub fn follow_many(
        &mut self,
        edits: &[(Range<usize>, Range<usize>)],
    ) -> Option<Vec<(Range<usize>, Range<usize>)>> {
        let was = self.clone();
        let first = edits.partition_point(|(old, _)| old.end < was.start);
        if let Some((old, new)) = first.checked_sub(1).map(|i| &edits[i]) {
            self.start = was.start - old.end + new.end;
            self.end = was.end - old.end + new.end;
        }
        let mut inner = Vec::new();
        for (old, new) in &edits[first..] {
            if old.start >= was.end && old.end > was.end {
                break;
            }
            if old.start < was.start || old.end > was.end {
                return None;
            }
            self.end = was.end - old.end + new.end;
            inner.push((
                was.inside(old.start)..was.inside(old.end),
                self.inside(new.start)..self.inside(new.end),
            ));
        }
        (self.end - self.start <= 2 * LONGEST).then_some(inner)
    }
}

/// The part of a document to parse for `range`, from where a thing begins to
/// where one does; without the end when that is far away. `None` when the
/// start is.
#[cfg(not(target_arch = "wasm32"))]
pub fn between(
    scan: &nex_syntax::sections::Scan,
    range: &Range<usize>,
) -> Option<(Start, Option<Start>)> {
    let near = scan.start_before(range.start.saturating_sub(BESIDE));
    // (after a very long thing: from the last start before the range)
    let start = match range.start - near.at <= BEHIND {
        true => near,
        false => scan.start_before(range.start),
    };
    let end = scan.start_after(range.end + BESIDE);
    let end = end.filter(|end| end.at - range.end <= AHEAD);
    (range.start - start.at <= BEHIND).then_some((start, end))
}

/// The comments and strings of a language, as folding knows them.
fn marks(lang: LangType) -> Option<fold_scan::Syntax> {
    match fold_lang::method(lang) {
        Method::Chars(s, ..)
        | Method::Keywords(s, _)
        | Method::Basic(s, _)
        | Method::Fortran(s)
        | Method::Makefile(s)
        | Method::Toml(s)
        | Method::Inno(s) => Some(s),
        Method::Indent(s) => s,
        Method::Tags | Method::Sections(_) => None,
    }
}

/// Where in `before`, the text before the lines on screen, parsing starts:
/// a line start (`before` starts at one, and ends where the screen
/// begins).
pub fn start_in(before: &str, lang: LangType) -> usize {
    let mut from = 0;
    // it begins inside a block comment: go on after it
    let blocks: &[(&str, &str)] = match fold_lang::method(lang) {
        Method::Tags => &[("<!--", "-->")],
        _ => marks(lang).map_or(&[], |s| s.block),
    };
    for (open, close) in blocks.iter().filter(|(open, close)| open != close) {
        if let Some(end) = before.find(close) {
            if before.find(open).is_none_or(|start| start > end) {
                from = from.max(next_line(before, end));
            }
        }
    }
    // the nearer half is context that is always wanted
    let half = from.max(before.len() / 2);
    let mut best = (usize::MAX, from);
    let mut at = from;
    for line in before[from..].split_inclusive('\n') {
        if at > half && best.0 != usize::MAX {
            break;
        }
        let text = line.trim_start();
        let indent = line.len() - text.len();
        if indent < best.0 && stands_alone(text) {
            best = (indent, at);
        }
        at += line.len();
    }
    best.1
}

/// The start of the line after the one of byte `at`.
fn next_line(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
}

/// Whether a line does not go on with, or end, what is before it.
fn stands_alone(line: &str) -> bool {
    !line.trim_end().is_empty()
        && !line.starts_with(['}', ']', ')', '*', ',', '.', '|', '&', '+', '?', ':'])
        && !line.starts_with("</")
        && !line.starts_with("-->")
}

/// Another place to start, for a text that may begin inside a string whose
/// ends look the same (Python's `"""`, JavaScript's `` ` ``): after its
/// first one. The one that gives fewer errors is right.
pub fn other_start(text: &str, lang: LangType) -> Option<usize> {
    let marks = marks(lang)?;
    let quotes = marks.raw.iter().filter(|(open, close)| open == close);
    let first = quotes.filter_map(|(q, _)| text.find(q)).min()?;
    let at = next_line(text, first);
    (at < text.len()).then_some(at)
}

/// What has to be before a part of a document for the part to be read as
/// what it is. `text` is the part, `head` the start of the document.
pub fn lead(lang: LangType, text: &str, head: &str) -> &'static str {
    match lang {
        LangType::JSON | LangType::JSON5 => {
            let first = text.lines().map(str::trim).find(|l| !l.is_empty());
            if first.is_some_and(is_member) {
                "{"
            } else {
                "["
            }
        }
        LangType::PHP => {
            let code = match (text.find("<?"), text.find("?>")) {
                (Some(open), Some(close)) => close < open,
                (None, Some(_)) => true,
                (Some(_), None) => false,
                (None, None) => head.trim_start().starts_with("<?"),
            };
            if code {
                "<?php "
            } else {
                ""
            }
        }
        _ => "",
    }
}

/// Whether a line of JSON starts with `"name":`.
fn is_member(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('"') else {
        return false;
    };
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return rest[i + 1..].trim_start().starts_with(':'),
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_many_edits() {
        let window = Window {
            start: 100,
            end: 200,
            lead: "{".into(),
            tail: String::new(),
        };
        // before it, in it, at its end and after it
        let edits = [
            (10..20, 10..11),
            (50..50, 41..44),
            (110..112, 104..104),
            (200..200, 192..195),
            (210..215, 205..205),
        ];
        let mut w = window.clone();
        assert_eq!(
            w.follow_many(&edits),
            Some(vec![(11..13, 11..11), (101..101, 99..102)])
        );
        assert_eq!((w.start, w.end), (94, 195));
        // the text from the first inner edit on is where the document has it
        assert_eq!((w.inside(104), w.inside(195)), (11, 102));
        // only around it: nothing to parse
        let mut w = window.clone();
        assert_eq!(
            w.follow_many(&[(0..0, 0..5), (300..310, 305..305)]),
            Some(vec![])
        );
        assert_eq!((w.start, w.end), (105, 205));
        // over one of its ends
        for over in [(90..101, 90..90), (199..201, 199..199), (0..500, 0..0)] {
            assert_eq!(window.clone().follow_many(&[over]), None);
        }
    }

    /// The rows and columns of a change are those of the parsed text.
    #[test]
    fn a_change_is_where_the_parsed_text_has_it() {
        let window = |lead: &str| Window {
            start: 100,
            end: 200,
            lead: lead.to_string().into(),
            tail: "}".into(),
        };
        let c = nex_core::Change {
            start: 105,
            old_end: 120,
            new_end: 106,
            start_point: (7, 15),
            old_end_point: (8, 3),
            new_end_point: (7, 16),
        };
        let inner = window("a {\n").change(&c, 7, 10);
        assert_eq!((inner.start, inner.old_end, inner.new_end), (9, 24, 10));
        assert_eq!(inner.start_point, (1, 5));
        assert_eq!(inner.old_end_point, (2, 3));
        assert_eq!(inner.new_end_point, (1, 6));
        assert_eq!(window("{").change(&c, 7, 10).start_point, (0, 6));
    }

    #[test]
    fn starts_at_the_least_indented_line() {
        let text = "    x();\n}\n\nfn b() {\n    y();\n    z();\n    w();\n    v();\n";
        let at = start_in(text, LangType::RUST);
        assert!(text[at..].starts_with("fn b"), "{:?}", &text[at..]);
        // nothing stands alone: from the beginning
        assert_eq!(start_in("}\n}\n", LangType::RUST), 0);
        assert_eq!(start_in("", LangType::RUST), 0);
    }

    #[test]
    fn starts_after_a_comment_it_begins_in() {
        let text = "fn no() {}\nstill a comment */\nfn a() {}\n/* b */\nfn b() {}\n";
        let at = start_in(text, LangType::RUST);
        assert!(text[at..].starts_with("fn a"));
        let text = "fn a() {}\n/* b */\nfn b() {}\n";
        assert_eq!(start_in(text, LangType::RUST), 0);
        let text = "old <b>\n-->\n<p>\n";
        assert!(text[start_in(text, LangType::HTML)..].starts_with("<p>"));
    }

    #[test]
    fn leads() {
        assert_eq!(lead(LangType::JSON, "  \"a\\\"b\" : 1,\n", ""), "{");
        assert_eq!(lead(LangType::JSON, "  \"a:\",\n", ""), "[");
        assert_eq!(lead(LangType::JSON, "\n  {\"a\": 1},\n", ""), "[");
        assert_eq!(lead(LangType::PHP, "$a = 1;\n", "<?php\n"), "<?php ");
        assert_eq!(lead(LangType::PHP, "$a = 1; ?>\n<?php", "<html>"), "<?php ");
        assert_eq!(lead(LangType::PHP, "<p><?= 1 ?>", "<?php\n"), "");
        assert_eq!(lead(LangType::RUST, "a", ""), "");
    }

    #[test]
    fn follows_edits() {
        let change = |start, old_end, new_end| nex_core::Change {
            start,
            old_end,
            new_end,
            start_point: (0, 0),
            old_end_point: (0, 0),
            new_end_point: (0, 0),
        };
        let w = Window {
            start: 100,
            end: 200,
            lead: "".into(),
            tail: String::new(),
        };
        let after = |c| {
            let mut w = w.clone();
            w.follow(&c).then_some((w.start, w.end))
        };
        assert_eq!(after(change(10, 20, 25)), Some((105, 205)));
        assert_eq!(after(change(150, 150, 151)), Some((100, 201)));
        assert_eq!(after(change(300, 310, 300)), Some((100, 200)));
        // the end of the window may be the end of the document
        assert_eq!(after(change(200, 200, 201)), Some((100, 201)));
        assert_eq!(after(change(90, 110, 90)), None);
        assert_eq!(after(change(190, 210, 190)), None);
    }
}
