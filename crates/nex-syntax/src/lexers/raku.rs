//! LexRaku.
//!
//! Raku works in characters, not bytes: the helpers here decode UTF-8.
//! Lexilla scans ahead to the end of the range it is asked to lex; here
//! that is the end of the text. Lexilla starts again before any string,
//! regex or here-doc it would start inside; this port records no
//! checkpoints inside those (`Sc::hold`), and keeps the few words that
//! carry from line to line in `Sc::user`.

use super::sce::*;
use super::*;

const NUM_BINARY: u8 = 1;
const NUM_OCTAL: u8 = 2;
const NUM_FLOAT_EXP: u8 = 3;
const NUM_HEX: u8 = 4;
const NUM_DECIMAL: u8 = 5;
const NUM_VERSION: u8 = 8;

const TYPE_REGEX_NORM: i32 = 0;
const TYPE_REGEX_S: i32 = 1;
const TYPE_REGEX_M: i32 = 2;
const TYPE_REGEX_Y: i32 = 3;
const TYPE_REGEX: i32 = 4;
const TYPE_REGEX_RX: i32 = 5;
const TYPE_REGEX_TR: i32 = 6;
const TYPE_QLANG: i32 = 7;
const TYPE_STR_WQ: i32 = 8;
const TYPE_STR_Q: i32 = 9;
const TYPE_STR_QX: i32 = 10;
const TYPE_STR_QW: i32 = 11;
const TYPE_STR_QQ: i32 = 12;
const TYPE_STR_QQX: i32 = 13;
const TYPE_STR_QQW: i32 = 14;
const TYPE_STR_QQWW: i32 = 15;

fn cont(b: u8) -> bool {
    (0x80..0xC0).contains(&b)
}

/// The character at byte `i` and its length in bytes (0 past the end).
fn dec(t: &[u8], i: usize) -> (u32, usize) {
    let Some(&b) = t.get(i) else {
        return (0, 1);
    };
    let (len, init) = match b {
        0..=0x7F => return (b as u32, 1),
        0xC0..=0xDF => (2, (b & 0x1F) as u32),
        0xE0..=0xEF => (3, (b & 0x0F) as u32),
        0xF0..=0xF7 => (4, (b & 0x07) as u32),
        _ => return (b as u32, 1),
    };
    let mut c = init;
    for k in 1..len {
        match t.get(i + k) {
            Some(&n) if cont(n) => c = (c << 6) | (n & 0x3F) as u32,
            _ => return (b as u32, 1),
        }
    }
    (c, len)
}

/// Byte position `n` characters from `pos` (None before the start).
fn step(t: &[u8], pos: usize, n: isize) -> Option<usize> {
    let mut i = pos;
    if n >= 0 {
        for _ in 0..n {
            if i >= t.len() {
                return Some(t.len() + 1);
            }
            i += dec(t, i).1;
        }
    } else {
        for _ in 0..-n {
            if i == 0 {
                return None;
            }
            i -= 1;
            while i > 0 && cont(t[i]) {
                i -= 1;
            }
        }
    }
    Some(i)
}

/// `GetRelativeCharacter`.
fn rc(sc: &Sc, n: isize) -> u32 {
    step(sc.text, sc.pos, n).map_or(0, |i| dec(sc.text, i).0)
}

fn ch(sc: &Sc) -> u32 {
    dec(sc.text, sc.pos).0
}

fn is_newline(c: u32) -> bool {
    c == '\r' as u32 || c == '\n' as u32
}

fn is_whitespace(c: u32) -> bool {
    c == ' ' as u32 || c == '\t' as u32 || is_newline(c)
}

fn ascii(c: u32) -> u8 {
    if c < 0x80 {
        c as u8
    } else {
        0
    }
}

fn alnum(c: u32) -> bool {
    ascii(c).is_ascii_alphanumeric()
}

