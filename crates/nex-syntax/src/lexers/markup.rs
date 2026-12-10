//! LaTeX, TeX, txt2tags, error lists and ANSI escape sequences.

use super::sce::*;
use super::*;

/// The math mode of LaTeX: none, inline (`$`, `\(`) or display (`$$`,
/// `\[`, `equation`).
fn latex_reset(mode: u64) -> u8 {
    match mode {
        1 => SCE_L_MATH,
        2 => SCE_L_MATH2,
        _ => SCE_L_DEFAULT,
    }
}

/// LexLaTeX.
pub fn latex(sc: &mut Sc, _kw: &Keywords) {
    const MATH_ENVS: [&str; 10] = [
        "align",
        "alignat",
        "flalign",
        "gather",
        "multiline",
        "displaymath",
        "eqnarray",
        "equation",
        "multline",
        "dmath",
    ];
    let letter = |c: u8| c.is_ascii_alphabetic() || c >= 0x80;
    let special = |c: u8| b"#$%&{}_^~\\ ".contains(&c);
    // the math mode, and the delimiter of a `\verb`
    let mut mode = sc.user & 3;
    let mut verb_delim = (sc.user >> 8) as u8;
    if matches!(
        sc.state,
        SCE_L_ERROR | SCE_L_SHORTCMD | SCE_L_SPECIAL | SCE_L_COMMENT
    ) {
        sc.state = latex_reset(mode);
    }
    // `{name}` right here: the environment's name
    let env_here = |sc: &Sc| -> Option<(usize, String)> {
        let mut i = sc.pos;
        while matches!(sc.at(i), b' ' | b'\t') {
            i += 1;
        }
        if sc.at(i) != b'{' {
            return None;
        }
        let start = i + 1;
        let mut j = start;
        while j < sc.len() && sc.at(j) != b'}' && !is_eol(sc.at(j)) {
            j += 1;
        }
        (sc.at(j) == b'}').then(|| {
            (
                j + 1,
                String::from_utf8_lossy(&sc.text[start..j]).into_owned(),
            )
        })
    };
    let is_math_env = |name: &str| MATH_ENVS.contains(&name.trim_end_matches('*'));
    while sc.more() {
        let c = sc.ch();
        let n = sc.ch_next();
        match sc.state {
            SCE_L_DEFAULT | SCE_L_MATH | SCE_L_MATH2 => match c {
                b'\\' => {
                    if letter(n) {
                        sc.set_state(SCE_L_COMMAND);
                    } else if special(n) && n != b' ' {
                        let back = sc.state;
                        sc.set_state(SCE_L_SPECIAL);
                        sc.forward_n(2);
                        sc.set_state(back);
                        continue;
                    } else if is_eol(n) || n == 0 {
                        let back = sc.state;
                        sc.set_state(SCE_L_ERROR);
                        sc.forward_set_state(back);
                        continue;
                    } else {
                        let back = sc.state;
                        let next = match (back, n) {
                            (SCE_L_DEFAULT, b'(') => {
                                mode = 1;
                                SCE_L_MATH
                            }
                            (SCE_L_DEFAULT, b'[') => {
                                mode = 2;
                                SCE_L_MATH2
                            }
                            (SCE_L_MATH, b')') | (SCE_L_MATH2, b']') => {
                                mode = 0;
                                SCE_L_DEFAULT
                            }
                            _ => back,
                        };
                        sc.set_state(SCE_L_SHORTCMD);
                        sc.forward_n(2);
                        sc.set_state(next);
                        sc.user = mode | (verb_delim as u64) << 8;
                        continue;
                    }
                }
                b'$' => {
                    let back = sc.state;
                    sc.set_state(SCE_L_SHORTCMD);
                    let next = if back == SCE_L_DEFAULT {
                        if n == b'$' {
                            sc.forward();
                            mode = 2;
                            SCE_L_MATH2
                        } else {
                            mode = 1;
                            SCE_L_MATH
                        }
                    } else if back == SCE_L_MATH {
                        mode = 0;
                        SCE_L_DEFAULT
                    } else if n == b'$' {
                        sc.forward();
                        mode = 0;
                        SCE_L_DEFAULT
                    } else {
                        back
                    };
                    sc.forward_set_state(next);
                    sc.user = mode | (verb_delim as u64) << 8;
                    continue;
                }
                b'%' => sc.set_state(SCE_L_COMMENT),
                _ => {}
            },
            SCE_L_COMMAND => {
                if !letter(n) {
                    let word = format!("{}{}", sc.current_str(), c as char);
                    sc.forward();
                    sc.set_state(latex_reset(mode));
                    if sc.ch() == b'[' {
                        sc.set_state(SCE_L_CMDOPT);
                    } else if word == "\\begin" || word == "\\end" {
                        if let Some((end, name)) = env_here(sc) {
                            let tag = if word == "\\begin" {
                                SCE_L_TAG
                            } else {
                                SCE_L_TAG2
                            };
                            sc.set_state(tag);
                            while sc.pos < end {
                                sc.forward();
                            }
                            let begin = word == "\\begin";
                            let next = if begin && (name == "verbatim" || name == "lstlisting") {
                                SCE_L_VERBATIM
                            } else if begin && name == "comment" {
                                SCE_L_COMMENT2
                            } else if begin && name == "math" && mode == 0 {
                                mode = 1;
                                SCE_L_MATH
                            } else if begin && is_math_env(&name) && mode == 0 {
                                mode = 2;
                                SCE_L_MATH2
                            } else if !begin && (name == "math" || is_math_env(&name)) {
                                mode = 0;
                                SCE_L_DEFAULT
                            } else {
                                latex_reset(mode)
                            };
                            sc.set_state(next);
                        }
                    } else if word == "\\verb"
                        && !matches!(sc.ch(), b'*' | b' ')
                        && !sc.at_line_end()
                    {
                        verb_delim = sc.ch();
                        sc.set_state(SCE_L_VERBATIM);
                        sc.forward();
                    }
                    sc.user = mode | (verb_delim as u64) << 8;
                    continue;
                }
            }
            SCE_L_CMDOPT if c == b']' => {
                sc.forward_set_state(latex_reset(mode));
                continue;
            }
            SCE_L_COMMENT if is_eol(c) => sc.set_state(latex_reset(mode)),
            SCE_L_COMMENT2 | SCE_L_VERBATIM => {
                if verb_delim != 0 && sc.state == SCE_L_VERBATIM {
                    if c == verb_delim {
                        verb_delim = 0;
                        sc.forward_set_state(latex_reset(mode));
                        sc.user = mode;
                        continue;
                    } else if is_eol(c) {
                        verb_delim = 0;
                        sc.change_state(SCE_L_ERROR);
                        sc.set_state(latex_reset(mode));
                    }
                } else if c == b'\\' && sc.matches("\\end") {
                    let save = sc.pos;
                    sc.pos += 4;
                    let env = env_here(sc);
                    sc.pos = save;
                    let ends = match env {
                        Some((_, name)) if sc.state == SCE_L_COMMENT2 => name == "comment",
                        Some((_, name)) => name == "verbatim" || name == "lstlisting",
                        None => false,
                    };
                    if ends {
                        sc.set_state(SCE_L_COMMAND);
                    }
                }
            }
            _ => {}
        }
        sc.user = mode | (verb_delim as u64) << 8;
        sc.forward();
    }
}

