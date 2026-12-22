//! What an expression comes to for a note. Evaluating never fails: what
//! makes no sense for a note (a missing property, a text minus a date) is
//! null, so one odd note does not break the table.

use super::expr::{Expr, Op};
use super::value::{self, Link, Value, DAY};
use crate::wiki::{Resolver, Vault};
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

/// The notes a query reads.
pub struct Data<'a> {
    pub vault: &'a Vault,
    pub resolver: &'a Resolver,
    /// Local seconds since 1970.
    pub now: i64,
    /// The note the query is written in.
    pub this: Option<usize>,
    by_path: HashMap<PathBuf, usize>,
    /// The notes each note links to, and is linked from.
    out: Vec<Vec<usize>>,
    into: Vec<Vec<usize>>,
}

impl<'a> Data<'a> {
    pub fn new(
        vault: &'a Vault,
        resolver: &'a Resolver,
        now: i64,
        this: Option<&std::path::Path>,
    ) -> Data<'a> {
        let by_path: HashMap<PathBuf, usize> = vault
            .notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.path.clone(), i))
            .collect();
        let mut out = vec![Vec::new(); vault.notes.len()];
        let mut into = vec![Vec::new(); vault.notes.len()];
        for &(a, b) in &vault.links {
            out[a].push(b);
            into[b].push(a);
        }
        Data {
            vault,
            resolver,
            now,
            this: this.and_then(|p| by_path.get(p).copied()),
            by_path,
            out,
            into,
        }
    }

    pub fn link(&self, i: usize) -> Value {
        Value::Link(Link {
            target: self.vault.notes[i].rel.clone(),
            display: Some(self.vault.notes[i].name.clone()),
            note: Some(i),
        })
    }

    /// The note `name` links to from note `from`.
    pub fn resolve(&self, name: &str, from: Option<usize>) -> Option<usize> {
        let name = name.split('#').next().unwrap_or(name);
        let from = from.map(|i| self.vault.notes[i].path.as_path());
        let t = self.resolver.resolve(name, from)?;
        self.by_path.get(&t.path).copied()
    }

    /// The file `name` links to from note `from`: a picture, say.
    pub fn path_of(&self, name: &str, from: usize) -> Option<&std::path::Path> {
        let from = self.vault.notes[from].path.as_path();
        self.resolver
            .resolve(name, Some(from))
            .map(|t| t.path.as_path())
    }

    /// Links know the note they go to.
    fn resolved(&self, v: Value, from: Option<usize>) -> Value {
        match v {
            Value::Link(mut l) if l.note.is_none() => {
                l.note = self.resolve(&l.target, from);
                Value::Link(l)
            }
            Value::List(l) => Value::List(l.into_iter().map(|v| self.resolved(v, from)).collect()),
            v => v,
        }
    }

    /// Property `key` of note `i`.
    pub fn property(&self, i: usize, key: &str) -> Value {
        match self.vault.notes[i].meta.property(key) {
            Some(p) => self.resolved(value::of_property(p), Some(i)),
            None => Value::Null,
        }
    }

    /// Whether note `from` links to note `to`.
    pub fn links_to(&self, from: usize, to: usize) -> bool {
        self.out[from].contains(&to)
    }

    fn links(&self, list: &[usize]) -> Value {
        Value::List(list.iter().map(|&i| self.link(i)).collect())
    }

    fn folder(&self, i: usize) -> &str {
        let rel = &self.vault.notes[i].rel;
        rel.rsplit_once('/').map_or("", |(f, _)| f)
    }

    /// `file.name` of note `i`.
    fn file(&self, i: usize, name: &str, bases: bool) -> Value {
        let n = &self.vault.notes[i];
        let date = |t: Option<i64>, day: bool| match t {
            Some(t) if day => Value::Date {
                secs: t.div_euclid(DAY) * DAY,
                time: false,
            },
            Some(t) => Value::Date {
                secs: t,
                time: true,
            },
            None => Value::Null,
        };
        let file_name = n.rel.rsplit('/').next().unwrap_or(&n.rel);
        match name.to_lowercase().as_str() {
            "name" if bases => file_name.into(),
            "name" | "basename" => n.name.as_str().into(),
            "fullname" => file_name.into(),
            "link" | "file" => self.link(i),
            "path" => n.rel.as_str().into(),
            "folder" => self.folder(i).into(),
            "ext" | "extension" => file_name
                .rsplit_once('.')
                .map_or(Value::Null, |(_, e)| e.into()),
            "size" => n.stat.size.map_or(Value::Null, |s| Value::Num(s as f64)),
            "mtime" => date(n.stat.modified, false),
            "mday" => date(n.stat.modified, true),
            "ctime" => date(n.stat.created, false),
            "cday" => date(n.stat.created, true),
            // the day in a daily note's name, else its `date` property
            "day" => (0..n.name.len())
                .filter_map(|k| n.name.get(k..k + 10))
                .find_map(value::parse_date)
                .unwrap_or_else(|| match self.property(i, "date") {
                    Value::Date { secs, .. } => date(Some(secs), true),
                    _ => Value::Null,
                }),
            "tags" | "etags" => Value::List(
                n.meta
                    .tags
                    .iter()
                    .map(|t| Value::Str(format!("#{t}")))
                    .collect(),
            ),
            "aliases" => match self.property(i, "aliases") {
                Value::Null => Value::List(Vec::new()),
                Value::List(l) => Value::List(l),
                v => Value::List(vec![v]),
            },
            "links" | "outlinks" => self.links(&self.out[i]),
            "inlinks" | "backlinks" => self.links(&self.into[i]),
            "properties" | "frontmatter" => Value::Note(i),
            _ => Value::Null,
        }
    }
}

