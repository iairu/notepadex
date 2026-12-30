//! A connection whose SQLite runs in the process.

use super::files::Files;
use super::inside::{ARGUMENT, MEMORY};
use super::{read_frame, write_frame, Ask, Ran, Say, Told};
use crate::sqlite::{Gather, Out};
use crate::{Backend, Config, Error, Interrupt, Limit, Result, ResultSet};
use nex_cell::Cell;
use std::io::{BufReader, PipeReader, PipeWriter};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// The arguments that start this program as the process.
static ARGUMENTS: OnceLock<Vec<&'static str>> = OnceLock::new();
/// The user wants databases read without the process.
static HERE: AtomicBool = AtomicBool::new(false);
/// The system refused the process the last time.
static REFUSED: AtomicBool = AtomicBool::new(false);
/// A statement that does not stop when it is told to ends with its process.
/// SQLite looks up between its steps, and one can take long: sorting a large
/// table, say.
const PATIENCE: Duration = Duration::from_secs(30);

const GONE: &str = "The process that reads the database has ended. The file may be damaged, or \
                    the statement needs too much memory.";

/// For programs that are not NotepadEX, as those of tests: the arguments with
/// which they call [`super::serve`].
pub fn start_with(arguments: &[&'static str]) {
    let _ = ARGUMENTS.set(arguments.to_vec());
}

/// Whether the system refused to shut the process in: then no database is
/// opened, unless the user wants it without.
pub fn refused() -> bool {
    REFUSED.load(Ordering::Relaxed) && !HERE.load(Ordering::Relaxed)
}

/// Reads databases in NotepadEX itself from now on, until it is closed.
pub fn without_protection() {
    HERE.store(true, Ordering::Relaxed);
}

pub(crate) fn is_wanted() -> bool {
    !HERE.load(Ordering::Relaxed)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Apart {
    cell: Arc<Mutex<Cell>>,
    to: PipeWriter,
    from: BufReader<PipeReader>,
    files: Files,
    in_transaction: bool,
    gone: bool,
    stop: Arc<AtomicBool>,
    /// Counts up when a statement begins and when it ends: odd while one runs.
    turn: Arc<AtomicU64>,
}

/// What a statement gives that is no result.
struct Nothing;

impl Out for Nothing {
    fn columns(&mut self, _: Vec<crate::Column>) {}
    fn row(&mut self, _: Vec<crate::Value>, _: usize) {}
}

impl Apart {
    pub fn open(config: &Config) -> Result<Apart> {
        let program = std::env::current_exe().map_err(|e| Error::new(e.to_string()))?;
        let own = vec![ARGUMENT];
        let arguments = ARGUMENTS.get().unwrap_or(&own);
        let started = Cell::start(&program, arguments, MEMORY);
        REFUSED.store(started.is_err(), Ordering::Relaxed);
        let mut cell = started.map_err(|e| {
            Error::new(format!(
                "NotepadEX reads databases only in a protected process, and {e}"
            ))
        })?;
        let (to, from) = cell.pipes().ok_or_else(|| Error::new(GONE))?;
        let files = Files::new(&config.path, config.read_only);
        let mut new = Apart {
            cell: Arc::new(Mutex::new(cell)),
            to,
            from: BufReader::with_capacity(64 << 10, from),
            files: files.ok_or_else(|| Error::new("SQLite does not know this system."))?,
            in_transaction: false,
            gone: false,
            stop: Arc::default(),
            turn: Arc::default(),
        };
        let ask = Ask::Open {
            path: config.path.clone(),
            read_only: config.read_only,
        };
        new.ask(&ask, &mut Nothing)?;
        Ok(new)
    }

    #[cfg(test)]
    pub(super) fn kill_for_tests(&mut self) {
        lock(&self.cell).kill();
    }

    /// Asks the process, and does what it wants until it is done.
    fn ask(&mut self, ask: &Ask, out: &mut dyn Out) -> Result<Ran> {
        self.stop.store(false, Ordering::SeqCst);
        self.turn.fetch_add(1, Ordering::SeqCst);
        let done = self.exchange(ask, out);
        self.turn.fetch_add(1, Ordering::SeqCst);
        let Ok(done) = done else {
            // its locks end, and a transaction is undone by who comes next
            self.gone = true;
            self.in_transaction = false;
            lock(&self.cell).kill();
            self.files.close_all();
            return Err(Error::new(GONE));
        };
        match done {
            Ok(ran) => {
                self.in_transaction = ran.in_transaction;
                Ok(ran)
            }
            Err(mut e) => {
                self.in_transaction = e.in_transaction;
                if let Some(name) = self.files.refused() {
                    e.error.message = format!(
                        "NotepadEX opens only databases that the statement names, as in ATTACH \
                         'other.db' AS other. It did not open \"{name}\"."
                    );
                }
                Err(e.error)
            }
        }
    }

    fn exchange(
        &mut self,
        ask: &Ask,
        out: &mut dyn Out,
    ) -> std::io::Result<std::result::Result<Ran, super::Failed>> {
        if self.gone {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        write_frame(&mut self.to, ask, &[])?;
        loop {
            let (say, bytes) = read_frame::<Say>(&mut self.from)?;
            let (mut told, bytes) = match say {
                Say::Io(io) => self.files.answer(io, &bytes),
                Say::Tick => (Told::default(), Vec::new()),
                Say::Columns(columns) => {
                    out.columns(columns);
                    continue;
                }
                Say::Rows(rows) => {
                    rows.into_iter().for_each(|r| out.row(r, 0));
                    continue;
                }
                Say::Done(done) => return Ok(done),
            };
            told.stop = self.stop.load(Ordering::SeqCst);
            write_frame(&mut self.to, &told, &bytes)?;
        }
    }
}

impl Backend for Apart {
    fn server(&self) -> String {
        format!("SQLite {}", rusqlite::version())
    }

    fn query(&mut self, sql: &str, limit: Limit) -> Result<Vec<ResultSet>> {
        self.files.learn(sql);
        let ask = Ask::Query {
            sql: sql.to_string(),
            rows: limit.rows as u64,
            bytes: limit.bytes as u64,
        };
        let mut out = Gather::new(limit);
        let ran = self.ask(&ask, &mut out)?;
        Ok(vec![out.finish(ran)])
    }

    fn change(&mut self, sql: &str) -> Result<(u64, Vec<String>)> {
        self.files.learn("");
        let sql = sql.to_string();
        let ran = self.ask(&Ask::Change { sql }, &mut Nothing)?;
        Ok((ran.changed, Vec::new()))
    }

    fn interrupt(&self) -> Interrupt {
        let (stop, turn, cell) = (self.stop.clone(), self.turn.clone(), self.cell.clone());
        Arc::new(move || {
            let now = turn.load(Ordering::SeqCst);
            if now % 2 == 0 {
                return;
            }
            stop.store(true, Ordering::SeqCst);
            let part = Duration::from_millis(200);
            for _ in 0..PATIENCE.as_millis() / part.as_millis() {
                std::thread::sleep(part);
                if turn.load(Ordering::SeqCst) != now {
                    return;
                }
            }
            lock(&cell).kill();
        })
    }

    fn alive(&mut self) -> bool {
        !self.gone
    }

    fn broken(&self) -> bool {
        self.gone
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(self.in_transaction)
    }
}
