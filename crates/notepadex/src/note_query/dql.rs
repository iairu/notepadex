//! Queries in the language of Dataview:
//!
//! ```text
//! TABLE status, due AS "Due" FROM #project AND "Work"
//! WHERE due < date(today) + dur(7 days)
//! SORT due ASC
//! GROUP BY status
//! LIMIT 20
//! ```
//!
//! `LIST` shows a list, and `CARDS`, which Dataview does not have, cards.

use super::expr::{err, Error, Expr, Parser, Tok};
use super::value::Value;
use super::{Column, Query, Sort, Source, View};

const CLAUSES: &[&str] = &["from", "where", "sort", "group", "flatten", "limit"];

/// Whether `src` is a query in this language: it starts with its words.
pub fn is_dql(src: &str) -> bool {
    let line = src
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("//"))
        .unwrap_or("");
    let word = line.split_whitespace().next().unwrap_or("");
    ["table", "list", "cards", "task", "calendar"]
        .iter()
        .any(|w| word.eq_ignore_ascii_case(w))
}

fn at_clause(p: &Parser) -> bool {
    CLAUSES.iter().any(|c| p.is_word(0, c))
}

/// `AS "name"` or `AS name`.
fn alias(p: &mut Parser) -> Result<Option<String>, Error> {
    if !p.word("as") {
        return Ok(None);
    }
    match p.next() {
        Tok::Str(s) | Tok::Ident(s) => Ok(Some(s)),
        _ => {
            p.at = p.at.saturating_sub(1);
            p.unexpected("A name after AS")
        }
    }
}

/// An expression and the name of its column: the one given, else its
/// source.
fn named(p: &mut Parser) -> Result<(Expr, String), Error> {
    let start = p.pos();
    let e = p.expr()?;
    let end = p.toks[p.at.saturating_sub(1)].range.end;
    let src = p.src[start..end].split_whitespace().collect::<Vec<_>>();
    let name = alias(p)?.unwrap_or_else(|| src.join(" "));
    Ok((e, name))
}

pub fn parse(src: &str) -> Result<Query, Error> {
    let mut p = Parser::new(src, true)?;
    let at = p.pos();
    let mut q = Query {
        view: if p.word("table") {
            View::Table
        } else if p.word("list") {
            View::List
        } else if p.word("cards") {
            View::Cards
        } else if p.is_word(0, "task") || p.is_word(0, "calendar") {
            return err(at, "Only TABLE, LIST and CARDS queries are supported");
        } else {
            return p.unexpected("TABLE, LIST or CARDS");
        },
        ..Query::default()
    };
    let mut with_id = true;
    if p.is_word(0, "without") && p.is_word(1, "id") {
        p.next();
        p.next();
        with_id = false;
    }
    while *p.peek() != Tok::End && !at_clause(&p) {
        let (expr, name) = named(&mut p)?;
        q.columns.push(Column { name, expr });
        if !p.sym(",") {
            break;
        }
    }
    // the clauses, in any order
    let mut grouped = false;
    while *p.peek() != Tok::End {
        let at = p.pos();
        if p.word("from") {
            let s = source(&mut p, 0)?;
            q.source = match q.source {
                Source::All => s,
                old => Source::And(Box::new(old), Box::new(s)),
            };
        } else if p.word("where") {
            q.filters.push(p.expr()?);
        } else if p.word("flatten") {
            let (e, name) = named(&mut p)?;
            q.flatten.push((name, e));
        } else if p.word("sort") {
            loop {
                let expr = p.expr()?;
                let desc = if p.word("desc") || p.word("descending") {
                    true
                } else {
                    let _ = p.word("asc") || p.word("ascending");
                    false
                };
                let s = Sort { expr, desc };
                // after GROUP BY, the groups are sorted
                if s.expr.uses("key") || s.expr.uses("rows") {
                    if !grouped {
                        return err(at, "SORT by key or rows goes after GROUP BY");
                    }
                    q.group_sort.push(s);
                } else {
                    q.sort.push(s);
                }
                if !p.sym(",") {
                    break;
                }
            }
        } else if p.word("group") {
            if !p.word("by") {
                return p.unexpected("BY after GROUP");
            }
            if grouped {
                return err(at, "Only one GROUP BY is supported");
            }
            let (e, name) = named(&mut p)?;
            q.group = Some(Column { name, expr: e });
            grouped = true;
        } else if p.word("limit") {
            match p.next() {
                Tok::Num(n) => q.limit = Some(n as usize),
                _ => {
                    p.at = p.at.saturating_sub(1);
                    return p.unexpected("A number after LIMIT");
                }
            }
        } else {
            return p.unexpected("FROM, WHERE, SORT, GROUP BY, FLATTEN or LIMIT");
        }
    }
    // rows or key in a column: a line for each group, not each note
    let per_group = |c: &Column| c.expr.uses("rows") || c.expr.uses("key");
    q.per_group = q.group.is_some() && q.columns.iter().any(per_group);
    if q.group.is_none() {
        if let Some(c) = q.columns.iter().find(|c| per_group(c)) {
            return err(0, format!("\"{}\" needs a GROUP BY", c.name));
        }
    }
    if with_id {
        let (name, expr) = match (&q.group, q.per_group) {
            (Some(g), true) => (g.name.clone(), Expr::Var("key".into())),
            _ => (
                "File".to_string(),
                Expr::Member(Box::new(Expr::Var("file".into())), "link".into()),
            ),
        };
        q.columns.insert(0, Column { name, expr });
    }
    if q.columns.is_empty() {
        return err(at, "WITHOUT ID needs a column to show");
    }
    Ok(q)
}