/// A line of the result: a note, and the values FLATTEN gave it.
#[derive(Debug, Clone)]
pub struct Row {
    pub note: usize,
    pub extra: Vec<(String, Value)>,
}

/// What an expression is evaluated for.
pub struct Scope<'a> {
    pub data: &'a Data<'a>,
    pub row: Option<&'a Row>,
    /// `key` and `rows` of a group.
    pub group: Option<(&'a Value, &'a [Row])>,
    pub formulas: &'a [(String, Expr)],
    /// `file.name` has its extension, as in Bases.
    pub bases: bool,
    /// How deep formulas are in each other: one may name itself.
    pub depth: Cell<usize>,
}

impl Scope<'_> {
    pub fn eval(&self, e: &Expr) -> Value {
        match e {
            Expr::Lit(v) => self
                .data
                .resolved(v.clone(), self.data.this.or(self.row.map(|r| r.note))),
            Expr::Var(name) => self.var(name),
            Expr::Member(of, name) => {
                if matches!(&**of, Expr::Var(v) if v == "formula") {
                    return self.formula(name);
                }
                self.member(self.eval(of), name)
            }
            Expr::Index(of, i) => {
                let i = self.eval(i);
                if matches!(&**of, Expr::Var(v) if v == "formula") {
                    return self.formula(&i.text());
                }
                match (self.eval(of), i) {
                    (Value::List(l), Value::Num(n)) => {
                        let at = if n < 0.0 { n + l.len() as f64 } else { n };
                        if at < 0.0 {
                            return Value::Null;
                        }
                        l.get(at as usize).cloned().unwrap_or(Value::Null)
                    }
                    (of, Value::Str(name)) => self.member(of, &name),
                    _ => Value::Null,
                }
            }
            Expr::Not(e) => Value::Bool(!self.eval(e).truthy()),
            Expr::Neg(e) => match self.eval(e) {
                Value::Num(n) => Value::Num(-n),
                Value::Dur { months, secs } => Value::Dur {
                    months: -months,
                    secs: -secs,
                },
                _ => Value::Null,
            },
            Expr::List(l) => Value::List(l.iter().map(|e| self.eval(e)).collect()),
            Expr::Bin(op, a, b) => {
                let left = self.eval(a);
                match op {
                    Op::And => Value::Bool(left.truthy() && self.eval(b).truthy()),
                    Op::Or => Value::Bool(left.truthy() || self.eval(b).truthy()),
                    op => binary(*op, left, self.eval(b)),
                }
            }
            Expr::Call(name, args) => self.call(name, args),
        }
    }

    fn formula(&self, name: &str) -> Value {
        let Some((_, e)) = self
            .formulas
            .iter()
            .find(|(n, _)| crate::front_matter::same_key(n, name))
        else {
            return Value::Null;
        };
        if self.depth.get() > 8 {
            return Value::Null;
        }
        self.depth.set(self.depth.get() + 1);
        let v = self.eval(e);
        self.depth.set(self.depth.get() - 1);
        v
    }

    fn var(&self, name: &str) -> Value {
        if let Some((_, v)) = self
            .row
            .and_then(|r| r.extra.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)))
        {
            return v.clone();
        }
        if let Some((key, rows)) = self.group {
            match name {
                "key" => return key.clone(),
                "rows" => {
                    return Value::List(rows.iter().map(|r| Value::Note(r.note)).collect());
                }
                _ => {}
            }
        }
        if name == "this" {
            return self.data.this.map_or(Value::Null, Value::Note);
        }
        let Some(row) = self.row else {
            return Value::Null;
        };
        match name {
            "file" => Value::File(row.note),
            "note" => Value::Note(row.note),
            _ => self.data.property(row.note, name),
        }
    }

    fn member(&self, of: Value, name: &str) -> Value {
        match of {
            Value::Note(i) if name == "file" => Value::File(i),
            Value::Note(i) => self.data.property(i, name),
            Value::File(i) => self.data.file(i, name, self.bases),
            Value::Link(l) => match l.note {
                Some(i) => self.member(Value::Note(i), name),
                None => Value::Null,
            },
            Value::List(l) if name == "length" => Value::Num(l.len() as f64),
            Value::List(l) => Value::List(l.into_iter().map(|v| self.member(v, name)).collect()),
            Value::Str(s) if name == "length" => Value::Num(s.chars().count() as f64),
            Value::Date { secs, .. } => {
                let days = secs.div_euclid(DAY);
                let (y, m, d) = crate::commands::civil_from_days(days);
                let t = secs.rem_euclid(DAY);
                Value::Num(match name {
                    "year" => y as f64,
                    "month" => f64::from(m),
                    "day" => f64::from(d),
                    "hour" => (t / 3600) as f64,
                    "minute" => (t % 3600 / 60) as f64,
                    "second" => (t % 60) as f64,
                    // Monday is 1
                    "weekday" => ((days + 3).rem_euclid(7) + 1) as f64,
                    _ => return Value::Null,
                })
            }
            Value::Dur { months, secs } => {
                let secs = value::add_dur(0, months, secs) as f64;
                Value::Num(match name {
                    "years" => secs / DAY as f64 / 365.25,
                    "months" => secs / DAY as f64 / 30.436_875,
                    "weeks" => secs / DAY as f64 / 7.0,
                    "days" => secs / DAY as f64,
                    "hours" => secs / 3600.0,
                    "minutes" => secs / 60.0,
                    "seconds" => secs,
                    "milliseconds" => secs * 1000.0,
                    _ => return Value::Null,
                })
            }
            _ => Value::Null,
        }
    }

    fn call(&self, name: &str, args: &[Expr]) -> Value {
        // only the side that is taken is evaluated
        if name == "if" || name == "choice" {
            let pick = if self.eval(&args[0]).truthy() { 1 } else { 2 };
            return args.get(pick).map_or(Value::Null, |e| self.eval(e));
        }
        let mut v: Vec<Value> = args.iter().map(|a| self.eval(a)).collect();
        // `file` as a value is the link to it
        let note = match v.first() {
            Some(Value::File(i) | Value::Note(i)) => Some(*i),
            Some(Value::Link(l)) => l.note,
            _ => None,
        };
        let bool = Value::Bool;
        match name {
            "today" => Value::Date {
                secs: self.data.now.div_euclid(DAY) * DAY,
                time: false,
            },
            "now" => Value::Date {
                secs: self.data.now,
                time: true,
            },
            "date" => to_date(&v[0], self.data.now),
            "dur" | "duration" => match &v[0] {
                d @ Value::Dur { .. } => d.clone(),
                Value::Str(s) => value::parse_dur(s).unwrap_or(Value::Null),
                _ => Value::Null,
            },
            "striptime" => match v[0] {
                Value::Date { secs, .. } => Value::Date {
                    secs: secs.div_euclid(DAY) * DAY,
                    time: false,
                },
                _ => Value::Null,
            },
            "dateformat" | "format" => match to_date(&v[0], self.data.now) {
                Value::Date { secs, .. } => {
                    Value::Str(crate::notes::format_date(&v[1].text(), secs))
                }
                _ => Value::Null,
            },
            "relative" => match to_date(&v[0], self.data.now) {
                Value::Date { secs, time } => Value::Str(relative(secs, time, self.data.now)),
                _ => Value::Null,
            },
            "hastag" => {
                let Some(i) = note else { return bool(false) };
                let meta = &self.data.vault.notes[i].meta;
                bool(v[1..].iter().any(|t| meta.has_tag(&t.text())))
            }
            "infolder" => {
                let Some(i) = note else { return bool(false) };
                bool(in_folder(self.data.folder(i), &v[1].text()))
            }
            "hasproperty" => {
                let Some(i) = note else { return bool(false) };
                bool(
                    self.data.vault.notes[i]
                        .meta
                        .property(&v[1].text())
                        .is_some(),
                )
            }
            "haslink" => {
                let Some(i) = note else { return bool(false) };
                let to = match &v[1] {
                    Value::File(t) | Value::Note(t) => Some(*t),
                    Value::Link(l) => l.note,
                    t => self.data.resolve(&t.text(), Some(i)),
                };
                bool(to.is_some_and(|t| self.data.out[i].contains(&t)))
            }
            "aslink" | "link" => {
                let display = v.get(1).map(Value::text);
                if let Some(i) = note {
                    let mut l = self.data.link(i);
                    if let (Value::Link(l), Some(d)) = (&mut l, display) {
                        l.display = Some(d);
                    }
                    return l;
                }
                let t = v[0].text();
                if t.is_empty() {
                    return Value::Null;
                }
                let link = Value::Link(Link {
                    target: t,
                    display,
                    note: None,
                });
                self.data.resolved(link, self.row.map(|r| r.note))
            }
            "contains" => bool(contains(&v[0], &v[1], false)),
            "icontains" => bool(contains(&v[0], &v[1], true)),
            "containsany" => bool(v[1..].iter().any(|x| contains(&v[0], x, false))),
            "containsall" => bool(v[1..].iter().all(|x| contains(&v[0], x, false))),
            "isempty" => bool(v[0].is_empty()),
            "istruthy" => bool(v[0].truthy()),
            "default" => {
                let b = v.swap_remove(1);
                let a = v.swap_remove(0);
                if a == Value::Null {
                    b
                } else {
                    a
                }
            }
            "length" => match &v[0] {
                Value::List(l) => Value::Num(l.len() as f64),
                Value::Null => Value::Num(0.0),
                x => Value::Num(x.text().chars().count() as f64),
            },
            "list" => {
                if v.len() == 1 && matches!(v[0], Value::List(_)) {
                    return v.remove(0);
                }
                Value::List(v)
            }
            "number" => match &v[0] {
                Value::Num(n) => Value::Num(*n),
                Value::Bool(b) => Value::Num(f64::from(u8::from(*b))),
                x => value::parse_num(x.text().trim()).map_or(Value::Null, Value::Num),
            },
            "string" | "tostring" => Value::Str(v[0].text()),
            "typeof" => match &v[0] {
                Value::Null => "null",
                Value::Bool(_) => "boolean",
                Value::Num(_) => "number",
                Value::Str(_) => "string",
                Value::Date { .. } => "date",
                Value::Dur { .. } => "duration",
                Value::Link(_) => "link",
                Value::List(_) => "array",
                Value::Note(_) => "object",
                Value::File(_) => "file",
            }
            .into(),
            "abs" | "floor" | "ceil" => each(&v[0], &|x| match x {
                Value::Num(n) => Value::Num(match name {
                    "abs" => n.abs(),
                    "floor" => n.floor(),
                    _ => n.ceil(),
                }),
                _ => Value::Null,
            }),
            "round" => {
                let digits = match v.get(1) {
                    Some(Value::Num(d)) => d.clamp(0.0, 9.0) as i32,
                    _ => 0,
                };
                let f = 10f64.powi(digits);
                each(&v[0], &|x| match x {
                    Value::Num(n) => Value::Num((n * f).round() / f),
                    _ => Value::Null,
                })
            }
            "tofixed" => match (&v[0], &v[1]) {
                (Value::Num(n), Value::Num(d)) => {
                    Value::Str(format!("{n:.*}", d.clamp(0.0, 9.0) as usize))
                }
                _ => Value::Null,
            },
            "sum" | "average" | "min" | "max" => {
                let all: Vec<Value> = flat(v).into_iter().filter(|x| !x.is_empty()).collect();
                aggregate(name, &all)
            }
            "lower" | "upper" | "trim" | "title" => each(&v[0], &|x| match x {
                Value::Null => Value::Null,
                x => {
                    let t = x.text();
                    Value::Str(match name {
                        "lower" => t.to_lowercase(),
                        "upper" => t.to_uppercase(),
                        "trim" => t.trim().to_string(),
                        _ => title_case(&t),
                    })
                }
            }),
            "startswith" => bool(v[0].text().starts_with(&v[1].text())),
            "endswith" => bool(v[0].text().ends_with(&v[1].text())),
            "replace" => {
                let from = v[1].text();
                if from.is_empty() {
                    return v.swap_remove(0);
                }
                let to = v[2].text();
                each(&v[0], &|x| Value::Str(x.text().replace(&from, &to)))
            }
            "regexmatch" => {
                // regexmatch(pattern, text): the whole text, as Dataview
                let pattern = format!("^(?:{})$", v[0].text());
                bool(
                    fancy_regex::Regex::new(&pattern)
                        .is_ok_and(|r| r.is_match(&v[1].text()).unwrap_or(false)),
                )
            }
            "regexreplace" => match fancy_regex::Regex::new(&v[1].text()) {
                Ok(r) => {
                    let text = v[0].text();
                    match r.try_replacen(&text, 0, v[2].text().as_str()) {
                        Ok(s) => Value::Str(s.into_owned()),
                        Err(_) => Value::Null,
                    }
                }
                Err(_) => Value::Null,
            },
            "split" => {
                let by = v[1].text();
                if by.is_empty() {
                    return Value::List(vec![v.swap_remove(0)]);
                }
                Value::List(v[0].text().split(&by).map(Value::from).collect())
            }
            "join" => {
                let by = v.get(1).map_or(", ".to_string(), Value::text);
                match &v[0] {
                    Value::List(l) => {
                        Value::Str(l.iter().map(Value::text).collect::<Vec<_>>().join(&by))
                    }
                    x => Value::Str(x.text()),
                }
            }
            "first" | "last" | "reverse" | "sort" | "unique" | "nonnull" | "flat" => {
                let Value::List(mut l) = v.swap_remove(0) else {
                    return Value::Null;
                };
                match name {
                    "first" => return l.first().cloned().unwrap_or(Value::Null),
                    "last" => return l.last().cloned().unwrap_or(Value::Null),
                    "reverse" => l.reverse(),
                    "sort" => l.sort_by(Value::order),
                    "nonnull" => l.retain(|x| *x != Value::Null),
                    "flat" => l = flat(l),
                    _ => l = unique(l),
                }
                Value::List(l)
            }
            "slice" => {
                let Value::Num(a) = v[1] else {
                    return Value::Null;
                };
                let cut = |len: usize| {
                    let at = |n: f64| {
                        let n = if n < 0.0 { n + len as f64 } else { n };
                        n.clamp(0.0, len as f64) as usize
                    };
                    let end = match v.get(2) {
                        Some(Value::Num(b)) => at(*b),
                        _ => len,
                    };
                    (at(a), end.max(at(a)))
                };
                match &v[0] {
                    Value::List(l) => {
                        let (a, b) = cut(l.len());
                        Value::List(l[a..b].to_vec())
                    }
                    x => {
                        let chars: Vec<char> = x.text().chars().collect();
                        let (a, b) = cut(chars.len());
                        Value::Str(chars[a..b].iter().collect())
                    }
                }
            }
            _ => Value::Null,
        }
    }
}

