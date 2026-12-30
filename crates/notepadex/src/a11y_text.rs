//! The whole text of a document for a screen reader.
//!
//! AccessKit's tree holds a text field's text as runs of at most 255
//! characters, each a node. Every line of the document has its runs, so a
//! screen reader reads on past what is on screen, as NVDA's Say All and
//! VoiceOver's reading do. egui describes the whole window on every frame;
//! for the lines of a long document that would take longer than a key press
//! may. So the runs go beside what egui describes: all of them once, and
//! then those that changed ([`deliver`]). A screen reader's tree keeps the
//! nodes an update does not name.
//!
//! The lines on screen also say where they are, for a screen reader that
//! follows the mouse or draws a frame around what it reads. The others have
//! no place, which is how a text off the screen is told apart.
//!
//! What is underlined on the lines on screen, an error or a misspelt word, is
//! a run of its own that says so ([`Cut`]): a screen reader that tells how a
//! text looks finds it there. In the web app the line says it as a whole.
//!
//! The runs hang in blocks of some hundred lines, so that a line more or
//! less is one short list that changes and not one as long as the document.
//!
//! Of a document past [`MAX_LINES`] or [`MAX_CHARS`] a screen reader gets
//! the part around the caret, which moves along with it.

use crate::line_notes::{Mark, Marks, What};
use crate::wrap::Layout;
use egui::accesskit::{self, Node, NodeId, Role, TextPosition};
use egui::{Context, Id, Pos2, ViewportId};
use nex_core::{Change, Document, TextState};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

/// Documents up to this size are given whole. In the web app each line is an
/// element of the page, which takes more than a node of AccessKit's.
const MAX_LINES: usize = if crate::platform::IS_WEB {
    50_000
} else {
    200_000
};
const MAX_CHARS: usize = if crate::platform::IS_WEB {
    4 << 20
} else {
    16 << 20
};

/// The characters of a run: AccessKit counts the words in it in a byte.
const RUN: usize = 255;
/// The characters of a line that are given.
const MAX_LINE: usize = 4 << 20;
/// The characters of a line on screen that say where they are.
const MAX_PLACED: usize = 20_000;
/// The lines on screen that do: more only when lines are folded away.
const MAX_VISIBLE: usize = 400;
/// The lines of a block; one of twice as many is split.
const BLOCK: usize = 256;

// ---- the ids of the nodes ------------------------------------------------------

/// What the ids of the runs and blocks begin with. egui's own are hashes,
/// as unlikely to be one of these as to be one another.
const MAGIC: u64 = 0xEC << 56;
const EDITORS: u64 = 1 << 12;
const KEYS: u32 = 1 << 28;
/// In place of a run's number: the id is a block's.
const IS_BLOCK: u64 = 0xFFFF;

fn node_id(editor: u64, key: u32, run: u64) -> NodeId {
    NodeId(MAGIC | editor << 44 | u64::from(key) << 16 | run)
}

/// The editor, line and run of an id made by [`node_id`].
fn parts(id: NodeId) -> Option<(u64, u32, u64)> {
    let id = id.0;
    (id & (0xFF << 56) == MAGIC).then_some((
        (id >> 44) & (EDITORS - 1),
        (id >> 16) as u32 & (KEYS - 1),
        id & 0xFFFF,
    ))
}

/// Whether the node is a line of a document, or a block of lines.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn is_line(id: NodeId) -> bool {
    parts(id).is_some()
}

// ---- what is given ---------------------------------------------------------------

/// Where the lines of an editor are on screen.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub lay: &'a Layout,
    /// The left of the first column and the top of the first row, in points.
    pub origin: Pos2,
    pub row_h: f32,
    pub col_w: f32,
    pub tab: usize,
    /// The widths of the characters, in a font that is not monospaced.
    pub advances: Option<&'static crate::proportional::Advances>,
    /// What is underlined on them.
    pub marks: Option<&'a Marks>,
}

/// The headings and functions of a document: their lines and levels (1 is
/// the outermost), and the revision of the document they are of.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Headings {
    pub found: Found,
    pub levels: BTreeMap<usize, u8>,
}

/// What headings were found in: the revision of the document, its language,
/// and the outline of its syntax tree (its address), which comes later when
/// the grammar has to be fetched.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub revision: u64,
    pub language: &'static str,
    pub outline: usize,
}

