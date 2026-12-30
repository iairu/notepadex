//! SQLite files are read in a process of their own that has no files, no
//! network and no programs (nex-cell): a database can come from anywhere,
//! SQLite is C, and a file made to take over its reader should get nothing
//! but itself.
//!
//! SQLite asks its operating system for files through a small table of
//! functions, its VFS. In the process that table ([`inside`]) asks NotepadEX
//! over the pipe, which does what is asked with SQLite's own functions for
//! this system ([`files`]). So the files, their locks and their journals are
//! what they always were, also for other programs that use the database at
//! the same time. NotepadEX itself never looks at what is in them.
//!
//! It gives the process only the files that belong to the database that was
//! opened, and those that a statement of the user names (`ATTACH`, `VACUUM
//! INTO`).
//!
//! The two take turns: NotepadEX asks something ([`Ask`]), and until the
//! process is [`Say::Done`] it is the one that asks.

mod files;
mod inside;
mod link;
#[cfg(test)]
mod tests;

pub use inside::{run_if_asked, serve};
pub(crate) use link::{is_wanted, Apart};
pub use link::{refused, start_with, without_protection};

use crate::{Column, Error, Value};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::sync::atomic::{fence, AtomicU32, Ordering};

/// The longest message and the most bytes that are taken from the other end.
const MOST: u64 = 4 << 30;

/// What NotepadEX asks.
#[derive(Debug, Serialize, Deserialize)]
enum Ask {
    Open { path: String, read_only: bool },
    Query { sql: String, rows: u64, bytes: u64 },
    Change { sql: String },
}

/// What the process says.
#[derive(Debug, Serialize, Deserialize)]
enum Say {
    /// Waits for a [`Told`].
    Io(Io),
    /// Whether it is to stop. Waits for a [`Told`] too.
    Tick,
    Columns(Vec<Column>),
    Rows(Vec<Vec<Value>>),
    Done(Result<Ran, Failed>),
}

/// How a statement did not go.
#[derive(Debug, Serialize, Deserialize)]
struct Failed {
    error: Error,
    /// Whether a transaction is open now.
    in_transaction: bool,
}

/// How a statement went.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
pub struct Ran {
    /// There are more rows than were wanted.
    pub more: bool,
    /// Rows inserted, updated or deleted.
    pub changed: u64,
    /// Whether a transaction is open now.
    pub in_transaction: bool,
}

/// What SQLite wants of a file: the functions of `sqlite3_vfs` and
/// `sqlite3_io_methods`.
#[derive(Debug, Serialize, Deserialize)]
enum Io {
    FullPath(String),
    /// Without a name: a temporary file.
    Open(Option<String>, i32),
    Delete(String, bool),
    Access(String, i32),
    Random(u32),
    Close(u32),
    /// Reads `len` bytes, and up to `ahead` more if the file has them.
    Read {
        file: u32,
        at: i64,
        len: u32,
        ahead: u32,
    },
    Write(u32, i64),
    Truncate(u32, i64),
    Sync(u32, i32),
    Size(u32),
    Lock(u32, i32),
    Unlock(u32, i32),
    Reserved(u32),
    HasMoved(u32),
    SizeHint(u32, i64),
    /// The shared memory of a database with a write-ahead log. With
    /// `ShmLock` and `ShmBarrier` come the words that were changed.
    ShmMap {
        file: u32,
        region: u32,
        extend: bool,
    },
    ShmLock {
        file: u32,
        first: i32,
        count: i32,
        flags: i32,
    },
    ShmBarrier(u32),
    ShmUnmap(u32, bool),
}

/// The answer to an [`Io`] or a [`Say::Tick`].
#[derive(Debug, Default, Serialize, Deserialize)]
struct Told {
    /// SQLite's code: 0 when all went well.
    code: i32,
    /// The user wants the statement stopped.
    stop: bool,
    /// What was asked for, up to three numbers.
    value: [i64; 3],
}

// ----- frames ------------------------------------------------------------------

