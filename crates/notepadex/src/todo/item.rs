//! A task: one Markdown line with a check box, and the dates, priority and
//! repeat written in it.
//!
//! The marks are those of Obsidian's Tasks plugin (`📅 2026-12-24`, `⏫`,
//! `🔁 every week`), its Dataview form (`[due:: 2026-12-24]`), the plain
//! `due:2026-12-24` of todo.txt, and Obsidian Kanban's `@{2026-12-24}`. A
//! line is changed in the form it uses already, and everything else in it
//! is kept as it was; a new mark is an emoji.
//!
//! The time of day it is due is `⏰ 15:00` (or `[time:: 15:00]`,
//! `time:15:00`, and `@@{15:00}` on a board). `⏰ 2026-12-24 15:00`, as
//! Obsidian's Reminder plugin writes it, is a reminder on a day of its own.

use super::date::{self, Clock, Day};
use super::repeat::Rule;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub enum Priority {
    Highest,
    High,
    Medium,
    #[default]
    None,
    Low,
    Lowest,
}

impl Priority {
    pub const ALL: [Priority; 6] = [
        Priority::Highest,
        Priority::High,
        Priority::Medium,
        Priority::None,
        Priority::Low,
        Priority::Lowest,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Priority::Highest => "Highest",
            Priority::High => "High",
            Priority::Medium => "Medium",
            Priority::None => "No priority",
            Priority::Low => "Low",
            Priority::Lowest => "Lowest",
        }
    }

    pub fn named(s: &str) -> Option<Priority> {
        Some(match s.to_lowercase().as_str() {
            "highest" => Priority::Highest,
            "high" => Priority::High,
            "medium" | "med" => Priority::Medium,
            "none" | "normal" => Priority::None,
            "low" => Priority::Low,
            "lowest" => Priority::Lowest,
            _ => return None,
        })
    }

    fn emoji(self) -> &'static str {
        match self {
            Priority::Highest => "🔺",
            Priority::High => "⏫",
            Priority::Medium => "🔼",
            Priority::None => "",
            Priority::Low => "🔽",
            Priority::Lowest => "⏬",
        }
    }
}

/// What a mark in a task says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Due,
    /// The time of day, with a day when that is not the due one.
    Time,
    Scheduled,
    Start,
    Created,
    Done,
    Cancelled,
    Priority,
    Repeat,
}

impl Field {
    /// Its key in `[key:: value]` and `key:value`.
    fn key(self) -> &'static str {
        match self {
            Field::Due => "due",
            Field::Time => "time",
            Field::Scheduled => "scheduled",
            Field::Start => "start",
            Field::Created => "created",
            Field::Done => "completion",
            Field::Cancelled => "cancelled",
            Field::Priority => "priority",
            Field::Repeat => "repeat",
        }
    }

    fn keyed(key: &str) -> Option<Field> {
        Some(match key.to_lowercase().as_str() {
            "due" => Field::Due,
            "time" => Field::Time,
            "scheduled" => Field::Scheduled,
            "start" => Field::Start,
            "created" => Field::Created,
            "completion" | "done" => Field::Done,
            "cancelled" => Field::Cancelled,
            "priority" => Field::Priority,
            "repeat" => Field::Repeat,
            _ => return None,
        })
    }

    fn emoji(self) -> &'static str {
        match self {
            Field::Due => "📅",
            Field::Time => "⏰",
            Field::Scheduled => "⏳",
            Field::Start => "🛫",
            Field::Created => "➕",
            Field::Done => "✅",
            Field::Cancelled => "❌",
            Field::Priority => "",
            Field::Repeat => "🔁",
        }
    }
}

const DATE_EMOJI: [(char, Field); 9] = [
    ('📅', Field::Due),
    ('📆', Field::Due),
    ('🗓', Field::Due),
    ('⏳', Field::Scheduled),
    ('⌛', Field::Scheduled),
    ('🛫', Field::Start),
    ('➕', Field::Created),
    ('✅', Field::Done),
    ('❌', Field::Cancelled),
];

/// How a mark is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Emoji,
    /// `[due:: x]`, or `(due:: x)` when true.
    Dataview(bool),
    /// `due:x`
    Plain,
    /// `@{x}`, and `@@{x}` for a time
    Kanban,
    /// A time right after the due date: `📅 2026-12-24 15:00`.
    Bare,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    Text(String),
    /// A mark: its field, how it is written, its value and its source.
    Mark(Field, Style, String, String),
}

fn write_mark(field: Field, style: Style, value: &str) -> String {
    match style {
        Style::Emoji if field == Field::Priority => Priority::named(value)
            .unwrap_or_default()
            .emoji()
            .to_string(),
        Style::Emoji => format!("{} {value}", field.emoji()),
        Style::Dataview(round) => {
            let (a, b) = if round { ('(', ')') } else { ('[', ']') };
            format!("{a}{}:: {value}{b}", field.key())
        }
        Style::Plain => format!("{}:{value}", field.key()),
        Style::Kanban if field == Field::Time => format!("@@{{{value}}}"),
        Style::Kanban => format!("@{{{value}}}"),
        Style::Bare => value.to_string(),
    }
}

