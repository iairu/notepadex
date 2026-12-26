//! The formulas of the CSV table: cells whose text starts with `=`, as
//! Excel, LibreOffice and Google Sheets write them. The file keeps the
//! formula; the table shows its result.
//!
//! `A1` is the first field of the first record. Arguments are separated by
//! commas or semicolons, `$` keeps a reference in place when it is copied.

use super::edits::At;
use super::records::Parsed;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;

/// Longer formulas are not worked out: evaluating goes as deep as they are
/// long.
const MAX_TOKENS: usize = 500;
const MAX_NESTING: usize = 32;
/// The cells all formulas of a file may read together, so that a file full
/// of long sums can't hold up the window.
const MAX_READS: usize = 30_000_000;

pub fn is_formula(text: &str) -> bool {
    text.len() > 1 && text.starts_with('=')
}

// ----- numbers ----------------------------------------------------------

/// A cell's text as a number: thousands separators, a currency sign and a
/// percent sign are understood. `comma`: the file writes decimals `2,5`.
pub fn number(text: &str, comma: bool) -> Option<f64> {
    let t = text.trim();
    // most cells that aren't numbers are told apart by their first character
    let first = t.chars().next()?;
    if !(first.is_ascii_digit() || "+-.,$€£".contains(first)) {
        return None;
    }
    let (t, percent) = match t.strip_suffix('%') {
        Some(t) => (t.trim_end(), true),
        None => (t, false),
    };
    let (t, minus) = match t.strip_prefix('-') {
        Some(t) => (t, true),
        None => (t.strip_prefix('+').unwrap_or(t), false),
    };
    let money = ['$', '€', '£'];
    let t = t.strip_prefix(money).unwrap_or(t);
    let t = t.strip_suffix(money).unwrap_or(t).trim();
    if !t.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    let (point, group) = if comma { (',', '.') } else { ('.', ',') };
    let (whole, rest) = match t.find(point) {
        Some(i) => (&t[..i], &t[i + 1..]),
        None => (t, ""),
    };
    let grouped = |c: char| c == group || matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '_' | '\'');
    let mut plain = String::with_capacity(t.len());
    if whole.contains(grouped) {
        let mut parts = whole.split(grouped);
        let head = parts.next()?;
        if head.is_empty() || head.len() > 3 {
            return None;
        }
        plain.push_str(head);
        for p in parts {
            if p.len() != 3 {
                return None;
            }
            plain.push_str(p);
        }
    } else {
        plain.push_str(whole);
    }
    if t.contains(point) {
        plain.push('.');
        plain.push_str(rest);
    }
    let ok = |c: char| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-');
    if !plain.chars().all(ok) {
        return None;
    }
    let v: f64 = plain.parse().ok().filter(|v: &f64| v.is_finite())?;
    let v = if minus { -v } else { v };
    Some(if percent { v / 100.0 } else { v })
}

/// [`decimal_comma`] looks at so many records.
pub const COMMA_ROWS: usize = 2000;

/// Whether the numbers of a table are written with a decimal comma: told by
/// those that can only be read one way, else by the delimiter.
pub fn decimal_comma(values: &Parsed, delim: char) -> bool {
    let (mut comma, mut point) = (0usize, 0usize);
    let first = values.records().take(COMMA_ROWS);
    for v in first.flat_map(|r| (0..r.len()).map(move |c| r.text(c))) {
        let t = v.trim().trim_matches(['$', '€', '£', '%', '-', '+', ' ']);
        if !t.starts_with(|c: char| c.is_ascii_digit())
            || !t.chars().all(|c| c.is_ascii_digit() || ".,".contains(c))
        {
            continue;
        }
        let Some(last) = t.rfind(['.', ',']) else {
            continue;
        };
        let mark = &t[last..=last];
        // 1,234 may be either; 1,5 and 1.234,567 may not
        let sure = t.len() - last - 1 != 3 || t[..last].contains(['.', ',']);
        if !sure || t.matches(mark).count() > 1 {
            continue;
        }
        if mark == "," {
            comma += 1;
        } else {
            point += 1;
        }
    }
    comma > point || (comma == point && delim == ';')
}

/// A result as text, to the 15 digits a spreadsheet shows.
pub fn show_number(v: f64, comma: bool) -> String {
    let v: f64 = format!("{v:.14e}").parse().unwrap_or(v);
    let v = if v == 0.0 { 0.0 } else { v };
    let size = v.abs();
    let s = if size != 0.0 && !(1e-9..1e15).contains(&size) {
        format!("{v:e}").replace('e', "E")
    } else {
        format!("{v}")
    };
    if comma {
        s.replace('.', ",")
    } else {
        s
    }
}

// ----- reading a formula ------------------------------------------------

/// A reference to a cell, `$` before what stays when it is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ref {
    pub row: usize,
    pub col: usize,
    pub fixed_row: bool,
    pub fixed_col: bool,
}

/// `A1`, `A1:B9`, or whole columns `A:B`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Cell(Ref),
    Range(Ref, Ref),
    Columns(Ref, Ref),
}

impl Area {
    fn rows(&self) -> RangeInclusive<usize> {
        match self {
            Area::Cell(a) => a.row..=a.row,
            Area::Range(a, b) => a.row.min(b.row)..=a.row.max(b.row),
            Area::Columns(..) => 0..=usize::MAX,
        }
    }

    fn cols(&self) -> RangeInclusive<usize> {
        match self {
            Area::Cell(a) => a.col..=a.col,
            Area::Range(a, b) | Area::Columns(a, b) => a.col.min(b.col)..=a.col.max(b.col),
        }
    }

    fn write(&self) -> String {
        let dollar = |fixed| if fixed { "$" } else { "" };
        let col = |r: &Ref| format!("{}{}", dollar(r.fixed_col), super::column_name(r.col));
        let cell = |r: &Ref| format!("{}{}{}", col(r), dollar(r.fixed_row), r.row + 1);
        match self {
            Area::Cell(a) => cell(a),
            Area::Range(a, b) => format!("{}:{}", cell(a), cell(b)),
            Area::Columns(a, b) => format!("{}:{}", col(a), col(b)),
        }
    }
}

/// The name of a cell: `B3`.
pub fn cell_name(row: usize, col: usize) -> String {
    format!("{}{}", super::column_name(col), row + 1)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Text(String),
    Bool(bool),
    Area(Area),
    /// An error written in the formula, `#REF!`.
    Error(&'static str),
    /// The name of a function, before its parenthesis.
    Func(String),
    /// A name that means nothing here.
    Name,
    Op(&'static str),
}

const ERRORS: [&str; 7] = [
    "#REF!", "#DIV/0!", "#VALUE!", "#NAME?", "#NUM!", "#N/A", "#CYCLE!",
];
const OPS: [&str; 18] = [
    "<=", ">=", "<>", "+", "-", "*", "/", "^", "&", "=", "<", ">", "(", ")", ",", ";", "%", ":",
];

/// `$B$3` (or `$B`, with a row of `None`).
fn parse_ref(word: &str) -> Option<(Ref, bool)> {
    let (fixed_col, rest) = match word.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, word),
    };
    let letters = rest.chars().take_while(char::is_ascii_alphabetic).count();
    if letters == 0 || letters > 3 {
        return None;
    }
    let col = rest[..letters].bytes().fold(0usize, |c, b| {
        c * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1
    }) - 1;
    let rest = &rest[letters..];
    let mut r = Ref {
        row: 0,
        col,
        fixed_row: false,
        fixed_col,
    };
    if rest.is_empty() {
        return Some((r, false));
    }
    let digits = match rest.strip_prefix('$') {
        Some(d) => {
            r.fixed_row = true;
            d
        }
        None => rest,
    };
    if digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    r.row = digits.parse::<usize>().ok()?.checked_sub(1)?;
    Some((r, true))
}

