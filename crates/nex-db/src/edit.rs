//! Changes to the rows of a table, and the SQL that makes them.
//!
//! A row is found again by its primary key, as it was read. The statements
//! are meant for [`crate::Connection::apply`], which keeps them only when
//! each changed exactly one row.

use crate::{literal, sql, ColumnInfo, Kind, ResultSet, Value};
use std::collections::{BTreeMap, BTreeSet};

/// What is to be changed in the rows of a result (indices into it).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Changes {
    /// The new values, by row and column.
    updated: BTreeMap<usize, BTreeMap<usize, Value>>,
    deleted: BTreeSet<usize>,
    /// New rows; `None` is a column left to its default.
    pub added: Vec<Vec<Option<Value>>>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The rows changed: a statement each.
    pub fn len(&self) -> usize {
        let updated = self.updated.keys().filter(|r| !self.is_deleted(**r));
        updated.count() + self.deleted.len() + self.added.len()
    }

    /// The new value of a cell, if it has one.
    pub fn get(&self, row: usize, column: usize) -> Option<&Value> {
        self.updated.get(&row)?.get(&column)
    }

    /// Changes a cell; its value as it was read is no change.
    pub fn set(&mut self, set: &ResultSet, row: usize, column: usize, value: Value) {
        if set.rows[row][column] == value {
            self.undo(row, column);
        } else {
            self.updated.entry(row).or_default().insert(column, value);
        }
    }

    pub fn undo(&mut self, row: usize, column: usize) {
        if let Some(cells) = self.updated.get_mut(&row) {
            cells.remove(&column);
            if cells.is_empty() {
                self.updated.remove(&row);
            }
        }
    }

    pub fn is_deleted(&self, row: usize) -> bool {
        self.deleted.contains(&row)
    }

    /// Deletes a row, or keeps it after all.
    pub fn delete(&mut self, row: usize, on: bool) {
        if on {
            self.deleted.insert(row);
        } else {
            self.deleted.remove(&row);
        }
    }

    /// The statements, without `;`: rows are deleted first and added last,
    /// so that a new row can have the key of a deleted one. `table` is
    /// quoted already, `key` the columns of the primary key.
    pub fn statements(
        &self,
        set: &ResultSet,
        table: &str,
        key: &[String],
        kind: Kind,
    ) -> Result<Vec<String>, String> {
        let name = |c: usize| sql::quote_name(&set.columns[c].name, kind);
        let find = |row: usize| -> Result<String, String> {
            if key.is_empty() {
                return Err("The table has no primary key to find the row by.".into());
            }
            let mut out = Vec::new();
            for k in key {
                let c = set.columns.iter().position(|c| c.name == *k);
                let c =
                    c.ok_or_else(|| format!("The column {k} of the primary key is missing."))?;
                match &set.rows[row][c] {
                    // SQLite allows it, and in several rows
                    Value::Null => {
                        return Err(format!(
                            "Row {} has no value in {k}, a column of the primary key.",
                            row + 1
                        ))
                    }
                    v => out.push(format!("{} = {}", name(c), wanted(v, kind))),
                }
            }
            Ok(out.join(" AND "))
        };
        let mut out = Vec::new();
        for r in &self.deleted {
            out.push(format!("DELETE FROM {table} WHERE {}", find(*r)?));
        }
        for (r, cells) in self.updated.iter().filter(|(r, _)| !self.is_deleted(**r)) {
            let cells: Vec<String> = cells
                .iter()
                .map(|(c, v)| format!("{} = {}", name(*c), literal(v, kind)))
                .collect();
            out.push(format!(
                "UPDATE {table} SET {} WHERE {}",
                cells.join(", "),
                find(*r)?
            ));
        }
        for row in &self.added {
            let (names, values): (Vec<String>, Vec<String>) = row
                .iter()
                .enumerate()
                .filter_map(|(c, v)| Some((name(c), literal(v.as_ref()?, kind))))
                .unzip();
            out.push(match (names.is_empty(), kind) {
                (true, Kind::MySql) => format!("INSERT INTO {table} () VALUES ()"),
                (true, _) => format!("INSERT INTO {table} DEFAULT VALUES"),
                _ => format!(
                    "INSERT INTO {table} ({}) VALUES ({})",
                    names.join(", "),
                    values.join(", ")
                ),
            });
        }
        Ok(out)
    }
}

/// A value to compare a key with.
fn wanted(v: &Value, kind: Kind) -> String {
    match (kind, v) {
        // PostgreSQL reads a text as the column's type; a bare 0.1 is a
        // numeric, which no float4 equals
        (Kind::Postgres, Value::Number(n)) => sql::quote_text(n, kind),
        _ => literal(v, kind),
    }
}