/// Two numbers (how long the message is, how long the bytes after it are),
/// the message (postcard), the bytes. In one piece: each write wakes the
/// other end.
fn write_frame(to: &mut impl Write, message: &impl Serialize, bytes: &[u8]) -> io::Result<()> {
    let message = postcard::to_stdvec(message).map_err(io::Error::other)?;
    let mut all = Vec::with_capacity(16 + message.len() + bytes.len());
    all.extend((message.len() as u64).to_le_bytes());
    all.extend((bytes.len() as u64).to_le_bytes());
    all.extend(message);
    all.extend(bytes);
    to.write_all(&all)?;
    to.flush()
}

fn read_frame<T: for<'a> Deserialize<'a>>(from: &mut impl Read) -> io::Result<(T, Vec<u8>)> {
    let mut head = [0; 16];
    from.read_exact(&mut head)?;
    let [message, bytes] = [0, 8].map(|i| u64::from_le_bytes(head[i..i + 8].try_into().unwrap()));
    if message > MOST || bytes > MOST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // (the memory is taken as the bytes come, not as they are announced)
    let mut take = |n: u64| {
        let mut out = Vec::with_capacity(n.min(1 << 16) as usize);
        match from.by_ref().take(n).read_to_end(&mut out)? as u64 {
            got if got == n => Ok(out),
            _ => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
        }
    };
    let message = take(message)?;
    let bytes = take(bytes)?;
    let message = postcard::from_bytes(&message).map_err(io::Error::other)?;
    Ok((message, bytes))
}

// ----- shared memory -----------------------------------------------------------

/// Bytes and words of one region of the shared memory, as SQLite maps it.
const REGION: usize = 32 << 10;
const WORDS: usize = REGION / 4;

/// A region of the shared memory, in either process, and what the other one
/// knows of it.
///
/// The memory itself is shared by the programs that have the database open,
/// NotepadEX among them. The process has a copy. SQLite reads and writes the
/// memory without locks, but counts on no order of that except across a lock
/// or a barrier (`xShmLock`, `xShmBarrier`), as processors promise none. So
/// it is enough to bring the copy up to date there: what the process changed
/// goes into the memory before, what others changed comes back after.
struct Region {
    live: *const AtomicU32,
    known: Box<[u32]>,
}

impl Region {
    /// # Safety
    /// `live` has to stay valid for [`WORDS`] words.
    unsafe fn new(live: *const AtomicU32) -> Region {
        Region {
            live,
            known: vec![0; WORDS].into(),
        }
    }

    fn word(&self, i: usize) -> &AtomicU32 {
        debug_assert!(i < WORDS);
        // SAFETY: see `new`; a word is only used as an atomic here.
        unsafe { &*self.live.add(i) }
    }
}

/// The words that the other end does not know yet: runs of them, each after
/// its region, its start and its length.
fn changes(regions: &mut [Region]) -> Vec<u8> {
    fence(Ordering::SeqCst);
    let mut out = Vec::new();
    for (n, r) in regions.iter_mut().enumerate() {
        let mut i = 0;
        while i < WORDS {
            if r.word(i).load(Ordering::Acquire) == r.known[i] {
                i += 1;
                continue;
            }
            let start = i;
            let mut run = Vec::new();
            while i < WORDS {
                let now = r.word(i).load(Ordering::Acquire);
                if now == r.known[i] {
                    break;
                }
                r.known[i] = now;
                run.extend(now.to_le_bytes());
                i += 1;
            }
            for number in [n, start, i - start] {
                out.extend((number as u32).to_le_bytes());
            }
            out.extend(run);
        }
    }
    out
}

/// Takes over what [`changes`] gave at the other end. `None` when that makes
/// no sense.
fn take_over(regions: &mut [Region], changes: &[u8]) -> Option<()> {
    let (words, rest) = changes.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    let mut words = words.iter().map(|w| u32::from_le_bytes(*w));
    while let Some(n) = words.next() {
        let region = regions.get_mut(n as usize)?;
        let start = words.next()? as usize;
        let count = words.next()? as usize;
        let end = start.checked_add(count).filter(|end| *end <= WORDS)?;
        for i in start..end {
            let now = words.next()?;
            region.known[i] = now;
            region.word(i).store(now, Ordering::Release);
        }
    }
    fence(Ordering::SeqCst);
    Some(())
}
