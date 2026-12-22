//! XML: a reader that keeps everything (comments, CDATA, instructions, the
//! DOCTYPE), and its writers.

use crate::tree::*;
use std::collections::HashMap;
use std::ops::Range;

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':'
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_alphanumeric() || matches!(c, '-' | '.' | '\u{B7}') || is_combining(c)
}

fn is_combining(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

pub fn is_name(s: &str) -> bool {
    s.chars().next().is_some_and(is_name_start) && s.chars().all(is_name_char)
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    tree: Tree,
    /// `<!ENTITY name "value">` of the DOCTYPE.
    entities: HashMap<String, String>,
}

pub fn parse(text: &str) -> Result<Tree, ParseError> {
    let mut p = Parser {
        text,
        at: 0,
        tree: Tree::new(Format::Xml),
        entities: HashMap::new(),
    };
    let doc = p.tree.add(None, Node::new(Kind::Document, 0..text.len()));
    if text.starts_with('\u{FEFF}') {
        p.at = 3;
    }
    p.content(doc)?;
    let roots = p.tree.nodes[doc]
        .children
        .iter()
        .filter(|c| p.tree.nodes[**c].kind == Kind::Element)
        .count();
    if roots == 0 {
        return Err(ParseError::new("The document has no element", 0));
    }
    Ok(p.tree)
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn err<T>(&self, message: impl Into<String>, at: usize) -> Result<T, ParseError> {
        Err(ParseError::new(message, at))
    }

    /// Reads up to `end`, and past it; the range before it.
    fn until(&mut self, end: &str, what: &str, from: usize) -> Result<Range<usize>, ParseError> {
        match self.rest().find(end) {
            Some(n) => {
                let r = self.at..self.at + n;
                self.at = r.end + end.len();
                Ok(r)
            }
            None => self.err(format!("The {what} is not closed"), from),
        }
    }

    fn name(&mut self) -> Result<Range<usize>, ParseError> {
        let rest = self.rest();
        if !rest.chars().next().is_some_and(is_name_start) {
            return self.err("Expected a name", self.at);
        }
        let n = rest.find(|c| !is_name_char(c)).unwrap_or(rest.len());
        let r = self.at..self.at + n;
        self.at = r.end;
        Ok(r)
    }

    fn space(&mut self) -> bool {
        let n = self
            .rest()
            .bytes()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
        self.at += n;
        n > 0
    }

    fn leaf(&mut self, parent: Id, kind: Kind, span: Range<usize>, start: usize, value: String) {
        let mut n = Node::new(kind, span);
        n.entry = start..self.at;
        n.value = value;
        self.tree.add(Some(parent), n);
    }

    fn content(&mut self, doc: Id) -> Result<(), ParseError> {
        let mut open: Vec<Id> = vec![doc];
        loop {
            let top = open[open.len() - 1];
            let start = self.at;
            if self.at >= self.text.len() {
                if open.len() > 1 {
                    let n = &self.tree.nodes[top];
                    let name = n.key.clone().unwrap_or_default();
                    return self.err(format!("<{name}> is not closed"), n.entry.start);
                }
                return Ok(());
            }
            let rest = self.rest();
            if rest.starts_with("<!--") {
                self.at += 4;
                let r = self.until("-->", "comment", start)?;
                let v = self.text[r.clone()].to_string();
                self.leaf(top, Kind::Comment, r, start, v);
            } else if rest.starts_with("<![CDATA[") {
                if open.len() == 1 {
                    return self.err("Text outside of the root element", start);
                }
                self.at += 9;
                let r = self.until("]]>", "CDATA section", start)?;
                let v = self.text[r.clone()].to_string();
                self.leaf(top, Kind::CData, r, start, v);
            } else if rest.starts_with("<?") {
                self.at += 2;
                let name = self.name()?;
                self.space();
                let r = self.until("?>", "instruction", start)?;
                let v = self.text[r.clone()].to_string();
                let key = self.text[name.clone()].to_string();
                self.leaf(top, Kind::Instruction, r, start, v);
                let n = self.tree.nodes.last_mut().expect("added");
                n.key = Some(key);
                n.keys = vec![name];
            } else if rest.starts_with("<!DOCTYPE") {
                if open.len() > 1 {
                    return self.err("A DOCTYPE inside of an element", start);
                }
                self.doctype(top, start)?;
            } else if rest.starts_with("</") {
                self.at += 2;
                let name = self.name()?;
                let word = self.text[name.clone()].to_string();
                self.space();
                if !self.rest().starts_with('>') {
                    return self.err("Expected '>'", self.at);
                }
                self.at += 1;
                if open.len() == 1 {
                    return self.err(format!("</{word}> closes nothing"), start);
                }
                let at = self.at;
                let n = &mut self.tree.nodes[top];
                if n.key.as_deref() != Some(&word) {
                    let want = n.key.clone().unwrap_or_default();
                    return self.err(format!("Expected </{want}>, found </{word}>"), start);
                }
                n.keys.push(name);
                n.span.end = start;
                n.entry.end = at;
                open.pop();
            } else if rest.starts_with('<') {
                if open.len() == 1
                    && self.tree.nodes[doc]
                        .children
                        .iter()
                        .any(|c| self.tree.nodes[*c].kind == Kind::Element)
                {
                    return self.err("A second root element", start);
                }
                if open.len() > crate::MAX_DEPTH {
                    return self.err("Nested too deeply", start);
                }
                if let Some(id) = self.element(top)? {
                    open.push(id);
                }
            } else {
                let n = rest.find('<').unwrap_or(rest.len());
                self.at += n;
                let raw = &self.text[start..self.at];
                let blank = raw.bytes().all(|b| b.is_ascii_whitespace());
                if open.len() == 1 {
                    if !blank {
                        let at = start + raw.len() - raw.trim_start().len();
                        return self.err("Text outside of the root element", at);
                    }
                    continue;
                }
                let v = self.unescape(start..self.at, false)?;
                self.leaf(top, Kind::Text, start..self.at, start, v);
                let last = self.tree.nodes.last_mut().expect("added");
                last.blank = blank;
            }
        }
    }

    fn doctype(&mut self, parent: Id, start: usize) -> Result<(), ParseError> {
        self.at += 9;
        let mut quote = None;
        let mut subset = 0;
        let body = self.at;
        loop {
            let rest = self.rest();
            let Some(c) = rest.chars().next() else {
                return self.err("The DOCTYPE is not closed", start);
            };
            if quote.is_none() && rest.starts_with("<!--") {
                let at = self.at;
                self.until("-->", "comment", at)?;
                continue;
            }
            self.at += c.len_utf8();
            match (quote, c) {
                (Some(q), c) if q == c => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '[') => subset += 1,
                (None, ']') => subset -= 1,
                (None, '>') if subset <= 0 => break,
                _ => {}
            }
        }
        let r = body..self.at - 1;
        let decl = self.text[r.clone()].to_string();
        for part in decl.split("<!ENTITY").skip(1) {
            let mut words = part.trim_start().splitn(2, |c: char| c.is_whitespace());
            let (Some(name), Some(rest)) = (words.next(), words.next()) else {
                continue;
            };
            let rest = rest.trim_start();
            if let Some(q) = rest.chars().next().filter(|c| "\"'".contains(*c)) {
                if let Some(v) = rest[1..].split(q).next() {
                    self.entities
                        .entry(name.into())
                        .or_insert_with(|| v.to_string());
                }
            }
        }
        self.leaf(parent, Kind::Doctype, r, start, decl.trim().to_string());
        Ok(())
    }

    /// An opening tag; the element when it is to be closed.
    fn element(&mut self, parent: Id) -> Result<Option<Id>, ParseError> {
        let start = self.at;
        self.at += 1;
        let name = self.name()?;
        let mut n = Node::new(Kind::Element, start..start);
        n.key = Some(self.text[name.clone()].to_string());
        n.keys = vec![name];
        let id = self.tree.add(Some(parent), n);
        loop {
            let spaced = self.space();
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.at += 2;
                let n = &mut self.tree.nodes[id];
                n.self_closing = true;
                n.span = self.at..self.at;
                n.entry = start..self.at;
                return Ok(None);
            }
            if rest.starts_with('>') {
                self.at += 1;
                self.tree.nodes[id].span = self.at..self.at;
                return Ok(Some(id));
            }
            if rest.is_empty() {
                return self.err("The tag is not closed", start);
            }
            if !spaced {
                return self.err("Expected a space or '>'", self.at);
            }
            let at = self.at;
            let name = self.name()?;
            let word = self.text[name.clone()].to_string();
            self.space();
            if !self.rest().starts_with('=') {
                return self.err(format!("The attribute {word} has no value"), at);
            }
            self.at += 1;
            self.space();
            let Some(q) = self.rest().chars().next().filter(|c| "\"'".contains(*c)) else {
                return self.err("The value of an attribute needs quotes", self.at);
            };
            self.at += 1;
            let from = self.at;
            let r = self.until(&q.to_string(), "value of the attribute", from)?;
            if let Some(lt) = self.text[r.clone()].find('<') {
                return self.err("'<' in the value of an attribute", r.start + lt);
            }
            let twice = self.tree.nodes[id]
                .children
                .iter()
                .any(|c| self.tree.nodes[*c].key.as_deref() == Some(&word));
            if twice {
                return self.err(format!("The attribute {word} is there twice"), at);
            }
            let v = self.unescape(r.clone(), true)?;
            self.leaf(id, Kind::Attribute, r, at, v);
            let n = self.tree.nodes.last_mut().expect("added");
            n.key = Some(word);
            n.keys = vec![name];
        }
    }

    fn expand(&self, value: &str, depth: usize) -> String {
        let mut out = String::new();
        let mut at = 0;
        while let Some(i) = value[at..].find('&') {
            let amp = at + i;
            out.push_str(&value[at..amp]);
            let Some(end) = value[amp..].find(';') else {
                at = amp;
                break;
            };
            let name = &value[amp + 1..amp + end];
            at = amp + end + 1;
            match (entity(name), self.entities.get(name)) {
                (Some(c), _) => out.push(c),
                (None, Some(v)) if depth < 4 && out.len() < 1 << 20 => {
                    out.push_str(&self.expand(v, depth + 1));
                }
                _ => out.push_str(&value[amp..at]),
            }
        }
        out.push_str(&value[at..]);
        out
    }

    fn unescape(&self, range: Range<usize>, attribute: bool) -> Result<String, ParseError> {
        let raw = &self.text[range.clone()];
        let mut out = String::with_capacity(raw.len());
        let mut at = 0;
        while let Some(i) = raw[at..].find('&') {
            out.push_str(&raw[at..at + i]);
            let amp = at + i;
            let Some(end) = raw[amp..].find(';') else {
                return self.err("'&' has to be written &amp;", range.start + amp);
            };
            let name = &raw[amp + 1..amp + end];
            match entity(name) {
                Some(c) => out.push(c),
                None => match self.entities.get(name) {
                    Some(v) => {
                        // an entity may name others: a few levels, and no
                        // more than a real text is long
                        let v = self.expand(v, 0);
                        if out.len() + v.len() > 1 << 20 {
                            return self.err("The entity is too long", range.start + amp);
                        }
                        out.push_str(&v);
                    }
                    None if is_name(name) => {
                        // of a DTD in another file: shown as written
                        out.push_str(&raw[amp..amp + end + 1]);
                    }
                    None => {
                        return self.err("'&' has to be written &amp;", range.start + amp);
                    }
                },
            }
            at = amp + end + 1;
        }
        out.push_str(&raw[at..]);
        if out.contains('\r') {
            out = out.replace("\r\n", "\n").replace('\r', "\n");
        }
        if attribute && !raw.contains("&#") {
            out = out.replace(['\n', '\t'], " ");
        }
        Ok(out)
    }
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let d = name.strip_prefix('#')?;
            let v = match d.strip_prefix('x') {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => d.parse().ok()?,
            };
            char::from_u32(v)?
        }
    })
}

pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out
}

pub fn escape_attribute(s: &str, quote: char) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' if quote == '"' => out.push_str("&quot;"),
            '\'' if quote == '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
    out
}

/// An element as a value: attributes as `@name`, elements by name (a list
/// when there are several of one name), text beside those as `#text`. An
/// element with only text is that text.
pub fn to_data(tree: &Tree, id: Id, depth: usize, budget: &mut usize) -> Result<Data, String> {
    let mut out: Vec<(String, Data)> = Vec::new();
    let mut index: HashMap<String, (usize, usize)> = HashMap::new();
    let mut text = String::new();
    for c in &tree.node(id).children {
        let n = tree.node(*c);
        let name = n.key.clone().unwrap_or_default();
        match n.kind {
            Kind::Attribute => out.push((format!("@{name}"), Data::String(n.value.clone()))),
            Kind::Element => {
                let v = tree.data_with(*c, depth + 1, budget)?;
                match index.get_mut(&name) {
                    None => {
                        index.insert(name.clone(), (out.len(), 1));
                        out.push((name, v));
                    }
                    Some((i, n)) => {
                        *n += 1;
                        if *n == 2 {
                            let first = std::mem::replace(&mut out[*i].1, Data::Null);
                            out[*i].1 = Data::Array(vec![first]);
                        }
                        if let Data::Array(a) = &mut out[*i].1 {
                            a.push(v);
                        }
                    }
                }
            }
            Kind::Text if !n.blank => text.push_str(&n.value),
            Kind::CData => text.push_str(&n.value),
            _ => {}
        }
    }
    if out.is_empty() && tree.node(id).kind == Kind::Element {
        return Ok(if text.is_empty() {
            Data::Null
        } else {
            Data::String(text)
        });
    }
    if !text.is_empty() {
        out.push(("#text".into(), Data::String(text.trim().to_string())));
    }
    Ok(Data::Object(out))
}