/// What a column takes.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    Number,
    Bool,
    Bytes,
    Text,
    /// SQLite, without a type.
    Any,
}

fn takes(ty: &str, kind: Kind) -> Takes {
    let ty = ty.to_ascii_lowercase();
    // "decimal(20,4) unsigned"
    let word = ty.split(['(', ' ']).next().unwrap_or_default();
    match kind {
        // SQLite's rules of column affinity
        Kind::Sqlite => {
            let has = |list: &[&str]| list.iter().any(|w| ty.contains(w));
            if has(&["int"]) {
                Takes::Number
            } else if has(&["char", "clob", "text"]) {
                Takes::Text
            } else if has(&["blob"]) {
                Takes::Bytes
            } else if ty.is_empty() {
                Takes::Any
            } else {
                Takes::Number
            }
        }
        Kind::Postgres if ty.ends_with("[]") => Takes::Text,
        Kind::Postgres => match word {
            "smallint" | "integer" | "bigint" | "numeric" | "real" | "double" | "oid" => {
                Takes::Number
            }
            "boolean" => Takes::Bool,
            _ => Takes::Text,
        },
        Kind::MsSql => match word {
            "tinyint" | "smallint" | "int" | "bigint" | "decimal" | "numeric" | "money"
            | "smallmoney" | "float" | "real" => Takes::Number,
            "bit" => Takes::Bool,
            "binary" | "varbinary" | "image" | "timestamp" | "rowversion" => Takes::Bytes,
            _ => Takes::Text,
        },
        Kind::MySql => match word {
            "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "decimal" | "float"
            | "double" | "year" | "bit" => Takes::Number,
            "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => {
                Takes::Bytes
            }
            _ => Takes::Text,
        },
    }
}

/// `-12.5e3`, and nothing SQL could read as something else.
fn number(t: &str) -> Option<Value> {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let unsigned = t.strip_prefix(['-', '+']).unwrap_or(t);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e.strip_prefix(['-', '+']).unwrap_or(e))),
        None => (unsigned, None),
    };
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let ok = digits(whole)
        && digits(part)
        && !(whole.is_empty() && part.is_empty())
        && exponent.is_none_or(|e| !e.is_empty() && digits(e));
    ok.then(|| {
        t.parse()
            .map_or_else(|_| Value::Number(t.to_string()), Value::Int)
    })
}

fn bytes(t: &str) -> Option<Vec<u8>> {
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"))?;
    if t.len() % 2 != 0 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..t.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&t[i..i + 2], 16).ok())
        .collect()
}

