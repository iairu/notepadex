//! JSON that keeps what it does not know: the order of the names, and the
//! numbers as JavaScript writes them. Lists of numbers and of points, which
//! a hand-drawn stroke has thousands of, are kept packed.

use crate::geom::{p, P};
use std::fmt::Write;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
    Nums(Vec<f64>),
    Points(Vec<P>),
}

impl From<&str> for J {
    fn from(s: &str) -> J {
        J::Str(s.into())
    }
}
impl From<String> for J {
    fn from(s: String) -> J {
        J::Str(s)
    }
}
impl From<f64> for J {
    fn from(v: f64) -> J {
        J::Num(v)
    }
}
impl From<bool> for J {
    fn from(v: bool) -> J {
        J::Bool(v)
    }
}

pub fn obj<const N: usize>(fields: [(&str, J); N]) -> J {
    J::Obj(fields.map(|(k, v)| (k.to_string(), v)).into())
}

impl J {
    pub fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut J> {
        match self {
            J::Obj(v) => v.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Changes a field, or adds it at the end.
    pub fn set(&mut self, key: &str, value: impl Into<J>) {
        let value = value.into();
        if let Some(v) = self.get_mut(key) {
            *v = value;
        } else if let J::Obj(v) = self {
            v.push((key.into(), value));
        }
    }

    pub fn remove(&mut self, key: &str) {
        if let J::Obj(v) = self {
            v.retain(|(k, _)| k != key);
        }
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(J::Str(s)) => Some(s),
            _ => None,
        }
    }

    /// A finite number.
    pub fn num(&self, key: &str) -> Option<f64> {
        match self.get(key) {
            Some(J::Num(v)) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    pub fn flag(&self, key: &str) -> bool {
        matches!(self.get(key), Some(J::Bool(true)))
    }

    /// A field that is there and not `null`.
    pub fn some(&self, key: &str) -> Option<&J> {
        self.get(key).filter(|v| !matches!(v, J::Null))
    }

    pub fn list(&self, key: &str) -> &[J] {
        match self.get(key) {
            Some(J::Arr(v)) => v,
            _ => &[],
        }
    }

    /// The value as text; `indent` is the depth it stands at, `None` writes
    /// it on one line.
    pub fn write(&self, out: &mut String, indent: Option<usize>) {
        let line = |out: &mut String, depth: usize| {
            out.push('\n');
            for _ in 0..depth {
                out.push_str("  ");
            }
        };
        let inner = indent.map(|d| d + 1);
        match self {
            J::Null => out.push_str("null"),
            J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            J::Num(v) => number(out, *v),
            J::Str(s) => string(out, s),
            J::Arr(v) if v.is_empty() => out.push_str("[]"),
            J::Obj(v) if v.is_empty() => out.push_str("{}"),
            J::Arr(v) => {
                out.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if let Some(d) = inner {
                        line(out, d);
                    }
                    x.write(out, inner);
                }
                if let Some(d) = indent {
                    line(out, d);
                }
                out.push(']');
            }
            J::Obj(v) => {
                out.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if let Some(d) = inner {
                        line(out, d);
                    }
                    string(out, k);
                    out.push_str(if indent.is_some() { ": " } else { ":" });
                    x.write(out, inner);
                }
                if let Some(d) = indent {
                    line(out, d);
                }
                out.push('}');
            }
            J::Nums(v) => {
                out.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if let Some(d) = inner {
                        line(out, d);
                    }
                    number(out, *x);
                }
                if let Some(d) = indent.filter(|_| !v.is_empty()) {
                    line(out, d);
                }
                out.push(']');
            }
            J::Points(v) => {
                out.push('[');
                for (i, q) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if let Some(d) = inner {
                        line(out, d);
                    }
                    J::Nums(vec![q.x, q.y]).write(out, inner);
                }
                if let Some(d) = indent.filter(|_| !v.is_empty()) {
                    line(out, d);
                }
                out.push(']');
            }
        }
    }

    pub fn text(&self, indent: Option<usize>) -> String {
        let mut s = String::new();
        self.write(&mut s, indent);
        s
    }
}

