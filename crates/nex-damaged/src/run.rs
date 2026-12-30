//! Runs the readers. Each has a process of its own, because a stack overflow
//! or a lack of memory ends the process: the run notes it as a failure of
//! that reader and goes on with the next file in a new process.
//!
//! Environment variables:
//!
//! * `NEX_DAMAGED_SECONDS`: how long to test each reader. Without it, each
//!   gets [`QUICK`] files.
//! * `NEX_DAMAGED_SEED`: a number that makes other damage (0 without it).
//! * `NEX_DAMAGED_ONLY`: test only the readers with this in their name.
//! * `NEX_DAMAGED_FILE`: give this file to the reader of `NEX_DAMAGED_ONLY`,
//!   as it is, to repeat a failure.
//! * `NEX_DAMAGED_DIR`: where the files that failed are kept.

use crate::{damage, zip_parts, Parts, Rng};
use std::collections::BTreeSet;
use std::io::Write as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Files for each reader in a run without `NEX_DAMAGED_SECONDS`.
const QUICK: usize = 150;
/// A file that takes longer counts as one that hangs.
const HANGS: Duration = Duration::from_secs(if cfg!(debug_assertions) { 60 } else { 15 });
/// The stack of the threads that open files is 2 MB. Unoptimized code needs
/// several times more for the same work.
pub(crate) const STACK: usize = if cfg!(debug_assertions) {
    16 << 20
} else {
    2 << 20
};
/// A reader is given up after its process ended so often.
const ENDS: usize = 5;

type Make = Box<dyn Fn(&mut Rng) -> Vec<u8> + Sync>;

/// One reader of files.
pub struct Reader {
    pub(crate) name: &'static str,
    pub(crate) samples: Vec<Vec<u8>>,
    make: Option<Make>,
    /// How to take a .zip apart and put it together, for fuzz.rs.
    #[cfg(nex_fuzz)]
    pub(crate) zip: Option<(fn(&[u8]) -> Parts, fn(&Parts) -> Vec<u8>)>,
    pub(crate) read: fn(&[u8]) -> bool,
}

impl Reader {
    /// `read` gives a file to the reader, uses what it made of it, and says
    /// whether it understood the file. It has to understand every sample.
    pub fn new(name: &'static str, samples: Vec<Vec<u8>>, read: fn(&[u8]) -> bool) -> Reader {
        Reader {
            name,
            samples,
            make: None,
            #[cfg(nex_fuzz)]
            zip: None,
            read,
        }
    }

    /// A reader of files that are a .zip: see [`zip_parts`].
    pub fn zip(
        name: &'static str,
        sample: Vec<u8>,
        unpack: fn(&[u8]) -> Parts,
        pack: fn(&Parts) -> Vec<u8>,
        read: fn(&[u8]) -> bool,
    ) -> Reader {
        let from = sample.clone();
        Reader {
            make: Some(Box::new(move |rng| zip_parts(&from, unpack, pack, rng))),
            #[cfg(nex_fuzz)]
            zip: Some((unpack, pack)),
            ..Reader::new(name, vec![sample], read)
        }
    }

    /// File `i`: the samples as they are, then damaged ones.
    fn file(&self, seed: u64, i: usize) -> Vec<u8> {
        if let Some(sample) = self.samples.get(i) {
            return sample.clone();
        }
        let name = self.name.bytes().fold(seed, |h, b| {
            h.wrapping_mul(0x0100_0000_01B3).wrapping_add(b as u64)
        });
        let mut rng = Rng::new(Rng::new(name).number() ^ i as u64);
        match &self.make {
            Some(make) => make(&mut rng),
            None => {
                let sample = &self.samples[rng.below(self.samples.len())];
                damage(sample, &self.samples, &mut rng)
            }
        }
    }
}

pub(crate) fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse().ok()
}

fn wanted(reader: &Reader) -> bool {
    std::env::var("NEX_DAMAGED_ONLY").map_or(true, |only| reader.name.contains(only.trim()))
}

pub(crate) fn folder() -> PathBuf {
    std::env::var_os("NEX_DAMAGED_DIR").map_or_else(
        || std::env::temp_dir().join("notepadex-damaged"),
        PathBuf::from,
    )
}

/// The `main` of a test without a harness.
pub fn main(readers: &[Reader]) -> ExitCode {
    // cargo test passes on what is meant for other tests, such as a name
    let mut args = std::env::args().skip(1);
    if args.any(|a| !a.starts_with('-') || a == "--list" || a == "--ignored") {
        return ExitCode::SUCCESS;
    }
    if child(readers) {
        return ExitCode::SUCCESS;
    }
    match run(readers, &[]) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\n{e}");
            ExitCode::FAILURE
        }
    }
}

