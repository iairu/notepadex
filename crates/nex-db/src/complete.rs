//! What can come at the caret of a SQL document: the tables, views and
//! columns of the database it runs on.
//!
//! The statement is not parsed: it is being typed, so it is seldom
//! correct. Its words tell which tables each (sub)query reads, under which
//! names, and what the clause at the caret takes.

use crate::sql::{self, Token, What};
use crate::{ColumnInfo, Kind, Namespace, TableKind};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Column,
    Table,
    View,
    Schema,
    /// The name a table or subquery has in the statement.
    Alias,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// What is inserted: in quotes where it needs them.
    pub text: String,
    /// The name alone.
    pub name: String,
    /// The type of a column, the schema of a table...
    pub detail: String,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestions {
    /// Where the name being typed starts, in bytes; its quote belongs to it.
    pub start: usize,
    /// Nothing but these can come here: no keyword follows a `.`.
    pub only: bool,
    /// The best first.
    pub list: Vec<Suggestion>,
}

/// The most given.
const MAX: usize = 300;
/// How deep subqueries are looked into for the names of their columns.
const DEEP: usize = 8;

/// The names that can come at byte `caret` of `text`. `columns` gives those
/// of a table (schema, name), when they are known.
pub fn complete<'a>(
    text: &str,
    caret: usize,
    schemas: &'a [Namespace],
    columns: &dyn Fn(&str, &str) -> Option<&'a [ColumnInfo]>,
    kind: Kind,
) -> Option<Suggestions> {
    let range = statement(text, kind, caret)?;
    let part = &text[range.clone()];
    let at = caret - range.start;
    let all = sql::tokens(part, kind);
    // the name being typed, and what is of it already
    let mut start = at;
    let mut prefix = String::new();
    let mut in_quotes = false;
    if let Some(t) = all.iter().find(|t| t.start < at && at <= t.end) {
        let typed = &part[t.start..at];
        match t.what {
            What::Word => {
                if typed.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                start = t.start;
                prefix = typed.to_string();
            }
            What::Quoted { closed } if at < t.end || !closed => {
                start = t.start;
                prefix = unquote(typed);
                in_quotes = true;
            }
            What::Text { closed } if at < t.end || !closed => return None,
            // a line comment goes on to the end of its line
            What::Comment if at < t.end || !part[t.start..t.end].starts_with("/*") => return None,
            _ => {}
        }
    }
    let tokens: Vec<Token> = all
        .into_iter()
        .filter(|t| t.what != What::Comment)
        .collect();
    let s = Statement::read(part, tokens, schemas, columns, kind);
    let before = s.tokens.partition_point(|t| t.end <= start);
    let mut out = Out {
        prefix: prefix.to_lowercase(),
        typed: &prefix,
        in_quotes,
        list: Vec::new(),
    };
    let dotted = before > 0 && s.sign(before - 1, b'.');
    if dotted {
        s.after_dot(before - 1, &mut out);
    } else {
        match s.expected(before) {
            Expected::Nothing => return None,
            Expected::Table => s.tables(&mut out),
            Expected::Column(only) => s.columns_at(before, only, &mut out),
        }
    }
    out.list.sort_by_key(|(rank, _)| *rank);
    let mut list: Vec<Suggestion> = Vec::new();
    for (_, s) in out.list {
        if list.len() == MAX {
            break;
        }
        if !list.iter().any(|x| x.text == s.text) {
            list.push(s);
        }
    }
    if list.is_empty() {
        return None;
    }
    Some(Suggestions {
        start: range.start + start,
        only: dotted || in_quotes,
        list,
    })
}

/// The statement being typed at `caret`, up to where the next one starts.
fn statement(text: &str, kind: Kind, caret: usize) -> Option<Range<usize>> {
    let all = sql::split(text, kind);
    let next = all.partition_point(|r| r.start < caret);
    let r = all[..next].last()?;
    if r.end < caret {
        // its `;` is before the caret
        let gap = sql::tokens(&text[r.end..caret], kind);
        if gap.iter().any(|t| t.what == What::Sign(b';')) {
            return None;
        }
    }
    let end = all.get(next).map_or(text.len(), |r| r.start);
    let ends = r.end.max(caret).min(end);
    Some(r.start..ends)
}

fn unquote(t: &str) -> String {
    let Some(open) = t.chars().next() else {
        return String::new();
    };
    let close = if open == '[' { ']' } else { open };
    let inner = &t[open.len_utf8()..];
    let inner = inner.strip_suffix(close).unwrap_or(inner);
    inner.replace(&format!("{close}{close}"), &close.to_string())
}

