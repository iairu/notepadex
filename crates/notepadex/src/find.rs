//! The search engine of the Find dialog: the Normal, Extended (\n, \r,
//! \t, \0, \\, \xFF, \d255, \o377, \b11111111, ￿) and Regular
//! expression modes, "Match whole word only", "Match case", ". matches
//! newline", "In selection", and the replacement text of each mode
//! ($1, \1, ${name} and the escapes in regular expression mode).

use crate::dialog::DialogState;
use fancy_regex::{Captures, Regex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Extended,
    Regex,
}

#[derive(Debug, Clone, Default, PartialEq)]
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
            Mode::Regex => self.text.clone(),
            Mode::Normal => fancy_regex::escape(&self.text).into_owned(),
            Mode::Extended => fancy_regex::escape(&expand_escapes(&self.text)).into_owned(),
        };
        let body = if self.whole_word {
            format!(r"(?<![\w]){body}(?![\w])")
        } else {
            body
        };
        let mut flags = String::from("(?m");
        if !self.match_case {
            flags.push('i');
        }
        if self.dot_newline && self.mode == Mode::Regex {
            flags.push('s');
        }
        flags.push(')');
        // `$` before a CRLF line break, as in Notepad++
        let body = if self.mode == Mode::Regex {
            crlf_dollar(&body)
        } else {
            body
        };
        Regex::new(&format!("{flags}{body}")).map_err(|e| e.to_string())
    }

    /// The replacement for a match of this query.
    pub fn replacement(&self, with: &str, caps: &Captures) -> String {
        match self.mode {
            Mode::Normal => with.to_string(),
            Mode::Extended => expand_escapes(with),
            Mode::Regex => regex_replacement(with, caps),
        }
    }
}

/// `$` outside character classes matches before a CRLF line break too.
fn crlf_dollar(re: &str) -> String {
    let mut out = String::new();
    let mut escaped = false;
    let mut class = false;
    for c in re.chars() {
        if escaped {
            out.push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '$' if !class => {
                out.push_str(r"(?=\r?$)");
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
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
fn regex_replacement(with: &str, caps: &Captures) -> String {
    let chars: Vec<char> = with.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let group = |n: usize| caps.get(n).map_or("", |m| m.as_str()).to_string();
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match (c, next) {
            ('$', Some('{')) => {
                if let Some(end) = chars[i + 2..].iter().position(|c| *c == '}') {
                    let name: String = chars[i + 2..i + 2 + end].iter().collect();
                    let text = match name.parse::<usize>() {
                        Ok(n) => group(n),
                        Err(_) => caps.name(&name).map_or("", |m| m.as_str()).to_string(),
                    };
                    out.push_str(&text);
                    i += 3 + end;
                    continue;
                }
                out.push(c);
            }
            ('$', Some('&')) => {
                out.push_str(&group(0));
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
            ('\\', Some(e)) => {
                let s = match e {
                    'n' => Some('\n'),
                    'r' => Some('\r'),
                    't' => Some('\t'),
                    '0' => Some('\0'),
                    '\\' => Some('\\'),
                    '$' => Some('$'),
                    _ => None,
                };
                if let Some(s) = s {
                    out.push(s);
                    i += 2;
                    continue;
                }
                out.push(c);
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

/// A match: byte range in the text searched.
pub type Found = (usize, usize);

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
        at = if m.end() > m.start() {
            m.end()
        } else {
            // past an empty match, to the next char
            match text[m.end()..].chars().next() {
                Some(c) => m.end() + c.len_utf8(),
                None => break,
            }
        };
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

/// Replaces every match of `q` in `text[lo..hi]` (char indices). Returns
/// the new text of that range and the number of replacements.
pub fn replace_in(
    q: &Query,
    with: &str,
    text: &str,
    lo: usize,
    hi: usize,
) -> Result<(String, usize), String> {
    let re = q.regex()?;
    let (blo, bhi) = (to_byte(text, lo), to_byte(text, hi));
    let mut out = String::new();
    let mut last = blo;
    let mut n = 0;
    for (a, b) in find_all(&re, text, blo, bhi) {
        out.push_str(&text[last..a]);
        if let Ok(Some(caps)) = re.captures_from_pos(text, a) {
            out.push_str(&q.replacement(with, &caps));
        }
        last = b;
        n += 1;
    }
    out.push_str(&text[last..bhi]);
    Ok((out, n))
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
}
