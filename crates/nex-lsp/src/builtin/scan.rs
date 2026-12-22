//! Finds the comments and strings of a document, so that everything else
//! can look at the code alone.
//!
//! The masked copies have the length of the text: a comment or string is
//! overwritten with spaces, byte by byte, and offsets stay valid.

use std::ops::Range;

/// What makes a quote part of a string.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Esc {
    None,
    /// `""` inside `"..."`.
    Doubled,
    /// This character before it.
    By(u8),
}

#[derive(Debug, Clone, Copy)]
pub struct Str {
    pub open: &'static str,
    pub close: &'static str,
    pub esc: Esc,
    /// It may span lines.
    pub multi: bool,
    /// At the end of a line, this character continues the string.
    pub cont: u8,
    /// Say when it is not closed on its line.
    pub check: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum Rule {
    /// A comment to the end of the line.
    Line(&'static str),
    /// The same, only as the first thing of a line or right after one of
    /// the characters.
    LineAt(&'static str, &'static str),
    /// The same for a word such as `REM` (any case).
    Word(&'static str, &'static str),
    /// `(open, close, nested)`.
    Block(&'static str, &'static str, bool),
    /// Lines from one starting with a word of the first list to one
    /// starting with a word of the second (AutoIt's `#cs`, `#ce`).
    Lines(&'static [&'static str], &'static [&'static str]),
    /// SAS: `* ... ;` where a statement can start.
    Statement(&'static str),
    /// SAS: the data after `datalines;` up to the line with a `;`.
    Datalines(&'static [&'static str]),
    Str(Str),
    /// `(open, close, escape)`: a string that contains pairs of its own
    /// delimiters.
    Nested(u8, u8, u8),
    /// This character quotes the next one (Smalltalk's `$x`).
    Quote(u8),
    /// A JavaScript-like regular expression literal.
    Regex,
}

/// `"..."` with `""` for a quote, on one line.
pub const DQ: Rule = string("\"", Esc::Doubled, 0);
/// `'...'` with `''` for a quote, on one line.
pub const SQ: Rule = string("'", Esc::Doubled, 0);

pub const fn string(quote: &'static str, esc: Esc, cont: u8) -> Rule {
    Rule::Str(Str {
        open: quote,
        close: quote,
        esc,
        multi: false,
        cont,
        check: true,
    })
}

/// A string whose missing end is no error (or not known to be one).
pub const fn lax(quote: &'static str, esc: Esc, multi: bool) -> Rule {
    Rule::Str(Str {
        open: quote,
        close: quote,
        esc,
        multi,
        cont: 0,
        check: false,
    })
}

#[derive(Debug, Default, Clone)]
pub struct Scan {
    /// Without comments and the contents of strings.
    pub code: String,
    /// Without comments.
    pub text: String,
    pub comments: Vec<Range<usize>>,
    pub strings: Vec<Range<usize>>,
    /// Strings that end with their line instead of a quote.
    pub open_strings: Vec<Range<usize>>,
}

impl Scan {
    pub fn in_comment(&self, at: usize) -> bool {
        inside(&self.comments, at)
    }

    pub fn in_string(&self, at: usize) -> bool {
        inside(&self.strings, at)
    }
}

/// Whether `at` lies in one of the sorted `ranges`.
fn inside(ranges: &[Range<usize>], at: usize) -> bool {
    let i = ranges.partition_point(|r| r.end <= at);
    ranges.get(i).is_some_and(|r| r.start <= at)
}

fn starts(b: &[u8], at: usize, s: &str) -> bool {
    b[at..].starts_with(s.as_bytes())
}

