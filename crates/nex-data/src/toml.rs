//! TOML 1.0, with every key and value in its place, and what tables a
//! header or a dotted key makes.

use crate::tree::*;
use std::collections::HashMap;
use std::ops::Range;

/// How a table or list came to be: what may still be added to it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Made {
    /// `[a.b]` makes `a`.
    Implicit,
    /// Its own `[header]`.
    Header,
    /// `a.b = 1` makes `a`, in the section of this number.
    Dotted(usize),
    /// `[[header]]`
    Tables,
    /// A value: closed.
    Value,
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    tree: Tree,
    made: Vec<Made>,
    index: HashMap<(Id, String), Id>,
}

pub fn parse(text: &str) -> Result<Tree, ParseError> {
    let mut p = Parser {
        text,
        at: 0,
        tree: Tree::new(Format::Toml),
        made: Vec::new(),
        index: HashMap::new(),
    };
    let root = p.add(None, Node::new(Kind::Object, 0..text.len()), Made::Header);
    p.tree.sections.push(Section {
        node: root,
        header: 0..0,
        range: 0..text.len(),
        array: false,
        path: Vec::new(),
    });
    if text.starts_with('\u{FEFF}') {
        p.at = 3;
    }
    loop {
        p.blank_lines()?;
        match p.peek() {
            None => break,
            Some('[') => p.header()?,
            Some(_) => p.statement()?,
        }
        p.space();
        p.comment()?;
        if !p.line_break() && p.at < text.len() {
            return Err(ParseError::new(
                format!("Unexpected {} after the value", p.shown()),
                p.at,
            ));
        }
    }
    // a section starts with the comment lines right above its header
    let floor = p.tree.statements.iter().map(|s| s.range.end);
    let floors: Vec<usize> = floor.collect();
    for i in 1..p.tree.sections.len() {
        let h = p.tree.sections[i].header.clone();
        let before = floors.partition_point(|e| *e <= h.start);
        let f = before.checked_sub(1).map_or(0, |i| floors[i]);
        let start = crate::gaps::lead_start(text, h.start, f, &p.tree.comments);
        let start = start.max(p.tree.sections[i - 1].header.end);
        p.tree.sections[i - 1].range.end = start;
        p.tree.sections[i].range = start..text.len();
    }
    Ok(p.tree)
}

