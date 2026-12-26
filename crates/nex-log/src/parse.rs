//! The level and the time stamp of a log line.
//!
//! Times are microseconds since 1970 in UTC. A stamp without a time zone is
//! taken as local time; one without a year or a date takes it from the day
//! the file was last written.

/// How severe a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Level {
    /// No level found.
    None = 0,
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl Level {
    pub const ALL: [Level; 7] = [
        Level::Fatal,
        Level::Error,
        Level::Warn,
        Level::Info,
        Level::Debug,
        Level::Trace,
        Level::None,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Level::None => "Other",
            Level::Trace => "Trace",
            Level::Debug => "Debug",
            Level::Info => "Info",
            Level::Warn => "Warning",
            Level::Error => "Error",
            Level::Fatal => "Fatal",
        }
    }

    /// The level a word names, in any case.
    fn of_word(word: &str) -> Option<Level> {
        const WORDS: &[(&str, Level)] = &[
            ("trace", Level::Trace),
            ("trc", Level::Trace),
            ("verbose", Level::Trace),
            ("vrb", Level::Trace),
            ("finest", Level::Trace),
            ("finer", Level::Trace),
            ("debug", Level::Debug),
            ("dbg", Level::Debug),
            ("fine", Level::Debug),
            ("info", Level::Info),
            ("inf", Level::Info),
            ("information", Level::Info),
            ("informational", Level::Info),
            ("notice", Level::Info),
            ("warn", Level::Warn),
            ("wrn", Level::Warn),
            ("warning", Level::Warn),
            ("error", Level::Error),
            ("err", Level::Error),
            ("eror", Level::Error),
            ("severe", Level::Error),
            ("fatal", Level::Fatal),
            ("ftl", Level::Fatal),
            ("critical", Level::Fatal),
            ("crit", Level::Fatal),
            ("crt", Level::Fatal),
            ("alert", Level::Fatal),
            ("emerg", Level::Fatal),
            ("emergency", Level::Fatal),
            ("panic", Level::Fatal),
        ];
        if !(3..=13).contains(&word.len()) {
            return None;
        }
        WORDS
            .iter()
            .find(|(w, _)| w.eq_ignore_ascii_case(word))
            .map(|(_, l)| *l)
    }

    fn of_letter(letter: u8) -> Option<Level> {
        Some(match letter {
            b'V' | b'T' => Level::Trace,
            b'D' => Level::Debug,
            b'I' => Level::Info,
            b'W' => Level::Warn,
            b'E' => Level::Error,
            b'F' | b'C' => Level::Fatal,
            _ => return None,
        })
    }

    /// pino and bunyan: "level":30.
    fn of_number(n: u32) -> Option<Level> {
        Some(match n {
            10..=19 => Level::Trace,
            20..=29 => Level::Debug,
            30..=39 => Level::Info,
            40..=49 => Level::Warn,
            50..=59 => Level::Error,
            60..=69 => Level::Fatal,
            _ => return None,
        })
    }
}

/// The part of a line a level or time stamp is looked for in, in bytes.
const HEAD: usize = 240;

/// The start of `line`, cut at a character.
fn head(line: &str, max: usize) -> &str {
    if line.len() <= max {
        return line;
    }
    let mut end = max;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

/// The value of the JSON (or `key=value`) field `key`, without its quotes.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let b = line.as_bytes();
    let mut from = 0;
    while let Some(at) = line[from..].find(key).map(|i| i + from) {
        let end = at + key.len();
        from = end;
        let quoted = at > 0 && b[at - 1] == b'"' && b.get(end) == Some(&b'"');
        let bare = at == 0 || matches!(b[at - 1], b' ' | b'\t' | b',' | b'{' | b'[');
        let mut i = if quoted { end + 1 } else { end };
        while quoted && b.get(i) == Some(&b' ') {
            i += 1;
        }
        let sep = b.get(i).copied();
        if !(quoted && sep == Some(b':') || bare && sep == Some(b'=')) {
            continue;
        }
        i += 1;
        while b.get(i) == Some(&b' ') {
            i += 1;
        }
        let rest = &line[i..];
        return Some(match rest.strip_prefix('"') {
            Some(r) => &r[..r.find('"').unwrap_or(r.len())],
            None => &rest[..rest.find([' ', ',', '}', ']', '\t']).unwrap_or(rest.len())],
        });
    }
    None
}

fn is_json(line: &str) -> bool {
    line.trim_start().starts_with('{')
}