/// The tokens of a formula (without its `=`) and where they are.
fn tokens(s: &str, comma: bool) -> Option<Vec<(Tok, std::ops::Range<usize>)>> {
    let b = s.as_bytes();
    let mut out: Vec<(Tok, std::ops::Range<usize>)> = Vec::new();
    let mut i = 0;
    let word_char = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'.');
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if out.len() >= MAX_TOKENS {
            return None;
        }
        let start = i;
        let digit = |k: usize| b.get(k).is_some_and(u8::is_ascii_digit);
        let point = |k: usize| {
            b.get(k) == Some(&b'.') || (comma && b.get(k) == Some(&b',') && digit(k + 1))
        };
        let tok = if c == b'"' {
            let mut text = String::new();
            i += 1;
            loop {
                let end = i + s[i..].find('"')?;
                text.push_str(&s[i..end]);
                i = end + 1;
                if b.get(i) != Some(&b'"') {
                    break;
                }
                text.push('"');
                i += 1;
            }
            Tok::Text(text)
        } else if c.is_ascii_digit() || (c == b'.' && digit(i + 1)) {
            while digit(i) {
                i += 1;
            }
            if point(i) {
                i += 1;
                while digit(i) {
                    i += 1;
                }
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
                if digit(i + 1 + sign) {
                    i += 1 + sign;
                    while digit(i) {
                        i += 1;
                    }
                }
            }
            Tok::Num(s[start..i].replace(',', ".").parse().ok()?)
        } else if c == b'#' {
            let e = ERRORS.iter().find(|e| s[i..].starts_with(**e))?;
            i += e.len();
            Tok::Error(e)
        } else if word_char(c) {
            while i < b.len() && word_char(b[i]) {
                i += 1;
            }
            let word = &s[start..i];
            if b.get(i) == Some(&b'(') {
                Tok::Func(word.to_ascii_uppercase())
            } else if word.eq_ignore_ascii_case("true") || word.eq_ignore_ascii_case("false") {
                Tok::Bool(word.eq_ignore_ascii_case("true"))
            } else {
                match parse_ref(word) {
                    Some((r, true)) => Tok::Area(Area::Cell(r)),
                    // a column alone: only `A:B` means something
                    Some((r, false)) => Tok::Area(Area::Columns(r, r)),
                    None => Tok::Name,
                }
            }
        } else {
            let op = OPS.iter().find(|o| s[i..].starts_with(**o))?;
            i += op.len();
            Tok::Op(op)
        };
        out.push((tok, start..i));
    }
    // `A1 : B2` into one
    let mut joined: Vec<(Tok, std::ops::Range<usize>)> = Vec::with_capacity(out.len());
    let mut it = out.into_iter().peekable();
    while let Some((tok, at)) = it.next() {
        let Tok::Area(a) = tok else {
            joined.push((tok, at));
            continue;
        };
        if !matches!(it.peek(), Some((Tok::Op(":"), _))) {
            let lone = matches!(a, Area::Columns(..));
            joined.push((if lone { Tok::Name } else { Tok::Area(a) }, at));
            continue;
        }
        it.next();
        let (Tok::Area(z), end) = it.next()? else {
            return None;
        };
        let area = match (a, z) {
            (Area::Cell(a), Area::Cell(z)) => Area::Range(a, z),
            (Area::Columns(a, _), Area::Columns(z, _)) => Area::Columns(a, z),
            _ => return None,
        };
        joined.push((Tok::Area(area), at.start..end.end));
    }
    Some(joined)
}

/// `formula` with its references changed by `f` (`None`: what it refers to
/// is gone, `#REF!`). `None` when nothing changes.
pub fn rewrite(formula: &str, comma: bool, f: impl Fn(Area) -> Option<Area>) -> Option<String> {
    if !is_formula(formula) {
        return None;
    }
    let body = &formula[1..];
    let mut out = String::from("=");
    let mut at = 0;
    let mut changed = false;
    for (tok, range) in tokens(body, comma)? {
        let Tok::Area(a) = tok else { continue };
        let new = f(a);
        if new == Some(a) {
            continue;
        }
        changed = true;
        out.push_str(&body[at..range.start]);
        match new {
            Some(a) => out.push_str(&a.write()),
            None => out.push_str("#REF!"),
        }
        at = range.end;
    }
    out.push_str(&body[at..]);
    changed.then_some(out)
}

/// `formula` as it is copied `rows` down and `cols` to the right.
pub fn copied(formula: &str, comma: bool, rows: isize, cols: isize) -> Option<String> {
    let go = |r: Ref, in_columns: bool| {
        let mut r = r;
        if !r.fixed_row && !in_columns {
            r.row = r.row.checked_add_signed(rows)?;
        }
        if !r.fixed_col {
            r.col = r.col.checked_add_signed(cols)?;
        }
        Some(r)
    };
    rewrite(formula, comma, |a| {
        Some(match a {
            Area::Cell(a) => Area::Cell(go(a, false)?),
            Area::Range(a, b) => Area::Range(go(a, false)?, go(b, false)?),
            Area::Columns(a, b) => Area::Columns(go(a, true)?, go(b, true)?),
        })
    })
}

/// Rows or columns added or taken away.
#[derive(Debug, Clone)]
pub enum Change {
    Insert {
        at: usize,
        count: usize,
    },
    /// Sorted.
    Delete(Vec<usize>),
}

impl Change {
    /// Where the row or column `i` is afterwards.
    pub fn moved(&self, i: usize) -> Option<usize> {
        match self {
            Change::Insert { at, count } => Some(if i >= *at { i + count } else { i }),
            Change::Delete(gone) => match gone.binary_search(&i) {
                Ok(_) => None,
                Err(before) => Some(i - before),
            },
        }
    }

    /// What is left of `a..=b`.
    fn moved_range(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        let (a, b, flip) = if a <= b { (a, b, false) } else { (b, a, true) };
        let (a, b) = match self {
            Change::Insert { .. } => (self.moved(a)?, self.moved(b)?),
            Change::Delete(gone) => {
                let i = gone.partition_point(|g| *g < a);
                let j = gone.partition_point(|g| *g <= b);
                if j - i == b - a + 1 {
                    return None;
                }
                (a - i, b - j)
            }
        };
        Some(if flip { (b, a) } else { (a, b) })
    }
}

/// `formula` after rows (or columns) of the table changed.
pub fn adjusted(formula: &str, comma: bool, rows: bool, change: &Change) -> Option<String> {
    let both = |mut a: Ref, mut b: Ref| {
        if rows {
            (a.row, b.row) = change.moved_range(a.row, b.row)?;
        } else {
            (a.col, b.col) = change.moved_range(a.col, b.col)?;
        }
        Some((a, b))
    };
    rewrite(formula, comma, |area| match area {
        Area::Cell(a) => both(a, a).map(|(a, _)| Area::Cell(a)),
        Area::Range(a, b) => both(a, b).map(|(a, b)| Area::Range(a, b)),
        Area::Columns(..) if rows => Some(area),
        Area::Columns(a, b) => both(a, b).map(|(a, b)| Area::Columns(a, b)),
    })
}

/// `formula` after the rows were put in another order: a reference to one
/// row goes with it, a range of several stays.
pub fn reordered(formula: &str, comma: bool, new_row: impl Fn(usize) -> usize) -> Option<String> {
    let go = |mut r: Ref| {
        r.row = new_row(r.row);
        r
    };
    rewrite(formula, comma, |area| {
        Some(match area {
            Area::Cell(a) => Area::Cell(go(a)),
            Area::Range(a, b) if a.row == b.row => Area::Range(go(a), go(b)),
            other => other,
        })
    })
}

