//! View > Live Markdown Editing: what each line of a document is (heading,
//! code, table, callout, math...), and the blocks that are drawn as one:
//! tables, formulas and diagrams.
//!
//! While the document is typed in, only the block around the change is read
//! again ([`Blocks::updated`]): a key costs the same in a note of ten lines
//! and in one of a hundred thousand.

use egui::Vec2;
use nex_core::{Document, TextState};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// What a line is, from the lines around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    /// A line of text over a `===` (1) or `---` (2) line.
    SetextText(u8),
    SetextRule,
    /// The ``` or ~~~ lines around fenced code, and the code.
    FenceOpen,
    FenceClose,
    Code,
    /// The `---` block at the top of the document (YAML).
    FrontMatter,
    TableHeader,
    TableRule,
    TableRow,
    /// `$$` lines and the formula between them.
    Math,
    /// `> [!note] Title`, and the quoted lines under it.
    CalloutTitle(Callout),
    Callout(Callout),
}

/// The families Obsidian's and GitHub's callouts come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Callout {
    Note,
    Tip,
    Question,
    Warning,
    Danger,
    Example,
    Quote,
}

impl Callout {
    /// The callout named in `[!name]`; a name nobody knows is a note.
    fn of(name: &str) -> Callout {
        match name.to_ascii_lowercase().as_str() {
            "tip" | "hint" | "important" | "success" | "check" | "done" => Callout::Tip,
            "question" | "help" | "faq" => Callout::Question,
            "warning" | "caution" | "attention" => Callout::Warning,
            "failure" | "fail" | "missing" | "danger" | "error" | "bug" => Callout::Danger,
            "example" => Callout::Example,
            "quote" | "cite" => Callout::Quote,
            _ => Callout::Note,
        }
    }
}

/// `> [!name]` at the start of a line: the callout, and where its name and
/// what follows it are, in chars.
pub fn callout_of(line: &str) -> Option<(Callout, Range<usize>, usize)> {
    let t = strip_indent(line)?.strip_prefix('>')?.trim_start();
    let name = t.strip_prefix("[!")?;
    let end = name.find(']')?;
    let from = line.chars().count() - name.chars().count();
    let n = name[..end].chars().count();
    let word = &name[..end];
    if word.is_empty() || !word.chars().all(|c| c.is_alphanumeric() || c == '-') {
        return None;
    }
    let mut after = from + n + 1;
    // Obsidian's folded (-) and unfolded (+) callouts
    if matches!(name[end + 1..].chars().next(), Some('-' | '+')) {
        after += 1;
    }
    Some((Callout::of(word), from..from + n, after))
}

/// A line's kind, and whether a block starts there: where reading may
/// start again after a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Line {
    kind: Kind,
    head: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawing {
    Math,
    Mermaid,
}

/// A formula or a diagram: drawn in place of its lines.
#[derive(Debug, Clone)]
pub struct Figure {
    pub first: usize,
    pub last: usize,
    pub what: Drawing,
    pub source: Arc<str>,
    /// Its size, once it was laid out: ems for math, points for a diagram.
    pub size: Arc<OnceLock<Result<Vec2, String>>>,
    /// What it was before it was typed in, shown until it rests.
    pub before: Option<(Arc<str>, Vec2)>,
}

/// A table, and the widths of its columns once they were asked for.
#[derive(Debug, Clone)]
pub struct Table {
    pub first: usize,
    pub last: usize,
    pub grid: Arc<OnceLock<Arc<crate::live_markdown::Grid>>>,
}

#[derive(Debug, Default)]
pub struct Blocks {
    pub revision: u64,
    state: Option<TextState>,
    lines: Vec<Line>,
    /// The lines that name pictures, whether a line is nothing else, and
    /// the pictures.
    images: Vec<(usize, bool, Vec<String>)>,
    figures: Vec<Figure>,
    tables: Vec<Table>,
    /// The headings that take a row more than their text.
    tall: Vec<usize>,
    /// The lines read again since the state before.
    pub changed: Range<usize>,
}

/// The lines of a document, the last few kept.
struct Lines<'a> {
    doc: &'a Document,
    n: usize,
    kept: [(usize, Rc<str>); 4],
}

