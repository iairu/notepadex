//! The BASIC family: BlitzBasic, PureBasic and FreeBasic (LexBasic),
//! Visual Basic (LexVB), AutoIt (LexAU3) and Hollywood (LexHollywood).

use super::sce::*;
use super::*;

fn basic_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn basic_operator(c: u8) -> bool {
    c.is_ascii_punctuation() && c != b'"' && c != b'_'
}

/// LexBasic: `comment` is `;` (BlitzBasic, PureBasic) or `'` (FreeBasic).
fn basic(sc: &mut Sc, kw: &Keywords, comment: u8) {
    const CLASSES: [(&str, u8); 4] = [
        ("instre1", SCE_B_KEYWORD),
        ("instre2", SCE_B_KEYWORD2),
        ("type1", SCE_B_KEYWORD3),
        ("type2", SCE_B_KEYWORD4),
    ];
    let mut isfirst = true;
    let mut wasfirst = true;
    // the doc comment a keyword is in
    let mut before_keyword = sc.user as u8;
    while sc.more() {
        'body: {
            match sc.state {
                SCE_B_IDENTIFIER if !basic_ident(sc.ch()) => {
                    if wasfirst && sc.ch() == b':' {
                        sc.change_state(SCE_B_LABEL);
                        sc.forward_set_state(SCE_B_DEFAULT);
                    } else {
                        let s = sc.current_lower();
                        for (class, style) in CLASSES {
                            if kw.has_ci(class, &s) {
                                sc.change_state(style);
                            }
                        }
                        if matches!(sc.ch(), b'.' | b'$' | b'%' | b'#') {
                            sc.set_state(SCE_B_OPERATOR);
                        } else {
                            sc.set_state(SCE_B_DEFAULT);
                        }
                    }
                }
                SCE_B_OPERATOR if !basic_operator(sc.ch()) || sc.ch() == b'#' => {
                    sc.set_state(SCE_B_DEFAULT)
                }
                SCE_B_LABEL | SCE_B_CONSTANT if !basic_ident(sc.ch()) => {
                    sc.set_state(SCE_B_DEFAULT)
                }
                SCE_B_NUMBER if !(is_digit(sc.ch()) || sc.ch() == b'.') => {
                    sc.set_state(SCE_B_DEFAULT)
                }
                SCE_B_HEXNUMBER if !is_hex(sc.ch()) => sc.set_state(SCE_B_DEFAULT),
                SCE_B_BINNUMBER if !matches!(sc.ch(), b'0' | b'1') => sc.set_state(SCE_B_DEFAULT),
                SCE_B_STRING => {
                    if sc.ch() == b'"' {
                        sc.forward_set_state(SCE_B_DEFAULT);
                    }
                    if sc.at_line_end() {
                        sc.change_state(SCE_B_ERROR);
                        sc.set_state(SCE_B_DEFAULT);
                    }
                }
                SCE_B_COMMENT | SCE_B_PREPROCESSOR if sc.at_line_end() => {
                    sc.set_state(SCE_B_DEFAULT)
                }
                SCE_B_DOCLINE => {
                    if sc.at_line_end() {
                        sc.set_state(SCE_B_DEFAULT);
                    } else if (sc.ch() == b'\\' || sc.ch() == b'@')
                        && is_alpha(sc.ch_next())
                        && sc.ch_prev() != b'\\'
                    {
                        before_keyword = sc.state;
                        sc.set_state(SCE_B_DOCKEYWORD);
                    }
                }
                SCE_B_DOCKEYWORD => {
                    if is_space(sc.ch()) && !sc.at_line_end() {
                        sc.set_state(before_keyword);
                    } else if sc.at_line_end() && before_keyword == SCE_B_DOCLINE {
                        sc.set_state(SCE_B_DEFAULT);
                    }
                }
                SCE_B_COMMENTBLOCK | SCE_B_DOCBLOCK => {
                    if sc.matches("'/") {
                        sc.forward();
                        sc.forward_set_state(SCE_B_DEFAULT);
                    } else if sc.state == SCE_B_DOCBLOCK
                        && (sc.ch() == b'\\' || sc.ch() == b'@')
                        && is_alpha(sc.ch_next())
                        && sc.ch_prev() != b'\\'
                    {
                        before_keyword = sc.state;
                        sc.set_state(SCE_B_DOCKEYWORD);
                    }
                }
                _ => {}
            }
            if sc.at_line_start() {
                isfirst = true;
            }
            if sc.state == SCE_B_DEFAULT || sc.state == SCE_B_ERROR {
                let c = sc.ch();
                if isfirst && c == b'.' && comment != b'\'' {
                    sc.set_state(SCE_B_LABEL);
                } else if isfirst && c == b'#' {
                    wasfirst = isfirst;
                    sc.set_state(SCE_B_IDENTIFIER);
                } else if c == comment {
                    if comment == b'\'' && sc.ch_next() == b'$' {
                        sc.set_state(SCE_B_PREPROCESSOR);
                    } else if sc.matches("'*") || sc.matches("'!") {
                        sc.set_state(SCE_B_DOCLINE);
                    } else {
                        sc.set_state(SCE_B_COMMENT);
                    }
                } else if sc.matches("/'") {
                    if sc.matches("/'*") || sc.matches("/'!") {
                        sc.set_state(SCE_B_DOCBLOCK);
                    } else {
                        sc.set_state(SCE_B_COMMENTBLOCK);
                    }
                    sc.forward();
                } else if c == b'"' {
                    sc.set_state(SCE_B_STRING);
                } else if is_digit(c) {
                    sc.set_state(SCE_B_NUMBER);
                } else if c == b'$' || sc.matches_ic("&h") || sc.matches_ic("&o") {
                    sc.set_state(SCE_B_HEXNUMBER);
                    if c == b'&' {
                        sc.forward();
                    }
                } else if c == b'%' || sc.matches_ic("&b") {
                    sc.set_state(SCE_B_BINNUMBER);
                    if c == b'&' {
                        sc.forward();
                    }
                } else if c == b'#' {
                    sc.set_state(SCE_B_CONSTANT);
                } else if basic_operator(c) {
                    sc.set_state(SCE_B_OPERATOR);
                } else if basic_ident(c) {
                    wasfirst = isfirst;
                    sc.set_state(SCE_B_IDENTIFIER);
                } else if !is_space(c) && c != 0 {
                    sc.set_state(SCE_B_ERROR);
                }
            }
            if !is_space(sc.ch()) {
                isfirst = false;
            }
            break 'body;
        }
        sc.user = before_keyword as u64;
        sc.forward();
    }
}