// ----- the tree ---------------------------------------------------------

#[derive(Debug, Clone)]
enum Node {
    Num(f64),
    Text(String),
    Bool(bool),
    Error(&'static str),
    Area(Area),
    Neg(Box<Node>),
    Percent(Box<Node>),
    Bin(&'static str, Box<Node>, Box<Node>),
    Call(String, Vec<Node>),
    /// An argument left out: `IF(A1,,2)`.
    Nothing,
}

struct Parser {
    toks: std::iter::Peekable<std::vec::IntoIter<Tok>>,
    depth: usize,
}

fn power(op: &str) -> Option<u8> {
    Some(match op {
        "=" | "<>" | "<" | ">" | "<=" | ">=" => 1,
        "&" => 2,
        "+" | "-" => 3,
        "*" | "/" => 4,
        "^" => 5,
        _ => return None,
    })
}

impl Parser {
    fn op(&mut self, op: &str) -> bool {
        let is = matches!(self.toks.peek(), Some(Tok::Op(o)) if *o == op);
        if is {
            self.toks.next();
        }
        is
    }

    fn expr(&mut self, min: u8) -> Option<Node> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return None;
        }
        let mut left = self.unary()?;
        while let Some(Tok::Op(op)) = self.toks.peek() {
            let op = *op;
            let Some(p) = power(op).filter(|p| *p >= min) else {
                break;
            };
            self.toks.next();
            let right = self.expr(p + 1)?;
            left = Node::Bin(op, Box::new(left), Box::new(right));
        }
        self.depth -= 1;
        Some(left)
    }

    /// Signs bind tighter than `^`, as in Excel: `-2^2` is 4.
    fn unary(&mut self) -> Option<Node> {
        let mut minus = false;
        loop {
            if self.op("-") {
                minus = !minus;
            } else if !self.op("+") {
                break;
            }
        }
        let mut n = self.atom()?;
        while self.op("%") {
            n = Node::Percent(Box::new(n));
        }
        Some(if minus { Node::Neg(Box::new(n)) } else { n })
    }

    fn atom(&mut self) -> Option<Node> {
        Some(match self.toks.next()? {
            Tok::Num(v) => Node::Num(v),
            Tok::Text(t) => Node::Text(t),
            Tok::Bool(b) => Node::Bool(b),
            Tok::Area(a) => Node::Area(a),
            Tok::Error(e) => Node::Error(e),
            Tok::Name => Node::Error("#NAME?"),
            Tok::Func(name) => {
                self.toks.next();
                let mut args = Vec::new();
                if !self.op(")") {
                    loop {
                        let empty = matches!(self.toks.peek(), Some(Tok::Op("," | ";" | ")")));
                        args.push(if empty { Node::Nothing } else { self.expr(0)? });
                        if self.op(")") {
                            break;
                        }
                        if !self.op(",") && !self.op(";") {
                            return None;
                        }
                    }
                }
                Node::Call(name, args)
            }
            Tok::Op("(") => {
                let n = self.expr(0)?;
                if !self.op(")") {
                    return None;
                }
                n
            }
            Tok::Op(_) => return None,
        })
    }
}

fn parse(formula: &str, comma: bool) -> Option<(Node, Vec<Area>)> {
    let toks: Vec<Tok> = tokens(&formula[1..], comma)?
        .into_iter()
        .map(|t| t.0)
        .collect();
    let mut areas: Vec<Area> = toks
        .iter()
        .filter_map(|t| match t {
            Tok::Area(a) => Some(*a),
            _ => None,
        })
        .collect();
    let mut p = Parser {
        toks: toks.into_iter().peekable(),
        depth: 0,
    };
    let node = p.expr(0)?;
    if p.toks.next().is_some() {
        return None;
    }
    summed(&node, &mut areas);
    Some((node, areas))
}

/// Adds the cells that SUMIF and AVERAGEIF add up: as many as they compare,
/// however few are written.
fn summed(node: &Node, areas: &mut Vec<Area>) {
    match node {
        Node::Neg(a) | Node::Percent(a) => summed(a, areas),
        Node::Bin(_, a, b) => {
            summed(a, areas);
            summed(b, areas);
        }
        Node::Call(name, args) => {
            args.iter().for_each(|a| summed(a, areas));
            let ("SUMIF" | "AVERAGEIF", [Node::Area(a), _, Node::Area(of)]) =
                (name.as_str(), args.as_slice())
            else {
                return;
            };
            let (rows, cols) = (of.rows(), of.cols());
            let height = a.rows().end() - a.rows().start();
            let width = a.cols().end() - a.cols().start();
            let corner = |row, col| Ref {
                row,
                col,
                fixed_row: false,
                fixed_col: false,
            };
            areas.push(Area::Range(
                corner(*rows.start(), *cols.start()),
                corner(rows.start().saturating_add(height), cols.start() + width),
            ));
        }
        _ => {}
    }
}

// ----- working it out ---------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Empty,
    Num(f64),
    Text(String),
    Bool(bool),
    Error(&'static str),
}

/// What a formula shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub text: String,
    pub number: Option<f64>,
    /// Why there is no result.
    pub error: Option<&'static str>,
    kind: Kind,
}

/// What a result is, besides its text.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Empty,
    Num,
    Text,
    Bool,
    Error(&'static str),
}

impl Shown {
    /// The result somebody else worked out.
    pub fn given(text: String, number: Option<f64>) -> Shown {
        let kind = number.map_or(Kind::Text, |_| Kind::Num);
        Shown {
            text,
            number,
            error: None,
            kind,
        }
    }

    fn value(&self) -> Value {
        match self.kind {
            Kind::Empty => Value::Empty,
            Kind::Num => Value::Num(self.number.unwrap_or(0.0)),
            Kind::Text => Value::Text(self.text.clone()),
            Kind::Bool => Value::Bool(self.text == "TRUE"),
            Kind::Error(e) => Value::Error(e),
        }
    }
}

fn explain(error: &str) -> &'static str {
    match error {
        "#REF!" => "The formula refers to a cell that is gone",
        "#DIV/0!" => "The formula divides by zero, or averages no numbers",
        "#VALUE!" => "The formula calculates with a text",
        "#NAME?" => "The formula uses a function or a name that is not known here",
        "#NUM!" => "The result is not a number that can be shown",
        "#CYCLE!" => "The formula refers to itself",
        "#LIMIT!" => "The formulas of this file read too many cells",
        _ => "The formula has no result",
    }
}

/// What a cell of the file is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Plain {
    Empty,
    Num(f64),
    Text,
    Formula,
}

pub fn plain(text: &str, comma: bool) -> Plain {
    if is_formula(text) {
        return Plain::Formula;
    }
    match text.trim() {
        "" => Plain::Empty,
        t => number(t, comma).map_or(Plain::Text, Plain::Num),
    }
}

/// The cells formulas are worked out from.
pub trait Cells {
    fn rows(&self) -> usize;
    fn cols(&self) -> usize;
    fn text(&self, r: usize, c: usize) -> &str;
    /// Cells that are not there are empty.
    fn plain(&self, r: usize, c: usize) -> Plain;
    /// Gives `f` the cells `rows` of a column.
    fn column(
        &self,
        c: usize,
        rows: Range<usize>,
        f: &mut dyn FnMut(usize, Plain) -> Res<()>,
    ) -> Res<()>;
    /// Where the formulas are, in order.
    fn formulas(&self) -> Vec<At>;
}

