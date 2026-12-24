//! The texts of formulas: moved with their cell, and between how they are
//! typed and how the file has them.

use crate::{column_name, parse_column, MAX_COLS, MAX_ROWS};

/// Functions newer than the format, which the file marks.
const NEW: &[&str] = &[
    "ANCHORARRAY",
    "BYCOL",
    "BYROW",
    "CEILING.MATH",
    "CHOOSECOLS",
    "CHOOSEROWS",
    "CONCAT",
    "COVARIANCE.P",
    "COVARIANCE.S",
    "DAYS",
    "DROP",
    "EXPAND",
    "FLOOR.MATH",
    "FORMULATEXT",
    "HSTACK",
    "IFNA",
    "IFS",
    "ISFORMULA",
    "ISOWEEKNUM",
    "LAMBDA",
    "LET",
    "MAKEARRAY",
    "MAP",
    "MAXIFS",
    "MINIFS",
    "MODE.SNGL",
    "NUMBERVALUE",
    "PERCENTILE.EXC",
    "PERCENTILE.INC",
    "QUARTILE.EXC",
    "QUARTILE.INC",
    "RANDARRAY",
    "RANK.AVG",
    "RANK.EQ",
    "REDUCE",
    "SCAN",
    "SEQUENCE",
    "SHEET",
    "SHEETS",
    "SORTBY",
    "STDEV.P",
    "STDEV.S",
    "SWITCH",
    "TAKE",
    "TEXTAFTER",
    "TEXTBEFORE",
    "TEXTJOIN",
    "TEXTSPLIT",
    "TOCOL",
    "TOROW",
    "UNICHAR",
    "UNICODE",
    "UNIQUE",
    "VAR.P",
    "VAR.S",
    "VSTACK",
    "WRAPCOLS",
    "WRAPROWS",
    "XLOOKUP",
    "XMATCH",
    "XOR",
];
/// Those with a mark of their own.
const SHEET_NEW: &[&str] = &["FILTER", "SORT"];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok {
    Text,
    /// A sheet or a table column, up to its closing mark.
    Quoted,
    Word,
    Number,
    Space,
    Mark(char),
}

/// The pieces of a formula: what each is, and its place.
fn split(f: &str) -> Option<Vec<(Tok, &str)>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = f[at..].chars().next() {
        let rest = &f[at..];
        // up to `end`, which is written twice inside
        let quoted = |end: char| {
            let mut i = 1;
            loop {
                i += rest[i..].find(end)? + 1;
                if !rest[i..].starts_with(end) {
                    return Some(i);
                }
                i += 1;
            }
        };
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\' | '?');
        let (tok, len) = match c {
            '"' => (Tok::Text, quoted('"')?),
            '\'' => (Tok::Quoted, quoted('\'')?),
            '[' => {
                let mut depth = 0usize;
                let mut skip = false;
                let end = rest.char_indices().find(|(_, c)| {
                    if std::mem::take(&mut skip) {
                        return false;
                    }
                    match c {
                        '\'' => skip = true,
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                });
                (Tok::Quoted, end?.0 + 1)
            }
            c if c.is_ascii_digit()
                || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) =>
            {
                let mut end = rest
                    .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                    .unwrap_or(rest.len());
                let tail = &rest[end..];
                if tail.starts_with(['e', 'E']) {
                    let sign = usize::from(tail[1..].starts_with(['+', '-']));
                    let n = tail[1 + sign..]
                        .find(|c: char| !c.is_ascii_digit())
                        .unwrap_or(tail.len() - 1 - sign);
                    if n > 0 {
                        end += 1 + sign + n;
                    }
                }
                (Tok::Number, end)
            }
            '#' => {
                // an error, or the mark after a spilled range
                let end = rest[1..]
                    .find(|c: char| !(c.is_ascii_uppercase() || "/0_".contains(c)))
                    .map_or(rest.len(), |i| i + 1);
                if end == 1 {
                    (Tok::Mark('#'), 1)
                } else {
                    let mark = rest[end..].starts_with(['!', '?']);
                    (Tok::Word, end + usize::from(mark))
                }
            }
            c if word(c) => (Tok::Word, rest.find(|c| !word(c)).unwrap_or(rest.len())),
            c if c.is_whitespace() => (
                Tok::Space,
                rest.find(|c: char| !c.is_whitespace())
                    .unwrap_or(rest.len()),
            ),
            c => (Tok::Mark(c), c.len_utf8()),
        };
        out.push((tok, &rest[..len]));
        at += len;
    }
    Some(out)
}

