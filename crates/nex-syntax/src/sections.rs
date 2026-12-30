//! What is known of a long text without the syntax tree of all of it, which
//! takes 15 to 85 bytes for each byte of the text: 600 MB for 14 MB of Rust.
//!
//! Most languages are a list of things at the top level: functions, classes,
//! the sections of a note. [`Scan`] parses some of them at a time, a
//! [`PIECE`] of the text, keeps their outline, runnables and mistakes, and
//! lets go of the tree. It also keeps where things begin
//! ([`Scan::starts`]): a parse from there gives what one of all the text
//! does, so the colours of what is on screen need only a small part.
//!
//! Where one long thing is around others (a class, an array of JSON, the
//! `<body>` of a page) those begin inside a [`Level`]: what opens it
//! (`class A {`) is parsed before a piece of its inside, and what closes it
//! after, so that the piece is read as what it is.
//!
//! After an edit only the things around it are looked at again.

use crate::errors::{self, SyntaxError, MAX_ERRORS};
use crate::outline::OutlineItem;
use crate::outlined::Outlined;
use crate::registry::HighlightConfig;
use crate::runnables::Runnable;
use crate::Parser;
use std::ops::Range;
use std::sync::Arc;
use tree_sitter::{Node, Tree};

/// Bytes parsed at once.
const PIECE: usize = if cfg!(test) { 32 << 10 } else { 256 << 10 };

/// The longest piece. A text with a longer thing that has no others in it is
/// not for this module.
const LONGEST: usize = 8 * PIECE;

/// The longest one after an edit: a bracket that was just opened takes in all
/// that follows, until it is closed.
const LONGEST_AGAIN: usize = 4 * PIECE;

/// Bytes after an edit that are parsed with it at least.
const AFTER: usize = 8 << 10;

/// The starts kept are this far apart at least.
const APART: usize = 2 << 10;

/// Things longer than this have starts inside of them too.
const LONG: usize = if cfg!(test) { 8 << 10 } else { 48 << 10 };

/// What opens a level is this long at most (bytes).
const LONGEST_HEAD: usize = 4 << 10;

/// Levels one inside the other at most.
const DEEPEST: usize = 32;

/// Levels from which on those nothing begins in any more are left out.
const MANY_LEVELS: usize = 2000;

/// Whether texts of a language are a list of things that mean the same
/// wherever they are in it.
pub fn splits(config: &HighlightConfig) -> bool {
    // (nobody has tried that with the grammar of an extension)
    !config.foreign && is_list(&config.name)
}

fn is_list(grammar: &str) -> bool {
    matches!(
        grammar,
        "bash"
            | "c"
            | "cpp"
            | "csharp"
            | "css"
            | "go"
            | "html"
            | "ini"
            | "java"
            | "javascript"
            | "json"
            | "jsonc"
            | "kotlin"
            | "less"
            | "lua"
            | "markdown"
            | "php"
            | "python"
            | "ruby"
            | "rust"
            | "scss"
            | "sql"
            | "swift"
            | "toml"
            | "tsx"
            | "typescript"
            | "xml"
            | "yaml"
            | "zig"
    )
}

/// Whether indentation tells what is in what.
fn by_indent(grammar: &str) -> bool {
    matches!(grammar, "python" | "yaml")
}

/// Whether things may begin anywhere in a line.
fn anywhere(grammar: &str) -> bool {
    matches!(grammar, "html" | "json" | "jsonc" | "xml")
}

/// What is parsed before every part of a text but its beginning.
fn before_all(grammar: &str) -> &'static str {
    match grammar {
        "php" => "<?php\n",
        _ => "",
    }
}

/// A text that is read in parts, on another thread.
pub trait Source {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Bytes `range` of it, which are on the borders of characters.
    fn part(&self, range: Range<usize>) -> String;
    /// The border of a character at `at` or before it.
    fn floor(&self, at: usize) -> usize;
    /// Nobody waits for the scan any more.
    fn given_up(&self) -> bool {
        false
    }
}

impl Source for &str {
    fn len(&self) -> usize {
        str::len(self)
    }
    fn part(&self, range: Range<usize>) -> String {
        self[range].to_string()
    }
    fn floor(&self, at: usize) -> usize {
        self.floor_char_boundary(at)
    }
}

/// Where a thing begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    pub at: usize,
    /// The level it is in: 0 at the top, else one more than its place in
    /// [`Scan::levels`].
    level: u32,
}

/// The inside of a long thing that has others in it.
#[derive(Debug, Clone, PartialEq)]
struct Level {
    /// The level that thing is in, as in [`Start`].
    parent: u32,
    /// Where its head ends.
    end: usize,
    /// The text from where the thing begins to its inside.
    head: Arc<str>,
    /// What closes it.
    close: Arc<str>,
    /// The kind of the node that has the others in it.
    kind: u16,
    /// The column that begins in, where indentation counts.
    column: Option<usize>,
}

/// What was found in a text. Places are bytes of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scan {
    /// Where things begin, in order; 0 is the first.
    pub starts: Arc<Vec<Start>>,
    levels: Arc<Vec<Level>>,
    /// The mistakes that only show at the end of the text: what is not
    /// closed. They are in `errors` too.
    late: Vec<SyntaxError>,
    pub outline: Outlined,
    pub runnables: Arc<Vec<Runnable>>,
    pub errors: Arc<Vec<SyntaxError>>,
}

/// What was found in some pieces.
#[derive(Default)]
struct Found {
    starts: Vec<Start>,
    outline: Outlined,
    runnables: Vec<Runnable>,
    errors: Vec<SyntaxError>,
    late: Vec<SyntaxError>,
    /// The items whose end was not found yet, the outer ones first: where
    /// they and their names begin.
    open: Vec<(usize, usize)>,
    /// The ends of items that begin before the pieces.
    ends: Vec<End>,
}

/// Where an item ends that began in another piece.
struct End {
    start: usize,
    name: usize,
    end: usize,
    /// The end of its body.
    body: Option<usize>,
}

impl Scan {
    /// Looks through all of a text. `None` when it cannot be done in parts.
    pub fn new(config: &HighlightConfig, text: &dyn Source) -> Option<Scan> {
        let mut scanner = Scanner::new(config, text, Vec::new())?;
        scanner.run(Start { at: 0, level: 0 }, &[], None)?;
        let Scanner {
            mut found, levels, ..
        } = scanner;
        for (start, name) in found.open {
            found.outline.close(start, name, text.len(), None);
        }
        found.errors.truncate(MAX_ERRORS);
        // they stay for as long as the text is open
        found.starts.shrink_to_fit();
        found.outline.shrink();
        found.runnables.shrink_to_fit();
        if &*config.name == "markdown" {
            found.outline = nested(&found.outline, text.len());
        }
        let mut scan = Scan {
            starts: Arc::new(found.starts),
            levels: Arc::new(levels),
            late: Vec::new(),
            outline: found.outline,
            runnables: Arc::new(found.runnables),
            errors: Arc::new(found.errors),
        };
        scan.set_late(found.late);
        Some(scan)
    }

    /// Looks again through what was edited of the text it is of, bytes
    /// `dirty` of it. It has [followed](Self::follow) the edits. `None` when
    /// nobody waits for it any more.
    pub fn again(
        old: &Known,
        config: &HighlightConfig,
        text: &dyn Source,
        dirty: Range<usize>,
    ) -> Option<Patch> {
        let starts = &*old.starts;
        // the thing before may go on now, too
        let before = starts.partition_point(|s| s.at < dirty.start);
        let from = starts.get(before.saturating_sub(2)).copied();
        let from = from.unwrap_or(Start { at: 0, level: 0 });
        let after = starts.partition_point(|s| s.at <= dirty.end);
        let mut scanner = Scanner::new(config, text, old.levels.to_vec())?;
        let end = scanner.run(from, &starts[after..], Some(dirty.end))?;
        let (mut found, levels) = (scanner.found, scanner.levels);
        for &(start, name) in &found.open {
            found.outline.close(start, name, end, None);
        }
        found.outline.shrink();
        Some(Patch {
            range: from.at..end,
            last: end >= text.len(),
            unsure: scanner.unsure,
            open: found.open,
            ends: found.ends,
            found: Scan {
                starts: Arc::new(found.starts),
                levels: Arc::new(levels),
                late: found.late,
                outline: found.outline,
                runnables: Arc::new(found.runnables),
                errors: Arc::new(found.errors),
            },
        })
    }

    /// What [`again`](Self::again) needs to know of it.
    pub fn known(&self) -> Known {
        Known {
            starts: self.starts.clone(),
            levels: self.levels.clone(),
        }
    }

    /// Puts what was found [again](Self::again) in the place of what was
    /// there. The text has `len` bytes. False when what is after it may be
    /// something else now: only a [new](Self::new) scan would tell.
    pub fn apply(&mut self, patch: Patch, config: &HighlightConfig, len: usize) -> bool {
        let Patch {
            range,
            last,
            unsure,
            open,
            ends,
            mut found,
        } = patch;
        let mut sure = !unsure;
        let to = if last { usize::MAX } else { range.end };
        let place = range.start..to;
        if !last && !open.is_empty() {
            // they end where they did
            let old = self.outline.over_end(&place);
            let old: Vec<_> = old
                .map(|i| (i.range.end, i.body.as_ref().map(|b| b.end)))
                .collect();
            sure &= old.len() == open.len();
            for ((start, name), (end, body)) in open.into_iter().zip(old) {
                found.outline.close(start, name, end, body);
            }
        }
        self.levels = found.levels;
        put(&mut self.starts, found.starts, &place, |s| s.at);
        self.outline.put(found.outline, &place);
        put(&mut self.runnables, found.runnables, &place, |r| {
            r.run.start
        });
        put(&mut self.errors, found.errors, &place, |e| e.range.start);
        for e in &ends {
            self.outline.close(e.start, e.name, e.end, e.body);
        }
        if last {
            self.set_late(found.late);
        }
        if self.errors.len() > MAX_ERRORS {
            Arc::make_mut(&mut self.errors).truncate(MAX_ERRORS);
        }
        if &*config.name == "markdown" {
            self.outline = nested(&self.outline, len);
        }
        if self.levels.len() > MANY_LEVELS {
            self.leave_out_levels();
        }
        sure
    }

