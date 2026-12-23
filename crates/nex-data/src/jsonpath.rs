//! JSONPath, as RFC 9535 has it. In the patterns of `match()` and
//! `search()`, `^` and `$` are the start and end of the text, as everyone
//! expects of a regular expression (the RFC has them stand for themselves).

use crate::tree::*;
use std::cmp::Ordering;

#[derive(Debug, Clone)]
enum Selector {
    Name(String),
    Wildcard,
    Index(i64),
    Slice(Option<i64>, Option<i64>, i64),
    Filter(Box<Expr>),
}

#[derive(Debug, Clone)]
struct Segment {
    descendant: bool,
    selectors: Vec<Selector>,
}

#[derive(Debug, Clone)]
struct Query {
    /// `$`, else `@`.
    root: bool,
    segments: Vec<Segment>,
}

impl Query {
    fn singular(&self) -> bool {
        self.segments.iter().all(|s| {
            !s.descendant && matches!(s.selectors[..], [Selector::Name(_)] | [Selector::Index(_)])
        })
    }
}

#[derive(Debug, Clone)]
enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Not(Box<Expr>),
    Exists(Query),
    Compare(Term, &'static str, Term),
    Call(Call),
}

#[derive(Debug, Clone)]
enum Term {
    Literal(Value),
    Query(Query),
    Call(Call),
}