/// `$B$3`: its column and row, each with whether it stays.
fn cell(word: &str) -> Option<((usize, bool), (usize, bool))> {
    let (fixed_col, w) = word.strip_prefix('$').map_or((false, word), |w| (true, w));
    let letters = w.find(|c: char| !c.is_ascii_alphabetic())?;
    let col = parse_column(&w[..letters])?;
    let w = &w[letters..];
    let (fixed_row, w) = w.strip_prefix('$').map_or((false, w), |w| (true, w));
    if w.is_empty() || w.starts_with('0') || !w.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let row: usize = w.parse().ok().filter(|r| *r <= MAX_ROWS)?;
    Some(((col, fixed_col), (row - 1, fixed_row)))
}

/// A formula shared by several cells, `down` and `right` of its first.
/// None when it can't be read.
pub fn shifted(f: &str, down: isize, right: isize) -> Option<String> {
    let toks = split(f)?;
    let mut out = String::with_capacity(f.len() + 4);
    let dollar = |fixed| if fixed { "$" } else { "" };
    let go = |at: usize, fixed: bool, by: isize, most: usize| match fixed {
        true => at,
        // they wrap around the edge of the sheet
        false => (at as isize + by).rem_euclid(most as isize) as usize,
    };
    for (i, (tok, text)) in toks.iter().enumerate() {
        let next = toks.get(i + 1).map(|t| t.0);
        let before = i.checked_sub(1).map(|i| toks[i].0);
        let ranged = next == Some(Tok::Mark(':')) || before == Some(Tok::Mark(':'));
        let named = matches!(next, Some(Tok::Mark('(' | '!')) | Some(Tok::Quoted));
        if named || !matches!(tok, Tok::Word | Tok::Number) {
            out.push_str(text);
            continue;
        }
        if let Some(((c, fc), (r, fr))) = cell(text) {
            let (c, r) = (go(c, fc, right, MAX_COLS), go(r, fr, down, MAX_ROWS));
            out.push_str(&format!(
                "{}{}{}{}",
                dollar(fc),
                column_name(c),
                dollar(fr),
                r + 1
            ));
            continue;
        }
        let (fixed, bare) = text.strip_prefix('$').map_or((false, *text), |t| (true, t));
        if ranged {
            // whole columns A:B and whole rows 3:4
            if let Some(c) = parse_column(bare) {
                out.push_str(dollar(fixed));
                out.push_str(&column_name(go(c, fixed, right, MAX_COLS)));
                continue;
            }
            let row = bare.parse::<usize>().ok();
            if let Some(r) = row.filter(|r| (1..=MAX_ROWS).contains(r)) {
                out.push_str(dollar(fixed));
                out.push_str(&(go(r - 1, fixed, down, MAX_ROWS) + 1).to_string());
                continue;
            }
        }
        out.push_str(text);
    }
    Some(out)
}

/// A formula of the file as one types it.
pub fn from_excel(f: &str) -> String {
    f.replace("_xlfn._xlws.", "")
        .replace("_xlfn.", "")
        .replace("_xlpm.", "")
}