pub fn blitzbasic(sc: &mut Sc, kw: &Keywords) {
    basic(sc, kw, b';')
}

pub fn purebasic(sc: &mut Sc, kw: &Keywords) {
    basic(sc, kw, b';')
}

pub fn freebasic(sc: &mut Sc, kw: &Keywords) {
    basic(sc, kw, b'\'')
}

// ---------------------------------------------------------------------

/// LexVB, as Notepad++ sets it up (Visual Basic, not VBScript).
pub fn vb(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || c == b'.' || c == b'_';
    let word_start = |c: u8| c >= 0x80 || c.is_ascii_alphabetic() || c == b'_';
    let number = |c: u8| c.is_ascii_hexdigit() || matches!(c, b'.' | b'-' | b'+' | b'_');
    let check_identifier = |sc: &mut Sc| {
        let mut skip_type = false;
        if matches!(sc.ch(), b'%' | b'&' | b'@' | b'!' | b'#' | b'$') {
            sc.forward();
            skip_type = true;
        }
        if sc.ch() == b']' {
            sc.forward();
        }
        let mut s = sc.current_lower();
        if skip_type {
            s.pop();
        }
        if s == "rem" {
            sc.change_state(SCE_B_COMMENT);
        } else {
            for (class, style) in [
                ("instre1", SCE_B_KEYWORD),
                ("instre2", SCE_B_KEYWORD2),
                ("type1", SCE_B_KEYWORD3),
                ("type2", SCE_B_KEYWORD4),
            ] {
                if kw.has_ci(class, &s) {
                    sc.change_state(style);
                    break;
                }
            }
            sc.set_state(SCE_B_DEFAULT);
        }
    };
    const FILENUMBER: u8 = 100;
    if matches!(
        sc.state,
        SCE_B_STRINGEOL | SCE_B_COMMENT | SCE_B_PREPROCESSOR
    ) {
        sc.state = SCE_B_DEFAULT;
    }
    let mut visible = 0;
    let mut file_digits = 0;
    while sc.more() {
        match sc.state {
            SCE_B_OPERATOR => sc.set_state(SCE_B_DEFAULT),
            SCE_B_IDENTIFIER if !word(sc.ch()) => check_identifier(sc),
            SCE_B_NUMBER if !number(sc.ch()) => sc.set_state(SCE_B_DEFAULT),
            SCE_B_STRING => {
                if sc.ch() == b'"' {
                    if sc.ch_next() == b'"' {
                        sc.forward();
                    } else {
                        if lower(sc.ch_next()) == b'c' {
                            sc.forward();
                        }
                        sc.forward_set_state(SCE_B_DEFAULT);
                    }
                } else if sc.at_line_end() {
                    visible = 0;
                    sc.change_state(SCE_B_STRINGEOL);
                    sc.forward_set_state(SCE_B_DEFAULT);
                }
            }
            SCE_B_COMMENT | SCE_B_PREPROCESSOR if sc.at_line_end() => {
                visible = 0;
                sc.forward_set_state(SCE_B_DEFAULT);
            }
            FILENUMBER => {
                let c = sc.ch();
                if is_digit(c) {
                    file_digits += 1;
                    if file_digits > 3 {
                        sc.change_state(SCE_B_DATE);
                    }
                } else if c == b'\r' || c == b'\n' || c == b',' {
                    sc.change_state(SCE_B_NUMBER);
                    sc.set_state(SCE_B_DEFAULT);
                } else if c == b'#' {
                    sc.change_state(SCE_B_DATE);
                    sc.forward_set_state(SCE_B_DEFAULT);
                } else {
                    sc.change_state(SCE_B_DATE);
                }
                if sc.state != FILENUMBER {
                    file_digits = 0;
                }
            }
            SCE_B_DATE => {
                if sc.at_line_end() {
                    visible = 0;
                    sc.change_state(SCE_B_STRINGEOL);
                    sc.forward_set_state(SCE_B_DEFAULT);
                } else if sc.ch() == b'#' {
                    sc.forward_set_state(SCE_B_DEFAULT);
                }
            }
            _ => {}
        }
        if sc.state == SCE_B_DEFAULT {
            let c = sc.ch();
            let n = lower(sc.ch_next());
            if c == b'\'' {
                sc.set_state(SCE_B_COMMENT);
            } else if c == b'"' {
                sc.set_state(SCE_B_STRING);
            } else if c == b'#' && visible == 0 {
                sc.set_state(SCE_B_PREPROCESSOR);
            } else if c == b'#' {
                sc.set_state(FILENUMBER);
            } else if c == b'&' && matches!(n, b'h' | b'o' | b'b') {
                sc.set_state(SCE_B_NUMBER);
                sc.forward();
            } else if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_B_NUMBER);
            } else if word_start(c) || c == b'[' {
                sc.set_state(SCE_B_IDENTIFIER);
            } else if is_operator(c) || c == b'\\' {
                sc.set_state(SCE_B_OPERATOR);
            }
        }
        if sc.at_line_end() {
            visible = 0;
        } else if !is_space(sc.ch()) {
            visible += 1;
        }
        sc.forward();
    }
    if sc.state == SCE_B_IDENTIFIER && !word(sc.ch()) {
        check_identifier(sc);
    }
}

