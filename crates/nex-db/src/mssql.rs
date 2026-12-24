//! Microsoft SQL Server and Azure SQL.
//!
//! Statements run as batches (not through `sp_executesql`), so temporary
//! tables, SET options and transactions last for the session.

use crate::sql::{self, What};
use crate::{
    Backend, Column, Config, Error, Interrupt, Keeper, Kind, Limit, Result, ResultSet, Tls, Value,
};
use futures_util::future::{select, Either};
use futures_util::TryStreamExt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tiberius::{
    AuthMethod, Client, ColumnData, ColumnType, EncryptionLevel, QueryItem, SqlBrowser,
};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

type Connected = Client<Compat<TcpStream>>;

pub struct Ms {
    rt: tokio::runtime::Runtime,
    client: Connected,
    server: String,
    read_only: bool,
    stop: Arc<Notify>,
    /// `@@TRANCOUNT` is not 0.
    open: bool,
    /// The connection cannot be used any more.
    broken: bool,
    told: Arc<Told>,
}

/// What the server prints.
type Told = Mutex<Vec<String>>;

/// Hears it in the log of tiberius, which has no other way to tell (the
/// target is one of our changes to it).
struct Listener(Arc<Told>);

impl tracing::Subscriber for Listener {
    fn enabled(&self, m: &tracing::Metadata) -> bool {
        *m.level() == tracing::Level::DEBUG && m.target() == "tiberius::info"
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(tracing::level_filters::LevelFilter::DEBUG)
    }

    fn event(&self, e: &tracing::Event) {
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
                if f.name() == "message" {
                    self.0 = format!("{v:?}");
                }
            }
        }
        let mut text = Text(String::new());
        e.record(&mut text);
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // (a loop can print without end)
        if list.len() < 1000 {
            list.push(text.0);
        }
    }

    fn new_span(&self, _: &tracing::span::Attributes) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn error(e: tiberius::error::Error, sql: &str) -> Error {
    let tiberius::error::Error::Server(e) = &e else {
        return Error::new(e.to_string());
    };
    let mut message = format!("{} ({})", e.message(), e.code());
    // a line of the batch, or of the procedure it called
    let offset = if e.procedure().is_empty() {
        let line = (e.line() as usize).saturating_sub(1);
        let start: usize = sql.split_inclusive('\n').take(line).map(str::len).sum();
        let blank = sql.get(start..).map_or(0, |rest| {
            let text = rest.trim_start_matches([' ', '\t']);
            rest.len() - text.len()
        });
        Some(start + blank).filter(|o| *o < sql.len())
    } else {
        message.push_str(&format!("\nIn {}, line {}", e.procedure(), e.line()));
        None
    };
    Error { message, offset }
}

/// How to log in: with a Windows account (`DOMAIN\user`, or no user for the
/// one in use), else with an account of the server's own.
fn login(config: &Config, password: &str) -> Result<AuthMethod> {
    let user = config.user.trim();
    #[cfg(windows)]
    {
        if user.is_empty() {
            return Ok(AuthMethod::Integrated);
        }
        if user.contains('\\') {
            return Ok(AuthMethod::windows(user, password));
        }
    }
    #[cfg(not(windows))]
    if user.is_empty() || user.contains('\\') {
        return Err(Error::new(
            "Windows accounts can log in from Windows only. Type a user of the SQL Server.",
        ));
    }
    Ok(AuthMethod::sql_server(user, password))
}