/// Cells that are lists of texts.
struct Lists<'a> {
    values: &'a [Vec<String>],
    comma: bool,
    cols: usize,
    /// The columns that were asked for, read once.
    columns: RefCell<HashMap<usize, Rc<Vec<Plain>>>>,
}

impl Lists<'_> {
    fn read(&self, c: usize) -> Rc<Vec<Plain>> {
        let read = |r: usize| plain(self.text(r, c), self.comma);
        let mut columns = self.columns.borrow_mut();
        let new = || Rc::new((0..self.values.len()).map(read).collect());
        columns.entry(c).or_insert_with(new).clone()
    }
}

impl Cells for Lists<'_> {
    fn rows(&self) -> usize {
        self.values.len()
    }

    fn cols(&self) -> usize {
        self.cols
    }

    fn text(&self, r: usize, c: usize) -> &str {
        let row = self.values.get(r);
        row.and_then(|v| v.get(c)).map_or("", String::as_str)
    }

    fn plain(&self, r: usize, c: usize) -> Plain {
        self.read(c).get(r).copied().unwrap_or(Plain::Empty)
    }

    fn column(
        &self,
        c: usize,
        rows: Range<usize>,
        f: &mut dyn FnMut(usize, Plain) -> Res<()>,
    ) -> Res<()> {
        let column = self.read(c);
        rows.into_iter().try_for_each(|r| f(r, column[r]))
    }

    fn formulas(&self) -> Vec<At> {
        let mut all = Vec::new();
        for (r, row) in self.values.iter().enumerate() {
            let found = row.iter().enumerate().filter(|(_, v)| is_formula(v));
            all.extend(found.map(|(c, _)| (r, c)));
        }
        all
    }
}

struct Sheet<'a> {
    cells: &'a dyn Cells,
    comma: bool,
    /// The formulas that are worked out, by column and in order of the rows:
    /// their row, and their number.
    formulas: HashMap<usize, Vec<(usize, usize)>>,
    results: Vec<Option<Value>>,
    /// The results of the other formulas.
    known: &'a HashMap<At, Shown>,
    reads: Cell<usize>,
}

pub type Res<T> = Result<T, &'static str>;