/// A name XML allows, made from any key.
pub fn safe_name(key: &str) -> String {
    let mut out: String = key
        .chars()
        .map(|c| if is_name_char(c) && c != ':' { c } else { '_' })
        .collect();
    if !out.chars().next().is_some_and(is_name_start) {
        out.insert(0, '_');
    }
    out
}

pub struct Writer<'a> {
    pub unit: &'a str,
    pub eol: &'a str,
    pub out: String,
    /// A key that is no name was changed.
    pub renamed: bool,
}

impl Writer<'_> {
    fn name(&mut self, key: &str) -> String {
        if is_name(key) {
            key.to_string()
        } else {
            self.renamed = true;
            safe_name(key)
        }
    }

    fn scalar(data: &Data) -> String {
        match data {
            Data::Bool(b) => b.to_string(),
            Data::Number(s) | Data::String(s) | Data::Date(s) => s.clone(),
            _ => String::new(),
        }
    }

    /// `<name>…</name>`; a list as the element repeated.
    pub fn element(&mut self, name: &str, data: &Data, indent: &str) {
        let name = self.name(name);
        let deeper = format!("{indent}{}", self.unit);
        match data {
            Data::Array(items) => {
                // inside of a list, or an empty one
                self.out.push_str(&format!("{indent}<{name}"));
                if items.is_empty() {
                    self.out.push_str("/>");
                } else {
                    self.out.push('>');
                    self.out.push_str(self.eol);
                    for i in items {
                        self.element("item", i, &deeper);
                    }
                    self.out.push_str(&format!("{indent}</{name}>"));
                }
            }
            Data::Object(o) => {
                self.out.push_str(&format!("{indent}<{name}"));
                let is_attr = |k: &str, v: &Data| {
                    !v.is_container() && k.strip_prefix('@').is_some_and(is_name)
                };
                for (k, v) in o.iter().filter(|(k, v)| is_attr(k, v)) {
                    let v = escape_attribute(&Self::scalar(v), '"');
                    self.out.push_str(&format!(" {}=\"{v}\"", &k[1..]));
                }
                let rest: Vec<&(String, Data)> = o.iter().filter(|(k, v)| !is_attr(k, v)).collect();
                if rest.is_empty() {
                    self.out.push_str("/>");
                } else if rest.len() == 1 && rest[0].0 == "#text" {
                    let t = escape_text(&Self::scalar(&rest[0].1));
                    self.out.push_str(&format!(">{t}</{name}>"));
                } else {
                    self.out.push('>');
                    self.out.push_str(self.eol);
                    for (k, v) in rest {
                        match v {
                            _ if k == "#text" => {
                                let t = escape_text(&Self::scalar(v));
                                self.out.push_str(&format!("{deeper}{t}{}", self.eol));
                            }
                            Data::Array(items) if !items.is_empty() => {
                                for i in items {
                                    self.element(k, i, &deeper);
                                }
                            }
                            v => self.element(k, v, &deeper),
                        }
                    }
                    self.out.push_str(&format!("{indent}</{name}>"));
                }
            }
            v => {
                let t = escape_text(&Self::scalar(v));
                if t.is_empty() {
                    self.out.push_str(&format!("{indent}<{name}/>"));
                } else {
                    self.out.push_str(&format!("{indent}<{name}>{t}</{name}>"));
                }
            }
        }
        self.out.push_str(self.eol);
    }
}