    /// Puts `late` in the place of the late mistakes there were.
    fn set_late(&mut self, late: Vec<SyntaxError>) {
        if self.late.is_empty() && late.is_empty() {
            return;
        }
        let errors: &mut Vec<SyntaxError> = Arc::make_mut(&mut self.errors);
        errors.retain(|e| !self.late.contains(e));
        for e in &late {
            let i = errors.partition_point(|o| o.range.start < e.range.start);
            if errors.get(i) != Some(e) {
                errors.insert(i, e.clone());
            }
        }
        errors.truncate(MAX_ERRORS);
        self.late = late;
    }

    /// Leaves out the levels that nothing begins in.
    fn leave_out_levels(&mut self) {
        let mut used = vec![false; self.levels.len() + 1];
        for s in self.starts.iter() {
            let mut level = s.level as usize;
            while level > 0 && !used[level] {
                used[level] = true;
                level = self.levels[level - 1].parent as usize;
            }
        }
        // (a level is always after the one it is in)
        let mut now = vec![0u32; used.len()];
        let mut left: Vec<Level> = Vec::new();
        for (i, l) in self.levels.iter().enumerate().filter(|(i, _)| used[i + 1]) {
            let parent = now[l.parent as usize];
            left.push(Level {
                parent,
                ..l.clone()
            });
            now[i + 1] = left.len() as u32;
        }
        self.levels = Arc::new(left);
        for s in Arc::make_mut(&mut self.starts) {
            s.level = now[s.level as usize];
        }
    }

    /// What is parsed before and after a part of the text that begins at
    /// `from` and ends at `to`, or where nothing begins.
    pub fn around(
        &self,
        config: &HighlightConfig,
        from: Start,
        to: Option<Start>,
    ) -> (String, String) {
        let lead = lead(&config.name, &self.levels, from);
        let tail = tail(&self.levels, to.unwrap_or(from).level);
        (lead.0, tail)
    }

    /// Moves everything along with edits of the text.
    pub fn follow(&mut self, edits: &[Edit]) {
        let (Some((first, _)), Some((last, new))) = (edits.first(), edits.last()) else {
            return;
        };
        // what is after all of the edits, which is most of it, moves as one
        let (first, last, by) = (first.start, last.end, new.end.wrapping_sub(last.end));
        let now = |at: usize| match at > last {
            true => at.wrapping_add(by),
            false => now(edits, at),
        };
        let moved = |r: &mut Range<usize>| *r = now(r.start)..now(r.end);

        let starts = Arc::make_mut(&mut self.starts);
        let from = starts.partition_point(|s| s.at <= first);
        let to = starts.partition_point(|s| s.at <= last);
        starts[to..]
            .iter_mut()
            .for_each(|s| s.at = s.at.wrapping_add(by));
        let near: Vec<Start> = starts[from..to]
            .iter()
            .filter(|s| {
                let i = edits.partition_point(|(old, _)| old.start < s.at);
                i == 0 || s.at > edits[i - 1].0.end
            })
            .map(|s| Start {
                at: now(s.at),
                ..*s
            })
            .collect();
        starts.splice(from..to, near);
        if !self.levels.is_empty() {
            for l in Arc::make_mut(&mut self.levels) {
                l.end = now(l.end);
            }
        }

        self.outline.follow(edits);
        for r in Arc::make_mut(&mut self.runnables) {
            moved(&mut r.run);
        }
        for e in Arc::make_mut(&mut self.errors) {
            moved(&mut e.range);
        }
        for e in &mut self.late {
            moved(&mut e.range);
        }
    }

    /// The start of the thing at byte `at`, or of one a little before it.
    pub fn start_before(&self, at: usize) -> Start {
        let after = self.starts.partition_point(|s| s.at <= at);
        let before = after.checked_sub(1).map(|i| self.starts[i]);
        before.unwrap_or(Start { at: 0, level: 0 })
    }

    /// The first start from byte `at` on.
    pub fn start_after(&self, at: usize) -> Option<Start> {
        let i = self.starts.partition_point(|s| s.at < at);
        self.starts.get(i).copied()
    }

    /// Whether something begins at byte `at`.
    pub fn starts_at(&self, at: usize) -> bool {
        self.starts.binary_search_by_key(&at, |s| s.at).is_ok()
    }

    /// Whether something is not closed at the end of the text.
    pub fn unclosed(&self) -> bool {
        !self.late.is_empty()
    }

    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        fn list<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        // (a text and its marks: two small pieces of memory)
        let heads = self.levels.iter().map(|l| l.head.len());
        heads.sum::<usize>()
            + list(&self.starts)
            + list(&self.levels)
            + self.outline.weight()
            + list(&self.runnables)
            + self.runnables.len() * 200
            + list(&self.errors)
    }
}

/// What is known of a text before [`Scan::again`].
pub struct Known {
    pub starts: Arc<Vec<Start>>,
    levels: Arc<Vec<Level>>,
}

/// What [`Scan::again`] found.
pub struct Patch {
    /// The part of the text it is of.
    range: Range<usize>,
    /// That goes to the end of the text.
    last: bool,
    /// What follows it was in something else before.
    unsure: bool,
    /// Items of `found` that end after it, as in [`Found`].
    open: Vec<(usize, usize)>,
    ends: Vec<End>,
    found: Scan,
}

impl Patch {
    /// Moves it along with edits of the text.
    pub fn follow(&mut self, edits: &[Edit]) {
        self.found.follow(edits);
        self.range = now(edits, self.range.start)..now(edits, self.range.end);
        for (start, name) in &mut self.open {
            *start = now(edits, *start);
            *name = now(edits, *name);
        }
        for e in &mut self.ends {
            e.start = now(edits, e.start);
            e.name = now(edits, e.name);
            e.end = now(edits, e.end);
            e.body = e.body.map(|b| now(edits, b));
        }
    }
}

/// An edit: bytes of the text before it, and what they are after it.
pub type Edit = (Range<usize>, Range<usize>);

/// Where byte `at` of the text is after `edits`, which are in order.
pub fn now(edits: &[Edit], at: usize) -> usize {
    let i = edits.partition_point(|(old, _)| old.start < at);
    match i.checked_sub(1).map(|i| &edits[i]) {
        Some((old, new)) => at.max(old.end) - old.end + new.end,
        None => at,
    }
}

/// Puts `new` in the place of those of `list` that begin in `range`.
fn put<T: Clone>(
    list: &mut Arc<Vec<T>>,
    new: Arc<Vec<T>>,
    range: &Range<usize>,
    at: impl Fn(&T) -> usize,
) {
    let first = list.partition_point(|t| at(t) < range.start);
    let last = list.partition_point(|t| at(t) < range.end);
    if first == last && new.is_empty() {
        return;
    }
    Arc::make_mut(list).splice(first..last, Arc::unwrap_or_clone(new));
}

/// The headings of a note with their depths and ends: see [`nest`].
fn nested(outline: &Outlined, len: usize) -> Outlined {
    let mut items = outline.to_vec();
    nest(&mut items, len);
    items.into_iter().collect()
}

/// Gives the headings of a note their depths and ends: a section reaches to
/// the next heading of its level, or one above, wherever the pieces ended.
fn nest(items: &mut [OutlineItem], len: usize) {
    let level = |i: &OutlineItem| i.text.bytes().take_while(|b| *b == b'#').count();
    let mut open: Vec<(usize, usize)> = Vec::new();
    for n in 0..items.len() {
        let (this, start) = (level(&items[n]), items[n].range.start);
        while let Some(&(above, i)) = open.last().filter(|(l, _)| *l >= this) {
            debug_assert!(above >= this);
            items[i].range.end = start;
            open.pop();
        }
        items[n].depth = open.len();
        open.push((this, n));
    }
    for (_, i) in open {
        items[i].range.end = len;
    }
}

/// The levels a start is in, the outer ones first.
fn chain(levels: &[Level], level: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = level;
    while at > 0 {
        out.push(at);
        at = levels[at as usize - 1].parent;
    }
    out.reverse();
    out
}

/// What is parsed before a part that begins at `from`, and where in that the
/// head of each level ends.
fn lead(grammar: &str, levels: &[Level], from: Start) -> (String, Vec<(u32, usize)>) {
    let mut text = match from.at {
        0 => String::new(),
        _ => before_all(grammar).to_string(),
    };
    let mut ends = Vec::new();
    for id in chain(levels, from.level) {
        text.push_str(&levels[id as usize - 1].head);
        ends.push((id, text.len()));
        // a directive ends with its line
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    (text, ends)
}

/// What is parsed after a part that ends in `level`.
fn tail(levels: &[Level], level: u32) -> String {
    let chain = chain(levels, level);
    let closes = chain
        .iter()
        .rev()
        .map(|id| &*levels[*id as usize - 1].close);
    after_all(closes.collect())
}

/// `closes` as the end of a text, which may be in a comment.
fn after_all(closes: String) -> String {
    match closes.is_empty() {
        true => closes,
        false => format!("\n{closes}\n"),
    }
}

struct Scanner<'a> {
    config: &'a HighlightConfig,
    text: &'a dyn Source,
    parser: Parser,
    found: Found,
    levels: Vec<Level>,
    unsure: bool,
}

/// A piece of the text and its tree.
struct Piece {
    /// Where it begins in the document.
    at: Start,
    /// The piece, with what is parsed before and after it.
    text: String,
    /// Where in `text` it begins and ends.
    range: Range<usize>,
    /// The levels in it, the outer ones first, and where in `text` their
    /// heads end.
    levels: Vec<(u32, usize)>,
    tree: Tree,
}

impl Piece {
    /// Where byte `at` of its text is in the document.
    fn outside(&self, at: usize) -> usize {
        at - self.range.start + self.at.at
    }
}

/// What has other things in it, in a piece.
struct Inside<'t> {
    level: u32,
    /// Where in the piece its head ends.
    from: usize,
    node: Node<'t>,
}

