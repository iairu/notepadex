//! Nim, NSIS, REBOL, Smalltalk, Structured Text, Spice, Tcl and
//! Visual Prolog.

use super::sce::*;
use super::*;

/// LexNimrod, which Notepad++ uses for Nim (Python style ids).
pub fn nim(sc: &mut Sc, kw: &Keywords) {
    const DEFAULT: u8 = 0;
    const COMMENTLINE: u8 = 1;
    const NUMBER: u8 = 2;
    const STRING: u8 = 3;
    const CHARACTER: u8 = 4;
    const WORD: u8 = 5;
    const TRIPLEDOUBLE: u8 = 7;
    const OPERATOR: u8 = 10;
    const IDENTIFIER: u8 = 11;
    /// SCE_C_COMMENTLINEDOC, which Lexilla uses for doc comments here
    const DOC: u8 = 15;
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || c == b'_';
    let max = sc.len();
    let text: &[u8] = sc.text;
    let at = move |p: usize| text.get(p).copied().unwrap_or(0);
    let till_triple = |mut p: usize| loop {
        if at(p) == 0 || p >= max {
            return p;
        }
        if text[p..].starts_with(b"\"\"\"") {
            return p + 2;
        }
        p += 1;
    };
    let scan_string = |mut p: usize, raw: bool| loop {
        let c = at(p);
        if p >= max || c == b'\r' || c == b'\n' || c == 0 || c == b'"' {
            return p;
        }
        p += if c == b'\\' && !raw { 2 } else { 1 };
    };
    let scan_char = |mut p: usize| loop {
        let c = at(p);
        if p >= max || c == b'\r' || c == b'\n' || c == 0 {
            return p;
        }
        if c == b'\'' && !at(p + 1).is_ascii_alphanumeric() {
            return p;
        }
        p += if c == b'\\' { 2 } else { 1 };
    };
    let scan_ident = |mut p: usize| -> (usize, u8) {
        let mut s = String::new();
        while word(at(p)) {
            if at(p) != b'_' && s.len() < 99 {
                s.push(lower(at(p)) as char);
            }
            p += 1;
        }
        (
            p,
            if kw.has("instre1", &s) {
                WORD
            } else {
                IDENTIFIER
            },
        )
    };
    let digits = |mut p: usize, ok: fn(u8) -> bool| {
        while at(p) == b'_' || ok(at(p)) {
            p += 1;
        }
        p
    };
    let scan_number = |mut p: usize| -> usize {
        let (c, c2) = (at(p), at(p + 1));
        if c == b'0' && matches!(c2, b'b' | b'B') {
            p = digits(p + 2, |c| c == b'0' || c == b'1');
        } else if c == b'0' && matches!(c2, b'o' | b'O' | b'c' | b'C') {
            p = digits(p + 2, |c| (b'0'..=b'7').contains(&c));
        } else if c == b'0' && matches!(c2, b'x' | b'X') {
            p = digits(p + 2, |c| c.is_ascii_hexdigit());
        } else {
            p = digits(p, |c| c.is_ascii_digit());
            if at(p) == b'.' && at(p + 1).is_ascii_digit() {
                p = digits(p + 1, |c| c.is_ascii_digit());
            }
            if matches!(at(p), b'e' | b'E') {
                p += 1;
                if matches!(at(p), b'-' | b'+') {
                    p += 1;
                }
                p = digits(p, |c| c.is_ascii_digit());
            }
        }
        if at(p) == b'\'' {
            p += 1;
            while at(p).is_ascii_alphanumeric() || at(p) == b'_' {
                p += 1;
            }
        }
        p
    };
    // (end inclusive, style) pieces, then where to go on from
    let mut pieces: Vec<(usize, u8)> = Vec::new();
    let mut pos = sc.pos;
    if sc.state == TRIPLEDOUBLE {
        pos = till_triple(pos);
        pieces.push((pos, TRIPLEDOUBLE));
        pos += 1;
    }
    flush(sc, &mut pieces, pos);
    while sc.more() {
        let mut pos = sc.pos;
        let c = at(pos);
        match c {
            b'#' => {
                let doc = at(pos + 1) == b'#';
                while pos < max && !is_eol(at(pos)) {
                    pos += 1;
                }
                pieces.push((pos, if doc { DOC } else { COMMENTLINE }));
                pos += 1;
            }
            b'r' | b'R' if at(pos + 1) == b'"' => {
                pos = scan_string(pos + 2, true);
                pieces.push((pos, STRING));
                pos += 1;
            }
            b'"' => {
                if at(pos + 1) == b'"' && at(pos + 2) == b'"' {
                    pos = till_triple(pos + 3);
                    pieces.push((pos, TRIPLEDOUBLE));
                } else {
                    pos = scan_string(pos + 1, false);
                    pieces.push((pos, STRING));
                }
                pos += 1;
            }
            b'\'' => {
                pos = scan_char(pos + 1);
                pieces.push((pos, CHARACTER));
                pos += 1;
            }
            _ if c.is_ascii_digit() => {
                pos = scan_number(pos);
                pieces.push((pos.saturating_sub(1), NUMBER));
            }
            _ if word(c) => {
                let (end, style) = scan_ident(pos);
                pos = end;
                pieces.push((pos.saturating_sub(1), style));
            }
            b'`' => {
                pos += 1;
                while pos < max {
                    let c = at(pos);
                    if c == b'`' {
                        pos += 1;
                        break;
                    }
                    if is_eol(c) {
                        break;
                    }
                    pos += 1;
                }
                pieces.push((pos, IDENTIFIER));
            }
            _ if b"()[]{}:=;-\\/&%$!+<>|^?,.*~@".contains(&c) => {
                pieces.push((pos, OPERATOR));
                pos += 1;
            }
            _ => {
                pieces.push((pos, DEFAULT));
                pos += 1;
            }
        }
        flush(sc, &mut pieces, pos);
    }
}

