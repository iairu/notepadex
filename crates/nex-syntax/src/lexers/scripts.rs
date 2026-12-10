//! ASN.1, AviSynth, COBOL, Csound, Forth, Gui4Cli, Inno Setup, KiXtart,
//! MMIXAL, nnCron and PostScript.

use super::basic::is_operator;
use super::sce::*;
use super::*;

/// LexAsn1.
pub fn asn1(sc: &mut Sc, kw: &Keywords) {
    let num = |c: u8| c.is_ascii_digit();
    let chr = |c: u8| c == b'-' || c.is_ascii_alphanumeric();
    while sc.more() {
        let mut redo = true;
        while redo {
            redo = false;
            let c = sc.ch();
            match sc.state {
                SCE_ASN1_DEFAULT => {
                    if c == b'-' && sc.ch_next() == b'-' {
                        sc.set_state(SCE_ASN1_COMMENT);
                    } else if c == b'"' {
                        sc.set_state(SCE_ASN1_STRING);
                    } else if num(c) {
                        sc.set_state(SCE_ASN1_SCALAR);
                    } else if chr(c) {
                        sc.set_state(SCE_ASN1_IDENTIFIER);
                    } else if c == b':' {
                        sc.set_state(SCE_ASN1_OPERATOR);
                    }
                }
                SCE_ASN1_COMMENT => {
                    if c == b'\r' || c == b'\n' {
                        sc.set_state(SCE_ASN1_DEFAULT);
                    }
                }
                SCE_ASN1_IDENTIFIER if !chr(c) => {
                    let s = sc.current_str();
                    for (class, style) in [
                        ("instre1", SCE_ASN1_KEYWORD),
                        ("instre2", SCE_ASN1_ATTRIBUTE),
                        ("type1", SCE_ASN1_DESCRIPTOR),
                        ("type2", SCE_ASN1_TYPE),
                    ] {
                        if kw.has_ci(class, &s) {
                            sc.change_state(style);
                            break;
                        }
                    }
                    sc.set_state(SCE_ASN1_DEFAULT);
                }
                SCE_ASN1_STRING if c == b'"' => {
                    sc.forward_set_state(SCE_ASN1_DEFAULT);
                    redo = true;
                }
                SCE_ASN1_SCALAR if !num(c) => sc.set_state(SCE_ASN1_DEFAULT),
                SCE_ASN1_OPERATOR => {
                    if c == b'{' {
                        while !sc.at_end() {
                            let c = sc.ch();
                            if num(c) && (!chr(sc.ch_prev()) || num(sc.ch_prev())) {
                                sc.set_state(SCE_ASN1_OID);
                            } else if chr(c) {
                                sc.set_state(SCE_ASN1_IDENTIFIER);
                            } else {
                                sc.set_state(SCE_ASN1_DEFAULT);
                            }
                            if c == b'}' {
                                break;
                            }
                            sc.forward();
                        }
                    } else if num(c) {
                        while !sc.at_end() {
                            if num(sc.ch()) {
                                sc.set_state(SCE_ASN1_OID);
                            } else {
                                sc.set_state(SCE_ASN1_DEFAULT);
                                break;
                            }
                            sc.forward();
                        }
                    } else if c != b':' && c != b'=' && c != b' ' {
                        sc.state = SCE_ASN1_DEFAULT;
                        sc.set_state(SCE_ASN1_DEFAULT);
                        redo = true;
                    }
                }
                _ => {}
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexAVS: AviSynth.
pub fn avs(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c < 0x80 && (c.is_ascii_alphanumeric() || c == b'_');
    let word_start =
        |c: u8| c.is_ascii_alphabetic() || !matches!(c, b' ' | b'\n' | b'(' | b'.' | b',');
    let number = |c: u8| c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+');
    let mut level = sc.user as i32;
    if sc.state == SCE_AVS_COMMENTLINE {
        sc.state = SCE_AVS_DEFAULT;
    }
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_AVS_OPERATOR => sc.set_state(SCE_AVS_DEFAULT),
            SCE_AVS_NUMBER if !number(c) => sc.set_state(SCE_AVS_DEFAULT),
            SCE_AVS_IDENTIFIER if !word(c) => {
                let s = sc.current_lower();
                for (class, style) in [
                    ("instre1", SCE_AVS_KEYWORD),
                    ("instre2", SCE_AVS_FILTER),
                    ("type1", SCE_AVS_PLUGIN),
                    ("type2", SCE_AVS_FUNCTION),
                    ("type3", SCE_AVS_CLIPPROP),
                    ("type4", SCE_AVS_USERDFN),
                ] {
                    if kw.has_ci(class, &s) {
                        sc.change_state(style);
                        break;
                    }
                }
                sc.set_state(SCE_AVS_DEFAULT);
            }
            SCE_AVS_COMMENTBLOCK | SCE_AVS_COMMENTBLOCKN => {
                let (open, close) = if sc.state == SCE_AVS_COMMENTBLOCK {
                    ("/*", "*/")
                } else {
                    ("[*", "*]")
                };
                if sc.matches(open) {
                    level += 1;
                    sc.forward();
                } else if sc.matches(close) && level > 0 {
                    level -= 1;
                    sc.forward();
                    if level == 0 {
                        sc.forward_set_state(SCE_AVS_DEFAULT);
                    }
                }
            }
            SCE_AVS_COMMENTLINE if sc.at_line_end() => sc.forward_set_state(SCE_AVS_DEFAULT),
            SCE_AVS_STRING if c == b'"' => sc.forward_set_state(SCE_AVS_DEFAULT),
            SCE_AVS_TRIPLESTRING if sc.matches("\"\"\"") => {
                sc.forward_n(2);
                sc.forward_set_state(SCE_AVS_DEFAULT);
            }
            _ => {}
        }
        if sc.state == SCE_AVS_DEFAULT {
            let c = sc.ch();
            if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_AVS_NUMBER);
            } else if c == b',' && is_digit(sc.ch_next()) {
                sc.forward();
                sc.set_state(SCE_AVS_NUMBER);
            } else if sc.matches("/*") {
                level = 1;
                sc.set_state(SCE_AVS_COMMENTBLOCK);
                sc.forward();
            } else if sc.matches("[*") {
                level = 1;
                sc.set_state(SCE_AVS_COMMENTBLOCKN);
                sc.forward();
            } else if c == b'#' {
                sc.set_state(SCE_AVS_COMMENTLINE);
            } else if c == b'"' {
                if sc.matches("\"\"\"") {
                    sc.set_state(SCE_AVS_TRIPLESTRING);
                    sc.forward_n(2);
                } else {
                    sc.set_state(SCE_AVS_STRING);
                }
            } else if is_operator(c) {
                sc.set_state(SCE_AVS_OPERATOR);
            } else if word_start(c) && !is_space(c) {
                sc.set_state(SCE_AVS_IDENTIFIER);
            }
        }
        sc.user = level as u64;
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexCOBOL, with the fixed format's columns (`*` in column 7 is a
/// comment).
pub fn cobol(sc: &mut Sc, kw: &Keywords) {
    let word_char = |c: u8| c.is_ascii_alphanumeric() || c == b'-';
    let word_start = |c: u8| c.is_ascii_alphanumeric();
    if sc.state == SCE_COBOL_CHARACTER {
        sc.state = SCE_COBOL_DEFAULT;
    }
    while sc.more() {
        let c = sc.ch();
        let next = sc.ch_next();
        let column = sc.pos - sc.line_start_of(sc.pos);
        match sc.state {
            SCE_COBOL_IDENTIFIER if !word_char(c) => {
                let s = sc.current_lower();
                let b = s.as_bytes();
                let mut style = SCE_COBOL_IDENTIFIER;
                if b[0].is_ascii_digit() || b[0] == b'.' || b[0] == b'v' {
                    style = SCE_COBOL_NUMBER;
                    if b[1..]
                        .iter()
                        .any(|&p| !p.is_ascii_digit() && p != b'v' && word_char(p))
                    {
                        style = SCE_COBOL_IDENTIFIER;
                    }
                }
                if style == SCE_COBOL_IDENTIFIER {
                    if kw.has_ci("instre1", &s) {
                        style = SCE_COBOL_WORD;
                    } else if kw.has_ci("instre2", &s) {
                        style = SCE_COBOL_WORD2;
                    } else if kw.has_ci("type1", &s) {
                        style = SCE_COBOL_WORD3;
                    }
                }
                sc.change_state(style);
                sc.set_state(SCE_COBOL_DEFAULT);
            }
            SCE_COBOL_PREPROCESSOR
            | SCE_COBOL_COMMENT
            | SCE_COBOL_COMMENTLINE
            | SCE_COBOL_COMMENTDOC
                if sc.at_line_end() =>
            {
                sc.set_state(SCE_COBOL_DEFAULT)
            }
            SCE_COBOL_STRING => {
                if c == b'"' {
                    sc.forward_set_state(SCE_COBOL_DEFAULT);
                } else if sc.at_line_end() {
                    sc.set_state(SCE_COBOL_DEFAULT);
                }
            }
            SCE_COBOL_CHARACTER => {
                if c == b'\'' {
                    sc.forward_set_state(SCE_COBOL_DEFAULT);
                } else if sc.at_line_end() {
                    sc.set_state(SCE_COBOL_DEFAULT);
                }
            }
            _ => {}
        }
        if sc.state == SCE_COBOL_DEFAULT {
            let c = sc.ch();
            if word_start(c) || (c == b'$' && is_alpha(next)) {
                sc.set_state(SCE_COBOL_IDENTIFIER);
            } else if column == 6 && (c == b'*' || c == b'/') {
                sc.set_state(SCE_COBOL_COMMENTLINE);
            } else if c == b'*' && next == b'>' {
                sc.set_state(SCE_COBOL_COMMENTLINE);
            } else if column == 0 && (c == b'*' || c == b'/') {
                sc.set_state(if next == b'*' {
                    SCE_COBOL_COMMENTDOC
                } else {
                    SCE_COBOL_COMMENTLINE
                });
            } else if c == b'"' {
                sc.set_state(SCE_COBOL_STRING);
            } else if c == b'\'' {
                sc.set_state(SCE_COBOL_CHARACTER);
            } else if c == b'?' && column == 0 {
                sc.set_state(SCE_COBOL_PREPROCESSOR);
            } else if is_operator(c) {
                sc.set_state(SCE_COBOL_OPERATOR);
                sc.forward_set_state(SCE_COBOL_DEFAULT);
                continue;
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexCsound.
pub fn csound(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c < 0x80 && (c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'?'));
    let word_start = |c: u8| {
        c < 0x80
            && (c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'%' | b'@' | b'$' | b'?'))
    };
    let op = |c: u8| {
        matches!(
            c,
            b'*' | b'/'
                | b'-'
                | b'+'
                | b'('
                | b')'
                | b'='
                | b'^'
                | b'['
                | b']'
                | b'<'
                | b'&'
                | b'>'
                | b','
                | b'|'
                | b'~'
                | b'%'
                | b':'
        )
    };
    if sc.state == SCE_CSOUND_STRINGEOL {
        sc.state = SCE_CSOUND_DEFAULT;
    }
    while sc.more() {
        if sc.ch() == b'\\' && is_eol(sc.ch_next()) {
            sc.forward();
            if sc.ch() == b'\r' && sc.ch_next() == b'\n' {
                sc.forward();
            }
            sc.forward();
            continue;
        }
        let c = sc.ch();
        match sc.state {
            SCE_CSOUND_OPERATOR if !op(c) => sc.set_state(SCE_CSOUND_DEFAULT),
            SCE_CSOUND_NUMBER if !word(c) => sc.set_state(SCE_CSOUND_DEFAULT),
            SCE_CSOUND_IDENTIFIER if !word(c) => {
                let s = sc.current_str();
                if kw.has_ci("instre1", &s) {
                    sc.change_state(SCE_CSOUND_OPCODE);
                } else if kw.has_ci("instre2", &s) {
                    sc.change_state(SCE_CSOUND_HEADERSTMT);
                } else if kw.has_ci("type1", &s) {
                    sc.change_state(SCE_CSOUND_USERKEYWORD);
                } else {
                    match s.as_bytes()[0] {
                        b'p' => sc.change_state(SCE_CSOUND_PARAM),
                        b'a' => sc.change_state(SCE_CSOUND_ARATE_VAR),
                        b'k' => sc.change_state(SCE_CSOUND_KRATE_VAR),
                        b'i' => sc.change_state(SCE_CSOUND_IRATE_VAR),
                        b'g' => sc.change_state(SCE_CSOUND_GLOBAL_VAR),
                        _ => {}
                    }
                }
                sc.set_state(SCE_CSOUND_DEFAULT);
            }
            SCE_CSOUND_COMMENT if sc.at_line_end() => sc.set_state(SCE_CSOUND_DEFAULT),
            SCE_CSOUND_ARATE_VAR | SCE_CSOUND_KRATE_VAR | SCE_CSOUND_IRATE_VAR if !word(c) => {
                sc.set_state(SCE_CSOUND_DEFAULT)
            }
            _ => {}
        }
        if sc.state == SCE_CSOUND_DEFAULT {
            let c = sc.ch();
            if c == b';' {
                sc.set_state(SCE_CSOUND_COMMENT);
            } else if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_CSOUND_NUMBER);
            } else if word_start(c) {
                sc.set_state(SCE_CSOUND_IDENTIFIER);
            } else if op(c) {
                sc.set_state(SCE_CSOUND_OPERATOR);
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexForth.
pub fn forth(sc: &mut Sc, kw: &Keywords) {
    let word_start = |c: u8| {
        c < 0x80
            && (c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    b'!' | b'#'
                        | b'\''
                        | b'('
                        | b'*'
                        | b'+'
                        | b','
                        | b'-'
                        | b'.'
                        | b'/'
                        | b'<'
                        | b'='
                        | b'>'
                        | b'?'
                        | b'@'
                        | b'['
                        | b'\\'
                        | b']'
                        | b'_'
                ))
    };
    let num_char = |c: u8| c.is_ascii_hexdigit() || matches!(c, b'.' | b'e' | b'E');
    let space = |c: u8| c < 0x80 && is_space(c);
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_FORTH_COMMENT if sc.at_line_end() => sc.set_state(SCE_FORTH_DEFAULT),
            SCE_FORTH_COMMENT_ML if c == b')' => sc.forward_set_state(SCE_FORTH_DEFAULT),
            SCE_FORTH_IDENTIFIER | SCE_FORTH_NUMBER => {
                if space(c) || sc.at_end() {
                    let s = sc.current_lower();
                    let mut new = if sc.state == SCE_FORTH_NUMBER {
                        SCE_FORTH_NUMBER
                    } else {
                        SCE_FORTH_DEFAULT
                    };
                    if kw.has_ci("instre1", &s) {
                        sc.change_state(SCE_FORTH_CONTROL);
                    } else if kw.has_ci("instre2", &s) {
                        sc.change_state(SCE_FORTH_KEYWORD);
                    } else if kw.has_ci("type1", &s) {
                        sc.change_state(SCE_FORTH_DEFWORD);
                    } else if kw.has_ci("type2", &s) {
                        sc.change_state(SCE_FORTH_PREWORD1);
                    } else if kw.has_ci("type3", &s) {
                        sc.change_state(SCE_FORTH_PREWORD2);
                    } else if kw.has_ci("type4", &s) {
                        sc.change_state(SCE_FORTH_STRING);
                        new = SCE_FORTH_STRING;
                    }
                    sc.set_state(new);
                }
                if sc.state == SCE_FORTH_NUMBER {
                    if space(c) {
                        sc.set_state(SCE_FORTH_DEFAULT);
                    } else if !num_char(c) {
                        sc.change_state(SCE_FORTH_IDENTIFIER);
                    }
                }
            }
            SCE_FORTH_STRING if c == b'"' => sc.forward_set_state(SCE_FORTH_DEFAULT),
            SCE_FORTH_LOCALE if c == b'}' => sc.forward_set_state(SCE_FORTH_DEFAULT),
            SCE_FORTH_DEFWORD if space(c) => sc.set_state(SCE_FORTH_DEFAULT),
            _ => {}
        }
        if sc.state == SCE_FORTH_DEFAULT {
            let c = sc.ch();
            let n = sc.ch_next();
            let before = sc.at_line_start() || space(sc.ch_prev());
            let after = is_eol(n) || n == 0 || space(n);
            if c == b'\\' && before && space(n) {
                sc.set_state(SCE_FORTH_COMMENT);
            } else if c == b'(' && before && after {
                sc.set_state(SCE_FORTH_COMMENT_ML);
            } else if c == b'$' && is_hex(n) {
                sc.set_state(SCE_FORTH_NUMBER);
                while is_hex(sc.ch_next()) {
                    sc.forward();
                }
            } else if c == b'%' && (n == b'0' || n == b'1') {
                sc.set_state(SCE_FORTH_NUMBER);
                while matches!(sc.ch_next(), b'0' | b'1') {
                    sc.forward();
                }
            } else if is_hex(c) || ((c == b'.' || c == b'-') && is_hex(n)) {
                sc.set_state(SCE_FORTH_NUMBER);
            } else if word_start(c) {
                sc.set_state(SCE_FORTH_IDENTIFIER);
            } else if c == b'{' {
                sc.set_state(SCE_FORTH_LOCALE);
            } else if c == b':' && is_space(n) {
                sc.set_state(SCE_FORTH_DEFWORD);
                while is_space(sc.ch_next()) && !sc.at_line_end() {
                    sc.forward();
                }
            } else if c == b';' && before && after {
                sc.set_state(SCE_FORTH_DEFWORD);
                sc.forward_set_state(SCE_FORTH_DEFAULT);
                continue;
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexGui4Cli: the first word of a command is a global, an event, an
/// attribute, a control or a command.
pub fn gui4cli(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c < 0x80 && (c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'\\'));
    let op = |c: u8| {
        matches!(
            c,
            b'*' | b'/'
                | b'-'
                | b'+'
                | b'('
                | b')'
                | b'='
                | b'%'
                | b'['
                | b']'
                | b'<'
                | b'>'
                | b','
                | b';'
                | b':'
        )
    };
    let first_word = |sc: &mut Sc| {
        while !sc.at_end() && is_space(sc.ch()) {
            sc.forward();
        }
        sc.set_state(SCE_GC_DEFAULT);
        if !word(sc.ch()) {
            return;
        }
        while !sc.at_end() && !is_space(sc.ch()) && !op(sc.ch()) {
            sc.forward();
        }
        let s = sc.current_str().to_ascii_uppercase();
        let has = |class: &str| kw.has_ci(class, &s) || kw.has_ci(class, &s.to_ascii_lowercase());
        let style = if has("instre1") {
            SCE_GC_GLOBAL
        } else if has("type1") {
            SCE_GC_ATTRIBUTE
        } else if has("type2") {
            SCE_GC_CONTROL
        } else if has("type3") {
            SCE_GC_COMMAND
        } else if has("instre2") {
            SCE_GC_EVENT
        } else {
            SCE_GC_DEFAULT
        };
        sc.change_state(style);
        sc.set_state(SCE_GC_DEFAULT);
    };
    let mut quote = (sc.user & 0xff) as u8;
    while sc.more() {
        if sc.at_line_start() && sc.state != SCE_GC_COMMENTBLOCK && sc.state != SCE_GC_STRING {
            if sc.state == SCE_GC_COMMENTLINE {
                sc.set_state(SCE_GC_DEFAULT);
            }
            first_word(sc);
            if sc.at_end() {
                break;
            }
        }
        let c = sc.ch();
        let free = !matches!(
            sc.state,
            SCE_GC_COMMENTBLOCK | SCE_GC_COMMENTLINE | SCE_GC_STRING
        );
        match c {
            b'/' if free && sc.ch_next() == b'/' => sc.set_state(SCE_GC_COMMENTLINE),
            b'/' if free && sc.ch_next() == b'*' => {
                sc.set_state(SCE_GC_COMMENTBLOCK);
                sc.forward();
            }
            b'*' if sc.state == SCE_GC_COMMENTBLOCK && sc.ch_next() == b'/' => {
                sc.forward_n(2);
                sc.set_state(SCE_GC_DEFAULT);
                continue;
            }
            b'\'' | b'"' if sc.state == SCE_GC_STRING => {
                if c == quote {
                    sc.forward_set_state(SCE_GC_DEFAULT);
                    quote = 0;
                    continue;
                }
            }
            b'\'' | b'"' if free => {
                sc.set_state(SCE_GC_STRING);
                quote = c;
            }
            b';' if free => {
                sc.set_state(SCE_GC_OPERATOR);
                sc.forward_set_state(SCE_GC_DEFAULT);
                first_word(sc);
                continue;
            }
            b'+' | b'-' | b'=' | b'!' | b'<' | b'>' | b'&' | b'|' | b'$' if free => {
                sc.set_state(SCE_GC_OPERATOR);
                sc.forward_set_state(SCE_GC_DEFAULT);
                continue;
            }
            b'\\' if sc.state != SCE_GC_COMMENTBLOCK && sc.state != SCE_GC_COMMENTLINE => {
                let back = sc.state;
                sc.set_state(SCE_GC_OPERATOR);
                sc.forward_n(2);
                sc.set_state(back);
                continue;
            }
            b'\n' | b'\r' if sc.state == SCE_GC_COMMENTLINE => sc.set_state(SCE_GC_DEFAULT),
            _ => {}
        }
        sc.user = quote as u64;
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexInno: Inno Setup scripts and the Pascal of their `[Code]`.
pub fn inno(sc: &mut Sc, kw: &Keywords) {
    const CODE: u64 = 1;
    const MESSAGES: u64 = 2;
    const CURLY: u64 = 4;
    const ROUND: u64 = 8;
    const SLASH: u64 = 16;
    let next_not_blank_is = |sc: &Sc, mut i: usize, want: u8| {
        while matches!(sc.at(i), b' ' | b'\t') {
            i += 1;
        }
        sc.at(i) == want
    };
    // where the current line starts with blanks only (`isBOLWS`)
    let at_bol_ws = |sc: &Sc| {
        let start = sc.line_start_of(sc.pos);
        sc.text[start..sc.pos]
            .iter()
            .all(|&c| c == b' ' || c == b'\t')
    };
    let mut flags = sc.user;
    while sc.more() {
        let c = sc.ch();
        let next = sc.ch_next();
        let code = flags & CODE != 0;
        let messages = flags & MESSAGES != 0;
        match sc.state {
            SCE_INNO_DEFAULT => {
                if !code && c == b';' && at_bol_ws(sc) {
                    sc.set_state(SCE_INNO_COMMENT);
                } else if c == b'[' && at_bol_ws(sc) {
                    sc.set_state(SCE_INNO_SECTION);
                } else if c == b'#' && at_bol_ws(sc) {
                    sc.set_state(SCE_INNO_PREPROC);
                } else if !code && c == b'{' && next != b'{' && sc.ch_prev() != b'{' {
                    sc.set_state(SCE_INNO_INLINE_EXPANSION);
                } else if code && c == b'{' {
                    sc.set_state(SCE_INNO_COMMENT_PASCAL);
                    flags |= CURLY;
                } else if code && c == b'(' && next == b'*' {
                    sc.set_state(SCE_INNO_COMMENT_PASCAL);
                    flags |= ROUND;
                    sc.forward();
                } else if code && c == b'/' && next == b'/' {
                    sc.set_state(SCE_INNO_COMMENT_PASCAL);
                    flags |= SLASH;
                } else if !messages && c == b'"' {
                    sc.set_state(SCE_INNO_STRING_DOUBLE);
                } else if !messages && c == b'\'' {
                    sc.set_state(SCE_INNO_STRING_SINGLE);
                } else if !messages && (c.is_ascii_alphabetic() || c == b'_') {
                    sc.set_state(SCE_INNO_IDENTIFIER);
                }
            }
            SCE_INNO_COMMENT if sc.at_line_end() => sc.set_state(SCE_INNO_DEFAULT),
            SCE_INNO_IDENTIFIER if !(c.is_ascii_alphanumeric() || c == b'_') => {
                let s = sc.current_lower();
                let style =
                    if !code && kw.has_ci("instre2", &s) && next_not_blank_is(sc, sc.pos, b'=') {
                        SCE_INNO_KEYWORD
                    } else if !code && kw.has_ci("type1", &s) && next_not_blank_is(sc, sc.pos, b':')
                    {
                        SCE_INNO_PARAMETER
                    } else if code && kw.has_ci("type3", &s) {
                        SCE_INNO_KEYWORD_PASCAL
                    } else if !code && kw.has_ci("type4", &s) {
                        SCE_INNO_KEYWORD_USER
                    } else {
                        SCE_INNO_DEFAULT
                    };
                sc.change_state(style);
                sc.set_state(SCE_INNO_DEFAULT);
                continue;
            }
            SCE_INNO_SECTION => {
                if c == b']' {
                    let s = sc.current_lower();
                    let name = &s[1..];
                    if kw.has_ci("instre1", name) {
                        flags &= !(CODE | MESSAGES);
                        if name == "code" {
                            flags |= CODE;
                        } else if name == "custommessages" || name == "messages" {
                            flags |= MESSAGES;
                        }
                    } else {
                        sc.change_state(SCE_INNO_DEFAULT);
                    }
                    sc.forward_set_state(SCE_INNO_DEFAULT);
                    continue;
                } else if !(c.is_ascii_alphanumeric() || c == b'_') {
                    sc.change_state(SCE_INNO_DEFAULT);
                    sc.set_state(SCE_INNO_DEFAULT);
                }
            }
            SCE_INNO_PREPROC => {
                if c == b' ' || c == b'\t' || sc.at_line_end() {
                    if sc.ch_prev().is_ascii_alphabetic() {
                        let s = sc.current_lower();
                        let word = s.trim_start_matches(['#', ' ', '\t']);
                        if !kw.has_ci("type2", word) {
                            sc.change_state(SCE_INNO_DEFAULT);
                        }
                        sc.set_state(SCE_INNO_DEFAULT);
                        continue;
                    }
                }
            }
            SCE_INNO_STRING_DOUBLE | SCE_INNO_STRING_SINGLE => {
                let q = if sc.state == SCE_INNO_STRING_DOUBLE {
                    b'"'
                } else {
                    b'\''
                };
                if c == q {
                    sc.forward_set_state(SCE_INNO_DEFAULT);
                    continue;
                } else if sc.at_line_end() {
                    sc.set_state(SCE_INNO_DEFAULT);
                }
            }
            SCE_INNO_INLINE_EXPANSION => {
                if c == b'}' {
                    sc.forward_set_state(SCE_INNO_DEFAULT);
                    continue;
                } else if sc.at_line_end() {
                    sc.change_state(SCE_INNO_DEFAULT);
                    sc.set_state(SCE_INNO_DEFAULT);
                }
            }
            SCE_INNO_COMMENT_PASCAL => {
                if flags & SLASH != 0 {
                    if sc.at_line_end() {
                        flags &= !SLASH;
                        sc.set_state(SCE_INNO_DEFAULT);
                    }
                } else if flags & CURLY != 0 {
                    if c == b'}' {
                        flags &= !CURLY;
                        sc.forward_set_state(SCE_INNO_DEFAULT);
                        sc.user = flags;
                        continue;
                    }
                } else if flags & ROUND != 0 {
                    if c == b')' && sc.ch_prev() == b'*' {
                        flags &= !ROUND;
                        sc.forward_set_state(SCE_INNO_DEFAULT);
                        sc.user = flags;
                        continue;
                    }
                } else {
                    sc.set_state(SCE_INNO_DEFAULT);
                }
            }
            _ => {}
        }
        sc.user = flags;
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexKix: KiXtart.
pub fn kix(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || c == b'_';
    let op = |c: u8| {
        matches!(
            c,
            b'+' | b'-' | b'*' | b'/' | b'&' | b'|' | b'<' | b'>' | b'='
        )
    };
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_KIX_COMMENT if sc.at_line_end() => sc.set_state(SCE_KIX_DEFAULT),
            SCE_KIX_COMMENTSTREAM if c == b'/' && sc.ch_prev() == b'*' => {
                sc.forward_set_state(SCE_KIX_DEFAULT)
            }
            SCE_KIX_STRING1 if c == b'"' => sc.forward_set_state(SCE_KIX_DEFAULT),
            SCE_KIX_STRING2 if c == b'\'' => sc.forward_set_state(SCE_KIX_DEFAULT),
            SCE_KIX_NUMBER if !is_digit(c) => sc.set_state(SCE_KIX_DEFAULT),
            SCE_KIX_VAR if !word(c) => sc.set_state(SCE_KIX_DEFAULT),
            SCE_KIX_MACRO if !word(c) => {
                let s = sc.current_lower();
                if !kw.has_ci("type1", &s[1..]) {
                    sc.change_state(SCE_KIX_DEFAULT);
                }
                sc.set_state(SCE_KIX_DEFAULT);
            }
            SCE_KIX_OPERATOR if !op(c) => sc.set_state(SCE_KIX_DEFAULT),
            SCE_KIX_IDENTIFIER if !word(c) => {
                let s = sc.current_lower();
                if kw.has_ci("instre1", &s) {
                    sc.change_state(SCE_KIX_KEYWORD);
                } else if kw.has_ci("instre2", &s) {
                    sc.change_state(SCE_KIX_FUNCTIONS);
                }
                sc.set_state(SCE_KIX_DEFAULT);
            }
            _ => {}
        }
        if sc.state == SCE_KIX_DEFAULT {
            let c = sc.ch();
            if c == b';' {
                sc.set_state(SCE_KIX_COMMENT);
            } else if c == b'/' && sc.ch_next() == b'*' {
                sc.set_state(SCE_KIX_COMMENTSTREAM);
            } else if c == b'"' {
                sc.set_state(SCE_KIX_STRING1);
            } else if c == b'\'' {
                sc.set_state(SCE_KIX_STRING2);
            } else if c == b'$' {
                sc.set_state(SCE_KIX_VAR);
            } else if c == b'@' {
                sc.set_state(SCE_KIX_MACRO);
            } else if is_digit(c) || ((c == b'.' || c == b'&') && is_digit(sc.ch_next())) {
                sc.set_state(SCE_KIX_NUMBER);
            } else if op(c) {
                sc.set_state(SCE_KIX_OPERATOR);
            } else if word(c) {
                sc.set_state(SCE_KIX_IDENTIFIER);
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexMMIXAL: label, opcode, operands, comment.
pub fn mmixal(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c < 0x80 && (c.is_ascii_alphanumeric() || c == b':' || c == b'_');
    let op = |c: u8| {
        matches!(
            c,
            b'+' | b'-'
                | b'|'
                | b'^'
                | b'*'
                | b'/'
                | b'%'
                | b'<'
                | b'>'
                | b'&'
                | b'~'
                | b'$'
                | b','
                | b'('
                | b')'
                | b'['
                | b']'
        )
    };
    while sc.more() {
        if sc.at_line_start() {
            if sc.ch() == b'@' && sc.ch_next() == b'i' {
                sc.set_state(SCE_MMIXAL_INCLUDE);
            } else {
                sc.set_state(SCE_MMIXAL_LEADWS);
            }
        }
        let c = sc.ch();
        if sc.state == SCE_MMIXAL_LEADWS && !is_space(c) {
            if !word(c) {
                sc.set_state(SCE_MMIXAL_COMMENT);
            } else if sc.at_line_start() {
                sc.set_state(SCE_MMIXAL_LABEL);
            } else {
                sc.set_state(SCE_MMIXAL_OPCODE_PRE);
            }
        }
        match sc.state {
            SCE_MMIXAL_OPERATOR => sc.set_state(SCE_MMIXAL_OPERANDS),
            SCE_MMIXAL_NUMBER if !is_digit(c) => {
                if word(c) {
                    sc.change_state(SCE_MMIXAL_REF);
                    sc.set_state(SCE_MMIXAL_REF);
                } else {
                    sc.set_state(SCE_MMIXAL_OPERANDS);
                }
            }
            SCE_MMIXAL_LABEL if !word(c) => sc.set_state(SCE_MMIXAL_OPCODE_PRE),
            SCE_MMIXAL_REF if !word(c) => {
                let s = sc.current_str();
                let s = s.strip_prefix(':').unwrap_or(&s);
                if kw.has_ci("instre2", s) {
                    sc.change_state(SCE_MMIXAL_REGISTER);
                } else if kw.has_ci("type1", s) {
                    sc.change_state(SCE_MMIXAL_SYMBOL);
                }
                sc.set_state(SCE_MMIXAL_OPERANDS);
            }
            SCE_MMIXAL_OPCODE_PRE if !is_space(c) => sc.set_state(SCE_MMIXAL_OPCODE),
            SCE_MMIXAL_OPCODE if !word(c) => {
                let s = sc.current_str();
                sc.change_state(if kw.has_ci("instre1", &s) {
                    SCE_MMIXAL_OPCODE_VALID
                } else {
                    SCE_MMIXAL_OPCODE_UNKNOWN
                });
                sc.set_state(SCE_MMIXAL_OPCODE_POST);
            }
            SCE_MMIXAL_STRING if c == b'"' || sc.at_line_end() => {
                sc.forward_set_state(SCE_MMIXAL_OPERANDS)
            }
            SCE_MMIXAL_CHAR if c == b'\'' || sc.at_line_end() => {
                sc.forward_set_state(SCE_MMIXAL_OPERANDS)
            }
            SCE_MMIXAL_REGISTER if !is_digit(c) => sc.set_state(SCE_MMIXAL_OPERANDS),
            SCE_MMIXAL_HEX if !is_hex(c) => sc.set_state(SCE_MMIXAL_OPERANDS),
            _ => {}
        }
        if sc.state == SCE_MMIXAL_OPCODE_POST || sc.state == SCE_MMIXAL_OPERANDS {
            let c = sc.ch();
            if sc.state == SCE_MMIXAL_OPERANDS && is_space(c) {
                sc.set_state(SCE_MMIXAL_COMMENT);
            } else if is_digit(c) {
                sc.set_state(SCE_MMIXAL_NUMBER);
            } else if word(c) || c == b'@' {
                sc.set_state(SCE_MMIXAL_REF);
            } else if c == b'"' {
                sc.set_state(SCE_MMIXAL_STRING);
            } else if c == b'\'' {
                sc.set_state(SCE_MMIXAL_CHAR);
            } else if c == b'$' {
                sc.set_state(SCE_MMIXAL_REGISTER);
            } else if c == b'#' {
                sc.set_state(SCE_MMIXAL_HEX);
            } else if op(c) {
                sc.set_state(SCE_MMIXAL_OPERATOR);
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexCrontab: nnCron.
pub fn nncrontab(sc: &mut Sc, kw: &Keywords) {
    let ident = |c: u8| {
        c.is_ascii_alphanumeric()
            || matches!(c, b'_' | b'-' | b'/' | b'$' | b'.' | b'<' | b'>' | b'@')
    };
    let mut in_string = false;
    while sc.more() {
        let c = sc.ch();
        let n = sc.ch_next();
        match sc.state {
            SCE_NNCRONTAB_DEFAULT => {
                if c == b'#' && n == b'(' || c == b')' && n == b'#' {
                    sc.set_state(SCE_NNCRONTAB_TASK);
                } else if c == b'\\' && (n == b' ' || n == b'\t') || c == b'#' {
                    sc.set_state(SCE_NNCRONTAB_COMMENT);
                } else if c == b'"' {
                    sc.set_state(SCE_NNCRONTAB_STRING);
                } else if c == b'%' || c == b'<' && n == b'%' {
                    sc.set_state(SCE_NNCRONTAB_ENVIRONMENT);
                } else if c == b'*' {
                    sc.set_state(SCE_NNCRONTAB_ASTERISK);
                    sc.forward_set_state(SCE_NNCRONTAB_DEFAULT);
                    continue;
                } else if c.is_ascii_alphabetic() || c == b'<' {
                    sc.set_state(SCE_NNCRONTAB_IDENTIFIER);
                } else if c.is_ascii_digit() {
                    sc.set_state(SCE_NNCRONTAB_NUMBER);
                }
            }
            SCE_NNCRONTAB_COMMENT | SCE_NNCRONTAB_TASK if is_eol(c) => {
                sc.set_state(SCE_NNCRONTAB_DEFAULT)
            }
            SCE_NNCRONTAB_STRING => {
                if c == b'%' {
                    in_string = true;
                    sc.set_state(SCE_NNCRONTAB_ENVIRONMENT);
                } else if c == b'"' && sc.ch_prev() != b'\\' {
                    sc.forward_set_state(SCE_NNCRONTAB_DEFAULT);
                    continue;
                } else if is_eol(c) {
                    sc.set_state(SCE_NNCRONTAB_DEFAULT);
                }
            }
            SCE_NNCRONTAB_ENVIRONMENT => {
                if c == b'%' && in_string && sc.pos > sc.seg_start() {
                    in_string = false;
                    sc.forward_set_state(SCE_NNCRONTAB_STRING);
                    continue;
                }
                if (c == b'%' && sc.ch_prev() != b'\\' && sc.pos > sc.seg_start()) || c == b'>' {
                    sc.forward_set_state(SCE_NNCRONTAB_DEFAULT);
                    continue;
                } else if is_eol(c) {
                    sc.set_state(SCE_NNCRONTAB_DEFAULT);
                }
            }
            SCE_NNCRONTAB_IDENTIFIER if !ident(c) => {
                let s = sc.current_str();
                if kw.has_ci("instre1", &s) {
                    sc.change_state(SCE_NNCRONTAB_SECTION);
                } else if kw.has_ci("instre2", &s) {
                    sc.change_state(SCE_NNCRONTAB_KEYWORD);
                } else if kw.has_ci("type1", &s) {
                    sc.change_state(SCE_NNCRONTAB_MODIFIER);
                } else {
                    sc.change_state(SCE_NNCRONTAB_DEFAULT);
                }
                sc.set_state(SCE_NNCRONTAB_DEFAULT);
                continue;
            }
            SCE_NNCRONTAB_NUMBER if !c.is_ascii_digit() => {
                sc.set_state(SCE_NNCRONTAB_DEFAULT);
                continue;
            }
            _ => {}
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexPS: PostScript (level 3).
pub fn postscript(sc: &mut Sc, kw: &Keywords) {
    let delim = |c: u8| {
        matches!(
            c,
            b'[' | b']' | b'{' | b'}' | b'/' | b'<' | b'>' | b'(' | b')' | b'%'
        )
    };
    let white = |c: u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0);
    let base_digit = |c: u8, base: u32| (c as char).to_digit(36).is_some_and(|d| d < base);
    let base85 = |c: u8| (b'!'..=b'u').contains(&c) || c == b'z';
    let mut nest = sc.user as i32;
    let mut radix = 0u32;
    let (mut point, mut exponent, mut sign) = (false, false, false);
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_PS_COMMENT | SCE_PS_DSC_VALUE if sc.at_line_end() => sc.set_state(SCE_PS_DEFAULT),
            SCE_PS_DSC_COMMENT => {
                if c == b':' {
                    sc.forward();
                    if !sc.at_line_end() {
                        sc.set_state(SCE_PS_DSC_VALUE);
                    } else {
                        sc.set_state(SCE_PS_DEFAULT);
                    }
                } else if sc.at_line_end() {
                    sc.set_state(SCE_PS_DEFAULT);
                } else if white(c) && c != b'\r' {
                    sc.change_state(SCE_PS_COMMENT);
                }
            }
            SCE_PS_NUMBER => {
                if delim(c) || white(c) {
                    if matches!(sc.ch_prev(), b'+' | b'-' | b'E' | b'e') && radix == 0 {
                        sc.change_state(SCE_PS_NAME);
                    }
                    sc.set_state(SCE_PS_DEFAULT);
                } else if c == b'#' {
                    if point || exponent || sign || radix != 0 {
                        sc.change_state(SCE_PS_NAME);
                    } else {
                        radix = sc.current_str().parse().unwrap_or(0);
                        if !(2..=36).contains(&radix) {
                            sc.change_state(SCE_PS_NAME);
                        }
                    }
                } else if (c == b'E' || c == b'e') && radix == 0 {
                    if exponent {
                        sc.change_state(SCE_PS_NAME);
                    } else {
                        exponent = true;
                        if matches!(sc.ch_next(), b'+' | b'-') {
                            sc.forward();
                        }
                    }
                } else if c == b'.' {
                    if point || exponent || radix != 0 {
                        sc.change_state(SCE_PS_NAME);
                    } else {
                        point = true;
                    }
                } else if !base_digit(c, if radix == 0 { 10 } else { radix }) {
                    sc.change_state(SCE_PS_NAME);
                }
            }
            SCE_PS_NAME | SCE_PS_KEYWORD if delim(c) || white(c) => {
                let s = sc.current_str();
                if ["instre1", "instre2", "type1", "type2", "type3"]
                    .iter()
                    .any(|class| kw.has_ci(class, &s))
                {
                    sc.change_state(SCE_PS_KEYWORD);
                }
                sc.set_state(SCE_PS_DEFAULT);
            }
            SCE_PS_LITERAL | SCE_PS_IMMEVAL if delim(c) || white(c) => sc.set_state(SCE_PS_DEFAULT),
            SCE_PS_PAREN_ARRAY | SCE_PS_PAREN_DICT | SCE_PS_PAREN_PROC => {
                sc.set_state(SCE_PS_DEFAULT)
            }
            SCE_PS_TEXT => {
                if c == b'(' {
                    nest += 1;
                } else if c == b')' {
                    nest -= 1;
                    if nest <= 0 {
                        sc.forward_set_state(SCE_PS_DEFAULT);
                    }
                } else if c == b'\\' {
                    sc.forward();
                }
            }
            SCE_PS_HEXSTRING => {
                if c == b'>' {
                    sc.forward_set_state(SCE_PS_DEFAULT);
                } else if !base_digit(c, 16) && !white(c) {
                    sc.set_state(SCE_PS_HEXSTRING);
                    sc.colour_to(sc.pos + 1, SCE_PS_BADSTRINGCHAR);
                }
            }
            SCE_PS_BASE85STRING => {
                if sc.matches("~>") {
                    sc.forward();
                    sc.forward_set_state(SCE_PS_DEFAULT);
                } else if !base85(c) && !white(c) {
                    sc.set_state(SCE_PS_BASE85STRING);
                    sc.colour_to(sc.pos + 1, SCE_PS_BADSTRINGCHAR);
                }
            }
            _ => {}
        }
        if sc.state == SCE_PS_DEFAULT {
            let c = sc.ch();
            let n = sc.ch_next();
            if c == b'[' || c == b']' {
                sc.set_state(SCE_PS_PAREN_ARRAY);
            } else if c == b'{' || c == b'}' {
                sc.set_state(SCE_PS_PAREN_PROC);
            } else if c == b'/' {
                if n == b'/' {
                    sc.set_state(SCE_PS_IMMEVAL);
                    sc.forward();
                } else {
                    sc.set_state(SCE_PS_LITERAL);
                }
            } else if c == b'<' {
                if n == b'<' {
                    sc.set_state(SCE_PS_PAREN_DICT);
                    sc.forward();
                } else if n == b'~' {
                    sc.set_state(SCE_PS_BASE85STRING);
                    sc.forward();
                } else {
                    sc.set_state(SCE_PS_HEXSTRING);
                }
            } else if c == b'>' && n == b'>' {
                sc.set_state(SCE_PS_PAREN_DICT);
                sc.forward();
            } else if c == b'>' || c == b')' {
                sc.set_state(SCE_PS_DEFAULT);
                sc.colour_to(sc.pos + 1, SCE_PS_BADSTRINGCHAR);
            } else if c == b'(' {
                sc.set_state(SCE_PS_TEXT);
                nest = 1;
            } else if c == b'%' {
                if n == b'%' && sc.at_line_start() {
                    sc.set_state(SCE_PS_DSC_COMMENT);
                    sc.forward();
                    if sc.ch_next() == b'+' {
                        sc.forward();
                        sc.forward_set_state(SCE_PS_DSC_VALUE);
                    }
                } else {
                    sc.set_state(SCE_PS_COMMENT);
                }
            } else if matches!(c, b'+' | b'-' | b'.') && is_digit(n) {
                sc.set_state(SCE_PS_NUMBER);
                radix = 0;
                point = c == b'.';
                exponent = false;
                sign = c != b'.';
            } else if matches!(c, b'+' | b'-') && n == b'.' && is_digit(sc.rel(2)) {
                sc.set_state(SCE_PS_NUMBER);
                radix = 0;
                (point, exponent, sign) = (false, false, true);
            } else if is_digit(c) {
                sc.set_state(SCE_PS_NUMBER);
                radix = 0;
                (point, exponent, sign) = (false, false, false);
            } else if !white(c) {
                sc.set_state(SCE_PS_NAME);
            }
        }
        sc.user = nest.max(0) as u64;
        sc.forward();
    }
}
