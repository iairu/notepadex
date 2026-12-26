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
//! After an edit only the things around it are looked at again.

use crate::errors::{self, SyntaxError, MAX_ERRORS};
use crate::outline::OutlineItem;
use crate::registry::HighlightConfig;
use crate::runnables::Runnable;
use std::ops::Range;
use std::sync::Arc;
use tree_sitter::{Node, Parser, Tree};

/// Bytes parsed at once.
const PIECE: usize = if cfg!(test) { 32 << 10 } else { 256 << 10 };

/// The longest piece. A text with a longer thing at its top level (one class
/// or namespace around everything) is not for this module.
const LONGEST: usize = 8 * PIECE;

/// The longest one after an edit: a bracket that was just opened takes in all
/// that follows, until it is closed.
const LONGEST_AGAIN: usize = 4 * PIECE;

/// Bytes after an edit that are parsed with it at least.
const AFTER: usize = 8 << 10;

/// The starts kept are this far apart at least.
const APART: usize = 2 << 10;

/// Whether texts of a language are a list of things that mean the same
/// wherever they are in it.
pub fn splits(config: &HighlightConfig) -> bool {
    // (a grammar of an extension runs in a store of its own)
    !config.wasm && is_list(&config.name)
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
            | "ini"
            | "java"
            | "javascript"
            | "kotlin"
            | "less"
            | "lua"
            | "markdown"
            | "python"
            | "ruby"
            | "rust"
            | "scss"
            | "swift"
            | "tsx"
            | "typescript"
            | "zig"
    )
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

/// What was found in a text. Places are bytes of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scan {
    /// Where things at the top level begin, in order; 0 is the first.
    pub starts: Arc<Vec<usize>>,
    pub outline: Arc<Vec<OutlineItem>>,
    pub runnables: Arc<Vec<Runnable>>,
    pub errors: Arc<Vec<SyntaxError>>,
}

/// What was found in some pieces.
#[derive(Default)]
struct Found {
    starts: Vec<usize>,
    outline: Vec<OutlineItem>,
    runnables: Vec<Runnable>,
    errors: Vec<SyntaxError>,
}

impl Scan {
    /// Looks through all of a text. `None` when it cannot be done in parts.
    pub fn new(config: &HighlightConfig, text: &dyn Source) -> Option<Scan> {
        let mut scanner = Scanner::new(config, text)?;
        scanner.run(0, &[], None)?;
        let mut found = scanner.found;
        found.errors.truncate(MAX_ERRORS);
        // they stay for as long as the text is open
        found.starts.shrink_to_fit();
        found.outline.shrink_to_fit();
        found.runnables.shrink_to_fit();
        if &*config.name == "markdown" {
            nest(&mut found.outline, text.len());
        }
        Some(Scan {
            starts: Arc::new(found.starts),
            outline: Arc::new(found.outline),
            runnables: Arc::new(found.runnables),
            errors: Arc::new(found.errors),
        })
    }

    /// Looks again through what was edited of a text, bytes `dirty` of it.
    /// `starts` are those of its scan, which has [followed](Self::follow)
    /// the edits. `None` when nobody waits for it any more.
    pub fn again(
        starts: &[usize],
        config: &HighlightConfig,
        text: &dyn Source,
        dirty: Range<usize>,
    ) -> Option<Patch> {
        // the thing before may go on now, too
        let before = starts.partition_point(|&s| s < dirty.start);
        let from = starts.get(before.saturating_sub(2)).copied();
        let from = from.unwrap_or(0);
        let after = starts.partition_point(|&s| s <= dirty.end);
        let mut scanner = Scanner::new(config, text)?;
        let end = scanner.run(from, &starts[after..], Some(dirty.end))?;
        let found = scanner.found;
        Some(Patch {
            range: from..end,
            last: end >= text.len(),
            found: Scan {
                starts: Arc::new(found.starts),
                outline: Arc::new(found.outline),
                runnables: Arc::new(found.runnables),
                errors: Arc::new(found.errors),
            },
        })
    }