/// The level a line states, if it does.
pub fn level(line: &str) -> Level {
    if is_json(line) {
        for key in ["level", "severity", "lvl", "loglevel", "levelname", "@l"] {
            if let Some(v) = field(line, key) {
                if let Some(l) = Level::of_word(v)
                    .or_else(|| v.parse().ok().and_then(Level::of_number))
                    .or_else(|| match v.as_bytes() {
                        [c] => Level::of_letter(c.to_ascii_uppercase()),
                        _ => None,
                    })
                {
                    return l;
                }
            }
        }
        return Level::None;
    }
    let text = head(line, HEAD);
    let b = text.as_bytes();
    // glog and klog: I1222 15:59:36.123456
    if b.len() > 6 && b[1..5].iter().all(u8::is_ascii_digit) && b[5] == b' ' {
        if let Some(l) = Level::of_letter(b[0]) {
            return l;
        }
    }
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_alphabetic() {
            // the status of a web server's access log: "GET / HTTP/1.1" 503
            if b[i] == b'"' && b.get(i + 1) == Some(&b' ') {
                if let Some(l) = access_status(&text[..i], &b[i + 2..]) {
                    return l;
                }
            }
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
        }
        let word = &text[start..i];
        let before = start.checked_sub(1).map(|p| b[p]);
        let after = b.get(i).copied();
        // part of a longer name: my-error.log, /error/404
        // (but "[Server thread/INFO]" and "production.ERROR:")
        let ends_tag =
            matches!(after, Some(b']' | b':')) && word.bytes().all(|c| c.is_ascii_uppercase());
        if matches!(before, Some(b'/' | b'\\' | b'.' | b'-' | b'_')) && !ends_tag
            || matches!(after, Some(b'/' | b'\\' | b'-'))
            || after == Some(b'.') && b.get(i + 1).is_some_and(u8::is_ascii_alphanumeric)
        {
            continue;
        }
        if word.len() == 1 {
            // logcat: "12-22 15:59:36.123  1000  1000 E Tag: ", "E/Tag"
            // and "[E]", but not a letter in a sentence
            let boxed = before == Some(b'[') && after == Some(b']')
                || before == Some(b'|') && after == Some(b'|');
            let logcat = before == Some(b' ')
                && after == Some(b' ')
                && start >= 18
                && b[start - 2].is_ascii_digit()
                && b[0].is_ascii_digit();
            if boxed || logcat {
                if let Some(l) = Level::of_letter(b[start]) {
                    return l;
                }
            }
            continue;
        }
        // PostgreSQL
        if word == "LOG" && after == Some(b':') {
            return Level::Info;
        }
        if let Some(l) = Level::of_word(word) {
            let upper = word.bytes().all(|c| c.is_ascii_uppercase());
            let marked = matches!(before, Some(b'[' | b'(' | b'<' | b'|' | b'=' | b'"'))
                && matches!(
                    after,
                    Some(b']' | b')' | b'>' | b'|' | b' ' | b'"' | b':') | None
                );
            // "error: ", and Apache's "[core:error]"
            let labelled = after == Some(b':') || before == Some(b':') && after == Some(b']');
            // aligned columns: "2026-12-22 15:59:36 info  message"
            let column = before == Some(b' ')
                && start >= 2
                && (b[start - 2].is_ascii_digit() || matches!(b[start - 2], b']' | b'Z'))
                && b[..start].iter().filter(|c| c.is_ascii_digit()).count() >= 6
                && matches!(after, Some(b' ' | b'\t'));
            // "Fine" and "Alert" are words of sentences
            if upper || marked || labelled || column {
                return l;
            }
        }
    }
    let t = text.trim_start();
    if t.starts_with("Traceback (most recent call last)")
        || t.starts_with("Exception in thread")
        || t.starts_with("Unhandled exception")
    {
        return Level::Error;
    }
    Level::None
}

/// The level of an access log's status code, which follows the request.
fn access_status(request: &str, rest: &[u8]) -> Option<Level> {
    if rest.len() < 3
        || !rest[..3].iter().all(u8::is_ascii_digit)
        || rest.get(3).is_some_and(|c| *c != b' ')
        || !request.contains(" HTTP/")
    {
        return None;
    }
    match rest[0] {
        b'5' => Some(Level::Error),
        b'4' => Some(Level::Warn),
        b'1'..=b'3' => Some(Level::Info),
        _ => None,
    }
}

// ----- time stamps -------------------------------------------------------------

pub const SECOND: i64 = 1_000_000;
pub const DAY: i64 = 86_400 * SECOND;

/// Days since 1970-01-01 of a date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as i64 + 2) / 5 + d as i64 - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The date of a day since 1970-01-01: year, month, day.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// `2026-12-22 15:59:36.123` of a local time in microseconds.
pub fn format_time(local: i64) -> String {
    let (y, m, d) = civil_from_days(local.div_euclid(DAY));
    format!("{y:04}-{m:02}-{d:02} {}", format_clock(local))
}