/// `15:00`, or `2026-12-24 15:00`.
fn parse_time(value: &str) -> Option<(Option<Day>, Clock)> {
    match value.split_once(' ') {
        Some((day, clock)) => Some((Some(date::parse_iso(day)?), date::parse_clock(clock)?)),
        None => Some((None, date::parse_clock(value)?)),
    }
}

fn time_text(day: Option<Day>, clock: Clock) -> String {
    match day {
        Some(d) => format!("{} {}", date::iso(d), date::clock_text(clock)),
        None => date::clock_text(clock),
    }
}

/// Whether `value` is one that `field` can have.
fn valid(field: Field, value: &str) -> bool {
    match field {
        Field::Priority => Priority::named(value).is_some(),
        Field::Repeat => Rule::parse(value).is_some(),
        Field::Time => parse_time(value).is_some(),
        _ => date::parse_iso(value).is_some(),
    }
}

/// The mark at the start of `s`: its field, style, value and length.
/// `fresh` when a word can start there.
fn mark_at(s: &str, fresh: bool) -> Option<(Field, Style, String, usize)> {
    let c = s.chars().next()?;
    if c.is_ascii() {
        if !fresh {
            return None;
        }
        // [due:: x] and (due:: x)
        if c == '[' || c == '(' {
            let end = s.find(if c == '[' { ']' } else { ')' })?;
            let (key, value) = s[1..end].split_once("::")?;
            let field = Field::keyed(key.trim())?;
            let value = value.trim();
            return valid(field, value)
                .then(|| (field, Style::Dataview(c == '('), value.to_string(), end + 1));
        }
        // @{2026-12-24} and @@{15:00}
        for (open, field) in [("@{", Field::Due), ("@@{", Field::Time)] {
            if let Some(rest) = s.strip_prefix(open) {
                let value = &rest[..rest.find('}')?];
                let len = open.len() + value.len() + 1;
                return valid(field, value).then(|| (field, Style::Kanban, value.to_string(), len));
            }
        }
        // due:2026-12-24
        if c.is_ascii_alphabetic() {
            let word = s.split(char::is_whitespace).next()?;
            let (key, value) = word.split_once(':')?;
            let field = Field::keyed(key).filter(|f| *f != Field::Repeat)?;
            let value = value.trim_end_matches([',', '.', ';', ')', ']']);
            return valid(field, value).then(|| {
                (
                    field,
                    Style::Plain,
                    value.to_string(),
                    key.len() + 1 + value.len(),
                )
            });
        }
        return None;
    }
    // the emoji, and the variation selector that may follow it
    let mut len = c.len_utf8();
    if s[len..].starts_with('\u{fe0f}') {
        len += '\u{fe0f}'.len_utf8();
    }
    let priority = match c {
        '🔺' => Some(Priority::Highest),
        '⏫' => Some(Priority::High),
        '🔼' => Some(Priority::Medium),
        '🔽' => Some(Priority::Low),
        '⏬' => Some(Priority::Lowest),
        _ => None,
    };
    if let Some(p) = priority {
        return Some((Field::Priority, Style::Emoji, p.name().to_lowercase(), len));
    }
    let rest = &s[len..];
    let value = rest.trim_start();
    len += rest.len() - value.len();
    if c == '🔁' {
        // the longest rule the words after it make
        let words: Vec<&str> = value.split_whitespace().take(24).collect();
        let (_, used) = Rule::parse_words(&words)?;
        let last = words[used - 1];
        let end = last.as_ptr() as usize - value.as_ptr() as usize + last.len();
        let text = value[..end].trim_end_matches([',', '.', ';', '!']);
        return Some((
            Field::Repeat,
            Style::Emoji,
            text.to_string(),
            len + text.len(),
        ));
    }
    if c == '⏰' {
        // the day and the time, or the time alone
        let word = value.split(char::is_whitespace).next()?;
        let (from, time) = match date::parse_iso(word) {
            Some(_) => (word.len() + 1, value.get(word.len() + 1..)?),
            None => (0, value),
        };
        let digits = time
            .find(|c: char| !c.is_ascii_digit() && c != ':')
            .unwrap_or(time.len());
        let value = &value[..from + digits];
        return valid(Field::Time, value).then(|| {
            (
                Field::Time,
                Style::Emoji,
                value.to_string(),
                len + value.len(),
            )
        });
    }
    let field = DATE_EMOJI.iter().find(|(e, _)| *e == c)?.1;
    let value = value.get(..10)?;
    valid(field, value).then(|| (field, Style::Emoji, value.to_string(), len + 10))
}