/// Whether `folder` is `want` or inside it.
pub fn in_folder(folder: &str, want: &str) -> bool {
    let want = want.trim_matches('/').to_lowercase();
    let folder = folder.to_lowercase();
    want.is_empty()
        || folder == want
        || (folder.starts_with(&want) && folder.as_bytes()[want.len()] == b'/')
}

fn each(v: &Value, f: &dyn Fn(&Value) -> Value) -> Value {
    match v {
        Value::List(l) => Value::List(l.iter().map(f).collect()),
        v => f(v),
    }
}

/// The values, with those of the lists among them in their place.
fn flat(v: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for x in v {
        match x {
            Value::List(l) => out.extend(flat(l)),
            x => out.push(x),
        }
    }
    out
}

pub fn unique(l: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for x in l {
        if seen.insert(key_of(&x)) {
            out.push(x);
        }
    }
    out
}

/// The same for values that are the same: notes are grouped by it.
pub fn key_of(v: &Value) -> String {
    match v {
        Value::Link(Link { note: Some(i), .. }) => format!("n{i}"),
        Value::Link(l) => format!("l{}", l.target.to_lowercase()),
        Value::Num(n) => format!("#{n}"),
        Value::Date { secs, .. } => format!("d{secs}"),
        Value::Note(i) | Value::File(i) => format!("n{i}"),
        v if v.is_empty() => String::new(),
        v => format!("s{}", v.text()),
    }
}