/// `15:59:36`, with milliseconds when there are some.
pub fn format_clock(local: i64) -> String {
    let t = local.rem_euclid(DAY);
    let s = t / SECOND;
    let ms = t % SECOND / 1000;
    let mut out = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if ms != 0 {
        out.push_str(&format!(".{ms:03}"));
    }
    out
}

/// A time stamp as it is written.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stamp {
    date: Date,
    /// Microseconds of the day.
    clock: i64,
    /// Seconds east of UTC, when the stamp says.
    zone: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Date {
    Full(i64, u32, u32),
    /// Without a year (syslog, logcat, glog).
    MonthDay(u32, u32),
    /// A time of day alone.
    None,
}

/// Reads bytes one after the other.
#[derive(Clone, Copy)]
struct Cursor<'a> {
    b: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        (self.peek() == Some(c)).then(|| self.i += 1)
    }

    fn one_of(&mut self, set: &[u8]) -> Option<u8> {
        let c = self.peek().filter(|c| set.contains(c))?;
        self.i += 1;
        Some(c)
    }

    /// A number of `min` to `max` digits.
    fn num(&mut self, min: usize, max: usize) -> Option<i64> {
        let start = self.i;
        let mut n = 0i64;
        while self.i - start < max {
            let Some(c) = self.peek().filter(u8::is_ascii_digit) else {
                break;
            };
            n = n.saturating_mul(10).saturating_add((c - b'0') as i64);
            self.i += 1;
        }
        (self.i - start >= min).then_some(n)
    }

    /// Jan to Dec, or the full name.
    fn month(&mut self) -> Option<u32> {
        const NAMES: [&[u8; 3]; 12] = [
            b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov",
            b"dec",
        ];
        let w = self.b.get(self.i..self.i + 3)?;
        let m = NAMES.iter().position(|n| w.eq_ignore_ascii_case(*n))?;
        self.i += 3;
        Some(m as u32 + 1)
    }

    /// `15:59:36.123`, `15:59` and `155936` (when `compact`), in
    /// microseconds of the day.
    fn clock(&mut self, compact: bool, seconds: bool) -> Option<i64> {
        let h = self.num(if compact { 2 } else { 1 }, 2)?;
        if !compact {
            self.eat(b':')?;
        }
        let m = self.num(2, 2)?;
        let mut s = 0;
        let mut micros = 0;
        let has = if compact {
            self.peek().is_some_and(|c| c.is_ascii_digit())
        } else {
            self.peek() == Some(b':')
        };
        if has {
            if !compact {
                self.i += 1;
            }
            s = self.num(2, 2)?;
            // a fraction: .123, ,123 (Java, Python)
            if matches!(self.peek(), Some(b'.' | b','))
                && self.b.get(self.i + 1).is_some_and(u8::is_ascii_digit)
            {
                self.i += 1;
                let mut scale = SECOND / 10;
                while let Some(c) = self.peek().filter(u8::is_ascii_digit) {
                    micros += (c - b'0') as i64 * scale;
                    scale /= 10;
                    self.i += 1;
                }
            }
        } else if seconds {
            return None;
        }
        // not part of a longer number
        if self.peek().is_some_and(|c| c.is_ascii_digit()) || h > 24 || m > 59 || s > 60 {
            return None;
        }
        let mut h = h;
        let mut ampm = *self;
        if ampm.peek() == Some(b' ') {
            ampm.i += 1;
        }
        if let Some(c) = ampm.one_of(b"AaPp") {
            let end = ampm.b.get(ampm.i + 1).copied();
            if ampm.one_of(b"Mm").is_some() && !end.is_some_and(|c| c.is_ascii_alphanumeric()) {
                h = h % 12 + if c.eq_ignore_ascii_case(&b'p') { 12 } else { 0 };
                *self = ampm;
            }
        }
        Some(((h * 60 + m) * 60 + s) * SECOND + micros)
    }

    /// `Z`, `+01:00`, ` +0100` or ` UTC` after a time.
    fn zone(&mut self) -> Option<i64> {
        let mut c = *self;
        if c.eat(b'Z').is_some() {
            *self = c;
            return Some(0);
        }
        let space = c.eat(b' ').is_some();
        if space && (c.b[c.i..].starts_with(b"UTC") || c.b[c.i..].starts_with(b"GMT")) {
            c.i += 3;
            *self = c;
            return Some(0);
        }
        let sign = match c.one_of(b"+-")? {
            b'-' => -1,
            _ => 1,
        };
        let h = c.num(2, 2)?;
        let colon = c.eat(b':').is_some();
        let m = match c.num(2, 2) {
            Some(m) => m,
            None if colon || space => return None,
            None => 0,
        };
        if h > 14 || m > 59 || c.peek().is_some_and(|c| c.is_ascii_digit()) {
            return None;
        }
        *self = c;
        Some(sign * (h * 60 + m) * 60)
    }
}