struct Out<'t> {
    /// In small letters.
    prefix: String,
    typed: &'t str,
    in_quotes: bool,
    list: Vec<(u8, Suggestion)>,
}

impl Out<'_> {
    /// How well a name goes on from what was typed: 0 is best.
    fn rank(&self, name: &str) -> Option<u8> {
        if name == self.typed && !self.in_quotes {
            return None;
        }
        let lower = name.to_lowercase();
        if lower.starts_with(&self.prefix) {
            Some(0)
        } else if self.prefix.chars().count() < 2 {
            None
        } else if lower
            .match_indices(&self.prefix)
            .any(|(i, _)| lower[..i].ends_with(|c: char| !c.is_alphanumeric()))
        {
            Some(1)
        } else {
            lower.contains(&self.prefix).then_some(2)
        }
    }

    /// `before`: what goes before the name (`o.`).
    fn add(&mut self, before: &str, name: &str, detail: String, item: Item, kind: Kind) {
        if self.in_quotes && !before.is_empty() {
            return;
        }
        let Some(rank) = self.rank(name) else {
            return;
        };
        let written = if self.in_quotes {
            sql::quote_name(name, kind)
        } else {
            sql::name(name, kind)
        };
        self.list.push((
            rank,
            Suggestion {
                text: format!("{before}{written}"),
                name: name.to_string(),
                detail,
                item,
            },
        ));
    }
}

/// What the clause at the caret takes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Expected {
    Nothing,
    Table,
    /// A column, of the table that token `.0` begins if there is one.
    Column(Option<usize>),
}

/// Where the rows of a FROM come from.
#[derive(Debug, Clone)]
enum Source {
    Table {
        schema: String,
        table: String,
    },
    /// A subquery, or one of WITH: the names of its columns.
    Query(Vec<String>),
    /// A function, or a table that is not there (yet).
    Unknown,
}

/// A table of a FROM, JOIN, UPDATE or INTO.
#[derive(Debug, Clone)]
struct Ref {
    /// The token it begins at.
    at: usize,
    name: String,
    /// `name` is not the table's own.
    alias: bool,
    source: Source,
}

/// A query: the statement itself, or one in brackets or after a UNION.
#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    refs: Vec<Ref>,
}

/// A query of WITH.
struct Cte {
    name: String,
    columns: Vec<String>,
    scope: usize,
}

struct Statement<'t, 'a, 'f> {
    text: &'t str,
    kind: Kind,
    tokens: Vec<Token>,
    /// The scope each token is in, and how many brackets of it are open.
    place: Vec<(usize, usize)>,
    /// The same right after each token.
    after: Vec<(usize, usize)>,
    /// The `)` of each `(`, and the scope that starts in it.
    close: Vec<Option<usize>>,
    inner: Vec<Option<usize>>,
    scopes: Vec<Scope>,
    ctes: Vec<Cte>,
    schemas: &'a [Namespace],
    columns: &'f dyn Fn(&str, &str) -> Option<&'a [ColumnInfo]>,
}

impl<'t, 'a, 'f> Statement<'t, 'a, 'f> {
    fn read(
        text: &'t str,
        tokens: Vec<Token>,
        schemas: &'a [Namespace],
        columns: &'f dyn Fn(&str, &str) -> Option<&'a [ColumnInfo]>,
        kind: Kind,
    ) -> Self {
        let n = tokens.len();
        let mut s = Statement {
            text,
            kind,
            tokens,
            place: Vec::with_capacity(n),
            after: Vec::with_capacity(n),
            close: vec![None; n],
            inner: vec![None; n],
            scopes: vec![Scope::default()],
            ctes: Vec::new(),
            schemas,
            columns,
        };
        // brackets: with a query in them they are a scope of their own
        let mut now = (0, 0);
        let mut open: Vec<(usize, (usize, usize))> = Vec::new();
        for i in 0..n {
            if s.sign(i, b'(') {
                s.place.push(now);
                open.push((i, now));
                if s.is(i + 1, &["SELECT", "WITH", "VALUES"]) {
                    s.scopes.push(Scope {
                        parent: Some(now.0),
                        ..Default::default()
                    });
                    now = (s.scopes.len() - 1, 0);
                    s.inner[i] = Some(now.0);
                } else {
                    now.1 += 1;
                }
            } else if s.sign(i, b')') {
                if let Some((from, outer)) = open.pop() {
                    s.close[from] = Some(i);
                    now = outer;
                }
                s.place.push(now);
            } else {
                if s.is(i, &["UNION", "INTERSECT", "EXCEPT"]) {
                    s.scopes.push(Scope {
                        parent: s.scopes[now.0].parent,
                        ..Default::default()
                    });
                    now = (s.scopes.len() - 1, 0);
                }
                s.place.push(now);
            }
            s.after.push(now);
        }
        for i in 0..n {
            s.read_cte(i);
        }
        // inner queries first: they are the later ones
        for scope in (0..s.scopes.len()).rev() {
            s.read_refs(scope);
        }
        // those of WITH can name each other, in any order
        for scope in 0..s.scopes.len() {
            s.read_refs(scope);
        }
        s
    }

