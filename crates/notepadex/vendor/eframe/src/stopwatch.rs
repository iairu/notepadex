#![allow(clippy::allow_attributes, dead_code)] // not used on all platforms

use web_time::Instant;

pub struct Stopwatch {
    total_time_ns: u128,

    /// None = not running
    start: Option<Instant>,
}

impl Stopwatch {
    pub fn new() -> Self {
        Self {
            total_time_ns: 0,
            start: None,
        }
    }

    pub fn start(&mut self) {
        assert!(self.start.is_none(), "Stopwatch already running");
        self.start = Some(Instant::now());
    }

    pub fn pause(&mut self) {
        let start = self.start.take().expect("Stopwatch is not running");
        let duration = start.elapsed();
        self.total_time_ns += duration.as_nanos();
    }

    pub fn resume(&mut self) {
        assert!(self.start.is_none(), "Stopwatch still running");
        self.start = Some(Instant::now());
    }

    pub fn total_time_ns(&self) -> u128 {
        if let Some(start) = self.start {
            // Running
            let duration = start.elapsed();
            self.total_time_ns + duration.as_nanos()
        } else {
            // Paused
            self.total_time_ns
        }
    }

    pub fn total_time_sec(&self) -> f32 {
        self.total_time_ns() as f32 * 1e-9
    }
}

thread_local! {
    static WAITED: core::cell::Cell<f32> = const { core::cell::Cell::new(0.0) };
}

/// NotepadEX: the seconds that immediate viewports waited for the screen. They
/// are drawn in the middle of their parent's frame, whose time does not count
/// the wait for its own window either.
pub fn waited(seconds: f32) {
    WAITED.set(WAITED.get() + seconds);
}

/// NotepadEX: those seconds since the last call.
pub fn take_waited() -> f32 {
    WAITED.take()
}