impl Parser<'_> {
    fn add(&mut self, parent: Option<Id>, node: Node, made: Made) -> Id {
        self.made.push(made);
        self.tree.add(parent, node)
    }

    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn shown(&self) -> String {
        match self.peek() {
            None => "end of the document".into(),
            Some('\n' | '\r') => "end of the line".into(),
            Some(c) => format!("'{c}'"),
        }
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
    }

    fn line_break(&mut self) -> bool {
        let rest = &self.text[self.at..];
        let n = if rest.starts_with("\r\n") {
            2
        } else {
            usize::from(rest.starts_with('\n'))
        };
        self.at += n;
        n > 0
    }

    fn comment(&mut self) -> Result<(), ParseError> {
        if self.peek() == Some('#') {
            let end = crate::gaps::line_end(self.text, self.at);
            let bad = self.text[self.at..end].find(|c: char| (c.is_ascii_control()) && c != '\t');
            if let Some(i) = bad {
                return Err(ParseError::new(
                    "A control character in the comment",
                    self.at + i,
                ));
            }
            self.tree.comments.push(self.at..end);
            self.at = end;
        }
        Ok(())
    }

    fn blank_lines(&mut self) -> Result<(), ParseError> {
        loop {
            self.space();
            self.comment()?;
            if !self.line_break() {
                return Ok(());
            }
        }
    }

    /// `a."b".c`: each part and where it is.
    fn key(&mut self) -> Result<Vec<(String, Range<usize>)>, ParseError> {
        let mut out = Vec::new();
        loop {
            self.space();
            let start = self.at;
            let part = match self.peek() {
                Some('"') => self.basic(false)?,
                Some('\'') => self.literal(false)?,
                _ => {
                    let rest = &self.text[self.at..];
                    let n = rest
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                        .unwrap_or(rest.len());
                    if n == 0 {
                        return Err(ParseError::new(
                            format!("Expected a key, found {}", self.shown()),
                            self.at,
                        ));
                    }
                    self.at += n;
                    rest[..n].to_string()
                }
            };
            out.push((part, start..self.at));
            if out.len() > crate::MAX_DEPTH {
                return Err(ParseError::new("Nested too deeply", start));
            }
            let end = self.at;
            self.space();
            if self.peek() != Some('.') {
                self.at = end;
                return Ok(out);
            }
            self.at += 1;
        }
    }

    fn child(&self, parent: Id, key: &str) -> Option<Id> {
        self.index.get(&(parent, key.to_string())).copied()
    }

    /// A new entry of `parent`.
    fn insert(&mut self, parent: Id, key: &(String, Range<usize>), kind: Kind, made: Made) -> Id {
        let mut n = Node::new(kind, key.1.clone());
        n.key = Some(key.0.clone());
        n.keys = vec![key.1.clone()];
        let id = self.add(Some(parent), n, made);
        self.index.insert((parent, key.0.clone()), id);
        id
    }

    fn header(&mut self) -> Result<(), ParseError> {
        let start = self.at;
        let array = self.text[self.at..].starts_with("[[");
        self.at += if array { 2 } else { 1 };
        let key = self.key()?;
        self.space();
        let close = if array { "]]" } else { "]" };
        if !self.text[self.at..].starts_with(close) {
            return Err(ParseError::new(
                format!("Expected '{close}', found {}", self.shown()),
                self.at,
            ));
        }
        self.at += close.len();
        let range = start..self.at;
        let twice = |k: &(String, Range<usize>)| {
            Err(ParseError::new(
                format!("'{}' is defined already", k.0),
                k.1.start,
            ))
        };
        let mut at = self.tree.root;
        let (last, above) = key.split_last().expect("a key has a part");
        for k in above {
            at = match self.child(at, &k.0) {
                None => self.insert(at, k, Kind::Object, Made::Implicit),
                Some(c) => {
                    self.tree.nodes[c].keys.push(k.1.clone());
                    match self.made[c] {
                        Made::Tables => *self.tree.nodes[c].children.last().expect("a table"),
                        Made::Value => return twice(k),
                        _ => c,
                    }
                }
            };
        }
        let node = if array {
            let list = match self.child(at, &last.0) {
                None => self.insert(at, last, Kind::Array, Made::Tables),
                Some(c) if self.made[c] == Made::Tables => {
                    self.tree.nodes[c].keys.push(last.1.clone());
                    c
                }
                Some(_) => return twice(last),
            };
            self.add(
                Some(list),
                Node::new(Kind::Object, range.clone()),
                Made::Header,
            )
        } else {
            match self.child(at, &last.0) {
                None => {
                    let id = self.insert(at, last, Kind::Object, Made::Header);
                    self.tree.nodes[id].entry = range.clone();
                    id
                }
                Some(c) if self.made[c] == Made::Implicit => {
                    self.made[c] = Made::Header;
                    let n = &mut self.tree.nodes[c];
                    n.keys.push(last.1.clone());
                    n.entry = range.clone();
                    c
                }
                Some(_) => return twice(last),
            }
        };
        self.tree.sections.push(Section {
            node,
            header: range.clone(),
            range,
            array,
            path: key.into_iter().map(|k| k.0).collect(),
        });
        Ok(())
    }

    fn statement(&mut self) -> Result<(), ParseError> {
        let section = self.tree.sections.len() - 1;
        let table = self.tree.sections[section].node;
        let start = self.at;
        let (node, key) = self.assignment(table, Made::Dotted(section), 0)?;
        self.tree.statements.push(Statement {
            section,
            node,
            range: start..self.at,
            key,
        });
        Ok(())
    }

    /// `key = value` into `table`.
    fn assignment(
        &mut self,
        table: Id,
        dotted: Made,
        depth: usize,
    ) -> Result<(Id, Range<usize>), ParseError> {
        let start = self.at;
        let key = self.key()?;
        let written = key[0].1.start..key[key.len() - 1].1.end;
        self.space();
        if self.peek() != Some('=') {
            return Err(ParseError::new(
                format!("Expected '=' after the key, found {}", self.shown()),
                self.at,
            ));
        }
        self.at += 1;
        self.space();
        let twice = |k: &(String, Range<usize>)| {
            Err(ParseError::new(
                format!("'{}' is defined already", k.0),
                k.1.start,
            ))
        };
        let mut at = table;
        let (last, above) = key.split_last().expect("a key has a part");
        for k in above {
            at = match self.child(at, &k.0) {
                None => self.insert(at, k, Kind::Object, dotted),
                Some(c) if self.made[c] == dotted => {
                    self.tree.nodes[c].keys.push(k.1.clone());
                    c
                }
                Some(_) => return twice(k),
            };
        }
        if self.child(at, &last.0).is_some() {
            return twice(last);
        }
        let id = self.value(Some(at), depth)?;
        self.index.insert((at, last.0.clone()), id);
        let end = self.at;
        let n = &mut self.tree.nodes[id];
        n.key = Some(last.0.clone());
        n.keys = vec![last.1.clone()];
        n.entry = start..end;
        // the tables of a dotted key reach to its last value
        let mut up = at;
        while up != table {
            let n = &mut self.tree.nodes[up];
            n.entry.start = n.entry.start.min(start);
            n.entry.end = end;
            up = n.parent.unwrap_or(table);
        }
        Ok((id, written))
    }

    fn value(&mut self, parent: Option<Id>, depth: usize) -> Result<Id, ParseError> {
        if depth > crate::MAX_DEPTH {
            return Err(ParseError::new("Nested too deeply", self.at));
        }
        let start = self.at;
        let leaf = |p: &mut Self, kind, value| {
            let mut n = Node::new(kind, start..p.at);
            n.value = value;
            Ok(p.add(parent, n, Made::Value))
        };
        match self.peek() {
            Some('"') => {
                let s = self.basic(true)?;
                leaf(self, Kind::String, s)
            }
            Some('\'') => {
                let s = self.literal(true)?;
                leaf(self, Kind::String, s)
            }
            Some('[') => {
                self.at += 1;
                let mut n = Node::new(Kind::Array, start..start);
                n.flow = true;
                let id = self.add(parent, n, Made::Value);
                loop {
                    self.blank_lines()?;
                    if self.peek() == Some(']') {
                        break;
                    }
                    self.value(Some(id), depth + 1)?;
                    self.blank_lines()?;
                    match self.peek() {
                        Some(',') => self.at += 1,
                        Some(']') => break,
                        _ => {
                            return Err(ParseError::new(
                                format!("Expected ',' or ']', found {}", self.shown()),
                                self.at,
                            ))
                        }
                    }
                }
                self.close(id);
                Ok(id)
            }
            Some('{') => {
                self.at += 1;
                let mut n = Node::new(Kind::Object, start..start);
                n.flow = true;
                let id = self.add(parent, n, Made::Value);
                // TOML 1.1 allows line breaks and a last comma here
                self.blank_lines()?;
                while self.peek() != Some('}') {
                    // a dotted key in here is of no section
                    self.assignment(id, Made::Dotted(usize::MAX - id), depth + 1)?;
                    self.blank_lines()?;
                    match self.peek() {
                        Some(',') => {
                            self.at += 1;
                            self.blank_lines()?;
                        }
                        Some('}') => {}
                        _ => {
                            return Err(ParseError::new(
                                format!("Expected ',' or '}}', found {}", self.shown()),
                                self.at,
                            ))
                        }
                    }
                }
                self.close(id);
                Ok(id)
            }
            _ => {
                let rest = &self.text[self.at..];
                let is_word = |c: char| c.is_ascii_alphanumeric() || "+-_.:".contains(c);
                let mut n = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
                // a date and a time with a space between them
                if n == 10 && is_date(&rest[..10]) {
                    let t = &rest[10..];
                    if t.starts_with(' ') && t[1..].starts_with(|c: char| c.is_ascii_digit()) {
                        n += 1 + t[1..].find(|c| !is_word(c)).unwrap_or(t.len() - 1);
                    }
                }
                let word = &rest[..n];
                let kind = match word {
                    "true" | "false" => Kind::Bool,
                    w if is_number(w) => Kind::Number,
                    w if is_moment(w) => Kind::Date,
                    "" => {
                        return Err(ParseError::new(
                            format!("Expected a value, found {}", self.shown()),
                            start,
                        ))
                    }
                    w => {
                        return Err(ParseError::new(
                            format!("'{w}' is not a value: a text needs quotes"),
                            start,
                        ))
                    }
                };
                let word = word.to_string();
                self.at += n;
                leaf(self, kind, word)
            }
        }
    }

    fn close(&mut self, id: Id) {
        self.at += 1;
        let n = &mut self.tree.nodes[id];
        n.span.end = self.at;
        n.entry.end = self.at;
    }

    fn literal(&mut self, multi: bool) -> Result<String, ParseError> {
        let start = self.at;
        let rest = &self.text[self.at..];
        if multi && rest.starts_with("'''") {
            let body = &rest[3..];
            let Some(mut n) = body.find("'''") else {
                return Err(ParseError::new("The text is not closed", start));
            };
            // up to two quotes may stand before the closing ones
            for _ in 0..2 {
                n += usize::from(body[n + 3..].starts_with('\''));
            }
            self.at += 3 + n + 3;
            let s = &body[..n];
            check_text(s, true, start + 3)?;
            let s = s
                .strip_prefix("\r\n")
                .or_else(|| s.strip_prefix('\n'))
                .unwrap_or(s);
            return Ok(s.to_string());
        }
        let n = rest[1..]
            .find(['\'', '\n'])
            .filter(|n| rest[1 + n..].starts_with('\''))
            .ok_or_else(|| ParseError::new("The text is not closed", start))?;
        self.at += n + 2;
        check_text(&rest[1..1 + n], false, start + 1)?;
        Ok(rest[1..1 + n].to_string())
    }

    fn basic(&mut self, multi: bool) -> Result<String, ParseError> {
        let start = self.at;
        let multi = multi && self.text[self.at..].starts_with("\"\"\"");
        self.at += if multi { 3 } else { 1 };
        if multi {
            self.line_break();
        }
        let mut out = String::new();
        loop {
            let rest = &self.text[self.at..];
            let open = || ParseError::new("The text is not closed", start);
            let n = rest
                .find(|c: char| c == '"' || c == '\\' || (!multi && c == '\n'))
                .ok_or_else(open)?;
            check_text(&rest[..n], multi, self.at)?;
            out.push_str(&rest[..n]);
            self.at += n;
            let rest = &self.text[self.at..];
            if rest.starts_with('\n') {
                return Err(open());
            }
            if rest.starts_with('"') {
                if !multi {
                    self.at += 1;
                    return Ok(out);
                }
                let quotes = rest.bytes().take_while(|b| *b == b'"').count();
                if quotes >= 3 {
                    let extra = quotes - 3;
                    if extra > 2 {
                        return Err(ParseError::new("Too many quotes", self.at));
                    }
                    out.push_str(&"\"\""[..extra]);
                    self.at += quotes;
                    return Ok(out);
                }
                out.push_str(&rest[..quotes]);
                self.at += quotes;
                continue;
            }
            // an escape
            let at = self.at;
            self.at += 1;
            let c = self.peek().ok_or_else(open)?;
            if multi && matches!(c, ' ' | '\t' | '\r' | '\n') {
                // a line continued: only white space may follow
                self.space();
                if !self.line_break() {
                    return Err(ParseError::new("A lone '\\'", at));
                }
                loop {
                    self.space();
                    if !self.line_break() {
                        break;
                    }
                }
                continue;
            }
            self.at += c.len_utf8();
            let digits = match c {
                'x' => 2,
                'u' => 4,
                'U' => 8,
                _ => 0,
            };
            if digits > 0 {
                let v = self
                    .text
                    .get(self.at..self.at + digits)
                    .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))
                    .and_then(|d| u32::from_str_radix(d, 16).ok())
                    .and_then(char::from_u32)
                    .ok_or_else(|| ParseError::new("Not a character", at))?;
                self.at += digits;
                out.push(v);
                continue;
            }
            out.push(match c {
                'b' => '\u{8}',
                't' => '\t',
                'n' => '\n',
                'f' => '\u{C}',
                'r' => '\r',
                'e' => '\u{1B}',
                '"' | '\\' => c,
                c => {
                    return Err(ParseError::new(
                        format!("'\\{c}' is not an escape of TOML"),
                        at,
                    ))
                }
            });
        }
    }
}

