//! The dates of tasks: whole days, counted from 1970-01-01, their ISO form
//! (`2026-12-24`) and the words people type for them ("tomorrow", "next
//! friday", "in 3 days", "24 dec").

/// A day: days since 1970-01-01.
pub type Day = i64;

pub const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A time of day: minutes since midnight.
pub type Clock = u32;

/// Minutes in a day.
pub const DAY: i64 = 24 * 60;

/// Set by the interface tests, to wait for hours at once.
#[cfg(test)]
pub static LATER: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Seconds since 1970, in local time.
pub fn now_secs() -> i64 {
    let now = crate::platform::clock_secs();
    #[cfg(test)]
    let now = now + LATER.load(std::sync::atomic::Ordering::Relaxed);
    now
}

/// Today, in local time.
pub fn today() -> Day {
    now_secs().div_euclid(86_400)
}

/// The time of day, in local time.
pub fn clock_now() -> Clock {
    (now_secs().rem_euclid(86_400) / 60) as Clock
}

/// `09:05`
pub fn clock_text(c: Clock) -> String {
    format!("{:02}:{:02}", c / 60, c % 60)
}

/// `09:05` or `9:05`, and nothing else.
pub fn parse_clock(s: &str) -> Option<Clock> {
    let (h, m) = s.split_once(':')?;
    let num = |t: &str| -> Option<u32> {
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    if !(1..=2).contains(&h.len()) || m.len() != 2 {
        return None;
    }
    let (h, m) = (num(h)?, num(m)?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// The time of day that words mean: "15:00", "3pm", "3:30 pm", "noon".
pub fn natural_clock(text: &str) -> Option<Clock> {
    let text = text.trim().to_lowercase();
    if text == "noon" {
        return Some(12 * 60);
    }
    let half = [("am", 0), ("pm", 12)]
        .iter()
        .find_map(|(p, h)| text.strip_suffix(p).map(|t| (t.trim_end(), h * 60)));
    let Some((t, half)) = half else {
        return parse_clock(&text);
    };
    let c = parse_clock(t).or_else(|| parse_clock(&format!("{t}:00")))?;
    (60..13 * 60).contains(&c).then_some(c % (12 * 60) + half)
}

/// (year, month 1-12, day 1-31) of `day`.
pub fn civil(day: Day) -> (i64, u32, u32) {
    crate::edit_ops::civil_from_days(day)
}

/// The day of a date; none when there is no such date.
pub fn day_of(y: i64, m: u32, d: u32) -> Option<Day> {
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    let y0 = if m <= 2 { y - 1 } else { y };
    let era = y0.div_euclid(400);
    let yoe = y0.rem_euclid(400);
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

pub fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// 0 for Monday to 6 for Sunday.
pub fn weekday(day: Day) -> usize {
    (day + 3).rem_euclid(7) as usize // 1970-01-01 was a Thursday
}

/// The same day `n` months later, or the month's last when it has fewer
/// days.
pub fn add_months(day: Day, n: i64) -> Day {
    let (y, m, d) = civil(day);
    let (y, m) = shift_month(y, m, n);
    day_of(y, m, d.min(days_in_month(y, m))).unwrap_or(day)
}

/// The month `n` months after month `m` of year `y`.
pub fn shift_month(y: i64, m: u32, n: i64) -> (i64, u32) {
    let k = y * 12 + i64::from(m) - 1 + n;
    (k.div_euclid(12), k.rem_euclid(12) as u32 + 1)
}

pub fn iso(day: Day) -> String {
    let (y, m, d) = civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `2026-12-24`, and nothing else.
pub fn parse_iso(s: &str) -> Option<Day> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let t = s.get(r)?;
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    day_of(i64::from(num(0..4)?), num(5..7)?, num(8..10)?)
}

/// How a day reads next to `today`: "Today", "Tomorrow", "Fri 25 Dec",
/// "Fri 1 Jan 2027".
pub fn label(day: Day, today: Day) -> String {
    match day - today {
        0 => return crate::native_lang::ui("Today").into_owned(),
        1 => return crate::native_lang::ui("Tomorrow").into_owned(),
        -1 => return crate::native_lang::ui("Yesterday").into_owned(),
        _ => {}
    }
    let (y, m, d) = civil(day);
    let wd = &WEEKDAYS[weekday(day)][..3];
    let mon = &MONTHS[m as usize - 1][..3];
    if y == civil(today).0 {
        format!("{wd} {d} {mon}")
    } else {
        format!("{wd} {d} {mon} {y}")
    }
}

/// A weekday's name or its first letters ("mon", "thurs"), any case.
pub fn weekday_named(s: &str) -> Option<usize> {
    named(s, &WEEKDAYS, &["tues", "thur", "thurs"])
}

fn month_named(s: &str) -> Option<u32> {
    named(s, &MONTHS, &["sept"]).map(|i| i as u32 + 1)
}

fn named(s: &str, names: &[&str], short: &[&str]) -> Option<usize> {
    let s = s.trim_end_matches('.').to_lowercase();
    if s.len() < 3 {
        return None;
    }
    names.iter().position(|n| {
        let n = n.to_lowercase();
        n == s || n[..3] == s || (short.contains(&s.as_str()) && n.starts_with(&s))
    })
}

fn number(s: &str) -> Option<i64> {
    match s {
        "a" | "an" | "one" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        _ => s.parse().ok().filter(|n| (0..=9999).contains(n)),
    }
}

/// `n` days, weeks, months or years after `today`.
fn later(n: i64, unit: &str, today: Day) -> Option<Day> {
    Some(match unit {
        "d" | "day" | "days" => today + n,
        "w" | "week" | "weeks" => today + 7 * n,
        "m" | "month" | "months" => add_months(today, n),
        "y" | "year" | "years" => add_months(today, 12 * n),
        _ => return None,
    })
}

/// The day of a month and day without a year: this year's, or next year's
/// once it has passed.
fn coming(m: u32, d: u32, today: Day) -> Option<Day> {
    let y = civil(today).0;
    match day_of(y, m, d) {
        Some(day) if day >= today => Some(day),
        // (29 February: the next year that has one)
        _ => (1..=8).find_map(|k| day_of(y + k, m, d)),
    }
}

/// The day that words mean: an ISO date, "today", "tomorrow", "friday",
/// "next friday", "next week", "in 3 days", "+2w", "24 dec", "dec 24 2027",
/// "24.12.", "weekend", "end of month".
pub fn natural(text: &str, today: Day) -> Option<Day> {
    let text = text.trim().to_lowercase();
    if let Some(d) = parse_iso(&text) {
        return Some(d);
    }
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    let monday = today - weekday(today) as i64;
    match words.as_slice() {
        ["today" | "tonight"] => Some(today),
        ["tomorrow" | "tmr" | "tmrw"] => Some(today + 1),
        ["yesterday"] => Some(today - 1),
        ["weekend"] | ["this", "weekend"] => Some((monday + 5).max(today)),
        ["next", "week"] => Some(monday + 7),
        ["next", "month"] => {
            let (y, m, _) = civil(today);
            let (y, m) = shift_month(y, m, 1);
            day_of(y, m, 1)
        }
        ["next", "year"] => day_of(civil(today).0 + 1, 1, 1),
        ["eom"] | ["end", "of", "month"] => {
            let (y, m, _) = civil(today);
            day_of(y, m, days_in_month(y, m))
        }
        ["this", w] => weekday_named(w).map(|w| upcoming(w, today - 1)),
        // the one of next week
        ["next", w] => weekday_named(w).map(|w| monday + 7 + w as i64),
        ["in", n, unit] => later(number(n)?, unit, today),
        [w] => {
            if let Some(w) = weekday_named(w) {
                return Some(upcoming(w, today));
            }
            if let Some(rest) = w.strip_prefix('+') {
                let split = rest.find(|c: char| !c.is_ascii_digit())?;
                return later(number(&rest[..split])?, &rest[split..], today);
            }
            dotted(w, today)
        }
        [a, b] => match (month_named(a), month_named(b)) {
            (Some(m), None) => coming(m, ordinal(b)?, today),
            (None, Some(m)) => coming(m, ordinal(a)?, today),
            _ => None,
        },
        [a, b, y] => {
            let y: i64 = y.parse().ok().filter(|y| (1970..=9999).contains(y))?;
            match (month_named(a), month_named(b)) {
                (Some(m), None) => day_of(y, m, ordinal(b)?),
                (None, Some(m)) => day_of(y, m, ordinal(a)?),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The first `wd` after `after`.
fn upcoming(wd: usize, after: Day) -> Day {
    let gap = (wd as i64 - weekday(after) as i64).rem_euclid(7);
    after + if gap == 0 { 7 } else { gap }
}

/// "24", "24.", "1st", "2nd", "3rd", "4th".
pub fn ordinal(s: &str) -> Option<u32> {
    let digits = s.trim_end_matches(|c: char| !c.is_ascii_digit());
    let suffix = &s[digits.len()..];
    if !matches!(suffix, "" | "." | "st" | "nd" | "rd" | "th") {
        return None;
    }
    digits.parse().ok().filter(|d| (1..=31).contains(d))
}

/// `24.12.` and `24.12.2026`.
fn dotted(s: &str, today: Day) -> Option<Day> {
    let parts: Vec<&str> = s.split('.').collect();
    let digits = |p: &str| p.parse::<u32>().ok().filter(|_| !p.starts_with('+'));
    match parts.as_slice() {
        [d, m, ""] => coming(digits(m)?, digits(d)?, today)
            .filter(|_| (1..=12).contains(&digits(m).unwrap_or(0))),
        [d, m, y] if y.len() == 4 => day_of(i64::from(digits(y)?), digits(m)?, digits(d)?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Day {
        parse_iso(s).unwrap()
    }

    #[test]
    fn days_and_dates() {
        assert_eq!(d("1970-01-01"), 0);
        for day in (-200_000..200_000).step_by(97) {
            let (y, m, dd) = civil(day);
            assert_eq!(day_of(y, m, dd), Some(day));
        }
        assert_eq!(iso(d("2026-12-24")), "2026-12-24");
        assert_eq!(WEEKDAYS[weekday(d("2026-12-22"))], "Tuesday");
        for bad in [
            "2026-02-29",
            "2026-13-01",
            "2026-1-01",
            "2026-12-24x",
            "+026-12-24",
            "2026-12-é",
        ] {
            assert_eq!(parse_iso(bad), None, "{bad}");
        }
        assert_eq!(add_months(d("2027-01-31"), 1), d("2027-02-28"));
        assert_eq!(add_months(d("2026-12-31"), 2), d("2027-02-28"));
        assert_eq!(add_months(d("2026-01-15"), -1), d("2025-12-15"));
    }

    #[test]
    fn words_for_days() {
        let t = d("2026-12-22"); // a Tuesday
        for (s, want) in [
            ("today", "2026-12-22"),
            ("Tomorrow", "2026-12-23"),
            ("fri", "2026-12-25"),
            ("tuesday", "2026-12-29"),
            ("this tuesday", "2026-12-22"),
            ("next friday", "2027-01-01"),
            ("next week", "2026-12-28"),
            ("next month", "2027-01-01"),
            ("weekend", "2026-12-26"),
            ("in 3 days", "2026-12-25"),
            ("in two weeks", "2027-01-05"),
            ("+2w", "2027-01-05"),
            ("+1m", "2027-01-22"),
            ("24 dec", "2026-12-24"),
            ("Dec 24th", "2026-12-24"),
            ("Jan 5", "2027-01-05"),
            ("5 january 2028", "2028-01-05"),
            ("24.12.", "2026-12-24"),
            ("1.2.2027", "2027-02-01"),
            ("29 feb", "2028-02-29"),
            ("end of month", "2026-12-31"),
            ("2027-03-04", "2027-03-04"),
        ] {
            assert_eq!(natural(s, t).map(iso).as_deref(), Some(want), "{s}");
        }
        for s in [
            "", "soon", "in days", "32 dec", "may", "3.5", "1.13.", "next", "+w", "mo",
        ] {
            assert_eq!(natural(s, t), None, "{s}");
        }
    }

    #[test]
    fn words_for_times() {
        for (s, want) in [
            ("15:00", "15:00"),
            ("9:05", "09:05"),
            ("3pm", "15:00"),
            ("3:30 PM", "15:30"),
            ("12am", "00:00"),
            ("12:15pm", "12:15"),
            ("noon", "12:00"),
        ] {
            assert_eq!(
                natural_clock(s).map(clock_text).as_deref(),
                Some(want),
                "{s}"
            );
        }
        for s in [
            "", "15", "24:00", "9:5", "9:60", "13pm", "0am", "pm", "+9:00", "123:00", "am",
        ] {
            assert_eq!(natural_clock(s), None, "{s}");
        }
    }

    #[test]
    fn labels() {
        let t = d("2026-12-22");
        assert_eq!(label(t, t), "Today");
        assert_eq!(label(t - 1, t), "Yesterday");
        assert_eq!(label(d("2026-12-25"), t), "Fri 25 Dec");
        assert_eq!(label(d("2027-01-01"), t), "Fri 1 Jan 2027");
    }
}
