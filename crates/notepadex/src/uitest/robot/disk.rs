//! What the program does to files, step by step.
//!
//! This module has functions named `open`, `write`, `rename`, `fsync` and
//! so on, which the test program calls in place of the C library's. They do
//! the same, and besides
//!
//! * end the program at a certain step ([`arm`], for [`super::kill`]);
//! * write down each step ([`record`]), so that [`super::power`] can tell
//!   what a disk may have after a power cut;
//! * fail as those of a broken drive do ([`super::faults`]).
//!
//! What other programs do (git) is not seen, nor is what is written into
//! memory that is mapped to a file.
//!
//! Miri and the ThreadSanitizer have such functions themselves, and with ours
//! they would not see what goes from thread to thread through a pipe. There
//! these are not called, and the robot is not tested.

use super::faults::{self, Step};
use super::power::Op;
use libc::{
    c_char, c_int, c_long, c_uint, c_void, iovec, mode_t, off_t, size_t, ssize_t, AT_FDCWD,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::CStr;
use std::os::fd::IntoRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Steps that are left before the end; 0: nothing is counted.
static LEFT: AtomicI64 = AtomicI64::new(0);
static HOME: OnceLock<String> = OnceLock::new();
thread_local! {
    /// This thread works for the robot now.
    pub static MINE: Cell<bool> = const { Cell::new(false) };
}

/// Ends the program at its `n`th step from now.
pub fn arm(n: u32) {
    let home = super::kill::dir().map(|d| d.join("home").display().to_string());
    HOME.get_or_init(|| home.unwrap_or_default());
    LEFT.store(n.into(), Ordering::SeqCst);
}

/// Counts a step, if it is one on a file of the program. Where to end,
/// when this is the one.
fn count(what: &str, path: impl FnOnce() -> String) -> Option<String> {
    if LEFT.load(Ordering::Relaxed) <= 0 || MINE.with(Cell::get) {
        return None;
    }
    let path = path();
    let name = path.strip_prefix(HOME.get()?.as_str())?;
    (LEFT.fetch_sub(1, Ordering::SeqCst) == 1).then(|| format!("before {what} {name}"))
}

// ----- writing it down -----------------------------------------------------------

struct Record {
    fd: c_int,
    home: String,
    /// The files in the home that were opened: their numbers on the disk.
    inodes: HashSet<u64>,
    /// How many steps there are.
    steps: usize,
}

static RECORDING: AtomicBool = AtomicBool::new(false);
static RECORD: Mutex<Option<Record>> = Mutex::new(None);

/// Writes down every step on a file in `home` from now on, into `log`,
/// which has to be outside of it.
pub fn record(log: &Path, home: &Path) {
    let log = std::fs::File::create(log).expect("the record");
    *lock() = Some(Record {
        fd: log.into_raw_fd(),
        home: home.display().to_string() + "/",
        inodes: HashSet::new(),
        steps: 0,
    });
    RECORDING.store(true, Ordering::SeqCst);
}

/// The test says something at this moment, for [`super::power`].
pub fn say(what: &str) {
    if let Some(r) = &mut *lock() {
        r.add(&Op::Said(what.into()), &[]);
    }
}

fn lock() -> MutexGuard<'static, Option<Record>> {
    RECORD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The record, held while a step is done: the steps are written down in the
/// order in which they were done.
fn recording() -> Option<MutexGuard<'static, Option<Record>>> {
    RECORDING.load(Ordering::Relaxed).then(lock)
}

impl Record {
    fn add(&mut self, op: &Op, bytes: &[u8]) {
        let head = serde_json::to_vec(&(MINE.with(Cell::get), op)).expect("a step");
        let mut all = Vec::with_capacity(head.len() + bytes.len() + 12);
        all.extend((head.len() as u32).to_le_bytes());
        all.extend(head);
        all.extend((bytes.len() as u64).to_le_bytes());
        all.extend(bytes);
        let mut rest = &all[..];
        while !rest.is_empty() {
            // SAFETY: writes from a slice that is there.
            let n = unsafe { libc::syscall(libc::SYS_write, self.fd, rest.as_ptr(), rest.len()) };
            assert!(n > 0, "the record cannot be written");
            rest = &rest[n as usize..];
        }
        self.steps += 1;
    }