fn word_char(c: u32, numbers: bool) -> bool {
    if c > 0x7F {
        return char::from_u32(c).is_some_and(char::is_alphabetic);
    }
    let b = c as u8;
    (numbers && b.is_ascii_digit()) || b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn word_start(c: u32) -> bool {
    c != '-' as u32 && word_char(c, false)
}

fn number_char(c: u32, base: u32) -> bool {
    if c > 0x7F {
        return char::from_u32(c).is_some_and(char::is_numeric);
    }
    char::from_u32(c).is_some_and(|c| c.is_digit(base))
}

fn operator_char(c: u32) -> bool {
    if c > 0x7F {
        return matches!(
            c,
            0x2208 | 0x2209 | 0x220B | 0x220C | 0x2216 | 0x2229 | 0x222A | 0x2282
                ..=0x2289 | 0x228D | 0x228E | 0x2296
        );
    }
    b"^&\\()-+=|{}[]:;<>,?!.~".contains(&(c as u8))
}

fn sigil(c: u32) -> bool {
    b"$&%@".contains(&ascii(c)) && c != 0
}

fn twigil(c: u32) -> bool {
    b"!*.:<=?^~".contains(&ascii(c)) && c != 0
}

fn special_var(c: u32) -> bool {
    b"_/!".contains(&ascii(c)) && c != 0
}

fn set_word(c: u32) -> bool {
    let b = ascii(c);
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || c >= 0x80
}

/// `GetBracketCloseChar`, with the common Unicode openers.
fn bracket_close(c: u32) -> u32 {
    match c {
        // Sm
        0x3C => 0x3E,
        0x2208 => 0x220B,
        0x2209 => 0x220C,
        0x220A => 0x220D,
        0x2215 => 0x29F5,
        0x2243 => 0x22CD,
        0x2298 => 0x29B8,
        0x22A6 => 0x2ADE,
        0x22A8 => 0x2AE4,
        0x22A9 => 0x2AE3,
        0x22AB => 0x2AE5,
        0x22F2 => 0x22FA,
        0x22F3 => 0x22FB,
        0x22F4 => 0x22FC,
        0x22F6 => 0x22FD,
        0x22F7 => 0x22FE,
        0xFF1C => 0xFF1E,
        // Ps with closers not next to them
        0x5B => 0x5D,
        0x7B => 0x7D,
        0x298D => 0x2990,
        0x298F => 0x298E,
        0xFF3B => 0xFF3D,
        0xFF5B => 0xFF5D,
        // Ps and Pi
        0x28 | 0xAB | 0x2018 | 0x201B | 0x201C | 0x201F | 0x2039 | 0x2045 | 0x207D | 0x208D
        | 0x2308 | 0x230A | 0x2329 | 0x27C5 | 0x29D8 | 0x29DA | 0x29FC | 0xFE59 | 0xFE5B
        | 0xFE5D | 0xFF08 | 0xFF5F | 0xFF62 => c + 1,
        0x2768..=0x2775 | 0x27E6..=0x27EF | 0x3008..=0x3011 | 0x3014..=0x301B
            if c.is_multiple_of(2) =>
        {
            c + 1
        }
        0x2983..=0x2998 if c % 2 == 1 => c + 1,
        _ => 0,
    }
}

#[derive(Default, Clone, Copy)]
struct Delim {
    opener: u32,
    closer: [u32; 2],
    interpol: bool,
    count: usize,
}

impl Delim {
    fn is_closer(&self, c: u32) -> bool {
        c == self.closer[0] || c == self.closer[1]
    }
}

fn quote_opener(c: u32, dp: &mut Delim) -> bool {
    dp.closer = [0, 0];
    dp.interpol = true;
    match c {
        0x27 => {
            dp.closer[0] = 0x27;
            dp.interpol = false;
        }
        0x22 => dp.closer[0] = 0x22,
        0x2018 => {
            dp.closer[0] = 0x2019;
            dp.interpol = false;
        }
        0x201C => dp.closer[0] = 0x201D,
        0x201D => dp.closer[0] = 0x201C,
        0x201E => dp.closer = [0x201C, 0x201D],
        0xFF62 => {
            dp.closer[0] = 0xFF63;
            dp.interpol = false;
        }
        _ => return false,
    }
    dp.opener = c;
    dp.count = 1;
    true
}

fn valid_adjacent(c: u32) -> bool {
    !(alnum(c) || matches!(ascii(c), b'_' | b'(' | b')' | b'\''))
}

fn valid_precede(c: u32) -> bool {
    !(alnum(c) || c == '_' as u32)
}

fn valid_ident_precede(c: u32) -> bool {
    !(alnum(c) || matches!(ascii(c), b'_' | b'@' | b'$' | b'%'))
}

fn valid_delimiter(c: u32) -> bool {
    !(alnum(c) || c == ':' as u32)
}

fn delimiter_close(c: u32) -> u32 {
    let end = bracket_close(c);
    if end == 0 && valid_delimiter(c) {
        c
    } else {
        end
    }
}

/// Characters from here to the end of the text.
fn chars_to_end(sc: &Sc) -> usize {
    String::from_utf8_lossy(&sc.text[sc.pos.min(sc.len())..])
        .chars()
        .count()
}

/// The characters from here (a few before), for scanning ahead.
struct Scan<'a> {
    t: &'a [u8],
    i: usize,
}

