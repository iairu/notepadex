//! Notepad++'s regular expressions are Boost's Perl syntax. The search
//! runs on fancy-regex, so this rewrites the Boost-only parts of a
//! pattern into fancy-regex syntax:
//!
//! - `\Q…\E` quoting, outside and inside `[…]`
//! - `\h` `\H` (horizontal space), `\v` `\V` (vertical space)
//! - `\l` `\u` `\L` `\U` (lower and upper case letters), `\X` (a grapheme)
//! - `\cX` (control character), `\0ooo` (octal), `\N{name}`
//! - `\g{n}` `\g{-n}` `\gn` `\g-n` `\g{name}` `\k{name}` back references
//! - `\Z` (end, before any trailing line breaks), `` \` `` and `\'`
//! - `[[:h:]]` `[[:v:]]` `[[:d:]]` `[[:l:]]` `[[:s:]]` `[[:u:]]` `[[:w:]]`
//!   `[[:unicode:]]`, and the POSIX classes on all of Unicode
//! - `[[=a=]]` equivalence classes and `[[.space.]]` collating elements
//! - a `[` inside a set is a literal, not a nested set
//!
//! Possessive quantifiers, atomic groups, lookarounds, conditionals,
//! `\K`, `\R`, `\G`, `\A`, `\z`, `\<`, `\>` and named groups pass through:
//! fancy-regex has them already.

use unicode_normalization::UnicodeNormalization;

/// `\h`: Boost's horizontal space.
const HSPACE: &str = r"\t\x20\xA0\x{1680}\x{180E}\x{2000}-\x{200A}\x{202F}\x{205F}\x{3000}";
/// `\v`: Boost's vertical space.
const VSPACE: &str = r"\n\x0B\x0C\r\x{85}\x{2028}\x{2029}";
/// `\X`: one grapheme (a CRLF, or a char and its combining marks).
const GRAPHEME: &str = r"(?>\r\n|\P{M}\p{M}*|\p{M}+)";

