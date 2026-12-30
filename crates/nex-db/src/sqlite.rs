//! SQLite files, with the SQLite compiled into NotepadEX. It runs in a
//! process of its own ([`crate::apart`]), where that is possible.

use crate::apart::Ran;
use crate::{Backend, Column, Config, Error, Interrupt, Keeper, Limit, Result, ResultSet, Value};
use rusqlite::config::DbConfig;
use rusqlite::types::ValueRef;
use rusqlite::OpenFlags;
use std::ffi::CStr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub struct Sqlite {
    pub(crate) conn: rusqlite::Connection,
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

pub fn there_is(path: &str) -> Result<()> {
    match Path::new(path).is_file() {
        true => Ok(()),
        false => Err(Error::new(format!("The file \"{path}\" does not exist."))),
    }
}

/// Takes what a statement gives, as it comes.
pub(crate) trait Out {
    /// Once, before the rows. Not called for a statement without any.
    fn columns(&mut self, columns: Vec<Column>);
    /// `size`: of all its values, in bytes.
    fn row(&mut self, row: Vec<Value>, size: usize);
}

/// Makes a [`ResultSet`] of it.
pub(crate) struct Gather {
    limit: Limit,
    keep: Option<Keeper>,
}

impl Gather {
    pub fn new(limit: Limit) -> Gather {
        Gather { limit, keep: None }
    }

    pub fn finish(self, ran: Ran) -> ResultSet {
        let Some(mut keep) = self.keep else {
            return ResultSet {
                affected: Some(ran.changed),
                ..Default::default()
            };
        };
        keep.set.truncated |= ran.more;
        let mut set = keep.finish(!ran.more);
        // SQLite's types are the values' own
        for (i, c) in set.columns.iter_mut().enumerate() {
            let mut some = false;
            c.numeric = set.rows.iter().all(|r| match r.get(i) {
                Some(Value::Int(_) | Value::Real(_)) => {
                    some = true;
                    true
                }
                Some(Value::Null) => true,
                _ => false,
            }) && some;
        }
        set.affected = (ran.changed > 0).then_some(ran.changed);
        set
    }
}

impl Out for Gather {
    fn columns(&mut self, columns: Vec<Column>) {
        self.keep = Some(Keeper::new(columns, self.limit));
    }

    fn row(&mut self, mut row: Vec<Value>, _: usize) {
        if let Some(keep) = &mut self.keep {
            // each row has a value for each column, whoever sent it
            row.resize(keep.set.columns.len(), Value::Null);
            keep.add(|| row);
        }
    }
}

impl Sqlite {
    pub fn open(config: &Config) -> Result<Sqlite> {
        Sqlite::open_at(&config.path, config.read_only, None)
    }

    /// `vfs`: what SQLite reads files with, if not with its own.
    pub(crate) fn open_at(path: &str, read_only: bool, vfs: Option<&CStr>) -> Result<Sqlite> {
        // never SQLITE_OPEN_CREATE nor SQLITE_OPEN_URI: a mistyped name
        // makes no file
        let mode = if read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        };
        let mode = mode | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = match vfs {
            Some(vfs) => rusqlite::Connection::open_with_flags_and_vfs(path, mode, vfs),
            None => rusqlite::Connection::open_with_flags(path, mode),
        };
        let conn = conn.map_err(error)?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(error)?;
        // the schema of a file from elsewhere calls no risky functions
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
            .map_err(error)?;
        // reads the file: not a database, or encrypted, says so now
        conn.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))
            .map_err(error)?;
        Ok(Sqlite { conn })
    }

    /// Runs one statement and gives its rows, up to `rows` of them or until
    /// they have more than `bytes`.
    pub(crate) fn run(
        &mut self,
        sql: &str,
        rows: usize,
        bytes: usize,
        out: &mut dyn Out,
    ) -> Result<Ran> {
        let before = self.conn.total_changes();
        let mut stmt = self.conn.prepare(sql).map_err(error)?;
        let columns: Vec<Column> = stmt
            .column_names()
            .map(|n| Column::new(n, "", false))
            .collect();
        let n = columns.len();
        // the rows past the limit are not read: SQLite changes everything
        // (INSERT ... RETURNING) before it gives the first row
        let mut more = false;
        if n == 0 {
            stmt.execute([]).map_err(error)?;
        } else {
            out.columns(columns);
            let mut found = stmt.query([]).map_err(error)?;
            let (mut given, mut total) = (0, 0);
            while let Some(row) = found.next().map_err(error)? {
                if given >= rows || total > bytes {
                    more = true;
                    break;
                }
                let mut values = Vec::with_capacity(n);
                for i in 0..n {
                    values.push(value(row.get_ref(i).map_err(error)?));
                }
                let size = values.iter().map(Value::size).sum();
                given += 1;
                total += size;
                out.row(values, size);
            }
        }
        drop(stmt);
        Ok(Ran {
            more,
            changed: self.conn.total_changes().saturating_sub(before),
            in_transaction: false,
        })
    }

    pub(crate) fn change_rows(&mut self, sql: &str) -> Result<Ran> {
        let n = self.conn.execute(sql, []).map_err(error)?;
        Ok(Ran {
            changed: n as u64,
            ..Default::default()
        })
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
        let mut out = Gather::new(limit);
        let ran = self.run(sql, limit.rows, limit.bytes, &mut out)?;
        Ok(vec![out.finish(ran)])
    }

    fn change(&mut self, sql: &str) -> Result<(u64, Vec<String>)> {
        Ok((self.change_rows(sql)?.changed, Vec::new()))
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