impl<'a> Lines<'a> {
    fn new(doc: &'a Document) -> Self {
        let none = || (usize::MAX, Rc::from(""));
        Lines {
            doc,
            n: doc.len_lines(),
            kept: [none(), none(), none(), none()],
        }
    }

    fn get(&mut self, i: usize) -> Option<Rc<str>> {
        if i >= self.n {
            return None;
        }
        let slot = &mut self.kept[i % 4];
        if slot.0 != i {
            *slot = (i, self.doc.line_text(i).into());
        }
        Some(slot.1.clone())
    }
}

impl Blocks {
    pub fn scan(doc: &Document) -> Self {
        let mut b = Blocks::default();
        b.read(doc, 0, None);
        b
    }

    /// The blocks of `doc`, of which `self` are those from before a change.
    pub fn updated(&self, doc: &Document) -> Self {
        let state = self.state.as_ref();
        let Some(state) = state.filter(|s| doc.change_since(s).is_some() || doc.is_state(s)) else {
            return Blocks::scan(doc);
        };
        let Some(c) = doc.change_since(state) else {
            // the same text again (an undo of a key)
            return Blocks {
                revision: doc.revision(),
                state: Some(doc.text_state()),
                lines: self.lines.clone(),
                images: self.images.clone(),
                figures: self.figures.clone(),
                tables: self.tables.clone(),
                tall: self.tall.clone(),
                changed: 0..0,
            };
        };
        let (from, old_to, new_to) = (c.start_point.0, c.old_end_point.0, c.new_end_point.0);
        // `---` at the top looks for its end in the whole document
        let front = self
            .lines
            .iter()
            .take_while(|l| l.kind == Kind::FrontMatter);
        let front = front.take(from + 1).count();
        if from == 0 || front > from || (front == 0 && opens_front_matter(&doc.line_text(0))) {
            return self.scan_after(doc);
        }
        // back to the blank line before the paragraph, and to the start of
        // the block it is in
        let mut start = from.saturating_sub(2);
        let mut back = 0;
        while start > 0 && back < 500 && !is_blank(&doc.line_text(start)) {
            start -= 1;
            back += 1;
        }
        while start > 0 && !self.lines.get(start).is_some_and(|l| l.head) {
            start -= 1;
        }
        let mut b = Blocks {
            lines: Vec::with_capacity(doc.len_lines()),
            ..Default::default()
        };
        b.lines.extend_from_slice(&self.lines[..start]);
        b.read(doc, start, Some((self, old_to, new_to)));
        b
    }

    /// The whole document again, with what is known of its figures.
    fn scan_after(&self, doc: &Document) -> Self {
        let mut b = Blocks::scan(doc);
        carry(&self.figures, &mut b.figures);
        b
    }

