//! Text transformations of the Edit menu: Convert Case to, Line Operations,
//! Blank Operations and Comment/Uncomment. The string work is kept apart
//! from the document so it can be tested on its own; [`apply_lines`] puts
//! the result back.

use nex_core::Document;

// ----- scope -------------------------------------------------------------

/// The lines a line operation works on, as Notepad++ picks them: the lines
/// of the selection, or the whole document when nothing is selected. A
/// selection that ends at the start of a line leaves that line out.
pub fn line_scope(doc: &Document) -> (usize, usize, bool) {
    if doc.sel.is_empty() {
        return (0, doc.len_lines().saturating_sub(1), true);
    }
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    (first, last, false)
}

/// Replaces lines `first..=last` with `lines`. An empty `lines` removes
/// them, line endings included. The selection covers the new lines again
/// when `select` is set; otherwise the caret stays where it was.
pub fn apply_lines(doc: &mut Document, first: usize, last: usize, lines: &[String], select: bool) {
    let old: Vec<String> = (first..=last).map(|l| doc.line_text(l)).collect();
    if old == lines {
        return;
    }
    let eol = doc.eol.as_str().to_string();
    let caret = doc.sel.caret;
    let start = doc.line_start(first);
    if lines.is_empty() {
        let end = if last + 1 < doc.len_lines() {
            doc.line_start(last + 1)
        } else {
            doc.len_chars()
        };
        // the last line has no line ending to take: take the one before
        let start = if last + 1 >= doc.len_lines() && first > 0 {
            doc.line_end(first - 1)
        } else {
            start
        };
        doc.replace_range(start, end, "");
        doc.set_caret(start.min(doc.len_chars()), false);
        return;
    }
    let text = lines.join(&eol);
    let end = doc.line_end(last);
    // only the part that differs changes, so marks and bookmarks on the
    // rest stay where they are
    let old_text: Vec<char> = doc.slice(start, end).chars().collect();
    let new_text: Vec<char> = text.chars().collect();
    let prefix = old_text
        .iter()
        .zip(&new_text)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_text[prefix..]
        .iter()
        .rev()
        .zip(new_text[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let middle: String = new_text[prefix..new_text.len() - suffix].iter().collect();
    doc.replace_range(start + prefix, end - suffix, &middle);
    if select {
        doc.select(start, start + text.chars().count());
    } else {
        doc.set_caret(caret.min(doc.len_chars()), false);
    }
}

// ----- Convert Case to ---------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Upper,
    Lower,
    ProperForce,
    ProperBlend,
    SentenceForce,
    SentenceBlend,
    Invert,
    Random,
}

fn upper(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn lower(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn is_single_quote(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{2018}')
}

/// `ScintillaEditView::changeCase`, one character for one, so the
/// selection keeps its length.
pub fn change_case(text: &str, case: Case, rng: &mut Rng) -> String {
    let mut s: Vec<char> = text.chars().collect();
    let n = s.len();
    match case {
        Case::Upper => s.iter_mut().for_each(|c| *c = upper(*c)),
        Case::Lower => s.iter_mut().for_each(|c| *c = lower(*c)),
        Case::ProperForce | Case::ProperBlend => {
            let force = case == Case::ProperForce;
            for i in 0..n {
                if !s[i].is_alphabetic() {
                    continue;
                }
                if i >= 2 && is_single_quote(s[i - 1]) && s[i - 2].is_alphanumeric() {
                    if force {
                        s[i] = lower(s[i]);
                    }
                } else if i < 1 || !s[i - 1].is_alphanumeric() {
                    s[i] = upper(s[i]);
                } else if force {
                    s[i] = lower(s[i]);
                }
            }
        }
        Case::SentenceForce | Case::SentenceBlend => {
            let force = case == Case::SentenceForce;
            let mut new_sentence = true;
            let (mut was_r, mut was_n) = (false, false);
            for i in 0..n {
                let c = s[i];
                if c.is_alphabetic() {
                    if new_sentence {
                        s[i] = upper(c);
                        new_sentence = false;
                    } else if force {
                        s[i] = lower(c);
                    }
                    was_r = false;
                    was_n = false;
                    // "i" on its own is "I"
                    if s[i] == 'i'
                        && i >= 1
                        && (s[i - 1].is_whitespace() || s[i - 1] == '(' || s[i - 1] == '"')
                        && i + 1 < n
                        && (s[i + 1].is_whitespace() || s[i + 1] == '\'')
                    {
                        s[i] = 'I';
                    }
                } else if matches!(c, '.' | '!' | '?') {
                    new_sentence = !(i + 1 == n || s[i + 1].is_alphanumeric());
                } else if c == '\r' {
                    if was_r {
                        new_sentence = true;
                    } else {
                        was_r = true;
                    }
                } else if c == '\n' {
                    if was_n {
                        new_sentence = true;
                    } else {
                        was_n = true;
                    }
                }
            }
        }
        Case::Invert => s.iter_mut().for_each(|c| {
            *c = if c.is_lowercase() {
                upper(*c)
            } else {
                lower(*c)
            }
        }),
        Case::Random => s.iter_mut().for_each(|c| {
            if c.is_alphabetic() {
                *c = if rng.next() & 1 == 1 {
                    upper(*c)
                } else {
                    lower(*c)
                };
            }
        }),
    }
    s.into_iter().collect()
}

/// Converts every selection of `doc`.
pub fn convert_selections(doc: &mut Document, case: Case, rng: &mut Rng) {
    if !doc.any_selected() {
        return;
    }
    doc.for_each_selection(|d| {
        if d.sel.is_empty() {
            return;
        }
        let sel = d.sel;
        let text = d.selected_text();
        let converted = change_case(&text, case, rng);
        if converted != text {
            d.replace_range(sel.start(), sel.end(), &converted);
            d.select(sel.anchor, sel.caret);
        }
    });
}

// ----- a small random number generator -----------------------------------

/// xorshift64*: enough for Randomize Line Order and ranDOm CasE.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }
    pub fn from_clock() -> Self {
        static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let t = crate::platform::clock_secs() as u64;
        let mut r =
            Rng::new(t.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ n.wrapping_mul(0xD1B5_4A32_D192_ED03));
        r.next();
        r
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

// ----- sorting -----------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Lexicographic,
    LexicographicIgnoreCase,
    Locale,
    Integer,
    DecimalComma,
    DecimalDot,
    Length,
    Reverse,
    Random,
}

/// The part of a line a column selection sorts by (`ISorter::getSortKey`).
fn sort_key(line: &str, cols: Option<(usize, usize)>) -> String {
    match cols {
        None => line.to_string(),
        Some((from, to)) => line
            .chars()
            .skip(from)
            .take(to.saturating_sub(from))
            .collect(),
    }
}

/// `IntegerSorter`: runs of digits compare as numbers (with their sign),
/// the text between them as text.
fn compare_natural(a: &[char], b: &[char]) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let digit = |c: char| c.is_ascii_digit();
    let (mut i, mut j) = (0usize, 0usize);
    loop {
        if i >= a.len() || j >= b.len() {
            return a[i.min(a.len())..].cmp(&b[j.min(b.len())..]);
        }
        let mut a_num = digit(a[i]);
        let mut b_num = digit(b[j]);
        let mut a_sign = 1i32;
        if !a_num && i + 1 < a.len() {
            a_num = a[i] == '-' && digit(a[i + 1]);
            a_sign = -1;
        }
        let mut b_sign = 1i32;
        if !b_num && j + 1 < b.len() {
            b_num = b[j] == '-' && digit(b[j + 1]);
            b_sign = -1;
        }
        if a_num != b_num {
            let r = a[i].cmp(&b[j]);
            if r != Equal {
                return r;
            }
            i += 1;
            j += 1;
        } else if a_num {
            if a_sign != b_sign {
                return if a_sign == 1 { Greater } else { Less };
            }
            if a_sign == -1 {
                i += 1;
                j += 1;
            }
            let a_end = (i..a.len()).find(|&k| !digit(a[k])).unwrap_or(a.len());
            let b_end = (j..b.len()).find(|&k| !digit(b[k])).unwrap_or(b.len());
            let mut a_zeros = 0i32;
            while i < a.len() && a[i] == '0' {
                a_zeros += 1;
                i += 1;
            }
            let mut b_zeros = 0i32;
            while j < b.len() && b[j] == '0' {
                b_zeros += 1;
                j += 1;
            }
            let (a_len, b_len) = (a_end.saturating_sub(i), b_end.saturating_sub(j));
            let flip = |o: std::cmp::Ordering| if a_sign == 1 { o } else { o.reverse() };
            if a_len != b_len {
                return flip(a_len.cmp(&b_len));
            }
            while i < a.len() && digit(a[i]) && j < b.len() && digit(b[j]) {
                let r = a[i].cmp(&b[j]);
                i += 1;
                j += 1;
                if r != Equal {
                    return flip(r);
                }
            }
            let r = b_zeros.cmp(&a_zeros);
            if r != Equal {
                return r;
            }
        } else {
            if a[i] == '-' {
                i += 1;
            }
            if b[j] == '-' {
                j += 1;
            }
            let stop = |c: char| digit(c) || c == '-';
            let a_end = (i..a.len()).find(|&k| stop(a[k])).unwrap_or(a.len());
            let b_end = (j..b.len()).find(|&k| stop(b[k])).unwrap_or(b.len());
            let r = a[i..a_end].cmp(&b[j..b_end]);
            if r != Equal {
                return r;
            }
            i = a_end;
            j = b_end;
        }
    }
}

/// Windows' locale order, roughly: letters compare without case and
/// accents first, hyphens and apostrophes are ignored, then accents decide
/// (none before any), then case (lower before upper).
fn locale_key(s: &str) -> (Vec<char>, Vec<char>, Vec<u8>) {
    let fold: Vec<char> = s
        .chars()
        .filter(|c| !matches!(c, '-' | '\'' | '\u{2019}'))
        .map(|c| lower(strip_accent(c)))
        .collect();
    let accents: Vec<char> = s
        .chars()
        .map(|c| if strip_accent(c) == c { '\0' } else { lower(c) })
        .collect();
    let case: Vec<u8> = s.chars().map(|c| c.is_uppercase() as u8).collect();
    (fold, accents, case)
}

fn strip_accent(c: char) -> char {
    const FROM: &str = "àáâãäåçèéêëìíîïñòóôõöùúûüýÿāăąćčďēęěğģīįķĺļľńņňōőŕřśşšţťūůűųźż\
        žÀÁÂÃÄÅÇÈÉÊËÌÍÎÏÑÒÓÔÕÖÙÚÛÜÝŸĀĂĄĆČĎĒĘĚĞĢĪĮĶĹĻĽŃŅŇŌŐŔŘŚŞŠŢŤŪŮŰŲŹŻŽ";
    const TO: &str = "aaaaaaceeeeiiiinooooouuuuyyaaaccdeeeggiiklllnnnoorrsssttuuuuzz\
        zAAAAAACEEEEIIIINOOOOOUUUUYYAAACCDEEEGGIIKLLLNNNOORRSSSTTUUUUZZZ";
    FROM.chars()
        .position(|f| f == c)
        .and_then(|i| TO.chars().nth(i))
        .unwrap_or(c)
}

/// `NumericSorter::convertStringToNumber` for the decimal sorts: the
/// leading part made of digits, sign and separator.
fn parse_decimal(s: &str, comma: bool) -> Option<Option<f64>> {
    let allowed = |c: char| {
        c.is_ascii_digit() || c == '-' || c.is_whitespace() || c == if comma { ',' } else { '.' }
    };
    let part: String = s.chars().take_while(|c| allowed(*c)).collect();
    if part.trim().is_empty() {
        return Some(None);
    }
    let part = if comma { part.replace(',', ".") } else { part };
    // strtod: the longest number at the start
    let t = part.trim_start();
    let mut end = 0;
    let mut best = None;
    for (i, _) in t.char_indices().chain(std::iter::once((t.len(), ' '))) {
        if i == 0 {
            continue;
        }
        if let Ok(v) = t[..i].parse::<f64>() {
            best = Some(v);
            end = i;
        }
    }
    let _ = end;
    best.map(Some)
}

/// Sorts `lines` (or the columns `cols` of them). An error carries the
/// index of the line that is not a number.
pub fn sort_lines(
    lines: &mut Vec<String>,
    kind: Sort,
    descending: bool,
    cols: Option<(usize, usize)>,
    rng: &mut Rng,
) -> Result<(), usize> {
    use std::cmp::Ordering;
    let ord = |o: Ordering| if descending { o.reverse() } else { o };
    match kind {
        Sort::Lexicographic => {
            lines.sort_by(|a, b| ord(sort_key(a, cols).cmp(&sort_key(b, cols))));
        }
        Sort::LexicographicIgnoreCase => lines.sort_by(|a, b| {
            let (a, b) = (sort_key(a, cols), sort_key(b, cols));
            ord(a.to_lowercase().cmp(&b.to_lowercase()))
        }),
        Sort::Locale => lines.sort_by(|a, b| {
            ord(locale_key(&sort_key(a, cols)).cmp(&locale_key(&sort_key(b, cols))))
        }),
        Sort::Integer => lines.sort_by(|a, b| {
            let a: Vec<char> = sort_key(a, cols).chars().collect();
            let b: Vec<char> = sort_key(b, cols).chars().collect();
            ord(compare_natural(&a, &b))
        }),
        Sort::DecimalComma | Sort::DecimalDot => {
            let comma = kind == Sort::DecimalComma;
            let mut empties = Vec::new();
            let mut numbers = Vec::new();
            for (i, line) in lines.iter().enumerate() {
                match parse_decimal(&sort_key(line, cols), comma) {
                    Some(None) => empties.push(line.clone()),
                    Some(Some(v)) => numbers.push((v, line.clone())),
                    None => return Err(i),
                }
            }
            numbers.sort_by(|a, b| ord(a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal)));
            let mut out = Vec::with_capacity(lines.len());
            if !descending {
                out.extend(empties.iter().cloned());
            }
            out.extend(numbers.into_iter().map(|(_, l)| l));
            if descending {
                out.extend(empties);
            }
            *lines = out;
        }
        Sort::Length => lines.sort_by(|a, b| {
            ord(sort_key(a, cols)
                .chars()
                .count()
                .cmp(&sort_key(b, cols).chars().count()))
        }),
        Sort::Reverse => lines.reverse(),
        Sort::Random => {
            for i in (1..lines.len()).rev() {
                let j = rng.below(i + 1);
                lines.swap(i, j);
            }
        }
    }
    Ok(())
}

// ----- other line operations ---------------------------------------------

/// Remove Duplicate Lines: keeps the first of each.
pub fn remove_any_duplicates(lines: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    lines
        .iter()
        .filter(|l| seen.insert(l.as_str()))
        .cloned()
        .collect()
}

/// Remove Consecutive Duplicate Lines.
pub fn remove_consecutive_duplicates(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for l in lines {
        if out.last() != Some(l) {
            out.push(l.clone());
        }
    }
    out
}

/// Remove Empty Lines (Containing Blank characters when `blank`).
pub fn remove_empty(lines: &[String], blank: bool) -> Vec<String> {
    lines
        .iter()
        .filter(|l| {
            if blank {
                !l.chars().all(|c| c == ' ' || c == '\t')
            } else {
                !l.is_empty()
            }
        })
        .cloned()
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trim {
    Head,
    Tail,
    Both,
}

pub fn trim(line: &str, which: Trim) -> String {
    let blank = [' ', '\t'];
    match which {
        Trim::Head => line.trim_start_matches(blank).to_string(),
        Trim::Tail => line.trim_end_matches(blank).to_string(),
        Trim::Both => line.trim_matches(blank).to_string(),
    }
}

/// Scintilla's `SCI_LINESJOIN`: the line ends go; a space goes in where
/// the line before does not end in one.
pub fn join(lines: &[String]) -> String {
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 && !out.is_empty() && !out.ends_with([' ', '\t']) {
            out.push(' ');
        }
        out.push_str(l);
    }
    out
}

/// TAB to Space.
pub fn tabs_to_spaces(line: &str, tab: usize) -> String {
    let tab = tab.max(1);
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for c in line.chars() {
        if c == '\t' {
            let n = tab - col % tab;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out
}

/// Space to TAB (All, or only the leading blanks).
pub fn spaces_to_tabs(line: &str, tab: usize, leading_only: bool) -> String {
    let tab = tab.max(1);
    let chars: Vec<char> = line.chars().collect();
    let lead = chars
        .iter()
        .position(|c| *c != ' ' && *c != '\t')
        .unwrap_or(chars.len());
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if leading_only && i >= lead {
            out.extend(&chars[i..]);
            break;
        }
        if c == ' ' || c == '\t' {
            // a run of blanks: tabs to each tab stop it reaches, then spaces
            let start_col = col;
            let mut end_col = col;
            let mut j = i;
            while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                if leading_only && j >= lead {
                    break;
                }
                end_col = if chars[j] == '\t' {
                    end_col + tab - end_col % tab
                } else {
                    end_col + 1
                };
                j += 1;
            }
            let mut c0 = start_col;
            loop {
                let next_stop = c0 + tab - c0 % tab;
                // a single space is not worth a tab, unless it was one
                if next_stop <= end_col && (next_stop - c0 > 1 || chars[i..j].contains(&'\t')) {
                    out.push('\t');
                    c0 = next_stop;
                } else {
                    break;
                }
            }
            out.extend(std::iter::repeat_n(' ', end_col - c0));
            col = end_col;
            i = j;
        } else {
            out.push(c);
            col += 1;
            i += 1;
        }
    }
    out
}

/// Split Lines: breaks lines longer than `width` columns at spaces, as
/// `SCI_LINESSPLIT` does.
pub fn split(lines: &[String], width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for line in lines {
        let mut rest: &str = line;
        loop {
            // wide (CJK) characters take two columns, as on screen
            let cols = |t: &str| crate::editor::col_of(t, usize::MAX, 1);
            if cols(rest) <= width {
                out.push(rest.to_string());
                break;
            }
            // the last space within the width, or the last place between
            // two characters of a wide script (they are written without
            // spaces, and Scintilla breaks between them)
            let mut cut = None;
            let mut prev: Option<char> = None;
            let cells = crate::editor::columns(rest.chars(), 0, 1);
            for ((i, _), (c, col, next)) in rest.char_indices().zip(cells) {
                if col > width {
                    break;
                }
                if next == col {
                    // goes with the character before it
                    continue;
                }
                let wide = |c: char| crate::editor::char_cols(c) > 1;
                match prev {
                    Some(_) if c == ' ' => cut = Some(i),
                    Some(p) if p != ' ' && (wide(c) || wide(p)) => cut = Some(i),
                    _ => {}
                }
                prev = Some(c);
            }
            match cut {
                Some(i) => {
                    out.push(rest[..i].to_string());
                    rest = rest[i..].trim_start_matches(' ');
                }
                None => {
                    // a word longer than the width: break after it
                    match rest.find(' ') {
                        Some(i) => {
                            out.push(rest[..i].to_string());
                            rest = rest[i..].trim_start_matches(' ');
                        }
                        None => {
                            out.push(rest.to_string());
                            break;
                        }
                    }
                }
            }
        }
    }
    out
}

// ----- comments ----------------------------------------------------------

/// Comment symbols of a language (`langs.model.xml`): line comment, block
/// start, block end.
pub fn comment_symbols(lang: &str) -> (&'static str, &'static str, &'static str) {
    COMMENTS
        .iter()
        .find(|(n, ..)| n.eq_ignore_ascii_case(lang))
        .map(|(_, l, s, e)| (*l, *s, *e))
        .unwrap_or(("", "", ""))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CommentMode {
    Toggle,
    Comment,
    Uncomment,
}

/// Single line comment / uncomment / toggle of `lines`
/// (`Notepad_plus::doBlockComment`). Returns `None` when the language has
/// no comment symbols.
pub fn line_comment(lines: &[String], lang: &str, mode: CommentMode) -> Option<Vec<String>> {
    let (line_sym, start, end) = comment_symbols(lang);
    let baan = lang.eq_ignore_ascii_case("baanc");
    let avoid_indent = lang.eq_ignore_ascii_case("fortran77") || baan;
    // no line comment: "<!-- line -->" when there is a block comment
    let advanced = line_sym.is_empty();
    if advanced && (start.is_empty() || end.is_empty()) {
        return None;
    }
    let comment = if baan {
        line_sym.to_string()
    } else {
        format!("{line_sym} ")
    };
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let indent_len = if avoid_indent {
            0
        } else {
            line.len() - line.trim_start_matches([' ', '\t']).len()
        };
        let (indent, body) = line.split_at(indent_len);
        if body.is_empty() && !baan {
            out.push(line.clone());
            continue;
        }
        let starts_ci = |s: &str, p: &str| {
            s.len() >= p.len()
                && s.is_char_boundary(p.len())
                && s[..p.len()].eq_ignore_ascii_case(p)
        };
        if mode != CommentMode::Comment {
            if !advanced {
                let sym = if baan { comment.as_str() } else { line_sym };
                if starts_ci(body, sym) {
                    let mut rest = &body[sym.len()..];
                    if !baan {
                        rest = rest.strip_prefix(' ').unwrap_or(rest);
                    }
                    out.push(format!("{indent}{rest}"));
                    continue;
                }
            } else if starts_ci(body, start) && body.len() >= start.len() + end.len() && {
                let tail = &body[body.len() - end.len()..];
                tail.eq_ignore_ascii_case(end)
            } {
                let mut inner = &body[start.len()..body.len() - end.len()];
                inner = inner.strip_prefix(' ').unwrap_or(inner);
                inner = inner.strip_suffix(' ').unwrap_or(inner);
                out.push(format!("{indent}{inner}"));
                continue;
            }
            if mode == CommentMode::Uncomment {
                out.push(line.clone());
                continue;
            }
        }
        if advanced {
            out.push(format!("{indent}{start} {body} {end}"));
        } else {
            out.push(format!("{indent}{comment}{body}"));
        }
    }
    Some(out)
}

/// Block Comment (`doStreamComment`): wraps `[start, end)` of `doc`.
/// Returns false when the language has no block comment.
pub fn stream_comment(doc: &mut Document, lang: &str) -> bool {
    let (_, start_sym, end_sym) = comment_symbols(lang);
    if start_sym.is_empty() || end_sym.is_empty() {
        return false;
    }
    let caret_first = doc.sel.caret < doc.sel.anchor;
    let (mut a, mut b) = (doc.sel.start(), doc.sel.end());
    if a == b {
        let line = doc.line_of(a);
        let text = doc.line_text(line);
        let indent = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        a = doc.line_start(line) + indent;
        b = doc.line_end(line);
    }
    let open = format!("{start_sym} ");
    let close = format!(" {end_sym}");
    let n = open.chars().count();
    doc.begin_undo_group();
    doc.replace_range(b, b, &close);
    doc.replace_range(a, a, &open);
    doc.end_undo_group();
    if caret_first {
        doc.select(b + n, a + n);
    } else {
        doc.select(a + n, b + n);
    }
    true
}

/// Block Uncomment (`undoStreamComment`): removes the block comment around
/// the caret or selection.
pub fn stream_uncomment(doc: &mut Document, lang: &str) -> bool {
    let (_, start_sym, end_sym) = comment_symbols(lang);
    if start_sym.is_empty() || end_sym.is_empty() {
        return false;
    }
    let text: Vec<char> = doc.text().chars().collect();
    let s: Vec<char> = start_sym.chars().collect();
    let e: Vec<char> = end_sym.chars().collect();
    let at = |i: usize, p: &[char]| text.len() >= i + p.len() && text[i..i + p.len()] == *p;
    let (sel_a, sel_b) = (doc.sel.start(), doc.sel.end());
    // the comment start at or before the selection start (inside the
    // start symbol counts too)
    let from = (sel_a + s.len()).min(text.len());
    let open = (0..=from.saturating_sub(s.len()))
        .rev()
        .find(|&i| at(i, &s))
        // a comment end between it and the selection: not inside a comment
        .filter(|&i| !(i + s.len()..sel_a).any(|k| k + e.len() <= sel_a && at(k, &e)));
    let Some(open) = open else { return false };
    let Some(close) = (sel_b
        .max(open + s.len())
        .saturating_sub(e.len().saturating_sub(1))..text.len())
        .find(|&k| k >= open + s.len() && at(k, &e))
    else {
        return false;
    };
    // the space next to each symbol goes too
    let open_len = s.len() + usize::from(text.get(open + s.len()) == Some(&' '));
    let close_start = if close > open + open_len && text[close - 1] == ' ' {
        close - 1
    } else {
        close
    };
    doc.begin_undo_group();
    doc.replace_range(close_start, close + e.len(), "");
    doc.replace_range(open, open + open_len, "");
    doc.end_undo_group();
    let fix = |p: usize| {
        if p >= close {
            p - open_len - (close + e.len() - close_start)
        } else if p >= open + open_len {
            p - open_len
        } else {
            p.min(open)
        }
    };
    let (anchor, caret) = (fix(doc.sel.anchor), fix(doc.sel.caret));
    doc.select(anchor, caret);
    true
}

#[rustfmt::skip]
const COMMENTS: &[(&str, &str, &str, &str)] = &[
    ("actionscript", "//", "/*", "*/"),
    ("ada", "--", "", ""),
    ("asm", ";", "", ""),
    ("asp", "'", "", ""),
    ("autoit", ";", "#CS", "#CE"),
    ("avs", "#", "/*", "*/"),
    ("baanc", "|", "", ""),
    ("bash", "#", "", ""),
    ("batch", "REM", "", ""),
    ("c", "//", "/*", "*/"),
    ("caml", "", "(*", "*)"),
    ("cmake", "#", "", ""),
    ("csound", ";", "", ""),
    ("coffeescript", "#", "", ""),
    ("cpp", "//", "/*", "*/"),
    ("cs", "//", "/*", "*/"),
    ("css", "", "/*", "*/"),
    ("d", "//", "/*", "*/"),
    ("erlang", "%", "", ""),
    ("errorlist", "#", "", ""),
    ("escseq", "#", "", ""),
    ("forth", "\\", "(", ")"),
    ("fortran", "!", "", ""),
    ("fortran77", "C", "", ""),
    ("go", "//", "/*", "*/"),
    ("gui4cli", "//", "", ""),
    ("haskell", "--", "", ""),
    ("hollywood", ";", "/*", "*/"),
    // beyond Notepad++: the requests of the HTTP client
    ("http", "#", "", ""),
    ("html", "", "<!--", "-->"),
    ("ini", ";", "", ""),
    ("inno", ";", "", ""),
    ("java", "//", "/*", "*/"),
    ("javascript", "//", "/*", "*/"),
    ("javascript.js", "//", "/*", "*/"),
    ("json5", "//", "/*", "*/"),
    ("jsp", "//", "/*", "*/"),
    ("kix", ";", "", ""),
    ("lisp", ";", "", ""),
    ("latex", "%", "", ""),
    ("makefile", "#", "", ""),
    ("matlab", "%", "", ""),
    ("mssql", "--", "/*", "*/"),
    ("mmixal", "%", "", ""),
    ("nim", "#", "", ""),
    ("nncrontab", "\\", "", ""),
    ("nsis", ";", "/*", "*/"),
    ("oscript", "//", "/*", "*/"),
    ("objc", "//", "/*", "*/"),
    ("pascal", "", "{", "}"),
    ("perl", "#", "", ""),
    ("php", "//", "/*", "*/"),
    ("postscript", "%", "", ""),
    ("powershell", "#", "<#", "#>"),
    ("props", "#", "", ""),
    ("python", "#", "", ""),
    ("gdscript", "#", "", ""),
    ("r", "#", "", ""),
    ("raku", "#", "`{", "}"),
    ("rebol", ";", "", ""),
    ("registry", ";;", "", ""),
    ("rc", "//", "/*", "*/"),
    ("ruby", "#", "", ""),
    ("rust", "//", "/*", "*/"),
    ("sas", "*", "/*", "*/"),
    ("scheme", ";", "", ""),
    ("smalltalk", "", "\"", "\""),
    ("fcST", "//", "(*", "*)"),
    ("spice", "*", "", ""),
    ("sql", "--", "/*", "*/"),
    ("swift", "//", "/*", "*/"),
    ("tcl", "#", "", ""),
    ("tex", "%", "", ""),
    ("toml", "#", "", ""),
    ("vb", "&apos;", "", ""),
    ("typescript", "//", "/*", "*/"),
    ("verilog", "//", "/*", "*/"),
    ("vhdl", "--", "/*", "*/"),
    ("visualprolog", "%", "/*", "*/"),
    ("xml", "", "<!--", "-->"),
    ("yaml", "#", "", ""),
    // beyond Notepad++
    ("astro", "", "<!--", "-->"),
    ("bicep", "//", "/*", "*/"),
    ("clojure", ";;", "", ""),
    ("dart", "//", "/*", "*/"),
    ("dockerfile", "#", "", ""),
    ("elixir", "#", "", ""),
    ("elm", "--", "{-", "-}"),
    ("fish", "#", "", ""),
    ("fsharp", "//", "(*", "*)"),
    ("gleam", "//", "", ""),
    ("glsl", "//", "/*", "*/"),
    ("graphql", "#", "", ""),
    ("groovy", "//", "/*", "*/"),
    ("julia", "#", "#=", "=#"),
    ("kotlin", "//", "/*", "*/"),
    ("less", "//", "/*", "*/"),
    ("markdown", "", "<!--", "-->"),
    ("nix", "#", "/*", "*/"),
    ("odin", "//", "/*", "*/"),
    ("prisma", "//", "", ""),
    ("proto", "//", "/*", "*/"),
    ("rst", "..", "", ""),
    ("scala", "//", "/*", "*/"),
    ("scss", "//", "/*", "*/"),
    ("solidity", "//", "/*", "*/"),
    ("starlark", "#", "", ""),
    ("svelte", "", "<!--", "-->"),
    ("terraform", "#", "/*", "*/"),
    ("typst", "//", "/*", "*/"),
    ("vue", "", "<!--", "-->"),
    ("wgsl", "//", "/*", "*/"),
    ("zig", "//", "", ""),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn cases() {
        let mut r = Rng::new(1);
        assert_eq!(
            change_case("hello wORLD it's", Case::ProperForce, &mut r),
            "Hello World It's"
        );
        assert_eq!(
            change_case("hello wORLD", Case::ProperBlend, &mut r),
            "Hello WORLD"
        );
        assert_eq!(
            change_case("hello. this is i think FINE", Case::SentenceForce, &mut r),
            "Hello. This is I think fine"
        );
        assert_eq!(change_case("aBc", Case::Invert, &mut r), "AbC");
        assert_eq!(
            change_case("abc", Case::Random, &mut r).to_lowercase(),
            "abc"
        );
    }

    #[test]
    fn sorts() {
        let mut r = Rng::new(1);
        let mut l = v(&["b", "a", "C"]);
        sort_lines(&mut l, Sort::Lexicographic, false, None, &mut r).unwrap();
        assert_eq!(l, v(&["C", "a", "b"]));
        sort_lines(&mut l, Sort::LexicographicIgnoreCase, true, None, &mut r).unwrap();
        assert_eq!(l, v(&["C", "b", "a"]));
        let mut l = v(&["10", "9", "-2", "x1", "x10", "x2"]);
        sort_lines(&mut l, Sort::Integer, false, None, &mut r).unwrap();
        assert_eq!(l, v(&["-2", "9", "10", "x1", "x2", "x10"]));
        let mut l = v(&["1,5", "", "-3", "1,25"]);
        sort_lines(&mut l, Sort::DecimalComma, false, None, &mut r).unwrap();
        assert_eq!(l, v(&["", "-3", "1,25", "1,5"]));
        let mut l = v(&["1.5", "-"]);
        assert_eq!(
            sort_lines(&mut l, Sort::DecimalDot, false, None, &mut r),
            Err(1)
        );
        let mut l = v(&["ccc", "a", "bb"]);
        sort_lines(&mut l, Sort::Length, true, None, &mut r).unwrap();
        assert_eq!(l, v(&["ccc", "bb", "a"]));
        let mut l = v(&["x b", "y a"]);
        sort_lines(&mut l, Sort::Lexicographic, false, Some((2, 3)), &mut r).unwrap();
        assert_eq!(l, v(&["y a", "x b"]));
    }

    #[test]
    fn line_ops() {
        assert_eq!(remove_any_duplicates(&v(&["a", "b", "a"])), v(&["a", "b"]));
        assert_eq!(
            remove_consecutive_duplicates(&v(&["a", "a", "b", "a"])),
            v(&["a", "b", "a"])
        );
        assert_eq!(
            remove_empty(&v(&["a", "", " ", "b"]), false),
            v(&["a", " ", "b"])
        );
        assert_eq!(
            remove_empty(&v(&["a", "", " \t", "b"]), true),
            v(&["a", "b"])
        );
        assert_eq!(join(&v(&["a", "b ", "c"])), "a b c");
        assert_eq!(tabs_to_spaces("a\tb", 4), "a   b");
        assert_eq!(spaces_to_tabs("        x  y", 4, true), "\t\tx  y");
        assert_eq!(spaces_to_tabs("ab      x", 4, false), "ab\t\tx");
        assert_eq!(split(&v(&["aa bb cc"]), 5), v(&["aa bb", "cc"]));
        // wide characters take two columns and break between them
        assert_eq!(split(&v(&["日本語の文"]), 4), v(&["日本", "語の", "文"]));
        assert_eq!(split(&v(&["日本 語"]), 5), v(&["日本", "語"]));
    }

    #[test]
    fn comments() {
        let l = v(&["  int x;", "", "// y"]);
        assert_eq!(
            line_comment(&l, "cpp", CommentMode::Toggle).unwrap(),
            v(&["  // int x;", "", "y"])
        );
        assert_eq!(
            line_comment(&v(&["<a/>"]), "html", CommentMode::Comment).unwrap(),
            v(&["<!-- <a/> -->"])
        );
        assert_eq!(
            line_comment(&v(&["<!-- <a/> -->"]), "html", CommentMode::Uncomment).unwrap(),
            v(&["<a/>"])
        );
        let mut d = Document::from_bytes(b"int x;");
        d.select(0, 3);
        assert!(stream_comment(&mut d, "cpp"));
        assert_eq!(d.text(), "/* int */ x;");
        d.set_caret(5, false);
        assert!(stream_uncomment(&mut d, "cpp"));
        assert_eq!(d.text(), "int x;");
    }
}
