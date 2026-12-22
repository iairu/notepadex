//! The filter of the To-Do panel: words, and terms such as `#home`,
//! `due:week`, `p:high`, `is:todo` and `path:src`. Terms are joined by AND,
//! `OR` starts another side, and `-` leaves out what a term finds.

use super::date::{self, Day};
use super::item::Priority;
use super::scan::{Entry, Kind};

pub const HELP: &str = "word or \"two words\": in the text, file or heading\n\
#tag: with the tag, or one nested in it\n\
due:today, due:week, due:month, due:overdue, due:none, due:any, due:2026-12-24\n\
p:high (highest, high, medium, none, low, lowest)\n\
is:task, is:repeating, is:todo, is:fixme...\n\
path:text, in:heading\n\
-term leaves out what it finds; a OR b finds either";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    Word(String),
    Tag(String),
    Due(Due),
    Priority(Priority),
    Is(String),
    Path(String),
    In(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Due {
    None,
    Any,
    Overdue,
    /// Until this many days from today, late ones too.
    Within(i64),
    /// Until the end of the week, or of the month.
    Week,
    Month,
    On(Day),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    groups: Vec<Vec<(bool, Term)>>,
}

fn words(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => out.push(String::new()),
            c => out.last_mut().expect("one word").push(c),
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

fn term(w: &str, today: Day) -> Term {
    let lower = w.to_lowercase();
    if let Some(tag) = lower.strip_prefix('#').filter(|t| !t.is_empty()) {
        return Term::Tag(crate::note_meta::normalize_tag(tag));
    }
    if let Some((key, value)) = lower.split_once(':').filter(|(_, v)| !v.is_empty()) {
        let known = match key {
            "due" => match value {
                "none" | "no" => Some(Due::None),
                "any" | "yes" => Some(Due::Any),
                "overdue" | "late" => Some(Due::Overdue),
                "today" => Some(Due::Within(0)),
                "week" => Some(Due::Week),
                "month" => Some(Due::Month),
                v => date::natural(v, today).map(Due::On),
            }
            .map(Term::Due),
            "p" | "priority" => Priority::named(value).map(Term::Priority),
            "is" => Some(Term::Is(value.to_string())),
            "path" | "file" => Some(Term::Path(value.to_string())),
            "in" => Some(Term::In(value.to_string())),
            "tag" => Some(Term::Tag(crate::note_meta::normalize_tag(value))),
            _ => None,
        };
        if let Some(t) = known {
            return t;
        }
    }
    Term::Word(lower)
}

impl Query {
    pub fn parse(s: &str, today: Day) -> Query {
        let mut groups = vec![Vec::new()];
        for w in words(s) {
            if w == "OR" {
                groups.push(Vec::new());
                continue;
            }
            let (not, w) = match w.strip_prefix('-') {
                Some(r) if !r.is_empty() => (true, r),
                _ => (false, w.as_str()),
            };
            groups
                .last_mut()
                .expect("one group")
                .push((not, term(w, today)));
        }
        groups.retain(|g| !g.is_empty());
        Query { groups }
    }

    pub fn matches(&self, e: &Entry, today: Day) -> bool {
        self.groups.is_empty()
            || self
                .groups
                .iter()
                .any(|g| g.iter().all(|(not, t)| t.matches(e, today) != *not))
    }
}

impl Term {
    fn matches(&self, e: &Entry, today: Day) -> bool {
        let m = &e.item.meta;
        let has = |s: &str, w: &str| s.to_lowercase().contains(w);
        match self {
            Term::Word(w) => has(&m.text, w) || has(&e.source.rel, w) || has(&e.item.section, w),
            Term::Tag(t) => m.tags.iter().any(|x| {
                x == t
                    || x.strip_prefix(t.as_str())
                        .is_some_and(|r| r.starts_with('/'))
            }),
            Term::Due(due) => match (due, m.day()) {
                (Due::None, d) => d.is_none(),
                (Due::Any, d) => d.is_some(),
                (_, None) => false,
                (Due::Overdue, Some(d)) => d < today,
                (Due::Within(n), Some(d)) => d <= today + n,
                (Due::Week, Some(d)) => d <= today + 6 - date::weekday(today) as i64,
                (Due::Month, Some(d)) => {
                    let (y, mo, _) = date::civil(today);
                    date::day_of(y, mo, date::days_in_month(y, mo)).is_some_and(|last| d <= last)
                }
                (Due::On(on), Some(d)) => d == *on,
            },
            Term::Priority(p) => m.priority == *p,
            Term::Is(w) => match (&e.item.kind, w.as_str()) {
                (Kind::Task, "task") => true,
                (Kind::Mark(..), "comment") => true,
                (_, "repeating") => m.repeat.is_some(),
                (_, "done") => e.item.closed(),
                (_, "open") => !e.item.closed(),
                (Kind::Mark(mark, _), w) => mark.eq_ignore_ascii_case(w),
                _ => false,
            },
            Term::Path(w) => has(&e.source.rel, w),
            Term::In(w) => has(&e.item.section, w),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::scan::{items_of, Source};
    use super::*;
    use std::sync::Arc;

    #[test]
    fn filters() {
        let today = date::parse_iso("2026-12-22").unwrap();
        let text = "# Home\n- [ ] Pay rent ⏫ 📅 2026-12-21 #money/rent\n- [ ] Call Mia 📅 2026-12-25\n- [ ] Read 🔁 every day\n- TODO tidy up\n";
        let source = Arc::new(Source {
            tab: None,
            path: None,
            rel: "notes/a.md".into(),
        });
        let entries: Vec<Entry> = items_of("a.md", text, true, &["TODO".into()])
            .into_iter()
            .map(|i| Entry {
                source: source.clone(),
                item: Arc::new(i),
            })
            .collect();
        let hits = |q: &str| -> Vec<usize> {
            let q = Query::parse(q, today);
            entries
                .iter()
                .filter(|e| q.matches(e, today))
                .map(|e| e.item.line)
                .collect()
        };
        assert_eq!(hits(""), [1, 2, 3, 4]);
        assert_eq!(hits("#money"), [1]);
        assert_eq!(hits("due:today"), [1]);
        assert_eq!(hits("due:week"), [1, 2]);
        assert_eq!(hits("due:friday"), [2]);
        assert_eq!(hits("due:none"), [3, 4]);
        assert_eq!(hits("p:high OR is:repeating"), [1, 3]);
        assert_eq!(hits("-is:task"), [4]);
        assert_eq!(hits("is:todo path:notes in:home"), [4]);
        assert_eq!(hits("\"call mia\""), [2]);
        assert_eq!(hits("mia rent"), Vec::<usize>::new());
    }
}
