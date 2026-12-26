//! The lines of one log or several, merged by time, and those the filters
//! show. Logs grow while they are shown, so everything here is done for
//! the new lines alone where that is possible, and a new filter is applied
//! in steps ([`Merged::work`]) so that the window stays responsive.

#[path = "pack.rs"]
mod pack;

pub use pack::Packed;

use crate::parse::Level;
use crate::rules::{shows, Filter, Pattern};

/// The most lines that continue one entry: a log that stops writing time
/// stamps is not one endless entry.
const MAX_ENTRY: usize = 1000;

/// A line of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineId {
    pub source: u16,
    pub line: u32,
}

/// The most lines a source holds.
const MAX_LINES: usize = u32::MAX as usize - 1;

#[derive(Debug, Clone, Copy)]
struct Line {
    start: usize,
    /// The time it is sorted by: its own, or that of the lines before it.
    key: i64,
    level: Level,
    /// It continues the entry of the line above (a stack trace).
    continues: bool,
    /// It has a time stamp of its own.
    stamped: bool,
}

/// Lines read from a log, parsed.
#[derive(Debug, Clone, Default)]
pub struct Batch {
    pub text: String,
    /// Where each line ends in `text` (without a line break).
    pub lines: Vec<BatchLine>,
}

#[derive(Debug, Clone, Copy)]
pub struct BatchLine {
    pub end: usize,
    pub time: Option<i64>,
    pub level: Level,
}

impl Batch {
    pub fn push(&mut self, line: &str, time: Option<i64>, level: Level) {
        self.text.push_str(line);
        self.lines.push(BatchLine {
            end: self.text.len(),
            time,
            level,
        });
    }
}

/// One log.
#[derive(Debug, Clone, Default)]
pub struct Source {
    text: String,
    lines: Vec<Line>,
    /// Some line has a time stamp.
    has_time: bool,
    /// Some line states its level.
    has_level: bool,
    /// The lines that continue the last entry.
    run: usize,
    /// Added to its times (a clock that is wrong), in microseconds.
    pub shift: i64,
    pub hidden: bool,
    /// The entries of each [`Level`].
    pub counts: [usize; 7],
}

impl Source {
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Bytes of text it holds.
    pub fn bytes(&self) -> usize {
        self.text.len()
    }

    pub fn has_time(&self) -> bool {
        self.has_time
    }

    pub fn text(&self, line: usize) -> &str {
        let end = self
            .lines
            .get(line + 1)
            .map_or(self.text.len(), |l| l.start);
        &self.text[self.lines[line].start..end]
    }

    pub fn level(&self, line: usize) -> Level {
        self.lines[line].level
    }

    fn key(&self, line: usize) -> i64 {
        self.lines[line].key.saturating_add(self.shift)
    }

    /// Adds lines at the end; returns the first line that changed.
    fn append(&mut self, batch: &Batch) -> usize {
        let first = self.lines.len();
        self.text.reserve(batch.text.len());
        let mut at = 0;
        for l in batch.lines.iter().take(MAX_LINES - first) {
            let text = &batch.text[at..l.end];
            at = l.end;
            let before = self.lines.last().copied();
            // an entry begins with a time stamp, in a log that has them;
            // in one that has none, with a level or a line not indented
            let continues = before.is_some()
                && l.time.is_none()
                && self.run < MAX_ENTRY
                && if self.has_time {
                    true
                } else {
                    l.level == Level::None
                        && self.has_level
                        && (text.starts_with([' ', '\t']) || text.starts_with("Caused by"))
                };
            let level = match before {
                Some(b) if continues => b.level,
                _ => l.level,
            };
            self.run = if continues { self.run + 1 } else { 0 };
            self.has_time |= l.time.is_some();
            self.has_level |= l.level != Level::None;
            // a line never sorts before the ones above it in its own file
            let key = match (before, l.time) {
                (Some(b), Some(t)) => t.max(b.key),
                (Some(b), None) => b.key,
                (None, t) => t.unwrap_or(i64::MIN / 2),
            };
            self.counts[level as usize] += !continues as usize;
            self.lines.push(Line {
                start: self.text.len(),
                key,
                level,
                continues,
                stamped: l.time.is_some(),
            });
            self.text.push_str(text);
        }
        first
    }

