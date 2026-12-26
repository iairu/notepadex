//! What was edited a moment ago, as diffs: the model reads them to tell
//! what comes next.
//!
//! Edits near each other are one event, however many keys they took. An
//! event keeps the text from before it, which costs nothing (the rope is
//! shared with the document's).

use nex_core::Document;
use nex_core::{Change, TextState};
use std::collections::VecDeque;

/// Events kept, and how far apart (in lines) edits of one event may be.
const EVENTS: usize = 8;
const NEAR: usize = 8;
/// An event of more lines than this has ended: the next edit begins
/// another one.
const LONG: usize = 30;
/// Changes of more lines than this say nothing about the next edit (a
/// file formatted, a Replace All).
const MOST_LINES: usize = 400;
/// The most of one diff the model gets.
const DIFF_CHARS: usize = 1_500;

use nex_core::text::{Point, Rope};

/// Edits near each other.
#[derive(Clone)]
struct Burst {
    tab: u64,
    file: String,
    before: Rope,
    after: Rope,
    change: Change,
}

/// An event as the model and [`super::predict`] read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Event {
    pub tab: u64,
    pub file: String,
    /// A unified diff, without the file's name.
    pub diff: String,
    /// The same with the @@ lines, which count from the file's start.
    pub unified: String,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

#[derive(Default)]
pub struct History {
    /// The active document as it was last frame.
    last: Option<(u64, TextState, Rope)>,
    bursts: VecDeque<Burst>,
}

impl History {
    pub fn clear(&mut self) {
        *self = History::default();
    }

    /// Every frame, with the active document.
    pub fn observe(&mut self, tab: u64, file: impl FnOnce() -> String, doc: &Document) {
        if doc.is_asleep() || doc.is_outside() {
            self.last = None;
            return;
        }
        match &self.last {
            Some((t, state, _)) if *t == tab && doc.is_state(state) => return,
            Some((t, state, before)) if *t == tab => {
                // nothing: loaded again, or too long ago to tell
                if let Some(change) = doc.change_since(state) {
                    let after = doc.rope().clone();
                    let goes_on = self.bursts.back().is_some_and(|b| {
                        let (from, to) = (b.change.start_point.0, b.change.new_end_point.0);
                        b.tab == tab
                            && to - from <= LONG
                            && change.start_point.0 <= to + NEAR
                            && change.old_end_point.0 + NEAR >= from
                    });
                    if goes_on {
                        let b = self.bursts.back_mut().unwrap();
                        b.change = b.change.then(&change);
                        b.after = after;
                    } else {
                        self.bursts.push_back(Burst {
                            tab,
                            file: file(),
                            before: before.clone(),
                            after,
                            change,
                        });
                        if self.bursts.len() > EVENTS {
                            self.bursts.pop_front();
                        }
                    }
                }
            }
            _ => {}
        }
        self.last = Some((tab, doc.text_state(), doc.rope().clone()));
    }

    /// The active document is not looked at.
    pub fn pause(&mut self) {
        self.last = None;
    }

    pub fn last_event(&self) -> Option<Event> {
        self.bursts.iter().rev().find_map(event)
    }

    /// The events, the latest last; without those that came to nothing.
    pub fn events(&self) -> Vec<Event> {
        self.bursts.iter().filter_map(event).collect()
    }
}

/// Whole lines `from..=to` of `rope`, with "\n" line breaks.
fn lines(rope: &Rope, from: usize, to: usize) -> String {
    let row = |r: usize| {
        let max = rope.max_point();
        if r > max.row as usize {
            rope.len()
        } else {
            rope.point_to_offset(Point::new(r as u32, 0))
        }
    };
    super::lf(&rope.slice(row(from)..row(to + 1)).to_string())
}

/// Cuts `text` after its last whole line within `max` bytes.
fn cut_lines(text: &mut String, max: usize) {
    if text.len() > max {
        let cut = text.floor_char_boundary(max);
        let cut = text[..cut].rfind('\n').map_or(cut, |n| n + 1);
        text.truncate(cut);
    }
}