    /// The path below the home of one that a function of the C library got.
    fn name(&self, dir: c_int, path: *const c_char) -> Option<String> {
        // SAFETY: the caller gave it to a function that reads it.
        let path = unsafe { name(path) };
        let path = match (path.starts_with('/'), dir) {
            (true, _) => path,
            (false, AT_FDCWD) => std::env::current_dir()
                .ok()?
                .join(path)
                .display()
                .to_string(),
            (false, dir) => format!("{}/{path}", name_of(dir)),
        };
        Some(
            path.strip_prefix(&self.home)?
                .trim_end_matches('/')
                .to_owned(),
        )
    }
}

/// The number and the time of a file that is open, if it is one.
fn stat(fd: c_int) -> Option<(u64, i64)> {
    // SAFETY: `stat` is plain data, and filled in when the call succeeds.
    unsafe {
        let errno = *libc::__errno_location();
        let mut s: libc::stat = std::mem::zeroed();
        let done = libc::fstat(fd, &mut s);
        *libc::__errno_location() = errno;
        let file = done == 0 && s.st_mode & libc::S_IFMT == libc::S_IFREG;
        file.then_some((s.st_ino, s.st_mtime * 1_000_000_000 + s.st_mtime_nsec))
    }
}

/// Does `f`, which is a step on the open file `fd`, and writes it down when
/// `op` makes something of the file's number and time.
fn on_file<T>(
    fd: c_int,
    f: impl FnOnce() -> T,
    op: impl FnOnce(&T, u64, i64) -> Op,
    bytes: impl FnOnce(&T) -> Vec<u8>,
    worked: impl FnOnce(&T) -> bool,
) -> T {
    if !RECORDING.load(Ordering::Relaxed) || stat(fd).is_none() {
        return f();
    }
    let mut record = lock();
    let done = f();
    if let (Some(r), Some((inode, time)), true) = (&mut *record, stat(fd), worked(&done)) {
        if r.inodes.contains(&inode) {
            keep_errno(|| r.add(&op(&done, inode, time), &bytes(&done)));
        }
    }
    done
}

/// Does `f`, which changes the name `path`, and writes `op` of it down.
fn on_name(
    dir: c_int,
    path: *const c_char,
    f: impl FnOnce() -> c_long,
    op: impl FnOnce(&Record, String) -> Option<Op>,
) -> c_int {
    let Some(mut record) = recording() else {
        return f() as c_int;
    };
    let done = f();
    if let (0, Some(r)) = (done, &mut *record) {
        if let Some(op) = r.name(dir, path).and_then(|name| op(r, name)) {
            r.add(&op, &[]);
        }
    }
    done as c_int
}

fn keep_errno(f: impl FnOnce()) {
    // SAFETY: errno of this thread is always there.
    let errno = unsafe { *libc::__errno_location() };
    f();
    unsafe { *libc::__errno_location() = errno };
}

pub unsafe fn name(path: *const c_char) -> String {
    CStr::from_ptr(path).to_string_lossy().into_owned()
}

