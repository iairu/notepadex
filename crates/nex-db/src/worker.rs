//! The thread of a connection.

use crate::{
    connect, schema, sql, Backend, Config, Details, Error, Interrupt, Limit, Namespace, Result,
    ResultSet,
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
    Schema(Result<Vec<Namespace>>),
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
    /// Run `run` is over.
    Done {
        run: u64,
        in_transaction: bool,
    },
    /// The server was gone and is connected again: what belonged to the
    /// session (temporary tables, an open transaction) is lost.
    Reconnected,
}

enum Request {
    Schema,
    Details(String, String),
    Run {
        run: u64,
        statements: Vec<String>,
        limit: Limit,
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

    pub fn load_details(&self, schema: &str, table: &str) {
        let _ = self
            .requests
            .send(Request::Details(schema.into(), table.into()));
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

impl Worker {
    fn send(&self, e: Event) {
        let _ = self.events.send(e);
        (self.wake)();
    }

    fn connect(&self) -> Result<Box<dyn Backend>> {
        let db = connect(&self.config, &self.password)?;
        *self.interrupt.lock().unwrap_or_else(|e| e.into_inner()) = Some(db.interrupt());
        Ok(db)
    }

    fn run(self, requests: Receiver<Request>) {
        let mut db = match self.connect() {
            Ok(db) => db,
            Err(e) => return self.send(Event::Failed(e)),
        };
        self.send(Event::Connected(db.server()));
        let kind = self.config.kind;
        let mut in_transaction = false;
        let mut used = Instant::now();
        while let Ok(request) = requests.recv() {
            // a server closes connections that idle, and a laptop sleeps
            if used.elapsed() > IDLE && !db.alive() {
                match self.connect() {
                    Ok(new) => {
                        db = new;
                        in_transaction = false;
                        self.send(Event::Reconnected);
                    }
                    Err(e) => return self.send(Event::Failed(e)),
                }
            }
            match request {
                Request::Schema => {
                    let r = schema::namespaces(db.as_mut(), kind);
                    self.send(Event::Schema(r));
                }
                Request::Details(schema, table) => {
                    let result = schema::details(db.as_mut(), kind, &schema, &table);
                    self.send(Event::Details {
                        schema,
                        table,
                        result,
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