/// What opens a node that has others in it.
struct Opening {
    /// Where what opens it ends.
    end: usize,
    /// Where what closes it begins.
    closed: usize,
    column: Option<usize>,
}

impl<'a> Scanner<'a> {
    fn new(
        config: &'a HighlightConfig,
        text: &'a dyn Source,
        levels: Vec<Level>,
    ) -> Option<Scanner<'a>> {
        let mut parser = Parser::new();
        parser.set_language(&config.language).ok()?;
        Some(Scanner {
            config,
            text,
            parser,
            found: Found::default(),
            levels,
            unsure: false,
        })
    }

    /// Parses what is from `at` to byte `end`, with `tail` after it.
    fn parse(&mut self, at: Start, end: usize, tail: &str) -> Option<Piece> {
        if self.text.given_up() {
            return None;
        }
        let (mut text, levels) = lead(&self.config.name, &self.levels, at);
        let start = text.len();
        text.push_str(&self.text.part(at.at..end));
        let range = start..text.len();
        text.push_str(tail);
        let tree = self.parser.parse(&text, None)?;
        Some(Piece {
            at,
            text,
            range,
            levels,
            tree,
        })
    }

    /// Goes through the text from `at`, where a thing begins. After an edit
    /// that ends at `edited` it stops at one of `known`, starts of things
    /// after it, and how far it came is returned.
    fn run(&mut self, mut at: Start, known: &[Start], edited: Option<usize>) -> Option<usize> {
        let len = self.text.len();
        let mut longest = if edited.is_some() {
            LONGEST_AGAIN
        } else {
            LONGEST
        };
        'pieces: loop {
            // up to where it goes on as before
            let stop = edited.map(|edited| {
                let from = at.at.max(edited) + AFTER;
                let i = known.partition_point(|s| s.at < from);
                known.get(i).copied().unwrap_or(Start { at: len, level: 0 })
            });
            if let Some(stop) = stop.filter(|s| s.at - at.at <= PIECE) {
                let last = stop.at == len;
                let tail = match last {
                    true => String::new(),
                    false => tail(&self.levels, stop.level),
                };
                let mut piece = self.parse(at, stop.at, &tail)?;
                if last || self.goes_on(&mut piece, stop.level) {
                    self.take(&piece, piece.range.end, (!last).then_some(stop.level));
                    return Some(stop.at);
                }
            }
            // what follows is in something else now
            let lost = edited.is_some_and(|e| at.at > e + LONGEST_AGAIN) && !self.levels.is_empty();
            let mut size = PIECE;
            while size <= longest && !lost {
                let end = self.end_of(at.at, size);
                let last = end == len;
                let tail = match last {
                    true => String::new(),
                    false => tail(&self.levels, at.level),
                };
                let mut piece = self.parse(at, end, &tail)?;
                if last {
                    self.take(&piece, piece.range.end, None);
                    return Some(len);
                }
                let mut cut = self.boundaries(&piece).pop();
                if cut.is_none() && &*self.config.name != "markdown" {
                    // with all closed that is open at its end
                    let closed = after_all(open_at(&piece));
                    if closed != tail {
                        piece = self.parse(at, end, &closed)?;
                        cut = self.boundaries(&piece).pop();
                    }
                    if cut.is_none() && self.go_into(&mut piece) {
                        cut = self.boundaries(&piece).pop();
                    }
                }
                if let Some((cut, level)) = cut {
                    self.take(&piece, cut, Some(level));
                    at = Start {
                        at: piece.outside(cut),
                        level,
                    };
                    if known
                        .binary_search_by_key(&at.at, |s| s.at)
                        .is_ok_and(|i| known[i] == at)
                    {
                        return Some(at.at);
                    }
                    continue 'pieces;
                }
                size *= 2;
            }
            // something is open there: as if it ended with the next thing
            // that was known
            let stop = stop?;
            self.unsure = true;
            let end = match stop.at - at.at <= longest {
                true => stop.at,
                false => self.end_of(at.at, PIECE),
            };
            let tail = tail(&self.levels, at.level);
            let piece = self.parse(at, end, &tail)?;
            self.take(&piece, piece.range.end, (end < len).then_some(at.level));
            if end == stop.at {
                return Some(end);
            }
            at.at = end;
            // not again and again
            longest = PIECE;
        }
    }

    /// Where a piece from `at` of about `size` bytes ends: at the start of a
    /// line, one where a thing seems to begin when there is one.
    fn end_of(&self, at: usize, size: usize) -> usize {
        if self.text.len() - at <= size {
            return self.text.len();
        }
        let blank = |b: &&u8| matches!(b, b' ' | b'\t');
        let first = self
            .text
            .part(at..self.text.floor((at + 200).min(at + size)));
        let indent = first.bytes().take_while(|b| blank(&b)).count();
        let from = self.text.floor(at + size / 2).max(at);
        let to = self.text.floor(at + size);
        let half = self.text.part(from..to);
        let bytes = half.as_bytes();
        let (mut line, mut flush) = (None, None);
        for i in memrchr_lines(bytes) {
            let deep = bytes[i..].iter().take_while(blank).count();
            let Some(&first) = bytes.get(i + deep) else {
                continue;
            };
            line = line.or(Some(i));
            if deep <= indent
                && (first.is_ascii_alphabetic()
                    || matches!(first, b'#' | b'@' | b'/' | b'[' | b'.')
                    || (indent > 0 && matches!(first, b'{' | b'<' | b'"' | b'-' | b'(' | b'$')))
            {
                flush = flush.or(Some(i));
                let blank = bytes[..i - 1].ends_with(b"\n") || bytes[..i - 1].ends_with(b"\n\r");
                if blank {
                    return from + i;
                }
            }
        }
        let anywhere = || {
            let ends = ["},", "],", "><", ","]
                .iter()
                .filter(|_| anywhere(&self.config.name));
            let mut ends = ends.filter_map(|e| Some(half.rfind(e)? + 1));
            // (a `>` ends there, a `}` has its comma after it)
            ends.next()
        };
        from + flush.or(line).or_else(anywhere).unwrap_or(half.len())
    }

    /// The nodes of the levels of a piece, the outer ones first. `None` when
    /// its tree lacks one.
    fn insides<'t>(&self, piece: &'t Piece) -> Option<Vec<Inside<'t>>> {
        let root = piece.tree.root_node();
        if root.is_error() {
            return None;
        }
        let mut out = vec![Inside {
            level: 0,
            from: 0,
            node: root,
        }];
        for &(level, from) in &piece.levels {
            let l = &self.levels[level as usize - 1];
            let node = match l.column {
                Some(column) => {
                    let begin = from.saturating_sub(l.head.len());
                    let within = out.last().map_or(root, |i| i.node);
                    indented(within, l.kind, column, begin, from)?
                }
                None => {
                    let mut node = root.descendant_for_byte_range(from.checked_sub(1)?, from)?;
                    while node.kind_id() != l.kind {
                        node = node.parent()?;
                    }
                    node
                }
            };
            out.push(Inside { level, from, node });
        }
        Some(out)
    }

    /// Where in a piece things begin that are parsed the same without what is
    /// before them but for the heads of their levels, whatever follows the
    /// piece. In order, without its start, and each with its level.
    fn boundaries(&self, piece: &Piece) -> Vec<(usize, u32)> {
        let mut out = Vec::new();
        let Some(insides) = self.insides(piece) else {
            return out;
        };
        if &*self.config.name == "markdown" {
            let mut starts = Vec::new();
            headings(piece.tree.root_node(), piece.text.as_bytes(), &mut starts);
            out.extend(starts.into_iter().map(|s| (s, 0)));
            return out;
        }
        for i in &insides {
            self.begin_in(piece, i, &mut out);
        }
        out.sort_unstable();
        out
    }

    /// Adds the [`boundaries`](Self::boundaries) right inside a node.
    fn begin_in(&self, piece: &Piece, inside: &Inside, out: &mut Vec<(usize, u32)>) {
        let name = &*self.config.name;
        let text = piece.text.as_bytes();
        // the thing before is complete, and does not belong to the next
        let mut ended = false;
        let mut cursor = inside.node.walk();
        for child in things(inside.node, inside.from, &mut cursor) {
            let start = child.start_byte();
            if start >= piece.range.end {
                break;
            }
            if child.is_error() {
                if opens(child) {
                    break;
                }
                ended = false;
                continue;
            }
            // (or a value made up after the last comma)
            if !child.is_named() || child.byte_range().is_empty() {
                continue;
            }
            let begins = match name {
                "html" | "xml" => child.kind().ends_with("element"),
                // the page around the code
                "php" => !matches!(child.kind(), "text" | "php_tag" | "text_interpolation"),
                _ => true,
            };
            if ended && begins && start > piece.range.start {
                let line = line_start(text, start);
                let place = line.or(anywhere(name).then_some(start));
                out.extend(
                    place
                        .filter(|p| *p > piece.range.start && *p >= inside.from)
                        .map(|p| (p, inside.level)),
                );
            }
            ended = !child.has_error() && !leads(child);
        }
    }

    /// Makes the inside of what is open at the end of a piece one more level
    /// of it. False when nothing is known to begin there.
    fn go_into(&mut self, piece: &mut Piece) -> bool {
        let Some(insides) = self.insides(piece) else {
            return false;
        };
        let end = piece.range.end;
        for i in insides.iter().rev() {
            let last = last_before(i.node, i.from, end);
            let Some(last) = last.filter(|n| n.start_byte() >= piece.range.start) else {
                continue;
            };
            if let Some(new) = self.dive(piece, last, i.level, true) {
                let level = (new.level, new.from);
                drop(insides);
                piece.levels.push(level);
                return true;
            }
        }
        false
    }

    /// Finds the outermost node in `thing`, which is in `parent`, that has
    /// things in it, and makes it a level: the one that is `open` at the end
    /// of the piece, or else around most of `thing`.
    fn dive<'t>(
        &mut self,
        piece: &'t Piece,
        thing: Node<'t>,
        parent: u32,
        open: bool,
    ) -> Option<Inside<'t>> {
        if chain(&self.levels, parent).len() >= DEEPEST {
            return None;
        }
        let text = piece.text.as_bytes();
        let begin = line_start(text, thing.start_byte()).unwrap_or(thing.start_byte());
        let begin = begin.max(piece.range.start);
        let end = piece.range.end;
        let mut closes: Vec<String> = Vec::new();
        let mut node = thing;
        loop {
            if node.is_error() || (!open && node.byte_range().len() < LONG) {
                return None;
            }
            let opening = opening(node, &self.config.name, text);
            if let Some(o) = opening.filter(|o| !open || o.closed >= end) {
                let mut inside = Inside {
                    level: 0,
                    from: o.end,
                    node,
                };
                let mut starts = Vec::new();
                self.begin_in(piece, &inside, &mut starts);
                if let Some(first) = starts.first() {
                    if o.column.is_some() && line_start(text, node.start_byte()).is_none() {
                        // it begins in the line of something else: its first
                        // thing shows how far in it is
                        inside.from = first.0;
                    }
                    if inside.from - begin > LONGEST_HEAD || inside.from < piece.range.start {
                        return None;
                    }
                    left_open(node, inside.from, text, &mut closes);
                    closes.reverse();
                    inside.level = self.level(Level {
                        parent,
                        end: piece.outside(inside.from),
                        head: piece.text[begin..inside.from].into(),
                        close: closes.concat().into(),
                        kind: node.kind_id(),
                        column: o.column,
                    });
                    return Some(inside);
                }
            }
            let next = if open {
                last_before(node, 0, end)?
            } else {
                let mut cursor = node.walk();
                let all = node.children(&mut cursor);
                all.max_by_key(|c| c.byte_range().len())?
            };
            left_open(node, next.start_byte(), text, &mut closes);
            node = next;
        }
    }

    /// The number of a level, which may be there already.
    fn level(&mut self, new: Level) -> u32 {
        let same = |l: &Level| l.end == new.end && l.parent == new.parent;
        match self.levels.iter().rposition(same) {
            Some(i) => {
                self.levels[i] = new;
                i as u32 + 1
            }
            None => {
                self.levels.push(new);
                self.levels.len() as u32
            }
        }
    }

    /// Whether what follows a piece is in `level`, as it was, and nothing in
    /// the piece goes on there. Its levels are those up to its end then.
    fn goes_on(&mut self, piece: &mut Piece, level: u32) -> bool {
        let mut levels = Vec::new();
        for id in chain(&self.levels, level) {
            let old = piece.levels.iter().find(|(l, _)| *l == id).copied();
            let place = old.or_else(|| {
                // it opens in the piece
                let at = self.levels[id as usize - 1].end.checked_sub(piece.at.at)?;
                let at = at + piece.range.start;
                (at >= piece.range.start && at <= piece.range.end).then_some((id, at))
            });
            let Some(place) = place else { return false };
            levels.push(place);
        }
        let had = std::mem::replace(&mut piece.levels, levels);
        let Some(insides) = self.insides(piece) else {
            return false;
        };
        let (name, text) = (&*self.config.name, piece.text.as_bytes());
        let end = piece.range.end;
        // (the comma before the next one of a list is in nothing yet)
        let filled = piece.text[..end].trim_end();
        let filled = filled.strip_suffix(',').unwrap_or(filled).trim_end().len();
        let mut heads = Vec::new();
        for (i, inside) in insides.iter().enumerate() {
            let node = inside.node;
            if i > 0 {
                let open = opening(node, name, text)
                    .filter(|o| o.column.is_some() || o.end == inside.from)
                    .is_some_and(|o| o.closed >= end && node.end_byte() >= filled);
                if !open || node.start_byte() < insides[i - 1].node.start_byte() {
                    return false;
                }
                if !had.iter().any(|(l, _)| *l == inside.level) {
                    // what opens it may have been edited
                    let above = &insides[i - 1];
                    let thing = last_before(above.node, above.from, inside.from);
                    let begin = thing.map_or(inside.from, |t| t.start_byte());
                    let begin = line_start(text, begin).unwrap_or(begin);
                    let begin = begin.max(piece.range.start).min(inside.from);
                    if inside.from - begin > LONGEST_HEAD {
                        return false;
                    }
                    let head: Arc<str> = piece.text[begin..inside.from].into();
                    heads.push((inside.level, head));
                }
            }
        }
        if by_indent(name) {
            // what follows is as far in as it was
            let level = self.levels.get((level as usize).wrapping_sub(1));
            let column = level.map_or(Some(0), |l| l.column);
            let from = piece.outside(end);
            let next = self.text.part(from..self.text.floor(from + LONGEST_HEAD));
            let spaces = next.bytes().take_while(|b| *b == b' ').count();
            if column.is_some_and(|c| c != spaces) {
                return false;
            }
        }
        // nothing in the innermost one goes on
        let Some(inner) = insides.last() else {
            return false;
        };
        let mut last = None;
        let mut cursor = inner.node.walk();
        for child in things(inner.node, inner.from, &mut cursor) {
            if child.start_byte() >= end {
                break;
            }
            if child.is_error() && opens(child) {
                return false;
            }
            if !is_nothing(child) {
                last = Some(child);
            }
        }
        if last.is_some_and(|c| c.has_error() || tag_open(c, text)) {
            return false;
        }
        for (level, head) in heads {
            self.levels[level as usize - 1].head = head;
        }
        true
    }

    /// Adds where things begin in long ones that are complete.
    fn deepen(&mut self, piece: &Piece, inside: &Inside, cut: usize, out: &mut Vec<(usize, u32)>) {
        let mut cursor = inside.node.walk();
        let long: Vec<Node> = things(inside.node, inside.from, &mut cursor)
            .take_while(|c| c.end_byte() <= cut)
            .filter(|c| c.start_byte() >= piece.range.start)
            .filter(|c| c.byte_range().len() >= LONG && !c.has_error())
            .collect();
        for thing in long {
            if let Some(new) = self.dive(piece, thing, inside.level, false) {
                self.begin_in(piece, &new, out);
                self.deepen(piece, &new, cut, out);
            }
        }
    }

    /// Keeps what begins in a piece before byte `cut` of its text. What
    /// follows that is in level `after`; nothing does after the last piece.
    fn take(&mut self, piece: &Piece, cut: usize, after: Option<u32>) {
        let last = after.is_none();
        let mut starts = self.boundaries(piece);
        if &*self.config.name != "markdown" {
            for i in self.insides(piece).unwrap_or_default() {
                self.deepen(piece, &i, cut, &mut starts);
            }
            starts.sort_unstable();
        }
        let (tree, text) = (&piece.tree, &*piece.text);
        let begin = piece.range.start;
        let found = &mut self.found;
        let mut before = piece.at.at;
        found.starts.push(piece.at);
        for (at, level) in starts {
            let start = piece.outside(at);
            if at < cut && start - before >= APART {
                before = start;
                found.starts.push(Start { at: start, level });
            }
        }
        // where a place in the head of a level is in the document
        let levels = &self.levels;
        let in_head = |at: usize| {
            piece.levels.iter().find_map(|&(level, end)| {
                let l = &levels[level as usize - 1];
                let back = end.checked_sub(at)?;
                (back <= l.head.len()).then(|| l.end - back)
            })
        };
        // where the levels begin that go on after it
        let going_on: Vec<usize> = chain(levels, after.unwrap_or(0))
            .iter()
            .filter_map(|id| Some(piece.levels.iter().find(|(l, _)| l == id)?.1))
            .collect();
        let goes_on = |r: &Range<usize>| {
            r.end > cut || going_on.iter().any(|at| r.start < *at && *at <= r.end)
        };
        let filled = piece.text[..cut].trim_end().len();
        let shift = |r: &mut Range<usize>| *r = piece.outside(r.start)..piece.outside(r.end);
        let inside = |at: usize| (begin..cut).contains(&at);
        if let Some(config) = self.config.outline() {
            for mut i in crate::outline::outline(config, tree, text, false) {
                if i.range.start < begin {
                    // it began before: this may be where it ends
                    if i.range.end <= begin || goes_on(&i.range) {
                        continue;
                    }
                    let places = in_head(i.range.start).zip(in_head(i.name_range.start));
                    let Some((start, name)) = places else {
                        continue;
                    };
                    let body = i.body.map(|b| b.end).filter(|b| *b >= begin);
                    let end = End {
                        start,
                        name,
                        end: piece.outside(i.range.end),
                        body: body.map(|b| piece.outside(b)),
                    };
                    if found.outline.close(start, name, end.end, end.body) {
                        found.open.retain(|o| *o != (start, name));
                    } else {
                        found.ends.push(end);
                    }
                    continue;
                }
                if i.range.start >= cut {
                    continue;
                }
                let open = goes_on(&i.range);
                if !last && by_indent(&self.config.name) {
                    // the lines after it are not in the text it is made from
                    i.range.end = i.range.end.min(filled).max(i.name_range.end);
                }
                shift(&mut i.range);
                shift(&mut i.name_range);
                i.body.iter_mut().for_each(shift);
                i.annotation = i.annotation.filter(|a| a.start >= begin);
                i.annotation.iter_mut().for_each(shift);
                if open {
                    found.open.push((i.range.start, i.name_range.start));
                }
                found.outline.push(i, open);
            }
        }
        // the runnable of a shell script is the first thing in it
        let first_only = &*self.config.name == "bash";
        let runnables = self.config.runnables();
        if let Some(config) = runnables.filter(|_| !first_only || piece.at.at == 0) {
            let items = crate::runnables::runnables(config, tree, text);
            for mut r in items.into_iter().filter(|r| inside(r.run.start)) {
                shift(&mut r.run);
                found.runnables.push(r);
            }
        }
        // (a page can have mistakes in its scripts)
        let look = tree.root_node().has_error() || &*self.config.name == "html";
        if look && (found.errors.len() < MAX_ERRORS || last) {
            // the next one of a list is not there, but it follows
            let comma = !last && text[..filled].ends_with(',');
            let lacks = |e: &SyntaxError| {
                let expected = matches!(e.kind, errors::ErrorKind::Expected(_));
                comma && expected && e.range.start + 1 >= filled
            };
            let errors = errors::check(&self.config.name, tree, text);
            for mut e in errors.into_iter().filter(|e| !lacks(e)) {
                if inside(e.range.start) {
                    e.range.end = e.range.end.min(piece.range.end);
                    shift(&mut e.range);
                    found.errors.push(e);
                } else if last && e.range.start < begin {
                    let places = in_head(e.range.start).zip(in_head(e.range.end));
                    if let Some((start, end)) = places.filter(|(a, b)| a < b) {
                        e.range = start..end;
                        found.late.push(e);
                    }
                }
            }
        }
    }
}