impl Scan<'_> {
    fn new<'a>(sc: &'a Sc) -> Scan<'a> {
        Scan {
            t: sc.text,
            i: sc.pos,
        }
    }
}

impl Iterator for Scan<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.i >= self.t.len() {
            return None;
        }
        let (c, n) = dec(self.t, self.i);
        self.i += n;
        Some(c)
    }
}

/// `MatchCharInRange`: whether `want` comes later (not right after a
/// backslash before here; Lexilla only checks the character before the
/// start).
fn match_char_in_range(sc: &Sc, want: u32) -> bool {
    let prev = rc(sc, -1);
    prev != '\\' as u32 && Scan::new(sc).skip(1).any(|c| c == want)
}

fn prev_non_whitespace(sc: &Sc) -> u32 {
    let mut i = sc.pos;
    while i > 0 {
        i -= 1;
        while i > 0 && cont(sc.text[i]) {
            i -= 1;
        }
        let c = dec(sc.text, i).0;
        if !is_whitespace(c) {
            return c;
        }
    }
    0
}

fn qlang_start(sc: &Sc, kind: &mut i32) -> bool {
    let (c, n, n2, n3) = (ch(sc), rc(sc, 1), rc(sc, 2), rc(sc, 3));
    *kind = -1;
    if valid_precede(rc(sc, -1)) {
        if c == 'Q' as u32 && valid_adjacent(n) {
            *kind = TYPE_QLANG;
        } else if c == 'q' as u32 {
            *kind = match ascii(n) {
                b'x' => TYPE_STR_QX,
                b'w' => TYPE_STR_QW,
                b'q' => match ascii(n2) {
                    b'x' => TYPE_STR_QQX,
                    b'w' if n3 == 'w' as u32 => TYPE_STR_QQWW,
                    b'w' => TYPE_STR_QQW,
                    _ => TYPE_STR_QQ,
                },
                _ => TYPE_STR_Q,
            };
        } else if c == '<' as u32 && match_char_in_range(sc, '>' as u32) {
            *kind = TYPE_STR_WQ;
        }
    }
    *kind >= 0
}

fn regex_start(sc: &Sc, kind: &mut i32) -> bool {
    let n = rc(sc, 1);
    let adj = valid_adjacent(n);
    *kind = -1;
    if valid_precede(rc(sc, -1)) {
        match ascii(ch(sc)) {
            b'r' if n == 'x' as u32 => *kind = TYPE_REGEX_RX,
            b't' | b'T' if matches!(ascii(n), b'r' | b'R') => *kind = TYPE_REGEX_TR,
            b'm' if adj => *kind = TYPE_REGEX_M,
            b's' | b'S' if adj => *kind = TYPE_REGEX_S,
            b'y' if adj => *kind = TYPE_REGEX_Y,
            b'/' if operator_char(prev_non_whitespace(sc)) && prev_non_whitespace(sc) < 0x80 => {
                *kind = TYPE_REGEX_NORM
            }
            _ => {}
        }
    }
    *kind >= 0
}

fn repeat_count(sc: &Sc, want: u32) -> usize {
    Scan::new(sc).take_while(|&c| c == want).count()
}

