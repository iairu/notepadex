//! Runs the code of custom elements: the part of JavaScript and Java that
//! drawings are written in. It reaches nothing but the drawing, and stops
//! when it runs for too long.

use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Num(f64),
    Str(String),
    Bool(bool),
    List(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

impl Value {
    pub fn num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            Value::Bool(b) => Some(f64::from(u8::from(*b))),
            Value::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn truth(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Num(n) => *n != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::Bool(b) => *b,
            _ => true,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Value::Null => "null".into(),
            Value::Num(n) => format!("{n}"),
            Value::Str(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::List(l) => l.iter().map(Value::text).collect::<Vec<_>>().join(","),
            Value::Object(_) => "[object]".into(),
        }
    }

    fn same(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Null, Value::Null) => true,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            _ => match (self.num(), o.num()) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            },
        }
    }
}

/// What a script can use besides its own variables.
pub trait Host {
    fn get(&self, name: &str) -> Option<Value>;
    /// Whether `name` is the host's.
    fn set(&mut self, name: &str, v: &Value) -> Result<bool, String>;
    /// `None` when there is no such function.
    fn call(&mut self, name: &str, args: &[Value]) -> Option<Result<Value, String>>;
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f64),
    Str(String),
    Word(String),
    Sign(&'static str),
}

const SIGNS: [&str; 43] = [
    "===", "!==", "=>", "==", "!=", "<=", ">=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=",
    "%=", "+", "-", "*", "/", "%", "=", "<", ">", "!", "?", ":", ";", ",", ".", "(", ")", "[", "]",
    "{", "}", "&", "|", "^", "~", "@", "#", "$",
];

fn tokens(source: &str) -> Result<Vec<Token>, String> {
    let c: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let k = c[i];
        if k.is_whitespace() {
            i += 1;
        } else if k == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if k == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if k == '"' || k == '\'' {
            let mut s = String::new();
            i += 1;
            loop {
                match c.get(i) {
                    None | Some('\n') => return Err(format!("{k}{s}\nThe text has no end.")),
                    Some(q) if *q == k => break,
                    Some('\\') => {
                        i += 1;
                        match c.get(i) {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(q) => s.push(*q),
                            None => {}
                        }
                    }
                    Some(q) => s.push(*q),
                }
                i += 1;
            }
            i += 1;
            out.push(Token::Str(s));
        } else if k.is_ascii_digit() || (k == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let s: String = c[start..i].iter().collect();
            // (Java's 1.5f and 2d)
            if matches!(c.get(i), Some('f' | 'd' | 'F' | 'D' | 'L'))
                && !c.get(i + 1).is_some_and(|c| c.is_alphanumeric())
            {
                i += 1;
            }
            out.push(Token::Num(
                s.parse()
                    .map_err(|_| format!("{s}\nThis is not a number."))?,
            ));
        } else if k.is_alphabetic() || k == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Token::Word(c[start..i].iter().collect()));
        } else {
            let sign = SIGNS
                .iter()
                .find(|s| s.chars().enumerate().all(|(n, s)| c.get(i + n) == Some(&s)))
                .ok_or_else(|| format!("{k}\nThis has no meaning here."))?;
            i += sign.len();
            out.push(Token::Sign(sign));
        }
    }
    Ok(out)
}