/// Lexilla's `isoperator`.
pub fn is_operator(c: u8) -> bool {
    matches!(
        c,
        b'%' | b'^'
            | b'&'
            | b'*'
            | b'('
            | b')'
            | b'-'
            | b'+'
            | b'='
            | b'|'
            | b'{'
            | b'}'
            | b'['
            | b']'
            | b':'
            | b';'
            | b'<'
            | b'>'
            | b','
            | b'/'
            | b'?'
            | b'!'
            | b'.'
            | b'~'
    )
}

// ---------------------------------------------------------------------

/// LexAU3: AutoIt.
pub fn autoit(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c < 0x80 && (c.is_ascii_alphanumeric() || c == b'_');
    let word_start = |c: u8| {
        c < 0x80 && (c.is_ascii_alphanumeric() || matches!(c, b'_' | b'@' | b'#' | b'$' | b'.'))
    };
    let op = |c: u8| {
        matches!(
            c,
            b'+' | b'-'
                | b'*'
                | b'/'
                | b'&'
                | b'^'
                | b'='
                | b'<'
                | b'>'
                | b'('
                | b')'
                | b'['
                | b']'
                | b','
        )
    };
    // a line that ends in ` _` goes on on the next
    let continued = |sc: &Sc, pos: usize| {
        let end = sc.line_end_of(pos);
        let line = &sc.text[sc.line_start_of(pos)..end];
        let code = match line.iter().position(|&c| c == b';') {
            Some(i) => &line[..i],
            None => line,
        };
        code.trim_ascii_end().ends_with(b"_")
    };
    // the quote a string started with: 1 `"`, 2 `'`, 3 `<` of #include
    let mut si = (sc.user & 0xff) as u8;
    let mut ni = 0u8;
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_AU3_COMMENTBLOCK => {
                // ends at a line that starts with #ce
                if sc.at_line_start() {
                    let rest = sc.text[sc.pos..sc.line_end_of(sc.pos)].trim_ascii_start();
                    let rest = String::from_utf8_lossy(rest).to_ascii_lowercase();
                    let w: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '#' || *c == '-')
                        .collect();
                    if w == "#ce" || w == "#comments-end" {
                        let end = sc.line_end_of(sc.pos);
                        while sc.pos < end {
                            sc.forward();
                        }
                        sc.set_state(SCE_AU3_DEFAULT);
                    }
                }
            }
            SCE_AU3_COMMENT if sc.at_line_end() => sc.set_state(SCE_AU3_DEFAULT),
            SCE_AU3_OPERATOR => {
                if sc.ch_prev() == b'.' && word(c) {
                    sc.set_state(SCE_AU3_COMOBJ);
                } else {
                    sc.set_state(SCE_AU3_DEFAULT);
                }
            }
            SCE_AU3_SPECIAL => {
                if c == b';' {
                    sc.set_state(SCE_AU3_COMMENT);
                }
                if sc.at_line_end() {
                    sc.set_state(SCE_AU3_DEFAULT);
                }
            }
            SCE_AU3_KEYWORD => {
                let s = sc.current_lower();
                let dash_ok = c == b'-' && (s == "#comments" || s == "#include");
                if !(word(c) || dash_ok) && c != b'$' {
                    if s == "#cs" || s == "#comments-start" {
                        sc.change_state(SCE_AU3_COMMENTBLOCK);
                        sc.set_state(SCE_AU3_COMMENTBLOCK);
                    } else if kw.has_ci("instre1", &s) {
                        sc.set_state(SCE_AU3_DEFAULT);
                    } else if kw.has_ci("instre2", &s) {
                        sc.change_state(SCE_AU3_FUNCTION);
                        sc.set_state(SCE_AU3_DEFAULT);
                    } else if kw.has_ci("type1", &s) {
                        sc.change_state(SCE_AU3_MACRO);
                        sc.set_state(SCE_AU3_DEFAULT);
                    } else if kw.has_ci("type3", &s) {
                        sc.change_state(SCE_AU3_PREPROCESSOR);
                        sc.set_state(SCE_AU3_DEFAULT);
                        if s == "#include" {
                            si = 3;
                        }
                    } else if kw.has_ci("type4", &s) {
                        sc.change_state(SCE_AU3_SPECIAL);
                        sc.set_state(SCE_AU3_SPECIAL);
                    } else if kw.has_ci("type5", &s) && !op(c) {
                        sc.change_state(SCE_AU3_EXPAND);
                        sc.set_state(SCE_AU3_DEFAULT);
                    } else if s == "_" {
                        sc.change_state(SCE_AU3_OPERATOR);
                        sc.set_state(SCE_AU3_DEFAULT);
                    } else {
                        sc.change_state(SCE_AU3_DEFAULT);
                        sc.set_state(SCE_AU3_DEFAULT);
                    }
                }
                if sc.at_line_end() {
                    sc.set_state(SCE_AU3_DEFAULT);
                }
            }
            SCE_AU3_NUMBER => {
                let s = sc.current();
                if s == b"0" && (c == b'x' || c == b'X') && ni == 0 {
                    ni = 2;
                } else if is_digit(sc.ch_prev()) && (c == b'e' || c == b'E') && ni <= 1 {
                    ni = 3;
                } else if ni == 2 && is_hex(c) {
                } else if c == b'.' {
                    ni = if ni == 0 { 1 } else { 9 };
                } else if !is_digit(c) {
                    if ni == 9 {
                        sc.change_state(SCE_AU3_DEFAULT);
                    }
                    sc.set_state(SCE_AU3_DEFAULT);
                }
            }
            SCE_AU3_VARIABLE => {
                if c == b'.' && !is_digit(sc.ch_next()) {
                    sc.set_state(SCE_AU3_OPERATOR);
                } else if !word(c) {
                    sc.set_state(SCE_AU3_DEFAULT);
                }
            }
            SCE_AU3_COMOBJ if !word(c) => sc.set_state(SCE_AU3_DEFAULT),
            SCE_AU3_STRING | SCE_AU3_SENT => {
                if sc.state == SCE_AU3_SENT {
                    // a Send key: {ENTER}, +, !, ^, #
                    let s = sc.current();
                    if s.first() == Some(&b'{') {
                        if c == b'}' {
                            sc.forward_set_state(SCE_AU3_STRING);
                        } else if sc.at_line_end() {
                            sc.set_state(SCE_AU3_STRING);
                        }
                    } else {
                        sc.set_state(SCE_AU3_STRING);
                    }
                }
                let c = sc.ch();
                if sc.state == SCE_AU3_STRING {
                    if (si == 1 && c == b'"') || (si == 2 && c == b'\'') || (si == 3 && c == b'>') {
                        sc.forward_set_state(SCE_AU3_DEFAULT);
                        si = 0;
                    } else if sc.at_line_end() {
                        si = 0;
                        if !continued(sc, sc.pos) {
                            sc.set_state(SCE_AU3_DEFAULT);
                        }
                    } else if si != 3 && matches!(c, b'{' | b'+' | b'!' | b'^' | b'#') {
                        sc.set_state(SCE_AU3_SENT);
                    }
                }
            }
            _ => {}
        }
        if sc.state == SCE_AU3_DEFAULT {
            let c = sc.ch();
            if c == b';' {
                sc.set_state(SCE_AU3_COMMENT);
            } else if c == b'#' {
                sc.set_state(SCE_AU3_KEYWORD);
            } else if c == b'$' {
                sc.set_state(SCE_AU3_VARIABLE);
            } else if c == b'.' && !is_digit(sc.ch_next()) {
                sc.set_state(SCE_AU3_OPERATOR);
            } else if c == b'@' {
                sc.set_state(SCE_AU3_KEYWORD);
            } else if c == b'"' {
                sc.set_state(SCE_AU3_STRING);
                si = 1;
            } else if c == b'\'' {
                sc.set_state(SCE_AU3_STRING);
                si = 2;
            } else if c == b'<' && si == 3 {
                sc.set_state(SCE_AU3_STRING);
            } else if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_AU3_NUMBER);
                ni = 0;
            } else if word_start(c) {
                sc.set_state(SCE_AU3_KEYWORD);
            } else if op(c) {
                sc.set_state(SCE_AU3_OPERATOR);
            } else if sc.at_line_end() {
                sc.set_state(SCE_AU3_DEFAULT);
            }
        }
        if sc.at_line_end() && sc.state != SCE_AU3_STRING {
            si = 0;
        }
        sc.user = si as u64;
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexHollywood.
pub fn hollywood(sc: &mut Sc, kw: &Keywords) {
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let op = |c: u8| {
        c < 128 && c.is_ascii_punctuation() && !matches!(c, b'"' | b'_' | b'$' | b'#' | b'@' | b';')
    };
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_HOLLYWOOD_IDENTIFIER if !ident(c) => {
                let s = sc.current_lower();
                for (class, style) in [
                    ("instre1", SCE_HOLLYWOOD_KEYWORD),
                    ("instre2", SCE_HOLLYWOOD_STDAPI),
                    ("type1", SCE_HOLLYWOOD_PLUGINAPI),
                    ("type2", SCE_HOLLYWOOD_PLUGINMETHOD),
                ] {
                    if kw.has_ci(class, &s) {
                        sc.change_state(style);
                    }
                }
                sc.set_state(SCE_HOLLYWOOD_DEFAULT);
            }
            SCE_HOLLYWOOD_OPERATOR => sc.set_state(SCE_HOLLYWOOD_DEFAULT),
            SCE_HOLLYWOOD_PREPROCESSOR | SCE_HOLLYWOOD_CONSTANT if !ident(c) => {
                sc.set_state(SCE_HOLLYWOOD_DEFAULT)
            }
            SCE_HOLLYWOOD_NUMBER if !(is_digit(c) || c == b'.') => {
                sc.set_state(SCE_HOLLYWOOD_DEFAULT)
            }
            SCE_HOLLYWOOD_HEXNUMBER if !is_hex(c) => sc.set_state(SCE_HOLLYWOOD_DEFAULT),
            SCE_HOLLYWOOD_STRING => {
                if c == b'\\' {
                    sc.forward();
                } else if c == b'"' {
                    sc.forward_set_state(SCE_HOLLYWOOD_DEFAULT);
                } else if sc.at_line_end() {
                    sc.set_state(SCE_HOLLYWOOD_DEFAULT);
                }
            }
            SCE_HOLLYWOOD_COMMENT if sc.at_line_end() => sc.set_state(SCE_HOLLYWOOD_DEFAULT),
            SCE_HOLLYWOOD_COMMENTBLOCK if sc.matches("*/") => {
                sc.forward();
                sc.forward_set_state(SCE_HOLLYWOOD_DEFAULT);
            }
            SCE_HOLLYWOOD_STRINGBLOCK if sc.matches("]]") => {
                sc.forward();
                sc.forward_set_state(SCE_HOLLYWOOD_DEFAULT);
            }
            _ => {}
        }
        if sc.state == SCE_HOLLYWOOD_DEFAULT {
            let c = sc.ch();
            if c == b';' {
                sc.set_state(SCE_HOLLYWOOD_COMMENT);
            } else if sc.matches("/*") {
                sc.set_state(SCE_HOLLYWOOD_COMMENTBLOCK);
                sc.forward();
            } else if sc.matches("[[") {
                sc.set_state(SCE_HOLLYWOOD_STRINGBLOCK);
                sc.forward();
            } else if c == b'"' {
                sc.set_state(SCE_HOLLYWOOD_STRING);
            } else if c == b'$' {
                sc.set_state(SCE_HOLLYWOOD_HEXNUMBER);
            } else if sc.matches_ic("0x") {
                sc.set_state(SCE_HOLLYWOOD_HEXNUMBER);
                sc.forward();
            } else if c == b'.' && is_digit(sc.ch_next()) || is_digit(c) {
                sc.set_state(SCE_HOLLYWOOD_NUMBER);
            } else if c == b'#' {
                sc.set_state(SCE_HOLLYWOOD_CONSTANT);
            } else if c == b'@' {
                sc.set_state(SCE_HOLLYWOOD_PREPROCESSOR);
            } else if op(c) {
                sc.set_state(SCE_HOLLYWOOD_OPERATOR);
            } else if ident(c) {
                sc.set_state(SCE_HOLLYWOOD_IDENTIFIER);
            }
        }
        sc.forward();
    }
}
