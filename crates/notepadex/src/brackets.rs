//! What each language pairs, and rainbow brackets.
//!
//! [`LangPairs`] says which characters a language closes when they are
//! typed (Auto-Insert reads it), how it writes strings and comments, and
//! so which brackets are code: a Rust `'` starts a lifetime, not a
//! string, and a Lisp `'` quotes a form. Languages that zedex extensions
//! bring take theirs from the `brackets` list of their `config.toml`.
//!
//! Rainbow brackets colour `()`, `[]` and `{}` by how deep they nest, and
//! skip those in strings and comments.

use crate::syntax::{Paint, Run};
use egui::Color32;
use nex_core::lang::Language;
use nex_core::{Document, LangType};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// How a language pairs characters and writes strings and comments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LangPairs {
    /// The pairs Auto-Insert closes: open and close character.
    pub pairs: &'static [(char, char)],
    /// The characters that start and end a string on one line.
    pub quotes: &'static [char],
    /// The characters whose strings may go on over several lines
    /// (JavaScript template strings, Go raw strings, Markdown code).
    pub long_quotes: &'static [char],
    /// The line comment, empty when there is none.
    pub line_comment: &'static str,
    /// Start and end of a block comment, empty when there is none.
    pub block_comment: (&'static str, &'static str),
}

impl Default for LangPairs {
    fn default() -> Self {
        LangPairs {
            pairs: STANDARD,
            quotes: &['"', '\''],
            long_quotes: &[],
            line_comment: "",
            block_comment: ("", ""),
        }
    }
}

#[cfg(test)]
impl LangPairs {
    /// The language closes `open` with `close`.
    pub fn closes(&self, open: char) -> Option<char> {
        self.pairs.iter().find(|(o, _)| *o == open).map(|(_, c)| *c)
    }
}

const STANDARD: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];
/// With template strings or raw strings in backticks.
const BACKTICKS: &[(char, char)] = &[
    ('(', ')'),
    ('[', ']'),
    ('{', '}'),
    ('"', '"'),
    ('\'', '\''),
    ('`', '`'),
];
/// `'` is no string: a lifetime, a quoted form, a prime, a comment.
const NO_QUOTE: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}'), ('"', '"')];
/// Markdown: no apostrophes, but inline code.
const MARKDOWN: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('`', '`')];
/// TeX quotes with ``` `` ``` and `''`.
const BRACKETS_ONLY: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}')];

/// The pairs of a built-in language.
fn builtin_pairs(lang: LangType) -> &'static [(char, char)] {
    use LangType as L;
    match lang {
        L::JAVASCRIPT
        | L::JS_EMBEDDED
        | L::TYPESCRIPT
        | L::GOLANG
        | L::BASH
        | L::PHP
        | L::PERL
        | L::RUBY
        | L::COFFEESCRIPT
        | L::RAKU
        | L::JSP => BACKTICKS,
        L::RUST
        | L::LISP
        | L::SCHEME
        | L::HASKELL
        | L::CAML
        | L::ADA
        | L::MATLAB
        | L::VB
        | L::ASP
        | L::BATCH
        | L::TEXT
        | L::VERILOG
        | L::VHDL
        | L::SMALLTALK
        | L::REBOL => NO_QUOTE,
        L::TEX | L::LATEX => BRACKETS_ONLY,
        _ => STANDARD,
    }
}

