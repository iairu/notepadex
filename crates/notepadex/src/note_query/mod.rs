//! Beyond Notepad++: live tables, lists and cards of notes, as Obsidian's
//! Dataview and Bases show them.
//!
//! A fenced block of a Markdown note holds a query, and the Markdown
//! Preview shows the notes it finds, always up to date:
//!
//! - ```` ```dataview ```` (or ```` ```query ````) in Dataview's language
//!   (dql.rs), or for `query` a search as the Tags panel takes it;
//! - ```` ```base ```` as Obsidian's Bases (base.rs), as is a `.base`
//!   file.
//!
//! The notes are those of the workspace and the open documents, with
//! their front matter, tags and links (crate::wiki's vault). A query only
//! reads them; the preview (ui.rs) also lets a property be edited in its
//! cell.

mod base;
mod dql;
mod eval;
mod expr;
pub mod ui;
pub mod value;

pub use eval::Data;
use eval::{Row, Scope};
use expr::{Error, Expr};
use std::cell::Cell;
use std::cmp::Ordering;
use value::Value;

/// The languages of the fenced blocks that hold a query.
pub const LANGS: &[&str] = &["query", "dataview", "base"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Table,
    List,
    Cards,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub expr: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sort {
    pub expr: Expr,
    pub desc: bool,
}

/// Which notes a query looks at.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Source {
    #[default]
    All,
    Tag(String),
    Folder(String),
    /// The notes that link to `note` (None: the note of the query), or
    /// with `out` those it links to.
    Links {
        note: Option<String>,
        out: bool,
    },
    Search(crate::note_meta::Query),
    Not(Box<Source>),
    And(Box<Source>, Box<Source>),
    Or(Box<Source>, Box<Source>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    pub view: View,
    pub name: String,
    pub columns: Vec<Column>,
    pub source: Source,
    pub flatten: Vec<(String, Expr)>,
    pub filters: Vec<Expr>,
    pub sort: Vec<Sort>,
    pub group: Option<Column>,
    pub group_desc: bool,
    pub group_sort: Vec<Sort>,
    /// A line for each group rather than for each note.
    pub per_group: bool,
    pub limit: Option<usize>,
    /// Cards: the property with the picture.
    pub image: Option<Expr>,
    pub formulas: Vec<(String, Expr)>,
    /// Written as a base: `file.name` has its extension.
    pub bases: bool,
}

/// A line of the result.
#[derive(Debug, Clone, PartialEq)]
pub struct OutRow {
    /// The note it is about; None for a group.
    pub note: Option<usize>,
    pub cells: Vec<Value>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutGroup {
    /// What the notes were grouped by.
    pub key: Option<Value>,
    pub rows: Vec<OutRow>,
}

/// What a query found.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub view: View,
    pub name: String,
    /// The names of the columns, and the property each is when it is one.
    pub columns: Vec<(String, Option<String>)>,
    pub group: Option<String>,
    pub groups: Vec<OutGroup>,
    /// How many lines there were before LIMIT.
    pub total: usize,
}

impl Output {
    pub fn rows(&self) -> impl Iterator<Item = &OutRow> {
        self.groups.iter().flat_map(|g| &g.rows)
    }
}

/// The queries of a block: one, or a base's views. An error says in words
/// what is wrong, and on which line.
pub fn parse(lang: &str, src: &str) -> Result<Vec<Query>, String> {
    let parsed = match lang {
        "base" => base::parse(src),
        "query" if !dql::is_dql(src) => Ok(vec![dql::search(src)]),
        _ => dql::parse(src).map(|q| vec![q]),
    };
    parsed.map_err(|e: Error| {
        let at = e.at.min(src.len());
        let line = src.as_bytes()[..at].iter().filter(|b| **b == b'\n').count() + 1;
        if src.trim().lines().count() > 1 {
            format!("Line {line}: {}", e.message)
        } else {
            e.message
        }
    })
}

fn in_source(s: &Source, i: usize, data: &Data) -> bool {
    let n = &data.vault.notes[i];
    match s {
        Source::All => true,
        Source::Tag(t) => n.meta.has_tag(t),
        Source::Folder(f) => {
            let folder = n.rel.rsplit_once('/').map_or("", |(f, _)| f);
            let f = f.trim_matches('/');
            // `"folder/Note"` is that one note
            eval::in_folder(folder, f)
                || n.rel.eq_ignore_ascii_case(f)
                || n.rel
                    .rsplit_once('.')
                    .is_some_and(|(stem, _)| stem.eq_ignore_ascii_case(f))
        }
        Source::Links { note, out } => {
            let of = match note {
                Some(name) => data.resolve(name, data.this),
                None => data.this,
            };
            let Some(of) = of else { return false };
            let pair = if *out { (of, i) } else { (i, of) };
            data.links_to(pair.0, pair.1)
        }
        Source::Search(q) => q.matches(&n.rel, &n.meta),
        Source::Not(s) => !in_source(s, i, data),
        Source::And(a, b) => in_source(a, i, data) && in_source(b, i, data),
        Source::Or(a, b) => in_source(a, i, data) || in_source(b, i, data),
    }
}

/// The order of two values as a sort has it: what is empty comes last,
/// whichever way it sorts.
fn sorted(a: &Value, b: &Value, desc: bool) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ if desc => b.order(a),
        _ => a.order(b),
    }
}

