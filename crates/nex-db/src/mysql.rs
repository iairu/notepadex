//! MySQL and MariaDB servers.

use crate::{
    Backend, Column, Config, Error, Interrupt, Keeper, Limit, Result, ResultSet, Tls, Value,
};
use mysql::consts::{ColumnFlags, ColumnType};
use mysql::prelude::Queryable;
use mysql::{Conn, Opts, OptsBuilder, SslOpts};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub struct My {
    conn: Conn,
    opts: Opts,
    server: String,
}

fn error(e: mysql::Error) -> Error {
    match e {
        mysql::Error::MySqlError(e) => Error::new(format!("{} ({})", e.message, e.code)),
        mysql::Error::DriverError(mysql::DriverError::TlsNotSupported) => Error::new(
            "The server does not encrypt connections. Turn Encryption off to connect without it.",
        ),
        e => Error::new(e.to_string()),
    }
}

impl My {
    pub fn connect(config: &Config, password: &str, via: Option<u16>) -> Result<My> {
        crate::tls::install_provider();
        let host = match via {
            Some(_) => "127.0.0.1",
            None => config.host.trim(),
        };
        let ssl = match config.tls() {
            Tls::Off => None,
            Tls::Insecure => Some(
                SslOpts::default()
                    .with_danger_accept_invalid_certs(true)
                    .with_danger_skip_domain_validation(true),
            ),
            _ => {
                let file = config.ca_file.trim();
                Some(
                    SslOpts::default()
                        .with_root_cert_path((!file.is_empty()).then(|| PathBuf::from(file))),
                )
            }
        };
        let text = |s: &str| (!s.is_empty()).then(|| s.to_string());
        let mut init = Vec::new();
        if config.read_only {
            init.push("SET SESSION TRANSACTION READ ONLY".to_string());
        }
        // no local_infile_handler: a server cannot ask for this computer's
        // files
        let opts: Opts = OptsBuilder::new()
            .ip_or_hostname(Some(if host.is_empty() { "localhost" } else { host }))
            .tcp_port(via.unwrap_or(config.port()))
            .user(text(&config.user))
            .pass(text(password))
            .db_name(text(&config.database))
            .prefer_socket(false)
            .tcp_connect_timeout(Some(Duration::from_secs(10)))
            .tcp_keepalive_time_ms(Some(60_000))
            .ssl_opts(ssl)
            .init(init)
            .into();
        let mut conn = Conn::new(opts.clone()).map_err(error)?;
        let version: String = conn
            .query_first("SELECT VERSION()")
            .map_err(error)?
            .unwrap_or_default();
        let server = match version.split_once("-MariaDB") {
            Some((v, _)) => format!("MariaDB {v}"),
            None => format!("MySQL {version}"),
        };
        Ok(My { conn, opts, server })
    }
}

/// The character set of bytes that are not text.
const BINARY: u16 = 63;

fn value(v: mysql::Value, c: &mysql::Column) -> Value {
    use ColumnType::*;
    let bytes = match v {
        mysql::Value::NULL => return Value::Null,
        mysql::Value::Bytes(b) => b,
        mysql::Value::Int(i) => return Value::Int(i),
        mysql::Value::UInt(u) => {
            return i64::try_from(u).map_or_else(|_| Value::Number(u.to_string()), Value::Int)
        }
        mysql::Value::Float(f) => return Value::Real(f64::from(f)),
        mysql::Value::Double(f) => return Value::Real(f),
        v => return Value::Text(v.as_sql(true).trim_matches('\'').to_string()),
    };
    let ty = c.column_type();
    match ty {
        MYSQL_TYPE_BIT if bytes.len() <= 8 => {
            let n = bytes.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
            return i64::try_from(n).map_or_else(|_| Value::Number(n.to_string()), Value::Int);
        }
        MYSQL_TYPE_STRING
        | MYSQL_TYPE_VAR_STRING
        | MYSQL_TYPE_VARCHAR
        | MYSQL_TYPE_BLOB
        | MYSQL_TYPE_TINY_BLOB
        | MYSQL_TYPE_MEDIUM_BLOB
        | MYSQL_TYPE_LONG_BLOB
        | MYSQL_TYPE_GEOMETRY
            if c.character_set() == BINARY =>
        {
            return Value::Blob(bytes)
        }
        _ => {}
    }
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    match ty {
        // the zeros of ZEROFILL stay
        _ if is_numeric(ty) && !c.flags().contains(ColumnFlags::ZEROFILL_FLAG) => {
            match text.parse() {
                Ok(i) if ty != MYSQL_TYPE_NEWDECIMAL => Value::Int(i),
                _ => Value::Number(text),
            }
        }
        _ => Value::Text(text),
    }
}

