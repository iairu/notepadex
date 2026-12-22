//! What is between the entries of a collection: separators, comments and
//! white space.

use std::ops::Range;

/// The comments inside `range`.
pub fn comments_in(comments: &[Range<usize>], range: &Range<usize>) -> Vec<Range<usize>> {
    let i = comments.partition_point(|c| c.start < range.start);
    comments[i..]
        .iter()
        .take_while(|c| c.start < range.end)
        .cloned()
        .collect()
}

/// The first `wanted` in `range` that is not in a comment.
pub fn find(
    text: &str,
    range: Range<usize>,
    wanted: char,
    comments: &[Range<usize>],
) -> Option<usize> {
    if range.start >= range.end {
        return None;
    }
    let mut at = range.start;
    for c in comments_in(comments, &range)
        .into_iter()
        .chain(std::iter::once(range.end..range.end))
    {
        if at < c.start {
            if let Some(i) = text[at..c.start.min(range.end)].find(wanted) {
                return Some(at + i);
            }
        }
        at = at.max(c.end);
    }
    None
}

/// The first thing in `range` that is neither white space nor a comment.
pub fn find_other(text: &str, range: Range<usize>, comments: &[Range<usize>]) -> Option<usize> {
    let mut at = range.start;
    while at < range.end {
        if let Ok(i) = comments.binary_search_by_key(&at, |c| c.start) {
            at = comments[i].end;
            continue;
        }
        let c = text[at..].chars().next()?;
        if !c.is_whitespace() {
            return Some(at);
        }
        at += c.len_utf8();
    }
    None
}

pub fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The end of the line `at` is in, before its line break.
pub fn line_end(text: &str, at: usize) -> usize {
    let e = text[at..].find('\n').map_or(text.len(), |i| at + i);
    if e > at && text.as_bytes()[e - 1] == b'\r' {
        e - 1
    } else {
        e
    }
}

/// The start of the next line.
pub fn next_line(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
}

/// Whether only white space is before `at` on its line.
pub fn starts_line(text: &str, at: usize) -> bool {
    text[line_start(text, at)..at]
        .bytes()
        .all(|b| b == b' ' || b == b'\t')
}

/// The white space `at`'s line starts with.
pub fn indent_of(text: &str, at: usize) -> &str {
    let s = line_start(text, at);
    let n = text[s..]
        .bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count();
    &text[s..s + n]
}

/// Whether the rest of the line after `at` is white space and comments that
/// end on it.
pub fn ends_line(text: &str, at: usize, comments: &[Range<usize>]) -> bool {
    let end = line_end(text, at);
    let mut i = at;
    while i < end {
        let b = text.as_bytes()[i];
        if b == b' ' || b == b'\t' {
            i += 1;
        } else if let Ok(c) = comments.binary_search_by_key(&i, |c| c.start) {
            i = comments[c].end;
        } else {
            return false;
        }
    }
    i <= end
}

/// The start of the comment lines right above the line of `at` (without a
/// blank line between), not before `floor`.
pub fn lead_start(text: &str, at: usize, floor: usize, comments: &[Range<usize>]) -> usize {
    let mut start = line_start(text, at);
    while start > floor {
        let prev = line_start(text, start - 1);
        let first = prev + indent_of(text, prev).len();
        let is_comment = comments
            .binary_search_by_key(&first, |c| c.start)
            .is_ok_and(|i| ends_line(text, comments[i].end, comments));
        if prev < floor || !is_comment {
            break;
        }
        start = prev;
    }
    start
}

/// The line break the text uses.
pub fn eol(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}

/// The indentation the text uses for one level: the smallest step in from
/// one line to the next.
pub fn indent_unit(text: &str, default: &str) -> String {
    let mut last = 0usize;
    let mut best: Option<usize> = None;
    for line in text.lines().take(2000) {
        let ws = line.len() - line.trim_start_matches([' ', '\t']).len();
        if ws == line.len() {
            continue;
        }
        if line.starts_with('\t') {
            return "\t".into();
        }
        if ws > last {
            let step = ws - last;
            if step >= 2 && best.is_none_or(|b| step < b) {
                best = Some(step);
            }
        }
        last = ws;
    }
    best.map_or_else(|| default.to_string(), |n| " ".repeat(n))
}
