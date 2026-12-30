//! The databases of NotepadEX's Database panel: SQLite files, PostgreSQL,
//! MySQL (or MariaDB) and SQL Server.
//!
//! [`Connection::open`] starts a thread that connects and then does what it
//! is asked, one thing after the other; the answers come as [`Event`]s, so
//! the window never waits for a server. [`Connection::cancel`] stops the
//! statement that runs.

mod apart;
mod complete;
mod danger;
pub mod design;
mod edit;
mod export;
mod mssql;
mod mysql;
mod pg;
mod plan;
mod schema;
pub mod sql;
mod sqlite;
mod tls;
mod tunnel;
mod worker;

pub use apart::{refused, run_if_asked, serve, start_with, without_protection};
pub use complete::{complete, Item, Suggestion, Suggestions};
pub use danger::{dangers, Danger, Harm};
pub use edit::{typed, Changes};
pub use export::{export, hex, literal, Format};
pub use plan::{can_measure, Plan, Step};
pub use schema::{ColumnInfo, Columns, Details, Namespace, Table, TableKind};
pub use worker::{ApplyError, Connection, Event};

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Sqlite,
    Postgres,
    MySql,
    MsSql,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Sqlite, Kind::Postgres, Kind::MySql, Kind::MsSql];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Sqlite => "SQLite",
            Kind::Postgres => "PostgreSQL",
            Kind::MySql => "MySQL / MariaDB",
            Kind::MsSql => "SQL Server",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Kind::Sqlite => 0,
            Kind::Postgres => 5432,
            Kind::MySql => 3306,
            Kind::MsSql => 1433,
        }
    }
}

/// How the connection to a server is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tls {
    /// Not on this computer, else [`Tls::Verify`].
    #[default]
    Auto,
    /// Encrypted, and the server's certificate must be valid.
    Verify,
    /// Encrypted, whatever the certificate: anyone in between can pose as
    /// the server.
    Insecure,
    Off,
}

impl Tls {
    pub const ALL: [Tls; 4] = [Tls::Auto, Tls::Verify, Tls::Insecure, Tls::Off];

    pub fn label(self) -> &'static str {
        match self {
            Tls::Auto => "Automatic (on, except on this computer)",
            Tls::Verify => "On, check the certificate",
            Tls::Insecure => "On, accept any certificate",
            Tls::Off => "Off",
        }
    }
}

/// A saved connection. It has no password: that is kept elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Names its saved password; never reused.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// The SQLite file.
    pub path: String,
    pub host: String,
    /// 0: the default port.
    pub port: u16,
    pub user: String,
    pub database: String,
    pub tls: Tls,
    /// A PEM file with the authorities to trust besides the usual ones.
    pub ca_file: String,
    pub read_only: bool,
    /// It matters: every statement that may change something is asked about
    /// first, see [`dangers`].
    pub production: bool,
    /// The SSH server to go through: `user@host:port`, or a name of
    /// `~/.ssh/config`. The host is then the one it knows; empty: none.
    pub ssh: String,
}

/// The parts of a host as it was typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Address<'a> {
    pub host: &'a str,
    /// SQL Server's `host\instance`.
    pub instance: Option<&'a str>,
    /// SQL Server's `host,port`.
    pub port: Option<u16>,
}

impl Config {
    pub fn port(&self) -> u16 {
        if self.port == 0 {
            let typed = self.address().port;
            typed.unwrap_or(self.kind.default_port())
        } else {
            self.port
        }
    }

