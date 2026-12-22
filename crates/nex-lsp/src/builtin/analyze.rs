//! One document as the engine sees it: its symbols, the places that name
//! them, the files it includes and its mistakes.

use super::scan::{self, Scan};
use super::spec::{fold, Brackets, End, Kind, Lang, Spec};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

/// More problems than this in one file say nothing new.
const MAX_DIAGS: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: Kind,
    /// Its name in the text.
    pub at: Range<usize>,
    /// All of it: a function to its end.
    pub full: Range<usize>,
    /// Its parameters as written, without the brackets.
    pub args: Option<String>,
    /// The function it is local to.
    pub scope: Option<usize>,
    /// The symbol it is listed under.
    pub parent: Option<usize>,
    /// Only assigned, never declared.
    pub implicit: bool,
    pub param: bool,
    unique: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error = 1,
    Warning = 2,
    Info = 3,
}

/// A change that solves a problem.
#[derive(Debug, Clone, PartialEq)]
pub struct Fix {
    pub title: String,
    pub at: Range<usize>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diag {
    pub at: Range<usize>,
    pub level: Level,
    pub message: String,
    pub fix: Option<Fix>,
}

/// Hover text for a place.
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    pub at: Range<usize>,
    pub text: String,
}

/// A place that names a definition: rule `rule` of [`Spec::refs`].
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    pub at: Range<usize>,
    pub rule: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Include {
    pub at: Range<usize>,
    pub name: String,
    /// From the language's own folder.
    pub system: bool,
}

/// What a word stands for where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    Any,
    Variable,
    /// What rule `n` of [`Spec::refs`] names.
    Ref(usize),
    /// It is no name.
    Nothing,
}

pub struct Analysis {
    pub lang: Arc<Lang>,
    /// The file's name, in lower case.
    pub file: String,
    pub text: String,
    pub scan: Scan,
    /// The code with one statement per line.
    pub statements: String,
    /// The same with the contents of strings.
    pub full_statements: String,
    /// Where lines start.
    pub lines: Vec<usize>,
    pub symbols: Vec<Symbol>,
    pub by_name: HashMap<String, Vec<usize>>,
    pub refs: Vec<Reference>,
    pub includes: Vec<Include>,
    pub diags: Vec<Diag>,
    /// The `[section]`s, name in lower case, each up to the next.
    pub sections: Vec<(Range<usize>, String)>,
    /// Functions by start, for [`Analysis::scope_at`].
    functions: Vec<usize>,
    /// Where conditional compilation decides.
    conditional: Vec<Range<usize>>,
}

pub fn is_word(spec: &Spec, c: char) -> bool {
    c.is_alphanumeric() || c == '_' || spec.word.contains(c)
}

impl Analysis {
    pub fn new(lang: Arc<Lang>, file: &str, text: String) -> Analysis {
        let spec = lang.spec;
        let scan = scan::scan(&text, spec.rules, spec.section_rules);
        let (statements, full_statements) = statements(spec, &scan);
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let mut a = Analysis {
            lang,
            file: file.to_lowercase(),
            text,
            scan,
            statements,
            full_statements,
            lines,
            symbols: Vec::new(),
            by_name: HashMap::new(),
            refs: Vec::new(),
            includes: Vec::new(),
            diags: Vec::new(),
            sections: Vec::new(),
            functions: Vec::new(),
            conditional: Vec::new(),
        };
        if spec.sections {
            a.find_sections();
        }
        a.find_symbols();
        a.find_refs();
        a.check_strings();
        a.check_blocks();
        a.check_brackets();
        a.check_unique();
        if let Some(check) = spec.check {
            check(&mut a);
        }
        a.diags.sort_by_key(|d| (d.at.start, d.level as u8));
        a.diags.truncate(MAX_DIAGS);
        a
    }

