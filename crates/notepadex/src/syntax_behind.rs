//! The colours of a long document, made on another thread: typing never
//! waits for them. Until those of the text as it is are there, the ones
//! from before the last keys are drawn, moved along with the text.
//!
//! Only a part of the document that was not shown lately (it was scrolled
//! or jumped to) is highlighted at once, or it would flash up without
//! colours. Where that takes too long (the grammar can make nothing of a
//! long text) it does, and gets them when they are done.

use crate::syntax_window::Window;
use nex_core::{Document, TextState};
use nex_syntax::{DocSyntax, Highlights, Missing, Registry, Span};
use std::ops::Range;
use std::sync::mpsc::{Receiver, TryRecvError};

/// The parts kept: the editor's, the minimap's and that of the other view.
const MAX_PARTS: usize = 3;

/// What is highlighted beside the lines on screen at least, in bytes: the
/// next steps of scrolling.
const AROUND: usize = 4 << 10;

/// What highlights are of: the number of the tree, and the look (the theme,
/// and how many of its colours are known).
type Of = (u64, (u64, usize));

/// An edit: byte ranges of the text before and after it.
type Edit = (Range<usize>, Range<usize>);

struct Part {
    range: Range<usize>,
    spans: Vec<Span>,
    /// The text `range` and `spans` are places in.
    at: TextState,
    of: Of,
    /// It was made in the background, with what is around it.
    around: bool,
}

struct Making {
    range: Range<usize>,
    at: TextState,
    of: Of,
    /// The part of the document that was parsed, as it was then.
    window: Option<Window>,
    done: Receiver<Highlights>,
    /// What came, when [`Painted::arrived`] looked before the next
    /// [`Painted::spans`].
    came: Option<Highlights>,
}

/// The highlights of one document.
#[derive(Default)]
pub struct Painted {
    /// The one made last first.
    parts: Vec<Part>,
    making: Option<Making>,
    /// How often some came from the background.
    arrived: u64,
    /// They took too long to wait for with this tree ([`DocSyntax::trees`]),
    /// and none of a later one were quick.
    slow: Option<u64>,
    /// Some were missing in what [`spans`](Self::spans) gave.
    lacking: bool,
    /// How often some came after that.
    late: u64,
}

impl Painted {
    /// A number that changes when highlights have come after some that
    /// [`spans`](Self::spans) did not give, as they took too long.
    pub fn late(&self) -> u64 {
        self.late
    }

    /// A number that changes when better highlights than those
    /// [`spans`](Self::spans) gave last have come.
    pub fn arrived(&mut self) -> u64 {
        if let Some(m) = self.making.as_mut().filter(|m| m.came.is_none()) {
            match m.done.try_recv() {
                Ok(came) => {
                    m.came = Some(came);
                    self.arrived += 1;
                }
                Err(TryRecvError::Empty) => {}
                // it panicked
                Err(TryRecvError::Disconnected) => self.making = None,
            }
        }
        self.arrived
    }

    /// Whether there are highlights for `range` (bytes) of `doc`, moved along
    /// with the text: they will do while there is no tree.
    pub fn covers(&mut self, doc: &Document, range: &Range<usize>) -> bool {
        self.follow(doc);
        let all = |p: &Part| p.range.start <= range.start && range.end <= p.range.end;
        self.parts.iter().any(all)
    }