    /// Reads the lines from `start` on. With the blocks from before a
    /// change (whose last line was `old_to`, and is `new_to` now) it stops
    /// where the rest is as it was.
    fn read(&mut self, doc: &Document, start: usize, old: Option<(&Blocks, usize, usize)>) {
        let mut lines = Lines::new(doc);
        let n = lines.n;
        let mut i = start;
        let (mut images, mut figures) = (Vec::new(), Vec::new());
        let (mut tables, mut tall) = (Vec::new(), Vec::new());
        // where the old lines go on: their line, and the new one
        let mut rest = None;
        while i < n {
            if let Some((o, old_to, new_to)) = old {
                if i >= new_to + 2 {
                    let was = i - new_to + old_to;
                    let same = o.lines.get(was).is_some_and(|l| l.head)
                        && o.lines[was - 1].kind == self.lines[i - 1].kind;
                    if same && o.lines.len() - was == n - i {
                        rest = Some(was);
                        break;
                    }
                }
            }
            let from = i;
            self.block(&mut lines, &mut i);
            let kind = self.lines[from].kind;
            match kind {
                Kind::TableHeader => tables.push(Table {
                    first: from,
                    last: i - 1,
                    grid: Default::default(),
                }),
                Kind::Math | Kind::FenceOpen => figures.extend(figure(&mut lines, from, i - 1)),
                Kind::Text | Kind::SetextText(_) => {
                    let text = lines.get(from).unwrap_or_default();
                    if matches!(level_of(kind, &text), Some(1 | 2)) {
                        tall.push(from);
                    }
                }
                _ => {}
            }
            for (l, line) in self.lines.iter().enumerate().take(i).skip(from) {
                let kind = line.kind;
                if matches!(kind, Kind::Text | Kind::TableHeader | Kind::TableRow)
                    || matches!(kind, Kind::Callout(_))
                {
                    let text = lines.get(l).unwrap_or_default();
                    let pics = crate::live_images::images_of(&text);
                    if !pics.is_empty() {
                        images.push((l, crate::live_images::only_picture(&text), pics));
                    }
                }
            }
        }
        self.revision = doc.revision();
        self.state = Some(doc.text_state());
        self.changed = start..i;
        let Some((o, ..)) = old else {
            (self.images, self.figures) = (images, figures);
            (self.tables, self.tall) = (tables, tall);
            return;
        };
        // the lists: what is before stays, what is after moves
        let was = rest.unwrap_or(o.lines.len());
        if rest.is_some() {
            self.lines.extend_from_slice(&o.lines[was..]);
        }
        let to = |l: usize| l - was + i;
        let (a, b) = around(&o.images, |x| x.0, start, was);
        self.images = a.to_vec();
        self.images.append(&mut images);
        self.images
            .extend(b.iter().map(|(l, o, p)| (to(*l), *o, p.clone())));
        let (a, b) = around(&o.tall, |x| *x, start, was);
        self.tall = a.to_vec();
        self.tall.append(&mut tall);
        self.tall.extend(b.iter().map(|l| to(*l)));
        let (a, b) = around(&o.tables, |x| x.first, start, was);
        self.tables = a.to_vec();
        self.tables.append(&mut tables);
        self.tables.extend(b.iter().map(|t| Table {
            first: to(t.first),
            last: to(t.last),
            grid: t.grid.clone(),
        }));
        let (a, b) = around(&o.figures, |x| x.first, start, was);
        carry(&o.figures[a.len()..o.figures.len() - b.len()], &mut figures);
        self.figures = a.to_vec();
        self.figures.append(&mut figures);
        self.figures.extend(b.iter().map(|f| Figure {
            first: to(f.first),
            last: to(f.last),
            ..f.clone()
        }));
    }

    /// The next line, in the block that starts at `first`.
    fn put(&mut self, first: usize, kind: Kind) {
        let head = self.lines.len() == first;
        self.lines.push(Line { kind, head });
    }

    /// Reads the block at line `i`, and moves `i` after it.
    fn block(&mut self, lines: &mut Lines, i: &mut usize) {
        let first = *i;
        let line = lines.get(first).unwrap_or_default();
        if first == 0 && opens_front_matter(&line) {
            let end = (1..lines.n).find(|&l| {
                let t = lines.doc.line_text(l);
                matches!(t.trim_end(), "---" | "...")
            });
            if let Some(end) = end {
                (0..=end).for_each(|_| self.put(first, Kind::FrontMatter));
                *i = end + 1;
                return;
            }
        }
        if let Some((c, n)) = fence_of(&line) {
            self.put(first, Kind::FenceOpen);
            let mut j = first + 1;
            while let Some(l) = lines.get(j) {
                j += 1;
                let closes = strip_indent(&l).is_some_and(|t| {
                    let t = t.trim_end();
                    t.chars().count() >= n && t.chars().all(|x| x == c)
                });
                if closes {
                    self.put(first, Kind::FenceClose);
                    break;
                }
                self.put(first, Kind::Code);
            }
            *i = j;
            return;
        }
        if let Some(last) = math_end(lines, first, &line) {
            (first..=last).for_each(|_| self.put(first, Kind::Math));
            *i = last + 1;
            return;
        }
        // a table: a header row, the rule under it and the rows after
        if line.contains('|') && lines.get(first + 1).is_some_and(|l| is_table_rule(&l)) {
            self.put(first, Kind::TableHeader);
            self.put(first, Kind::TableRule);
            let mut j = first + 2;
            while lines
                .get(j)
                .is_some_and(|l| !is_blank(&l) && l.contains('|'))
            {
                self.put(first, Kind::TableRow);
                j += 1;
            }
            *i = j;
            return;
        }
        if let Some((c, ..)) = callout_of(&line) {
            self.put(first, Kind::CalloutTitle(c));
            let mut j = first + 1;
            while lines
                .get(j)
                .is_some_and(|l| strip_indent(&l).is_some_and(|t| t.starts_with('>')))
            {
                self.put(first, Kind::Callout(c));
                j += 1;
            }
            *i = j;
            return;
        }
        if let Some(level) = lines.get(first + 1).and_then(|l| setext_level(&l)) {
            let after_text = first == 0
                || lines.get(first - 1).is_some_and(|l| is_blank(&l))
                || self.lines[first - 1].kind != Kind::Text;
            if after_text && plain_paragraph(&line) {
                let head = Line {
                    kind: Kind::SetextText(level),
                    head: true,
                };
                self.lines.push(head);
                self.lines.push(Line {
                    kind: Kind::SetextRule,
                    head: false,
                });
                *i = first + 2;
                return;
            }
        }
        self.put(first, Kind::Text);
        *i = first + 1;
    }