    pub fn spec(&self) -> &'static Spec {
        self.lang.spec
    }

    pub fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|s| *s <= at) - 1
    }

    /// Line `n` without its end.
    pub fn line(&self, n: usize) -> Range<usize> {
        let start = self.lines[n];
        let end = self.lines.get(n + 1).map_or(self.text.len(), |e| e - 1);
        let line = &self.text[start..end];
        start..start + line.trim_end_matches('\r').len()
    }

    /// Zero-based line and UTF-16 column.
    pub fn position(&self, at: usize) -> (u32, u32) {
        let at = at.min(self.text.len());
        let line = self.line_of(at);
        let before = &self.text[self.lines[line]..at];
        (line as u32, before.encode_utf16().count() as u32)
    }

    pub fn offset(&self, line: u32, character: u32) -> usize {
        let line = line as usize;
        if line >= self.lines.len() {
            return self.text.len();
        }
        let r = self.line(line);
        let mut units = 0;
        for (i, c) in self.text[r.clone()].char_indices() {
            if units >= character as usize {
                return r.start + i;
            }
            units += c.len_utf16();
        }
        r.end
    }

    pub fn diag(&mut self, at: Range<usize>, level: Level, message: impl Into<String>) {
        self.diags.push(Diag {
            at,
            level,
            message: message.into(),
            fix: None,
        });
    }

    pub fn diag_fix(&mut self, at: Range<usize>, level: Level, message: String, fix: Fix) {
        self.diags.push(Diag {
            at,
            level,
            message,
            fix: Some(fix),
        });
    }

    pub fn add_symbol(&mut self, name: &str, kind: Kind, at: Range<usize>, full: Range<usize>) {
        self.symbols.push(Symbol {
            name: name.to_string(),
            kind,
            at,
            full,
            args: None,
            scope: None,
            parent: None,
            implicit: false,
            param: false,
            unique: false,
        });
        let i = self.symbols.len() - 1;
        let key = self.key(name);
        self.by_name.entry(key).or_default().push(i);
    }

    /// The `[section]` around `at`, in lower case.
    pub fn section_at(&self, at: usize) -> Option<&str> {
        let i = self.sections.partition_point(|(r, _)| r.start <= at);
        self.sections[..i].last().map(|(_, n)| n.as_str())
    }

    /// The word around `at`, of the characters of the language's names.
    pub fn word_at(&self, at: usize) -> Range<usize> {
        let spec = self.spec();
        let at = at.min(self.text.len());
        let start = self.text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word(spec, *c))
            .last()
            .map_or(at, |(i, _)| i);
        let end = self.text[at..]
            .find(|c| !is_word(spec, c))
            .map_or(self.text.len(), |n| at + n);
        start..end
    }

    /// [`Analysis::word_at`] with the characters in front that belong to
    /// a built-in name (`#include`, `${If}`).
    pub fn long_word_at(&self, at: usize) -> Range<usize> {
        let spec = self.spec();
        let mut r = self.word_at(at);
        while let Some(c) = self.text[..r.start].chars().next_back() {
            if !spec.prefix.contains(c) {
                break;
            }
            r.start -= c.len_utf8();
        }
        r
    }

    /// The name as definitions are looked up by.
    pub fn key(&self, name: &str) -> String {
        let spec = self.spec();
        let bare = name.trim_start_matches(|c| spec.sigil.contains(c));
        fold(spec, if bare.is_empty() { name } else { bare }).into_owned()
    }

    /// The function `at` is in.
    pub fn scope_at(&self, at: usize) -> Option<usize> {
        let i = self
            .functions
            .partition_point(|f| self.symbols[*f].full.start <= at);
        self.functions[..i]
            .iter()
            .rev()
            .take(64)
            .copied()
            .find(|f| at < self.symbols[*f].full.end)
    }

    /// What the word at `r` can be the name of.
    pub fn role(&self, r: &Range<usize>) -> Role {
        if self.scan.in_comment(r.start) {
            return Role::Nothing;
        }
        let i = self.refs.partition_point(|x| x.at.start < r.start);
        if let Some(x) = self.refs[i..]
            .iter()
            .take_while(|x| x.at.start == r.start)
            .next()
        {
            if x.at.end == r.end {
                return Role::Ref(x.rule);
            }
        }
        if self.symbols_at(r).is_some() {
            return Role::Any;
        }
        let spec = self.spec();
        let before = self.text[..r.start].chars().next_back();
        let first = self.text[r.clone()].chars().next();
        let marked = before.is_some_and(|c| spec.sigil.contains(c))
            || first.is_some_and(|c| spec.sigil.contains(c));
        let string = self.scan.in_string(r.start);
        if marked && !(string && spec.plain_strings) {
            return Role::Variable;
        }
        if spec.sigil_only || string {
            return Role::Nothing;
        }
        Role::Any
    }

    /// The symbol whose name is at `r`.
    fn symbols_at(&self, r: &Range<usize>) -> Option<usize> {
        let found = self.by_name.get(&self.key(&self.text[r.clone()]))?;
        found.iter().copied().find(|i| self.symbols[*i].at == *r)
    }

    pub fn accepts(&self, role: Role, kind: Kind) -> bool {
        match role {
            Role::Any => true,
            Role::Variable => kind.is_variable(),
            Role::Ref(n) => self.spec().refs[n].kinds.contains(&kind),
            Role::Nothing => false,
        }
    }

    /// The definition here of `key` for a use at `at`: a local one, then
    /// a declared one of the file, then one that is only assigned.
    pub fn resolve_here(&self, key: &str, role: Role, at: usize) -> Option<usize> {
        let scope = self.scope_at(at);
        let fits = |i: &&usize| self.accepts(role, self.symbols[**i].kind);
        let found: Vec<usize> = self
            .by_name
            .get(key)?
            .iter()
            .filter(fits)
            .copied()
            .collect();
        // the name itself is its own definition
        if let Some(i) = found
            .iter()
            .find(|i| self.symbols[**i].at.start <= at && at <= self.symbols[**i].at.end)
        {
            return Some(*i);
        }
        let s = |i: usize| &self.symbols[i];
        // later definitions of a variable shadow nothing: the first counts
        let pick = |f: &dyn Fn(&Symbol) -> bool| found.iter().copied().find(|i| f(s(*i)));
        if scope.is_some() {
            if let Some(i) = pick(&|x| x.scope == scope) {
                return Some(i);
            }
        }
        pick(&|x| x.scope.is_none() && !x.implicit).or_else(|| pick(&|x| x.scope.is_none()))
    }

    /// The definition of `key` that other files see.
    pub fn exported(&self, key: &str, fits: impl Fn(Kind) -> bool) -> Option<usize> {
        let found = self.by_name.get(key)?;
        let public = |i: &&usize| {
            let s = &self.symbols[**i];
            s.scope.is_none() && fits(s.kind)
        };
        found
            .iter()
            .filter(public)
            .find(|i| !self.symbols[**i].implicit)
            .or_else(|| found.iter().find(public))
            .copied()
    }

    /// The comment lines right above the line of `at`.
    pub fn comment_above(&self, at: usize) -> Option<String> {
        let mut n = self.line_of(at);
        let mut out = Vec::new();
        while n > 0 && out.len() < 24 {
            n -= 1;
            let r = self.line(n);
            let line = &self.text[r.clone()];
            let start = r.start + (line.len() - line.trim_start().len());
            if line.trim().is_empty() || !self.scan.in_comment(start) {
                break;
            }
            // a statement with a comment behind it is not one
            if !self.scan.text[r].trim().is_empty() {
                break;
            }
            let marks: &[char] = &[
                '\'', ';', '#', '/', '*', '%', '|', '(', ')', '\\', '"', '{', '}', '-', '=', '+',
                '~', ':', '!', '<', '>',
            ];
            let mut t = line.trim();
            for w in ["rem ", "@rem "] {
                if t.get(..w.len()).is_some_and(|x| x.eq_ignore_ascii_case(w)) {
                    t = &t[w.len()..];
                }
            }
            let t = t
                .trim_start_matches(marks)
                .trim_end_matches(['=', '*', '-', '#', '/', '+', '~'])
                .trim();
            out.push(t.to_string());
        }
        out.reverse();
        let text = out.join("\n").trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    // ----- symbols ------------------------------------------------------

    fn find_sections(&mut self) {
        let mut found: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        for n in 0..self.lines.len() {
            let r = self.line(n);
            let line = &self.scan.text[r.clone()];
            let t = line.trim();
            if !t.starts_with('[') || self.scan.in_comment(r.start) {
                continue;
            }
            let start = r.start + line.find('[').unwrap_or(0);
            match t.find(']') {
                Some(e) => found.push((start..r.end, start + 1..start + e)),
                None => {
                    if self.spec().word.contains('[') {
                        continue;
                    }
                    let end = start + t.len();
                    self.diag(
                        start..end,
                        Level::Error,
                        "This section name has no closing ]",
                    );
                }
            }
        }
        for i in 0..found.len() {
            let (line, name) = found[i].clone();
            let end = found.get(i + 1).map_or(self.text.len(), |n| n.0.start);
            let text = self.text[name.clone()].trim().to_string();
            self.sections.push((line.start..end, text.to_lowercase()));
            if !text.is_empty() {
                self.add_symbol(&text, Kind::Section, name, line.start..end);
            }
        }
    }

    fn find_symbols(&mut self) {
        let lang = self.lang.clone();
        let spec = lang.spec;
        let mut made: Vec<(Symbol, End)> = Vec::new();
        for d in &lang.defs {
            let src = if d.def.strings {
                &self.full_statements
            } else {
                &self.statements
            };
            let within = d.within.as_ref().map(|(open, close)| {
                let mut ranges = Vec::new();
                let mut at = 0;
                while let Some(o) = open.find_at(&self.statements, at) {
                    let end = close
                        .find_at(&self.statements, o.end())
                        .map_or(self.statements.len(), |c| c.start());
                    ranges.push(o.end()..end);
                    at = end.max(o.end());
                    if at >= self.statements.len() {
                        break;
                    }
                }
                ranges
            });
            for c in d.re.captures_iter(src) {
                let Some(n) = c.name("n") else { continue };
                let whole = c.get(0).expect("match");
                if let Some(ranges) = &within {
                    let i = ranges.partition_point(|r| r.end <= n.start());
                    if !ranges.get(i).is_some_and(|r| r.start <= n.start()) {
                        continue;
                    }
                }
                let start =
                    whole.start() + (whole.as_str().len() - whole.as_str().trim_start().len());
                let line_end = src[n.end()..].find('\n').map_or(src.len(), |e| n.end() + e);
                let line_end = n.end() + src[n.end()..line_end].trim_end().len();
                let end = match d.def.end {
                    End::Line | End::Next => line_end,
                    End::At(_) => d
                        .end
                        .as_ref()
                        .and_then(|e| e.find_at(&self.statements, whole.end()))
                        .map_or(self.text.len(), |m| m.end()),
                    End::Brace => brace_end(&self.scan.code, n.end()).unwrap_or(line_end),
                };
                let names: Vec<Range<usize>> = if d.def.list {
                    declared(spec, src, n.start()..line_end)
                } else {
                    vec![n.range()]
                };
                for at in names {
                    if at.is_empty() {
                        continue;
                    }
                    made.push((
                        Symbol {
                            name: self.text[at.clone()].to_string(),
                            kind: d.def.kind,
                            at,
                            full: start..end,
                            args: c
                                .name("a")
                                .map(|a| self.scan.text[a.range()].trim().to_string()),
                            scope: d.def.global.then_some(usize::MAX),
                            parent: None,
                            implicit: d.def.implicit,
                            param: false,
                            unique: d.def.unique,
                        },
                        d.def.end,
                    ));
                }
            }
        }
        made.sort_by_key(|(s, _)| (s.at.start, s.implicit));
        made.dedup_by(|b, a| a.0.at == b.0.at);
        // definitions that go on to the next one
        let mut next = self.text.len();
        for (s, end) in made.iter_mut().rev() {
            if *end == End::Next {
                s.full.end = next.max(s.at.end);
                next = s.full.start;
            }
        }
        let first = self.symbols.len();
        self.symbols.extend(made.into_iter().map(|(s, _)| s));
        self.functions = (first..self.symbols.len())
            .filter(|i| self.symbols[*i].kind.scopes())
            .collect();
        self.functions.sort_by_key(|i| self.symbols[*i].full.start);
        for i in first..self.symbols.len() {
            let global = self.symbols[i].scope.is_some();
            self.symbols[i].scope = None;
            if !global && self.symbols[i].kind.is_variable() || self.symbols[i].kind == Kind::Label
            {
                self.symbols[i].scope = self.scope_at(self.symbols[i].at.start);
            }
        }
        self.drop_reassigned(first);
        self.functions = (first..self.symbols.len())
            .filter(|i| self.symbols[*i].kind.scopes())
            .collect();
        self.functions.sort_by_key(|i| self.symbols[*i].full.start);
        self.add_params();
        self.by_name.clear();
        for (i, s) in self.symbols.iter().enumerate() {
            let key = self.key(&s.name);
            self.by_name.entry(key).or_default().push(i);
        }
        self.nest();
    }

    /// Keeps the first assignment of each name, and none of a name that
    /// is declared.
    fn drop_reassigned(&mut self, first: usize) {
        let spec = self.spec();
        let mut declared: HashSet<(Option<usize>, String)> = HashSet::new();
        for s in &self.symbols[first..] {
            if !s.implicit && s.kind.is_variable() {
                declared.insert((s.scope, self.key(&s.name)));
            }
        }
        for f in &self.functions {
            for p in params(spec, &self.symbols[*f], &self.text) {
                declared.insert((Some(*f), self.key(&self.text[p])));
            }
        }
        let mut linked: HashSet<(usize, String)> = HashSet::new();
        if spec.assign_local {
            for f in &self.functions {
                for line in self.statements[self.symbols[*f].full.clone()].lines() {
                    let mut words = line.split_whitespace();
                    if matches!(words.next(), Some("global" | "variable")) {
                        linked.extend(words.map(|w| (*f, self.key(w))));
                    }
                }
            }
        }
        let mut keep = vec![true; self.symbols.len()];
        let mut seen: HashSet<(Option<usize>, String)> = HashSet::new();
        for (keep, s) in keep.iter_mut().zip(&self.symbols).skip(first) {
            if !s.implicit {
                continue;
            }
            let key = self.key(&s.name);
            let global = if spec.assign_local {
                s.scope.is_some_and(|f| linked.contains(&(f, key.clone())))
            } else {
                declared.contains(&(None, key.clone()))
            };
            *keep = !global
                && !declared.contains(&(s.scope, key.clone()))
                && seen.insert((s.scope, key));
        }
        let mut new_index = Vec::with_capacity(keep.len());
        let mut n = 0;
        for k in &keep {
            new_index.push(n);
            n += *k as usize;
        }
        let mut i = 0;
        self.symbols.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        for s in &mut self.symbols {
            s.scope = s.scope.map(|f| new_index[f]);
        }
    }

    fn add_params(&mut self) {
        let spec = self.spec();
        let mut new = Vec::new();
        for f in &self.functions {
            for at in params(spec, &self.symbols[*f], &self.text) {
                new.push(Symbol {
                    name: self.text[at.clone()].to_string(),
                    kind: Kind::Variable,
                    full: at.clone(),
                    at,
                    args: None,
                    scope: Some(*f),
                    parent: None,
                    implicit: false,
                    param: true,
                    unique: false,
                });
            }
        }
        self.symbols.extend(new);
    }

    /// Finds what each symbol is listed under.
    fn nest(&mut self) {
        let mut order: Vec<usize> = (0..self.symbols.len())
            .filter(|i| self.symbols[*i].scope.is_none())
            .collect();
        order.sort_by_key(|i| {
            let f = &self.symbols[*i].full;
            (f.start, usize::MAX - f.end)
        });
        let mut stack: Vec<usize> = Vec::new();
        for i in order {
            let at = self.symbols[i].at.start;
            while stack
                .last()
                .is_some_and(|p| self.symbols[*p].full.end <= at)
            {
                stack.pop();
            }
            self.symbols[i].parent = stack.last().copied();
            if !self.symbols[i].kind.is_variable() {
                stack.push(i);
            }
        }
    }

    fn find_refs(&mut self) {
        let lang = self.lang.clone();
        for (n, (rule, re)) in lang.refs.iter().enumerate() {
            let src = if rule.strings {
                &self.full_statements
            } else {
                &self.statements
            };
            for c in re.captures_iter(src) {
                let Some(r) = c.name("r") else { continue };
                if rule.list {
                    let mut at = r.start();
                    for w in r.as_str().split(' ') {
                        if !w.is_empty() {
                            self.refs.push(Reference {
                                at: at..at + w.len(),
                                rule: n,
                            });
                        }
                        at += w.len() + 1;
                    }
                } else if !r.is_empty() {
                    self.refs.push(Reference {
                        at: r.range(),
                        rule: n,
                    });
                }
            }
        }
        self.refs.sort_by_key(|r| (r.at.start, r.rule));
        if let Some(re) = &lang.include {
            for c in re.captures_iter(&self.full_statements) {
                let (m, system) = match (c.name("f"), c.name("s")) {
                    (Some(f), _) => (f, false),
                    (None, Some(s)) => (s, true),
                    _ => continue,
                };
                self.includes.push(Include {
                    at: m.range(),
                    name: m.as_str().trim().to_string(),
                    system,
                });
            }
        }
    }

    // ----- mistakes -----------------------------------------------------

    fn check_strings(&mut self) {
        for r in self.scan.open_strings.clone() {
            self.diag(r, Level::Error, "This string is not closed");
        }
    }

    fn check_unique(&mut self) {
        let mut first: HashMap<(Option<usize>, String, Kind), usize> = HashMap::new();
        let mut twice = Vec::new();
        for (i, s) in self.symbols.iter().enumerate().filter(|(_, s)| s.unique) {
            if self.is_conditional(s.at.start) {
                continue;
            }
            match first.entry((s.scope.or(s.parent), self.key(&s.name), s.kind)) {
                std::collections::hash_map::Entry::Occupied(o) => twice.push((*o.get(), i)),
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(i);
                }
            }
        }
        for (a, b) in twice {
            let line = self.line_of(self.symbols[a].at.start) + 1;
            let message = format!(
                "\"{}\" is already defined in line {line}",
                self.symbols[b].name
            );
            self.diag(self.symbols[b].at.clone(), Level::Warning, message);
        }
    }

    pub fn is_conditional(&self, at: usize) -> bool {
        self.conditional.iter().any(|r| r.contains(&at))
    }

    fn check_blocks(&mut self) {
        #[derive(Clone, Copy, PartialEq)]
        enum What {
            Open,
            Mid,
            Close,
        }
        let lang = self.lang.clone();
        if lang.blocks.is_empty() {
            return;
        }
        let blocks_in = lang.spec.blocks_in;
        let mut events: Vec<(Range<usize>, usize, What)> = Vec::new();
        for (n, b) in lang.blocks.iter().enumerate() {
            let mut add = |re: &regex::Regex, what| {
                for m in re.find_iter(&self.statements) {
                    let s = m.as_str();
                    let start = m.start() + (s.len() - s.trim_start().len());
                    let at = start..m.start() + s.trim_end().len();
                    if at.is_empty() {
                        continue;
                    }
                    if !blocks_in.is_empty() && self.section_at(start) != Some(blocks_in) {
                        continue;
                    }
                    if let (What::Open, Some(u)) = (what, &b.unless) {
                        let from = self.statements[..start].rfind('\n').map_or(0, |i| i + 1);
                        let to = self.statements[start..]
                            .find('\n')
                            .map_or(self.statements.len(), |i| start + i);
                        if u.is_match(&self.statements[from..to]) {
                            continue;
                        }
                    }
                    events.push((at, n, what));
                }
            };
            add(&b.open, What::Open);
            add(&b.close, What::Close);
            if let Some(mid) = &b.mid {
                add(mid, What::Mid);
            }
        }
        events.sort_by_key(|(r, n, _)| (r.start, *n));
        let name = |n: usize| lang.blocks[n].block.names;
        let mut found: Vec<(Range<usize>, String)> = Vec::new();
        let open_error = |n: usize| format!("{} without {}", name(n).0, name(n).1);
        // an opener as it is written, not the whole statement
        let short = |r: &Range<usize>| {
            let s = &self.statements[r.clone()];
            let end = s.find('\n').unwrap_or(s.len()).min(80);
            r.start..r.start + s.ceil_char_boundary(end)
        };
        let mut stack: Vec<(usize, Range<usize>)> = Vec::new();
        // conditional compilation: the stack before, and after a branch
        type Branches = (
            usize,
            Range<usize>,
            Vec<(usize, Range<usize>)>,
            Option<Vec<(usize, Range<usize>)>>,
        );
        let mut branches: Vec<Branches> = Vec::new();
        for (at, n, what) in events {
            let block = lang.blocks[n].block;
            if block.conditional {
                match what {
                    What::Open => branches.push((n, at, stack.clone(), None)),
                    What::Mid => {
                        if let Some((_, _, before, first)) = branches.last_mut() {
                            let end = std::mem::replace(&mut stack, before.clone());
                            first.get_or_insert(end);
                        } else {
                            found.push((short(&at), format!("This needs an {}", block.names.0)));
                        }
                    }
                    What::Close => match branches.pop() {
                        Some((_, open, _, first)) => {
                            if let Some(first) = first {
                                stack = first;
                            }
                            self.conditional.push(open.start..at.end);
                        }
                        None => found.push((
                            short(&at),
                            format!("{} without {}", block.names.1, block.names.0),
                        )),
                    },
                }
                continue;
            }
            let floor = stack
                .iter()
                .rposition(|(b, _)| lang.blocks[*b].block.opaque)
                .map_or(0, |i| i + 1);
            match what {
                What::Open => {
                    let hidden = !block.not_in.is_empty()
                        && stack
                            .last()
                            .is_some_and(|(b, _)| name(*b).0 == block.not_in);
                    if !hidden {
                        stack.push((n, at));
                    }
                }
                What::Mid => {
                    let word = self.text[short(&at)].trim().to_string();
                    // `ELSE` belongs to IF and to CASE
                    let fits = |b: usize| {
                        lang.blocks[b]
                            .mid
                            .as_ref()
                            .is_some_and(|m| m.is_match(&word))
                    };
                    if floor == 0 && !stack.iter().any(|(b, _)| fits(*b)) {
                        found.push((short(&at), format!("{word} without {}", block.names.0)));
                    }
                }
                What::Close if block.opaque => match stack.iter().rposition(|(b, _)| *b == n) {
                    Some(i) => stack.truncate(i),
                    None => found.push((
                        short(&at),
                        format!("{} without {}", block.names.1, block.names.0),
                    )),
                },
                What::Close => match stack[floor..].iter().rposition(|(b, _)| *b == n) {
                    Some(i) => {
                        for (b, r) in stack.drain(floor + i..).skip(1) {
                            found.push((short(&r), open_error(b)));
                        }
                    }
                    None if floor > 0 => {}
                    None => found.push((
                        short(&at),
                        format!("{} without {}", block.names.1, block.names.0),
                    )),
                },
            }
        }
        for (n, r, _, _) in &branches {
            found.push((short(r), open_error(*n)));
        }
        let floor = stack.iter().position(|(b, _)| lang.blocks[*b].block.opaque);
        for (n, r) in &stack[..floor.map_or(stack.len(), |f| f + 1)] {
            found.push((short(r), open_error(*n)));
        }
        for (at, message) in found {
            let at = trimmed(&self.text, at);
            self.diag(at, Level::Error, message);
        }
    }

    fn check_brackets(&mut self) {
        let (pairs, by_line) = match self.spec().brackets {
            Brackets::No => return,
            Brackets::All(p) => (p.as_bytes(), false),
            Brackets::Line(p) => (p.as_bytes(), true),
        };
        let src = if by_line {
            self.statements.as_bytes()
        } else {
            self.scan.code.as_bytes()
        };
        let mut found = Vec::new();
        let mut stack: Vec<(u8, usize)> = Vec::new();
        let unclosed = |(c, at): (u8, usize)| {
            let close = pairs[pairs.iter().position(|p| *p == c).expect("a pair") + 1];
            (
                at..at + 1,
                format!("This {} has no {}", c as char, close as char),
            )
        };
        for (i, c) in src.iter().enumerate() {
            if by_line && *c == b'\n' {
                found.extend(stack.drain(..).map(unclosed));
                continue;
            }
            let Some(p) = pairs.iter().position(|p| p == c) else {
                continue;
            };
            if p % 2 == 0 {
                stack.push((*c, i));
                continue;
            }
            match stack.iter().rposition(|(o, _)| *o == pairs[p - 1]) {
                Some(j) => found.extend(stack.drain(j..).skip(1).map(unclosed)),
                None => found.push((i..i + 1, format!("This {} closes nothing", *c as char))),
            }
        }
        found.extend(stack.into_iter().map(unclosed));
        for (at, message) in found.into_iter().take(MAX_DIAGS) {
            self.diag(at, Level::Error, message);
        }
    }
}

