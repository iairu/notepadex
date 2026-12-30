//! The process that reads: SQLite, with a VFS that asks NotepadEX for files.

use super::{
    changes, read_frame, take_over, write_frame, Ask, Failed, Io, Ran, Region, Say, Told, WORDS,
};
use crate::sqlite::{Out, Sqlite};
use crate::{Column, Error, Value};
use rusqlite::ffi::{self, sqlite3_file, sqlite3_filename, sqlite3_io_methods, sqlite3_vfs};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::fs::File as Pipe;
use std::io;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant, SystemTime};

pub(super) const ARGUMENT: &str = "--read-database";
/// The most memory it may have: a result alone can be half a gigabyte.
pub(super) const MEMORY: u64 = 8 << 30;
const VFS: &CStr = c"notepadex";
/// How often NotepadEX is asked whether to stop, when nothing else is.
const TICK: Duration = Duration::from_millis(50);
/// Rows are handed over when they are about this large together (bytes).
const BATCH: usize = 256 << 10;

/// Shuts this process in and reads a database, when it was started for that.
/// First of all in `main`: nothing else may have begun.
pub fn run_if_asked() -> Option<i32> {
    (std::env::args_os().nth(1)? == ARGUMENT).then(serve)
}

/// The same, whatever the arguments are.
pub fn serve() -> i32 {
    // what SQLite looks up once: nothing can be looked up later
    // SAFETY: nothing else runs yet.
    unsafe {
        ffi::sqlite3_initialize();
        time_zone();
        register();
    }
    if nex_cell::shut(MEMORY).is_err() {
        return 1;
    }
    let mut db = None;
    // ends with NotepadEX
    while let Ok((ask, _)) = LINK.with_borrow_mut(|l| read_frame::<Ask>(&mut l.from)) {
        STOP.set(false);
        let done = match (ask, &mut db) {
            (Ask::Open { path, read_only }, _) => {
                Sqlite::open_at(&path, read_only, Some(VFS)).map(|new| {
                    // SAFETY: the connection lives on, and `tick` needs nothing.
                    unsafe {
                        let raw = new.conn.handle();
                        ffi::sqlite3_progress_handler(raw, 4000, Some(tick), std::ptr::null_mut());
                    }
                    db = Some(new);
                    Ran::default()
                })
            }
            (Ask::Query { sql, rows, bytes }, Some(db)) => {
                let mut out = Batches::default();
                let ran = db.run(&sql, rows as usize, bytes as usize, &mut out);
                out.send();
                ran
            }
            (Ask::Change { sql }, Some(db)) => db.change_rows(&sql),
            _ => Err(Error::new("The database is not open.")),
        };
        let in_transaction = db.as_ref().is_some_and(|db| !db.conn.is_autocommit());
        let done = match done {
            Ok(ran) => Ok(Ran {
                in_transaction,
                ..ran
            }),
            Err(error) => Err(Failed {
                error,
                in_transaction,
            }),
        };
        say(&Say::Done(done), &[]);
    }
    0
}

// ----- the pipe ----------------------------------------------------------------

struct Link {
    from: io::BufReader<Pipe>,
    to: Pipe,
}

