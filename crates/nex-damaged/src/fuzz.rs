//! Coverage-guided fuzzing of the same readers, with LLVM's libFuzzer. It
//! keeps every file that makes a reader run code that no file before did, and
//! changes those further, so it gets deeper into a reader than damage at
//! random (`damage.rs`).
//!
//! Only in a build with `--cfg nex_fuzz` and the counters libFuzzer needs:
//! `tools/fuzz.py` makes one, and says how to use it. `run` and `child`
//! (`run.rs`) then come here.

use crate::run::{current, folder, note_panics, number, panic_noted, Reader, STACK};
use crate::{damage, zip_parts, Rng};
use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, CString};
use std::fs::File;
use std::io::Write as _;
use std::os::unix::fs::FileExt as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

// (its library has libFuzzer itself)
use libfuzzer_sys as _;

/// Seconds for each reader without `NEX_DAMAGED_SECONDS`.
const SECONDS: u64 = 60;
/// Larger files are not made: they are slow, and find little more.
const LARGEST: usize = 64 << 10;
/// A file that takes longer, in seconds, counts as one that hangs.
const HANGS: u64 = 15;
/// A reader is given up after its process ended so often.
const ENDS: usize = 5;

extern "C" {
    /// libFuzzer without its `main`.
    fn LLVMFuzzerRunDriver(
        argc: *mut c_int,
        argv: *mut *mut *mut c_char,
        callback: extern "C" fn(*const u8, usize) -> c_int,
    ) -> c_int;
    /// Changes the `size` bytes at `data`, which has room for `most`, in
    /// libFuzzer's own ways. The new size.
    fn LLVMFuzzerMutate(data: *mut u8, size: usize, most: usize) -> usize;
}

/// What the functions that libFuzzer calls need to know.
struct Now {
    reader: &'static Reader,
    folder: PathBuf,
    /// The places that panicked already: each is told once.
    seen: Mutex<BTreeSet<String>>,
    /// Since when the file is read that is read now.
    since: Mutex<Option<Instant>>,
    /// Has that file, behind its length in 4 bytes. It is there after any end
    /// of the process, also when its stack is full.
    current: File,
}

static NOW: OnceLock<Now> = OnceLock::new();

/// The files that the runs before found useful, a folder for each reader.
fn corpus(name: &str) -> PathBuf {
    let all = std::env::var_os("NEX_DAMAGED_CORPUS")
        .map_or_else(|| folder().join("corpus"), PathBuf::from);
    all.join(name)
}

/// libFuzzer calls this with each file.
extern "C" fn one(data: *const u8, size: usize) -> c_int {
    let now = NOW.get().expect("set before libFuzzer starts");
    let bytes = if size == 0 {
        &[]
    } else {
        // SAFETY: libFuzzer gives `size` bytes at `data`, for this call.
        unsafe { std::slice::from_raw_parts(data, size) }
    };
    let keep = [&(size as u32).to_le_bytes(), bytes].concat();
    let _ = now.current.write_all_at(&keep, 0);
    let since = |time| *now.since.lock().unwrap_or_else(|e| e.into_inner()) = time;
    since(Some(Instant::now()));
    let result = catch_unwind(AssertUnwindSafe(|| (now.reader.read)(bytes)));
    since(None);
    if result.is_ok() {
        return 0;
    }
    let what = panic_noted();
    let place = what.split(": ").next().unwrap_or("").to_string();
    let mut seen = now.seen.lock().unwrap_or_else(|e| e.into_inner());
    if seen.insert(place) {
        let file = format!("{}-fuzz-{}", now.reader.name, seen.len());
        let file = unused(&now.folder, &file);
        let _ = std::fs::write(now.folder.join(&file), bytes);
        println!("@failed panics at {what} [{file}]");
        let _ = std::io::stdout().flush();
    }
    // not a file to change further
    -1
}

/// `name`, or with a letter behind it when there is such a file.
fn unused(folder: &Path, name: &str) -> String {
    std::iter::once(name.to_string())
        .chain(('b'..='z').map(|c| format!("{name}{c}")))
        .find(|n| !folder.join(n).exists())
        .unwrap_or_else(|| name.to_string())
}