impl Headings {
    /// The headings and functions of a document, whose names are indented by two
    /// spaces a level ([`crate::panels::document_symbols`]).
    pub fn of(found: Found, symbols: &[crate::panels::Symbol]) -> Headings {
        let mut levels = BTreeMap::new();
        for s in symbols {
            let depth = (s.name.len() - s.name.trim_start().len()) / 2;
            levels.entry(s.line).or_insert(1 + depth.min(5) as u8);
        }
        Headings { found, levels }
    }
}

/// What a line's place depends on.
pub type Spot = [u32; 7];

/// Where the lines of a text are on screen: in rows of the editor, or
/// anywhere on the pages of a PDF.
pub trait Places {
    /// Whether the line is drawn at all.
    fn shows(&self, line: usize) -> bool;
    /// Another value when the line is at another place.
    fn spot(&self, line: usize) -> Spot;
    fn place(&self, line: usize, text: &str) -> Placed;
    /// What is underlined on the lines.
    fn marks(&self) -> Option<&Marks> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    key: u32,
    runs: u16,
    /// The level of a heading or function, 0 for another line.
    level: u8,
}

#[derive(Debug)]
struct Block {
    key: u32,
    lines: Vec<Line>,
}

/// A line on which something is underlined.
#[derive(Debug)]
struct Cut {
    marks: Vec<Mark>,
    /// Where its runs start, in characters: also where a mark starts or ends.
    starts: Vec<usize>,
    /// The marks are said by the line and not each by its own runs.
    whole: bool,
}

impl Cut {
    fn new(marks: &[Mark], given: usize, split: bool) -> Cut {
        let mut edges: Vec<usize> = vec![0];
        if split {
            let ends = marks.iter().flat_map(|m| [m.range.start, m.range.end]);
            edges.extend(ends.filter(|e| *e < given));
            edges.sort_unstable();
            edges.dedup();
        }
        let ends = edges.iter().skip(1).copied().chain([given]);
        let starts = edges
            .iter()
            .zip(ends)
            .flat_map(|(a, b)| (*a..b.max(a + 1)).step_by(RUN))
            .collect();
        Cut {
            marks: marks.to_vec(),
            starts,
            whole: !split,
        }
    }

    /// Says on `node`, run `run` of the line, what is underlined there. The
    /// marks are in the order of their importance.
    fn tell(&self, node: &mut Node, run: usize) {
        let here = |m: &&Mark| match self.whole {
            true => run == 0,
            false => m.range.contains(&self.starts[run]),
        };
        let mut texts: Vec<&str> = Vec::new();
        for mark in self.marks.iter().filter(here) {
            match mark.what {
                What::Spelling => node.set_is_spelling_error(),
                What::Grammar => node.set_is_grammar_error(),
                What::Error => node.set_invalid(accesskit::Invalid::True),
                _ => {}
            }
            if !texts.contains(&mark.text.as_str()) {
                texts.push(&mark.text);
            }
        }
        let Some(first) = self.marks.iter().find(here) else {
            return;
        };
        node.set_description(texts.join(". "));
        let [red, green, blue, _] = first.what.colour().to_array();
        node.set_underline(accesskit::TextDecoration {
            style: accesskit::TextDecorationStyle::Wavy,
            color: accesskit::Color {
                red,
                green,
                blue,
                alpha: 255,
            },
        });
    }
}

/// Where run `run` of a line starts.
fn run_start(cut: Option<&Cut>, run: usize) -> usize {
    match cut {
        Some(c) => c.starts[run.min(c.starts.len() - 1)],
        None => run * RUN,
    }
}

/// The most of a document that is given.
#[derive(Clone, Copy, Debug)]
struct Limits {
    lines: usize,
    chars: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            lines: MAX_LINES,
            chars: MAX_CHARS,
        }
    }
}

/// The text of one editor as a screen reader has it.
#[derive(Debug, Default)]
struct Model {
    number: u64,
    limits: Limits,
    /// The text the lines are of. `None`: they are of none.
    text: Option<TextState>,
    /// The first of the lines given.
    first: usize,
    blocks: Vec<Block>,
    next_key: u32,
    /// The lines that say where they are.
    placed: HashMap<u32, Spot>,
    /// Those of them on which something is underlined.
    cuts: HashMap<u32, Cut>,
    headings: Option<Found>,
    /// What a screen reader does not have yet: at first everything.
    pending: HashMap<NodeId, Node>,
}