/// Tests `readers`. The program runs itself with `args` for each, and has to
/// call [`child`] then.
pub fn run(readers: &[Reader], args: &[&str]) -> Result<(), String> {
    let folder = folder();
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let wanted: Vec<&Reader> = readers.iter().filter(|r| wanted(r)).collect();
    if wanted.is_empty() {
        return Err("no reader has this name".into());
    }
    if let Some(file) = std::env::var_os("NEX_DAMAGED_FILE") {
        // (json is also in the name of session-json)
        let only = std::env::var("NEX_DAMAGED_ONLY").unwrap_or_default();
        let reader = match wanted[..] {
            [reader] => reader,
            _ => *wanted
                .iter()
                .find(|r| r.name == only.trim())
                .ok_or("NEX_DAMAGED_ONLY has to name one reader")?,
        };
        let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
        let read = || println!("understood: {}", (reader.read)(&bytes));
        let done = std::thread::scope(|scope| {
            let thread = std::thread::Builder::new().stack_size(STACK);
            thread.spawn_scoped(scope, read).map(|t| t.join())
        });
        return match done {
            Ok(Ok(())) => Ok(()),
            _ => Err("the reader panicked".into()),
        };
    }
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..workers.min(wanted.len()) {
            scope.spawn(|| {
                while let Some(reader) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
                    #[cfg(nex_fuzz)]
                    let (line, mut found) = crate::fuzz::watch(reader, args, &folder);
                    #[cfg(not(nex_fuzz))]
                    let (line, mut found) = watch(reader, args, &folder);
                    println!("{line}");
                    failures.lock().unwrap().append(&mut found);
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    if failures.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} failure(s) on damaged files, kept in {}:\n{}",
        failures.len(),
        folder.display(),
        failures.join("\n")
    ))
}

/// Runs the processes of one reader. A line about it, and its failures.
#[cfg_attr(nex_fuzz, allow(dead_code))]
fn watch(reader: &Reader, args: &[&str], folder: &Path) -> (String, Vec<String>) {
    let start = Instant::now();
    let seconds = number("NEX_DAMAGED_SECONDS");
    let mut failures = BTreeSet::new();
    let (mut from, mut understood, mut ends, mut slowest) = (0, 0, 0, 0u128);
    loop {
        let left = seconds.map(|s| s.saturating_sub(start.elapsed().as_secs()));
        let mut command = Command::new(std::env::current_exe().expect("this program"));
        command
            .args(args)
            .env("NEX_DAMAGED_CHILD", reader.name)
            .env("NEX_DAMAGED_FROM", from.to_string())
            .env("NEX_DAMAGED_DIR", folder)
            .stdin(Stdio::null());
        if let Some(left) = left {
            command.env("NEX_DAMAGED_SECONDS", left.to_string());
        }
        let out = match command.output() {
            Ok(out) => out,
            Err(e) => {
                failures.insert(format!("{}: cannot start: {e}", reader.name));
                break;
            }
        };
        let (mut done, mut at) = (false, None);
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            match line.split_once(' ') {
                Some(("@at", n)) => at = n.parse::<usize>().ok(),
                Some(("@understood", _)) => understood += 1,
                Some(("@took", ms)) => slowest = slowest.max(ms.parse().unwrap_or(0)),
                Some(("@failed", what)) => {
                    failures.insert(format!("{}: {what}", reader.name));
                }
                Some(("@done", _)) => done = true,
                _ => {}
            }
        }
        let Some(at) = at else {
            let said = String::from_utf8_lossy(&out.stderr);
            failures.insert(format!(
                "{}: did not run ({}): {said}",
                reader.name, out.status
            ));
            break;
        };
        from = at + 1;
        if done {
            break;
        }
        // the process ended while it read this file
        let file = format!("{}-{at}", reader.name);
        let _ = std::fs::rename(folder.join(current(reader.name)), folder.join(&file));
        let said = String::from_utf8_lossy(&out.stderr);
        let why = said
            .lines()
            .find(|l| l.contains("overflow") || l.contains("allocation") || l.contains("hangs"))
            // (a panic during a panic, for example)
            .or_else(|| said.lines().rfind(|l| !l.trim().is_empty()))
            .unwrap_or("");
        failures.insert(format!(
            "{}: the process ended ({}) {why} [{file}]",
            reader.name, out.status
        ));
        ends += 1;
        let over = left == Some(0) || (seconds.is_none() && from >= QUICK);
        if ends == ENDS || over {
            break;
        }
    }
    let _ = std::fs::remove_file(folder.join(current(reader.name)));
    let line = format!(
        "{:<22} {from:>8} files, {understood:>8} understood, {:>3} failure(s), the slowest {slowest} ms",
        reader.name,
        failures.len()
    );
    (line, failures.into_iter().collect())
}

