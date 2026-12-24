//! Numbers, dates and texts: how cells show them, and what a typed text is.

use crate::Kind;

const DAY_MS: i64 = 86_400_000;

/// Days since 1970-01-01 of a date.
fn days_of(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn date_of(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, doy - (153 * mp + 2) / 5 + 1)
}

/// The days between 1970-01-01 and the day 0 of a workbook.
const BASE_1900: i64 = -25_569;
const BASE_1904: i64 = -24_107;

/// A number to the 15 digits Excel shows.
pub fn show_number(v: f64) -> String {
    let v: f64 = format!("{v:.14e}").parse().unwrap_or(v);
    let v = if v == 0.0 { 0.0 } else { v };
    let size = v.abs();
    if size != 0.0 && !(1e-9..1e15).contains(&size) {
        format!("{v:e}").replace('e', "E")
    } else {
        format!("{v}")
    }
}

fn clock(ms: i64) -> String {
    let (h, m, s, rest) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    match (s, rest) {
        (0, 0) => format!("{h:02}:{m:02}"),
        (_, 0) => format!("{h:02}:{m:02}:{s:02}"),
        _ => format!("{h:02}:{m:02}:{s:02}.{rest:03}"),
    }
}

pub fn show(v: f64, kind: Kind, date1904: bool) -> String {
    match kind {
        Kind::General | Kind::Text => return show_number(v),
        Kind::Percent => return format!("{}%", show_number(v * 100.0)),
        _ => {}
    }
    // year 9999 is the last
    if !(0.0..2_958_466.0).contains(&v) {
        return show_number(v);
    }
    let all = (v * DAY_MS as f64).round() as i64;
    let (day, ms) = (all / DAY_MS, all % DAY_MS);
    if kind == Kind::Duration || (kind == Kind::Time && day == 0) {
        return clock(all);
    }
    let since = match (date1904, day) {
        (true, d) => d + BASE_1904,
        // Excel's 1900 has a 29th of February, as day 60
        (false, 0 | 60) => return show_number(v),
        (false, d) if d < 60 => d + BASE_1900 + 1,
        (false, d) => d + BASE_1900,
    };
    let (y, m, d) = date_of(since);
    let date = format!("{y:04}-{m:02}-{d:02}");
    if ms == 0 && kind == Kind::Date {
        date
    } else {
        format!("{date} {}", clock(ms))
    }
}

/// `HH:MM`, `HH:MM:SS` or `HH:MM:SS.mmm` as a part of a day.
fn read_clock(text: &str, long: bool) -> Option<f64> {
    let mut parts = text.split(':');
    let digits = |s: &str, most: usize| {
        let ok = !s.is_empty() && s.len() <= most && s.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| s.parse::<i64>().ok()).flatten()
    };
    let h = digits(parts.next()?, if long { 6 } else { 2 })?;
    let m = digits(parts.next()?, 2)?;
    let (s, ms) = match parts.next() {
        None => (0, 0),
        Some(s) => match s.split_once('.') {
            None => (digits(s, 2)?, 0),
            Some((s, rest)) => {
                let n = digits(rest, 3)?;
                (digits(s, 2)?, n * [0, 100, 10, 1][rest.len()])
            }
        },
    };
    if parts.next().is_some() || m > 59 || s > 59 || (!long && h > 23) {
        return None;
    }
    Some((((h * 60 + m) * 60 + s) * 1000 + ms) as f64 / DAY_MS as f64)
}

/// `2026-12-24`, with a time or not: the number Excel has for it.
fn read_date(text: &str, date1904: bool) -> Option<(f64, Kind)> {
    let b = text.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' || !text.is_ascii() {
        return None;
    }
    let part = |s: &str| {
        let ok = s.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| s.parse::<i64>().ok()).flatten()
    };
    let (y, m, d) = (part(&text[..4])?, part(&text[5..7])?, part(&text[8..10])?);
    if !(1..=12).contains(&m) || date_of(days_of(y, m, d)) != (y, m, d) {
        return None;
    }
    let days = days_of(y, m, d);
    let serial = match date1904 {
        true => days - BASE_1904,
        false => {
            let s = days - BASE_1900;
            if s <= 60 {
                s - 1
            } else {
                s
            }
        }
    };
    if serial < i64::from(!date1904) {
        return None;
    }
    if b.len() == 10 {
        return Some((serial as f64, Kind::Date));
    }
    if !matches!(b[10], b' ' | b'T') {
        return None;
    }
    let time = read_clock(&text[11..], false)?;
    Some((serial as f64 + time, Kind::DateTime))
}