impl Sheet<'_> {
    fn read(&self, cells: usize) -> Res<()> {
        self.reads.set(self.reads.get().saturating_add(cells));
        if self.reads.get() > MAX_READS {
            Err("#LIMIT!")
        } else {
            Ok(())
        }
    }

    fn cell(&self, r: usize, c: usize, plain: Plain) -> Value {
        match plain {
            Plain::Empty => Value::Empty,
            Plain::Num(v) => Value::Num(v),
            Plain::Text => Value::Text(self.cells.text(r, c).to_string()),
            Plain::Formula => {
                let found = self.formulas.get(&c).and_then(|f| {
                    let i = f.binary_search_by_key(&r, |f| f.0).ok()?;
                    Some(f[i].1)
                });
                match found {
                    Some(i) => self.results[i].clone(),
                    None => self.known.get(&(r, c)).map(Shown::value),
                }
                .unwrap_or(Value::Error("#CYCLE!"))
            }
        }
    }

    /// The rows and columns of an area that are in the table.
    fn clip(&self, a: &Area) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let clip = |r: RangeInclusive<usize>, n: usize| {
            let start = (*r.start()).min(n);
            start..r.end().saturating_add(1).min(n).max(start)
        };
        (
            clip(a.rows(), self.cells.rows()),
            clip(a.cols(), self.cells.cols()),
        )
    }

    /// Every cell of an argument, as `f` sees it: whether it comes from the
    /// table, where a text is passed over.
    fn each(&self, n: &Node, f: &mut dyn FnMut(Value, bool) -> Res<()>) -> Res<()> {
        let Node::Area(a) = n else {
            return f(self.eval(n)?, false);
        };
        let (rows, cols) = self.clip(a);
        self.read(rows.len() * cols.len())?;
        for c in cols {
            self.cells.column(c, rows.clone(), &mut |r, plain| {
                f(self.cell(r, c, plain), true)
            })?;
        }
        Ok(())
    }

    fn numbers(&self, args: &[Node]) -> Res<Vec<f64>> {
        let mut out = Vec::new();
        for a in args {
            self.each(a, &mut |v, in_table| {
                match v {
                    Value::Num(v) => out.push(v),
                    Value::Error(e) => return Err(e),
                    Value::Empty => {}
                    _ if in_table => {}
                    v => out.push(self.num(v)?),
                }
                Ok(())
            })?;
        }
        Ok(out)
    }

    fn num(&self, v: Value) -> Res<f64> {
        match v {
            Value::Empty => Ok(0.0),
            Value::Num(v) => Ok(v),
            Value::Bool(b) => Ok(f64::from(u8::from(b))),
            Value::Text(t) => number(&t, self.comma).ok_or("#VALUE!"),
            Value::Error(e) => Err(e),
        }
    }

    fn text(&self, v: Value) -> Res<String> {
        Ok(match v {
            Value::Empty => String::new(),
            Value::Num(v) => show_number(v, self.comma),
            Value::Bool(b) => if b { "TRUE" } else { "FALSE" }.to_string(),
            Value::Text(t) => t,
            Value::Error(e) => return Err(e),
        })
    }

    fn truth(&self, v: Value) -> Res<bool> {
        match v {
            Value::Text(t) if t.eq_ignore_ascii_case("true") => Ok(true),
            Value::Text(t) if t.eq_ignore_ascii_case("false") => Ok(false),
            v => Ok(self.num(v)? != 0.0),
        }
    }

    fn compare(&self, op: &str, a: Value, b: Value) -> Res<bool> {
        use std::cmp::Ordering;
        let rank = |v: &Value| match v {
            Value::Num(_) => 0,
            Value::Text(_) => 1,
            _ => 2,
        };
        // an empty cell equals 0 and ""
        let fill = |v: Value, other: &Value| match (v, other) {
            (Value::Empty, Value::Text(_)) => Value::Text(String::new()),
            (Value::Empty, Value::Bool(_)) => Value::Bool(false),
            (Value::Empty, _) => Value::Num(0.0),
            (v, _) => v,
        };
        let (a, b) = (fill(a.clone(), &b), fill(b, &a));
        let o = match (&a, &b) {
            (Value::Error(e), _) | (_, Value::Error(e)) => return Err(e),
            (Value::Num(a), Value::Num(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Value::Text(a), Value::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            _ => rank(&a).cmp(&rank(&b)),
        };
        Ok(match op {
            "=" => o.is_eq(),
            "<>" => o.is_ne(),
            "<" => o.is_lt(),
            ">" => o.is_gt(),
            "<=" => o.is_le(),
            _ => o.is_ge(),
        })
    }

    fn eval(&self, n: &Node) -> Res<Value> {
        let finite = |v: f64| {
            if v.is_finite() {
                Ok(Value::Num(v))
            } else {
                Err("#NUM!")
            }
        };
        match n {
            Node::Num(v) => Ok(Value::Num(*v)),
            Node::Text(t) => Ok(Value::Text(t.clone())),
            Node::Bool(b) => Ok(Value::Bool(*b)),
            Node::Nothing => Ok(Value::Empty),
            Node::Error(e) => Err(e),
            Node::Area(Area::Cell(a)) => {
                self.read(1)?;
                match self.cell(a.row, a.col, self.cells.plain(a.row, a.col)) {
                    Value::Error(e) => Err(e),
                    v => Ok(v),
                }
            }
            // several cells where one value is wanted
            Node::Area(_) => Err("#VALUE!"),
            Node::Neg(a) => Ok(Value::Num(-self.num(self.eval(a)?)?)),
            Node::Percent(a) => Ok(Value::Num(self.num(self.eval(a)?)? / 100.0)),
            Node::Bin(op, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                match *op {
                    "&" => Ok(Value::Text(self.text(a)? + &self.text(b)?)),
                    "+" | "-" | "*" | "/" | "^" => {
                        let (a, b) = (self.num(a)?, self.num(b)?);
                        finite(match *op {
                            "+" => a + b,
                            "-" => a - b,
                            "*" => a * b,
                            "/" if b == 0.0 => return Err("#DIV/0!"),
                            "/" => a / b,
                            _ => a.powf(b),
                        })
                    }
                    op => Ok(Value::Bool(self.compare(op, a, b)?)),
                }
            }
            Node::Call(name, args) => match self.call(name, args)? {
                Value::Num(v) => finite(v),
                v => Ok(v),
            },
        }
    }

    /// SUMIF, COUNTIF and AVERAGEIF: the numbers of `of` (or of `area`)
    /// where `area` meets the condition, and how many cells do.
    fn matching(&self, area: &Node, test: &Node, of: Option<&Node>) -> Res<(Vec<f64>, usize)> {
        let (Node::Area(a), Node::Area(of)) = (area, of.unwrap_or(area)) else {
            return Err("#VALUE!");
        };
        let test = self.eval(test)?;
        let (op, wanted) = match &test {
            Value::Text(t) => {
                let op = ["<=", ">=", "<>", "<", ">", "="]
                    .into_iter()
                    .find(|o| t.starts_with(o));
                let rest = &t[op.map_or(0, str::len)..];
                let v = number(rest, self.comma).map_or(Value::Text(rest.into()), Value::Num);
                (op.unwrap_or("="), v)
            }
            v => ("=", v.clone()),
        };
        let (rows, cols) = self.clip(a);
        self.read(rows.len() * cols.len())?;
        let mut out = Vec::new();
        let mut count = 0;
        for c in cols {
            let c2 = of.cols().start() + c - a.cols().start();
            self.cells.column(c, rows.clone(), &mut |r, plain| {
                let v = self.cell(r, c, plain);
                let same_kind = std::mem::discriminant(&v) == std::mem::discriminant(&wanted);
                let empty = v == Value::Empty && wanted == Value::Text(String::new());
                let ok = match op {
                    "=" => (same_kind || empty) && self.compare(op, v, wanted.clone())?,
                    "<>" => !(same_kind || empty) || self.compare(op, v, wanted.clone())?,
                    _ => same_kind && self.compare(op, v, wanted.clone())?,
                };
                if ok {
                    count += 1;
                    let r = of.rows().start() + r - a.rows().start();
                    match self.cell(r, c2, self.cells.plain(r, c2)) {
                        Value::Num(v) => out.push(v),
                        Value::Error(e) => return Err(e),
                        _ => {}
                    }
                }
                Ok(())
            })?;
        }
        Ok((out, count))
    }

    fn call(&self, name: &str, args: &[Node]) -> Res<Value> {
        let n = args.len();
        let need = |ok: bool| if ok { Ok(()) } else { Err("#VALUE!") };
        let num = |i: usize| self.num(self.eval(&args[i])?);
        let text = |i: usize| self.text(self.eval(&args[i])?);
        // a count of characters or digits
        let size = |i: usize, default: usize| -> Res<usize> {
            match args.get(i) {
                None => Ok(default),
                Some(_) => match num(i)? {
                    v if v < 0.0 => Err("#VALUE!"),
                    v => Ok(v as usize),
                },
            }
        };
        let sum = |v: &[f64]| v.iter().sum::<f64>();
        let average = |v: &[f64]| {
            if v.is_empty() {
                Err("#DIV/0!")
            } else {
                Ok(Value::Num(sum(v) / v.len() as f64))
            }
        };
        let round = |f: fn(f64) -> f64| -> Res<Value> {
            need(n == 1 || n == 2)?;
            let digits = if n == 2 { num(1)?.trunc() } else { 0.0 };
            let v = num(0)?;
            let by = 10f64.powi(digits.clamp(-300.0, 300.0) as i32);
            // 1.005 * 100 is 100.49999999999999: rounded as it is written
            let scaled: f64 = format!("{:.14e}", v * by).parse().unwrap_or(v * by);
            if !scaled.is_finite() {
                return Ok(Value::Num(v));
            }
            Ok(Value::Num(f(scaled) / by))
        };
        Ok(Value::Num(match name {
            "SUM" => sum(&self.numbers(args)?),
            "PRODUCT" => {
                let v = self.numbers(args)?;
                if v.is_empty() {
                    0.0
                } else {
                    v.iter().product()
                }
            }
            "AVERAGE" => return average(&self.numbers(args)?),
            "MIN" => self
                .numbers(args)?
                .into_iter()
                .reduce(f64::min)
                .unwrap_or(0.0),
            "MAX" => self
                .numbers(args)?
                .into_iter()
                .reduce(f64::max)
                .unwrap_or(0.0),
            "MEDIAN" => {
                let mut v = self.numbers(args)?;
                if v.is_empty() {
                    return Err("#NUM!");
                }
                v.sort_by(f64::total_cmp);
                let m = v.len() / 2;
                if v.len() % 2 == 1 {
                    v[m]
                } else {
                    (v[m - 1] + v[m]) / 2.0
                }
            }
            "COUNT" | "COUNTA" | "COUNTBLANK" => {
                let mut k = 0usize;
                for a in args {
                    self.each(a, &mut |v, _| {
                        k += usize::from(match name {
                            "COUNT" => matches!(v, Value::Num(_)),
                            "COUNTA" => v != Value::Empty,
                            _ => v == Value::Empty || v == Value::Text(String::new()),
                        });
                        Ok(())
                    })?;
                }
                k as f64
            }
            "SUMIF" | "AVERAGEIF" => {
                need(n == 2 || n == 3)?;
                let v = self.matching(&args[0], &args[1], args.get(2))?.0;
                if name == "AVERAGEIF" {
                    return average(&v);
                }
                sum(&v)
            }
            "COUNTIF" => {
                need(n == 2)?;
                self.matching(&args[0], &args[1], None)?.1 as f64
            }
            "ROUND" => return round(f64::round),
            "ROUNDUP" => return round(|v| v.abs().ceil().copysign(v)),
            "ROUNDDOWN" | "TRUNC" => return round(f64::trunc),
            "INT" => {
                need(n == 1)?;
                num(0)?.floor()
            }
            "ABS" => {
                need(n == 1)?;
                num(0)?.abs()
            }
            "SQRT" => {
                need(n == 1)?;
                num(0)?.sqrt()
            }
            "POWER" => {
                need(n == 2)?;
                num(0)?.powf(num(1)?)
            }
            "MOD" => {
                need(n == 2)?;
                let (a, b) = (num(0)?, num(1)?);
                if b == 0.0 {
                    return Err("#DIV/0!");
                }
                a - b * (a / b).floor()
            }
            "LEN" => {
                need(n == 1)?;
                text(0)?.chars().count() as f64
            }
            "IF" => {
                need(n == 2 || n == 3)?;
                let yes = self.truth(self.eval(&args[0])?)?;
                return match args.get(if yes { 1 } else { 2 }) {
                    Some(a) => self.eval(a),
                    None => Ok(Value::Bool(false)),
                };
            }
            "IFERROR" => {
                need(n == 2)?;
                return match self.eval(&args[0]) {
                    Err(e) if e != "#CYCLE!" && e != "#LIMIT!" => self.eval(&args[1]),
                    v => v,
                };
            }
            "AND" | "OR" => {
                need(n > 0)?;
                let (mut all, mut any) = (true, false);
                for a in args {
                    self.each(a, &mut |v, in_table| {
                        if in_table && matches!(v, Value::Empty | Value::Text(_)) {
                            return Ok(());
                        }
                        let v = self.truth(v)?;
                        all &= v;
                        any |= v;
                        Ok(())
                    })?;
                }
                return Ok(Value::Bool(if name == "AND" { all } else { any }));
            }
            "NOT" => {
                need(n == 1)?;
                return Ok(Value::Bool(!self.truth(self.eval(&args[0])?)?));
            }
            "CONCAT" | "CONCATENATE" => {
                let mut out = String::new();
                for a in args {
                    self.each(a, &mut |v, _| {
                        out.push_str(&self.text(v)?);
                        Ok(())
                    })?;
                }
                return Ok(Value::Text(out));
            }
            "UPPER" | "LOWER" | "TRIM" => {
                need(n == 1)?;
                let t = text(0)?;
                return Ok(Value::Text(match name {
                    "UPPER" => t.to_uppercase(),
                    "LOWER" => t.to_lowercase(),
                    _ => t.split_whitespace().collect::<Vec<_>>().join(" "),
                }));
            }
            "LEFT" | "RIGHT" => {
                need(n == 1 || n == 2)?;
                let (t, k) = (text(0)?, size(1, 1)?);
                let skip = if name == "LEFT" {
                    0
                } else {
                    t.chars().count().saturating_sub(k)
                };
                return Ok(Value::Text(t.chars().skip(skip).take(k).collect()));
            }
            "MID" => {
                need(n == 3)?;
                let (t, from, k) = (text(0)?, size(1, 1)?, size(2, 0)?);
                let from = from.checked_sub(1).ok_or("#VALUE!")?;
                return Ok(Value::Text(t.chars().skip(from).take(k).collect()));
            }
            _ => return Err("#NAME?"),
        }))
    }
}

/// The results of every formula in `values`, by row and column.
pub fn evaluate(values: &[Vec<String>], comma: bool) -> HashMap<At, Shown> {
    let lists = Lists {
        values,
        comma,
        cols: values.iter().map(Vec::len).max().unwrap_or(0),
        columns: RefCell::default(),
    };
    Formulas::new(&lists, comma).results
}

/// The formulas `todo` (in order) worked out; the results of the others are
/// `known`. With how many cells were read, and whether one of them refers to
/// itself or read too many.
fn work_out(
    cells: &dyn Cells,
    comma: bool,
    todo: &[At],
    known: &HashMap<At, Shown>,
    mut uses: impl FnMut(At, &[Area]),
) -> (Vec<Shown>, usize, bool) {
    let mut parsed: Vec<Option<(Node, Vec<Area>)>> = Vec::with_capacity(todo.len());
    let mut formulas: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    for (i, &(r, c)) in todo.iter().enumerate() {
        formulas.entry(c).or_default().push((r, i));
        let formula = parse(cells.text(r, c), comma);
        if let Some((_, areas)) = &formula {
            uses((r, c), areas);
        }
        parsed.push(formula);
    }
    let mut sheet = Sheet {
        cells,
        comma,
        formulas,
        results: vec![None; todo.len()],
        known,
        reads: Cell::new(0),
    };
    let mut faults = false;
    // each after those it needs, without recursion: a chain may be as long
    // as the file
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Open,
        Done,
    }
    let mut marks = vec![Mark::New; todo.len()];
    for first in 0..todo.len() {
        let mut stack = vec![first];
        while let Some(&i) = stack.last() {
            if marks[i] == Mark::Done {
                stack.pop();
                continue;
            }
            let Some((node, areas)) = &parsed[i] else {
                // no formula after all: a text
                let (r, c) = todo[i];
                sheet.results[i] = Some(Value::Text(cells.text(r, c).to_string()));
                marks[i] = Mark::Done;
                continue;
            };
            let mut fault = None;
            if marks[i] == Mark::New {
                marks[i] = Mark::Open;
                let before = stack.len();
                'areas: for a in areas {
                    let (rows, cols) = sheet.clip(a);
                    for c in cols {
                        let Some(column) = sheet.formulas.get(&c) else {
                            continue;
                        };
                        let from = column.partition_point(|f| f.0 < rows.start);
                        for &(_, j) in column[from..].iter().take_while(|f| f.0 < rows.end) {
                            if let Err(e) = sheet.read(1) {
                                fault = Some(e);
                                break 'areas;
                            }
                            match marks[j] {
                                Mark::New => stack.push(j),
                                Mark::Open => {
                                    fault = Some("#CYCLE!");
                                    break 'areas;
                                }
                                Mark::Done => {}
                            }
                        }
                    }
                }
                if fault.is_some() {
                    faults = true;
                    stack.truncate(before);
                } else if stack.len() > before {
                    continue;
                }
            }
            sheet.results[i] = Some(match fault {
                Some(e) => Value::Error(e),
                None => sheet.eval(node).unwrap_or_else(Value::Error),
            });
            marks[i] = Mark::Done;
            stack.pop();
        }
    }
    let results = std::mem::take(&mut sheet.results);
    let show = |(v, parsed): (Option<Value>, &Option<_>)| {
        let v = v.unwrap_or(Value::Empty);
        Shown {
            number: match v {
                Value::Num(v) => Some(v),
                _ => None,
            },
            error: match v {
                _ if parsed.is_none() => Some("This formula can't be read"),
                Value::Error(e) => Some(explain(e)),
                _ => None,
            },
            kind: match v {
                Value::Empty => Kind::Empty,
                Value::Num(_) => Kind::Num,
                Value::Text(_) => Kind::Text,
                Value::Bool(_) => Kind::Bool,
                Value::Error(e) => Kind::Error(e),
            },
            text: match v {
                Value::Error(e) => e.to_string(),
                // an empty cell referred to is a zero
                Value::Empty => "0".to_string(),
                v => sheet.text(v).unwrap_or_default(),
            },
        }
    };
    let shown = results.into_iter().zip(&parsed).map(show).collect();
    let reads = sheet.reads.get();
    (shown, reads, faults || reads > MAX_READS)
}