fn starts_ci(b: &[u8], at: usize, s: &str) -> bool {
    b.get(at..at + s.len())
        .is_some_and(|x| x.eq_ignore_ascii_case(s.as_bytes()))
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// The word `s` at `at`, not the start of a longer one.
fn word_ci(b: &[u8], at: usize, s: &str) -> bool {
    starts_ci(b, at, s) && !b.get(at + s.len()).is_some_and(|c| is_word(*c))
}

fn line_end(b: &[u8], at: usize) -> usize {
    b[at..]
        .iter()
        .position(|c| *c == b'\n')
        .map_or(b.len(), |n| at + n)
}

/// The first line after `at` whose first word is one of `words`: where it
/// starts and ends.
fn line_with(b: &[u8], mut at: usize, words: &[&str]) -> Option<(usize, usize)> {
    while at < b.len() {
        let end = line_end(b, at);
        let first = (at..end).find(|i| !b[*i].is_ascii_whitespace());
        if let Some(f) = first {
            if words.iter().any(|w| word_ci(b, f, w)) {
                return Some((at, end));
            }
        }
        at = end + 1;
    }
    None
}

pub fn scan(text: &str, rules: &[Rule], section: Option<(&str, &[Rule])>) -> Scan {
    let b = text.as_bytes();
    let mut comments: Vec<Range<usize>> = Vec::new();
    // the string with its quotes, and the part between them
    let mut strings: Vec<Range<usize>> = Vec::new();
    let mut inner: Vec<Range<usize>> = Vec::new();
    let mut open_strings = Vec::new();
    let mut active = rules;
    // the last character of code, on this line and at all (0: none)
    let (mut prev_line, mut prev) = (0u8, 0u8);
    let mut line_start = true;
    let mut i = 0;
    'next: while i < b.len() {
        let c = b[i];
        if line_start {
            line_start = false;
            if let Some((name, other)) = section {
                let end = line_end(b, i);
                let line = text[i..end].trim();
                if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                    active = if s.trim().eq_ignore_ascii_case(name) {
                        other
                    } else {
                        rules
                    };
                }
            }
        }
        if c == b'\n' {
            prev_line = 0;
            line_start = true;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let word_before = i > 0 && is_word(b[i - 1]);
        for rule in active {
            let end = match *rule {
                Rule::Line(s) if starts(b, i, s) => line_end(b, i),
                Rule::LineAt(s, after)
                    if starts(b, i, s)
                        && (prev_line == 0 || after.as_bytes().contains(&prev_line)) =>
                {
                    line_end(b, i)
                }
                Rule::Word(s, after)
                    if !word_before
                        && word_ci(b, i, s)
                        && (prev_line == 0 || after.as_bytes().contains(&prev_line)) =>
                {
                    line_end(b, i)
                }
                Rule::Block(open, close, nested) if starts(b, i, open) => {
                    let mut depth = 1;
                    let mut j = i + open.len();
                    while j < b.len() && depth > 0 {
                        if starts(b, j, close) {
                            depth -= 1;
                            j += close.len();
                        } else if nested && starts(b, j, open) {
                            depth += 1;
                            j += open.len();
                        } else {
                            j += 1;
                        }
                    }
                    j
                }
                Rule::Lines(from, to)
                    if prev_line == 0 && from.iter().any(|w| word_ci(b, i, w)) =>
                {
                    let after = (line_end(b, i) + 1).min(b.len());
                    line_with(b, after, to).map_or(b.len(), |(_, e)| e)
                }
                Rule::Statement(s) if starts(b, i, s) && (prev == 0 || prev == b';') => b[i..]
                    .iter()
                    .position(|c| *c == b';')
                    .map_or(b.len(), |n| i + n),
                Rule::Datalines(words) if prev == 0 || prev == b';' => {
                    let Some(w) = words.iter().find(|w| word_ci(b, i, w)) else {
                        continue;
                    };
                    let rest = i + w.len();
                    let Some(semi) = (rest..b.len()).find(|j| !b[*j].is_ascii_whitespace()) else {
                        continue;
                    };
                    if b[semi] != b';' {
                        continue;
                    }
                    let from = (line_end(b, semi) + 1).min(b.len());
                    let mut to = from;
                    while to < b.len() {
                        let e = line_end(b, to);
                        if b[to..e].contains(&b';') {
                            break;
                        }
                        to = (e + 1).min(b.len());
                    }
                    if to > from {
                        strings.push(from..to);
                        inner.push(from..to);
                    }
                    prev = b';';
                    prev_line = 0;
                    line_start = true;
                    i = to.max(from);
                    continue 'next;
                }
                Rule::Quote(q) if c == q && !word_before => {
                    let n = text[i + 1..].chars().next().map_or(0, char::len_utf8);
                    strings.push(i..i + 1 + n);
                    inner.push(i..i + 1 + n);
                    prev = b'"';
                    prev_line = prev;
                    i += 1 + n;
                    continue 'next;
                }
                Rule::Nested(open, close, esc) if c == open => {
                    let mut depth = 1;
                    let mut j = i + 1;
                    while j < b.len() && depth > 0 {
                        if b[j] == esc {
                            j += 1;
                        } else if b[j] == open {
                            depth += 1;
                        } else if b[j] == close {
                            depth -= 1;
                        }
                        j += 1;
                    }
                    let j = boundary(text, j);
                    if depth > 0 {
                        open_strings.push(i..i + 1);
                    }
                    strings.push(i..j);
                    inner.push(i..j);
                    prev = b'"';
                    prev_line = prev;
                    i = j;
                    continue 'next;
                }
                Rule::Regex
                    if c == b'/' && (prev_line == 0 || b"(=,:[!&|?{};".contains(&prev_line)) =>
                {
                    let end = line_end(b, i);
                    let mut j = i + 1;
                    let mut class = false;
                    while j < end && (class || b[j] != b'/') {
                        match b[j] {
                            b'\\' => j += 1,
                            b'[' => class = true,
                            b']' => class = false,
                            _ => {}
                        }
                        j += 1;
                    }
                    if j >= end {
                        continue;
                    }
                    strings.push(i..j + 1);
                    inner.push(i..j + 1);
                    prev = b'"';
                    prev_line = prev;
                    i = j + 1;
                    continue 'next;
                }
                Rule::Str(s) if starts(b, i, s.open) => {
                    let (end, closed) = string_end(b, i + s.open.len(), &s);
                    let end = boundary(text, end);
                    let q = if closed { s.close.len() } else { 0 };
                    if !closed && s.check {
                        open_strings.push(i..end);
                    }
                    strings.push(i..end);
                    inner.push(i + s.open.len()..end - q);
                    prev = b'"';
                    prev_line = prev;
                    i = end;
                    continue 'next;
                }
                _ => continue,
            };
            comments.push(i..end);
            i = end;
            continue 'next;
        }
        prev = c;
        prev_line = c;
        i += 1;
    }
    let mut no_comments = b.to_vec();
    for r in &comments {
        blank(&mut no_comments[r.clone()]);
    }
    let mut code = no_comments.clone();
    for r in &inner {
        blank(&mut code[r.clone()]);
    }
    let utf8 = |v: Vec<u8>| {
        String::from_utf8(v).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    };
    Scan {
        code: utf8(code),
        text: utf8(no_comments),
        comments,
        strings,
        open_strings,
    }
}