/// `LengthToDelimiter`, in characters.
fn length_to_delimiter(sc: &Sc, dp: &Delim, no_trailing: bool) -> Option<usize> {
    let (mut open, mut close) = (0usize, 0usize);
    let mut escape = false;
    let opener = if dp.opener == dp.closer[0] {
        0
    } else {
        dp.opener
    };
    let mut prev = rc(sc, -1);
    let mut it = Scan::new(sc).peekable();
    let mut len = 0;
    while let Some(c) = it.next() {
        let next = it.peek().copied().unwrap_or(0);
        if open == 0 && close == dp.count {
            return Some(len);
        } else if escape {
            escape = false;
        } else if c == '\\' as u32 {
            escape = true;
        } else if c == opener {
            open += 1;
        } else if dp.is_closer(c) {
            if open > 0 {
                open -= 1;
            } else if dp.count > 1 && close < dp.count - 1 {
                if close > 1 {
                    if dp.is_closer(prev) {
                        close += 1;
                    } else {
                        close = 0;
                    }
                } else {
                    close += 1;
                }
            } else if !no_trailing || is_whitespace(next) {
                close += 1;
                if close > 1 && !dp.is_closer(prev) {
                    close = 0;
                }
            } else {
                close = 0;
            }
        } else if is_newline(c) {
            open = 0;
            close = 0;
        }
        prev = c;
        len += 1;
    }
    // Lexilla checks the end condition before each character only
    if open == 0 && close == dp.count {
        return Some(len);
    }
    None
}

/// `LengthToEndHeredoc`, in bytes.
fn length_to_end_heredoc(sc: &Sc, delim: &[u8]) -> Option<usize> {
    let mut on_new_line = false;
    let mut i = 0;
    for n in 0..sc.len().saturating_sub(sc.pos) {
        let c = sc.at(sc.pos + n);
        if on_new_line {
            if i == delim.len() {
                return Some(n);
            }
            if c != delim[i] {
                i = 0;
            } else {
                i += 1;
            }
        }
        if i == 0 {
            on_new_line = c == b'\r' || c == b'\n';
        }
    }
    None
}

/// `LengthToNextChar`: at least 1.
fn length_to_next_char(sc: &Sc, length: usize) -> usize {
    let mut len = 0;
    for c in Scan::new(sc).skip(1) {
        len += 1;
        if len >= length || !is_whitespace(c) {
            return len.min(length.max(1));
        }
    }
    (len + 1).min(length.max(1))
}

fn length_to_non_word(sc: &Sc, offset: usize) -> (usize, String) {
    let mut s = String::new();
    for c in Scan::new(sc).skip(offset).take(99) {
        if !word_char(c, true) {
            break;
        }
        s.push(char::from_u32(c).unwrap_or('?'));
    }
    (s.chars().count(), s)
}

fn process_string_vars(sc: &mut Sc, length: usize, var_state: u8) {
    let state = sc.state;
    for _ in 0..length {
        if sc.at_end() {
            break;
        }
        let c = ch(sc);
        if sc.state == var_state && !word_char(c, true) {
            sc.set_state(state);
        } else if rc(sc, -1) != '\\' as u32
            && (c == '$' as u32 || c == '@' as u32)
            && word_start(rc(sc, 1))
        {
            sc.set_state(var_state);
        }
        sc.forward();
    }
}

fn regex_twin_capture(sc: &mut Sc, kind: &mut i32, dp: &Delim) -> bool {
    if *kind == TYPE_REGEX_S || *kind == TYPE_REGEX_TR || *kind == TYPE_REGEX_Y {
        *kind = -1;
        if dp.is_closer(rc(sc, -1)) {
            sc.forward();
        }
        if dp.is_closer(dp.opener) {
            return true;
        }
        let len = length_to_next_char(sc, chars_to_end(sc));
        if rc(sc, len as isize) == dp.opener {
            sc.forward_n(len);
            return true;
        }
    }
    false
}