thread_local! {
    /// (all of this happens on one thread)
    static LINK: RefCell<Link> = RefCell::new(link());
    static STOP: Cell<bool> = const { Cell::new(false) };
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The standard input and output, without what Rust's own do about lines.
fn link() -> Link {
    #[cfg(unix)]
    let [from, to] = {
        use std::os::fd::FromRawFd;
        // SAFETY: they are open until the process ends, and nobody else
        // uses them after `shut`.
        [0, 1].map(|n| unsafe { Pipe::from_raw_fd(n) })
    };
    #[cfg(windows)]
    let [from, to] = {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        // SAFETY: as above.
        [io::stdin().as_raw_handle(), io::stdout().as_raw_handle()]
            .map(|h| unsafe { Pipe::from_raw_handle(h) })
    };
    Link {
        from: io::BufReader::with_capacity(64 << 10, from),
        to,
    }
}

fn say(what: &Say, bytes: &[u8]) {
    if LINK
        .with_borrow_mut(|l| write_frame(&mut l.to, what, bytes))
        .is_err()
    {
        std::process::exit(1);
    }
}

/// Says something that is answered.
fn ask(what: Say, bytes: &[u8]) -> (Told, Vec<u8>) {
    say(&what, bytes);
    let Ok((told, bytes)) = LINK.with_borrow_mut(|l| read_frame::<Told>(&mut l.from)) else {
        std::process::exit(1);
    };
    LAST.set(Some(Instant::now()));
    if told.stop {
        STOP.set(true);
    }
    (told, bytes)
}

fn io(what: Io) -> (Told, Vec<u8>) {
    ask(Say::Io(what), &[])
}

/// SQLite calls this every few thousand steps of a statement.
unsafe extern "C" fn tick(_: *mut c_void) -> c_int {
    if !STOP.get() && LAST.get().is_none_or(|l| l.elapsed() >= TICK) {
        ask(Say::Tick, &[]);
    }
    STOP.get().into()
}

#[derive(Default)]
struct Batches {
    rows: Vec<Vec<Value>>,
    size: usize,
}

impl Batches {
    fn send(&mut self) {
        if !self.rows.is_empty() {
            say(&Say::Rows(std::mem::take(&mut self.rows)), &[]);
            self.size = 0;
        }
    }
}

impl Out for Batches {
    fn columns(&mut self, columns: Vec<Column>) {
        say(&Say::Columns(columns), &[]);
    }

    fn row(&mut self, row: Vec<Value>, size: usize) {
        self.rows.push(row);
        self.size += size;
        if self.size >= BATCH {
            self.send();
        }
    }
}

/// Has the C library read the time zone, for `datetime(..., 'localtime')`.
unsafe fn time_zone() {
    #[cfg(unix)]
    {
        extern "C" {
            fn tzset();
        }
        // SAFETY: no other thread changes the variables.
        unsafe { tzset() };
        // (macOS looks it up with the first time that is asked for)
        let _ = rusqlite::Connection::open_in_memory()
            .and_then(|c| c.query_row("SELECT datetime(0, 'localtime')", [], |_| Ok(())));
    }
}

// ----- the VFS -----------------------------------------------------------------

/// What SQLite calls a file.
#[repr(C)]
struct File {
    base: sqlite3_file,
    data: *mut Data,
}

struct Data {
    file: u32,
    sector: c_int,
    device: c_int,
    /// What was read ahead: where it begins, and the bytes. Others may write
    /// to the file only while this process has no lock on it, so it holds
    /// until a lock changes.
    ahead: Option<(i64, Vec<u8>)>,
    /// Where the last read ended, and how much is read ahead when the next
    /// one goes on from there.
    end: i64,
    step: u32,
    shared: Vec<Region>,
}

impl Data {
    /// The bytes from `at` on, when they were read ahead.
    fn known(&self, at: i64, len: usize) -> Option<&[u8]> {
        let (start, bytes) = self.ahead.as_ref()?;
        let from = usize::try_from(at.checked_sub(*start)?).ok()?;
        bytes.get(from..from.checked_add(len)?)
    }

    /// Has what was read ahead stay as the file is when `bytes` are written.
    fn written(&mut self, at: i64, bytes: &[u8]) {
        let Some((start, ahead)) = &mut self.ahead else {
            return;
        };
        let end = *start + ahead.len() as i64;
        if at >= end || at + bytes.len() as i64 <= *start {
            return;
        }
        let from = usize::try_from(at - *start).ok();
        match from.and_then(|from| ahead.get_mut(from..from + bytes.len())) {
            Some(old) => old.copy_from_slice(bytes),
            None => self.ahead = None,
        }
    }

    /// Takes the changes others made to the shared memory.
    fn catch_up(&mut self, bytes: &[u8]) {
        if take_over(&mut self.shared, bytes).is_none() {
            std::process::exit(1);
        }
    }
}

fn free(r: Region) {
    // SAFETY: made in `shm_map` from such a box, and freed once.
    drop(unsafe { Box::from_raw(r.live.cast_mut().cast::<[AtomicU32; WORDS]>()) });
}

/// # Safety
/// `f` is a file that `open` has opened, and no other `Data` of it is in use.
unsafe fn data<'a>(f: *mut sqlite3_file) -> &'a mut Data {
    unsafe { &mut *(*f.cast::<File>()).data }
}

/// # Safety
/// `name` is a C string.
unsafe fn text(name: *const c_char) -> Option<String> {
    let name = unsafe { CStr::from_ptr(name) };
    name.to_str().ok().map(String::from)
}

// SAFETY of all functions below: SQLite calls them as its documentation of
// `sqlite3_vfs` and `sqlite3_io_methods` says, on one thread.

unsafe extern "C" fn open(
    _: *mut sqlite3_vfs,
    name: sqlite3_filename,
    file: *mut sqlite3_file,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    unsafe {
        (*file).pMethods = std::ptr::null();
        let name = match name.is_null() {
            true => None,
            false => match text(name) {
                Some(name) => Some(name),
                None => return ffi::SQLITE_CANTOPEN,
            },
        };
        let (told, _) = io(Io::Open(name, flags));
        if told.code != ffi::SQLITE_OK {
            return told.code;
        }
        let [id, how, sizes] = told.value;
        if !out.is_null() {
            *out = (how >> 1) as c_int;
        }
        (*file.cast::<File>()).data = Box::into_raw(Box::new(Data {
            file: id as u32,
            sector: (sizes >> 32) as c_int,
            device: sizes as c_int,
            ahead: None,
            end: -1,
            step: 0,
            shared: Vec::new(),
        }));
        (*file).pMethods = if how & 1 != 0 { &SHARED } else { &PLAIN };
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn close(f: *mut sqlite3_file) -> c_int {
    unsafe {
        let mut data = Box::from_raw((*f.cast::<File>()).data);
        data.shared.drain(..).for_each(free);
        (*f).pMethods = std::ptr::null();
        io(Io::Close(data.file)).0.code
    }
}

unsafe extern "C" fn read(f: *mut sqlite3_file, to: *mut c_void, n: c_int, at: i64) -> c_int {
    const FIRST: u32 = 64 << 10;
    const MOST: u32 = 1 << 20;
    let d = unsafe { data(f) };
    let len = n as usize;
    // SAFETY: SQLite has room for `n` bytes there.
    let to = unsafe { std::slice::from_raw_parts_mut(to.cast::<u8>(), len) };
    let goes_on = d.end == at;
    d.end = at + i64::from(n);
    if let Some(known) = d.known(at, len) {
        to.copy_from_slice(known);
        return ffi::SQLITE_OK;
    }
    // one page after the other: a whole table, most likely
    d.step = match goes_on {
        true => (d.step * 2).clamp(FIRST, MOST),
        false => 0,
    };
    let (told, bytes) = io(Io::Read {
        file: d.file,
        at,
        len: n as u32,
        ahead: d.step,
    });
    match bytes.get(..len) {
        Some(first) => to.copy_from_slice(first),
        None => {
            to.fill(0);
            return if told.code == 0 {
                ffi::SQLITE_IOERR_READ
            } else {
                told.code
            };
        }
    }
    if told.code == ffi::SQLITE_OK && bytes.len() > len {
        d.ahead = Some((at, bytes));
    }
    told.code
}

unsafe extern "C" fn write(f: *mut sqlite3_file, from: *const c_void, n: c_int, at: i64) -> c_int {
    let d = unsafe { data(f) };
    // SAFETY: SQLite has `n` bytes there.
    let bytes = unsafe { std::slice::from_raw_parts(from.cast::<u8>(), n as usize) };
    d.written(at, bytes);
    ask(Say::Io(Io::Write(d.file, at)), bytes).0.code
}

unsafe extern "C" fn truncate(f: *mut sqlite3_file, size: i64) -> c_int {
    let d = unsafe { data(f) };
    d.ahead = None;
    io(Io::Truncate(d.file, size)).0.code
}

unsafe extern "C" fn sync(f: *mut sqlite3_file, flags: c_int) -> c_int {
    let d = unsafe { data(f) };
    io(Io::Sync(d.file, flags)).0.code
}

unsafe extern "C" fn size(f: *mut sqlite3_file, out: *mut i64) -> c_int {
    let d = unsafe { data(f) };
    let told = io(Io::Size(d.file)).0;
    unsafe { *out = told.value[0] };
    told.code
}

unsafe extern "C" fn lock(f: *mut sqlite3_file, level: c_int) -> c_int {
    let d = unsafe { data(f) };
    d.ahead = None;
    io(Io::Lock(d.file, level)).0.code
}

unsafe extern "C" fn unlock(f: *mut sqlite3_file, level: c_int) -> c_int {
    let d = unsafe { data(f) };
    d.ahead = None;
    io(Io::Unlock(d.file, level)).0.code
}

unsafe extern "C" fn reserved(f: *mut sqlite3_file, out: *mut c_int) -> c_int {
    let d = unsafe { data(f) };
    let told = io(Io::Reserved(d.file)).0;
    unsafe { *out = told.value[0] as c_int };
    told.code
}

unsafe extern "C" fn control(f: *mut sqlite3_file, op: c_int, arg: *mut c_void) -> c_int {
    let d = unsafe { data(f) };
    match op {
        ffi::SQLITE_FCNTL_HAS_MOVED => {
            let told = io(Io::HasMoved(d.file)).0;
            // SAFETY: it is an `int` with this operation.
            unsafe { *arg.cast::<c_int>() = told.value[0] as c_int };
            told.code
        }
        ffi::SQLITE_FCNTL_SIZE_HINT => {
            // SAFETY: and here a 64-bit integer.
            io(Io::SizeHint(d.file, unsafe { *arg.cast::<i64>() }))
                .0
                .code
        }
        _ => ffi::SQLITE_NOTFOUND,
    }
}

unsafe extern "C" fn sector(f: *mut sqlite3_file) -> c_int {
    unsafe { data(f) }.sector
}

unsafe extern "C" fn device(f: *mut sqlite3_file) -> c_int {
    unsafe { data(f) }.device
}

unsafe extern "C" fn shm_map(
    f: *mut sqlite3_file,
    region: c_int,
    size: c_int,
    extend: c_int,
    out: *mut *mut c_void,
) -> c_int {
    let d = unsafe { data(f) };
    unsafe { *out = std::ptr::null_mut() };
    if size as usize != WORDS * 4 || region as usize > d.shared.len() {
        return ffi::SQLITE_IOERR_SHMMAP;
    }
    if let Some(r) = d.shared.get(region as usize) {
        unsafe { *out = r.live.cast_mut().cast() };
        return ffi::SQLITE_OK;
    }
    let (told, bytes) = io(Io::ShmMap {
        file: d.file,
        region: region as u32,
        extend: extend != 0,
    });
    if told.value[0] != 0 {
        let memory: Box<[AtomicU32; WORDS]> = Box::new([const { AtomicU32::new(0) }; WORDS]);
        let live: *const AtomicU32 = Box::into_raw(memory).cast();
        // SAFETY: it stays until `free`.
        d.shared.push(unsafe { Region::new(live) });
        d.catch_up(&bytes);
        unsafe { *out = live.cast_mut().cast() };
    }
    told.code
}

unsafe extern "C" fn shm_lock(f: *mut sqlite3_file, first: c_int, n: c_int, flags: c_int) -> c_int {
    let d = unsafe { data(f) };
    d.ahead = None;
    let what = Io::ShmLock {
        file: d.file,
        first,
        count: n,
        flags,
    };
    let (told, bytes) = ask(Say::Io(what), &changes(&mut d.shared));
    d.catch_up(&bytes);
    told.code
}

unsafe extern "C" fn shm_barrier(f: *mut sqlite3_file) {
    let d = unsafe { data(f) };
    d.ahead = None;
    let (_, bytes) = ask(Say::Io(Io::ShmBarrier(d.file)), &changes(&mut d.shared));
    d.catch_up(&bytes);
}

unsafe extern "C" fn shm_unmap(f: *mut sqlite3_file, delete: c_int) -> c_int {
    let d = unsafe { data(f) };
    let what = Io::ShmUnmap(d.file, delete != 0);
    let (told, _) = ask(Say::Io(what), &changes(&mut d.shared));
    d.shared.drain(..).for_each(free);
    told.code
}

const PLAIN_METHODS: sqlite3_io_methods = sqlite3_io_methods {
    iVersion: 1,
    xClose: Some(close),
    xRead: Some(read),
    xWrite: Some(write),
    xTruncate: Some(truncate),
    xSync: Some(sync),
    xFileSize: Some(size),
    xLock: Some(lock),
    xUnlock: Some(unlock),
    xCheckReservedLock: Some(reserved),
    xFileControl: Some(control),
    xSectorSize: Some(sector),
    xDeviceCharacteristics: Some(device),
    xShmMap: None,
    xShmLock: None,
    xShmBarrier: None,
    xShmUnmap: None,
    xFetch: None,
    xUnfetch: None,
};
static PLAIN: sqlite3_io_methods = PLAIN_METHODS;
/// Of a file that can have shared memory.
static SHARED: sqlite3_io_methods = sqlite3_io_methods {
    iVersion: 2,
    xShmMap: Some(shm_map),
    xShmLock: Some(shm_lock),
    xShmBarrier: Some(shm_barrier),
    xShmUnmap: Some(shm_unmap),
    ..PLAIN_METHODS
};

unsafe extern "C" fn delete(_: *mut sqlite3_vfs, name: *const c_char, sync: c_int) -> c_int {
    match unsafe { text(name) } {
        Some(name) => io(Io::Delete(name, sync != 0)).0.code,
        None => ffi::SQLITE_IOERR_DELETE,
    }
}

unsafe extern "C" fn access(
    _: *mut sqlite3_vfs,
    name: *const c_char,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    let told = match unsafe { text(name) } {
        Some(name) => io(Io::Access(name, flags)).0,
        None => Told::default(),
    };
    unsafe { *out = told.value[0] as c_int };
    told.code
}

unsafe extern "C" fn full_path(
    _: *mut sqlite3_vfs,
    name: *const c_char,
    n: c_int,
    out: *mut c_char,
) -> c_int {
    let Some(name) = (unsafe { text(name) }) else {
        return ffi::SQLITE_CANTOPEN;
    };
    let (told, full) = io(Io::FullPath(name));
    if full.len() >= n as usize {
        return ffi::SQLITE_CANTOPEN;
    }
    // SAFETY: there is room for `n` bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(full.as_ptr(), out.cast(), full.len());
        *out.add(full.len()) = 0;
    }
    told.code
}

unsafe extern "C" fn random(_: *mut sqlite3_vfs, n: c_int, out: *mut c_char) -> c_int {
    let (_, bytes) = io(Io::Random(n as u32));
    let len = bytes.len().min(n as usize);
    // SAFETY: there is room for `n` bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), len) };
    len as c_int
}

unsafe extern "C" fn sleep(_: *mut sqlite3_vfs, micros: c_int) -> c_int {
    std::thread::sleep(Duration::from_micros(micros.max(0) as u64));
    micros
}

/// Milliseconds since noon on 24 November 4714 BC.
unsafe extern "C" fn now(_: *mut sqlite3_vfs, out: *mut i64) -> c_int {
    const EPOCH: i64 = 24_405_875 * 8_640_000;
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    unsafe { *out = EPOCH + since.map_or(0, |d| d.as_millis() as i64) };
    ffi::SQLITE_OK
}

unsafe extern "C" fn days(vfs: *mut sqlite3_vfs, out: *mut f64) -> c_int {
    let mut millis = 0;
    unsafe {
        now(vfs, &raw mut millis);
        *out = millis as f64 / 86_400_000.0;
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn last_error(_: *mut sqlite3_vfs, _: c_int, _: *mut c_char) -> c_int {
    0
}

unsafe extern "C" fn no_library(_: *mut sqlite3_vfs, _: *const c_char) -> *mut c_void {
    std::ptr::null_mut()
}

unsafe extern "C" fn library_error(_: *mut sqlite3_vfs, n: c_int, out: *mut c_char) {
    if n > 0 {
        unsafe { *out = 0 };
    }
}

unsafe extern "C" fn close_library(_: *mut sqlite3_vfs, _: *mut c_void) {}

unsafe fn register() {
    // SAFETY: all zeros are no name, no functions and the version 0.
    let mut vfs: sqlite3_vfs = unsafe { std::mem::zeroed() };
    vfs.iVersion = 2;
    vfs.szOsFile = size_of::<File>() as c_int;
    vfs.mxPathname = 4096;
    vfs.zName = VFS.as_ptr();
    vfs.xOpen = Some(open);
    vfs.xDelete = Some(delete);
    vfs.xAccess = Some(access);
    vfs.xFullPathname = Some(full_path);
    vfs.xDlOpen = Some(no_library);
    vfs.xDlError = Some(library_error);
    vfs.xDlClose = Some(close_library);
    vfs.xRandomness = Some(random);
    vfs.xSleep = Some(sleep);
    vfs.xCurrentTime = Some(days);
    vfs.xGetLastError = Some(last_error);
    vfs.xCurrentTimeInt64 = Some(now);
    // the default one, also for what has no name; SQLite keeps it for good
    unsafe { ffi::sqlite3_vfs_register(Box::into_raw(Box::new(vfs)), 1) };
}