/// `r` without the spaces at its ends.
fn trimmed(text: &str, r: Range<usize>) -> Range<usize> {
    let mut end = r.end;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let s = &text[r.start..end];
    r.start..r.start + s.trim_end().len().max(1)
}

/// The code with statements on lines of their own and continued lines
/// joined; offsets stay as they are.
fn statements(spec: &Spec, scan: &Scan) -> (String, String) {
    let code = scan.code.as_bytes();
    let mut out = code.to_vec();
    let mut full = scan.text.as_bytes().to_vec();
    let mut set = |i: usize, c: u8| {
        out[i] = c;
        full[i] = c;
    };
    let mut line = 0;
    for (i, c) in code.iter().enumerate() {
        match *c {
            b'\r' => set(i, b' '),
            b'\n' => {
                if spec.free_form {
                    set(i, b' ');
                } else if spec.continuation != 0 {
                    let last = code[line..i]
                        .iter()
                        .rposition(|c| !c.is_ascii_whitespace())
                        .map(|n| line + n);
                    if let Some(l) = last.filter(|l| code[*l] == spec.continuation) {
                        // `name_` is a name, ` _` continues
                        let alone = l == 0 || code[l - 1].is_ascii_whitespace();
                        if spec.continuation != b'_' || alone {
                            set(l, b' ');
                            set(i, b' ');
                        }
                    }
                }
                line = i + 1;
            }
            c if c != 0 && c == spec.separator => {
                let next = code.get(i + 1).copied().unwrap_or(0);
                let before = if i > 0 { code[i - 1] } else { 0 };
                if c != b':' || (next != b':' && next != b'=' && before != b':') {
                    set(i, b'\n');
                }
            }
            _ => {}
        }
    }
    let text = |v: Vec<u8>| {
        String::from_utf8(v).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    };
    (text(out), text(full))
}