/// The time that `rest`, what follows a due date, starts with.
fn bare_time(rest: &str) -> Option<&str> {
    let word = rest.strip_prefix(' ')?.split(char::is_whitespace).next()?;
    date::parse_clock(word).map(|_| word)
}

/// Splits a task's text at its marks. Joined again, the pieces are `body`.
fn segments(body: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    let mut code = false;
    let mut prev = ' ';
    while let Some(c) = body[i..].chars().next() {
        if c == '`' {
            code = !code && body[i + 1..].contains('`');
        }
        let fresh = prev.is_whitespace() || prev == '(';
        if let Some((field, style, value, len)) =
            (!code).then(|| mark_at(&body[i..], fresh)).flatten()
        {
            if !text.is_empty() {
                out.push(Seg::Text(std::mem::take(&mut text)));
            }
            let raw = &body[i..i + len];
            prev = raw.chars().next_back().unwrap_or(' ');
            out.push(Seg::Mark(field, style, value, raw.to_string()));
            i += len;
            if (field, style) == (Field::Due, Style::Emoji) {
                if let Some(clock) = bare_time(&body[i..]) {
                    out.push(Seg::Text(" ".into()));
                    out.push(Seg::Mark(
                        Field::Time,
                        Style::Bare,
                        clock.into(),
                        clock.into(),
                    ));
                    i += 1 + clock.len();
                }
            }
            continue;
        }
        text.push(c);
        prev = c;
        i += c.len_utf8();
    }
    if !text.is_empty() {
        out.push(Seg::Text(text));
    }
    out
}

/// The marks of a task's text, and the text without them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub text: String,
    pub due: Option<Day>,
    /// The time of day, and the day of the reminder when it has its own.
    pub time: Option<Clock>,
    pub remind: Option<Day>,
    pub scheduled: Option<Day>,
    pub start: Option<Day>,
    pub done: Option<Day>,
    pub priority: Priority,
    pub repeat: Option<Rule>,
    pub tags: Vec<String>,
}

impl Meta {
    pub fn of(body: &str) -> Meta {
        let mut m = Meta::default();
        let mut text = String::new();
        let mut marked = false;
        for seg in segments(body) {
            match seg {
                Seg::Text(t) => text.push_str(&t),
                Seg::Mark(field, _, value, _) => {
                    marked = true;
                    text.push(' ');
                    let day = date::parse_iso(&value);
                    match field {
                        Field::Due => m.due = day,
                        Field::Time => {
                            if let Some((day, clock)) = parse_time(&value) {
                                (m.remind, m.time) = (day, Some(clock));
                            }
                        }
                        Field::Scheduled => m.scheduled = day,
                        Field::Start => m.start = day,
                        Field::Done => m.done = day,
                        Field::Priority => m.priority = Priority::named(&value).unwrap_or_default(),
                        Field::Repeat => m.repeat = Rule::parse(&value),
                        Field::Created | Field::Cancelled => {}
                    }
                }
            }
        }
        m.tags = crate::note_meta::inline_tags(&text);
        m.text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if marked {
            // "tidy up, due:2026-12-24"
            m.text
                .truncate(m.text.trim_end_matches([',', ';', ' ']).len());
        }
        m
    }

    /// The day it is planned for: its due date, else the scheduled one,
    /// else that of its reminder.
    pub fn day(&self) -> Option<Day> {
        self.due.or(self.scheduled).or(self.remind)
    }

    /// When it is to be reminded of, in minutes since 1970: only a task
    /// with a time and a day.
    pub fn when(&self) -> Option<i64> {
        let day = self.remind.or(self.day())?;
        Some(day * date::DAY + i64::from(self.time?))
    }
}

/// Puts `value` in the mark for `field` of a task's text, adds the mark, or
/// takes it out (none).
pub fn set(body: &str, field: Field, value: Option<&str>) -> String {
    let mut segs = segments(body);
    let has = segs
        .iter()
        .any(|s| matches!(s, Seg::Mark(f, ..) if *f == field));
    match value {
        Some(value) if has => {
            for s in &mut segs {
                if let Seg::Mark(f, style, old, raw) = s {
                    if *f == field && old != value {
                        *raw = write_mark(field, *style, value);
                    }
                }
            }
            join(&segs)
        }
        Some(value) => {
            // written as the line's other marks are
            let style = segs
                .iter()
                .find_map(|s| match s {
                    Seg::Mark(_, style @ Style::Dataview(_), ..) => Some(*style),
                    // (a repeat has no plain form)
                    Seg::Mark(_, Style::Plain, ..)
                        if field != Field::Repeat && !value.contains(' ') =>
                    {
                        Some(Style::Plain)
                    }
                    Seg::Mark(_, Style::Kanban, ..) if field == Field::Time => Some(Style::Kanban),
                    _ => None,
                })
                .unwrap_or(Style::Emoji);
            let mark = write_mark(field, style, value);
            // a time goes before the other emoji: Obsidian's Tasks reads
            // them from the end, up to one it does not know
            if (field, style) == (Field::Time, Style::Emoji) {
                if let Some(i) = segs.iter().position(|s| matches!(s, Seg::Mark(..))) {
                    segs.insert(i, Seg::Text(format!("{mark} ")));
                    return join(&segs);
                }
            }
            // before a block id (`^abc123`), which has to stay last
            let (text, id) = split_block_id(body);
            let text = text.trim_end();
            let gap = if text.is_empty() { "" } else { " " };
            format!("{text}{gap}{mark}{id}")
        }
        None if has => {
            let mut out = String::new();
            for s in &segs {
                match s {
                    Seg::Mark(f, ..) if *f == field => {
                        // one space where the mark stood between two
                        if out.ends_with(' ') || out.is_empty() {
                            out.push('\u{0}');
                        }
                    }
                    Seg::Mark(.., raw) => out.push_str(raw),
                    Seg::Text(t) => out.push_str(t),
                }
            }
            out.replace("\u{0} ", "")
                .replace('\u{0}', "")
                .trim_end()
                .to_string()
        }
        None => body.to_string(),
    }
}

