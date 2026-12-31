//! Finds out where the window's thread itself asks a drive for something.
//!
//! As [`super::disk`], this module has functions of the C library that the
//! test program calls in place of the library's own. While a folder stands
//! for a drive that does not answer (`opening::tests::set_slow`), the
//! window's thread gets an error for anything there at once, where it would
//! stand still for minutes with a real one, and the place in the code is
//! written down.
//!
//! A disk of this computer can be slow too, for seconds, when another program
//! or a virus scanner keeps it busy. So nothing the window does by itself, in
//! every frame or from time to time, may wait for any file. [`watch_all`]
//! writes that down as well, and lets it happen. The same goes for long work
//! that needs no disk: a function that must not run on the window's thread
//! says so with `nex_core::window::slow_work`.

use super::faults::{self, Step};
use libc::{c_char, c_int, c_uint, c_void, size_t, ssize_t, AT_FDCWD};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Mutex;

thread_local! {
    /// The thread of the window, while it is watched.
    static WATCHED: Cell<bool> = const { Cell::new(false) };
    /// Every file counts, not only those of the drive.
    static ALL: Cell<bool> = const { Cell::new(false) };
}

static TOUCHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What was done so far, and how often: finding the place takes a while.
static DONE: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());
const TRACED: u32 = 3;

/// Watches this thread, or no longer does.
pub fn watch(on: bool) {
    WATCHED.with(|w| w.set(on));
}

/// Writes down whatever this thread asks any disk, or no longer does.
pub fn watch_all(on: bool) {
    nex_core::window::listener(works);
    ALL.with(|a| a.set(on));
    watch(on);
}

/// Called by `nex_core::window::slow_work`: this thread does long work now.
fn works(what: &str) {
    if WATCHED.try_with(Cell::get).unwrap_or(false) && ALL.with(Cell::get) {
        watch(false);
        note(format!("work {what}"));
        watch(true);
    }
}

/// Writes down what was done, the first times with its place.
fn note(done: String) {
    let often = {
        let mut all = DONE.lock().unwrap();
        let n = all.entry(done.clone()).or_default();
        *n += 1;
        *n
    };
    if often <= TRACED {
        (TOUCHED.lock().unwrap()).push(format!("{done}: {}", place()));
    }
}

/// Files that the system keeps in memory.
fn in_memory(path: &Path) -> bool {
    ["/proc", "/sys", "/dev"]
        .iter()
        .any(|d| path.starts_with(d))
}

/// What this thread did on the drive since the last call: the function, the
/// path, and the calls in NotepadEX that led to it.
pub fn take() -> Vec<String> {
    DONE.lock().unwrap().clear();
    std::mem::take(&mut *TOUCHED.lock().unwrap())
}

/// Whether this thread has to leave `path` alone. That is written down.
pub fn refused(what: &str, dir: c_int, path: *const c_char) -> bool {
    if path.is_null() || !WATCHED.try_with(Cell::get).unwrap_or(false) {
        return false;
    }
    // SAFETY: the caller gave it to a function that reads it.
    let path = Path::new(OsStr::from_bytes(
        unsafe { CStr::from_ptr(path) }.to_bytes(),
    ));
    if !path.is_absolute() && dir != AT_FDCWD {
        return false;
    }
    // (finding the place opens files too)
    watch(false);
    let slow = crate::opening::tests::slow_dir();
    let there = slow.is_some_and(|d| path.starts_with(d));
    if there {
        note(format!("{what} {}", path.display()));
        // SAFETY: errno of this thread is always there.
        unsafe { *libc::__errno_location() = libc::ETIMEDOUT };
    } else if ALL.with(Cell::get) && !in_memory(path) {
        // (finding the place must not change what the caller sees)
        // SAFETY: errno of this thread is always there.
        let errno = unsafe { *libc::__errno_location() };
        note(format!("{what} {}", path.display()));
        unsafe { *libc::__errno_location() = errno };
    }
    watch(true);
    there
}

/// The calls in NotepadEX that led here.
fn place() -> String {
    let trace = std::backtrace::Backtrace::force_capture().to_string();
    let mut calls = Vec::new();
    for line in trace.lines().map(str::trim) {
        let name = line.split_once(": ").map_or(line, |(_, name)| name);
        let ours = name.starts_with("notepadex::") || name.starts_with("<notepadex::");
        if ours && !name.contains("uitest") {
            calls.push(name.to_string());
        }
    }
    calls.truncate(8);
    calls.join(" < ")
}

// SAFETY, of all below: they do what the C library's functions of the same
// names do, with the same arguments. `syscall` sets errno.

/// The library's own function `name`.
unsafe fn own(name: &CStr) -> *mut c_void {
    let own = libc::dlsym(libc::RTLD_NEXT, name.as_ptr());
    assert!(!own.is_null(), "the C library has no {name:?}");
    own
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn statx(
    dir: c_int,
    path: *const c_char,
    flags: c_int,
    mask: c_uint,
    out: *mut c_void,
) -> c_int {
    if refused("stat", dir, path) {
        return -1;
    }
    // (without a path it is a file that is open)
    if !path.is_null() && *path != 0 && faults::name(Step::Look, dir, path) {
        return -1;
    }
    let _wait = crate::uitest::waits::on_path("stat", path);
    libc::syscall(libc::SYS_statx, dir, path, flags, mask, out) as c_int
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn readlink(path: *const c_char, out: *mut c_char, n: size_t) -> ssize_t {
    if refused("readlink", AT_FDCWD, path) {
        return -1;
    }
    let _wait = crate::uitest::waits::on_path("readlink", path);
    libc::syscall(libc::SYS_readlinkat, AT_FDCWD, path, out, n) as ssize_t
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn realpath(path: *const c_char, out: *mut c_char) -> *mut c_char {
    if refused("realpath", AT_FDCWD, path) || faults::name(Step::Look, AT_FDCWD, path) {
        return std::ptr::null_mut();
    }
    let own: unsafe extern "C" fn(*const c_char, *mut c_char) -> *mut c_char =
        std::mem::transmute(own(c"realpath"));
    let _wait = crate::uitest::waits::on_path("realpath", path);
    own(path, out)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn opendir(path: *const c_char) -> *mut c_void {
    if refused("opendir", AT_FDCWD, path) || faults::name(Step::Open, AT_FDCWD, path) {
        return std::ptr::null_mut();
    }
    let own: unsafe extern "C" fn(*const c_char) -> *mut c_void =
        std::mem::transmute(own(c"opendir"));
    let _wait = crate::uitest::waits::on_path("opendir", path);
    own(path)
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn chmod(path: *const c_char, mode: libc::mode_t) -> c_int {
    if refused("chmod", AT_FDCWD, path) {
        return -1;
    }
    let _wait = crate::uitest::waits::on_path("chmod", path);
    libc::syscall(libc::SYS_fchmodat, AT_FDCWD, path, mode) as c_int
}