/// Colours `pieces` (inclusive ends, as Scintilla's `ColourTo`) and moves
/// the lexer on to `to`, for lexers that scan ahead by position.
pub(super) fn flush(sc: &mut Sc, pieces: &mut Vec<(usize, u8)>, to: usize) {
    for (end, style) in pieces.drain(..) {
        sc.colour_to(end + 1, style);
        sc.state = style;
    }
    let to = to.max(sc.seg_start());
    while sc.pos < to && sc.pos < sc.len() {
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexNsis (`nsis.ignorecase` and `nsis.uservars` off, as in Notepad++).
pub fn nsis(sc: &mut Sc, kw: &Keywords) {
    fn nsis_char(c: u8) -> bool {
        c == b'.' || c == b'_' || c.is_ascii_alphanumeric()
    }
    fn classify(sc: &Sc, start: usize, end: usize, kw: &Keywords) -> u8 {
        let end = (end + 1).min(sc.len());
        let bytes = sc.text.get(start..end).unwrap_or(&[]);
        let s = String::from_utf8_lossy(&bytes[..bytes.len().min(99)]).into_owned();
        match s.as_str() {
            "!macro" | "!macroend" => return SCE_NSIS_MACRODEF,
            "!ifdef" | "!ifndef" | "!endif" | "!if" | "!else" | "!ifmacrodef" | "!ifmacrondef" => {
                return SCE_NSIS_IFDEFINEDEF
            }
            "SectionGroup" | "SectionGroupEnd" => return SCE_NSIS_SECTIONGROUP,
            "Section" | "SectionEnd" => return SCE_NSIS_SECTIONDEF,
            "SubSection" | "SubSectionEnd" => return SCE_NSIS_SUBSECTIONDEF,
            "PageEx" | "PageExEnd" => return SCE_NSIS_PAGEEX,
            "Function" | "FunctionEnd" => return SCE_NSIS_FUNCTIONDEF,
            _ => {}
        }
        for (class, style) in [
            ("instre1", SCE_NSIS_FUNCTION),
            ("instre2", SCE_NSIS_VARIABLE),
            ("type1", SCE_NSIS_LABEL),
            ("type2", SCE_NSIS_USERDEFINED),
        ] {
            if kw.has(class, &s) {
                return style;
            }
        }
        let b = s.as_bytes();
        if b.len() > 3 && b[1] == b'{' && b[b.len() - 1] == b'}' {
            return SCE_NSIS_VARIABLE;
        }
        if !b.is_empty() && b.iter().all(u8::is_ascii_digit) {
            return SCE_NSIS_NUMBER;
        }
        SCE_NSIS_DEFAULT
    }
    let mut state = sc.state;
    let mut var_in_string = false;
    let mut classic_var = false;
    while sc.more() {
        let i = sc.pos;
        let c = sc.ch();
        let next = sc.at(i + 1);
        let prev = |n: usize| if i >= n { sc.at(i - n) } else { 0 };
        let (p1, p2) = (prev(1), prev(2));
        match state {
            SCE_NSIS_DEFAULT => {
                if c == b';' || c == b'#' {
                    sc.colour_to(i, state);
                    state = SCE_NSIS_COMMENT;
                } else if c == b'"' || c == b'\'' || c == b'`' {
                    sc.colour_to(i, state);
                    state = match c {
                        b'"' => SCE_NSIS_STRINGDQ,
                        b'\'' => SCE_NSIS_STRINGRQ,
                        _ => SCE_NSIS_STRINGLQ,
                    };
                    var_in_string = false;
                    classic_var = false;
                } else if c == b'$' || nsis_char(c) || c == b'!' {
                    sc.colour_to(i, state);
                    state = SCE_NSIS_FUNCTION;
                    if c.is_ascii_digit() && matches!(next, b'\t' | b' ' | b'\r' | b'\n') {
                        sc.colour_to(i + 1, SCE_NSIS_NUMBER);
                    }
                } else if c == b'/' && next == b'*' {
                    sc.colour_to(i, state);
                    state = SCE_NSIS_COMMENTBOX;
                }
            }
            SCE_NSIS_COMMENT => {
                if next == b'\n' || next == b'\r' {
                    if c == b'\\' {
                        sc.colour_to(i.saturating_sub(1), state);
                        sc.colour_to(i + 1, SCE_NSIS_DEFAULT);
                    } else {
                        sc.colour_to(i + 1, state);
                        state = SCE_NSIS_DEFAULT;
                    }
                }
            }
            SCE_NSIS_STRINGDQ | SCE_NSIS_STRINGLQ | SCE_NSIS_STRINGRQ => 'string: {
                if p1 == b'\\' && p2 == b'$' {
                    break 'string;
                }
                let close = match state {
                    SCE_NSIS_STRINGDQ => b'"',
                    SCE_NSIS_STRINGLQ => b'`',
                    _ => b'\'',
                };
                if c == close {
                    sc.colour_to(i + 1, state);
                    state = SCE_NSIS_DEFAULT;
                    break 'string;
                }
                if next == b'\r' || next == b'\n' {
                    // a backslash before the line break carries the string on
                    let line_start = sc.line_start_of(i + 1);
                    let mut back = i;
                    let mut carries = false;
                    while back > 0 && back >= line_start {
                        let t = sc.at(back);
                        if t == b'\\' {
                            carries = true;
                            break;
                        }
                        if !matches!(t, b'\r' | b'\n' | b'\t' | b' ') {
                            break;
                        }
                        back -= 1;
                    }
                    if carries {
                        sc.colour_to(i + 2, state);
                    } else {
                        sc.colour_to(i + 1, state);
                        state = SCE_NSIS_DEFAULT;
                    }
                }
            }
            SCE_NSIS_FUNCTION => {
                if c == b'$' || (c == b'\\' && matches!(next, b'n' | b'r' | b't')) {
                    state = SCE_NSIS_DEFAULT;
                } else if (nsis_char(c) && !nsis_char(next) && next != b'}') || c == b'}' {
                    let style = classify(sc, sc.seg_start(), i, kw);
                    sc.colour_to(i + 1, style);
                    state = SCE_NSIS_DEFAULT;
                } else if !nsis_char(c) && c != b'{' && c != b'}' {
                    if i > 0 && classify(sc, sc.seg_start(), i - 1, kw) == SCE_NSIS_NUMBER {
                        sc.colour_to(i, SCE_NSIS_NUMBER);
                    }
                    state = match c {
                        b'"' => SCE_NSIS_STRINGDQ,
                        b'`' => SCE_NSIS_STRINGLQ,
                        b'\'' => SCE_NSIS_STRINGRQ,
                        b'#' | b';' => SCE_NSIS_COMMENT,
                        _ => SCE_NSIS_DEFAULT,
                    };
                    var_in_string = false;
                    classic_var = false;
                }
            }
            SCE_NSIS_COMMENTBOX => {
                if p1 == b'*' && c == b'/' {
                    sc.colour_to(i + 1, state);
                    state = SCE_NSIS_DEFAULT;
                }
            }
            _ => state = SCE_NSIS_DEFAULT,
        }
        if state == SCE_NSIS_COMMENT || state == SCE_NSIS_COMMENTBOX {
            sc.colour_to(i + 1, state);
        } else if matches!(
            state,
            SCE_NSIS_STRINGDQ | SCE_NSIS_STRINGLQ | SCE_NSIS_STRINGRQ
        ) {
            let mut ignore_dollar = false;
            if var_in_string && c == b'$' {
                var_in_string = false;
                ignore_dollar = true;
            } else if var_in_string
                && c == b'\\'
                && matches!(next, b'n' | b'r' | b't' | b'"' | b'`' | b'\'')
            {
                sc.colour_to(i + 2, SCE_NSIS_STRINGVAR);
                var_in_string = false;
            } else if var_in_string && !nsis_char(next) {
                if classify(sc, sc.seg_start(), i, kw) == SCE_NSIS_VARIABLE {
                    sc.colour_to(i + 1, SCE_NSIS_STRINGVAR);
                }
                var_in_string = false;
            } else if classic_var && next == b'}' {
                sc.colour_to(i + 2, SCE_NSIS_STRINGVAR);
                classic_var = false;
            }
            if !ignore_dollar && c == b'$' && next == b'{' {
                sc.colour_to(i, state);
                classic_var = true;
                var_in_string = false;
            } else if !ignore_dollar && c == b'$' {
                sc.colour_to(i, state);
                var_in_string = true;
                classic_var = false;
            }
        }
        sc.state = state;
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexRebol.
pub fn rebol(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c.is_ascii_alphanumeric() || b"?!.'+-*&|=_~".contains(&c);
    let word_start = |c: u8, c2: u8| {
        ((c == b'+' || c == b'-' || c == b'.') && !c2.is_ascii_digit())
            || c.is_ascii_alphabetic()
            || b"?!'*&|=_~".contains(&c)
    };
    let operator = |c: u8, c2: u8, c3: u8| {
        if is_space_or_tab(c2) {
            return b"+-*/<>=?".contains(&c);
        }
        if is_space_or_tab(c3) {
            return (c == b'*' && c2 == b'*')
                || (c == b'/' && c2 == b'/')
                || (c == b'<' && (c2 == b'=' || c2 == b'>'))
                || (c == b'>' && c2 == b'=')
                || (c == b'=' && (c2 == b'=' || c2 == b'?'))
                || (c == b'?' && c2 == b'?');
        }
        false
    };
    let binary_start = |c: u8, c2: u8, c3: u8, c4: u8| {
        (c == b'#' && c2 == b'{')
            || (c.is_ascii_digit() && c2 == b'#' && c3 == b'{')
            || (c.is_ascii_digit() && c2.is_ascii_digit() && c3 == b'#' && c4 == b'{')
    };
    let line = sc.line();
    let mut level = 0;
    if sc.state == SCE_REBOL_BRACEDSTRING || sc.state == SCE_REBOL_COMMENTBLOCK {
        level = if line > 0 { sc.line_state(line - 1) } else { 0 };
    }
    let mut block_comment = sc.state == SCE_REBOL_COMMENTBLOCK;
    let mut dots = 0;
    if sc.state == SCE_REBOL_COMMENTLINE {
        sc.state = SCE_REBOL_DEFAULT;
    }
    if sc.pos == 0 {
        sc.set_state(SCE_REBOL_PREFACE);
    }
    const LISTS: [(&str, u8); 8] = [
        ("type6", SCE_REBOL_WORD8),
        ("type5", SCE_REBOL_WORD7),
        ("type4", SCE_REBOL_WORD6),
        ("type3", SCE_REBOL_WORD5),
        ("type2", SCE_REBOL_WORD4),
        ("type1", SCE_REBOL_WORD3),
        ("instre2", SCE_REBOL_WORD2),
        ("instre1", SCE_REBOL_WORD),
    ];
    while sc.more() {
        if sc.at_line_end() {
            if !matches!(
                sc.state,
                SCE_REBOL_BRACEDSTRING
                    | SCE_REBOL_COMMENTBLOCK
                    | SCE_REBOL_BINARY
                    | SCE_REBOL_PREFACE
            ) {
                sc.set_state(SCE_REBOL_DEFAULT);
            }
            let v = if matches!(sc.state, SCE_REBOL_BRACEDSTRING | SCE_REBOL_COMMENTBLOCK) {
                level
            } else {
                0
            };
            sc.set_line_state(v);
            sc.forward();
            continue;
        }
        let c = sc.ch();
        if is_space_or_tab(c)
            && matches!(
                sc.state,
                SCE_REBOL_OPERATOR
                    | SCE_REBOL_CHARACTER
                    | SCE_REBOL_NUMBER
                    | SCE_REBOL_PAIR
                    | SCE_REBOL_TUPLE
                    | SCE_REBOL_FILE
                    | SCE_REBOL_DATE
                    | SCE_REBOL_TIME
                    | SCE_REBOL_MONEY
                    | SCE_REBOL_ISSUE
                    | SCE_REBOL_URL
                    | SCE_REBOL_EMAIL
            )
        {
            sc.set_state(SCE_REBOL_DEFAULT);
        }
        if sc.state == SCE_REBOL_IDENTIFIER {
            if c == b':' && !is_space(sc.ch_next()) {
                sc.change_state(SCE_REBOL_URL);
            } else if c == b'@' {
                sc.change_state(SCE_REBOL_EMAIL);
            } else if c == b'$' {
                sc.change_state(SCE_REBOL_MONEY);
            }
        }
        if sc.state == SCE_REBOL_IDENTIFIER
            || (SCE_REBOL_WORD..=SCE_REBOL_WORD8).contains(&sc.state)
        {
            if !word(c) || c == b'/' {
                let s = sc.current_lower();
                block_comment = s == "comment";
                if let Some((_, style)) = LISTS.iter().find(|(class, _)| kw.has(class, &s)) {
                    sc.change_state(*style);
                }
                if c != b'/' {
                    sc.set_state(SCE_REBOL_DEFAULT);
                }
            }
        } else if sc.state == SCE_REBOL_NUMBER {
            match c {
                b'x' => sc.change_state(SCE_REBOL_PAIR),
                b':' => sc.change_state(SCE_REBOL_TIME),
                b'-' | b'/' => sc.change_state(SCE_REBOL_DATE),
                b'.' => {
                    dots += 1;
                    if dots >= 2 {
                        sc.change_state(SCE_REBOL_TUPLE);
                    }
                }
                _ => {}
            }
        }
        let c = sc.ch();
        match sc.state {
            SCE_REBOL_QUOTEDSTRING | SCE_REBOL_CHARACTER => {
                if c == b'^' && sc.ch_next() == b'"' {
                    sc.forward();
                } else if c == b'"' {
                    sc.forward_set_state(SCE_REBOL_DEFAULT);
                }
            }
            SCE_REBOL_BRACEDSTRING | SCE_REBOL_COMMENTBLOCK => {
                if c == b'}' {
                    level -= 1;
                    if level == 0 {
                        sc.forward_set_state(SCE_REBOL_DEFAULT);
                    }
                } else if c == b'{' {
                    level += 1;
                }
            }
            SCE_REBOL_BINARY if c == b'}' => sc.forward_set_state(SCE_REBOL_DEFAULT),
            SCE_REBOL_TAG if c == b'>' => sc.forward_set_state(SCE_REBOL_DEFAULT),
            SCE_REBOL_PREFACE if sc.matches_ic("rebol") => {
                let mut i = 5;
                while is_space_or_tab(sc.rel(i)) && sc.rel(i) != 0 {
                    i += 1;
                }
                if sc.rel(i) == b'[' {
                    sc.set_state(SCE_REBOL_DEFAULT);
                }
            }
            _ => {}
        }
        let c = sc.ch();
        if matches!(
            sc.state,
            SCE_REBOL_NUMBER
                | SCE_REBOL_PAIR
                | SCE_REBOL_TUPLE
                | SCE_REBOL_MONEY
                | SCE_REBOL_ISSUE
                | SCE_REBOL_EMAIL
                | SCE_REBOL_URL
                | SCE_REBOL_DATE
                | SCE_REBOL_TIME
        ) && matches!(c, b'(' | b'[' | b')' | b']')
        {
            sc.set_state(SCE_REBOL_DEFAULT);
        }
        if sc.state == SCE_REBOL_DEFAULT {
            let (n, n2, n3) = (sc.ch_next(), sc.rel(2), sc.rel(3));
            if operator(c, n, n2) {
                sc.set_state(SCE_REBOL_OPERATOR);
            } else if binary_start(c, n, n2, n3) {
                sc.set_state(SCE_REBOL_BINARY);
            } else if word_start(c, n) {
                sc.set_state(SCE_REBOL_IDENTIFIER);
            } else if c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b',') {
                dots = 0;
                sc.set_state(SCE_REBOL_NUMBER);
            } else if c == b'"' {
                sc.set_state(SCE_REBOL_QUOTEDSTRING);
            } else if c == b'{' {
                sc.set_state(if block_comment {
                    SCE_REBOL_COMMENTBLOCK
                } else {
                    SCE_REBOL_BRACEDSTRING
                });
                level += 1;
            } else if c == b';' {
                sc.set_state(SCE_REBOL_COMMENTLINE);
            } else if c == b'$' {
                sc.set_state(SCE_REBOL_MONEY);
            } else if c == b'%' {
                sc.set_state(SCE_REBOL_FILE);
            } else if c == b'<' {
                sc.set_state(SCE_REBOL_TAG);
            } else if c == b'#' && n == b'"' {
                sc.set_state(SCE_REBOL_CHARACTER);
                sc.forward();
            } else if c == b'#' && n != b'{' {
                sc.set_state(SCE_REBOL_ISSUE);
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexSmalltalk.
pub fn smalltalk(sc: &mut Sc, kw: &Keywords) {
    fn class(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => 1,
            b'A'..=b'Z' => 10,
            b'a'..=b'z' | b'_' => 2,
            b'(' | b')' | b'.' | b':' | b';' | b'[' | b']' | b'^' | b'{' | b'}' => 4,
            b'!' | b'%' | b'&' | b'*' | b'+' | b',' | b'-' | b'/' | b'<' | b'=' | b'>' | b'?'
            | b'@' | b'\\' | b'|' | b'~' => 16,
            _ => 0,
        }
    }
    let dec = |c: u8| class(c) & 1 != 0;
    let letter = |c: u8| class(c) & 2 != 0;
    let special = |c: u8| class(c) & 4 != 0;
    let upper = |c: u8| class(c) & 8 != 0;
    let bin_sel = |c: u8| class(c) & 16 != 0;
    let alnum = |c: u8| dec(c) || letter(c);
    let of_radix = |c: u8, radix: u32| {
        if dec(c) {
            ((c - b'0') as u32) < radix
        } else if !upper(c) {
            false
        } else {
            ((c - b'A') as u32 + 10) < radix
        }
    };
    fn skip_comment(sc: &mut Sc) {
        while sc.more() && sc.ch() != b'"' {
            sc.forward();
        }
    }
    fn skip_string(sc: &mut Sc) {
        while sc.more() {
            if sc.ch() == b'\'' {
                if sc.ch_next() != b'\'' {
                    return;
                }
                sc.forward();
            }
            sc.forward();
        }
    }
    let skip_int = |sc: &mut Sc, radix: u32| {
        while of_radix(sc.ch_next(), radix) {
            sc.forward();
        }
    };
    let numeric = |sc: &mut Sc| {
        sc.set_state(SCE_ST_NUMBER);
        let mut num = vec![sc.ch()];
        while dec(sc.ch_next()) && num.len() < 254 {
            num.push(sc.ch_next());
            sc.forward();
        }
        let mut radix = 10;
        if sc.ch_next() == b'r' {
            let digits = if num[0] == b'-' { &num[1..] } else { &num[..] };
            radix = std::str::from_utf8(digits)
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            sc.forward();
            if sc.ch_next() == b'-' {
                sc.forward();
            }
            skip_int(sc, radix);
        }
        if sc.ch_next() == b'.' {
            if !of_radix(sc.rel(2), radix) {
                return;
            }
            sc.forward();
            skip_int(sc, radix);
        }
        if sc.ch_next() == b's' {
            sc.forward();
            while dec(sc.ch_next()) {
                sc.forward();
            }
            return;
        } else if !matches!(sc.ch_next(), b'e' | b'd' | b'q') {
            return;
        }
        sc.forward();
        if matches!(sc.ch_next(), b'+' | b'-') {
            sc.forward();
        }
        skip_int(sc, radix);
    };
    if sc.state == SCE_ST_COMMENT {
        skip_comment(sc);
        if sc.more() {
            sc.forward();
        }
    } else if sc.state == SCE_ST_STRING {
        skip_string(sc);
        if sc.more() {
            sc.forward();
        }
    }
    while sc.more() {
        let c = sc.ch();
        if c == b'"' {
            sc.set_state(SCE_ST_COMMENT);
            sc.forward();
            skip_comment(sc);
        } else if c == b'\'' {
            sc.set_state(SCE_ST_STRING);
            sc.forward();
            skip_string(sc);
        } else if c == b'#' {
            if special(sc.ch_next()) {
                sc.set_state(SCE_ST_SPECIAL);
            } else {
                sc.set_state(SCE_ST_SYMBOL);
                sc.forward();
                if sc.ch() == b'\'' {
                    sc.forward();
                    skip_string(sc);
                } else if letter(sc.ch()) {
                    while alnum(sc.ch_next()) || sc.ch_next() == b':' {
                        sc.forward();
                    }
                } else if bin_sel(sc.ch()) {
                    while bin_sel(sc.ch_next()) {
                        sc.forward();
                    }
                }
            }
        } else if c == b'$' {
            sc.set_state(SCE_ST_CHARACTER);
            sc.forward();
        } else if special(c) {
            if c == b':' && sc.ch_next() == b'=' {
                sc.set_state(SCE_ST_ASSIGN);
                sc.forward();
            } else if c == b'^' {
                sc.set_state(SCE_ST_RETURN);
            } else {
                sc.set_state(SCE_ST_SPECIAL);
            }
        } else if dec(c) {
            numeric(sc);
        } else if letter(c) {
            sc.set_state(SCE_ST_DEFAULT);
            let mut ident = vec![c];
            while alnum(sc.ch_next()) && ident.len() < 253 {
                ident.push(sc.ch_next());
                sc.forward();
            }
            let colon = sc.ch_next() == b':';
            if colon {
                ident.push(b':');
                sc.forward();
            }
            let ident = String::from_utf8_lossy(&ident).into_owned();
            let state = if kw.has("instre1", &ident) {
                SCE_ST_SPEC_SEL
            } else if colon {
                SCE_ST_KWSEND
            } else if upper(c) {
                SCE_ST_GLOBAL
            } else {
                match ident.as_str() {
                    "self" => SCE_ST_SELF,
                    "super" => SCE_ST_SUPER,
                    "nil" => SCE_ST_NIL,
                    "true" | "false" => SCE_ST_BOOL,
                    _ => SCE_ST_DEFAULT,
                }
            };
            sc.change_state(state);
        } else if bin_sel(c) {
            if c == b'-' && dec(sc.ch_next()) {
                numeric(sc);
            } else {
                sc.set_state(SCE_ST_BINARY);
                while bin_sel(sc.ch_next()) {
                    sc.forward();
                }
            }
        } else {
            sc.set_state(SCE_ST_DEFAULT);
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexSTTXT: IEC 61131-3 Structured Text.
pub fn sttxt(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || c == b'_';
    let word_start = |c: u8| c >= 0x80 || c.is_ascii_alphabetic() || c == b'_';
    let number = |c: u8| c.is_ascii_digit() || b"_.eE".contains(&c);
    let hex = |c: u8| c.is_ascii_hexdigit() || c == b'_';
    let operator = |c: u8| b",.+-*/:;<=>[]()%&".contains(&c);
    let date_time = |c: u8| c.is_ascii_digit() || b"_.-:dmshDMSH".contains(&c);
    let classify = |sc: &mut Sc| {
        let s = sc.current_lower();
        for (class, style) in [
            ("instre1", SCE_STTXT_KEYWORD),
            ("instre2", SCE_STTXT_TYPE),
            ("type1", SCE_STTXT_FUNCTION),
            ("type2", SCE_STTXT_FB),
            ("type3", SCE_STTXT_VARS),
            ("type4", SCE_STTXT_PRAGMAS),
        ] {
            if kw.has_ci(class, &s) {
                sc.change_state(style);
                break;
            }
        }
        sc.set_state(SCE_STTXT_DEFAULT);
    };
    'outer: while sc.more() {
        if sc.at_line_start() && sc.state != SCE_STTXT_COMMENT {
            sc.set_state(SCE_STTXT_DEFAULT);
        }
        let c = sc.ch();
        match sc.state {
            SCE_STTXT_NUMBER if !number(c) => sc.set_state(SCE_STTXT_DEFAULT),
            SCE_STTXT_HEXNUMBER | SCE_STTXT_DATETIME => {
                if (sc.state == SCE_STTXT_HEXNUMBER && hex(c))
                    || (sc.state == SCE_STTXT_DATETIME && date_time(c))
                {
                    sc.forward();
                    continue 'outer;
                } else if sc.state == SCE_STTXT_HEXNUMBER && date_time(c) {
                    sc.change_state(SCE_STTXT_DATETIME);
                } else if word(c) {
                    sc.change_state(SCE_STTXT_DEFAULT);
                } else {
                    sc.set_state(SCE_STTXT_DEFAULT);
                }
            }
            SCE_STTXT_OPERATOR => sc.set_state(SCE_STTXT_DEFAULT),
            SCE_STTXT_PRAGMA if c == b'}' => sc.forward_set_state(SCE_STTXT_DEFAULT),
            SCE_STTXT_COMMENTLINE | SCE_STTXT_STRINGEOL if sc.at_line_start() => {
                sc.set_state(SCE_STTXT_DEFAULT)
            }
            SCE_STTXT_COMMENT if sc.matches("*)") => {
                sc.forward();
                sc.forward_set_state(SCE_STTXT_DEFAULT);
            }
            SCE_STTXT_STRING1 | SCE_STTXT_STRING2 => {
                let q = if sc.state == SCE_STTXT_STRING1 {
                    b'\''
                } else {
                    b'"'
                };
                if sc.at_line_end() {
                    sc.set_state(SCE_STTXT_STRINGEOL);
                } else if c == q && sc.ch_prev() != b'$' {
                    sc.forward_set_state(SCE_STTXT_DEFAULT);
                }
            }
            SCE_STTXT_CHARACTER => {
                if hex(c) {
                    sc.set_state(SCE_STTXT_HEXNUMBER);
                } else if date_time(c) {
                    sc.set_state(SCE_STTXT_DATETIME);
                } else {
                    sc.set_state(SCE_STTXT_DEFAULT);
                }
            }
            SCE_STTXT_IDENTIFIER if !word(c) => classify(sc),
            _ => {}
        }
        if sc.state == SCE_STTXT_DEFAULT {
            let c = sc.ch();
            if c.is_ascii_digit() {
                sc.set_state(SCE_STTXT_NUMBER);
            } else if word_start(c) {
                sc.set_state(SCE_STTXT_IDENTIFIER);
            } else if sc.matches("//") {
                sc.set_state(SCE_STTXT_COMMENTLINE);
            } else if sc.matches("(*") {
                sc.set_state(SCE_STTXT_COMMENT);
            } else if c == b'{' {
                sc.set_state(SCE_STTXT_PRAGMA);
            } else if c == b'\'' {
                sc.set_state(SCE_STTXT_STRING1);
            } else if c == b'"' {
                sc.set_state(SCE_STTXT_STRING2);
            } else if c == b'#' {
                sc.set_state(SCE_STTXT_CHARACTER);
            } else if operator(c) {
                sc.set_state(SCE_STTXT_OPERATOR);
            }
        }
        sc.forward();
    }
    if sc.at_end() && sc.state == SCE_STTXT_IDENTIFIER && word(sc.ch_prev()) {
        classify(sc);
    }
}

// ---------------------------------------------------------------------

/// LexSpice.
pub fn spice(sc: &mut Sc, kw: &Keywords) {
    let delimiter = |c: u8| b"&'()*+,-./:;<=>|".contains(&c);
    let separator = |c: u8| is_space(c) || delimiter(c);
    while sc.more() {
        if sc.at_line_end() {
            sc.forward();
            sc.set_state(SCE_SPICE_DEFAULT);
            if !sc.more() {
                break;
            }
        }
        let c = sc.ch();
        if (c == b'*' && sc.at_line_start()) || sc.matches("*~") {
            sc.set_state(SCE_SPICE_COMMENTLINE);
            while !sc.at_line_end() {
                sc.forward();
            }
        } else if is_space(c) {
            sc.set_state(SCE_SPICE_DEFAULT);
            sc.forward_set_state(SCE_SPICE_DEFAULT);
        } else if delimiter(c) {
            sc.set_state(SCE_SPICE_DELIMITER);
            sc.forward_set_state(SCE_SPICE_DEFAULT);
        } else if c.is_ascii_digit() || c == b'#' {
            sc.set_state(SCE_SPICE_NUMBER);
            while !sc.at_end() && (!separator(sc.ch()) || (sc.ch() == b'.' && sc.ch_next() != b'.'))
            {
                sc.forward();
            }
            if matches!(sc.ch_prev(), b'e' | b'E') && matches!(sc.ch(), b'+' | b'-') {
                sc.forward();
                while !sc.at_end() && !separator(sc.ch()) {
                    sc.forward();
                }
            }
            sc.set_state(SCE_SPICE_DEFAULT);
        } else {
            sc.set_state(SCE_SPICE_IDENTIFIER);
            while !sc.at_line_end() && !separator(sc.ch()) {
                sc.forward();
            }
            let s = sc.current_lower();
            for (class, style) in [
                ("instre1", SCE_SPICE_KEYWORD),
                ("instre2", SCE_SPICE_KEYWORD2),
                ("type1", SCE_SPICE_KEYWORD3),
            ] {
                if kw.has_ci(class, &s) {
                    sc.change_state(style);
                    break;
                }
            }
            sc.set_state(SCE_SPICE_DEFAULT);
        }
    }
}

// ---------------------------------------------------------------------

/// LexTCL (`fold.comment` off, as Notepad++ leaves it for Tcl, so only
/// `expected` decides whether a word is a command).
pub fn tcl(sc: &mut Sc, kw: &Keywords) {
    const LS_DEFAULT: i32 = 0;
    const LS_OPEN_COMMENT: i32 = 1;
    const LS_OPEN_DOUBLE_QUOTE: i32 = 2;
    const LS_COMMENT_BOX: i32 = 3;
    const LS_MASK_STATE: i32 = 0xf;
    const LS_COMMAND_EXPECTED: i32 = 16;
    const LS_BRACE_ONLY: i32 = 32;
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || matches!(c, b'_' | b':' | b'.');
    let word_start = |c: u8| c >= 0x80 || c == b':' || c.is_ascii_alphabetic() || c == b'_';
    let number = |c: u8| {
        c < 0x80 && (c.is_ascii_hexdigit() || matches!(c, b'e' | b'E' | b'.' | b'-' | b'+'))
    };
    let space = |c: u8| c == b' ' || (0x09..=0x0d).contains(&c);
    let comment = |s: u8| {
        matches!(
            s,
            SCE_TCL_COMMENT | SCE_TCL_COMMENTLINE | SCE_TCL_COMMENT_BOX | SCE_TCL_BLOCK_COMMENT
        )
    };
    let mut line_state = LS_DEFAULT;
    let mut sub_brace = false;
    let mut prev_slash = false;
    let mut expected = false;
    let mut sub_paren = false;
    let line = sc.line();
    if line > 0 {
        let ls = sc.line_state(line - 1);
        line_state = ls & LS_MASK_STATE;
        expected = ls & LS_COMMAND_EXPECTED != 0;
        sub_brace = ls & LS_BRACE_ONLY != 0;
    }
    sc.state = SCE_TCL_DEFAULT;
    let mut visible = false;
    let mut advance = false;
    loop {
        if advance {
            sc.forward();
        }
        advance = true;
        if sc.ch() == b'\r' && sc.ch_next() == b'\n' {
            continue;
        }
        let at_end = !sc.more();
        if line_state != LS_DEFAULT {
            sc.set_state(SCE_TCL_DEFAULT);
            if line_state == LS_OPEN_COMMENT {
                sc.set_state(SCE_TCL_COMMENTLINE);
            } else if line_state == LS_OPEN_DOUBLE_QUOTE {
                sc.set_state(SCE_TCL_IN_QUOTE);
            } else if line_state == LS_COMMENT_BOX
                && (sc.ch() == b'#' || (sc.ch() == b' ' && sc.ch_next() == b'#'))
            {
                sc.set_state(SCE_TCL_COMMENT_BOX);
            }
            line_state = LS_DEFAULT;
        }
        let c = sc.ch();
        if sub_brace {
            if c == b'}' {
                sub_brace = false;
                sc.set_state(SCE_TCL_OPERATOR);
                sc.forward_set_state(SCE_TCL_DEFAULT);
                advance = false;
                if at_end {
                    break;
                }
                continue;
            }
            sc.set_state(SCE_TCL_SUB_BRACE);
            if !sc.at_line_end() {
                if at_end {
                    break;
                }
                continue;
            }
        } else if sc.state == SCE_TCL_DEFAULT || sc.state == SCE_TCL_OPERATOR {
            expected &= space(c) || word_start(c) || c == b'#';
        } else if sc.state == SCE_TCL_SUBSTITUTION {
            match c {
                b'(' => {
                    sub_paren = true;
                    sc.set_state(SCE_TCL_OPERATOR);
                    sc.forward_set_state(SCE_TCL_SUBSTITUTION);
                    if at_end {
                        break;
                    }
                    continue;
                }
                b')' => {
                    sc.set_state(SCE_TCL_OPERATOR);
                    sub_paren = false;
                    if at_end {
                        break;
                    }
                    continue;
                }
                b'$' => {
                    if at_end {
                        break;
                    }
                    continue;
                }
                b',' => {
                    sc.set_state(SCE_TCL_OPERATOR);
                    if sub_paren {
                        sc.forward_set_state(SCE_TCL_SUBSTITUTION);
                        advance = false;
                    }
                    if at_end {
                        break;
                    }
                    continue;
                }
                _ => {
                    if !word(c) {
                        sc.set_state(SCE_TCL_DEFAULT);
                        sub_paren = false;
                    }
                }
            }
        } else if comment(sc.state) {
        } else if !word(c) {
            if (sc.state == SCE_TCL_IDENTIFIER && expected) || sc.state == SCE_TCL_MODIFIER {
                let w = sc.current_str();
                let w = w.strip_suffix('\r').unwrap_or(&w);
                let s = w.trim_start_matches(':');
                let quote = sc.state == SCE_TCL_IN_QUOTE;
                if expected {
                    let pick = |style: u8| if quote { SCE_TCL_WORD_IN_QUOTE } else { style };
                    if kw.has("instre1", s) {
                        sc.change_state(pick(SCE_TCL_WORD));
                    } else if kw.has("type1", s) {
                        sc.change_state(pick(SCE_TCL_WORD2));
                    } else if kw.has("instre2", s) {
                        sc.change_state(pick(SCE_TCL_WORD3));
                    } else if kw.has("type2", s) {
                        sc.change_state(pick(SCE_TCL_WORD4));
                    } else if sc.rel(-(s.len() as isize) - 1) == b'{'
                        && kw.has("type3", s)
                        && c == b'}'
                    {
                        sc.change_state(SCE_TCL_EXPAND);
                    }
                    if kw.has("type4", s) {
                        sc.change_state(SCE_TCL_WORD5);
                    } else if kw.has("type5", s) {
                        sc.change_state(SCE_TCL_WORD6);
                    } else if kw.has("type6", s) {
                        sc.change_state(SCE_TCL_WORD7);
                    } else if kw.has("type7", s) {
                        sc.change_state(SCE_TCL_WORD8);
                    }
                }
                expected = false;
                sc.set_state(if quote {
                    SCE_TCL_IN_QUOTE
                } else {
                    SCE_TCL_DEFAULT
                });
            } else if sc.state == SCE_TCL_MODIFIER || sc.state == SCE_TCL_IDENTIFIER {
                sc.set_state(SCE_TCL_DEFAULT);
            }
        }
        if at_end {
            break;
        }
        if sc.at_line_end() {
            line_state = LS_DEFAULT;
            if sc.state == SCE_TCL_IN_QUOTE {
                line_state = LS_OPEN_DOUBLE_QUOTE;
            } else if prev_slash {
                if comment(sc.state) {
                    line_state = LS_OPEN_COMMENT;
                }
            } else if sc.state == SCE_TCL_COMMENT_BOX {
                line_state = LS_COMMENT_BOX;
            }
            sc.set_line_state(
                if sub_brace { LS_BRACE_ONLY } else { 0 }
                    | if expected { LS_COMMAND_EXPECTED } else { 0 }
                    | line_state,
            );
            let next = match line_state {
                LS_COMMENT_BOX => SCE_TCL_COMMENT_BOX,
                LS_OPEN_DOUBLE_QUOTE => SCE_TCL_IN_QUOTE,
                _ => SCE_TCL_DEFAULT,
            };
            sc.forward_set_state(next);
            prev_slash = false;
            visible = false;
            advance = false;
            continue;
        }
        if prev_slash {
            prev_slash = false;
            if c == b'#' && number(sc.ch_next()) {
                sc.forward_set_state(SCE_TCL_NUMBER);
            }
            continue;
        }
        prev_slash = c == b'\\';
        if comment(sc.state) {
            continue;
        }
        if sc.at_line_start() {
            visible = false;
            if sc.state != SCE_TCL_IN_QUOTE && !comment(sc.state) {
                sc.set_state(SCE_TCL_DEFAULT);
                expected = word_start(c) || space(c);
            }
        }
        match sc.state {
            SCE_TCL_NUMBER if !number(c) => sc.set_state(SCE_TCL_DEFAULT),
            SCE_TCL_IN_QUOTE => {
                if c == b'"' {
                    sc.forward_set_state(SCE_TCL_DEFAULT);
                    visible = true;
                    advance = false;
                } else if c == b'[' || c == b']' || c == b'$' {
                    sc.set_state(SCE_TCL_OPERATOR);
                    expected = c == b'[';
                    sc.forward_set_state(SCE_TCL_IN_QUOTE);
                    advance = false;
                }
                continue;
            }
            SCE_TCL_OPERATOR => sc.set_state(SCE_TCL_DEFAULT),
            _ => {}
        }
        if c == b'#' {
            if visible {
                if sc.state != SCE_TCL_IN_QUOTE && expected {
                    sc.set_state(SCE_TCL_COMMENT);
                }
            } else {
                sc.set_state(SCE_TCL_COMMENTLINE);
                if sc.ch_next() == b'~' {
                    sc.set_state(SCE_TCL_BLOCK_COMMENT);
                }
                if sc.at_line_start() && (sc.ch_next() == b'#' || sc.ch_next() == b'-') {
                    sc.set_state(SCE_TCL_COMMENT_BOX);
                }
            }
        }
        if !space(c) {
            visible = true;
        }
        if c == b'\\' {
            prev_slash = true;
            continue;
        }
        if sc.state == SCE_TCL_DEFAULT {
            if word_start(c) {
                sc.set_state(SCE_TCL_IDENTIFIER);
            } else if c.is_ascii_digit() && !word(sc.ch_prev()) {
                sc.set_state(SCE_TCL_NUMBER);
            } else {
                match c {
                    b'"' => sc.set_state(SCE_TCL_IN_QUOTE),
                    b'{' | b'}' => {
                        sc.set_state(SCE_TCL_OPERATOR);
                        expected = true;
                    }
                    b'[' => {
                        expected = true;
                        sc.set_state(SCE_TCL_OPERATOR);
                    }
                    b']' | b'(' | b')' => sc.set_state(SCE_TCL_OPERATOR),
                    b';' => expected = true,
                    b'$' => {
                        sub_paren = false;
                        if sc.ch_next() != b'{' {
                            sc.set_state(SCE_TCL_SUBSTITUTION);
                        } else {
                            sc.set_state(SCE_TCL_OPERATOR);
                            sc.forward();
                            sc.forward_set_state(SCE_TCL_SUB_BRACE);
                            sub_brace = true;
                        }
                    }
                    b'#' => {
                        let p = sc.ch_prev();
                        if (space(p) || super::basic::is_operator(p))
                            && sc.ch_next().is_ascii_hexdigit()
                        {
                            sc.set_state(SCE_TCL_NUMBER);
                        }
                    }
                    b'-' => sc.set_state(if sc.ch_next().is_ascii_digit() {
                        SCE_TCL_NUMBER
                    } else {
                        SCE_TCL_MODIFIER
                    }),
                    _ => {
                        if super::basic::is_operator(c) {
                            sc.set_state(SCE_TCL_OPERATOR);
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------

/// LexVisualProlog (verbatim `@` strings on, back quotes off: the
/// defaults). Letters past ASCII count as identifier characters.
pub fn visualprolog(sc: &mut Sc, kw: &Keywords) {
    const COMMENT: i32 = 1;
    const EMBEDDED: i32 = 2;
    const PLACEHOLDER: i32 = 3;
    #[derive(Default)]
    struct Ls {
        verbatim: bool,
        closing: u8,
        kinds: i32,
    }
    impl Ls {
        fn set(&mut self, v: i32) {
            self.verbatim = (v as u32) >> 31 != 0;
            self.closing = ((v >> 16) & 0x7FFF) as u8;
            self.kinds = v & 0xFFFF;
        }
        fn get(&self) -> i32 {
            ((self.verbatim as u32) << 31) as i32
                | (self.closing as i32) << 16
                | (self.kinds & 0xFFFF)
        }
        fn enter(&mut self, k: i32) {
            if self.kinds < (1 << 28) {
                self.kinds = self.kinds << 2 | k;
            }
        }
        fn leave(&mut self, k: i32) {
            if k == self.current() {
                self.kinds >>= 2;
            }
        }
        fn current(&self) -> i32 {
            self.kinds & 3
        }
        fn kind_of(ks: i32) -> i32 {
            if ks == 0 {
                return 0;
            }
            let k1 = Self::kind_of(ks >> 2);
            let k2 = ks & 3;
            if k1 == EMBEDDED && k2 == COMMENT {
                EMBEDDED
            } else {
                k2
            }
        }
        fn open_verbatim(&mut self, next: u8) -> bool {
            self.closing = match next {
                b'<' => b'>',
                b'>' => b'<',
                b'(' => b')',
                b')' => b'(',
                b'[' => b']',
                b']' => b'[',
                b'{' => b'}',
                b'}' => b'{',
                b'_' | b'.' | b',' | b';' => return false,
                c if c.is_ascii_punctuation() => c,
                _ => return false,
            };
            true
        }
    }
    let lower_letter = |c: u8| c.is_ascii_lowercase();
    let upper_letter = |c: u8| c.is_ascii_uppercase();
    let id = |c: u8| c == b'_' || c.is_ascii_alphanumeric() || c >= 0x80;
    let number = |c: u8| b"0123456789abcdefABCDEFxoXO_".contains(&c);
    let line_end = |sc: &Sc| is_eol(sc.ch()) || sc.at_end();
    let mut before_doc = SCE_VISUALPROLOG_DEFAULT;
    let mut ls = Ls::default();
    if sc.line() >= 1 {
        ls.set(sc.line_state(sc.line() - 1));
    }
    let mut new_state = false;
    while sc.more() {
        let entry_line = sc.line();
        if new_state {
            new_state = false;
            let state = match Ls::kind_of(ls.kinds) {
                COMMENT => SCE_VISUALPROLOG_COMMENT_BLOCK,
                EMBEDDED => SCE_VISUALPROLOG_EMBEDDED,
                PLACEHOLDER => SCE_VISUALPROLOG_PLACEHOLDER,
                _ => SCE_VISUALPROLOG_DEFAULT,
            };
            sc.set_state(state);
        }
        let c = sc.ch();
        let mut state = sc.state;
        if state == SCE_VISUALPROLOG_STRING_ESCAPE_ERROR && sc.at_line_start() {
            sc.set_state(SCE_VISUALPROLOG_DEFAULT);
            state = 0xff;
        }
        match state {
            SCE_VISUALPROLOG_OPERATOR => sc.set_state(SCE_VISUALPROLOG_DEFAULT),
            SCE_VISUALPROLOG_NUMBER => {
                if !number(c) || (c == b'.' && is_digit(sc.ch_next())) {
                    sc.set_state(SCE_VISUALPROLOG_DEFAULT);
                }
            }
            SCE_VISUALPROLOG_IDENTIFIER if !id(c) => {
                let mut s = sc.current_str();
                if s == "end" {
                    let mut p = sc.pos;
                    while sc.at(p) == b' ' {
                        p += 1;
                    }
                    s.clear();
                    while s.len() < 100 && lower_letter(sc.at(p)) {
                        s.push(sc.at(p) as char);
                        p += 1;
                    }
                }
                if kw.has("instre1", &s) {
                    sc.change_state(SCE_VISUALPROLOG_KEY_MAJOR);
                } else if kw.has("instre2", &s) {
                    sc.change_state(SCE_VISUALPROLOG_KEY_MINOR);
                }
                sc.set_state(SCE_VISUALPROLOG_DEFAULT);
            }
            SCE_VISUALPROLOG_VARIABLE | SCE_VISUALPROLOG_ANONYMOUS if !id(c) => {
                sc.set_state(SCE_VISUALPROLOG_DEFAULT)
            }
            SCE_VISUALPROLOG_KEY_DIRECTIVE if !lower_letter(c) => {
                let s = sc.current_str();
                if !kw.has("type1", s.get(1..).unwrap_or("")) {
                    sc.change_state(SCE_VISUALPROLOG_IDENTIFIER);
                }
                sc.set_state(SCE_VISUALPROLOG_DEFAULT);
            }
            SCE_VISUALPROLOG_COMMENT_LINE => {
                if line_end(sc) {
                    sc.set_state(if ls.current() == COMMENT {
                        SCE_VISUALPROLOG_COMMENT_BLOCK
                    } else {
                        SCE_VISUALPROLOG_DEFAULT
                    });
                } else if c == b'@' {
                    before_doc = SCE_VISUALPROLOG_COMMENT_LINE;
                    sc.set_state(SCE_VISUALPROLOG_COMMENT_KEY_ERROR);
                }
            }
            SCE_VISUALPROLOG_COMMENT_BLOCK => {
                if sc.matches("*/") {
                    sc.forward();
                    ls.leave(COMMENT);
                    new_state = true;
                } else if sc.matches("/*") {
                    sc.forward();
                    ls.enter(COMMENT);
                } else if c == b'@' {
                    before_doc = SCE_VISUALPROLOG_COMMENT_BLOCK;
                    sc.set_state(SCE_VISUALPROLOG_COMMENT_KEY_ERROR);
                }
            }
            SCE_VISUALPROLOG_COMMENT_KEY_ERROR if !c.is_ascii_alphabetic() || line_end(sc) => {
                let s = sc.current_str();
                if kw.has("type2", s.get(1..).unwrap_or("")) {
                    sc.change_state(SCE_VISUALPROLOG_COMMENT_KEY);
                }
                if before_doc == SCE_VISUALPROLOG_COMMENT_LINE && line_end(sc) {
                    sc.set_state(if ls.current() == COMMENT {
                        SCE_VISUALPROLOG_COMMENT_BLOCK
                    } else {
                        SCE_VISUALPROLOG_DEFAULT
                    });
                } else {
                    sc.set_state(before_doc);
                    if before_doc == SCE_VISUALPROLOG_COMMENT_BLOCK && sc.matches("*/") {
                        sc.forward();
                        ls.leave(COMMENT);
                        new_state = true;
                    }
                }
            }
            SCE_VISUALPROLOG_STRING_ESCAPE_ERROR
            | SCE_VISUALPROLOG_STRING_ESCAPE
            | SCE_VISUALPROLOG_STRING_QUOTE
            | SCE_VISUALPROLOG_STRING_EOL
            | SCE_VISUALPROLOG_STRING => {
                if state != SCE_VISUALPROLOG_STRING {
                    sc.set_state(SCE_VISUALPROLOG_STRING);
                }
                if line_end(sc) || sc.at_line_end() {
                    if ls.verbatim {
                        sc.set_state(SCE_VISUALPROLOG_STRING_EOL);
                    } else {
                        ls.closing = 0;
                        sc.set_state(SCE_VISUALPROLOG_STRING_ESCAPE_ERROR);
                    }
                } else if c == ls.closing {
                    if ls.verbatim && ls.closing == sc.ch_next() {
                        sc.set_state(SCE_VISUALPROLOG_STRING_ESCAPE);
                        sc.forward();
                    } else {
                        ls.closing = 0;
                        sc.set_state(SCE_VISUALPROLOG_STRING_QUOTE);
                        sc.forward_set_state(SCE_VISUALPROLOG_DEFAULT);
                    }
                } else if !ls.verbatim && c == b'\\' {
                    sc.set_state(SCE_VISUALPROLOG_STRING_ESCAPE_ERROR);
                    sc.forward();
                    if line_end(sc) {
                        sc.forward_set_state(SCE_VISUALPROLOG_DEFAULT);
                    } else if b"\"'\\nlrt".contains(&sc.ch()) {
                        sc.change_state(SCE_VISUALPROLOG_STRING_ESCAPE);
                    } else if sc.ch() == b'u' {
                        let mut n = 0;
                        while n < 4 && is_hex(sc.ch_next()) {
                            sc.forward();
                            n += 1;
                        }
                        if n == 4 {
                            sc.change_state(SCE_VISUALPROLOG_STRING_ESCAPE);
                        }
                    }
                }
            }
            SCE_VISUALPROLOG_EMBEDDED => {
                if sc.matches("|]") {
                    sc.forward();
                    ls.leave(EMBEDDED);
                    new_state = true;
                } else if sc.matches("[|") {
                    sc.forward();
                    ls.enter(EMBEDDED);
                } else if sc.matches("{|") && ls.current() != COMMENT {
                    sc.set_state(SCE_VISUALPROLOG_DEFAULT);
                } else if sc.matches("/*") {
                    sc.forward();
                    ls.enter(COMMENT);
                } else if sc.matches("*/") {
                    sc.forward();
                    ls.leave(COMMENT);
                    new_state = true;
                }
            }
            SCE_VISUALPROLOG_PLACEHOLDER => {
                sc.set_state(if ls.current() == EMBEDDED {
                    SCE_VISUALPROLOG_EMBEDDED
                } else {
                    SCE_VISUALPROLOG_DEFAULT
                });
            }
            _ => {}
        }
        if entry_line != sc.line() {
            sc.set_line_state_of(entry_line, ls.get());
        }
        if line_end(sc) || sc.at_line_end() {
            sc.set_line_state(ls.get());
        }
        if sc.state == SCE_VISUALPROLOG_DEFAULT {
            let c = sc.ch();
            if c == b'@' && ls.open_verbatim(sc.ch_next()) {
                ls.verbatim = true;
                sc.set_state(SCE_VISUALPROLOG_STRING_QUOTE);
                sc.forward();
            } else if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_VISUALPROLOG_NUMBER);
            } else if lower_letter(c) {
                sc.set_state(SCE_VISUALPROLOG_IDENTIFIER);
            } else if upper_letter(c) {
                sc.set_state(SCE_VISUALPROLOG_VARIABLE);
            } else if c == b'_' {
                sc.set_state(SCE_VISUALPROLOG_ANONYMOUS);
            } else if sc.matches("/*") {
                sc.set_state(SCE_VISUALPROLOG_COMMENT_BLOCK);
                ls.enter(COMMENT);
                sc.forward();
            } else if c == b'%' {
                sc.set_state(SCE_VISUALPROLOG_COMMENT_LINE);
            } else if sc.matches("[|") {
                sc.set_state(SCE_VISUALPROLOG_EMBEDDED);
                ls.enter(EMBEDDED);
                sc.forward();
            } else if sc.matches("{|") {
                sc.set_state(SCE_VISUALPROLOG_PLACEHOLDER);
                ls.enter(PLACEHOLDER);
                sc.forward();
            } else if sc.matches("|}") {
                sc.set_state(SCE_VISUALPROLOG_PLACEHOLDER);
                sc.forward();
                if sc.ch_next() == b':' {
                    sc.forward();
                    while id(sc.ch_next()) && !sc.at_end() {
                        sc.forward();
                    }
                }
                ls.leave(PLACEHOLDER);
                new_state = true;
            } else if c == b'\'' || c == b'"' {
                ls.verbatim = false;
                ls.closing = c;
                sc.set_state(SCE_VISUALPROLOG_STRING_QUOTE);
            } else if c == b'#' {
                sc.set_state(SCE_VISUALPROLOG_KEY_DIRECTIVE);
            } else if super::basic::is_operator(c) || c == b'\\' {
                sc.set_state(SCE_VISUALPROLOG_OPERATOR);
            }
        }
        sc.forward();
    }
}