    /// The lines that name pictures, and the pictures each names.
    pub fn images(&self) -> &[(usize, bool, Vec<String>)] {
        &self.images
    }

    pub fn figures(&self) -> &[Figure] {
        &self.figures
    }

    pub fn tables(&self) -> &[Table] {
        &self.tables
    }

    /// The headings that take a row more than their text.
    pub fn tall(&self) -> &[usize] {
        &self.tall
    }

    pub fn is_tall(&self, line: usize) -> bool {
        self.tall.binary_search(&line).is_ok()
    }

    pub fn kind(&self, line: usize) -> Kind {
        self.lines.get(line).map_or(Kind::Text, |l| l.kind)
    }

    pub fn table_at(&self, line: usize) -> Option<&Table> {
        let n = self.tables.partition_point(|t| t.first <= line);
        self.tables[..n].last().filter(|t| line <= t.last)
    }

    pub fn figure_at(&self, line: usize) -> Option<&Figure> {
        let n = self.figures.partition_point(|f| f.first <= line);
        self.figures[..n].last().filter(|f| line <= f.last)
    }

    /// The heading level of a line.
    pub fn heading(&self, line: usize, text: &str) -> Option<u8> {
        level_of(self.kind(line), text)
    }

    /// The fenced code around `line`: the lines of its fences.
    pub fn code_around(&self, line: usize) -> Option<(usize, usize)> {
        let in_code = |k| matches!(k, Kind::Code | Kind::FenceOpen | Kind::FenceClose);
        if !in_code(self.kind(line)) {
            return None;
        }
        let open = (0..=line)
            .rev()
            .find(|&l| self.kind(l) == Kind::FenceOpen)?;
        let mut last = line;
        while self.kind(last) != Kind::FenceClose
            && last + 1 < self.lines.len()
            && matches!(self.kind(last + 1), Kind::Code | Kind::FenceClose)
        {
            last += 1;
        }
        Some((open, last))
    }

    #[cfg(test)]
    pub fn kinds(&self) -> Vec<Kind> {
        self.lines.iter().map(|l| l.kind).collect()
    }

    /// Everything but the text it was read from, to compare two.
    #[cfg(test)]
    fn all(&self) -> String {
        let figures: Vec<_> = self
            .figures
            .iter()
            .map(|f| (f.first, f.last, f.what, &f.source))
            .collect();
        let tables: Vec<_> = self.tables.iter().map(|t| (t.first, t.last)).collect();
        format!(
            "{:?} {:?} {figures:?} {tables:?} {:?}",
            self.lines, self.images, self.tall
        )
    }
}

/// The items of a sorted list before line `start` and from line `was` on.
fn around<T>(list: &[T], line: impl Fn(&T) -> usize, start: usize, was: usize) -> (&[T], &[T]) {
    let a = list.partition_point(|x| line(x) < start);
    let b = list.partition_point(|x| line(x) < was).max(a);
    (&list[..a], &list[b..])
}

/// Figures read again: one that did not change keeps its size, one that did
/// keeps the picture it had.
fn carry(old: &[Figure], new: &mut [Figure]) {
    let paired = old.len() == new.len();
    for (k, f) in new.iter_mut().enumerate() {
        if let Some(o) = old
            .iter()
            .find(|o| o.what == f.what && o.source == f.source)
        {
            f.size = o.size.clone();
            f.before = o.before.clone();
        } else if let Some(o) = old.get(k).filter(|o| paired && o.what == f.what) {
            f.before = match o.size.get() {
                Some(Ok(size)) => Some((o.source.clone(), *size)),
                _ => o.before.clone(),
            };
        }
    }
}