/// LexTeX, as Notepad++ sets it up (no keyword lists: every control
/// sequence is a command).
pub fn tex(sc: &mut Sc, _kw: &Keywords) {
    let letter = |c: u8| c.is_ascii_alphabetic() || matches!(c, b'@' | b'!' | b'?');
    sc.state = SCE_TEX_TEXT;
    let mut in_comment = false;
    while sc.more() {
        let c = sc.ch();
        if in_comment {
            if sc.at_line_end() {
                sc.set_state(SCE_TEX_TEXT);
                in_comment = false;
            }
        } else if !letter(c) {
            if sc.state == SCE_TEX_COMMAND {
                if sc.current().len() == 1 {
                    // `\` and a character that is not a letter
                    if c == b'^' && sc.ch_next() == b'^' {
                        sc.forward_n(2);
                    }
                    sc.forward_set_state(SCE_TEX_TEXT);
                    continue;
                }
                sc.set_state(SCE_TEX_COMMAND);
            }
            let c = sc.ch();
            if c == b'%' {
                sc.set_state(SCE_TEX_SYMBOL);
                if !sc.at_line_end() {
                    sc.forward_set_state(SCE_TEX_DEFAULT);
                }
                in_comment = true;
                if sc.at_line_end() {
                    sc.set_state(SCE_TEX_TEXT);
                    in_comment = false;
                }
            } else if c == b'^' && sc.ch_next() == b'^' {
                sc.set_state(SCE_TEX_TEXT);
                sc.forward_set_state(SCE_TEX_TEXT);
            } else if b"[]=#()<>\"".contains(&c) {
                sc.set_state(SCE_TEX_SPECIAL);
            } else if b"{}$".contains(&c) {
                sc.set_state(SCE_TEX_GROUP);
            } else if b"~^_&-+`/|".contains(&c) {
                sc.set_state(SCE_TEX_SYMBOL);
            } else if c == b'\\' {
                sc.set_state(SCE_TEX_COMMAND);
            } else {
                sc.set_state(SCE_TEX_TEXT);
            }
        } else if sc.state != SCE_TEX_COMMAND {
            sc.set_state(SCE_TEX_TEXT);
        }
        sc.forward();
    }
}

