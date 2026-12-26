//! A board as Markdown, in the format of Obsidian's Kanban plugin: front
//! matter with `kanban-plugin: board`, a `##` heading for each column, a
//! list item for each card (what is indented under it belongs to it), and
//! the archive after `***`.
//!
//! Only what changes is written again: every line this version does not
//! know keeps its place, and a board read and written is the same text.

use crate::todo::date::Day;
use crate::todo::item::{is_closed, toggle, Line, Meta};
use crate::todo::scan::heading;

/// The line under a column's heading that ticks the cards dropped in it.
const COMPLETE: &str = "**Complete**";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// Its line in the document.
    pub line: usize,
    /// Its lines: the list item, and what belongs to it.
    pub raw: Vec<String>,
}

impl Card {
    /// The card of `text`: the first line is the task, the others go
    /// under it.
    pub fn new(text: &str, status: Option<char>) -> Card {
        let mut c = Card {
            line: 0,
            raw: vec![Line {
                lead: "- ".into(),
                status,
                body: String::new(),
            }
            .to_string()],
        };
        c.set_text(text);
        c
    }

    pub fn item(&self) -> Line {
        Line::parse(&self.raw[0]).unwrap_or(Line {
            lead: "- ".into(),
            status: None,
            body: self.raw[0].clone(),
        })
    }

    pub fn meta(&self) -> Meta {
        Meta::of(&self.item().body)
    }

    pub fn closed(&self) -> bool {
        self.item().status.is_some_and(is_closed)
    }