/// The editors shown.
#[derive(Default)]
struct Store {
    models: HashMap<NodeId, Model>,
    next_number: u64,
    limits: Limits,
    /// When something was last delivered.
    #[cfg(target_os = "linux")]
    delivered: Option<std::time::Instant>,
}

fn store(ctx: &Context) -> Arc<Mutex<Store>> {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<Mutex<Store>>>(Id::unique("notepadex-a11y-text"))
            .clone()
    })
}

fn lock(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|poisoned| {
        // a panic in the middle of a change: all of it is given again
        let mut store = poisoned.into_inner();
        store.models.clear();
        store
    })
}

/// The first line given and the line after the last of `len`, for a caret
/// on line `caret`.
fn window(doc: &Document, caret: usize, most: Limits) -> Range<usize> {
    let lines = doc.len_lines();
    if lines <= most.lines && doc.len_chars() <= most.chars {
        return 0..lines;
    }
    let at = doc.line_start(caret);
    let first = doc.line_of(at.saturating_sub(most.chars / 4));
    let last = doc.line_of((at + most.chars / 4).min(doc.len_chars()));
    let half = (most.lines / 4).max(1);
    first.max(caret.saturating_sub(half))..(last + 1).min(caret + half)
}

/// The texts of `lines`, without their line endings.
fn texts(doc: &Document, lines: Range<usize>) -> Vec<String> {
    if doc.cr_breaks() || lines.len() < 8 {
        return lines.map(|l| doc.line_text(l)).collect();
    }
    let mut out = Vec::with_capacity(lines.len());
    for a in lines.clone().step_by(4096) {
        let b = (a + 4096).min(lines.end);
        let text = doc.slice(doc.line_start(a), doc.line_end(b - 1));
        let before = out.len();
        out.extend(
            text.split('\n')
                .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()),
        );
        if out.len() - before != b - a {
            out.truncate(before);
            out.extend((a..b).map(|l| doc.line_text(l)));
        }
    }
    out
}

/// The characters of a line that are given, its break counted.
fn given(text: &str, breaks: bool) -> usize {
    let len = if text.len() <= RUN {
        text.chars().count()
    } else {
        text.chars().take(MAX_LINE).count()
    };
    len + usize::from(breaks)
}

fn runs_of(given: usize) -> u16 {
    given.div_ceil(RUN).max(1) as u16
}

/// The left edge and width of each character of a line, and its top and
/// bottom, in points. The line's break is one of the characters.
pub struct Placed {
    pub x: Vec<(f32, f32)>,
    pub top: f32,
    pub bottom: f32,
}

impl Places for Place<'_> {
    fn marks(&self) -> Option<&Marks> {
        self.marks
    }

    fn shows(&self, line: usize) -> bool {
        self.lay.row_count(line) > 0
    }

    fn spot(&self, line: usize) -> Spot {
        let rows = self.lay.row_count(line);
        // where the second row starts tells one way to wrap from another
        let second = match rows {
            0 | 1 => 0,
            _ => self.lay.segment(line, 1, 0).0,
        };
        [
            self.origin.x.to_bits(),
            (self.origin.y + self.lay.row_of_line(line) as f32 * self.row_h).to_bits(),
            self.row_h.to_bits(),
            self.col_w.to_bits(),
            self.tab as u32,
            rows as u32,
            second as u32,
        ]
    }

    fn place(&self, line: usize, text: &str) -> Placed {
        let top = self.origin.y + self.lay.row_of_line(line) as f32 * self.row_h;
        let rows = self.lay.row_count(line);
        let len = text.chars().count();
        // the segment, where it ends, its first column and its indent
        let mut seg = (0, self.lay.segment(line, 0, len).1, 0usize, 0usize);
        let mut x = Vec::new();
        let columns = crate::editor::columns(text.chars().take(MAX_PLACED), 0, self.tab);
        for (i, (_, from, to)) in columns.enumerate() {
            while i >= seg.1 && seg.0 + 1 < rows {
                let n = seg.0 + 1;
                seg = (
                    n,
                    self.lay.segment(line, n, len).1,
                    from,
                    self.lay.indent(line, n),
                );
            }
            let col = (from - seg.2.min(from) + seg.3) as f32;
            x.push((
                self.origin.x + col * self.col_w,
                (to - from) as f32 * self.col_w,
            ));
        }
        if let Some(a) = self.advances {
            let rows = (0..rows.max(1)).map(|n| {
                let left = self.origin.x + self.lay.indent(line, n) as f32 * self.col_w;
                (self.lay.segment(line, n, len).0, left)
            });
            a.place(text, rows, self.tab, &mut x);
        }
        // the line break, after the last character
        let end = x.last().map_or(self.origin.x, |(x, w)| x + w);
        x.push((end, 0.0));
        Placed {
            x,
            top,
            bottom: top + rows.max(1) as f32 * self.row_h,
        }
    }
}

