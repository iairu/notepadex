//! Ends the process as a crash of the computer's owner's choosing would: in
//! the middle of whatever it does, without a word to the program.
//!
//! On Linux it can end at a certain step of the program's work on the disk:
//! this module has functions named `write`, `rename`, `unlink` and `fsync`,
//! which the test program calls in place of the C library's. So "between
//! the new text file and the session that names it" is a number, and comes
//! again when a failure is repeated. A `write` it ends at is half done.

use std::path::PathBuf;

/// The folder of the run, which has the program's home in `home`.
pub fn dir() -> Option<PathBuf> {
    std::env::var_os(super::DIR).map(PathBuf::from)
}

/// Ends the process now. `at` says where that was.
pub fn now(at: &str) -> ! {
    if let Some(dir) = dir() {
        let _ = std::fs::write(dir.join(super::END), format!("killed {at}"));
    }
    #[cfg(unix)]
    // SAFETY: ends this process.
    unsafe {
        libc::kill(libc::getpid(), libc::SIGKILL);
    }
    std::process::abort()
}

/// Ends the process after a while, whatever it does then.
pub fn after(micros: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_micros(micros));
        now(&format!("after {micros} microseconds"));
    });
}

/// Ends the process at its `n`th step on the disk from now, 1 being the
/// next. Elsewhere than on Linux the caller has to end it.
pub fn at_disk_step(n: u32) {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    disk::arm(n);
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let _ = n;
}

/// Does `f`, whose steps on the disk are not the program's.
pub fn not_counted(f: impl FnOnce()) {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    disk::MINE.with(|m| m.set(true));
    f();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    disk::MINE.with(|m| m.set(false));
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod disk {
    use libc::{c_char, c_int, c_long, c_void, size_t, ssize_t, AT_FDCWD};
    use std::cell::Cell;
    use std::ffi::CStr;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::OnceLock;

    /// Steps that are left; 0: nothing is counted.
    static LEFT: AtomicI64 = AtomicI64::new(0);
    static HOME: OnceLock<String> = OnceLock::new();
    thread_local! {
        /// This thread works for the robot now.
        pub static MINE: Cell<bool> = const { Cell::new(false) };
    }

    pub fn arm(n: u32) {
        let home = super::dir().map(|d| d.join("home").display().to_string());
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

    unsafe fn name(path: *const c_char) -> String {
        CStr::from_ptr(path).to_string_lossy().into_owned()
    }

    fn name_of(fd: c_int) -> String {
        std::fs::read_link(format!("/proc/self/fd/{fd}"))
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    }

    // SAFETY, of the four: they do what the C library's functions of the
    // same names do, with the same arguments. `syscall` sets errno.

    #[no_mangle]
    unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> c_int {
        if let Some(at) = count("rename to", || name(to)) {
            super::now(&at);
        }
        let done: c_long = libc::syscall(libc::SYS_renameat2, AT_FDCWD, from, AT_FDCWD, to, 0);
        done as c_int
    }

    #[no_mangle]
    unsafe extern "C" fn unlink(path: *const c_char) -> c_int {
        if let Some(at) = count("removing", || name(path)) {
            super::now(&at);
        }
        libc::syscall(libc::SYS_unlinkat, AT_FDCWD, path, 0) as c_int
    }

    #[no_mangle]
    unsafe extern "C" fn fsync(fd: c_int) -> c_int {
        if let Some(at) = count("flushing", || name_of(fd)) {
            super::now(&at);
        }
        libc::syscall(libc::SYS_fsync, fd) as c_int
    }

    #[no_mangle]
    unsafe extern "C" fn write(fd: c_int, bytes: *const c_void, n: size_t) -> ssize_t {
        if let Some(at) = count("the second half of writing", || name_of(fd)) {
            libc::syscall(libc::SYS_write, fd, bytes, n / 2);
            super::now(&at);
        }
        libc::syscall(libc::SYS_write, fd, bytes, n) as ssize_t
    }
}