/// libFuzzer calls this, by its name, to change a file: half of the time it
/// is the damage of `damage.rs`, which knows what readers trip over, and
/// otherwise libFuzzer's own. In a .zip the files in it are changed.
#[no_mangle]
extern "C" fn LLVMFuzzerCustomMutator(data: *mut u8, size: usize, most: usize, seed: u32) -> usize {
    let own = || {
        // SAFETY: libFuzzer's own arguments, unchanged.
        unsafe { LLVMFuzzerMutate(data, size, most) }
    };
    let Some(now) = NOW.get() else {
        return own();
    };
    let mut rng = Rng::new(seed as u64);
    let zip = now.reader.zip;
    if zip.is_none() && rng.below(2) == 0 {
        return own();
    }
    let new = {
        // SAFETY: libFuzzer gives `size` bytes at `data`, which is not null.
        let old = unsafe { std::slice::from_raw_parts(data, size) };
        match zip {
            Some((unpack, pack)) => {
                // (it was made for good files, and panics at some others)
                let mut parts = catch_unwind(|| unpack(old)).unwrap_or_default();
                if parts.is_empty() {
                    return own();
                }
                if rng.below(2) == 0 {
                    let new = zip_parts(old, unpack, pack, &mut rng);
                    return put(&new, data, most).unwrap_or_else(own);
                }
                let i = rng.below(parts.len());
                let part = &mut parts[i].1;
                let len = part.len();
                part.resize((len + 4096).max(64), 0);
                // SAFETY: `part` has as many bytes as it says, `len` of them used.
                let len = unsafe { LLVMFuzzerMutate(part.as_mut_ptr(), len, part.len()) };
                part.truncate(len);
                pack(&parts)
            }
            None => {
                let mut new = damage(old, &now.reader.samples, &mut rng);
                new.truncate(most);
                new
            }
        }
    };
    put(&new, data, most).unwrap_or_else(own)
}

/// Writes `new` to `data`, which has room for `most` bytes, and returns its
/// size. None when it is empty or does not fit.
fn put(new: &[u8], data: *mut u8, most: usize) -> Option<usize> {
    if new.is_empty() || new.len() > most {
        return None;
    }
    // SAFETY: there is room for `most` bytes at `data`, and `new` is another
    // piece of memory.
    unsafe { std::ptr::copy_nonoverlapping(new.as_ptr(), data, new.len()) };
    Some(new.len())
}

/// The process of one reader. libFuzzer ends it, or this function does.
pub(crate) fn child(reader: &Reader) -> ! {
    // SAFETY: this function never returns, and a panic in it does not get past
    // the `exit` at its end, so whoever lent the reader keeps it until the
    // process is over.
    let reader: &'static Reader = unsafe { &*std::ptr::from_ref(reader) };
    let folder = folder();
    let corpus = corpus(reader.name);
    let largest = reader.samples.iter().map(Vec::len).max().unwrap_or(0);
    let seconds = number("NEX_DAMAGED_SECONDS").unwrap_or(SECONDS);
    let args = [
        "fuzz".to_string(),
        // 0 is a new one each time for libFuzzer
        format!(
            "-seed={}",
            1 + number("NEX_DAMAGED_SEED").unwrap_or(0) as u32 % 1_000_000_000
        ),
        format!("-max_total_time={}", seconds.max(1)),
        format!("-max_len={}", LARGEST.max(2 * largest)),
        // (`child` looks for files that hang: libFuzzer's own clock works only
        // when it runs in the first thread of the process)
        "-timeout=0".into(),
        // Rust's own memory has a limit already (memory.rs)
        "-rss_limit_mb=4096".into(),
        // `Now::current` has the file already
        "-exact_artifact_path=/dev/null".into(),
        "-handle_abrt=0".into(),
        "-handle_segv=0".into(),
        "-print_final_stats=1".into(),
        corpus.display().to_string(),
    ];
    let file = File::create(folder.join(current(reader.name))).expect("a file");
    let set = NOW.set(Now {
        reader,
        folder,
        seen: Mutex::default(),
        since: Mutex::default(),
        current: file,
    });
    assert!(set.is_ok(), "one reader for each process");
    // libFuzzer looks for it by its name: this keeps it in the program
    std::hint::black_box(LLVMFuzzerCustomMutator as *const ());
    note_panics();

    // with the stack that a file is opened with
    let fuzz = move || {
        let args = args.map(|a| CString::new(a).expect("no zero bytes"));
        let mut argv: Vec<*mut c_char> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
        let mut argc = argv.len() as c_int;
        argv.push(std::ptr::null_mut());
        let mut argv = argv.as_mut_ptr();
        // SAFETY: the arguments of a C `main`, which live until it returns.
        unsafe { LLVMFuzzerRunDriver(&mut argc, &mut argv, one) }
    };
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(fuzz);
    let thread = thread.expect("a thread");
    let now = NOW.get().expect("set above");
    while !thread.is_finished() {
        std::thread::sleep(Duration::from_millis(200));
        let since = *now.since.lock().unwrap_or_else(|e| e.into_inner());
        if since.is_some_and(|s| s.elapsed() > Duration::from_secs(HANGS)) {
            eprintln!("hangs: more than {HANGS} seconds");
            // (`exit` would wait for libFuzzer)
            std::process::abort();
        }
    }
    std::process::exit(thread.join().unwrap_or(1));
}