    /// Puts what was found [again](Self::again) in the place of what was
    /// there. The text has `len` bytes.
    pub fn apply(&mut self, patch: Patch, config: &HighlightConfig, len: usize) {
        let Patch { range, last, found } = patch;
        let to = if last { usize::MAX } else { range.end };
        let place = range.start..to;
        put(&mut self.starts, found.starts, &place, |s| *s);
        put(&mut self.outline, found.outline, &place, |i| i.range.start);
        put(&mut self.runnables, found.runnables, &place, |r| {
            r.run.start
        });
        put(&mut self.errors, found.errors, &place, |e| e.range.start);
        if self.errors.len() > MAX_ERRORS {
            Arc::make_mut(&mut self.errors).truncate(MAX_ERRORS);
        }
        if &*config.name == "markdown" {
            let outline: &mut Vec<OutlineItem> = Arc::make_mut(&mut self.outline);
            nest(outline, len);
        }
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
        let from = starts.partition_point(|&s| s <= first);
        let to = starts.partition_point(|&s| s <= last);
        starts[to..]
            .iter_mut()
            .for_each(|s| *s = s.wrapping_add(by));
        let near: Vec<usize> = starts[from..to]
            .iter()
            .filter(|&&s| {
                let i = edits.partition_point(|(old, _)| old.start < s);
                i == 0 || s > edits[i - 1].0.end
            })
            .map(|&s| now(s))
            .collect();
        starts.splice(from..to, near);

        for i in Arc::make_mut(&mut self.outline) {
            if i.range.end <= first {
                continue;
            }
            moved(&mut i.range);
            moved(&mut i.name_range);
            i.body.iter_mut().for_each(moved);
            i.annotation.iter_mut().for_each(moved);
        }
        for r in Arc::make_mut(&mut self.runnables) {
            moved(&mut r.run);
        }
        for e in Arc::make_mut(&mut self.errors) {
            moved(&mut e.range);
        }
    }

    /// The start of the thing at byte `at`, or of one a little before it.
    pub fn start_before(&self, at: usize) -> usize {
        let after = self.starts.partition_point(|&s| s <= at);
        after.checked_sub(1).map_or(0, |i| self.starts[i])
    }

    /// The first start from byte `at` on.
    pub fn start_after(&self, at: usize) -> Option<usize> {
        let i = self.starts.partition_point(|&s| s < at);
        self.starts.get(i).copied()
    }

    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        fn list<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        // (a text and its marks: two small pieces of memory)
        list(&self.starts)
            + list(&self.outline)
            + self.outline.len() * 96
            + list(&self.runnables)
            + self.runnables.len() * 200
            + list(&self.errors)
    }
}

/// What [`Scan::again`] found.
pub struct Patch {
    /// The part of the text it is of.
    range: Range<usize>,
    /// That goes to the end of the text.
    last: bool,
    found: Scan,
}

impl Patch {
    /// Moves it along with edits of the text.
    pub fn follow(&mut self, edits: &[Edit]) {
        self.found.follow(edits);
        self.range = now(edits, self.range.start)..now(edits, self.range.end);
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

struct Scanner<'a> {
    config: &'a HighlightConfig,
    text: &'a dyn Source,
    parser: Parser,
    found: Found,
}

/// A piece of the text and its tree.
struct Piece {
    at: usize,
    text: String,
    tree: Tree,
}

impl<'a> Scanner<'a> {
    fn new(config: &'a HighlightConfig, text: &'a dyn Source) -> Option<Scanner<'a>> {
        let mut parser = Parser::new();
        parser.set_language(&config.language).ok()?;
        Some(Scanner {
            config,
            text,
            parser,
            found: Found::default(),
        })
    }

    fn parse(&mut self, range: Range<usize>) -> Option<Piece> {
        if self.text.given_up() {
            return None;
        }
        let text = self.text.part(range.clone());
        let tree = self.parser.parse(&text, None)?;
        Some(Piece {
            at: range.start,
            text,
            tree,
        })
    }

