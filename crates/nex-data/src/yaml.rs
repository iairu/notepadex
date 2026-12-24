//! YAML 1.2: a tree from the events of saphyr-parser, and its writers.

use crate::gaps;
use crate::tree::*;
use saphyr_parser::{Event, Parser, ScalarStyle, Tag};
use std::collections::HashMap;
use std::ops::Range;

struct Frame {
    id: Id,
    map: bool,
    flow: bool,
    /// The key read, where it is, and where its entry starts.
    key: Option<(String, Range<usize>, usize)>,
}

struct Builder<'a> {
    text: &'a str,
    /// Byte offset of each character; none for ASCII.
    bytes: Vec<usize>,
    tree: Tree,
    /// The end of what was read so far.
    last: usize,
    stack: Vec<Frame>,
    anchors: HashMap<usize, Id>,
    roots: Vec<Id>,
    /// Inside of a key that is a collection: how deep, and where it began.
    skipping: Option<(usize, usize)>,
}

pub fn parse(text: &str) -> Result<Tree, ParseError> {
    let bytes = if text.is_ascii() {
        Vec::new()
    } else {
        text.char_indices().map(|(i, _)| i).collect()
    };
    let mut b = Builder {
        text,
        bytes,
        tree: Tree::new(Format::Yaml),
        last: 0,
        stack: Vec::new(),
        anchors: HashMap::new(),
        roots: Vec::new(),
        skipping: None,
    };
    let mut parser = Parser::new_from_str(text);
    loop {
        match parser.next_event() {
            None => break,
            Some(Err(e)) => {
                let mut m = e.info().to_string();
                if let Some(c) = m.get(..1) {
                    m = c.to_uppercase() + &m[1..];
                }
                return Err(ParseError::new(m, b.byte(e.marker().index())));
            }
            Some(Ok((Event::StreamEnd, _))) => break,
            Some(Ok((e, s))) => {
                let range = b.byte(s.start.index())..b.byte(s.end.index());
                b.event(e, range)?;
            }
        }
    }
    b.gap(text.len());
    let mut tree = b.tree;
    match b.roots.len() {
        0 => return Err(ParseError::new("The document is empty", 0)),
        1 => tree.root = b.roots[0],
        _ => {
            let mut n = Node::new(Kind::Stream, 0..text.len());
            n.children = b.roots.clone();
            let id = tree.add(None, n);
            for r in b.roots {
                tree.nodes[r].parent = Some(id);
            }
            tree.root = id;
        }
    }
    Ok(tree)
}