/// The formula or diagram of the lines `first..=last`, if it is one.
fn figure(lines: &mut Lines, first: usize, last: usize) -> Option<Figure> {
    let open = lines.get(first)?;
    let t = open.trim();
    let text = |lines: &mut Lines, r: Range<usize>| {
        r.filter_map(|l| lines.get(l))
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (what, source) = if let Some(rest) = t.strip_prefix("$$") {
        if first == last {
            (Drawing::Math, rest.strip_suffix("$$")?.trim().to_string())
        } else {
            let mut s = rest.to_string();
            s.push('\n');
            s += &text(lines, first + 1..last);
            let end = lines.get(last)?;
            s.push('\n');
            s += end.trim_end().strip_suffix("$$")?;
            (Drawing::Math, s.trim().to_string())
        }
    } else {
        let lang = t.trim_start_matches(['`', '~']).trim();
        let what = match lang.to_ascii_lowercase().as_str() {
            "mermaid" => Drawing::Mermaid,
            "math" | "latex" => Drawing::Math,
            _ => return None,
        };
        // not closed yet: it would take the rest of the document
        let end = lines.get(last)?;
        if last == first || !end.trim().starts_with(t.chars().next()?) {
            return None;
        }
        (what, text(lines, first + 1..last).trim_end().to_string())
    };
    (!source.trim().is_empty()).then(|| Figure {
        first,
        last,
        what,
        source: source.into(),
        size: Default::default(),
        before: None,
    })
}

/// The last line of the `$$` block that starts at `first`. A blank line
/// ends the search: a lone `$$` is text.
fn math_end(lines: &mut Lines, first: usize, line: &str) -> Option<usize> {
    let t = strip_indent(line)?.trim_end();
    let rest = t.strip_prefix("$$")?;
    if let Some(at) = rest.find("$$") {
        return (at + 2 == rest.len() && at > 0).then_some(first);
    }
    let mut j = first + 1;
    loop {
        let l = lines.get(j)?;
        let t = l.trim_end();
        if is_blank(t) || j - first > 400 {
            return None;
        }
        if t.ends_with("$$") {
            return Some(j);
        }
        j += 1;
    }
}

fn level_of(kind: Kind, text: &str) -> Option<u8> {
    match kind {
        Kind::SetextText(l) => Some(l),
        Kind::Text => {
            let t = strip_indent(text)?;
            let n = t.bytes().take_while(|b| *b == b'#').count();
            let ends = matches!(t.as_bytes().get(n), None | Some(b' ' | b'\t'));
            ((1..=6).contains(&n) && ends).then_some(n as u8)
        }
        _ => None,
    }
}

fn opens_front_matter(line: &str) -> bool {
    line.trim_end() == "---"
}

/// The opening of a code fence: its character and length.
fn fence_of(line: &str) -> Option<(char, usize)> {
    let t = strip_indent(line)?;
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|&x| x == c).count();
    // a backtick fence's info string has no backticks
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then_some((c, n))
}