    fn str(&self, i: usize) -> &'t str {
        self.tokens
            .get(i)
            .map_or("", |t| &self.text[t.start..t.end])
    }

    fn sign(&self, i: usize, c: u8) -> bool {
        self.tokens.get(i).is_some_and(|t| t.what == What::Sign(c))
    }

    /// Whether token `i` is one of these keywords.
    fn is(&self, i: usize, words: &[&str]) -> bool {
        self.tokens.get(i).is_some_and(|t| t.what == What::Word)
            && words.iter().any(|w| w.eq_ignore_ascii_case(self.str(i)))
    }

    /// The name token `i` is, without its quotes.
    fn name(&self, i: usize) -> Option<String> {
        match self.tokens.get(i)?.what {
            What::Quoted { .. } => Some(unquote(self.str(i))),
            What::Word => {
                let w = self.str(i);
                let ok =
                    !w.starts_with(|c: char| c.is_ascii_digit()) && !sql::is_reserved(w, self.kind);
                ok.then(|| w.to_string())
            }
            _ => None,
        }
    }

    /// `name [(a, b)] AS [NOT] [MATERIALIZED] (SELECT ...` at token `i`.
    fn read_cte(&mut self, i: usize) {
        let first = i > 0 && (self.is(i - 1, &["WITH", "RECURSIVE"]) || self.sign(i - 1, b','));
        let Some(name) = self.name(i).filter(|_| first) else {
            return;
        };
        let mut j = i + 1;
        let mut columns = Vec::new();
        if self.sign(j, b'(') {
            let Some(end) = self.close[j] else { return };
            columns = (j + 1..end).filter_map(|k| self.name(k)).collect();
            j = end + 1;
        }
        if !self.is(j, &["AS"]) {
            return;
        }
        j += 1;
        while self.is(j, &["NOT", "MATERIALIZED"]) {
            j += 1;
        }
        if let Some(scope) = self.inner.get(j).copied().flatten() {
            self.ctes.push(Cte {
                name,
                columns,
                scope,
            });
        }
    }

    /// Finds the tables of a scope.
    fn read_refs(&mut self, scope: usize) {
        let mut refs = Vec::new();
        // a table comes next
        let mut wanted = false;
        // the brackets around the FROM whose list goes on
        let mut list: Option<usize> = None;
        let mut i = 0;
        while i < self.tokens.len() {
            let (at, depth) = self.place[i];
            if at != scope {
                i += 1;
                continue;
            }
            if wanted {
                if self.is(i, &["ONLY", "LATERAL", "IF", "NOT", "EXISTS"])
                    || (self.sign(i, b'(') && self.inner[i].is_none())
                {
                    i += 1;
                    continue;
                }
                wanted = false;
                if let Some((r, next)) = self.read_ref(i) {
                    refs.push(r);
                    i = next;
                    continue;
                }
            }
            if self.table_next(i) {
                wanted = true;
                if self.is(i, &["FROM"]) {
                    list = Some(depth);
                }
            } else if self.sign(i, b',') {
                wanted = list == Some(depth);
            } else if self.is(i, ENDS_FROM) {
                list = None;
            }
            i += 1;
        }
        self.scopes[scope].refs = refs;
    }

    /// Whether the table's name comes after token `i`.
    fn table_next(&self, i: usize) -> bool {
        let depth = self.place[i].1;
        let first = |words: &[&str]| self.is(0, words);
        let after = |words: &[&str]| i > 0 && self.is(i - 1, words);
        match self.str(i).to_ascii_uppercase().as_str() {
            // not `extract(year from x)`, `is distinct from x`
            "FROM" => depth == 0 && !after(&["DISTINCT"]),
            "JOIN" | "STRAIGHT_JOIN" | "INTO" | "REFERENCES" => true,
            // not `for update`, `on conflict do update`, `on duplicate key
            // update`
            "UPDATE" => !after(&["FOR", "DO", "KEY", "THEN", "ON"]),
            "TABLE" => !first(&["CREATE"]),
            "VIEW" => first(&["DROP", "ALTER", "REFRESH"]),
            "ON" => first(&["CREATE"]) && self.place[i].0 == 0 && depth == 0,
            "USING" => first(&["DELETE", "MERGE"]) && !self.sign(i + 1, b'('),
            "TRUNCATE" | "DESCRIBE" | "DESC" | "ANALYZE" | "VACUUM" => {
                i == 0 && !self.is(1, &["TABLE"])
            }
            _ => false,
        }
    }

    /// The table that token `i` begins, and the token after it.
    fn read_ref(&self, i: usize) -> Option<(Ref, usize)> {
        let mut j = i + 1;
        let (mut name, source) = if let Some(scope) = self.inner[i] {
            j = self.close[i]? + 1;
            (String::new(), Source::Query(self.outputs(scope, 0)))
        } else {
            let mut path = vec![self.name(i)?];
            while self.sign(j, b'.') {
                match self.name(j + 1) {
                    Some(n) => path.push(n),
                    // `schema.` and nothing yet
                    None => return None,
                }
                j += 2;
            }
            let table = path.pop().unwrap_or_default();
            let schema = path.pop();
            // `generate_series(1, 9) g`; but `INTO t (a, b)`
            let call = self.sign(j, b'(')
                && i > 0
                && !self.is(i - 1, &["INTO", "ON", "REFERENCES", "EXISTS"]);
            if call {
                j = self.close[j]? + 1;
                (table, Source::Unknown)
            } else {
                let source = self.resolve(schema.as_deref(), &table);
                (table, source)
            }
        };
        let mut alias = false;
        let named = if self.is(j, &["AS"]) { j + 1 } else { j };
        if let Some(n) = self
            .name(named)
            .filter(|_| !self.is(named, NOT_ALIAS) && self.place[named] == self.place[i])
        {
            name = n;
            alias = true;
            j = named + 1;
        }
        Some((
            Ref {
                at: i,
                name,
                alias,
                source,
            },
            j,
        ))
    }

    fn resolve(&self, schema: Option<&str>, table: &str) -> Source {
        if schema.is_none() {
            let cte = self
                .ctes
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(table));
            if let Some(c) = cte {
                return Source::Query(if c.columns.is_empty() {
                    self.outputs(c.scope, 0)
                } else {
                    c.columns.clone()
                });
            }
        }
        let find = |same: fn(&str, &str) -> bool| {
            self.schemas
                .iter()
                .filter(|n| schema.map_or(n.default, |s| same(&n.name, s)))
                .find_map(|n| {
                    let t = n.tables.iter().find(|t| same(&t.name, table))?;
                    Some(Source::Table {
                        schema: n.name.clone(),
                        table: t.name.clone(),
                    })
                })
        };
        find(|a, b| a == b)
            .or_else(|| find(|a, b| a.eq_ignore_ascii_case(b)))
            .unwrap_or(Source::Unknown)
    }

    /// The columns of a table: names and types.
    fn columns_of(&self, source: &Source) -> Vec<(String, String)> {
        match source {
            Source::Table { schema, table } => (self.columns)(schema, table)
                .unwrap_or_default()
                .iter()
                .map(|c| (c.name.clone(), c.ty.clone()))
                .collect(),
            Source::Query(names) => names.iter().map(|n| (n.clone(), String::new())).collect(),
            Source::Unknown => Vec::new(),
        }
    }

    /// The names of the columns a query gives.
    fn outputs(&self, scope: usize, deep: usize) -> Vec<String> {
        if deep > DEEP {
            return Vec::new();
        }
        let mine = |i: &usize| self.place[*i] == (scope, 0);
        let all: Vec<usize> = (0..self.tokens.len()).filter(mine).collect();
        let Some(select) = all.iter().position(|i| self.is(*i, &["SELECT"])) else {
            return Vec::new();
        };
        let list: Vec<usize> = all[select + 1..]
            .iter()
            .copied()
            .skip_while(|i| self.is(*i, &["DISTINCT", "ALL"]))
            .take_while(|i| !self.is(*i, &["FROM", "INTO", "WHERE", "ORDER", "LIMIT", "GROUP"]))
            .collect();
        let mut out = Vec::new();
        for item in list.split(|i| self.sign(*i, b',')) {
            let Some(last) = item.last().copied() else {
                continue;
            };
            if self.sign(last, b'*') {
                let of = (item.len() >= 3 && self.sign(item[item.len() - 2], b'.'))
                    .then(|| self.name(item[item.len() - 3]))
                    .flatten();
                for r in &self.scopes[scope].refs {
                    if of.as_ref().is_none_or(|o| r.name.eq_ignore_ascii_case(o)) {
                        out.extend(self.columns_of(&r.source).into_iter().map(|c| c.0));
                    }
                }
            } else if let Some(n) = self.name(last) {
                out.push(n);
            }
        }
        out
    }

    /// The tables that can be named at the caret, the nearest first.
    fn visible(&self, before: usize) -> Vec<&Ref> {
        let mut out = Vec::new();
        let mut scope = Some(before.checked_sub(1).map_or(0, |i| self.after[i].0));
        while let Some(s) = scope {
            out.extend(self.scopes[s].refs.iter());
            scope = self.scopes[s].parent;
        }
        out
    }

    /// What can come after the first `before` tokens.
    fn expected(&self, before: usize) -> Expected {
        let Some(prev) = before.checked_sub(1) else {
            return Expected::Nothing;
        };
        let (scope, depth) = self.after[prev];
        if self.table_next(prev)
            || (self.is(prev, &["ONLY", "LATERAL"]) && self.table_next(prev.saturating_sub(1)))
            || (self.is(prev, &["EXISTS"]) && self.is(0, &["DROP", "ALTER", "TRUNCATE"]))
        {
            return Expected::Table;
        }
        // the clause: the last such word of this query, outside of
        // brackets that are closed already
        let clause = (0..before)
            .rev()
            .filter(|i| self.place[*i].0 == scope && self.place[*i].1 <= depth)
            .find(|i| self.is(*i, CLAUSES) && self.is_open(*i, before));
        let word = clause.map(|i| self.str(i).to_ascii_uppercase());
        let word = word.as_deref().unwrap_or_default();
        let level = clause.map_or(0, |i| self.place[i].1);
        let comma = self.sign(prev, b',');
        if comma && matches!(word, "FROM" | "JOIN") {
            // after `FROM a JOIN b ON ..., ` too
            if depth == level {
                return Expected::Table;
            }
        }
        if comma && word == "ON" && depth == level && !self.is(0, &["CREATE"]) {
            return Expected::Table;
        }
        // after a name, a value or a bracket comes an operator, a keyword
        // or a new name
        let done = match self.tokens[prev].what {
            What::Quoted { .. } | What::Text { .. } => true,
            What::Sign(b')' | b']') => true,
            What::Sign(b'*') => {
                prev == 0
                    || self.is(prev - 1, &["SELECT", "DISTINCT", "ALL"])
                    || [b',', b'.', b'('].iter().any(|c| self.sign(prev - 1, *c))
            }
            What::Word => {
                let w = self.str(prev);
                w.starts_with(|c: char| c.is_ascii_digit())
                    || self.is(prev, &["AS", "NULL", "TRUE", "FALSE", "END", "DEFAULT"])
                    || !(sql::is_reserved(w, self.kind) || self.is(prev, OPERATORS))
            }
            _ => false,
        };
        if done {
            return Expected::Nothing;
        }
        match word {
            "" | "VALUES" | "LIMIT" | "OFFSET" | "WITH" | "TABLE" | "FETCH" => Expected::Nothing,
            // INTO t (a, b); only a bracket: `INTO t a` is an alias
            "INTO" | "REFERENCES" => match depth > level {
                true => Expected::Column(Some(self.name_after(clause))),
                false => Expected::Nothing,
            },
            "ON" if self.is(0, &["CREATE"]) && scope == 0 => {
                Expected::Column(Some(self.name_after(clause)))
            }
            _ => Expected::Column(None),
        }
    }

    /// The token after a clause's word.
    fn name_after(&self, clause: Option<usize>) -> usize {
        clause.map_or(0, |i| i + 1)
    }

    /// Whether no bracket around token `i` is closed before `before`.
    fn is_open(&self, i: usize, before: usize) -> bool {
        let depth = self.place[i].1;
        self.place[i..before]
            .iter()
            .filter(|p| p.0 == self.place[i].0)
            .all(|p| p.1 >= depth)
    }

    /// The names of tables, then of schemas.
    fn tables(&self, out: &mut Out) {
        for c in &self.ctes {
            out.add("", &c.name, "WITH".into(), Item::Alias, self.kind);
        }
        for default in [true, false] {
            for n in self.schemas.iter().filter(|n| n.default == default) {
                let before = if default {
                    String::new()
                } else {
                    format!("{}.", sql::name(&n.name, self.kind))
                };
                self.tables_of(n, &before, out);
            }
        }
        if self.schemas.len() > 1 {
            for n in self.schemas {
                out.add("", &n.name, "schema".into(), Item::Schema, self.kind);
            }
        }
    }

    fn tables_of(&self, n: &Namespace, before: &str, out: &mut Out) {
        for t in &n.tables {
            let (item, what) = match t.kind {
                TableKind::Table => (Item::Table, "table"),
                TableKind::View => (Item::View, "view"),
            };
            out.add(before, &t.name, what.into(), item, self.kind);
        }
    }

    /// The columns of the tables of the query at the caret, and the names
    /// of these tables. `only`: of the table that token begins.
    fn columns_at(&self, before: usize, only: Option<usize>, out: &mut Out) {
        let mut refs = self.visible(before);
        if let Some(i) = only {
            refs.retain(|r| r.at == i);
        }
        let mut seen: Vec<(&Ref, Vec<(String, String)>)> = refs
            .into_iter()
            .map(|r| (r, self.columns_of(&r.source)))
            .collect();
        // JOIN b USING (: what both have
        let using = before >= 2 && self.sign(before - 1, b'(') && self.is(before - 2, &["USING"]);
        if using {
            let count = |n: &str| {
                seen.iter()
                    .filter(|(_, c)| c.iter().any(|c| c.0 == n))
                    .count()
            };
            let shared: Vec<(String, String)> = seen
                .iter()
                .flat_map(|(_, c)| c)
                .filter(|c| count(&c.0) > 1)
                .cloned()
                .collect();
            for (name, ty) in shared {
                out.add("", &name, ty, Item::Column, self.kind);
            }
            return;
        }
        if seen.iter().all(|(_, c)| c.is_empty()) && only.is_none() && !out.prefix.is_empty() {
            // no FROM yet: the columns of every table
            for n in self.schemas.iter().filter(|n| n.default) {
                for t in &n.tables {
                    for c in (self.columns)(&n.name, &t.name).unwrap_or_default() {
                        out.add("", &c.name, t.name.clone(), Item::Column, self.kind);
                    }
                }
            }
        }
        let several = seen.len() > 1;
        for i in 0..seen.len() {
            let (r, columns) = (seen[i].0, std::mem::take(&mut seen[i].1));
            for (name, ty) in &columns {
                let twice = seen
                    .iter()
                    .any(|(_, c)| c.iter().any(|c| c.0.eq_ignore_ascii_case(name)));
                let of = sql::name(&r.name, self.kind);
                let detail = match (several && !r.name.is_empty(), ty.is_empty()) {
                    (false, _) => ty.clone(),
                    (true, true) => r.name.clone(),
                    (true, false) => format!("{}  {ty}", r.name),
                };
                let before = if twice && !r.name.is_empty() {
                    format!("{of}.")
                } else {
                    String::new()
                };
                out.add(&before, name, detail, Item::Column, self.kind);
            }
            seen[i].1 = columns;
        }
        if only.is_some() {
            return;
        }
        for (r, _) in &seen {
            if r.name.is_empty() {
                continue;
            }
            let detail = match (&r.source, r.alias) {
                (Source::Table { table, .. }, true) => table.clone(),
                (Source::Query(_), _) => "query".into(),
                _ => "table".into(),
            };
            out.add("", &r.name, detail, Item::Alias, self.kind);
        }
    }

    /// The names after the `.` that is token `dot`.
    fn after_dot(&self, dot: usize, out: &mut Out) {
        let name = |i: Option<usize>| {
            let i = i?;
            // `order.` is a name now, reserved or not
            match self.tokens[i].what {
                What::Word if !self.str(i).starts_with(|c: char| c.is_ascii_digit()) => {
                    Some(self.str(i).to_string())
                }
                What::Quoted { .. } => Some(unquote(self.str(i))),
                _ => None,
            }
        };
        let Some(owner) = name(dot.checked_sub(1)) else {
            return;
        };
        let columns = |source: &Source, out: &mut Out| {
            for (name, ty) in self.columns_of(source) {
                out.add("", &name, ty, Item::Column, self.kind);
            }
        };
        if dot >= 2 && self.sign(dot - 2, b'.') {
            let schema = name(dot.checked_sub(3));
            columns(&self.resolve(schema.as_deref(), &owner), out);
            return;
        }
        let schema = self
            .schemas
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case(&owner));
        let table_wanted = self.expected(dot - 1) == Expected::Table;
        let r = self
            .visible(dot)
            .into_iter()
            .find(|r| r.name.eq_ignore_ascii_case(&owner));
        match (r, schema) {
            (_, Some(n)) if table_wanted => self.tables_of(n, "", out),
            (Some(r), _) => columns(&r.source, out),
            (None, Some(n)) => self.tables_of(n, "", out),
            // its FROM is not typed yet
            _ => columns(&self.resolve(None, &owner), out),
        }
    }
}

