//! What is in a database: its schemas, tables and views, and the columns,
//! indexes and definition of one table.

use crate::sql::{quote_name, quote_table, quote_text};
use crate::{Backend, Kind, Limit, Result, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Table,
    View,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    pub kind: TableKind,
}

/// A schema (PostgreSQL), database (MySQL) or attached file (SQLite).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Namespace {
    pub name: String,
    pub tables: Vec<Table>,
    /// Its tables need no `schema.` before their names.
    pub default: bool,
}

/// The columns of tables, by schema and table.
pub type Columns = HashMap<(String, String), Vec<ColumnInfo>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColumnInfo {
    pub name: String,
    pub ty: String,
    pub not_null: bool,
    pub primary: bool,
    /// Computed from other columns: nothing can be written to it.
    pub generated: bool,
    pub default: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Details {
    pub columns: Vec<ColumnInfo>,
    /// "idx_name (a, b) unique".
    pub indexes: Vec<String>,
    /// "a → other (id)".
    pub foreign_keys: Vec<String>,
    /// The statements that make it.
    pub definition: String,
}

const ALL: usize = 100_000;

/// The rows of a query, as texts.
fn rows(db: &mut dyn Backend, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
    let sets = db.query(sql, Limit::rows(ALL))?;
    Ok(sets
        .into_iter()
        .next()
        .map(|s| {
            s.rows
                .into_iter()
                .map(|r| {
                    r.into_iter()
                        .map(|v| match v {
                            Value::Null => None,
                            // information_schema's texts may be typed as binary
                            Value::Blob(b) => Some(String::from_utf8_lossy(&b).into_owned()),
                            v => Some(v.to_string()),
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default())
}

fn text(row: &[Option<String>], i: usize) -> String {
    row.get(i).cloned().flatten().unwrap_or_default()
}

fn yes(row: &[Option<String>], i: usize) -> bool {
    matches!(text(row, i).as_str(), "1" | "t" | "true" | "YES")
}

/// Rows of (schema, table, "view" or not, default or not), in order, as
/// namespaces.
fn group(list: Vec<Vec<Option<String>>>) -> Vec<Namespace> {
    let mut out: Vec<Namespace> = Vec::new();
    for r in list {
        let schema = text(&r, 0);
        if out.last().is_none_or(|n| n.name != schema) {
            out.push(Namespace {
                name: schema,
                tables: Vec::new(),
                default: yes(&r, 3),
            });
        }
        // a schema without tables has a row without a table
        if r.get(1).is_some_and(Option::is_some) {
            let kind = if text(&r, 2) == "view" {
                TableKind::View
            } else {
                TableKind::Table
            };
            out.last_mut().expect("pushed").tables.push(Table {
                name: text(&r, 1),
                kind,
            });
        }
    }
    out
}

pub(crate) fn namespaces(db: &mut dyn Backend, kind: Kind) -> Result<Vec<Namespace>> {
    match kind {
        Kind::Sqlite => {
            let mut all = Vec::new();
            for r in rows(db, "PRAGMA database_list")? {
                let name = text(&r, 1);
                let list = rows(
                    db,
                    &format!(
                        "SELECT {}, name, type, 1 FROM {}.sqlite_schema \
                         WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
                         ORDER BY type, name COLLATE NOCASE",
                        quote_text(&name, kind),
                        quote_name(&name, kind)
                    ),
                )?;
                let mut found = group(list);
                if found.is_empty() && name == "main" {
                    found.push(Namespace {
                        name,
                        tables: Vec::new(),
                        default: true,
                    });
                }
                all.append(&mut found);
            }
            Ok(all)
        }
        Kind::Postgres => Ok(group(rows(
            db,
            "SELECT n.nspname, c.relname, CASE WHEN c.relkind IN ('v', 'm') THEN 'view' ELSE 'table' END, \
             n.nspname = ANY (current_schemas(false)) \
             FROM pg_catalog.pg_namespace n \
             LEFT JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
             WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') \
             AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp%' \
             ORDER BY n.nspname <> 'public', n.nspname, 3, c.relname",
        )?)),
        Kind::MySql => Ok(group(rows(
            db,
            "SELECT s.schema_name, t.table_name, CASE WHEN t.table_type LIKE '%VIEW' THEN 'view' ELSE 'table' END, \
             COALESCE(s.schema_name = DATABASE(), 0) \
             FROM information_schema.schemata s \
             LEFT JOIN information_schema.tables t ON t.table_schema = s.schema_name \
             WHERE s.schema_name NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
             ORDER BY COALESCE(s.schema_name = DATABASE(), 0) DESC, s.schema_name, 3, t.table_name",
        )?)),
    }
}

/// The columns of every table at once: what the SQL editor suggests. In
/// MySQL those of the database in use, as a server can have thousands of
/// others.
pub(crate) fn columns(db: &mut dyn Backend, kind: Kind) -> Result<Columns> {
    // (schema, table, name, type, not null, primary)
    let queries = match kind {
        Kind::Sqlite => rows(db, "PRAGMA database_list")?
            .iter()
            .map(|r| {
                let name = text(r, 1);
                let s = quote_text(&name, kind);
                format!(
                    "SELECT {s}, m.name, c.name, c.type, c.\"notnull\", c.pk > 0 \
                     FROM {}.sqlite_schema m, pragma_table_xinfo(m.name, {s}) c \
                     WHERE m.type IN ('table', 'view') AND c.hidden <> 1 ORDER BY m.name, c.cid",
                    quote_name(&name, kind)
                )
            })
            .collect(),
        Kind::Postgres => vec![
            "SELECT n.nspname, c.relname, a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
             EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY (i.indkey)) \
             FROM pg_catalog.pg_attribute a \
             JOIN pg_catalog.pg_class c ON c.oid = a.attrelid AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') \
             AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp%' \
             AND a.attnum > 0 AND NOT a.attisdropped \
             ORDER BY n.nspname <> 'public', n.nspname, c.relname, a.attnum"
                .to_string(),
        ],
        Kind::MySql => vec![
            "SELECT table_schema, table_name, column_name, column_type, is_nullable = 'NO', column_key = 'PRI' \
             FROM information_schema.columns WHERE table_schema = DATABASE() ORDER BY table_name, ordinal_position"
                .to_string(),
        ],
    };
    let mut out = Columns::new();
    let mut read = 0;
    for q in queries {
        // a view that is broken does not hide the other files' tables
        let Ok(list) = rows(db, &q) else { continue };
        read += list.len();
        let mut last = None;
        for r in list {
            let key = (text(&r, 0), text(&r, 1));
            out.entry(key.clone()).or_default().push(ColumnInfo {
                name: text(&r, 2),
                ty: text(&r, 3),
                not_null: yes(&r, 4),
                primary: yes(&r, 5),
                ..Default::default()
            });
            last = Some(key);
        }
        if read >= ALL {
            // the last table may lack some: it is asked about by itself
            if let Some(k) = last {
                out.remove(&k);
            }
            break;
        }
    }
    Ok(out)
}

/// Rows of (index, unique, primary, column), a row for each column.
fn index_lines(list: &[Vec<Option<String>>]) -> Vec<String> {
    let mut out: Vec<(String, bool, bool, Vec<String>)> = Vec::new();
    for r in list {
        let name = text(r, 0);
        if out.last().is_none_or(|(n, ..)| *n != name) {
            out.push((name, yes(r, 1), yes(r, 2), Vec::new()));
        }
        let col = text(r, 3);
        out.last_mut().expect("pushed").3.push(if col.is_empty() {
            "expression".into()
        } else {
            col
        });
    }
    out.into_iter()
        .map(|(name, unique, primary, cols)| {
            let what = if primary {
                " primary key"
            } else if unique {
                " unique"
            } else {
                ""
            };
            format!("{name} ({}){what}", cols.join(", "))
        })
        .collect()
}

pub(crate) fn details(
    db: &mut dyn Backend,
    kind: Kind,
    schema: &str,
    table: &str,
) -> Result<Details> {
    let (s, t) = (quote_text(schema, kind), quote_text(table, kind));
    // (name, type, not null, primary, default, generated)
    let columns = match kind {
        Kind::Sqlite => format!(
            "SELECT name, type, \"notnull\", pk > 0, dflt_value, hidden > 1 FROM pragma_table_xinfo({t}, {s}) WHERE hidden <> 1 ORDER BY cid"
        ),
        Kind::Postgres => format!(
            "SELECT a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
             EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY (i.indkey)), \
             pg_get_expr(d.adbin, d.adrelid), \
             COALESCE(to_jsonb(a) ->> 'attgenerated', '') <> '' \
             FROM pg_catalog.pg_attribute a \
             JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
             WHERE n.nspname = {s} AND c.relname = {t} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum"
        ),
        Kind::MySql => format!(
            "SELECT column_name, column_type, is_nullable = 'NO', column_key = 'PRI', column_default, extra LIKE '% GENERATED%' \
             FROM information_schema.columns WHERE table_schema = {s} AND table_name = {t} ORDER BY ordinal_position"
        ),
    };
    let columns: Vec<ColumnInfo> = rows(db, &columns)?
        .iter()
        .map(|r| ColumnInfo {
            name: text(r, 0),
            ty: text(r, 1),
            not_null: yes(r, 2),
            primary: yes(r, 3),
            default: r.get(4).cloned().flatten(),
            generated: yes(r, 5),
        })
        .collect();
    let indexes = match kind {
        Kind::Sqlite => format!(
            "SELECT l.name, l.\"unique\", l.origin = 'pk', i.name FROM pragma_index_list({t}, {s}) l, pragma_index_info(l.name, {s}) i ORDER BY l.seq, i.seqno"
        ),
        Kind::Postgres => format!(
            "SELECT x.relname, i.indisunique, i.indisprimary, pg_get_indexdef(i.indexrelid, k.n, true) \
             FROM pg_catalog.pg_index i \
             JOIN pg_catalog.pg_class x ON x.oid = i.indexrelid \
             JOIN pg_catalog.pg_class c ON c.oid = i.indrelid \
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             CROSS JOIN LATERAL generate_series(1, i.indnatts) AS k(n) \
             WHERE n.nspname = {s} AND c.relname = {t} ORDER BY NOT i.indisprimary, x.relname, k.n"
        ),
        Kind::MySql => format!(
            "SELECT index_name, non_unique = 0, index_name = 'PRIMARY', column_name FROM information_schema.statistics \
             WHERE table_schema = {s} AND table_name = {t} ORDER BY index_name <> 'PRIMARY', index_name, seq_in_index"
        ),
    };
    let indexes = index_lines(&rows(db, &indexes)?);
    let foreign = match kind {
        Kind::Sqlite => format!(
            "SELECT group_concat(\"from\", ', ') || ' → ' || \"table\" || coalesce(' (' || group_concat(\"to\", ', ') || ')', '') FROM pragma_foreign_key_list({t}, {s}) GROUP BY id ORDER BY id"
        ),
        Kind::Postgres => format!(
            "SELECT pg_get_constraintdef(k.oid, true) FROM pg_catalog.pg_constraint k \
             JOIN pg_catalog.pg_class c ON c.oid = k.conrelid \
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE k.contype = 'f' AND n.nspname = {s} AND c.relname = {t} ORDER BY k.conname"
        ),
        Kind::MySql => format!(
            "SELECT CONCAT(GROUP_CONCAT(column_name ORDER BY ordinal_position SEPARATOR ', '), ' → ', MAX(referenced_table_name), \
             ' (', GROUP_CONCAT(referenced_column_name ORDER BY ordinal_position SEPARATOR ', '), ')') \
             FROM information_schema.key_column_usage WHERE table_schema = {s} AND table_name = {t} \
             AND referenced_table_name IS NOT NULL GROUP BY constraint_name ORDER BY constraint_name"
        ),
    };
    let foreign_keys = rows(db, &foreign)?.iter().map(|r| text(r, 0)).collect();
    let definition = definition(db, kind, schema, table, &columns)?;
    Ok(Details {
        columns,
        indexes,
        foreign_keys,
        definition,
    })
}

fn definition(
    db: &mut dyn Backend,
    kind: Kind,
    schema: &str,
    table: &str,
    columns: &[ColumnInfo],
) -> Result<String> {
    let (s, t) = (quote_text(schema, kind), quote_text(table, kind));
    let name = quote_table(schema, table, kind);
    let join = |list: Vec<Vec<Option<String>>>| {
        list.iter()
            .map(|r| format!("{};\n", text(r, 0).trim_end_matches(';')))
            .collect::<String>()
    };
    Ok(match kind {
        Kind::Sqlite => join(rows(
            db,
            &format!(
                "SELECT sql FROM {}.sqlite_schema WHERE tbl_name = {t} AND sql IS NOT NULL ORDER BY type NOT IN ('table', 'view'), rowid",
                quote_name(schema, kind)
            ),
        )?),
        // (name, CREATE ...); a view has two columns more
        Kind::MySql => rows(db, &format!("SHOW CREATE TABLE {name}"))?
            .first()
            .map(|r| format!("{};\n", text(r, 1)))
            .unwrap_or_default(),
        Kind::Postgres => {
            let of = "FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace";
            let at = format!("n.nspname = {s} AND c.relname = {t}");
            let view = rows(
                db,
                &format!("SELECT pg_get_viewdef(c.oid, true), c.relkind {of} WHERE {at} AND c.relkind IN ('v', 'm')"),
            )?;
            if let Some(r) = view.first() {
                let what = if text(r, 1) == "m" { "MATERIALIZED VIEW" } else { "VIEW" };
                return Ok(format!("CREATE {what} {name} AS\n{}\n", text(r, 0)));
            }
            // PostgreSQL has no SHOW CREATE TABLE: put together from its
            // catalog
            let mut lines: Vec<String> = columns
                .iter()
                .map(|c| {
                    let mut l = format!("    {} {}", quote_name(&c.name, kind), c.ty);
                    if let Some(d) = &c.default {
                        l.push_str(&format!(" DEFAULT {d}"));
                    }
                    if c.not_null {
                        l.push_str(" NOT NULL");
                    }
                    l
                })
                .collect();
            for r in rows(
                db,
                &format!(
                    "SELECT k.conname, pg_get_constraintdef(k.oid, true) {of} JOIN pg_catalog.pg_constraint k ON k.conrelid = c.oid \
                     WHERE {at} AND k.contype IN ('p', 'u', 'f', 'c', 'x') ORDER BY k.contype <> 'p', k.conname"
                ),
            )? {
                lines.push(format!(
                    "    CONSTRAINT {} {}",
                    quote_name(&text(&r, 0), kind),
                    text(&r, 1)
                ));
            }
            let indexes = join(rows(
                db,
                &format!(
                    "SELECT pg_get_indexdef(i.indexrelid) {of} JOIN pg_catalog.pg_index i ON i.indrelid = c.oid \
                     WHERE {at} AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.conindid = i.indexrelid) ORDER BY 1"
                ),
            )?);
            format!("CREATE TABLE {name} (\n{}\n);\n{indexes}", lines.join(",\n"))
        }
    })
}