/// An area of so few cells is noted cell by cell in [`Uses`].
const FEW: usize = 16;
/// Looking for the formulas that a change reaches takes no more steps than
/// this: else all are worked out.
const MAX_STEPS: usize = 20_000_000;

/// Which formulas refer to a cell.
#[derive(Default)]
struct Uses {
    /// A cell, and a formula that refers to it; in order.
    cells: Vec<([u32; 2], [u32; 2])>,
    /// The larger areas.
    areas: Vec<(RangeInclusive<usize>, RangeInclusive<usize>, At)>,
}

impl Uses {
    fn add(&mut self, formula: At, areas: &[Area]) {
        let small = |(r, c): At| [r.min(u32::MAX as usize) as u32, c as u32];
        for a in areas {
            let (rows, cols) = (a.rows(), a.cols());
            let count = |r: &RangeInclusive<usize>| (r.end() - r.start()).saturating_add(1);
            if count(&rows).saturating_mul(count(&cols)) > FEW {
                self.areas.push((rows, cols, formula));
                continue;
            }
            for r in rows {
                let each = cols.clone().map(|c| (small((r, c)), small(formula)));
                self.cells.extend(each);
            }
        }
    }

    fn of(&self, cell: At) -> impl Iterator<Item = At> + '_ {
        let key = [cell.0 as u32, cell.1 as u32];
        let from = self.cells.partition_point(|u| u.0 < key);
        let single = self.cells[from..].iter().take_while(move |u| u.0 == key);
        let areas = self.areas.iter();
        let areas = areas.filter(move |(r, c, _)| r.contains(&cell.0) && c.contains(&cell.1));
        single
            .map(|(_, [r, c])| (*r as usize, *c as usize))
            .chain(areas.map(|a| a.2))
    }
}

