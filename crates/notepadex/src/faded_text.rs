//! Preferences > Editing 1 > Show saved or committed text in partial opacity: the text that
//! is as in the last commit, or as in the file, stands back, and what is new
//! stands out, also within a line. In all documents or only in Markdown.
//!
//! What is not committed is found on another thread when typing pauses
//! ([`new_text`]); until then what was typed since is added to it. Where it is not known what is committed or saved (no repository,
//! a document without a file, changes brought back from an earlier session),
//! all of the text is as usual.

use crate::app::App;
use crate::workers::Making;
use egui::layers::ShapeIdx;
use egui::Shape;
use nex_core::{Document, TextState};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

pub const LIST: &str = "IDC_COMBO_FADEDTEXT";
pub const ITEMS: &[&str] = &[
    "No (default)",
    "Committed",
    "Saved",
    "Committed (Markdown only)",
    "Saved (Markdown only)",
];
/// The same in `settings.json`.
pub const NAMES: &[&str] = &[
    "no",
    "committed",
    "saved",
    "committed_markdown",
    "saved_markdown",
];

/// How much of its colour the text keeps.
pub const OPACITY: f32 = 0.45;

/// The item that is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FadedText {
    #[default]
    No,
    Committed {
        markdown_only: bool,
    },
    Saved {
        markdown_only: bool,
    },
}

impl FadedText {
    pub fn of_item(item: usize) -> Self {
        let markdown_only = item > 2;
        match item {
            1 | 3 => FadedText::Committed { markdown_only },
            2 | 4 => FadedText::Saved { markdown_only },
            _ => FadedText::No,
        }
    }
}

/// Ranges of a text, in order, none touching another.
type Ranges = Vec<(usize, usize)>;

/// Which text of a document is new, the rest stands back.
#[derive(Debug, Clone)]
pub enum Rule {
    /// All that is not committed (ranges of bytes).
    Committed(Arc<Ranges>),
    /// The unsaved changes.
    Saved,
}

/// How a line is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fading {
    None,
    All,
    /// All but these chars of it.
    But(Ranges),
}

impl Fading {
    pub fn fades(&self, at: usize) -> bool {
        match self {
            Fading::None => false,
            Fading::All => true,
            Fading::But(new) => !new.iter().any(|(a, b)| (*a..*b).contains(&at)),
        }
    }
}

/// The new text among the lines on screen.
#[derive(Debug, Clone, Default)]
pub struct Seen(Option<Ranges>);

impl Seen {
    pub fn of(rule: Option<&Rule>, doc: &Document, lines: Range<usize>) -> Self {
        Seen(rule.map(|rule| match rule {
            Rule::Saved if !doc.is_dirty() => Vec::new(),
            Rule::Saved => doc.unsaved_ranges_in(lines),
            Rule::Committed(all) => {
                let last = lines.end.saturating_sub(1).max(lines.start);
                let from = doc.char_to_offset(doc.line_start(lines.start));
                let to = doc.char_to_offset(doc.line_end(last));
                let char_at = |at: usize| doc.offset_to_char(at.clamp(from, to));
                let first = all.partition_point(|r| r.1 <= from);
                let near = all[first..].iter().take_while(|r| r.0 < to);
                near.map(|r| (char_at(r.0), char_at(r.1))).collect()
            }
        }))
    }

    /// Of the line of `len` chars from `start` on.
    pub fn line(&self, start: usize, len: usize) -> Fading {
        let Some(new) = &self.0 else {
            return Fading::None;
        };
        let first = new.partition_point(|r| r.1 <= start);
        let here: Ranges = new[first..]
            .iter()
            .take_while(|r| r.0 < start + len)
            .map(|r| (r.0.max(start) - start, r.1.min(start + len) - start))
            .filter(|r| r.0 < r.1)
            .collect();
        match here[..] {
            [] => Fading::All,
            [(0, end)] if end == len => Fading::None,
            _ => Fading::But(here),
        }
    }
}

/// What is known of the documents that were on screen, by tab.
#[derive(Debug, Default)]
pub struct Known(HashMap<u64, New>);

/// What is not committed of a document. The ranges are bytes here.
#[derive(Debug)]
struct New {
    /// The committed text it is compared with.
    base: Arc<String>,
    /// The text that was compared last, its revision and what is new in it;
    /// none before the first time.
    found: Option<(TextState, u64, Ranges)>,
    /// The one that is being compared.
    making: Option<(Making<Ranges>, TextState, u64)>,
    /// What is new at a revision: what was found, and typed since.
    now: Option<(u64, Arc<Ranges>)>,
}