/// A line comment that can be found as it is: not a word (`REM`, `C`)
/// or an operator (`*`).
fn usable_line_comment(s: &'static str) -> &'static str {
    match s {
        "&apos;" => "'",
        s if s.chars().any(|c| c.is_alphanumeric()) || s == "*" => "",
        s => s,
    }
}

fn quotes_of(pairs: &'static [(char, char)]) -> (&'static [char], &'static [char]) {
    const BOTH: &[char] = &['"', '\''];
    const DOUBLE: &[char] = &['"'];
    const NONE: &[char] = &[];
    const TICK: &[char] = &['`'];
    let has = |c: char| pairs.iter().any(|(o, _)| *o == c);
    let quotes = match (has('"'), has('\'')) {
        (true, true) => BOTH,
        (true, false) => DOUBLE,
        _ => NONE,
    };
    (quotes, if has('`') { TICK } else { NONE })
}

/// The pairs of `language`. `ext` is the `config.toml` of the extension
/// that brings it, if any; `markdown` says the document is Markdown.
pub fn of(language: &Language, ext: Option<&nex_ext::LanguageConfig>, markdown: bool) -> LangPairs {
    if let Some(config) = ext {
        return *from_extension(config);
    }
    let pairs = if markdown {
        MARKDOWN
    } else {
        builtin_pairs(language.follows())
    };
    let (quotes, long_quotes) = quotes_of(pairs);
    let (line, start, end) = crate::textops::comment_symbols(language.name);
    let block_comment = if markdown {
        ("<!--", "-->")
    } else {
        (start, end)
    };
    LangPairs {
        pairs,
        quotes,
        long_quotes,
        line_comment: if markdown {
            ""
        } else {
            usable_line_comment(line)
        },
        block_comment,
    }
}

/// A config and the pairs made of it.
type Made = Arc<(nex_ext::LanguageConfig, &'static LangPairs)>;

/// The pairs of an extension's language, made once per language and kept
/// for the rest of the run, as its [`Language`] is.
fn from_extension(config: &nex_ext::LanguageConfig) -> &'static LangPairs {
    static MADE: OnceLock<Mutex<HashMap<String, Made>>> = OnceLock::new();
    let mut made = MADE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = made.get(&config.name) {
        // an extension updated in this run brings its new pairs
        if entry.0.brackets == config.brackets
            && entry.0.line_comments == config.line_comments
            && entry.0.block_comment == config.block_comment
        {
            return entry.1;
        }
    }
    let leak = |s: &str| -> &'static str { Box::leak(s.to_string().into_boxed_str()) };
    let single = |s: &str| {
        let mut c = s.chars();
        match (c.next(), c.next()) {
            (Some(ch), None) => Some(ch),
            _ => None,
        }
    };
    let pairs: Vec<(char, char)> = if config.brackets.is_empty() {
        STANDARD.to_vec()
    } else {
        config
            .brackets
            .iter()
            .filter(|b| b.close)
            .filter_map(|b| Some((single(&b.start)?, single(&b.end)?)))
            .collect()
    };
    let quote_like: Vec<char> = config
        .brackets
        .iter()
        .filter_map(|b| Some((single(&b.start)?, single(&b.end)?)))
        .filter(|(o, c)| o == c && !o.is_alphanumeric())
        .map(|(o, _)| o)
        .collect();
    let (quotes, long): (Vec<char>, Vec<char>) = if config.brackets.is_empty() {
        (vec!['"', '\''], Vec::new())
    } else {
        quote_like.into_iter().partition(|c| *c != '`')
    };
    let line = config
        .line_comments
        .first()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(leak)
        .unwrap_or("");
    let block = config
        .block_comment
        .as_ref()
        .map(|(s, e)| (leak(s.trim()), leak(e.trim())))
        .unwrap_or(("", ""));
    let out: &'static LangPairs = Box::leak(Box::new(LangPairs {
        pairs: Box::leak(pairs.into_boxed_slice()),
        quotes: Box::leak(quotes.into_boxed_slice()),
        long_quotes: Box::leak(long.into_boxed_slice()),
        line_comment: usable_line_comment(line),
        block_comment: block,
    }));
    made.insert(config.name.clone(), Arc::new((config.clone(), out)));
    out
}

// ----- rainbow brackets -------------------------------------------------------