    pub(crate) fn address(&self) -> Address<'_> {
        let host = self.host.trim();
        if self.kind != Kind::MsSql {
            return Address {
                host,
                ..Default::default()
            };
        }
        let host = host.strip_prefix("tcp:").unwrap_or(host);
        let (host, port) = match host.rsplit_once(',') {
            Some((h, p)) => (h.trim(), p.trim().parse().ok()),
            None => (host, None),
        };
        let (host, instance) = match host.split_once('\\') {
            Some((h, i)) => (h, Some(i)),
            None => (host, None),
        };
        Address {
            host: match host {
                "." | "(local)" => "localhost",
                h => h,
            },
            // the instance without a name
            instance: instance.filter(|i| !i.eq_ignore_ascii_case("MSSQLSERVER")),
            port,
        }
    }

    /// Whether a password is needed: not for a file, nor for the Windows
    /// account in use.
    pub fn needs_password(&self) -> bool {
        match self.kind {
            Kind::Sqlite => false,
            Kind::MsSql => !self.user.trim().is_empty(),
            _ => true,
        }
    }

    /// The SSH server to go through, if there is one.
    pub fn ssh_server(&self) -> Result<Option<nex_core::ssh::Server>> {
        let text = self.ssh.trim();
        if self.kind == Kind::Sqlite || text.is_empty() {
            return Ok(None);
        }
        let bad = || {
            Error::new(format!(
                "\"{text}\" is not an SSH server. Write it as user@host, user@host:port or a name from ~/.ssh/config."
            ))
        };
        let server = nex_core::ssh::Server::parse(text).filter(|s| !s.is_container());
        let server = server.ok_or_else(bad)?;
        if self.host.trim().starts_with('/') {
            return Err(Error::new(
                "A socket file cannot be reached through SSH: write the server's host name.",
            ));
        }
        if self.kind == Kind::MySql && self.tls() == Tls::Verify {
            return Err(Error::new(
                "The certificate of a MySQL server cannot be checked through SSH. Set Encryption to \"On, accept any certificate\" or \"Off\". The way to the SSH server is encrypted either way.",
            ));
        }
        Ok(Some(server))
    }

    /// Whether the server is this computer, or the SSH server itself.
    pub fn is_local(&self) -> bool {
        let h = self.address().host;
        h.is_empty()
            || h.eq_ignore_ascii_case("localhost")
            || h.starts_with('/')
            || h.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    }

    /// The encryption used: [`Tls::Auto`] resolved.
    pub fn tls(&self) -> Tls {
        match self.tls {
            Tls::Auto if self.is_local() => Tls::Off,
            Tls::Auto => Tls::Verify,
            t => t,
        }
    }

    /// The name shown: its own, else what it connects to.
    pub fn title(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        if self.kind == Kind::Sqlite {
            return std::path::Path::new(&self.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "SQLite".into());
        }
        let host = if self.host.trim().is_empty() {
            "localhost"
        } else {
            self.host.trim()
        };
        if self.database.is_empty() {
            host.to_string()
        } else {
            format!("{}@{host}", self.database)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    /// A number past what `i64` and `f64` hold exactly, as the server
    /// wrote it.
    Number(String),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    fn size(&self) -> usize {
        std::mem::size_of::<Value>()
            + match self {
                Value::Number(t) | Value::Text(t) => t.len(),
                Value::Blob(b) => b.len(),
                _ => 0,
            }
    }
}

/// As the grid and the text formats show it; NULL is `NULL`.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Null => f.write_str("NULL"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Real(r) => write!(f, "{r:?}"),
            Value::Number(t) | Value::Text(t) => f.write_str(t),
            Value::Blob(b) => write!(f, "0x{}", hex(b)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// The type as the database names it; may be empty.
    pub ty: String,
    /// Numbers are drawn at the right.
    pub numeric: bool,
}

impl Column {
    pub fn new(name: impl Into<String>, ty: impl Into<String>, numeric: bool) -> Column {
        Column {
            name: name.into(),
            ty: ty.into(),
            numeric,
        }
    }
}

/// What a statement gave: rows (`columns` is not empty), or only a count
/// of the rows it changed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
    /// There are more rows than the ones kept.
    pub truncated: bool,
    /// All the rows there were, when they were counted.
    pub total: Option<u64>,
    /// Rows inserted, updated or deleted.
    pub affected: Option<u64>,
    /// The server's notices and warnings.
    pub messages: Vec<String>,
}

/// How much of a result is kept.
#[derive(Debug, Clone, Copy)]
pub struct Limit {
    pub rows: usize,
    pub bytes: usize,
}

impl Limit {
    pub fn rows(rows: usize) -> Limit {
        Limit {
            rows,
            bytes: 512 * 1024 * 1024,
        }
    }
}

/// Takes in rows up to a [`Limit`].
struct Keeper {
    limit: Limit,
    bytes: usize,
    seen: u64,
    set: ResultSet,
}

impl Keeper {
    fn new(columns: Vec<Column>, limit: Limit) -> Keeper {
        Keeper {
            limit,
            bytes: 0,
            seen: 0,
            set: ResultSet {
                columns,
                ..Default::default()
            },
        }
    }

    fn full(&self) -> bool {
        self.set.truncated || self.set.rows.len() >= self.limit.rows
    }

    /// Adds a row; once full, only counts it (`row` is not called).
    fn add(&mut self, row: impl FnOnce() -> Vec<Value>) {
        self.seen += 1;
        if self.full() {
            self.set.truncated = true;
            return;
        }
        let row = row();
        self.bytes += row.iter().map(Value::size).sum::<usize>();
        self.set.rows.push(row);
        if self.bytes > self.limit.bytes {
            // what comes next is left out
            self.limit.rows = self.set.rows.len();
        }
    }