fn check_text(s: &str, multi: bool, at: usize) -> Result<(), ParseError> {
    let b = s.as_bytes();
    for (i, c) in b.iter().enumerate() {
        let ok = match c {
            b'\t' => true,
            b'\n' => multi,
            b'\r' => multi && b.get(i + 1) == Some(&b'\n'),
            c => !c.is_ascii_control(),
        };
        if !ok {
            return Err(ParseError::new("A control character in the text", at + i));
        }
    }
    Ok(())
}

/// Digits, with single `_` between them.
fn digits(s: &str, ok: impl Fn(u8) -> bool) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.iter().enumerate().all(|(i, c)| {
            if *c == b'_' {
                i > 0 && i + 1 < b.len() && b[i - 1] != b'_' && b[i + 1] != b'_'
            } else {
                ok(*c)
            }
        })
}

pub fn is_number(s: &str) -> bool {
    let u = s.strip_prefix(['+', '-']).unwrap_or(s);
    if u == "inf" || u == "nan" {
        return true;
    }
    if u.len() == s.len() {
        for (p, r) in [("0x", 16u32), ("0o", 8), ("0b", 2)] {
            if let Some(d) = u.strip_prefix(p) {
                return digits(d, |c| (c as char).is_digit(r));
            }
        }
    }
    let dec = |s: &str| digits(s, |c| c.is_ascii_digit());
    let int = |s: &str| dec(s) && (s.len() == 1 || !s.starts_with('0'));
    let (mantissa, exp) = match u.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (u, None),
    };
    let ok = match mantissa.split_once('.') {
        Some((i, f)) => int(i) && dec(f),
        None => int(mantissa),
    };
    ok && exp.is_none_or(|e| dec(e.strip_prefix(['+', '-']).unwrap_or(e)))
}