/// A number as `JSON.stringify` writes it.
fn number(out: &mut String, v: f64) {
    let a = v.abs();
    if !v.is_finite() {
        out.push_str("null");
    } else if a != 0.0 && !(1e-6..1e21).contains(&a) {
        let s = format!("{v:e}");
        match s.split_once('e') {
            Some((m, e)) if !e.starts_with('-') => {
                let _ = write!(out, "{m}e+{e}");
            }
            _ => out.push_str(&s),
        }
    } else if v == 0.0 {
        out.push('0');
    } else {
        let _ = write!(out, "{v}");
    }
}

fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub struct Parser<'a> {
    s: &'a [u8],
    text: &'a str,
    pub at: usize,
}

const DEPTH: usize = 200;

impl<'a> Parser<'a> {
    pub fn new(text: &'a str) -> Self {
        Parser {
            s: text.as_bytes(),
            text,
            at: 0,
        }
    }

    fn fail<T>(&self, what: &str) -> Result<T, String> {
        let at = self.at.min(self.s.len());
        let line = self.s[..at].iter().filter(|c| **c == b'\n').count() + 1;
        Err(format!("{what} (line {line})"))
    }

    pub fn space(&mut self) {
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.s.get(self.at) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let hit = self.s.get(self.at) == Some(&c);
        self.at += hit as usize;
        hit
    }

    /// Reads an object field by field: `f` reads each value.
    pub fn fields(
        &mut self,
        mut f: impl FnMut(&mut Self, String) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.eat(b'{') {
            return self.fail("Expected {");
        }
        if self.eat(b'}') {
            return Ok(());
        }
        loop {
            self.space();
            let key = self.string()?;
            if !self.eat(b':') {
                return self.fail("Expected :");
            }
            self.space();
            f(self, key)?;
            if self.eat(b'}') {
                return Ok(());
            }
            if !self.eat(b',') {
                return self.fail("Expected , or }");
            }
        }
    }

