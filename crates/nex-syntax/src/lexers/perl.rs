//! LexPerl.
//!
//! Lexilla starts lexing Perl again from the start of a string, here-doc
//! or format it is inside. This port instead records no checkpoints
//! inside those (`Sc::hold`), so it always starts again where none is
//! open.

use super::sce::*;
use super::*;

const PERLNUM_BINARY: u8 = 1;
const PERLNUM_OCTAL: u8 = 2;
const PERLNUM_FLOAT_EXP: u8 = 3;
const PERLNUM_HEX: u8 = 4;
const PERLNUM_DECIMAL: u8 = 5;
const PERLNUM_VECTOR: u8 = 6;
const PERLNUM_V_VECTOR: u8 = 7;
const PERLNUM_BAD: u8 = 8;

const BACK_NONE: u8 = 0;
const BACK_OPERATOR: u8 = 1;
const BACK_KEYWORD: u8 = 2;

const SUB_BEGIN: u8 = 0;
const SUB_HAS_PROTO: u8 = 1;
const SUB_HAS_ATTRIB: u8 = 2;
const SUB_HAS_MODULE: u8 = 3;
const SUB_HAS_SUB: u8 = 4;

const INTERPOLATE_SHIFT: u8 = SCE_PL_STRING_VAR - SCE_PL_STRING;
const HERE_DELIM_MAX: usize = 256;
const HERE_DELIM_CHAR_MAX: usize = 4;

fn word_start(c: u8) -> bool {
    c >= 0x80 || c.is_ascii_alphabetic() || c == b'_'
}

fn word(c: u8) -> bool {
    c >= 0x80 || c.is_ascii_alphanumeric() || c == b'_'
}

fn special_var(c: u8) -> bool {
    b"\"$;<>&`'+,./\\%:=~!?@[]".contains(&c)
}

fn control_var(c: u8) -> bool {
    b"ACDEFHILMNOPRSTVWX".contains(&c)
}

fn opposite(c: u8) -> u8 {
    match c {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        c => c,
    }
}

/// Scintilla's `MatchLineEnd`: at the first byte of a line end, or at
/// the end of the text.
fn match_line_end(sc: &Sc) -> bool {
    sc.at_end() || sc.ch() == b'\r' || (sc.ch() == b'\n' && sc.ch_prev() != b'\r')
}

/// Moves on by `n` bytes.
fn forward_bytes(sc: &mut Sc, n: usize) {
    let to = sc.pos + n;
    while sc.pos < to && !sc.at_end() {
        sc.forward();
    }
}

fn is_keyword(sc: &Sc, start: usize, end: usize, has: impl Fn(&str) -> bool) -> bool {
    let len = end.saturating_sub(start).min(30);
    let end = (start + len).min(sc.len());
    let s = String::from_utf8_lossy(&sc.text[start.min(end)..end]);
    has(&s)
}

fn skip_whitespace_comment(sc: &Sc, p: &mut usize) {
    while *p > 0 {
        let style = sc.style_at(*p);
        if style != SCE_PL_DEFAULT && style != SCE_PL_COMMENTLINE {
            break;
        }
        *p -= 1;
    }
}

fn disambiguate_bareword(
    sc: &Sc,
    bk: usize,
    mut fw: usize,
    back_flag: u8,
    back_pos: usize,
    end: usize,
) -> u8 {
    let mut result = 0;
    let mut brace = false;
    if back_flag == BACK_NONE {
        return result;
    }
    let moreback = back_pos <= sc.line_start_of(bk);
    let bk = back_pos.wrapping_sub(1);
    let at = |p: usize| if p == usize::MAX { 0 } else { sc.at(p) };
    let matches = |p: usize, s: &[u8]| p < sc.len() && sc.text[p..].starts_with(s);
    let ch = at(bk);
    if ch == b'{' && !moreback {
        brace = true;
    } else if (ch == b'&' && at(bk.wrapping_sub(1)) != b'&')
        || matches(bk.wrapping_sub(1), b"->")
        || matches(bk.wrapping_sub(1), b"::")
        || matches(bk.wrapping_sub(2), b"sub")
        || matches(bk.wrapping_sub(5), b"method")
    {
        result |= 1;
    }
    if matches!(ch, b'{' | b'(' | b'[' | b',') && fw < end {
        let mut c = at(fw);
        while is_space_or_tab(c) && fw < end {
            fw += 1;
            c = at(fw);
        }
        if (c == b'}' && brace) || matches(fw, b"=>") {
            result |= 2;
        }
    }
    result
}

fn find_prev_lexeme(sc: &Sc, bk: &mut usize, style: &mut u8) -> usize {
    skip_whitespace_comment(sc, bk);
    if *bk == 0 {
        return 0;
    }
    let mut size = 1;
    *style = sc.style_at(*bk);
    while *bk > 0 && sc.style_at(*bk - 1) == *style {
        *bk -= 1;
        size += 1;
    }
    size
}