fn number_at(s: &str, r: Range<usize>, min: u32, max: u32) -> bool {
    s.get(r)
        .filter(|d| d.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| d.parse::<u32>().ok())
        .is_some_and(|v| (min..=max).contains(&v))
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if !(b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && number_at(s, 0..4, 0, 9999)
        && number_at(s, 5..7, 1, 12)
        && number_at(s, 8..10, 1, 31))
    {
        return false;
    }
    let n = |r: Range<usize>| s[r].parse::<u32>().unwrap_or(0);
    let (y, m, d) = (n(0..4), n(5..7), n(8..10));
    let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let last = match m {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    d <= last
}

fn is_time(s: &str) -> bool {
    let b = s.as_bytes();
    if !(b.len() >= 5 && b[2] == b':' && number_at(s, 0..2, 0, 23) && number_at(s, 3..5, 0, 59)) {
        return false;
    }
    if b.len() == 5 {
        // TOML 1.1: seconds may be left out
        return true;
    }
    b[5] == b':'
        && number_at(s, 6..8, 0, 60)
        && (b.len() == 8 || (b[8] == b'.' && b.len() > 9 && b[9..].iter().all(u8::is_ascii_digit)))
}

fn is_moment(s: &str) -> bool {
    if !s.is_ascii() {
        return false;
    }
    if is_date(s) || is_time(s) {
        return true;
    }
    if s.len() < 16 || !is_date(&s[..10]) || !matches!(s.as_bytes()[10], b'T' | b't' | b' ') {
        return false;
    }
    let t = &s[11..];
    if let Some(t) = t.strip_suffix(['Z', 'z']) {
        return is_time(t);
    }
    if let Some(i) = t.rfind(['+', '-']) {
        let o = &t[i + 1..];
        return is_time(&t[..i])
            && o.len() == 5
            && o.as_bytes()[2] == b':'
            && number_at(o, 0..2, 0, 23)
            && number_at(o, 3..5, 0, 59);
    }
    is_time(t)
}

pub fn key(k: &str) -> String {
    let bare = !k.is_empty()
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if bare {
        k.to_string()
    } else {
        quote(k)
    }
}

pub fn quote(s: &str) -> String {
    // JSON's escapes are TOML's too
    crate::json::quote(s)
}

/// A number as TOML writes it; None when it holds none of the size.
pub fn plain_number(s: &str) -> Option<String> {
    let int_fits =
        |s: &str| s.contains(['.', 'e', 'E', 'n']) || s.replace('_', "").parse::<i64>().is_ok();
    if is_number(s) && !s.contains(['x', 'o', 'b']) {
        return int_fits(s).then(|| s.to_string());
    }
    let u = s.strip_prefix(['+', '-']).unwrap_or(s);
    let sign = if s.starts_with('-') { "-" } else { "" };
    match u.to_ascii_lowercase().as_str() {
        ".inf" | "infinity" => return Some(format!("{sign}inf")),
        ".nan" | "nan" => return Some("nan".into()),
        _ => {}
    }
    crate::json::plain_number(s).filter(|n| is_number(n) && int_fits(n))
}

/// A value on one line. Nulls have no place in TOML: they are left out of
/// tables, and an empty text in lists; `lost` counts them.
pub fn write_inline(data: &Data, out: &mut String, lost: &mut Lost) {
    match data {
        Data::Null => {
            lost.nulls += 1;
            out.push_str("\"\"");
        }
        Data::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Data::Number(n) => match plain_number(n) {
            Some(n) => out.push_str(&n),
            None => {
                lost.numbers += 1;
                out.push_str(&quote(n));
            }
        },
        Data::Date(d) => out.push_str(d),
        Data::String(s) => out.push_str(&quote(s)),
        Data::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_inline(v, out, lost);
            }
            out.push(']');
        }
        Data::Object(o) => {
            let mut first = true;
            out.push('{');
            for (k, v) in o {
                if *v == Data::Null {
                    lost.nulls += 1;
                    continue;
                }
                out.push_str(if first { " " } else { ", " });
                first = false;
                out.push_str(&key(k));
                out.push_str(" = ");
                write_inline(v, out, lost);
            }
            out.push_str(if first { "}" } else { " }" });
        }
    }
}