/// The starts of the lines of `bytes`, the last one first.
fn memrchr_lines(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let breaks = bytes.iter().enumerate().rev();
    breaks.filter(|(_, b)| **b == b'\n').map(|(i, _)| i + 1)
}

/// The start of the line of byte `at`, when only spaces are before it there.
fn line_start(text: &[u8], at: usize) -> Option<usize> {
    let spaces = text[..at].iter().rev();
    let spaces = spaces.take_while(|b| matches!(b, b' ' | b'\t')).count();
    let start = at - spaces;
    (start == 0 || text[start - 1] == b'\n').then_some(start)
}

/// The children of `node` from byte `from` on. Those of an element of XML
/// are in a node of their own.
fn things<'t, 'c>(
    node: Node<'t>,
    from: usize,
    cursor: &'c mut tree_sitter::TreeCursor<'t>,
) -> impl Iterator<Item = Node<'t>> + use<'t, 'c> {
    let content = (node.kind() == "element").then(|| node.child(1)).flatten();
    if let Some(content) = content.filter(|c| c.kind() == "content") {
        cursor.reset(content);
    }
    let mut more = cursor.goto_first_child();
    std::iter::from_fn(move || {
        let node = more.then(|| cursor.node())?;
        more = cursor.goto_next_sibling();
        Some(node)
    })
    .skip_while(move |c| c.start_byte() < from)
}