    /// Goes through the text from `at`, where a thing begins. After an edit
    /// that ends at `edited` it stops at one of `known`, starts of things
    /// after it, and how far it came is returned.
    fn run(&mut self, mut at: usize, known: &[usize], edited: Option<usize>) -> Option<usize> {
        let len = self.text.len();
        let mut longest = if edited.is_some() {
            LONGEST_AGAIN
        } else {
            LONGEST
        };
        'pieces: loop {
            // up to where it goes on as before
            let stop = edited.map(|edited| {
                let from = at.max(edited) + AFTER;
                let i = known.partition_point(|&s| s < from);
                known.get(i).copied().unwrap_or(len)
            });
            if let Some(stop) = stop.filter(|s| s - at <= PIECE) {
                let piece = self.parse(at..stop)?;
                if stop == len || is_whole(&piece) {
                    self.take(&piece, piece.text.len());
                    return Some(stop);
                }
            }
            let mut size = PIECE;
            while size <= longest {
                let end = self.end_of(at, size);
                let piece = self.parse(at..end)?;
                if end == len {
                    self.take(&piece, piece.text.len());
                    return Some(len);
                }
                if let Some(cut) = boundaries(self.config, &piece).pop() {
                    self.take(&piece, cut);
                    at += cut;
                    if known.binary_search(&at).is_ok() {
                        return Some(at);
                    }
                    continue 'pieces;
                }
                size *= 2;
            }
            // something is open there: as if it ended with the next thing
            // that was known
            let stop = stop?;
            let end = match stop - at <= longest {
                true => stop,
                false => self.end_of(at, PIECE),
            };
            let piece = self.parse(at..end)?;
            self.take(&piece, piece.text.len());
            at = end;
            if at == stop {
                return Some(at);
            }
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
        let from = self.text.floor(at + size / 2).max(at);
        let to = self.text.floor(at + size);
        let half = self.text.part(from..to);
        let bytes = half.as_bytes();
        let (mut line, mut flush) = (None, None);
        for i in memrchr_lines(bytes) {
            let Some(&first) = bytes.get(i) else { continue };
            line = line.or(Some(i));
            if first.is_ascii_alphabetic() || matches!(first, b'#' | b'@' | b'/' | b'[' | b'.') {
                flush = flush.or(Some(i));
                let blank = bytes[..i - 1].ends_with(b"\n") || bytes[..i - 1].ends_with(b"\n\r");
                if blank {
                    return from + i;
                }
            }
        }
        from + flush.or(line).unwrap_or(half.len())
    }

    /// Keeps what begins in the first `cut` bytes of a piece.
    fn take(&mut self, piece: &Piece, cut: usize) {
        let (at, tree, text) = (piece.at, &piece.tree, &*piece.text);
        let found = &mut self.found;
        let mut last = at;
        found.starts.push(at);
        for b in boundaries(self.config, piece) {
            if b < cut && at + b - last >= APART {
                last = at + b;
                found.starts.push(last);
            }
        }
        let shift = |r: &mut Range<usize>| *r = r.start + at..r.end + at;
        if let Some(config) = self.config.outline() {
            let items = crate::outline::outline(config, tree, text, false);
            for mut i in items.into_iter().filter(|i| i.range.start < cut) {
                shift(&mut i.range);
                shift(&mut i.name_range);
                i.body.iter_mut().for_each(shift);
                i.annotation.iter_mut().for_each(shift);
                found.outline.push(i);
            }
        }
        // the runnable of a shell script is the first thing in it
        let first_only = &*self.config.name == "bash";
        if let Some(config) = self.config.runnables().filter(|_| !first_only || at == 0) {
            let items = crate::runnables::runnables(config, tree, text);
            for mut r in items.into_iter().filter(|r| r.run.start < cut) {
                shift(&mut r.run);
                found.runnables.push(r);
            }
        }
        if found.errors.len() < MAX_ERRORS && tree.root_node().has_error() {
            let errors = errors::check(&self.config.name, tree, text);
            for mut e in errors.into_iter().filter(|e| e.range.start < cut) {
                shift(&mut e.range);
                found.errors.push(e);
            }
        }
    }
}

/// The starts of the lines of `bytes`, the last one first.
fn memrchr_lines(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let breaks = bytes.iter().enumerate().rev();
    breaks.filter(|(_, b)| **b == b'\n').map(|(i, _)| i + 1)
}

/// Whether nothing of a piece goes on after its end.
fn is_whole(piece: &Piece) -> bool {
    let root = piece.tree.root_node();
    if root.is_error() {
        return false;
    }
    let mut cursor = root.walk();
    let mut last = None;
    for child in root.children(&mut cursor) {
        if child.is_error() && opens(child) {
            return false;
        }
        last = Some(child);
    }
    !last.is_some_and(|c| c.has_error())
}