/// Where a line starts: inside what, and how deep in brackets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineState {
    pub depth: u32,
    /// The kinds of the open brackets (0 `(`, 1 `[`, 2 `{`), two bits a
    /// level for the first 64 levels; deeper ones match any close.
    pub kinds: u128,
    pub inside: Inside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Inside {
    #[default]
    Code,
    BlockComment,
    /// A string that goes on over lines, and its quote.
    LongString(char),
}

/// A bracket of a line: its char index, and the depth it is drawn at.
/// `None` for a closing bracket that closes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bracket {
    pub at: usize,
    pub depth: Option<u32>,
}

fn starts_with_at(chars: &[char], i: usize, s: &str) -> bool {
    let mut n = 0;
    for c in s.chars() {
        if chars.get(i + n) != Some(&c) {
            return false;
        }
        n += 1;
    }
    n > 0
}

/// The length of a character literal at `i` (`'a'`, `'\n'`,
/// `'\u{1F600}'`) in a language where `'` starts no string, or 0.
fn char_literal(chars: &[char], i: usize) -> usize {
    if chars.get(i) != Some(&'\'') {
        return 0;
    }
    match chars.get(i + 1) {
        Some('\\') => {
            // an escape: up to the next quote, if it is near
            (i + 2..chars.len().min(i + 14))
                .find(|&j| chars[j] == '\'')
                .map_or(0, |j| j - i + 1)
        }
        Some(c) if *c != '\'' && chars.get(i + 2) == Some(&'\'') => 3,
        _ => 0,
    }
}

