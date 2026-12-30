//! The search engine of the Find dialog: the Normal, Extended (\n, \r,
//! \t, \0, \\, \xFF, \d255, \o377, \b11111111, ￿) and Regular
//! expression modes, "Match whole word only", "Match case", ". matches
//! newline", "In selection", and the replacement text of each mode
//! ($1, \1, ${name} and the escapes in regular expression mode). The
//! Boost-only syntax of the patterns is rewritten by `boost_regex`.

use crate::dialog::DialogState;
use fancy_regex::{Captures, Regex};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    #[default]
    Normal,
    Extended,
    Regex,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Query {
    pub text: String,
    pub mode: Mode,
    pub match_case: bool,
    pub whole_word: bool,
    /// Regular expression: `.` matches line breaks too.
    pub dot_newline: bool,
}

impl Query {
    /// The query of the Find dialog.
    pub fn from_dialog(s: &DialogState) -> Query {
        let mode = match s.radio("IDNORMAL").as_str() {
            "IDEXTENDED" => Mode::Extended,
            "IDREGEXP" => Mode::Regex,
            _ => Mode::Normal,
        };
        Query {
            text: s.text("IDFINDWHAT").to_string(),
            mode,
            match_case: s.checked("IDMATCHCASE"),
            // Notepad++ greys "whole word" out for regular expressions
            whole_word: s.checked("IDWHOLEWORD") && mode != Mode::Regex,
            dot_newline: s.checked("IDREDOTMATCHNL"),
        }
    }

    /// A plain search (Search > Select and Find Next and the like).
    pub fn plain(text: &str, match_case: bool, whole_word: bool) -> Query {
        Query {
            text: text.to_string(),
            match_case,
            whole_word,
            ..Default::default()
        }
    }

    /// The pattern the search runs.
    pub fn regex(&self) -> Result<Regex, String> {
        let body = match self.mode {
            Mode::Regex => crate::boost_regex::translate(&self.text)?,
            Mode::Normal => fancy_regex::escape(&self.text).into_owned(),
            Mode::Extended => fancy_regex::escape(&expand_escapes(&self.text)).into_owned(),
        };
        let body = if self.whole_word {
            format!(r"(?<![\w]){body}(?![\w])")
        } else {
            body
        };
        // `R`: `^` and `$` at CRLF and CR line breaks too, and `.` matches
        // no `\r`, as in Notepad++
        let mut flags = String::from("(?mR");
        if !self.match_case {
            flags.push('i');
        }
        if self.dot_newline && self.mode == Mode::Regex {
            flags.push('s');
        }
        flags.push(')');
        Regex::new(&format!("{flags}{body}")).map_err(|e| e.to_string())
    }

    /// The replacement for a match of this query.
    pub fn replacement(&self, with: &str, caps: &Captures<'_, str>) -> String {
        match self.mode {
            Mode::Normal => with.to_string(),
            Mode::Extended => expand_escapes(with),
            Mode::Regex => regex_replacement(with, caps),
        }
    }
}

/// The escapes of the Extended mode.
pub fn expand_escapes(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let number = |i: usize, digits: usize, radix: u32| -> Option<(char, usize)> {
        let end = (i + digits).min(chars.len());
        let mut n = 0;
        let mut len = 0;
        for c in &chars[i..end] {
            match c.to_digit(radix) {
                Some(d) => {
                    n = n * radix + d;
                    len += 1;
                }
                None => break,
            }
        }
        (len > 0).then(|| char::from_u32(n).map(|c| (c, len)))?
    };
    while i < chars.len() {
        let c = chars[i];
        if c != '\\' || i + 1 >= chars.len() {
            out.push(c);
            i += 1;
            continue;
        }
        let e = chars[i + 1];
        let simple = match e {
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            '0' => Some('\0'),
            '\\' => Some('\\'),
            _ => None,
        };
        if let Some(c) = simple {
            out.push(c);
            i += 2;
            continue;
        }
        let parsed = match e {
            'x' => number(i + 2, 2, 16),
            'u' => number(i + 2, 4, 16),
            'd' => number(i + 2, 3, 10),
            'o' => number(i + 2, 3, 8),
            'b' => number(i + 2, 8, 2),
            _ => None,
        };
        match parsed {
            Some((c, len)) => {
                out.push(c);
                i += 2 + len;
            }
            None => {
                out.push('\\');
                i += 1;
            }
        }
    }
    out
}

