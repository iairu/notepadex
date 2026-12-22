//! The values of queries: what a property holds, and how values compare,
//! sort and show.

use crate::front_matter::Shape;
use crate::note_meta::Property;
use std::cmp::Ordering;

pub const DAY: i64 = 86_400;
/// A month of a duration when it is compared with days.
const MONTH_SECS: i64 = 2_629_746;

/// A `[[link]]`, or the link to a note of the vault.
#[derive(Debug, Clone)]
pub struct Link {
    /// The name it is written with.
    pub target: String,
    /// `text` of `[[Note|text]]`.
    pub display: Option<String>,
    /// The note it goes to, when it is in the vault.
    pub note: Option<usize>,
}

impl Link {
    /// What it shows: its text, else the note's name without its folder.
    pub fn label(&self) -> &str {
        if let Some(d) = &self.display {
            return d;
        }
        let name = self.target.rsplit('/').next().unwrap_or(&self.target);
        name.strip_suffix(".md").unwrap_or(name)
    }

    /// `[[target|display]]` as written, or None.
    pub fn parse(s: &str) -> Option<Link> {
        let s = s.trim();
        let s = s.strip_prefix('!').unwrap_or(s);
        let inner = s.strip_prefix("[[")?.strip_suffix("]]")?;
        if inner.contains("[[") || inner.contains("]]") {
            return None;
        }
        let (target, display) = match inner.split_once('|') {
            Some((t, d)) => (t, Some(d.trim().to_string())),
            None => (inner, None),
        };
        let target = target.trim();
        (!target.is_empty()).then(|| Link {
            target: target.to_string(),
            display,
            note: None,
        })
    }
}

impl PartialEq for Link {
    fn eq(&self, other: &Link) -> bool {
        match (self.note, other.note) {
            (Some(a), Some(b)) => a == b,
            _ => self.target.to_lowercase() == other.target.to_lowercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    /// Local seconds since 1970, and whether it has a time of day.
    Date {
        secs: i64,
        time: bool,
    },
    Dur {
        months: i64,
        secs: i64,
    },
    Link(Link),
    List(Vec<Value>),
    /// A note of the vault: its properties.
    Note(usize),
    /// A note of the vault: what `file` has.
    File(usize),
}

use Value::*;

impl From<&str> for Value {
    fn from(s: &str) -> Value {
        Str(s.to_string())
    }
}

/// Days since 1970-01-01 of a date; None when there is no such day.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> Option<i64> {
    if !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy.rem_euclid(400);
    let doy = (153 * i64::from(mm) + 2) / 5 + i64::from(d) - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    // the 31st of a month of 30 days
    (crate::commands::civil_from_days(days) == (y, m, d)).then_some(days)
}

/// `2026-12-24`, `2026-12-24T10:30`, `2026-12-24 10:30:15`.
pub fn parse_date(s: &str) -> Option<Value> {
    let s = s.trim();
    let num = |a: usize, b: usize| -> Option<i64> {
        let t = s.get(a..b)?;
        t.bytes().all(|c| c.is_ascii_digit()).then_some(())?;
        t.parse().ok()
    };
    if s.get(4..5)? != "-" || s.get(7..8)? != "-" {
        return None;
    }
    let days = days_from_civil(num(0, 4)?, num(5, 7)? as u32, num(8, 10)? as u32)?;
    if s.len() == 10 {
        return Some(Date {
            secs: days * DAY,
            time: false,
        });
    }
    if !matches!(s.get(10..11)?, "T" | "t" | " ") || s.get(13..14)? != ":" {
        return None;
    }
    let (h, m) = (num(11, 13)?, num(14, 16)?);
    let sec = match s.get(16..17) {
        Some(":") => num(17, 19)?,
        // the zone and the fraction are left out: a note's times are local
        None | Some("Z" | "z" | "+" | "-" | ".") => 0,
        _ => return None,
    };
    (h < 24 && m < 60 && sec < 60).then_some(Date {
        secs: days * DAY + h * 3600 + m * 60 + sec,
        time: true,
    })
}

/// `7 days`, `1w`, `2 months, 3 days`, `1h 30m`; `-` in front turns it.
pub fn parse_dur(s: &str) -> Option<Value> {
    let s = s.trim();
    let (sign, s) = match s.strip_prefix('-') {
        Some(rest) => (-1, rest.trim_start()),
        None => (1, s),
    };
    let (mut months, mut secs) = (0i64, 0f64);
    let mut rest = s;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let n = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .filter(|&n| n > 0)?;
        let count: f64 = rest[..n].parse().ok().filter(|c| *c < 1e9)?;
        rest = rest[n..].trim_start();
        let u = rest
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(rest.len());
        let unit = &rest[..u];
        // M is months where m is minutes, as in Bases
        let unit = if unit == "M" { "mo" } else { unit };
        match unit.to_lowercase().as_str() {
            "y" | "yr" | "yrs" | "year" | "years" => months += (count * 12.0).round() as i64,
            "mo" | "month" | "months" => months += count.round() as i64,
            "w" | "wk" | "wks" | "week" | "weeks" => secs += count * 7.0 * DAY as f64,
            "d" | "day" | "days" => secs += count * DAY as f64,
            "h" | "hr" | "hrs" | "hour" | "hours" => secs += count * 3600.0,
            "m" | "min" | "mins" | "minute" | "minutes" => secs += count * 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" => secs += count,
            _ => return None,
        }
        rest = rest[u..].trim_start_matches([',', ' ']);
    }
    Some(dur(sign * months, sign * secs.round() as i64))
}