impl Ms {
    pub fn connect(config: &Config, password: &str, via: Option<u16>) -> Result<Ms> {
        crate::tls::install_provider();
        let at = config.address();
        let named = at
            .instance
            .filter(|_| config.port == 0 && at.port.is_none());
        if named.is_some() && via.is_some() {
            return Err(Error::new(
                "The port of a named instance cannot be looked up through SSH: write the port.",
            ));
        }
        let host = if at.host.is_empty() {
            "localhost"
        } else {
            at.host
        };
        let mut c = tiberius::Config::new();
        c.host(host);
        c.application_name("NotepadEX");
        c.authentication(login(config, password)?);
        c.handshake_timeout(Some(Duration::from_secs(20)));
        if !config.database.trim().is_empty() {
            c.database(config.database.trim());
        }
        match config.tls() {
            // the login is encrypted all the same
            Tls::Off => {
                c.encryption(EncryptionLevel::Off);
                c.trust_cert();
            }
            Tls::Insecure => {
                c.encryption(EncryptionLevel::Required);
                c.trust_cert();
            }
            _ => {
                c.encryption(EncryptionLevel::Required);
                let file = config.ca_file.trim();
                if !file.is_empty() {
                    c.trust_cert_ca(file);
                }
            }
        }
        if config.read_only {
            c.readonly(true);
        }
        match named {
            // the SQL Server Browser says which port it has
            Some(name) => c.instance_name(name),
            None => c.port(config.port()),
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::new(e.to_string()))?;
        let client = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(30), open(c, via))
                .await
                .map_err(|_| Error::new("The server did not answer in 30 seconds."))?
        })?;
        let mut ms = Ms {
            rt,
            client,
            server: String::new(),
            // there is no such session: what changes something is refused
            // here (`changes`)
            read_only: false,
            stop: Arc::new(Notify::new()),
            open: false,
            broken: false,
            told: Arc::default(),
        };
        // as the server's own tools have them; indexes on computed columns
        // need them
        ms.batch(
            "SET QUOTED_IDENTIFIER, ANSI_NULLS, ANSI_PADDING, ANSI_WARNINGS, ARITHABORT, CONCAT_NULL_YIELDS_NULL ON; \
                 SET NUMERIC_ROUNDABORT OFF; SET TEXTSIZE 2147483647",
            Limit::rows(1),
        )?;
        let about = ms.batch(
            "SELECT CONVERT(nvarchar(128), SERVERPROPERTY('ProductVersion')), CONVERT(int, SERVERPROPERTY('EngineEdition'))",
            Limit::rows(1),
        )?;
        let about = about.first().and_then(|s| s.rows.first());
        let version = about.map(|r| r[0].to_string()).unwrap_or_default();
        ms.server = match about.map(|r| &r[1]) {
            Some(Value::Int(5)) => "Azure SQL Database".into(),
            Some(Value::Int(8)) => "Azure SQL Managed Instance".into(),
            _ => server_name(&version),
        };
        ms.read_only = config.read_only;
        Ok(ms)
    }

    /// Runs a batch, until it ends or is stopped.
    fn batch(&mut self, text: &str, limit: Limit) -> Result<Vec<ResultSet>> {
        if self.broken {
            return Err(Error::new("The connection to the server was lost."));
        }
        let stop = self.stop.clone();
        let client = &mut self.client;
        let told = &self.told;
        told.lock().unwrap_or_else(PoisonError::into_inner).clear();
        let hear = tracing::subscriber::set_default(Listener(told.clone()));
        let done = self.rt.block_on(async {
            let stopped = std::pin::pin!(stop.notified());
            let work = std::pin::pin!(read(client, text, limit));
            match select(work, stopped).await {
                Either::Left((r, _)) => Some(r),
                Either::Right(_) => None,
            }
        });
        drop(hear);
        match done {
            Some(Ok(sets)) => Ok(sets),
            Some(Err(e)) => {
                self.broken = !matches!(
                    e,
                    tiberius::error::Error::Server(_) | tiberius::error::Error::Conversion(_)
                );
                Err(error(e, text))
            }
            None => {
                // the server stops, and the connection stays
                let client = &mut self.client;
                let told = self.rt.block_on(async {
                    tokio::time::timeout(Duration::from_secs(10), client.cancel_query()).await
                });
                self.broken = !matches!(told, Ok(Ok(())));
                Err(Error::new("Stopped."))
            }
        }
    }

    /// The rows the last statement was about; notes whether a transaction
    /// is open.
    fn state(&mut self) -> Option<u64> {
        let sets = self
            .batch("SELECT ROWCOUNT_BIG(), @@TRANCOUNT", Limit::rows(1))
            .ok()?;
        // (while plans are asked for it gives a plan)
        match sets.first()?.rows.first()?.as_slice() {
            [Value::Int(n), Value::Int(open)] => {
                self.open = *open > 0;
                u64::try_from(*n).ok()
            }
            _ => None,
        }
    }
}

