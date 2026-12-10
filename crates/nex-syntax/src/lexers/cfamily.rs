//! Languages with C's comments: Windows resource files (LexCPP), Verilog,
//! ESCRIPT, OScript, Baan C and CoffeeScript.

use super::basic::is_operator;
use super::sce::*;
use super::*;

/// LexCPP as Notepad++ sets it up for RC files: `instre1` keywords, the
/// user keywords of `substyle1`..`substyle8` as the identifier substyles
/// 128..135, and the preprocessor.
pub fn rc(sc: &mut Sc, kw: &Keywords) {
    const SUBSTYLES: [&str; 8] = [
        "substyle1",
        "substyle2",
        "substyle3",
        "substyle4",
        "substyle5",
        "substyle6",
        "substyle7",
        "substyle8",
    ];
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || c == b'_';
    let word_start = |c: u8| c >= 0x80 || c.is_ascii_alphabetic() || c == b'_';
    if matches!(
        sc.state,
        SCE_C_STRINGEOL | SCE_C_COMMENTLINE | SCE_C_COMMENTLINEDOC
    ) {
        sc.state = SCE_C_DEFAULT;
    }
    // a preprocessor line that goes on (`\` at its end)
    let mut continued = sc.user & 1 != 0;
    let mut visible = 0;
    while sc.more() {
        if sc.at_line_start() {
            visible = 0;
            if sc.state == SCE_C_PREPROCESSOR && !continued {
                sc.set_state(SCE_C_DEFAULT);
            }
            continued = false;
        }
        let c = sc.ch();
        if c == b'\\' && is_eol(sc.ch_next()) {
            continued = true;
            sc.forward();
            if sc.ch() == b'\r' && sc.ch_next() == b'\n' {
                sc.forward();
            }
            sc.user = 1;
            sc.forward();
            continue;
        }
        match sc.state {
            SCE_C_OPERATOR => sc.set_state(SCE_C_DEFAULT),
            SCE_C_NUMBER
                if !(word(c)
                    || c == b'.'
                    || (matches!(c, b'+' | b'-')
                        && matches!(lower(sc.ch_prev()), b'e' | b'p'))) =>
            {
                sc.set_state(SCE_C_DEFAULT)
            }
            SCE_C_IDENTIFIER if !word(c) => {
                let s = sc.current_str();
                if kw.has("instre1", &s) {
                    sc.change_state(SCE_C_WORD);
                } else if kw.has("type1", &s) {
                    sc.change_state(SCE_C_WORD2);
                } else if let Some(i) = SUBSTYLES.iter().position(|c| kw.has(c, &s)) {
                    sc.change_state(128 + i as u8);
                }
                sc.set_state(SCE_C_DEFAULT);
            }
            SCE_C_PREPROCESSOR => {
                if sc.matches("/*") {
                    sc.set_state(SCE_C_PREPROCESSORCOMMENT);
                    sc.forward();
                } else if sc.matches("//") {
                    sc.set_state(SCE_C_COMMENTLINE);
                }
            }
            SCE_C_PREPROCESSORCOMMENT if sc.matches("*/") => {
                sc.forward();
                sc.forward_set_state(SCE_C_PREPROCESSOR);
                continue;
            }
            SCE_C_COMMENT | SCE_C_COMMENTDOC if sc.matches("*/") => {
                sc.forward();
                sc.forward_set_state(SCE_C_DEFAULT);
            }
            SCE_C_COMMENTLINE | SCE_C_COMMENTLINEDOC if sc.at_line_end() => {
                sc.set_state(SCE_C_DEFAULT)
            }
            SCE_C_STRING | SCE_C_CHARACTER => {
                let q = if sc.state == SCE_C_STRING {
                    b'"'
                } else {
                    b'\''
                };
                if c == b'\\' {
                    if matches!(sc.ch_next(), b'"' | b'\'' | b'\\') {
                        sc.forward();
                    }
                } else if c == q {
                    sc.forward_set_state(SCE_C_DEFAULT);
                } else if sc.at_line_end() {
                    sc.change_state(SCE_C_STRINGEOL);
                    sc.forward_set_state(SCE_C_DEFAULT);
                }
            }
            _ => {}
        }
        if sc.state == SCE_C_DEFAULT {
            let c = sc.ch();
            if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_C_NUMBER);
            } else if word_start(c) {
                sc.set_state(SCE_C_IDENTIFIER);
            } else if sc.matches("/*") {
                sc.set_state(if sc.matches("/**") || sc.matches("/*!") {
                    SCE_C_COMMENTDOC
                } else {
                    SCE_C_COMMENT
                });
                sc.forward();
            } else if sc.matches("//") {
                sc.set_state(if sc.matches("///") || sc.matches("//!") {
                    SCE_C_COMMENTLINEDOC
                } else {
                    SCE_C_COMMENTLINE
                });
            } else if c == b'"' {
                sc.set_state(SCE_C_STRING);
            } else if c == b'\'' {
                sc.set_state(SCE_C_CHARACTER);
            } else if c == b'#' && visible == 0 {
                sc.set_state(SCE_C_PREPROCESSOR);
                // `#  define`: the directive is one word
                while matches!(sc.ch_next(), b' ' | b'\t') {
                    sc.forward();
                }
            } else if is_operator(c) {
                sc.set_state(SCE_C_OPERATOR);
            }
        }
        if !is_space(sc.ch()) {
            visible += 1;
        }
        sc.user = continued as u64;
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexVerilog (without tracking which `ifdef branches are active).
pub fn verilog(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || matches!(c, b'_' | b'\'' | b'$');
    let word_start = |c: u8| c >= 0x80 || c.is_ascii_alphabetic() || matches!(c, b'_' | b'$');
    if matches!(
        sc.state,
        SCE_V_STRINGEOL | SCE_V_PREPROCESSOR | SCE_V_COMMENTLINE | SCE_V_COMMENTLINEBANG
    ) {
        sc.state = SCE_V_DEFAULT;
    }
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_V_OPERATOR => sc.set_state(SCE_V_DEFAULT),
            SCE_V_NUMBER if !(word(c) || c == b'.' || c == b'?') => sc.set_state(SCE_V_DEFAULT),
            SCE_V_IDENTIFIER if !word(c) => {
                let s = sc.current_str();
                if kw.has("instre1", &s) {
                    sc.change_state(SCE_V_WORD);
                } else if kw.has("instre2", &s) {
                    sc.change_state(SCE_V_WORD3);
                } else if kw.has("type1", &s) {
                    sc.change_state(SCE_V_USER);
                }
                sc.set_state(SCE_V_DEFAULT);
            }
            SCE_V_PREPROCESSOR if !word(c) => sc.set_state(SCE_V_DEFAULT),
            SCE_V_COMMENT if sc.matches("*/") => {
                sc.forward();
                sc.forward_set_state(SCE_V_DEFAULT);
            }
            SCE_V_COMMENTLINE | SCE_V_COMMENTLINEBANG if sc.at_line_end() => {
                sc.set_state(SCE_V_DEFAULT)
            }
            SCE_V_STRING => {
                if c == b'\\' {
                    if matches!(sc.ch_next(), b'"' | b'\'' | b'\\') {
                        sc.forward();
                    }
                } else if c == b'"' {
                    sc.forward_set_state(SCE_V_DEFAULT);
                } else if sc.at_line_end() {
                    sc.change_state(SCE_V_STRINGEOL);
                    sc.set_state(SCE_V_DEFAULT);
                }
            }
            _ => {}
        }
        if sc.state == SCE_V_DEFAULT {
            let c = sc.ch();
            if c == b'`' {
                sc.set_state(SCE_V_PREPROCESSOR);
                sc.forward();
            } else if is_digit(c)
                || (c == b'\'' && matches!(lower(sc.ch_next()), b'b' | b'o' | b'd' | b'h' | b's'))
            {
                sc.set_state(SCE_V_NUMBER);
            } else if word_start(c) {
                sc.set_state(SCE_V_IDENTIFIER);
            } else if sc.matches("/*") {
                sc.set_state(SCE_V_COMMENT);
                sc.forward();
            } else if sc.matches("//!") {
                sc.set_state(SCE_V_COMMENTLINEBANG);
            } else if sc.matches("//") {
                sc.set_state(SCE_V_COMMENTLINE);
            } else if c == b'"' {
                sc.set_state(SCE_V_STRING);
            } else if is_operator(c) || matches!(c, b'@' | b'#') {
                sc.set_state(SCE_V_OPERATOR);
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexEScript.
pub fn escript(sc: &mut Sc, kw: &Keywords) {
    let word = |c: u8| c < 0x80 && (c.is_ascii_alphanumeric() || c == b'.' || c == b'_');
    let word_start = |c: u8| c < 0x80 && (c.is_ascii_alphanumeric() || c == b'_');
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
            SCE_ESCRIPT_OPERATOR | SCE_ESCRIPT_BRACE => sc.set_state(SCE_ESCRIPT_DEFAULT),
            SCE_ESCRIPT_NUMBER if !(is_digit(c) || c == b'.') => sc.set_state(SCE_ESCRIPT_DEFAULT),
            SCE_ESCRIPT_IDENTIFIER if !word(c) || c == b'.' => {
                let s = sc.current_lower();
                if kw.has_ci("instre1", &s) {
                    sc.change_state(SCE_ESCRIPT_WORD);
                } else if kw.has_ci("instre2", &s) {
                    sc.change_state(SCE_ESCRIPT_WORD2);
                } else if kw.has_ci("type1", &s) {
                    sc.change_state(SCE_ESCRIPT_WORD3);
                }
                sc.set_state(SCE_ESCRIPT_DEFAULT);
            }
            SCE_ESCRIPT_COMMENT | SCE_ESCRIPT_COMMENTDOC if sc.matches("*/") => {
                sc.forward();
                sc.forward_set_state(SCE_ESCRIPT_DEFAULT);
            }
            SCE_ESCRIPT_COMMENTLINE if sc.at_line_end() => sc.set_state(SCE_ESCRIPT_DEFAULT),
            SCE_ESCRIPT_STRING => {
                if c == b'\\' {
                    if matches!(sc.ch_next(), b'"' | b'\\') {
                        sc.forward();
                    }
                } else if c == b'"' {
                    sc.forward_set_state(SCE_ESCRIPT_DEFAULT);
                }
            }
            _ => {}
        }
        if sc.state == SCE_ESCRIPT_DEFAULT {
            let c = sc.ch();
            if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_ESCRIPT_NUMBER);
            } else if word_start(c) || c == b'#' {
                sc.set_state(SCE_ESCRIPT_IDENTIFIER);
            } else if sc.matches("/*") {
                sc.set_state(SCE_ESCRIPT_COMMENT);
                sc.forward();
            } else if sc.matches("//") {
                sc.set_state(SCE_ESCRIPT_COMMENTLINE);
            } else if c == b'"' {
                sc.set_state(SCE_ESCRIPT_STRING);
            } else if matches!(
                c,
                b'+' | b'-' | b'*' | b'/' | b'=' | b'<' | b'>' | b'&' | b'|' | b'!' | b'?' | b':'
            ) {
                sc.set_state(SCE_ESCRIPT_OPERATOR);
            } else if c == b'{' || c == b'}' {
                sc.set_state(SCE_ESCRIPT_BRACE);
            }
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexOScript: OpenText OScript.
pub fn oscript(sc: &mut Sc, kw: &Keywords) {
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let ident_start = |c: u8| c.is_ascii_alphabetic() || c == b'_';
    let number = |c: u8, n: u8| {
        c.is_ascii_digit()
            || lower(c) == b'e'
            || c == b'.'
            || (matches!(c, b'-' | b'+') && lower(n) == b'e')
    };
    let op = |c: u8| b"%^&*()-+={}[]:;<>,/?!.~|\\".contains(&c);
    let classify = |sc: &mut Sc| {
        let s = sc.current_lower();
        if sc.ch() == b'(' {
            let style = if kw.has_ci("instre1", &s) {
                SCE_OSCRIPT_KEYWORD
            } else if kw.has_ci("type1", &s) {
                SCE_OSCRIPT_OPERATOR
            } else if kw.has_ci("type3", &s) {
                SCE_OSCRIPT_FUNCTION
            } else {
                SCE_OSCRIPT_METHOD
            };
            sc.change_state(style);
            sc.set_state(SCE_OSCRIPT_OPERATOR);
        } else if sc.ch() == b'.' && kw.has_ci("type4", &s) {
            sc.change_state(SCE_OSCRIPT_OBJECT);
            sc.set_state(SCE_OSCRIPT_OPERATOR);
        } else {
            for (class, style) in [
                ("instre1", SCE_OSCRIPT_KEYWORD),
                ("instre2", SCE_OSCRIPT_CONSTANT),
                ("type1", SCE_OSCRIPT_OPERATOR),
                ("type2", SCE_OSCRIPT_TYPE),
                ("type3", SCE_OSCRIPT_FUNCTION),
            ] {
                if kw.has_ci(class, &s) {
                    sc.change_state(style);
                    break;
                }
            }
            sc.set_state(SCE_OSCRIPT_DEFAULT);
        }
    };
    if matches!(
        sc.state,
        SCE_OSCRIPT_LINE_COMMENT | SCE_OSCRIPT_PREPROCESSOR
    ) {
        sc.state = SCE_OSCRIPT_DEFAULT;
    }
    let (mut first_token, mut first_ident) = (true, true);
    let mut end_doc = sc.user != 0;
    while sc.more() {
        if sc.at_line_start() {
            first_token = true;
            first_ident = true;
        } else if first_ident
            && sc.state != SCE_OSCRIPT_DEFAULT
            && sc.state != SCE_OSCRIPT_IDENTIFIER
        {
            first_ident = false;
        }
        let c = sc.ch();
        match sc.state {
            SCE_OSCRIPT_OPERATOR => sc.set_state(SCE_OSCRIPT_DEFAULT),
            SCE_OSCRIPT_IDENTIFIER if !ident(c) => {
                if c == b':' && first_ident {
                    sc.change_state(SCE_OSCRIPT_LABEL);
                    sc.forward_set_state(SCE_OSCRIPT_DEFAULT);
                } else {
                    classify(sc);
                }
                first_ident = false;
            }
            SCE_OSCRIPT_GLOBAL if !ident(c) => sc.set_state(SCE_OSCRIPT_DEFAULT),
            SCE_OSCRIPT_PROPERTY if !ident(c) => {
                if c == b'(' {
                    sc.change_state(SCE_OSCRIPT_METHOD);
                }
                sc.set_state(SCE_OSCRIPT_DEFAULT);
            }
            SCE_OSCRIPT_NUMBER if !number(c, sc.ch_next()) => sc.set_state(SCE_OSCRIPT_DEFAULT),
            SCE_OSCRIPT_SINGLEQUOTE_STRING | SCE_OSCRIPT_DOUBLEQUOTE_STRING => {
                let q = if sc.state == SCE_OSCRIPT_SINGLEQUOTE_STRING {
                    b'\''
                } else {
                    b'"'
                };
                if c == q {
                    if sc.ch_next() == q {
                        sc.forward();
                    } else {
                        sc.forward_set_state(SCE_OSCRIPT_DEFAULT);
                    }
                } else if sc.at_line_end() {
                    sc.forward_set_state(SCE_OSCRIPT_DEFAULT);
                }
            }
            SCE_OSCRIPT_BLOCK_COMMENT if sc.matches("*/") => {
                sc.forward();
                sc.forward_set_state(SCE_OSCRIPT_DEFAULT);
            }
            SCE_OSCRIPT_LINE_COMMENT if sc.at_line_end() => {
                sc.forward_set_state(SCE_OSCRIPT_DEFAULT)
            }
            SCE_OSCRIPT_PREPROCESSOR => {
                if sc.current().len() == 10
                    && !c.is_ascii_alphanumeric()
                    && sc.current_lower() == "#ifdef doc"
                {
                    sc.change_state(SCE_OSCRIPT_DOC_COMMENT);
                    end_doc = false;
                    sc.user = 0;
                } else if sc.at_line_end() {
                    sc.forward_set_state(SCE_OSCRIPT_DEFAULT);
                }
            }
            SCE_OSCRIPT_DOC_COMMENT => {
                if first_token && c == b'#' && sc.ch_next() == b'e' {
                    end_doc = true;
                    sc.user = 1;
                } else if sc.at_line_end() && end_doc {
                    sc.forward_set_state(SCE_OSCRIPT_DEFAULT);
                }
            }
            _ => {}
        }
        if sc.state == SCE_OSCRIPT_DEFAULT {
            let c = sc.ch();
            let n = sc.ch_next();
            if c == b'\'' {
                sc.set_state(SCE_OSCRIPT_SINGLEQUOTE_STRING);
            } else if c == b'"' {
                sc.set_state(SCE_OSCRIPT_DOUBLEQUOTE_STRING);
            } else if c == b'/' && n == b'/' {
                sc.set_state(SCE_OSCRIPT_LINE_COMMENT);
                sc.forward();
            } else if c == b'/' && n == b'*' {
                sc.set_state(SCE_OSCRIPT_BLOCK_COMMENT);
                sc.forward();
            } else if first_token && c == b'#' {
                sc.set_state(SCE_OSCRIPT_PREPROCESSOR);
            } else if c == b'$' {
                sc.set_state(SCE_OSCRIPT_GLOBAL);
            } else if c.is_ascii_digit() {
                sc.set_state(SCE_OSCRIPT_NUMBER);
            } else if matches!(c, b'.' | b'-' | b'+') && n.is_ascii_digit() {
                sc.set_state(SCE_OSCRIPT_NUMBER);
                sc.forward();
            } else if c == b'.' && ident_start(n) {
                sc.set_state(SCE_OSCRIPT_OPERATOR);
                sc.forward();
                sc.set_state(SCE_OSCRIPT_PROPERTY);
            } else if ident_start(c) {
                sc.set_state(SCE_OSCRIPT_IDENTIFIER);
            } else if op(c) {
                sc.set_state(SCE_OSCRIPT_OPERATOR);
            }
        }
        if first_token && !is_space_or_tab(sc.ch()) {
            first_token = false;
        }
        sc.user = end_doc as u64;
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexBaan: Baan C (Infor LN).
pub fn baan(sc: &mut Sc, kw: &Keywords) {
    const PREPROCESSOR_TAGS: [&str; 13] = [
        "#context_off",
        "#context_on",
        "#define",
        "#elif",
        "#else",
        "#endif",
        "#ident",
        "#if",
        "#ifdef",
        "#ifndef",
        "#include",
        "#pragma",
        "#undef",
    ];
    const CLASSES: [(&str, u8); 7] = [
        ("instre2", SCE_BAAN_WORD2),
        ("type1", SCE_BAAN_WORD3),
        ("type2", SCE_BAAN_WORD4),
        ("type3", SCE_BAAN_WORD5),
        ("type4", SCE_BAAN_WORD6),
        ("type5", SCE_BAAN_WORD7),
        ("type6", SCE_BAAN_WORD8),
    ];
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'$');
    let op =
        |c: u8| c.is_ascii_punctuation() && !matches!(c, b'_' | b'$' | b'"' | b'#' | b'|' | b'\\');
    if sc.state == SCE_BAAN_STRINGEOL {
        sc.state = SCE_BAAN_DEFAULT;
    }
    let mut visible = 0;
    let (mut domain, mut function, mut preproc, mut ignore_string, mut defines, mut hex) =
        (false, false, false, false, false, false);
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_BAAN_OPERATOR => sc.set_state(SCE_BAAN_DEFAULT),
            SCE_BAAN_NUMBER => {
                let l = lower(c);
                if is_space(c) || op(c) && !matches!(c, b'.' | b'-' | b'+') {
                    sc.set_state(SCE_BAAN_DEFAULT);
                } else if (hex
                    && !(l == b'x' || l == b'e' || is_hex(c) || matches!(c, b'.' | b'-' | b'+')))
                    || (!hex && !(l == b'e' || is_digit(c) || matches!(c, b'.' | b'-' | b'+')))
                {
                    hex = false;
                    sc.change_state(SCE_BAAN_IDENTIFIER);
                    sc.set_state(SCE_BAAN_DEFAULT);
                }
            }
            SCE_BAAN_IDENTIFIER if !word(c) => {
                let s = sc.current_lower();
                let with_colon = format!("{s}:");
                let has = |class: &str| {
                    kw.has_ci(class, &s) || (c == b':' && kw.has_ci(class, &with_colon))
                };
                if has("instre1") {
                    sc.change_state(SCE_BAAN_WORD);
                    domain = s == "domain";
                    function = s == "function";
                } else if domain {
                    sc.change_state(SCE_BAAN_DOMDEF);
                    domain = false;
                } else if function {
                    sc.change_state(SCE_BAAN_FUNCDEF);
                    function = false;
                } else if let Some((class, style)) = CLASSES.iter().find(|(class, _)| has(class)) {
                    if *class == "type1" && c != b'(' {
                        sc.change_state(SCE_BAAN_IDENTIFIER);
                    } else {
                        sc.change_state(*style);
                    }
                } else if has("type7") {
                    sc.change_state(SCE_BAAN_WORD9);
                } else if preproc {
                    sc.change_state(SCE_BAAN_OBJECTDEF);
                    preproc = false;
                } else if defines {
                    sc.change_state(SCE_BAAN_DEFINEDEF);
                    defines = false;
                }
                sc.set_state(SCE_BAAN_DEFAULT);
            }
            SCE_BAAN_PREPROCESSOR if sc.at_line_end() && sc.ch_next() != b'^' => {
                sc.set_state(SCE_BAAN_DEFAULT)
            }
            SCE_BAAN_COMMENT if is_eol(c) => sc.set_state(SCE_BAAN_DEFAULT),
            SCE_BAAN_COMMENTDOC => {
                if sc.matches_ic("enddllusage") {
                    sc.forward_n(10);
                    sc.forward_set_state(SCE_BAAN_DEFAULT);
                } else if sc.matches_ic("endfunctionusage") {
                    sc.forward_n(15);
                    sc.forward_set_state(SCE_BAAN_DEFAULT);
                }
            }
            SCE_BAAN_STRING => {
                if c == b'"' {
                    sc.forward_set_state(SCE_BAAN_DEFAULT);
                } else if sc.at_line_end() && sc.ch_next() != b'^' {
                    sc.change_state(SCE_BAAN_STRINGEOL);
                    sc.forward_set_state(SCE_BAAN_DEFAULT);
                    visible = 0;
                }
            }
            _ => {}
        }
        if sc.state == SCE_BAAN_DEFAULT {
            let c = sc.ch();
            let n = sc.ch_next();
            if is_digit(c)
                || (c == b'.' && is_digit(n))
                || (matches!(c, b'-' | b'+') && (is_digit(n) || n == b'.'))
            {
                hex = (c == b'0' && lower(n) == b'x')
                    || (matches!(c, b'-' | b'+') && n == b'0' && lower(sc.rel(2)) == b'x');
                sc.set_state(SCE_BAAN_NUMBER);
            } else if sc.matches_ic("dllusage") || sc.matches_ic("functionusage") {
                sc.set_state(SCE_BAAN_COMMENTDOC);
                while !sc.at_line_end() {
                    sc.forward();
                }
            } else if c >= 0x80 || c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
                sc.set_state(SCE_BAAN_IDENTIFIER);
            } else if c == b'|' {
                sc.set_state(SCE_BAAN_COMMENT);
            } else if c == b'"' && !ignore_string {
                sc.set_state(SCE_BAAN_STRING);
            } else if c == b'#' && visible == 0 {
                sc.set_state(SCE_BAAN_PREPROCESSOR);
                while !sc.at_end() && !(is_space(sc.ch_next()) || op(sc.ch_next())) {
                    sc.forward();
                }
                let mut w = sc.current_lower();
                if !sc.at_line_end() {
                    w.push(lower(sc.ch()) as char);
                }
                if !PREPROCESSOR_TAGS.contains(&w.as_str()) {
                    sc.change_state(SCE_BAAN_IDENTIFIER);
                }
                if w == "#pragma" || w == "#include" {
                    preproc = true;
                    ignore_string = true;
                } else if ["#define", "#undef", "#ifdef", "#if", "#ifndef"].contains(&w.as_str()) {
                    defines = true;
                    ignore_string = false;
                }
            } else if op(c) {
                sc.set_state(SCE_BAAN_OPERATOR);
            }
        }
        if sc.at_line_end() {
            visible = 0;
            (domain, function, preproc, ignore_string, defines, hex) =
                (false, false, false, false, false, false);
        } else if !is_space(sc.ch()) {
            visible += 1;
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexCoffeeScript.
pub fn coffeescript(sc: &mut Sc, kw: &Keywords) {
    let space_equiv = |s: u8| {
        matches!(
            s,
            SCE_COFFEESCRIPT_DEFAULT
                | SCE_COFFEESCRIPT_COMMENTLINE
                | SCE_COFFEESCRIPT_COMMENTBLOCK
                | SCE_COFFEESCRIPT_VERBOSE_REGEX
                | SCE_COFFEESCRIPT_VERBOSE_REGEX_COMMENT
                | SCE_COFFEESCRIPT_WORD
                | SCE_COFFEESCRIPT_REGEX
        )
    };
    let word_start =
        |c: u8| c >= 0x80 || c.is_ascii_alphabetic() || matches!(c, b'_' | b'$' | b'@');
    let word = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'$');
    let ok_before_re = |c: u8| b"([{=,:;!%^&*|?~+-".contains(&c);
    // the last thing before the regex is a keyword (`return /x/`)
    let follows_keyword = |sc: &Sc| {
        let start = sc.line_start_of(sc.pos);
        let mut p = sc.pos;
        while p > start + 1 && matches!(sc.at(p - 1), b' ' | b'\t') {
            p -= 1;
        }
        p > start && sc.style_at(p - 1) == SCE_COFFEESCRIPT_WORD
    };
    let follows_postfix = |sc: &Sc| {
        let mut p = sc.pos;
        while p > 1 {
            p -= 1;
            let c = sc.at(p);
            if c == b'+' || c == b'-' {
                return sc.at(p - 1) == c;
            }
        }
        false
    };
    // `#{` interpolations: how deep, and the braces open at each level
    let mut depth = (sc.user & 0x7) as usize;
    let mut braces = ((sc.user >> 3) & 0xff) as i32;
    let mut saved = [0i32; 5];
    for (i, s) in saved.iter_mut().enumerate() {
        *s = ((sc.user >> (11 + 8 * i)) & 0xff) as i32;
    }
    let mut prev_non_white = b' ';
    if sc.pos > 0 && space_equiv(sc.state) {
        sc.state = SCE_COFFEESCRIPT_DEFAULT;
    }
    while sc.more() {
        let c = sc.ch();
        match sc.state {
            SCE_COFFEESCRIPT_OPERATOR => sc.set_state(SCE_COFFEESCRIPT_DEFAULT),
            SCE_COFFEESCRIPT_NUMBER if !word(c) || sc.matches("..") => {
                sc.set_state(SCE_COFFEESCRIPT_DEFAULT)
            }
            SCE_COFFEESCRIPT_IDENTIFIER if !word(c) || c == b'.' || c == b'$' => {
                let s = sc.current_str();
                if kw.has("instre1", &s) {
                    sc.change_state(SCE_COFFEESCRIPT_WORD);
                } else if kw.has("instre2", &s) {
                    sc.change_state(SCE_COFFEESCRIPT_WORD2);
                } else if kw.has("type2", &s) {
                    sc.change_state(SCE_COFFEESCRIPT_GLOBALCLASS);
                } else if s.starts_with('@') {
                    sc.change_state(SCE_COFFEESCRIPT_INSTANCEPROPERTY);
                }
                sc.set_state(SCE_COFFEESCRIPT_DEFAULT);
            }
            SCE_COFFEESCRIPT_WORD
            | SCE_COFFEESCRIPT_WORD2
            | SCE_COFFEESCRIPT_GLOBALCLASS
            | SCE_COFFEESCRIPT_INSTANCEPROPERTY
                if !word(c) =>
            {
                sc.set_state(SCE_COFFEESCRIPT_DEFAULT)
            }
            SCE_COFFEESCRIPT_COMMENTLINE | SCE_COFFEESCRIPT_STRINGEOL if sc.at_line_start() => {
                sc.set_state(SCE_COFFEESCRIPT_DEFAULT)
            }
            SCE_COFFEESCRIPT_STRING => {
                if c == b'\\' {
                    if matches!(sc.ch_next(), b'"' | b'\'' | b'\\') {
                        sc.forward();
                    }
                } else if c == b'"' {
                    sc.forward_set_state(SCE_COFFEESCRIPT_DEFAULT);
                } else if c == b'#' && sc.ch_next() == b'{' && depth < 5 {
                    saved[depth] = braces;
                    braces = 0;
                    depth += 1;
                    sc.set_state(SCE_COFFEESCRIPT_OPERATOR);
                    sc.forward_set_state(SCE_COFFEESCRIPT_DEFAULT);
                }
            }
            SCE_COFFEESCRIPT_CHARACTER => {
                if c == b'\\' {
                    if matches!(sc.ch_next(), b'"' | b'\'' | b'\\') {
                        sc.forward();
                    }
                } else if c == b'\'' {
                    sc.forward_set_state(SCE_COFFEESCRIPT_DEFAULT);
                }
            }
            SCE_COFFEESCRIPT_REGEX => {
                if sc.at_line_start() {
                    sc.set_state(SCE_COFFEESCRIPT_DEFAULT);
                } else if c == b'/' {
                    sc.forward();
                    while sc.ch().is_ascii_lowercase() {
                        sc.forward();
                    }
                    sc.set_state(SCE_COFFEESCRIPT_DEFAULT);
                } else if c == b'\\' && matches!(sc.ch_next(), b'\\' | b'/') {
                    sc.forward();
                }
            }
            SCE_COFFEESCRIPT_COMMENTBLOCK => {
                if sc.matches("###") {
                    sc.forward_n(2);
                    sc.forward_set_state(SCE_COFFEESCRIPT_DEFAULT);
                } else if c == b'\\' {
                    sc.forward();
                }
            }
            SCE_COFFEESCRIPT_VERBOSE_REGEX => {
                if sc.matches("///") {
                    sc.forward_n(2);
                    sc.forward_set_state(SCE_COFFEESCRIPT_DEFAULT);
                } else if c == b'#' {
                    sc.set_state(SCE_COFFEESCRIPT_VERBOSE_REGEX_COMMENT);
                } else if c == b'\\' {
                    sc.forward();
                }
            }
            SCE_COFFEESCRIPT_VERBOSE_REGEX_COMMENT if sc.at_line_start() => {
                sc.set_state(SCE_COFFEESCRIPT_VERBOSE_REGEX)
            }
            _ => {}
        }
        if sc.state == SCE_COFFEESCRIPT_DEFAULT {
            let c = sc.ch();
            if is_digit(c) || (c == b'.' && is_digit(sc.ch_next())) {
                sc.set_state(SCE_COFFEESCRIPT_NUMBER);
            } else if word_start(c) {
                sc.set_state(SCE_COFFEESCRIPT_IDENTIFIER);
            } else if sc.matches("///") {
                sc.set_state(SCE_COFFEESCRIPT_VERBOSE_REGEX);
                sc.forward_n(2);
            } else if c == b'/'
                && (ok_before_re(prev_non_white) || follows_keyword(sc))
                && (!matches!(prev_non_white, b'+' | b'-') || !follows_postfix(sc))
            {
                sc.set_state(SCE_COFFEESCRIPT_REGEX);
            } else if c == b'"' {
                sc.set_state(SCE_COFFEESCRIPT_STRING);
            } else if c == b'\'' {
                sc.set_state(SCE_COFFEESCRIPT_CHARACTER);
            } else if c == b'#' {
                if sc.matches("###") {
                    sc.set_state(SCE_COFFEESCRIPT_COMMENTBLOCK);
                    sc.forward_n(2);
                } else {
                    sc.set_state(SCE_COFFEESCRIPT_COMMENTLINE);
                }
            } else if is_operator(c) {
                sc.set_state(SCE_COFFEESCRIPT_OPERATOR);
                if c == b'.' {
                    for _ in 0..2 {
                        if sc.ch_next() != b'.' {
                            break;
                        }
                        sc.forward();
                    }
                } else if c == b'{' {
                    braces += 1;
                } else if c == b'}' {
                    braces -= 1;
                    if braces <= 0 && depth > 0 {
                        depth -= 1;
                        braces = saved[depth];
                        sc.forward_set_state(SCE_COFFEESCRIPT_STRING);
                        continue;
                    }
                }
            }
        }
        if !is_space(sc.ch()) && !space_equiv(sc.state) {
            prev_non_white = sc.ch();
        }
        let mut user = depth as u64 | ((braces.clamp(0, 255) as u64) << 3);
        for (i, s) in saved.iter().enumerate() {
            user |= (s.clamp(&0, &255).to_owned() as u64) << (11 + 8 * i);
        }
        sc.user = user;
        sc.forward();
    }
}