/// The line without up to 3 leading spaces (None with more: indented).
fn strip_indent(line: &str) -> Option<&str> {
    let n = line.chars().take_while(|&c| c == ' ').count();
    (n <= 3).then(|| &line[n..])
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// `===` or `---` under text.
fn setext_level(line: &str) -> Option<u8> {
    let t = strip_indent(line)?.trim_end();
    let c = t.chars().next()?;
    if !t.chars().all(|x| x == c) {
        return None;
    }
    match c {
        '=' => Some(1),
        '-' => Some(2),
        _ => None,
    }
}

/// `|---|:---:|` and the like.
fn is_table_rule(line: &str) -> bool {
    line.contains('-') && crate::md_table::delimiter_row(line).is_some()
}

/// Whether a paragraph line could be a setext heading's text: not a list
/// item, quote, heading or other block.
fn plain_paragraph(line: &str) -> bool {
    let Some(t) = strip_indent(line) else {
        return false;
    };
    if t.is_empty() || t.starts_with('<') {
        return false;
    }
    let l = crate::md_format::Lead::of(line);
    let signs: Vec<char> = t.chars().filter(|c| *c != ' ').collect();
    let rule = signs.len() >= 3
        && matches!(signs[0], '-' | '*' | '_')
        && signs.iter().all(|c| *c == signs[0]);
    l.quote.is_empty() && l.marker.is_empty() && l.heading == 0 && !rule
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<Kind> {
        Blocks::scan(&Document::from_bytes(text.as_bytes())).kinds()
    }

    #[test]
    fn blocks_of_a_document() {
        use Kind::*;
        let text = "---\ntitle: x\n---\n# H\n\nTitle\n=====\n\n```rust\nfn x() {}\n# not a heading\n```\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n\npara\n---";
        assert_eq!(
            kinds(text),
            vec![
                FrontMatter,
                FrontMatter,
                FrontMatter,
                Text,
                Text,
                SetextText(1),
                SetextRule,
                Text,
                FenceOpen,
                Code,
                Code,
                FenceClose,
                Text,
                TableHeader,
                TableRule,
                TableRow,
                Text,
                SetextText(2),
                SetextRule
            ]
        );
        // a list item over --- is not a heading
        assert_eq!(kinds("- item\n---"), vec![Text, Text]);
        // a table without outer pipes
        assert_eq!(kinds("a | b\n--|--")[1], TableRule);
    }

    #[test]
    fn callouts_and_math() {
        use Kind::*;
        assert_eq!(
            kinds("> [!TIP]- Title\n> text\nafter"),
            vec![
                CalloutTitle(super::Callout::Tip),
                Kind::Callout(super::Callout::Tip),
                Text
            ]
        );
        let (_, name, after) = callout_of("> [!tip]- Title").unwrap();
        assert_eq!((name, after), (4..7, 9));
        assert_eq!(kinds("$$\nx\n$$\n$$y$$"), vec![Math; 4]);
        // never closed, or closed after a blank line: text
        assert_eq!(kinds("$$\nx\n\n$$"), vec![Text; 4]);
        let doc = Document::from_bytes(
            b"$$\nx^2\n$$\n\n```mermaid\npie\n \"a\": 1\n```\n\n$$ y $$\n```mermaid\npie",
        );
        let b = Blocks::scan(&doc);
        let f: Vec<_> = b
            .figures()
            .iter()
            .map(|f| (f.first, f.last, f.what, f.source.to_string()))
            .collect();
        assert_eq!(
            f,
            vec![
                (0, 2, Drawing::Math, "x^2".to_string()),
                (4, 7, Drawing::Mermaid, "pie\n \"a\": 1".to_string()),
                (9, 9, Drawing::Math, "y".to_string()),
            ]
        );
        assert!(b.figure_at(5).is_some() && b.figure_at(8).is_none());
    }

    #[test]
    fn updated_blocks_are_those_read_anew() {
        let pieces = [
            "# Title\n",
            "text\n",
            "\n",
            "```\n",
            "```mermaid\n",
            "~~~\n",
            "| a | b |\n",
            "|---|---|\n",
            "$$\n",
            "$$x$$\n",
            "---\n",
            "===\n",
            "> [!note] a\n",
            "> b\n",
            "- item\n",
            "![](a.png)\n",
            "|",
            "`",
            "\n\n",
            "## Two\n",
            "x",
        ];
        let mut seed = 11usize;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % n
        };
        for round in 0..30 {
            let mut doc = Document::from_bytes(b"");
            let mut b = Blocks::scan(&doc);
            for step in 0..200 {
                let len = doc.len_chars();
                let at = random(len + 1);
                if random(3) == 0 {
                    doc.replace_range(at, (at + random(12)).min(len), "");
                } else {
                    doc.replace_range(at, at, pieces[random(pieces.len())]);
                }
                if random(10) == 0 {
                    doc.undo();
                }
                b = b.updated(&doc);
                assert_eq!(
                    b.all(),
                    Blocks::scan(&doc).all(),
                    "round {round}, step {step}: {:?}",
                    doc.text()
                );
            }
        }
    }

    #[test]
    fn a_key_reads_only_around_it() {
        let part = "## Part\n\nSome *text* here.\n\n- one\n- two\n\n";
        let mut doc = Document::from_bytes(part.repeat(5_000).as_bytes());
        let b = Blocks::scan(&doc);
        let at = doc.line_start(20_002);
        doc.replace_range(at, at, "x");
        let b = b.updated(&doc);
        assert!(b.changed.len() < 12, "{:?}", b.changed);
    }
}