fn sort_by_keys<T>(items: Vec<T>, sort: &[Sort], key: impl Fn(&T, &Expr) -> Value) -> Vec<T> {
    let mut keyed: Vec<(Vec<Value>, T)> = items
        .into_iter()
        .map(|t| (sort.iter().map(|s| key(&t, &s.expr)).collect(), t))
        .collect();
    keyed.sort_by(|(a, _), (b, _)| {
        sort.iter()
            .enumerate()
            .map(|(i, s)| sorted(&a[i], &b[i], s.desc))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    });
    keyed.into_iter().map(|(_, t)| t).collect()
}

/// Rows FLATTEN may make: a note with many long lists would be too much.
const MAX_ROWS: usize = 100_000;

/// Runs a query over the notes.
pub fn run(q: &Query, data: &Data) -> Output {
    let scope = |row: Option<&Row>, e: &Expr, group: Option<(&Value, &[Row])>| -> Value {
        Scope {
            data,
            row,
            group,
            formulas: &q.formulas,
            bases: q.bases,
            depth: Cell::new(0),
        }
        .eval(e)
    };
    let of_row = |r: &Row, e: &Expr| scope(Some(r), e, None);
    let mut rows: Vec<Row> = (0..data.vault.notes.len())
        .filter(|&i| !data.vault.notes[i].attachment && in_source(&q.source, i, data))
        .map(|note| Row {
            note,
            extra: Vec::new(),
        })
        .collect();
    for (name, e) in &q.flatten {
        let mut next = Vec::new();
        for r in rows {
            let items = match of_row(&r, e) {
                Value::List(l) => l,
                v => vec![v],
            };
            for v in items {
                if next.len() >= MAX_ROWS {
                    break;
                }
                let mut r = r.clone();
                r.extra.push((name.clone(), v));
                next.push(r);
            }
        }
        rows = next;
    }
    rows.retain(|r| q.filters.iter().all(|f| of_row(r, f).truthy()));
    let mut rows = sort_by_keys(rows, &q.sort, of_row);
    let mut total = rows.len();
    if !q.per_group {
        rows.truncate(q.limit.unwrap_or(usize::MAX));
    }
    let out_row = |r: &Row| OutRow {
        note: Some(r.note),
        cells: q.columns.iter().map(|c| of_row(r, &c.expr)).collect(),
        image: q.image.as_ref().and_then(|e| match of_row(r, e) {
            Value::Link(l) => Some(match data.path_of(&l.target, r.note) {
                Some(p) => p.to_string_lossy().into_owned(),
                None => l.target,
            }),
            Value::Str(s) if !s.is_empty() => Some(s),
            _ => None,
        }),
    };
    let groups = match &q.group {
        None => vec![OutGroup {
            key: None,
            rows: rows.iter().map(out_row).collect(),
        }],
        Some(g) => {
            // a note is in the group of each item of a list
            let mut groups: Vec<(Value, Vec<Row>)> = Vec::new();
            let mut index = std::collections::HashMap::new();
            for r in rows {
                let keys = match of_row(&r, &g.expr) {
                    Value::List(l) if !l.is_empty() => eval::unique(l),
                    Value::List(_) => vec![Value::Null],
                    v => vec![v],
                };
                for k in keys {
                    let at = *index.entry(eval::key_of(&k)).or_insert_with(|| {
                        groups.push((k, Vec::new()));
                        groups.len() - 1
                    });
                    groups[at].1.push(r.clone());
                }
            }
            groups.sort_by(|a, b| sorted(&a.0, &b.0, q.group_desc));
            let of_group =
                |(k, rows): &(Value, Vec<Row>), e: &Expr| scope(None, e, Some((k, rows)));
            let mut groups = sort_by_keys(groups, &q.group_sort, of_group);
            if q.per_group {
                total = groups.len();
                groups.truncate(q.limit.unwrap_or(usize::MAX));
                vec![OutGroup {
                    key: None,
                    rows: groups
                        .iter()
                        .map(|g| OutRow {
                            note: None,
                            cells: q.columns.iter().map(|c| of_group(g, &c.expr)).collect(),
                            image: None,
                        })
                        .collect(),
                }]
            } else {
                groups
                    .into_iter()
                    .map(|(k, rows)| OutGroup {
                        key: Some(k),
                        rows: rows.iter().map(out_row).collect(),
                    })
                    .collect()
            }
        }
    };
    let flat = |name: &str| q.flatten.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
    Output {
        view: q.view,
        name: q.name.clone(),
        columns: q
            .columns
            .iter()
            .map(|c| {
                let prop = c.expr.property().filter(|p| !q.per_group && !flat(p));
                (c.name.clone(), prop.map(str::to_string))
            })
            .collect(),
        group: q.group.as_ref().map(|g| g.name.clone()),
        groups,
        total,
    }
}

#[cfg(test)]
mod tests;