fn event(b: &Burst) -> Option<Event> {
    let c = &b.change;
    let (start, old_end, new_end) = (c.start_point.0, c.old_end_point.0, c.new_end_point.0);
    if old_end - start > MOST_LINES || new_end - start > MOST_LINES {
        return None;
    }
    let from = start.saturating_sub(2);
    let (mut old, mut new) = (
        lines(&b.before, from, old_end + 2),
        lines(&b.after, from, new_end + 2),
    );
    // the last line of a file: no "\ No newline at end of file"
    for t in [&mut old, &mut new] {
        if !t.is_empty() && !t.ends_with('\n') {
            t.push('\n');
        }
    }
    if old == new {
        return None;
    }
    let diff = similar::TextDiff::from_lines(&old, &new);
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for ch in diff.iter_all_changes() {
        let line = ch.value().trim_end_matches('\n').to_string();
        match ch.tag() {
            similar::ChangeTag::Delete => removed.push(line),
            similar::ChangeTag::Insert => added.push(line),
            similar::ChangeTag::Equal => {}
        }
    }
    // blank lines alone say nothing
    if removed.iter().chain(&added).all(|l| l.trim().is_empty()) {
        return None;
    }
    let mut unified = String::new();
    for ops in diff.grouped_ops(2) {
        let (Some(first), Some(last)) = (ops.first(), ops.last()) else {
            continue;
        };
        let place = |a: usize, z: usize| format!("{},{}", from + a + 1, z - a);
        unified += &format!(
            "@@ -{} +{} @@\n",
            place(first.old_range().start, last.old_range().end),
            place(first.new_range().start, last.new_range().end)
        );
        for ch in ops.iter().flat_map(|op| diff.iter_changes(op)) {
            unified += &format!("{}{}", ch.tag(), ch.value());
        }
    }
    cut_lines(&mut unified, DIFF_CHARS);
    let mut text: String = unified
        .split_inclusive('\n')
        .filter(|l| !l.starts_with("@@"))
        .collect();
    cut_lines(&mut text, DIFF_CHARS);
    Some(Event {
        tab: b.tab,
        file: b.file.clone(),
        diff: text,
        unified,
        removed,
        added,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(h: &mut History, doc: &mut Document, from: &str, to: &str) {
        let at = doc.text().find(from).unwrap();
        let at = doc.text()[..at].chars().count();
        doc.replace_range(at, at + from.chars().count(), to);
        h.observe(1, || "a.rs".into(), doc);
    }

    fn start(text: &str) -> (History, Document) {
        let doc = Document::from_bytes(text.as_bytes());
        let mut h = History::default();
        h.observe(1, || "a.rs".into(), &doc);
        (h, doc)
    }

    #[test]
    fn edits_near_each_other_are_one_event() {
        let text: String = (0..40).map(|i| format!("line {i}\n")).collect();
        let (mut h, mut doc) = start(&text);
        edit(&mut h, &mut doc, "line 3\n", "lin 3\n");
        edit(&mut h, &mut doc, "lin 3\n", "row 3\n");
        assert_eq!(h.events().len(), 1);
        let e = &h.events()[0];
        assert_eq!(
            (&e.removed, &e.added),
            (&vec!["line 3".into()], &vec!["row 3".into()])
        );
        assert_eq!(
            e.diff,
            " line 1\n line 2\n-line 3\n+row 3\n line 4\n line 5\n"
        );
        // far away: another one
        edit(&mut h, &mut doc, "line 30", "row 30");
        let events = h.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].added, ["row 30"]);
        assert_eq!(
            events[1].unified,
            "@@ -29,5 +29,5 @@\n line 28\n line 29\n-line 30\n+row 30\n line 31\n line 32\n"
        );
    }

    #[test]
    fn what_was_taken_back_is_no_event() {
        let (mut h, mut doc) = start("one\r\ntwo\r\nthree");
        edit(&mut h, &mut doc, "two", "2");
        assert_eq!(h.events()[0].diff, " one\n-two\n+2\n three\n");
        edit(&mut h, &mut doc, "2", "two");
        assert!(h.events().is_empty());
        // a blank line is none either
        edit(&mut h, &mut doc, "two", "two\r\n");
        assert!(h.events().is_empty());
    }

    #[test]
    fn a_change_of_the_whole_file_is_left_out() {
        let text: String = (0..1000).map(|i| format!("line {i}\n")).collect();
        let (mut h, mut doc) = start(&text);
        let len = doc.len_chars();
        doc.replace_range(0, len, &text.replace("line", "row"));
        h.observe(1, || "a.rs".into(), &doc);
        assert!(h.events().is_empty());
        // and does not swallow what comes after it
        edit(&mut h, &mut doc, "row 500", "tow 500");
        assert_eq!(h.events().len(), 1);
    }
}