    fn pop(&mut self) {
        if let Some(l) = self.lines.pop() {
            self.counts[l.level as usize] -= !l.continues as usize;
            self.text.truncate(l.start);
            self.run = self.run.saturating_sub(1);
        }
    }

    /// The first line of the entry that `line` is part of.
    pub fn entry_start(&self, mut line: usize) -> usize {
        while line > 0 && self.lines[line].continues {
            line -= 1;
        }
        line
    }

    /// The line after the entry that starts at `line`.
    pub fn entry_end(&self, line: usize) -> usize {
        let mut end = line + 1;
        while end < self.lines.len() && self.lines[end].continues {
            end += 1;
        }
        end
    }
}

/// What the lines have to be to be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// By [`Level`].
    pub levels: [bool; 7],
    pub filters: Vec<Filter>,
    /// Of the lines the filters show, only those that match this too.
    pub narrow: Option<Pattern>,
    /// The first and last moment shown.
    pub from: Option<i64>,
    pub until: Option<i64>,
}

impl Default for View {
    fn default() -> Self {
        View {
            levels: [true; 7],
            filters: Vec::new(),
            narrow: None,
            from: None,
            until: None,
        }
    }
}

/// Several logs as one.
#[derive(Debug, Default)]
pub struct Merged {
    pub sources: Vec<Source>,
    /// Every line in the order of time.
    order: Vec<LineId>,
    /// The lines the view shows, in the same order.
    visible: Vec<LineId>,
    /// How much of `order` the view was applied to.
    done: usize,
    view: View,
    /// Counts the changes of what is shown.
    revision: u64,
}

impl Merged {
    pub fn add_source(&mut self) -> usize {
        self.sources.push(Source::default());
        self.sources.len() - 1
    }

    /// Takes source `s` out; the ones after it move up.
    pub fn remove_source(&mut self, s: usize) {
        self.sources.remove(s);
        self.reorder();
    }

    /// Empties source `s`, to read it again.
    pub fn clear_source(&mut self, s: usize) {
        let old = &self.sources[s];
        self.sources[s] = Source {
            shift: old.shift,
            hidden: old.hidden,
            ..Source::default()
        };
        self.reorder();
    }

    pub fn set_shift(&mut self, s: usize, shift: i64) {
        if self.sources[s].shift != shift {
            self.sources[s].shift = shift;
            self.reorder();
        }
    }

    pub fn set_hidden(&mut self, s: usize, hidden: bool) {
        if self.sources[s].hidden != hidden {
            self.sources[s].hidden = hidden;
            self.restart();
        }
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// Changes what is shown; the lines follow as [`Merged::work`] runs.
    pub fn set_view(&mut self, view: View) {
        if view != self.view {
            self.view = view;
            self.restart();
        }
    }

    fn restart(&mut self) {
        self.done = 0;
        self.visible.clear();
        self.revision += 1;
    }

    fn sort_key(&self, id: LineId) -> (i64, u16, u32) {
        (
            self.sources[id.source as usize].key(id.line as usize),
            id.source,
            id.line,
        )
    }

    /// Sorts everything again.
    fn reorder(&mut self) {
        let mut order: Vec<LineId> = Vec::with_capacity(self.sources.iter().map(Source::len).sum());
        for (s, source) in self.sources.iter().enumerate() {
            order.extend((0..source.len()).map(|l| LineId {
                source: s as u16,
                line: l as u32,
            }));
        }
        if self.sources.len() > 1 {
            // runs that are sorted already: the merge sort is linear in them
            order.sort_by_key(|id| self.sort_key(*id));
        }
        self.order = order;
        self.restart();
    }

    /// Adds the lines read from source `s`. When `replace_last`, its last
    /// line was not complete and the first new one takes its place.
    pub fn append(&mut self, s: usize, batch: &Batch, replace_last: bool) {
        if batch.lines.is_empty() {
            return;
        }
        if replace_last && !self.sources[s].is_empty() {
            let last = LineId {
                source: s as u16,
                line: self.sources[s].len() as u32 - 1,
            };
            let head = LineId {
                line: self.sources[s].entry_start(last.line as usize) as u32,
                ..last
            };
            self.undo_from(self.find(&self.order, head));
            let at = self.find(&self.order, last);
            self.order.remove(at);
            self.sources[s].pop();
        }
        let first = self.sources[s].append(batch);
        let new = (first..self.sources[s].len()).map(|l| LineId {
            source: s as u16,
            line: l as u32,
        });
        let first_id = LineId {
            source: s as u16,
            line: first as u32,
        };
        // where the first one belongs: all before it stays as it is
        let key = self.sort_key(first_id);
        let mut at = if self.order.last().is_none_or(|l| self.sort_key(*l) < key) {
            self.order.len()
        } else {
            self.order.partition_point(|id| self.sort_key(*id) < key)
        };
        let rest = self.order.split_off(at);
        if rest.is_empty() {
            self.order.extend(new);
        } else {
            let mut a = rest.into_iter().peekable();
            let mut b = new.peekable();
            while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
                let next = if self.sort_key(*x) < self.sort_key(*y) {
                    a.next()
                } else {
                    b.next()
                };
                self.order.extend(next);
            }
            self.order.extend(a);
            self.order.extend(b);
        }
        // lines that continue an entry decide about all of it
        let start = self.sources[s].entry_start(first);
        if start < first {
            let head = LineId {
                source: s as u16,
                line: start as u32,
            };
            at = at.min(self.find(&self.order, head));
        }
        self.undo_from(at);
        self.revision += 1;
    }