    /// The highlights to draw in `range` (bytes) of `doc`, whose text
    /// `syntax` has: all of it, or the part in `window`, which `range` is
    /// in. `keep` tells which style keys are drawn in this `look`.
    #[allow(clippy::too_many_arguments)]
    pub fn spans(
        &mut self,
        syntax: &mut DocSyntax,
        registry: &mut Registry,
        doc: &Document,
        window: Option<&Window>,
        range: Range<usize>,
        look: (u64, usize),
        keep: &dyn Fn() -> Vec<bool>,
    ) -> Vec<Span> {
        syntax.poll();
        self.receive(syntax, registry, doc, window, keep);
        self.follow(doc);
        let of = (syntax.trees(), look);
        let covers = |p: &Part| p.range.start <= range.start && range.end <= p.range.end;
        let ready = |p: &Part| p.of == of && p.around;
        let found = self
            .parts
            .iter()
            .position(|p| covers(p) && ready(p))
            .or_else(|| self.parts.iter().position(covers));
        let mut index = found;
        if index.is_none() && self.slow.is_none() {
            match now(syntax, registry, window, range.clone(), keep) {
                Some(spans) => {
                    self.add(Part {
                        range: range.clone(),
                        spans,
                        at: doc.text_state(),
                        of,
                        around: false,
                    });
                    index = Some(0);
                }
                None => self.slow = Some(syntax.trees()),
            }
        }
        // without a tree there is nothing better to come
        let can = self.making.is_none() && syntax.tree().is_some();
        if !index.is_some_and(|i| ready(&self.parts[i])) && can {
            let around = range.len().max(AROUND);
            let (first, end) = window.map_or((0, doc.len_bytes()), |w| (w.start, w.end));
            let from = range.start.saturating_sub(around).max(first);
            let range = from..range.end.saturating_add(around).min(end);
            self.making = Some(Making {
                range: range.clone(),
                at: doc.text_state(),
                of,
                window: window.cloned(),
                done: syntax.highlights_behind(inside(window, &range), keep()),
                came: None,
            });
        }
        // without one of all of it, the one that has most of it will do
        let part = index.map(|i| &self.parts[i]).or_else(|| {
            self.lacking = true;
            let shared = |p: &&Part| {
                let end = p.range.end.min(range.end);
                end.saturating_sub(p.range.start.max(range.start))
            };
            self.parts.iter().max_by_key(shared)
        });
        let Some(part) = part else {
            return Vec::new();
        };
        let first = part.spans.partition_point(|s| s.end <= range.start);
        part.spans[first..]
            .iter()
            .take_while(|s| s.start < range.end)
            .copied()
            .collect()
    }

    fn add(&mut self, part: Part) {
        let new = part.range.clone();
        self.parts
            .retain(|p| p.range.start < new.start || p.range.end > new.end);
        self.parts.insert(0, part);
        self.parts.truncate(MAX_PARTS);
    }

    /// Takes what was made in the background.
    fn receive(
        &mut self,
        syntax: &mut DocSyntax,
        registry: &mut Registry,
        doc: &Document,
        window: Option<&Window>,
        keep: &dyn Fn() -> Vec<bool>,
    ) {
        self.arrived();
        let Some(mut m) = self.making.take_if(|m| m.came.is_some()) else {
            return;
        };
        let mut made = m.came.take().expect("just seen");
        let current = doc.is_state(&m.at);
        syntax.took(&mut made, current);
        // the same tree can be quick in one place and slow in the next
        if made.quick && self.slow != Some(syntax.trees()) {
            self.slow = None;
        }
        // a language injected for the first time is loaded here
        let missing = syntax.load_missing(registry, &made);
        if missing != Missing::Nothing && !current {
            // the colours before are nearer to it
            return;
        }
        let spans = match missing {
            Missing::Here if self.slow.is_none() => {
                let spans = now(syntax, registry, window, m.range.clone(), keep);
                self.slow = spans.is_none().then(|| syntax.trees());
                spans.unwrap_or_else(|| outside(m.window.as_ref(), made.spans))
            }
            // (the window may have moved along with the text since)
            _ => outside(m.window.as_ref(), made.spans),
        };
        if std::mem::take(&mut self.lacking) {
            self.late += 1;
        }
        self.add(Part {
            range: m.range,
            spans,
            at: m.at,
            of: m.of,
            around: missing != Missing::Again,
        });
    }