pub fn name_of(fd: c_int) -> String {
    std::fs::read_link(format!("/proc/self/fd/{fd}"))
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

// ----- the functions of the C library ----------------------------------------------

// SAFETY, of all below: they do what the C library's functions of the same
// names do, with the same arguments. `syscall` sets errno.

unsafe fn opened(dir: c_int, path: *const c_char, flags: c_int, mode: mode_t) -> c_int {
    if super::touch::refused("open", dir, path) {
        return -1;
    }
    let _wait = crate::uitest::waits::on_path("open", path);
    let open =
        || libc::syscall(libc::SYS_openat, dir, path, flags | libc::O_LARGEFILE, mode) as c_int;
    let writes = flags & libc::O_ACCMODE != libc::O_RDONLY || flags & libc::O_CREAT != 0;
    let kind = if writes { Step::Make } else { Step::Open };
    if faults::name(kind, dir, path) {
        return -1;
    }
    if !writes {
        return open();
    }
    let Some(mut record) = recording() else {
        return open();
    };
    let fd = open();
    if let (Some(r), Some((inode, time))) = (&mut *record, stat(fd)) {
        keep_errno(|| match r.name(dir, path) {
            Some(path) => {
                r.inodes.insert(inode);
                let empty = flags & libc::O_TRUNC != 0;
                r.add(
                    &Op::Open {
                        path,
                        inode,
                        empty,
                        time,
                    },
                    &[],
                );
            }
            // a file elsewhere has the number of one that is gone
            None => drop(r.inodes.remove(&inode)),
        });
    }
    fd
}

// (`mode` is one of C's variable arguments, which arrive like others here)
#[allow(unknown_lints, invalid_runtime_symbol_definitions)]
#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn open(path: *const c_char, flags: c_int, mode: mode_t) -> c_int {
    opened(AT_FDCWD, path, flags, mode)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn open64(path: *const c_char, flags: c_int, mode: mode_t) -> c_int {
    opened(AT_FDCWD, path, flags, mode)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn openat(dir: c_int, path: *const c_char, flags: c_int, mode: mode_t) -> c_int {
    opened(dir, path, flags, mode)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn openat64(
    dir: c_int,
    path: *const c_char,
    flags: c_int,
    mode: mode_t,
) -> c_int {
    opened(dir, path, flags, mode)
}

/// The window's thread may wait for a file that is open.
fn waiting_for(what: &'static str, fd: c_int) -> crate::uitest::waits::Waiting {
    crate::uitest::waits::waiting(what, || stat(fd).map(|_| name_of(fd)))
}

/// Writes at the file's own place in it, or at `at`.
unsafe fn written(fd: c_int, bytes: *const c_void, n: size_t, at: Option<off_t>) -> ssize_t {
    let _wait = waiting_for("write", fd);
    let write = |n: size_t| match at {
        Some(at) => libc::syscall(libc::SYS_pwrite64, fd, bytes, n, at) as ssize_t,
        None => libc::syscall(libc::SYS_write, fd, bytes, n) as ssize_t,
    };
    let step = |n| {
        on_file(
            fd,
            || write(n),
            |done, inode, time| {
                let end = || libc::syscall(libc::SYS_lseek, fd, 0, libc::SEEK_CUR) - *done as i64;
                let at = at.unwrap_or_else(end) as u64;
                Op::Write { inode, at, time }
            },
            |done| std::slice::from_raw_parts(bytes.cast::<u8>(), *done as usize).to_vec(),
            |done| *done > 0,
        )
    };
    if faults::file(Step::Write, fd) {
        if faults::first() {
            keep_errno(|| {
                step(n / 2);
            });
        }
        return -1;
    }
    if let Some(at) = count("the second half of writing", || name_of(fd)) {
        step(n / 2);
        super::kill::now(&at);
    }
    step(n)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn write(fd: c_int, bytes: *const c_void, n: size_t) -> ssize_t {
    written(fd, bytes, n, None)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn pwrite(fd: c_int, bytes: *const c_void, n: size_t, at: off_t) -> ssize_t {
    written(fd, bytes, n, Some(at))
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn pwrite64(fd: c_int, bytes: *const c_void, n: size_t, at: off_t) -> ssize_t {
    written(fd, bytes, n, Some(at))
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn writev(fd: c_int, parts: *const iovec, n: c_int) -> ssize_t {
    if !(RECORDING.load(Ordering::Relaxed) || faults::on()) || stat(fd).is_none() {
        return libc::syscall(libc::SYS_writev, fd, parts, n) as ssize_t;
    }
    // (it may write less than it was asked to)
    let parts = std::slice::from_raw_parts(parts, n as usize);
    match parts.iter().find(|p| p.iov_len > 0) {
        Some(first) => written(fd, first.iov_base, first.iov_len, None),
        None => 0,
    }
}

/// Copies through memory, so that the bytes are seen.
#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn copy_file_range(
    from: c_int,
    from_at: *mut off_t,
    to: c_int,
    to_at: *mut off_t,
    n: size_t,
    flags: c_uint,
) -> ssize_t {
    let seen = RECORDING.load(Ordering::Relaxed) || faults::on();
    if !seen || !from_at.is_null() || !to_at.is_null() {
        return libc::syscall(
            libc::SYS_copy_file_range,
            from,
            from_at,
            to,
            to_at,
            n,
            flags,
        ) as ssize_t;
    }
    let mut buffer = vec![0u8; n.min(1 << 20)];
    let read = libc::syscall(libc::SYS_read, from, buffer.as_mut_ptr(), buffer.len()) as ssize_t;
    if read <= 0 {
        return read;
    }
    let mut rest = &buffer[..read as usize];
    while !rest.is_empty() {
        let n = written(to, rest.as_ptr().cast(), rest.len(), None);
        if n < 0 {
            return n;
        }
        rest = &rest[n as usize..];
    }
    read
}

unsafe fn cut(fd: c_int, len: off_t) -> c_int {
    if faults::file(Step::Remove, fd) {
        return -1;
    }
    let cut = || libc::syscall(libc::SYS_ftruncate, fd, len) as c_int;
    let op = |_: &c_int, inode, time| Op::Cut {
        inode,
        len: len as u64,
        time,
    };
    on_file(fd, cut, op, |_| Vec::new(), |done| *done == 0)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn ftruncate(fd: c_int, len: off_t) -> c_int {
    cut(fd, len)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn ftruncate64(fd: c_int, len: off_t) -> c_int {
    cut(fd, len)
}

/// What was there when the call began is on the disk when it returns.
unsafe fn flushed(call: c_long, fd: c_int) -> c_int {
    if let Some(at) = count("flushing", || name_of(fd)) {
        super::kill::now(&at);
    }
    if faults::file(Step::Flush, fd) {
        return -1;
    }
    let _wait = waiting_for("flush", fd);
    let upto = recording().and_then(|r| Some(r.as_ref()?.steps));
    let done = libc::syscall(call, fd) as c_int;
    if let (Some(upto), 0) = (upto, done) {
        if let Some(r) = &mut *lock() {
            let folder = || {
                (name_of(fd) + "/")
                    .strip_prefix(&r.home)
                    .map(|p| p.trim_end_matches('/').to_owned())
            };
            let op = match stat(fd) {
                Some((inode, _)) => r
                    .inodes
                    .contains(&inode)
                    .then_some(Op::Flush { inode, upto }),
                None => folder().map(|path| Op::FlushFolder { path, upto }),
            };
            if let Some(op) = op {
                r.add(&op, &[]);
            }
        }
    }
    done
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn fsync(fd: c_int) -> c_int {
    flushed(libc::SYS_fsync, fd)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn fdatasync(fd: c_int) -> c_int {
    flushed(libc::SYS_fdatasync, fd)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> c_int {
    if let Some(at) = count("rename to", || name(to)) {
        super::kill::now(&at);
    }
    if super::touch::refused("rename", AT_FDCWD, from)
        || super::touch::refused("rename to", AT_FDCWD, to)
        || faults::name(Step::Name, AT_FDCWD, to)
    {
        return -1;
    }
    let _wait = crate::uitest::waits::on_path("rename", from);
    let call = || libc::syscall(libc::SYS_renameat2, AT_FDCWD, from, AT_FDCWD, to, 0);
    on_name(AT_FDCWD, from, call, |r, from| {
        let to = r.name(AT_FDCWD, to)?;
        Some(Op::Rename { from, to })
    })
}

unsafe fn removed(dir: c_int, path: *const c_char, flags: c_int) -> c_int {
    if let Some(at) = count("removing", || name(path)) {
        super::kill::now(&at);
    }
    if super::touch::refused("remove", dir, path) || faults::name(Step::Remove, dir, path) {
        return -1;
    }
    let _wait = crate::uitest::waits::on_path("remove", path);
    let call = || libc::syscall(libc::SYS_unlinkat, dir, path, flags);
    on_name(dir, path, call, |_, path| Some(Op::Remove { path }))
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn unlink(path: *const c_char) -> c_int {
    removed(AT_FDCWD, path, 0)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn unlinkat(dir: c_int, path: *const c_char, flags: c_int) -> c_int {
    removed(dir, path, flags)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn rmdir(path: *const c_char) -> c_int {
    removed(AT_FDCWD, path, libc::AT_REMOVEDIR)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn mkdir(path: *const c_char, mode: mode_t) -> c_int {
    if super::touch::refused("mkdir", AT_FDCWD, path) || faults::name(Step::Name, AT_FDCWD, path) {
        return -1;
    }
    let _wait = crate::uitest::waits::on_path("mkdir", path);
    let call = || libc::syscall(libc::SYS_mkdirat, AT_FDCWD, path, mode);
    on_name(AT_FDCWD, path, call, |_, path| Some(Op::Folder { path }))
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn link(from: *const c_char, to: *const c_char) -> c_int {
    linkat(AT_FDCWD, from, AT_FDCWD, to, 0)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn linkat(
    from_dir: c_int,
    from: *const c_char,
    to_dir: c_int,
    to: *const c_char,
    flags: c_int,
) -> c_int {
    let call = || libc::syscall(libc::SYS_linkat, from_dir, from, to_dir, to, flags);
    on_name(from_dir, from, call, |r, from| {
        let to = r.name(to_dir, to)?;
        Some(Op::Link { from, to })
    })
}
