//! JSON with what JSON5 and JSONC add: comments, trailing commas, single
//! quotes, unquoted keys. Several values one after the other are JSON
//! Lines.

use crate::tree::*;
use std::ops::Range;

pub fn parse(text: &str) -> Result<Tree, ParseError> {
    let mut p = Parser {
        text,
        at: 0,
        tree: Tree::new(Format::Json),
    };
    p.space()?;
    if p.at == text.len() {
        return Err(ParseError::new("The document is empty", 0));
    }
    let first = p.value(None, 0)?;
    p.space()?;
    if p.at < text.len() {
        // JSON Lines: values on lines of their own
        let stream = p.tree.add(None, Node::new(Kind::Stream, 0..text.len()));
        p.tree.nodes[first].parent = Some(stream);
        p.tree.nodes[stream].children.push(first);
        let mut end = p.tree.nodes[first].entry.end;
        while p.at < text.len() {
            if !text[end..p.at].contains('\n') {
                return Err(ParseError::new(
                    format!("Unexpected {} after the end of the value", p.shown()),
                    p.at,
                ));
            }
            let v = p.value(Some(stream), 1)?;
            end = p.tree.nodes[v].entry.end;
            p.space()?;
        }
        p.tree.root = stream;
    }
    Ok(p.tree)
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    tree: Tree,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn shown(&self) -> String {
        match self.peek() {
            None => "end of the document".into(),
            Some(c) => format!("'{c}'"),
        }
    }

    /// Skips white space and comments.
    fn space(&mut self) -> Result<(), ParseError> {
        loop {
            let rest = &self.text[self.at..];
            let Some(c) = rest.chars().next() else {
                return Ok(());
            };
            if c.is_whitespace() || c == '\u{FEFF}' {
                self.at += c.len_utf8();
            } else if rest.starts_with("//") {
                let end = crate::gaps::line_end(self.text, self.at);
                self.tree.comments.push(self.at..end);
                self.at = end;
            } else if let Some(comment) = rest.strip_prefix("/*") {
                let Some(n) = comment.find("*/") else {
                    return Err(ParseError::new("The comment is not closed", self.at));
                };
                let end = self.at + 2 + n + 2;
                self.tree.comments.push(self.at..end);
                self.at = end;
            } else {
                return Ok(());
            }
        }
    }

    fn value(&mut self, parent: Option<Id>, depth: usize) -> Result<Id, ParseError> {
        if depth > crate::MAX_DEPTH {
            return Err(ParseError::new("Nested too deeply", self.at));
        }
        let start = self.at;
        match self.peek() {
            Some('{') => {
                let mut node = Node::new(Kind::Object, start..start);
                node.flow = true;
                let id = self.tree.add(parent, node);
                self.at += 1;
                loop {
                    self.space()?;
                    if self.peek() == Some('}') {
                        break;
                    }
                    let key_start = self.at;
                    let key = self.key()?;
                    let key_end = self.at;
                    self.space()?;
                    if self.peek() != Some(':') {
                        return Err(ParseError::new(
                            format!("Expected ':' after the key, found {}", self.shown()),
                            self.at,
                        ));
                    }
                    self.at += 1;
                    self.space()?;
                    let v = self.value(Some(id), depth + 1)?;
                    let n = &mut self.tree.nodes[v];
                    n.key = Some(key);
                    n.keys.push(key_start..key_end);
                    n.entry.start = key_start;
                    self.separator('}')?;
                }
                self.close(id);
                Ok(id)
            }
            Some('[') => {
                let mut node = Node::new(Kind::Array, start..start);
                node.flow = true;
                let id = self.tree.add(parent, node);
                self.at += 1;
                loop {
                    self.space()?;
                    if self.peek() == Some(']') {
                        break;
                    }
                    self.value(Some(id), depth + 1)?;
                    self.separator(']')?;
                }
                self.close(id);
                Ok(id)
            }
            Some('"' | '\'') => {
                let s = self.string()?;
                let mut n = Node::new(Kind::String, start..self.at);
                n.value = s;
                Ok(self.tree.add(parent, n))
            }
            Some(c) if c.is_alphanumeric() || "+-._$".contains(c) => {
                let word = self.word();
                let kind = match word {
                    "true" | "false" => Kind::Bool,
                    "null" => Kind::Null,
                    w if is_number5(w) => Kind::Number,
                    w => {
                        return Err(ParseError::new(
                            format!("'{w}' is not a value: a text needs quotes"),
                            start,
                        ))
                    }
                };
                let mut n = Node::new(kind, start..start + word.len());
                n.value = word.to_string();
                self.at += word.len();
                Ok(self.tree.add(parent, n))
            }
            _ => Err(ParseError::new(
                format!("Expected a value, found {}", self.shown()),
                start,
            )),
        }
    }

    fn close(&mut self, id: Id) {
        self.at += 1;
        let n = &mut self.tree.nodes[id];
        n.span.end = self.at;
        n.entry.end = self.at;
    }

    /// The comma after an entry, or the closing bracket (left for later).
    fn separator(&mut self, close: char) -> Result<(), ParseError> {
        self.space()?;
        match self.peek() {
            Some(',') => {
                self.at += 1;
                Ok(())
            }
            Some(c) if c == close => Ok(()),
            _ => Err(ParseError::new(
                format!("Expected ',' or '{close}', found {}", self.shown()),
                self.at,
            )),
        }
    }

    fn word(&self) -> &str {
        let rest = &self.text[self.at..];
        let n = rest
            .find(|c: char| !(c.is_alphanumeric() || "+-._$\u{200C}\u{200D}".contains(c)))
            .unwrap_or(rest.len());
        &rest[..n]
    }

    fn key(&mut self) -> Result<String, ParseError> {
        match self.peek() {
            Some('"' | '\'') => self.string(),
            _ => {
                let w = self.word().to_string();
                let ok = w
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
                    && !w.contains(['+', '-', '.']);
                if !ok {
                    return Err(ParseError::new(
                        format!("Expected a key in quotes, found {}", self.shown()),
                        self.at,
                    ));
                }
                self.at += w.len();
                Ok(w)
            }
        }
    }

    fn string(&mut self) -> Result<String, ParseError> {
        let start = self.at;
        let quote = self.peek().unwrap_or('"');
        self.at += 1;
        let mut out = String::new();
        loop {
            // the plain run up to the next special character
            let rest = &self.text[self.at..];
            let n = rest
                .find([quote, '\\', '\n', '\r'])
                .ok_or_else(|| ParseError::new("The text is not closed", start))?;
            out.push_str(&rest[..n]);
            self.at += n;
            match self.peek() {
                Some('\\') => {
                    self.at += 1;
                    self.escape(&mut out)?;
                }
                Some(c) if c == quote => {
                    self.at += 1;
                    return Ok(out);
                }
                _ => {
                    return Err(ParseError::new("The text is not closed on its line", start));
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), ParseError> {
        let at = self.at;
        let c = self
            .peek()
            .ok_or_else(|| ParseError::new("The text is not closed", at))?;
        self.at += c.len_utf8();
        out.push(match c {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{C}',
            'v' => '\u{B}',
            '0' => '\0',
            'x' => {
                let v = self.hex(2)?;
                char::from_u32(v).unwrap_or('\u{FFFD}')
            }
            'u' => {
                let hi = self.hex(4)?;
                if (0xD800..0xDC00).contains(&hi) && self.text[self.at..].starts_with("\\u") {
                    let back = self.at;
                    self.at += 2;
                    let lo = self.hex(4)?;
                    if (0xDC00..0xE000).contains(&lo) {
                        char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00))
                            .unwrap_or('\u{FFFD}')
                    } else {
                        self.at = back;
                        '\u{FFFD}'
                    }
                } else {
                    char::from_u32(hi).unwrap_or('\u{FFFD}')
                }
            }
            // a line continued on the next one
            '\r' => {
                if self.peek() == Some('\n') {
                    self.at += 1;
                }
                return Ok(());
            }
            '\n' => return Ok(()),
            '"' | '\'' | '\\' | '/' => c,
            c => {
                return Err(ParseError::new(
                    format!("'\\{c}' is not an escape of JSON"),
                    at - 1,
                ))
            }
        });
        Ok(())
    }

    fn hex(&mut self, n: usize) -> Result<u32, ParseError> {
        let digits = self
            .text
            .get(self.at..self.at + n)
            .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
        match digits {
            Some(d) => {
                self.at += n;
                Ok(u32::from_str_radix(d, 16).unwrap_or(0))
            }
            None => Err(ParseError::new(
                format!("Expected {n} hexadecimal digits"),
                self.at,
            )),
        }
    }
}

/// A number of JSON.
pub fn is_number(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let s = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - s
    };
    let lead = i;
    let n = digits(&mut i);
    if n == 0 || (n > 1 && b[lead] == b'0') {
        return false;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return false;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

/// A number of JSON5: also hexadecimal, `+1`, `.5`, `5.`, Infinity, NaN.
fn is_number5(s: &str) -> bool {
    if is_number(s) {
        return true;
    }
    let u = s.strip_prefix(['+', '-']).unwrap_or(s);
    if let Some(h) = u.strip_prefix("0x").or_else(|| u.strip_prefix("0X")) {
        return !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if u == "Infinity" || u == "NaN" {
        return true;
    }
    let mut fixed = u.to_string();
    if fixed.starts_with('.') {
        fixed.insert(0, '0');
    }
    // "5." and "5.e3"
    if fixed.ends_with('.') {
        fixed.push('0');
    }
    let fixed = fixed.replace(".e", ".0e").replace(".E", ".0E");
    u != "." && is_number(&fixed)
}

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A number of any format as JSON writes it; None for infinity and NaN.
pub fn plain_number(s: &str) -> Option<String> {
    if is_number(s) {
        return Some(s.into());
    }
    let t: String = s.chars().filter(|c| *c != '_').collect();
    let (sign, u) = match t.strip_prefix('-') {
        Some(u) => ("-", u),
        None => ("", t.strip_prefix('+').unwrap_or(&t)),
    };
    let radix = |p: &str, r: u32| {
        u.strip_prefix(p)
            .and_then(|d| u128::from_str_radix(d, r).ok())
    };
    if let Some(v) = radix("0x", 16)
        .or_else(|| radix("0X", 16))
        .or_else(|| radix("0o", 8))
        .or_else(|| radix("0b", 2))
    {
        return Some(format!("{sign}{v}"));
    }
    let mut fixed = u.to_string();
    if fixed.starts_with('.') {
        fixed.insert(0, '0');
    }
    if fixed.ends_with('.') {
        fixed.push('0');
    }
    let mut fixed = fixed.replace(".e", ".0e").replace(".E", ".0E");
    // leading zeros: YAML's 012 is twelve
    while fixed.len() > 1 && fixed.starts_with('0') && fixed.as_bytes()[1].is_ascii_digit() {
        fixed.remove(0);
    }
    is_number(&fixed).then(|| format!("{sign}{fixed}"))
}

/// Writes a value; `unit` empty means on one line.
pub fn write(data: &Data, unit: &str, indent: &str, eol: &str, out: &mut String) {
    match data {
        Data::Null => out.push_str("null"),
        Data::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Data::Number(n) => match plain_number(n) {
            Some(n) => out.push_str(&n),
            None => out.push_str(&quote(n)),
        },
        Data::String(s) | Data::Date(s) => out.push_str(&quote(s)),
        Data::Array(a) => {
            let deeper = format!("{indent}{unit}");
            write_list('[', ']', a.len(), unit, indent, eol, out, |i, out| {
                write(&a[i], unit, &deeper, eol, out);
            });
        }
        Data::Object(o) => {
            let deeper = format!("{indent}{unit}");
            write_list('{', '}', o.len(), unit, indent, eol, out, |i, out| {
                out.push_str(&quote(&o[i].0));
                out.push_str(": ");
                write(&o[i].1, unit, &deeper, eol, out);
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_list(
    open: char,
    close: char,
    n: usize,
    unit: &str,
    indent: &str,
    eol: &str,
    out: &mut String,
    mut item: impl FnMut(usize, &mut String),
) {
    out.push(open);
    for i in 0..n {
        if i > 0 {
            out.push(',');
        }
        if !unit.is_empty() {
            out.push_str(eol);
            out.push_str(indent);
            out.push_str(unit);
        } else if i > 0 {
            out.push(' ');
        }
        item(i, out);
    }
    if n > 0 && !unit.is_empty() {
        out.push_str(eol);
        out.push_str(indent);
    }
    out.push(close);
}

/// The document laid out anew, comments kept.
pub fn format(text: &str, tree: &Tree, unit: &str) -> String {
    let mut f = Formatter {
        text,
        tree,
        unit,
        eol: crate::gaps::eol(text),
        out: String::with_capacity(text.len() * 2),
    };
    let roots = match tree.node(tree.root).kind {
        Kind::Stream => tree.node(tree.root).children.clone(),
        _ => vec![tree.root],
    };
    if roots.len() > 1 {
        // JSON Lines stay one value to a line
        return minify(text, tree) + f.eol;
    }
    let root = tree.node(tree.root).entry.clone();
    for c in crate::gaps::comments_in(&tree.comments, &(0..root.start)) {
        f.comment(&c);
        f.out.push_str(f.eol);
    }
    f.value(tree.root, "");
    for c in crate::gaps::comments_in(&tree.comments, &(root.end..text.len())) {
        f.out.push_str(f.eol);
        f.comment(&c);
    }
    f.out.push_str(f.eol);
    f.out
}

struct Formatter<'a> {
    text: &'a str,
    tree: &'a Tree,
    unit: &'a str,
    eol: &'static str,
    out: String,
}

impl Formatter<'_> {
    fn comment(&mut self, c: &Range<usize>) {
        self.out.push_str(self.text[c.clone()].trim_end());
    }

    fn value(&mut self, id: Id, indent: &str) {
        let (text, tree) = (self.text, self.tree);
        let node = tree.node(id);
        if !matches!(node.kind, Kind::Object | Kind::Array) {
            self.out.push_str(&text[node.span.clone()]);
            return;
        }
        let (open, close) = if node.kind == Kind::Object {
            ('{', '}')
        } else {
            ('[', ']')
        };
        let inside = node.span.start + 1..node.span.end - 1;
        // the comments of each child: those above it, and those after it on
        // its line
        let mut lead: Vec<Vec<Range<usize>>> = Vec::new();
        let mut trail: Vec<Vec<Range<usize>>> = Vec::new();
        let mut blank = Vec::new();
        let mut at = inside.start;
        let mut opening = Vec::new();
        for (i, c) in node.children.iter().enumerate() {
            let e = &tree.node(*c).entry;
            let mut own = Vec::new();
            for k in crate::gaps::comments_in(&tree.comments, &(at..e.start)) {
                if !text[at..k.start].contains('\n') {
                    if i == 0 {
                        opening.push(k);
                    } else {
                        trail[i - 1].push(k);
                    }
                } else {
                    own.push(k);
                }
            }
            blank.push(i > 0 && !tree.comments.is_empty() && has_blank_line(&text[at..e.start]));
            // between the key and the value
            if let Some(k) = tree.node(*c).keys.first() {
                own.extend(crate::gaps::comments_in(
                    &tree.comments,
                    &(k.end..tree.node(*c).span.start),
                ));
            }
            lead.push(own);
            trail.push(Vec::new());
            at = e.end;
        }
        let mut last = Vec::new();
        for k in crate::gaps::comments_in(&tree.comments, &(at..inside.end)) {
            match trail.last_mut() {
                Some(t) if !text[at..k.start].contains('\n') => t.push(k),
                _ => last.push(k),
            }
        }
        self.out.push(open);
        for k in &opening {
            self.out.push(' ');
            self.comment(k);
        }
        if node.children.is_empty() && last.is_empty() && opening.is_empty() {
            self.out.push(close);
            return;
        }
        let deeper = format!("{indent}{}", self.unit);
        let children = &node.children;
        for (i, c) in children.iter().enumerate() {
            self.out.push_str(self.eol);
            if blank[i] {
                self.out.push_str(self.eol);
            }
            for k in &lead[i] {
                self.out.push_str(&deeper);
                self.comment(k);
                self.out.push_str(self.eol);
            }
            self.out.push_str(&deeper);
            if let Some(k) = tree.node(*c).keys.first() {
                self.out.push_str(&text[k.clone()]);
                self.out.push_str(": ");
            }
            self.value(*c, &deeper);
            if i + 1 < children.len() {
                self.out.push(',');
            }
            for k in &trail[i] {
                self.out.push(' ');
                self.comment(k);
            }
        }
        for k in &last {
            self.out.push_str(self.eol);
            self.out.push_str(&deeper);
            self.comment(k);
        }
        self.out.push_str(self.eol);
        self.out.push_str(indent);
        self.out.push(close);
    }
}

pub fn has_blank_line(gap: &str) -> bool {
    let mut lines = gap.split('\n');
    lines.next();
    let n = lines.clone().count();
    lines.take(n.saturating_sub(1)).any(|l| l.trim().is_empty())
}

/// Without comments and white space.
pub fn minify(text: &str, tree: &Tree) -> String {
    fn go(text: &str, tree: &Tree, id: Id, out: &mut String) {
        let n = tree.node(id);
        let (open, close) = match n.kind {
            Kind::Object => ('{', '}'),
            Kind::Array => ('[', ']'),
            _ => {
                out.push_str(&text[n.span.clone()]);
                return;
            }
        };
        out.push(open);
        for (i, c) in n.children.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if let Some(k) = tree.node(*c).keys.first() {
                out.push_str(&text[k.clone()]);
                out.push(':');
            }
            go(text, tree, *c, out);
        }
        out.push(close);
    }
    let mut out = String::with_capacity(text.len());
    let root = tree.node(tree.root);
    if root.kind == Kind::Stream {
        for (i, c) in root.children.iter().enumerate() {
            if i > 0 {
                out.push_str(crate::gaps::eol(text));
            }
            go(text, tree, *c, &mut out);
        }
    } else {
        go(text, tree, tree.root, &mut out);
    }
    out
}
