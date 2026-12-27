//! The `PATH` of a terminal, for a NotepadEX that no terminal started.
//!
//! macOS gives a program that the Finder or the Dock starts only the
//! system's folders, and a Linux desktop often leaves out what `.bashrc` or
//! `.zshrc` adds. External agents, language servers, formatters, Git and all
//! others that NotepadEX starts would not be found then, though a terminal
//! finds them. So the user's shell is asked once a start, on a thread of its
//! own, and the answer becomes the `PATH` of this process, which all of them
//! get.
//!
//! A shell can take seconds, so nothing waits for it: the answer is kept
//! in `login-path` in this computer's settings folder, and the next start
//! begins with it. What could not be started before the answer came is tried
//! again ([`frame`]).

use crate::app::App;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

const FILE: &str = "login-path";
/// The longest a shell may take: nobody waits for it, but one that asks
/// something would stay for ever.
const PATIENCE: Duration = Duration::from_secs(30);
const START: &[u8] = b"__NEX_PATH_START__";
const END: &[u8] = b"__NEX_PATH_END__";
/// More is not read: a shell that prints without end.
const MOST: usize = 1 << 20;
/// What the shell is started with, for a `.zshrc` that wants to leave
/// something out then.
const ASKED: &str = "NOTEPADEX_RESOLVING_ENVIRONMENT";

/// The `PATH` changed after the start.
static CHANGED: AtomicBool = AtomicBool::new(false);
static WINDOW: OnceLock<egui::Context> = OnceLock::new();

/// Takes the `PATH` of the last start, and asks the shell for that of now.
/// Called before anything looks for a program.
pub fn start() {
    // a terminal gave its own, with what was typed there (a Python
    // environment), and scripts want what they gave
    let terminal = [libc::STDIN_FILENO, libc::STDOUT_FILENO, libc::STDERR_FILENO]
        .into_iter()
        // SAFETY: only asks about a number
        .any(|fd| unsafe { libc::isatty(fd) } == 1);
    if terminal || crate::safe_start::scripted() {
        return;
    }
    // (without one, the C library would make room for it, which is not safe
    // beside other threads; replacing it is)
    let Some(own) = std::env::var_os("PATH").filter(|p| !p.is_empty()) else {
        return;
    };
    let file = crate::app::local_config_dir().join(FILE);
    let kept = std::fs::read(&file).ok().map(OsString::from_vec);
    if let Some(kept) = &kept {
        put(&own, kept);
    }
    let _ = std::thread::Builder::new()
        .name("login path".into())
        .spawn(move || {
            let Some(path) = ask(&shell(), PATIENCE) else {
                return;
            };
            if kept.as_ref() != Some(&path) {
                let _ = file.parent().map(std::fs::create_dir_all);
                let _ = std::fs::write(&file, path.as_bytes());
            }
            if put(&own, &path) {
                CHANGED.store(true, Ordering::SeqCst);
                if let Some(ctx) = WINDOW.get() {
                    ctx.request_repaint();
                }
            }
        });
}

/// Every frame: once the `PATH` changed, tries again what may have been
/// missing.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    WINDOW.get_or_init(|| ctx.clone());
    if CHANGED.swap(false, Ordering::SeqCst) {
        crate::lsp::reload_config(app, ctx);
        crate::agent::programs_changed(app, ctx);
    }
}

/// Makes `login` and what else `own` has the `PATH`; whether that is new.
fn put(own: &OsStr, login: &OsStr) -> bool {
    let Some(path) = merged(own, login) else {
        return false;
    };
    let new = std::env::var_os("PATH").as_ref() != Some(&path);
    if new {
        std::env::set_var("PATH", path);
    }
    new
}

/// The folders of `login` in its order, as a terminal has them, then those
/// that only `own` has. `None` when `login` names none.
fn merged(own: &OsStr, login: &OsStr) -> Option<OsString> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    // (`.` would be whatever folder a program is started in)
    let mut add = |path: &OsStr| {
        for dir in std::env::split_paths(path).filter(|d| d.is_absolute()) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        !dirs.is_empty()
    };
    if !add(login) {
        return None;
    }
    add(own);
    std::env::join_paths(dirs).ok()
}

/// The user's shell: `$SHELL`, else what the system has for the user.
fn shell() -> PathBuf {
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|s| s.is_absolute())
        .or_else(of_account)
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

fn of_account() -> Option<PathBuf> {
    let mut buffer = vec![0; 16 << 10];
    let mut found = std::ptr::null_mut();
    // SAFETY: all zeros is a valid passwd; it is filled in below
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    // SAFETY: the entry, the buffer (with its length) and `found` outlive
    // the call
    let failed = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if failed != 0 || found.is_null() || entry.pw_shell.is_null() {
        return None;
    }
    // SAFETY: a string that ends in 0, in `buffer`
    let shell = unsafe { std::ffi::CStr::from_ptr(entry.pw_shell) };
    let shell = PathBuf::from(OsStr::from_bytes(shell.to_bytes()));
    shell.is_absolute().then_some(shell)
}