fn style_before_brace_pair(sc: &Sc, mut bk: usize) -> u8 {
    let mut count = 1;
    if bk == 0 {
        return SCE_PL_DEFAULT;
    }
    loop {
        bk -= 1;
        if bk == 0 {
            break;
        }
        if sc.style_at(bk) == SCE_PL_OPERATOR {
            match sc.at(bk) {
                b';' => break,
                b'}' => count += 1,
                b'{' => {
                    count -= 1;
                    if count == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    if bk > 0 && count == 0 {
        bk -= 1;
        skip_whitespace_comment(sc, &mut bk);
        return sc.style_at(bk);
    }
    SCE_PL_DEFAULT
}

fn style_check_identifier(sc: &Sc, mut bk: usize) -> u8 {
    if sc.at(bk) == b'>' {
        return 1;
    }
    while bk > 0 && sc.style_at(bk) == SCE_PL_IDENTIFIER {
        bk -= 1;
    }
    while bk > 0 {
        let style = sc.style_at(bk);
        if style == SCE_PL_DEFAULT || style == SCE_PL_COMMENTLINE {
        } else if style == SCE_PL_OPERATOR {
            let m = |s: &[u8]| sc.text[bk - 1..].starts_with(s);
            if m(b"->") || m(b"::") {
                return 2;
            }
        } else {
            return 3;
        }
        bk -= 1;
    }
    0
}

/// Classifies the POD line at `pos`, leaving `pos` at its line end.
fn pod_line_scan(sc: &Sc, pos: &mut usize, end: usize) -> u8 {
    let mut state: i32 = -1;
    while *pos < end {
        let c = sc.at(*pos);
        if c == b'\n' || c == b'\r' {
            if c == b'\r' && sc.at(*pos + 1) == b'\n' {
                *pos += 1;
            }
            break;
        }
        if is_space_or_tab(c) {
            if state == -1 {
                state = SCE_PL_DEFAULT as i32;
            }
        } else if state == SCE_PL_DEFAULT as i32 {
            state = SCE_PL_POD_VERB as i32;
        } else if state != SCE_PL_POD_VERB as i32 {
            state = SCE_PL_POD as i32;
        }
        *pos += 1;
    }
    if state == -1 {
        SCE_PL_DEFAULT
    } else {
        state as u8
    }
}

fn style_check_sub_prototype(sc: &Sc, mut bk: usize) -> bool {
    let mut state = SUB_BEGIN;
    loop {
        let mut style2 = SCE_PL_DEFAULT;
        let mut pos2 = bk;
        let len2 = find_prev_lexeme(sc, &mut pos2, &mut style2);
        let mut style1 = SCE_PL_DEFAULT;
        let mut pos1 = pos2.saturating_sub(1);
        let len1 = find_prev_lexeme(sc, &mut pos1, &mut style1);
        if len1 == 0 || len2 == 0 {
            break;
        }
        let m = |p: usize, s: &[u8]| sc.text[p..].starts_with(s);
        if style1 == SCE_PL_OPERATOR && len1 == 1 && sc.at(pos1) == b':' {
            if style2 == SCE_PL_IDENTIFIER || style2 == SCE_PL_WORD {
                if len2 == 9 && m(pos2, b"prototype") {
                    if state == SUB_BEGIN {
                        state = SUB_HAS_PROTO;
                    } else {
                        break;
                    }
                } else if state == SUB_HAS_PROTO || state == SUB_HAS_ATTRIB {
                    state = SUB_HAS_ATTRIB;
                } else {
                    break;
                }
            } else {
                break;
            }
        } else if style1 == SCE_PL_OPERATOR && len1 == 2 && m(pos1, b"::") {
            if style2 == SCE_PL_IDENTIFIER {
                state = SUB_HAS_MODULE;
            } else {
                break;
            }
        } else if (style1 == SCE_PL_WORD || style1 == SCE_PL_IDENTIFIER)
            && ((len1 == 3 && m(pos1, b"sub")) || (len1 == 6 && m(pos1, b"method")))
        {
            if style2 == SCE_PL_IDENTIFIER {
                state = SUB_HAS_SUB;
            } else {
                break;
            }
        } else {
            break;
        }
        bk = pos1.saturating_sub(1);
        if state == SUB_HAS_SUB {
            break;
        }
    }
    state == SUB_HAS_SUB
}

fn actual_num_style(num: u8) -> u8 {
    match num {
        PERLNUM_VECTOR | PERLNUM_V_VECTOR => SCE_PL_STRING,
        PERLNUM_BAD => SCE_PL_ERROR,
        _ => SCE_PL_NUMBER,
    }
}

fn input_symbol_scan(sc: &Sc) -> usize {
    let mut len = 0;
    loop {
        len += 1;
        let c = sc.rel(len as isize);
        if c == 0 || c == b'\r' || c == b'\n' {
            return 0;
        }
        if c == b'>' {
            if sc.matches("<=>") {
                return 0;
            }
            return len;
        }
    }
}

fn interpolate_segment(sc: &mut Sc, mut max: usize, pattern: bool) {
    let r = |sc: &Sc, n: usize| sc.rel(n as isize);
    while max > 0 {
        let mut var = false;
        let mut len = 0;
        if max > 1 && (sc.ch() == b'$' || sc.ch() == b'@') {
            let mut braces = false;
            len = 1;
            if sc.ch() == b'$' && sc.ch_next() == b'#' {
                len += 1;
            }
            while max > len && r(sc, len) == b'$' {
                len += 1;
            }
            if max > len && r(sc, len) == b'{' {
                len += 1;
                braces = true;
            }
            if max > len {
                let c = r(sc, len);
                if word_start(c) {
                    len += 1;
                    var = true;
                    while max > len && word(r(sc, len)) {
                        len += 1;
                    }
                } else if braces && c.is_ascii_digit() && len == 2 {
                    len += 1;
                    var = true;
                }
            }
            if braces {
                if max > len && r(sc, len) == b'}' {
                    len += 1;
                } else {
                    var = false;
                }
            }
        }
        if !var && max > 1 {
            let c = sc.ch_next();
            if sc.ch() == b'$' {
                len = 1;
                if c.is_ascii_digit() {
                    len += 1;
                    var = true;
                    while max > len && r(sc, len).is_ascii_digit() {
                        len += 1;
                    }
                } else if special_var(c) || (!pattern && matches!(c, b'(' | b')' | b'|')) {
                    len += 1;
                    var = true;
                } else if c == b'^' {
                    len += 1;
                    if max > len && control_var(r(sc, len)) {
                        len += 1;
                        var = true;
                    }
                }
            } else if sc.ch() == b'@' {
                len = 1;
                if !pattern && (c == b'+' || c == b'-') {
                    len += 1;
                    var = true;
                }
            }
        }
        if var {
            if sc.state < SCE_PL_STRING_VAR {
                sc.set_state(sc.state + INTERPOLATE_SHIFT);
            }
            forward_bytes(sc, len);
            max = max.saturating_sub(len);
        } else {
            if sc.state >= SCE_PL_STRING_VAR {
                sc.set_state(sc.state - INTERPOLATE_SHIFT);
            }
            let p = sc.pos;
            sc.forward();
            max = max.saturating_sub((sc.pos - p).max(1));
        }
        if sc.at_end() {
            break;
        }
    }
    if sc.state >= SCE_PL_STRING_VAR {
        sc.set_state(sc.state - INTERPOLATE_SHIFT);
    }
}

#[derive(Default)]
struct HereDoc {
    state: u8,
    quote: u8,
    quoted: bool,
    strip_indent: bool,
    delimiter: Vec<u8>,
}

struct Quote {
    rep: i32,
    count: i32,
    up: u8,
    down: u8,
}

impl Quote {
    fn new(rep: i32) -> Quote {
        Quote {
            rep,
            count: 0,
            up: 0,
            down: 0,
        }
    }

    fn open(&mut self, u: u8) {
        self.count += 1;
        self.up = u;
        self.down = opposite(u);
    }
}

/// Lengths of the segment from here that `stop` does not end, and how it
/// ended (0: at the end of the text).
fn scan(sc: &Sc, mut stop: impl FnMut(u8, usize) -> Option<u8>) -> (usize, u8) {
    let mut len = 0;
    loop {
        let c = sc.rel(len as isize);
        if c == 0 {
            return (len, 0);
        }
        if let Some(end) = stop(c, len) {
            return (len, end);
        }
        len += 1;
    }
}

pub fn perl(sc: &mut Sc, kw: &Keywords) {
    let keyword = |s: &str| kw.has("instre1", s);
    let re_word = |s: &str| matches!(s, "elsif" | "if" | "split" | "while");
    let single_char_op = |c: u8| b"rwxoRWXOezsfdlpSbctugkTBMAC".contains(&c);
    let perl_operator = |c: u8| b"^&\\()-+=|{}[]:;>,?!.~".contains(&c);
    let q_delim = |c: u8| b"qrwx".contains(&c);
    let modifier = |c: u8| c.is_ascii_alphabetic();
    let prefer_re_set = |c: u8| b"*/<%".contains(&c);
    let var = |c: u8| c >= 0x80 || c.is_ascii_alphanumeric() || b"#$_'".contains(&c);
    let array = |c: u8| c >= 0x80 || c.is_ascii_alphabetic() || b"#$_+-".contains(&c);
    let hash = |c: u8| c >= 0x80 || c.is_ascii_alphabetic() || b"#$_!^+-".contains(&c);
    let non_here_doc = |c: u8| c.is_ascii_digit() || b"=$@".contains(&c);
    let here_doc_delim = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let sub_prototype = |c: u8| b"\\[$@%&*+];_ \t".contains(&c);
    let repetition = |c: u8| c.is_ascii_digit() || b")\"'".contains(&c);
    let format_start = |c: u8| c.is_ascii_alphabetic() || c == b'_' || c == b'=';
    let format = here_doc_delim;

    let mut here = HereDoc::default();
    let mut quote = Quote::new(1);
    let mut num_state = PERLNUM_DECIMAL;
    let mut dots = 0;
    let end = sc.len();

    // lexing never starts again inside anything but these
    if !matches!(
        sc.state,
        SCE_PL_DEFAULT
            | SCE_PL_COMMENTLINE
            | SCE_PL_POD
            | SCE_PL_POD_VERB
            | SCE_PL_DATASECTION
            | SCE_PL_ERROR
    ) {
        sc.state = SCE_PL_DEFAULT;
    }
    let mut back_flag = BACK_NONE;
    let mut back_pos = sc.pos;
    if back_pos > 0 {
        back_pos -= 1;
        skip_whitespace_comment(sc, &mut back_pos);
        match sc.style_at(back_pos) {
            SCE_PL_OPERATOR => back_flag = BACK_OPERATOR,
            SCE_PL_WORD => back_flag = BACK_KEYWORD,
            _ => {}
        }
        back_pos += 1;
    }

    while sc.more() {
        match sc.state {
            SCE_PL_OPERATOR => {
                sc.set_state(SCE_PL_DEFAULT);
                back_flag = BACK_OPERATOR;
                back_pos = sc.pos;
            }
            SCE_PL_IDENTIFIER => {
                if (!word(sc.ch()) && sc.ch() != b'\'') || sc.matches("..") || sc.ch_prev() == b'>'
                {
                    sc.set_state(SCE_PL_DEFAULT);
                }
            }
            SCE_PL_WORD => {
                if !word(sc.ch()) {
                    let s = sc.current_str();
                    if s == "__DATA__" || s == "__END__" {
                        sc.change_state(SCE_PL_DATASECTION);
                    } else {
                        if s == "format" {
                            sc.set_state(SCE_PL_FORMAT_IDENT);
                            here.state = 0;
                        } else {
                            sc.set_state(SCE_PL_DEFAULT);
                        }
                        back_flag = BACK_KEYWORD;
                        back_pos = sc.pos;
                    }
                }
            }
            SCE_PL_SCALAR | SCE_PL_ARRAY | SCE_PL_HASH | SCE_PL_SYMBOLTABLE => {
                if sc.matches("::") {
                    sc.forward();
                } else if !var(sc.ch()) {
                    if sc.pos - sc.seg_start() == 1 {
                        sc.forward();
                    }
                    sc.set_state(SCE_PL_DEFAULT);
                }
            }
            SCE_PL_NUMBER => 'num: {
                let c = sc.ch();
                if c == b'.' {
                    if sc.ch_next() == b'.' {
                        // range operator
                    } else if num_state <= PERLNUM_FLOAT_EXP {
                        sc.set_state(SCE_PL_OPERATOR);
                        break 'num;
                    } else {
                        dots += 1;
                        if num_state == PERLNUM_DECIMAL {
                            if dots <= 1 {
                                break 'num;
                            }
                            if is_digit(sc.ch_next()) {
                                num_state = PERLNUM_VECTOR;
                                break 'num;
                            }
                        } else if num_state == PERLNUM_HEX {
                            if dots <= 1 && is_hex(sc.ch_next()) {
                                break 'num;
                            }
                            sc.set_state(SCE_PL_OPERATOR);
                            break 'num;
                        } else if is_digit(sc.ch_next()) {
                            break 'num;
                        }
                    }
                } else if c == b'_' {
                    break 'num;
                } else if num_state == PERLNUM_DECIMAL {
                    if c == b'E' || c == b'e' {
                        num_state = PERLNUM_FLOAT_EXP;
                        if matches!(sc.ch_next(), b'+' | b'-') {
                            sc.forward();
                        }
                        break 'num;
                    } else if is_digit(c) {
                        break 'num;
                    }
                } else if num_state == PERLNUM_HEX {
                    if c == b'P' || c == b'p' {
                        num_state = PERLNUM_FLOAT_EXP;
                        if matches!(sc.ch_next(), b'+' | b'-') {
                            sc.forward();
                        }
                        break 'num;
                    } else if is_hex(c) {
                        break 'num;
                    }
                } else if num_state == PERLNUM_VECTOR || num_state == PERLNUM_V_VECTOR {
                    if is_digit(c) {
                        break 'num;
                    }
                    if word(c) && dots == 0 {
                        sc.change_state(SCE_PL_IDENTIFIER);
                        break 'num;
                    }
                } else if is_digit(c) {
                    if num_state == PERLNUM_FLOAT_EXP
                        || (num_state == PERLNUM_OCTAL && c <= b'7')
                        || (num_state == PERLNUM_BINARY && c <= b'1')
                    {
                        break 'num;
                    }
                    num_state = PERLNUM_BAD;
                    break 'num;
                }
                sc.change_state(actual_num_style(num_state));
                sc.set_state(SCE_PL_DEFAULT);
            }
            SCE_PL_COMMENTLINE => {
                if sc.at_line_start() {
                    sc.set_state(SCE_PL_DEFAULT);
                }
            }
            SCE_PL_HERE_DELIM => {
                if here.state == 0 {
                    let mut delim = sc.ch_next();
                    let mut ws_skip = 0;
                    here.state = 1;
                    here.quote = delim;
                    here.quoted = false;
                    here.strip_indent = false;
                    here.delimiter.clear();
                    if delim == b'~' {
                        sc.forward();
                        here.strip_indent = true;
                        delim = sc.ch_next();
                        here.quote = delim;
                    }
                    if is_space_or_tab(delim) {
                        let mut i = sc.pos + 1;
                        while i < end && is_space_or_tab(delim) {
                            i += 1;
                            delim = sc.at(i);
                        }
                        ws_skip = i - sc.pos - 1;
                    }
                    if delim == b'\'' || delim == b'"' || delim == b'`' {
                        forward_bytes(sc, ws_skip + 1);
                        here.quote = delim;
                        here.quoted = true;
                    } else if (ws_skip == 0 && non_here_doc(sc.ch_next())) || ws_skip > 0 {
                        sc.change_state(SCE_PL_OPERATOR);
                        sc.forward_set_state(SCE_PL_DEFAULT);
                        back_flag = BACK_OPERATOR;
                        back_pos = sc.pos;
                        here.state = 0;
                    } else if ws_skip == 0 && here.quote == b'\\' {
                        sc.forward();
                    }
                } else if here.state == 1 {
                    back_flag = BACK_NONE;
                    if here.quoted {
                        if sc.ch() == here.quote {
                            sc.forward_set_state(SCE_PL_DEFAULT);
                        } else if !sc.at_line_end() {
                            if sc.ch() == b'\\' && sc.ch_next() == here.quote {
                                sc.forward();
                            }
                            if sc.ch() != b'\r' {
                                here.delimiter.push(sc.ch());
                                let mut i = sc.pos + 1;
                                while (0x80..0xC0).contains(&sc.at(i)) {
                                    here.delimiter.push(sc.at(i));
                                    i += 1;
                                }
                            }
                        }
                    } else if here_doc_delim(sc.ch()) {
                        here.delimiter.push(sc.ch());
                    } else {
                        sc.set_state(SCE_PL_DEFAULT);
                    }
                    if here.delimiter.len() >= HERE_DELIM_MAX - HERE_DELIM_CHAR_MAX - 1 {
                        sc.set_state(SCE_PL_ERROR);
                        here.state = 0;
                    }
                }
            }
            SCE_PL_HERE_Q | SCE_PL_HERE_QQ | SCE_PL_HERE_QX => 'here: {
                sc.complete();
                if here.strip_indent {
                    while is_space_or_tab(sc.ch()) && !sc.at_line_end() {
                        sc.forward();
                    }
                }
                let len = here.delimiter.len();
                if len == 0 || sc.text[sc.pos..].starts_with(&here.delimiter) {
                    let c = sc.rel(len as isize);
                    if c == b'\r' || c == b'\n' {
                        forward_bytes(sc, len);
                        sc.set_state(SCE_PL_DEFAULT);
                        back_flag = BACK_NONE;
                        here.state = 0;
                        if !sc.at_line_end() {
                            sc.forward();
                        }
                        break 'here;
                    }
                }
                if sc.state == SCE_PL_HERE_Q {
                    while !sc.at_line_end() {
                        sc.forward();
                    }
                    break 'here;
                }
                while !sc.at_line_end() {
                    let (len, end_type) = scan(sc, |c, _| match c {
                        b'\\' => Some(1),
                        b'\r' | b'\n' => Some(2),
                        _ => None,
                    });
                    if len > 0 {
                        interpolate_segment(sc, len, false);
                    }
                    if end_type == 1 {
                        sc.forward();
                        if sc.ch() != b'\r' && sc.ch() != b'\n' {
                            sc.forward();
                        }
                    } else if !sc.at_line_end() {
                        sc.forward();
                    }
                }
            }
            SCE_PL_POD | SCE_PL_POD_VERB => {
                let mut fw = sc.pos;
                let ln = sc.line();
                if sc.at_line_start() && sc.matches("=cut") {
                    sc.set_state(SCE_PL_POD);
                    sc.forward_n(4);
                    sc.set_state(SCE_PL_DEFAULT);
                    sc.set_line_state_of(ln, SCE_PL_POD as i32);
                } else {
                    let mut pod = pod_line_scan(sc, &mut fw, end);
                    sc.set_line_state_of(ln, pod as i32);
                    let prev = if ln > 0 { sc.line_state(ln - 1) } else { 0 };
                    if pod == SCE_PL_DEFAULT {
                        if sc.state == SCE_PL_POD_VERB {
                            let mut fw2 = fw;
                            let mut line2 = ln;
                            while fw2 < end.saturating_sub(1) && pod == SCE_PL_DEFAULT {
                                fw = fw2;
                                fw2 += 1;
                                line2 += 1;
                                pod = pod_line_scan(sc, &mut fw2, end);
                                sc.set_line_state_of(line2, pod as i32);
                            }
                            if pod == SCE_PL_POD {
                                sc.set_state(SCE_PL_POD);
                            } else {
                                fw = fw2;
                            }
                        }
                    } else {
                        if pod == SCE_PL_POD_VERB && prev == SCE_PL_POD as i32 {
                            pod = SCE_PL_POD;
                            sc.set_line_state_of(ln, pod as i32);
                        } else if pod == SCE_PL_POD && prev == SCE_PL_POD_VERB as i32 {
                            pod = SCE_PL_POD_VERB;
                            sc.set_line_state_of(ln, pod as i32);
                        }
                        sc.set_state(pod);
                    }
                    forward_bytes(sc, fw.saturating_sub(sc.pos));
                }
            }
            SCE_PL_REGEX | SCE_PL_STRING_QR => {
                if quote.rep <= 0 {
                    if !modifier(sc.ch()) {
                        sc.set_state(SCE_PL_DEFAULT);
                    }
                } else if quote.up == 0 && !is_space(sc.ch()) {
                    quote.open(sc.ch());
                } else {
                    let (len, end_type) = scan(sc, |c, _| {
                        if is_space(c) {
                            Some(0)
                        } else if c == b'\\' && quote.up != b'\\' {
                            Some(1)
                        } else if c == quote.down {
                            quote.count -= 1;
                            if quote.count == 0 {
                                quote.rep -= 1;
                                Some(0)
                            } else {
                                None
                            }
                        } else {
                            if c == quote.up {
                                quote.count += 1;
                            }
                            None
                        }
                    });
                    if len > 0 {
                        if quote.up != b'\'' {
                            interpolate_segment(sc, len, true);
                        } else {
                            forward_bytes(sc, len);
                        }
                    }
                    if end_type == 1 {
                        sc.forward();
                    }
                }
            }
            SCE_PL_REGSUBST | SCE_PL_XLAT => {
                if quote.rep <= 0 {
                    if !modifier(sc.ch()) {
                        sc.set_state(SCE_PL_DEFAULT);
                    }
                } else if quote.up == 0 && !is_space(sc.ch()) {
                    quote.open(sc.ch());
                } else {
                    let pattern = quote.rep == 2;
                    let text = sc.text;
                    let pos = sc.pos;
                    let (len, end_type) = scan(sc, |c, len| {
                        if c == b'\\' && quote.up != b'\\' {
                            Some(2)
                        } else if quote.count == 0 && quote.rep == 1 {
                            if is_space(c) {
                                Some(0)
                            } else if c == b'#'
                                && is_space_or_tab(
                                    text.get((pos + len).wrapping_sub(1)).copied().unwrap_or(0),
                                )
                            {
                                Some(3)
                            } else {
                                quote.open(c);
                                Some(0)
                            }
                        } else if c == quote.down {
                            let mut end_type = None;
                            quote.count -= 1;
                            if quote.count == 0 {
                                quote.rep -= 1;
                                end_type = Some(1);
                            }
                            if quote.up == quote.down {
                                quote.count += 1;
                            }
                            end_type
                        } else if c == quote.up {
                            quote.count += 1;
                            None
                        } else if is_space(c) {
                            Some(0)
                        } else {
                            None
                        }
                    });
                    if len > 0 {
                        if sc.state == SCE_PL_REGSUBST && quote.up != b'\'' {
                            interpolate_segment(sc, len, pattern);
                        } else {
                            forward_bytes(sc, len);
                        }
                    }
                    if end_type == 2 {
                        sc.forward();
                    } else if end_type == 3 {
                        sc.set_state(SCE_PL_DEFAULT);
                    }
                }
            }
            SCE_PL_STRING_Q | SCE_PL_STRING_QQ | SCE_PL_STRING_QX | SCE_PL_STRING_QW
            | SCE_PL_STRING | SCE_PL_CHARACTER | SCE_PL_BACKTICKS => {
                if quote.down == 0 && !is_space(sc.ch()) {
                    quote.open(sc.ch());
                } else {
                    let (len, end_type) = scan(sc, |c, _| {
                        if is_space(c) {
                            Some(0)
                        } else if c == b'\\' && quote.up != b'\\' {
                            Some(2)
                        } else if c == quote.down {
                            quote.count -= 1;
                            if quote.count == 0 {
                                Some(3)
                            } else {
                                None
                            }
                        } else {
                            if c == quote.up {
                                quote.count += 1;
                            }
                            None
                        }
                    });
                    if len > 0 {
                        let interpolate = match sc.state {
                            SCE_PL_STRING | SCE_PL_STRING_QQ | SCE_PL_BACKTICKS => true,
                            SCE_PL_STRING_QX => quote.up != b'\'',
                            _ => false,
                        };
                        if interpolate {
                            interpolate_segment(sc, len, false);
                        } else {
                            forward_bytes(sc, len);
                        }
                    }
                    if end_type == 2 {
                        sc.forward();
                    } else if end_type == 3 {
                        sc.forward_set_state(SCE_PL_DEFAULT);
                    }
                }
            }
            SCE_PL_SUB_PROTOTYPE => {
                let mut i = 0;
                while sub_prototype(sc.rel(i)) {
                    i += 1;
                }
                if sc.rel(i) == b')' {
                    forward_bytes(sc, i as usize);
                    sc.forward_set_state(SCE_PL_DEFAULT);
                } else {
                    sc.change_state(SCE_PL_OPERATOR);
                    sc.set_state(SCE_PL_DEFAULT);
                }
            }
            SCE_PL_FORMAT => {
                sc.complete();
                if sc.ch() == b'.' {
                    sc.forward();
                    if sc.at_line_end() || (sc.ch() == b'\r' && sc.ch_next() == b'\n') {
                        sc.set_state(SCE_PL_DEFAULT);
                    }
                }
                while !sc.at_line_end() {
                    sc.forward();
                }
            }
            SCE_PL_ERROR => {
                if match_line_end(sc) {
                    sc.set_state(SCE_PL_DEFAULT);
                }
            }
            _ => {}
        }
        if sc.state == SCE_PL_FORMAT_IDENT {
            if is_space_or_tab(sc.ch()) {
                sc.change_state(SCE_PL_DEFAULT);
                while is_space_or_tab(sc.ch()) && !sc.at_line_end() {
                    sc.forward();
                }
                sc.set_state(SCE_PL_FORMAT_IDENT);
            }
            if format_start(sc.ch()) {
                if sc.ch() != b'=' {
                    loop {
                        sc.forward();
                        if !format(sc.ch()) {
                            break;
                        }
                    }
                }
                while is_space_or_tab(sc.ch()) && !sc.at_line_end() {
                    sc.forward();
                }
                if sc.ch() == b'=' {
                    sc.forward_set_state(SCE_PL_DEFAULT);
                    here.state = 3;
                } else {
                    sc.change_state(SCE_PL_IDENTIFIER);
                    sc.set_state(SCE_PL_DEFAULT);
                }
            } else {
                sc.change_state(SCE_PL_DEFAULT);
            }
            back_flag = BACK_NONE;
        }
        if here.state == 1 && match_line_end(sc) {
            let mut new = SCE_PL_HERE_QQ;
            here.state = 2;
            if here.quoted {
                if sc.state == SCE_PL_HERE_DELIM {
                    sc.change_state(SCE_PL_ERROR);
                }
                new = match here.quote {
                    b'\'' => SCE_PL_HERE_Q,
                    b'`' => SCE_PL_HERE_QX,
                    _ => SCE_PL_HERE_QQ,
                };
            } else if here.quote == b'\\' {
                new = SCE_PL_HERE_Q;
            }
            sc.set_state(new);
        }
        if here.state == 3 && match_line_end(sc) {
            here.state = 0;
            sc.set_state(SCE_PL_FORMAT);
        }
        if sc.state == SCE_PL_DEFAULT && !sc.at_end() {
            let c = sc.ch();
            let n = sc.ch_next();
            if is_digit(c) || (is_digit(n) && (c == b'.' || c == b'v')) {
                sc.set_state(SCE_PL_NUMBER);
                back_flag = BACK_NONE;
                num_state = PERLNUM_DECIMAL;
                dots = 0;
                if c == b'0' {
                    if n == b'x' || n == b'X' {
                        num_state = PERLNUM_HEX;
                    } else if n == b'b' || n == b'B' {
                        num_state = PERLNUM_BINARY;
                    } else if is_digit(n) {
                        num_state = PERLNUM_OCTAL;
                    }
                    if num_state != PERLNUM_DECIMAL {
                        sc.forward();
                    }
                } else if c == b'v' {
                    num_state = PERLNUM_V_VECTOR;
                }
            } else if word(c) {
                sc.set_state(SCE_PL_WORD);
                if sc.ch_prev() == b':' && sc.rel(-2) == b':' {
                    sc.change_state(SCE_PL_IDENTIFIER);
                }
                let bk = sc.pos;
                let mut fw = sc.pos + 1;
                let n2 = sc.rel(2);
                if c == b's' && !word(n) {
                    sc.change_state(SCE_PL_REGSUBST);
                    quote = Quote::new(2);
                } else if c == b'm' && !word(n) {
                    sc.change_state(SCE_PL_REGEX);
                    quote = Quote::new(1);
                } else if c == b'q' && !word(n) {
                    sc.change_state(SCE_PL_STRING_Q);
                    quote = Quote::new(1);
                } else if c == b'y' && !word(n) {
                    sc.change_state(SCE_PL_XLAT);
                    quote = Quote::new(2);
                } else if c == b't' && n == b'r' && !word(n2) {
                    sc.change_state(SCE_PL_XLAT);
                    quote = Quote::new(2);
                    sc.forward();
                    fw += 1;
                } else if c == b'q' && q_delim(n) && !word(n2) {
                    sc.change_state(match n {
                        b'q' => SCE_PL_STRING_QQ,
                        b'x' => SCE_PL_STRING_QX,
                        b'r' => SCE_PL_STRING_QR,
                        _ => SCE_PL_STRING_QW,
                    });
                    quote = Quote::new(1);
                    sc.forward();
                    fw += 1;
                } else if c == b'x'
                    && (n == b'=' || !word(n) || (repetition(sc.ch_prev()) && is_digit(n)))
                {
                    sc.change_state(SCE_PL_OPERATOR);
                }
                if sc.state == SCE_PL_WORD {
                    while word(sc.at(fw)) {
                        fw += 1;
                    }
                    if !is_keyword(sc, sc.seg_start(), fw, keyword) {
                        sc.change_state(SCE_PL_IDENTIFIER);
                    }
                }
                if sc.state != SCE_PL_IDENTIFIER
                    && bk > 0
                    && disambiguate_bareword(sc, bk, fw, back_flag, back_pos, end) != 0
                {
                    sc.change_state(SCE_PL_IDENTIFIER);
                }
                back_flag = BACK_NONE;
            } else if c == b'#' {
                sc.set_state(SCE_PL_COMMENTLINE);
            } else if c == b'"' || c == b'`' {
                sc.set_state(if c == b'"' {
                    SCE_PL_STRING
                } else {
                    SCE_PL_BACKTICKS
                });
                quote = Quote::new(1);
                quote.open(c);
                back_flag = BACK_NONE;
            } else if c == b'\'' {
                if sc.ch_prev() == b'&' && word_start(n) {
                    sc.set_state(SCE_PL_IDENTIFIER);
                } else {
                    sc.set_state(SCE_PL_CHARACTER);
                    quote = Quote::new(1);
                    quote.open(c);
                }
                back_flag = BACK_NONE;
            } else if c == b'$' {
                sc.set_state(SCE_PL_SCALAR);
                if n == b'{' {
                    sc.forward_set_state(SCE_PL_OPERATOR);
                } else if is_space(n) {
                    sc.forward_set_state(SCE_PL_DEFAULT);
                } else {
                    sc.forward();
                    if sc.matches("``") || sc.matches("::") {
                        sc.forward();
                    }
                }
                back_flag = BACK_NONE;
            } else if c == b'@' {
                sc.set_state(SCE_PL_ARRAY);
                if array(n) {
                } else if n == b':' && sc.rel(2) == b':' {
                    forward_bytes(sc, 2);
                } else if n == b'{' || n == b'[' {
                    sc.forward_set_state(SCE_PL_OPERATOR);
                } else {
                    sc.change_state(SCE_PL_OPERATOR);
                }
                back_flag = BACK_NONE;
            } else if prefer_re_set(c) {
                let mut prefer_re = false;
                let is_here_doc = sc.matches("<<");
                let mut here_doc_space = false;
                let mut bk = sc.pos.saturating_sub(1);
                sc.complete();
                if sc.style_at(bk) == SCE_PL_DEFAULT {
                    here_doc_space = true;
                }
                skip_whitespace_comment(sc, &mut bk);
                if bk == 0 {
                    prefer_re = true;
                } else {
                    let bkch = sc.at(bk);
                    match sc.style_at(bk) {
                        SCE_PL_OPERATOR => {
                            prefer_re = true;
                            if bkch == b')' || bkch == b']' {
                                prefer_re = false;
                            } else if bkch == b'}' {
                                if matches!(
                                    style_before_brace_pair(sc, bk),
                                    SCE_PL_SCALAR
                                        | SCE_PL_ARRAY
                                        | SCE_PL_HASH
                                        | SCE_PL_SYMBOLTABLE
                                        | SCE_PL_OPERATOR
                                ) {
                                    prefer_re = false;
                                }
                            } else if (bkch == b'+' || bkch == b'-')
                                && bkch == sc.at(bk.wrapping_sub(1))
                                && bkch != sc.at(bk.wrapping_sub(2))
                            {
                                prefer_re = false;
                            }
                        }
                        SCE_PL_IDENTIFIER => {
                            prefer_re = true;
                            let s = style_check_identifier(sc, bk);
                            if s == 1 || s == 2 {
                                prefer_re = false;
                            } else if s == 3 {
                                prefer_re = !after_operand(sc);
                            }
                        }
                        SCE_PL_SCALAR => {
                            if is_here_doc && here_doc_space {
                                prefer_re = true;
                            }
                        }
                        SCE_PL_WORD => {
                            prefer_re = true;
                            if c == b'/' {
                                let bkend = bk + 1;
                                while bk > 0 && sc.style_at(bk - 1) == SCE_PL_WORD {
                                    bk -= 1;
                                }
                                if !is_keyword(sc, bk, bkend, re_word) {
                                    prefer_re = !after_operand(sc);
                                }
                            } else {
                                prefer_re = !after_operand(sc);
                            }
                        }
                        SCE_PL_POD | SCE_PL_HERE_Q | SCE_PL_HERE_QQ | SCE_PL_HERE_QX => {
                            prefer_re = true
                        }
                        _ => {}
                    }
                }
                back_flag = BACK_NONE;
                if is_here_doc {
                    if sc.matches("<<>>") {
                        sc.set_state(SCE_PL_OPERATOR);
                        sc.forward_n(3);
                    } else if prefer_re {
                        sc.set_state(SCE_PL_HERE_DELIM);
                        here.state = 0;
                    } else {
                        sc.set_state(SCE_PL_OPERATOR);
                        sc.forward();
                    }
                } else if c == b'*' {
                    if prefer_re {
                        sc.set_state(SCE_PL_SYMBOLTABLE);
                        if n == b':' && sc.rel(2) == b':' {
                            forward_bytes(sc, 2);
                        } else if n == b'{' {
                            sc.forward_set_state(SCE_PL_OPERATOR);
                        } else {
                            sc.forward();
                        }
                    } else {
                        sc.set_state(SCE_PL_OPERATOR);
                        if n == b'*' {
                            sc.forward();
                        }
                    }
                } else if c == b'%' {
                    if prefer_re {
                        sc.set_state(SCE_PL_HASH);
                        if hash(n) {
                            sc.forward();
                        } else if n == b':' && sc.rel(2) == b':' {
                            forward_bytes(sc, 2);
                        } else if n == b'{' {
                            sc.forward_set_state(SCE_PL_OPERATOR);
                        } else {
                            sc.change_state(SCE_PL_OPERATOR);
                        }
                    } else {
                        sc.set_state(SCE_PL_OPERATOR);
                    }
                } else if c == b'<' {
                    let i = if prefer_re { input_symbol_scan(sc) } else { 0 };
                    if i > 0 {
                        sc.set_state(SCE_PL_IDENTIFIER);
                        sc.forward_n(i);
                    } else {
                        sc.set_state(SCE_PL_OPERATOR);
                    }
                } else if prefer_re {
                    sc.set_state(SCE_PL_REGEX);
                    quote = Quote::new(1);
                    quote.open(c);
                } else {
                    sc.set_state(SCE_PL_OPERATOR);
                    if n == b'/' {
                        sc.forward();
                    }
                }
            } else if c == b'=' && modifier(n) && sc.at_line_start() {
                sc.set_state(SCE_PL_POD);
                back_flag = BACK_NONE;
            } else if c == b'-' && word_start(n) {
                let bk = sc.pos;
                let mut fw = 2;
                if single_char_op(n) && !word(sc.rel(2)) {
                    sc.set_state(SCE_PL_WORD);
                } else {
                    while word(sc.rel(fw)) {
                        fw += 1;
                    }
                    sc.set_state(SCE_PL_OPERATOR);
                }
                if disambiguate_bareword(sc, bk, bk + fw as usize, back_flag, back_pos, end) & 2
                    != 0
                {
                    sc.change_state(SCE_PL_IDENTIFIER);
                }
                back_flag = BACK_NONE;
            } else if c == b'(' && sc.pos > 0 {
                sc.complete();
                if style_check_sub_prototype(sc, sc.pos - 1) {
                    sc.set_state(SCE_PL_SUB_PROTOTYPE);
                    back_flag = BACK_NONE;
                } else {
                    sc.set_state(SCE_PL_OPERATOR);
                }
            } else if perl_operator(c) {
                sc.set_state(SCE_PL_OPERATOR);
                if sc.matches("..") {
                    sc.forward();
                    if sc.ch_next() == b'.' {
                        sc.forward();
                    }
                }
            } else if c == 4 || c == 26 {
                sc.set_state(SCE_PL_DATASECTION);
            } else {
                sc.complete();
            }
        }
        sc.hold = here.state != 0
            || !matches!(
                sc.state,
                SCE_PL_DEFAULT
                    | SCE_PL_COMMENTLINE
                    | SCE_PL_POD
                    | SCE_PL_POD_VERB
                    | SCE_PL_DATASECTION
                    | SCE_PL_ERROR
                    | SCE_PL_OPERATOR
            );
        sc.forward();
    }
    sc.hold = false;
}

/// For `/`, `*`, `%` and `<` after a bare identifier or keyword: whether
/// what follows reads as an operator (`preferRE` false).
fn after_operand(sc: &Sc) -> bool {
    let n = sc.ch_next();
    match sc.ch() {
        b'/' => is_space(n) || is_digit(n) || n == b'/',
        b'*' | b'%' => is_space(n) || is_digit(n) || sc.matches("**"),
        b'<' => is_space(n) || n == b'=',
        _ => false,
    }
}