/// The runs of a line of `text`.
fn runs(
    editor: u64,
    line: Line,
    text: &str,
    breaks: bool,
    placed: Option<&Placed>,
    cut: Option<&Cut>,
) -> Vec<(NodeId, Node)> {
    let count = u64::from(line.runs);
    let mut chars = text.chars().take(MAX_LINE).chain(breaks.then_some('\n'));
    let mut after_word = false;
    (0..count)
        .map(|run| {
            let mut node = Node::new(Role::TextRun);
            node.set_text_direction(accesskit::TextDirection::LeftToRight);
            if run > 0 {
                node.set_previous_on_line(node_id(editor, line.key, run - 1));
            }
            if run + 1 < count {
                node.set_next_on_line(node_id(editor, line.key, run + 1));
            }
            if line.level > 0 {
                node.set_level(line.level.into());
            }
            let mut value = String::new();
            let mut lengths = Vec::new();
            let mut words = Vec::new();
            let from = run_start(cut, run as usize);
            let most = match cut {
                Some(c) => c.starts.get(run as usize + 1).map_or(RUN, |n| n - from),
                None => RUN,
            };
            for (i, c) in chars.by_ref().take(most).enumerate() {
                // the first word of a line needs no telling
                let word = c.is_alphanumeric() || c == '_';
                if word && after_word {
                    words.push(i as u8);
                }
                after_word = !word;
                value.push(c);
                lengths.push(c.len_utf8() as u8);
            }
            let cells = placed.and_then(|p| Some((p, p.x.get(from..from + lengths.len())?)));
            if let Some((p, cells)) = cells {
                let left = cells.iter().map(|c| c.0).fold(f32::MAX, f32::min);
                let right = cells.iter().map(|c| c.0 + c.1).fold(f32::MIN, f32::max);
                let left = if cells.is_empty() { p.x[0].0 } else { left };
                node.set_bounds(accesskit::Rect {
                    x0: left.into(),
                    y0: p.top.into(),
                    x1: right.max(left).into(),
                    y1: p.bottom.into(),
                });
                node.set_character_positions(cells.iter().map(|c| c.0 - left).collect::<Vec<_>>());
                node.set_character_widths(cells.iter().map(|c| c.1).collect::<Vec<_>>());
            }
            node.set_value(value);
            node.set_character_lengths(lengths);
            node.set_word_starts(words);
            if let Some(cut) = cut {
                cut.tell(&mut node, run as usize);
            }
            (node_id(editor, line.key, run), node)
        })
        .collect()
}

impl Model {
    fn new(number: u64, limits: Limits) -> Model {
        Model {
            number,
            limits,
            headings: None,
            ..Default::default()
        }
    }

