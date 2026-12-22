//! `.http` and `.rest` files (the HTTP client, crate `nex-http`). Not a
//! language of Notepad++: it is drawn in the styles of C++, which every
//! theme has.

use super::*;

const DEFAULT: u8 = 11;
const COMMENT: u8 = 2;
const NUMBER: u8 = 4;
const WORD: u8 = 5;
const STRING: u8 = 6;
const VARIABLE: u8 = 9;
const OPERATOR: u8 = 10;
const NAME: u8 = 16;

// where a line is, in `Sc::user`
const BEFORE: u64 = 0;
const HEADERS: u64 = 1;
const BODY: u64 = 2;
const JSON: u64 = 3;
const TEXT: u64 = 4;
const SCRIPT: u64 = 5;
/// The place to go back to after a script, times this.
const AFTER: u64 = 8;

/// Styles up to `end` with `style`, `{{variables}}` with their own.
fn run(sc: &mut Sc, end: usize, style: u8) {
    sc.set_state(style);
    while sc.pos < end {
        if sc.matches("{{") {
            let close =
                (sc.pos..end.saturating_sub(1)).find(|&i| sc.at(i) == b'}' && sc.at(i + 1) == b'}');
            if let Some(close) = close {
                // {"a":{{{b}}}: the last two of the braces open it
                while sc.at(sc.pos + 2) == b'{' {
                    sc.forward();
                }
                sc.set_state(VARIABLE);
                while sc.pos < close + 2 {
                    sc.forward();
                }
                sc.set_state(style);
                continue;
            }
        }
        sc.forward();
    }
}

fn json(sc: &mut Sc, end: usize) {
    while sc.pos < end {
        let c = sc.ch();
        if c == b'"' {
            let mut to = sc.pos + 1;
            while to < end && sc.at(to) != b'"' {
                to += if sc.at(to) == b'\\' { 2 } else { 1 };
            }
            let to = (to + 1).min(end);
            let mut next = to;
            while next < end && is_space_or_tab(sc.at(next)) {
                next += 1;
            }
            let key = next < end && sc.at(next) == b':';
            run(sc, to, if key { NAME } else { STRING });
        } else if sc.matches("{{") {
            let to = (sc.pos..end)
                .find(|&i| sc.at(i) == b'}' && sc.at(i + 1) == b'}')
                .map_or(end, |i| i + 2);
            run(sc, to, OPERATOR);
        } else if is_word(c) || c == b'-' {
            let mut to = sc.pos + 1;
            while to < end && (is_word(sc.at(to)) || b".+-".contains(&sc.at(to))) {
                to += 1;
            }
            let style = match &sc.text[sc.pos..to] {
                b"true" | b"false" | b"null" => WORD,
                _ if is_digit(c) || c == b'-' => NUMBER,
                _ => DEFAULT,
            };
            run(sc, to, style);
        } else {
            sc.set_state(if is_space(c) { DEFAULT } else { OPERATOR });
            sc.forward();
        }
    }
}

pub fn http(sc: &mut Sc, _: &Keywords) {
    while sc.more() {
        // always at the start of a line here
        let start = sc.pos;
        let mut end = start;
        while end < sc.len() && !is_eol(sc.at(end)) {
            end += 1;
        }
        let line = &sc.text[start..end];
        let skip = line.iter().take_while(|c| is_space_or_tab(**c)).count();
        let t = &line[skip..];
        let place = sc.user % AFTER;
        let has = |what: &[u8]| t.windows(what.len()).any(|w| w == what);
        if line.starts_with(b"###") {
            run(sc, end, COMMENT);
            sc.user = BEFORE;
        } else if place == SCRIPT {
            run(sc, end, DEFAULT);
            if has(b"%}") {
                sc.user /= AFTER;
            }
        } else if t.starts_with(b"< {%") || t.starts_with(b"> {%") {
            run(sc, end, DEFAULT);
            if !has(b"%}") {
                sc.user = place * AFTER + SCRIPT;
            }
        } else if place <= HEADERS && (t.starts_with(b"#") || t.starts_with(b"//")) {
            run(sc, end, COMMENT);
        } else if place == BEFORE {
            if t.first() == Some(&b'@') {
                let name = t.iter().position(|c| *c == b'=').unwrap_or(t.len());
                run(sc, start + skip + name, NAME);
                run(sc, (start + skip + name + 1).min(end), OPERATOR);
                run(sc, end, STRING);
            } else if !t.is_empty() {
                let first = t.iter().position(|c| is_space(*c)).unwrap_or(t.len());
                if first < t.len() && t[..first].iter().all(|c| is_alpha(*c) || *c == b'-') {
                    run(sc, start + skip + first, WORD);
                }
                let version = t
                    .iter()
                    .rposition(|c| is_space(*c))
                    .filter(|i| {
                        t[i + 1..].len() > 5 && t[i + 1..i + 6].eq_ignore_ascii_case(b"HTTP/")
                    })
                    .map_or(end, |i| start + skip + i);
                run(sc, version, STRING);
                run(sc, end, WORD);
                sc.user = HEADERS;
            }
        } else if place == HEADERS {
            if t.is_empty() {
                run(sc, end, DEFAULT);
                sc.user = BODY;
            } else if t[0] == b'?' || t[0] == b'&' {
                run(sc, end, STRING);
            } else {
                let name = t.iter().position(|c| *c == b':').unwrap_or(0);
                run(sc, start + skip + name, NAME);
                run(sc, (start + skip + name + 1).min(end), OPERATOR);
                run(sc, end, DEFAULT);
            }
        } else {
            if place == BODY && !t.is_empty() {
                sc.user = if matches!(t[0], b'{' | b'[') {
                    JSON
                } else {
                    TEXT
                };
            }
            if t.starts_with(b"< ") || t.starts_with(b"<@") {
                run(sc, end, STRING);
            } else if sc.user == JSON {
                json(sc, end);
            } else {
                run(sc, end, DEFAULT);
            }
        }
        sc.set_state(DEFAULT);
        while sc.pos < sc.len() && is_eol(sc.ch()) {
            sc.forward();
            if sc.at_line_start() {
                break;
            }
        }
    }
    sc.complete();
}