#[derive(Debug)]
enum Expr {
    Value(Value),
    Name(String),
    List(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `(int) x`
    Whole(Box<Expr>),
    Choice(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `a = b`, and `a += b` with its sign.
    Set(Box<Expr>, Option<&'static str>, Box<Expr>),
    /// `i++`: the change, and whether the old value is the result.
    Step(Box<Expr>, f64, bool),
    Call(String, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Field(Box<Expr>, String),
}

#[derive(Debug)]
enum Stmt {
    Expr(Expr),
    Var(String, Option<Expr>),
    Block(Vec<Stmt>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    /// Start, condition, step, body.
    Loop(Box<Stmt>, Option<Expr>, Option<Expr>, Box<Stmt>),
    Each(String, Expr, bool, Box<Stmt>),
    Function(String, Rc<Function>),
    Return(Option<Expr>),
    Break,
    Continue,
}

#[derive(Debug)]
struct Function {
    args: Vec<String>,
    body: Vec<Stmt>,
}

struct Parser {
    t: Vec<Token>,
    i: usize,
    depth: usize,
}

const TOO_DEEP: &str = "The code is nested too deeply.";

impl Parser {
    fn sign(&self, at: usize, s: &str) -> bool {
        matches!(self.t.get(at), Some(Token::Sign(k)) if *k == s)
    }

    fn word(&self, at: usize) -> Option<&str> {
        match self.t.get(at) {
            Some(Token::Word(w)) => Some(w),
            _ => None,
        }
    }

    fn eat(&mut self, s: &str) -> bool {
        let yes = self.sign(self.i, s) || self.word(self.i) == Some(s);
        self.i += usize::from(yes);
        yes
    }

    fn need(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) {
            return Ok(());
        }
        let found = match self.t.get(self.i) {
            None => "the end".into(),
            Some(Token::Num(n)) => n.to_string(),
            Some(Token::Str(s) | Token::Word(s)) => s.clone(),
            Some(Token::Sign(s)) => s.to_string(),
        };
        Err(format!("{found}\nA {s} is expected here."))
    }

    fn name(&mut self) -> Result<String, String> {
        let w = self
            .word(self.i)
            .map(str::to_string)
            .ok_or("A name is expected here.")?;
        self.i += 1;
        Ok(w)
    }

    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.depth += 1;
        if self.depth > 60 {
            return Err(TOO_DEEP.into());
        }
        let r = f(self);
        self.depth -= 1;
        r
    }

    /// The index after a type (`int`, `Vector<String>`, `String[]`) that a
    /// name follows.
    fn typed(&self) -> Option<usize> {
        self.word(self.i)?;
        let mut at = self.i + 1;
        if self.sign(at, "<") {
            while !self.sign(at, ">") {
                if !matches!(
                    self.t.get(at),
                    Some(Token::Word(_) | Token::Sign("<" | ","))
                ) {
                    return None;
                }
                at += 1;
            }
            at += 1;
        }
        while self.sign(at, "[") && self.sign(at + 1, "]") {
            at += 2;
        }
        self.word(at)?;
        ["=", ";", ":", ",", "["]
            .iter()
            .any(|s| self.sign(at + 1, s))
            .then_some(at)
    }

    fn block(&mut self) -> Result<Vec<Stmt>, String> {
        self.need("{")?;
        let mut out = Vec::new();
        while !self.eat("}") {
            out.push(self.stmt()?);
        }
        Ok(out)
    }

    fn vars(&mut self) -> Result<Stmt, String> {
        let mut out = Vec::new();
        loop {
            let name = self.name()?;
            while self.eat("[") {
                self.need("]")?;
            }
            let v = if self.eat("=") {
                Some(self.expr()?)
            } else {
                None
            };
            out.push(Stmt::Var(name, v));
            if !self.eat(",") {
                break;
            }
        }
        // (a block has no variables of its own)
        Ok(if out.len() == 1 {
            out.remove(0)
        } else {
            Stmt::Block(out)
        })
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        self.deeper(Self::stmt_inner)
    }

    fn stmt_inner(&mut self) -> Result<Stmt, String> {
        if self.eat(";") {
            return Ok(Stmt::Block(Vec::new()));
        }
        if self.sign(self.i, "{") {
            return Ok(Stmt::Block(self.block()?));
        }
        match self.word(self.i).unwrap_or("") {
            "if" => {
                self.i += 1;
                self.need("(")?;
                let c = self.expr()?;
                self.need(")")?;
                let a = self.stmt()?;
                let b = if self.eat("else") {
                    Some(Box::new(self.stmt()?))
                } else {
                    None
                };
                return Ok(Stmt::If(c, Box::new(a), b));
            }
            "while" => {
                self.i += 1;
                self.need("(")?;
                let c = self.expr()?;
                self.need(")")?;
                let body = self.stmt()?;
                let start = Stmt::Block(Vec::new());
                return Ok(Stmt::Loop(Box::new(start), Some(c), None, Box::new(body)));
            }
            "for" => {
                self.i += 1;
                return self.for_loop();
            }
            "function" => {
                self.i += 1;
                let name = self.name()?;
                self.need("(")?;
                let mut args = Vec::new();
                while !self.eat(")") {
                    args.push(self.name()?);
                    self.eat(",");
                }
                let body = self.block()?;
                return Ok(Stmt::Function(name, Rc::new(Function { args, body })));
            }
            "return" => {
                self.i += 1;
                let v = if self.sign(self.i, ";") || self.sign(self.i, "}") {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.eat(";");
                return Ok(Stmt::Return(v));
            }
            "break" => {
                self.i += 1;
                self.eat(";");
                return Ok(Stmt::Break);
            }
            "continue" => {
                self.i += 1;
                self.eat(";");
                return Ok(Stmt::Continue);
            }
            _ => {}
        }
        let s = self.simple()?;
        self.eat(";");
        Ok(s)
    }

    /// A declaration or an expression.
    fn simple(&mut self) -> Result<Stmt, String> {
        while self.eat("final") {}
        if ["var", "let", "const"].iter().any(|w| self.eat(w)) {
            return self.vars();
        }
        if let Some(at) = self.typed() {
            self.i = at;
            return self.vars();
        }
        Ok(Stmt::Expr(self.expr()?))
    }

    fn for_loop(&mut self) -> Result<Stmt, String> {
        self.need("(")?;
        // for (String l : lines), for (var x of list)
        let start = self.i;
        while self.eat("final") {}
        if !["var", "let", "const"].iter().any(|w| self.eat(w)) {
            if let Some(at) = self.typed() {
                self.i = at;
            }
        }
        if let Some(name) = self.word(self.i).map(str::to_string) {
            let keys = self.word(self.i + 1) == Some("in");
            if keys || self.word(self.i + 1) == Some("of") || self.sign(self.i + 1, ":") {
                self.i += 2;
                let list = self.expr()?;
                self.need(")")?;
                return Ok(Stmt::Each(name, list, keys, Box::new(self.stmt()?)));
            }
        }
        self.i = start;
        let init = if self.sign(self.i, ";") {
            Stmt::Block(Vec::new())
        } else {
            self.simple()?
        };
        self.need(";")?;
        let cond = if self.sign(self.i, ";") {
            None
        } else {
            Some(self.expr()?)
        };
        self.need(";")?;
        let step = if self.sign(self.i, ")") {
            None
        } else {
            Some(self.expr()?)
        };
        self.need(")")?;
        let body = self.stmt()?;
        Ok(Stmt::Loop(Box::new(init), cond, step, Box::new(body)))
    }

    fn expr(&mut self) -> Result<Expr, String> {
        self.deeper(Self::assign)
    }

    fn assign(&mut self) -> Result<Expr, String> {
        let left = self.binary(0)?;
        if self.eat("?") {
            let a = self.expr()?;
            self.need(":")?;
            let b = self.expr()?;
            return Ok(Expr::Choice(Box::new(left), Box::new(a), Box::new(b)));
        }
        for (s, op) in [
            ("=", None),
            ("+=", Some("+")),
            ("-=", Some("-")),
            ("*=", Some("*")),
            ("/=", Some("/")),
            ("%=", Some("%")),
        ] {
            if self.sign(self.i, s) {
                if !matches!(left, Expr::Name(_) | Expr::Index(..) | Expr::Field(..)) {
                    return Err(format!("{s}\nOnly a variable can be set."));
                }
                self.i += 1;
                let v = self.expr()?;
                return Ok(Expr::Set(Box::new(left), op, Box::new(v)));
            }
        }
        Ok(left)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[&str]; 6] = [
            &["||"],
            &["&&"],
            &["===", "!==", "==", "!="],
            &["<=", ">=", "<", ">"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        let Some(signs) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        while let Some(Token::Sign(s)) = self.t.get(self.i).cloned() {
            if !signs.contains(&s) {
                break;
            }
            self.i += 1;
            let right = self.binary(level + 1)?;
            left = Expr::Binary(s, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        for s in ["-", "+", "!"] {
            if self.eat(s) {
                let e = self.deeper(Self::unary)?;
                return Ok(Expr::Unary(s, Box::new(e)));
            }
        }
        for (s, by) in [("++", 1.0), ("--", -1.0)] {
            if self.eat(s) {
                let e = self.deeper(Self::unary)?;
                return Ok(Expr::Step(Box::new(e), by, false));
            }
        }
        // (int) x
        if self.sign(self.i, "(") && self.sign(self.i + 2, ")") {
            let whole = match self.word(self.i + 1) {
                Some("int" | "long" | "short") => Some(true),
                Some("double" | "float" | "String") => Some(false),
                _ => None,
            };
            if let Some(whole) = whole {
                self.i += 3;
                let e = self.deeper(Self::unary)?;
                return Ok(if whole { Expr::Whole(Box::new(e)) } else { e });
            }
        }
        let mut e = self.primary()?;
        loop {
            if self.eat(".") {
                let name = self.name()?;
                e = if self.sign(self.i, "(") {
                    Expr::Method(Box::new(e), name, self.args()?)
                } else {
                    Expr::Field(Box::new(e), name)
                };
            } else if self.eat("[") {
                let at = self.expr()?;
                self.need("]")?;
                e = Expr::Index(Box::new(e), Box::new(at));
            } else if self.eat("++") {
                e = Expr::Step(Box::new(e), 1.0, true);
            } else if self.eat("--") {
                e = Expr::Step(Box::new(e), -1.0, true);
            } else {
                return Ok(e);
            }
        }
    }

    fn args(&mut self) -> Result<Vec<Expr>, String> {
        self.need("(")?;
        let mut out = Vec::new();
        while !self.eat(")") {
            out.push(self.expr()?);
            if !self.eat(",") {
                self.need(")")?;
                break;
            }
        }
        Ok(out)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let t = self.t.get(self.i).cloned().ok_or("The code has no end.")?;
        self.i += 1;
        Ok(match t {
            Token::Num(n) => Expr::Value(Value::Num(n)),
            Token::Str(s) => Expr::Value(Value::Str(s)),
            Token::Word(w) => match w.as_str() {
                "true" => Expr::Value(Value::Bool(true)),
                "false" => Expr::Value(Value::Bool(false)),
                "null" | "undefined" => Expr::Value(Value::Null),
                "this" if self.eat(".") => return self.primary(),
                _ if self.sign(self.i, "(") => Expr::Call(w, self.args()?),
                _ => Expr::Name(w),
            },
            Token::Sign("(") => {
                let e = self.expr()?;
                self.need(")")?;
                e
            }
            Token::Sign("[") => {
                let mut out = Vec::new();
                while !self.eat("]") {
                    out.push(self.expr()?);
                    if !self.eat(",") {
                        self.need("]")?;
                        break;
                    }
                }
                Expr::List(out)
            }
            Token::Sign("{") => {
                let mut out = Vec::new();
                while !self.eat("}") {
                    let key = match self.t.get(self.i).cloned() {
                        Some(Token::Word(w) | Token::Str(w)) => w,
                        _ => return Err("A name is expected here.".into()),
                    };
                    self.i += 1;
                    self.need(":")?;
                    out.push((key, self.expr()?));
                    if !self.eat(",") {
                        self.need("}")?;
                        break;
                    }
                }
                Expr::Object(out)
            }
            Token::Sign(s) => return Err(format!("{s}\nThis has no meaning here.")),
        })
    }
}

enum Flow {
    On,
    Break,
    Continue,
    Return(Value),
}

struct Run<'h> {
    host: &'h mut dyn Host,
    /// The variables: of the script, then of the function that runs.
    vars: Vec<BTreeMap<String, Value>>,
    functions: BTreeMap<String, Rc<Function>>,
    steps: usize,
}

const STEPS: usize = 200_000;
/// The most a list or a text can grow to.
const LONGEST: usize = 100_000;

/// Runs `source`.
pub fn run(source: &str, host: &mut dyn Host) -> Result<(), String> {
    let mut p = Parser {
        t: tokens(source)?,
        i: 0,
        depth: 0,
    };
    let mut body = Vec::new();
    while p.i < p.t.len() {
        body.push(p.stmt()?);
    }
    let mut r = Run {
        host,
        vars: vec![BTreeMap::new()],
        functions: BTreeMap::new(),
        steps: 0,
    };
    r.block(&body).map(|_| ())
}

impl Run<'_> {
    fn tick(&mut self) -> Result<(), String> {
        self.steps += 1;
        if self.steps > STEPS {
            return Err("The code runs for too long.\nDoes a loop have no end?".into());
        }
        Ok(())
    }

    fn block(&mut self, body: &[Stmt]) -> Result<Flow, String> {
        for s in body {
            if let Stmt::Function(name, f) = s {
                self.functions.insert(name.clone(), f.clone());
            }
        }
        for s in body {
            match self.stmt(s)? {
                Flow::On => {}
                f => return Ok(f),
            }
        }
        Ok(Flow::On)
    }

    fn stmt(&mut self, s: &Stmt) -> Result<Flow, String> {
        self.tick()?;
        match s {
            Stmt::Expr(e) => {
                self.eval(e)?;
            }
            Stmt::Var(name, v) => {
                let v = match v {
                    Some(v) => self.eval(v)?,
                    None => Value::Null,
                };
                if let Some(top) = self.vars.last_mut() {
                    top.insert(name.clone(), v);
                }
            }
            Stmt::Block(b) => return self.block(b),
            Stmt::If(c, a, b) => {
                if self.eval(c)?.truth() {
                    return self.stmt(a);
                } else if let Some(b) = b {
                    return self.stmt(b);
                }
            }
            Stmt::Loop(init, c, step, body) => {
                self.stmt(init)?;
                loop {
                    if let Some(c) = c {
                        if !self.eval(c)?.truth() {
                            break;
                        }
                    }
                    match self.stmt(body)? {
                        Flow::Break => break,
                        f @ Flow::Return(_) => return Ok(f),
                        _ => {}
                    }
                    if let Some(s) = step {
                        self.eval(s)?;
                    }
                }
            }
            Stmt::Each(name, list, keys, body) => {
                let items = match self.eval(list)? {
                    Value::List(l) if *keys => (0..l.len()).map(|i| Value::Num(i as f64)).collect(),
                    Value::List(l) => l,
                    Value::Object(o) => o.into_keys().map(Value::Str).collect(),
                    Value::Str(s) => s.chars().map(|c| Value::Str(c.into())).collect(),
                    _ => return Err("This is not a list.".into()),
                };
                for v in items {
                    if let Some(top) = self.vars.last_mut() {
                        top.insert(name.clone(), v);
                    }
                    match self.stmt(body)? {
                        Flow::Break => break,
                        f @ Flow::Return(_) => return Ok(f),
                        _ => {}
                    }
                }
            }
            Stmt::Function(..) => {}
            Stmt::Return(v) => {
                let v = match v {
                    Some(v) => self.eval(v)?,
                    None => Value::Null,
                };
                return Ok(Flow::Return(v));
            }
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
        }
        Ok(Flow::On)
    }

    fn var(&mut self, name: &str) -> Option<&mut Value> {
        let last = self.vars.len() - 1;
        if self.vars[last].contains_key(name) {
            return self.vars[last].get_mut(name);
        }
        self.vars[0].get_mut(name)
    }

    fn number(&mut self, e: &Expr) -> Result<f64, String> {
        let v = self.eval(e)?;
        v.num()
            .ok_or_else(|| format!("{}\nThis is not a number.", v.text()))
    }

    fn eval(&mut self, e: &Expr) -> Result<Value, String> {
        self.tick()?;
        Ok(match e {
            Expr::Value(v) => v.clone(),
            Expr::Name(n) => {
                if let Some(v) = self.var(n) {
                    return Ok(v.clone());
                }
                self.host
                    .get(n)
                    .ok_or_else(|| format!("{n}\nThere is no variable of this name."))?
            }
            Expr::List(l) => Value::List(self.all(l)?),
            Expr::Object(o) => {
                let mut out = BTreeMap::new();
                for (k, v) in o {
                    out.insert(k.clone(), self.eval(v)?);
                }
                Value::Object(out)
            }
            Expr::Unary("!", e) => Value::Bool(!self.eval(e)?.truth()),
            Expr::Unary(s, e) => {
                let n = self.number(e)?;
                Value::Num(if *s == "-" { -n } else { n })
            }
            Expr::Whole(e) => Value::Num(self.number(e)?.trunc()),
            Expr::Binary("&&", a, b) => {
                let a = self.eval(a)?;
                if a.truth() {
                    self.eval(b)?
                } else {
                    a
                }
            }
            Expr::Binary("||", a, b) => {
                let a = self.eval(a)?;
                if a.truth() {
                    a
                } else {
                    self.eval(b)?
                }
            }
            Expr::Binary(s, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                binary(s, &a, &b)?
            }
            Expr::Choice(c, a, b) => {
                if self.eval(c)?.truth() {
                    self.eval(a)?
                } else {
                    self.eval(b)?
                }
            }
            Expr::Set(to, op, v) => {
                let mut v = self.eval(v)?;
                if let Some(op) = op {
                    let old = self.eval(to)?;
                    v = binary(op, &old, &v)?;
                }
                self.set(to, v.clone())?;
                v
            }
            Expr::Step(to, by, old) => {
                let n = self.number(to)?;
                self.set(to, Value::Num(n + by))?;
                Value::Num(if *old { n } else { n + by })
            }
            Expr::Call(name, args) => {
                let args = self.all(args)?;
                if let Some(f) = self.functions.get(name).cloned() {
                    return self.function(&f, args);
                }
                self.host
                    .call(name, &args)
                    .ok_or_else(|| format!("{name}()\nThere is no such command."))??
            }
            Expr::Method(on, name, args) => {
                let args = self.all(args)?;
                if matches!(&**on, Expr::Name(n) if n == "Math" ) {
                    return math(name, &args);
                }
                if let ("push" | "add", Some(v)) = (name.as_str(), args.first()) {
                    let mut l = self.eval(on)?;
                    if let Value::List(l) = &mut l {
                        if l.len() >= LONGEST {
                            return Err("The list is too long.".into());
                        }
                        l.push(v.clone());
                    }
                    self.set(on, l)?;
                    return Ok(Value::Null);
                }
                method(&self.eval(on)?, name, &args)?
            }
            Expr::Field(on, name) => {
                if matches!(&**on, Expr::Name(n) if n == "Math") && name == "PI" {
                    return Ok(Value::Num(std::f64::consts::PI));
                }
                match self.eval(on)? {
                    Value::Object(o) => o.get(name).cloned().unwrap_or(Value::Null),
                    v if name == "length" => method(&v, "length", &[])?,
                    _ => return Err(format!(".{name}\nThere is nothing of this name.")),
                }
            }
            Expr::Index(on, at) => {
                let at = self.eval(at)?;
                match self.eval(on)? {
                    Value::Object(o) => o.get(&at.text()).cloned().unwrap_or(Value::Null),
                    v => method(&v, "get", &[at])?,
                }
            }
        })
    }

    fn all(&mut self, l: &[Expr]) -> Result<Vec<Value>, String> {
        l.iter().map(|e| self.eval(e)).collect()
    }

    fn function(&mut self, f: &Rc<Function>, args: Vec<Value>) -> Result<Value, String> {
        if self.vars.len() > 60 {
            return Err(TOO_DEEP.into());
        }
        let mut vars = BTreeMap::new();
        let mut args = args.into_iter();
        for a in &f.args {
            vars.insert(a.clone(), args.next().unwrap_or(Value::Null));
        }
        self.vars.push(vars);
        let r = self.block(&f.body);
        self.vars.pop();
        Ok(match r? {
            Flow::Return(v) => v,
            _ => Value::Null,
        })
    }

    fn set(&mut self, to: &Expr, v: Value) -> Result<(), String> {
        match to {
            Expr::Name(n) => {
                if let Some(old) = self.var(n) {
                    *old = v;
                } else if !self.host.set(n, &v)? {
                    self.vars[0].insert(n.clone(), v);
                }
            }
            Expr::Index(on, at) => {
                let at = self.eval(at)?;
                let mut all = self.eval(on)?;
                match &mut all {
                    Value::List(l) => {
                        let i = at.num().unwrap_or(-1.0);
                        if !(0.0..LONGEST as f64).contains(&i) {
                            return Err(format!("[{}]\nThe list has no such place.", at.text()));
                        }
                        let i = i as usize;
                        if l.len() <= i {
                            l.resize(i + 1, Value::Null);
                        }
                        l[i] = v;
                    }
                    Value::Object(o) => {
                        o.insert(at.text(), v);
                    }
                    _ => return Err("This is not a list.".into()),
                }
                self.set(on, all)?;
            }
            Expr::Field(on, name) => {
                let mut all = self.eval(on)?;
                if let Value::Object(o) = &mut all {
                    o.insert(name.clone(), v);
                }
                self.set(on, all)?;
            }
            _ => return Err("Only a variable can be set.".into()),
        }
        Ok(())
    }
}

fn binary(s: &str, a: &Value, b: &Value) -> Result<Value, String> {
    if s == "+" && (matches!(a, Value::Str(_)) || matches!(b, Value::Str(_))) {
        let t = a.text() + &b.text();
        if t.len() > LONGEST {
            return Err("The text is too long.".into());
        }
        return Ok(Value::Str(t));
    }
    match s {
        "==" | "===" => return Ok(Value::Bool(a.same(b))),
        "!=" | "!==" => return Ok(Value::Bool(!a.same(b))),
        _ => {}
    }
    let n = |v: &Value| {
        v.num()
            .ok_or_else(|| format!("{}\nThis is not a number.", v.text()))
    };
    let (x, y) = (n(a)?, n(b)?);
    Ok(match s {
        "+" => Value::Num(x + y),
        "-" => Value::Num(x - y),
        "*" => Value::Num(x * y),
        "/" => Value::Num(x / y),
        "%" => Value::Num(x % y),
        "<" => Value::Bool(x < y),
        ">" => Value::Bool(x > y),
        "<=" => Value::Bool(x <= y),
        _ => Value::Bool(x >= y),
    })
}

fn math(name: &str, args: &[Value]) -> Result<Value, String> {
    let a = args.first().and_then(Value::num).unwrap_or(f64::NAN);
    let b = args.get(1).and_then(Value::num).unwrap_or(f64::NAN);
    Ok(Value::Num(match name {
        "sin" => a.sin(),
        "cos" => a.cos(),
        "tan" => a.tan(),
        "atan2" => a.atan2(b),
        "sqrt" => a.sqrt(),
        "abs" => a.abs(),
        "floor" => a.floor(),
        "ceil" => a.ceil(),
        "round" => a.round(),
        "min" => a.min(b),
        "max" => a.max(b),
        "pow" => a.powf(b),
        "toRadians" => a.to_radians(),
        _ => return Err(format!("Math.{name}()\nThere is no such command.")),
    }))
}

fn method(on: &Value, name: &str, args: &[Value]) -> Result<Value, String> {
    let at = args.first().and_then(Value::num).unwrap_or(0.0).max(0.0) as usize;
    let first = args.first().map(Value::text).unwrap_or_default();
    Ok(match (on, name) {
        (Value::List(l), "size" | "length") => Value::Num(l.len() as f64),
        (Value::List(l), "get" | "elementAt") => l.get(at).cloned().unwrap_or(Value::Null),
        (Value::List(l), "isEmpty") => Value::Bool(l.is_empty()),
        (Value::List(l), "contains" | "includes") => {
            Value::Bool(args.first().is_some_and(|a| l.iter().any(|v| v.same(a))))
        }
        (Value::List(l), "join") => {
            Value::Str(l.iter().map(Value::text).collect::<Vec<_>>().join(&first))
        }
        (v, "equals") => Value::Bool(args.first().is_some_and(|a| v.same(a))),
        (v, "toString") => Value::Str(v.text()),
        (Value::Str(s), "length") => Value::Num(s.chars().count() as f64),
        (Value::Str(s), "get" | "charAt") => {
            Value::Str(s.chars().nth(at).map(String::from).unwrap_or_default())
        }
        (Value::Str(s), "substring" | "slice") => {
            let end = args
                .get(1)
                .and_then(Value::num)
                .map_or(usize::MAX, |n| n.max(0.0) as usize);
            Value::Str(s.chars().take(end).skip(at).collect())
        }
        (Value::Str(s), "indexOf") => Value::Num(
            s.find(&first)
                .map_or(-1.0, |i| s[..i].chars().count() as f64),
        ),
        (Value::Str(s), "startsWith") => Value::Bool(s.starts_with(&first)),
        (Value::Str(s), "endsWith") => Value::Bool(s.ends_with(&first)),
        (Value::Str(s), "contains" | "includes") => Value::Bool(s.contains(&first)),
        (Value::Str(s), "isEmpty") => Value::Bool(s.is_empty()),
        (Value::Str(s), "trim") => Value::Str(s.trim().into()),
        (Value::Str(s), "toUpperCase") => Value::Str(s.to_uppercase()),
        (Value::Str(s), "toLowerCase") => Value::Str(s.to_lowercase()),
        (Value::Str(s), "split") => Value::List(if first.is_empty() {
            s.chars().map(|c| Value::Str(c.into())).collect()
        } else {
            s.split(&first).map(|p| Value::Str(p.into())).collect()
        }),
        (Value::Str(s), "replace" | "replaceAll") => {
            let with = args.get(1).map(Value::text).unwrap_or_default();
            if first.is_empty() || s.matches(&first).count() * with.len() > LONGEST {
                on.clone()
            } else {
                Value::Str(s.replace(&first, &with))
            }
        }
        _ => return Err(format!(".{name}()\nThere is no such command.")),
    })
}
