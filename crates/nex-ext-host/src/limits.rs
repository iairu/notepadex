//! How long an extension may compute, and how much memory it may have.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wasmtime::{Store, UpdateDeadline};

/// What an extension may compute for one call, as NotepadEX's own plugins
/// may. Downloads, programs and the user's answers do not count.
pub const TIME: Duration = Duration::from_secs(10);
/// All its memory together.
pub const MEMORY: usize = 512 << 20;
/// How often it may go over a limit before it is not started again.
pub const STRIKES: u32 = 3;

#[derive(Default)]
struct Clock {
    /// It computes since then.
    since: Option<Instant>,
    /// What it computed before that.
    used: Duration,
    /// Calls to the host it is in: the clock stands still.
    outside: u32,
}

/// Watches one extension.
#[derive(Default)]
pub struct Watch {
    clock: Mutex<Clock>,
    stop: AtomicBool,
    full: AtomicBool,
}

impl Watch {
    fn clock(&self) -> std::sync::MutexGuard<'_, Clock> {
        self.clock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A call begins.
    pub fn begin(&self) {
        *self.clock() = Clock {
            since: Some(Instant::now()),
            ..Clock::default()
        };
    }

    /// The call is over.
    pub fn end(&self) {
        *self.clock() = Clock::default();
    }

    fn over(&self) -> bool {
        let c = self.clock();
        c.used + c.since.map_or(Duration::ZERO, |s| s.elapsed()) > TIME
    }

    /// Why it was stopped, if it went over a limit.
    pub fn broken(&self) -> Option<String> {
        if self.stop.load(Ordering::Relaxed) {
            Some(format!(
                "it did not come back within {} seconds and was stopped",
                TIME.as_secs()
            ))
        } else if self.full.load(Ordering::Relaxed) {
            Some(format!("it wanted more than {} MB of memory", MEMORY >> 20))
        } else {
            None
        }
    }

    /// The clock stands still until the guard is dropped.
    pub fn pause(self: &Arc<Self>) -> Pause {
        let mut c = self.clock();
        c.outside += 1;
        if let Some(s) = c.since.take() {
            c.used += s.elapsed();
        }
        drop(c);
        Pause(self.clone())
    }

    /// Has `store` stop when the time is over.
    pub fn guard<T>(self: &Arc<Self>, store: &mut Store<T>) {
        let watch = self.clone();
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(move |_| {
            if watch.over() {
                watch.stop.store(true, Ordering::Relaxed);
            }
            if watch.stop.load(Ordering::Relaxed) {
                return Err(wasmtime::Error::msg("out of time"));
            }
            Ok(UpdateDeadline::Continue(1))
        });
    }

    /// What `rx` brings from the extension's thread. `None` when the
    /// thread is gone, or does not stop: an extension that sleeps is not
    /// reached by [`Watch::guard`].
    pub fn wait<T>(&self, rx: &Receiver<T>) -> Option<T> {
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(t) => return Some(t),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) if self.over() => {
                    self.stop.store(true, Ordering::Relaxed);
                    return rx.recv_timeout(Duration::from_secs(1)).ok();
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

pub struct Pause(Arc<Watch>);

impl Drop for Pause {
    fn drop(&mut self) {
        let mut c = self.0.clock();
        c.outside = c.outside.saturating_sub(1);
        if c.outside == 0 {
            c.since = Some(Instant::now());
        }
    }
}

/// Counts the memory of all the modules an extension is made of.
pub struct Memory {
    used: usize,
    watch: Arc<Watch>,
}

impl Memory {
    pub fn new(watch: Arc<Watch>) -> Memory {
        Memory { used: 0, watch }
    }
}

impl wasmtime::ResourceLimiter for Memory {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let used = self.used + desired.saturating_sub(current);
        if used > MEMORY {
            self.watch.full.store(true, Ordering::Relaxed);
            return Ok(false);
        }
        self.used = used;
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= 1_000_000)
    }

    fn instances(&self) -> usize {
        200
    }

    fn tables(&self) -> usize {
        200
    }

    fn memories(&self) -> usize {
        50
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmtime::ResourceLimiter as _;

    #[test]
    fn waiting_for_the_host_does_not_count() {
        let watch = Arc::new(Watch::default());
        watch.begin();
        let outer = watch.pause();
        let inner = watch.pause();
        std::thread::sleep(Duration::from_millis(30));
        drop(inner);
        assert!(watch.clock().since.is_none());
        assert!(watch.clock().used < Duration::from_millis(30));
        drop(outer);
        assert!(watch.clock().since.is_some());
        assert!(!watch.over());
        watch.end();
        assert!(watch.clock().since.is_none());
    }

    #[test]
    fn the_memory_of_all_modules_counts() {
        let watch = Arc::new(Watch::default());
        let mut m = Memory::new(watch.clone());
        assert!(m.memory_growing(0, MEMORY / 2, None).unwrap());
        assert!(m.memory_growing(0, MEMORY / 2, None).unwrap());
        assert!(watch.broken().is_none());
        assert!(!m.memory_growing(0, 65536, None).unwrap());
        assert!(watch.broken().unwrap().contains("512 MB"));
    }
}