/// Whether an error has a bracket in it that is not closed: what follows
/// belongs into it.
fn opens(error: Node) -> bool {
    let mut cursor = error.walk();
    let mut open = 0i32;
    for c in error.children(&mut cursor) {
        if errors::closing(c.kind()).is_some() {
            open += 1;
        } else if errors::is_closing(c.kind()) {
            open = (open - 1).max(0);
        }
    }
    open > 0
}

/// Where in a piece things begin that are parsed the same without what is
/// before them, whatever follows the piece. In order, without its start.
fn boundaries(config: &HighlightConfig, piece: &Piece) -> Vec<usize> {
    let mut out = Vec::new();
    let root = piece.tree.root_node();
    if root.is_error() {
        return out;
    }
    let text = piece.text.as_bytes();
    if &*config.name == "markdown" {
        headings(root, text, &mut out);
        return out;
    }
    let mut cursor = root.walk();
    // the thing before is complete, and does not belong to the next
    let mut ended = false;
    for child in root.children(&mut cursor) {
        if child.is_error() {
            if opens(child) {
                break;
            }
            ended = false;
            continue;
        }
        if !child.is_named() {
            continue;
        }
        let start = child.start_byte();
        if ended && start > 0 && text[start - 1] == b'\n' {
            out.push(start);
        }
        ended = !child.has_error() && !leads(child);
    }
    out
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
        for (a, b) in scan.outline.iter().zip(&outline) {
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
            assert_eq!(scan.starts[0], 0);
            assert!(scan.starts.windows(2).all(|w| w[0] < w[1]));

            // the colours from any start are those of the whole
            let mut doc = doc;
            let all = |_: u32| true;
            for i in (1..scan.starts.len() - 8).step_by(scan.starts.len() / 3) {
                let (a, b) = (scan.starts[i], scan.starts[i + 1]);
                let mut part = whole(&mut registry, lang, &text[a..scan.starts[i + 2]]);
                let shifted = |mut s: crate::Span| {
                    (s.start, s.end) = (s.start + a, s.end + a);
                    s
                };
                let spans = part.highlights(&mut registry, 0..b - a, &all);
                let spans: Vec<_> = spans.into_iter().map(shifted).collect();
                assert_eq!(spans, doc.highlights(&mut registry, a..b, &all), "{lang}");
            }
        }
    }

    #[test]
    fn one_thing_around_all_is_not_split() {
        let mut registry = Registry::new();
        let inside = text("cpp", LONGEST + PIECE);
        for (lang, text) in [
            ("cpp", format!("namespace x {{\n{inside}}}\n")),
            ("java", format!("class A {{\n{inside}}}\n")),
        ] {
            let config = registry.builtin(lang).unwrap();
            assert!(Scan::new(&config, &&*text).is_none(), "{lang}");
        }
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
        let patch = Scan::again(&scan.starts, config, &&**text, dirty).unwrap();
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
            let middle = scan.start_before(text.len() / 2);
            let far = scan.start_before(text.len() / 4);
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
                assert!(scan.starts.windows(2).all(|w| w[0] < w[1]), "{what}");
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
            let far = s.outline.iter();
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
            let places: Vec<usize> = scan.starts.iter().copied().step_by(5).collect();
            let edits = insert(&mut text, &places, "\n\n");
            let starts = scan.starts.len();
            scan.follow(&edits);
            assert_eq!(scan.starts.len(), starts, "they are all still there");
            let dirty = edits[0].1.start..edits.last().unwrap().1.end;
            let before = text.clone();
            let mut patch = Scan::again(&scan.starts, &config, &&*before, dirty).unwrap();
            // typed meanwhile
            let edits = insert(&mut text, &[scan.starts[9], scan.starts[20]], "\n");
            scan.follow(&edits);
            patch.follow(&edits);
            scan.apply(patch, &config, text.len());
            let dirty = edits[0].1.start..edits[1].1.end;
            let patch = Scan::again(&scan.starts, &config, &&*text, dirty).unwrap();
            scan.apply(patch, &config, text.len());
            same(&scan, &whole(&mut registry, lang, &text), lang);
        }
    }
}