    /// The lines under the first, without the indent they share.
    pub fn details(&self) -> Vec<&str> {
        let rest = &self.raw[1..];
        let indent = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
        let shared = rest
            .iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| indent(l))
            .min()
            .unwrap_or(0);
        let mut out: Vec<&str> = rest.iter().map(|l| l.get(shared..).unwrap_or("")).collect();
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            out.pop();
        }
        out
    }

    /// The whole text, to edit it.
    pub fn text(&self) -> String {
        let mut out = self.item().body;
        for l in self.details() {
            out.push('\n');
            out.push_str(l);
        }
        out
    }

    pub fn set_text(&mut self, text: &str) {
        if text == self.text() {
            return;
        }
        let mut lines = text.trim_end().lines();
        let mut item = self.item();
        item.body = lines.next().unwrap_or("").trim().to_string();
        self.raw = vec![item.to_string()];
        self.raw.extend(lines.map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                format!("\t{l}")
            }
        }));
    }

    /// The ticked and all boxes of its own check list.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let boxes: Vec<char> = self.raw[1..]
            .iter()
            .filter_map(|l| Line::task(l)?.status)
            .collect();
        (!boxes.is_empty()).then(|| (boxes.iter().filter(|s| is_closed(**s)).count(), boxes.len()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    /// The line of its heading in the document.
    pub line: usize,
    pub heading: String,
    /// The lines between the heading and the first card.
    pub lead: Vec<String>,
    pub cards: Vec<Card>,
    /// The empty lines after the last.
    pub trail: Vec<String>,
}

impl Lane {
    fn new(title: &str) -> Lane {
        Lane {
            line: 0,
            heading: format!("## {title}"),
            lead: Vec::new(),
            cards: Vec::new(),
            trail: vec![String::new(); 3],
        }
    }

    /// Its name, and how many cards it should hold at most: `Doing (3)`.
    pub fn title(&self) -> (&str, Option<usize>) {
        let t = heading(&self.heading).unwrap_or("");
        if let Some((name, n)) = t.strip_suffix(')').and_then(|r| r.rsplit_once('(')) {
            if let Ok(n) = n.parse() {
                return (name.trim_end(), Some(n));
            }
        }
        (t, None)
    }

    pub fn set_title(&mut self, title: &str, limit: Option<usize>) {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        self.heading = match limit {
            Some(n) => format!("## {title} ({n})"),
            None => format!("## {title}"),
        };
    }

    /// Cards dropped here are done.
    pub fn completes(&self) -> bool {
        self.lead.iter().any(|l| l.trim() == COMPLETE)
    }

    pub fn set_completes(&mut self, on: bool) {
        if !on {
            self.lead.retain(|l| l.trim() != COMPLETE);
        } else if !self.completes() {
            while self.lead.last().is_some_and(|l| l.trim().is_empty()) {
                self.lead.pop();
            }
            if self.lead.is_empty() {
                self.lead.push(String::new());
            }
            self.lead.push(COMPLETE.into());
        }
    }

    /// Puts `card` before card `at`.
    pub fn insert(&mut self, at: usize, mut card: Card) {
        while card.raw.len() > 1 && card.raw.last().is_some_and(|l| l.trim().is_empty()) {
            card.raw.pop();
        }
        if self.cards.is_empty() {
            // the first card, under an empty line
            if self
                .lead
                .last()
                .is_none_or(|l| l.trim() != COMPLETE && !l.trim().is_empty())
            {
                self.lead.push(String::new());
            }
            self.trail.truncate(2);
        }
        if self.trail.is_empty() {
            self.trail.push(String::new());
        }
        let at = at.min(self.cards.len());
        self.cards.insert(at, card);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Board {
    /// Everything before the first column.
    head: Vec<String>,
    pub lanes: Vec<Lane>,
    /// The archive and the plugin's settings.
    tail: Vec<String>,
}

/// Where a card is: its column and its place in it.
pub type At = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Due,
    Priority,
    Text,
}

impl Board {
    pub fn parse(text: &str) -> Board {
        let mut b = Board::default();
        let mut fence: Option<&str> = None;
        let mut tail = false;
        for (n, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line).to_string();
            let t = line.trim_start();
            if tail {
                b.tail.push(line);
                continue;
            }
            let was_fenced = fence.is_some();
            match fence {
                Some(f) if t.starts_with(f) => fence = None,
                Some(_) => {}
                None if t.starts_with("```") => fence = Some("```"),
                None if t.starts_with("~~~") => fence = Some("~~~"),
                None => {}
            }
            if !was_fenced {
                if line.starts_with("## ") {
                    b.lanes.push(Lane {
                        line: n,
                        heading: line,
                        lead: Vec::new(),
                        cards: Vec::new(),
                        trail: Vec::new(),
                    });
                    continue;
                }
                if !b.lanes.is_empty()
                    && (line.trim_end() == "***" || line.starts_with("%% kanban:settings"))
                {
                    tail = true;
                    b.tail.push(line);
                    continue;
                }
            }
            let Some(lane) = b.lanes.last_mut() else {
                b.head.push(line);
                continue;
            };
            let starts_card = !was_fenced
                    && !line.starts_with([' ', '\t', '>'])
                    // (a card is an item of a list)
                    && Line::parse(&line).is_some_and(|l| !l.lead.is_empty());
            if starts_card {
                lane.cards.push(Card {
                    line: n,
                    raw: vec![line],
                });
            } else if let Some(card) = lane.cards.last_mut() {
                card.raw.push(line);
            } else {
                lane.lead.push(line);
            }
        }
        for lane in &mut b.lanes {
            let last = match lane.cards.last_mut() {
                Some(c) => &mut c.raw,
                None => &mut lane.lead,
            };
            while last.last().is_some_and(|l| l.trim().is_empty()) {
                lane.trail.extend(last.pop());
            }
            lane.trail.reverse();
        }
        b
    }

    pub fn to_text(&self, eol: &str) -> String {
        let mut out: Vec<&str> = self.head.iter().map(String::as_str).collect();
        for l in &self.lanes {
            out.push(&l.heading);
            out.extend(l.lead.iter().map(String::as_str));
            out.extend(l.cards.iter().flat_map(|c| &c.raw).map(String::as_str));
            out.extend(l.trail.iter().map(String::as_str));
        }
        out.extend(self.tail.iter().map(String::as_str));
        out.join(eol)
    }

    pub fn card(&self, at: At) -> Option<&Card> {
        self.lanes.get(at.0)?.cards.get(at.1)
    }

    pub fn card_mut(&mut self, at: At) -> Option<&mut Card> {
        self.lanes.get_mut(at.0)?.cards.get_mut(at.1)
    }

    /// Adds a card at the end of a column, or at its top.
    pub fn add_card(&mut self, lane: usize, text: &str, top: bool) -> Option<At> {
        let l = self.lanes.get_mut(lane)?;
        let status = if l.completes() { 'x' } else { ' ' };
        let at = if top { 0 } else { l.cards.len() };
        l.insert(at, Card::new(text, Some(status)));
        Some((lane, at))
    }

    pub fn remove(&mut self, at: At) -> Option<Card> {
        let lane = self.lanes.get_mut(at.0)?;
        (at.1 < lane.cards.len()).then(|| lane.cards.remove(at.1))
    }

    /// Moves a card before card `to.1` of column `to.0` (as they are
    /// numbered before the move). A column that completes ticks it, and a
    /// repeating card leaves its next time where it was; one taken out of
    /// such a column is not done any more. Returns where the card is.
    pub fn move_card(&mut self, from: At, to: At, today: Day) -> Option<At> {
        if to.0 >= self.lanes.len() {
            return None;
        }
        let (was, is) = (
            self.lanes.get(from.0)?.completes(),
            self.lanes[to.0].completes(),
        );
        let mut card = self.remove(from)?;
        let mut at = to.1;
        if from.0 == to.0 && to.1 > from.1 {
            at -= 1;
        }
        let item = card.item();
        if was != is && item.status.is_some() && card.closed() != is {
            let t = toggle(&item, today, false);
            card.raw[0] = t.line.to_string();
            if let Some(next) = t.next {
                let mut again = card.clone();
                again.raw[0] = next.to_string();
                for l in &mut again.raw[1..] {
                    // its check list starts anew
                    if let Some(mut b) = Line::task(l) {
                        b.status = Some(' ');
                        *l = b.to_string();
                    }
                }
                self.lanes[from.0].insert(from.1, again);
            }
        }
        let lane = &mut self.lanes[to.0];
        let at = at.min(lane.cards.len());
        lane.insert(at, card);
        Some((to.0, at))
    }

    pub fn add_lane(&mut self, title: &str) -> usize {
        match self.lanes.last_mut() {
            // (the file may end right after the last card)
            Some(l) => {
                if l.trail.is_empty() {
                    l.trail.push(String::new());
                }
            }
            None => {
                if self.head.last().is_some_and(|l| !l.trim().is_empty()) {
                    self.head.push(String::new());
                }
            }
        }
        self.lanes.push(Lane::new(title));
        self.lanes.len() - 1
    }

    /// Moves a column before column `to` (as numbered before the move).
    pub fn move_lane(&mut self, from: usize, to: usize) {
        if from < self.lanes.len() && to <= self.lanes.len() {
            let mut lane = self.lanes.remove(from);
            if lane.trail.is_empty() {
                lane.trail.push(String::new());
            }
            let at = if to > from { to - 1 } else { to };
            self.lanes.insert(at, lane);
        }
    }

    pub fn sort(&mut self, lane: usize, by: Sort) {
        let Some(l) = self.lanes.get_mut(lane) else {
            return;
        };
        match by {
            Sort::Due => l.cards.sort_by_key(|c| c.meta().day().unwrap_or(Day::MAX)),
            Sort::Priority => l.cards.sort_by_key(|c| c.meta().priority),
            Sort::Text => l.cards.sort_by_key(|c| c.meta().text.to_lowercase()),
        }
    }

    /// Puts a card at the top of the archive.
    pub fn archive(&mut self, at: At) -> bool {
        let Some(card) = self.remove(at) else {
            return false;
        };
        let heading = self.tail.iter().position(|l| l.trim() == "## Archive");
        let mut i = match heading {
            Some(h) => h + 1,
            None => {
                let new = ["***", "", "## Archive", "", "", ""].map(String::from);
                self.tail.splice(0..0, new);
                if let Some(l) = self.lanes.last_mut() {
                    if l.trail.is_empty() {
                        l.trail.push(String::new());
                    }
                }
                3
            }
        };
        if self.tail.get(i).is_some_and(|l| l.trim().is_empty()) {
            i += 1;
        } else {
            self.tail.insert(i, String::new());
            i += 1;
        }
        self.tail.splice(i..i, card.raw);
        true
    }

    /// Archives the cards that are done, in every column.
    pub fn archive_done(&mut self) -> usize {
        let mut n = 0;
        for lane in 0..self.lanes.len() {
            for i in (0..self.lanes[lane].cards.len()).rev() {
                if self.lanes[lane].cards[i].closed() && self.archive((lane, i)) {
                    n += 1;
                }
            }
        }
        n
    }

    /// The card at line `line` of the document.
    pub fn at_line(&self, line: usize) -> Option<At> {
        self.lanes.iter().enumerate().find_map(|(l, lane)| {
            lane.cards
                .iter()
                .position(|c| (c.line..c.line + c.raw.len()).contains(&line))
                .map(|c| (l, c))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::date::parse_iso;

    const SAMPLE: &str = "---\n\nkanban-plugin: board\n\n---\n\nA note.\n\n## To do (3)\n\n- [ ] one 📅 2026-12-24\n\tmore\n\t- [x] sub\n\t- [ ] sub 2\n\n\t```\n## not a column\n\t```\n- [ ] two\n\n\n## Empty\n\n\n\n## Done\n\n**Complete**\n- [x] three\n\n\n***\n\n## Archive\n\n- [x] old\n\n%% kanban:settings\n```\n{\"kanban-plugin\":\"board\"}\n```\n%%";

    fn today() -> Day {
        parse_iso("2026-12-22").unwrap()
    }

    #[test]
    fn reads_and_writes_the_same() {
        for s in [
            SAMPLE,
            "",
            "## A",
            "## A\n- a",
            "text\n## A\nstray\n- a\nlazy\n\n- b\n",
            "---\nkanban-plugin: board\n---\n",
        ] {
            assert_eq!(Board::parse(s).to_text("\n"), s);
        }
        let crlf = SAMPLE.replace('\n', "\r\n");
        assert_eq!(Board::parse(&crlf).to_text("\r\n"), crlf);
        let b = Board::parse(SAMPLE);
        assert_eq!(b.lanes.len(), 3);
        assert_eq!(b.lanes[0].title(), ("To do", Some(3)));
        assert!(b.lanes[2].completes() && !b.lanes[0].completes());
        let c = &b.lanes[0].cards[0];
        assert_eq!(c.progress(), Some((1, 2)));
        assert_eq!(c.meta().text, "one");
        assert!(c.text().starts_with("one 📅 2026-12-24\n"));
        assert_eq!(b.lanes[0].cards[1].line, 18);
        assert_eq!(b.at_line(11), Some((0, 0)));
        assert_eq!(b.at_line(8), None);
    }

    #[test]
    fn cards_move_and_tick() {
        let mut b = Board::parse(
            "## A\n\n- [ ] a\n- [ ] b\n- [ ] c\n\n\n## B\n\n\n\n## C\n\n**Complete**\n- [x] z\n",
        );
        assert_eq!(b.move_card((0, 0), (0, 2), today()), Some((0, 1)));
        assert_eq!(b.move_card((0, 2), (1, 0), today()), Some((1, 0)));
        assert_eq!(b.move_card((0, 0), (2, 9), today()), Some((2, 1)));
        assert_eq!(
            b.to_text("\n"),
            "## A\n\n- [ ] a\n\n\n## B\n\n- [ ] c\n\n\n## C\n\n**Complete**\n- [x] z\n- [x] b\n"
        );
        assert_eq!(b.move_card((2, 0), (0, 0), today()), Some((0, 0)));
        assert_eq!(b.lanes[0].cards[0].raw[0], "- [ ] z");
        assert_eq!(b.move_card((9, 0), (0, 0), today()), None);
        assert_eq!(b.move_card((0, 9), (0, 0), today()), None);
    }

    #[test]
    fn a_repeating_card_leaves_its_next_time() {
        let mut b = Board::parse(
            "## A\n- [ ] a 🔁 every week 📅 2026-12-22\n\t- [x] s\n## B\n**Complete**\n",
        );
        b.move_card((0, 0), (1, 0), today());
        assert_eq!(
            b.lanes[0].cards[0].raw,
            ["- [ ] a 🔁 every week 📅 2026-12-29", "\t- [ ] s"]
        );
        assert_eq!(b.lanes[1].cards[0].raw[1], "\t- [x] s");
        assert!(b.lanes[1].cards[0].closed());
    }

    #[test]
    fn cards_and_columns_are_added() {
        let mut b = Board::parse("---\nkanban-plugin: board\n---");
        let l = b.add_lane("New");
        b.add_card(l, "x\n- [ ] y\n\nz", false);
        b.add_card(l, "first", true);
        b.add_lane("Next");
        assert_eq!(
            b.to_text("\n"),
            "---\nkanban-plugin: board\n---\n\n## New\n\n- [ ] first\n- [ ] x\n\t- [ ] y\n\n\tz\n\n\n## Next\n\n\n"
        );
        // what it writes it reads
        assert_eq!(
            Board::parse(&b.to_text("\n")).to_text("\n"),
            b.to_text("\n")
        );
        assert_eq!(b.lanes[0].cards[1].text(), "x\n- [ ] y\n\nz");
        b.move_lane(1, 0);
        assert_eq!(b.lanes[0].title().0, "Next");
        b.lanes[0].set_completes(true);
        assert!(Board::parse(&b.to_text("\n")).lanes[0].completes());
        b.lanes[0].set_completes(false);
        assert!(!b.lanes[0].completes());
        b.lanes[0].set_title(" Doing  now ", Some(2));
        assert_eq!(b.lanes[0].title(), ("Doing now", Some(2)));
        // a list item without a box stays one
        let mut b = Board::parse("## A\n- plain");
        b.lanes[0].cards[0].set_text("other");
        assert_eq!(b.to_text("\n"), "## A\n- other");
    }

    #[test]
    fn done_cards_are_archived() {
        let mut b = Board::parse(SAMPLE);
        assert_eq!(b.archive_done(), 1);
        let t = b.to_text("\n");
        assert!(
            t.contains("***\n\n## Archive\n\n- [x] three\n- [x] old\n"),
            "{t}"
        );
        let mut b = Board::parse("## A\n- [x] a\n- [ ] b");
        b.archive_done();
        assert_eq!(
            b.to_text("\n"),
            "## A\n- [ ] b\n\n***\n\n## Archive\n\n- [x] a\n\n"
        );
        assert_eq!(Board::parse(&b.to_text("\n")).lanes.len(), 1);
    }

    #[test]
    fn sorts() {
        let mut b = Board::parse("## A\n- [ ] b\n- [ ] C ⏫\n- [ ] a 📅 2026-12-24\n");
        let order =
            |b: &Board| -> Vec<String> { b.lanes[0].cards.iter().map(|c| c.meta().text).collect() };
        b.sort(0, Sort::Text);
        assert_eq!(order(&b), ["a", "b", "C"]);
        b.sort(0, Sort::Priority);
        assert_eq!(order(&b), ["C", "a", "b"]);
        b.sort(0, Sort::Due);
        assert_eq!(order(&b), ["a", "C", "b"]);
    }
}