/// The Boost pattern `re` in fancy-regex syntax.
pub fn translate(re: &str) -> Result<String, String> {
    let chars: Vec<char> = re.chars().collect();
    let mut out = String::with_capacity(re.len() + 8);
    // capturing groups opened so far, for the relative back references
    let mut groups = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => i = escape(&chars, i, &mut out, groups)?,
            '[' => i = set(&chars, i, &mut out)?,
            '(' => {
                if opens_capture(&chars[i + 1..]) {
                    groups += 1;
                }
                out.push('(');
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// Whether the text after a `(` makes it a capturing group.
fn opens_capture(rest: &[char]) -> bool {
    match rest {
        ['?', 'P', '<', ..] | ['?', '\'', ..] => true,
        ['?', '<', c, ..] => *c != '=' && *c != '!',
        ['*', ..] | ['?', ..] => false,
        _ => true,
    }
}

/// The escape at `chars[i]` (a backslash) outside a set. Returns the index
/// after it.
fn escape(chars: &[char], i: usize, out: &mut String, groups: usize) -> Result<usize, String> {
    let Some(&e) = chars.get(i + 1) else {
        return Err(crate::native_lang::ui("Trailing backslash").into_owned());
    };
    let next = i + 2;
    match e {
        'Q' => {
            let (text, after) = quoted(chars, next);
            out.push_str(&fancy_regex::escape(&text));
            return Ok(after);
        }
        // a lone \E ends nothing
        'E' => {}
        'h' => push_set(out, HSPACE, false),
        'H' => push_set(out, HSPACE, true),
        'v' => push_set(out, VSPACE, false),
        'V' => push_set(out, VSPACE, true),
        'l' => out.push_str(r"\p{Ll}"),
        'u' => out.push_str(r"\p{Lu}"),
        'L' => out.push_str(r"\P{Ll}"),
        'U' => out.push_str(r"\P{Lu}"),
        'X' => out.push_str(GRAPHEME),
        'Z' => {
            out.push_str("(?=[");
            out.push_str(VSPACE);
            out.push_str(r"]*\z)");
        }
        '`' => out.push_str(r"\A"),
        '\'' => out.push_str(r"\z"),
        'g' => return backref(chars, next, out, groups),
        'k' if chars.get(next) == Some(&'{') => {
            let (name, after) = braced(chars, next).ok_or("Unterminated \\k{")?;
            out.push_str(&format!(r"\k<{name}>"));
            return Ok(after);
        }
        _ => {
            if let Some((ch, after)) = char_escape(chars, i)? {
                push_char(out, ch);
                return Ok(after);
            }
            out.push('\\');
            out.push(e);
        }
    }
    Ok(next)
}

/// The escapes that stand for one char, the same in and outside a set:
/// `\cX`, `\0ooo`, `\N{name}`. `None` for any other escape.
fn char_escape(chars: &[char], i: usize) -> Result<Option<(char, usize)>, String> {
    let next = i + 2;
    Ok(match chars.get(i + 1) {
        Some('c') => {
            let x = chars
                .get(next)
                .ok_or("Missing control character after \\c")?;
            Some((char::from((*x as u32 as u8) & 0x1F), next + 1))
        }
        Some('0') => {
            let mut v = 0u32;
            let mut j = next;
            while j < next + 3 && chars.get(j).is_some_and(|c| ('0'..='7').contains(c)) {
                v = v * 8 + chars[j].to_digit(8).unwrap_or(0);
                j += 1;
            }
            Some((char::from_u32(v).unwrap_or('\0'), j))
        }
        Some('N') if chars.get(next) == Some(&'{') => {
            let (name, after) = braced(chars, next).ok_or("Unterminated \\N{")?;
            let ch = collating(&name).ok_or_else(|| format!("Unknown character name: {name}"))?;
            Some((ch, after))
        }
        _ => None,
    })
}

/// `\g` back references: `\g1`, `\g-1`, `\g{1}`, `\g{-1}`, `\g{name}`.
/// `at` is the index after the `g`.
fn backref(chars: &[char], at: usize, out: &mut String, groups: usize) -> Result<usize, String> {
    let (spec, after) = if chars.get(at) == Some(&'{') {
        braced(chars, at).ok_or("Unterminated \\g{")?
    } else {
        let mut j = at;
        if chars.get(j) == Some(&'-') {
            j += 1;
        }
        while chars.get(j).is_some_and(char::is_ascii_digit) {
            j += 1;
        }
        (chars[at..j].iter().collect(), j)
    };
    if let Some(rel) = spec.strip_prefix('-') {
        let n: usize = rel
            .parse()
            .map_err(|_| format!("Invalid back reference: \\g{spec}"))?;
        if n == 0 || n > groups {
            return Err(format!("Invalid back reference: \\g{{{spec}}}"));
        }
        out.push_str(&format!(r"\k<{}>", groups + 1 - n));
    } else if spec.is_empty() {
        return Err("Invalid back reference: \\g".into());
    } else {
        out.push_str(&format!(r"\k<{spec}>"));
    }
    Ok(after)
}

/// The text of `{…}` at `chars[at]`, and the index after the `}`.
fn braced(chars: &[char], at: usize) -> Option<(String, usize)> {
    let end = chars[at..].iter().position(|&c| c == '}')? + at;
    Some((chars[at + 1..end].iter().collect(), end + 1))
}

/// The literal text of a `\Q` from `at` to its `\E` (or the end), and the
/// index after the `\E`.
fn quoted(chars: &[char], at: usize) -> (String, usize) {
    let mut j = at;
    while j < chars.len() {
        if chars[j] == '\\' && chars.get(j + 1) == Some(&'E') {
            return (chars[at..j].iter().collect(), j + 2);
        }
        j += 1;
    }
    (chars[at..].iter().collect(), chars.len())
}

fn push_set(out: &mut String, items: &str, negated: bool) {
    out.push('[');
    if negated {
        out.push('^');
    }
    out.push_str(items);
    out.push(']');
}

/// One char, escaped for anywhere in a pattern.
fn push_char(out: &mut String, c: char) {
    out.push_str(&format!(r"\x{{{:X}}}", c as u32));
}

/// The set at `chars[i]` (a `[`). Returns the index after its `]`.
fn set(chars: &[char], i: usize, out: &mut String) -> Result<usize, String> {
    let mut j = i + 1;
    out.push('[');
    if chars.get(j) == Some(&'^') {
        out.push('^');
        j += 1;
    }
    // a `]` first is a literal
    if chars.get(j) == Some(&']') {
        out.push_str(r"\]");
        j += 1;
    }
    loop {
        let Some(&c) = chars.get(j) else {
            return Err(crate::native_lang::ui("Unterminated [ set").into_owned());
        };
        match c {
            ']' => {
                out.push(']');
                return Ok(j + 1);
            }
            '[' if matches!(chars.get(j + 1), Some(':' | '=' | '.')) => {
                let kind = chars[j + 1];
                let end = (j + 2..chars.len().saturating_sub(1))
                    .find(|&k| chars[k] == kind && chars[k + 1] == ']')
                    .ok_or("Unterminated [: :], [= =] or [. .] in a set")?;
                let name: String = chars[j + 2..end].iter().collect();
                match kind {
                    ':' => posix_class(&name, out)?,
                    '=' => {
                        let ch = collating(&name)
                            .ok_or_else(|| format!("Unknown collating element: {name}"))?;
                        for e in equivalents(ch) {
                            push_char(out, e);
                        }
                    }
                    _ => {
                        let ch = collating(&name)
                            .ok_or_else(|| format!("Unknown collating element: {name}"))?;
                        push_char(out, ch);
                    }
                }
                j = end + 2;
            }
            // Boost: a literal; fancy-regex: a nested set or an operator
            '[' | '&' | '~' => {
                out.push('\\');
                out.push(c);
                j += 1;
            }
            '\\' => {
                let Some(&e) = chars.get(j + 1) else {
                    return Err(crate::native_lang::ui("Trailing backslash").into_owned());
                };
                match e {
                    'Q' => {
                        let (text, after) = quoted(chars, j + 2);
                        for ch in text.chars() {
                            push_char(out, ch);
                        }
                        j = after;
                        continue;
                    }
                    'E' => {}
                    'h' => out.push_str(HSPACE),
                    'v' => out.push_str(VSPACE),
                    'H' => push_set(out, HSPACE, true),
                    'V' => push_set(out, VSPACE, true),
                    'l' => out.push_str(r"\p{Ll}"),
                    'u' => out.push_str(r"\p{Lu}"),
                    'L' => out.push_str(r"\P{Ll}"),
                    'U' => out.push_str(r"\P{Lu}"),
                    // backspace, as in Boost
                    'b' => out.push_str(r"\x08"),
                    _ => {
                        if let Some((ch, after)) = char_escape(chars, j)? {
                            push_char(out, ch);
                            j = after;
                            continue;
                        }
                        out.push('\\');
                        out.push(e);
                    }
                }
                j += 2;
            }
            _ => {
                out.push(c);
                j += 1;
            }
        }
    }
}

/// `[:name:]` inside a set, `[:^name:]` negated. Boost's classes cover
/// all of Unicode, and it has one-letter names too.
fn posix_class(name: &str, out: &mut String) -> Result<(), String> {
    let (negated, name) = match name.strip_prefix('^') {
        Some(n) => (true, n),
        None => (false, name),
    };
    let items = match name {
        "alpha" => r"\p{Alphabetic}",
        "alnum" => r"\p{Alphabetic}\p{Nd}",
        "digit" | "d" => r"\p{Nd}",
        "lower" | "l" => r"\p{Ll}",
        "upper" | "u" => r"\p{Lu}",
        "space" | "s" => r"\s",
        "word" | "w" => r"\w",
        "punct" => r"\p{P}\p{S}",
        "cntrl" => r"\p{Cc}",
        "xdigit" => r"0-9A-Fa-f",
        "blank" | "h" => HSPACE,
        "v" => VSPACE,
        "unicode" => r"\x{100}-\x{10FFFF}",
        "graph" => r"^\s\p{Cc}\p{Cn}\p{Cs}",
        "print" => r"^\p{Cc}\p{Cn}\p{Cs}\n\x0B\x0C\r\x{85}\x{2028}\x{2029}",
        _ => return Err(format!("Unknown character class: [:{name}:]")),
    };
    // a nested set where negation is needed
    if let Some(inverse) = items.strip_prefix('^') {
        push_set(out, inverse, !negated);
    } else if negated {
        push_set(out, items, true);
    } else {
        out.push_str(items);
    }
    Ok(())
}

/// A collating element: one char (`a`), or a POSIX name (`space`,
/// `hyphen`, `NUL`…).
fn collating(name: &str) -> Option<char> {
    let mut it = name.chars();
    if let (Some(c), None) = (it.next(), it.clone().next()) {
        return Some(c);
    }
    const CONTROLS: [&str; 32] = [
        "NUL",
        "SOH",
        "STX",
        "ETX",
        "EOT",
        "ENQ",
        "ACK",
        "alert",
        "backspace",
        "tab",
        "newline",
        "vertical-tab",
        "form-feed",
        "carriage-return",
        "SO",
        "SI",
        "DLE",
        "DC1",
        "DC2",
        "DC3",
        "DC4",
        "NAK",
        "SYN",
        "ETB",
        "CAN",
        "EM",
        "SUB",
        "ESC",
        "IS4",
        "IS3",
        "IS2",
        "IS1",
    ];
    if let Some(n) = CONTROLS.iter().position(|&c| c == name) {
        return char::from_u32(n as u32);
    }
    let named = [
        ("BEL", '\x07'),
        ("BS", '\x08'),
        ("HT", '\t'),
        ("LF", '\n'),
        ("VT", '\x0B'),
        ("FF", '\x0C'),
        ("CR", '\r'),
        ("FS", '\x1C'),
        ("GS", '\x1D'),
        ("RS", '\x1E'),
        ("US", '\x1F'),
        ("space", ' '),
        ("exclamation-mark", '!'),
        ("quotation-mark", '"'),
        ("number-sign", '#'),
        ("dollar-sign", '$'),
        ("percent-sign", '%'),
        ("ampersand", '&'),
        ("apostrophe", '\''),
        ("left-parenthesis", '('),
        ("right-parenthesis", ')'),
        ("asterisk", '*'),
        ("plus-sign", '+'),
        ("comma", ','),
        ("hyphen", '-'),
        ("hyphen-minus", '-'),
        ("period", '.'),
        ("full-stop", '.'),
        ("slash", '/'),
        ("solidus", '/'),
        ("zero", '0'),
        ("one", '1'),
        ("two", '2'),
        ("three", '3'),
        ("four", '4'),
        ("five", '5'),
        ("six", '6'),
        ("seven", '7'),
        ("eight", '8'),
        ("nine", '9'),
        ("colon", ':'),
        ("semicolon", ';'),
        ("less-than-sign", '<'),
        ("equals-sign", '='),
        ("greater-than-sign", '>'),
        ("question-mark", '?'),
        ("commercial-at", '@'),
        ("left-square-bracket", '['),
        ("backslash", '\\'),
        ("reverse-solidus", '\\'),
        ("right-square-bracket", ']'),
        ("circumflex", '^'),
        ("circumflex-accent", '^'),
        ("underscore", '_'),
        ("low-line", '_'),
        ("grave-accent", '`'),
        ("left-brace", '{'),
        ("left-curly-bracket", '{'),
        ("vertical-line", '|'),
        ("right-brace", '}'),
        ("right-curly-bracket", '}'),
        ("tilde", '~'),
        ("DEL", '\x7F'),
    ];
    named.iter().find(|(n, _)| *n == name).map(|&(_, c)| c)
}

/// `[=c=]`: every char with the same base letter as `c`, whatever its
/// accents and case (the primary sort key), as Boost's collation has it.
fn equivalents(c: char) -> Vec<char> {
    let base = |ch: char| {
        ch.nfd()
            .next()
            .map(|b| b.to_lowercase().next().unwrap_or(b))
    };
    let Some(key) = base(c) else {
        return vec![c];
    };
    let mut out = vec![c];
    if !key.is_alphanumeric() {
        return out;
    }
    let latin = ('0'..='z')
        .chain('\u{C0}'..='\u{24F}')
        .chain('\u{1E00}'..='\u{1EFF}');
    let greek_cyrillic = ('\u{370}'..='\u{4FF}').chain('\u{1F00}'..='\u{1FFF}');
    for ch in latin.chain(greek_cyrillic) {
        if ch != c && base(ch) == Some(key) {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::translate;
    use fancy_regex::Regex;

    /// The matches of the Boost pattern `re` in `text`, as strings.
    fn m(re: &str, text: &str) -> Vec<String> {
        let re = Regex::new(&translate(re).unwrap()).unwrap();
        re.find_iter(text)
            .map(|m| m.unwrap().as_str().to_string())
            .collect()
    }

    #[test]
    fn quoting() {
        // the quantifier is on the last quoted char, as in Perl
        assert_eq!(m(r"\Qa.b*\E+", "a.b**xaxb"), ["a.b**"]);
        assert_eq!(m(r"x\Q(", "x(y"), ["x("]);
        assert_eq!(m(r"[\Q]-\E]+", "a]-]b-"), ["]-]", "-"]);
        assert_eq!(m(r"a\Eb", "ab"), ["ab"]);
    }

    #[test]
    fn possessive_and_atomic() {
        assert!(m(r"a++a", "aaa").is_empty());
        assert_eq!(m(r"a*+b", "aab"), ["aab"]);
        assert!(m(r"(?>a|ab)c", "abc").is_empty());
        assert_eq!(m(r"(?>ab|a)c", "abc"), ["abc"]);
    }

    #[test]
    fn spaces_and_letters() {
        assert_eq!(m(r"\h+", "a \t\u{A0}b"), [" \t\u{A0}"]);
        assert_eq!(m(r"\H+", "a b"), ["a", "b"]);
        assert_eq!(m(r"\v", "a\x0Bb\nc\rd\x0C"), ["\x0B", "\n", "\r", "\x0C"]);
        assert_eq!(m(r"\V+", "ab\ncd"), ["ab", "cd"]);
        assert_eq!(m(r"\u\l+", "Hello wORLD Éva"), ["Hello", "Éva"]);
        assert_eq!(m(r"\U+", "AbC"), ["b"]);
        assert_eq!(m(r"\L+", "AbC"), ["A", "C"]);
        assert_eq!(m(r"[\h\d]+", "a 1\t2b"), [" 1\t2"]);
        assert_eq!(m(r"\X", "e\u{301}a\r\n"), ["e\u{301}", "a", "\r\n"]);
    }

    #[test]
    fn escapes() {
        assert_eq!(m(r"\cA\cz", "\x01\x1A"), ["\x01\x1A"]);
        assert_eq!(m(r"\0101\0", "A\0"), ["A\0"]);
        assert_eq!(m(r"a\N{space}b", "a b"), ["a b"]);
        assert_eq!(m(r"\e\a", "\x1B\x07"), ["\x1B\x07"]);
        assert_eq!(m(r"\x{263A}", "\u{263A}"), ["\u{263A}"]);
        assert_eq!(m(r"[\b]", "a\x08"), ["\x08"]);
    }

    #[test]
    fn back_references() {
        assert_eq!(m(r"(a)(b)\g{1}\g2", "abab"), ["abab"]);
        assert_eq!(m(r"(a)(b)\g{-1}\g-2", "abba"), ["abba"]);
        assert_eq!(m(r"(?<x>a)(?:b)\g{x}\k{x}", "abaa"), ["abaa"]);
        assert_eq!(m(r"(?<x>a)(?<=a)(b)\g{-1}", "abb"), ["abb"]);
        assert!(translate(r"\g{-1}").is_err());
    }

    #[test]
    fn anchors() {
        assert_eq!(m(r"a\Z", "a\r\n\n"), ["a"]);
        assert!(m(r"a\Z", "a\nb").is_empty());
        assert_eq!(m(r"\`a", "aa"), ["a"]);
        assert_eq!(m(r"a\'", "aa"), ["a"]);
        assert_eq!(m(r"\<\w+\>", "ab cd"), ["ab", "cd"]);
        assert_eq!(m(r"a\Kb", "ab"), ["b"]);
    }

    #[test]
    fn sets() {
        assert_eq!(m(r"[[:alpha:]]+", "éa1"), ["éa"]);
        assert_eq!(m(r"[[:h:][:d:]]+", "x 1y"), [" 1"]);
        assert_eq!(m(r"[[:^digit:]]+", "a1b"), ["a", "b"]);
        assert_eq!(m(r"[[:unicode:]]", "aé€"), ["\u{20AC}"]);
        assert_eq!(m(r"[[:graph:]]+", "a b"), ["a", "b"]);
        assert_eq!(m(r"[[=e=]]+", "xeéÈëx"), ["eéÈë"]);
        assert_eq!(m(r"[[.space.][.hyphen.]]+", "a- b"), ["- "]);
        assert_eq!(m(r"[a[]+", "x[a"), ["[a"]);
        assert_eq!(m(r"[&~]+", "a&~"), ["&~"]);
        assert_eq!(m(r"[]a]+", "]a"), ["]a"]);
        assert!(translate("[[:nope:]]").is_err());
    }
}
