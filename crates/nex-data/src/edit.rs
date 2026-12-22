//! Edits of the tree as edits of the text. Each one changes the text next
//! to its node, reads the result again and compares it with what the edit
//! should have made: an edit that would do anything else is refused.

use crate::gaps;
use crate::tree::*;
use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Another value (for XML, a text).
    Set(Id, Data),
    /// Another key or name.
    Rename(Id, String),
    Delete(Id),
    /// A new entry of an object (with a key) or list (without), at a
    /// position; past the end is the end.
    Insert {
        parent: Id,
        index: usize,
        key: Option<String>,
        value: Data,
    },
    /// A new element, attribute, text or comment at the end of an element.
    InsertXml {
        parent: Id,
        kind: Kind,
        name: String,
        value: String,
    },
    Duplicate(Id),
    /// Up (-1) or down (1) among its siblings.
    Move(Id, isize),
    Sort {
        id: Id,
        by: SortBy,
        descending: bool,
        /// Also what is inside of it.
        deep: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SortBy {
    /// Objects by key, elements and attributes by name. Lists stay.
    Key,
    /// Lists (and objects) by value.
    Value,
    /// A list of objects by the value of this key; elements by the child or
    /// `@attribute` of this name.
    Field(String),
}

/// The change: this range of the text becomes this.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub range: Range<usize>,
    pub text: String,
}

impl Change {
    /// The smallest change that makes `new` of `old`.
    pub fn between(old: &str, new: &str) -> Change {
        let mut start = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
            start -= 1;
        }
        let max = old.len().min(new.len()) - start;
        let mut end = old
            .bytes()
            .rev()
            .zip(new.bytes().rev())
            .take(max)
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
            end -= 1;
        }
        Change {
            range: start..old.len() - end,
            text: new[start..new.len() - end].to_string(),
        }
    }

    pub fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + self.text.len());
        out.push_str(&text[..self.range.start]);
        out.push_str(&self.text);
        out.push_str(&text[self.range.end..]);
        out
    }
}

type Edits = Vec<(Range<usize>, String)>;

const REFUSED: &str = "This can't be changed here without changing something else: edit the text";

/// The change of the text that `op` is.
pub fn apply(text: &str, tree: &Tree, op: &Op) -> Result<Change, String> {
    if let Op::Sort {
        id,
        by,
        descending,
        deep,
    } = op
    {
        return sort(text, tree, *id, by, *descending, *deep);
    }
    if let Op::Duplicate(id) = op {
        return duplicate(text, tree, *id);
    }
    let done = attempt(text, tree, op, edits_of(text, tree, op)?);
    match (&done, op) {
        // a text of several lines that can't be a block here fits in quotes
        (Err(_), Op::Set(id, Data::String(s))) if tree.format == Format::Yaml => {
            let span = tree.node(*id).span.clone();
            attempt(text, tree, op, vec![(span, crate::json::quote(s))])
        }
        _ => done,
    }
}

fn attempt(text: &str, tree: &Tree, op: &Op, edits: Edits) -> Result<Change, String> {
    let new = apply_edits(text, edits)?;
    let after = crate::parse(&new, tree.format).map_err(|_| REFUSED.to_string())?;
    let ok = match op {
        Op::Move(..) => loose_hash(text, tree) == loose_hash(&new, &after),
        _ => {
            let mut want = Shape::of(text, tree, tree.root);
            want.edit(tree, op);
            want.hash(tree.format, false)
                == Shape::of(&new, &after, after.root).hash(tree.format, false)
        }
    };
    if !ok {
        return Err(REFUSED.into());
    }
    Ok(Change::between(text, &new))
}

/// What the text says, whatever the order of its entries.
pub(crate) fn loose_hash(text: &str, tree: &Tree) -> u64 {
    Shape::of(text, tree, tree.root).hash(tree.format, true)
}

/// What the text says; `comments` false leaves XML's comments out.
pub(crate) fn exact_hash(text: &str, tree: &Tree, comments: bool) -> u64 {
    let mut s = Shape::of(text, tree, tree.root);
    if !comments {
        s.drop_comments();
    }
    s.hash(tree.format, false)
}