    /// The position of a line in `list`, or where it would be.
    fn find(&self, list: &[LineId], id: LineId) -> usize {
        let key = self.sort_key(id);
        list.partition_point(|l| self.sort_key(*l) < key)
    }

    /// Lines from position `at` of the order on are to be looked at again.
    fn undo_from(&mut self, at: usize) {
        if at >= self.done {
            return;
        }
        let keep = self.find(&self.visible, self.order[at]);
        self.visible.truncate(keep);
        self.done = at;
    }

    /// Applies the view to about `lines` more lines. Returns whether some
    /// are left.
    pub fn work(&mut self, lines: usize) -> bool {
        let end = self.done.saturating_add(lines);
        let before = self.visible.len();
        while self.done < self.order.len() && self.done < end {
            let id = self.order[self.done];
            let s = &self.sources[id.source as usize];
            let line = id.line as usize;
            let stop = s.entry_end(line);
            let n = stop - line;
            if self.shows(s, line, stop) {
                self.visible
                    .extend_from_slice(&self.order[self.done..self.done + n]);
            }
            self.done += n;
        }
        if self.visible.len() != before {
            self.revision += 1;
        }
        self.done < self.order.len()
    }

    /// Whether the view shows the entry of lines `line..stop`.
    fn shows(&self, s: &Source, line: usize, stop: usize) -> bool {
        let v = &self.view;
        let key = s.key(line);
        !s.hidden
            && v.levels[s.lines[line].level as usize]
            && v.from.is_none_or(|t| key >= t)
            && v.until.is_none_or(|t| key <= t)
            && (v.filters.is_empty() || shows(&v.filters, (line..stop).map(|l| s.text(l))))
            && v.narrow.as_ref().is_none_or(|p| {
                p.is_empty() || p.error().is_some() || (line..stop).any(|l| p.matches(s.text(l)))
            })
    }