fn boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

fn blank(b: &mut [u8]) {
    for c in b {
        if *c != b'\n' {
            *c = b' ';
        }
    }
}

fn string_end(b: &[u8], mut j: usize, s: &Str) -> (usize, bool) {
    while j < b.len() {
        if let Esc::By(e) = s.esc {
            if b[j] == e && b.get(j + 1).is_some_and(|c| *c != b'\n' && *c != b'\r') {
                j += 2;
                continue;
            }
        }
        if starts(b, j, s.close) {
            if s.esc == Esc::Doubled && starts(b, j + s.close.len(), s.close) {
                j += 2 * s.close.len();
                continue;
            }
            return (j + s.close.len(), true);
        }
        if b[j] == b'\n' && !s.multi {
            let mut k = j;
            while k > 0 && b[k - 1] == b'\r' {
                k -= 1;
            }
            if s.cont == 0 || k == 0 || b[k - 1] != s.cont {
                return (k, false);
            }
        }
        j += 1;
    }
    (b.len(), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_keep_offsets() {
        let text = "a = \"x é ; y\" ; note é\nb";
        let s = scan(text, &[Rule::Line(";"), DQ], None);
        assert_eq!(s.code.len(), text.len());
        assert_eq!(s.text.len(), text.len());
        assert!(s.code.starts_with("a = \"        \""));
        assert!(s.text.starts_with("a = \"x é ; y\"  "));
        assert!(s.code.ends_with("\nb"));
        assert!(s.in_comment(text.find("note").unwrap()));
        assert!(s.in_string(6) && !s.in_string(0));
    }

    #[test]
    fn open_and_escaped_strings() {
        let s = scan("x \"a\"\"b\" \"c\r\ny", &[DQ], None);
        assert_eq!(s.open_strings.len(), 1);
        assert_eq!(s.open_strings[0], 9..11);
        let s = scan("\"a \\\nb\" c", &[string("\"", Esc::By(b'$'), b'\\')], None);
        assert!(s.open_strings.is_empty());
        let s = scan("(a (b\\) c)) x", &[Rule::Nested(b'(', b')', b'\\')], None);
        assert_eq!(s.code.trim(), "x");
    }

    #[test]
    fn special_comments() {
        let s = scan(
            "#cs note\nfoo\n#ce\nbar",
            &[Rule::Lines(&["#cs"], &["#ce"])],
            None,
        );
        assert_eq!(s.code.trim(), "bar");
        let sas = [Rule::Statement("*"), Rule::Datalines(&["datalines"]), DQ];
        let s = scan(
            "x = a\n * b;\n* do;\ndatalines;\ndo do\n;\nrun;",
            &sas,
            None,
        );
        assert!(s.code.contains("* b;"));
        assert!(!s.code.contains("do"));
        assert!(s.code.ends_with("run;"));
        let s = scan(
            "echo rem\nrem no\n@rem no",
            &[Rule::Word("rem", "@&(")],
            None,
        );
        assert_eq!(
            s.code.split_whitespace().collect::<Vec<_>>(),
            ["echo", "rem", "@"]
        );
    }
}