/// `ProcessValidRegQlangStart`: the adverbs it saw go in `adverbs`.
fn reg_qlang_start(sc: &mut Sc, kind: i32, adverbs: &mut Vec<String>, dp: &mut Delim) -> bool {
    let target = sc.state;
    let mut state = SCE_RAKU_DEFAULT;
    let mut words = String::new();
    dp.opener = 0;
    let mut all_adverbs = false;
    let mut got_ident = false;
    sc.set_state(state);
    while (dp.opener == 0 || !all_adverbs) && sc.more() {
        let was_space = is_whitespace(ch(sc));
        if !all_adverbs && was_space {
            let n = length_to_next_char(sc, chars_to_end(sc));
            sc.forward_n(n);
        }
        let c = ch(sc);
        if dp.opener == 0 && !got_ident && kind == TYPE_REGEX && ascii(c).is_ascii_alphabetic() {
            let mut got_sym = false;
            while sc.more() {
                sc.set_state(SCE_RAKU_IDENTIFIER);
                while sc.more() && (alnum(rc(sc, 1)) || matches!(ascii(rc(sc, 1)), b'_' | b'-')) {
                    sc.forward();
                }
                sc.forward();
                if got_sym && ch(sc) == '>' as u32 {
                    sc.set_state(SCE_RAKU_OPERATOR);
                    sc.forward();
                    break;
                } else if sc.matches(":sym<") {
                    sc.set_state(SCE_RAKU_ADVERB);
                    sc.forward_n(4);
                    sc.set_state(SCE_RAKU_OPERATOR);
                    sc.forward();
                    got_sym = true;
                } else {
                    break;
                }
            }
            sc.set_state(state);
            got_ident = true;
        } else if !all_adverbs
            && c == ':' as u32
            && !(dp.opener == 0 && got_ident)
            && !(dp.opener > 0 && kind >= TYPE_QLANG)
        {
            sc.set_state(SCE_RAKU_ADVERB);
            while alnum(rc(sc, 1)) && sc.more() {
                sc.forward();
                words.push(sc.ch() as char);
            }
            words.push(' ');
            sc.forward();
            sc.set_state(state);
        } else if dp.opener == 0 && (was_space || valid_adjacent(c)) && valid_delimiter(c) && c != 0
        {
            state = target;
            sc.set_state(state);
            dp.opener = c;
            dp.count = if kind < TYPE_QLANG {
                1
            } else {
                repeat_count(sc, c)
            };
            sc.forward_n(dp.count);
        } else {
            if all_adverbs {
                break;
            }
            all_adverbs = true;
        }
    }
    *adverbs = words.split_whitespace().map(str::to_string).collect();
    dp.closer = [delimiter_close(dp.opener), 0];
    dp.closer[0] > 0
}

/// What `wordLast` says for later lines, kept in `Sc::user`.
fn word_kind(w: &str) -> u64 {
    match w {
        "use" => 1,
        "class" => 2,
        "grammar" => 3,
        "regex" | "rule" | "token" => 4,
        "" => 0,
        _ => 5,
    }
}

fn word_of_kind(k: u64) -> &'static str {
    match k {
        1 => "use",
        2 => "class",
        3 => "grammar",
        4 => "regex",
        5 => "x",
        _ => "",
    }
}

