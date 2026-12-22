//! The expressions of queries: `due < date(today) and contains(tags, "x")`
//! as Dataview writes them, and `due < today() && file.hasTag("x")` as
//! Obsidian's Bases do. Both read the same here: a method `x.f(y)` is the
//! function `f(x, y)`.

use super::value::Value;
use std::ops::Range;

/// The deepest nesting, and the most operators, of one expression: notes
/// come from anywhere, and evaluating goes as deep as this.
const MAX_DEPTH: usize = 40;
const MAX_OPS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Lit(Value),
    Var(String),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    /// A function; a method's receiver is its first argument.
    Call(String, Vec<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    List(Vec<Expr>),
}

impl Expr {
    /// Whether the variable `name` is read anywhere in it.
    pub fn uses(&self, name: &str) -> bool {
        match self {
            Expr::Lit(_) => false,
            Expr::Var(v) => v == name,
            Expr::Member(e, _) | Expr::Not(e) | Expr::Neg(e) => e.uses(name),
            Expr::Index(a, b) | Expr::Bin(_, a, b) => a.uses(name) || b.uses(name),
            Expr::Call(_, args) | Expr::List(args) => args.iter().any(|a| a.uses(name)),
        }
    }

    /// The property it is, when it is nothing but one: `status`,
    /// `note.status` or `note["due date"]`.
    pub fn property(&self) -> Option<&str> {
        let note = |e: &Expr| matches!(e, Expr::Var(v) if v == "note");
        match self {
            Expr::Var(v) if !matches!(v.as_str(), "file" | "this" | "rows" | "key" | "note") => {
                Some(v)
            }
            Expr::Member(e, name) if note(e) => Some(name),
            Expr::Index(e, i) if note(e) => match &**i {
                Expr::Lit(Value::Str(s)) => Some(s),
                _ => None,
            },
            _ => None,
        }
    }
}

/// What is wrong with a query, and at which byte of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub at: usize,
    pub message: String,
}