    /// Reads a list: `f` reads each value.
    pub fn items(
        &mut self,
        mut f: impl FnMut(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.eat(b'[') {
            return self.fail("Expected [");
        }
        if self.eat(b']') {
            return Ok(());
        }
        loop {
            self.space();
            f(self)?;
            if self.eat(b']') {
                return Ok(());
            }
            if !self.eat(b',') {
                return self.fail("Expected , or ]");
            }
        }
    }

    /// The next value and where it stands.
    pub fn spanned(&mut self) -> Result<(J, Range<usize>), String> {
        self.space();
        let from = self.at;
        let v = self.value(0)?;
        Ok((v, from..self.at))
    }

    /// Passes over a value of a file that has been read before.
    pub fn skip(&mut self) -> Result<(), String> {
        let mut depth = 0usize;
        loop {
            match self.s.get(self.at) {
                None => return self.fail("Expected a value"),
                Some(b'"') => {
                    self.at += 1;
                    loop {
                        match self.s.get(self.at) {
                            None => return self.fail("The string does not end"),
                            Some(b'\\') => self.at += 2,
                            Some(b'"') => break,
                            _ => self.at += 1,
                        }
                    }
                    self.at += 1;
                }
                Some(b'{' | b'[') => {
                    depth += 1;
                    self.at += 1;
                }
                Some(b'}' | b']') => {
                    depth = depth.saturating_sub(1);
                    self.at += 1;
                }
                Some(b',') if depth > 0 => self.at += 1,
                _ => {
                    while !matches!(
                        self.s.get(self.at),
                        None | Some(b',' | b'}' | b']' | b'"' | b'{' | b'[')
                    ) {
                        self.at += 1;
                    }
                }
            }
            if depth == 0 {
                return Ok(());
            }
        }
    }

    pub fn value(&mut self, depth: usize) -> Result<J, String> {
        if depth > DEPTH {
            return self.fail("Too deeply nested");
        }
        self.space();
        match self.s.get(self.at) {
            Some(b'{') => {
                let mut v = Vec::new();
                self.fields(|me, k| {
                    let x = me.value(depth + 1)?;
                    v.push((k, x));
                    Ok(())
                })?;
                Ok(J::Obj(v))
            }
            Some(b'[') => {
                let mut v = Vec::new();
                let mut nums: Vec<f64> = Vec::new();
                let mut points: Vec<P> = Vec::new();
                self.items(|me| {
                    let x = me.value(depth + 1)?;
                    match x {
                        J::Num(n) if v.is_empty() && points.is_empty() => nums.push(n),
                        J::Nums(ref n) if n.len() == 2 && v.is_empty() && nums.is_empty() => {
                            points.push(p(n[0], n[1]))
                        }
                        x => {
                            // mixed after all
                            v.extend(nums.drain(..).map(J::Num));
                            v.extend(points.drain(..).map(|q| J::Nums(vec![q.x, q.y])));
                            v.push(x);
                        }
                    }
                    Ok(())
                })?;
                Ok(if !nums.is_empty() {
                    J::Nums(nums)
                } else if !points.is_empty() {
                    J::Points(points)
                } else {
                    J::Arr(v)
                })
            }
            Some(b'"') => Ok(J::Str(self.string()?)),
            Some(b't') if self.s[self.at..].starts_with(b"true") => {
                self.at += 4;
                Ok(J::Bool(true))
            }
            Some(b'f') if self.s[self.at..].starts_with(b"false") => {
                self.at += 5;
                Ok(J::Bool(false))
            }
            Some(b'n') if self.s[self.at..].starts_with(b"null") => {
                self.at += 4;
                Ok(J::Null)
            }
            Some(b'-' | b'0'..=b'9') => {
                let from = self.at;
                while let Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') = self.s.get(self.at)
                {
                    self.at += 1;
                }
                match self.text[from..self.at].parse() {
                    Ok(v) => Ok(J::Num(v)),
                    Err(_) => self.fail("Not a number"),
                }
            }
            _ => self.fail("Expected a value"),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        if self.s.get(self.at) != Some(&b'"') {
            return self.fail("Expected a string");
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            let from = self.at;
            while !matches!(self.s.get(self.at), None | Some(b'"' | b'\\')) {
                self.at += 1;
            }
            out.push_str(&self.text[from..self.at]);
            match self.s.get(self.at) {
                None => return self.fail("The string does not end"),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                _ => {}
            }
            let c = self.s.get(self.at + 1).copied();
            self.at += 2;
            out.push(match c {
                Some(b'n') => '\n',
                Some(b't') => '\t',
                Some(b'r') => '\r',
                Some(b'b') => '\u{8}',
                Some(b'f') => '\u{c}',
                Some(c @ (b'"' | b'\\' | b'/')) => c as char,
                Some(b'u') => {
                    let mut hi = self.hex()?;
                    if (0xd800..0xdc00).contains(&hi)
                        && self.s.get(self.at..self.at + 2) == Some(b"\\u")
                    {
                        self.at += 2;
                        let lo = self.hex()?;
                        if (0xdc00..0xe000).contains(&lo) {
                            hi = 0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00);
                        }
                    }
                    char::from_u32(hi).unwrap_or('\u{fffd}')
                }
                _ => return self.fail("Unknown escape"),
            });
        }
    }

    fn hex(&mut self) -> Result<u32, String> {
        let v = self
            .text
            .get(self.at..self.at + 4)
            .and_then(|h| u32::from_str_radix(h, 16).ok());
        match v {
            Some(v) => {
                self.at += 4;
                Ok(v)
            }
            None => self.fail("Unknown escape"),
        }
    }
}

pub fn parse(text: &str) -> Result<J, String> {
    let mut parser = Parser::new(text);
    let v = parser.value(0)?;
    parser.space();
    if parser.at < text.len() {
        return parser.fail("Text after the end");
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_javascript_writes_it() {
        let s = r#"{"b":1,"a":[0.1,-2.5e-7,1e+21],"p":[[1,2],[3,4.5]],"s":"\"\n\u0001ž😀","o":{},"l":[],"m":[1,[2,3],null,true]}"#;
        assert_eq!(parse(s).unwrap().text(None), s);
        let pretty = parse(r#"{"a":[1],"b":[[1,2]],"c":{"d":[]}}"#)
            .unwrap()
            .text(Some(0));
        assert_eq!(
            pretty,
            "{\n  \"a\": [\n    1\n  ],\n  \"b\": [\n    [\n      1,\n      2\n    ]\n  ],\n  \"c\": {\n    \"d\": []\n  }\n}"
        );
        assert_eq!(parse(r#""\ud83d\ude00""#).unwrap(), J::from("😀"));
    }

    #[test]
    fn wrong_files_only_fail() {
        for s in [
            "",
            "{",
            "[1,",
            "{\"a\"",
            "\"\\u12",
            "\"\\",
            "nul",
            "1 2",
            "-",
            "[}",
            "\"\\u12ž4\"",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
        assert!(parse(&"[".repeat(100_000)).is_err());
    }
}