/// Longer documents are left as they are.
const MOST: usize = 4 << 20;

/// The rule for the document of tab `doc_index`, shown in tab `index`.
pub fn rule(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    doc_index: usize,
    chosen: FadedText,
) -> Option<Rule> {
    let (FadedText::Committed { markdown_only } | FadedText::Saved { markdown_only }) = chosen
    else {
        return None;
    };
    // a comparison shows changes of its own
    if app.tabs[index].view.compare.is_some()
        || (markdown_only && !crate::markdown::is_markdown(app, doc_index))
    {
        return None;
    }
    let tab = &app.tabs[doc_index];
    let doc = &tab.doc;
    let path = doc.path.as_deref().filter(|_| !doc.is_outside())?;
    if matches!(chosen, FadedText::Saved { .. }) {
        return doc.unsaved_lines_known().then_some(Rule::Saved);
    }
    let base = app.git.committed(path)?;
    if doc.len_bytes() > MOST || base.len() > MOST {
        return None;
    }
    let (id, revision) = (tab.id, doc.revision());
    let busy = app.pace.busy(id, doc);
    let known = &mut app.faded_text.0;
    known.retain(|id, _| app.tabs.iter().any(|t| t.id == *id));
    let new = known.entry(id).or_insert_with(|| New::of(&base));
    if !Arc::ptr_eq(&new.base, &base) {
        *new = New::of(&base);
    }
    if let Some(made) = new.making.as_ref().and_then(|m| m.0.take()) {
        let (_, text, revision) = new.making.take()?;
        // (when it failed, nothing is new: it is not tried again and again)
        new.found = Some((text, revision, made.unwrap_or_default()));
        new.now = None;
    }
    let old = new.found.as_ref().is_none_or(|f| f.1 != revision);
    if old && new.making.is_none() && !busy {
        let (text, base) = (doc.frozen_text(), base.clone());
        let work = move || new_text(&base, &text.into_text());
        new.making = Some((Making::start(ctx, work), doc.text_state(), revision));
    }
    if new.now.as_ref().is_none_or(|n| n.0 != revision) {
        let (text, _, ranges) = new.found.as_ref()?;
        // (none when it was read anew: soon it is known again)
        let edits = doc.edits_since(text)?;
        new.now = Some((revision, Arc::new(moved(ranges, &edits))));
    }
    new.now.as_ref().map(|n| Rule::Committed(n.1.clone()))
}

impl New {
    fn of(base: &Arc<String>) -> Self {
        New {
            base: base.clone(),
            found: None,
            making: None,
            now: None,
        }
    }
}

/// Where `ranges` are after `edits` (what was replaced and by what, in
/// order), and what these put in.
fn moved(ranges: &Ranges, edits: &[(Range<usize>, Range<usize>)]) -> Ranges {
    if edits.is_empty() {
        return ranges.clone();
    }
    // of a place in what was replaced: its end, or its start
    let place = |at: usize, end: bool| {
        let n = edits.partition_point(|e| e.0.end <= at);
        match edits.get(n) {
            Some((old, new)) if old.start < at => match end {
                true => new.start,
                false => new.end,
            },
            _ if n == 0 => at,
            _ => at - edits[n - 1].0.end + edits[n - 1].1.end,
        }
    };
    let mut all: Ranges = (ranges.iter())
        .map(|r| (place(r.0, false), place(r.1, true)))
        .chain(edits.iter().map(|e| (e.1.start, e.1.end)))
        .collect();
    all.sort_unstable();
    let mut out = Ranges::new();
    for (from, to) in all {
        push(&mut out, from, to);
    }
    out
}

/// What of `now` is not in `base`: whole lines, and in the lines that were
/// changed the words, or the letters put into one. In bytes.
pub fn new_text(base: &str, now: &str) -> Ranges {
    let limit = || Some(web_time::Instant::now() + std::time::Duration::from_millis(500));
    let lines = |text| -> Vec<&str> { str::split_inclusive(text, '\n').collect() };
    let (old, new) = (lines(base), lines(now));
    // (the line endings of a checkout differ from those in the repository)
    let bare = |l: &[&'_ str]| -> Vec<String> {
        let end = |l: &&str| l.trim_end_matches(['\r', '\n']).to_string();
        l.iter().map(end).collect()
    };
    let (a, b) = (bare(&old), bare(&new));
    let mut starts = vec![0];
    for l in &new {
        starts.push(starts[starts.len() - 1] + l.len());
    }
    let mut out = Ranges::new();
    let ops = similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &a, &b, limit());
    // The blocks that differ, by lines of both texts. Empty lines and single
    // brackets between two of them are the same by chance: they would keep a
    // line from being compared with what it was.
    let mut blocks: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    let mut apart = true;
    for op in ops {
        let (tag, o, n) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            let ink = a[o].iter().map(|l| l.trim().chars().count());
            apart = ink.sum::<usize>() > 3;
            continue;
        }
        match blocks.last_mut().filter(|_| !apart) {
            Some(last) => (last.0.end, last.1.end) = (o.end, n.end),
            None => blocks.push((o, n)),
        }
        apart = false;
    }
    for (o, n) in blocks {
        if o.is_empty() {
            push(&mut out, starts[n.start], starts[n.end]);
            continue;
        }
        for (from, to) in new_words(&a[o].join("\n"), &new[n.clone()].concat(), limit()) {
            push(&mut out, starts[n.start] + from, starts[n.start] + to);
        }
    }
    out
}