fn date(y: i64, m: i64, d: i64) -> Option<Date> {
    let ok = (1970..=2200).contains(&y)
        && (1..=12).contains(&m)
        && d >= 1
        && d <= days_in_month(y, m as u32) as i64;
    ok.then_some(Date::Full(y, m as u32, d as u32))
}

fn month_day(m: i64, d: i64) -> Option<Date> {
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then_some(Date::MonthDay(m as u32, d as u32))
}

/// `2026-12-22T15:59:36`, `2026/12/22 15:59:36`, `20261222T155936`.
fn year_first(b: &[u8], at: usize) -> Option<Stamp> {
    let mut c = Cursor { b, i: at };
    let y = c.num(4, 4)?;
    let sep = c.one_of(b"-/.");
    let m = c.num(if sep.is_some() { 1 } else { 2 }, 2)?;
    if let Some(s) = sep {
        c.eat(s)?;
    }
    let d = c.num(if sep.is_some() { 1 } else { 2 }, 2)?;
    let date = date(y, m, d)?;
    let between = c.one_of(b"T t-_:")?;
    if between == b' ' {
        while c.eat(b' ').is_some() {}
    }
    let compact = c.b.get(c.i + 2).is_some_and(u8::is_ascii_digit);
    let clock = c.clock(compact, false)?;
    Some(Stamp {
        date,
        clock,
        zone: c.zone(),
    })
}

/// `22/Dec/2026:15:59:36 +0100`, `22-Dec-2026 15:59:36`, `22 Dec 2026
/// 15:59:36`, `22.12.2026 15:59:36`, `12/22/2026 3:59:36 PM`, and
/// `12-22 15:59:36.123` (logcat).
fn day_first(b: &[u8], at: usize, day_month: &mut bool) -> Option<Stamp> {
    let mut c = Cursor { b, i: at };
    let first = c.num(1, 2)?;
    let sep = c.one_of(b"/-. ")?;
    let mut named = c;
    if let Some(m) = named.month() {
        named.eat(sep)?;
        let y = named.num(4, 4)?;
        let date = date(y, m as i64, first)?;
        named.one_of(b": ")?;
        let clock = named.clock(false, false)?;
        return Some(Stamp {
            date,
            clock,
            zone: named.zone(),
        });
    }
    if sep == b' ' {
        return None;
    }
    let second = c.num(1, 2)?;
    if c.eat(sep).is_none() {
        // logcat has no year
        if sep != b'-' {
            return None;
        }
        c.eat(b' ')?;
        let date = month_day(first, second)?;
        let clock = c.clock(false, true)?;
        return Some(Stamp {
            date,
            clock,
            zone: None,
        });
    }
    let y = c.num(4, 4)?;
    // 22.12.2026 has the day first; 12/22/2026 the month, unless a date of
    // this log cannot be read so
    let day_is_first = match sep {
        b'/' | b'-' => {
            if first > 12 {
                *day_month = true;
            }
            *day_month && second <= 12
        }
        _ => true,
    };
    let date = if day_is_first {
        date(y, second, first)?
    } else {
        date(y, first, second)?
    };
    c.eat(b',');
    c.one_of(b" T:")?;
    let clock = c.clock(false, false)?;
    Some(Stamp {
        date,
        clock,
        zone: c.zone(),
    })
}

/// `Dec 22 15:59:36`, `Dec 22 2026 15:59:36`, `Dec 22, 2026 3:59:36 PM`,
/// `Tue Dec 22 15:59:36.123 2026`.
fn month_first(b: &[u8], at: usize) -> Option<Stamp> {
    let mut c = Cursor { b, i: at };
    let m = c.month()?;
    c.eat(b' ')?;
    c.eat(b' ');
    let d = c.num(1, 2)?;
    c.eat(b',');
    c.eat(b' ')?;
    let mut with_year = c;
    if let Some(y) = with_year.num(4, 4) {
        with_year.eat(b',');
        if with_year.eat(b' ').is_some() {
            let clock = with_year.clock(false, false)?;
            return Some(Stamp {
                date: date(y, m as i64, d)?,
                clock,
                zone: with_year.zone(),
            });
        }
    }
    let clock = c.clock(false, true)?;
    let mut after = c;
    let full = after
        .eat(b' ')
        .and_then(|_| after.num(4, 4))
        .filter(|_| !after.peek().is_some_and(|c| c.is_ascii_alphanumeric()))
        .and_then(|y| date(y, m as i64, d));
    Some(Stamp {
        date: match full {
            Some(d) => d,
            None => month_day(m as i64, d)?,
        },
        clock,
        zone: c.zone(),
    })
}

