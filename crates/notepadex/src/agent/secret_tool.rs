//! The Secret Service of Linux (GNOME Keyring, KWallet), through the program
//! `secret-tool` of libsecret.
//!
//! A locked keyring asks for its password in a window of its own, and
//! `secret-tool` waits for that without end, also when the window never
//! comes. So it gets a limited time. Once that ran out, the store is left
//! alone until the next start: nothing is read, and saving says why.

use super::{file, SERVICE};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Long enough to type the keyring's password, and less than the patience
/// of [`crate::vault`].
const LIMIT: Duration = Duration::from_secs(25);

const SILENT: &str = "The system keyring does not answer. Unlock it, then start NotepadEX again.";

#[derive(Debug, PartialEq)]
enum Failure {
    /// The program is not there.
    Missing,
    /// It did not end in time, now or earlier.
    Silent,
}

struct Keyring {
    program: &'static str,
    limit: Duration,
    silent: AtomicBool,
    /// One call at a time: the others would only ask for the password too.
    turn: Mutex<()>,
}

static KEYRING: Keyring = Keyring::new("secret-tool", LIMIT);

impl Keyring {
    const fn new(program: &'static str, limit: Duration) -> Keyring {
        Keyring {
            program,
            limit,
            silent: AtomicBool::new(false),
            turn: Mutex::new(()),
        }
    }

    /// Runs the program with `input`; its exit code and what it wrote.
    fn run(&self, args: &[&str], input: &str) -> Result<(Option<i32>, String), Failure> {
        let _turn = self.turn.lock().unwrap_or_else(|e| e.into_inner());
        if self.silent.load(Ordering::Acquire) {
            return Err(Failure::Silent);
        }
        let mut child = Command::new(self.program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Failure::Missing)?;
        let end = Instant::now() + self.limit;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        let input = input.to_owned();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            if let Some(mut stdin) = stdin {
                let _ = stdin.write_all(input.as_bytes());
            }
            let mut out = Vec::new();
            if let Some(mut stdout) = stdout {
                let _ = stdout.read_to_end(&mut out);
            }
            let _ = tx.send(String::from_utf8_lossy(&out).into_owned());
        });
        let left = || end.saturating_duration_since(Instant::now());
        // it closes its output when it ends
        if let Ok(out) = rx.recv_timeout(left()) {
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => return Ok((status.code(), out)),
                    Ok(None) if !left().is_zero() => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    _ => break,
                }
            }
        }
        self.silent.store(true, Ordering::Release);
        let _ = child.kill();
        let _ = child.wait();
        Err(Failure::Silent)
    }

    /// The program is there and a Secret Service answers, or may do so
    /// later: keys must not go to the file because the keyring is locked.
    fn has_store(&self) -> bool {
        match self.run(&["search", "service", SERVICE], "") {
            Ok((code, _)) => matches!(code, Some(0 | 1)),
            Err(f) => f == Failure::Silent,
        }
    }
}

static HAS: OnceLock<bool> = OnceLock::new();

fn has_store() -> bool {
    *HAS.get_or_init(|| KEYRING.has_store())
}

pub fn file_only() -> bool {
    !has_store()
}

pub fn file_only_known() -> bool {
    HAS.get() == Some(&false)
}

pub fn silent() -> bool {
    KEYRING.silent.load(Ordering::Acquire)
}

pub fn read(account: &str) -> Option<String> {
    if !has_store() {
        return file::read(account);
    }
    let args = ["lookup", "service", SERVICE, "account", account];
    match KEYRING.run(&args, "") {
        Ok((Some(0), out)) => Some(out.trim().to_string()),
        _ => None,
    }
}

pub fn write(account: &str, key: &str, label: &str) -> Result<(), String> {
    if !has_store() {
        return file::write(account, key);
    }
    let label = format!("--label={label}");
    let args = ["store", &label, "service", SERVICE, "account", account];
    match KEYRING.run(&args, key) {
        Ok((Some(0), _)) => Ok(()),
        Err(Failure::Silent) => Err(SILENT.into()),
        _ => Err("The key could not be saved in the Secret Service.".into()),
    }
}

// secret-tool reads the secret from its input
pub use write as write_hidden;

pub fn delete(account: &str) -> Result<(), String> {
    if !has_store() {
        return file::delete(account);
    }
    match KEYRING.run(&["clear", "service", SERVICE, "account", account], "") {
        Err(Failure::Silent) => Err(SILENT.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_program_says_is_read() {
        let sh = Keyring::new("sh", Duration::from_secs(20));
        let out = sh.run(&["-c", "read -r x; echo \"got $x\"; exit 3"], "it\n");
        assert_eq!(out, Ok((Some(3), "got it\n".into())));
        assert!(!sh.silent.load(Ordering::Acquire));
        let none = Keyring::new("notepadex-no-such-program", LIMIT);
        assert_eq!(none.run(&[], ""), Err(Failure::Missing));
        assert!(!none.has_store());
    }

    #[test]
    fn a_keyring_that_never_answers_is_given_up() {
        let started = Instant::now();
        let sh = Keyring::new("sh", Duration::from_millis(300));
        let hang = ["-c", "exec sleep 60"];
        assert_eq!(sh.run(&hang, ""), Err(Failure::Silent));
        // also one that closed its output
        let closed = Keyring::new("sh", Duration::from_millis(300));
        let quiet = ["-c", "exec sleep 60 >&-"];
        assert_eq!(closed.run(&quiet, ""), Err(Failure::Silent));
        assert!(started.elapsed() < Duration::from_secs(20));
        // the next call does not even start
        assert_eq!(sh.run(&["-c", "exit 0"], ""), Err(Failure::Silent));
        assert!(sh.has_store(), "not taken for a system without a store");
    }
}