fn is_numeric(ty: ColumnType) -> bool {
    use ColumnType::*;
    matches!(
        ty,
        MYSQL_TYPE_TINY
            | MYSQL_TYPE_SHORT
            | MYSQL_TYPE_INT24
            | MYSQL_TYPE_LONG
            | MYSQL_TYPE_LONGLONG
            | MYSQL_TYPE_FLOAT
            | MYSQL_TYPE_DOUBLE
            | MYSQL_TYPE_DECIMAL
            | MYSQL_TYPE_NEWDECIMAL
            | MYSQL_TYPE_YEAR
    )
}

fn type_name(ty: ColumnType) -> String {
    format!("{ty:?}")
        .trim_start_matches("MYSQL_TYPE_")
        .trim_start_matches("NEW")
        .to_ascii_lowercase()
}

impl Backend for My {
    fn server(&self) -> String {
        self.server.clone()
    }

    fn query(&mut self, sql: &str, limit: Limit) -> Result<Vec<ResultSet>> {
        let mut result = self.conn.query_iter(sql).map_err(error)?;
        let mut sets = Vec::new();
        // a CALL gives several
        while let Some(set) = result.iter() {
            let cols: Arc<[mysql::Column]> = set.columns().as_ref().into();
            if cols.is_empty() {
                let affected = set.affected_rows();
                let info = set.info_str().into_owned();
                for row in set {
                    row.map_err(error)?;
                }
                sets.push(ResultSet {
                    affected: Some(affected),
                    messages: if info.is_empty() { vec![] } else { vec![info] },
                    ..Default::default()
                });
                continue;
            }
            let columns = cols
                .iter()
                .map(|c| {
                    Column::new(
                        c.name_str(),
                        type_name(c.column_type()),
                        is_numeric(c.column_type()),
                    )
                })
                .collect();
            let mut keep = Keeper::new(columns, limit);
            for row in set {
                let row = row.map_err(error)?;
                keep.add(|| {
                    row.unwrap()
                        .into_iter()
                        .zip(cols.iter())
                        .map(|(v, c)| value(v, c))
                        .collect()
                });
            }
            sets.push(keep.finish(true));
        }
        let warnings = result.warnings();
        drop(result);
        if warnings > 0 {
            let list: Vec<(String, u32, String)> =
                self.conn.query("SHOW WARNINGS").unwrap_or_default();
            if let Some(last) = sets.last_mut() {
                last.messages.extend(
                    list.into_iter()
                        .map(|(level, code, m)| format!("{level}: {m} ({code})")),
                );
            }
        }
        Ok(sets)
    }

    fn change(&mut self, sql: &str) -> Result<(u64, Vec<String>)> {
        let mut set = self.query(sql, Limit::rows(1))?.pop().unwrap_or_default();
        let mut n = set.affected.unwrap_or(0);
        // a row that has the new values already is not "affected":
        // "Rows matched: 1  Changed: 0  Warnings: 0"
        set.messages.retain(|m| {
            let Some(rest) = m.strip_prefix("Rows matched: ") else {
                return true;
            };
            let count = rest.split(' ').next().and_then(|c| c.parse().ok());
            n = count.unwrap_or(n);
            false
        });
        Ok((n, set.messages))
    }

    fn interrupt(&self) -> Interrupt {
        let opts = self.opts.clone();
        let id = self.conn.connection_id();
        Arc::new(move || {
            if let Ok(mut c) = Conn::new(opts.clone()) {
                let _ = c.query_drop(format!("KILL QUERY {id}"));
            }
        })
    }

    fn alive(&mut self) -> bool {
        self.conn.ping().is_ok()
    }

    fn in_transaction(&self) -> Option<bool> {
        None
    }
}
