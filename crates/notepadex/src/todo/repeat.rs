//! How a task repeats: "every day", "every 2 weeks on Monday, Thursday",
//! "every month on the 15th", "every weekday when done"; the rules of
//! Obsidian's Tasks plugin, written the same way.

use super::date::{self, Day};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Day,
    /// Monday to Friday.
    Weekday,
    Week,
    Month,
    Year,
}

/// Which day of the week or month it falls on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    /// The same as the last time.
    Same,
    /// Weekdays: bit 0 is Monday.
    Weekdays(u8),
    /// A day of the month; 0 for its last.
    MonthDay(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub every: u32,
    pub unit: Unit,
    pub on: On,
    /// Counted from the day it was done rather than from its date.
    pub when_done: bool,
}

impl Rule {
    /// The whole of `text` as a rule.
    pub fn parse(text: &str) -> Option<Rule> {
        let words: Vec<&str> = text.split_whitespace().collect();
        Rule::parse_words(&words)
            .filter(|(_, used)| *used == words.len())
            .map(|(r, _)| r)
    }

    /// The longest rule `words` start with, and how many words it takes.
    pub fn parse_words(words: &[&str]) -> Option<(Rule, usize)> {
        let word = |i: usize| -> String {
            words
                .get(i)
                .map(|w| w.trim_end_matches([',', '.', ';', '!']).to_lowercase())
                .unwrap_or_default()
        };
        let mut rule = Rule {
            every: 1,
            unit: Unit::Day,
            on: On::Same,
            when_done: false,
        };
        let mut i;
        match word(0).as_str() {
            "daily" => i = 1,
            "weekly" => (rule.unit, i) = (Unit::Week, 1),
            "monthly" => (rule.unit, i) = (Unit::Month, 1),
            "yearly" => (rule.unit, i) = (Unit::Year, 1),
            "every" => {
                i = 1;
                if word(i) == "other" {
                    rule.every = 2;
                    i += 1;
                } else if let Ok(n) = word(i).parse::<u32>() {
                    if !(1..=999).contains(&n) {
                        return None;
                    }
                    rule.every = n;
                    i += 1;
                }
                match word(i).as_str() {
                    "day" | "days" => rule.unit = Unit::Day,
                    "weekday" | "weekdays" if rule.every == 1 => rule.unit = Unit::Weekday,
                    "week" | "weeks" => rule.unit = Unit::Week,
                    "month" | "months" => rule.unit = Unit::Month,
                    "year" | "years" => rule.unit = Unit::Year,
                    _ => {
                        // every monday, thursday
                        let (mask, used) = weekdays(words, i)?;
                        rule.unit = Unit::Week;
                        rule.on = On::Weekdays(mask);
                        i += used - 1;
                    }
                }
                i += 1;
            }
            _ => return None,
        }
        // "on ...", when what follows is a day
        if word(i) == "on" && rule.on == On::Same {
            match rule.unit {
                Unit::Week => {
                    if let Some((mask, used)) = weekdays(words, i + 1) {
                        rule.on = On::Weekdays(mask);
                        i += 1 + used;
                    }
                }
                Unit::Month => {
                    let j = i + 1 + usize::from(word(i + 1) == "the");
                    if word(j) == "last" {
                        rule.on = On::MonthDay(0);
                        i = j + 1 + usize::from(word(j + 1) == "day");
                    } else if let Some(d) = date::ordinal(&word(j)) {
                        rule.on = On::MonthDay(d);
                        i = j + 1;
                    }
                }
                _ => {}
            }
        }
        if word(i) == "when" && word(i + 1) == "done" {
            rule.when_done = true;
            i += 2;
        }
        Some((rule, i))
    }

    /// The first time after `day`.
    pub fn next(&self, day: Day) -> Day {
        let n = i64::from(self.every);
        match (self.unit, self.on) {
            (Unit::Day, _) => day + n,
            (Unit::Weekday, _) => match date::weekday(day) {
                4 => day + 3,
                5 => day + 2,
                _ => day + 1,
            },
            (Unit::Week, On::Weekdays(mask)) if mask != 0 => {
                let monday = day - date::weekday(day) as i64;
                let on = |d: Day| mask & (1 << date::weekday(d)) != 0;
                (day + 1..monday + 7)
                    .find(|&d| on(d))
                    .or_else(|| (monday + 7 * n..monday + 7 * n + 7).find(|&d| on(d)))
                    .unwrap_or(day + 7 * n)
            }
            (Unit::Week, _) => day + 7 * n,
            (Unit::Month, On::MonthDay(want)) => {
                let (y, m, _) = date::civil(day);
                let at = |months: i64| {
                    let (y, m) = date::shift_month(y, m, months);
                    let last = date::days_in_month(y, m);
                    let d = if want == 0 { last } else { want.min(last) };
                    date::day_of(y, m, d).unwrap_or(day)
                };
                if at(0) > day {
                    at(0)
                } else {
                    at(n)
                }
            }
            (Unit::Month, _) => date::add_months(day, n),
            (Unit::Year, _) => date::add_months(day, 12 * n),
        }
    }