fn aggregate(name: &str, all: &[Value]) -> Value {
    match name {
        "min" => all.iter().min_by(|a, b| a.order(b)).cloned(),
        "max" => all.iter().max_by(|a, b| a.order(b)).cloned(),
        _ => {
            if all.is_empty() {
                return if name == "sum" {
                    Value::Num(0.0)
                } else {
                    Value::Null
                };
            }
            let sum = all.iter().cloned().reduce(|a, b| binary(Op::Add, a, b));
            match sum {
                Some(s) if name == "average" => {
                    return binary(Op::Div, s, Value::Num(all.len() as f64));
                }
                s => s,
            }
        }
    }
    .unwrap_or(Value::Null)
}

fn title_case(s: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for c in s.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = !c.is_alphanumeric() && c != '\'';
    }
    out
}

/// Whether `v` contains `what`: a text a part, a list an item. `#tag`
/// also finds the tags nested in it.
fn contains(v: &Value, what: &Value, ignore_case: bool) -> bool {
    match v {
        Value::List(l) => l.iter().any(|x| {
            if x.same(what) {
                return true;
            }
            match (x, what) {
                (Value::List(_), _) => contains(x, what, ignore_case),
                (Value::Str(a), Value::Str(b)) => {
                    if ignore_case {
                        return a.to_lowercase().contains(&b.to_lowercase());
                    }
                    b.starts_with('#')
                        && a.len() > b.len()
                        && a.is_char_boundary(b.len())
                        && a[..b.len()].eq_ignore_ascii_case(b)
                        && a.as_bytes()[b.len()] == b'/'
                }
                _ => false,
            }
        }),
        Value::Null => false,
        v => {
            let (a, b) = (v.text(), what.text());
            if ignore_case {
                a.to_lowercase().contains(&b.to_lowercase())
            } else {
                a.contains(&b)
            }
        }
    }
}