/// Connects, also to where Azure sends a client on to.
async fn open(mut c: tiberius::Config, via: Option<u16>) -> Result<Connected> {
    for _ in 0..3 {
        let tcp = match via {
            Some(port) => TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
                .await
                .map_err(|e| Error::new(e.to_string()))?,
            None => TcpStream::connect_named(&c)
                .await
                .map_err(|e| Error::new(format!("Cannot connect to {}: {e}", c.get_addr())))?,
        };
        let _ = tcp.set_nodelay(true);
        match Client::connect(c.clone(), tcp.compat_write()).await {
            Err(tiberius::error::Error::Routing { host, port }) if via.is_none() => {
                c.host(host);
                c.port(port);
            }
            Err(tiberius::error::Error::Tls(m)) => {
                // its advice is for programmers
                let why = m.split(" To connect anyway").next().unwrap_or(&m);
                return Err(Error::new(format!(
                    "{why}\nIf you know this server, choose its CA certificate, or set Encryption to \"On, accept any certificate\"."
                )));
            }
            r => return r.map_err(|e| error(e, "")),
        }
    }
    Err(Error::new(
        "The server sent the connection from one address to another.",
    ))
}

/// "SQL Server 2022 (16.0.4135.4)".
fn server_name(version: &str) -> String {
    let year = match version.split('.').next().unwrap_or_default() {
        "17" => " 2025",
        "16" => " 2022",
        "15" => " 2019",
        "14" => " 2017",
        "13" => " 2016",
        "12" => " 2014",
        "11" => " 2012",
        _ => "",
    };
    format!("SQL Server{year} ({version})")
}

async fn read(
    client: &mut Connected,
    text: &str,
    limit: Limit,
) -> std::result::Result<Vec<ResultSet>, tiberius::error::Error> {
    let mut stream = client.simple_query(text).await?;
    let mut sets = Vec::new();
    let mut keep: Option<Keeper> = None;
    while let Some(item) = stream.try_next().await? {
        match item {
            QueryItem::Metadata(m) => {
                sets.extend(keep.take().map(|k| k.finish(true)));
                let columns: Vec<Column> = m
                    .columns()
                    .iter()
                    .map(|c| {
                        let (name, numeric) = type_name(c.column_type());
                        Column::new(c.name(), name, numeric)
                    })
                    .collect();
                if !columns.is_empty() {
                    keep = Some(Keeper::new(columns, limit));
                }
            }
            QueryItem::Row(row) => {
                if let Some(k) = &mut keep {
                    k.add(|| {
                        row.cells()
                            .map(|(c, d)| value(c.column_type(), d))
                            .collect()
                    });
                }
            }
        }
    }
    sets.extend(keep.take().map(|k| k.finish(true)));
    Ok(sets)
}

/// A type as SQL names it, and whether it holds numbers.
fn type_name(ty: ColumnType) -> (&'static str, bool) {
    use ColumnType::*;
    match ty {
        Null => ("", false),
        Bit | Bitn => ("bit", false),
        Int1 => ("tinyint", true),
        Int2 => ("smallint", true),
        Int4 | Intn => ("int", true),
        Int8 => ("bigint", true),
        Float4 => ("real", true),
        Float8 | Floatn => ("float", true),
        Money | Money4 => ("money", true),
        Decimaln | Numericn => ("decimal", true),
        Datetime4 => ("smalldatetime", false),
        Datetime | Datetimen => ("datetime", false),
        Daten => ("date", false),
        Timen => ("time", false),
        Datetime2 => ("datetime2", false),
        DatetimeOffsetn => ("datetimeoffset", false),
        Guid => ("uniqueidentifier", false),
        BigVarBin => ("varbinary", false),
        BigBinary => ("binary", false),
        BigVarChar => ("varchar", false),
        BigChar => ("char", false),
        NVarchar => ("nvarchar", false),
        NChar => ("nchar", false),
        Xml => ("xml", false),
        Udt => ("udt", false),
        Text => ("text", false),
        Image => ("image", false),
        NText => ("ntext", false),
        SSVariant => ("sql_variant", false),
    }
}