    /// The part of the lines the view was applied to, from 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.order.is_empty() {
            1.0
        } else {
            self.done as f32 / self.order.len() as f32
        }
    }

    pub fn total(&self) -> usize {
        self.order.len()
    }

    pub fn visible(&self) -> &[LineId] {
        &self.visible
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn text(&self, id: LineId) -> &str {
        self.sources[id.source as usize].text(id.line as usize)
    }

    pub fn level(&self, id: LineId) -> Level {
        self.sources[id.source as usize].level(id.line as usize)
    }

    /// The time of a line, or of the entry it is part of; none when no line
    /// up to it has one.
    pub fn time(&self, id: LineId) -> Option<i64> {
        let s = &self.sources[id.source as usize];
        let l = &s.lines[id.line as usize];
        (l.key > i64::MIN / 4).then(|| l.key.saturating_add(s.shift))
    }

    /// Whether the line has a time stamp of its own.
    pub fn stamped(&self, id: LineId) -> bool {
        self.sources[id.source as usize].lines[id.line as usize].stamped
    }

    pub fn continues(&self, id: LineId) -> bool {
        self.sources[id.source as usize].lines[id.line as usize].continues
    }

    pub fn exists(&self, id: LineId) -> bool {
        self.sources
            .get(id.source as usize)
            .is_some_and(|s| (id.line as usize) < s.len())
    }

    /// The row a line is shown in, or the row where it would be.
    pub fn row_of(&self, id: LineId) -> usize {
        if !self.exists(id) {
            return self.visible.len();
        }
        self.find(&self.visible, id)
    }

    /// The row a line is shown in, if it is.
    pub fn row_of_shown(&self, id: LineId) -> Option<usize> {
        let row = self.row_of(id);
        (self.visible.get(row) == Some(&id)).then_some(row)
    }

    /// The first row at `time` or later (the number of rows when all are
    /// earlier).
    pub fn row_at(&self, time: i64) -> usize {
        self.visible
            .partition_point(|id| self.sort_key(*id).0 < time)
    }

    /// The entries of each level.
    pub fn counts(&self) -> [usize; 7] {
        let mut out = [0; 7];
        for s in self.sources.iter().filter(|s| !s.hidden) {
            for (o, c) in out.iter_mut().zip(s.counts) {
                *o += c;
            }
        }
        out
    }

    /// The entries shown between the first and the last time, in `n` equal
    /// parts, by level: the bars of the timeline.
    pub fn timeline(&self, n: usize) -> Option<Timeline> {
        let first = self.visible.iter().find_map(|id| self.time(*id))?;
        let last = self.time(*self.visible.last()?)?;
        if last <= first || n == 0 {
            return None;
        }
        let span = (last - first) as i128 + 1;
        let mut bars = vec![[0u32; 7]; n];
        for id in &self.visible {
            if self.continues(*id) {
                continue;
            }
            if let Some(t) = self.time(*id) {
                let i = ((t - first).max(0) as i128 * n as i128 / span) as usize;
                bars[i.min(n - 1)][self.level(*id) as usize] += 1;
            }
        }
        Some(Timeline { first, last, bars })
    }
}