/// The end of the block that the first `{` or `[` after `from` opens,
/// when it follows closely.
fn brace_end(code: &str, from: usize) -> Option<usize> {
    let b = code.as_bytes();
    let open = (from..b.len().min(from + 4000)).find(|i| matches!(b[*i], b'{' | b'[' | b';'))?;
    let (o, c) = match b[open] {
        b'{' => (b'{', b'}'),
        b'[' => (b'[', b']'),
        _ => return None,
    };
    let mut depth = 0;
    for (i, x) in b.iter().enumerate().skip(open) {
        if *x == o {
            depth += 1;
        } else if *x == c {
            depth -= 1;
            if depth == 0 {
                // rebol: func [args] [body]
                let rest = &b[i + 1..];
                let next = rest.iter().position(|c| !c.is_ascii_whitespace());
                if o == b'[' && next.is_some_and(|n| rest[n] == b'[') {
                    continue;
                }
                return Some(i + 1);
            }
        }
    }
    None
}

/// The names in a list of declarations, `a = 1, b(2), c As Long`.
fn declared(spec: &Spec, src: &str, r: Range<usize>) -> Vec<Range<usize>> {
    pieces(src, r)
        .into_iter()
        .filter_map(|p| {
            let s = &src[p.clone()];
            let lead = s.len() - s.trim_start().len();
            let name = &s[lead..];
            let len = name.find(|c| !is_word(spec, c)).unwrap_or(name.len());
            let start = p.start + lead;
            (len > 0 && !name.starts_with(|c: char| c.is_ascii_digit()))
                .then_some(start..start + len)
        })
        .collect()
}