/// A duration, kept to what can be reckoned with (some 80,000 years).
pub fn dur(months: i64, secs: i64) -> Value {
    const MONTHS: i64 = 1_000_000;
    const SECS: i64 = 2_500_000_000_000;
    Dur {
        months: months.clamp(-MONTHS, MONTHS),
        secs: secs.clamp(-SECS, SECS),
    }
}

/// A date moved by a duration: the day of the month stays, or is the
/// month's last (31 January and a month: 28 February).
pub fn add_dur(at: i64, months: i64, secs: i64) -> i64 {
    let at = if months == 0 {
        at
    } else {
        let (y, m, d) = crate::commands::civil_from_days(at.div_euclid(DAY));
        let total = y
            .saturating_mul(12)
            .saturating_add(i64::from(m) - 1)
            .saturating_add(months)
            .clamp(0, 12 * 9999);
        let (y, m) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
        let days = (1..=d)
            .rev()
            .find_map(|d| days_from_civil(y, m, d))
            .unwrap_or(0);
        days * DAY + at.rem_euclid(DAY)
    };
    at.saturating_add(secs)
}

/// What an unquoted value is: a number, a date, a link, true or false, or
/// a text.
pub fn typed(s: &str) -> Value {
    let t = s.trim();
    match t {
        "" | "null" | "~" => return Null,
        "true" | "True" => return Bool(true),
        "false" | "False" => return Bool(false),
        _ => {}
    }
    if let Some(n) = parse_num(t) {
        return Num(n);
    }
    if let Some(d) = parse_date(t) {
        return d;
    }
    if let Some(l) = Link::parse(t) {
        return Value::Link(l);
    }
    Str(s.to_string())
}