/// A task's text changed to `text`, its marks kept.
pub fn with_text(body: &str, text: &str) -> String {
    let (text, id) = split_block_id(text);
    let mut out = text.trim_end().to_string();
    for seg in segments(body) {
        if let Seg::Mark(.., raw) = seg {
            out.push(' ');
            out.push_str(&raw);
        }
    }
    out + id
}

fn join(segs: &[Seg]) -> String {
    segs.iter()
        .map(|s| match s {
            Seg::Text(t) => t.as_str(),
            Seg::Mark(.., raw) => raw.as_str(),
        })
        .collect()
}

/// A block id at the end of a line (` ^abc123`), with the space before it.
fn split_block_id(body: &str) -> (&str, &str) {
    let trimmed = body.trim_end();
    if let Some(at) = trimmed.rfind(" ^") {
        let id = &trimmed[at + 2..];
        if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return (&body[..at], &trimmed[at..]);
        }
    }
    (body, "")
}

/// A list item of a Markdown document, with its check box when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The indent, quote marks and list mark: `"  - "`. A task may be
    /// without a list mark.
    pub lead: String,
    /// What is in the check box: `' '`, `'x'`, `'/'`, `'-'`...
    pub status: Option<char>,
    pub body: String,
}

impl Line {
    pub fn parse(line: &str) -> Option<Line> {
        let start = line.trim_start_matches([' ', '\t', '>']);
        let lead_len = line.len() - start.len();
        let digits = start.len() - start.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let mark = if start.starts_with(['-', '*', '+']) {
            1
        } else if (1..=9).contains(&digits) && start[digits..].starts_with(['.', ')']) {
            digits + 1
        } else {
            let mut c = start.chars();
            let (open, status, close) = (c.next(), c.next()?, c.next());
            let body = c.as_str();
            let task = open == Some('[')
                && matches!(status, ' ' | 'x' | 'X' | '-' | '/')
                && close == Some(']')
                && (body.is_empty() || body.starts_with([' ', '\t']));
            return task.then(|| Line {
                lead: line[..lead_len].to_string(),
                status: Some(status),
                body: body.get(1..).unwrap_or("").to_string(),
            });
        };
        let rest = &start[mark..];
        let after = rest.trim_start_matches([' ', '\t']);
        if after.len() == rest.len() && !rest.is_empty() {
            return None;
        }
        let mut lead = line[..lead_len + mark + rest.len() - after.len()].to_string();
        if rest.is_empty() {
            lead.push(' ');
        }
        // the check box
        let mut chars = after.chars();
        if let (Some('['), Some(s), Some(']')) = (chars.next(), chars.next(), chars.next()) {
            let body = chars.as_str();
            if (body.is_empty() || body.starts_with([' ', '\t'])) && s != ']' && s != '[' {
                return Some(Line {
                    lead,
                    status: Some(s),
                    body: body.get(1..).unwrap_or("").to_string(),
                });
            }
        }
        Some(Line {
            lead,
            status: None,
            body: after.to_string(),
        })
    }

    /// Only a line with a check box.
    pub fn task(line: &str) -> Option<Line> {
        Line::parse(line).filter(|l| l.status.is_some())
    }

    pub fn set(&mut self, field: Field, value: Option<&str>) {
        self.body = set(&self.body, field, value);
    }

    pub fn set_day(&mut self, field: Field, day: Option<Day>) {
        self.set(field, day.map(date::iso).as_deref());
    }

    /// Makes it due on `day`: a reminder for the day it was due moves
    /// along, and without a day there is no time.
    pub fn set_due(&mut self, day: Option<Day>) {
        let m = Meta::of(&self.body);
        self.set_day(Field::Due, day);
        match (day, m.time) {
            (None, Some(_)) if m.due.is_some() => self.set(Field::Time, None),
            (Some(d), Some(clock)) if m.remind.is_some() && m.remind == m.day() => {
                self.set(Field::Time, Some(&time_text(Some(d), clock)));
            }
            _ => {}
        }
    }