    fn len(&self) -> usize {
        self.blocks.iter().map(|b| b.lines.len()).sum()
    }

    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.blocks.iter().flat_map(|b| &b.lines)
    }

    /// The block of the line `at` (counted from the first given), and which
    /// of its lines that is.
    fn find(&self, mut at: usize) -> Option<(usize, usize)> {
        for (i, b) in self.blocks.iter().enumerate() {
            if at < b.lines.len() {
                return Some((i, at));
            }
            at -= b.lines.len();
        }
        None
    }

    fn line(&self, line: usize) -> Option<Line> {
        let (b, i) = self.find(line.checked_sub(self.first)?)?;
        Some(self.blocks[b].lines[i])
    }

    fn key(&mut self) -> u32 {
        let key = self.next_key;
        self.next_key += 1;
        key
    }

    /// Gives `line`, which is line `number` of `doc`.
    fn give(&mut self, line: Line, text: &str, breaks: bool, placed: Option<&Placed>) {
        let cut = self.cuts.get(&line.key);
        self.pending
            .extend(runs(self.number, line, text, breaks, placed, cut));
    }

    /// Takes back the runs of `line` from number `from` on, if they were
    /// not given yet. The others go with the block's list of them.
    fn forget(&mut self, line: Line, from: u16) {
        for run in from..line.runs {
            self.pending
                .remove(&node_id(self.number, line.key, run.into()));
        }
        self.placed.remove(&line.key);
        self.cuts.remove(&line.key);
    }

    /// Takes over what is underlined on line `number`: true when that is
    /// something else than before, and the line is to be given again.
    fn mark(&mut self, number: usize, given: usize, marks: Option<(&[Mark], bool)>) -> bool {
        let Some((block, i)) = number.checked_sub(self.first).and_then(|at| self.find(at)) else {
            return false;
        };
        let line = self.blocks[block].lines[i];
        let known = self.cuts.get(&line.key).map(|c| c.marks.as_slice());
        if known == marks.map(|m| m.0) {
            return false;
        }
        let cut = marks.map(|(marks, split)| Cut::new(marks, given, split));
        let runs = cut
            .as_ref()
            .map_or_else(|| runs_of(given), |c| c.starts.len() as u16);
        match cut {
            Some(cut) => self.cuts.insert(line.key, cut),
            None => self.cuts.remove(&line.key),
        };
        if runs != line.runs {
            for run in runs..line.runs {
                self.pending
                    .remove(&node_id(self.number, line.key, run.into()));
            }
            self.blocks[block].lines[i].runs = runs;
            self.give_block(block);
        }
        true
    }

    /// Gives the list of the runs of block `i`.
    fn give_block(&mut self, i: usize) {
        let block = &self.blocks[i];
        let mut node = Node::new(Role::GenericContainer);
        node.set_children(
            block
                .lines
                .iter()
                .flat_map(|l| (0..l.runs).map(|r| node_id(self.number, l.key, r.into())))
                .collect::<Vec<_>>(),
        );
        let id = node_id(self.number, block.key, IS_BLOCK);
        self.pending.insert(id, node);
    }

    /// New lines for the lines `range` of `doc`, the first of them in place
    /// of `old`.
    fn make(&mut self, doc: &Document, range: Range<usize>, old: &[Line]) -> Vec<Line> {
        let last = doc.len_lines() - 1;
        let mut out = Vec::with_capacity(range.len());
        for (i, text) in texts(doc, range.clone()).into_iter().enumerate() {
            let breaks = range.start + i < last;
            let before = old.get(i).copied();
            let line = Line {
                key: before.map_or_else(|| self.key(), |l| l.key),
                runs: runs_of(given(&text, breaks)),
                level: before.map_or(0, |l| l.level),
            };
            if let Some(before) = before {
                self.forget(before, line.runs);
            }
            self.give(line, &text, breaks, None);
            out.push(line);
        }
        for gone in old.iter().skip(out.len()) {
            self.forget(*gone, 0);
        }
        out
    }

    /// `lines` in blocks, the first of them block `key`.
    fn blocks(&mut self, lines: Vec<Line>, key: Option<u32>) -> Vec<Block> {
        let size = if lines.len() <= 2 * BLOCK {
            2 * BLOCK
        } else {
            BLOCK
        };
        let mut key = key;
        lines
            .chunks(size)
            .map(|c| Block {
                key: key.take().unwrap_or_else(|| self.key()),
                lines: c.to_vec(),
            })
            .collect()
    }

    /// Everything anew.
    fn rebuild(&mut self, doc: &Document, caret: usize) {
        *self = Model {
            next_key: if self.next_key > KEYS / 2 {
                0
            } else {
                self.next_key
            },
            ..Model::new(self.number, self.limits)
        };
        let range = window(doc, caret, self.limits);
        self.first = range.start;
        let lines = self.make(doc, range, &[]);
        self.blocks = self.blocks(lines, None);
        for i in 0..self.blocks.len() {
            self.give_block(i);
        }
    }

    /// Brings the lines from the text they are of to the one of now. False
    /// when that is more than some lines among those given.
    fn change(&mut self, doc: &Document, c: &Change) -> bool {
        let (a, b, now) = (c.start_point.0, c.old_end_point.0, c.new_end_point.0);
        let end = self.first + self.len();
        if b < self.first {
            self.first = self.first - b + now;
            return true;
        }
        if a >= end {
            return true;
        }
        let limit = 2 * self.limits.lines.max(end - self.first);
        if a < self.first || b >= end || now - a > limit || self.next_key > KEYS / 2 {
            return false;
        }
        let (Some((i, from)), Some((j, to))) =
            (self.find(a - self.first), self.find(b - self.first))
        else {
            return false;
        };
        let mut lines = self.blocks[i].lines[..from].to_vec();
        let rest = self.blocks[j].lines[to + 1..].to_vec();
        let old: Vec<Line> = self
            .lines()
            .skip(a - self.first)
            .take(b - a + 1)
            .copied()
            .collect();
        let new = self.make(doc, a..now + 1, &old);
        // the same runs as before: no list of them changes
        let same = new == old;
        lines.extend(new);
        lines.extend(rest);
        if same && i == j {
            self.blocks[i].lines = lines;
            return true;
        }
        for gone in &self.blocks[i..=j] {
            self.pending
                .remove(&node_id(self.number, gone.key, IS_BLOCK));
        }
        let first = self.blocks[i].key;
        let blocks = self.blocks(lines, Some(first));
        let changed = i..i + blocks.len();
        self.blocks.splice(i..=j, blocks);
        for i in changed {
            self.give_block(i);
        }
        true
    }

    /// Whether the lines given are still the ones to give for a caret on
    /// line `caret`.
    fn fits(&self, doc: &Document, caret: usize) -> bool {
        let (lines, most) = (doc.len_lines(), self.limits);
        let (first, end) = (self.first, self.first + self.len());
        if (first, end) == (0, lines) {
            // a little past the limit is no reason to take lines back
            return lines <= most.lines / 4 * 5 && doc.len_chars() <= most.chars / 4 * 5;
        }
        let margin = (end - first) / 8;
        let small = lines <= most.lines && doc.len_chars() <= most.chars;
        !small
            && end - first <= most.lines
            && (first == 0 || caret >= first + margin)
            && (end == lines || caret + margin < end)
            && (first..end).contains(&caret)
    }

    /// Moves on to the lines around `caret`. Those given before stay the
    /// same nodes, for a screen reader that is reading them.
    fn slide(&mut self, doc: &Document, caret: usize) {
        let want = window(doc, caret, self.limits);
        let have = self.first..self.first + self.len();
        let keep = want.start.max(have.start)..want.end.min(have.end);
        if keep.is_empty() || self.next_key > KEYS / 2 {
            return self.rebuild(doc, caret);
        }
        let all: Vec<Line> = self.lines().copied().collect();
        for (i, line) in all.iter().enumerate() {
            if !keep.contains(&(have.start + i)) {
                self.forget(*line, 0);
            }
        }
        for block in std::mem::take(&mut self.blocks) {
            self.pending
                .remove(&node_id(self.number, block.key, IS_BLOCK));
        }
        let mut lines = self.make(doc, want.start..keep.start, &[]);
        lines.extend(&all[keep.start - have.start..keep.end - have.start]);
        lines.extend(self.make(doc, keep.end..want.end, &[]));
        self.first = want.start;
        self.blocks = self.blocks(lines, None);
        for i in 0..self.blocks.len() {
            self.give_block(i);
        }
        // the new lines know no headings
        self.headings = None;
    }

    /// Brings all of it up to date.
    fn sync(
        &mut self,
        doc: &Document,
        visible: (usize, usize),
        place: &dyn Places,
        headings: Option<&Headings>,
    ) {
        let caret = doc.line_of(doc.sel.caret);
        // taken out until it is true again
        let known = match self.text.take() {
            Some(then) if doc.is_state(&then) => true,
            Some(then) => doc
                .change_since(&then)
                .is_some_and(|c| self.change(doc, &c)),
            None => false,
        };
        if !known {
            self.rebuild(doc, caret);
        } else if !self.fits(doc, caret)
            && window(doc, caret, self.limits) != (self.first..self.first + self.len())
        {
            self.slide(doc, caret);
        }
        if let Some(h) = headings {
            self.set_headings(doc, h);
        }
        self.place(doc, visible, place);
        self.text = Some(doc.text_state());
    }

    fn set_headings(&mut self, doc: &Document, h: &Headings) {
        // those of an older text come with the next one
        if h.found.revision != doc.revision() || Some(h.found) == self.headings {
            return;
        }
        self.headings = Some(h.found);
        let mut changed = Vec::new();
        let lines = self.blocks.iter_mut().flat_map(|b| &mut b.lines);
        for (number, line) in (self.first..).zip(lines) {
            let level = h.levels.get(&number).copied().unwrap_or(0);
            if line.level != level {
                line.level = level;
                changed.push((number, *line));
            }
        }
        for (number, line) in changed {
            // (it stays known as one on screen, to be told where it is)
            if let Some(spot) = self.placed.get_mut(&line.key) {
                *spot = [u32::MAX; 7];
            }
            let breaks = number + 1 < doc.len_lines();
            self.give(line, &doc.line_text(number), breaks, None);
        }
    }

    /// Says where the lines on screen are, and of those that were that they
    /// are not.
    fn place(&mut self, doc: &Document, visible: (usize, usize), place: &dyn Places) {
        let breaks = |line: usize| line + 1 < doc.len_lines();
        let mut before = std::mem::take(&mut self.placed);
        let mut now = HashMap::new();
        let (a, b) = (visible.0.max(self.first), visible.1.min(doc.len_lines()));
        for number in (a..b).filter(|l| place.shows(*l)) {
            if now.len() == MAX_VISIBLE {
                break;
            }
            let marks = place
                .marks()
                .and_then(|m| Some((m.lines.get(&number)?.as_slice(), m.split)));
            let len = || doc.line_end(number) - doc.line_start(number);
            let given = || len().min(MAX_LINE) + usize::from(breaks(number));
            let marked = self.mark(number, given(), marks);
            let Some(line) = self.line(number) else { break };
            let spot = place.spot(number);
            if before.remove(&line.key) != Some(spot) || marked {
                let text = doc.line_text(number);
                let at = place.place(number, &text);
                self.give(line, &text, breaks(number), Some(&at));
            }
            now.insert(line.key, spot);
        }
        if !before.is_empty() {
            let gone: Vec<(usize, Line)> = self
                .lines()
                .enumerate()
                .filter(|(_, l)| before.contains_key(&l.key))
                .map(|(i, l)| (self.first + i, *l))
                .collect();
            for (number, _) in gone {
                let text = doc.line_text(number);
                self.mark(number, given(&text, breaks(number)), None);
                let Some(line) = self.line(number) else { break };
                self.give(line, &text, breaks(number), None);
            }
        }
        self.placed = now;
    }

    /// Where `pos` is among the runs; outside of the lines given, the end
    /// next to it.
    fn position(&self, doc: &Document, pos: usize) -> Option<TextPosition> {
        let end = self.first + self.len();
        let line = doc.line_of(pos);
        let (line, col) = if line < self.first {
            (self.first, 0)
        } else if line >= end {
            (end - 1, usize::MAX)
        } else {
            (line, pos - doc.line_start(line))
        };
        let l = self.line(line)?;
        let len = doc.line_end(line) - doc.line_start(line);
        let col = col.min(len).min(MAX_LINE);
        // at the end of a full run, not at the start of the next one
        let cut = self.cuts.get(&l.key);
        let run = match cut {
            Some(c) => c.starts.partition_point(|s| *s < col).max(1) - 1,
            None => col.saturating_sub(1) / RUN,
        };
        Some(TextPosition {
            node: node_id(self.number, l.key, run as u64),
            character_index: col - run_start(cut, run),
        })
    }

    /// The line of the run `node`, and where in the line it starts.
    fn line_of_run(&self, node: NodeId) -> Option<(usize, usize)> {
        let (number, key, run) = parts(node)?;
        if number != self.number || run == IS_BLOCK {
            return None;
        }
        let i = self.lines().position(|l| l.key == key)?;
        Some((self.first + i, run_start(self.cuts.get(&key), run as usize)))
    }

    fn block_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.blocks
            .iter()
            .map(|b| node_id(self.number, b.key, IS_BLOCK))
    }
}