/// A replacement in regular expression mode: `$1`, `\1`, `${name}`,
/// `$&`/`$0` and the escapes.
fn regex_replacement(with: &str, caps: &Captures<'_, str>) -> String {
    let chars: Vec<char> = with.chars().collect();
    let mut out = Cased::default();
    format_into(&chars, caps, &mut out);
    out.text
}

/// Boost's case changes in a replacement: `\U` and `\L` until `\E`, `\u`
/// and `\l` for the next character.
#[derive(Default)]
struct Cased {
    text: String,
    /// Some(true): upper case, Some(false): lower case.
    mode: Option<bool>,
    next: Option<bool>,
}

impl Cased {
    fn push(&mut self, c: char) {
        match self.next.take().or(self.mode) {
            Some(true) => self.text.extend(c.to_uppercase()),
            Some(false) => self.text.extend(c.to_lowercase()),
            None => self.text.push(c),
        }
    }

    fn push_str(&mut self, s: &str) {
        for c in s.chars() {
            self.push(c);
        }
    }
}

/// The end of a `(?n yes:no)` conditional starting at `chars[0]` (just
/// after the `(?n`): the index of its `:` (if any) and of its `)`.
fn conditional_parts(chars: &[char]) -> Option<(Option<usize>, usize)> {
    let mut depth = 0;
    let mut colon = None;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '(' if chars.get(i + 1) == Some(&'?') => depth += 1,
            ':' if depth == 0 && colon.is_none() => colon = Some(i),
            ')' if depth == 0 => return Some((colon, i)),
            ')' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Notepad++'s (Boost's) replacement format: `$1`, `\1`, `${name}`,
/// `$+{name}`, `$&`, `$$`, the escapes, case changes and `(?1yes:no)`
/// conditionals.
fn format_into(chars: &[char], caps: &Captures<'_, str>, out: &mut Cased) {
    let group = |n: usize| caps.get(n).map_or("", |m| m.as_str()).to_string();
    let named = |name: &str| match name.parse::<usize>() {
        Ok(n) => caps.get(n).map(|m| m.as_str().to_string()),
        Err(_) => caps.name(name).map(|m| m.as_str().to_string()),
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match (c, next) {
            ('$', Some('{')) | ('$', Some('+'))
                if {
                    let open = if next == Some('+') { i + 2 } else { i + 1 };
                    chars.get(open) == Some(&'{') && chars[open + 1..].contains(&'}')
                } =>
            {
                let open = if next == Some('+') { i + 2 } else { i + 1 };
                let end = open
                    + 1
                    + chars[open + 1..]
                        .iter()
                        .position(|c| *c == '}')
                        .unwrap_or(0);
                let name: String = chars[open + 1..end].iter().collect();
                out.push_str(&named(&name).unwrap_or_default());
                i = end + 1;
                continue;
            }
            ('$', Some('&')) => {
                out.push_str(&group(0));
                i += 2;
                continue;
            }
            ('$', Some('$')) => {
                out.push('$');
                i += 2;
                continue;
            }
            ('$' | '\\', Some(d)) if d.is_ascii_digit() => {
                let mut j = i + 1;
                let mut n = 0usize;
                while j < chars.len() && chars[j].is_ascii_digit() && j < i + 3 {
                    n = n * 10 + chars[j].to_digit(10).unwrap_or(0) as usize;
                    j += 1;
                }
                out.push_str(&group(n));
                i = j;
                continue;
            }
            // (?1yes:no), (?{name}yes:no)
            ('(', Some('?')) => {
                let at = i + 2;
                let (key, body) = if chars.get(at) == Some(&'{') {
                    match chars[at..].iter().position(|c| *c == '}') {
                        Some(e) => (
                            Some(chars[at + 1..at + e].iter().collect::<String>()),
                            at + e + 1,
                        ),
                        None => (None, at),
                    }
                } else {
                    let digits = chars[at..]
                        .iter()
                        .take_while(|c| c.is_ascii_digit())
                        .count();
                    (
                        (digits > 0).then(|| chars[at..at + digits].iter().collect()),
                        at + digits,
                    )
                };
                if let (Some(key), Some((colon, close))) = (key, conditional_parts(&chars[body..]))
                {
                    let matched = named(&key).is_some();
                    let (yes, no) = match colon {
                        Some(k) => (&chars[body..body + k], &chars[body + k + 1..body + close]),
                        None => (&chars[body..body + close], &chars[0..0]),
                    };
                    format_into(if matched { yes } else { no }, caps, out);
                    i = body + close + 1;
                    continue;
                }
                out.push(c);
            }
            ('\\', Some(e)) => {
                let s = match e {
                    'n' => Some('\n'),
                    'r' => Some('\r'),
                    't' => Some('\t'),
                    '0' => Some('\0'),
                    'a' => Some('\x07'),
                    'f' => Some('\x0C'),
                    'v' => Some('\x0B'),
                    'e' => Some('\x1B'),
                    '\\' | '$' | '(' | ')' | '?' | ':' => Some(e),
                    _ => None,
                };
                if let Some(s) = s {
                    out.push(s);
                    i += 2;
                    continue;
                }
                let case = match e {
                    'U' => Some((Some(true), None)),
                    'L' => Some((Some(false), None)),
                    'E' => Some((None, None)),
                    'u' => Some((out.mode, Some(true))),
                    'l' => Some((out.mode, Some(false))),
                    _ => None,
                };
                if let Some((mode, one)) = case {
                    out.mode = mode;
                    out.next = one;
                    i += 2;
                    continue;
                }
                // \x41, \x{263A}
                if e == 'x' {
                    let (digits, skip) = if chars.get(i + 2) == Some(&'{') {
                        let end = chars[i + 3..].iter().position(|c| *c == '}');
                        match end {
                            Some(e) => (chars[i + 3..i + 3 + e].iter().collect::<String>(), e + 4),
                            None => (String::new(), 0),
                        }
                    } else {
                        let d: String = chars[i + 2..]
                            .iter()
                            .take(2)
                            .take_while(|c| c.is_ascii_hexdigit())
                            .collect();
                        let n = d.chars().count();
                        (d, n + 2)
                    };
                    if let Some(ch) = u32::from_str_radix(&digits, 16)
                        .ok()
                        .and_then(char::from_u32)
                    {
                        out.push(ch);
                        i += skip;
                        continue;
                    }
                }
                out.push(c);
            }
            _ => out.push(c),
        }
        i += 1;
    }
}