/// `#tag`, `"folder"`, `[[note]]`, `outgoing([[note]])`, joined by AND and
/// OR; `-` or `!` leaves out.
fn source(p: &mut Parser, depth: usize) -> Result<Source, Error> {
    if depth > 20 {
        return err(p.pos(), "The source is nested too deeply");
    }
    let mut or = source_and(p, depth)?;
    while p.word("or") || p.sym("||") || p.sym("|") {
        let b = source_and(p, depth)?;
        or = Source::Or(Box::new(or), Box::new(b));
    }
    Ok(or)
}

fn source_and(p: &mut Parser, depth: usize) -> Result<Source, Error> {
    let mut a = source_one(p, depth)?;
    while p.word("and") || p.sym("&&") || p.sym("&") {
        let b = source_one(p, depth)?;
        a = Source::And(Box::new(a), Box::new(b));
    }
    Ok(a)
}

fn source_one(p: &mut Parser, depth: usize) -> Result<Source, Error> {
    if p.sym("-") || p.sym("!") || p.word("not") {
        if depth > 20 {
            return err(p.pos(), "The source is nested too deeply");
        }
        return Ok(Source::Not(Box::new(source_one(p, depth + 1)?)));
    }
    if p.sym("(") {
        let s = source(p, depth + 1)?;
        if !p.sym(")") {
            return p.unexpected("\")\"");
        }
        return Ok(s);
    }
    if p.is_word(0, "outgoing") || p.is_word(0, "incoming") {
        let out = p.is_word(0, "outgoing");
        p.next();
        if !p.sym("(") {
            return p.unexpected("\"(\"");
        }
        let Tok::Link(l) = p.peek().clone() else {
            return p.unexpected("A [[link]]");
        };
        p.next();
        if !p.sym(")") {
            return p.unexpected("\")\"");
        }
        return Ok(link_source(&l, out));
    }
    let s = match p.peek().clone() {
        Tok::Tag(t) => Source::Tag(t),
        Tok::Str(f) => Source::Folder(f),
        Tok::Link(l) => link_source(&l, false),
        _ => return p.unexpected("A #tag, \"folder\" or [[link]]"),
    };
    p.next();
    Ok(s)
}

fn link_source(link: &str, out: bool) -> Source {
    Source::Links {
        // `[[]]`: this note
        note: super::value::Link::parse(link).map(|l| l.target),
        out,
    }
}

/// A search as the Tags panel takes it, shown as a list.
pub fn search(src: &str) -> Query {
    Query {
        view: View::List,
        columns: vec![Column {
            name: "File".into(),
            expr: Expr::Member(Box::new(Expr::Var("file".into())), "link".into()),
        }],
        source: Source::Search(crate::note_meta::Query::parse(src)),
        sort: vec![Sort {
            expr: Expr::Member(Box::new(Expr::Var("file".into())), "name".into()),
            desc: false,
        }],
        ..Query::default()
    }
}

/// `x and y` of filters: true when there is none.
pub fn all_of(filters: Vec<Expr>) -> Expr {
    filters
        .into_iter()
        .reduce(|a, b| Expr::Bin(super::expr::Op::And, Box::new(a), Box::new(b)))
        .unwrap_or(Expr::Lit(Value::Bool(true)))
}