/// Seconds or milliseconds since 1970: `1766419176`, `1766419176123`,
/// `1766419176.123`.
fn epoch(b: &[u8], at: usize) -> Option<i64> {
    let mut c = Cursor { b, i: at };
    let n = c.num(10, 19)?;
    let micros = match c.i - at {
        10 => {
            let mut t = n * SECOND;
            if c.eat(b'.').is_some() {
                let mut scale = SECOND / 10;
                while let Some(d) = c.peek().filter(u8::is_ascii_digit) {
                    t += (d - b'0') as i64 * scale;
                    scale /= 10;
                    c.i += 1;
                }
            }
            t
        }
        13 => n * 1000,
        16 => n,
        19 => n / 1000,
        _ => return None,
    };
    let plausible = (days_from_civil(2000, 1, 1) * DAY..days_from_civil(2100, 1, 1) * DAY)
        .contains(&micros)
        && !c.peek().is_some_and(|c| c.is_ascii_alphanumeric());
    plausible.then_some(micros)
}

/// Finds the time stamps of one log's lines, in their order: what a line
/// leaves out (its year, its date) follows from the lines before it.
#[derive(Debug, Clone)]
pub struct Parser {
    /// The day the file was last written, in local days since 1970.
    today: i64,
    /// The local time zone, in seconds east of UTC.
    zone: i64,
    /// Dates with slashes have the day first.
    day_month: bool,
    /// Where the last line had its stamp: looked at first.
    last_at: usize,
    /// Times without a date: the time of day of the line before, and the
    /// midnights passed so far.
    last_clock: Option<i64>,
    midnights: i64,
}

impl Parser {
    /// For a file last written at `modified` (seconds since 1970), in a
    /// local time zone `zone` seconds east of UTC.
    pub fn new(modified: i64, zone: i64) -> Parser {
        Parser {
            today: (modified + zone).div_euclid(86_400),
            zone,
            day_month: false,
            last_at: 0,
            last_clock: None,
            midnights: 0,
        }
    }

    /// The midnights passed in lines that have a time but no date. The
    /// last of them is on the day the file was written, so after reading a
    /// whole file its lines are this many days earlier than parsed (see
    /// [`Parser::settle`]).
    pub fn midnights(&self) -> i64 {
        self.midnights
    }

    /// The file was read up to its end: lines from now on are of the day
    /// it was last written, or later. Returns what to add to the times
    /// without a date found so far.
    pub fn settle(&mut self) -> i64 {
        let back = -self.midnights * DAY;
        self.today -= self.midnights;
        back
    }

    /// The time stamp of `line`, and whether it had a date.
    pub fn time(&mut self, line: &str) -> Option<(i64, bool)> {
        if is_json(line) {
            for key in ["time", "timestamp", "ts", "@timestamp", "@t", "date", "t"] {
                let Some(v) = field(line, key) else { continue };
                let b = v.as_bytes();
                if let Some(t) = epoch(b, 0) {
                    return Some((t, true));
                }
                if let Some(s) = self.stamp(b, 0) {
                    return Some(self.resolve(s));
                }
            }
            return None;
        }
        let text = head(line, 120);
        let b = text.as_bytes();
        // where the line before had it
        if self.last_at < b.len() && starts_here(b, self.last_at) {
            if let Some(t) = self.at(b, self.last_at) {
                return Some(t);
            }
        }
        for i in 0..b.len() {
            if i != self.last_at && starts_here(b, i) {
                if let Some(t) = self.at(b, i) {
                    self.last_at = i;
                    return Some(t);
                }
            }
        }
        None
    }

    fn at(&mut self, b: &[u8], i: usize) -> Option<(i64, bool)> {
        // a number alone counts as a time only where a stamp belongs
        let epoch_place = i == 0 || i == 1 && b[0] == b'[' || i > 2 && b[i - 1] == b'=';
        if epoch_place {
            if let Some(t) = epoch(b, i) {
                return Some((t, true));
            }
        }
        self.stamp(b, i).map(|s| self.resolve(s))
    }

    fn stamp(&mut self, b: &[u8], i: usize) -> Option<Stamp> {
        let c = *b.get(i)?;
        if c.is_ascii_alphabetic() {
            // glog: I1222 15:59:36.123456
            if i == 0 && b.get(1).is_some_and(u8::is_ascii_digit) {
                let mut c = Cursor { b, i: 1 };
                let m = c.num(2, 2)?;
                let d = c.num(2, 2)?;
                c.eat(b' ')?;
                return Some(Stamp {
                    date: month_day(m, d)?,
                    clock: c.clock(false, true)?,
                    zone: None,
                });
            }
            return month_first(b, i);
        }
        if !c.is_ascii_digit() {
            return None;
        }
        year_first(b, i)
            .or_else(|| day_first(b, i, &mut self.day_month))
            .or_else(|| {
                // a time alone, near the start of the line
                if i > 12 {
                    return None;
                }
                let mut c = Cursor { b, i };
                c.num(2, 2)?;
                c.i = i;
                let clock = c.clock(false, true)?;
                Some(Stamp {
                    date: Date::None,
                    clock,
                    zone: None,
                })
            })
    }