/// Splits at commas that are not inside brackets or quotes.
pub fn pieces(src: &str, r: Range<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut quote = 0u8;
    let mut from = r.start;
    for (i, c) in src.as_bytes()[r.clone()].iter().enumerate() {
        match *c {
            b'"' if quote == 0 || quote == b'"' => quote ^= b'"',
            _ if quote != 0 => {}
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(from..r.start + i);
                from = r.start + i + 1;
            }
            _ => {}
        }
    }
    out.push(from..r.end);
    out
}

const MODIFIERS: &[&str] = &[
    "byval",
    "byref",
    "optional",
    "const",
    "paramarray",
    "inbyref",
    "ref",
    "local",
    "domain",
    "long",
];

/// Where the parameters of function `f` are named.
fn params(spec: &Spec, f: &Symbol, text: &str) -> Vec<Range<usize>> {
    let Some(args) = f.args.as_deref().filter(|a| !a.is_empty()) else {
        return Vec::new();
    };
    // the arguments follow the name
    let Some(at) = text[f.at.end..].find(args).map(|n| f.at.end + n) else {
        return Vec::new();
    };
    let commas = args.contains(',') || args.contains('=') || !spec_spaces(spec);
    let list = if commas {
        pieces(text, at..at + args.len())
    } else {
        let mut out = Vec::new();
        let mut from = at;
        for w in args.split(' ') {
            out.push(from..from + w.len());
            from += w.len() + 1;
        }
        out
    };
    let mut out = Vec::new();
    for p in list {
        let piece = &text[p.clone()];
        let cut = piece.find('=').unwrap_or(piece.len());
        let mut words: Vec<Range<usize>> = Vec::new();
        let mut from = None;
        for (i, c) in piece[..cut].char_indices().chain([(cut, ' ')]) {
            match (is_word(spec, c), from) {
                (true, None) => from = Some(i),
                (false, Some(s)) => {
                    words.push(p.start + s..p.start + i);
                    from = None;
                }
                _ => {}
            }
        }
        words.retain(|w| !text[w.clone()].starts_with(|c: char| c.is_ascii_digit()));
        let is_mod = |w: &Range<usize>| {
            MODIFIERS
                .iter()
                .any(|m| text[w.clone()].eq_ignore_ascii_case(m))
        };
        let name = if spec.type_first {
            words.last()
        } else {
            words.iter().find(|w| !is_mod(w)).or(words.last())
        };
        out.extend(name.cloned());
    }
    out
}