#[derive(Debug, Clone)]
struct Call {
    name: Function,
    args: Vec<Term>,
    /// The pattern of match() and search(), when it is written out.
    regex: Option<Option<fancy_regex::Regex>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Function {
    Length,
    Count,
    Match,
    Search,
    Value,
}

/// A value of a comparison.
#[derive(Debug, Clone)]
enum Value {
    Nothing,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Node(Id),
}

// ----- reading ---------------------------------------------------------------------

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

const MAX_INT: i64 = (1 << 53) - 1;

fn parse(text: &str) -> Result<Query, String> {
    let mut p = Parser {
        text,
        at: 0,
        depth: 0,
    };
    if !p.eat("$") {
        return Err("A JSONPath starts with $".into());
    }
    let q = p.segments(true)?;
    if p.at < text.len() {
        return p.unexpected();
    }
    Ok(q)
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, s: &str) -> bool {
        let ok = self.rest().starts_with(s);
        if ok {
            self.at += s.len();
        }
        ok
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.at += 1;
        }
    }

    fn unexpected<T>(&self) -> Result<T, String> {
        let rest: String = self.text[self.at..].chars().take(20).collect();
        Err(match self.peek() {
            Some(c) => format!("Unexpected '{c}' where the query goes on with: {rest}"),
            None => "The query ends too early".into(),
        })
    }

    fn need(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) {
            Ok(())
        } else {
            self.unexpected()
        }
    }

    fn segments(&mut self, root: bool) -> Result<Query, String> {
        let mut segments = Vec::new();
        loop {
            let before = self.at;
            self.space();
            let descendant = self.eat("..");
            if self.peek() == Some('[') {
                self.at += 1;
                segments.push(Segment {
                    descendant,
                    selectors: self.selectors()?,
                });
            } else if descendant || self.eat(".") {
                let selector = if self.eat("*") {
                    Selector::Wildcard
                } else {
                    Selector::Name(self.name()?)
                };
                segments.push(Segment {
                    descendant,
                    selectors: vec![selector],
                });
            } else {
                self.at = before;
                return Ok(Query { root, segments });
            }
        }
    }

    fn name(&mut self) -> Result<String, String> {
        let first = |c: char| c == '_' || c.is_ascii_alphabetic() || !c.is_ascii();
        if !self.peek().is_some_and(first) {
            return self.unexpected();
        }
        let rest = self.rest();
        let n = rest
            .find(|c: char| !(first(c) || c.is_ascii_digit()))
            .unwrap_or(rest.len());
        let name = rest[..n].to_string();
        self.at += n;
        Ok(name)
    }

    fn selectors(&mut self) -> Result<Vec<Selector>, String> {
        let mut out = Vec::new();
        loop {
            self.space();
            out.push(self.selector()?);
            self.space();
            if self.eat("]") {
                return Ok(out);
            }
            self.need(",")?;
        }
    }

    fn selector(&mut self) -> Result<Selector, String> {
        match self.peek() {
            Some('"' | '\'') => Ok(Selector::Name(self.string()?)),
            Some('*') => {
                self.at += 1;
                Ok(Selector::Wildcard)
            }
            Some('?') => {
                self.at += 1;
                self.space();
                Ok(Selector::Filter(Box::new(self.or()?)))
            }
            Some(c) if c == '-' || c == ':' || c.is_ascii_digit() => {
                let start = self.int()?;
                let back = self.at;
                self.space();
                if !self.eat(":") {
                    self.at = back;
                    return match start {
                        Some(i) => Ok(Selector::Index(i)),
                        None => self.unexpected(),
                    };
                }
                self.space();
                let end = self.int()?;
                let back = self.at;
                self.space();
                let mut step = 1;
                if self.eat(":") {
                    let back = self.at;
                    self.space();
                    match self.int()? {
                        Some(s) => step = s,
                        None => self.at = back,
                    }
                } else {
                    self.at = back;
                }
                Ok(Selector::Slice(start, end, step))
            }
            _ => self.unexpected(),
        }
    }

    fn int(&mut self) -> Result<Option<i64>, String> {
        let rest = self.rest();
        let sign = usize::from(rest.starts_with('-'));
        let digits = rest[sign..].bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return if sign > 0 {
                self.unexpected()
            } else {
                Ok(None)
            };
        }
        let s = &rest[..sign + digits];
        if (digits > 1 && rest[sign..].starts_with('0')) || s == "-0" {
            return Err(format!("{s} is not an index"));
        }
        let v = s
            .parse::<i64>()
            .ok()
            .filter(|v| v.abs() <= MAX_INT)
            .ok_or_else(|| format!("{s} is too large"))?;
        self.at += s.len();
        Ok(Some(v))
    }

    fn string(&mut self) -> Result<String, String> {
        let quote = self.peek().unwrap_or('"');
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err("A text in the query is not closed".into());
            };
            if (c as u32) < 0x20 {
                return self.unexpected();
            }
            self.at += c.len_utf8();
            if c == quote {
                return Ok(out);
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let Some(e) = self.peek() else {
                return self.unexpected();
            };
            out.push(match e {
                'b' => '\u{8}',
                'f' => '\u{C}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '/' | '\\' => e,
                'u' => {
                    self.at += 1;
                    out.push(self.unicode()?);
                    continue;
                }
                e if e == quote => e,
                _ => return self.unexpected(),
            });
            self.at += 1;
        }
    }

    fn unicode(&mut self) -> Result<char, String> {
        let hex = |p: &mut Self| -> Result<u32, String> {
            let d = p
                .text
                .get(p.at..p.at + 4)
                .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
            match d {
                Some(d) => {
                    p.at += 4;
                    Ok(u32::from_str_radix(d, 16).unwrap_or(0))
                }
                None => p.unexpected(),
            }
        };
        let hi = hex(self)?;
        let v = if (0xD800..0xDC00).contains(&hi) {
            self.need("\\u")?;
            let lo = hex(self)?;
            if !(0xDC00..0xE000).contains(&lo) {
                return Err("Half of a character".into());
            }
            0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
        } else {
            hi
        };
        char::from_u32(v).ok_or_else(|| "Half of a character".into())
    }

    fn or(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > 100 {
            return Err("The query is nested too deeply".into());
        }
        let mut all = vec![self.and()?];
        loop {
            let back = self.at;
            self.space();
            if !self.eat("||") {
                self.at = back;
                break;
            }
            self.space();
            all.push(self.and()?);
        }
        self.depth -= 1;
        Ok(if all.len() == 1 {
            all.remove(0)
        } else {
            Expr::Or(all)
        })
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut all = vec![self.basic()?];
        loop {
            let back = self.at;
            self.space();
            if !self.eat("&&") {
                self.at = back;
                break;
            }
            self.space();
            all.push(self.basic()?);
        }
        Ok(if all.len() == 1 {
            all.remove(0)
        } else {
            Expr::And(all)
        })
    }

    fn basic(&mut self) -> Result<Expr, String> {
        let not = self.eat("!");
        if not {
            self.space();
        }
        let wrap = |e: Expr| if not { Expr::Not(Box::new(e)) } else { e };
        if self.eat("(") {
            self.space();
            let e = self.or()?;
            self.space();
            self.need(")")?;
            return Ok(wrap(e));
        }
        let left = self.term()?;
        let back = self.at;
        self.space();
        let op = ["==", "!=", "<=", ">=", "<", ">"]
            .into_iter()
            .find(|o| self.rest().starts_with(o));
        if let (Some(op), false) = (op, not) {
            self.at += op.len();
            self.space();
            let right = self.term()?;
            comparable(&left)?;
            comparable(&right)?;
            return Ok(Expr::Compare(left, op, right));
        }
        self.at = back;
        match left {
            Term::Query(q) => Ok(wrap(Expr::Exists(q))),
            Term::Call(c) if matches!(c.name, Function::Match | Function::Search) => {
                Ok(wrap(Expr::Call(c)))
            }
            Term::Call(_) => Err("The result of this function has to be compared".into()),
            Term::Literal(_) => Err("A value alone is no condition: compare it".into()),
        }
    }

    fn term(&mut self) -> Result<Term, String> {
        match self.peek() {
            Some('$') => {
                self.at += 1;
                Ok(Term::Query(self.segments(true)?))
            }
            Some('@') => {
                self.at += 1;
                Ok(Term::Query(self.segments(false)?))
            }
            Some('"' | '\'') => Ok(Term::Literal(Value::String(self.string()?))),
            Some(c) if c == '-' || c.is_ascii_digit() => {
                let rest = self.rest();
                let n = rest
                    .find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c)))
                    .unwrap_or(rest.len());
                let s = &rest[..n];
                if !crate::json::is_number(s) {
                    return Err(format!("{s} is not a number"));
                }
                let v = s.parse().unwrap_or(f64::NAN);
                self.at += n;
                Ok(Term::Literal(Value::Number(v)))
            }
            Some(c) if c.is_ascii_lowercase() => {
                let rest = self.rest();
                let n = rest
                    .find(|c: char| !(c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit()))
                    .unwrap_or(rest.len());
                let word = rest[..n].to_string();
                let from = self.at;
                self.at += n;
                if self.eat("(") {
                    return Ok(Term::Call(self.call(&word)?));
                }
                Ok(Term::Literal(match word.as_str() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    "null" => Value::Null,
                    _ => {
                        self.at = from;
                        return self.unexpected();
                    }
                }))
            }
            _ => self.unexpected(),
        }
    }

    fn call(&mut self, name: &str) -> Result<Call, String> {
        let f = match name {
            "length" => Function::Length,
            "count" => Function::Count,
            "match" => Function::Match,
            "search" => Function::Search,
            "value" => Function::Value,
            _ => return Err(format!("There is no function {name}()")),
        };
        let mut args = Vec::new();
        self.space();
        if !self.eat(")") {
            loop {
                self.space();
                args.push(self.term()?);
                self.space();
                if self.eat(")") {
                    break;
                }
                self.need(",")?;
            }
        }
        let want = if matches!(f, Function::Match | Function::Search) {
            2
        } else {
            1
        };
        if args.len() != want {
            return Err(format!("{name}() takes {want} of what is in its brackets"));
        }
        for a in &args {
            if matches!(f, Function::Count | Function::Value) {
                if !matches!(a, Term::Query(_)) {
                    return Err(format!("{name}() takes a path"));
                }
            } else {
                comparable(a)?;
            }
        }
        let regex = match (&f, args.get(1)) {
            (Function::Match | Function::Search, Some(Term::Literal(Value::String(p)))) => {
                Some(compile(p, f == Function::Match))
            }
            _ => None,
        };
        Ok(Call {
            name: f,
            args,
            regex,
        })
    }
}

