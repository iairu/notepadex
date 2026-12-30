//! A drive that fails while the program uses it.
//!
//! [`super::disk`] and [`super::touch`] have functions of the C library that
//! the test program calls in place of the library's own. For files below the
//! folder of [`begin`] they fail from a certain step on, for one step, for
//! some or until [`end`], with the error a real drive gives. The first
//! `write` that fails has written half of its bytes, as on a real drive.

use libc::{c_char, c_int, AT_FDCWD};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// What is wrong with the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// A bad cable, a bad sector.
    Broken,
    /// It was pulled out: no name is there any more, and files that are
    /// open cannot be used.
    Gone,
    Full,
    /// Linux does that to a drive with errors.
    ReadOnly,
    /// The system has no memory left for it.
    NoMemory,
}

pub const ALL: [What; 5] = [
    What::Broken,
    What::Gone,
    What::Full,
    What::ReadOnly,
    What::NoMemory,
];

/// What the program asks of the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Opens a file to read it, or lists a folder.
    Open,
    /// Opens a file to write it, or makes it.
    Make,
    Look,
    Write,
    Flush,
    /// Renames, makes a folder, a link.
    Name,
    /// Removes, or cuts a file.
    Remove,
}

impl What {
    fn error(self, step: Step, by_name: bool) -> Option<c_int> {
        use Step::*;
        let writes = !matches!(step, Open | Look);
        match self {
            What::Broken => Some(libc::EIO),
            What::Gone if by_name => Some(libc::ENOENT),
            What::Gone => Some(libc::EIO),
            What::Full => matches!(step, Make | Write | Flush | Name).then_some(libc::ENOSPC),
            What::ReadOnly => writes.then_some(libc::EROFS),
            What::NoMemory => Some(libc::ENOMEM),
        }
    }
}

struct State {
    dir: String,
    what: What,
    /// Steps that go well before.
    left: u32,
    /// Steps that fail.
    long: u32,
    failed: Vec<String>,
}

static ON: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<State>> = Mutex::new(None);

/// After `left` more steps on files in `dir`, `long` of them fail.
pub fn begin(dir: &Path, what: What, left: u32, long: u32) {
    *STATE.lock().unwrap() = Some(State {
        dir: dir.display().to_string(),
        what,
        left,
        long,
        failed: Vec::new(),
    });
    ON.store(true, Ordering::SeqCst);
}

/// The drive is well again: what failed.
pub fn end() -> Vec<String> {
    ON.store(false, Ordering::SeqCst);
    let state = STATE.lock().unwrap().take();
    state.map(|s| s.failed).unwrap_or_default()
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Whether this step fails, with errno set. `path` gives none for a file
/// that has no name.
fn fails(step: Step, by_name: bool, path: impl FnOnce() -> String) -> bool {
    if !on() {
        return false;
    }
    // SAFETY: errno of this thread is always there.
    let errno = unsafe { *libc::__errno_location() };
    let path = path();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let error = state.as_mut().and_then(|s| {
        if !Path::new(&path).starts_with(&s.dir) {
            return None;
        }
        let error = s.what.error(step, by_name)?;
        if s.left > 0 {
            s.left -= 1;
            return None;
        }
        if s.long == 0 {
            return None;
        }
        s.long -= 1;
        // (one that is gone for good is asked very often)
        if s.failed.len() < 100 {
            s.failed.push(format!("{step:?} {path}"));
        }
        Some(error)
    });
    // SAFETY: as above.
    unsafe { *libc::__errno_location() = error.unwrap_or(errno) };
    error.is_some()
}

/// A step on the name `path`, seen from the open folder `dir`.
pub fn name(step: Step, dir: c_int, path: *const c_char) -> bool {
    if !on() || path.is_null() {
        return false;
    }
    fails(step, true, || {
        // SAFETY: the caller gave it to a function that reads it.
        let path = unsafe { super::disk::name(path) };
        match (path.starts_with('/'), dir) {
            (true, _) => path,
            (false, AT_FDCWD) => std::env::current_dir()
                .map(|d| d.join(path).display().to_string())
                .unwrap_or_default(),
            (false, dir) => format!("{}/{path}", super::disk::name_of(dir)),
        }
    })
}

/// A step on the open file `fd`.
pub fn file(step: Step, fd: c_int) -> bool {
    fails(step, false, || super::disk::name_of(fd))
}

/// Whether the write that failed was the first step to fail: half of it got
/// to the drive.
pub fn first() -> bool {
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.as_ref().is_some_and(|s| s.failed.len() == 1)
}