/// What TOML could not hold.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Lost {
    pub nulls: usize,
    /// Numbers beyond 64 bits, written as text.
    pub numbers: usize,
}

fn is_tables(v: &Data) -> bool {
    matches!(v, Data::Array(a) if !a.is_empty() && a.iter().all(|i| matches!(i, Data::Object(_))))
}

pub fn write_table(
    table: &[(String, Data)],
    path: &str,
    eol: &str,
    out: &mut String,
    lost: &mut Lost,
) {
    let is_table = |v: &Data| matches!(v, Data::Object(_)) || is_tables(v);
    for (k, v) in table.iter().filter(|(_, v)| !is_table(v)) {
        if *v == Data::Null {
            lost.nulls += 1;
            continue;
        }
        out.push_str(&key(k));
        out.push_str(" = ");
        write_inline(v, out, lost);
        out.push_str(eol);
    }
    for (k, v) in table.iter().filter(|(_, v)| is_table(v)) {
        let path = if path.is_empty() {
            key(k)
        } else {
            format!("{path}.{}", key(k))
        };
        let mut section = |open: &str, close: &str, t: &[(String, Data)], out: &mut String| {
            if !out.is_empty() {
                out.push_str(eol);
            }
            out.push_str(&format!("{open}{path}{close}{eol}"));
            write_table(t, &path, eol, out, lost);
        };
        match v {
            Data::Object(t) => {
                // a table of nothing but tables needs no header
                if !t.is_empty() && t.iter().all(|(_, v)| is_table(v)) {
                    write_table(t, &path, eol, out, lost);
                } else {
                    section("[", "]", t, out);
                }
            }
            Data::Array(a) => {
                for i in a {
                    if let Data::Object(t) = i {
                        section("[[", "]]", t, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The statements one to a line, with one space around `=`; one blank line
/// at most, and one before a header. Values stay as written.
pub fn format(text: &str, tree: &Tree) -> String {
    let eol = crate::gaps::eol(text);
    let mut out = String::with_capacity(text.len() + 64);
    enum Piece<'a> {
        Header(&'a Section),
        Statement(&'a Statement),
        Comment(Range<usize>),
    }
    let mut pieces: Vec<(usize, Piece)> = Vec::new();
    for s in tree.sections.iter().skip(1) {
        pieces.push((s.header.start, Piece::Header(s)));
    }
    for s in &tree.statements {
        pieces.push((s.range.start, Piece::Statement(s)));
    }
    for c in &tree.comments {
        // comments inside of a list stay with it
        let i = tree.statements.partition_point(|s| s.range.end <= c.start);
        let inside = tree
            .statements
            .get(i)
            .is_some_and(|s| s.range.start < c.start);
        if !inside {
            pieces.push((c.start, Piece::Comment(c.clone())));
        }
    }
    pieces.sort_by_key(|p| p.0);
    let mut end = 0;
    let mut header_follows = vec![false; pieces.len()];
    for i in (0..pieces.len()).rev() {
        // the comments right above a header go with it
        header_follows[i] = match pieces[i].1 {
            Piece::Header(_) => true,
            Piece::Comment(ref c) => pieces.get(i + 1).is_some_and(|n| {
                header_follows[i + 1] && !crate::json::has_blank_line(&text[c.end..n.0])
            }),
            _ => false,
        };
    }
    let mut above_header = false;
    for (i, (start, p)) in pieces.iter().enumerate() {
        let gap = &text[end..*start];
        let same_line = i > 0 && !gap.contains('\n');
        if i > 0 {
            if same_line {
                out.push(' ');
            } else {
                out.push_str(eol);
                let starts_header = header_follows[i] && !above_header;
                if crate::json::has_blank_line(gap) || starts_header {
                    out.push_str(eol);
                }
            }
        }
        above_header = header_follows[i] && matches!(p, Piece::Comment(_));
        match p {
            Piece::Header(s) => {
                let path: Vec<String> = s.path.iter().map(|k| key(k)).collect();
                let (a, b) = if s.array { ("[[", "]]") } else { ("[", "]") };
                out.push_str(&format!("{a}{}{b}", path.join(".")));
                end = s.header.end;
            }
            Piece::Statement(s) => {
                out.push_str(&text[s.key.clone()]);
                out.push_str(" = ");
                out.push_str(&text[tree.node(s.node).span.clone()]);
                end = s.range.end;
            }
            Piece::Comment(c) => {
                out.push_str(text[c.clone()].trim_end());
                end = c.end;
            }
        }
    }
    if !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Without comments, blank lines and the spaces around `=`.
pub fn minify(text: &str, tree: &Tree) -> String {
    fn value(text: &str, tree: &Tree, id: Id, out: &mut String) {
        let n = tree.node(id);
        match n.kind {
            Kind::Array => {
                out.push('[');
                for (i, c) in n.children.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    value(text, tree, *c, out);
                }
                out.push(']');
            }
            Kind::Object if n.flow => {
                out.push('{');
                for (i, c) in n.children.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    entry(text, tree, *c, String::new(), out);
                }
                out.push('}');
            }
            _ => out.push_str(&text[n.span.clone()]),
        }
    }
    /// An entry of an inline table: a dotted key makes a table without
    /// braces of its own.
    fn entry(text: &str, tree: &Tree, id: Id, prefix: String, out: &mut String) {
        let n = tree.node(id);
        let name = format!("{prefix}{}", key(n.key.as_deref().unwrap_or("")));
        if n.kind == Kind::Object && !n.flow {
            for (i, c) in n.children.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                entry(text, tree, *c, format!("{name}."), out);
            }
        } else {
            out.push_str(&name);
            out.push('=');
            value(text, tree, id, out);
        }
    }
    let eol = crate::gaps::eol(text);
    let mut out = String::with_capacity(text.len());
    for (i, s) in tree.sections.iter().enumerate() {
        if i > 0 {
            let path: Vec<String> = s.path.iter().map(|k| key(k)).collect();
            let (a, b) = if s.array { ("[[", "]]") } else { ("[", "]") };
            out.push_str(&format!("{a}{}{b}{eol}", path.join(".")));
        }
        let from = tree.statements.partition_point(|x| x.section < i);
        for x in tree.statements[from..]
            .iter()
            .take_while(|x| x.section == i)
        {
            out.push_str(&text[x.key.clone()]);
            out.push('=');
            value(text, tree, x.node, &mut out);
            out.push_str(eol);
        }
    }
    out
}