/// The same of some lines that took the place of others.
fn new_words(was: &str, is: &str, limit: Option<web_time::Instant>) -> Ranges {
    use similar::DiffOp;
    let (a, b) = (crate::compare::words(was), crate::compare::words(is));
    let ink = |words: &[&str]| -> usize {
        let count = |w: &&str| w.chars().filter(|c| !c.is_whitespace()).count();
        words.iter().map(count).sum()
    };
    let mut starts = vec![0];
    for w in &b {
        starts.push(starts[starts.len() - 1] + w.len());
    }
    let mut out = Ranges::new();
    let mut kept = 0;
    let ops = similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &a, &b, limit);
    for op in ops {
        match op {
            DiffOp::Equal {
                new_index: n, len, ..
            } => kept += ink(&b[n..n + len]),
            DiffOp::Delete { .. } => {}
            DiffOp::Insert {
                new_index: n,
                new_len,
                ..
            } => push(&mut out, starts[n], starts[n + new_len]),
            DiffOp::Replace {
                old_index: o,
                old_len,
                new_index: n,
                new_len,
            } => {
                let (old, new) = (a[o..o + old_len].concat(), b[n..n + new_len].concat());
                let same = |(x, y): &(char, char)| x == y;
                let bytes = |(c, _): (char, char)| c.len_utf8();
                let both = old.chars().zip(new.chars());
                let head: usize = both.take_while(same).map(bytes).sum();
                let both = (old[head..].chars().rev()).zip(new[head..].chars().rev());
                let tail: usize = both.take_while(same).map(bytes).sum();
                let (from, to) = (starts[n], starts[n + new_len]);
                // letters were put into a word, or taken out of it; else it
                // is another word
                if head + tail == old.len() || head + tail == new.len() {
                    kept += head + tail;
                    push(&mut out, from + head, to - tail);
                } else {
                    push(&mut out, from, to);
                }
            }
        }
    }
    // other lines altogether, which only share a few words by chance
    if kept * 5 < ink(&a).min(ink(&b)) {
        return vec![(0, starts[b.len()])];
    }
    out
}

/// Adds a range that is not before the last one, joining the two when they
/// touch.
fn push(all: &mut Ranges, from: usize, to: usize) {
    match all.last_mut() {
        _ if from >= to => {}
        Some(last) if last.1 >= from => last.1 = last.1.max(to),
        _ => all.push((from, to)),
    }
}

/// Fades what was painted as the shapes `rows` (the text, and the lines and
/// signs in it, but not what is behind it) and `figures` (all of it).
pub fn fade(painter: &egui::Painter, rows: &[Range<usize>], figures: &[Range<usize>]) {
    if rows.is_empty() && figures.is_empty() {
        return;
    }
    painter.ctx().graphics_mut(|g| {
        let list = g.entry(painter.layer_id());
        for i in rows.iter().cloned().flatten() {
            list.mutate_shape(ShapeIdx(i), |c| fade_text(&mut c.shape));
        }
        for i in figures.iter().cloned().flatten() {
            list.mutate_shape(ShapeIdx(i), |c| fade_all(&mut c.shape));
        }
    });
}

/// The number the next shape gets.
pub fn next_shape(painter: &egui::Painter) -> usize {
    let layer = painter.layer_id();
    let next = |g: &egui::layers::GraphicLayers| g.get(layer).map_or(0, |l| l.next_idx().0);
    painter.ctx().graphics(next)
}

fn fade_text(shape: &mut Shape) {
    match shape {
        Shape::Vec(all) => all.iter_mut().for_each(fade_text),
        Shape::Text(t) => t.opacity_factor *= OPACITY,
        Shape::LineSegment { .. } | Shape::Circle(_) => fade_all(shape),
        _ => {}
    }
}