    /// The moment of a stamp, in UTC, and whether it had a date.
    fn resolve(&mut self, s: Stamp) -> (i64, bool) {
        let (day, dated) = match s.date {
            Date::Full(y, m, d) => (days_from_civil(y, m, d), true),
            Date::MonthDay(m, d) => {
                // the year of the file, or the one before for a date that
                // would be after it was written (a day is left for clocks
                // that differ)
                let (y, _, _) = civil_from_days(self.today);
                let mut day = days_from_civil(y, m, d);
                if day > self.today + 1 {
                    // (after New Year a followed log may reach the next day)
                    day = days_from_civil(y - 1, m, d);
                } else if self.today - day > 330 {
                    day = days_from_civil(y + 1, m, d);
                }
                // a log that is followed for long moves on
                self.today = self.today.max(day);
                (day, true)
            }
            Date::None => {
                if let Some(last) = self.last_clock {
                    if last - s.clock > DAY / 2 {
                        self.midnights += 1;
                    }
                }
                self.last_clock = Some(s.clock);
                (self.today + self.midnights, false)
            }
        };
        let zone = s.zone.unwrap_or(self.zone);
        (day * DAY + s.clock - zone * SECOND, dated)
    }
}

/// Whether a stamp can start at byte `i`: not inside a word or a number.
fn starts_here(b: &[u8], i: usize) -> bool {
    let c = b[i];
    if !(c.is_ascii_digit() || c.is_ascii_uppercase()) {
        return false;
    }
    match i.checked_sub(1).map(|p| b[p]) {
        None => true,
        Some(p) => !p.is_ascii_alphanumeric() && !matches!(p, b'.' | b':' | b'-' | b'/' | b'_'),
    }
}

/// What "Go to time" was given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Goto {
    /// A moment, in UTC microseconds.
    Time(i64),
    /// A time of day (microseconds), on the day being looked at.
    Clock(i64),
    /// Later or earlier than the current line, in microseconds.
    Relative(i64),
    /// A line number, from 1.
    Line(usize),
}

/// A length of time such as `90s`, `5m`, `1h30m`, `2d` or `250ms`, in
/// microseconds; a number alone is minutes.
pub fn parse_duration(text: &str) -> Option<i64> {
    let t = text.trim();
    if let Ok(n) = t.parse::<u32>() {
        return Some(n as i64 * 60 * SECOND);
    }
    let mut total = 0i64;
    let mut rest = t;
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let n: f64 = rest[..digits].parse().ok()?;
        rest = rest[digits..].trim_start();
        let unit_len = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let unit = match &rest[..unit_len] {
            "ms" => SECOND / 1000,
            "s" | "sec" | "second" | "seconds" => SECOND,
            "m" | "min" | "minute" | "minutes" => 60 * SECOND,
            "h" | "hour" | "hours" => 3600 * SECOND,
            "d" | "day" | "days" => DAY,
            _ => return None,
        };
        let part = n * unit as f64;
        if !(0.0..1e17).contains(&part) {
            return None;
        }
        total = total.checked_add(part as i64)?;
        rest = rest[unit_len..].trim_start();
    }
    (!t.is_empty()).then_some(total)
}

