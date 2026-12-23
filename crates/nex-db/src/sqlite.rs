//! SQLite files, with the SQLite compiled into NotepadEX.

use crate::{Backend, Column, Config, Error, Interrupt, Keeper, Limit, Result, ResultSet, Value};
use rusqlite::config::DbConfig;
use rusqlite::types::ValueRef;
use rusqlite::OpenFlags;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub struct Sqlite {
    conn: rusqlite::Connection,
}

fn error(e: rusqlite::Error) -> Error {
    match e {
        rusqlite::Error::SqlInputError { msg, offset, .. } => Error {
            message: msg,
            offset: usize::try_from(offset).ok(),
        },
        rusqlite::Error::SqliteFailure(_, Some(m)) => Error::new(m),
        rusqlite::Error::InvalidParameterCount(..) => Error::new(
            "The statement has parameters (?, :name): write their values in place of them.",
        ),
        e => Error::new(e.to_string()),
    }
}

pub fn create(path: &Path) -> Result<()> {
    if path.exists() {
        return Err(Error::new("The file exists already."));
    }
    let conn = rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )
    .map_err(error)?;
    // writes the header, so that the file is known as a database
    conn.execute_batch("VACUUM").map_err(error)
}

impl Sqlite {
    pub fn open(config: &Config) -> Result<Sqlite> {
        let path = Path::new(&config.path);
        if !path.is_file() {
            return Err(Error::new(format!(
                "The file \"{}\" does not exist.",
                config.path
            )));
        }
        // never SQLITE_OPEN_CREATE nor SQLITE_OPEN_URI: a mistyped name
        // makes no file
        let mode = if config.read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        };
        let conn =
            rusqlite::Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NO_MUTEX)
                .map_err(error)?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(error)?;
        // the schema of a file from elsewhere calls no risky functions
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
            .map_err(error)?;
        // reads the file: not a database, or encrypted, says so now
        conn.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))
            .map_err(error)?;
        Ok(Sqlite { conn })
    }
}

fn value(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Int(i),
        ValueRef::Real(f) => Value::Real(f),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
    }
}

impl Backend for Sqlite {
    fn server(&self) -> String {
        format!("SQLite {}", rusqlite::version())
    }

    fn query(&mut self, sql: &str, limit: Limit) -> Result<Vec<ResultSet>> {
        let before = self.conn.total_changes();
        let mut stmt = self.conn.prepare(sql).map_err(error)?;
        let columns: Vec<Column> = stmt
            .column_names()
            .map(|n| Column::new(n, "", false))
            .collect();
        if columns.is_empty() {
            stmt.execute([]).map_err(error)?;
            drop(stmt);
            return Ok(vec![ResultSet {
                affected: Some(self.conn.total_changes().saturating_sub(before)),
                ..Default::default()
            }]);
        }
        let n = columns.len();
        let mut keep = Keeper::new(columns, limit);
        let mut rows = stmt.query([]).map_err(error)?;
        // the rows past the limit are not read: SQLite changes everything
        // (INSERT ... RETURNING) before it gives the first row
        let mut more = false;
        while let Some(row) = rows.next().map_err(error)? {
            if keep.full() {
                keep.set.truncated = true;
                more = true;
                break;
            }
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                out.push(value(row.get_ref(i).map_err(error)?));
            }
            keep.add(|| out);
        }
        drop(rows);
        drop(stmt);
        let mut set = keep.finish(!more);
        // SQLite's types are the values' own
        for (i, c) in set.columns.iter_mut().enumerate() {
            let mut some = false;
            c.numeric = set.rows.iter().all(|r| match r[i] {
                Value::Int(_) | Value::Real(_) => {
                    some = true;
                    true
                }
                Value::Null => true,
                _ => false,
            }) && some;
        }
        let changed = self.conn.total_changes().saturating_sub(before);
        set.affected = (changed > 0).then_some(changed);
        Ok(vec![set])
    }

    fn change(&mut self, sql: &str) -> Result<(u64, Vec<String>)> {
        let n = self.conn.execute(sql, []).map_err(error)?;
        Ok((n as u64, Vec::new()))
    }

    fn interrupt(&self) -> Interrupt {
        let handle = self.conn.get_interrupt_handle();
        Arc::new(move || handle.interrupt())
    }

    fn alive(&mut self) -> bool {
        true
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(!self.conn.is_autocommit())
    }
}