// ---------------------------------------------------------------------

/// LexTxt2tags, line by line: titles, lists, comments, settings, code
/// blocks, and the marks within a line.
pub fn txt2tags(sc: &mut Sc, _kw: &Keywords) {
    // in a ``` block
    let mut code_block = sc.user != 0;
    while sc.more() {
        let start = sc.pos;
        let end = sc.line_end_of(start);
        let text = sc.text;
        let line = &text[start..end];
        sc.set_state(SCE_TXT2TAGS_DEFAULT);
        let trimmed = line.trim_ascii();
        let whole = |sc: &mut Sc, style: u8| {
            sc.set_state(style);
            while sc.pos < end {
                sc.forward();
            }
            sc.set_state(SCE_TXT2TAGS_DEFAULT);
        };
        let title = |mark: u8| {
            let n = line.iter().take_while(|&&c| c == mark).count();
            let m = line
                .iter()
                .rev()
                .take_while(|&&c| c == mark || c == b' ')
                .filter(|&&c| c == mark)
                .count();
            (1..=6).contains(&n) && n == m && line.len() > 2 * n
        };
        if code_block {
            if line.starts_with(b"```") {
                code_block = false;
            }
            whole(sc, SCE_TXT2TAGS_CODEBK);
        } else if line.starts_with(b"```") {
            code_block = trimmed == b"```";
            whole(sc, SCE_TXT2TAGS_CODEBK);
        } else if line.starts_with(b"%!preproc") {
            whole(sc, SCE_TXT2TAGS_PREPROC);
        } else if line.starts_with(b"%!postproc") {
            whole(sc, SCE_TXT2TAGS_POSTPROC);
        } else if line.starts_with(b"%!") {
            whole(sc, SCE_TXT2TAGS_OPTION);
        } else if line.starts_with(b"%") {
            whole(sc, SCE_TXT2TAGS_COMMENT);
        } else if title(b'=') || title(b'+') {
            let n = line.iter().take_while(|&&c| c == b'=' || c == b'+').count();
            whole(sc, SCE_TXT2TAGS_HEADER1 + n as u8 - 1);
        } else if trimmed.len() >= 20 && trimmed.iter().all(|&c| matches!(c, b'-' | b'=' | b'_')) {
            whole(sc, SCE_TXT2TAGS_HRULE);
        } else {
            // a list mark, a quote
            let indent = line
                .iter()
                .take_while(|&&c| c == b' ' || c == b'\t')
                .count();
            let rest = &line[indent..];
            if line.first() == Some(&b'\t') {
                sc.forward_n(indent);
                sc.set_state(SCE_TXT2TAGS_BLOCKQUOTE);
            } else if matches!(rest, [b'-' | b'+' | b':', b' ', ..]) {
                sc.forward_n(indent);
                let style = if rest[0] == b'-' {
                    SCE_TXT2TAGS_ULIST_ITEM
                } else {
                    SCE_TXT2TAGS_OLIST_ITEM
                };
                sc.set_state(style);
                sc.forward();
                sc.set_state(SCE_TXT2TAGS_DEFAULT);
            }
            // marks within the line
            while sc.pos < end {
                let c = sc.ch();
                let after = sc.rel(2);
                let pair = |m: &str| sc.matches(m) && after != b' ' && after != 0 && !is_eol(after);
                let mark = if pair("**") {
                    Some(("**", SCE_TXT2TAGS_STRONG1))
                } else if pair("//") {
                    Some(("//", SCE_TXT2TAGS_EM1))
                } else if pair("__") {
                    Some(("__", SCE_TXT2TAGS_EM2))
                } else if pair("--") {
                    Some(("--", SCE_TXT2TAGS_STRIKEOUT))
                } else if pair("``") {
                    Some(("``", SCE_TXT2TAGS_CODE2))
                } else {
                    None
                };
                if c == b'\\' {
                    sc.forward_n(2);
                    continue;
                }
                if let Some((m, style)) = mark {
                    let from = sc.pos + 2;
                    let close = text[from..end]
                        .windows(2)
                        .position(|w| w == m.as_bytes())
                        .map(|i| from + i)
                        .filter(|&i| text[i - 1] != b' ');
                    if let Some(close) = close {
                        sc.set_state(style);
                        while sc.pos < close + 2 {
                            sc.forward();
                        }
                        sc.set_state(SCE_TXT2TAGS_DEFAULT);
                        continue;
                    }
                }
                if c == b'[' {
                    if let Some(close) = text[sc.pos..end].iter().position(|&b| b == b']') {
                        let close = sc.pos + close;
                        if close > sc.pos + 1 {
                            sc.set_state(SCE_TXT2TAGS_LINK);
                            while sc.pos <= close {
                                sc.forward();
                            }
                            sc.set_state(SCE_TXT2TAGS_DEFAULT);
                            continue;
                        }
                    }
                }
                sc.forward();
            }
            sc.set_state(SCE_TXT2TAGS_DEFAULT);
        }
        sc.user = code_block as u64;
        // the line break
        while !sc.at_end() && !sc.at_line_start() {
            sc.forward();
        }
        if sc.pos == start {
            sc.forward();
        }
    }
}

