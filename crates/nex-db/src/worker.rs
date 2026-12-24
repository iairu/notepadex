//! The thread of a connection.

use crate::design::{self, TableDesign};
use crate::tunnel::Tunnel;
use crate::{
    connect, plan, schema, sql, Backend, Columns, Config, Details, Error, Interrupt, Kind, Limit,
    Namespace, Plan, Result, ResultSet,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum Event {
    /// Connected, to "PostgreSQL 16.4".
    Connected(String),
    /// Not connected; the thread has ended.
    Failed(Error),
    /// The same, because the SSH server refused the login: it wants a
    /// password, or another one.
    SshRefused(String),
    Schema(Result<Vec<Namespace>>),
    /// See [`Connection::load_columns`].
    Columns(Result<Columns>),
    Details {
        schema: String,
        table: String,
        result: Result<Details>,
    },
    /// Statement `index` of run `run` ended.
    Statement {
        run: u64,
        index: usize,
        seconds: f32,
        result: Result<Vec<ResultSet>>,
    },
    /// See [`Connection::load_designs`].
    Designs {
        schema: String,
        table: Option<String>,
        result: Result<Vec<TableDesign>>,
    },
    /// The changes of run `run` were made, or none of them. With them the
    /// server's warnings.
    Applied {
        run: u64,
        seconds: f32,
        result: std::result::Result<Vec<String>, ApplyError>,
    },
    /// The plan run `run` asked for.
    Plan {
        run: u64,
        seconds: f32,
        result: Result<Plan>,
    },
    /// Run `run` is over.
    Done {
        run: u64,
        in_transaction: bool,
    },
    /// The server was gone and is connected again: what belonged to the
    /// session (temporary tables, an open transaction) is lost.
    Reconnected,
}

/// Why no change was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyError {
    /// The statement that failed; none: starting or committing did.
    pub index: Option<usize>,
    pub message: String,
}

enum Request {
    Schema,
    Columns,
    Details(String, String),
    Designs(String, Option<String>),
    Alter {
        run: u64,
        statements: Vec<String>,
    },
    Run {
        run: u64,
        statements: Vec<String>,
        limit: Limit,
    },
    Apply {
        run: u64,
        statements: Vec<String>,
    },
    Explain {
        run: u64,
        statement: String,
        measure: bool,
    },
}

/// A connection, on a thread of its own. Dropping it disconnects.
pub struct Connection {
    requests: Sender<Request>,
    events: Receiver<Event>,
    interrupt: Arc<Mutex<Option<Interrupt>>>,
    /// Runs up to this one are not to go on.
    cancelled: Arc<AtomicU64>,
    last_run: u64,
    running: Option<u64>,
}

/// After this long without a request the connection is tried first.
const IDLE: Duration = Duration::from_secs(60);

impl Connection {
    /// Connects, on a new thread. `password` is called there: the system's
    /// credential store may ask the user first. `wake` is called after each
    /// event.
    pub fn open(
        config: Config,
        password: impl FnOnce() -> std::result::Result<String, String> + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Connection {
        let (requests, rx) = channel();
        let (tx, events) = channel();
        let interrupt = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicU64::new(0));
        let mut worker = Worker {
            config,
            password: String::new(),
            events: tx,
            wake: Box::new(wake),
            interrupt: interrupt.clone(),
            cancelled: cancelled.clone(),
        };
        let started = std::thread::Builder::new()
            .name("database".into())
            .spawn(move || match password() {
                Ok(p) => {
                    worker.password = p;
                    worker.run(rx)
                }
                Err(e) => worker.send(Event::Failed(Error::new(e))),
            });
        // no thread: the events end, which reads as a lost connection
        drop(started);
        Connection {
            requests,
            events,
            interrupt,
            cancelled,
            last_run: 0,
            running: None,
        }
    }

