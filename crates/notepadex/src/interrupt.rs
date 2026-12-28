//! Ctrl+C in the terminal that NotepadEX was started from (Linux, macOS):
//! NotepadEX closes as with its close button, so the session is stored and
//! unsaved documents are asked about if they are not part of it.
//!
//! On Linux the terminal is free at once, and does not wait for that. A shell
//! waits for the process it started, so with a terminal that one is only the
//! [`in_front`] of NotepadEX, which runs in a fork of it:
//!
//! * Ctrl+C: the front tells NotepadEX and ends. NotepadEX lets go of the
//!   terminal, which may be closed then, and closes.
//! * The terminal is closed: the same.
//! * NotepadEX ends: the front ends in the same way, with its exit code or
//!   its signal.
//! * The front is killed: so is NotepadEX, as if there were one process.
//!
//! Before there is a window nothing is open, and Ctrl+C ends the program.

use crate::app::App;
use std::ffi::c_int;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::time::{Duration, Instant};

/// The terminal tells both processes: that is one Ctrl+C.
const ONCE: Duration = Duration::from_secs(1);

/// Ctrl+C was pressed, and the window does not know it yet.
static ASKED: AtomicBool = AtomicBool::new(false);
/// Where the handler of the signal writes to.
static TELL: AtomicI32 = AtomicI32::new(-1);
/// Where NotepadEX hears from its front.
static FRONT: AtomicI32 = AtomicI32::new(-1);

/// A pipe that programs started from here do not get: to read, to write.
fn pipe() -> Option<[c_int; 2]> {
    let mut ends = [-1; 2];
    // SAFETY: room for the two numbers
    unsafe {
        if libc::pipe(ends.as_mut_ptr()) != 0 {
            return None;
        }
        for end in ends {
            libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
        }
    }
    Some(ends)
}

/// Runs `handler` on Ctrl+C and when the terminal is closed. Not when whoever
/// started this program wants that to be ignored, as `nohup` and scripts do.
fn handle(handler: unsafe extern "C" fn(c_int)) {
    for signal in [libc::SIGINT, libc::SIGHUP] {
        // SAFETY: a handler with the signature of one without SA_SIGINFO. An
        // all-zero sigaction is a valid one.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &raw mut old);
            if old.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = handler as *const () as usize;
            new.sa_flags = libc::SA_RESTART | libc::SA_ONSTACK;
            libc::sigemptyset(&raw mut new.sa_mask);
            libc::sigaction(signal, &raw const new, std::ptr::null_mut());
        }
    }
}

/// (Only what is safe in the middle of anything.)
unsafe extern "C" fn tell(signal: c_int) {
    let byte = signal as u8;
    libc::write(TELL.load(SeqCst), (&raw const byte).cast(), 1);
}

// ----- the process that the terminal waits for ------------------------------

/// Goes on as a fork when a terminal waits for this process. Called while
/// there is no other thread.
#[cfg(target_os = "linux")]
pub fn in_front() {
    // SAFETY: only asks about the first three files. The number of a group
    // comes for the terminal of this session alone.
    let terminal = (0..3).any(|fd| unsafe { libc::tcgetpgrp(fd) } >= 0);
    // SAFETY: a signal's action is read into room for one
    let ignored = unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGINT, std::ptr::null(), &raw mut now);
        now.sa_sigaction == libc::SIG_IGN
    };
    if !terminal || ignored {
        return;
    }
    let Some([read, write]) = pipe() else {
        return;
    };
    // SAFETY: there is one thread, so the fork is a whole program
    match unsafe { libc::fork() } {
        0 => {
            // SAFETY: its own copy of that end; without it the pipe ends
            // with the front
            unsafe { libc::close(write) };
            FRONT.store(read, SeqCst);
        }
        -1 => {
            // SAFETY: nobody else has them
            unsafe {
                libc::close(read);
                libc::close(write);
            }
        }
        child => {
            TELL.store(write, SeqCst);
            handle(tell_and_end);
            wait(child)
        }
    }
}

/// A signal in the front. It ends by the signal, as a shell expects it from a
/// program that was interrupted.
#[cfg(target_os = "linux")]
unsafe extern "C" fn tell_and_end(signal: c_int) {
    tell(signal);
    // (it comes once this returns)
    libc::signal(signal, libc::SIG_DFL);
    libc::raise(signal);
}

/// Ends as `child` does.
#[cfg(target_os = "linux")]
fn wait(child: libc::pid_t) -> ! {
    let mut status = 0;
    // SAFETY: waits for the child of this process, and ends without running
    // what the child has run already
    unsafe {
        while libc::waitpid(child, &raw mut status, 0) < 0 {
            if *libc::__errno_location() != libc::EINTR {
                libc::_exit(1);
            }
        }
        if libc::WIFSIGNALED(status) {
            let signal = libc::WTERMSIG(status);
            // the child has left a core file if there is to be one
            let none = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &raw const none);
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
            libc::_exit(128 + signal);
        }
        libc::_exit(libc::WEXITSTATUS(status))
    }
}

// ----- NotepadEX ------------------------------------------------------------

/// There is a window: from here on Ctrl+C closes it.
pub fn watch(ctx: &egui::Context) {
    let Some([read, write]) = pipe() else {
        return;
    };
    TELL.store(write, SeqCst);
    handle(tell);
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new()
        .name("ctrl+c".into())
        .spawn(move || listen(read, &ctx));
}