/// Only what has one value can be compared.
fn comparable(t: &Term) -> Result<(), String> {
    match t {
        Term::Query(q) if !q.singular() => {
            Err("Only a path to one value can be compared here".into())
        }
        Term::Call(c) if matches!(c.name, Function::Match | Function::Search) => {
            Err("match() and search() are true or false: they can't be compared".into())
        }
        _ => Ok(()),
    }
}

/// A pattern of RFC 9485 (I-Regexp): `.` does not match line breaks.
fn compile(pattern: &str, whole: bool) -> Option<fancy_regex::Regex> {
    let mut out = String::new();
    let mut class = false;
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.push(c);
                out.extend(chars.next());
            }
            '[' => {
                class = true;
                out.push(c);
            }
            ']' => {
                class = false;
                out.push(c);
            }
            '.' if !class => out.push_str(r"[^\n\r]"),
            c => out.push(c),
        }
    }
    let full = if whole {
        format!(r"\A(?:{out})\z")
    } else {
        out
    };
    fancy_regex::Regex::new(&full).ok()
}

// ----- running ---------------------------------------------------------------------

/// So many results that no one reads them: the rest is left out.
const MAX_RESULTS: usize = 1_000_000;

pub fn run(tree: &Tree, query: &str) -> Result<Vec<Id>, String> {
    let q = parse(query)?;
    let e = Eval {
        tree,
        steps: std::cell::Cell::new(0),
    };
    let out = e.query(&q, tree.root);
    if e.steps.get() > MAX_STEPS {
        return Err("The query takes too long on this document".into());
    }
    Ok(out)
}

