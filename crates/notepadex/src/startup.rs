//! Startup timing: with `NOTEPADEX_TRACE_STARTUP=1` each step of the start
//! prints how long after the launch it finished, to stderr.

use std::sync::OnceLock;

#[cfg(not(target_arch = "wasm32"))]
static START: OnceLock<std::time::Instant> = OnceLock::new();
static ON: OnceLock<bool> = OnceLock::new();

/// Called first thing in `main` (of the desktop program).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn begin() {
    #[cfg(not(target_arch = "wasm32"))]
    START.get_or_init(std::time::Instant::now);
    ON.get_or_init(|| std::env::var_os("NOTEPADEX_TRACE_STARTUP").is_some());
}

/// Prints `step` with the time since [`begin`], when tracing is on.
pub fn mark(step: &str) {
    if !*ON.get().unwrap_or(&false) {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(start) = START.get() {
        eprintln!(
            "[startup] {:>8.1} ms  {step}",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
    #[cfg(target_arch = "wasm32")]
    let _ = step;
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
}