/// A number, but not `007`, `1_000`, `inf` or a phone number.
pub fn parse_num(t: &str) -> Option<f64> {
    let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
    let b = digits.as_bytes();
    if !b.first()?.is_ascii_digit() && b[0] != b'.' {
        return None;
    }
    if b.len() > 1 && b[0] == b'0' && b[1].is_ascii_digit() {
        return None;
    }
    if t.starts_with('+') {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The value of a property.
pub fn of_property(p: &Property) -> Value {
    if p.list {
        return List(p.values.iter().map(|v| typed(v)).collect());
    }
    match p.values.first() {
        None => Null,
        // a link has to be quoted in YAML
        Some(v) if p.quoted => match self::Link::parse(v) {
            Some(l) => Value::Link(l),
            None => Str(v.clone()),
        },
        Some(v) => typed(v),
    }
}

/// How a cell's edited text is written to its property.
pub fn shape_of_edit(text: &str, was_list: bool, was_text: bool) -> Shape {
    let t = text.trim();
    if was_list {
        return Shape::List(crate::front_matter::split_items(t));
    }
    if t.is_empty() {
        return Shape::Empty;
    }
    // a text that now looks like something else stays a text
    let quoted = was_text && !matches!(typed(t), Str(_) | Value::Link(_));
    Shape::Scalar {
        text: t.to_string(),
        quoted,
    }
}

pub fn num_text(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let s = format!("{n:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn dur_text(months: i64, secs: i64) -> String {
    let mut parts = Vec::new();
    let mut push = |n: i64, unit: &str| {
        if n != 0 {
            parts.push(format!("{n} {unit}{}", if n.abs() == 1 { "" } else { "s" }));
        }
    };
    push(months / 12, "year");
    push(months % 12, "month");
    push(secs / DAY, "day");
    push(secs % DAY / 3600, "hour");
    push(secs % 3600 / 60, "minute");
    push(secs % 60, "second");
    if parts.is_empty() {
        "0 days".into()
    } else {
        parts.join(", ")
    }
}

impl Value {
    /// Nothing: null, an empty text or an empty list.
    pub fn is_empty(&self) -> bool {
        match self {
            Null => true,
            Str(s) => s.is_empty(),
            List(l) => l.is_empty(),
            _ => false,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Bool(b) => *b,
            Num(n) => *n != 0.0,
            v => !v.is_empty(),
        }
    }

    pub fn text(&self) -> String {
        match self {
            Null => String::new(),
            Bool(b) => b.to_string(),
            Num(n) => num_text(*n),
            Str(s) => s.clone(),
            Date { secs, time } => crate::edit_ops::format_date_time(
                if *time {
                    "yyyy-MM-dd HH:mm"
                } else {
                    "yyyy-MM-dd"
                },
                *secs,
            ),
            Dur { months, secs } => dur_text(*months, *secs),
            Value::Link(l) => l.label().to_string(),
            List(l) => l.iter().map(Value::text).collect::<Vec<_>>().join(", "),
            Note(_) | File(_) => String::new(),
        }
    }

    /// As it is written in a note: links with their brackets.
    pub fn source(&self) -> String {
        match self {
            Value::Link(l) => match &l.display {
                Some(d) => format!("[[{}|{d}]]", l.target),
                None => format!("[[{}]]", l.target),
            },
            List(l) => l.iter().map(Value::source).collect::<Vec<_>>().join(", "),
            v => v.text(),
        }
    }

    /// Equal, also across kinds that mean the same: a link and its name,
    /// a date and its text, a number and its digits.
    pub fn same(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Link(l), Str(s)) | (Str(s), Value::Link(l)) => {
                l.target.eq_ignore_ascii_case(s) || l.label().eq_ignore_ascii_case(s)
            }
            (a, b) if a.is_empty() && b.is_empty() => true,
            (Date { secs: a, .. }, Date { secs: b, .. }) => a == b,
            (List(a), List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same(b)),
            (Dur { .. }, Dur { .. }) => self.compare(other) == Some(Ordering::Equal),
            (Str(_), Date { .. } | Num(_)) | (Date { .. } | Num(_), Str(_)) => {
                self.compare(other) == Some(Ordering::Equal)
            }
            (a, b) => a == b,
        }
    }

    /// `<` and `>`: None when the two cannot be compared, and for what is
    /// empty, so that `due < today()` leaves out the notes with no `due`.
    pub fn compare(&self, other: &Value) -> Option<Ordering> {
        match (self, other) {
            (Num(a), Num(b)) => a.partial_cmp(b),
            (Date { secs: a, .. }, Date { secs: b, .. }) => Some(a.cmp(b)),
            (
                Dur {
                    months: a,
                    secs: sa,
                },
                Dur {
                    months: b,
                    secs: sb,
                },
            ) => Some((a * MONTH_SECS + sa).cmp(&(b * MONTH_SECS + sb))),
            (Bool(a), Bool(b)) => Some(a.cmp(b)),
            (Str(a), Date { .. }) => parse_date(a)?.compare(other),
            (Date { .. }, Str(b)) => self.compare(&parse_date(b)?),
            (Str(a), Num(_)) => Num(parse_num(a)?).compare(other),
            (Num(_), Str(b)) => self.compare(&Num(parse_num(b)?)),
            (Str(a), Str(b)) if !a.is_empty() && !b.is_empty() => Some(a.cmp(b)),
            (Str(_) | Value::Link(_), Str(_) | Value::Link(_))
                if !self.is_empty() && !other.is_empty() =>
            {
                Some(self.text().to_lowercase().cmp(&other.text().to_lowercase()))
            }
            _ => None,
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Bool(_) => 0,
            Num(_) => 1,
            Date { .. } => 2,
            Dur { .. } => 3,
            _ => 4,
        }
    }

    /// The order of sorting: every two values have one. Texts by natural
    /// order (`v2` before `v10`), case ignored.
    pub fn order(&self, other: &Value) -> Ordering {
        if self.rank() != other.rank() {
            return self.rank().cmp(&other.rank());
        }
        match (self, other) {
            (Num(_), _) | (Date { .. }, _) | (Dur { .. }, _) | (Bool(_), _) => {
                self.compare(other).unwrap_or(Ordering::Equal)
            }
            _ => natural(&self.text(), &other.text()),
        }
    }
}

/// Case-insensitive order with runs of digits compared as numbers.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.as_str(), b.as_str());
    loop {
        let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let (n, m) = (digits(x), digits(y));
        if n > 0 && m > 0 {
            let (p, q) = (
                x[..n].trim_start_matches('0'),
                y[..m].trim_start_matches('0'),
            );
            let o = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if o != Ordering::Equal {
                return o;
            }
            x = &x[n..];
            y = &y[m..];
            continue;
        }
        match (x.chars().next(), y.chars().next()) {
            (None, None) => return a.cmp(&b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c == d => {
                x = &x[c.len_utf8()..];
                y = &y[d.len_utf8()..];
            }
            (Some(c), Some(d)) => return c.cmp(&d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        assert_eq!(typed("5"), Num(5.0));
        assert_eq!(typed("-2.50"), Num(-2.5));
        assert_eq!(typed("007"), Str("007".into()));
        assert_eq!(typed("inf"), Str("inf".into()));
        assert_eq!(typed("true"), Bool(true));
        assert_eq!(typed("2026-12-24").text(), "2026-12-24");
        assert_eq!(typed("2026-12-24T09:05:00").text(), "2026-12-24 09:05");
        assert_eq!(typed("2026-02-30"), Str("2026-02-30".into()));
        assert_eq!(typed("[[a/Note.md|N]]").text(), "N");
        assert_eq!(typed("[[a/Note.md]]").text(), "Note");
        assert_eq!(typed("žluťoučký kůň"), Str("žluťoučký kůň".into()));
    }

    #[test]
    fn durations() {
        assert_eq!(
            parse_dur("1w 2 days"),
            Some(Dur {
                months: 0,
                secs: 9 * DAY
            })
        );
        assert_eq!(
            parse_dur("-1 year, 2M"),
            Some(Dur {
                months: -14,
                secs: 0
            })
        );
        assert_eq!(parse_dur("5"), None);
        assert_eq!(parse_dur("many days"), None);
        assert_eq!(parse_dur(""), None);
        let jan = days_from_civil(2027, 1, 31).unwrap() * DAY;
        let feb = days_from_civil(2027, 2, 28).unwrap() * DAY;
        assert_eq!(add_dur(jan, 1, 0), feb);
        assert_eq!(dur_text(14, 3 * DAY), "1 year, 2 months, 3 days");
    }

    #[test]
    fn compares() {
        let d = typed("2026-12-24");
        assert_eq!(
            d.compare(&"2026-12-25".into()),
            Some(Ordering::Less),
            "a date and its text"
        );
        assert_eq!(Null.compare(&d), None);
        assert_eq!(Num(1.0).compare(&"x".into()), None);
        assert!(typed("[[a/B]]").same(&"b".into()));
        assert_eq!(natural("v10", "V2"), Ordering::Greater);
        assert_eq!(natural("a", "a1"), Ordering::Less);
        assert_eq!(num_text(2.5), "2.5");
        assert_eq!(num_text(1.0 / 3.0), "0.333333");
    }
}