/// The formulas of a table and what they show.
#[derive(Default)]
pub struct Formulas {
    pub results: HashMap<At, Shown>,
    uses: Uses,
    /// The cells that were read, and perhaps some more.
    reads: usize,
    /// A formula refers to itself, or they read too many cells: what they
    /// show depends on all of them.
    faults: bool,
}

impl Formulas {
    pub fn new(cells: &dyn Cells, comma: bool) -> Formulas {
        let todo = cells.formulas();
        if todo.is_empty() {
            return Formulas::default();
        }
        let mut uses = Uses::default();
        let add = |at, areas: &[Area]| uses.add(at, areas);
        let (shown, reads, faults) = work_out(cells, comma, &todo, &HashMap::new(), add);
        uses.cells.sort_unstable();
        Formulas {
            results: todo.into_iter().zip(shown).collect(),
            uses,
            reads,
            faults,
        }
    }

    /// Works out again what depends on the cells `changed`, the only ones
    /// that did.
    pub fn update(&mut self, cells: &dyn Cells, comma: bool, changed: &[At]) {
        if !self.try_update(cells, comma, changed) {
            *self = Formulas::new(cells, comma);
        }
    }

    fn try_update(&mut self, cells: &dyn Cells, comma: bool, changed: &[At]) -> bool {
        if self.faults || changed.len() > MAX_STEPS / 100 {
            return false;
        }
        let gone: HashSet<At> = changed
            .iter()
            .filter(|at| self.results.remove(at).is_some())
            .copied()
            .collect();
        if !gone.is_empty() {
            let stays = |[r, c]: [u32; 2]| !gone.contains(&(r as usize, c as usize));
            self.uses.cells.retain(|u| stays(u.1));
            self.uses.areas.retain(|a| !gone.contains(&a.2));
        }
        // the formulas among them, and those that refer to them
        let is_new = |at: &&At| cells.plain(at.0, at.1) == Plain::Formula;
        let new: HashSet<At> = changed.iter().filter(is_new).copied().collect();
        let mut todo = new.clone();
        let mut next: Vec<At> = changed.to_vec();
        let mut steps = 0;
        while let Some(at) = next.pop() {
            steps += 20 + self.uses.areas.len();
            if steps > MAX_STEPS {
                return false;
            }
            next.extend(self.uses.of(at).filter(|f| todo.insert(*f)));
        }
        if todo.is_empty() {
            return true;
        }
        let mut todo: Vec<At> = todo.into_iter().collect();
        todo.sort_unstable();
        for at in &todo {
            self.results.remove(at);
        }
        let (uses, mut more) = (&mut self.uses, 0usize);
        let (shown, reads, faults) = work_out(cells, comma, &todo, &self.results, |at, areas| {
            for a in areas {
                let count = |r: RangeInclusive<usize>, n: usize| {
                    (*r.end()).min(n).saturating_sub(*r.start()) + 1
                };
                let all = count(a.rows(), cells.rows()) * count(a.cols(), cells.cols());
                more = more.saturating_add(all);
            }
            if new.contains(&at) {
                uses.add(at, areas);
            }
        });
        // as many as if all had been worked out, or more
        self.reads = self.reads.saturating_add(reads).saturating_add(more);
        if faults || self.reads > MAX_READS {
            return false;
        }
        if !new.is_empty() {
            // (most are in order already)
            self.uses.cells.sort();
        }
        self.results.extend(todo.into_iter().zip(shown));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[&[&str]]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|r| r.iter().map(|v| v.to_string()).collect())
            .collect()
    }

    fn result(rows: &[&[&str]], formula: &str) -> String {
        let mut t = table(rows);
        t.push(vec![formula.to_string()]);
        let at = (t.len() - 1, 0);
        evaluate(&t, false)[&at].text.clone()
    }

    const PRICES: &[&[&str]] = &[
        &["item", "price", "n"],
        &["pen", "1.50", "10"],
        &["ink", "$4", "2"],
        &["cap", "", "3"],
        &["Pen", "2.5", "x"],
    ];

    #[test]
    fn calculates() {
        for (formula, wanted) in [
            ("=1+2*3", "7"),
            ("=-2^2", "4"),
            ("=2^3^2", "64"),
            ("=(1+2)*3%", "0.09"),
            ("=0.1+0.2", "0.3"),
            ("=10/4", "2.5"),
            ("=1/0", "#DIV/0!"),
            ("=\"a\"&1&\"\"\"\"", "a1\""),
            ("=\"0012\"", "0012"),
            ("=2>1", "TRUE"),
            ("=\"a\"=\"A\"", "TRUE"),
            ("=SUM(B2:B5)", "8"),
            ("=sum(B:B)", "8"),
            ("=SUM(B2,B3;C2:C3, 1)", "18.5"),
            ("=B2*C2", "15"),
            ("=B4+1", "1"),
            ("=A2+1", "#VALUE!"),
            ("=AVERAGE(B1:B5)", "2.66666666666667"),
            ("=MIN(B2:B5)&\"-\"&MAX(B2:B5)", "1.5-4"),
            ("=MEDIAN(B2:B5)", "2.5"),
            ("=COUNT(B1:B5)", "3"),
            ("=COUNTA(B1:B5)", "4"),
            ("=COUNTBLANK(B1:B5)", "1"),
            ("=SUMIF(A2:A5,\"pen\",B2:B5)", "4"),
            ("=COUNTIF(B2:B5,\">2\")", "2"),
            ("=COUNTIF(A1:A5,\"<>pen\")", "3"),
            ("=AVERAGEIF(B2:B5,\">=2.5\")", "3.25"),
            ("=ROUND(1.005,2)", "1.01"),
            ("=ROUND(-2.5,0)", "-3"),
            ("=ROUNDUP(1.21,1)", "1.3"),
            ("=MOD(-1,3)", "2"),
            ("=IF(B2>1,\"yes\",\"no\")", "yes"),
            ("=IF(B2>5,1)", "FALSE"),
            ("=IFERROR(1/0,\"none\")", "none"),
            ("=AND(1,B2>1)", "TRUE"),
            ("=LEFT(A2,2)&MID(A2,2,9)&RIGHT(A2)", "peenn"),
            ("=SQRT(-1)", "#NUM!"),
            ("=NOPE(1)", "#NAME?"),
            ("=price", "#NAME?"),
            ("=#REF!+1", "#REF!"),
            // a cell past the end is empty
            ("=Z99+1", "1"),
            ("=B2:B4", "#VALUE!"),
            // no formulas
            ("==", "=="),
            ("=1+", "=1+"),
            ("=héllo", "=héllo"),
        ] {
            assert_eq!(result(PRICES, formula), wanted, "{formula}");
        }
    }

    #[test]
    fn follows_other_formulas_and_finds_cycles() {
        let t = table(&[
            &["=A2+1", "=B2"],
            &["=A3*2", "=B1"],
            &["5", "=1+C3"],
            &["=SUM(A1:A3)", "=B3", "=C4"],
        ]);
        let r = evaluate(&t, false);
        assert_eq!(r[&(0, 0)].text, "11");
        assert_eq!(r[&(3, 0)].text, "26");
        assert_eq!(r[&(0, 1)].text, "#CYCLE!");
        assert_eq!(r[&(1, 1)].text, "#CYCLE!");
        assert_eq!(r[&(3, 2)].text, "#CYCLE!");
        assert_eq!(r[&(3, 1)].text, "1");
        assert!(r[&(3, 2)].error.is_some());
    }

    #[test]
    fn long_chains_and_long_formulas() {
        // every cell needs the one below it
        let n = 100_000;
        let mut t: Vec<Vec<String>> = (0..n).map(|r| vec![format!("=A{}+1", r + 2)]).collect();
        t.push(vec!["1".into()]);
        assert_eq!(evaluate(&t, false)[&(0, 0)].text, (n + 1).to_string());
        // too many cells to read: said, not waited for
        let t: Vec<Vec<String>> = (0..20_000)
            .map(|r| vec!["1".into(), format!("=SUM(A$1:A{})", r + 1)])
            .collect();
        let r = evaluate(&t, false);
        assert_eq!(r[&(99, 1)].text, "100");
        assert_eq!(r[&(19_999, 1)].text, "#LIMIT!");
        let deep = format!("={}1{}", "(".repeat(5000), ")".repeat(5000));
        assert_eq!(evaluate(&table(&[&[&deep]]), false)[&(0, 0)].text, deep);
        let long = format!("=1{}", "+1".repeat(240));
        assert_eq!(evaluate(&table(&[&[&long]]), false)[&(0, 0)].text, "241");
    }

    #[test]
    fn decimal_commas() {
        let decimal_comma =
            |text: &str, delim| decimal_comma(&Parsed::new(text, delim, false), delim);
        let t = table(&[&["a", "2,5"], &["b", "1.200,75"], &["c", "=SUM(B1:B2)*1,5"]]);
        assert!(decimal_comma("a;2,5\nb;1.200,75\nc;=SUM(B1:B2)*1,5", ';'));
        assert_eq!(evaluate(&t, true)[&(2, 1)].text, "1804,875");
        assert!(!decimal_comma("1,200;2.5", ';'));
        assert!(decimal_comma("1;2", ';'));
        assert!(!decimal_comma("1,2", ','));
        assert_eq!(number("1 234,50 €", true), Some(1234.5));
        assert_eq!(number("$1,234.5", false), Some(1234.5));
        assert_eq!(number("-12%", false), Some(-0.12));
        assert_eq!(number("1e3", false), Some(1000.0));
        for t in [
            "",
            "-",
            "1-2",
            "2024-01-02",
            "1,2,3",
            "12:30",
            "1.2.3",
            "abc",
            "$",
            "1 2",
        ] {
            assert_eq!(number(t, false), None, "{t:?}");
        }
        assert_eq!(show_number(1e20, false), "1E20");
        assert_eq!(show_number(-0.0, false), "0");
        assert_eq!(show_number(1234567.25, true), "1234567,25");
    }

    /// What a change leaves is what working out everything again gives.
    #[test]
    fn only_what_depends_on_a_change() {
        let mut rows: Vec<Vec<String>> = (0..40)
            .map(|r| {
                (0..6)
                    .map(|c| format!("{}", (r * 7 + c * 3) % 11))
                    .collect()
            })
            .collect();
        let read = |rows: &[Vec<String>]| {
            let lines: Vec<String> = rows
                .iter()
                .map(|r| r.iter().map(|v| crate::csv_view::escape(v, ',')).collect())
                .map(|r: Vec<String>| r.join(","))
                .collect();
            Parsed::new(lines.join("\n").as_str(), ',', false)
        };
        let mut seed = 7usize;
        let mut random = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let mut all = Formulas::new(&read(&rows), false);
        let mut kept = 0;
        for _ in 0..3000 {
            let changed: Vec<At> = (0..random(3) + 1)
                .map(|_| (random(40), random(6)))
                .collect();
            for &(r, c) in &changed {
                let (up, left) = (random(r + 1), random(6));
                let (a, b) = (cell_name(up, left), cell_name(r, c));
                // most look up or to the left, some go in circles
                rows[r][c] = match random(12) {
                    0 | 1 if up < r => format!("={a}*2"),
                    2 if up < r => format!("={a}&\"x\""),
                    3 if up < r => format!("=SUM({}:{a})", cell_name(0, left)),
                    4 if left < c && up < r => format!("=SUMIF(A1:{a},\">3\",B1)"),
                    5 if up < r => format!("=IF({a}>4,TRUE,)"),
                    6 if random(40) == 0 => format!("={b}+{}", cell_name(random(40), random(6))),
                    7 => "=1+".into(),
                    8 => "text".into(),
                    9 => String::new(),
                    _ => random(100).to_string(),
                };
            }
            let cells = read(&rows);
            match all.try_update(&cells, false, &changed) {
                true => kept += 1,
                false => all = Formulas::new(&cells, false),
            }
            assert_eq!(all.results, evaluate(&rows, false), "{changed:?}\n{rows:?}");
        }
        assert!(kept > 500, "{kept}");
    }

    #[test]
    fn a_change_that_reaches_nothing_reads_nothing() {
        let rows: String = (1..5000).map(|r| format!("{r},{r},=A{r}*2\n")).collect();
        let mut text = format!("{rows}all,=SUM(B1:B4999),\n");
        let mut cells = Parsed::new(text.as_str(), ',', false);
        let mut all = Formulas::new(&cells, false);
        let mut change = |old: &str, new: &str, at: At| {
            let from = text.find(old).unwrap();
            let after = text.replacen(old, new, 1);
            let edit = (from..from + old.len(), from..from + new.len());
            let touched = cells.update(after.as_str(), &[edit]);
            assert_eq!(touched.cells, Some(vec![at]));
            text = after;
            let before = all.reads;
            assert!(all.try_update(&cells, false, &[at]));
            all.reads - before
        };
        assert!(change("\n70,70,", "\n71,70,", (69, 0)) < 10);
        assert!(change("\n71,70,", "\n71,71,", (69, 1)) >= 4999);
    }

    #[test]
    fn references_follow() {
        let c = |f: &str, r, c| copied(f, false, r, c).unwrap_or_else(|| f.into());
        assert_eq!(c("=A1+$B1+C$1+$D$1", 2, 1), "=B3+$B3+D$1+$D$1");
        assert_eq!(c("=SUM( a1 : b2 )&\"A1\"", 1, 0), "=SUM( A2:B3 )&\"A1\"");
        assert_eq!(c("=A1", -1, 0), "=#REF!");
        assert_eq!(c("=SUM(A:B)", 5, 1), "=SUM(B:C)");
        assert_eq!(c("=LOG10(A1)", 1, 0), "=LOG10(A2)");
        assert_eq!(c("text A1", 1, 0), "text A1");

        let a =
            |f: &str, rows, ch: &Change| adjusted(f, false, rows, ch).unwrap_or_else(|| f.into());
        let ins = Change::Insert { at: 2, count: 2 };
        assert_eq!(a("=A2+A3+SUM(A1:A3)", true, &ins), "=A2+A5+SUM(A1:A5)");
        assert_eq!(a("=C1+B1", false, &ins), "=E1+B1");
        assert_eq!(a("=SUM(A:C)", true, &ins), "=SUM(A:C)");
        let del = Change::Delete(vec![1, 2]);
        assert_eq!(a("=A1+A2+A4", true, &del), "=A1+#REF!+A2");
        assert_eq!(a("=SUM(A2:A5)", true, &del), "=SUM(A2:A3)");
        assert_eq!(a("=SUM(A1:A3)", true, &del), "=SUM(A1:A1)");
        assert_eq!(a("=SUM(A2:A3)", true, &del), "=SUM(#REF!)");

        let swap = |r| [0, 2, 1][r];
        assert_eq!(
            reordered("=A2*B2+SUM(A2:B2)+SUM(A1:A3)", false, swap).unwrap(),
            "=A3*B3+SUM(A3:B3)+SUM(A1:A3)"
        );
    }
}