/// Describes the text of the editor `id`: the lines of `doc`, `visible` of
/// them on screen, and the selection.
pub fn describe(
    ctx: &Context,
    id: Id,
    doc: &Document,
    visible: (usize, usize),
    place: &dyn Places,
    headings: Option<&Headings>,
) {
    // a screen reader gets the main window only (docs/ACCESSIBILITY.md)
    if ctx.viewport_id() != ViewportId::ROOT {
        return;
    }
    let store = store(ctx);
    let mut store = lock(&store);
    #[cfg(target_os = "linux")]
    if !cfg!(test) {
        // Accessibility can be turned off and on in the desktop's settings,
        // and then all is to be given again. The window is told of that by
        // no more than a frame that describes nothing: this draws one.
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        let gap = std::time::Duration::from_secs(2);
        if store.delivered.is_some_and(|t| t.elapsed() > gap) {
            store.models.clear();
        }
    }
    let node = id.accesskit_id();
    if !store.models.contains_key(&node) {
        let taken: HashSet<u64> = store.models.values().map(|m| m.number).collect();
        while taken.contains(&(store.next_number % EDITORS)) {
            store.next_number += 1;
        }
        let model = Model::new(store.next_number % EDITORS, store.limits);
        store.next_number += 1;
        store.models.insert(node, model);
    }
    let Some(model) = store.models.get_mut(&node) else {
        return;
    };
    model.sync(doc, visible, place, headings);
    let selection = model
        .position(doc, doc.sel.anchor)
        .zip(model.position(doc, doc.sel.caret))
        .map(|(anchor, focus)| accesskit::TextSelection { anchor, focus });
    ctx.accesskit_node_builder(id, |node| {
        for block in model.block_ids() {
            node.push_child(block);
        }
        if let Some(s) = selection {
            node.set_text_selection(s);
        }
    });
}