/// Whether the white space of an element is part of its text: it holds
/// text beside elements, or says so with xml:space.
fn keeps_space(tree: &Tree, id: Id) -> bool {
    tree.node(id).children.iter().any(|c| {
        let n = tree.node(*c);
        matches!(n.kind, Kind::CData)
            || (n.kind == Kind::Text && !n.blank)
            || (n.kind == Kind::Attribute
                && n.key.as_deref() == Some("xml:space")
                && n.value == "preserve")
    })
}

fn only_blank(tree: &Tree, id: Id) -> bool {
    tree.node(id)
        .children
        .iter()
        .all(|c| tree.node(*c).kind == Kind::Attribute || tree.node(*c).blank)
}

fn open_tag(text: &str, tree: &Tree, id: Id, out: &mut String) {
    let n = tree.node(id);
    out.push('<');
    out.push_str(n.key.as_deref().unwrap_or(""));
    for c in &n.children {
        let a = tree.node(*c);
        if a.kind == Kind::Attribute {
            let q = &text[a.span.end..a.span.end + 1];
            out.push(' ');
            out.push_str(a.key.as_deref().unwrap_or(""));
            out.push('=');
            out.push_str(q);
            out.push_str(&text[a.span.clone()]);
            out.push_str(q);
        }
    }
}