    /// Moves the highlights along with the text.
    fn follow(&mut self, doc: &Document) {
        self.parts.retain_mut(|p| {
            if doc.is_state(&p.at) {
                return true;
            }
            // of another text when there are none
            let Some(edits) = doc.edits_since(&p.at) else {
                return false;
            };
            let edits = near(&edits, &p.range);
            let word: Vec<bool> = edits.iter().map(|e| goes_on(doc, e)).collect();
            p.range = moved(&p.range, edits);
            p.spans = move_spans(&p.spans, edits, &word);
            p.at = doc.text_state();
            true
        });
    }
}

/// Bytes `range` of the document as bytes of the text that is parsed.
fn inside(window: Option<&Window>, range: &Range<usize>) -> Range<usize> {
    window.map_or(range.clone(), |w| {
        w.inside(range.start)..w.inside(range.end)
    })
}

/// Spans of the text that is parsed as those of the document.
fn outside(window: Option<&Window>, mut spans: Vec<Span>) -> Vec<Span> {
    if let Some(w) = window {
        for s in &mut spans {
            (s.start, s.end) = (w.outside(s.start), w.outside(s.end));
        }
    }
    spans
}

/// The highlights of `range`; `None` when they take too long.
fn now(
    syntax: &mut DocSyntax,
    registry: &mut Registry,
    window: Option<&Window>,
    range: Range<usize>,
    keep: &dyn Fn() -> Vec<bool>,
) -> Option<Vec<Span>> {
    let keep = keep();
    let keep = |k: u32| keep.get(k as usize).copied().unwrap_or(true);
    let range = inside(window, &range);
    let spans = syntax.highlights_in_time(registry, range, &keep)?;
    Some(outside(window, spans))
}

/// Whether what `edit` put in goes on with the word before it.
fn goes_on(doc: &Document, edit: &Edit) -> bool {
    const LONGEST: usize = 64;
    (1..=LONGEST).contains(&edit.1.len())
        && doc
            .buffer()
            .text_for_range(edit.1.clone())
            .all(|t| t.chars().all(|c| c.is_alphanumeric() || c == '_'))
}

/// Those of `edits` that change `range` or what is in it. Of the ones before
/// it the last is enough: it tells how far all after it moved.
fn near<'a>(edits: &'a [Edit], range: &Range<usize>) -> &'a [Edit] {
    let first = edits.partition_point(|(old, _)| old.end < range.start);
    let last = edits.partition_point(|(old, _)| old.start <= range.end);
    &edits[first.saturating_sub(1)..last.max(first)]
}

/// `range` with all that was put in at its ends.
fn moved(range: &Range<usize>, edits: &[Edit]) -> Range<usize> {
    let (mut start, mut end) = (range.start as isize, range.end as isize);
    for (old, new) in edits {
        let by = new.end as isize - old.end as isize;
        if old.end < range.start {
            start = range.start as isize + by;
        } else if old.start <= range.start {
            start = new.start as isize;
        }
        if old.end <= range.end {
            end = range.end as isize + by;
        } else if old.start < range.end {
            // the end is inside: what is after it was not highlighted
            end = new.start as isize;
        }
    }
    let start = start.max(0) as usize;
    start..(end.max(0) as usize).max(start)
}