    /// The next event, if there is one; `None` when there is none now,
    /// [`Event::Failed`] when the thread is gone.
    pub fn poll(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(e) => {
                if let Event::Done { run, .. } = &e {
                    if self.running == Some(*run) {
                        self.running = None;
                    }
                }
                Some(e)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.running = None;
                Some(Event::Failed(Error::new("The connection has ended.")))
            }
        }
    }

    pub fn load_schema(&self) {
        let _ = self.requests.send(Request::Schema);
    }

    /// Asks for the columns of every table: of a MySQL server, of those in
    /// the database in use.
    pub fn load_columns(&self) {
        let _ = self.requests.send(Request::Columns);
    }

    pub fn load_details(&self, schema: &str, table: &str) {
        let _ = self
            .requests
            .send(Request::Details(schema.into(), table.into()));
    }

    /// Asks how a table is made, or all those of a schema.
    pub fn load_designs(&self, schema: &str, table: Option<&str>) {
        let table = table.map(str::to_string);
        let _ = self.requests.send(Request::Designs(schema.into(), table));
    }

    /// Runs statements one after the other, up to the first that fails.
    /// Returns the number of the run, which its events carry.
    pub fn run(&mut self, statements: Vec<String>, limit: Limit) -> u64 {
        self.last_run += 1;
        self.running = Some(self.last_run);
        let _ = self.requests.send(Request::Run {
            run: self.last_run,
            statements,
            limit,
        });
        self.last_run
    }

    /// Makes changes to single rows, all of them or none: a statement that
    /// fails, or that is not about exactly one row, undoes the others. In
    /// an open transaction they become part of it, else they are committed.
    /// Gives [`Event::Applied`], then [`Event::Done`].
    pub fn apply(&mut self, statements: Vec<String>) -> u64 {
        self.last_run += 1;
        self.running = Some(self.last_run);
        let _ = self.requests.send(Request::Apply {
            run: self.last_run,
            statements,
        });
        self.last_run
    }

    /// Makes, changes or drops tables ([`crate::design`]): all of it or
    /// nothing, but in MySQL. Not while a transaction is open. Gives
    /// [`Event::Applied`], then [`Event::Done`].
    pub fn alter(&mut self, statements: Vec<String>) -> u64 {
        self.last_run += 1;
        self.running = Some(self.last_run);
        let _ = self.requests.send(Request::Alter {
            run: self.last_run,
            statements,
        });
        self.last_run
    }

    /// Asks how the database runs a statement. With `measure` it runs, and
    /// its steps are timed; one that changes something is refused then.
    /// Gives [`Event::Plan`], then [`Event::Done`].
    pub fn explain(&mut self, statement: String, measure: bool) -> u64 {
        self.last_run += 1;
        self.running = Some(self.last_run);
        let _ = self.requests.send(Request::Explain {
            run: self.last_run,
            statement,
            measure,
        });
        self.last_run
    }

    /// Whether a run has not ended yet.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Stops the run.
    pub fn cancel(&self) {
        let Some(run) = self.running else {
            return;
        };
        self.cancelled.store(run, Ordering::SeqCst);
        let interrupt = self
            .interrupt
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(stop) = interrupt {
            // it may talk to the server
            std::thread::spawn(move || stop());
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct Worker {
    config: Config,
    password: String,
    events: Sender<Event>,
    wake: Box<dyn Fn() + Send>,
    interrupt: Arc<Mutex<Option<Interrupt>>>,
    cancelled: Arc<AtomicU64>,
}

type Connected = (Box<dyn Backend>, Option<Tunnel>);

impl Worker {
    fn send(&self, e: Event) {
        let _ = self.events.send(e);
        (self.wake)();
    }

    /// The connection, and the tunnel it goes through.
    fn connect(&self) -> std::result::Result<Connected, Box<Event>> {
        let tunnel = Tunnel::open(&self.config).map_err(|e| Box::new(Event::Failed(e)))?;
        let via = tunnel.as_ref().map(|t| t.port);
        let db = connect(&self.config, &self.password, via).map_err(|e| {
            // `ssh` knows better than the database what is wrong
            Box::new(match tunnel.as_ref().and_then(Tunnel::failure) {
                Some(f) if f.refused => Event::SshRefused(f.message),
                Some(f) => Event::Failed(Error::new(format!("SSH: {}", f.message))),
                None => Event::Failed(e),
            })
        })?;
        *self.interrupt.lock().unwrap_or_else(|e| e.into_inner()) = Some(db.interrupt());
        Ok((db, tunnel))
    }

    fn run(self, requests: Receiver<Request>) {
        // (the tunnel is dropped after the connection)
        let mut tunnel;
        let mut db;
        match self.connect() {
            Ok(new) => (db, tunnel) = new,
            Err(e) => return self.send(*e),
        }
        self.send(Event::Connected(db.server()));
        let kind = self.config.kind;
        let mut in_transaction = false;
        let mut used = Instant::now();
        while let Ok(request) = requests.recv() {
            // a server closes connections that idle, and a laptop sleeps
            if (db.broken() || used.elapsed() > IDLE) && !db.alive() {
                match self.connect() {
                    Ok(new) => {
                        db = new.0;
                        drop(std::mem::replace(&mut tunnel, new.1));
                        in_transaction = false;
                        self.send(Event::Reconnected);
                    }
                    Err(e) => return self.send(*e),
                }
            }
            match request {
                Request::Schema => {
                    let r = schema::namespaces(db.as_mut(), kind);
                    self.send(Event::Schema(r));
                }
                Request::Columns => {
                    let r = schema::columns(db.as_mut(), kind);
                    self.send(Event::Columns(r));
                }
                Request::Details(schema, table) => {
                    let result = schema::details(db.as_mut(), kind, &schema, &table);
                    self.send(Event::Details {
                        schema,
                        table,
                        result,
                    });
                }
                Request::Designs(schema, table) => {
                    let result = design::load(db.as_mut(), kind, &schema, table.as_deref());
                    self.send(Event::Designs {
                        schema,
                        table,
                        result,
                    });
                }
                Request::Alter { run, statements } => {
                    let started = Instant::now();
                    let open = in_transaction;
                    let result = alter(db.as_mut(), kind, open, &statements, || {
                        self.cancelled.load(Ordering::SeqCst) >= run
                    });
                    self.send(Event::Applied {
                        run,
                        seconds: started.elapsed().as_secs_f32(),
                        result,
                    });
                    in_transaction = db.in_transaction().unwrap_or(in_transaction);
                    self.send(Event::Done {
                        run,
                        in_transaction,
                    });
                }
                Request::Apply { run, statements } => {
                    let started = Instant::now();
                    // with autocommit off a transaction is open unseen, and
                    // BEGIN would commit it
                    if kind == Kind::MySql && !in_transaction {
                        let auto = db.query("SELECT @@autocommit", Limit::rows(1));
                        in_transaction = auto.is_ok_and(|s| {
                            s.first()
                                .and_then(|s| s.rows.first())
                                .is_some_and(|r| r[0].to_string() == "0")
                        });
                    }
                    let result = apply(db.as_mut(), kind, in_transaction, &statements, || {
                        self.cancelled.load(Ordering::SeqCst) >= run
                    });
                    self.send(Event::Applied {
                        run,
                        seconds: started.elapsed().as_secs_f32(),
                        result,
                    });
                    in_transaction = db.in_transaction().unwrap_or(in_transaction);
                    self.send(Event::Done {
                        run,
                        in_transaction,
                    });
                }
                Request::Explain {
                    run,
                    statement,
                    measure,
                } => {
                    let stopped = || self.cancelled.load(Ordering::SeqCst) >= run;
                    let started = Instant::now();
                    let mut result = if stopped() {
                        Err(Error::default())
                    } else {
                        plan::explain(db.as_mut(), kind, &statement, measure)
                    };
                    if result.is_err() && stopped() {
                        result = Err(Error::new("Stopped."));
                    }
                    self.send(Event::Plan {
                        run,
                        seconds: started.elapsed().as_secs_f32(),
                        result,
                    });
                    in_transaction = db.in_transaction().unwrap_or(in_transaction);
                    self.send(Event::Done {
                        run,
                        in_transaction,
                    });
                }
                Request::Run {
                    run,
                    statements,
                    limit,
                } => {
                    for (index, text) in statements.iter().enumerate() {
                        let stopped = || self.cancelled.load(Ordering::SeqCst) >= run;
                        let started = Instant::now();
                        let mut result = if stopped() {
                            Err(Error::default())
                        } else {
                            db.query(text, limit)
                        };
                        let failed = result.is_err();
                        if failed && stopped() {
                            result = Err(Error::new("Stopped."));
                        }
                        if !failed {
                            if let Some(t) = sql::transaction_after(text, kind) {
                                in_transaction = t;
                            }
                        }
                        self.send(Event::Statement {
                            run,
                            index,
                            seconds: started.elapsed().as_secs_f32(),
                            result,
                        });
                        if failed {
                            break;
                        }
                    }
                    in_transaction = db.in_transaction().unwrap_or(in_transaction);
                    self.send(Event::Done {
                        run,
                        in_transaction,
                    });
                }
            }
            used = Instant::now();
        }
    }
}

/// The statement that starts a transaction.
fn begin(kind: Kind) -> &'static str {
    match kind {
        // waits for other writers now, not in the middle
        Kind::Sqlite => "BEGIN IMMEDIATE",
        Kind::MsSql => "BEGIN TRANSACTION",
        _ => "BEGIN",
    }
}

/// Changes the tables themselves: all the statements are made or none, but
/// in MySQL, which keeps each of them.
fn alter(
    db: &mut dyn Backend,
    kind: Kind,
    in_transaction: bool,
    statements: &[String],
    stopped: impl Fn() -> bool,
) -> std::result::Result<Vec<String>, ApplyError> {
    let none = Limit::rows(1);
    let plain = |message: &str| ApplyError {
        index: None,
        message: message.into(),
    };
    if in_transaction {
        return Err(plain(
            "A transaction is open. Commit it or roll it back first.",
        ));
    }
    let whole = kind != Kind::MySql;
    // a table that is made anew is dropped in between: what refers to it
    // must not notice, and is looked at in the end
    let lite = kind == Kind::Sqlite;
    let mut enforced = false;
    let mut loose = None;
    if lite {
        let on = db.query("PRAGMA foreign_keys", none);
        enforced = on.is_ok_and(|s| {
            let v = s.first().and_then(|s| s.rows.first());
            v.is_some_and(|r| r[0] == crate::Value::Int(1))
        });
        loose = loose_links(db);
        db.query("PRAGMA foreign_keys = OFF", none)
            .map_err(|e| plain(&e.message))?;
    }
    let mut messages = Vec::new();
    let mut run = || {
        if whole {
            db.query(begin(kind), none).map_err(|e| plain(&e.message))?;
        }
        for (i, text) in statements.iter().enumerate() {
            let r = if stopped() {
                Err(Error::new("Stopped."))
            } else {
                db.query(text, none)
            };
            let sets = r.map_err(|e| {
                let mut message = if stopped() {
                    "Stopped.".to_string()
                } else {
                    e.message
                };
                if !whole && i > 0 {
                    message.push_str(&format!(
                        "\nThe statements before it were made ({i}): MySQL cannot undo them."
                    ));
                }
                ApplyError {
                    index: Some(i),
                    message,
                }
            })?;
            messages.extend(sets.into_iter().flat_map(|s| s.messages));
        }
        if let Some(before) = loose {
            // (asked of SQLite only: an error would undo everything elsewhere)
            let after = loose_links(db).unwrap_or(before);
            if after > before {
                return Err(plain(&format!(
                    "{} rows would refer to rows that do not exist.",
                    after - before
                )));
            }
        }
        if whole {
            db.query("COMMIT", none).map_err(|e| plain(&e.message))?;
        }
        Ok(())
    };
    let mut result = run();
    if let Err(e) = &mut result {
        if whole && db.query("ROLLBACK", none).is_err() && db.in_transaction() != Some(false) {
            // Stop may have hit it
            if let Err(u) = db.query("ROLLBACK", none) {
                e.message
                    .push_str(&format!("\nUndoing the changes failed too: {}", u.message));
            }
        }
    }
    if lite {
        let _ = db.query("PRAGMA legacy_alter_table = OFF", none);
        if enforced {
            let _ = db.query("PRAGMA foreign_keys = ON", none);
        }
    }
    result.map(|()| messages)
}

/// The rows of a SQLite file that refer to none.
fn loose_links(db: &mut dyn Backend) -> Option<i64> {
    let sets = db.query(
        "SELECT count(*) FROM pragma_foreign_key_check",
        Limit::rows(1),
    );
    match sets.ok()?.first()?.rows.first()?.first()? {
        crate::Value::Int(n) => Some(*n),
        _ => None,
    }
}

/// Makes changes to single rows, all of them or none.
fn apply(
    db: &mut dyn Backend,
    kind: Kind,
    in_transaction: bool,
    statements: &[String],
    stopped: impl Fn() -> bool,
) -> std::result::Result<Vec<String>, ApplyError> {
    let (begin, commit, undo) = if in_transaction && kind == Kind::MsSql {
        // its savepoints are not released
        (
            "SAVE TRANSACTION nex_edit",
            "",
            "ROLLBACK TRANSACTION nex_edit",
        )
    } else if in_transaction {
        (
            "SAVEPOINT nex_edit",
            "RELEASE SAVEPOINT nex_edit",
            "ROLLBACK TO SAVEPOINT nex_edit",
        )
    } else if kind == Kind::Sqlite {
        // waits for other writers now, not in the middle
        ("BEGIN IMMEDIATE", "COMMIT", "ROLLBACK")
    } else {
        (begin(kind), "COMMIT", "ROLLBACK")
    };
    let none = Limit::rows(1);
    let error = |index, e: Error| ApplyError {
        index,
        message: if stopped() {
            "Stopped.".into()
        } else {
            e.message
        },
    };
    if stopped() {
        return Err(error(None, Error::default()));
    }
    db.query(begin, none).map_err(|e| error(None, e))?;
    let mut messages = Vec::new();
    let mut run = || {
        for (i, text) in statements.iter().enumerate() {
            if stopped() {
                return Err(error(Some(i), Error::default()));
            }
            let (n, more) = db.change(text).map_err(|e| error(Some(i), e))?;
            messages.extend(more);
            if n != 1 {
                let message = if n == 0 {
                    "The row was not found: it was changed or deleted meanwhile, or a trigger refused the change.".into()
                } else {
                    format!("The statement is about {n} rows, not one.")
                };
                return Err(ApplyError {
                    index: Some(i),
                    message,
                });
            }
        }
        if !commit.is_empty() {
            db.query(commit, none).map_err(|e| error(None, e))?;
        }
        Ok(())
    };
    let Err(mut e) = run() else {
        return Ok(messages);
    };
    // Stop may still be on its way, and hit this instead
    let mut undone = db.query(undo, none);
    for _ in 0..2 {
        if undone.is_err() {
            undone = db.query(undo, none);
        }
    }
    match undone {
        // MySQL: "Some non-transactional changed tables couldn't be rolled back"
        Ok(sets) => {
            for m in sets.into_iter().flat_map(|s| s.messages) {
                e.message.push_str(&format!("\n{m}"));
            }
            if in_transaction && !commit.is_empty() {
                let _ = db.query(commit, none);
            }
        }
        // a failed COMMIT, or SQLite itself, may have ended it already
        Err(_) if !in_transaction && db.in_transaction() == Some(false) => {}
        Err(u) => e
            .message
            .push_str(&format!("\nUndoing the changes failed too: {}", u.message)),
    }
    Err(e)
}