/// Indented; elements that hold text stay as they are.
pub fn format(text: &str, tree: &Tree, unit: &str) -> String {
    let eol = crate::gaps::eol(text);
    let mut out = String::with_capacity(text.len() * 2);
    fn go(text: &str, tree: &Tree, id: Id, unit: &str, eol: &str, indent: &str, out: &mut String) {
        let n = tree.node(id);
        out.push_str(indent);
        if n.kind != Kind::Element {
            out.push_str(&text[n.entry.clone()]);
            out.push_str(eol);
            return;
        }
        open_tag(text, tree, id, out);
        if n.self_closing {
            out.push_str("/>");
        } else if keeps_space(tree, id) || only_blank(tree, id) {
            out.push('>');
            if keeps_space(tree, id) {
                out.push_str(&text[n.span.clone()]);
            }
            out.push_str(&format!("</{}>", n.key.as_deref().unwrap_or("")));
        } else {
            out.push('>');
            out.push_str(eol);
            let deeper = format!("{indent}{unit}");
            for c in &n.children {
                let c_node = tree.node(*c);
                if c_node.kind != Kind::Attribute && !c_node.blank {
                    go(text, tree, *c, unit, eol, &deeper, out);
                }
            }
            out.push_str(indent);
            out.push_str(&format!("</{}>", n.key.as_deref().unwrap_or("")));
        }
        out.push_str(eol);
    }
    for c in &tree.node(tree.root).children {
        go(text, tree, *c, unit, eol, "", &mut out);
    }
    out
}

/// Without comments and the white space between elements.
pub fn minify(text: &str, tree: &Tree) -> String {
    fn go(text: &str, tree: &Tree, id: Id, out: &mut String) {
        let n = tree.node(id);
        match n.kind {
            Kind::Comment | Kind::Attribute => {}
            Kind::Element => {
                open_tag(text, tree, id, out);
                let keep = keeps_space(tree, id);
                if n.self_closing || (!keep && only_blank(tree, id)) {
                    out.push_str("/>");
                    return;
                }
                out.push('>');
                for c in &n.children {
                    if keep || !tree.node(*c).blank {
                        go(text, tree, *c, out);
                    }
                }
                out.push_str(&format!("</{}>", n.key.as_deref().unwrap_or("")));
            }
            _ => out.push_str(&text[n.entry.clone()]),
        }
    }
    let mut out = String::with_capacity(text.len());
    for c in &tree.node(tree.root).children {
        go(text, tree, *c, &mut out);
    }
    out
}