/// `spans` after `edits`; `word` tells of each if it goes on with the word
/// before it (or begins the one after it), which it then has the colour of.
fn move_spans(spans: &[Span], edits: &[Edit], word: &[bool]) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    // the edits that end before the span at hand
    let mut before = 0;
    let mut last_end = None;
    for s in spans {
        while edits.get(before).is_some_and(|e| e.0.end < s.start) {
            before += 1;
        }
        let shift = |i: usize| match i.checked_sub(1).map(|i| &edits[i]) {
            Some((old, new)) => new.end as isize - old.end as isize,
            None => 0,
        };
        let mut start = (s.start as isize + shift(before)) as usize;
        let mut i = before;
        // one that reaches the start
        if let Some((old, new)) = edits.get(i).filter(|e| e.0.start <= s.start) {
            let begins = old.end == s.start && word[i] && last_end != Some(s.start);
            start = if begins { new.start } else { new.end };
            if old.end >= s.end {
                last_end = Some(s.end);
                continue;
            }
            i += 1;
        }
        while edits.get(i).is_some_and(|e| e.0.end < s.end) {
            i += 1;
        }
        let end = match edits.get(i).filter(|e| e.0.start <= s.end) {
            // it ends in the middle of the span
            Some((old, new)) if old.start < s.end || word[i] => {
                if old.end == s.end && (word[i] || old.start == s.end) {
                    new.end
                } else {
                    new.start
                }
            }
            _ => (s.end as isize + shift(i)) as usize,
        };
        last_end = Some(s.end);
        if start < end {
            out.push(Span {
                start,
                end,
                key: s.key,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(spans: &[(usize, usize)], edits: &[Edit], word: bool) -> Vec<(usize, usize)> {
        let spans: Vec<Span> = spans
            .iter()
            .enumerate()
            .map(|(i, &(start, end))| Span {
                start,
                end,
                key: i as u32,
            })
            .collect();
        move_spans(&spans, edits, &vec![word; edits.len()])
            .iter()
            .map(|s| (s.start, s.end))
            .collect()
    }

    #[test]
    fn colours_move_with_the_text() {
        let spans = [(0, 3), (4, 7), (7, 8), (10, 14)];
        // nothing
        assert_eq!(after(&spans, &[], true), spans);
        // a letter after the second word: it has its colour
        let typed = (7..7, 7..8);
        assert_eq!(
            after(&spans, std::slice::from_ref(&typed), true),
            [(0, 3), (4, 8), (8, 9), (11, 15)]
        );
        // a space there
        assert_eq!(
            after(&spans, &[typed], false),
            [(0, 3), (4, 7), (8, 9), (11, 15)]
        );
        // a letter before a word
        assert_eq!(
            after(&spans, &[(10..10, 10..11)], true),
            [(0, 3), (4, 7), (7, 8), (10, 15)]
        );
        // inside one, and one taken away whole
        assert_eq!(
            after(&spans, &[(1..1, 1..3), (4..7, 6..6)], false),
            [(0, 5), (6, 7), (9, 13)]
        );
        // the last letter of a word deleted
        assert_eq!(
            after(&spans, &[(2..3, 2..2)], false),
            [(0, 2), (3, 6), (6, 7), (9, 13)]
        );
        // from the middle of one to the middle of another
        assert_eq!(after(&spans, &[(2..12, 2..3)], false), [(0, 2), (3, 5)]);
    }

    #[test]
    fn a_part_moves_with_the_text() {
        assert_eq!(moved(&(10..20), &[(3..3, 3..5)]), 12..22);
        assert_eq!(moved(&(10..20), &[(10..10, 10..11)]), 10..21);
        assert_eq!(moved(&(10..20), &[(20..20, 20..21)]), 10..21);
        assert_eq!(moved(&(10..20), &[(15..30, 15..15)]), 10..15);
        assert_eq!(moved(&(10..20), &[(0..30, 0..0)]), 0..0);
        assert_eq!(moved(&(10..20), &[(25..26, 25..25)]), 10..20);
    }

    /// Highlights that take too long are not waited for: the part that is
    /// there is given until all of it is.
    #[test]
    fn slow_colours_come_late() {
        let mut registry = Registry::new();
        let config = registry.builtin("rust").unwrap();
        let mut syntax = DocSyntax::new(&mut registry, config);
        let text = "fn item(a: u32) -> u32 { g(a, 1) }\n".repeat(2_000);
        let doc = Document::from_bytes(text.as_bytes());
        syntax.set_text(text);
        let tree = syntax.trees();
        let mut painted = Painted::default();
        let mut ask = |painted: &mut Painted, range: Range<usize>| {
            painted.spans(
                &mut syntax,
                &mut registry,
                &doc,
                None,
                range,
                (0, 0),
                &Vec::new,
            )
        };
        let all = ask(&mut painted, 0..3_000);
        assert!(!all.is_empty());
        assert_eq!(painted.late(), 0);
        // nothing of it is there
        painted.making = None;
        painted.slow = Some(tree);
        assert_eq!(ask(&mut painted, 30_000..31_000), []);
        painted.making = None;
        // the first half is
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let some = ask(&mut painted, 0..6_000);
        assert_eq!(some, all);
        while painted.late() == 0 {
            assert!(std::time::Instant::now() < end, "they never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
            ask(&mut painted, 0..6_000);
        }
        let more = ask(&mut painted, 0..6_000);
        assert!(more.len() > all.len() && more[..all.len() - 1] == all[..all.len() - 1]);
        assert_eq!(painted.late(), 1);
        // however quick these were
        assert_eq!(painted.slow, Some(tree));
    }

    /// Of many edits only those at a part are looked at.
    #[test]
    fn edits_far_from_a_part_only_move_it() {
        let every = |n: usize| -> Vec<Edit> {
            let edit = |i: usize| (i * n..i * n + 2, i * (n + 1)..i * (n + 1) + 3);
            (0..100).map(edit).collect()
        };
        for n in [3, 7, 40] {
            let edits = every(n);
            for range in [0..5, 100..130, 119..123, 290..400, 5_000..5_001] {
                let spans: Vec<Span> = (range.start..range.end)
                    .step_by(3)
                    .map(|start| Span {
                        start,
                        end: (start + 2).min(range.end),
                        key: 1,
                    })
                    .collect();
                let few = near(&edits, &range);
                assert_eq!(moved(&range, few), moved(&range, &edits));
                let word = |edits: &[Edit]| vec![true; edits.len()];
                assert_eq!(
                    move_spans(&spans, few, &word(few)),
                    move_spans(&spans, &edits, &word(&edits))
                );
            }
        }
        let few = every(40);
        assert_eq!(near(&few, &(400..440)).len(), 3);
    }

    /// Whatever is typed, once it rests the colours are those of the text.
    #[test]
    fn colours_end_up_right() {
        let mut syntax = crate::syntax::Syntax::new();
        let theme = crate::theme::Theme::new(crate::theme::Mode::Light);
        syntax.sync_theme(None, &theme);
        let lang = nex_core::lang::by_name("rust").unwrap();
        let item = "fn item(a: &str) -> u32 { let s = \"é\"; g(a, s) }\n";
        let mut doc = Document::from_bytes(item.repeat(2_000).as_bytes());
        syntax.wait(lang, &doc);
        let shown = 990..1030;
        let all: &crate::syntax::Shown = &|_| 0..usize::MAX;
        let soon = |s: &mut crate::syntax::Syntax, doc: &Document| {
            s.lines_soon(1, lang, doc, None, shown.start, shown.end, all)
        };
        let first = soon(&mut syntax, &doc);
        assert!(first.iter().all(|l| !l.is_empty()));
        for typed in ["x", "yz", "\"", "{", "\"", "\n", "// é", "\n", "fn a() {}"] {
            let at = doc.line_start(1000) + 3;
            doc.set_caret(at, false);
            doc.insert(typed);
            // drawn at once, with the colours there are
            assert!(soon(&mut syntax, &doc).iter().any(|l| !l.is_empty()));
        }
        doc.undo();
        let mut fresh = crate::syntax::Syntax::new();
        fresh.sync_theme(None, &theme);
        fresh.wait(lang, &doc);
        let lines = |s: &mut crate::syntax::Syntax| {
            s.lines(2, lang, &doc, None, shown.start, shown.end, all)
        };
        lines(&mut fresh);
        let expected = lines(&mut fresh);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while soon(&mut syntax, &doc) != expected {
            assert!(std::time::Instant::now() < end, "other colours");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