/// `YYYY-MM-DD`, `days` after 1970-01-01.
fn date(days: i64) -> String {
    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// From 0001-01-01 and from 1900-01-01 to 1970-01-01, in days.
const YEAR_1: i64 = 719_162;
const YEAR_1900: i64 = 25_567;

/// `hh:mm:ss`, with `scale` digits after it.
fn time(increments: u64, scale: u8) -> String {
    let unit = 10u64.pow(u32::from(scale.min(9)));
    let (s, part) = (increments / unit, increments % unit);
    let text = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if scale == 0 {
        text
    } else {
        format!("{text}.{part:0width$}", width = usize::from(scale.min(9)))
    }
}

fn value(ty: ColumnType, data: &ColumnData) -> Value {
    fn some<T>(v: Option<T>, f: impl FnOnce(T) -> Value) -> Value {
        v.map_or(Value::Null, f)
    }
    match data {
        ColumnData::U8(v) => some(*v, |v| Value::Int(v.into())),
        ColumnData::I16(v) => some(*v, |v| Value::Int(v.into())),
        ColumnData::I32(v) => some(*v, |v| Value::Int(v.into())),
        ColumnData::I64(v) => some(*v, Value::Int),
        // not widened: 0.1 stays 0.1
        ColumnData::F32(v) => some(*v, |v| Value::Number(format!("{v:?}"))),
        ColumnData::F64(v) => some(*v, |v| match ty {
            ColumnType::Money | ColumnType::Money4 => Value::Number(format!("{v:.4}")),
            _ => Value::Real(v),
        }),
        ColumnData::Bit(v) => some(*v, Value::Bool),
        ColumnData::String(v) => some(v.as_ref(), |v| Value::Text(v.to_string())),
        ColumnData::Guid(v) => some(*v, |v| Value::Text(v.to_string().to_uppercase())),
        ColumnData::Binary(v) => some(v.as_ref(), |v| Value::Blob(v.to_vec())),
        ColumnData::Numeric(v) => some(*v, |v| {
            let (n, scale) = (v.value(), usize::from(v.scale()));
            let digits = format!("{:0width$}", n.unsigned_abs(), width = scale + 1);
            let (whole, part) = digits.split_at(digits.len() - scale);
            let sign = if n < 0 { "-" } else { "" };
            let dot = if scale > 0 { "." } else { "" };
            Value::Number(format!("{sign}{whole}{dot}{part}"))
        }),
        ColumnData::Xml(v) => some(v.as_ref(), |v| {
            Value::Text(v.as_ref().clone().into_string())
        }),
        // with a T: read the same whatever the login's language is
        ColumnData::DateTime(v) => some(*v, |v| {
            // in 300ths of a second, shown as the server rounds them
            let ms = (u64::from(v.seconds_fragments()) * 10 + 1) / 3;
            let day = date(i64::from(v.days()) - YEAR_1900);
            Value::Text(format!("{day}T{}", time(ms, 3)))
        }),
        ColumnData::SmallDateTime(v) => some(*v, |v| {
            let day = date(i64::from(v.days()) - YEAR_1900);
            let at = time(u64::from(v.seconds_fragments()) * 60, 0);
            Value::Text(format!("{day}T{at}"))
        }),
        ColumnData::Time(v) => some(*v, |v| Value::Text(time(v.increments(), v.scale()))),
        ColumnData::Date(v) => some(*v, |v| Value::Text(date(i64::from(v.days()) - YEAR_1))),
        ColumnData::DateTime2(v) => some(*v, |v| {
            let day = date(i64::from(v.date().days()) - YEAR_1);
            let at = time(v.time().increments(), v.time().scale());
            Value::Text(format!("{day} {at}"))
        }),
        ColumnData::DateTimeOffset(v) => some(*v, |v| {
            // it comes in UTC
            let (utc, minutes) = (v.datetime2(), i64::from(v.offset()));
            let scale = utc.time().scale();
            let unit = 10i64.pow(u32::from(scale.min(9)));
            let day = 86_400 * unit;
            let at = utc.time().increments() as i64 + minutes * 60 * unit;
            let days = i64::from(utc.date().days()) - YEAR_1 + at.div_euclid(day);
            let at = time(at.rem_euclid(day) as u64, scale);
            let sign = if minutes < 0 { '-' } else { '+' };
            let m = minutes.abs();
            Value::Text(format!(
                "{} {at} {sign}{:02}:{:02}",
                date(days),
                m / 60,
                m % 60
            ))
        }),
    }
}

/// Whether a batch can change something, by its words: SQL Server has no
/// read-only session.
fn changes(text: &str) -> bool {
    let words: Vec<String> = sql::tokens(text, Kind::MsSql)
        .iter()
        .filter(|t| !matches!(t.what, What::Comment | What::Text { .. }))
        .map(|t| match t.what {
            What::Word => text[t.start..t.end].to_ascii_uppercase(),
            _ => String::new(),
        })
        .collect();
    const HARMLESS: [&str; 13] = [
        "SELECT", "WITH", "DECLARE", "SET", "USE", "PRINT", "IF", "WHILE", "BEGIN", "COMMIT",
        "ROLLBACK", "SAVE", "WAITFOR",
    ];
    // anything else at the start is the name of a procedure
    let first = words.iter().find(|w| !w.is_empty());
    !first.is_some_and(|f| HARMLESS.contains(&f.as_str()))
        || words.iter().enumerate().any(|(i, w)| match w.as_str() {
            "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "INTO" | "EXEC" | "EXECUTE" | "CREATE"
            | "ALTER" | "DROP" | "TRUNCATE" | "GRANT" | "REVOKE" | "DENY" | "BACKUP"
            | "RESTORE" | "DBCC" | "BULK" | "KILL" | "SHUTDOWN" | "RECONFIGURE" | "WRITETEXT"
            | "UPDATETEXT" | "OPENQUERY" | "OPENROWSET" | "OPENDATASOURCE" => true,
            "ENABLE" | "DISABLE" => words.get(i + 1).is_some_and(|n| n == "TRIGGER"),
            _ => false,
        })
}

impl Backend for Ms {
    fn server(&self) -> String {
        self.server.clone()
    }

    fn query(&mut self, text: &str, limit: Limit) -> Result<Vec<ResultSet>> {
        if self.read_only && changes(text) {
            return Err(Error::new(
                "The connection is read-only, and this statement can change something.",
            ));
        }
        let first = sql::first_word(text, Kind::MsSql);
        let result = self.batch(text, limit);
        let mut sets = match result {
            Ok(sets) => sets,
            Err(e) => {
                // an error can end the transaction
                if self.open && !self.broken {
                    self.state();
                }
                return Err(e);
            }
        };
        let list = &self.told;
        let messages = std::mem::take(&mut *list.lock().unwrap_or_else(PoisonError::into_inner));
        // a plain query changes neither
        if first == "SELECT" && !sets.is_empty() {
            if let Some(last) = sets.last_mut() {
                last.messages = messages;
            }
            return Ok(sets);
        }
        let n = self.state();
        let rows = matches!(
            first.as_str(),
            "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "WITH"
        );
        if sets.is_empty() {
            sets.push(ResultSet::default());
            if let Some(last) = sets.last_mut() {
                last.affected = n.filter(|n| rows || *n > 0);
            }
        } else if rows && first != "WITH" {
            if let Some(last) = sets.last_mut() {
                last.affected = n;
            }
        }
        if let Some(last) = sets.last_mut() {
            last.messages = messages;
        }
        Ok(sets)
    }

    fn interrupt(&self) -> Interrupt {
        let stop = self.stop.clone();
        Arc::new(move || stop.notify_waiters())
    }

    fn alive(&mut self) -> bool {
        self.batch("SELECT 1", Limit::rows(1)).is_ok()
    }

    fn broken(&self) -> bool {
        self.broken
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(self.open)
    }
}