fn to_date(v: &Value, now: i64) -> Value {
    let day = now.div_euclid(DAY);
    let s = match v {
        d @ Value::Date { .. } => return d.clone(),
        Value::Str(s) => s.as_str(),
        // a link to a daily note
        Value::Link(l) => l.label(),
        _ => return Value::Null,
    };
    let (y, m, _) = crate::commands::civil_from_days(day);
    let first = |y: i64, m: u32| value::days_from_civil(y, m, 1).unwrap_or(day);
    let next_month = if m == 12 {
        first(y + 1, 1)
    } else {
        first(y, m + 1)
    };
    // days since Monday
    let weekday = (day + 3).rem_euclid(7);
    let day = match s {
        "today" => day,
        "now" => {
            return Value::Date {
                secs: now,
                time: true,
            }
        }
        "tomorrow" => day + 1,
        "yesterday" => day - 1,
        "sow" => day - weekday,
        "eow" => day - weekday + 6,
        "som" => first(y, m),
        "eom" => next_month - 1,
        "soy" => first(y, 1),
        "eoy" => first(y + 1, 1) - 1,
        s => return value::parse_date(s).unwrap_or(Value::Null),
    };
    Value::Date {
        secs: day * DAY,
        time: false,
    }
}

/// "in 3 days", "yesterday", "2 hours ago".
fn relative(at: i64, time: bool, now: i64) -> String {
    let days = at.div_euclid(DAY) - now.div_euclid(DAY);
    let (n, unit) = match days {
        0 if !time => return "today".into(),
        0 => {
            let s = (at - now).abs();
            if s < 60 {
                return "now".into();
            }
            if s < 3600 {
                (s / 60, "minute")
            } else {
                (s / 3600, "hour")
            }
        }
        1 => return "tomorrow".into(),
        -1 => return "yesterday".into(),
        d if d.abs() < 14 => (d.abs(), "day"),
        d if d.abs() < 60 => (d.abs() / 7, "week"),
        d if d.abs() < 730 => (d.abs() / 30, "month"),
        d => (d.abs() / 365, "year"),
    };
    let s = if n == 1 { "" } else { "s" };
    if at > now {
        format!("in {n} {unit}{s}")
    } else {
        format!("{n} {unit}{s} ago")
    }
}