/// What goes into a cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Text(String),
    Bool(bool),
    Error(String),
    /// With the number format it wants, if the cell has none like it.
    Number(f64, Option<Format>),
    Formula(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Format {
    pub kind: Kind,
    pub code: &'static str,
}

const ERRORS: [&str; 9] = [
    "#NULL!",
    "#DIV/0!",
    "#VALUE!",
    "#REF!",
    "#NAME?",
    "#NUM!",
    "#N/A",
    "#GETTING_DATA",
    "#SPILL!",
];

/// The digits of a number without its grouping, and whether it had any.
fn digits(t: &str, comma: bool) -> Option<(f64, bool, bool)> {
    let (point, group) = if comma { (',', '.') } else { ('.', ',') };
    let (sign, t) = match t.strip_prefix('-') {
        Some(t) => (-1.0, t),
        None => (1.0, t),
    };
    let (mantissa, exponent) = match t.find(['e', 'E']) {
        Some(i) => (&t[..i], &t[i..]),
        None => (t, ""),
    };
    let (whole, rest) = match mantissa.split_once(point) {
        Some((w, r)) => (w, Some(r)),
        None => (mantissa, None),
    };
    let grouped = whole.contains(group);
    let mut plain = String::new();
    for (i, p) in whole.split(group).enumerate() {
        let size = p.len();
        if !p.bytes().all(|b| b.is_ascii_digit())
            || (grouped && (i > 0 && size != 3 || i == 0 && !(1..=3).contains(&size)))
        {
            return None;
        }
        plain.push_str(p);
    }
    // 007 is a name, and so are more digits than Excel keeps
    if plain.is_empty() || (plain.len() > 1 && plain.starts_with('0')) {
        return None;
    }
    if let Some(r) = rest {
        if r.is_empty() || !r.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        plain.push('.');
        plain.push_str(r);
    }
    let kept = plain
        .trim_start_matches(['0', '.'])
        .chars()
        .filter(|c| c.is_ascii_digit())
        .count();
    if kept > 15 && (rest.is_none() || kept > 17) {
        return None;
    }
    if !exponent.is_empty() {
        let e = exponent[1..]
            .strip_prefix(['+', '-'])
            .unwrap_or(&exponent[1..]);
        if grouped || e.is_empty() || e.len() > 3 || !e.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        plain.push_str(exponent);
    }
    let v: f64 = plain.parse().ok().filter(|v: &f64| v.is_finite())?;
    Some((sign * v, grouped, rest.is_some()))
}

/// What a text typed into a cell of `kind` is. Texts that only look like a
/// number, such as `007`, stay texts.
pub fn classify(text: &str, kind: Kind, comma: bool, date1904: bool) -> Value {
    if text.is_empty() {
        return Value::Empty;
    }
    if text.len() > 1 && text.starts_with('=') {
        if let Some(f) = crate::formula::to_excel(&text[1..], comma) {
            return Value::Formula(f);
        }
        return Value::Text(text.into());
    }
    if kind == Kind::Text {
        return Value::Text(text.into());
    }
    match text {
        "TRUE" => return Value::Bool(true),
        "FALSE" => return Value::Bool(false),
        t if ERRORS.contains(&t) => return Value::Error(t.into()),
        _ => {}
    }
    let format = |kind, code| Some(Format { kind, code });
    if let Some((v, k)) = read_date(text, date1904) {
        let code = match k {
            Kind::Date => "yyyy\\-mm\\-dd",
            _ => "yyyy\\-mm\\-dd\\ hh:mm:ss",
        };
        return Value::Number(v, format(k, code));
    }
    if matches!(kind, Kind::Time | Kind::Duration | Kind::DateTime) {
        if let Some(v) = read_clock(text, kind == Kind::Duration) {
            return Value::Number(v, None);
        }
    }
    if let Some(t) = text.strip_suffix('%') {
        if let Some((v, grouped, decimals)) = digits(t, comma) {
            // to the digits that are written, not 0.28999999999999998
            let v = show_number(v / 100.0).parse().unwrap_or(v / 100.0);
            let code = if decimals { "0.00%" } else { "0%" };
            if !grouped {
                return Value::Number(v, format(Kind::Percent, code));
            }
        }
        return Value::Text(text.into());
    }
    if let Some((v, grouped, decimals)) = digits(text, comma) {
        let code = match (grouped, decimals) {
            (false, _) => return Value::Number(v, format(Kind::General, "General")),
            (true, false) => "#,##0",
            (true, true) => "#,##0.00",
        };
        return Value::Number(v, format(Kind::General, code));
    }
    for (sign, before, after) in [
        ('$', "\"$\"#,##0.00", "#,##0.00\\ \"$\""),
        ('€', "\"€\"#,##0.00", "#,##0.00\\ \"€\""),
        ('£', "\"£\"#,##0.00", "#,##0.00\\ \"£\""),
    ] {
        let (minus, t) = match text.strip_prefix('-') {
            Some(t) => (-1.0, t),
            None => (1.0, text),
        };
        let (t, code) = match (t.strip_prefix(sign), t.strip_suffix(sign)) {
            (Some(t), _) => (t, before),
            (_, Some(t)) => (t.trim_end_matches([' ', '\u{a0}']), after),
            _ => continue,
        };
        if let Some((v, ..)) = digits(t, comma).filter(|d| d.0 >= 0.0) {
            return Value::Number(minus * v, format(Kind::General, code));
        }
    }
    Value::Text(text.into())
}

/// `_x000D_` as the character it stands for.
pub fn unescape(text: &str) -> String {
    if !text.contains("_x") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        let code = rest.get(i + 2..i + 7).filter(|c| c.ends_with('_'));
        let c = code
            .and_then(|c| u32::from_str_radix(&c[..4], 16).ok())
            .and_then(char::from_u32);
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[i + 7..];
            }
            None => {
                out.push_str("_x");
                rest = &rest[i + 2..];
            }
        }
    }
    out.push_str(rest);
    // a break inside a cell is one character
    out.replace("\r\n", "\n")
}

/// A text for the XML of a cell.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for (i, c) in text.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' => out.push(c),
            '\u{fffe}' | '\u{ffff}' => {}
            c if c < ' ' => out.push_str(&format!("_x{:04X}_", c as u32)),
            '_' if unescape(text.get(i..i + 7).unwrap_or("")).chars().count() == 1 => {
                out.push_str("_x005F_");
            }
            c => out.push(c),
        }
    }
    out
}

/// The same for formulas and attributes, which have no such codes.
pub fn escape_plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}