impl Builder<'_> {
    fn byte(&self, char_index: usize) -> usize {
        if self.bytes.is_empty() {
            char_index.min(self.text.len())
        } else {
            self.bytes
                .get(char_index)
                .copied()
                .unwrap_or(self.text.len())
        }
    }

    /// Collects the comments between what was read and `to`.
    fn gap(&mut self, to: usize) {
        let from = self
            .tree
            .comments
            .last()
            .map_or(self.last, |c| c.end.max(self.last));
        let mut at = from;
        while at < to {
            let Some(i) = self.text[at..to].find('#') else {
                break;
            };
            let p = at + i;
            let before = self.text[..p].chars().next_back();
            if before.is_none_or(|c| c.is_whitespace() || c == '\u{FEFF}') {
                let end = gaps::line_end(self.text, p);
                self.tree.comments.push(p..end);
                at = end;
            } else {
                at = p + 1;
            }
        }
    }

    /// Finds `c` in what comes before `to`, and reads past it.
    fn indicator(&mut self, c: char, to: usize) -> Option<usize> {
        self.gap(to);
        // where nothing follows, the event may stand before the `:`
        let next = self.last + ws(&self.text[self.last..]);
        let i = gaps::find(self.text, self.last..to, c, &self.tree.comments)
            .or_else(|| (c == ':' && self.text[next..].starts_with(c)).then_some(next))?;
        self.last = i + 1;
        Some(i)
    }

    /// Where the anchor and tag before a node end.
    fn after_props(&self, start: usize, end: usize) -> usize {
        let mut at = start;
        loop {
            let rest = &self.text[at..end.max(at)];
            let ws = rest.len() - rest.trim_start().len();
            let word = &rest[ws..];
            if !word.starts_with(['&', '!']) {
                return at;
            }
            let n = word.find(|c: char| c.is_whitespace()).unwrap_or(word.len());
            at += ws + n;
        }
    }

    fn event(&mut self, e: Event, range: Range<usize>) -> Result<(), ParseError> {
        if let Some((depth, start)) = self.skipping {
            match e {
                Event::SequenceStart(..) | Event::MappingStart(..) => {
                    self.skipping = Some((depth + 1, start));
                }
                Event::SequenceEnd | Event::MappingEnd => {
                    self.skipping = Some((depth - 1, start));
                    if depth == 1 {
                        self.skipping = None;
                        let end = start + self.text[start..range.end].trim_end().len();
                        self.last = end;
                        let raw = self.text[start..end].to_string();
                        self.set_key(raw, start..end);
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        let wants_key = self.stack.last().is_some_and(|f| f.map && f.key.is_none());
        match e {
            Event::DocumentStart(_) => {
                self.gap(range.start);
                self.last = self.last.max(range.end);
            }
            Event::DocumentEnd => {
                self.gap(range.start);
                self.last = self.last.max(range.end);
            }
            Event::Alias(id) => {
                let name = self.text[range.clone()].to_string();
                if wants_key {
                    self.gap(range.start);
                    self.last = range.end;
                    // the key is what the alias stands for
                    let named = self.anchors.get(&id).map(|t| self.tree.node(*t));
                    let key = named
                        .filter(|n| n.kind.is_scalar())
                        .map_or(name, |n| n.value.clone());
                    self.set_key(key, range);
                    return Ok(());
                }
                let mut n = Node::new(Kind::Alias, range.clone());
                n.value = name.trim_start_matches('*').to_string();
                n.target = self.anchors.get(&id).copied();
                self.add(n, range.start);
                self.last = range.end;
            }
            Event::Scalar(value, style, anchor, tag) => {
                let empty = style == ScalarStyle::Plain && value.is_empty();
                if wants_key {
                    self.gap(range.start);
                    let start = if empty {
                        range.start
                    } else {
                        self.after_props(range.start, range.end)
                    };
                    let start = start + ws(&self.text[start..range.end.max(start)]);
                    let end = if empty { start } else { range.end };
                    self.last = self.last.max(end);
                    if anchor > 0 {
                        // an alias may stand for the key: a node of its own,
                        // outside of the tree
                        let mut n = Node::new(Kind::String, start..end);
                        n.value = value.to_string();
                        let id = self.tree.add(None, n);
                        self.anchors.insert(anchor, id);
                    }
                    self.set_key(value.into_owned(), start..end);
                    if let Some(k) = self.stack.last_mut().and_then(|f| f.key.as_mut()) {
                        k.2 = k.2.min(range.start);
                    }
                    return Ok(());
                }
                let content = self.after_props(range.start, range.end);
                let props = range.start..content;
                let kind = scalar_kind(&value, style, tag.as_deref());
                let mut n;
                if empty {
                    // the event's place is that of what comes next
                    n = Node::new(kind, 0..0);
                    if !props.is_empty() {
                        n.props = props.clone();
                    }
                    let to = range.start;
                    let at = if props.is_empty() {
                        None
                    } else {
                        Some(props.end)
                    };
                    n.value = value.into_owned();
                    let id = self.add(n, to);
                    let at = at.unwrap_or(self.last);
                    let node = &mut self.tree.nodes[id];
                    node.span = at..at;
                    node.entry.end = at;
                    if node.key.is_none() && node.entry.start > at {
                        node.entry.start = at;
                    }
                    self.last = at;
                    self.anchor(anchor, id);
                    return Ok(());
                }
                let start = content + ws(&self.text[content..range.end]);
                let mut end = range.end;
                if matches!(style, ScalarStyle::Literal | ScalarStyle::Folded) {
                    let raw = &self.text[start..end];
                    let header = raw.lines().next().unwrap_or("");
                    let header = header.split('#').next().unwrap_or("");
                    let keep = header.contains('+');
                    // the line breaks after the text, and the indentation of
                    // what comes next
                    let cut = raw.trim_end_matches([' ', '\t']);
                    end = start
                        + if keep {
                            let c = cut.strip_suffix('\n').unwrap_or(cut);
                            c.strip_suffix('\r').unwrap_or(c).len()
                        } else {
                            cut.trim_end().len()
                        };
                }
                n = Node::new(kind, start..end);
                n.props = props;
                n.value = if kind == Kind::Bool {
                    value.to_ascii_lowercase()
                } else {
                    value.into_owned()
                };
                let id = self.add(n, range.start);
                self.last = end;
                self.anchor(anchor, id);
            }
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                let map = matches!(e, Event::MappingStart(..));
                if wants_key {
                    self.gap(range.start);
                    self.skipping = Some((1, range.start));
                    return Ok(());
                }
                if self.stack.len() >= crate::MAX_DEPTH {
                    return Err(ParseError::new("Nested too deeply", range.start));
                }
                let content = self.after_props(range.start, range.end);
                let open = content + ws(&self.text[content..range.end]);
                let flow =
                    self.text[open..].starts_with(if map { '{' } else { '[' }) && open < range.end;
                let kind = if map { Kind::Object } else { Kind::Array };
                let mut n = Node::new(kind, open..open);
                n.flow = flow;
                n.props = range.start..content;
                let id = self.add(n, range.start);
                if flow {
                    self.last = open + 1;
                } else if content > range.start {
                    self.last = self.last.max(content);
                }
                self.anchor(anchor, id);
                self.stack.push(Frame {
                    id,
                    map,
                    flow,
                    key: None,
                });
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let Some(f) = self.stack.pop() else {
                    return Ok(());
                };
                let children = self.tree.nodes[f.id].children.clone();
                if f.flow {
                    self.gap(range.end);
                    self.last = range.end;
                    let n = &mut self.tree.nodes[f.id];
                    n.span.end = range.end;
                    n.entry.end = range.end;
                } else if let (Some(a), Some(b)) = (children.first(), children.last()) {
                    let start = self.tree.nodes[*a].entry.start;
                    let end = self.tree.nodes[*b].entry.end;
                    let n = &mut self.tree.nodes[f.id];
                    n.span = start..end;
                    n.entry.end = end;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn anchor(&mut self, anchor: usize, id: Id) {
        if anchor > 0 {
            self.anchors.insert(anchor, id);
        }
    }

    fn set_key(&mut self, key: String, range: Range<usize>) {
        // `? key`
        let floor = self
            .stack
            .last()
            .and_then(|f| self.tree.nodes[f.id].children.last())
            .map_or(0, |c| self.tree.nodes[*c].entry.end);
        let flow = self.stack.last().is_some_and(|f| f.flow);
        let line = gaps::line_start(self.text, range.start)
            .max(floor)
            .min(range.start);
        let lead = &self.text[line..range.start];
        let mark = lead.trim_end();
        let start = if !flow && mark.ends_with('?') {
            line + mark.len() - 1
        } else {
            range.start
        };
        if let Some(f) = self.stack.last_mut() {
            f.key = Some((key, range, start));
        }
    }

    /// Adds a value to the collection being read; `start` is where it
    /// begins, its anchor and tag included.
    fn add(&mut self, mut node: Node, start: usize) -> Id {
        node.entry = start..node.span.end;
        let Some(f) = self.stack.last_mut() else {
            self.gap(start);
            let id = self.tree.add(None, node);
            self.roots.push(id);
            return id;
        };
        let (parent, flow) = (f.id, f.flow);
        if let Some((key, range, from)) = f.key.take() {
            node.key = Some(key);
            node.keys = vec![range];
            node.entry.start = from;
            self.indicator(':', start);
        } else if !flow {
            if let Some(dash) = self.indicator('-', start) {
                node.entry.start = dash;
            }
        }
        self.gap(start);
        self.tree.add(Some(parent), node)
    }
}

fn ws(s: &str) -> usize {
    s.len() - s.trim_start().len()
}

/// The type of a plain scalar in YAML 1.2's core schema.
fn plain_kind(s: &str) -> Kind {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => return Kind::Null,
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" => return Kind::Bool,
        ".nan" | ".NaN" | ".NAN" => return Kind::Number,
        _ => {}
    }
    let u = s.strip_prefix(['+', '-']).unwrap_or(s);
    if matches!(u, ".inf" | ".Inf" | ".INF") {
        return Kind::Number;
    }
    let all = |s: &str, r: u32| !s.is_empty() && s.chars().all(|c| c.is_digit(r));
    if s.strip_prefix("0o").is_some_and(|d| all(d, 8))
        || s.strip_prefix("0x").is_some_and(|d| all(d, 16))
        || all(u, 10)
    {
        return Kind::Number;
    }
    let (mantissa, exp) = match u.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (u, None),
    };
    let ok = match mantissa.split_once('.') {
        Some((i, f)) => {
            (i.is_empty() || all(i, 10))
                && (f.is_empty() || all(f, 10))
                && !(i.is_empty() && f.is_empty())
        }
        None => all(mantissa, 10),
    };
    if ok && exp.is_none_or(|e| all(e.strip_prefix(['+', '-']).unwrap_or(e), 10)) {
        Kind::Number
    } else {
        Kind::String
    }
}

fn scalar_kind(value: &str, style: ScalarStyle, tag: Option<&Tag>) -> Kind {
    if let Some(t) = tag {
        if t.is_yaml_core_schema() {
            match t.suffix.as_str() {
                "str" | "binary" | "timestamp" => return Kind::String,
                "null" => return Kind::Null,
                "bool" => return Kind::Bool,
                "int" | "float" if plain_kind(value) == Kind::Number => return Kind::Number,
                _ => {}
            }
        } else if t.handle.is_empty() && t.suffix == "!" || t.handle == "!" && t.suffix.is_empty() {
            return Kind::String;
        }
    }
    if style == ScalarStyle::Plain {
        plain_kind(value)
    } else {
        Kind::String
    }
}

/// Whether a text can be written without quotes and be read as itself, by
/// YAML 1.1 readers too (`yes`, `on`, dates and 1:30 are not texts there).
fn is_plain(s: &str, flow: bool) -> bool {
    let Some(first) = s.chars().next() else {
        return false;
    };
    let lower = s.to_ascii_lowercase();
    if plain_kind(s) != Kind::String
        || s.trim() != s
        || s.chars()
            .any(|c| c.is_control() || c == '\u{FEFF}' || c == '\u{85}')
        || s.contains(": ")
        || s.contains(" #")
        || s.ends_with(':')
        || s.starts_with("---")
        || s.starts_with("...")
        || matches!(
            lower.as_str(),
            "yes" | "no" | "on" | "off" | "y" | "n" | "true" | "false" | "null" | "=" | "<<"
        )
    {
        return false;
    }
    if "-?:,[]{}#&*!|>'\"%@`".contains(first) {
        return false;
    }
    if first.is_ascii_digit() || first == '+' || first == '.' {
        // 1_000, 2024-01-31, 12:30:45, 0b1
        if s.bytes()
            .all(|b| b.is_ascii_hexdigit() || b"_-:.+ TtZzxXob".contains(&b))
        {
            return false;
        }
    }
    !(flow && s.contains([',', '[', ']', '{', '}']))
}

/// A scalar on one line.
pub fn scalar(data: &Data, flow: bool) -> String {
    match data {
        Data::Null => "null".into(),
        Data::Bool(b) => b.to_string(),
        Data::Number(n) => {
            if plain_kind(n) == Kind::Number {
                n.clone()
            } else {
                let u = n.strip_prefix(['+', '-']).unwrap_or(n);
                let sign = if n.starts_with('-') { "-" } else { "" };
                match u.to_ascii_lowercase().as_str() {
                    "inf" | "infinity" => format!("{sign}.inf"),
                    "nan" => ".nan".into(),
                    _ => crate::json::plain_number(n).unwrap_or_else(|| crate::json::quote(n)),
                }
            }
        }
        Data::Date(d) => d.clone(),
        Data::String(s) if is_plain(s, flow) => s.clone(),
        Data::String(s) => crate::json::quote(s),
        Data::Array(a) => {
            let items: Vec<String> = a.iter().map(|v| scalar(v, true)).collect();
            format!("[{}]", items.join(", "))
        }
        Data::Object(o) => {
            let items: Vec<String> = o
                .iter()
                .map(|(k, v)| format!("{}: {}", key(k, true), scalar(v, true)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

pub fn key(k: &str, flow: bool) -> String {
    // a number stays a number: 1: one
    if matches!(plain_kind(k), Kind::Number) {
        return k.to_string();
    }
    scalar(&Data::String(k.into()), flow)
}

/// A text of several lines as a `|` block, when it can be one.
fn literal(s: &str, indent: &str, eol: &str) -> Option<String> {
    let body = s.trim_end_matches('\n');
    let ok = body.contains('\n')
        && !body.starts_with([' ', '\t', '\n'])
        && !s.chars().any(|c| {
            (c.is_control() && c != '\n' && c != '\t') || c == '\u{FEFF}' || c == '\u{85}'
        });
    if !ok {
        return None;
    }
    let extra = s.len() - body.len();
    let mut out = String::from(match extra {
        0 => "|-",
        1 => "|",
        _ => "|+",
    });
    for line in body.split('\n') {
        out.push_str(eol);
        if !line.is_empty() {
            out.push_str(indent);
            out.push_str(line);
        }
    }
    for _ in 1..extra {
        out.push_str(eol);
    }
    Some(out)
}

/// What goes after `key:` or `-` (with the space or line break before it).
/// `indent` is the indentation of that key or dash; `item` for a dash.
pub fn write_after(data: &Data, unit: &str, indent: &str, eol: &str, item: bool) -> String {
    let unit = if unit.starts_with('\t') { "  " } else { unit };
    let deeper = format!("{indent}{}", if item { "  " } else { unit });
    match data {
        Data::Array(a) if !a.is_empty() => {
            let body = write_block(data, unit, &deeper, eol);
            if item {
                format!(" {}", &body[deeper.len()..])
            } else {
                format!("{eol}{body}")
            }
        }
        Data::Object(o) if !o.is_empty() => {
            let body = write_block(data, unit, &deeper, eol);
            if item {
                format!(" {}", &body[deeper.len()..])
            } else {
                format!("{eol}{body}")
            }
        }
        Data::String(s) => match literal(s, &deeper, eol) {
            Some(l) => format!(" {l}"),
            None => format!(" {}", scalar(data, false)),
        },
        _ => format!(" {}", scalar(data, false)),
    }
}

/// The lines of a collection, without the last line break.
pub fn write_block(data: &Data, unit: &str, indent: &str, eol: &str) -> String {
    let unit = if unit.starts_with('\t') { "  " } else { unit };
    match data {
        Data::Array(a) if !a.is_empty() => a
            .iter()
            .map(|v| format!("{indent}-{}", write_after(v, unit, indent, eol, true)))
            .collect::<Vec<_>>()
            .join(eol),
        Data::Object(o) if !o.is_empty() => o
            .iter()
            .map(|(k, v)| {
                format!(
                    "{indent}{}:{}",
                    key(k, false),
                    write_after(v, unit, indent, eol, false)
                )
            })
            .collect::<Vec<_>>()
            .join(eol),
        Data::String(s) => match literal(s, unit, eol) {
            Some(l) => format!("{indent}{l}"),
            None => format!("{indent}{}", scalar(data, false)),
        },
        _ => format!("{indent}{}", scalar(data, false)),
    }
}

// ----- formatting ----------------------------------------------------------------

#[derive(Default, Clone)]
struct Notes {
    /// On lines above the entry.
    lead: Vec<Range<usize>>,
    /// After `key:` or `-`.
    head: Vec<Range<usize>>,
    /// After the value.
    trail: Vec<Range<usize>>,
    /// On lines after the last child.
    tail: Vec<Range<usize>>,
}

struct Formatter<'a> {
    text: &'a str,
    tree: &'a Tree,
    unit: &'a str,
    eol: &'static str,
    notes: HashMap<Id, Notes>,
    out: String,
}

fn column(text: &str, at: usize) -> usize {
    at - gaps::line_start(text, at)
}

/// A flow collection on one line stays one; one of several lines becomes a
/// block.
fn stays_raw(text: &str, n: &Node) -> bool {
    n.children.is_empty() || (n.flow && !text[n.span.clone()].contains('\n'))
}

fn is_marker(line: &str) -> bool {
    line.starts_with('%') || line.starts_with("---") || line.starts_with("...")
}

/// Laid out anew with `unit` as the indentation, comments and single blank
/// lines kept.
pub fn format(text: &str, tree: &Tree, unit: &str) -> Result<String, String> {
    let unit = if unit.starts_with('\t') || unit.len() < 2 {
        "  "
    } else {
        unit
    };
    let mut f = Formatter {
        text,
        tree,
        unit,
        eol: gaps::eol(text),
        notes: HashMap::new(),
        out: String::with_capacity(text.len() + 256),
    };
    let docs = match tree.node(tree.root).kind {
        Kind::Stream => tree.node(tree.root).children.clone(),
        _ => vec![tree.root],
    };
    let mut at = if text.starts_with('\u{FEFF}') { 3 } else { 0 };
    for d in docs {
        let n = tree.node(d);
        let start = if n.props.is_empty() {
            n.span.start
        } else {
            n.props.start
        };
        f.prelude(at..start.max(at));
        // up to the next marker the lines are this document's
        let mut end = n.entry.end.max(n.span.end);
        let mut line = gaps::next_line(text, end);
        while line < text.len() && !is_marker(&text[line..]) {
            line = gaps::next_line(text, line);
        }
        end = end.max(line.min(text.len()));
        f.assign(d, start..end);
        f.document(d)?;
        at = end;
    }
    f.prelude(at..text.len());
    let trimmed = f.out.trim_end().len();
    // the blank lines of a last `|+` are its text
    if !text.contains("|+") && !text.contains(">+") {
        f.out.truncate(trimmed);
    }
    if !f.out.ends_with('\n') {
        f.out.push_str(f.eol);
    }
    Ok(f.out)
}

impl Formatter<'_> {
    fn comment(&mut self, c: &Range<usize>) {
        self.out.push_str(self.text[c.clone()].trim_end());
    }

    /// The lines between documents: markers, directives, comments.
    fn prelude(&mut self, range: Range<usize>) {
        let text = self.text;
        let mut blank = false;
        for line in text[range].lines() {
            let l = line.trim();
            if l.is_empty() {
                blank = true;
                continue;
            }
            if blank && !self.out.is_empty() && !self.out.ends_with(&self.eol.repeat(2)) {
                self.out.push_str(self.eol);
            }
            blank = false;
            self.out.push_str(l);
            self.out.push_str(self.eol);
        }
        if blank && !self.out.is_empty() && !text.trim_end().is_empty() {
            self.out.push_str(self.eol);
        }
    }

    /// Finds the entry each comment belongs to.
    fn assign(&mut self, root: Id, range: Range<usize>) {
        let (text, tree) = (self.text, self.tree);
        // the entries laid out as lines, in order
        let mut entries = Vec::new();
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            entries.push(i);
            if !stays_raw(text, tree.node(i)) {
                stack.extend(tree.node(i).children.iter().rev());
            }
        }
        for c in gaps::comments_in(&tree.comments, &range) {
            let i = entries.partition_point(|e| tree.node(*e).entry.start < c.start);
            let Some(prev) = i.checked_sub(1).map(|i| entries[i]) else {
                self.notes.entry(root).or_default().lead.push(c);
                continue;
            };
            let p = tree.node(prev);
            let next = entries.get(i).copied();
            if p.entry.end > c.start {
                // between the key and the value
                let from = p.keys.first().map_or(p.entry.start, |k| k.end);
                let same = !text[from..c.start].contains('\n');
                if !stays_raw(text, p) && (same || p.flow) {
                    if same {
                        self.notes.entry(prev).or_default().head.push(c);
                    } else {
                        let first = p.children[0];
                        self.notes.entry(first).or_default().lead.push(c);
                    }
                } else if let (false, Some(first)) = (stays_raw(text, p), p.children.first()) {
                    self.notes.entry(*first).or_default().lead.push(c);
                } else {
                    self.notes.entry(prev).or_default().lead.push(c);
                }
                continue;
            }
            if !text[p.entry.end..c.start].contains('\n') {
                self.notes.entry(prev).or_default().trail.push(c);
                continue;
            }
            let col = column(text, c.start);
            if let Some(n) = next {
                let flow = tree.node(n).parent.is_some_and(|p| tree.node(p).flow);
                if flow || col <= column(text, tree.node(n).entry.start) {
                    self.notes.entry(n).or_default().lead.push(c);
                    continue;
                }
            }
            // after the last entry of a collection
            let mut up = p.parent;
            let mut best = root;
            while let Some(u) = up {
                let n = tree.node(u);
                if n.kind == Kind::Stream {
                    break;
                }
                let first = n.children.first().map_or(0, |c| tree.node(*c).entry.start);
                best = u;
                if n.flow || column(text, first) <= col {
                    break;
                }
                up = n.parent;
            }
            self.notes.entry(best).or_default().tail.push(c);
        }
    }

    fn document(&mut self, root: Id) -> Result<(), String> {
        let n = self.tree.node(root);
        let notes = self.notes.get(&root).cloned().unwrap_or_default();
        for c in notes.lead.iter().chain(&notes.head) {
            self.comment(c);
            self.out.push_str(self.eol);
        }
        let props = self.props(n);
        if stays_raw(self.text, n) || n.kind.is_scalar() {
            self.out.push_str(&props);
            if !props.is_empty() {
                self.out.push(' ');
            }
            let v = self.scalar(root, "")?;
            self.out.push_str(&v);
            for c in &notes.trail {
                self.out.push(' ');
                self.comment(c);
            }
            self.out.push_str(self.eol);
        } else {
            if !props.is_empty() {
                self.out.push_str(&props);
                self.out.push_str(self.eol);
            }
            self.children(root, "", false)?;
        }
        for c in &notes.tail {
            self.comment(c);
            self.out.push_str(self.eol);
        }
        Ok(())
    }

    fn props(&self, n: &Node) -> String {
        self.text[n.props.clone()]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// A value that is not laid out as lines, for an entry at `indent`.
    fn scalar(&self, id: Id, indent: &str) -> Result<String, String> {
        let n = self.tree.node(id);
        let raw = &self.text[n.span.clone()];
        if !raw.contains('\n') {
            return Ok(raw.to_string());
        }
        if !n.kind.is_scalar() {
            // an empty collection
            return Ok(if n.kind == Kind::Object { "{}" } else { "[]" }.into());
        }
        if !raw.starts_with(['|', '>']) {
            return Ok(scalar(&Data::String(n.value.clone()), false));
        }
        let mut lines = raw.lines();
        let header = lines.next().unwrap_or("").trim_end();
        let marks = header.split('#').next().unwrap_or("");
        let body: Vec<&str> = lines.collect();
        if marks.contains(|c: char| c.is_ascii_digit()) {
            return Ok(crate::json::quote(&n.value));
        }
        let cut = body
            .iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.len() - l.trim_start_matches(' ').len())
            .min()
            .unwrap_or(0);
        let mut out = header.to_string();
        for l in body {
            out.push_str(self.eol);
            if let Some(l) = l.get(cut..).filter(|l| !l.is_empty()) {
                out.push_str(indent);
                out.push_str(self.unit);
                out.push_str(l);
            }
        }
        Ok(out)
    }

    /// The entries of a collection at `indent`; `midline` when the first
    /// goes on the line there is.
    fn children(&mut self, id: Id, indent: &str, midline: bool) -> Result<(), String> {
        let (text, tree) = (self.text, self.tree);
        let children = &tree.node(id).children;
        for (i, c) in children.iter().enumerate() {
            let n = tree.node(*c);
            let notes = self.notes.get(c).cloned().unwrap_or_default();
            if i > 0 {
                let prev = tree.node(children[i - 1]).entry.end;
                let gap = &text[prev..n.entry.start.max(prev)];
                if crate::json::has_blank_line(gap) && !self.out.ends_with(&self.eol.repeat(2)) {
                    self.out.push_str(self.eol);
                }
            }
            for l in &notes.lead {
                self.out.push_str(indent);
                self.comment(l);
                self.out.push_str(self.eol);
            }
            if i > 0 || !midline {
                self.out.push_str(indent);
            }
            let item = n.key.is_none();
            if item {
                self.out.push('-');
            } else {
                let k = n.keys.first().cloned().unwrap_or(0..0);
                let raw = &text[k.clone()];
                let explicit = n.entry.start < k.start && text[n.entry.start..].starts_with('?');
                let anchored = !explicit && n.entry.start < k.start;
                if explicit || anchored || raw.contains('\n') || raw.is_empty() {
                    let line = gaps::line_start(text, k.start);
                    let line = text[..line].matches('\n').count() + 1;
                    return Err(format!(
                        "The key on line {line} is written in a way that can't be laid out"
                    ));
                }
                self.out.push_str(raw);
                // `*alias :` needs its space
                self.out
                    .push_str(if raw.starts_with('*') { " :" } else { ":" });
            }
            let props = self.props(n);
            if !props.is_empty() {
                self.out.push(' ');
                self.out.push_str(&props);
            }
            let deeper = format!("{indent}{}", if item { "  " } else { self.unit });
            if stays_raw(text, n) {
                // a block's text is one step in from its parent's entries
                let v = self.scalar(*c, indent)?;
                if !v.is_empty() {
                    self.out.push(' ');
                    self.out.push_str(&v);
                }
                for t in &notes.trail {
                    self.out.push(' ');
                    self.comment(t);
                }
                self.out.push_str(self.eol);
            } else {
                for h in &notes.head {
                    self.out.push(' ');
                    self.comment(h);
                }
                let first = n.children[0];
                let first_noted = self.notes.get(&first).is_some_and(|n| !n.lead.is_empty());
                let inline = item && props.is_empty() && notes.head.is_empty() && !first_noted;
                if inline {
                    self.out.push(' ');
                } else {
                    self.out.push_str(self.eol);
                }
                self.children(*c, &deeper, inline)?;
                for t in notes.tail.iter().chain(&notes.trail) {
                    self.out.push_str(&deeper);
                    self.comment(t);
                    self.out.push_str(self.eol);
                }
            }
        }
        Ok(())
    }
}

/// Every document on one line, in brackets, without comments.
pub fn minify(text: &str, tree: &Tree) -> Result<String, String> {
    if text.lines().any(|l| l.starts_with('%')) {
        return Err("A document with %directives can't be put on one line".into());
    }
    fn go(text: &str, tree: &Tree, id: Id, out: &mut String) {
        let n = tree.node(id);
        for p in text[n.props.clone()].split_whitespace() {
            out.push_str(p);
            out.push(' ');
        }
        match n.kind {
            Kind::Object | Kind::Array => {
                let map = n.kind == Kind::Object;
                out.push(if map { '{' } else { '[' });
                for (i, c) in n.children.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let c_node = tree.node(*c);
                    if let Some(k) = &c_node.key {
                        let raw = c_node.keys.first().map_or("", |k| &text[k.clone()]);
                        if raw.starts_with('*') {
                            out.push_str(raw);
                            out.push(' ');
                        } else if raw == "<<" {
                            out.push_str(raw);
                        } else {
                            out.push_str(&key(k, true));
                        }
                        out.push_str(": ");
                    }
                    go(text, tree, *c, out);
                }
                out.push(if map { '}' } else { ']' });
            }
            Kind::Alias => {
                out.push('*');
                out.push_str(&n.value);
            }
            Kind::String => out.push_str(&scalar(&Data::String(n.value.clone()), true)),
            _ => {
                let raw = &text[n.span.clone()];
                out.push_str(if raw.is_empty() { "null" } else { raw });
            }
        }
    }
    let mut out = String::new();
    let root = tree.node(tree.root);
    if root.kind == Kind::Stream {
        for c in &root.children {
            out.push_str("--- ");
            go(text, tree, *c, &mut out);
            out.push_str(gaps::eol(text));
        }
    } else {
        go(text, tree, tree.root, &mut out);
        out.push_str(gaps::eol(text));
    }
    Ok(out)
}