fn apply_edits(text: &str, mut edits: Edits) -> Result<String, String> {
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = String::with_capacity(text.len() + 64);
    let mut at = 0;
    for (r, new) in edits {
        if r.start < at || r.end < r.start {
            return Err(REFUSED.into());
        }
        out.push_str(&text[at..r.start]);
        out.push_str(&new);
        at = r.end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

// ----- what a text says ----------------------------------------------------------

/// The tree without its places in the text.
#[derive(Debug, Clone)]
struct Shape {
    kind: Kind,
    key: Option<String>,
    value: String,
    props: String,
    children: Vec<Shape>,
}

impl Shape {
    fn of(text: &str, tree: &Tree, id: Id) -> Shape {
        let n = tree.node(id);
        Shape {
            kind: n.kind,
            key: n.key.clone(),
            value: n.value.clone(),
            props: text[n.props.clone()]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            children: n
                .children
                .iter()
                .map(|c| Shape::of(text, tree, *c))
                .collect(),
        }
    }

    fn from_data(key: Option<String>, data: &Data) -> Shape {
        let (kind, value) = match data {
            Data::Null => (Kind::Null, "null".to_string()),
            Data::Bool(b) => (Kind::Bool, b.to_string()),
            Data::Number(n) => (Kind::Number, n.clone()),
            Data::String(s) => (Kind::String, s.clone()),
            Data::Date(d) => (Kind::Date, d.clone()),
            Data::Array(_) => (Kind::Array, String::new()),
            Data::Object(_) => (Kind::Object, String::new()),
        };
        let children = match data {
            Data::Array(a) => a.iter().map(|v| Shape::from_data(None, v)).collect(),
            Data::Object(o) => o
                .iter()
                .map(|(k, v)| Shape::from_data(Some(k.clone()), v))
                .collect(),
            _ => Vec::new(),
        };
        Shape {
            kind,
            key,
            value,
            props: String::new(),
            children,
        }
    }

    fn leaf(kind: Kind, key: Option<String>, value: &str) -> Shape {
        Shape {
            kind,
            key,
            value: value.to_string(),
            props: String::new(),
            children: Vec::new(),
        }
    }

    fn at(&mut self, positions: &[usize]) -> &mut Shape {
        let mut s = self;
        for p in positions {
            s = &mut s.children[*p];
        }
        s
    }

    /// Does to the shape what `op` does to the tree.
    fn edit(&mut self, tree: &Tree, op: &Op) {
        match op {
            Op::Set(id, data) => {
                let s = self.at(&tree.positions(*id));
                if tree.format == Format::Xml {
                    let text = match data {
                        Data::String(s) => s.clone(),
                        _ => String::new(),
                    };
                    if s.kind == Kind::Element {
                        s.children.retain(|c| c.kind == Kind::Attribute);
                        s.children.push(Shape::leaf(Kind::Text, None, &text));
                    } else {
                        s.value = text;
                    }
                } else {
                    let props = std::mem::take(&mut s.props);
                    *s = Shape::from_data(s.key.take(), data);
                    s.props = props;
                }
            }
            Op::Rename(id, name) => self.at(&tree.positions(*id)).key = Some(name.clone()),
            Op::Delete(id) => {
                let mut p = tree.positions(*id);
                if let Some(last) = p.pop() {
                    self.at(&p).children.remove(last);
                }
                // tables that only stood in its header go with it
                if tree.format == Format::Toml {
                    while let Some(last) = p.pop() {
                        let up = self.at(&p);
                        let s = &up.children[last];
                        let id = tree.at_positions(&[p.as_slice(), &[last]].concat());
                        let header = id.is_some_and(|i| {
                            tree.sections.iter().any(|s| s.node == i) || tree.node(i).flow
                        });
                        if !s.children.is_empty() || header {
                            break;
                        }
                        up.children.remove(last);
                    }
                }
            }
            Op::Insert {
                parent,
                index,
                key,
                value,
            } => {
                let s = self.at(&tree.positions(*parent));
                let i = (*index).min(s.children.len());
                s.children.insert(i, Shape::from_data(key.clone(), value));
            }
            Op::InsertXml {
                parent,
                kind,
                name,
                value,
            } => {
                let s = self.at(&tree.positions(*parent));
                match kind {
                    Kind::Attribute => {
                        let at = s
                            .children
                            .iter()
                            .take_while(|c| c.kind == Kind::Attribute)
                            .count();
                        let new = Shape::leaf(Kind::Attribute, Some(name.clone()), value);
                        s.children.insert(at, new);
                    }
                    Kind::Element => {
                        let mut new = Shape::leaf(Kind::Element, Some(name.clone()), "");
                        if !value.is_empty() {
                            new.children.push(Shape::leaf(Kind::Text, None, value));
                        }
                        s.children.push(new);
                    }
                    kind => s.children.push(Shape::leaf(*kind, None, value)),
                }
            }
            Op::Duplicate(_) | Op::Move(..) | Op::Sort { .. } => {}
        }
    }

    fn drop_comments(&mut self) {
        self.children.retain(|c| c.kind != Kind::Comment);
        for c in &mut self.children {
            c.drop_comments();
        }
    }

    /// `loose`: the order of entries does not count.
    fn hash(&self, format: Format, loose: bool) -> u64 {
        let mut h = DefaultHasher::new();
        self.kind.hash(&mut h);
        self.key.hash(&mut h);
        self.props.hash(&mut h);
        // `~` and nothing are the same null
        if self.kind != Kind::Null {
            self.value.hash(&mut h);
        }
        let mut all: Vec<u64> = Vec::with_capacity(self.children.len());
        // text split by a removed node is one text again
        let mut run = String::new();
        let flush = |run: &mut String, all: &mut Vec<u64>| {
            if !run.trim().is_empty() {
                let mut h = DefaultHasher::new();
                "text".hash(&mut h);
                run.hash(&mut h);
                all.push(h.finish());
            }
            run.clear();
        };
        for c in &self.children {
            if c.kind == Kind::Text {
                run.push_str(&c.value);
                continue;
            }
            if !(loose && format == Format::Xml) {
                flush(&mut run, &mut all);
            }
            all.push(c.hash(format, loose));
        }
        flush(&mut run, &mut all);
        if loose || (format == Format::Toml && self.kind == Kind::Object) {
            all.sort_unstable();
        }
        all.hash(&mut h);
        h.finish()
    }
}

// ----- the edits -----------------------------------------------------------------

fn encode_key(format: Format, key: &str, flow: bool) -> String {
    match format {
        Format::Json => crate::json::quote(key),
        Format::Yaml => crate::yaml::key(key, flow),
        Format::Toml => crate::toml::key(key),
        Format::Xml => key.to_string(),
    }
}

/// Whether a collection in brackets is above the node.
fn in_flow(tree: &Tree, id: Id) -> bool {
    let mut at = tree.node(id).parent;
    while let Some(p) = at {
        if tree.node(p).flow {
            return true;
        }
        at = tree.node(p).parent;
    }
    false
}

fn toml_inline(data: &Data) -> Result<String, String> {
    let mut lost = crate::toml::Lost::default();
    let mut out = String::new();
    crate::toml::write_inline(data, &mut out, &mut lost);
    if lost.nulls > 0 {
        return Err("TOML has no null".into());
    }
    if lost.numbers > 0 {
        return Err("TOML has no number of this size".into());
    }
    Ok(out)
}

fn edits_of(text: &str, tree: &Tree, op: &Op) -> Result<Edits, String> {
    match op {
        Op::Set(id, data) => set(text, tree, *id, data),
        Op::Rename(id, name) => {
            let n = tree.node(*id);
            if n.keys.is_empty() {
                return Err("This has no key".into());
            }
            if tree.format == Format::Xml {
                if !crate::xml::is_name(name) {
                    return Err(format!("\"{name}\" is not a name in XML"));
                }
                if n.kind == Kind::Attribute && has_child(tree, n.parent, name, *id) {
                    return Err(format!("There is an attribute {name} already"));
                }
            } else if has_child(tree, n.parent, name, *id) {
                return Err(format!("There is a \"{name}\" already"));
            }
            let new = encode_key(tree.format, name, in_flow(tree, *id));
            Ok(n.keys.iter().map(|k| (k.clone(), new.clone())).collect())
        }
        Op::Delete(id) => {
            let Some(parent) = tree.node(*id).parent else {
                return Err("The root can't be deleted".into());
            };
            match tree.format {
                Format::Xml => delete_xml(text, tree, *id),
                _ if tree.node(parent).kind == Kind::Stream => {
                    Err("A whole document can't be deleted here".into())
                }
                _ if tree.node(parent).flow => flow_delete(text, tree, parent, *id),
                Format::Toml => Ok(delete_toml(text, tree, *id)),
                _ => block_delete(text, tree, parent, *id),
            }
        }
        Op::Insert {
            parent,
            index,
            key,
            value,
        } => insert(text, tree, *parent, *index, key.as_deref(), value),
        Op::InsertXml {
            parent,
            kind,
            name,
            value,
        } => insert_xml(text, tree, *parent, *kind, name, value),
        Op::Move(id, by) => {
            let units = units(
                tree,
                tree.node(*id).parent.ok_or("The root can't be moved")?,
                *id,
            );
            let i = units
                .iter()
                .position(|u| u.contains(id))
                .ok_or("This can't be moved")?;
            let j = i as isize + by;
            if j < 0 || j as usize >= units.len() {
                return Err("There is nothing to move past".into());
            }
            let mut order: Vec<usize> = (0..units.len()).collect();
            order.swap(i, j as usize);
            let parent = tree.node(*id).parent.unwrap_or(tree.root);
            reorder(text, tree, parent, &units, &order)
        }
        Op::Duplicate(_) | Op::Sort { .. } => Err(REFUSED.into()),
    }
}

fn has_child(tree: &Tree, parent: Option<Id>, key: &str, but: Id) -> bool {
    parent.is_some_and(|p| {
        tree.node(p)
            .children
            .iter()
            .any(|c| *c != but && tree.node(*c).key.as_deref() == Some(key))
    })
}

/// A key like `key` that `parent` has not: `key 2`, `key 3`…
pub fn free_key(tree: &Tree, parent: Id, key: &str) -> String {
    if !has_child(tree, Some(parent), key, usize::MAX) {
        return key.to_string();
    }
    let base = key.trim_end_matches(|c: char| c.is_ascii_digit());
    let base = if base.is_empty() { key } else { base };
    (2..)
        .map(|n| format!("{base}{n}"))
        .find(|k| !has_child(tree, Some(parent), k, usize::MAX))
        .unwrap_or_default()
}

/// Where the value of an entry of YAML begins, right after its `:` or `-`
/// (and anchor and tag).
fn after_mark(text: &str, tree: &Tree, id: Id) -> Option<usize> {
    let n = tree.node(id);
    if !n.props.is_empty() {
        return Some(n.props.end);
    }
    match n.keys.first() {
        Some(k) => gaps::find(text, k.end..text.len(), ':', &tree.comments).map(|i| i + 1),
        None if n.parent.is_some_and(|p| tree.node(p).kind == Kind::Array) => {
            Some(n.entry.start + 1)
        }
        None => None,
    }
}

fn set(text: &str, tree: &Tree, id: Id, data: &Data) -> Result<Edits, String> {
    let n = tree.node(id);
    match tree.format {
        Format::Json => {
            let unit = gaps::indent_unit(text, "    ");
            let mut out = String::new();
            crate::json::write(
                data,
                &unit,
                gaps::indent_of(text, n.entry.start),
                gaps::eol(text),
                &mut out,
            );
            Ok(vec![(n.span.clone(), out)])
        }
        Format::Toml => {
            if matches!(n.kind, Kind::Object | Kind::Array) && !n.flow {
                return Err("A table of TOML can't become a value here".into());
            }
            Ok(vec![(n.span.clone(), toml_inline(data)?)])
        }
        Format::Yaml => {
            let flow = in_flow(tree, id);
            let one_line = !text[n.span.clone()].contains('\n') && !n.span.is_empty();
            let new = crate::yaml::scalar(data, flow);
            let long = matches!(data, Data::String(s) if s.contains('\n'))
                || (data.is_container() && !matches!(new.as_str(), "[]" | "{}"));
            if flow || (one_line && !long) {
                if n.span.is_empty() {
                    let at = after_mark(text, tree, id).unwrap_or(n.span.start);
                    let glue = if n.keys.first().is_some_and(|k| k.end == at) {
                        ": "
                    } else {
                        " "
                    };
                    return Ok(vec![(at..at, format!("{glue}{new}"))]);
                }
                return Ok(vec![(n.span.clone(), new)]);
            }
            let unit = gaps::indent_unit(text, "  ");
            let eol = gaps::eol(text);
            let new = match after_mark(text, tree, id) {
                Some(at) => {
                    let indent = " ".repeat(column(text, n.entry.start));
                    let v = crate::yaml::write_after(data, &unit, &indent, eol, n.key.is_none());
                    // a comment after the key stays there
                    let from = gaps::comments_in(&tree.comments, &(at..n.span.start))
                        .last()
                        .map_or(at, |c| c.end);
                    if from > at {
                        return Err(REFUSED.into());
                    }
                    (at..n.span.end.max(at), v)
                }
                None => (
                    n.span.clone(),
                    crate::yaml::write_block(data, &unit, "", eol),
                ),
            };
            Ok(vec![new])
        }
        Format::Xml => {
            let Data::String(s) = data else {
                return Err(REFUSED.into());
            };
            match n.kind {
                Kind::Attribute => {
                    let q = text[n.span.end..].chars().next().unwrap_or('"');
                    Ok(vec![(n.span.clone(), crate::xml::escape_attribute(s, q))])
                }
                Kind::Text => Ok(vec![(n.span.clone(), crate::xml::escape_text(s))]),
                Kind::CData if !s.contains("]]>") => Ok(vec![(n.span.clone(), s.clone())]),
                Kind::Comment if !s.contains("--") && !s.ends_with('-') => {
                    Ok(vec![(n.span.clone(), s.clone())])
                }
                Kind::Instruction if !s.contains("?>") => Ok(vec![(n.span.clone(), s.clone())]),
                Kind::Element => {
                    let mixed = n
                        .children
                        .iter()
                        .any(|c| matches!(tree.node(*c).kind, Kind::Element | Kind::Comment));
                    if mixed {
                        return Err("This element holds other elements".into());
                    }
                    let v = crate::xml::escape_text(s);
                    if n.self_closing {
                        let name = n.key.as_deref().unwrap_or("");
                        let from = close_from(text, n);
                        Ok(vec![(from..n.entry.end, format!(">{v}</{name}>"))])
                    } else {
                        Ok(vec![(n.span.clone(), v)])
                    }
                }
                _ => Err(REFUSED.into()),
            }
        }
    }
}

/// Where ` />` begins.
fn close_from(text: &str, n: &Node) -> usize {
    let end = n.entry.end - 2;
    n.entry.start + text[n.entry.start..end].trim_end().len()
}

fn column(text: &str, at: usize) -> usize {
    text[gaps::line_start(text, at)..at].chars().count()
}

// ----- in brackets -----------------------------------------------------------------

fn flow_delete(text: &str, tree: &Tree, parent: Id, id: Id) -> Result<Edits, String> {
    let p = tree.node(parent);
    let i = p.children.iter().position(|c| *c == id).unwrap_or(0);
    let e = tree.node(id).entry.clone();
    let c = &tree.comments;
    if p.children.len() == 1 {
        let inside = p.span.start + 1..p.span.end - 1;
        if gaps::comments_in(c, &inside).is_empty() {
            return Ok(vec![(inside, String::new())]);
        }
    }
    let next = p.children.get(i + 1).map(|n| tree.node(*n).entry.start);
    let comma = gaps::find(text, e.end..next.unwrap_or(p.span.end - 1), ',', c);
    let end = comma.map_or(e.end, |i| i + 1);
    let mut out = Vec::new();
    if next.is_none() && comma.is_none() && i > 0 {
        let prev = tree.node(p.children[i - 1]).entry.end;
        if let Some(comma) = gaps::find(text, prev..e.start, ',', c) {
            // `[1, 2]`: the space goes too
            let to = comma + 1 + ws_len(&text[comma + 1..e.start]);
            if to == e.start && !text[comma..e.start].contains('\n') {
                out.push((comma..end, String::new()));
                return Ok(out);
            }
            out.push((comma..comma + 1, String::new()));
        }
    }
    if gaps::starts_line(text, e.start) && gaps::ends_line(text, end, c) {
        out.push((
            gaps::line_start(text, e.start)..gaps::next_line(text, end),
            String::new(),
        ));
    } else {
        let mut end = end;
        if next.is_some() {
            end += text[end..]
                .bytes()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count();
        }
        out.push((e.start..end, String::new()));
    }
    Ok(out)
}

fn ws_len(s: &str) -> usize {
    s.len() - s.trim_start().len()
}

/// Inserts into a collection in brackets; `entry` writes the entry for an
/// indentation, on several lines if allowed.
fn flow_insert(
    text: &str,
    tree: &Tree,
    parent: Id,
    index: usize,
    spread: bool,
    entry: impl Fn(&str, bool) -> Result<String, String>,
) -> Result<Edits, String> {
    let p = tree.node(parent);
    let eol = gaps::eol(text);
    let c = &tree.comments;
    let close = p.span.end - 1;
    let Some(first) = p.children.first() else {
        let inside = p.span.start + 1..close;
        if !gaps::comments_in(c, &inside).is_empty() {
            return Err("There are comments in here: edit the text".into());
        }
        if !spread {
            let pad = if tree.format == Format::Toml && p.kind == Kind::Object {
                " "
            } else {
                ""
            };
            return Ok(vec![(inside, format!("{pad}{}{pad}", entry("", false)?))]);
        }
        let base = gaps::indent_of(text, p.span.start).to_string();
        let deeper = format!("{base}{}", gaps::indent_unit(text, "    "));
        let new = format!("{eol}{deeper}{}{eol}{base}", entry(&deeper, true)?);
        return Ok(vec![(inside, new)]);
    };
    let first = tree.node(*first).entry.start;
    let lines = gaps::starts_line(text, first);
    let indent = if lines {
        gaps::indent_of(text, first).to_string()
    } else {
        String::new()
    };
    let new = entry(&indent, lines)?;
    let index = index.min(p.children.len());
    if index == 0 {
        return Ok(vec![if lines {
            let at = gaps::lead_start(text, first, p.span.start + 1, c);
            (at..at, format!("{indent}{new},{eol}"))
        } else {
            (first..first, format!("{new}, "))
        }]);
    }
    let prev = tree.node(p.children[index - 1]).entry.end;
    let next = p.children.get(index).map(|n| tree.node(*n).entry.start);
    Ok(
        match gaps::find(text, prev..next.unwrap_or(close), ',', c) {
            Some(comma) if lines && gaps::ends_line(text, comma + 1, c) => {
                let at = gaps::line_end(text, comma);
                vec![(at..at, format!("{eol}{indent}{new},"))]
            }
            Some(comma) => vec![(comma + 1..comma + 1, format!(" {new},"))],
            None if lines && gaps::ends_line(text, prev, c) => {
                let at = gaps::line_end(text, prev);
                if at == prev {
                    vec![(prev..prev, format!(",{eol}{indent}{new}"))]
                } else {
                    vec![
                        (prev..prev, ",".into()),
                        (at..at, format!("{eol}{indent}{new}")),
                    ]
                }
            }
            None => vec![(prev..prev, format!(", {new}"))],
        },
    )
}

// ----- lines of YAML -----------------------------------------------------------------

/// The lines of each child, the comments right above it included.
fn block_chunks(text: &str, tree: &Tree, parent: Id) -> Vec<Range<usize>> {
    let children = &tree.node(parent).children;
    let mut starts: Vec<usize> = Vec::with_capacity(children.len() + 1);
    let mut floor = 0;
    for (i, c) in children.iter().enumerate() {
        let e = &tree.node(*c).entry;
        starts.push(if gaps::starts_line(text, e.start) {
            let lead = gaps::lead_start(text, e.start, floor, &tree.comments);
            if i == 0
                && text[..lead]
                    .trim_start_matches('\u{FEFF}')
                    .trim()
                    .is_empty()
            {
                // the comment at the top is about the file
                gaps::line_start(text, e.start)
            } else {
                lead
            }
        } else {
            e.start
        });
        floor = gaps::next_line(text, e.end);
    }
    let last = children.last().map_or(0, |c| tree.node(*c).entry.end);
    starts.push(gaps::next_line(text, last));
    starts.windows(2).map(|w| w[0]..w[1]).collect()
}

fn block_delete(text: &str, tree: &Tree, parent: Id, id: Id) -> Result<Edits, String> {
    let p = tree.node(parent);
    let i = p.children.iter().position(|c| *c == id).unwrap_or(0);
    let chunks = block_chunks(text, tree, parent);
    let e = tree.node(id).entry.clone();
    let own_line = gaps::starts_line(text, e.start);
    if p.children.len() == 1 {
        let empty = if p.kind == Kind::Object { "{}" } else { "[]" };
        let Some(at) = after_mark(text, tree, parent) else {
            return Ok(vec![(p.span.clone(), empty.into())]);
        };
        let empty = format!(" {empty}");
        if own_line {
            let from = gaps::line_start(text, e.start);
            let mut end = chunks[0].end;
            if text[..end].ends_with('\n') || at >= from {
            } else {
                end = text.len();
            }
            return Ok(vec![(at..at, empty), (from..end, String::new())]);
        }
        return Ok(vec![(at..e.end, empty)]);
    }
    if !own_line {
        // `- a: 1` and more lines: the next one moves up
        let next = &chunks[(i + 1).min(chunks.len() - 1)];
        let to = next.start + gaps::indent_of(text, next.start).len();
        return Ok(vec![(e.start..to, String::new())]);
    }
    let start = gaps::line_start(text, e.start);
    let end = chunks[i].end;
    if i + 1 == p.children.len() && !text[..end].ends_with('\n') && start > 0 {
        let start = start - gaps::eol(text).len();
        return Ok(vec![(start..end, String::new())]);
    }
    Ok(vec![(start..end, String::new())])
}

fn block_insert(
    text: &str,
    tree: &Tree,
    parent: Id,
    index: usize,
    key: Option<&str>,
    value: &Data,
) -> Edits {
    let p = tree.node(parent);
    let eol = gaps::eol(text);
    let unit = gaps::indent_unit(text, "  ");
    let first = tree.node(p.children[0]).entry.start;
    let indent = " ".repeat(column(text, first));
    let mark = match key {
        Some(k) => format!("{}:", crate::yaml::key(k, false)),
        None => "-".into(),
    };
    let new = format!(
        "{mark}{}",
        crate::yaml::write_after(value, &unit, &indent, eol, key.is_none())
    );
    let chunks = block_chunks(text, tree, parent);
    if index == 0 && !gaps::starts_line(text, first) {
        return vec![(first..first, format!("{new}{eol}{indent}"))];
    }
    if index < chunks.len() {
        let at = chunks[index].start;
        return vec![(at..at, format!("{indent}{new}{eol}"))];
    }
    let at = chunks[chunks.len() - 1].end;
    if text[..at].ends_with('\n') {
        vec![(at..at, format!("{indent}{new}{eol}"))]
    } else {
        vec![(at..at, format!("{eol}{indent}{new}"))]
    }
}

// ----- insert ------------------------------------------------------------------------

fn insert(
    text: &str,
    tree: &Tree,
    parent: Id,
    index: usize,
    key: Option<&str>,
    value: &Data,
) -> Result<Edits, String> {
    let p = tree.node(parent);
    match (p.kind, key) {
        (Kind::Object, Some(k)) => {
            if has_child(tree, Some(parent), k, usize::MAX) {
                return Err(format!("There is a \"{k}\" already"));
            }
        }
        (Kind::Array, None) => {}
        _ => return Err("Nothing can be added here".into()),
    }
    let one_line = |flow_key: bool| -> Result<String, String> {
        let v = match tree.format {
            Format::Yaml => crate::yaml::scalar(value, true),
            Format::Toml => toml_inline(value)?,
            _ => {
                let mut out = String::new();
                crate::json::write(value, "", "", "\n", &mut out);
                out
            }
        };
        let eq = if tree.format == Format::Toml {
            " = "
        } else {
            ": "
        };
        Ok(match key {
            Some(k) => format!("{}{eq}{v}", encode_key(tree.format, k, flow_key)),
            None => v,
        })
    };
    match tree.format {
        Format::Json => {
            let eol = gaps::eol(text);
            let unit = gaps::indent_unit(text, "    ");
            let spread = text[..text.trim_end().len()].contains('\n') || text.trim().len() == 2;
            let spread = spread && tree.node(tree.root).kind != Kind::Stream;
            flow_insert(text, tree, parent, index, spread, |indent, lines| {
                if !lines {
                    return one_line(true);
                }
                let mut out = String::new();
                if let Some(k) = key {
                    out.push_str(&crate::json::quote(k));
                    out.push_str(": ");
                }
                crate::json::write(value, &unit, indent, eol, &mut out);
                Ok(out)
            })
        }
        Format::Yaml => {
            if p.children.is_empty() && !in_flow(tree, parent) {
                // `{}` becomes lines
                let data = match key {
                    Some(k) => Data::Object(vec![(k.to_string(), value.clone())]),
                    None => Data::Array(vec![value.clone()]),
                };
                return set(text, tree, parent, &data);
            }
            if p.flow {
                return flow_insert(text, tree, parent, index, false, |_, _| one_line(true));
            }
            Ok(block_insert(text, tree, parent, index, key, value))
        }
        Format::Toml if p.flow => {
            flow_insert(text, tree, parent, index, false, |_, _| one_line(true))
        }
        Format::Toml => insert_toml(text, tree, parent, key, value, one_line(false)?),
        Format::Xml => Err(REFUSED.into()),
    }
}

fn toml_path(tree: &Tree, id: Id, stop: Id) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = id;
    while at != stop {
        if let Some(k) = &tree.node(at).key {
            out.push(crate::toml::key(k));
        }
        match tree.node(at).parent {
            Some(p) => at = p,
            None => break,
        }
    }
    out.reverse();
    out
}

fn insert_toml(
    text: &str,
    tree: &Tree,
    parent: Id,
    key: Option<&str>,
    value: &Data,
    line: String,
) -> Result<Edits, String> {
    let eol = gaps::eol(text);
    let after = |at: usize, line: &str| -> (Range<usize>, String) {
        let at = gaps::next_line(text, at);
        if text[..at].ends_with('\n') || at == 0 {
            (at..at, format!("{line}{eol}"))
        } else {
            (at..at, format!("{eol}{line}"))
        }
    };
    let append = |new: String| -> Edits {
        let gap = if text.trim().is_empty() {
            String::new()
        } else if text.ends_with('\n') {
            eol.to_string()
        } else {
            eol.repeat(2)
        };
        vec![(text.len()..text.len(), format!("{gap}{new}"))]
    };
    if key.is_none() {
        // one more [[table]]
        let Data::Object(o) = value else {
            return Err("Only a table can be added to a list of tables".into());
        };
        let Some(s) = tree
            .sections
            .iter()
            .rposition(|s| tree.is_within(s.node, parent))
        else {
            return Err(REFUSED.into());
        };
        let path = toml_path(tree, parent, tree.root).join(".");
        let mut lost = crate::toml::Lost::default();
        let mut body = String::new();
        crate::toml::write_table(o, &path, eol, &mut body, &mut lost);
        if lost != crate::toml::Lost::default() {
            return Err("TOML has no null".into());
        }
        let new = format!("[[{path}]]{eol}{body}");
        let end = tree.sections[s].range.end;
        if end >= text.len() {
            return Ok(append(new));
        }
        return Ok(vec![(end..end, format!("{new}{eol}"))]);
    }
    if let Some(s) = tree.sections.iter().position(|s| s.node == parent) {
        let last = tree
            .statements
            .iter()
            .rfind(|x| x.section == s)
            .map(|x| x.range.clone());
        if let Some(r) = last {
            let indent = gaps::indent_of(text, r.start);
            return Ok(vec![after(r.end, &format!("{indent}{line}"))]);
        }
        if s > 0 {
            return Ok(vec![after(tree.sections[s].header.end, &line)]);
        }
        let end = tree.sections[0].range.end;
        return Ok(if end >= text.len() {
            vec![(end..end, {
                let gap = if text.is_empty() || text.ends_with('\n') {
                    ""
                } else {
                    eol
                };
                format!("{gap}{line}{eol}")
            })]
        } else {
            vec![(end..end, format!("{line}{eol}{eol}"))]
        });
    }
    if let Some(x) = tree.statements.iter().rfind(|x| {
        tree.is_within(x.node, parent) && tree.is_within(parent, tree.sections[x.section].node)
    }) {
        // `a.b = 1` made this table: `a.c = …` beside it
        let mut path = toml_path(tree, parent, tree.sections[x.section].node);
        path.push(line);
        let indent = gaps::indent_of(text, x.range.start);
        return Ok(vec![after(
            x.range.end,
            &format!("{indent}{}", path.join(".")),
        )]);
    }
    let path = toml_path(tree, parent, tree.root).join(".");
    Ok(append(format!("[{path}]{eol}{line}{eol}")))
}

fn delete_toml(text: &str, tree: &Tree, id: Id) -> Edits {
    let mut out: Edits = Vec::new();
    for s in tree.sections.iter().skip(1) {
        if tree.is_within(s.node, id) {
            out.push((s.range.clone(), String::new()));
        }
    }
    for x in &tree.statements {
        let gone = tree.is_within(tree.sections[x.section].node, id) && x.section > 0;
        if !gone && tree.is_within(x.node, id) {
            let r = gaps::line_start(text, x.range.start)..gaps::next_line(text, x.range.end);
            out.push((r, String::new()));
        }
    }
    out
}

// ----- XML ----------------------------------------------------------------------------

fn delete_xml(text: &str, tree: &Tree, id: Id) -> Result<Edits, String> {
    let n = tree.node(id);
    let e = n.entry.clone();
    if n.kind == Kind::Attribute {
        let start = text[..e.start].trim_end().len();
        return Ok(vec![(start..e.end, String::new())]);
    }
    if n.kind == Kind::Element && n.parent == Some(tree.root) {
        return Err("The root element can't be deleted".into());
    }
    let mixed = n.parent.is_some_and(|p| {
        tree.node(p)
            .children
            .iter()
            .any(|c| tree.node(*c).kind == Kind::Text && !tree.node(*c).blank)
    });
    if !mixed && gaps::starts_line(text, e.start) && gaps::ends_line(text, e.end, &[]) {
        let r = gaps::line_start(text, e.start)..gaps::next_line(text, e.end);
        return Ok(vec![(r, String::new())]);
    }
    Ok(vec![(e, String::new())])
}

fn insert_xml(
    text: &str,
    tree: &Tree,
    parent: Id,
    kind: Kind,
    name: &str,
    value: &str,
) -> Result<Edits, String> {
    let p = tree.node(parent);
    if p.kind != Kind::Element {
        return Err("Only an element can hold this".into());
    }
    if matches!(kind, Kind::Element | Kind::Attribute) && !crate::xml::is_name(name) {
        return Err(format!("\"{name}\" is not a name in XML"));
    }
    let new = match kind {
        Kind::Attribute => {
            if p.children.iter().any(|c| {
                let c = tree.node(*c);
                c.kind == Kind::Attribute && c.key.as_deref() == Some(name)
            }) {
                return Err(format!("There is an attribute {name} already"));
            }
            let at = p
                .children
                .iter()
                .rev()
                .map(|c| tree.node(*c))
                .find(|c| c.kind == Kind::Attribute)
                .map_or(p.keys[0].end, |c| c.entry.end);
            let v = crate::xml::escape_attribute(value, '"');
            return Ok(vec![(at..at, format!(" {name}=\"{v}\""))]);
        }
        Kind::Element if value.is_empty() => format!("<{name}/>"),
        Kind::Element => format!("<{name}>{}</{name}>", crate::xml::escape_text(value)),
        Kind::Comment if !value.contains("--") && !value.ends_with('-') => {
            format!("<!--{value}-->")
        }
        Kind::Text => crate::xml::escape_text(value),
        _ => return Err(REFUSED.into()),
    };
    let content: Vec<&Node> = p
        .children
        .iter()
        .map(|c| tree.node(*c))
        .filter(|c| c.kind != Kind::Attribute && !c.blank)
        .collect();
    let mixed = content
        .iter()
        .any(|c| matches!(c.kind, Kind::Text | Kind::CData));
    let eol = gaps::eol(text);
    let base = gaps::indent_of(text, p.entry.start);
    let unit = gaps::indent_unit(text, "  ");
    let inline = kind == Kind::Text || mixed;
    let around = |new: &str| {
        if inline {
            new.to_string()
        } else {
            format!("{eol}{base}{unit}{new}{eol}{base}")
        }
    };
    if p.self_closing {
        let from = close_from(text, p);
        let tag = p.key.as_deref().unwrap_or("");
        let body = around(&new);
        return Ok(vec![(from..p.entry.end, format!(">{body}</{tag}>"))]);
    }
    if inline {
        return Ok(vec![(p.span.end..p.span.end, new)]);
    }
    Ok(match content.last() {
        None => vec![(p.span.clone(), around(&new))],
        Some(l) if gaps::starts_line(text, l.entry.start) => {
            let indent = gaps::indent_of(text, l.entry.start);
            vec![(l.entry.end..l.entry.end, format!("{eol}{indent}{new}"))]
        }
        Some(l) => vec![(l.entry.end..l.entry.end, new)],
    })
}

// ----- order ---------------------------------------------------------------------------

/// The children that move, each with those that go with it (the comments
/// above an element). `like` picks between an element's attributes and its
/// content.
fn units(tree: &Tree, parent: Id, like: Id) -> Vec<Vec<Id>> {
    let children = &tree.node(parent).children;
    if tree.format != Format::Xml {
        return children.iter().map(|c| vec![*c]).collect();
    }
    let attributes = tree.node(like).kind == Kind::Attribute;
    let whole = tree.node(like).kind != Kind::Element && !attributes;
    let mut out = Vec::new();
    let mut with = Vec::new();
    for c in children {
        let n = tree.node(*c);
        if n.blank || (n.kind == Kind::Attribute) != attributes {
            continue;
        }
        with.push(*c);
        if n.kind != Kind::Comment || whole {
            out.push(std::mem::take(&mut with));
        }
    }
    out
}

/// Puts the units into another order: `order[i]` is what stands at `i`.
fn reorder(
    text: &str,
    tree: &Tree,
    parent: Id,
    units: &[Vec<Id>],
    order: &[usize],
) -> Result<Edits, String> {
    if order.iter().enumerate().all(|(i, o)| i == *o) || units.len() < 2 {
        return Ok(Vec::new());
    }
    let p = tree.node(parent);
    let range_of = |u: &Vec<Id>| tree.node(u[0]).entry.start..tree.node(u[u.len() - 1]).entry.end;
    if p.kind == Kind::Stream {
        return Err("Whole documents can't be moved here".into());
    }
    if p.flow || tree.format == Format::Xml {
        let ranges: Vec<Range<usize>> = units.iter().map(range_of).collect();
        let whole = ranges[0].start..ranges[ranges.len() - 1].end;
        let around = p.span.start..p.span.end;
        if tree.format != Format::Xml && !gaps::comments_in(&tree.comments, &around).is_empty() {
            return flow_lines(text, tree, parent, order);
        }
        let mut out = String::with_capacity(whole.len());
        for (i, o) in order.iter().enumerate() {
            out.push_str(&text[ranges[*o].clone()]);
            if let Some(next) = ranges.get(i + 1) {
                out.push_str(&text[ranges[i].end..next.start]);
            }
        }
        return Ok(vec![(whole, out)]);
    }
    let chunks = match tree.format {
        Format::Yaml => block_chunks(text, tree, parent),
        _ => toml_chunks(text, tree, parent)?,
    };
    Ok(vec![reorder_lines(text, &chunks, order)])
}

/// Chunks of whole lines in another order. The first may start in the
/// middle of its line (`- a: 1`).
fn reorder_lines(text: &str, chunks: &[Range<usize>], order: &[usize]) -> (Range<usize>, String) {
    let eol = gaps::eol(text);
    let whole = chunks[0].start..chunks[chunks.len() - 1].end;
    let midline = !text[gaps::line_start(text, whole.start)..whole.start]
        .trim()
        .is_empty();
    let indent = " ".repeat(column(text, whole.start));
    let mut out = String::with_capacity(whole.len() + 2);
    for (i, o) in order.iter().enumerate() {
        let mut chunk = &text[chunks[*o].clone()];
        if midline && i == 0 && *o != 0 {
            chunk = chunk.trim_start_matches([' ', '\t']);
        } else if midline && *o == 0 && i > 0 {
            out.push_str(&indent);
        }
        out.push_str(chunk);
        if !chunk.ends_with('\n') {
            out.push_str(eol);
        }
    }
    if !text[whole.clone()].ends_with('\n') {
        out.truncate(out.trim_end_matches(['\r', '\n']).len());
    }
    (whole, out)
}

/// Entries in brackets, one to a line, with comments: each keeps those
/// above it and after it.
fn flow_lines(text: &str, tree: &Tree, parent: Id, order: &[usize]) -> Result<Edits, String> {
    let p = tree.node(parent);
    let eol = gaps::eol(text);
    let c = &tree.comments;
    let mut chunks: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    let mut commas = Vec::new();
    let mut floor = p.span.start + 1;
    for (i, id) in p.children.iter().enumerate() {
        let e = &tree.node(*id).entry;
        let next = p
            .children
            .get(i + 1)
            .map_or(p.span.end - 1, |n| tree.node(*n).entry.start);
        let comma = gaps::find(text, e.end..next, ',', c);
        let after = comma.map_or(e.end, |i| i + 1);
        // `/* comment */ "key": …` starts with its comment
        let line = gaps::line_start(text, e.start);
        let first = line + gaps::indent_of(text, line).len();
        let alone = first >= floor
            && gaps::find_other(text, first..e.start, c).is_none()
            && gaps::ends_line(text, after, c);
        if !alone {
            return Err("The comments in here are in the way: edit the text".into());
        }
        let start = gaps::lead_start(text, line, gaps::next_line(text, floor), c);
        if !text[floor..start].trim().is_empty() && i > 0 {
            return Err("The comments in here are in the way: edit the text".into());
        }
        chunks.push((start..e.end, after..gaps::line_end(text, after)));
        commas.push(comma.is_some());
        floor = after.max(gaps::line_end(text, after));
    }
    let whole = chunks[0].0.start..chunks[chunks.len() - 1].1.end;
    let last_comma = commas.last().copied().unwrap_or(false);
    let mut out = String::new();
    for (i, o) in order.iter().enumerate() {
        let (body, trail) = &chunks[*o];
        out.push_str(&text[body.clone()]);
        if i + 1 < order.len() || last_comma {
            out.push(',');
        }
        out.push_str(&text[trail.clone()]);
        if i + 1 < order.len() {
            out.push_str(eol);
        }
    }
    Ok(vec![(whole, out)])
}

/// The lines of the children of a table: when they are its statements, or
/// the [[tables]] of a list, one after the other.
fn toml_chunks(text: &str, tree: &Tree, parent: Id) -> Result<Vec<Range<usize>>, String> {
    let p = tree.node(parent);
    let mut out: Vec<Range<usize>> = Vec::new();
    for c in &p.children {
        let sections: Vec<&Section> = tree
            .sections
            .iter()
            .filter(|s| tree.is_within(s.node, *c))
            .collect();
        let range = if let (Some(a), Some(b)) = (sections.first(), sections.last()) {
            a.range.start..b.range.end
        } else {
            let x: Vec<&Statement> = tree
                .statements
                .iter()
                .filter(|x| tree.is_within(x.node, *c))
                .collect();
            let [x] = x[..] else {
                return Err("Dotted keys can't be moved here: edit the text".into());
            };
            let floor = out
                .last()
                .map_or(tree.sections[x.section].header.end, |r| r.end);
            let start = gaps::lead_start(text, x.range.start, floor, &tree.comments);
            start..gaps::next_line(text, x.range.end)
        };
        if out.last().is_some_and(|l| l.end > range.start) {
            return Err("The entries of this table are spread over the file".into());
        }
        out.push(range);
    }
    // up to the next one, blank lines and all
    for i in 1..out.len() {
        let next = out[i].start;
        if !text[out[i - 1].end..next].trim().is_empty() {
            return Err("There is something between the entries: edit the text".into());
        }
        out[i - 1].end = next;
    }
    Ok(out)
}

fn duplicate(text: &str, tree: &Tree, id: Id) -> Result<Change, String> {
    let n = tree.node(id);
    let Some(parent) = n.parent else {
        return Err("The root can't be duplicated".into());
    };
    if tree.format == Format::Xml {
        if n.kind == Kind::Attribute || parent == tree.root {
            return Err("There can be only one of this".into());
        }
        let copy = &text[n.entry.clone()];
        let at = n.entry.end;
        let glue = if gaps::starts_line(text, n.entry.start) {
            format!(
                "{}{}",
                gaps::eol(text),
                gaps::indent_of(text, n.entry.start)
            )
        } else {
            String::new()
        };
        let change = Change {
            range: at..at,
            text: format!("{glue}{copy}"),
        };
        let new = change.apply(text);
        crate::parse(&new, tree.format).map_err(|_| REFUSED.to_string())?;
        return Ok(change);
    }
    let mut data = tree.data(id)?;
    if tree.node(id).kind == Kind::Alias {
        data = tree.data(tree.resolve(id))?;
    }
    let tables = tree.format == Format::Toml && !tree.node(parent).flow;
    let op = Op::Insert {
        parent,
        // tables of TOML go to the end
        index: if tables {
            usize::MAX
        } else {
            tree.index_in_parent(id).unwrap_or(0) + 1
        },
        key: n.key.as_ref().map(|k| free_key(tree, parent, k)),
        value: data,
    };
    apply(text, tree, &op)
}

/// Numbers by value, then texts without regard to case, then the rest.
fn compare_values(tree: &Tree, a: Id, b: Id) -> Ordering {
    let (a, b) = (tree.node(tree.resolve(a)), tree.node(tree.resolve(b)));
    let num = |n: &Node| -> Option<f64> {
        let v = n.value.trim();
        match n.kind {
            Kind::Number => crate::json::plain_number(v)?.parse().ok(),
            Kind::Attribute | Kind::Text | Kind::Element => v.parse().ok(),
            _ => None,
        }
    };
    let rank = |n: &Node| match n.kind {
        Kind::Null => 0,
        Kind::Bool => 1,
        _ if num(n).is_some() => 2,
        Kind::Object | Kind::Element if n.value.is_empty() => 5,
        Kind::Array => 4,
        _ => 3,
    };
    rank(a).cmp(&rank(b)).then_with(|| match (num(a), num(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => compare_names(&a.value, &b.value),
    })
}

fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// The child of an entry that a sort by field looks at.
fn field(tree: &Tree, id: Id, name: &str) -> Option<Id> {
    let (name, kind) = match name.strip_prefix('@') {
        Some(n) if tree.format == Format::Xml => (n, Some(Kind::Attribute)),
        _ => (name, None),
    };
    let id = tree.resolve(id);
    tree.node(id).children.iter().copied().find(|c| {
        let n = tree.node(*c);
        n.key.as_deref() == Some(name)
            && match kind {
                Some(k) => n.kind == k,
                None => n.kind != Kind::Attribute,
            }
    })
}

/// The text node of an element, for its value.
fn value_node(tree: &Tree, id: Id) -> Id {
    let n = tree.node(id);
    if n.kind != Kind::Element {
        return id;
    }
    n.children
        .iter()
        .copied()
        .find(|c| matches!(tree.node(*c).kind, Kind::Text | Kind::CData) && !tree.node(*c).blank)
        .unwrap_or(id)
}

fn sorted_order(
    tree: &Tree,
    parent: Id,
    units: &[Vec<Id>],
    by: &SortBy,
    descending: bool,
) -> Vec<usize> {
    let main = |i: usize| units[i][units[i].len() - 1];
    let mut order: Vec<usize> = (0..units.len()).collect();
    let is_list = tree.node(parent).kind == Kind::Array;
    order.sort_by(|a, b| {
        let (a, b) = (main(*a), main(*b));
        let o = match by {
            SortBy::Key if is_list => return Ordering::Equal,
            SortBy::Key => compare_names(
                tree.node(a).key.as_deref().unwrap_or(""),
                tree.node(b).key.as_deref().unwrap_or(""),
            ),
            SortBy::Value => compare_values(tree, value_node(tree, a), value_node(tree, b)),
            SortBy::Field(f) => match (field(tree, a, f), field(tree, b, f)) {
                (Some(a), Some(b)) => {
                    compare_values(tree, value_node(tree, a), value_node(tree, b))
                }
                // those without it come last, whatever the direction
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
        };
        if descending {
            o.reverse()
        } else {
            o
        }
    });
    order
}

/// The edits that sort the children of `id`.
fn sort_edits(
    text: &str,
    tree: &Tree,
    id: Id,
    by: &SortBy,
    descending: bool,
) -> Result<Edits, String> {
    let n = tree.node(id);
    if !matches!(n.kind, Kind::Object | Kind::Array | Kind::Element) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    if tree.format == Format::Xml {
        let first = |attr: bool| {
            n.children.iter().copied().find(|c| {
                let k = tree.node(*c).kind;
                if attr {
                    k == Kind::Attribute
                } else {
                    k == Kind::Element
                }
            })
        };
        if let (Some(a), SortBy::Key) = (first(true), by) {
            let u = units(tree, id, a);
            let order = sorted_order(tree, id, &u, by, descending);
            out.extend(reorder(text, tree, id, &u, &order)?);
        }
        let mixed = n.children.iter().any(|c| {
            matches!(tree.node(*c).kind, Kind::Text | Kind::CData) && !tree.node(*c).blank
        });
        if let (Some(e), false) = (first(false), mixed) {
            let u = units(tree, id, e);
            let order = sorted_order(tree, id, &u, by, descending);
            out.extend(reorder(text, tree, id, &u, &order)?);
        }
        return Ok(out);
    }
    if tree.format == Format::Toml && !n.flow && n.kind == Kind::Object {
        return Ok(sort_statements(text, tree, id, by, descending));
    }
    let u = units(tree, id, id);
    let order = sorted_order(tree, id, &u, by, descending);
    reorder(text, tree, id, &u, &order)
}

/// Sorts the `key = value` lines of a table.
fn sort_statements(text: &str, tree: &Tree, id: Id, by: &SortBy, descending: bool) -> Edits {
    let Some(s) = tree.sections.iter().position(|s| s.node == id) else {
        return Vec::new();
    };
    let own: Vec<&Statement> = tree.statements.iter().filter(|x| x.section == s).collect();
    if own.len() < 2 {
        return Vec::new();
    }
    let mut starts = Vec::new();
    let mut floor = tree.sections[s].header.end;
    for (i, x) in own.iter().enumerate() {
        let lead = gaps::lead_start(text, x.range.start, floor, &tree.comments);
        starts.push(if i == 0 && text[..lead].trim().is_empty() {
            gaps::line_start(text, x.range.start)
        } else {
            lead
        });
        floor = gaps::next_line(text, x.range.end);
    }
    starts.push(floor);
    let chunks: Vec<Range<usize>> = starts.windows(2).map(|w| w[0]..w[1]).collect();
    let mut order: Vec<usize> = (0..own.len()).collect();
    order.sort_by(|a, b| {
        let (a, b) = (own[*a], own[*b]);
        let o = match by {
            SortBy::Value => compare_values(tree, a.node, b.node),
            _ => {
                // the parts of a dotted key one by one
                let k = |x: &Statement| toml_path(tree, x.node, id);
                k(a).iter()
                    .map(|p| p.to_lowercase())
                    .cmp(k(b).iter().map(|p| p.to_lowercase()))
            }
        };
        if descending {
            o.reverse()
        } else {
            o
        }
    });
    if order.iter().enumerate().all(|(i, o)| i == *o) {
        return Vec::new();
    }
    vec![reorder_lines(text, &chunks, &order)]
}

/// The [tables] by their path; what belongs to a [[table]] stays with it.
fn sort_sections(text: &str, tree: &Tree, descending: bool) -> Edits {
    fn group(tree: &Tree, list: &[usize], descending: bool, out: &mut Vec<usize>) {
        // an entry of a list of tables, and the sections below it
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for &s in list {
            let sec = &tree.sections[s];
            let below = groups.last().is_some_and(|g| {
                let head = &tree.sections[g[0]];
                head.array && sec.path.len() > head.path.len() && sec.path.starts_with(&head.path)
            });
            if below {
                groups.last_mut().expect("a group").push(s);
            } else {
                groups.push(vec![s]);
            }
        }
        // the paths part by part, so that [a-b] does not split [a] from [a.b]
        let key = |g: &Vec<usize>| -> Vec<String> {
            tree.sections[g[0]]
                .path
                .iter()
                .map(|p| p.to_lowercase())
                .collect()
        };
        groups.sort_by(|a, b| {
            let o = key(a).cmp(&key(b));
            if descending {
                o.reverse()
            } else {
                o
            }
        });
        for g in groups {
            out.push(g[0]);
            if g.len() > 1 {
                group(tree, &g[1..], descending, out);
            }
        }
    }
    if tree.sections.len() < 3 {
        return Vec::new();
    }
    let list: Vec<usize> = (1..tree.sections.len()).collect();
    let mut order = Vec::new();
    group(tree, &list, descending, &mut order);
    if order == list {
        return Vec::new();
    }
    let eol = gaps::eol(text);
    let whole = tree.sections[1].range.start..text.len();
    let mut out = String::with_capacity(whole.len());
    let spaced = tree.sections[1..tree.sections.len() - 1]
        .iter()
        .any(|s| crate::json::has_blank_line(&format!("{}x", &text[s.range.clone()])));
    for (i, s) in order.iter().enumerate() {
        let t = text[tree.sections[*s].range.clone()].trim_end();
        if i > 0 && spaced {
            out.push_str(eol);
        }
        out.push_str(t);
        out.push_str(eol);
    }
    if !text.ends_with('\n') {
        out.truncate(out.trim_end().len());
    }
    vec![(whole, out)]
}

/// Sorts by levels: what is at one depth does not overlap, so each depth
/// is one round of edits.
fn sort(
    text: &str,
    tree: &Tree,
    id: Id,
    by: &SortBy,
    descending: bool,
    deep: bool,
) -> Result<Change, String> {
    let before = loose_hash(text, tree);
    let place = tree.positions(id);
    let mut current = text.to_string();
    let mut owned: Option<Tree> = None;
    let mut level = 0;
    loop {
        let tree = owned.as_ref().unwrap_or(tree);
        let top = tree.at_positions(&place).ok_or(REFUSED)?;
        let mut at = vec![top];
        for _ in 0..level {
            at = at
                .iter()
                .flat_map(|i| tree.node(*i).children.iter().copied())
                .collect();
        }
        if at.is_empty() || (level > 0 && !deep) {
            break;
        }
        let mut edits = Vec::new();
        for i in at {
            edits.extend(sort_edits(&current, tree, i, by, descending)?);
        }
        level += 1;
        if !edits.is_empty() {
            current = apply_edits(&current, edits)?;
            owned = Some(crate::parse(&current, tree.format).map_err(|_| REFUSED.to_string())?);
        }
    }
    let last = owned.as_ref().unwrap_or(tree);
    if tree.format == Format::Toml && id == tree.root && *by == SortBy::Key {
        let edits = sort_sections(&current, last, descending);
        if !edits.is_empty() {
            current = apply_edits(&current, edits)?;
            owned = Some(crate::parse(&current, tree.format).map_err(|_| REFUSED.to_string())?);
        }
    }
    if let Some(after) = &owned {
        if loose_hash(&current, after) != before {
            return Err(REFUSED.into());
        }
    }
    Ok(Change::between(text, &current))
}
