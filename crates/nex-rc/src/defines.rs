//! `#define` table with lazy constant-expression evaluation.

use crate::lexer::{strip_comments, tokenize, Tok, Token};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Str(String),
}

/// Symbol table built from C headers (`resource.h`, `menuCmdID.h`, ...).
#[derive(Debug, Clone, Default)]
pub struct Defines {
    raw: HashMap<String, Vec<Token>>,
    order: Vec<String>,
}

impl Defines {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads every object-like `#define NAME tokens` of a header.
    /// Conditional directives are ignored: all branches are read and the
    /// first definition of a name wins, which is what the Notepad++ headers
    /// need (`#ifndef IDC_STATIC` guards).
    pub fn load(&mut self, header: &str) {
        let text = strip_comments(header);
        let mut logical = String::new();
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if let Some(stripped) = line.strip_suffix('\\') {
                logical.push_str(stripped);
                logical.push(' ');
                continue;
            }
            logical.push_str(line);
            self.load_line(&logical);
            logical.clear();
        }
    }

    fn load_line(&mut self, line: &str) {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix('#') else {
            return;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix("define") else {
            return;
        };
        if !rest.starts_with(char::is_whitespace) {
            return;
        }
        let rest = rest.trim_start();
        let name_len = rest
            .char_indices()
            .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        let body = &rest[name_len..];
        if name.is_empty() || body.starts_with('(') {
            return; // function-like macro
        }
        if self.raw.contains_key(name) {
            return;
        }
        self.raw.insert(name.to_string(), tokenize(body, 0));
        self.order.push(name.to_string());
    }

    pub fn define_int(&mut self, name: &str, value: i64) {
        if !self.raw.contains_key(name) {
            self.order.push(name.to_string());
        }
        self.raw.insert(
            name.to_string(),
            vec![Token {
                tok: Tok::Num(value),
                line: 0,
            }],
        );
    }

    pub fn contains(&self, name: &str) -> bool {
        self.raw.contains_key(name)
    }

    /// Names in definition order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(|s| s.as_str())
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        self.get_depth(name, 0)
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        match self.get(name) {
            Some(Value::Int(i)) => Some(i),
            _ => None,
        }
    }

    pub fn string(&self, name: &str) -> Option<String> {
        match self.get(name) {
            Some(Value::Str(s)) => Some(s),
            _ => None,
        }
    }

    fn get_depth(&self, name: &str, depth: u32) -> Option<Value> {
        if depth > 32 {
            return None;
        }
        let toks = self.raw.get(name)?;
        if let [Token {
            tok: Tok::Str(s), ..
        }] = toks.as_slice()
        {
            return Some(Value::Str(s.clone()));
        }
        let mut pos = 0;
        let v = self.expr(toks, &mut pos, depth)?;
        (pos == toks.len()).then_some(Value::Int(v))
    }

    /// Evaluates an integer constant expression from a token slice,
    /// advancing `pos`. Supports `| + - * /`, unary `- ~` and parentheses.
    pub fn eval(&self, toks: &[Token], pos: &mut usize) -> Option<i64> {
        self.expr(toks, pos, 0)
    }

    fn expr(&self, t: &[Token], p: &mut usize, d: u32) -> Option<i64> {
        let mut v = self.sum(t, p, d)?;
        while matches!(t.get(*p).map(|x| &x.tok), Some(Tok::Punct('|'))) {
            *p += 1;
            v |= self.sum(t, p, d)?;
        }
        Some(v)
    }

    fn sum(&self, t: &[Token], p: &mut usize, d: u32) -> Option<i64> {
        let mut v = self.product(t, p, d)?;
        loop {
            match t.get(*p).map(|x| &x.tok) {
                Some(Tok::Punct('+')) => {
                    *p += 1;
                    v += self.product(t, p, d)?;
                }
                Some(Tok::Punct('-')) => {
                    *p += 1;
                    v -= self.product(t, p, d)?;
                }
                _ => return Some(v),
            }
        }
    }

    fn product(&self, t: &[Token], p: &mut usize, d: u32) -> Option<i64> {
        let mut v = self.unary(t, p, d)?;
        loop {
            match t.get(*p).map(|x| &x.tok) {
                Some(Tok::Punct('*')) => {
                    *p += 1;
                    v *= self.unary(t, p, d)?;
                }
                Some(Tok::Punct('/')) => {
                    *p += 1;
                    let r = self.unary(t, p, d)?;
                    if r == 0 {
                        return None;
                    }
                    v /= r;
                }
                _ => return Some(v),
            }
        }
    }

    fn unary(&self, t: &[Token], p: &mut usize, d: u32) -> Option<i64> {
        match t.get(*p).map(|x| &x.tok)? {
            Tok::Punct('-') => {
                *p += 1;
                Some(-self.unary(t, p, d)?)
            }
            Tok::Punct('~') => {
                *p += 1;
                Some(!self.unary(t, p, d)?)
            }
            Tok::Punct('(') => {
                *p += 1;
                let v = self.expr(t, p, d)?;
                if !matches!(t.get(*p).map(|x| &x.tok), Some(Tok::Punct(')'))) {
                    return None;
                }
                *p += 1;
                Some(v)
            }
            Tok::Num(n) => {
                *p += 1;
                Some(*n)
            }
            Tok::Ident(name) => match self.get_depth(name, d + 1)? {
                Value::Int(i) => {
                    *p += 1;
                    Some(i)
                }
                Value::Str(_) => None,
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_chained_defines() {
        let mut d = Defines::new();
        d.load(
            "#define IDM 40000\r\n#define IDM_FILE (IDM + 1000)\r\n  #define IDM_FILE_NEW (IDM_FILE + 1) // c\r\n#define V L\"Notepad++ v1\"\n#define F(x) x\n#ifndef IDC_STATIC\n#define IDC_STATIC -1\n#endif\n",
        );
        assert_eq!(d.int("IDM_FILE_NEW"), Some(41001));
        assert_eq!(d.string("V").as_deref(), Some("Notepad++ v1"));
        assert_eq!(d.int("IDC_STATIC"), Some(-1));
        assert!(!d.contains("F"));
    }
}