pub fn err<T>(at: usize, message: impl Into<String>) -> Result<T, Error> {
    Err(Error {
        at,
        message: message.into(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    /// `[[link]]`, brackets included.
    Link(String),
    /// `#tag`, without the `#`.
    Tag(String),
    /// An operator or bracket.
    Sym(&'static str),
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub range: Range<usize>,
}

const SYMS: &[&str] = &[
    "==", "!=", "<=", ">=", "&&", "||", "=", "<", ">", "+", "-", "*", "/", "%", "!", "&", "|", "(",
    ")", "[", "]", ",", ".",
];

/// The tokens of `s`. `dashes`: `due-date` is a name (Dataview), not a
/// subtraction (Bases).
pub fn tokens(s: &str, dashes: bool) -> Result<Vec<Token>, Error> {
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        let start = i;
        let rest = &s[i..];
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        // a comment line
        if rest.starts_with("//") {
            i += rest.find('\n').unwrap_or(rest.len());
            continue;
        }
        let tok = if c == '"' || c == '\'' {
            let mut text = String::new();
            let mut chars = rest.char_indices().skip(1);
            let mut end = None;
            while let Some((k, ch)) = chars.next() {
                if ch == c {
                    end = Some(k + 1);
                    break;
                }
                if ch == '\\' {
                    match chars.next() {
                        Some((_, 'n')) => text.push('\n'),
                        Some((_, 't')) => text.push('\t'),
                        Some((_, x @ ('"' | '\'' | '\\'))) => text.push(x),
                        // `\d` of a pattern
                        Some((_, x)) => {
                            text.push('\\');
                            text.push(x);
                        }
                        None => {}
                    }
                    continue;
                }
                text.push(ch);
            }
            let Some(end) = end else {
                return err(start, "The text is not closed with a quote");
            };
            i += end;
            Tok::Str(text)
        } else if rest.starts_with("[[") && rest.contains("]]") {
            let end = rest.find("]]").unwrap_or(0) + 2;
            i += end;
            Tok::Link(rest[..end].to_string())
        } else if c.is_ascii_digit() {
            let mut n = 0;
            let b = rest.as_bytes();
            while n < b.len()
                && (b[n].is_ascii_digit()
                    || (b[n] == b'.' && b.get(n + 1).is_some_and(u8::is_ascii_digit)))
            {
                n += 1;
            }
            i += n;
            // `7 days` in Dataview's dur(7 days) is put together by dur()
            match rest[..n].parse() {
                Ok(v) => Tok::Num(v),
                Err(_) => return err(start, format!("\"{}\" is no number", &rest[..n])),
            }
        } else if c.is_alphabetic() || c == '_' {
            let mut end = 0;
            let mut chars = rest.char_indices().peekable();
            while let Some((k, ch)) = chars.next() {
                let dash = ch == '-'
                    && dashes
                    && chars
                        .peek()
                        .is_some_and(|(_, n)| n.is_alphanumeric() || *n == '_');
                if ch.is_alphanumeric() || ch == '_' || dash {
                    end = k + ch.len_utf8();
                } else {
                    break;
                }
            }
            i += end;
            Tok::Ident(rest[..end].to_string())
        } else if c == '#' {
            let end = rest[1..]
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/')))
                .map_or(rest.len(), |e| e + 1);
            if end == 1 {
                return err(start, "A tag needs a name after the #");
            }
            i += end;
            Tok::Tag(rest[1..end].to_string())
        } else if let Some(sym) = SYMS.iter().find(|x| rest.starts_with(**x)) {
            i += sym.len();
            Tok::Sym(sym)
        } else {
            return err(start, format!("\"{c}\" is not expected here"));
        };
        out.push(Token {
            tok,
            range: start..i,
        });
    }
    out.push(Token {
        tok: Tok::End,
        range: s.len()..s.len(),
    });
    Ok(out)
}

pub struct Parser<'a> {
    pub src: &'a str,
    pub toks: Vec<Token>,
    pub at: usize,
    depth: usize,
    ops: usize,
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str, dashes: bool) -> Result<Parser<'a>, Error> {
        Ok(Parser {
            src,
            toks: tokens(src, dashes)?,
            at: 0,
            depth: 0,
            ops: 0,
        })
    }

    pub fn peek(&self) -> &Tok {
        &self.toks[self.at].tok
    }

    pub fn pos(&self) -> usize {
        self.toks[self.at].range.start
    }

    pub fn next(&mut self) -> Tok {
        let t = self.toks[self.at].tok.clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        t
    }

    pub fn sym(&mut self, s: &str) -> bool {
        let hit = matches!(self.peek(), Tok::Sym(x) if *x == s);
        if hit {
            self.next();
        }
        hit
    }

    /// Whether the token `ahead` of the next is the word `w`.
    pub fn is_word(&self, ahead: usize, w: &str) -> bool {
        matches!(self.toks.get(self.at + ahead).map(|t| &t.tok),
            Some(Tok::Ident(x)) if x.eq_ignore_ascii_case(w))
    }

    pub fn word(&mut self, w: &str) -> bool {
        let hit = self.is_word(0, w);
        if hit {
            self.next();
        }
        hit
    }

    /// The error of a token that does not fit.
    pub fn unexpected<T>(&self, wanted: &str) -> Result<T, Error> {
        let r = self.toks[self.at].range.clone();
        if *self.peek() == Tok::End {
            return err(r.start, format!("{wanted} is missing at the end"));
        }
        let found = &self.src[r.clone()];
        err(r.start, format!("{wanted} was expected, not \"{found}\""))
    }

    fn close(&mut self, s: &str) -> Result<(), Error> {
        if self.sym(s) {
            Ok(())
        } else {
            self.unexpected(&format!("\"{s}\""))
        }
    }

    /// An expression, up to what cannot be part of it.
    pub fn expr(&mut self) -> Result<Expr, Error> {
        if self.depth == 0 {
            self.ops = 0;
        }
        self.binary(0)
    }

    /// The operator that comes next, and how tightly it binds.
    fn operator(&self) -> Option<(Op, u8)> {
        Some(match self.peek() {
            Tok::Ident(w) if w.eq_ignore_ascii_case("or") => (Op::Or, 1),
            Tok::Ident(w) if w.eq_ignore_ascii_case("and") => (Op::And, 2),
            Tok::Sym(s) => match *s {
                "||" | "|" => (Op::Or, 1),
                "&&" | "&" => (Op::And, 2),
                "=" | "==" => (Op::Eq, 3),
                "!=" => (Op::Ne, 3),
                "<" => (Op::Lt, 4),
                "<=" => (Op::Le, 4),
                ">" => (Op::Gt, 4),
                ">=" => (Op::Ge, 4),
                "+" => (Op::Add, 5),
                "-" => (Op::Sub, 5),
                "*" => (Op::Mul, 6),
                "/" => (Op::Div, 6),
                "%" => (Op::Rem, 6),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn deeper(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return err(self.pos(), "The expression is nested too deeply");
        }
        Ok(())
    }

    fn count_op(&mut self) -> Result<(), Error> {
        self.ops += 1;
        if self.ops > MAX_OPS {
            return err(self.pos(), "The expression is too long");
        }
        Ok(())
    }

    fn binary(&mut self, min: u8) -> Result<Expr, Error> {
        self.deeper()?;
        let mut left = self.unary()?;
        while let Some((op, power)) = self.operator() {
            if power <= min {
                break;
            }
            self.count_op()?;
            self.next();
            let right = self.binary(power)?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        // `not x`, but a property may be called "not" too
        let not_word = self.is_word(0, "not")
            && matches!(
                self.toks.get(self.at + 1).map(|t| &t.tok),
                Some(Tok::Ident(_) | Tok::Sym("(" | "!") | Tok::Str(_) | Tok::Num(_))
            );
        if not_word || matches!(self.peek(), Tok::Sym("!")) {
            self.next();
            self.deeper()?;
            let e = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Not(Box::new(e)));
        }
        if self.sym("-") {
            self.deeper()?;
            let e = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Neg(Box::new(e)));
        }
        let mut e = self.primary()?;
        loop {
            if self.sym(".") {
                self.count_op()?;
                let at = self.pos();
                let Tok::Ident(name) = self.peek().clone() else {
                    return self.unexpected("A name after the \".\"");
                };
                self.next();
                if self.sym("(") {
                    let mut args = vec![e];
                    args.extend(self.args(")")?);
                    e = call(at, &name, args)?;
                } else {
                    e = Expr::Member(Box::new(e), name);
                }
            } else if self.sym("[") {
                self.count_op()?;
                let i = self.expr_inside()?;
                self.close("]")?;
                e = Expr::Index(Box::new(e), Box::new(i));
            } else {
                return Ok(e);
            }
        }
    }

    fn expr_inside(&mut self) -> Result<Expr, Error> {
        self.binary(0)
    }

    /// Values separated by commas, up to `close`.
    fn args(&mut self, close: &str) -> Result<Vec<Expr>, Error> {
        let mut out = Vec::new();
        if self.sym(close) {
            return Ok(out);
        }
        loop {
            out.push(self.expr_inside()?);
            if self.sym(close) {
                return Ok(out);
            }
            if !self.sym(",") {
                return self.unexpected(&format!("\",\" or \"{close}\""));
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let at = self.pos();
        match self.peek().clone() {
            Tok::Num(n) => {
                self.next();
                Ok(Expr::Lit(Value::Num(n)))
            }
            Tok::Str(s) => {
                self.next();
                Ok(Expr::Lit(Value::Str(s)))
            }
            Tok::Tag(t) => {
                self.next();
                Ok(Expr::Lit(Value::Str(format!("#{t}"))))
            }
            Tok::Link(l) => {
                self.next();
                match super::value::Link::parse(&l) {
                    Some(l) => Ok(Expr::Lit(Value::Link(l))),
                    None => err(at, format!("{l} is no link")),
                }
            }
            Tok::Sym("(") => {
                self.next();
                let e = self.expr_inside()?;
                self.close(")")?;
                Ok(e)
            }
            Tok::Sym("[") => {
                self.next();
                Ok(Expr::List(self.args("]")?))
            }
            Tok::Ident(name) => {
                self.next();
                if self.sym("(") {
                    return self.call_args(at, &name);
                }
                Ok(match name.as_str() {
                    "true" | "True" | "TRUE" => Expr::Lit(Value::Bool(true)),
                    "false" | "False" | "FALSE" => Expr::Lit(Value::Bool(false)),
                    "null" | "NULL" => Expr::Lit(Value::Null),
                    _ => Expr::Var(name),
                })
            }
            _ => self.unexpected("A value"),
        }
    }

    /// The arguments of `name(`. Dataview writes `date(today)`,
    /// `date(2026-12-24)` and `dur(7 days)` without quotes.
    fn call_args(&mut self, at: usize, name: &str) -> Result<Expr, Error> {
        let lower = name.to_lowercase();
        if lower == "filter" || lower == "map" {
            return err(at, format!("{name}() is not supported in queries"));
        }
        if matches!(lower.as_str(), "date" | "dur" | "duration") {
            let from = self.at;
            let start = self.pos();
            let mut end = start;
            while !matches!(self.peek(), Tok::Sym(")") | Tok::End) {
                end = self.toks[self.at].range.end;
                self.next();
            }
            let raw = self.src[start..end].trim();
            let date_word = matches!(
                raw.to_lowercase().as_str(),
                "today"
                    | "now"
                    | "tomorrow"
                    | "yesterday"
                    | "sow"
                    | "eow"
                    | "som"
                    | "eom"
                    | "soy"
                    | "eoy"
            );
            let literal = if lower == "date" {
                date_word || super::value::parse_date(raw).is_some()
            } else {
                super::value::parse_dur(raw).is_some()
            };
            if literal && self.sym(")") {
                let raw = if date_word {
                    raw.to_lowercase()
                } else {
                    raw.to_string()
                };
                return call(at, name, vec![Expr::Lit(Value::Str(raw))]);
            }
            self.at = from;
        }
        let args = self.args(")")?;
        call(at, name, args)
    }

    /// Nothing may be left.
    pub fn done(&self) -> Result<(), Error> {
        if *self.peek() == Tok::End {
            Ok(())
        } else {
            self.unexpected("The end")
        }
    }
}

/// The functions: name, and how many arguments they take (the receiver of
/// a method included).
const FUNCTIONS: &[(&str, usize, usize)] = &[
    ("abs", 1, 1),
    ("aslink", 1, 2),
    ("average", 1, 99),
    ("ceil", 1, 1),
    ("choice", 3, 3),
    ("contains", 2, 2),
    ("containsall", 2, 99),
    ("containsany", 2, 99),
    ("date", 1, 1),
    ("dateformat", 2, 2),
    ("default", 2, 2),
    ("dur", 1, 1),
    ("duration", 1, 1),
    ("endswith", 2, 2),
    ("first", 1, 1),
    ("flat", 1, 2),
    ("floor", 1, 1),
    ("format", 2, 2),
    ("hasLink", 2, 2),
    ("hasProperty", 2, 2),
    ("hasTag", 2, 99),
    ("icontains", 2, 2),
    ("if", 2, 3),
    ("inFolder", 2, 2),
    ("isEmpty", 1, 1),
    ("isTruthy", 1, 1),
    ("join", 1, 2),
    ("last", 1, 1),
    ("length", 1, 1),
    ("link", 1, 2),
    ("list", 0, 99),
    ("lower", 1, 1),
    ("max", 1, 99),
    ("min", 1, 99),
    ("nonnull", 1, 1),
    ("now", 0, 0),
    ("number", 1, 1),
    ("regexmatch", 2, 2),
    ("regexreplace", 3, 3),
    ("relative", 1, 1),
    ("replace", 3, 3),
    ("reverse", 1, 1),
    ("round", 1, 2),
    ("slice", 2, 3),
    ("sort", 1, 1),
    ("split", 2, 2),
    ("startswith", 2, 2),
    ("string", 1, 1),
    ("striptime", 1, 1),
    ("sum", 1, 99),
    ("title", 1, 1),
    ("today", 0, 0),
    ("toFixed", 2, 2),
    ("toString", 1, 1),
    ("trim", 1, 1),
    ("typeof", 1, 1),
    ("unique", 1, 1),
    ("upper", 1, 1),
];

/// A call of a function there is, by its lower-case name.
fn call(at: usize, name: &str, args: Vec<Expr>) -> Result<Expr, Error> {
    let lower = name.to_lowercase();
    if lower == "filter" || lower == "map" {
        return err(at, format!("{name}() is not supported in queries"));
    }
    let Some((known, min, max)) = FUNCTIONS
        .iter()
        .find(|(n, _, _)| n.eq_ignore_ascii_case(&lower))
    else {
        return err(at, format!("There is no function {name}()"));
    };
    if args.len() < *min || args.len() > *max {
        return err(at, format!("{known}() does not take {} values", args.len()));
    }
    Ok(Expr::Call(lower, args))
}

/// The whole of `src` as one expression.
pub fn parse(src: &str, dashes: bool) -> Result<Expr, Error> {
    let mut p = Parser::new(src, dashes)?;
    let e = p.expr()?;
    p.done()?;
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(s: &str) -> Box<Expr> {
        Box::new(Expr::Var(s.into()))
    }

    #[test]
    fn precedence() {
        let e = parse("a or b and not c = 1", true).unwrap();
        let Expr::Bin(Op::Or, a, rest) = e else {
            panic!()
        };
        assert_eq!(a, var("a"));
        assert!(matches!(*rest, Expr::Bin(Op::And, _, _)));
        // left to right
        assert_eq!(
            parse("a - b - c", true).unwrap(),
            Expr::Bin(
                Op::Sub,
                Box::new(Expr::Bin(Op::Sub, var("a"), var("b"))),
                var("c")
            )
        );
        assert_eq!(parse("due-date", true).unwrap(), *var("due-date"));
        assert_eq!(
            parse("a-b", false).unwrap(),
            Expr::Bin(Op::Sub, var("a"), var("b"))
        );
    }

    #[test]
    fn methods_are_functions() {
        assert_eq!(
            parse("tags.contains('x')", false).unwrap(),
            parse("contains(tags, \"x\")", true).unwrap()
        );
        let e = parse("note[\"due date\"]", false).unwrap();
        assert_eq!(e.property(), Some("due date"));
        assert_eq!(parse("file.name", true).unwrap().property(), None);
        assert!(parse("length(rows.file.link)", true).unwrap().uses("rows"));
    }

    #[test]
    fn unquoted_dates() {
        let lit = |s: &str| vec![Expr::Lit(Value::Str(s.into()))];
        assert_eq!(
            parse("date(today)", true).unwrap(),
            Expr::Call("date".into(), lit("today"))
        );
        assert_eq!(
            parse("date(2026-12-24)", true).unwrap(),
            Expr::Call("date".into(), lit("2026-12-24"))
        );
        assert_eq!(
            parse("dur(1 week)", true).unwrap(),
            Expr::Call("dur".into(), lit("1 week"))
        );
        assert_eq!(
            parse("date(due)", true).unwrap(),
            Expr::Call("date".into(), vec![*var("due")])
        );
    }

    #[test]
    fn errors_say_where() {
        let e = |s: &str| parse(s, true).unwrap_err();
        assert_eq!(e("a = ").message, "A value is missing at the end");
        assert_eq!(e("foo(1)").message, "There is no function foo()");
        assert_eq!(e("a = \"x").at, 4);
        assert_eq!(e("a b").at, 2);
        assert_eq!(e("length()").message, "length() does not take 0 values");
        assert!(parse(&"(".repeat(5000), true).is_err());
        assert!(parse(&"!".repeat(5000), true).is_err());
        assert!(parse(&format!("a{}", "+a".repeat(5000)), true).is_err());
    }
}
