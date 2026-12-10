//! Preferences > Cloud & Link > Clickable Link Settings: URLs in the text
//! are underlined (or boxed when the pointer is over them) and open in the
//! browser on a double-click, found the way Notepad++ finds them
//! (`isUrl`, `scanToUrlStart`, `scanToUrlEnd` in Notepad_plus.cpp).

use std::sync::RwLock;

/// How links look, from the Enable / No underline / Enable fullbox mode
/// checkboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkStyle {
    #[default]
    Off,
    /// Underlined; underlined harder under the pointer.
    Underline,
    /// Plain until the pointer is over it, then underlined.
    NoUnderline,
    /// Underlined; a box around it under the pointer.
    UnderlineBox,
    /// Plain; a box around it under the pointer.
    NoUnderlineBox,
}

impl LinkStyle {
    pub fn underlined(self) -> bool {
        matches!(self, LinkStyle::Underline | LinkStyle::UnderlineBox)
    }
    pub fn boxed(self) -> bool {
        matches!(self, LinkStyle::UnderlineBox | LinkStyle::NoUnderlineBox)
    }
}

/// The schemes always recognised, then "URI customized schemes".
const BUILT_IN: &str = "ftp:// http:// https:// mailto: file://";

static SCHEMES: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Sets the customized schemes (space separated).
pub fn set_schemes(custom: &str) {
    let list: Vec<String> = BUILT_IN
        .split(' ')
        .chain(custom.split_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect();
    if let Ok(mut s) = SCHEMES.write() {
        if *s != list {
            *s = list;
        }
    }
}

/// The length of the listed scheme `text` starts with ("http://" is 7).
fn scheme_supported(text: &[char]) -> Option<usize> {
    let schemes = SCHEMES.read().map(|s| s.clone()).unwrap_or_default();
    let schemes = if schemes.is_empty() {
        BUILT_IN.split(' ').map(String::from).collect()
    } else {
        schemes
    };
    schemes.iter().find_map(|s| {
        let n = s.chars().count();
        (n <= text.len()
            && text[..n]
                .iter()
                .zip(s.chars())
                .all(|(a, b)| a.to_ascii_lowercase() == b))
        .then_some(n)
    })
}

fn scheme_start(c: char) -> bool {
    c.is_ascii_alphabetic()
}

fn scheme_delimiter(c: char) -> bool {
    !(c.is_ascii_alphanumeric() || c == '_')
}

fn text_char(c: char) -> bool {
    if c <= ' ' {
        return false;
    }
    !matches!(
        c,
        '\u{A0}' | '\u{2002}'
            ..='\u{200B}'
                | '\u{3000}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{FEFF}'
                | '"'
                | '#'
                | '<'
                | '>'
                | '{'
                | '}'
                | '?'
                | '\u{7F}'
    )
}

fn query_delimiter(c: char) -> bool {
    matches!(c, '&' | '+' | '=' | ';')
}

/// Where a URL could start at or after `start`: its distance, the length
/// of its scheme up to the colon, and of the listed scheme it matched.
fn scan_to_start(t: &[char], start: usize) -> Option<(usize, usize, usize)> {
    let mut p0 = None;
    for p in start..t.len() {
        match p0 {
            None => {
                if scheme_start(t[p]) && (p == 0 || scheme_delimiter(t[p - 1])) {
                    p0 = Some(p);
                }
            }
            Some(s) => {
                if t[p] == ':' {
                    if let Some(listed) = scheme_supported(&t[s..]) {
                        return Some((s - start, p - s + 1, listed));
                    }
                }
                if !scheme_start(t[p]) {
                    p0 = None;
                    // this character may start the next scheme
                    if scheme_start(t[p]) && scheme_delimiter(t[p - 1]) {
                        p0 = Some(p);
                    }
                }
            }
        }
    }
    None
}

/// The length of the rest of a URL from `start` (after its scheme).
fn scan_to_end(t: &[char], start: usize) -> usize {
    #[derive(PartialEq)]
    enum S {
        HostAndPath,
        Query,
        AfterDelimiter,
        Quotes(char),
        AfterQuotes,
        Fragment,
    }
    let mut s = S::HostAndPath;
    let mut p = start;
    while p < t.len() {
        let c = t[p];
        match s {
            S::HostAndPath => {
                if c == '?' {
                    s = S::Query;
                } else if c == '#' {
                    s = S::Fragment;
                } else if !text_char(c) {
                    return p - start;
                }
            }
            S::Query => {
                if c == '#' {
                    s = S::Fragment;
                } else if query_delimiter(c) {
                    s = S::AfterDelimiter;
                } else if !text_char(c) {
                    return p - start;
                }
            }
            S::AfterDelimiter => {
                s = match c {
                    '\'' | '"' | '`' => S::Quotes(c),
                    '(' => S::Quotes(')'),
                    '[' => S::Quotes(']'),
                    '{' => S::Quotes('}'),
                    _ if text_char(c) => S::Query,
                    _ => return p - start,
                };
            }
            S::Quotes(q) => {
                if c < ' ' {
                    return p - start;
                }
                if c == q {
                    s = S::AfterQuotes;
                }
            }
            S::AfterQuotes => {
                if query_delimiter(c) {
                    s = S::AfterDelimiter;
                } else {
                    return p - start;
                }
            }
            S::Fragment => {
                if c != '?' && !text_char(c) {
                    return p - start;
                }
            }
        }
        p += 1;
    }
    p - start
}

/// Drops one unwanted last character: punctuation, or a closing bracket
/// without its opening one.
fn drop_trailing(t: &[char], len: &mut usize) -> bool {
    if *len <= 1 {
        return false;
    }
    let l = *len - 1;
    if ".,:;?!#".contains(t[l]) {
        *len = l;
        return true;
    }
    for (close, open) in [(')', '('), (']', '[')] {
        if t[l] == close {
            let mut count = 0;
            for j in (0..l).rev() {
                if t[j] == close {
                    count += 1;
                }
                if t[j] == open {
                    if count > 0 {
                        count -= 1;
                    } else {
                        return false;
                    }
                }
            }
            if count != 0 {
                return false;
            }
            *len = l;
            return true;
        }
    }
    false
}

/// The URLs of a line, as char ranges.
pub fn find(line: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < line.len() {
        let Some((dist, scheme, listed)) = scan_to_start(line, at) else {
            break;
        };
        let start = at + dist;
        let rest = scan_to_end(line, start + scheme);
        if rest == 0 {
            at = start + scheme;
            continue;
        }
        let mut len = scheme + rest;
        // enclosed in apostrophes or grave accents
        if start > 0
            && matches!(line[start - 1], '\'' | '`')
            && line[start + len - 1] == line[start - 1]
        {
            len -= 1;
        }
        while drop_trailing(&line[start..], &mut len) {}
        // something after "http://" (Windows' InternetCrackUrl in Notepad++)
        if len > scheme.max(listed) {
            out.push((start, start + len));
        }
        at = start + scheme + rest;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(s: &str) -> Vec<String> {
        let c: Vec<char> = s.chars().collect();
        find(&c)
            .into_iter()
            .map(|(a, b)| c[a..b].iter().collect())
            .collect()
    }

    #[test]
    fn finds_urls_like_notepad_plus_plus() {
        set_schemes(crate::prefs::URI_SCHEMES);
        assert_eq!(
            urls("see https://example.com/a?b=1&c=2."),
            ["https://example.com/a?b=1&c=2"]
        );
        assert_eq!(
            urls("(http://x.org/wiki/A_(b)) and ftp://f.net"),
            ["http://x.org/wiki/A_(b)", "ftp://f.net"]
        );
        assert_eq!(
            urls("mailto:me@x.org, git://repo"),
            ["mailto:me@x.org", "git://repo"]
        );
        assert_eq!(urls("'https://q.com'"), ["https://q.com"]);
        assert_eq!(
            urls("nohttp://x.com xhttp: http:// plain"),
            Vec::<String>::new()
        );
        assert!(urls("myscheme://x").is_empty());
        set_schemes("myscheme://");
        assert_eq!(urls("myscheme://x"), ["myscheme://x"]);
        set_schemes(crate::prefs::URI_SCHEMES);
    }
}