    /// The first time on `day` or after it: for a rule without a date.
    pub fn first(&self, day: Day) -> Day {
        match (self.unit, self.on) {
            (Unit::Weekday, _) if date::weekday(day) > 4 => self.next(day),
            (Unit::Week, On::Weekdays(mask)) if mask != 0 => (day..day + 7)
                .find(|&d| mask & (1 << date::weekday(d)) != 0)
                .unwrap_or(day),
            // the first in the month's own count, whatever the interval
            (Unit::Month, On::MonthDay(_)) => Rule { every: 1, ..*self }.next(day - 1),
            _ => day,
        }
    }
}

/// The weekdays from word `at` ("mon, thu and sat"): their bits and how
/// many words they take.
fn weekdays(words: &[&str], at: usize) -> Option<(u8, usize)> {
    let mut mask = 0u8;
    let mut used = 0;
    let mut i = at;
    while let Some(w) = words.get(i) {
        let bare = w.trim_end_matches(',');
        if used > 0 && bare.eq_ignore_ascii_case("and") {
            i += 1;
            continue;
        }
        // "monday,thursday"
        let mut bits = 0u8;
        for part in bare.split(',') {
            match date::weekday_named(part) {
                Some(d) => bits |= 1 << d,
                None => {
                    bits = 0;
                    break;
                }
            }
        }
        if bits == 0 {
            break;
        }
        mask |= bits;
        i += 1;
        used = i - at;
    }
    (mask != 0).then_some((mask, used))
}

impl std::fmt::Display for Rule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (one, many) = match self.unit {
            Unit::Day => ("day", "days"),
            Unit::Weekday => ("weekday", "weekdays"),
            Unit::Week => ("week", "weeks"),
            Unit::Month => ("month", "months"),
            Unit::Year => ("year", "years"),
        };
        if self.every == 1 {
            write!(f, "every {one}")?;
        } else {
            write!(f, "every {} {many}", self.every)?;
        }
        match self.on {
            On::Same => {}
            On::Weekdays(mask) => {
                let names: Vec<&str> = (0..7)
                    .filter(|d| mask & (1 << d) != 0)
                    .map(|d| date::WEEKDAYS[d])
                    .collect();
                write!(f, " on {}", names.join(", "))?;
            }
            On::MonthDay(0) => write!(f, " on the last")?,
            On::MonthDay(d) => {
                let suffix = match d {
                    1 | 21 | 31 => "st",
                    2 | 22 => "nd",
                    3 | 23 => "rd",
                    _ => "th",
                };
                write!(f, " on the {d}{suffix}")?;
            }
        }
        if self.when_done {
            write!(f, " when done")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::date::{iso, parse_iso};
    use super::*;

    #[test]
    fn rules_read_and_written() {
        for (s, want) in [
            ("every day", "every day"),
            ("every 3 days when done", "every 3 days when done"),
            ("every weekday", "every weekday"),
            ("every week", "every week"),
            ("every other week", "every 2 weeks"),
            (
                "every 2 weeks on mon, Thursday",
                "every 2 weeks on Monday, Thursday",
            ),
            ("every monday", "every week on Monday"),
            ("every mon and thu", "every week on Monday, Thursday"),
            ("every month on the 15th", "every month on the 15th"),
            ("every month on the last", "every month on the last"),
            (
                "every 3 months on the 1st when done",
                "every 3 months on the 1st when done",
            ),
            ("Every Year", "every year"),
            ("weekly", "every week"),
        ] {
            let r = Rule::parse(s).unwrap_or_else(|| panic!("{s}"));
            assert_eq!(r.to_string(), want);
            assert_eq!(Rule::parse(want), Some(r));
        }
        for s in [
            "",
            "every",
            "every 0 days",
            "every blue moon",
            "each day",
            "every day on monday",
        ] {
            assert_eq!(Rule::parse(s), None, "{s}");
        }
        let (r, used) = Rule::parse_words(&["every", "week", "call", "Mia"]).unwrap();
        assert_eq!((r.unit, used), (Unit::Week, 2));
        let (_, used) = Rule::parse_words(&["every", "week", "on", "budget"]).unwrap();
        assert_eq!(used, 2);
    }

    #[test]
    fn next_times() {
        for (rule, from, want) in [
            ("every day", "2026-12-31", "2027-01-01"),
            ("every weekday", "2026-12-25", "2026-12-28"),
            ("every weekday", "2026-12-26", "2026-12-28"),
            ("every week", "2026-12-22", "2026-12-29"),
            ("every week on Monday, Thursday", "2026-12-21", "2026-12-24"),
            (
                "every 2 weeks on Monday, Thursday",
                "2026-12-24",
                "2027-01-04",
            ),
            ("every month", "2027-01-31", "2027-02-28"),
            ("every month on the 31st", "2027-02-28", "2027-03-31"),
            ("every month on the last", "2027-01-31", "2027-02-28"),
            ("every month on the 15th", "2026-12-10", "2026-12-15"),
            ("every year", "2028-02-29", "2029-02-28"),
        ] {
            let r = Rule::parse(rule).unwrap();
            assert_eq!(iso(r.next(parse_iso(from).unwrap())), want, "{rule} {from}");
        }
        let t = parse_iso("2026-12-22").unwrap();
        assert_eq!(
            iso(Rule::parse("every friday").unwrap().first(t)),
            "2026-12-25"
        );
        assert_eq!(
            iso(Rule::parse("every tuesday").unwrap().first(t)),
            "2026-12-22"
        );
        assert_eq!(
            iso(Rule::parse("every month on the 1st").unwrap().first(t)),
            "2027-01-01"
        );
    }
}
