//! What Linux and macOS have in common.

use std::io::{self, PipeReader, PipeWriter};
use std::path::Path;
use std::process::{Child, Command, Stdio};

pub struct Process(Child);

impl Process {
    pub fn kill(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// (The process limits its own memory: [`limit`].)
pub fn start(
    program: &Path,
    args: &[&str],
    _memory: u64,
    input: &PipeReader,
    output: PipeWriter,
) -> io::Result<Process> {
    Command::new(program)
        .args(args)
        .env_clear()
        .envs(crate::variables())
        .current_dir("/")
        .stdin(input.try_clone()?)
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()
        .map(Process)
}

/// Closes what the process got besides its three standard pipes: a library
/// may have left a file or a connection open to it.
pub fn close_others() {
    #[cfg(target_os = "linux")]
    // SAFETY: nothing in this process uses a descriptor it does not know of.
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } == 0 {
        return;
    }
    // SAFETY: as above.
    unsafe {
        let most = libc::sysconf(libc::_SC_OPEN_MAX).clamp(256, 65_536);
        for fd in 3..most as libc::c_int {
            libc::close(fd);
        }
    }
}

/// No memory without end, and no picture of the memory on disk after a
/// crash.
pub fn limit(memory: u64) {
    #[cfg(target_os = "linux")]
    let what = libc::RLIMIT_DATA;
    #[cfg(not(target_os = "linux"))]
    let what = libc::RLIMIT_AS;
    for (what, most) in [(what, memory), (libc::RLIMIT_CORE, 0)] {
        let limit = libc::rlimit {
            rlim_cur: most as libc::rlim_t,
            rlim_max: most as libc::rlim_t,
        };
        // SAFETY: only reads the structure.
        unsafe { libc::setrlimit(what, &limit) };
    }
}