/// A match: byte range in the text searched.
pub type Found = (usize, usize);

/// Where the search goes on after match `m`; None at the end of `text`.
pub fn after_match(text: &str, m: Found) -> Option<usize> {
    if m.1 > m.0 {
        return Some(m.1);
    }
    // past an empty match, to the next char
    let c = text[m.1..].chars().next()?;
    Some(m.1 + c.len_utf8())
}

/// Every match of `re` in `text[lo..hi]` (byte offsets), empty ones too
/// (a regular expression like `^`).
pub fn find_all(re: &Regex, text: &str, lo: usize, hi: usize) -> Vec<Found> {
    let mut out = Vec::new();
    let mut at = lo;
    while at <= hi {
        let Ok(Some(m)) = re.find_from_pos(text, at) else {
            break;
        };
        if m.end() > hi {
            break;
        }
        out.push((m.start(), m.end()));
        match after_match(text, (m.start(), m.end())) {
            Some(next) => at = next,
            None => break,
        }
    }
    out
}

/// Byte offsets to char indices, for sorted offsets.
pub fn to_chars(text: &str, offsets: &[usize]) -> Vec<usize> {
    let mut out = Vec::with_capacity(offsets.len());
    let mut chars = 0;
    let mut byte = 0;
    let mut iter = text.char_indices().peekable();
    for &o in offsets {
        while byte < o {
            match iter.next() {
                Some((_, c)) => {
                    byte += c.len_utf8();
                    chars += 1;
                }
                None => break,
            }
        }
        out.push(chars);
    }
    out
}

/// Char index to byte offset.
pub fn to_byte(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(b, _)| b)
}

/// Matches of `q` in `text` between char indices `lo..hi`, as char ranges.
pub fn find_chars(
    q: &Query,
    text: &str,
    lo: usize,
    hi: usize,
) -> Result<Vec<(usize, usize)>, String> {
    let re = q.regex()?;
    let (blo, bhi) = (to_byte(text, lo), to_byte(text, hi));
    let found = find_all(&re, text, blo, bhi);
    let mut offsets: Vec<usize> = found.iter().flat_map(|(a, b)| [*a, *b]).collect();
    // to_chars wants them sorted; matches are, and each ends after it starts
    offsets.sort_unstable();
    let chars = to_chars(text, &offsets);
    let map: std::collections::HashMap<usize, usize> = offsets.iter().copied().zip(chars).collect();
    Ok(found.iter().map(|(a, b)| (map[a], map[b])).collect())
}

