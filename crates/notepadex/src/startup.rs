//! Startup timing: how long after the launch each step of the start was
//! finished.
//!
//! The steps of the last starts are kept in `starts.log` in this computer's
//! settings folder: a start that was slow once, after the computer did
//! something else for hours, cannot be repeated to measure it. They name
//! steps of the program and times, no files. ? > Debug Info says which steps
//! of this start took longest.
//!
//! With `NOTEPADEX_TRACE_STARTUP=1` they are printed to stderr too.

use std::sync::{Mutex, OnceLock};

#[cfg(not(target_arch = "wasm32"))]
static START: OnceLock<std::time::Instant> = OnceLock::new();
static ON: OnceLock<bool> = OnceLock::new();
/// The steps so far: when they were done, in milliseconds, and what they
/// were.
static STEPS: Mutex<Vec<(f64, String)>> = Mutex::new(Vec::new());
/// More are not kept.
const MOST: usize = 60;

/// Called first thing in `main` (of the desktop program).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn begin() {
    #[cfg(not(target_arch = "wasm32"))]
    START.get_or_init(std::time::Instant::now);
    ON.get_or_init(|| std::env::var_os("NOTEPADEX_TRACE_STARTUP").is_some());
}

/// Notes that `step` is done.
pub fn mark(step: &str) {
    let Some(ms) = elapsed().map(|s| s * 1000.0) else {
        return;
    };
    if *ON.get().unwrap_or(&false) {
        eprintln!("[startup] {ms:>8.1} ms  {step}");
    }
    let mut steps = steps();
    if steps.len() < MOST {
        steps.push((ms, step.to_owned()));
    }
}

fn steps() -> std::sync::MutexGuard<'static, Vec<(f64, String)>> {
    STEPS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the start of this window took, and its three longest steps.
pub fn summary() -> String {
    summary_of(&steps())
}

/// The first frame of the program itself: the start is over.
const OVER: &str = "frame 2 starts";

fn summary_of(steps: &[(f64, String)]) -> String {
    let end = steps.iter().position(|(_, s)| s == OVER);
    let steps = &steps[..end.map_or(steps.len(), |n| n + 1)];
    let Some((total, _)) = steps.last() else {
        return "not known".into();
    };
    let mut before = 0.0;
    let mut took: Vec<(f64, &str)> = Vec::new();
    for (at, step) in steps {
        took.push((at - before, step));
        before = *at;
    }
    took.sort_by(|a, b| b.0.total_cmp(&a.0));
    let longest: Vec<String> = took
        .iter()
        .take(3)
        .map(|(ms, step)| format!("{step} {ms:.0} ms"))
        .collect();
    format!("{total:.0} ms ({})", longest.join(", "))
}

#[cfg(not(target_arch = "wasm32"))]
mod log {
    //! `starts.log`: a start a paragraph, the newest last.
    use std::path::Path;

    const FILE: &str = "starts.log";
    /// Starts that are kept.
    const KEPT: usize = 20;
    /// What goes on beside the start (the system's fonts) is over by then.
    const AFTER: std::time::Duration = std::time::Duration::from_secs(10);

    /// Writes this start down, a little later and on another thread.
    pub fn write() {
        if cfg!(test) || crate::safe_start::scripted() {
            return;
        }
        let when = crate::crash::report::time();
        let _ = std::thread::Builder::new()
            .name("starts.log".into())
            .spawn(move || {
                std::thread::sleep(AFTER);
                let mut text = format!("{when} UTC  NotepadEX {}", env!("CARGO_PKG_VERSION"));
                if let Some(ms) = before_main() {
                    // the system loads the program, antivirus programs read it
                    text += &format!("\n{ms:>9.1} ms  before the program itself began");
                }
                for (ms, step) in super::steps().iter() {
                    text += &format!("\n{ms:>9.1} ms  {step}");
                }
                let _ = add(&crate::app::local_config_dir().join(FILE), &text);
            });
    }

    /// Adds a start, and leaves out the oldest.
    pub fn add(file: &Path, start: &str) -> std::io::Result<()> {
        let old = match std::fs::read_to_string(file) {
            Ok(old) => old,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let mut starts: Vec<&str> = old.split("\n\n").map(str::trim_end).collect();
        starts.retain(|s| !s.is_empty());
        starts.push(start);
        let from = starts.len().saturating_sub(KEPT);
        std::fs::write(file, starts[from..].join("\n\n") + "\n")
    }

    /// From the start of the process to [`super::begin`], in milliseconds.
    #[cfg(windows)]
    fn before_main() -> Option<f64> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        /// From 1601, where Windows begins to count, to 1970.
        const TO_1970: f64 = 11_644_473_600_000.0;
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut a, mut b, mut c) = (zero, zero, zero, zero);
        // SAFETY: all of them are places of this function
        let known =
            unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut a, &mut b, &mut c) };
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        let created = ticks as f64 / 10_000.0 - TO_1970;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        let began = now.as_secs_f64() * 1000.0 - super::elapsed()? * 1000.0;
        (known != 0).then(|| (began - created).max(0.0))
    }

    #[cfg(not(windows))]
    fn before_main() -> Option<f64> {
        None
    }
}

/// Seconds since the launch (`-loadingTime`).
pub fn elapsed() -> Option<f64> {
    #[cfg(not(target_arch = "wasm32"))]
    return START.get().map(|s| s.elapsed().as_secs_f64());
    #[cfg(target_arch = "wasm32")]
    None
}

/// Time since the launch.
pub fn uptime() -> std::time::Duration {
    std::time::Duration::from_secs_f64(elapsed().unwrap_or(0.0))
}

/// Called at the start of every frame: marks the first few.
pub fn frame() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static FRAMES: AtomicU32 = AtomicU32::new(0);
    let n = FRAMES.fetch_add(1, Ordering::Relaxed);
    if n < 3 {
        mark(&format!("frame {} starts", n + 1));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if n == 2 {
        log::write();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_steps_come_first() {
        let steps = [
            (10.0, "a"),
            (110.0, "b"),
            (130.0, "c"),
            (135.0, OVER),
            (900.0, "later"),
        ]
        .map(|(ms, s)| (ms, s.to_owned()));
        assert_eq!(summary_of(&steps), "135 ms (b 100 ms, c 20 ms, a 10 ms)");
        assert_eq!(summary_of(&[]), "not known");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_last_starts_are_kept() {
        let file = std::env::temp_dir().join(format!("nex-starts-{}.log", std::process::id()));
        for n in 0..25 {
            log::add(&file, &format!("start {n}\n  1.0 ms  a step")).unwrap();
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        assert_eq!(text.matches("a step").count(), 20);
        assert!(text.starts_with("start 5\n") && text.contains("start 24\n"));
    }
}