/// Languages that separate parameters with spaces (Tcl, NSIS macros).
fn spec_spaces(spec: &Spec) -> bool {
    matches!(spec.name, "tcl" | "nsis" | "rebol" | "spice")
}

/// The one of `known` that `name` is most likely a slip for.
pub fn nearest<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let limit = match name.chars().count() {
        0..=3 => return None,
        4..=7 => 1,
        _ => 2,
    };
    let name: Vec<char> = name.to_lowercase().chars().collect();
    known
        .filter_map(|k| {
            let other: Vec<char> = k.to_lowercase().chars().collect();
            if other.len().abs_diff(name.len()) > limit {
                return None;
            }
            let d = distance(&name, &other);
            (d > 0 && d <= limit).then_some((d, k))
        })
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

/// Edit distance; two letters swapped count once.
fn distance(a: &[char], b: &[char]) -> usize {
    let w = b.len() + 1;
    let mut d = vec![0; (a.len() + 1) * w];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i * w + j] = if i == 0 || j == 0 {
                i + j
            } else {
                let same = (a[i - 1] != b[j - 1]) as usize;
                let mut best = (d[(i - 1) * w + j] + 1)
                    .min(d[i * w + j - 1] + 1)
                    .min(d[(i - 1) * w + j - 1] + same);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(d[(i - 2) * w + j - 2] + 1);
                }
                best
            };
        }
    }
    d[a.len() * w + b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slips() {
        let known = ["AppName", "AppVersion", "DefaultDirName"];
        let near = |n| nearest(n, known.iter().copied());
        assert_eq!(near("AppNmae"), Some("AppName"));
        assert_eq!(near("DefaltDirNme"), Some("DefaultDirName"));
        assert_eq!(near("AppName"), None);
        assert_eq!(near("Something"), None);
    }
}