pub(crate) fn current(name: &str) -> String {
    format!("{name}-current")
}

static PANIC: Mutex<String> = Mutex::new(String::new());

/// Remembers where a panic was and what it said, instead of printing it.
pub(crate) fn note_panics() {
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map_or(String::new(), |l| l.to_string());
        let message = info
            .payload_as_str()
            .unwrap_or("a panic")
            .replace('\n', " ");
        let message: String = message.chars().take(160).collect();
        let text = format!("{}: {message}", short(&place));
        *PANIC.lock().unwrap_or_else(|e| e.into_inner()) = text;
    }));
}

/// The last panic: its place, `: ` and its message.
pub(crate) fn panic_noted() -> String {
    PANIC.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Does the work of a process that [`run`] started; false in another one.
pub fn child(readers: &[Reader]) -> bool {
    let Ok(name) = std::env::var("NEX_DAMAGED_CHILD") else {
        return false;
    };
    let reader = readers.iter().find(|r| r.name == name).expect("a reader");
    #[cfg(nex_fuzz)]
    crate::fuzz::child(reader);
    #[cfg(not(nex_fuzz))]
    damaged(reader);
    #[cfg(not(nex_fuzz))]
    true
}

/// Gives `reader` damaged files, in the process that [`watch`] started.
#[cfg_attr(nex_fuzz, allow(dead_code))]
fn damaged(reader: &Reader) {
    let from = number("NEX_DAMAGED_FROM").unwrap_or(0) as usize;
    let seed = number("NEX_DAMAGED_SEED").unwrap_or(0);
    let time = number("NEX_DAMAGED_SECONDS").map(Duration::from_secs);
    let folder = folder();

    note_panics();
    let (send, results) = channel::<()>();
    let (work, files) = channel::<Vec<u8>>();
    std::thread::scope(|scope| {
        let read = reader.read;
        let samples = reader.samples.len();
        let kept = folder.clone();
        let worker = move || {
            let mut seen = BTreeSet::new();
            let mut slowest = 100;
            for (n, bytes) in files.iter().enumerate() {
                let i = from + n;
                let start = Instant::now();
                let result = catch_unwind(AssertUnwindSafe(|| read(&bytes)));
                let took = start.elapsed().as_millis();
                if took > slowest {
                    slowest = took;
                    println!("@took {took}");
                    let _ = std::fs::write(kept.join(format!("{}-slowest", reader.name)), &bytes);
                }
                match result {
                    Ok(true) => println!("@understood {i}"),
                    Ok(false) if i < samples => {
                        println!("@failed does not understand sample {i}");
                    }
                    Ok(false) => {}
                    Err(_) => {
                        let what = panic_noted();
                        let place = what.split(": ").next().unwrap_or("").to_string();
                        if seen.insert(place) {
                            let file = format!("{}-{i}", reader.name);
                            let _ = std::fs::write(kept.join(&file), &bytes);
                            println!("@failed panics at {what} [{file}]");
                        }
                    }
                }
                if send.send(()).is_err() {
                    break;
                }
            }
        };
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, worker)
            .expect("a thread");

        let start = Instant::now();
        let mut i = from;
        loop {
            let over = match time {
                Some(time) => start.elapsed() >= time,
                None => i >= QUICK,
            };
            if over && i > from && i >= samples {
                break;
            }
            let bytes = reader.file(seed, i);
            let _ = std::fs::write(folder.join(current(reader.name)), &bytes);
            println!("@at {i}");
            let _ = std::io::stdout().flush();
            if work.send(bytes).is_err() {
                break;
            }
            match results.recv_timeout(HANGS) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => {
                    eprintln!("hangs: more than {} seconds", HANGS.as_secs());
                    std::process::exit(3);
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
            i += 1;
        }
        drop(work);
    });
    println!("@done 1");
}

/// `path` without the folders before the crate.
fn short(path: &str) -> String {
    let path = path.replace('\\', "/");
    let from = ["/registry/src/", "/checkouts/", "/crates/"]
        .iter()
        .find_map(|dir| Some(path.find(dir)? + dir.len()))
        .unwrap_or(0);
    path[from..].to_string()
}