/// See [`Merged::timeline`].
#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    pub first: i64,
    pub last: i64,
    pub bars: Vec<[u32; 7]>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use crate::rules::Pattern;

    fn batch(lines: &[(Option<i64>, &str)]) -> Batch {
        let mut b = Batch::default();
        for (t, l) in lines {
            b.push(l, *t, parse::level(l));
        }
        b
    }

    fn all(m: &mut Merged) -> Vec<String> {
        while m.work(1) {}
        m.visible()
            .iter()
            .map(|id| m.text(*id).to_string())
            .collect()
    }

    fn include(text: &str) -> View {
        View {
            filters: vec![Filter {
                pattern: Pattern::new(text, false, false),
                exclude: false,
                enabled: true,
            }],
            ..View::default()
        }
    }

    #[test]
    fn merges_by_time_and_keeps_entries_together() {
        let mut m = Merged::default();
        let a = m.add_source();
        let b = m.add_source();
        m.append(
            a,
            &batch(&[(Some(1), "a1"), (None, " trace"), (Some(5), "a5")]),
            false,
        );
        m.append(b, &batch(&[(Some(1), "b1"), (Some(3), "b3")]), false);
        assert_eq!(all(&mut m), ["a1", " trace", "b1", "b3", "a5"]);
        // later lines that belong earlier
        m.append(b, &batch(&[(Some(4), "b4"), (Some(9), "b9")]), false);
        assert_eq!(all(&mut m), ["a1", " trace", "b1", "b3", "b4", "a5", "b9"]);
        m.append(a, &batch(&[(None, " more"), (Some(10), "a10")]), false);
        assert_eq!(
            all(&mut m),
            ["a1", " trace", "b1", "b3", "b4", "a5", " more", "b9", "a10"]
        );
        // b's clock is 3 behind
        m.set_shift(b, 3);
        assert_eq!(
            all(&mut m),
            ["a1", " trace", "b1", "a5", " more", "b3", "b4", "a10", "b9"]
        );
        m.set_hidden(b, true);
        assert_eq!(all(&mut m), ["a1", " trace", "a5", " more", "a10"]);
        m.remove_source(a);
        m.set_hidden(0, false);
        assert_eq!(all(&mut m), ["b1", "b3", "b4", "b9"]);
    }

    #[test]
    fn a_step_back_in_time_stays_in_its_file_s_order() {
        let mut m = Merged::default();
        m.add_source();
        m.append(
            0,
            &batch(&[(Some(5), "x"), (Some(2), "y"), (Some(6), "z")]),
            false,
        );
        assert_eq!(all(&mut m), ["x", "y", "z"]);
    }

    #[test]
    fn filters_apply_to_whole_entries_and_to_new_lines() {
        let mut m = Merged::default();
        m.add_source();
        m.append(
            0,
            &batch(&[(Some(1), "ERROR one"), (Some(2), "INFO two")]),
            false,
        );
        m.set_view(include("frame"));
        assert!(all(&mut m).is_empty());
        // the trace of the last entry arrives later
        m.append(
            0,
            &batch(&[(None, " a frame"), (Some(3), "INFO three")]),
            false,
        );
        assert_eq!(all(&mut m), ["INFO two", " a frame"]);
        let mut v = View::default();
        v.levels[Level::Info as usize] = false;
        m.set_view(v);
        assert_eq!(all(&mut m), ["ERROR one"]);
        m.set_view(View {
            from: Some(2),
            until: Some(2),
            ..View::default()
        });
        assert_eq!(all(&mut m), ["INFO two", " a frame"]);
        assert_eq!(m.counts()[Level::Info as usize], 2);
        m.set_view(View {
            narrow: Some(Pattern::new("three", false, false)),
            ..include("INFO")
        });
        assert_eq!(all(&mut m), ["INFO three"]);
    }

    #[test]
    fn an_unfinished_last_line_is_replaced() {
        let mut m = Merged::default();
        m.add_source();
        m.add_source();
        m.append(0, &batch(&[(Some(1), "one"), (Some(2), "INFO tw")]), false);
        m.append(1, &batch(&[(Some(3), "other")]), false);
        assert_eq!(all(&mut m).len(), 3);
        m.append(0, &batch(&[(Some(2), "INFO two"), (Some(4), "x")]), true);
        assert_eq!(all(&mut m), ["one", "INFO two", "other", "x"]);
        assert_eq!(m.counts()[Level::Info as usize], 1);
        // the only line
        let mut m = Merged::default();
        m.add_source();
        m.append(0, &batch(&[(None, "o")]), false);
        all(&mut m);
        m.append(0, &batch(&[(Some(7), "one")]), true);
        assert_eq!(all(&mut m), ["one"]);
    }

    #[test]
    fn rows_of_lines_and_times() {
        let mut m = Merged::default();
        m.add_source();
        m.append(
            0,
            &batch(&[
                (Some(1), "INFO a"),
                (Some(3), "WARN b"),
                (Some(5), "INFO c"),
            ]),
            false,
        );
        while m.work(10) {}
        assert_eq!(
            (m.row_at(0), m.row_at(3), m.row_at(4), m.row_at(6)),
            (0, 1, 2, 3)
        );
        m.set_view(include("INFO"));
        while m.work(10) {}
        let b = LineId { source: 0, line: 1 };
        assert_eq!((m.row_of(b), m.row_of_shown(b)), (1, None));
        let t = m.timeline(4).unwrap();
        assert_eq!((t.first, t.last), (1, 5));
        assert_eq!(t.bars[0][Level::Info as usize], 1);
        assert_eq!(t.bars[3][Level::Info as usize], 1);
    }

    /// Whatever the order the batches come in, the result is that of a sort.
    #[test]
    fn appending_in_any_order_is_the_same_as_sorting() {
        let mut seed = 7u64;
        let mut rnd = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..200 {
            let mut m = Merged::default();
            for _ in 0..3 {
                m.add_source();
            }
            m.set_view(include("k"));
            let mut clocks = [0i64; 3];
            let mut open = [false; 3];
            for _ in 0..12 {
                let s = rnd(3) as usize;
                let mut b = Batch::default();
                for _ in 0..rnd(4) + 1 {
                    clocks[s] += rnd(3) as i64;
                    let t = (rnd(3) > 0).then_some(clocks[s]);
                    b.push(["k", "x"][rnd(2) as usize], t, Level::None);
                }
                m.append(s, &b, open[s] && rnd(2) == 0);
                open[s] = true;
                m.work(rnd(5) as usize);
            }
            while m.work(3) {}
            let (order, visible) = (m.order.clone(), m.visible.clone());
            m.reorder();
            while m.work(100) {}
            assert_eq!(order, m.order);
            assert_eq!(visible, m.visible);
        }
    }
}