/// The flags that make `shell` read what it reads in a terminal, and run
/// the command that follows.
fn flags(shell: &Path) -> &'static [&'static str] {
    match shell.file_name().and_then(OsStr::to_str) {
        // (`-l` has to be the only one there)
        Some("csh" | "tcsh") => &["-i", "-c"],
        Some("pwsh") => &["-Login", "-Command"],
        _ => &["-l", "-i", "-c"],
    }
}

/// The `PATH` that `shell` gives the programs started in it.
fn ask(shell: &Path, patience: Duration) -> Option<OsString> {
    let text = |b: &'static [u8]| std::str::from_utf8(b).unwrap_or_default();
    // (`sh` says it, as each shell has a way of its own to write a list)
    let script = format!(
        r#"/bin/sh -c 'printf "%s" "{}${{PATH}}{}"'"#,
        text(START),
        text(END)
    );
    let mut cmd = Command::new(shell);
    cmd.args(flags(shell))
        .arg(script)
        .env(ASKED, "1")
        // Oh My Zsh would ask whether to update itself
        .env("DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(home) = std::env::var_os("HOME").filter(|h| Path::new(h).is_dir()) {
        cmd.current_dir(home);
    }
    // SAFETY: setsid may be called between fork and exec. An interactive
    // shell takes the terminal it has, and this one is to have none.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let (send, receive) = std::sync::mpsc::channel();
    // (up to the mark and not to the end: what a .zshrc leaves running
    // keeps the pipe open)
    std::thread::spawn(move || {
        let mut seen = Vec::new();
        let mut buffer = [0; 4096];
        let mut path = None;
        while seen.len() < MOST && path.is_none() {
            match out.read(&mut buffer) {
                Ok(n) if n > 0 => seen.extend_from_slice(&buffer[..n]),
                _ => break,
            }
            path = between(&seen);
        }
        let _ = send.send(path);
    });
    let path = receive.recv_timeout(patience).ok().flatten();
    if path.is_none() {
        // the shell and what it waits for
        if let Ok(group) = libc::pid_t::try_from(child.id()) {
            // SAFETY: the group setsid made; its leader was not waited for
            // yet, so the number is still its own
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    path.filter(|p| !p.is_empty())
}

/// What is between the marks. A shell may greet before them.
fn between(seen: &[u8]) -> Option<OsString> {
    let find = |text: &[u8], mark: &[u8]| text.windows(mark.len()).position(|w| w == mark);
    let rest = &seen[find(seen, START)? + START.len()..];
    let path = &rest[..find(rest, END)?];
    Some(OsString::from_vec(path.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// A stand-in for a shell with a `.zshrc`: `rc` runs, then the command,
    /// which is the last argument.
    fn stand_in(name: &str, rc: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nex-login-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(name);
        let text = format!("#!/bin/sh\n{rc}\nfor last; do :; done\neval \"$last\"\n");
        std::fs::write(&file, text).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        file
    }

    #[test]
    fn a_shell_says_its_path() {
        let shell = stand_in(
            "greets",
            "echo Welcome\nPATH=\"/Users/me/.opencode/bin:$PATH\"; export PATH\nsleep 20 &",
        );
        let started = Instant::now();
        let path = ask(&shell, Duration::from_secs(10)).unwrap();
        let first = std::env::split_paths(&path).next();
        assert_eq!(first, Some(PathBuf::from("/Users/me/.opencode/bin")));
        // what it left running is not waited for
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn a_shell_that_hangs_is_given_up() {
        let shell = stand_in("hangs", "sleep 60");
        let started = Instant::now();
        assert_eq!(ask(&shell, Duration::from_millis(300)), None);
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(ask(Path::new("/no/such/shell"), PATIENCE), None);
        assert_eq!(ask(&stand_in("ends", "exit 1"), PATIENCE), None);
    }

    /// What `.bashrc` adds, with the real program.
    #[test]
    fn bash_reads_what_it_reads_in_a_terminal() {
        let bash = Path::new("/bin/bash");
        if !bash.is_file() {
            return;
        }
        let path = ask(bash, PATIENCE).unwrap();
        assert!(std::env::split_paths(&path).any(|d| d == Path::new("/usr/bin")));
    }

    #[test]
    fn the_order_is_that_of_the_terminal() {
        let of = |own: &str, login: &str| {
            merged(OsStr::new(own), OsStr::new(login)).map(|p| p.into_string().unwrap())
        };
        assert_eq!(
            of("/usr/bin:/bin:/mine", "/opt/homebrew/bin:.:/usr/bin::/bin").as_deref(),
            Some("/opt/homebrew/bin:/usr/bin:/bin:/mine")
        );
        assert_eq!(of("/usr/bin", ""), None);
        assert_eq!(of("/usr/bin", "bin:."), None);
    }
}