fn listen(own: c_int, ctx: &egui::Context) {
    let end = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // (one that is -1 is left out)
    let mut ends = [end(own), end(FRONT.load(SeqCst))];
    let mut last: Option<Instant> = None;
    loop {
        // SAFETY: two entries, and room for the byte that is read
        unsafe {
            if libc::poll(ends.as_mut_ptr(), 2, -1) < 0 {
                continue;
            }
            for (i, end) in ends.iter_mut().enumerate() {
                if end.revents == 0 {
                    continue;
                }
                let mut byte = 0u8;
                match libc::read(end.fd, (&raw mut byte).cast(), 1) {
                    1 => {}
                    // the front was killed
                    0 if i == 1 => {
                        libc::kill(libc::getpid(), libc::SIGKILL);
                    }
                    _ => continue,
                }
                if i == 1 {
                    // it has said all it had to say
                    end.fd = -1;
                }
                if i == 1 || c_int::from(byte) == libc::SIGHUP {
                    leave_terminal();
                }
                if last.is_none_or(|at| at.elapsed() > ONCE) {
                    last = Some(Instant::now());
                    ASKED.store(true, SeqCst);
                    ctx.request_repaint();
                }
            }
        }
    }
}

/// The terminal is the shell's again: nothing more is written to it, and
/// NotepadEX does not end with it.
fn leave_terminal() {
    // SAFETY: the first three files are there for the whole run, and what
    // takes their place is as good to write to
    unsafe {
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        for fd in 0..3 {
            if null >= 0 && libc::isatty(fd) == 1 {
                libc::dup2(null, fd);
            }
        }
        if null > 2 {
            libc::close(null);
        }
        libc::setsid();
    }
}

/// Whether Ctrl+C was pressed since this was asked last.
pub fn asked() -> bool {
    ASKED.swap(false, SeqCst)
}

/// Every pass, also while the window is hidden.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if !asked() || crate::leaving::gone(app) {
        return;
    }
    // not to the system tray
    app.tray.prelaunch = false;
    app.tray.quitting = true;
    // it cannot ask while nobody sees it
    let asks = crate::leaving::asks(app);
    if app.tray.hidden || asks {
        crate::tray::restore(app, ctx);
    }
    if asks {
        // where a program may not come to the front by itself
        let critical = egui::UserAttentionType::Critical;
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(critical));
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::os::fd::FromRawFd as _;
    use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::ptr::{null, null_mut};

    /// The folder where the program of the tests says what it does.
    const PROGRAM: &str = "NOTEPADEX_TEST_INTERRUPT";

    /// Not a test: what the tests start, a NotepadEX without a window. It
    /// takes its time to close.
    #[test]
    fn program() {
        let Some(dir) = std::env::var_os(PROGRAM).map(PathBuf::from) else {
            return;
        };
        in_front();
        watch(&egui::Context::default());
        let say = |name: &str| std::fs::write(dir.join(name), std::process::id().to_string());
        say("ready").unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while !asked() {
            if dir.join("end").exists() {
                std::process::exit(7);
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        while !dir.join("go on").exists() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        // (the other process may be heard a little later than the signal)
        // SAFETY: only asks
        while (0..3).any(|fd| unsafe { libc::isatty(fd) } == 1) {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        say("closed").unwrap();
        std::process::exit(0);
    }

    /// Starts it as the one program of a new terminal.
    fn start(name: &str) -> (PathBuf, std::fs::File, Child) {
        let dir = std::env::temp_dir().join(format!("nex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut ours, mut its) = (-1, -1);
        // SAFETY: room for the two numbers, which nobody else has
        let (ours, its) = unsafe {
            assert_eq!(
                libc::openpty(&raw mut ours, &raw mut its, null_mut(), null(), null()),
                0
            );
            libc::fcntl(ours, libc::F_SETFD, libc::FD_CLOEXEC);
            (
                std::fs::File::from_raw_fd(ours),
                std::fs::File::from_raw_fd(its),
            )
        };
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "interrupt::tests::program", "--test-threads=1"])
            .env(PROGRAM, &dir)
            .stdin(its.try_clone().unwrap())
            .stdout(its.try_clone().unwrap())
            .stderr(its);
        // SAFETY: both may be called between fork and exec
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = command.spawn().unwrap();
        // what it writes has to go somewhere
        let mut reads = ours.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while reads.read(&mut buffer).is_ok_and(|n| n > 0) {}
        });
        (dir, ours, child)
    }

    fn wait_for(file: &Path) -> libc::pid_t {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            if let Ok(pid) = text.parse() {
                return pid;
            }
            assert!(Instant::now() < until, "{} is missing", file.display());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_terminal_is_free_before_the_program_has_ended() {
        let (dir, mut terminal, mut child) = start("ctrl-c");
        let pid = wait_for(&dir.join("ready"));
        assert_ne!(pid, child.id() as libc::pid_t);
        terminal.write_all(b"\x03").unwrap();
        // As a shell sees it; the program still waits to go on. (The first
        // process of a terminal takes that along: the other is told so.)
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGINT));
        drop(terminal);
        std::fs::write(dir.join("go on"), "").unwrap();
        assert_eq!(wait_for(&dir.join("closed")), pid);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn both_processes_end_alike() {
        let (dir, _terminal, mut child) = start("exit-code");
        wait_for(&dir.join("ready"));
        std::fs::write(dir.join("end"), "").unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(7));
        let _ = std::fs::remove_dir_all(&dir);

        // whoever kills the one that was started means NotepadEX
        let (dir, _terminal, mut child) = start("killed");
        let pid = wait_for(&dir.join("ready"));
        child.kill().unwrap();
        child.wait().unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        // SAFETY: asks whether it is there
        while unsafe { libc::kill(pid, 0) } == 0 {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
            // (ended, and nobody has asked how)
            if stat.is_ok_and(|s| s.contains(") Z ")) {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