// ---------------------------------------------------------------------

/// The style of ANSI colour `n` (30..37, 90..97) in an error list.
fn err_colour(n: u32) -> Option<u8> {
    match n {
        30..=37 => Some(SCE_ERR_ES_BLACK + (n - 30) as u8),
        90..=97 => Some(SCE_ERR_ES_DARK_GRAY + (n - 90) as u8),
        _ => None,
    }
}

/// The numbers of an escape sequence `ESC [ n ; n m` at `i`, and where
/// it ends.
fn escape_at(text: &[u8], i: usize) -> Option<(Vec<u32>, usize, u8)> {
    if text.get(i) != Some(&0x1b) || text.get(i + 1) != Some(&b'[') {
        return None;
    }
    let mut j = i + 2;
    while j < text.len() && (text[j].is_ascii_digit() || text[j] == b';') {
        j += 1;
    }
    let end = *text.get(j)?;
    if !end.is_ascii_alphabetic() {
        return None;
    }
    let nums = String::from_utf8_lossy(&text[i + 2..j])
        .split(';')
        .map(|n| n.parse().unwrap_or(0))
        .collect();
    Some((nums, j + 1, end))
}

/// What a line of an error list is: the style of the whole line.
fn error_line(line: &str) -> u8 {
    let t = line.trim_start();
    let starts = |p: &str| line.starts_with(p);
    if starts(">") {
        return SCE_ERR_CMD;
    }
    if starts("+++ ")
        || starts("--- ")
        || starts("*** ")
        || starts("diff ")
        || starts("Index: ")
        || starts("====")
    {
        return SCE_ERR_DIFF_MESSAGE;
    }
    if starts("+") {
        return SCE_ERR_DIFF_ADDITION;
    }
    if starts("-") {
        return SCE_ERR_DIFF_DELETION;
    }
    if starts("!") {
        return SCE_ERR_DIFF_CHANGED;
    }
    if t.starts_with("File \"") && t.contains("\", line ") {
        return SCE_ERR_PYTHON;
    }
    if t.starts_with("at ") && t.contains(".java:") || line.starts_with("\tat ") {
        return SCE_ERR_JAVA_STACK;
    }
    if t.starts_with("at ") && t.contains(":line ") {
        return SCE_ERR_NET;
    }
    if starts("lua: ") {
        return SCE_ERR_LUA;
    }
    if line.contains(" at ") && line.contains(" line ") && !line.contains(':') {
        return SCE_ERR_PERL;
    }
    if (line.contains("error: ") || line.contains("Error: ") || line.contains("Warning: "))
        && line.contains(" on line ")
    {
        return SCE_ERR_PHP;
    }
    if starts("Error ") || starts("Warning ") {
        return SCE_ERR_BORLAND;
    }
    if starts("In file included from ") || t.starts_with("from ") && t.contains(':') {
        return SCE_ERR_GCC_INCLUDED_FROM;
    }
    if line.contains('\t') && line.contains("\t/^") {
        return SCE_ERR_CTAG;
    }
    // file(line): / file(line,col):
    if let Some(open) = line.find('(') {
        let rest = &line[open + 1..];
        if let Some(close) = rest.find(')') {
            let inside = &rest[..close];
            if !inside.is_empty()
                && inside.chars().all(|c| c.is_ascii_digit() || c == ',')
                && rest[close + 1..].trim_start().starts_with(':')
            {
                return SCE_ERR_MS;
            }
        }
    }
    // file:line: / file:line:col:
    let mut parts = line.splitn(3, ':');
    if let (Some(file), Some(num), Some(_)) = (parts.next(), parts.next(), parts.next()) {
        let file = if file.len() == 1 {
            // a drive letter: c:\x.c:12:
            return if line[2..]
                .splitn(3, ':')
                .nth(1)
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
            {
                SCE_ERR_GCC
            } else {
                SCE_ERR_DEFAULT
            };
        } else {
            file
        };
        if !file.is_empty()
            && !file.contains(' ')
            && !num.is_empty()
            && num.chars().all(|c| c.is_ascii_digit())
        {
            return SCE_ERR_GCC;
        }
    }
    if t.starts_with('|') || t.starts_with("^~") {
        return SCE_ERR_GCC_EXCERPT;
    }
    SCE_ERR_DEFAULT
}