/// The words that say what comes after them.
const CLAUSES: &[&str] = &[
    "SELECT",
    "FROM",
    "JOIN",
    "ON",
    "USING",
    "WHERE",
    "GROUP",
    "ORDER",
    "PARTITION",
    "HAVING",
    "SET",
    "INTO",
    "VALUES",
    "UPDATE",
    "RETURNING",
    "LIMIT",
    "OFFSET",
    "FETCH",
    "WITH",
    "TABLE",
    "COLUMN",
    "REFERENCES",
];

/// The list of a FROM ends at these.
const ENDS_FROM: &[&str] = &[
    "WHERE",
    "GROUP",
    "ORDER",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "FETCH",
    "SET",
    "WINDOW",
    "RETURNING",
    "VALUES",
    "SELECT",
    "FOR",
];

/// Words after a table that are no name for it, though some dialect allows
/// them as names.
const NOT_ALIAS: &[&str] = &[
    "SET",
    "VALUES",
    "VALUE",
    "FORCE",
    "USE",
    "IGNORE",
    "PARTITION",
    "TABLESAMPLE",
    "STRAIGHT_JOIN",
    "INDEXED",
    "RENAME",
    "MODIFY",
    "CHANGE",
    "RECURSIVE",
    "MATCH",
];

/// Words an operand comes after, though they are not reserved everywhere.
const OPERATORS: &[&str] = &[
    "GLOB",
    "REGEXP",
    "RLIKE",
    "MATCH",
    "XOR",
    "DIV",
    "MOD",
    "COLUMN",
    "RENAME",
    "MODIFY",
    "CHANGE",
    "PARTITION",
    "INTERVAL",
    "BINARY",
    "DISTINCTROW",
    "KEY",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Columns, Table};

    fn catalog() -> (Vec<Namespace>, Columns) {
        let mut columns = Columns::new();
        let mut schema = |name: &str, default, tables: &[(&str, &[&str])]| Namespace {
            name: name.into(),
            default,
            tables: tables
                .iter()
                .map(|(t, list)| {
                    let list = list.iter().map(|c| ColumnInfo {
                        name: c.to_string(),
                        ty: "int".into(),
                        ..Default::default()
                    });
                    columns.insert((name.into(), t.to_string()), list.collect());
                    Table {
                        name: t.to_string(),
                        kind: TableKind::Table,
                    }
                })
                .collect(),
        };
        let schemas = vec![
            schema(
                "public",
                true,
                &[
                    ("customers", &["id", "name", "city"]),
                    ("orders", &["id", "customer_id", "total", "Paid On"]),
                    ("Order", &["key"]),
                ],
            ),
            schema("sales", false, &[("targets", &["month", "goal"])]),
        ];
        (schemas, columns)
    }

    /// The list at `|`.
    fn all(sql: &str, kind: Kind) -> Option<Suggestions> {
        let caret = sql.find('|').expect("a caret");
        let text = sql.replacen('|', "", 1);
        let (schemas, columns) = catalog();
        // `complete` keeps nothing
        let get = |s: &str, t: &str| {
            columns
                .get(&(s.to_string(), t.to_string()))
                .map(Vec::as_slice)
        };
        complete(&text, caret, &schemas, &get, kind)
    }

    fn at(sql: &str) -> Vec<String> {
        let found = all(sql, Kind::Postgres);
        found.map_or(Vec::new(), |s| s.list.into_iter().map(|s| s.text).collect())
    }

    #[test]
    fn tables_where_a_table_comes() {
        let tables = [
            "customers",
            "orders",
            "\"Order\"",
            "sales.targets",
            "public",
            "sales",
        ];
        for sql in [
            "select * from |",
            "select 1; select * from |; select 2",
            "select * from customers c, |",
            "select * from customers c join |\nwhere c.id = 1",
            "update |",
            "insert into |",
            "delete from |",
            "drop table if exists |",
            "create index i on |",
            "select * from customers where id in (select id from |)",
        ] {
            assert_eq!(at(sql), tables, "{sql}");
        }
        assert_eq!(at("select * from o|"), ["orders", "\"Order\""]);
        // from the middle of a name too, after those that start so
        assert_eq!(at("select * from arg|"), ["sales.targets"]);
        assert_eq!(at("select * from sales.|"), ["targets"]);
        assert_eq!(
            at("with recent as (select 1) select * from rec|"),
            ["recent"]
        );
    }

    #[test]
    fn columns_of_the_tables_of_the_query() {
        let customer = ["id", "name", "city", "customers"];
        for sql in [
            "select | from customers",
            "select * from customers where |",
            "select * from customers where id = 1 and |",
            "select count(|) from customers",
            "select * from customers order by |",
            "select id, | from customers",
            "update customers set |",
            "update customers set name = 'x' where |",
            "delete from customers where |",
            "select * from customers where (id = 1 or |",
        ] {
            assert_eq!(at(sql), customer, "{sql}");
        }
        assert_eq!(at("insert into customers (id, |"), ["id", "name", "city"]);
        assert_eq!(
            at("create index i on customers (|)"),
            ["id", "name", "city"]
        );
        assert_eq!(at("select na| from customers"), ["name"]);
        // two tables have an id: which one is said
        assert_eq!(
            at("select | from customers c join orders o on true"),
            [
                "c.id",
                "name",
                "city",
                "o.id",
                "customer_id",
                "total",
                "\"Paid On\"",
                "c",
                "o"
            ]
        );
        assert_eq!(
            at("select * from customers a join customers b using (n|"),
            ["name"]
        );
        // without a FROM those of every table
        assert_eq!(at("select cust|"), ["customer_id"]);
        assert!(at("select |").is_empty());
    }

    #[test]
    fn columns_after_a_dot() {
        let order = ["id", "customer_id", "total", "\"Paid On\""];
        for sql in [
            "select o.| from orders o",
            "select o.| from customers c, orders as o where 1",
            "select * from customers c join orders o on c.id = o.|",
            "select orders.| from orders",
            // not named yet
            "select orders.|",
            "select public.orders.|",
            "select * from customers c where exists (select 1 from orders o where o.|)",
            "select * from orders o where o.id in (select id from customers where o.|)",
        ] {
            assert_eq!(at(sql), order, "{sql}");
        }
        assert_eq!(at("select o.cu| from orders o"), ["customer_id"]);
        // no keyword comes there
        assert!(
            all("select o.| from orders o", Kind::Postgres)
                .unwrap()
                .only
        );
        assert!(at("select x.| from orders o").is_empty());
        assert!(at("select 1.| from orders o").is_empty());
        // a subquery's tables are its own
        assert!(at("select o.| from (select id from orders o) x").is_empty());
    }

    #[test]
    fn columns_of_queries() {
        assert_eq!(
            at("select x.| from (select id, total * 2 as twice, max(id) top from orders) x"),
            ["id", "twice", "top"]
        );
        assert_eq!(
            at("with a as (select * from customers), b(n) as (select 1) select a.| from a, b"),
            ["id", "name", "city"]
        );
        assert_eq!(at("with b(n) as (select 1) select b.| from b"), ["n"]);
        assert_eq!(
            at("select x.| from (select c.*, o.total from customers c, orders o) x"),
            ["id", "name", "city", "total"]
        );
        // each side of a UNION has its tables
        assert_eq!(
            at("select id from orders union select | from customers"),
            ["id", "name", "city", "customers"]
        );
        // a query that names itself ends
        assert!(at("with a as (select * from a) select a.| from a").is_empty());
    }

    #[test]
    fn nothing_where_no_name_comes() {
        for sql in [
            "|",
            "sel|",
            "select 1; |",
            "select 'o| from orders",
            "select 1 -- o|",
            "select /* o| */ 1 from orders",
            "select id | from orders",
            "select * | from orders",
            "select * from orders |",
            "select * from orders as |",
            "select id as | from orders",
            "insert into orders values (|",
            "create table |",
            "create table x (|",
            "select * from orders limit |",
            "select 12| from orders",
            "select count(id) | from orders",
        ] {
            assert!(all(sql, Kind::Postgres).is_none(), "{sql}");
        }
        // FROM inside of a function is no FROM
        assert_eq!(
            at("select extract(year from |) from customers"),
            ["id", "name", "city", "customers"]
        );
    }

    #[test]
    fn names_in_quotes() {
        let s = all("select * from \"o|", Kind::Postgres).unwrap();
        assert_eq!((s.start, s.only), (14, true));
        let texts: Vec<&str> = s.list.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["\"orders\"", "\"Order\""]);
        // the editor closes the quote by itself
        assert_eq!(at("select \"Pa|\" from orders"), ["\"Paid On\""]);
        let my = all("select `Pa|` from orders", Kind::MySql).unwrap();
        assert_eq!(my.list[0].text, "`Paid On`");
        // a string there
        assert!(all("select \"Pa|\" from orders", Kind::MySql).is_none());
    }

    #[test]
    fn no_text_breaks_it() {
        let sql = "with a(x) as (select 'é', \"b\".c from (select * from t) q union select 1) update t set a = (((b.c), d) returning *; insert into x.y.z (";
        for (i, _) in sql.char_indices() {
            for (j, _) in sql.char_indices().filter(|(j, _)| *j >= i) {
                for k in Kind::ALL {
                    let _ = complete(&sql[i..], j - i, &catalog().0, &|_, _| None, k);
                }
            }
        }
    }
}