/// A typed formula (without its `=`) as the file has it: commas between
/// the arguments and points in the numbers. None for what is no formula:
/// Excel would call the file damaged.
pub fn to_excel(f: &str, comma: bool) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    // what is open: '(' or '{'
    let mut open: Vec<char> = Vec::new();
    // a value ended here, so an operator comes next
    let mut value = false;
    let mut last = Tok::Space;
    let toks = split(f.trim())?;
    let mut i = 0;
    while i < toks.len() {
        let (tok, text) = toks[i];
        let next = toks.get(i + 1);
        match tok {
            Tok::Space => {
                out.push(" ".into());
                i += 1;
                continue;
            }
            Tok::Number if comma && !value => {
                // 2,5 is one number
                let decimals = toks
                    .get(i + 2)
                    .filter(|t| t.0 == Tok::Number && !t.1.contains('.') && !text.contains('.'));
                if let (Some((Tok::Mark(','), _)), Some(d)) = (next, decimals) {
                    out.push(format!("{text}.{}", d.1));
                    (value, last) = (true, Tok::Number);
                    i += 3;
                    continue;
                }
                out.push(text.into());
                value = true;
            }
            Tok::Text | Tok::Number => {
                if value {
                    return None;
                }
                out.push(text.into());
                value = true;
            }
            // Table[Column], 'My sheet'!A1, [1]Sheet!A1
            Tok::Quoted => {
                let column = text.starts_with('[') && last == Tok::Word;
                if value && !column {
                    return None;
                }
                out.push(text.into());
                value = true;
            }
            Tok::Word => {
                // ([1]Sheet1 is one name)
                if value && last != Tok::Quoted {
                    return None;
                }
                let upper = text.to_ascii_uppercase();
                let call = matches!(next, Some((Tok::Mark('('), _)));
                if call && upper.contains(['$', '?', '\\', '#']) {
                    return None;
                }
                let mark = match upper.as_str() {
                    u if call && NEW.contains(&u) => "_xlfn.",
                    u if call && SHEET_NEW.contains(&u) => "_xlfn._xlws.",
                    _ => "",
                };
                // (parameters of LET and LAMBDA need marks this can't give)
                if call && matches!(upper.as_str(), "LET" | "LAMBDA") {
                    return None;
                }
                out.push(match call {
                    true => format!("{mark}{upper}"),
                    false => text.into(),
                });
                value = true;
            }
            Tok::Mark(m) => {
                match m {
                    '(' => {
                        if value && last != Tok::Word {
                            return None;
                        }
                        open.push('(');
                        value = false;
                    }
                    '{' => {
                        if value {
                            return None;
                        }
                        open.push('{');
                        value = false;
                    }
                    ')' | '}' => {
                        let from = if m == ')' { '(' } else { '{' };
                        // SUM(), IF(a,) but no a+)
                        let empty = matches!(last, Tok::Mark('(' | ',' | ';')) && m == ')';
                        if open.pop() != Some(from) || !(value || empty) {
                            return None;
                        }
                        value = true;
                    }
                    ',' | ';' => {
                        let empty = matches!(last, Tok::Mark('(' | ',' | ';'));
                        if open.is_empty() || !(value || (empty && open.last() == Some(&'('))) {
                            return None;
                        }
                        value = false;
                    }
                    '!' => {
                        if !matches!(last, Tok::Word | Tok::Quoted) {
                            return None;
                        }
                        value = false;
                    }
                    '%' | '#' if value => {}
                    '+' | '-' | '@' => value = false,
                    '*' | '/' | '^' | '&' | ':' if value => value = false,
                    '=' | '<' | '>' => {
                        let pair = matches!(
                            (last, m),
                            (Tok::Mark('<'), '=' | '>') | (Tok::Mark('>'), '=')
                        ) && out.last().is_some_and(|o| o != " ");
                        if !value && !pair {
                            return None;
                        }
                        value = false;
                    }
                    _ => return None,
                }
                let argument = m == ';' && open.last() == Some(&'(');
                out.push(if argument { ",".into() } else { m.to_string() });
            }
        }
        last = tok;
        i += 1;
    }
    let out = out.concat();
    (value && open.is_empty() && out.len() <= 8192).then_some(out)
}