/// Goes through one line from `state`: calls `bracket` for each bracket
/// that is code, and returns the state the next line starts in.
pub fn scan_line(
    chars: &[char],
    state: LineState,
    lp: &LangPairs,
    mut bracket: impl FnMut(Bracket),
) -> LineState {
    let LineState {
        mut depth,
        mut kinds,
        mut inside,
    } = state;
    let kind = |c: char| match c {
        '(' | ')' => 0u128,
        '[' | ']' => 1,
        _ => 2,
    };
    let (block_start, block_end) = lp.block_comment;
    let mut i = 0;
    while i < chars.len() {
        match inside {
            Inside::BlockComment => {
                if starts_with_at(chars, i, block_end) {
                    i += block_end.chars().count();
                    inside = Inside::Code;
                } else {
                    i += 1;
                }
                continue;
            }
            Inside::LongString(q) => {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == q {
                    inside = Inside::Code;
                }
                i += 1;
                continue;
            }
            Inside::Code => {}
        }
        let c = chars[i];
        if starts_with_at(chars, i, lp.line_comment) {
            break;
        }
        if starts_with_at(chars, i, block_start) {
            i += block_start.chars().count();
            inside = Inside::BlockComment;
            continue;
        }
        if lp.long_quotes.contains(&c) {
            inside = Inside::LongString(c);
            i += 1;
            continue;
        }
        if lp.quotes.contains(&c) {
            // a string ends at its quote or with the line
            i += 1;
            while i < chars.len() && chars[i] != c {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            continue;
        }
        if c == '\'' {
            let n = char_literal(chars, i);
            if n > 0 {
                i += n;
                continue;
            }
        }
        match c {
            '(' | '[' | '{' => {
                bracket(Bracket {
                    at: i,
                    depth: Some(depth),
                });
                if depth < 64 {
                    let shift = depth * 2;
                    kinds = (kinds & !(3 << shift)) | (kind(c) << shift);
                }
                depth += 1;
            }
            ')' | ']' | '}' => {
                // a close of another kind than the open one closes
                // nothing, as one without an open
                let open = depth.checked_sub(1);
                let fits = open.is_some_and(|d| d >= 64 || (kinds >> (d * 2)) & 3 == kind(c));
                if fits {
                    depth -= 1;
                    bracket(Bracket {
                        at: i,
                        depth: Some(depth),
                    });
                } else {
                    bracket(Bracket { at: i, depth: None });
                }
            }
            _ => {}
        }
        i += 1;
    }
    LineState {
        depth,
        kinds,
        inside,
    }
}

/// The states lines start in, kept from frame to frame while the
/// document does not change.
#[derive(Debug, Clone, Default)]
pub struct Rainbow {
    key: Option<(u64, LangPairs)>,
    /// The text they are of.
    at: Option<nex_core::TextState>,
    /// `starts[n]`: the state line `n` starts in, for the lines scanned.
    starts: Vec<LineState>,
}

/// No rainbow over this many characters: every edit scans up to the
/// lines on screen.
pub const MAX_CHARS: usize = 8 << 20;

/// How long the lines above those on screen are scanned in a frame. When
/// that is not enough (a jump far down in a long document) the next frame
/// goes on, and the brackets get their colours a moment later.
const BUDGET: std::time::Duration = std::time::Duration::from_millis(8);

/// A line of so many characters is too long to be scanned with every edit
/// of it: its brackets keep the colours of the language.
fn too_long(chars: usize) -> bool {
    chars > crate::syntax::LONG_LINE
}

/// Goes through the lines of `doc` from `first` on, until `each` says
/// false: their characters without the line ending, or `None` for a line
/// that is [`too_long`]. Much faster than
/// [`Document::line_text`] for each.
fn each_line(doc: &Document, first: usize, mut each: impl FnMut(Option<&[char]>) -> bool) {
    let rope = doc.rope();
    let place = |row: usize| rope.point_to_offset(nex_core::text::Point::new(row as u32, 0));
    let mut row = first;
    let lines = doc.len_lines();
    // the very long ones are passed over, not read
    while row < lines {
        if too_long(crate::long_line::len(doc, row)) {
            if !each(None) {
                return;
            }
            row += 1;
            continue;
        }
        let (read, more) = each_short_line(doc, place(row), &mut each);
        if !more {
            return;
        }
        // (what is not counted as a line is a very long one)
        if read == 0 && !each(None) {
            return;
        }
        row += read.max(1);
    }
}

/// [`each_line`] from byte `start` on, up to a line that is [`too_long`]:
/// how many lines there were, and whether to go on.
fn each_short_line(
    doc: &Document,
    start: usize,
    each: &mut impl FnMut(Option<&[char]>) -> bool,
) -> (usize, bool) {
    let rope = doc.rope();
    let mut read = 0;
    let mut line: Vec<char> = Vec::new();
    let end = |line: &mut Vec<char>| {
        if line.last() == Some(&'\r') {
            line.pop();
        }
    };
    for chunk in rope.chunks_in_range(start..rope.len()) {
        for c in chunk.chars() {
            if c != '\n' {
                line.push(c);
                // (one more may be the CR of its ending)
                if too_long(line.len() - 1) {
                    return (read, true);
                }
                continue;
            }
            end(&mut line);
            read += 1;
            if !each(Some(&line)) {
                return (read, false);
            }
            line.clear();
        }
    }
    end(&mut line);
    (read + 1, each(Some(&line)))
}

impl Rainbow {
    /// The state line `line` starts in, scanning the lines before it that
    /// were not yet. `None` when that takes longer than `budget`: the next
    /// call goes on.
    fn start_of(
        &mut self,
        doc: &Document,
        lp: &LangPairs,
        line: usize,
        budget: std::time::Duration,
    ) -> Option<LineState> {
        let key = (doc.revision(), *lp);
        if self.key != Some(key) {
            // the lines before a change start as they did
            let change = self
                .at
                .as_ref()
                .filter(|_| self.key.is_some_and(|k| k.1 == *lp))
                .and_then(|at| doc.change_since(at));
            self.starts
                .truncate(change.map_or(0, |c| c.start_point.0 + 1));
            self.key = Some(key);
            self.at = Some(doc.text_state());
        }
        if self.starts.is_empty() {
            self.starts.push(LineState::default());
        }
        if self.starts.len() <= line {
            let began = web_time::Instant::now();
            let starts = &mut self.starts;
            each_line(doc, starts.len() - 1, |chars| {
                let prev = starts[starts.len() - 1];
                starts.push(match chars {
                    Some(chars) => scan_line(chars, prev, lp, |_| {}),
                    None => prev,
                });
                starts.len() <= line && began.elapsed() <= budget
            });
        }
        self.starts.get(line).copied()
    }

    /// The brackets of lines `first..last`, one list per line. `None` when
    /// the lines before them are not all scanned yet: ask again in the next
    /// frame.
    pub fn lines(
        &mut self,
        doc: &Document,
        lp: &LangPairs,
        first: usize,
        last: usize,
    ) -> Option<Vec<Vec<Bracket>>> {
        self.lines_within(doc, lp, first, last, BUDGET)
    }

    fn lines_within(
        &mut self,
        doc: &Document,
        lp: &LangPairs,
        first: usize,
        last: usize,
        budget: std::time::Duration,
    ) -> Option<Vec<Vec<Bracket>>> {
        let last = last.min(doc.len_lines());
        if first >= last {
            return Some(Vec::new());
        }
        let mut state = self.start_of(doc, lp, first, budget)?;
        let mut out = Vec::with_capacity(last - first);
        each_line(doc, first, |chars| {
            let mut found = Vec::new();
            if let Some(chars) = chars {
                state = scan_line(chars, state, lp, |b| found.push(b));
            }
            out.push(found);
            out.len() < last - first
        });
        Some(out)
    }
}

/// The colours of the depths: on a dark background, gold, orchid and sky
/// blue; on a light one, blue, green and brown (as Visual Studio Code).
pub fn palette(background: Color32) -> [Color32; 3] {
    let [r, g, b, _] = background.to_array();
    let light = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000 > 128;
    if light {
        [
            Color32::from_rgb(0x04, 0x31, 0xFA),
            Color32::from_rgb(0x31, 0x93, 0x31),
            Color32::from_rgb(0x7B, 0x38, 0x14),
        ]
    } else {
        [
            Color32::from_rgb(0xFF, 0xD7, 0x00),
            Color32::from_rgb(0xDA, 0x70, 0xD6),
            Color32::from_rgb(0x17, 0x9F, 0xFF),
        ]
    }
}

/// Puts the colours of `brackets` over a line's `runs`: each bracket
/// becomes a run of its own, in the colour of its depth (`unmatched` for
/// one that closes nothing), bold and italic as the text under it.
pub fn paint(
    runs: &mut Vec<Run>,
    brackets: &[Bracket],
    colours: &[Color32; 3],
    unmatched: Color32,
) {
    if brackets.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(runs.len() + brackets.len() * 2);
    let mut bi = 0;
    let colour_of = |b: &Bracket| match b.depth {
        Some(d) => colours[d as usize % colours.len()],
        None => unmatched,
    };
    let plain = Paint {
        color: Color32::TRANSPARENT,
        bold: false,
        italic: false,
        underline: false,
    };
    // brackets in no run: a run of their own
    let lone = |out: &mut Vec<Run>, b: &Bracket| {
        out.push(Run {
            start: b.at,
            end: b.at + 1,
            paint: Paint {
                color: colour_of(b),
                ..plain
            },
        });
    };
    for run in runs.iter() {
        while bi < brackets.len() && brackets[bi].at < run.start {
            lone(&mut out, &brackets[bi]);
            bi += 1;
        }
        let mut from = run.start;
        while bi < brackets.len() && brackets[bi].at < run.end {
            let b = &brackets[bi];
            if b.at > from {
                out.push(Run {
                    start: from,
                    end: b.at,
                    paint: run.paint,
                });
            }
            out.push(Run {
                start: b.at,
                end: b.at + 1,
                paint: Paint {
                    color: colour_of(b),
                    ..run.paint
                },
            });
            from = b.at + 1;
            bi += 1;
        }
        if from < run.end {
            out.push(Run {
                start: from,
                end: run.end,
                paint: run.paint,
            });
        }
    }
    for b in &brackets[bi..] {
        lone(&mut out, b);
    }
    *runs = out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_core::lang;

    fn lang_pairs(name: &str) -> LangPairs {
        of(lang::by_name(name).unwrap(), None, false)
    }

    fn depths(text: &str, lp: &LangPairs) -> Vec<(usize, Option<u32>)> {
        let doc = Document::from_bytes(text.as_bytes());
        let mut r = Rainbow::default();
        r.lines(&doc, lp, 0, doc.len_lines())
            .unwrap()
            .into_iter()
            .enumerate()
            .flat_map(|(line, list)| {
                let start = doc.line_start(line);
                list.into_iter().map(move |b| (start + b.at, b.depth))
            })
            .collect()
    }

    #[test]
    fn languages_have_their_own_pairs() {
        let rust = lang_pairs("rust");
        assert_eq!(rust.closes('\''), None);
        assert_eq!(rust.closes('"'), Some('"'));
        assert_eq!(rust.line_comment, "//");
        let js = lang_pairs("javascript.js");
        assert_eq!(js.closes('`'), Some('`'));
        assert_eq!(js.long_quotes, &['`']);
        let py = lang_pairs("python");
        assert_eq!(py.closes('\''), Some('\''));
        assert_eq!(py.closes('`'), None);
        assert_eq!(lang_pairs("lisp").closes('\''), None);
        assert_eq!(lang_pairs("latex").closes('"'), None);
        // a word is no comment to look for
        assert_eq!(lang_pairs("batch").line_comment, "");
        assert_eq!(lang_pairs("vb").line_comment, "'");
        let md = of(lang::normal_text(), None, true);
        assert_eq!(md.closes('`'), Some('`'));
        assert_eq!(md.closes('\''), None);
    }

    #[test]
    fn extension_languages_take_their_brackets() {
        let mut config = nex_ext::LanguageConfig {
            name: "Test Elixir".into(),
            line_comments: vec!["# ".into()],
            ..Default::default()
        };
        let bp = |s: &str, e: &str, close: bool| nex_ext::BracketPair {
            start: s.into(),
            end: e.into(),
            close,
            not_in: Vec::new(),
        };
        config.brackets = vec![
            bp("(", ")", true),
            bp("[", "]", true),
            bp("\"", "\"", true),
            bp("<", ">", false),
            bp("do", "end", false),
        ];
        let lp = of(lang::normal_text(), Some(&config), false);
        assert_eq!(lp.closes('('), Some(')'));
        assert_eq!(lp.closes('{'), None);
        assert_eq!(lp.closes('<'), None);
        assert_eq!(lp.quotes, &['"']);
        assert_eq!(lp.line_comment, "#");
        // a changed config brings its new pairs
        config.brackets.push(bp("{", "}", true));
        assert_eq!(
            of(lang::normal_text(), Some(&config), false).closes('{'),
            Some('}')
        );
    }

    #[test]
    fn depth_by_nesting() {
        let lp = lang_pairs("cpp");
        assert_eq!(
            depths("f(a[b{c}]) )", &lp),
            vec![
                (1, Some(0)),
                (3, Some(1)),
                (5, Some(2)),
                (7, Some(2)),
                (8, Some(1)),
                (9, Some(0)),
                (11, None),
            ]
        );
    }

    #[test]
    fn a_close_of_another_kind_closes_nothing() {
        let lp = lang_pairs("cpp");
        assert_eq!(
            depths("{ a); }", &lp),
            vec![(0, Some(0)), (3, None), (6, Some(0))]
        );
        // deep nesting
        let deep = format!("{}{}", "([".repeat(40), "])".repeat(40));
        assert!(depths(&deep, &lp).iter().all(|(_, d)| d.is_some()));
    }

    #[test]
    fn strings_and_comments_are_skipped() {
        let lp = lang_pairs("cpp");
        let text = "a(\"(\\\"(\", ')') // (\n/* ( \n ) */ {\n}";
        let found = depths(text, &lp);
        let chars: Vec<char> = text.chars().collect();
        let at: Vec<char> = found.iter().map(|(p, _)| chars[*p]).collect();
        assert_eq!(at, vec!['(', ')', '{', '}']);
        assert_eq!(found[2].1, Some(0));
        assert_eq!(found[3].1, Some(0));
    }

    #[test]
    fn rust_lifetimes_are_no_strings() {
        let lp = lang_pairs("rust");
        let text = "fn f<'a>(x: &'a str) -> char { '(' }";
        let found = depths(text, &lp);
        let chars: Vec<char> = text.chars().collect();
        let at: String = found.iter().map(|(p, _)| chars[*p]).collect();
        assert_eq!(at, "(){}");
    }

    #[test]
    fn template_strings_go_on_over_lines() {
        let lp = lang_pairs("javascript.js");
        let text = "x = `(\n)` + (1)";
        let found = depths(text, &lp);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1, Some(0));
    }

    #[test]
    fn the_cache_follows_edits() {
        let lp = lang_pairs("cpp");
        let mut doc = Document::from_bytes(b"{\n{\n}\n}");
        let mut r = Rainbow::default();
        let depth = |r: &mut Rainbow, doc: &Document| r.lines(doc, &lp, 2, 3).unwrap()[0][0].depth;
        assert_eq!(depth(&mut r, &doc), Some(1));
        doc.set_caret(0, false);
        doc.type_text("(");
        assert_eq!(depth(&mut r, &doc), Some(2));
    }

    #[test]
    fn a_long_way_is_scanned_over_several_frames() {
        let lp = lang_pairs("cpp");
        let doc = Document::from_bytes("{ // (\r\n\"é\" [\r\n".repeat(50).as_bytes());
        let mut at_once = Rainbow::default();
        let all = at_once.lines(&doc, &lp, 98, 101).unwrap();
        // a brace and a bracket stay open in each pair of lines
        let one = |at, depth| {
            let depth = Some(depth);
            vec![Bracket { at, depth }]
        };
        assert_eq!(all, [one(0, 98), one(4, 99), vec![]]);
        let mut slow = Rainbow::default();
        let mut frames = 1;
        let got = loop {
            // a line a frame
            match slow.lines_within(&doc, &lp, 98, 101, std::time::Duration::ZERO) {
                Some(got) => break got,
                None => frames += 1,
            }
        };
        assert_eq!(got, all);
        assert!((2..=99).contains(&frames), "{frames}");
    }

    #[test]
    fn brackets_split_runs() {
        let p = |c: u8| Paint {
            color: Color32::from_gray(c),
            bold: c == 1,
            italic: false,
            underline: false,
        };
        let mut runs = vec![
            Run {
                start: 0,
                end: 4,
                paint: p(1),
            },
            Run {
                start: 6,
                end: 8,
                paint: p(2),
            },
        ];
        let colours = [Color32::RED, Color32::GREEN, Color32::BLUE];
        let brackets = [
            Bracket {
                at: 2,
                depth: Some(0),
            },
            Bracket {
                at: 5,
                depth: Some(1),
            },
            Bracket { at: 9, depth: None },
        ];
        paint(&mut runs, &brackets, &colours, Color32::WHITE);
        let spans: Vec<(usize, usize, Color32, bool)> = runs
            .iter()
            .map(|r| (r.start, r.end, r.paint.color, r.paint.bold))
            .collect();
        assert_eq!(
            spans,
            vec![
                (0, 2, Color32::from_gray(1), true),
                (2, 3, Color32::RED, true),
                (3, 4, Color32::from_gray(1), true),
                (5, 6, Color32::GREEN, false),
                (6, 8, Color32::from_gray(2), false),
                (9, 10, Color32::WHITE, false),
            ]
        );
    }
}