/// The position in `doc` that a screen reader means by `at`, in the text
/// that the editor `id` gave it.
pub fn resolve(ctx: &Context, id: Id, doc: &Document, at: &TextPosition) -> Option<usize> {
    let line = line_of(ctx, id, at.node)?;
    let len = doc.line_end(line.0.min(doc.len_lines() - 1)) - doc.line_start(line.0);
    Some(doc.line_start(line.0) + (line.1 + at.character_index).min(len))
}

/// The line of the run `node` of the editor `id`, and where in the line the
/// run starts.
pub fn line_of(ctx: &Context, id: Id, node: NodeId) -> Option<(usize, usize)> {
    let store = store(ctx);
    let store = lock(&store);
    store.models.get(&id.accesskit_id())?.line_of_run(node)
}

/// Adds the texts to what the main window describes at the end of a pass:
/// what changed since the last one. `viewport` is the window of the pass.
/// Returns whether the description goes to a screen reader.
pub fn deliver(ctx: &Context, viewport: ViewportId, output: &mut egui::FullOutput) -> bool {
    if viewport != ViewportId::ROOT {
        return false;
    }
    let store = store(ctx);
    let mut store = lock(&store);
    let out = &mut output.platform_output;
    let max = ctx.options(|o| o.max_passes.get());
    if out.requested_discard() && out.num_completed_passes < max {
        // nobody gets this one: the next pass takes its place
        return false;
    }
    let Some(update) = &mut out.accesskit_update else {
        // no screen reader (any more): the next one starts from nothing
        store.models.clear();
        return false;
    };
    #[cfg(target_os = "linux")]
    {
        store.delivered = Some(std::time::Instant::now());
    }
    let mut shown = HashSet::new();
    let mut texts = Vec::new();
    for (id, node) in &mut update.nodes {
        let Some(model) = store.models.get_mut(id) else {
            continue;
        };
        let ours = |c: &&NodeId| parts(**c).is_some_and(|p| p.0 == model.number);
        let given = node.children().iter().filter(ours).copied();
        if model.text.is_some() && given.eq(model.block_ids()) {
            shown.insert(*id);
            texts.extend(model.pending.drain());
        } else {
            // the drawing of the editor ended early
            let others = node.children().iter().filter(|c| !ours(c));
            let others: Vec<NodeId> = others.copied().collect();
            node.set_children(others);
            node.clear_text_selection();
        }
    }
    // an editor that is not shown leaves the tree, its text with it
    store.models.retain(|id, _| shown.contains(id));
    update.nodes.extend(texts);
    true
}

#[cfg(test)]
#[path = "a11y_text_tests.rs"]
mod tests;
