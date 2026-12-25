//! Ends the process as a crash of the computer's owner's choosing would: in
//! the middle of whatever it does, without a word to the program.
//!
//! On Linux it can end at a certain step of the program's work on the disk
//! ([`super::disk`]). So "between the new text file and the session that
//! names it" is a number, and comes again when a failure is repeated. A
//! `write` it ends at is half done.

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
    super::disk::arm(n);
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let _ = n;
}

/// Does `f`, whose steps on the disk are not the program's.
pub fn not_counted(f: impl FnOnce()) {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    super::disk::MINE.with(|m| m.set(true));
    f();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    super::disk::MINE.with(|m| m.set(false));
}
