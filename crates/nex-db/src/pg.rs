//! PostgreSQL servers.
//!
//! Statements run over the simple query protocol, where the server writes
//! every value as text, so every type shows as `psql` shows it.

use crate::{
    sql, Backend, Column, Config, Error, Interrupt, Keeper, Kind, Limit, Result, ResultSet, Tls,
    Value,
};
use futures_util::StreamExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_postgres::config::SslMode;
use tokio_postgres::error::ErrorPosition;
use tokio_postgres::types::Type;
use tokio_postgres::{AsyncMessage, Client, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;

pub struct Pg {
    rt: tokio::runtime::Runtime,
    client: Client,
    tls: MakeRustlsConnect,
    server: String,
    /// What the server said meanwhile (RAISE NOTICE...).
    notices: Arc<Mutex<Vec<String>>>,
}

/// The most notices kept of a statement.
const MAX_NOTICES: usize = 200;

fn error(e: tokio_postgres::Error, sql: &str) -> Error {
    let Some(db) = e.as_db_error() else {
        // "error connecting to server", and why
        let mut message = e.to_string();
        let mut source = std::error::Error::source(&e);
        while let Some(s) = source {
            let s_text = s.to_string();
            if !message.contains(&s_text) {
                message = format!("{message}: {s_text}");
            }
            source = s.source();
        }
        return Error::new(message);
    };
    let mut message = format!("{} ({})", db.message(), db.code().code());
    for (label, more) in [("Detail", db.detail()), ("Hint", db.hint())] {
        if let Some(m) = more {
            message.push_str(&format!("\n{label}: {m}"));
        }
    }
    let offset = match db.position() {
        // in characters, from 1
        Some(ErrorPosition::Original(p)) => sql
            .char_indices()
            .nth((*p as usize).saturating_sub(1))
            .map(|(i, _)| i),
        _ => None,
    };
    Error { message, offset }
}

impl Pg {
    pub fn connect(config: &Config, password: &str, via: Option<u16>) -> Result<Pg> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::new(e.to_string()))?;
        let mut c = tokio_postgres::Config::new();
        let host = config.host.trim();
        c.host(if host.is_empty() { "localhost" } else { host })
            .port(via.unwrap_or(config.port()))
            .application_name("NotepadEX")
            .connect_timeout(Duration::from_secs(10))
            .ssl_mode(if config.tls() == Tls::Off {
                SslMode::Disable
            } else {
                SslMode::Require
            });
        // the certificate is still checked for the host's own name
        if via.is_some() {
            c.hostaddr(std::net::Ipv4Addr::LOCALHOST.into());
        }
        if !config.user.is_empty() {
            c.user(&config.user);
        }
        if !password.is_empty() {
            c.password(password);
        }
        if !config.database.is_empty() {
            c.dbname(&config.database);
        }
        if config.read_only {
            c.options("-c default_transaction_read_only=on");
        }
        let tls = MakeRustlsConnect::new(crate::tls::client_config(config)?);
        let notices: Arc<Mutex<Vec<String>>> = Default::default();
        let client = rt.block_on(async {
            // connect_timeout covers each address, not the handshake
            let (client, mut connection) =
                tokio::time::timeout(Duration::from_secs(20), c.connect(tls.clone()))
                    .await
                    .map_err(|_| Error::new("The server did not answer in 20 seconds."))?
                    .map_err(|e| error(e, ""))?;
            let notices = notices.clone();
            tokio::spawn(async move {
                while let Some(m) = std::future::poll_fn(|cx| connection.poll_message(cx)).await {
                    match m {
                        Ok(AsyncMessage::Notice(n)) => {
                            let mut all = notices.lock().unwrap_or_else(|e| e.into_inner());
                            if all.len() < MAX_NOTICES {
                                all.push(format!("{}: {}", n.severity(), n.message()));
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            });
            Ok::<_, Error>(client)
        })?;
        let mut pg = Pg {
            rt,
            client,
            tls,
            server: String::new(),
            notices,
        };
        let version = pg.query("SHOW server_version", Limit::rows(1))?;
        let version = version
            .first()
            .and_then(|s| s.rows.first())
            .map(|r| r[0].to_string())
            .unwrap_or_default();
        // "16.4 (Ubuntu 16.4-1)"
        let version = version.split(' ').next().unwrap_or_default();
        pg.server = format!("PostgreSQL {version}");
        Ok(pg)
    }
}

/// A value of type `ty`, from its text.
fn value(text: Option<&str>, ty: Option<&Type>) -> Value {
    let Some(t) = text else {
        return Value::Null;
    };
    match ty {
        Some(&Type::BOOL) => Value::Bool(t == "t"),
        Some(&(Type::INT2 | Type::INT4 | Type::INT8 | Type::OID)) => {
            t.parse().map_or_else(|_| Value::Text(t.into()), Value::Int)
        }
        // as the server wrote them, not rounded again
        Some(&(Type::FLOAT4 | Type::FLOAT8 | Type::NUMERIC)) => Value::Number(t.into()),
        _ => Value::Text(t.into()),
    }
}

fn is_numeric(ty: &Type) -> bool {
    matches!(
        *ty,
        Type::INT2
            | Type::INT4
            | Type::INT8
            | Type::OID
            | Type::FLOAT4
            | Type::FLOAT8
            | Type::NUMERIC
            | Type::MONEY
    )
}

impl Backend for Pg {
    fn server(&self) -> String {
        self.server.clone()
    }

    fn query(&mut self, text: &str, limit: Limit) -> Result<Vec<ResultSet>> {
        self.notices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let first = sql::first_word(text, Kind::Postgres);
        // the server would wait for data that never comes
        if first == "COPY" {
            let upper = text.to_ascii_uppercase();
            if upper.contains("STDIN") || upper.contains("STDOUT") {
                return Err(Error::new(
                    "COPY from STDIN or to STDOUT does not work here. Use INSERT, or Export for results.",
                ));
            }
        }
        let client = &self.client;
        let mut sets = self.rt.block_on(async {
            // the simple protocol does not tell the types; preparing does
            let types: Vec<Type> = match first.as_str() {
                "SELECT" | "WITH" | "TABLE" | "VALUES" => client
                    .prepare(text)
                    .await
                    .map_err(|e| error(e, text))?
                    .columns()
                    .iter()
                    .map(|c| c.type_().clone())
                    .collect(),
                _ => Vec::new(),
            };
            let stream = client
                .simple_query_raw(text)
                .await
                .map_err(|e| error(e, text))?;
            let mut stream = std::pin::pin!(stream);
            let mut sets: Vec<ResultSet> = Vec::new();
            let mut keep: Option<Keeper> = None;
            // every row is read: stopping early would cancel the
            // statement, and undo what it changed
            while let Some(m) = stream.next().await {
                match m.map_err(|e| error(e, text))? {
                    SimpleQueryMessage::RowDescription(cols) => {
                        let columns = cols
                            .iter()
                            .enumerate()
                            .map(|(i, c)| {
                                let ty = types.get(i);
                                Column::new(
                                    c.name(),
                                    ty.map_or("", |t| t.name()),
                                    ty.is_some_and(is_numeric),
                                )
                            })
                            .collect();
                        keep = Some(Keeper::new(columns, limit));
                    }
                    SimpleQueryMessage::Row(row) => {
                        if let Some(k) = &mut keep {
                            k.add(|| {
                                (0..row.len())
                                    .map(|i| value(row.get(i), types.get(i)))
                                    .collect()
                            });
                        }
                    }
                    SimpleQueryMessage::CommandComplete(n) => {
                        let mut set = match keep.take() {
                            Some(k) => k.finish(true),
                            None => ResultSet::default(),
                        };
                        if matches!(first.as_str(), "INSERT" | "UPDATE" | "DELETE" | "MERGE")
                            || set.columns.is_empty()
                        {
                            set.affected = Some(n);
                        }
                        sets.push(set);
                    }
                    _ => {}
                }
            }
            Ok::<_, Error>(sets)
        })?;
        let notices = std::mem::take(&mut *self.notices.lock().unwrap_or_else(|e| e.into_inner()));
        if let Some(last) = sets.last_mut() {
            last.messages = notices;
        }
        Ok(sets)
    }

    fn interrupt(&self) -> Interrupt {
        let token = self.client.cancel_token();
        let tls = self.tls.clone();
        Arc::new(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                let _ = rt.block_on(async {
                    tokio::time::timeout(Duration::from_secs(10), token.cancel_query(tls.clone()))
                        .await
                });
            }
        })
    }

    fn alive(&mut self) -> bool {
        let client = &self.client;
        self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), client.simple_query(""))
                .await
                .is_ok_and(|r| r.is_ok())
        })
    }

    fn in_transaction(&self) -> Option<bool> {
        None
    }
}
