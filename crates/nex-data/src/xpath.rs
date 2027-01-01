//! XPath 1.0. One thing is easier than the standard: a name without prefix
//! also finds elements of the default namespace (`xmlns="…"`), which the
//! standard gives no way to name without declaring a prefix.

use crate::query::Found;
use crate::tree::*;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Literal(String),
    /// A name, prefix included; `*` and `p:*` as name tests.
    Name(String),
    /// A name followed by `(`.
    Function(String),
    /// A name followed by `::`.
    Axis(String),
    Variable(String),
    Op(&'static str),
}

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut out: Vec<Token> = Vec::new();
    let mut at = 0;
    let name_len = |s: &str| -> usize {
        let ok = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '\u{B7}');
        if !s.starts_with(|c: char| c.is_alphabetic() || c == '_') {
            return 0;
        }
        s.find(|c| !ok(c)).unwrap_or(s.len())
    };
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().unwrap_or(' ');
        if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        }
        if c == '"' || c == '\'' {
            let end = rest[1..]
                .find(c)
                .ok_or("A text in the query is not closed")?;
            out.push(Token::Literal(rest[1..1 + end].to_string()));
            at += end + 2;
            continue;
        }
        let next_digit = rest.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
        if c.is_ascii_digit() || (c == '.' && next_digit) {
            let n = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(rest.len());
            let s = &rest[..n];
            out.push(Token::Number(
                s.parse().map_err(|_| format!("{s} is not a number"))?,
            ));
            at += n;
            continue;
        }
        // after a value, `*` and names are operators
        let after_value = match out.last() {
            None => false,
            Some(Token::Op(o)) => matches!(*o, ")" | "]" | "." | ".."),
            Some(Token::Axis(_) | Token::Function(_)) => false,
            Some(_) => true,
        };
        if after_value {
            let word = ["and", "or", "mod", "div"]
                .into_iter()
                .find(|w| name_len(rest) == w.len() && rest.starts_with(w));
            if let Some(w) = word {
                out.push(Token::Op(w));
                at += w.len();
                continue;
            }
            if c == '*' {
                out.push(Token::Op("mul"));
                at += 1;
                continue;
            }
        }
        if c == '$' {
            let n = name_len(&rest[1..]);
            out.push(Token::Variable(rest[1..1 + n].to_string()));
            at += 1 + n;
            continue;
        }
        if c == '*' {
            out.push(Token::Name("*".into()));
            at += 1;
            continue;
        }
        let n = name_len(rest);
        if n > 0 {
            let mut end = n;
            let after = &rest[n..];
            if after.starts_with(':') && !after.starts_with("::") {
                let m = if after[1..].starts_with('*') {
                    1
                } else {
                    name_len(&after[1..])
                };
                if m > 0 {
                    end = n + 1 + m;
                }
            }
            let name = rest[..end].to_string();
            let follow = rest[end..].trim_start();
            at += end;
            if follow.starts_with("::") {
                at = text.len() - follow.len() + 2;
                out.push(Token::Axis(name));
            } else if follow.starts_with('(') {
                at = text.len() - follow.len() + 1;
                out.push(Token::Function(name));
            } else {
                out.push(Token::Name(name));
            }
            continue;
        }
        let op = [
            "//", "/", "..", ".", "!=", "<=", ">=", "<", ">", "=", "|", "+", "-", "(", ")", "[",
            "]", "@", ",",
        ]
        .into_iter()
        .find(|o| rest.starts_with(o));
        match op {
            Some(o) => {
                out.push(Token::Op(o));
                at += o.len();
            }
            None => {
                let n = text[..at].chars().count() + 1;
                return Err(format!("Unexpected '{c}' at character {n}"));
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Axis {
    Child,
    Descendant,
    DescendantOrSelf,
    Parent,
    Ancestor,
    AncestorOrSelf,
    FollowingSibling,
    PrecedingSibling,
    Following,
    Preceding,
    Attribute,
    Own,
}

#[derive(Debug, Clone)]
enum Test {
    /// Prefix and local name; `*` for any.
    Name(Option<String>, String),
    Any,
    Text,
    Comment,
    Instruction(Option<String>),
}

#[derive(Debug, Clone)]
struct Step {
    axis: Axis,
    test: Test,
    predicates: Vec<Expr>,
}

#[derive(Debug, Clone)]
enum Expr {
    Number(f64),
    Literal(String),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Negate(Box<Expr>),
    Call(String, Vec<Expr>),
    /// From the root, or from the node a path goes on from.
    Path {
        absolute: bool,
        start: Option<Box<Expr>>,
        steps: Vec<Step>,
    },
    Filter(Box<Expr>, Vec<Expr>),
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    /// How many operators there were: each can lie in the next.
    joins: usize,
}

fn any_node() -> Step {
    Step {
        axis: Axis::DescendantOrSelf,
        test: Test::Any,
        predicates: Vec::new(),
    }
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat(&mut self, op: &str) -> bool {
        let ok = matches!(self.peek(), Some(Token::Op(o)) if *o == op);
        self.at += usize::from(ok);
        ok
    }

    fn need(&mut self, op: &str) -> Result<(), String> {
        if self.eat(op) {
            Ok(())
        } else {
            Err(format!("Expected '{op}' {}", self.place()))
        }
    }

    fn place(&self) -> String {
        match self.peek() {
            None => "at the end of the query".into(),
            Some(Token::Number(n)) => format!("before {n}"),
            Some(Token::Literal(s)) => format!("before \"{s}\""),
            Some(Token::Name(s) | Token::Function(s) | Token::Axis(s) | Token::Variable(s)) => {
                format!("before {s}")
            }
            Some(Token::Op(o)) => format!("before '{}'", if *o == "mul" { "*" } else { o }),
        }
    }

    /// Binary operators by strength, the weakest first.
    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[&str]; 6] = [
            &["or"],
            &["and"],
            &["=", "!="],
            &["<", "<=", ">", ">="],
            &["+", "-"],
            &["mul", "div", "mod"],
        ];
        let Some(ops) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        while let Some(Token::Op(o)) = self.peek() {
            let Some(op) = ops.iter().find(|x| *x == o) else {
                break;
            };
            self.at += 1;
            self.join()?;
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    /// `1+1+1` is as deep as it is long, and all that reads it calls itself
    /// for each level.
    fn join(&mut self) -> Result<(), String> {
        self.joins += 1;
        if self.joins > 500 {
            return Err("The query is nested too deeply".into());
        }
        Ok(())
    }

    fn expr(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > 60 {
            return Err("The query is nested too deeply".into());
        }
        let e = self.binary(0);
        self.depth -= 1;
        e
    }

    fn unary(&mut self) -> Result<Expr, String> {
        let mut minus = false;
        let mut any = false;
        while self.eat("-") {
            minus = !minus;
            any = true;
        }
        let mut left = self.path()?;
        while self.eat("|") {
            self.join()?;
            let right = self.path()?;
            left = Expr::Binary("|", Box::new(left), Box::new(right));
        }
        if minus {
            left = Expr::Negate(Box::new(left));
        } else if any {
            left = Expr::Negate(Box::new(Expr::Negate(Box::new(left))));
        }
        Ok(left)
    }

    fn starts_step(&self) -> bool {
        match self.peek() {
            Some(Token::Name(_) | Token::Axis(_)) => true,
            Some(Token::Function(f)) => is_node_type(f),
            Some(Token::Op(o)) => matches!(*o, "." | ".." | "@"),
            _ => false,
        }
    }

    fn path(&mut self) -> Result<Expr, String> {
        if self.eat("//") {
            let mut steps = vec![any_node()];
            self.steps(&mut steps)?;
            return Ok(Expr::Path {
                absolute: true,
                start: None,
                steps,
            });
        }
        if self.eat("/") {
            let mut steps = Vec::new();
            if self.starts_step() {
                self.steps(&mut steps)?;
            }
            return Ok(Expr::Path {
                absolute: true,
                start: None,
                steps,
            });
        }
        if self.starts_step() {
            let mut steps = Vec::new();
            self.steps(&mut steps)?;
            return Ok(Expr::Path {
                absolute: false,
                start: None,
                steps,
            });
        }
        let mut e = match self.peek().cloned() {
            Some(Token::Number(n)) => {
                self.at += 1;
                Expr::Number(n)
            }
            Some(Token::Literal(s)) => {
                self.at += 1;
                Expr::Literal(s)
            }
            Some(Token::Variable(v)) => return Err(format!("There is no variable ${v}")),
            Some(Token::Function(f)) => {
                self.at += 1;
                let mut args = Vec::new();
                if !self.eat(")") {
                    loop {
                        args.push(self.expr()?);
                        if self.eat(")") {
                            break;
                        }
                        self.need(",")?;
                    }
                }
                check_call(&f, args.len())?;
                Expr::Call(f, args)
            }
            Some(Token::Op("(")) => {
                self.at += 1;
                let e = self.expr()?;
                self.need(")")?;
                e
            }
            _ => return Err(format!("Expected a path or value {}", self.place())),
        };
        let predicates = self.predicates()?;
        if !predicates.is_empty() {
            e = Expr::Filter(Box::new(e), predicates);
        }
        let mut steps = Vec::new();
        if self.eat("//") {
            steps.push(any_node());
        } else if !self.eat("/") {
            return Ok(e);
        }
        self.steps(&mut steps)?;
        Ok(Expr::Path {
            absolute: false,
            start: Some(Box::new(e)),
            steps,
        })
    }

    fn predicates(&mut self) -> Result<Vec<Expr>, String> {
        let mut out = Vec::new();
        while self.eat("[") {
            out.push(self.expr()?);
            self.need("]")?;
        }
        Ok(out)
    }

    fn steps(&mut self, out: &mut Vec<Step>) -> Result<(), String> {
        loop {
            let step = self.step()?;
            out.push(step);
            if self.eat("//") {
                out.push(any_node());
            } else if !self.eat("/") {
                return Ok(());
            }
        }
    }

    fn step(&mut self) -> Result<Step, String> {
        for (op, axis) in [("..", Axis::Parent), (".", Axis::Own)] {
            if self.eat(op) {
                return Ok(Step {
                    axis,
                    test: Test::Any,
                    predicates: Vec::new(),
                });
            }
        }
        let axis = if self.eat("@") {
            Axis::Attribute
        } else if let Some(Token::Axis(a)) = self.peek().cloned() {
            self.at += 1;
            match a.as_str() {
                "child" => Axis::Child,
                "descendant" => Axis::Descendant,
                "descendant-or-self" => Axis::DescendantOrSelf,
                "parent" => Axis::Parent,
                "ancestor" => Axis::Ancestor,
                "ancestor-or-self" => Axis::AncestorOrSelf,
                "following-sibling" => Axis::FollowingSibling,
                "preceding-sibling" => Axis::PrecedingSibling,
                "following" => Axis::Following,
                "preceding" => Axis::Preceding,
                "attribute" => Axis::Attribute,
                "self" => Axis::Own,
                _ => return Err(format!("There is no axis {a}::")),
            }
        } else {
            Axis::Child
        };
        let test = match self.peek().cloned() {
            Some(Token::Name(n)) => {
                self.at += 1;
                match n.split_once(':') {
                    Some((p, l)) => Test::Name(Some(p.into()), l.into()),
                    None => Test::Name(None, n),
                }
            }
            Some(Token::Function(f)) if is_node_type(&f) => {
                self.at += 1;
                let name = match self.peek().cloned() {
                    Some(Token::Literal(s)) if f == "processing-instruction" => {
                        self.at += 1;
                        Some(s)
                    }
                    _ => None,
                };
                self.need(")")?;
                match f.as_str() {
                    "node" => Test::Any,
                    "text" => Test::Text,
                    "comment" => Test::Comment,
                    _ => Test::Instruction(name),
                }
            }
            _ => return Err(format!("Expected a name {}", self.place())),
        };
        Ok(Step {
            axis,
            test,
            predicates: self.predicates()?,
        })
    }
}

fn is_node_type(f: &str) -> bool {
    matches!(f, "node" | "text" | "comment" | "processing-instruction")
}

fn check_call(name: &str, n: usize) -> Result<(), String> {
    let (min, max) = match name {
        "last" | "position" | "true" | "false" => (0, 0),
        "count" | "id" | "boolean" | "not" | "lang" | "sum" | "floor" | "ceiling" | "round" => {
            (1, 1)
        }
        "local-name" | "namespace-uri" | "name" | "string" | "string-length"
        | "normalize-space" | "number" => (0, 1),
        "starts-with" | "contains" | "substring-before" | "substring-after" => (2, 2),
        "substring" => (2, 3),
        "translate" => (3, 3),
        "concat" => (2, usize::MAX),
        _ => return Err(format!("There is no function {name}() in XPath 1.0")),
    };
    if n < min || n > max {
        return Err(format!("{name}() has the wrong number of arguments"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
enum Value {
    Nodes(Vec<Id>),
    Bool(bool),
    Number(f64),
    String(String),
}

const MAX_STEPS: usize = 50_000_000;

struct Eval<'a> {
    tree: &'a Tree,
    /// The prefixes declared anywhere in the document.
    prefixes: HashMap<String, BTreeSet<String>>,
    /// The namespace of each element and attribute.
    names: Vec<Option<String>>,
    steps: Cell<usize>,
}

#[derive(Clone, Copy)]
struct Context {
    node: Id,
    position: usize,
    size: usize,
}

pub fn run(tree: &Tree, query: &str) -> Result<Found, String> {
    let mut p = Parser {
        tokens: tokens(query)?,
        at: 0,
        depth: 0,
        joins: 0,
    };
    if p.tokens.is_empty() {
        return Err("The query is empty".into());
    }
    let e = p.expr()?;
    if p.at < p.tokens.len() {
        return Err(format!("Something is wrong {}", p.place()));
    }
    let mut eval = Eval {
        tree,
        prefixes: HashMap::new(),
        names: vec![None; tree.nodes.len()],
        steps: Cell::new(0),
    };
    eval.namespaces();
    let v = eval.eval(
        &e,
        Context {
            node: tree.root,
            position: 1,
            size: 1,
        },
    )?;
    Ok(match v {
        Value::Nodes(n) => Found::Nodes(n),
        v => Found::Value(eval.string(&v)),
    })
}

fn local(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, l)| l)
}

fn number(s: &str) -> f64 {
    let t = s.trim_matches([' ', '\t', '\n', '\r']);
    let u = t.strip_prefix('-').unwrap_or(t);
    let ok = !u.is_empty()
        && u != "."
        && u.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && u.matches('.').count() < 2;
    if ok {
        t.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

impl Eval<'_> {
    /// The nodes are numbered in document order, parents first.
    fn namespaces(&mut self) {
        let mut scopes: Vec<Option<HashMap<String, String>>> = vec![None; self.tree.nodes.len()];
        for id in 0..self.tree.nodes.len() {
            let n = self.tree.node(id);
            if n.kind != Kind::Element {
                continue;
            }
            let mut own = HashMap::new();
            for c in &n.children {
                let a = self.tree.node(*c);
                let k = a.key.as_deref().unwrap_or("");
                if a.kind != Kind::Attribute {
                    continue;
                }
                if k == "xmlns" {
                    own.insert(String::new(), a.value.clone());
                } else if let Some(p) = k.strip_prefix("xmlns:") {
                    own.insert(p.to_string(), a.value.clone());
                    self.prefixes
                        .entry(p.to_string())
                        .or_default()
                        .insert(a.value.clone());
                }
            }
            scopes[id] = (!own.is_empty()).then_some(own);
            let find = |prefix: &str| -> Option<String> {
                if prefix == "xml" {
                    return Some("http://www.w3.org/XML/1998/namespace".into());
                }
                let mut at = Some(id);
                while let Some(i) = at {
                    if let Some(u) = scopes[i].as_ref().and_then(|s| s.get(prefix)) {
                        return Some(u.clone()).filter(|u| !u.is_empty());
                    }
                    at = self.tree.node(i).parent;
                }
                None
            };
            let prefix = |k: &str| k.split_once(':').map(|(p, _)| p.to_string());
            let name = n.key.as_deref().unwrap_or("");
            self.names[id] = find(&prefix(name).unwrap_or_default());
            for c in &n.children {
                let a = self.tree.node(*c);
                if a.kind == Kind::Attribute {
                    // an attribute without prefix has no namespace
                    let p = prefix(a.key.as_deref().unwrap_or(""));
                    self.names[*c] = p.and_then(|p| find(&p));
                }
            }
        }
    }

    fn children(&self, id: Id) -> impl DoubleEndedIterator<Item = Id> + '_ {
        self.tree
            .node(id)
            .children
            .iter()
            .copied()
            .filter(|c| !matches!(self.tree.node(*c).kind, Kind::Attribute | Kind::Doctype))
            .filter(|c| !self.is_declaration(*c))
    }

    /// `<?xml …?>` is no instruction to XPath.
    fn is_declaration(&self, id: Id) -> bool {
        let n = self.tree.node(id);
        n.kind == Kind::Instruction && n.key.as_deref() == Some("xml")
    }

    fn below(&self, id: Id, out: &mut Vec<Id>) {
        for c in self.children(id) {
            out.push(c);
            self.below(c, out);
        }
    }

    fn axis(&self, id: Id, axis: Axis) -> Vec<Id> {
        let tree = self.tree;
        let parent = tree.node(id).parent;
        let is_attribute = tree.node(id).kind == Kind::Attribute;
        let mut out = Vec::new();
        match axis {
            Axis::Own => out.push(id),
            Axis::Child => out.extend(self.children(id)),
            Axis::Descendant => self.below(id, &mut out),
            Axis::DescendantOrSelf => {
                out.push(id);
                self.below(id, &mut out);
            }
            Axis::Parent => out.extend(parent),
            Axis::Ancestor | Axis::AncestorOrSelf => {
                let mut at = if axis == Axis::Ancestor {
                    parent
                } else {
                    Some(id)
                };
                while let Some(i) = at {
                    out.push(i);
                    at = tree.node(i).parent;
                }
            }
            Axis::Attribute => out.extend(tree.node(id).children.iter().copied().filter(|c| {
                let n = tree.node(*c);
                n.kind == Kind::Attribute && !n.key.as_deref().is_some_and(is_xmlns)
            })),
            Axis::FollowingSibling | Axis::PrecedingSibling => {
                if let (Some(p), false) = (parent, is_attribute) {
                    if axis == Axis::FollowingSibling {
                        out.extend(self.children(p).filter(|c| *c > id));
                    } else {
                        out.extend(self.children(p).rev().filter(|c| *c < id));
                    }
                }
            }
            Axis::Following => {
                let mut at = id;
                if is_attribute {
                    // what comes after the tag it is in
                    if let Some(p) = parent {
                        self.below(p, &mut out);
                        at = p;
                    }
                }
                while let Some(p) = tree.node(at).parent {
                    for c in self.children(p).filter(|c| *c > at) {
                        out.push(c);
                        self.below(c, &mut out);
                    }
                    at = p;
                }
            }
            Axis::Preceding => {
                let mut at = if is_attribute {
                    parent.unwrap_or(id)
                } else {
                    id
                };
                while let Some(p) = tree.node(at).parent {
                    for c in self.children(p).rev().filter(|c| *c < at) {
                        let mut sub = vec![c];
                        self.below(c, &mut sub);
                        out.extend(sub.into_iter().rev());
                    }
                    at = p;
                }
            }
        }
        out
    }

    fn matches(&self, id: Id, axis: Axis, test: &Test) -> Result<bool, String> {
        let n = self.tree.node(id);
        Ok(match test {
            Test::Any => true,
            Test::Text => matches!(n.kind, Kind::Text | Kind::CData),
            Test::Comment => n.kind == Kind::Comment,
            Test::Instruction(name) => {
                n.kind == Kind::Instruction
                    && name.as_ref().is_none_or(|x| n.key.as_ref() == Some(x))
            }
            Test::Name(prefix, name) => {
                let kind = if axis == Axis::Attribute {
                    Kind::Attribute
                } else {
                    Kind::Element
                };
                if n.kind != kind {
                    return Ok(false);
                }
                let key = n.key.as_deref().unwrap_or("");
                let name_ok = name == "*" || local(key) == name;
                match prefix {
                    None if name == "*" => true,
                    None => name_ok && !key.contains(':'),
                    Some(p) => {
                        let xml = p == "xml";
                        let uris = self.prefixes.get(p);
                        if uris.is_none() && !xml {
                            return Err(format!("The document has no prefix {p}:"));
                        }
                        let uri = self.names[id].as_deref();
                        name_ok
                            && match uris {
                                Some(u) => uri.is_some_and(|x| u.contains(x)),
                                None => key.starts_with("xml:"),
                            }
                    }
                }
            }
        })
    }

    fn step(&self, from: &[Id], step: &Step) -> Result<Vec<Id>, String> {
        let mut out: Vec<Id> = Vec::new();
        for id in from {
            let mut found = Vec::new();
            let all = self.axis(*id, step.axis);
            self.steps.set(self.steps.get() + all.len() + 1);
            if self.steps.get() > MAX_STEPS {
                return Err("The query takes too long on this document".into());
            }
            for n in all {
                if self.matches(n, step.axis, &step.test)? {
                    found.push(n);
                }
            }
            // positions count along the axis: backwards ones from the node
            for p in &step.predicates {
                found = self.filter(found, p)?;
            }
            out.extend(found);
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    fn filter(&self, nodes: Vec<Id>, predicate: &Expr) -> Result<Vec<Id>, String> {
        let size = nodes.len();
        let mut out = Vec::new();
        for (i, node) in nodes.into_iter().enumerate() {
            let c = Context {
                node,
                position: i + 1,
                size,
            };
            let keep = match self.eval(predicate, c)? {
                Value::Number(n) => n == c.position as f64,
                v => self.boolean(&v),
            };
            if keep {
                out.push(node);
            }
        }
        Ok(out)
    }

    fn eval(&self, e: &Expr, c: Context) -> Result<Value, String> {
        Ok(match e {
            Expr::Number(n) => Value::Number(*n),
            Expr::Literal(s) => Value::String(s.clone()),
            Expr::Negate(e) => Value::Number(-self.number(&self.eval(e, c)?)),
            Expr::Filter(e, predicates) => {
                let Value::Nodes(mut nodes) = self.eval(e, c)? else {
                    return Err("Only nodes can be filtered with [ ]".into());
                };
                for p in predicates {
                    nodes = self.filter(nodes, p)?;
                }
                Value::Nodes(nodes)
            }
            Expr::Path {
                absolute,
                start,
                steps,
            } => {
                let mut nodes = match start {
                    Some(s) => match self.eval(s, c)? {
                        Value::Nodes(n) => n,
                        _ => return Err("A path can only go on from nodes".into()),
                    },
                    None if *absolute => vec![self.tree.root],
                    None => vec![c.node],
                };
                for s in steps {
                    nodes = self.step(&nodes, s)?;
                }
                Value::Nodes(nodes)
            }
            Expr::Binary(op, a, b) => {
                if *op == "or" || *op == "and" {
                    let left = self.boolean(&self.eval(a, c)?);
                    if left == (*op == "or") {
                        return Ok(Value::Bool(left));
                    }
                    return Ok(Value::Bool(self.boolean(&self.eval(b, c)?)));
                }
                let (a, b) = (self.eval(a, c)?, self.eval(b, c)?);
                match *op {
                    "|" => match (a, b) {
                        (Value::Nodes(mut a), Value::Nodes(b)) => {
                            a.extend(b);
                            a.sort_unstable();
                            a.dedup();
                            Value::Nodes(a)
                        }
                        _ => return Err("| joins paths".into()),
                    },
                    "+" => Value::Number(self.number(&a) + self.number(&b)),
                    "-" => Value::Number(self.number(&a) - self.number(&b)),
                    "mul" => Value::Number(self.number(&a) * self.number(&b)),
                    "div" => Value::Number(self.number(&a) / self.number(&b)),
                    "mod" => Value::Number(self.number(&a) % self.number(&b)),
                    op => Value::Bool(self.compare(op, &a, &b)),
                }
            }
            Expr::Call(name, args) => self.call(name, args, c)?,
        })
    }

    fn compare(&self, op: &str, a: &Value, b: &Value) -> bool {
        let numbers = |x: f64, y: f64| match op {
            "=" => x == y,
            "!=" => x != y,
            "<" => x < y,
            "<=" => x <= y,
            ">" => x > y,
            _ => x >= y,
        };
        let equality = matches!(op, "=" | "!=");
        let texts = |x: &str, y: &str| {
            if equality {
                (x == y) == (op == "=")
            } else {
                numbers(number(x), number(y))
            }
        };
        let text = |id: &Id| self.tree.text_of(*id);
        match (a, b) {
            (Value::Nodes(x), Value::Nodes(y)) => {
                let y: Vec<String> = y.iter().map(text).collect();
                self.steps.set(self.steps.get() + x.len() * y.len());
                x.iter().any(|a| {
                    let a = text(a);
                    y.iter().any(|b| texts(&a, b))
                })
            }
            (Value::Nodes(_), Value::Bool(_)) | (Value::Bool(_), Value::Nodes(_)) => numbers(
                f64::from(u8::from(self.boolean(a))),
                f64::from(u8::from(self.boolean(b))),
            ),
            (Value::Nodes(x), Value::Number(n)) => x.iter().any(|i| numbers(number(&text(i)), *n)),
            (Value::Number(n), Value::Nodes(x)) => x.iter().any(|i| numbers(*n, number(&text(i)))),
            (Value::Nodes(x), Value::String(s)) => x.iter().any(|i| texts(&text(i), s)),
            (Value::String(s), Value::Nodes(x)) => x.iter().any(|i| texts(s, &text(i))),
            _ if !equality => numbers(self.number(a), self.number(b)),
            (Value::Bool(_), _) | (_, Value::Bool(_)) => {
                (self.boolean(a) == self.boolean(b)) == (op == "=")
            }
            (Value::Number(_), _) | (_, Value::Number(_)) => {
                numbers(self.number(a), self.number(b))
            }
            _ => texts(&self.string(a), &self.string(b)),
        }
    }

    fn boolean(&self, v: &Value) -> bool {
        match v {
            Value::Nodes(n) => !n.is_empty(),
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::String(s) => !s.is_empty(),
        }
    }

    fn number(&self, v: &Value) -> f64 {
        match v {
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Number(n) => *n,
            v => number(&self.string(v)),
        }
    }

    fn string(&self, v: &Value) -> String {
        match v {
            Value::Nodes(n) => n.first().map_or(String::new(), |i| self.tree.text_of(*i)),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) if n.is_infinite() => {
                if *n > 0.0 { "Infinity" } else { "-Infinity" }.into()
            }
            Value::Number(n) if *n == 0.0 => "0".into(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
        }
    }

    fn call(&self, name: &str, args: &[Expr], c: Context) -> Result<Value, String> {
        let mut values = Vec::with_capacity(args.len());
        for a in args {
            values.push(self.eval(a, c)?);
        }
        // functions that take the node there is when nothing is given
        let own = Value::Nodes(vec![c.node]);
        let first = values.first().unwrap_or(&own);
        let s = |i: usize| self.string(&values[i]);
        let nodes = |v: &Value| -> Result<Vec<Id>, String> {
            match v {
                Value::Nodes(n) => Ok(n.clone()),
                _ => Err(format!("{name}() takes a path")),
            }
        };
        Ok(match name {
            "last" => Value::Number(c.size as f64),
            "position" => Value::Number(c.position as f64),
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            "count" => Value::Number(nodes(first)?.len() as f64),
            "sum" => Value::Number(
                nodes(first)?
                    .iter()
                    .map(|i| number(&self.tree.text_of(*i)))
                    .sum(),
            ),
            "id" => {
                let wanted: Vec<String> = match first {
                    Value::Nodes(n) => n.iter().map(|i| self.tree.text_of(*i)).collect(),
                    v => vec![self.string(v)],
                };
                let wanted: BTreeSet<&str> =
                    wanted.iter().flat_map(|w| w.split_whitespace()).collect();
                Value::Nodes(
                    self.tree
                        .nodes
                        .iter()
                        .filter(|n| {
                            n.kind == Kind::Attribute
                                && matches!(n.key.as_deref(), Some("id" | "xml:id"))
                                && wanted.contains(n.value.as_str())
                        })
                        .filter_map(|n| n.parent)
                        .collect(),
                )
            }
            "name" | "local-name" | "namespace-uri" => {
                let id = nodes(first)?.first().copied();
                let key = id.and_then(|i| self.tree.node(i).key.clone());
                let key = key.unwrap_or_default();
                Value::String(match name {
                    "name" => key,
                    "local-name" => local(&key).to_string(),
                    _ => id.and_then(|i| self.names[i].clone()).unwrap_or_default(),
                })
            }
            "string" => Value::String(self.string(first)),
            "boolean" => Value::Bool(self.boolean(first)),
            "not" => Value::Bool(!self.boolean(first)),
            "number" => Value::Number(self.number(first)),
            "floor" => Value::Number(self.number(first).floor()),
            "ceiling" => Value::Number(self.number(first).ceil()),
            "round" => Value::Number(round(self.number(first))),
            "lang" => {
                let want = self.string(first).to_lowercase();
                let mut at = Some(c.node);
                let mut found = false;
                while let Some(i) = at {
                    let n = self.tree.node(i);
                    let lang = n.children.iter().find_map(|c| {
                        let a = self.tree.node(*c);
                        (a.kind == Kind::Attribute && a.key.as_deref() == Some("xml:lang"))
                            .then(|| a.value.to_lowercase())
                    });
                    if let Some(l) = lang {
                        found = l == want || l.starts_with(&format!("{want}-"));
                        break;
                    }
                    at = n.parent;
                }
                Value::Bool(found)
            }
            "concat" => Value::String(values.iter().map(|v| self.string(v)).collect()),
            "starts-with" => Value::Bool(s(0).starts_with(&s(1))),
            "contains" => Value::Bool(s(0).contains(&s(1))),
            "substring-before" => {
                let (a, b) = (s(0), s(1));
                Value::String(a.find(&b).map_or(String::new(), |i| a[..i].to_string()))
            }
            "substring-after" => {
                let (a, b) = (s(0), s(1));
                Value::String(
                    a.find(&b)
                        .map_or(String::new(), |i| a[i + b.len()..].to_string()),
                )
            }
            "substring" => {
                let start = round(self.number(&values[1]));
                let end = match values.get(2) {
                    Some(n) => start + round(self.number(n)),
                    None => f64::INFINITY,
                };
                Value::String(
                    s(0).chars()
                        .enumerate()
                        .filter(|(i, _)| {
                            let p = (*i + 1) as f64;
                            p >= start && p < end
                        })
                        .map(|(_, c)| c)
                        .collect(),
                )
            }
            "string-length" => Value::Number(self.string(first).chars().count() as f64),
            "normalize-space" => Value::String(
                self.string(first)
                    .split([' ', '\t', '\n', '\r'])
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            "translate" => {
                let from: Vec<char> = s(1).chars().collect();
                let to: Vec<char> = s(2).chars().collect();
                Value::String(
                    s(0).chars()
                        .filter_map(|c| match from.iter().position(|f| *f == c) {
                            Some(i) => to.get(i).copied(),
                            None => Some(c),
                        })
                        .collect(),
                )
            }
            _ => return Err(format!("There is no function {name}()")),
        })
    }
}

fn is_xmlns(k: &str) -> bool {
    k == "xmlns" || k.starts_with("xmlns:")
}

/// Halves go up, also below zero.
fn round(n: f64) -> f64 {
    if n.is_finite() {
        (n + 0.5).floor()
    } else {
        n
    }
}