pub fn raku(sc: &mut Sc, kw: &Keywords) {
    let mut dp_embedded = Delim::default();
    let mut dp_string = Delim::default();
    let mut dp_regq = Delim::default();
    let mut here_delim: Vec<u8> = Vec::new();
    let mut here_state = 0;
    let mut num_state = 0;
    let mut decimals = 0;
    let mut word_last = word_of_kind(sc.user & 7).to_string();
    let mut adverb_last = if sc.user & 8 != 0 {
        "sym".to_string()
    } else {
        String::new()
    };
    let mut last_adverbs: Vec<String> = Vec::new();
    let mut kind = -1;
    if !matches!(
        sc.state,
        SCE_RAKU_DEFAULT | SCE_RAKU_COMMENTLINE | SCE_RAKU_POD
    ) {
        sc.state = SCE_RAKU_DEFAULT;
    }
    while sc.more() {
        match sc.state {
            SCE_RAKU_OPERATOR => sc.set_state(SCE_RAKU_DEFAULT),
            SCE_RAKU_COMMENTLINE => {
                if is_newline(ch(sc)) {
                    sc.set_state(SCE_RAKU_DEFAULT);
                }
            }
            SCE_RAKU_COMMENTEMBED => match length_to_delimiter(sc, &dp_embedded, false) {
                Some(len) => {
                    sc.forward_n(len);
                    sc.set_state(SCE_RAKU_DEFAULT);
                }
                None => forward_to_end(sc),
            },
            SCE_RAKU_POD => {
                if sc.at_line_start() && sc.matches("=end pod") {
                    sc.forward_n(8);
                    sc.set_state(SCE_RAKU_DEFAULT);
                }
            }
            SCE_RAKU_STRING => match length_to_delimiter(sc, &dp_string, false) {
                Some(len) => {
                    if dp_string.interpol {
                        process_string_vars(sc, len, SCE_RAKU_STRING_VAR);
                    } else {
                        sc.forward_n(len);
                    }
                    sc.set_state(SCE_RAKU_DEFAULT);
                }
                None => forward_to_end(sc),
            },
            SCE_RAKU_STRING_Q | SCE_RAKU_STRING_QQ | SCE_RAKU_STRING_Q_LANG => {
                if dp_regq.count == 1 && dp_regq.is_closer(rc(sc, -1)) {
                    sc.set_state(SCE_RAKU_DEFAULT);
                } else if let Some(len) = length_to_delimiter(sc, &dp_regq, false) {
                    if last_adverbs.iter().any(|a| a == "to") {
                        here_delim.clear();
                        let mut i = -1isize;
                        while i < len as isize - dp_regq.count as isize {
                            here_delim.push(rc(sc, i) as u8);
                            i += 1;
                        }
                        here_state = SCE_RAKU_HEREDOC_Q;
                    }
                    if sc.state == SCE_RAKU_STRING_QQ || last_adverbs.iter().any(|a| a == "qq") {
                        process_string_vars(sc, len, SCE_RAKU_STRING_VAR);
                        here_state = SCE_RAKU_HEREDOC_QQ;
                    } else {
                        sc.forward_n(len);
                    }
                    sc.set_state(SCE_RAKU_DEFAULT);
                } else {
                    forward_to_end(sc);
                }
            }
            SCE_RAKU_HEREDOC_Q | SCE_RAKU_HEREDOC_QQ => {
                match length_to_end_heredoc(sc, &here_delim) {
                    Some(len) => {
                        let chars = String::from_utf8_lossy(&sc.text[sc.pos..sc.pos + len])
                            .chars()
                            .count();
                        if sc.state == SCE_RAKU_HEREDOC_QQ {
                            process_string_vars(sc, chars, SCE_RAKU_STRING_VAR);
                        } else {
                            sc.forward_n(chars);
                        }
                        sc.set_state(SCE_RAKU_DEFAULT);
                    }
                    None => forward_to_end(sc),
                }
                here_delim.clear();
            }
            SCE_RAKU_REGEX => {
                while sc.state == SCE_RAKU_REGEX {
                    if dp_regq.count == 1 && dp_regq.is_closer(rc(sc, -1)) {
                        if regex_twin_capture(sc, &mut kind, &dp_regq) {
                            continue;
                        }
                        sc.set_state(SCE_RAKU_DEFAULT);
                        break;
                    } else if let Some(len) = length_to_delimiter(sc, &dp_regq, false) {
                        process_string_vars(sc, len, SCE_RAKU_REGEX_VAR);
                        if regex_twin_capture(sc, &mut kind, &dp_regq) {
                            continue;
                        }
                        sc.set_state(SCE_RAKU_DEFAULT);
                        break;
                    } else {
                        forward_to_end(sc);
                        break;
                    }
                }
            }
            SCE_RAKU_NUMBER => 'num: {
                if ch(sc) == '.' as u32 {
                    if rc(sc, 1) == '.' as u32 {
                        sc.set_state(SCE_RAKU_OPERATOR);
                        sc.forward();
                        if rc(sc, 1) == '.' as u32 {
                            sc.forward();
                        }
                        break 'num;
                    } else if num_state > NUM_FLOAT_EXP
                        && (decimals < 1 || num_state == NUM_VERSION)
                    {
                        decimals += 1;
                        sc.forward();
                    } else {
                        sc.set_state(SCE_RAKU_DEFAULT);
                        break 'num;
                    }
                }
                let base = match num_state {
                    NUM_BINARY => 2,
                    NUM_OCTAL => 8,
                    NUM_HEX => 16,
                    NUM_DECIMAL | NUM_VERSION => 10,
                    _ => break 'num,
                };
                if !number_char(ch(sc), base) {
                    sc.set_state(SCE_RAKU_DEFAULT);
                }
            }
            SCE_RAKU_WORD | SCE_RAKU_FUNCTION | SCE_RAKU_TYPEDEF | SCE_RAKU_ADVERB
            | SCE_RAKU_MU | SCE_RAKU_POSITIONAL | SCE_RAKU_ASSOCIATIVE | SCE_RAKU_CALLABLE
            | SCE_RAKU_IDENTIFIER | SCE_RAKU_GRAMMAR | SCE_RAKU_CLASS => {
                sc.set_state(SCE_RAKU_DEFAULT)
            }
            _ => {}
        }
        let c = ch(sc);
        let prev = rc(sc, -1);
        if sc.state == SCE_RAKU_DEFAULT && !sc.at_end() {
            if c == '#' as u32 {
                sc.set_state(SCE_RAKU_COMMENTLINE);
            } else if sc.at_line_start() && sc.matches("=begin pod") {
                sc.set_state(SCE_RAKU_POD);
                sc.forward_n(10);
            } else if prev != '\\' as u32 && quote_opener(c, &mut dp_string) {
                sc.set_state(SCE_RAKU_STRING);
            } else if qlang_start(sc, &mut kind) {
                let mut state = SCE_RAKU_STRING_Q_LANG;
                let mut forward = 1;
                if kind > TYPE_QLANG {
                    state = SCE_RAKU_STRING_Q;
                    if kind == TYPE_STR_WQ {
                        forward = 0;
                    }
                }
                if kind > TYPE_STR_Q {
                    if kind == TYPE_STR_QQ {
                        state = SCE_RAKU_STRING_QQ;
                    }
                    forward += 1;
                }
                if kind > TYPE_STR_QQ {
                    forward += 1;
                }
                if kind == TYPE_STR_QQWW {
                    forward += 1;
                }
                if valid_adjacent(sc.rel(forward) as u32) || kind == TYPE_QLANG {
                    sc.set_state(state);
                    sc.forward_n(forward as usize);
                    last_adverbs.clear();
                    if reg_qlang_start(sc, kind, &mut last_adverbs, &mut dp_regq) {
                        sc.set_state(state);
                    }
                }
            } else if regex_start(sc, &mut kind)
                || matches!(word_last.as_str(), "regex" | "rule" | "token")
            {
                if kind == -1 {
                    word_last.clear();
                    kind = TYPE_REGEX;
                }
                let mut forward = 0;
                if kind > 0 && kind != TYPE_REGEX {
                    forward += 1;
                }
                if kind > TYPE_REGEX {
                    forward += 1;
                }
                if valid_adjacent(sc.rel(forward) as u32) || kind == TYPE_REGEX_NORM {
                    sc.set_state(SCE_RAKU_REGEX);
                    sc.forward_n(forward as usize);
                    last_adverbs.clear();
                    if reg_qlang_start(sc, kind, &mut last_adverbs, &mut dp_regq) {
                        sc.set_state(SCE_RAKU_REGEX);
                    }
                }
            } else if valid_ident_precede(prev)
                && (number_char(c, 10)
                    || (c == 'v' as u32 && number_char(rc(sc, 1), 10) && word_last == "use"))
            {
                num_state = NUM_DECIMAL;
                decimals = 0;
                sc.set_state(SCE_RAKU_NUMBER);
                if c == 'v' as u32 {
                    sc.forward();
                }
                if word_last == "use" {
                    num_state = NUM_VERSION;
                } else if ch(sc) == '0' as u32 {
                    match ascii(rc(sc, 1)) {
                        b'b' => num_state = NUM_BINARY,
                        b'o' => num_state = NUM_OCTAL,
                        b'x' => num_state = NUM_HEX,
                        _ => {}
                    }
                    if num_state != NUM_DECIMAL {
                        sc.forward();
                    }
                }
            } else if (sc.pos == 0 || sc.at_line_start() || valid_ident_precede(prev))
                && word_start(c)
            {
                let (len, s) = length_to_non_word(sc, 0);
                if kw.has("instre1", &s) {
                    sc.set_state(SCE_RAKU_WORD);
                } else if kw.has("instre2", &s) {
                    sc.set_state(SCE_RAKU_FUNCTION);
                } else if ["type1", "type2", "type3", "type4"]
                    .iter()
                    .any(|l| kw.has(l, &s))
                {
                    sc.set_state(SCE_RAKU_TYPEDEF);
                } else if word_last == "class" {
                    sc.set_state(SCE_RAKU_CLASS);
                } else if word_last == "grammar" {
                    sc.set_state(SCE_RAKU_GRAMMAR);
                } else {
                    sc.set_state(SCE_RAKU_IDENTIFIER);
                }
                if adverb_last == "sym" {
                    sc.set_state(SCE_RAKU_IDENTIFIER);
                }
                if sc.state != SCE_RAKU_IDENTIFIER {
                    word_last = s;
                }
                sc.forward_n(len.saturating_sub(1));
            } else if c == ':' as u32 && word_start(rc(sc, 1)) {
                let (len, s) = length_to_non_word(sc, 1);
                if kw.has("type5", &s) {
                    sc.set_state(SCE_RAKU_ADVERB);
                    adverb_last = s;
                    sc.forward_n(len);
                }
            } else if sigil(c)
                && (twigil(rc(sc, 1)) || special_var(rc(sc, 1)) || word_start(rc(sc, 1)))
            {
                sc.set_state(match ascii(c) {
                    b'$' => SCE_RAKU_MU,
                    b'@' => SCE_RAKU_POSITIONAL,
                    b'%' => SCE_RAKU_ASSOCIATIVE,
                    _ => SCE_RAKU_CALLABLE,
                });
                let state = sc.state;
                sc.forward();
                let mut delim: i64 = 0;
                if special_var(ch(sc)) && !set_word(rc(sc, 1)) {
                    delim = -1;
                } else if twigil(ch(sc)) {
                    sc.set_state(SCE_RAKU_OPERATOR);
                    if ch(sc) == '<' as u32 && set_word(rc(sc, 1)) {
                        delim = '>' as i64;
                    }
                    sc.forward();
                    sc.set_state(state);
                }
                if delim >= 0 {
                    let (len, _) = length_to_non_word(sc, 0);
                    sc.forward_n(len.saturating_sub(1));
                    if delim > 0 && rc(sc, 1) as i64 == delim {
                        sc.forward();
                        sc.set_state(SCE_RAKU_OPERATOR);
                    }
                }
            } else if operator_char(c) {
                sc.set_state(SCE_RAKU_OPERATOR);
            } else if !here_delim.is_empty() && sc.at_line_end() {
                if is_newline(ch(sc)) {
                    sc.forward();
                }
                sc.set_state(here_state);
            }
            if sc.state == SCE_RAKU_OPERATOR && matches!(ascii(ch(sc)), b';' | b'}') {
                word_last.clear();
                adverb_last.clear();
            }
        } else if sc.state == SCE_RAKU_COMMENTLINE && prev == '#' as u32 && c == '`' as u32 {
            let n = rc(sc, 1);
            if bracket_close(n) > 0 {
                sc.forward();
                dp_embedded.opener = ch(sc);
                dp_embedded.closer[0] = bracket_close(dp_embedded.opener);
                if dp_embedded.closer[0] > 0 {
                    dp_embedded.count = repeat_count(sc, dp_embedded.opener);
                    sc.set_state(SCE_RAKU_COMMENTEMBED);
                    sc.forward_n(dp_embedded.count.saturating_sub(1));
                }
            }
        }
        sc.user = word_kind(&word_last) | if adverb_last == "sym" { 8 } else { 0 };
        sc.hold = !here_delim.is_empty()
            || !matches!(
                sc.state,
                SCE_RAKU_DEFAULT | SCE_RAKU_COMMENTLINE | SCE_RAKU_POD | SCE_RAKU_OPERATOR
            );
        sc.forward();
    }
    sc.hold = false;
}

fn forward_to_end(sc: &mut Sc) {
    while !sc.at_end() {
        sc.forward();
    }
}