/// The value typed for a cell that has `old`. What does not fit the column
/// stays text: the database says what is wrong with it.
pub fn typed(text: &str, old: &Value, column: &ColumnInfo, kind: Kind) -> Result<Value, String> {
    if *old != Value::Null && old.to_string() == text {
        return Ok(old.clone());
    }
    let takes = match (takes(&column.ty, kind), old) {
        // a SQLite value has a type of its own, whatever the column's
        (Takes::Bytes | Takes::Any, Value::Int(_) | Value::Real(_)) => Takes::Number,
        (Takes::Bytes | Takes::Any, Value::Text(_)) => Takes::Text,
        (_, Value::Blob(_)) => Takes::Bytes,
        (t, _) => t,
    };
    let trimmed = text.trim();
    let as_text = || Value::Text(text.to_string());
    Ok(match takes {
        Takes::Text => as_text(),
        Takes::Number => number(trimmed).unwrap_or_else(as_text),
        Takes::Bool => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "t" | "1" | "yes" | "on" => Value::Bool(true),
            "false" | "f" | "0" | "no" | "off" => Value::Bool(false),
            _ => as_text(),
        },
        // "007" and "+421..." are not numbers to whoever typed them
        Takes::Any => number(text)
            .filter(|_| {
                let t = text.trim_start_matches('-').as_bytes();
                t[0] != b'+' && !(t[0] == b'0' && t.get(1).is_some_and(u8::is_ascii_digit))
            })
            .unwrap_or_else(as_text),
        Takes::Bytes => Value::Blob(bytes(trimmed).ok_or_else(|| {
            format!(
                "{} holds bytes: type them as 0x and hex digits.",
                column.name
            )
        })?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;

    fn of(ty: &str) -> ColumnInfo {
        ColumnInfo {
            name: "c".into(),
            ty: ty.into(),
            ..Default::default()
        }
    }

    #[test]
    fn what_is_typed_has_the_type_of_its_column() {
        let t = |text: &str, old: Value, ty, kind| typed(text, &old, &of(ty), kind);
        let text = |s: &str| Ok(Value::Text(s.into()));
        let (s, p, m) = (Kind::Sqlite, Kind::Postgres, Kind::MySql);
        let null = || Value::Null;
        assert_eq!(t(" 5 ", null(), "int unsigned", m), Ok(Value::Int(5)));
        assert_eq!(
            t("1.50", null(), "numeric(9,2)", p),
            Ok(Value::Number("1.50".into()))
        );
        assert_eq!(t("5", null(), "bit(8)", m), Ok(Value::Int(5)));
        // never SQL of its own
        for bad in ["1; drop table t", "1e", ".", "", "-", "0x10", "1-1", "NaN"] {
            assert_eq!(t(bad, null(), "integer", p), text(bad), "{bad}");
        }
        assert_eq!(t("007", null(), "varchar(9)", m), text("007"));
        assert_eq!(t("5", null(), "integer[]", p), text("5"));
        assert_eq!(t("5", null(), "interval", p), text("5"));
        assert_eq!(t("Yes", null(), "boolean", p), Ok(Value::Bool(true)));
        // SQLite: as the value was, else as the column is declared
        assert_eq!(t("7", Value::Int(1), "", s), Ok(Value::Int(7)));
        assert_eq!(t("7", Value::Text("a".into()), "", s), text("7"));
        assert_eq!(t("7", null(), "", s), Ok(Value::Int(7)));
        assert_eq!(t("007", null(), "", s), text("007"));
        assert_eq!(t("+42", null(), "", s), text("+42"));
        assert_eq!(t("7", null(), "TEXT", s), text("7"));
        assert_eq!(
            t("0x0aFF", null(), "blob", m),
            Ok(Value::Blob(vec![10, 255]))
        );
        assert!(t("0xabc", Value::Blob(vec![1]), "", s).is_err());
        assert!(t("abc", null(), "varbinary(4)", m).is_err());
        // the text shown is the value itself
        assert_eq!(t("1.0", Value::Real(1.0), "", s), Ok(Value::Real(1.0)));
        assert_eq!(t("NULL", null(), "text", s), text("NULL"));
    }

    fn set() -> ResultSet {
        ResultSet {
            columns: ["id", "a\"b"].map(|n| Column::new(n, "", false)).into(),
            rows: vec![
                vec![Value::Int(1), Value::Text("x".into())],
                vec![Value::Number("0.1".into()), Value::Null],
                vec![Value::Null, Value::Null],
            ],
            ..Default::default()
        }
    }

    #[test]
    fn changes_are_a_statement_for_each_row() {
        let s = set();
        let key = ["id".to_string()];
        let mut c = Changes::default();
        c.set(&s, 0, 1, Value::Text("it's".into()));
        c.set(&s, 0, 0, Value::Int(9));
        c.delete(1, true);
        c.set(&s, 1, 1, Value::Int(1));
        c.added.push(vec![None, Some(Value::Null)]);
        c.added.push(vec![None, None]);
        assert_eq!(c.len(), 4);
        assert_eq!(
            c.statements(&s, "\"t\"", &key, Kind::Postgres).unwrap(),
            [
                "DELETE FROM \"t\" WHERE \"id\" = '0.1'",
                "UPDATE \"t\" SET \"id\" = 9, \"a\"\"b\" = 'it''s' WHERE \"id\" = 1",
                "INSERT INTO \"t\" (\"a\"\"b\") VALUES (NULL)",
                "INSERT INTO \"t\" DEFAULT VALUES",
            ]
        );
        let my = c.statements(&s, "`t`", &key, Kind::MySql).unwrap();
        assert_eq!(my[3], "INSERT INTO `t` () VALUES ()");
        // back to what they were
        c.added.clear();
        c.delete(1, false);
        c.undo(1, 1);
        c.set(&s, 0, 0, Value::Int(1));
        c.set(&s, 0, 1, Value::Text("x".into()));
        assert!(c.is_empty());
    }

    #[test]
    fn a_row_without_a_key_is_left_alone() {
        let s = set();
        let mut c = Changes::default();
        c.delete(2, true);
        assert!(c.statements(&s, "t", &["id".into()], Kind::Sqlite).is_err());
        assert!(c.statements(&s, "t", &[], Kind::Sqlite).is_err());
        let gone = c.statements(&s, "t", &["nope".into()], Kind::Sqlite);
        assert!(gone.unwrap_err().contains("nope"));
    }
}