/// What Replace All puts in for every match of `q` in `text` between the
/// bytes `lo..hi`: byte ranges, in order, and what comes there. The text is
/// gone through once.
pub fn replacements(
    q: &Query,
    with: &str,
    text: &str,
    lo: usize,
    hi: usize,
) -> Result<Vec<(Range<usize>, String)>, String> {
    let re = q.regex()?;
    let same = match q.mode {
        Mode::Normal => with.to_string(),
        Mode::Extended => expand_escapes(with),
        Mode::Regex => {
            let mut out = Vec::new();
            let mut at = Some(lo);
            while let Some(from) = at.filter(|at| *at <= hi) {
                let Ok(Some(caps)) = re.captures_from_pos(text, from) else {
                    break;
                };
                let Some(m) = caps.get(0).filter(|m| m.end() <= hi) else {
                    break;
                };
                out.push((m.start()..m.end(), q.replacement(with, &caps)));
                at = after_match(text, (m.start(), m.end()));
            }
            return Ok(out);
        }
    };
    let found = find_all(&re, text, lo, hi).into_iter();
    Ok(found.map(|(a, b)| (a..b, same.clone())).collect())
}

/// The replacement of the match at char range `a..b` of `text`, when the
/// query matches exactly there.
pub fn replacement_at(q: &Query, with: &str, text: &str, a: usize, b: usize) -> Option<String> {
    let re = q.regex().ok()?;
    let (ba, bb) = (to_byte(text, a), to_byte(text, b));
    let caps = re.captures_from_pos(text, ba).ok()??;
    let m = caps.get(0)?;
    (m.start() == ba && m.end() == bb).then(|| q.replacement(with, &caps))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str, mode: Mode) -> Query {
        Query {
            text: text.into(),
            mode,
            ..Default::default()
        }
    }

    /// The text of chars `lo..hi` after Replace All, and the number of
    /// replacements.
    fn replace_in(
        q: &Query,
        with: &str,
        text: &str,
        lo: usize,
        hi: usize,
    ) -> Result<(String, usize), String> {
        let (from, to) = (to_byte(text, lo), to_byte(text, hi));
        let edits = super::replacements(q, with, text, from, to)?;
        // a plain text is replaced piece by piece in a document
        let whole = nex_core::SearchText::new(&nex_core::Document::from_text(text));
        let finder = crate::quick_find::Finder::new(q)?;
        let same = finder.replacements(q, with, &whole, from, to, &Default::default())?;
        assert_eq!(same, edits);
        let mut out = String::new();
        let mut last = to_byte(text, lo);
        for (r, new) in &edits {
            out.push_str(&text[last..r.start]);
            out.push_str(new);
            last = r.end;
        }
        out.push_str(&text[last..to_byte(text, hi)]);
        Ok((out, edits.len()))
    }

    #[test]
    fn modes() {
        let text = "one two\r\nTwo.three\ttwo";
        assert_eq!(
            find_chars(&q("two", Mode::Normal), text, 0, 22)
                .unwrap()
                .len(),
            3
        );
        let mut case = q("two", Mode::Normal);
        case.match_case = true;
        assert_eq!(find_chars(&case, text, 0, 22).unwrap(), [(4, 7), (19, 22)]);
        assert_eq!(
            find_chars(&q(".", Mode::Normal), text, 0, 22).unwrap(),
            [(12, 13)]
        );
        assert_eq!(
            find_chars(&q(r"\t", Mode::Extended), text, 0, 22).unwrap(),
            [(18, 19)]
        );
        assert_eq!(
            find_chars(&q(r"\r\n", Mode::Extended), text, 0, 22).unwrap(),
            [(7, 9)]
        );
        assert_eq!(
            find_chars(&q(r"t\w+", Mode::Regex), text, 0, 22)
                .unwrap()
                .len(),
            4
        );
        // `$` before CRLF
        assert_eq!(
            find_chars(&q(r"two$", Mode::Regex), text, 0, 22).unwrap(),
            [(4, 7), (19, 22)]
        );
        // `.` stops at a CR, `$` comes before a lone CR too
        assert_eq!(
            find_chars(&q(r"o.*$", Mode::Regex), "foo\r\nbo\rx", 0, 10).unwrap(),
            [(1, 3), (6, 7)]
        );
        // Boost-only syntax
        assert_eq!(
            find_chars(&q(r"\Qtwo.\E\h*", Mode::Regex), text, 0, 22).unwrap(),
            [(9, 13)]
        );
        let mut word = q("tw", Mode::Normal);
        word.whole_word = true;
        assert!(find_chars(&word, text, 0, 22).unwrap().is_empty());
    }

    #[test]
    fn replacements() {
        let r = q(r"(\w+)=(\w+)", Mode::Regex);
        assert_eq!(
            replace_in(&r, r"$2=\1", "a=b c=d", 0, 7).unwrap(),
            ("b=a d=c".to_string(), 2)
        );
        assert_eq!(replace_in(&r, r"${1}\n", "a=b", 0, 3).unwrap().0, "a\n");
        assert_eq!(expand_escapes(r"a\x41é\d065\o101\b01000001\\"), "aAéAAA\\");
        let e = q(r"\t", Mode::Extended);
        assert_eq!(replace_in(&e, r"\n", "a\tb", 0, 3).unwrap().0, "a\nb");
        // empty matches
        let caret = q("^", Mode::Regex);
        assert_eq!(
            replace_in(&caret, "> ", "a\nb", 0, 3).unwrap().0,
            "> a\n> b"
        );
        assert_eq!(
            replacement_at(&r, "$2", "x a=b", 2, 5),
            Some("b".to_string())
        );
    }

    #[test]
    fn replacements_see_the_text_around_them() {
        let r = |find: &str, with: &str, text: &str, lo, hi| {
            replace_in(&q(find, Mode::Regex), with, text, lo, hi).unwrap()
        };
        assert_eq!(r("(?<=a)b(?=c)", "x", "abc bc ab", 0, 9).0, "axc bc ab");
        assert_eq!(r(r"foo\Kbar", "x", "foobar bar", 0, 10).0, "foox bar");
        // only in the range, and matches that reach out of it stay
        assert_eq!(r("é+", "e", "éé é éé", 1, 6), ("e e é".into(), 2));
        // empty matches, side by side with others and at the end
        assert_eq!(r("b*", "-", "abbé", 0, 4), ("-a--é-".into(), 4));
        let mut word = q("tw", Mode::Normal);
        word.whole_word = true;
        assert_eq!(
            replace_in(&word, "$0", "tw two TW", 0, 9).unwrap(),
            ("$0 two $0".into(), 2)
        );
    }

    #[test]
    fn boost_case_changes_and_conditionals() {
        let words = q(r"(\w+) (\w+)", Mode::Regex);
        let r = |with: &str, text: &str| replace_in(&words, with, text, 0, text.len()).unwrap().0;
        assert_eq!(r(r"\U$1\E $2", "hello world"), "HELLO world");
        assert_eq!(r(r"\L$0", "HeLLo WORLD"), "hello world");
        assert_eq!(r(r"\u$1 \u$2", "hello world"), "Hello World");
        assert_eq!(r(r"\U$1 \l$2", "hello World"), "HELLO wORLD");
        assert_eq!(r(r"\L\u$2, $1", "JOHN SMITH"), "Smith, john");
        assert_eq!(r(r"\x41\x{263A}\(\)$$", "a b"), "A\u{263A}()$");
        // (?n yes:no) on whether a group matched
        let opt = q(r"(a)?b(?<c>c)?", Mode::Regex);
        let o = |with: &str, text: &str| replace_in(&opt, with, text, 0, text.len()).unwrap().0;
        assert_eq!(o("(?1A:no-a)", "ab"), "A");
        assert_eq!(o("(?1A:no-a)", "b"), "no-a");
        assert_eq!(o("(?{c}[$+{c}])", "bc"), "[c]");
        assert_eq!(o("(?{c}[$+{c}])x", "b"), "x");
        assert_eq!(o(r"(?1\U$1:(?{c}C:none))", "b"), "none");
        assert_eq!(o(r"(?1\U$1:(?{c}C:none))", "ab"), "A");
        // plain parentheses stay
        assert_eq!(o("($0)", "ab"), "(ab)");
    }
}