    /// Sets the time of day, or takes it out.
    pub fn set_time(&mut self, clock: Option<Clock>) {
        let m = Meta::of(&self.body);
        if clock != m.time {
            let text = clock.map(|c| time_text(m.remind, c));
            self.set(Field::Time, text.as_deref());
        }
    }

    pub fn set_priority(&mut self, p: Priority) {
        let name = p.name().to_lowercase();
        self.set(
            Field::Priority,
            (p != Priority::None).then_some(name.as_str()),
        );
    }
}

impl std::fmt::Display for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            Some(s) => write!(f, "{}[{s}] {}", self.lead, self.body),
            None => write!(f, "{}{}", self.lead, self.body),
        }
    }
}

/// Done or cancelled: nothing left to do.
pub fn is_closed(status: char) -> bool {
    matches!(status, 'x' | 'X' | '-')
}

/// A task ticked or unticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toggled {
    pub line: Line,
    /// The next time of a repeating task, to go above it.
    pub next: Option<Line>,
}

/// Ticks the task `line`, or unticks it. A repeating task gets its next
/// time. The day it was done is written when `stamp` is set, or when the
/// task has dates or a repeat already.
pub fn toggle(line: &Line, today: Day, stamp: bool) -> Toggled {
    let mut done = line.clone();
    if line.status.is_some_and(is_closed) {
        done.status = Some(' ');
        done.set(Field::Done, None);
        done.set(Field::Cancelled, None);
        return Toggled {
            line: done,
            next: None,
        };
    }
    let meta = Meta::of(&line.body);
    done.status = Some('x');
    if stamp || meta.day().is_some() || meta.start.is_some() || meta.repeat.is_some() {
        done.set_day(Field::Done, Some(today));
    }
    Toggled {
        line: done,
        next: meta.repeat.map(|r| next_time(line, &meta, r, today)),
    }
}

fn next_time(line: &Line, meta: &Meta, rule: Rule, today: Day) -> Line {
    let mut next = line.clone();
    next.status = Some(' ');
    next.body = split_block_id(&next.body).0.to_string();
    next.set(Field::Done, None);
    next.set(Field::Cancelled, None);
    let reference = meta.due.or(meta.scheduled).or(meta.start).or(meta.remind);
    let from = if rule.when_done {
        today
    } else {
        reference.unwrap_or(today)
    };
    let at = rule.next(from);
    match reference {
        // every date moves by as much
        Some(r) => {
            for (field, day) in [
                (Field::Due, meta.due),
                (Field::Scheduled, meta.scheduled),
                (Field::Start, meta.start),
            ] {
                if let Some(d) = day {
                    next.set_day(field, Some(d + at - r));
                }
            }
            if let (Some(d), Some(clock)) = (meta.remind, meta.time) {
                next.set(Field::Time, Some(&time_text(Some(d + at - r), clock)));
            }
        }
        None => next.set_day(Field::Due, Some(at)),
    }
    if segments(&next.body)
        .iter()
        .any(|s| matches!(s, Seg::Mark(Field::Created, ..)))
    {
        next.set_day(Field::Created, Some(today));
    }
    next
}

/// What was typed in Add a Task: `Call Mia tomorrow !high every week #home`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quick {
    /// The task's text with its marks.
    pub body: String,
    pub meta: Meta,
}

/// The time in the words of a task, which it is taken out of: one after
/// "at", or at the end; and "in 20 minutes" at the end, which has a day.
fn take_time(words: &mut Vec<&str>, today: Day, now: Clock) -> Option<(Option<Day>, Clock)> {
    let len = words.len();
    if len > 3 && words[len - 3].eq_ignore_ascii_case("in") {
        let each = match words[len - 1].to_lowercase().as_str() {
            "min" | "mins" | "minute" | "minutes" => 1,
            "h" | "hour" | "hours" => 60,
            _ => 0,
        };
        let n = match words[len - 2] {
            "a" | "an" | "one" => Some(1),
            n => n.parse::<u16>().ok(),
        };
        if let Some(n) = n.filter(|_| each > 0) {
            words.truncate(len - 3);
            let at = i64::from(now) + i64::from(n) * each;
            let day = today + at.div_euclid(date::DAY);
            return Some((Some(day), at.rem_euclid(date::DAY) as Clock));
        }
    }
    for i in 1..len {
        for n in (1..=2.min(len - i)).rev() {
            let Some(clock) = date::natural_clock(&words[i..i + n].join(" ")) else {
                continue;
            };
            let named = words[i - 1].eq_ignore_ascii_case("at");
            if named || i + n == len {
                let from = if named && i > 1 { i - 1 } else { i };
                words.drain(from..i + n);
                return Some((None, clock));
            }
        }
    }
    None
}