const MAX_STEPS: usize = 50_000_000;

struct Eval<'a> {
    tree: &'a Tree,
    /// A filter with `$..` in it looks at everything for everything.
    steps: std::cell::Cell<usize>,
}

impl Eval<'_> {
    fn node(&self, id: Id) -> &Node {
        self.tree.node(self.tree.resolve(id))
    }

    fn query(&self, q: &Query, current: Id) -> Vec<Id> {
        let mut at = vec![if q.root { self.tree.root } else { current }];
        for s in &q.segments {
            let mut next = Vec::new();
            for n in at {
                if s.descendant {
                    self.descend(n, &s.selectors, &mut next, 0);
                } else {
                    self.select(n, &s.selectors, &mut next);
                }
                if next.len() > MAX_RESULTS || self.steps.get() > MAX_STEPS {
                    next.truncate(MAX_RESULTS);
                    break;
                }
            }
            at = next;
        }
        at
    }

    fn descend(&self, id: Id, selectors: &[Selector], out: &mut Vec<Id>, depth: usize) {
        self.select(id, selectors, out);
        if depth > crate::MAX_DEPTH || out.len() > MAX_RESULTS || self.steps.get() > MAX_STEPS {
            return;
        }
        for c in &self.node(id).children {
            self.descend(*c, selectors, out, depth + 1);
        }
    }

    fn select(&self, id: Id, selectors: &[Selector], out: &mut Vec<Id>) {
        let n = self.node(id);
        let list = matches!(n.kind, Kind::Array | Kind::Stream);
        let object = n.kind == Kind::Object;
        self.steps.set(self.steps.get() + 1);
        if !list && !object {
            return;
        }
        let len = n.children.len() as i64;
        for s in selectors {
            match s {
                Selector::Name(k) if object => {
                    out.extend(
                        n.children
                            .iter()
                            .find(|c| self.tree.node(**c).key.as_deref() == Some(k)),
                    );
                }
                Selector::Wildcard => out.extend(&n.children),
                Selector::Index(i) if list => {
                    let i = if *i < 0 { len + i } else { *i };
                    if (0..len).contains(&i) {
                        out.push(n.children[i as usize]);
                    }
                }
                Selector::Slice(a, b, step) if list => {
                    let norm = |i: i64| if i >= 0 { i } else { len + i };
                    if *step > 0 {
                        let lo = norm(a.unwrap_or(0)).clamp(0, len);
                        let hi = norm(b.unwrap_or(len)).clamp(0, len);
                        let mut i = lo;
                        while i < hi {
                            out.push(n.children[i as usize]);
                            i += step;
                        }
                    } else if *step < 0 {
                        let hi = a.map_or(len - 1, norm).clamp(-1, len - 1);
                        let lo = b.map_or(-1, |b| norm(b).clamp(-1, len - 1));
                        let mut i = hi;
                        while i > lo {
                            out.push(n.children[i as usize]);
                            i += step;
                        }
                    }
                }
                Selector::Filter(e) => {
                    for c in &n.children {
                        self.steps.set(self.steps.get() + 1);
                        if self.steps.get() > MAX_STEPS {
                            return;
                        }
                        if self.test(e, *c) {
                            out.push(*c);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn test(&self, e: &Expr, at: Id) -> bool {
        match e {
            Expr::Or(all) => all.iter().any(|e| self.test(e, at)),
            Expr::And(all) => all.iter().all(|e| self.test(e, at)),
            Expr::Not(e) => !self.test(e, at),
            Expr::Exists(q) => !self.query(q, at).is_empty(),
            Expr::Call(c) => matches!(self.call(c, at), Value::Bool(true)),
            Expr::Compare(a, op, b) => {
                let (a, b) = (self.value(a, at), self.value(b, at));
                match *op {
                    "==" => self.equal(&a, &b),
                    "!=" => !self.equal(&a, &b),
                    "<" => self.less(&a, &b),
                    ">" => self.less(&b, &a),
                    "<=" => self.less(&a, &b) || self.equal(&a, &b),
                    _ => self.less(&b, &a) || self.equal(&a, &b),
                }
            }
        }
    }

    fn value(&self, t: &Term, at: Id) -> Value {
        match t {
            Term::Literal(v) => v.clone(),
            Term::Query(q) => match self.query(q, at)[..] {
                [id] => self.plain(id),
                _ => Value::Nothing,
            },
            Term::Call(c) => self.call(c, at),
        }
    }

    fn plain(&self, id: Id) -> Value {
        let n = self.node(id);
        match n.kind {
            Kind::Null => Value::Null,
            Kind::Bool => Value::Bool(n.value == "true"),
            Kind::Number => match crate::json::plain_number(&n.value) {
                Some(v) => Value::Number(v.parse().unwrap_or(f64::NAN)),
                None => Value::String(n.value.clone()),
            },
            Kind::Object | Kind::Array | Kind::Stream => Value::Node(id),
            _ => Value::String(n.value.clone()),
        }
    }

    fn call(&self, c: &Call, at: Id) -> Value {
        let count = |n: usize| Value::Number(n as f64);
        match c.name {
            Function::Count | Function::Value => {
                let Term::Query(q) = &c.args[0] else {
                    return Value::Nothing;
                };
                let found = self.query(q, at);
                match (c.name, &found[..]) {
                    (Function::Count, f) => count(f.len()),
                    (_, [id]) => self.plain(*id),
                    _ => Value::Nothing,
                }
            }
            Function::Length => match self.value(&c.args[0], at) {
                Value::String(s) => count(s.chars().count()),
                Value::Node(id) => count(self.node(id).children.len()),
                _ => Value::Nothing,
            },
            Function::Match | Function::Search => {
                let Value::String(s) = self.value(&c.args[0], at) else {
                    return Value::Bool(false);
                };
                let hit = |r: &Option<fancy_regex::Regex>| {
                    r.as_ref().is_some_and(|r| r.is_match(&s).unwrap_or(false))
                };
                Value::Bool(match &c.regex {
                    Some(r) => hit(r),
                    None => match self.value(&c.args[1], at) {
                        Value::String(p) => hit(&compile(&p, c.name == Function::Match)),
                        _ => false,
                    },
                })
            }
        }
    }

    fn equal(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Nothing, Value::Nothing) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Node(a), Value::Node(b)) => {
                let (x, y) = (self.node(*a), self.node(*b));
                if x.children.len() != y.children.len()
                    || (x.kind == Kind::Object) != (y.kind == Kind::Object)
                {
                    return false;
                }
                self.steps.set(self.steps.get() + x.children.len());
                if x.kind == Kind::Object {
                    x.children.iter().all(|c| {
                        let key = &self.tree.node(*c).key;
                        y.children
                            .iter()
                            .find(|d| self.tree.node(**d).key == *key)
                            .is_some_and(|d| self.equal(&self.plain(*c), &self.plain(*d)))
                    })
                } else {
                    x.children
                        .iter()
                        .zip(&y.children)
                        .all(|(c, d)| self.equal(&self.plain(*c), &self.plain(*d)))
                }
            }
            _ => false,
        }
    }

    fn less(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(a), Value::Number(b)) => a < b,
            (Value::String(a), Value::String(b)) => a.chars().cmp(b.chars()) == Ordering::Less,
            _ => false,
        }
    }
}