/// The number behind `name` in the lines libFuzzer prints, the last one.
fn stat(said: &str, name: &str) -> Option<u64> {
    let from = said.rfind(name)? + name.len();
    let rest = said[from..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Runs the processes of one reader. A line about it, and its failures.
pub(crate) fn watch(reader: &Reader, args: &[&str], folder: &Path) -> (String, Vec<String>) {
    let start = Instant::now();
    let seconds = number("NEX_DAMAGED_SECONDS").unwrap_or(SECONDS);
    let mut failures = BTreeSet::new();
    let corpus = corpus(reader.name);
    let files = || std::fs::read_dir(&corpus).map_or(0, |d| d.count());
    let samples = std::fs::create_dir_all(&corpus).and_then(|()| {
        for (i, sample) in reader.samples.iter().enumerate() {
            std::fs::write(corpus.join(format!("sample-{i}")), sample)?;
        }
        Ok(())
    });
    if let Err(e) = samples {
        let what = format!("{}: {}: {e}", reader.name, corpus.display());
        return (what.clone(), vec![what]);
    }
    let before = files();
    let (mut tried, mut covered) = (0, 0);
    for end in 0..ENDS {
        let left = seconds.saturating_sub(start.elapsed().as_secs());
        if end > 0 && left == 0 {
            break;
        }
        let out = Command::new(std::env::current_exe().expect("this program"))
            .args(args)
            .env("NEX_DAMAGED_CHILD", reader.name)
            .env("NEX_DAMAGED_DIR", folder)
            .env("NEX_DAMAGED_SECONDS", left.to_string())
            // another way than the one that ended the process before
            .env(
                "NEX_DAMAGED_SEED",
                (number("NEX_DAMAGED_SEED").unwrap_or(0) + 7919 * end as u64).to_string(),
            )
            .stdin(Stdio::null())
            .output();
        let out = match out {
            Ok(out) => out,
            Err(e) => {
                failures.insert(format!("{}: cannot start: {e}", reader.name));
                break;
            }
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            // (the test harness may have written the start of the line)
            if let Some((_, what)) = line.split_once("@failed ") {
                failures.insert(format!("{}: {what}", reader.name));
            }
        }
        let said = String::from_utf8_lossy(&out.stderr);
        tried += stat(&said, "stat::number_of_executed_units:").unwrap_or(0);
        covered = covered.max(stat(&said, " cov: ").unwrap_or(0));
        if out.status.success() {
            break;
        }
        let why = said
            .lines()
            .find(|l| {
                l.starts_with("hangs: ")
                    || l.contains("overflowed its stack")
                    || l.contains("memory allocation of")
                    || l.contains("ERROR: libFuzzer")
            })
            .map_or("", |l| l.rsplit("== ").next().unwrap_or(l));
        let kept = match last_file(&folder.join(current(reader.name))) {
            Some(bytes) => {
                let name = unused(folder, &format!("{}-fuzz-end{end}", reader.name));
                let _ = std::fs::write(folder.join(&name), bytes);
                format!("[{name}]")
            }
            None => {
                let last: Vec<&str> = said.lines().rev().take(5).collect();
                format!("no file kept: {}", last.join(" | "))
            }
        };
        failures.insert(format!(
            "{}: the process ended ({}) {why} {kept}",
            reader.name, out.status
        ));
    }
    let _ = std::fs::remove_file(folder.join(current(reader.name)));
    let line = format!(
        "{:<22} {tried:>9} files, {covered:>6} places reached, {:>5} files kept ({} new), {:>3} failure(s)",
        reader.name,
        files(),
        files().saturating_sub(before),
        failures.len()
    );
    (line, failures.into_iter().collect())
}

/// The file in what `one` wrote to `Now::current`.
fn last_file(path: &Path) -> Option<Vec<u8>> {
    let all = std::fs::read(path).ok()?;
    let (len, bytes) = all.split_first_chunk::<4>()?;
    Some(bytes.get(..u32::from_le_bytes(*len) as usize)?.to_vec())
}