/// Reads a task typed in words. A date counts at the end, or after "by",
/// "on" or "due", a time ("15:00", "3pm") at the end or after "at"; `!`
/// sets the priority; "every ..." repeats it.
pub fn quick(text: &str, today: Day) -> Quick {
    quick_at(text, today, date::clock_now())
}

fn quick_at(text: &str, today: Day, now: Clock) -> Quick {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    let mut priority = None;
    words.retain(|w| {
        let p = match *w {
            "!!!" => Some(Priority::Highest),
            "!!" => Some(Priority::High),
            "!" => Some(Priority::Medium),
            w => w.strip_prefix('!').and_then(Priority::named),
        };
        priority = p.or(priority);
        p.is_none()
    });
    let mut rule = None;
    for i in 1..words.len() {
        if words[i].eq_ignore_ascii_case("every") {
            if let Some((r, used)) = Rule::parse_words(&words[i..]) {
                rule = Some(r);
                words.drain(i..i + used);
                break;
            }
        }
    }
    // (a date or time written as a mark is one already)
    let had = Meta::of(&words.join(" "));
    let marked = had.day().is_some();
    let timed = had.time.is_some();
    let mut time = if timed {
        None
    } else {
        take_time(&mut words, today, now)
    };
    let mut day = time.and_then(|t| t.0).filter(|_| !marked);
    let marked = marked || day.is_some();
    'find: for i in 1..words.len() {
        if marked {
            break;
        }
        for n in (1..=3.min(words.len() - i)).rev() {
            let joined = words[i..i + n].join(" ");
            let Some(d) = date::natural(&joined, today) else {
                continue;
            };
            let named = ["by", "on", "due"]
                .iter()
                .any(|p| words[i - 1].trim_end_matches(':').eq_ignore_ascii_case(p));
            if named || i + n == words.len() {
                day = Some(d);
                let from = if named && i > 1 { i - 1 } else { i };
                words.drain(from..i + n);
                break 'find;
            }
        }
    }
    // "Meeting 15:00 tomorrow"
    if time.is_none() && !timed && day.is_some() {
        time = take_time(&mut words, today, now).filter(|t| t.0.is_none());
    }
    let time = time.map(|t| t.1);
    let mut body = words.join(" ");
    if let Some(p) = priority.filter(|p| *p != Priority::None) {
        body = set(&body, Field::Priority, Some(&p.name().to_lowercase()));
    }
    let rule_set = rule.or(had.repeat);
    if let Some(r) = rule {
        body = set(&body, Field::Repeat, Some(&r.to_string()));
    }
    if had.day().is_none() || day.is_some() {
        // a time that is over today is meant for the next day
        let from = today + i64::from(time.is_some_and(|t| t <= now));
        let first = rule_set.map(|r| r.first(from)).or(time.map(|_| from));
        if let Some(d) = day.or(first) {
            body = set(&body, Field::Due, Some(&date::iso(d)));
        }
    }
    if let Some(t) = time {
        body = set(&body, Field::Time, Some(&date::clock_text(t)));
    }
    let meta = Meta::of(&body);
    Quick { body, meta }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Day {
        date::parse_iso(s).unwrap()
    }

    #[test]
    fn lines() {
        let l = Line::parse("  - [ ] a b").unwrap();
        assert_eq!(
            (l.lead.as_str(), l.status, l.body.as_str()),
            ("  - ", Some(' '), "a b")
        );
        for s in [
            "- [x] done",
            "> 1. [/] going",
            "* plain",
            "- [ ] ",
            "- [link](x)",
            "+ [ ] é 📅",
        ] {
            assert_eq!(Line::parse(s).unwrap().to_string(), s);
        }
        assert_eq!(Line::parse("- [link](x)").unwrap().status, None);
        assert_eq!(Line::parse("- []()").unwrap().status, None);
        assert_eq!(Line::task("- [ ]").unwrap().body, "");
        for s in ["[ ] a", "  [x] b", "> [/] c"] {
            let l = Line::task(s).unwrap();
            assert_eq!(l.to_string(), s);
            assert_eq!(l.body.len(), 1);
        }
        for s in ["[1] a", "[x](a)", "[x]: a", "[]", "["] {
            assert!(Line::parse(s).is_none(), "{s}");
        }
        for s in ["", "text", "-x", "--- ", "1.5 l", "**bold**"] {
            assert!(Line::parse(s).is_none(), "{s}");
        }
    }

    #[test]
    fn marks_of_every_form() {
        let m = Meta::of("Pay ⏫ rent 🔁 every month on the 1st 📅 2027-01-01 #home/bills");
        assert_eq!(m.text, "Pay rent #home/bills");
        assert_eq!(m.due, Some(d("2027-01-01")));
        assert_eq!(m.priority, Priority::High);
        assert_eq!(m.repeat.unwrap().to_string(), "every month on the 1st");
        assert_eq!(m.tags, ["home/bills"]);
        let m = Meta::of("a [due:: 2026-12-24] (priority:: low) [scheduled:: 2026-12-20]");
        assert_eq!((m.due, m.priority), (Some(d("2026-12-24")), Priority::Low));
        assert_eq!(m.scheduled, Some(d("2026-12-20")));
        let m = Meta::of("a due:2026-12-24, then b");
        assert_eq!(
            (m.due, m.text.as_str()),
            (Some(d("2026-12-24")), "a , then b")
        );
        assert_eq!(Meta::of("a @{2026-12-24}").due, Some(d("2026-12-24")));
        assert_eq!(Meta::of("a 🗓️ 2026-12-24").due, Some(d("2026-12-24")));
        assert_eq!(Meta::of("🔁 every week call Mia").text, "call Mia");
        // not marks
        for s in [
            "📅 soon",
            "`due:2026-12-24`",
            "xdue:2026-12-24",
            "[due](x)",
            "due:2026-02-30",
            "🔁 often",
            "📅 2026-12-2é",
        ] {
            let m = Meta::of(s);
            assert_eq!((m.text.as_str(), m.due, m.repeat), (s, None, None));
        }
    }

    #[test]
    fn times() {
        for s in [
            "a ⏰ 15:00 📅 2026-12-24",
            "a ⏰15:00 📅 2026-12-24",
            "a time:15:00 due:2026-12-24",
            "a [time:: 15:00] [due:: 2026-12-24]",
            "a @{2026-12-24} @@{15:00}",
            "a ⏰ 2026-12-24 15:00",
            "a 📅 2026-12-24 15:00",
        ] {
            let m = Meta::of(s);
            assert_eq!(m.text, "a", "{s}");
            assert_eq!(m.when(), Some(d("2026-12-24") * date::DAY + 900), "{s}");
        }
        for s in [
            "a ⏰ 25:00",
            "a ⏰ soon",
            "a ⏰ 2026-12-24",
            "a ⏰ 1é",
            "a ⏰",
        ] {
            let m = Meta::of(s);
            assert_eq!((m.text.as_str(), m.time), (s, None));
        }
        assert_eq!(Meta::of("a ⏰ 15:00").when(), None);
        let changed = |s: &str, f: &dyn Fn(&mut Line)| {
            let mut l = Line::parse(&format!("- [ ] {s}")).unwrap();
            f(&mut l);
            l.body
        };
        let time = |s: &str, t| changed(s, &|l| l.set_time(t));
        assert_eq!(
            time("a 📅 2026-12-24", Some(545)),
            "a ⏰ 09:05 📅 2026-12-24"
        );
        assert_eq!(time("a ⏰ 09:05 📅 2026-12-24", None), "a 📅 2026-12-24");
        assert_eq!(
            time("a @{2026-12-24}", Some(545)),
            "a @{2026-12-24} @@{09:05}"
        );
        assert_eq!(
            time("a due:2026-12-24", Some(545)),
            "a due:2026-12-24 time:09:05"
        );
        assert_eq!(
            time("a ⏰ 2026-12-23 15:00", Some(545)),
            "a ⏰ 2026-12-23 09:05"
        );
        assert_eq!(
            time("a 📅 2026-12-24 15:00 b", Some(545)),
            "a 📅 2026-12-24 09:05 b"
        );
        assert_eq!(time("a 📅 2026-12-24 15:00", None), "a 📅 2026-12-24");
        let due = |s: &str, day: Option<&str>| changed(s, &|l| l.set_due(day.map(d)));
        assert_eq!(
            due("a ⏰ 2026-12-24 15:00 📅 2026-12-24", Some("2026-12-26")),
            "a ⏰ 2026-12-26 15:00 📅 2026-12-26"
        );
        // a reminder before the due day stays
        assert_eq!(
            due("a ⏰ 2026-12-23 15:00 📅 2026-12-24", Some("2026-12-26")),
            "a ⏰ 2026-12-23 15:00 📅 2026-12-26"
        );
        assert_eq!(due("a ⏰ 15:00 📅 2026-12-24", None), "a");
        let next = |s: &str| {
            let l = Line::parse(s).unwrap();
            toggle(&l, d("2026-12-22"), false).next.unwrap().to_string()
        };
        assert_eq!(
            next("- [ ] a 🔁 every week ⏰ 09:00 📅 2026-12-22"),
            "- [ ] a 🔁 every week ⏰ 09:00 📅 2026-12-29"
        );
        assert_eq!(
            next("- [ ] a 🔁 every week ⏰ 2026-12-21 09:00 📅 2026-12-22"),
            "- [ ] a 🔁 every week ⏰ 2026-12-28 09:00 📅 2026-12-29"
        );
    }

    #[test]
    fn marks_change_in_place() {
        let due = |b: &str, v: Option<&str>| set(b, Field::Due, v);
        assert_eq!(due("a", Some("2026-12-24")), "a 📅 2026-12-24");
        assert_eq!(due("a ^id1", Some("2026-12-24")), "a 📅 2026-12-24 ^id1");
        assert_eq!(
            due("a 📅 2026-12-24 b", Some("2027-01-01")),
            "a 📅 2027-01-01 b"
        );
        assert_eq!(due("a 📅 2026-12-24 b", None), "a b");
        assert_eq!(due("📅 2026-12-24 b", None), "b");
        assert_eq!(due("a 📅 2026-12-24", None), "a");
        assert_eq!(
            due("a [priority:: low]", Some("2026-12-24")),
            "a [priority:: low] [due:: 2026-12-24]"
        );
        assert_eq!(
            due("a @{2026-12-24}", Some("2026-12-25")),
            "a @{2026-12-25}"
        );
        let mut l = Line::parse("- [ ] a due:2026-12-24").unwrap();
        l.set_priority(Priority::High);
        assert_eq!(l.to_string(), "- [ ] a due:2026-12-24 priority:high");
        l.set_priority(Priority::None);
        assert_eq!(l.to_string(), "- [ ] a due:2026-12-24");
        // two spaces of the text itself stay
        assert_eq!(due("a  b 📅 2026-12-24", None), "a  b");
    }

    #[test]
    fn ticking() {
        let today = d("2026-12-22");
        let t = |s: &str, stamp| toggle(&Line::parse(s).unwrap(), today, stamp);
        assert_eq!(t("- [ ] a", false).line.to_string(), "- [x] a");
        assert_eq!(t("- [ ] a", true).line.to_string(), "- [x] a ✅ 2026-12-22");
        let r = t("- [ ] a 📅 2026-12-20", false);
        assert_eq!(r.line.to_string(), "- [x] a 📅 2026-12-20 ✅ 2026-12-22");
        assert_eq!(
            toggle(&r.line, today, false).line.to_string(),
            "- [ ] a 📅 2026-12-20"
        );
        let r = t(
            "- [/] a 🔁 every week 🛫 2026-12-18 📅 2026-12-20 ^x",
            false,
        );
        assert_eq!(
            r.next.unwrap().to_string(),
            "- [ ] a 🔁 every week 🛫 2026-12-25 📅 2026-12-27"
        );
        assert_eq!(
            r.line.to_string(),
            "- [x] a 🔁 every week 🛫 2026-12-18 📅 2026-12-20 ✅ 2026-12-22 ^x"
        );
        let r = t("- [ ] a 🔁 every 3 days when done 📅 2026-12-01", false);
        assert!(r.next.unwrap().body.ends_with("📅 2026-12-25"));
        let r = t("- [ ] a 🔁 every day", false);
        assert!(r.next.unwrap().body.ends_with("📅 2026-12-23"));
    }

    #[test]
    fn typed_in_words() {
        let today = d("2026-12-22");
        let q = |s: &str| quick_at(s, today, 10 * 60).body;
        assert_eq!(
            q("Call Mia tomorrow at 15:00"),
            "Call Mia ⏰ 15:00 📅 2026-12-23"
        );
        assert_eq!(q("Meeting 3pm friday"), "Meeting ⏰ 15:00 📅 2026-12-25");
        assert_eq!(q("Call at 11:00 Mia"), "Call Mia ⏰ 11:00 📅 2026-12-22");
        // over already: tomorrow
        assert_eq!(q("Call Mia 9:30"), "Call Mia ⏰ 09:30 📅 2026-12-23");
        assert_eq!(
            q("Stand up every day at 9:00 !high"),
            "Stand up ⏰ 09:00 ⏫ 🔁 every day 📅 2026-12-23"
        );
        assert_eq!(q("Tea in 20 minutes"), "Tea ⏰ 10:20 📅 2026-12-22");
        assert_eq!(q("Tea in 15 hours"), "Tea ⏰ 01:00 📅 2026-12-23");
        assert_eq!(q("Win 3:2 at home"), "Win 3:2 at home");
        assert_eq!(q("a ⏰ 08:00 friday"), "a ⏰ 08:00 📅 2026-12-25");
        assert_eq!(q("Call Mia tomorrow"), "Call Mia 📅 2026-12-23");
        assert_eq!(
            q("Pay rent !high every month on the 1st #home"),
            "Pay rent #home ⏫ 🔁 every month on the 1st 📅 2027-01-01"
        );
        assert_eq!(
            q("Send by friday the report"),
            "Send the report 📅 2026-12-25"
        );
        assert_eq!(q("Read Today magazine"), "Read Today magazine");
        assert_eq!(q("tomorrow"), "tomorrow");
        assert_eq!(
            q("Water plants every week"),
            "Water plants 🔁 every week 📅 2026-12-22"
        );
        assert_eq!(q("Ship it in 2 weeks !!"), "Ship it ⏫ 📅 2027-01-05");
        assert_eq!(q("a 📅 2026-12-30"), "a 📅 2026-12-30");
        assert_eq!(q(""), "");
    }
}