/// LexErrorList: compiler and tool output, line by line, with its ANSI
/// colours.
pub fn errorlist(sc: &mut Sc, _kw: &Keywords) {
    while sc.more() {
        let start = sc.pos;
        let end = sc.line_end_of(start);
        let text = sc.text;
        let line = &text[start..end];
        sc.set_state(SCE_ERR_DEFAULT);
        let plain: Vec<u8> = {
            // the line without its escape sequences
            let mut out = Vec::new();
            let mut i = 0;
            while i < line.len() {
                if let Some((_, e, _)) = escape_at(line, i) {
                    i = e;
                } else {
                    out.push(line[i]);
                    i += 1;
                }
            }
            out
        };
        let style = error_line(&String::from_utf8_lossy(&plain));
        let mut current = style;
        sc.set_state(style);
        while sc.pos < end {
            if let Some((nums, e, last)) = escape_at(text, sc.pos) {
                sc.set_state(if last == b'm' {
                    SCE_ERR_ESCSEQ
                } else {
                    SCE_ERR_ESCSEQ_UNKNOWN
                });
                while sc.pos < e.min(end) {
                    sc.forward();
                }
                if last == b'm' {
                    for n in nums {
                        if n == 0 || n == 39 {
                            current = style;
                        } else if let Some(c) = err_colour(n) {
                            current = c;
                        }
                    }
                }
                sc.set_state(current);
                continue;
            }
            sc.forward();
        }
        sc.set_state(SCE_ERR_DEFAULT);
        while !sc.at_end() && !sc.at_line_start() {
            sc.forward();
        }
        if sc.pos == start {
            sc.forward();
        }
    }
}

// ---------------------------------------------------------------------

/// LexEscSeq: text with ANSI escape sequences, in their colours.
pub fn escseq(sc: &mut Sc, _kw: &Keywords) {
    // foreground and background (0 default, 1..8 black..white) and bold
    let mut fg = (sc.user & 0xf) as u32;
    let mut bg = ((sc.user >> 4) & 0xf) as u32;
    let mut bold = sc.user & 0x100 != 0;
    let style_of = |fg: u32, bg: u32, bold: bool| {
        let n = fg + 9 * bg;
        if bold {
            (90 + n) as u8
        } else if n < 31 {
            n as u8
        } else {
            (n + 9) as u8
        }
    };
    sc.state = style_of(fg, bg, bold);
    while sc.more() {
        if let Some((nums, e, last)) = escape_at(sc.text, sc.pos) {
            sc.set_state(if last == b'm' {
                SCE_ESCSEQ_IDENTIFIER
            } else {
                SCE_ESCSEQ_UNKNOWN
            });
            while sc.pos < e {
                sc.forward();
            }
            if last == b'm' {
                for n in nums {
                    match n {
                        0 => (fg, bg, bold) = (0, 0, false),
                        1 => bold = true,
                        22 => bold = false,
                        30..=37 => fg = n - 29,
                        39 => fg = 0,
                        40..=47 => bg = n - 39,
                        49 => bg = 0,
                        90..=97 => {
                            fg = n - 89;
                            bold = true;
                        }
                        100..=107 => bg = n - 99,
                        _ => {}
                    }
                }
            }
            sc.set_state(style_of(fg, bg, bold));
            sc.user = fg as u64 | (bg as u64) << 4 | (bold as u64) << 8;
            continue;
        }
        sc.user = fg as u64 | (bg as u64) << 4 | (bold as u64) << 8;
        sc.forward();
    }
}