fn fade_all(shape: &mut Shape) {
    match shape {
        Shape::Vec(all) => all.iter_mut().for_each(fade_all),
        Shape::Text(t) => t.opacity_factor *= OPACITY,
        _ => egui::epaint::shape_transform::adjust_colors(shape, |c| {
            *c = c.gamma_multiply(OPACITY);
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_has_a_name() {
        assert_eq!(ITEMS.len(), NAMES.len());
        let all: Vec<_> = (0..ITEMS.len()).map(FadedText::of_item).collect();
        let (committed, saved) = (
            |markdown_only| FadedText::Committed { markdown_only },
            |markdown_only| FadedText::Saved { markdown_only },
        );
        let want = [
            FadedText::No,
            committed(false),
            saved(false),
            committed(true),
            saved(true),
        ];
        assert_eq!(all, want);
    }

    /// `now` with each piece of its new text in brackets.
    fn told(base: &str, now: &str) -> String {
        let mut out = String::new();
        let mut at = 0;
        for (a, b) in new_text(base, now) {
            out += &format!("{}[{}]", &now[at..a], &now[a..b]);
            at = b;
        }
        out + &now[at..]
    }

    #[test]
    fn only_what_was_put_in_is_new() {
        let mut wrong = Vec::new();
        for (base, want) in [
            ("a b c\n", "a b c\n"),
            // lines, and line endings that do not count
            ("one\nthree\n", "one\r\n[two\r\n]three\r\n"),
            // words in a line, at its start and at its end
            ("The fox jumps.", "The [quick ]fox jumps[ high]."),
            ("fox jumps", "[A ]fox jumps[ here]"),
            // letters in a word, and another word
            ("one colour here", "one colour[s] here"),
            ("one colours here", "one colour here"),
            ("the cat sat", "the [dog] sat"),
            ("naïve čaj", "naïve [dobrý ]čaj"),
            // a line that was changed beside new ones
            ("one two three\nend\n", "one two [and ]three[\nmore\n]end\n"),
            ("hi", "hi[ and a long sentence that goes on after it]"),
            // two of them, with an empty line in between and one after them
            (
                "one\n\nlong line here\n",
                "one[ two]\n\nlong [new ]line here[\n\nlast]",
            ),
            // another text altogether
            (
                "alpha, bravo charlie delta\n",
                "[seven, eight nine ten eleven\n]",
            ),
            ("", "[all]"),
        ] {
            let is = told(base, &want.replace(['[', ']'], ""));
            if is != want {
                wrong.push(format!("{is:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn what_is_typed_is_new_at_once() {
        let mut doc = Document::from_text("The fox jumps over the dog.\nNext\n");
        let then = doc.text_state();
        // "fox" is new already
        let known = vec![(4, 7)];
        let told = |doc: &Document| moved(&known, &doc.edits_since(&then).unwrap());
        assert_eq!(told(&doc), known);
        doc.replace_range(0, 0, "č ");
        assert_eq!(told(&doc), [(0, 3), (7, 10)]);
        // in it, and after it
        doc.replace_range(7, 7, "xx");
        assert_eq!(told(&doc), [(0, 3), (7, 12)]);
        doc.replace_range(11, 11, " now");
        assert_eq!(told(&doc), [(0, 3), (7, 16)]);
        // taken out with what is around it
        doc.replace_range(4, 17, "");
        assert_eq!(told(&doc), [(0, 3)]);
    }

    #[test]
    fn lines_are_cut() {
        let doc = Document::from_text("one two\n\nthree\nfour\n");
        let rule = Rule::Committed(Arc::new(vec![(4, 14)]));
        let seen = Seen::of(Some(&rule), &doc, 0..4);
        assert_eq!(seen.line(0, 7), Fading::But(vec![(4, 7)]));
        assert_eq!(seen.line(9, 5), Fading::None);
        assert_eq!(seen.line(15, 4), Fading::All);
        assert_eq!(Seen::of(None, &doc, 0..4).line(0, 7), Fading::None);
        // unsaved, and undone
        let mut doc = Document::from_text("one two\n");
        let line = |doc: &Document| Seen::of(Some(&Rule::Saved), doc, 0..1).line(0, 9);
        assert_eq!(line(&doc), Fading::All);
        doc.replace_range(3, 3, " a");
        assert_eq!(line(&doc), Fading::But(vec![(3, 5)]));
        doc.undo();
        assert_eq!(line(&doc), Fading::All);
    }
}