/// The last child of `node` that begins from byte `from` on and before `end`.
fn last_before(node: Node, from: usize, end: usize) -> Option<Node> {
    let mut cursor = node.walk();
    let children = things(node, from, &mut cursor);
    let before = children.take_while(|c| c.start_byte() < end);
    before.filter(|c| !is_nothing(*c)).last()
}

/// Whether a node is only there because the text was cut: something made up,
/// or the comma before what follows.
fn is_nothing(node: Node) -> bool {
    let comma = || node.child(0).is_some_and(|c| c.kind() == ",");
    node.byte_range().is_empty() || (node.is_error() && node.child_count() == 1 && comma())
}

/// The first node of `kind` in `node` that begins in `column`, from byte
/// `begin` on, and reaches over `past`.
fn indented<'t>(
    node: Node<'t>,
    kind: u16,
    column: usize,
    begin: usize,
    past: usize,
) -> Option<Node<'t>> {
    let mut cursor = node.walk();
    let mut left = 10_000;
    loop {
        let n = cursor.node();
        left -= 1;
        if left == 0 {
            return None;
        }
        if n.end_byte() > past {
            if n.kind_id() == kind && n.start_position().column == column && n.start_byte() >= begin
            {
                return Some(n);
            }
            if cursor.goto_first_child() {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return None;
            }
        }
    }
}

/// What closes what a token opens.
fn closing(kind: &str) -> Option<&'static str> {
    match kind {
        "#if" | "#ifdef" | "#ifndef" => Some("\n#endif\n"),
        // the rows of an INSERT
        "keyword_values" => Some(";"),
        _ => errors::closing(kind),
    }
}

/// Whether a token is what `close` has.
fn closes(kind: &str, close: &str) -> bool {
    kind == close.trim()
}

fn is_tag(node: Node) -> bool {
    matches!(node.kind(), "start_tag" | "STag")
}

/// What closes the element a tag opens.
fn end_tag(tag: Node, text: &[u8]) -> String {
    let name = tag.named_child(0).map(|n| &text[n.byte_range()]);
    format!("</{}>", String::from_utf8_lossy(name.unwrap_or_default()))
}

/// What opens `node`, when it can have others in it.
fn opening(node: Node, grammar: &str, text: &[u8]) -> Option<Opening> {
    let kind = node.kind();
    if by_indent(grammar) && matches!(kind, "block" | "block_mapping" | "block_sequence") {
        let start = node.start_byte();
        return Some(Opening {
            end: line_start(text, start).unwrap_or(start),
            closed: usize::MAX,
            column: Some(node.start_position().column),
        });
    }
    let mut cursor = node.walk();
    let mut children = node.children(&mut cursor).filter(|c| !c.is_missing());
    if kind == "element" {
        let tag = children.next().filter(|t| is_tag(*t))?;
        let end = children.find(|c| matches!(c.kind(), "end_tag" | "ETag"));
        return Some(Opening {
            end: tag.end_byte(),
            closed: end.map_or(usize::MAX, |e| e.start_byte()),
            column: None,
        });
    }
    let (open, close) = children.find_map(|c| Some((c, closing(c.kind())?)))?;
    let head = node.child_by_field_name("name");
    let head = head.or_else(|| node.child_by_field_name("condition"));
    let head = head.filter(|_| open.kind().starts_with('#'));
    let closed = children.find(|c| closes(c.kind(), close));
    Some(Opening {
        end: head.unwrap_or(open).end_byte(),
        closed: closed.map_or(usize::MAX, |c| c.start_byte()),
        column: None,
    })
}

/// Adds what closes what is opened in `node`, not in its children, before
/// byte `before` and is open there.
fn left_open(node: Node, before: usize, text: &[u8], out: &mut Vec<String>) {
    let first = out.len();
    let mut cursor = node.walk();
    for c in node.children(&mut cursor) {
        if c.start_byte() >= before {
            break;
        }
        if node.kind() == "element" && is_tag(c) {
            out.push(end_tag(c, text));
        } else if let Some(close) = closing(c.kind()) {
            out.push(close.into());
        } else if out.len() > first && closes(c.kind(), &out[out.len() - 1]) {
            out.pop();
        }
    }
}

/// What closes all that is open at the end of a piece, by its tokens: its
/// tree may not tell.
fn open_at(piece: &Piece) -> String {
    let text = piece.text.as_bytes();
    let mut open: Vec<String> = Vec::new();
    let mut cursor = piece.tree.walk();
    // whether each node around this one is an error
    let mut errors: Vec<bool> = Vec::new();
    'walk: loop {
        let node = cursor.node();
        if node.start_byte() >= piece.range.end {
            break;
        }
        let kind = node.kind();
        if node.is_missing() {
        } else if is_tag(node) {
            // it is not in an element of its own
            if errors.last() == Some(&true) {
                open.push(end_tag(node, text));
            }
        } else if matches!(kind, "end_tag" | "ETag") {
            let tag = end_tag(node, text);
            if errors.last() == Some(&true) {
                if let Some(i) = open.iter().rposition(|o| *o == tag) {
                    open.truncate(i);
                }
            }
        } else if cursor.goto_first_child() {
            errors.push(node.is_error());
            continue;
        } else if let Some(close) = closing(kind) {
            open.push(close.into());
        } else if errors::is_closing(kind) || matches!(kind, "#endif" | ";") {
            if let Some(i) = open.iter().rposition(|o| closes(kind, o)) {
                open.truncate(i);
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
            errors.pop();
        }
    }
    open.reverse();
    open.concat()
}

/// Whether an element, or one at its end, has no end of its own though it
/// should: what follows may belong into it.
fn tag_open(node: Node, text: &[u8]) -> bool {
    let mut node = node;
    while node.kind() == "element" {
        let Some(last) = node.child(node.child_count().saturating_sub(1)) else {
            return false;
        };
        if is_tag(last) || matches!(last.kind(), "element" | "text") {
            let tag = node.child(0).filter(|t| is_tag(*t));
            let name = tag.map(|t| end_tag(t, text).to_ascii_lowercase());
            let optional = [
                "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta",
                "param", "source", "track", "wbr", "p", "li", "dt", "dd", "tr", "td", "th",
                "option", "tbody", "thead", "tfoot",
            ];
            let optional = |n: &String| optional.contains(&&n[2..n.len() - 1]);
            if name.is_some_and(|n| !optional(&n)) {
                return true;
            }
        }
        node = last;
    }
    false
}

/// Whether an error has a bracket in it that is not closed: what follows
/// belongs into it.
fn opens(error: Node) -> bool {
    let mut cursor = error.walk();
    let mut open = 0i32;
    for c in error.children(&mut cursor) {
        if errors::closing(c.kind()).is_some() || is_tag(c) {
            open += 1;
        } else if errors::is_closing(c.kind()) {
            open = (open - 1).max(0);
        }
    }
    open > 0
}

/// Whether a thing belongs to the next one, or ends with something that does.
fn leads(node: Node) -> bool {
    let to_next = |n: Node| {
        let kinds = [
            "comment",
            "attribute",
            "annotation",
            "decorator",
            "modifier",
        ];
        n.is_extra() || kinds.iter().any(|k| n.kind().contains(k))
    };
    let last = node.child_count().checked_sub(1);
    let last = last.and_then(|i| node.child(i));
    to_next(node) || last.is_some_and(to_next)
}