fn binary(op: Op, a: Value, b: Value) -> Value {
    use Value::*;
    let cmp = |f: fn(Ordering) -> bool| Bool(a.compare(&b).is_some_and(f));
    match op {
        Op::Eq => return Bool(a.same(&b)),
        Op::Ne => return Bool(!a.same(&b)),
        Op::Lt => return cmp(Ordering::is_lt),
        Op::Le => return cmp(Ordering::is_le),
        Op::Gt => return cmp(Ordering::is_gt),
        Op::Ge => return cmp(Ordering::is_ge),
        _ => {}
    }
    // Bases: date + "7d"
    let as_dur = |v: Value| match &v {
        Str(s) => value::parse_dur(s).unwrap_or(v),
        _ => v,
    };
    let (a, b) = match (&a, &b) {
        (Date { .. } | Dur { .. }, Str(_)) => (a, as_dur(b)),
        (Str(_), Date { .. } | Dur { .. }) => (as_dur(a), b),
        _ => (a, b),
    };
    match (op, a, b) {
        (Op::Add, Num(a), Num(b)) => Num(a + b),
        (Op::Sub, Num(a), Num(b)) => Num(a - b),
        (Op::Mul, Num(a), Num(b)) => Num(a * b),
        // nothing is divided by zero
        (Op::Div, Num(a), Num(b)) if b != 0.0 => Num(a / b),
        (Op::Rem, Num(a), Num(b)) if b != 0.0 => Num(a.rem_euclid(b)),
        (Op::Add, Date { secs, time }, Dur { months, secs: s })
        | (Op::Add, Dur { months, secs: s }, Date { secs, time }) => Date {
            secs: value::add_dur(secs, months, s),
            time: time || s % DAY != 0,
        },
        (Op::Sub, Date { secs, time }, Dur { months, secs: s }) => Date {
            secs: value::add_dur(secs, -months, -s),
            time: time || s % DAY != 0,
        },
        (Op::Sub, Date { secs: a, .. }, Date { secs: b, .. }) => value::dur(0, a.saturating_sub(b)),
        (Op::Add, Dur { months, secs }, Dur { months: m, secs: s }) => {
            value::dur(months + m, secs + s)
        }
        (Op::Sub, Dur { months, secs }, Dur { months: m, secs: s }) => {
            value::dur(months - m, secs - s)
        }
        (Op::Mul, Dur { months, secs }, Num(n)) | (Op::Mul, Num(n), Dur { months, secs }) => {
            value::dur((months as f64 * n) as i64, (secs as f64 * n) as i64)
        }
        (Op::Div, Dur { months, secs }, Num(n)) if n != 0.0 => {
            value::dur(0, (value::add_dur(0, months, secs) as f64 / n) as i64)
        }
        (Op::Add, List(mut a), List(b)) => {
            a.extend(b);
            List(a)
        }
        (Op::Add, a, b) if matches!(a, Str(_)) || matches!(b, Str(_)) => {
            Str(format!("{}{}", a.text(), b.text()))
        }
        _ => Null,
    }
}
