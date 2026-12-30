//! A cell: a process that opens no files, reaches no network and starts no
//! programs. NotepadEX reads files from anywhere in one (pictures, PDFs, Office files), so
//! that a file which takes over its reader gets nowhere from there: it can
//! only answer on the pipe that asked.
//!
//! NotepadEX starts its own program again ([`Cell::start`]), and that
//! process shuts itself in ([`shut`]) before it reads anything:
//!
//! * Linux: a seccomp filter that lets through what computing needs.
//! * macOS: a sandbox profile that denies everything.
//! * Windows: an AppContainer without capabilities, in a job. It is one from
//!   its first instruction on. What every such container may read stays
//!   readable: Windows' own files and the folders of installed programs.
//!
//! It fails closed: a process that cannot be shut in is not used.
//!
//! nex-fence is for other people's programs, which need files and a network.
//! This is for a part of NotepadEX, which needs neither.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::path::Path;
use std::time::Duration;

/// What a process says once it is shut in. (A test harness may have printed
/// something before.)
const READY: &[u8] = b"\0nex-cell shut\0";
/// The most that is read before it.
const NOISE: usize = 64 << 10;
/// The longest a process may take to shut itself in: it may have fonts to
/// find first, on a slow disk.
const PATIENCE: Duration = Duration::from_secs(30);
/// The most memory a process may have for most files.
pub const MEMORY: u64 = 4 << 30;

/// The variables a process gets: those that say where fonts and libraries
/// are. Others may hold secrets.
const VARIABLES: [&str; 22] = [
    "FONTCONFIG_FILE",
    "FONTCONFIG_PATH",
    "FONTCONFIG_SYSROOT",
    "HOME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LD_LIBRARY_PATH",
    "LOCALAPPDATA",
    "PATH",
    "PROCESSOR_ARCHITECTURE",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "TZ",
    "TZDIR",
    "USERPROFILE",
    "WINDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_DIRS",
    "XDG_DATA_HOME",
];

fn variables() -> Vec<(OsString, OsString)> {
    std::env::vars_os()
        .filter(|(k, _)| {
            let k = k.to_string_lossy().to_ascii_uppercase();
            VARIABLES.contains(&k.as_str())
        })
        .collect()
}

/// A process that has shut itself in. It ends when this is dropped.
pub struct Cell {
    process: system::Process,
    to: Option<PipeWriter>,
    from: Option<PipeReader>,
}

impl Cell {
    /// Starts `program`, which has to call [`shut`]. Waits until it did.
    /// Both are told the most memory the process may have: Windows is told
    /// here, the others there.
    pub fn start(program: &Path, args: &[&str], memory: u64) -> Result<Cell, String> {
        let first = Self::attempt(program, args, memory);
        // a program in a folder that no container may read
        #[cfg(windows)]
        if first.is_err() && windows::open_program(program).is_ok() {
            return Self::attempt(program, args, memory);
        }
        first
    }

    /// Starts `program` as [`Cell::start`] does, with `file` as its standard
    /// input: of all files it can read this one, from anywhere in it. Its
    /// answers are read from [`Cell::from`].
    #[cfg(windows)]
    pub fn start_with(
        program: &Path,
        args: &[&str],
        memory: u64,
        file: &std::fs::File,
    ) -> Result<Cell, String> {
        let attempt = || {
            let failed = |e: io::Error| format!("its process could not be started: {e}");
            let (from, answers) = io::pipe().map_err(failed)?;
            let process = system::start(program, args, memory, file, answers).map_err(failed)?;
            let mut cell = Cell {
                process,
                to: None,
                from: Some(from),
            };
            cell.wait_until_shut()?;
            Ok(cell)
        };
        let first = attempt();
        if first.is_err() && windows::open_program(program).is_ok() {
            return attempt();
        }
        first
    }

    fn attempt(program: &Path, args: &[&str], memory: u64) -> Result<Cell, String> {
        let failed = |e: io::Error| format!("its process could not be started: {e}");
        let (theirs, to) = io::pipe().map_err(failed)?;
        let (from, answers) = io::pipe().map_err(failed)?;
        let process = system::start(program, args, memory, &theirs, answers).map_err(failed)?;
        let mut cell = Cell {
            process,
            to: Some(to),
            from: Some(from),
        };
        cell.wait_until_shut()?;
        Ok(cell)
    }

    fn wait_until_shut(&mut self) -> Result<(), String> {
        let mut from = self.from.take().expect("just made");
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(ready(&mut from).map(|()| from));
        });
        let answer = receive
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| Err("it did not start in time".into()));
        match answer {
            Ok(from) => {
                self.from = Some(from);
                Ok(())
            }
            Err(e) => {
                self.process.kill();
                Err(format!("its process could not be shut in: {e}"))
            }
        }
    }

    /// The pipes to and from the process. They can be taken once.
    pub fn pipes(&mut self) -> Option<(PipeWriter, PipeReader)> {
        Some((self.to.take()?, self.from.take()?))
    }

    /// The pipe from the process alone. It can be taken once.
    pub fn from(&mut self) -> Option<PipeReader> {
        self.from.take()
    }

    /// Ends the process, whatever it is doing.
    pub fn kill(&mut self) {
        self.process.kill();
    }
}

impl Drop for Cell {
    fn drop(&mut self) {
        self.process.kill();
    }
}

/// Reads up to what [`shut`] says.
fn ready(from: &mut impl Read) -> Result<(), String> {
    let mut seen = Vec::new();
    let mut byte = [0];
    while seen.len() < NOISE {
        match from.read(&mut byte) {
            Ok(1) => seen.push(byte[0]),
            _ => break,
        }
        if seen.ends_with(READY) {
            return Ok(());
        }
    }
    let said = String::from_utf8_lossy(&seen);
    let said = said.lines().last().unwrap_or_default().trim();
    Err(match said {
        "" => "it ended".into(),
        said => said.chars().take(300).collect(),
    })
}

/// In the process that was started: gives up files, the network and other
/// programs for good, for all threads, and tells the one that waits for it.
/// What is open or loaded already stays usable.
pub fn shut(memory: u64) -> Result<(), String> {
    let done = system::shut(memory);
    let mut out = io::stdout().lock();
    let told = match &done {
        Ok(()) => out.write_all(READY),
        Err(e) => writeln!(out, "{e}"),
    };
    told.and_then(|()| out.flush()).map_err(|e| e.to_string())?;
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_the_word() {
        let mut said = b"running 1 test\n".to_vec();
        said.extend(READY);
        said.extend(b"rest");
        let mut from = &said[..];
        assert_eq!(ready(&mut from), Ok(()));
        assert_eq!(from, b"rest");
        assert_eq!(ready(&mut &b""[..]), Err("it ended".into()));
        assert_eq!(ready(&mut &b"a\nno filter\n"[..]), Err("no filter".into()));
    }

    #[test]
    fn secrets_are_not_handed_on() {
        std::env::set_var("NEX_CELL_TEST_KEY", "secret");
        assert!(variables().iter().all(|(k, _)| k != "NEX_CELL_TEST_KEY"));
        assert!(!variables().is_empty());
    }
}