/// Reads what was typed in "Go to": `15:30`, `15:30:05.250`, a date, a date
/// and time in any form the logs have, `+5m`, `-1h`, or a line number.
pub fn parse_goto(text: &str, zone: i64) -> Option<Goto> {
    let t = text.trim();
    if let Some(r) = t.strip_prefix('+') {
        return parse_duration(r).map(Goto::Relative);
    }
    if let Some(r) = t.strip_prefix('-') {
        return parse_duration(r).map(|d| Goto::Relative(-d));
    }
    if t.len() < 10 {
        if let Ok(n) = t.parse::<usize>() {
            return Some(Goto::Line(n));
        }
    }
    let b = t.as_bytes();
    if let Some(m) = epoch(b, 0) {
        return Some(Goto::Time(m));
    }
    let mut c = Cursor { b, i: 0 };
    if let Some(clock) = c.clock(false, false).filter(|_| c.i == b.len()) {
        return Some(Goto::Clock(clock));
    }
    // a date alone is its midnight
    let whole = format!("{t} 00:00:00");
    let mut day_month = false;
    let s = [t, whole.as_str()].into_iter().find_map(|t| {
        let b = t.as_bytes();
        year_first(b, 0)
            .or_else(|| day_first(b, 0, &mut day_month))
            .or_else(|| month_first(b, 0))
    })?;
    let Date::Full(y, m, d) = s.date else {
        return None;
    };
    Some(Goto::Time(
        days_from_civil(y, m, d) * DAY + s.clock - s.zone.unwrap_or(zone) * SECOND,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-22 in UTC.
    fn today() -> i64 {
        days_from_civil(2026, 12, 22)
    }

    fn at(h: i64, m: i64, s: i64, us: i64) -> i64 {
        today() * DAY + ((h * 60 + m) * 60 + s) * SECOND + us
    }

    fn time(line: &str) -> Option<i64> {
        Parser::new(today() * 86_400 + 80_000, 0)
            .time(line)
            .map(|t| t.0)
    }

    #[test]
    fn dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(today()), (2026, 12, 22));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(format_time(at(5, 6, 7, 89_000)), "2026-12-22 05:06:07.089");
        assert_eq!(format_clock(at(5, 6, 7, 0)), "05:06:07");
    }

    #[test]
    fn time_stamps_of_common_loggers() {
        let t = at(15, 59, 36, 0);
        let ms = at(15, 59, 36, 123_000);
        for (line, want) in [
            ("2026-12-22 15:59:36,123 [main] INFO a.B - x", ms),
            ("2026-12-22T15:59:36.123Z INFO x", ms),
            ("2026-12-22T16:59:36.123+01:00 INFO x", ms),
            ("2026-12-22 10:59:36.123 -0500 x", ms),
            ("[2026-12-22 15:59:36] production.ERROR: x", t),
            ("2026/12/22 15:59:36 [error] 12#12: *1 open()", t),
            ("20261222T155936Z x", t),
            ("20261222 155936 x", t),
            ("INFO 2026-12-22 15:59:36,123 x", ms),
            ("level=info ts=2026-12-22T15:59:36.123Z msg=x", ms),
            (
                "1.2.3.4 - - [22/Dec/2026:15:59:36 +0000] \"GET / HTTP/1.1\" 200 5",
                t,
            ),
            ("22-Dec-2026 15:59:36.123 INFO [main] Catalina", ms),
            ("22.12.2026 15:59:36 Start", t),
            ("12/22/2026 3:59:36 PM x", t),
            ("Dec 22 15:59:36 host sshd[1]: x", t),
            ("[Tue Dec 22 15:59:36.123000 2026] [core:error] x", ms),
            ("Dec 22, 2026 3:59:36 PM org.apache.X run", t),
            ("I1222 15:59:36.123000    1 main.go:1] x", ms),
            ("12-22 15:59:36.123  1000  1000 E Tag: x", ms),
            ("15:59:36.123 [main] DEBUG x", ms),
            ("[15:59:36] [Server thread/INFO]: x", t),
            ("1797955176 x", 1_797_955_176 * SECOND),
            ("1797955176.123 x", 1_797_955_176 * SECOND + 123_000),
            (
                "{\"level\":30,\"time\":1797955176123,\"msg\":\"x\"}",
                1_797_955_176_123_000,
            ),
            (
                "{\"msg\":\"x\",\"timestamp\":\"2026-12-22T15:59:36.123Z\"}",
                ms,
            ),
        ] {
            assert_eq!(time(line), Some(want), "{line}");
        }
        for line in [
            "",
            "    at com.example.Main(Main.java:12)",
            "Caused by: java.lang.Error: 12:30",
            "version 10.11.12.13 of 2026-13-45 00:00:00",
            "1797955176345678901234 x",
            "order 1797955176 shipped",
        ] {
            assert_eq!(time(line), None, "{line}");
        }
    }

    #[test]
    fn local_times_and_zones() {
        // one hour east: 15:59 there is 14:59 UTC, a stated zone wins
        let mut p = Parser::new(today() * 86_400, 3600);
        assert_eq!(
            p.time("2026-12-22 15:59:36 x"),
            Some((at(14, 59, 36, 0), true))
        );
        assert_eq!(
            p.time("2026-12-22T15:59:36Z x"),
            Some((at(15, 59, 36, 0), true))
        );
    }

    #[test]
    fn a_date_that_must_have_the_day_first_changes_the_next_ones() {
        let mut p = Parser::new(today() * 86_400, 0);
        let day = |t: Option<(i64, bool)>| civil_from_days(t.unwrap().0.div_euclid(DAY));
        assert_eq!(day(p.time("03/04/2026 10:00:00 x")), (2026, 3, 4));
        assert_eq!(day(p.time("22/04/2026 10:00:00 x")), (2026, 4, 22));
        assert_eq!(day(p.time("03/04/2026 10:00:00 x")), (2026, 4, 3));
    }

    #[test]
    fn years_left_out_follow_from_the_file() {
        // written on 2 January 2027
        let mut p = Parser::new(days_from_civil(2027, 1, 2) * 86_400, 0);
        let day = |t: Option<(i64, bool)>| civil_from_days(t.unwrap().0.div_euclid(DAY));
        assert_eq!(day(p.time("Dec 31 23:59:59 h x")), (2026, 12, 31));
        assert_eq!(day(p.time("Jan  1 00:00:01 h x")), (2027, 1, 1));
        // followed over New Year
        let mut p = Parser::new(days_from_civil(2026, 12, 31) * 86_400, 0);
        assert_eq!(day(p.time("Dec 31 23:59:59 h x")), (2026, 12, 31));
        assert_eq!(day(p.time("Jan  1 00:00:01 h x")), (2027, 1, 1));
        assert_eq!(day(p.time("Jan  2 00:00:01 h x")), (2027, 1, 2));
    }

    #[test]
    fn times_without_a_date_pass_midnight() {
        let mut p = Parser::new(today() * 86_400, 0);
        let a = p.time("23:59:59 x").unwrap();
        let b = p.time("00:00:01 x").unwrap();
        assert!(!a.1);
        assert_eq!(b.0 - a.0, 2 * SECOND);
        assert_eq!(p.settle(), -DAY);
        // the last line is of the day the file was written
        assert_eq!(b.0 - DAY, at(0, 0, 1, 0));
        assert_eq!(p.time("00:00:02 x").unwrap().0, at(0, 0, 2, 0));
    }

    #[test]
    fn levels() {
        for (line, want) in [
            ("2026-12-22 15:59:36 ERROR x", Level::Error),
            ("2026-12-22 15:59:36 info  x", Level::Info),
            ("[WARN] x", Level::Warn),
            ("2026/12/22 15:59:36 [error] 12#12: x", Level::Error),
            ("[core:error] [pid 1] x", Level::Error),
            ("warning: unused variable", Level::Warn),
            ("error[E0425]: cannot find value", Level::None),
            ("CRITICAL:root:x", Level::Fatal),
            ("level=debug msg=\"no error\"", Level::Debug),
            ("{\"msg\":\"ERROR here\",\"level\":\"info\"}", Level::Info),
            ("{\"level\":50,\"msg\":\"x\"}", Level::Error),
            ("I1222 15:59:36.123456    1 main.go:1] x", Level::Info),
            ("12-22 15:59:36.123  1000  1000 E Tag: x", Level::Error),
            ("[15:59:36] [Server thread/INFO]: x", Level::Info),
            ("[2026-12-22 15:59:36] production.ERROR: x", Level::Error),
            ("no error was found, all is fine", Level::None),
            ("GET /error/404.html", Level::None),
            ("wrote my-error.log", Level::None),
            (
                "h - - [22/Dec/2026:15:59:36 +0000] \"GET / HTTP/1.1\" 503 5",
                Level::Error,
            ),
            (
                "h - - [22/Dec/2026:15:59:36 +0000] \"GET / HTTP/1.1\" 404 5",
                Level::Warn,
            ),
            (
                "h - - [22/Dec/2026:15:59:36 +0000] \"GET / HTTP/1.1\" 200 5",
                Level::Info,
            ),
            ("Traceback (most recent call last):", Level::Error),
            (
                "Dec 22 15:59:36 db postgres[8]: LOG: checkpoint",
                Level::Info,
            ),
            ("plain", Level::None),
            ("héllo wörld ERROR ü", Level::Error),
        ] {
            assert_eq!(level(line), want, "{line}");
        }
    }

    #[test]
    fn go_to() {
        assert_eq!(parse_goto("120", 0), Some(Goto::Line(120)));
        assert_eq!(
            parse_goto("15:30", 0),
            Some(Goto::Clock((15 * 60 + 30) * 60 * SECOND))
        );
        assert_eq!(parse_goto("+5m", 0), Some(Goto::Relative(300 * SECOND)));
        assert_eq!(
            parse_goto("-1h30m", 0),
            Some(Goto::Relative(-5400 * SECOND))
        );
        assert_eq!(parse_goto("+10", 0), Some(Goto::Relative(600 * SECOND)));
        assert_eq!(
            parse_goto("2026-12-22 15:59:36", 3600),
            Some(Goto::Time(at(14, 59, 36, 0)))
        );
        assert_eq!(
            parse_goto("2026-12-22", 0),
            Some(Goto::Time(at(0, 0, 0, 0)))
        );
        assert_eq!(
            parse_goto("22.12.2026", 0),
            Some(Goto::Time(at(0, 0, 0, 0)))
        );
        for bad in ["", "abc", "25:99", "+", "+5x", "-", "2026-13-01"] {
            assert_eq!(parse_goto(bad, 0), None, "{bad}");
        }
    }
}