/// The sections of a note that begin with a `#`.
fn headings(node: Node, text: &[u8], out: &mut Vec<usize>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "section" {
            let start = child.start_byte();
            if start > 0 && text.get(start) == Some(&b'#') && text[start - 1] == b'\n' {
                out.push(start);
            }
            headings(child, text, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocSyntax, Registry};

    fn part(lang: &str) -> &'static str {
        match lang {
            "rust" => "/// Item {n}\n#[test]\nfn item_{n}(v: &[u32]) -> u32 {\n    // a note\n    let s = \"te}xt\";\n    v.len() + {n}\n}\n\npub struct S{n} {\n    a: u32,\n}\n\nimpl S{n} {\n    fn go(&self) {}\n}\n\n",
            "javascript" | "typescript" | "tsx" => "// note {n}\nexport function f{n}(a) {\n  const t = `x ${a}\nif for let`;\n  return t + \"s\";\n}\n\nclass C{n} {\n  go() { return {n}; }\n}\nif (f{n}) {\n}\nelse {\n}\n\n",
            "python" => "@wrap\ndef test_{n}(a, b=1):\n    \"\"\"What it does.\n\nit's \"quoted\" and for if while\n    \"\"\"\n    return a + b * {n}\n\n\nclass C_{n}:\n    x = 'text'\n    def m(self): pass\n\n",
            "go" => "// F{n} does it\nfunc F{n}(a int) int {\n\treturn a + {n}\n}\n\ntype T{n} struct {\n\ta int\n}\n\n",
            "c" => "/* item {n}\n * more */\nstatic int f{n}(const char *s) {\n    if (*s == 'a') {\n        return {n};\n    }\n    return 0;\n}\n\nstruct s{n} {\n    int a;\n};\n\n",
            "cpp" => "// item {n}\ntemplate <class T>\nT f{n}(T a) {\n    return a;\n}\n\nclass C{n} : B {\npublic:\n    int go() { return {n}; }\n};\n\n",
            "java" | "csharp" => "/** item {n} */\nclass C{n} {\n    int go() { return {n}; }\n}\n\n",
            "kotlin" => "// item {n}\nclass C{n} {\n    fun go(): Int { return {n} }\n}\n\nfun f{n}(a: Int): Int {\n    return a\n}\n\n",
            "swift" => "// item {n}\nclass C{n} {\n    func go() -> Int { return {n} }\n}\n\nfunc f{n}(a: Int) -> Int {\n    return a\n}\n\n",
            "zig" => "// item {n}\nfn f{n}(a: u32) u32 {\n    return a + {n};\n}\n\n",
            "bash" => "# item {n}\nf{n}() {\n  echo \"x $1\"\n}\ncat <<END\nfor {n}\nEND\n\n",
            "ruby" => "# item {n}\nclass C{n}\n  def go(a)\n    a + {n}\n  end\nend\n\ndef f{n}(a)\n  a\nend\n\n",
            "lua" => "-- item {n}\nfunction f{n}(a)\n  return a + {n}\nend\n\nlocal t{n} = { a = 1 }\n\n",
            "css" | "scss" | "less" => "/* item {n} */\n.c{n} {\n  color: #ff0000;\n  margin: 0 {n}px;\n}\n\n@media print {\n  .p{n} { color: red; }\n}\n\n",
            "ini" => "; item {n}\n[part{n}]\na = {n}\nb = text\n\n",
            "markdown" => "## Part {n}\n\nSome *text* with `code`.\n\n- one\n- two\n\n```sh\n# no heading\n```\n\n### Under {n}\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n",
            _ => panic!("no text in {lang}"),
        }
    }

    const LANGS: [&str; 21] = [
        "bash",
        "c",
        "cpp",
        "csharp",
        "css",
        "go",
        "ini",
        "java",
        "javascript",
        "kotlin",
        "less",
        "lua",
        "markdown",
        "python",
        "ruby",
        "rust",
        "scss",
        "swift",
        "tsx",
        "typescript",
        "zig",
    ];

    fn text(lang: &str, len: usize) -> String {
        let part = part(lang);
        let parts = (0..len / part.len()).map(|n| part.replace("{n}", &n.to_string()));
        let text: String = parts.collect();
        match lang {
            "markdown" => format!("# Title\n\nWords.\n\n{text}# Another\n\n{text}"),
            _ => text,
        }
    }

    fn whole(registry: &mut Registry, lang: &str, text: &str) -> DocSyntax {
        let config = registry.builtin(lang).expect(lang);
        let mut doc = DocSyntax::new(registry, config);
        doc.set_text(text.to_string());
        doc
    }

    /// The outline, runnables and mistakes are those of the whole tree.
    fn same(scan: &Scan, doc: &DocSyntax, what: &str) {
        let outline = doc.outline();
        assert_eq!(scan.outline.len(), outline.len(), "{what}");
        for (a, b) in scan.outline.to_vec().iter().zip(&outline) {
            assert_eq!(a, b, "{what}");
        }
        // (that of a shell script comes with all of the text)
        let places = |r: &[Runnable]| -> Vec<_> {
            let place = |r: &Runnable| (r.tags.clone(), r.run.clone(), r.symbol.clone());
            r.iter().map(place).collect()
        };
        let runnables = doc.runnables();
        assert!(
            places(&scan.runnables) == places(&runnables),
            "{what}: runnables"
        );
        assert_eq!(*scan.errors, doc.errors(), "{what}: errors");
    }

    #[test]
    fn pieces_give_what_the_whole_does() {
        let mut registry = Registry::new();
        for lang in LANGS {
            assert!(is_list(lang));
            let text = text(lang, 3 * PIECE);
            let doc = whole(&mut registry, lang, &text);
            let config = doc.config().clone();
            let scan = Scan::new(&config, &&*text).unwrap_or_else(|| panic!("{lang}: in parts"));
            same(&scan, &doc, lang);
            assert!(scan.starts.len() > 20, "{lang}: {}", scan.starts.len());
            assert_eq!(scan.starts[0], Start { at: 0, level: 0 });
            assert!(scan.starts.windows(2).all(|w| w[0].at < w[1].at));

            // the colours from any start are those of the whole
            let mut doc = doc;
            let all = |_: u32| true;
            for i in (1..scan.starts.len() - 8).step_by(scan.starts.len() / 3) {
                let (from, b, to) = (scan.starts[i], scan.starts[i + 1].at, scan.starts[i + 2]);
                let a = from.at;
                let (lead, tail) = scan.around(&config, from, Some(to));
                let part = format!("{lead}{}{tail}", &text[a..to.at]);
                let mut part = whole(&mut registry, lang, &part);
                let lead = lead.len();
                let shifted = |mut s: crate::Span| {
                    (s.start, s.end) = (s.start + a - lead, s.end + a - lead);
                    s
                };
                let spans = part.highlights(&mut registry, lead..lead + b - a, &all);
                let spans: Vec<_> = spans.into_iter().map(shifted).collect();
                assert_eq!(spans, doc.highlights(&mut registry, a..b, &all), "{lang}");
            }
        }
    }

    /// Texts of one long thing around others.
    fn nested() -> Vec<(&'static str, &'static str, String)> {
        let some = |len: usize, part: &str| -> String {
            let parts = (0..len / part.len()).map(|n| part.replace("{n}", &n.to_string()));
            parts.collect()
        };
        let len = 5 * PIECE;
        let of = |part: &str| some(len, part);
        let rows = of("  {\n    \"id\": {n},\n    \"name\": \"item, {n}]\",\n    \"at\": {\n      \"x\": [1, {n}],\n      \"y\": null\n    }\n  },\n");
        let row = "{\"id\":{n},\"tags\":[\"a\",\"b\"],\"at\":{\"x\":{n}}},";
        let methods = of("  // part {n}\n  public function item_{n}($a, $b) {\n    foreach ($a as $x) { if ($x > {n}) { $b += $x; } }\n    return ['id' => {n}, 'name' => \"item $b\"];\n  }\n\n");
        let java = of("    /** Part {n} */\n    @Test\n    public int item{n}(int a) {\n        if (a > {n}) { return a; }\n        return {n};\n    }\n\n");
        let cells = of("<tr class=\"r{n}\">\n  <td>a &amp; {n}<br></td>\n  <td><a href=\"#{n}\">to</a>\n  <img src=\"a.png\"></td>\n</tr>\n");
        let yaml = of("  - id: {n}\n    name: \"a: {n}\"\n    # a note\n    at:\n      x: [1, {n}]\n      y: >\n        some text\n        of it\n");
        let py = of("    # part {n}\n    @wrap\n    def item_{n}(self, a):\n        \"\"\"What: it\n\ndoes\n        \"\"\"\n        if a:\n            return a\n        return {n}\n\n");
        let xml = of("  <row id=\"{n}\">\n    <!-- a -->\n    <name>a &amp; {n}</name>\n    <empty/>\n  </row>\n");
        let c = of("/* item {n} */\nint f{n}(int a)\n{\n    return a + {n};\n}\n\n");
        let js = of("  item{n}: function (a) {\n    return `x ${a}` + {n};\n  },\n");
        vec![
            ("json", "an array", format!("[\n{rows}  {{}}\n]\n")),
            ("json", "an object of arrays", format!("{{\n\"n\": 1,\n\"rows\": [\n{rows}  {{}}\n],\n\"more\": {{\n\"rows\": [\n{rows}  {{}}\n],\n\"end\": 1\n}}\n}}\n")),
            ("json", "one line", format!("{{\"n\":1,\"rows\":[{}{{}}],\"end\":true}}", of(row))),
            ("json", "lines", of("{\"id\": {n}, \"a\": [1, {n}]}\n")),
            ("jsonc", "with notes", format!("// a\n{{\n\"rows\": [\n{rows}  {{}} // b\n]\n}}\n")),
            ("php", "a class", format!("<?php\nnamespace App;\n\n/** Big */\nclass Big extends Small {{\n  const A = 1;\n\n{methods}}}\n\nfunction after() {{}}\n")),
            ("php", "functions", format!("<?php\n{}", methods.replace("  public ", ""))),
            ("php", "a page", format!("<h1>a</h1>\n<?php\n{} ?>\n<p>b</p>\n<?php\n{}", some(PIECE, "function a{n}() { return {n}; }\n"), some(2 * PIECE, "function b{n}() { return {n}; }\n"))),
            ("java", "a class", format!("package a;\n\n/** Big */\npublic class Big extends Small {{\n    int x = 1;\n\n{java}}}\n\nclass After {{}}\n")),
            ("java", "two classes deep", format!("class Big {{\n    static class In {{\n        int x;\n{java}    }}\n\n    void after() {{}}\n}}\n")),
            ("csharp", "a namespace", format!("using A;\n\nnamespace B\n{{\n    public class Big\n    {{\n{}    }}\n}}\n", java.replace("    @Test\n", ""))),
            ("cpp", "a namespace", format!("namespace x {{\n\n{c}}}\n\nint after;\n")),
            ("c", "a header", format!("#ifndef A_H\n#define A_H\n\n{c}#endif\n")),
            ("c", "numbers", format!("int before;\n\nstatic const int x[] = {{\n{}}};\n\nint after;\n", of("    {n}, 0x10, 0x20, 0x30,\n"))),
            ("javascript", "an object", format!("// a\nmodule.exports = {{\n{js}  end: 1\n}};\n\nfunction after() {{}}\n")),
            ("javascript", "a function around all", format!("(function (a) {{\n  'use strict';\n{}}})(1);\n", of("  function f{n}(a) {\n    return [a, {n}];\n  }\n"))),
            ("typescript", "a class", format!("export class Big<T> {{\n  a = 1;\n\n{}}}\n", some(2 * PIECE, "  /** Part {n} */\n  item{n}(a: T): number {\n    return {n};\n  }\n\n"))),
            ("rust", "a module", format!("mod a {{\n{}}}\n\nfn after() {{}}\n", of("    /// Part {n}\n    #[test]\n    fn item_{n}() {\n        let a = [{n}];\n    }\n\n"))),
            ("go", "a list", format!("package a\n\nvar X = []T{{\n{}}}\n\nfunc after() {{}}\n", of("\t{A: {n}, B: \"b {n}\"},\n"))),
            ("css", "in a condition", format!("@media print {{\n{}}}\n\n.after {{\n  color: red;\n}}\n", of("  .c{n} {\n    color: #ff0000;\n  }\n"))),
            ("python", "a class", format!("import a\n\n\nclass Big(Small):\n    # first\n    x = 1\n\n{py}\ndef after():\n    pass\n")),
            ("python", "a list", format!("X = [\n{}]\n\nafter = 1\n", of("    {'id': {n}, 'b': (1, {n})},\n"))),
            ("yaml", "a list", format!("# a\nn: 1\nrows:\n{yaml}after:\n  - 1\n")),
            ("yaml", "a list at the margin", format!("n: 1\nrows:\n{}after: 1\n", yaml.replace("\n  ", "\n").replacen("  - ", "- ", 1))),
            ("yaml", "an item with a list", format!("- a: 1\n  rows:\n{}  b: 2\n- c\n", yaml.replace("\n", "\n  ").trim_end_matches(' ').replacen("  - ", "    - ", 1))),
            ("html", "a table", format!("<!DOCTYPE html>\n<html>\n<head>\n<title>a</title>\n<script>\nlet a = {{ b: 1 }};\n</script>\n</head>\n<body>\n<p>one\n<table>\n{cells}</table>\n<div>after</div>\n</body>\n</html>\n")),
            ("html", "one line", format!("<html><body><ul>{}</ul><p>after</p></body></html>", of("<li><b>a {n}</b> c</li>"))),
            ("xml", "rows", format!("<?xml version=\"1.0\"?>\n<!-- a -->\n<rows a=\"1\">\n{xml}</rows>\n")),
            ("xml", "one line", format!("<a><rows>{}</rows><after/></a>", of("<r n=\"{n}\"><b>c {n}</b></r>"))),
            ("sql", "statements", of("-- table {n}\nCREATE TABLE t{n} (id INT PRIMARY KEY, name TEXT);\nINSERT INTO t{n} VALUES ({n}, 'a b'), (2, 'c');\n")),
            ("sql", "one insert", format!("CREATE TABLE t (id INT);\nINSERT INTO t (a, b) VALUES\n{}(1, 'z');\nSELECT 1;\n", of("({n}, 'a; {n}'),\n"))),
            ("sql", "an insert first", format!("INSERT INTO t (a, b) VALUES\n{}(1, 'z');\n", of("({n}, 'item {n}', 1),\n"))),
            ("toml", "tables", of("[part{n}]\na = {n}\nb = [\n  1,\n  {n}\n]\n\n[[list]]\nc = \"d {n}\"\n\n")),
        ]
    }

    /// What differs between a scan and the whole tree.
    fn differs(scan: &Scan, doc: &DocSyntax) -> Option<String> {
        let outline = doc.outline();
        let items = scan.outline.to_vec();
        let first = items.iter().zip(&outline).find(|(a, b)| a != b);
        if let Some((a, b)) = first {
            return Some(format!("{a:?} is not {b:?}"));
        }
        for at in (0..doc.text().len()).step_by(doc.text().len() / 20 + 1) {
            let around = crate::symbols_containing(&outline, at);
            if !scan.outline.containing(at).iter().eq(around) {
                return Some(format!("other items around {at}"));
            }
        }
        if scan.outline.len() != outline.len() {
            let (a, b) = (scan.outline.len(), outline.len());
            return Some(format!("{a} items are not {b}"));
        }
        let places = |r: &[Runnable]| -> Vec<_> {
            let place = |r: &Runnable| (r.tags.clone(), r.run.clone(), r.symbol.clone());
            r.iter().map(place).collect()
        };
        if places(&scan.runnables) != places(&doc.runnables()) {
            return Some("other runnables".into());
        }
        let errors = doc.errors();
        (*scan.errors != errors).then(|| {
            let some = |e: &[SyntaxError]| format!("{} {:?}", e.len(), e.first());
            format!("mistakes: {} are not {}", some(&scan.errors), some(&errors))
        })
    }

    /// Where the colours from the starts of a scan are not those of the
    /// whole.
    fn colours(registry: &mut Registry, scan: &Scan, doc: &mut DocSyntax) -> Option<String> {
        let config = doc.config().clone();
        let text = doc.text().to_string();
        let all = |_: u32| true;
        let count = scan.starts.len();
        // (the colours of a long class of TypeScript take seconds)
        let looks = if &*config.name == "typescript" { 2 } else { 12 };
        for i in (0..count.saturating_sub(3)).step_by((count / looks).max(1)) {
            let (from, b, to) = (scan.starts[i], scan.starts[i + 1].at, scan.starts[i + 2]);
            let a = from.at;
            let (lead, tail) = scan.around(&config, from, Some(to));
            let part = format!("{lead}{}{tail}", &text[a..to.at]);
            let mut part = whole(registry, &config.name, &part);
            let lead = lead.len();
            let shifted = |mut s: crate::Span| {
                (s.start, s.end) = (s.start + a - lead, s.end + a - lead);
                s
            };
            let spans = part.highlights(registry, lead..lead + b - a, &all);
            let spans: Vec<_> = spans.into_iter().map(shifted).collect();
            let expected = doc.highlights(registry, a..b, &all);
            if spans != expected {
                let other = spans.iter().zip(&expected).find(|(a, b)| a != b);
                let near = &text[text.floor_char_boundary(a)..b.min(a + 60)];
                return Some(format!(
                    "colours from {i} of {count}: {other:?} in {near:?}"
                ));
            }
        }
        None
    }

    /// Has `test` look at each of the [`nested`] texts, some at a time, and
    /// tells all it finds.
    fn each_nested(test: impl Fn(&mut Registry, &str, &str, String) -> Vec<String> + Sync) {
        let left = std::sync::Mutex::new(nested());
        let problems = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let mut registry = Registry::new();
                    loop {
                        let next = left.lock().unwrap().pop();
                        let Some((lang, what, text)) = next else {
                            break;
                        };
                        let found = test(&mut registry, lang, what, text);
                        problems.lock().unwrap().extend(found);
                    }
                });
            }
        });
        let problems = problems.into_inner().unwrap();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn the_inside_of_a_long_thing_is_split() {
        each_nested(|registry, lang, what, text| {
            let mut problems = Vec::new();
            let mut problem = |p: String| problems.push(format!("{lang}, {what}: {p}"));
            let mut doc = whole(registry, lang, &text);
            let config = doc.config().clone();
            let Some(scan) = Scan::new(&config, &&*text) else {
                problem("not in parts".into());
                return problems;
            };
            if !scan.starts.windows(2).all(|w| w[0].at < w[1].at) {
                problem("the starts are not in order".into());
            }
            let longest = scan.starts.windows(2).map(|w| w[1].at - w[0].at).max();
            if longest.is_none_or(|l| l > LONG + 2 * APART) {
                problem(format!("{longest:?} bytes without a start"));
            }
            differs(&scan, &doc).into_iter().for_each(&mut problem);
            let other = colours(registry, &scan, &mut doc);
            other.into_iter().for_each(&mut problem);
            problems
        });
    }

    /// The scan after an edit, and whether [`Scan::apply`] is sure of it.
    fn edited_once(
        scan: &mut Scan,
        config: &HighlightConfig,
        text: &mut String,
        range: Range<usize>,
        new: &str,
    ) -> bool {
        text.replace_range(range.clone(), new);
        let edit = (range.clone(), range.start..range.start + new.len());
        let dirty = edit.1.clone();
        scan.follow(&[edit]);
        let patch = Scan::again(&scan.known(), config, &&**text, dirty).unwrap();
        scan.apply(patch, config, text.len())
    }

    /// The scan after an edit, which goes through all of the text again where
    /// [`Scan::apply`] says so.
    fn edited(
        scan: &mut Scan,
        config: &HighlightConfig,
        text: &mut String,
        range: Range<usize>,
        new: &str,
    ) -> bool {
        let sure = edited_once(scan, config, text, range, new);
        if !sure {
            if let Some(new) = Scan::new(config, &&**text) {
                *scan = new;
            }
        }
        sure
    }

    #[test]
    fn edits_in_a_long_thing_are_looked_at_alone() {
        each_nested(|registry, lang, what, mut text| {
            let mut problems = Vec::new();
            let config = registry.builtin(lang).unwrap();
            let Some(mut scan) = Scan::new(&config, &&*text) else {
                return problems;
            };
            let starts = scan.starts.len();
            let place = |scan: &Scan, n: usize| scan.starts[starts * n / 10].at;
            let (a, b, c) = (place(&scan, 2), place(&scan, 5), place(&scan, 8));
            let thing = |scan: &Scan, at: usize| {
                let i = scan.starts.partition_point(|s| s.at <= at);
                at..scan.starts[i].at
            };
            let (first, second) = (thing(&scan, a), thing(&scan, b));
            let copy = text[first.clone()].to_string();
            let same_level = scan.start_before(a).level == scan.start_before(b).level
                && scan.start_before(first.end).level == scan.start_before(a).level;
            // things more, things less, spaces, and at both ends
            let mut edits = vec![(c..c, "\n".to_string())];
            if same_level {
                edits.push((second.start..second.start, copy));
                edits.push((first, String::new()));
            }
            edits.push((0..0, "\n".into()));
            if lang == "php" {
                edits.pop();
            }
            edits.push((usize::MAX..usize::MAX, "\n".into()));
            for (range, new) in edits {
                let range = range.start.min(text.len())..range.end.min(text.len());
                let what = format!("{lang}, {what}, {range:?} now {}", new.len());
                let sure = edited(&mut scan, &config, &mut text, range, &new);
                if !sure {
                    problems.push(format!("{what}: all of it again"));
                }
                let mut doc = whole(registry, lang, &text);
                if doc.tree().unwrap().root_node().has_error() {
                    problems.push(format!("{what}: a mistake in the test"));
                }
                let differs = differs(&scan, &doc);
                let differs = differs.or_else(|| colours(registry, &scan, &mut doc));
                problems.extend(differs.map(|d| format!("{what}: {d}")));
            }
            problems
        });
    }

    /// What is half typed, or a mistake, and put right again leaves nothing.
    #[test]
    fn mistakes_in_a_long_thing_leave_nothing() {
        each_nested(|registry, lang, what, mut text| {
            let mut problems = Vec::new();
            let config = registry.builtin(lang).unwrap();
            let Some(mut scan) = Scan::new(&config, &&*text) else {
                return problems;
            };
            let before = scan.clone();
            for (n, wrong) in ["{", "}", "]", "\"", "(", "<div>", "</table>", "x:\n"]
                .iter()
                .enumerate()
            {
                // at a start, and in the middle of something
                let start = scan.starts[scan.starts.len() * (n + 1) / 10].at;
                for at in [start, text.floor_char_boundary(start + 37)] {
                    let was = text.clone();
                    // (as the editor does it: see syntax_sections.rs)
                    let mut doubt = !edited_once(&mut scan, &config, &mut text, at..at, wrong);
                    if doubt {
                        let new = Scan::new(&config, &&*text);
                        let new = new
                            .filter(|new| !new.unclosed() || new.errors.len() < scan.errors.len());
                        doubt = new.is_none();
                        scan = new.unwrap_or(scan);
                    }
                    let range = at..at + wrong.len();
                    if !edited_once(&mut scan, &config, &mut text, range, "") || doubt {
                        let new = Scan::new(&config, &&*text).unwrap();
                        scan = match !new.unclosed() || new.errors.len() < scan.errors.len() {
                            true => new,
                            false => scan,
                        };
                    }
                    assert!(text == was);
                    let same = scan.outline == before.outline
                        && scan.errors == before.errors
                        && scan.runnables == before.runnables;
                    if !same {
                        let (now, then) = (scan.outline.to_vec(), before.outline.to_vec());
                        let first = now.iter().zip(&then);
                        let first = first.enumerate().find(|(_, (a, b))| a != b);
                        problems.push(format!(
                            "{lang}, {what}: {wrong:?} at {at}, {} and {} items, {} mistakes, {first:?}",
                            scan.outline.len(),
                            before.outline.len(),
                            scan.errors.len(),
                        ));
                        scan = Scan::new(&config, &&*text).unwrap();
                    }
                }
            }
            problems
        });
    }

    /// Something put around all of a text, one end after the other, and what
    /// closes a class in the middle of it.
    #[test]
    fn what_is_around_may_change() {
        let mut registry = Registry::new();
        let mut problems = Vec::new();
        let wraps = [
            ("json", "{\"a\": ", "}"),
            ("java", "class A {\n", "}\n"),
            ("cpp", "namespace y {\n", "}\n"),
            ("html", "<div>\n", "</div>\n"),
        ];
        for (lang, before, after) in wraps {
            let all = nested();
            let (_, _, text) = all.iter().find(|(l, ..)| *l == lang).unwrap();
            let mut text = match lang {
                "java" => text.split_once('\n').unwrap().1.to_string(),
                "html" => text.split_once("<body>\n").unwrap().1.to_string(),
                _ => text.clone(),
            };
            let config = registry.builtin(lang).unwrap();
            let mut scan = Scan::new(&config, &&*text).unwrap();
            let end = |t: &String| t.len()..t.len();
            edited(&mut scan, &config, &mut text, 0..0, before);
            let last = end(&text);
            edited(&mut scan, &config, &mut text, last, after);
            // as when the editor asks for all of it
            let whole = whole(&mut registry, lang, &text);
            let new = Scan::new(&config, &&*text).unwrap();
            problems.extend(differs(&new, &whole).map(|d| format!("{lang}, new: {d}")));
            let sure = scan.outline == new.outline;
            println!(
                "{lang}: {} mistakes, right at once: {sure}",
                scan.errors.len()
            );
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// One token is no list.
    #[test]
    fn a_text_without_things_is_not_split() {
        let mut registry = Registry::new();
        let config = registry.builtin("json").unwrap();
        let text = format!("[\"{}\"]", "a".repeat(LONGEST + PIECE));
        assert!(Scan::new(&config, &&*text).is_none());
    }

    /// `scan` after an edit of `text`.
    fn edit(
        scan: &mut Scan,
        config: &HighlightConfig,
        text: &mut String,
        range: Range<usize>,
        new: &str,
    ) {
        text.replace_range(range.clone(), new);
        let edit = (range.clone(), range.start..range.start + new.len());
        let dirty = edit.1.clone();
        scan.follow(&[edit]);
        let patch = Scan::again(&scan.known(), config, &&**text, dirty).unwrap();
        scan.apply(patch, config, text.len());
    }

    #[test]
    fn an_edit_is_looked_at_alone() {
        let mut registry = Registry::new();
        for lang in LANGS {
            let mut text = text(lang, 3 * PIECE);
            let config = registry.builtin(lang).unwrap();
            let mut scan = Scan::new(&config, &&*text).unwrap();
            let more = part(lang).replace("{n}", "77777");
            let middle = scan.start_before(text.len() / 2).at;
            let far = scan.start_before(text.len() / 4).at;
            // at the start, in the middle, at the end, a piece gone, all of it
            for (range, new) in [
                (0..0, &*more),
                (middle..middle, &more),
                (text.len()..text.len(), &more),
                (far..far + 5_000, ""),
                (middle..middle, "\n"),
            ] {
                let range = text.floor_char_boundary(range.start)..range.end;
                let what = format!("{lang}, {range:?} now {}", new.len());
                edit(&mut scan, &config, &mut text, range, new);
                let doc = whole(&mut registry, lang, &text);
                assert!(scan.starts.windows(2).all(|w| w[0].at < w[1].at), "{what}");
                if !doc.tree().unwrap().root_node().has_error() {
                    same(&scan, &doc, &what);
                }
            }
        }
    }

    /// What is half typed changes nothing far from it, and is marked.
    #[test]
    fn something_left_open_stays_near() {
        let mut registry = Registry::new();
        let mut text = text("rust", 12 * PIECE);
        let config = registry.builtin("rust").unwrap();
        let mut scan = Scan::new(&config, &&*text).unwrap();
        let before = scan.clone();
        let at = text[..4 * PIECE].rfind("    v.len()").unwrap();
        edit(&mut scan, &config, &mut text, at..at, "    foo((\n");
        assert!(!scan.errors.is_empty());
        let far = |s: &Scan| {
            let far = s.outline.to_vec().into_iter();
            far.filter(|i| i.range.start > 9 * PIECE + 100).count()
        };
        assert!(far(&before) - far(&scan) <= 1);
        // and closed again
        edit(&mut scan, &config, &mut text, at..at + 10, "");
        assert!(scan.errors.is_empty());
        assert_eq!(scan.outline, before.outline);
        assert_eq!(scan.runnables, before.runnables);
    }

    /// Many edits at once, with some more while the text is looked through.
    #[test]
    fn many_edits_are_followed() {
        let mut registry = Registry::new();
        for lang in ["rust", "javascript", "markdown"] {
            let mut text = text(lang, 5 * PIECE);
            let config = registry.builtin(lang).unwrap();
            let mut scan = Scan::new(&config, &&*text).unwrap();
            let insert = |text: &mut String, places: &[usize], new: &str| -> Vec<Edit> {
                let mut out = Vec::new();
                for (n, &at) in places.iter().enumerate() {
                    let start = at + n * new.len();
                    text.insert_str(start, new);
                    out.push((at..at, start..start + new.len()));
                }
                out
            };
            let places: Vec<usize> = scan.starts.iter().map(|s| s.at).step_by(5).collect();
            let edits = insert(&mut text, &places, "\n\n");
            let starts = scan.starts.len();
            scan.follow(&edits);
            assert_eq!(scan.starts.len(), starts, "they are all still there");
            let dirty = edits[0].1.start..edits.last().unwrap().1.end;
            let before = text.clone();
            let mut patch = Scan::again(&scan.known(), &config, &&*before, dirty).unwrap();
            // typed meanwhile
            let edits = insert(&mut text, &[scan.starts[9].at, scan.starts[20].at], "\n");
            scan.follow(&edits);
            patch.follow(&edits);
            scan.apply(patch, &config, text.len());
            let dirty = edits[0].1.start..edits[1].1.end;
            let patch = Scan::again(&scan.known(), &config, &&*text, dirty).unwrap();
            scan.apply(patch, &config, text.len());
            same(&scan, &whole(&mut registry, lang, &text), lang);
        }
    }
}