    /// `counted`: every row went through [`Keeper::add`].
    fn finish(mut self, counted: bool) -> ResultSet {
        self.set.total = counted.then_some(self.seen);
        self.set
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Error {
    pub message: String,
    /// Where in the statement, in bytes.
    pub offset: Option<usize>,
}

impl Error {
    fn new(message: impl Into<String>) -> Error {
        Error {
            message: message.into(),
            offset: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

/// Stops the statement that runs; called from another thread.
type Interrupt = std::sync::Arc<dyn Fn() + Send + Sync>;

/// An open connection.
trait Backend {
    /// "PostgreSQL 16.4".
    fn server(&self) -> String;
    /// Runs one statement.
    fn query(&mut self, sql: &str, limit: Limit) -> Result<Vec<ResultSet>>;
    /// Runs an INSERT, UPDATE or DELETE. Gives the rows it was about, not
    /// counting what triggers did, and the server's warnings.
    fn change(&mut self, sql: &str) -> Result<(u64, Vec<String>)> {
        let last = self.query(sql, Limit::rows(1))?.pop().unwrap_or_default();
        Ok((last.affected.unwrap_or(0), last.messages))
    }
    fn interrupt(&self) -> Interrupt;
    /// Whether the server still answers.
    fn alive(&mut self) -> bool;
    /// Whether the connection is known to be of no more use.
    fn broken(&self) -> bool {
        false
    }
    /// Whether a transaction is open, where the database says so.
    fn in_transaction(&self) -> Option<bool>;
}

/// `via`: the port of this computer that stands in for the server.
fn connect(config: &Config, password: &str, via: Option<u16>) -> Result<Box<dyn Backend>> {
    Ok(match config.kind {
        Kind::Sqlite => {
            sqlite::there_is(&config.path)?;
            match apart::is_wanted() {
                true => Box::new(apart::Apart::open(config)?),
                false => Box::new(sqlite::Sqlite::open(config)?),
            }
        }
        Kind::Postgres => Box::new(pg::Pg::connect(config, password, via)?),
        Kind::MySql => Box::new(mysql::My::connect(config, password, via)?),
        Kind::MsSql => Box::new(mssql::Ms::connect(config, password, via)?),
    })
}

/// Whether a file is a SQLite database, by its first bytes.
pub fn is_sqlite(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head == *b"SQLite format 3\0"
}

/// Makes an empty database file; an existing file is an error.
pub fn create_sqlite(path: &std::path::Path) -> Result<()> {
    sqlite::create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encryption_is_on_except_on_this_computer() {
        let c = |host: &str, tls| Config {
            host: host.into(),
            tls,
            ..Default::default()
        };
        for h in ["localhost", "", "127.0.0.1", "::1", "/run/postgresql"] {
            assert_eq!(c(h, Tls::Auto).tls(), Tls::Off, "{h}");
        }
        for h in ["db.example.com", "10.0.0.1", "localhost.evil.com"] {
            assert_eq!(c(h, Tls::Auto).tls(), Tls::Verify, "{h}");
        }
        assert_eq!(c("localhost", Tls::Verify).tls(), Tls::Verify);
        assert_eq!(c("db.example.com", Tls::Off).tls(), Tls::Off);
    }

    #[test]
    fn servers_behind_ssh() {
        let c = |kind, host: &str, ssh: &str, tls| Config {
            kind,
            host: host.into(),
            ssh: ssh.into(),
            tls,
            ..Default::default()
        };
        let server = |c: Config| c.ssh_server().map(|s| s.map(|s| s.to_string()));
        let (pg, my) = (Kind::Postgres, Kind::MySql);
        assert_eq!(server(c(pg, "db", " ", Tls::Auto)), Ok(None));
        let found = Ok(Some("ann@bastion:2222".to_string()));
        assert_eq!(server(c(pg, "db", " ann@bastion:2222 ", Tls::Auto)), found);
        for bad in ["-oProxyCommand=x", "a b", "docker-container:x"] {
            assert!(server(c(pg, "db", bad, Tls::Auto)).is_err(), "{bad}");
        }
        assert!(server(c(pg, "/run/postgresql", "bastion", Tls::Auto)).is_err());
        // its name would be checked against 127.0.0.1
        assert!(server(c(my, "db", "bastion", Tls::Auto)).is_err());
        assert!(server(c(my, "db", "bastion", Tls::Insecure)).is_ok());
        assert!(server(c(my, "", "bastion", Tls::Auto)).is_ok());
    }

    #[test]
    fn keeps_rows_up_to_the_limit() {
        let mut k = Keeper::new(Vec::new(), Limit::rows(2));
        for i in 0..5 {
            k.add(|| vec![Value::Int(i)]);
        }
        let s = k.finish(true);
        assert_eq!((s.rows.len(), s.truncated, s.total), (2, true, Some(5)));
        let mut k = Keeper::new(Vec::new(), Limit { rows: 9, bytes: 1 });
        k.add(|| vec![Value::Int(1)]);
        assert!(!k.set.truncated);
        k.add(|| vec![Value::Int(1)]);
        let s = k.finish(false);
        assert_eq!((s.rows.len(), s.truncated, s.total), (1, true, None));
    }

    #[test]
    fn configs_read_back() {
        let c = Config {
            id: "1".into(),
            kind: Kind::MySql,
            host: "h".into(),
            ..Default::default()
        };
        let t = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&t).unwrap(), c);
        assert_eq!(c.port(), 3306);
        // a file of an older or newer version
        let c: Config = serde_json::from_str(r#"{"kind":"postgres","new":1}"#).unwrap();
        assert_eq!(c.port(), 5432);
    }
}
