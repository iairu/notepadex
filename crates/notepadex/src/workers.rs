//! A few background threads that share the work of many open documents.
//!
//! One thread (or one program) for each document is fine for ten of them.
//! For a thousand it leaves no processor to the window: it stands still for
//! seconds. Work there is one of for each document or folder goes through
//! here instead: it waits in a line, and [`count`] threads take it from
//! there, so at least one processor is always free for the typing.
//!
//! Work that may wait for something other than a processor for long (a
//! server that does not answer) is not for here: it would hold up the rest.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send>;

/// The most threads, however many processors there are: the rest is for the
/// window, the language servers and other programs.
const MOST: usize = 6;

#[derive(Default)]
struct Line {
    jobs: Mutex<VecDeque<Job>>,
    more: Condvar,
}

/// How many threads a computer with `processors` gets.
fn count(processors: usize) -> usize {
    processors.saturating_sub(1).clamp(1, MOST)
}

/// Does `job` on one of the threads, after what was asked for before.
pub fn run(job: impl FnOnce() + Send + 'static) {
    static LINE: OnceLock<&'static Line> = OnceLock::new();
    let line = *LINE.get_or_init(|| {
        let line: &'static Line = Box::leak(Box::default());
        let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
        for n in 0..count(processors) {
            let _ = std::thread::Builder::new()
                .name(format!("worker {n}"))
                .spawn(move || work(line));
        }
        line
    });
    let mut jobs = line.jobs.lock().unwrap_or_else(|e| e.into_inner());
    jobs.push_back(Box::new(job));
    drop(jobs);
    line.more.notify_one();
}

fn work(line: &Line) {
    loop {
        let mut jobs = line.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let job = loop {
            match jobs.pop_front() {
                Some(job) => break job,
                None => jobs = line.more.wait(jobs).unwrap_or_else(|e| e.into_inner()),
            }
        };
        drop(jobs);
        // a panic in one is not the end of the others
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    }
}

/// Texts up to this many bytes are gone through within the frame that needs
/// something of them, longer ones on another thread ([`Making`]).
pub const SMALL: usize = 256 << 10;

/// Something made of a long text on a thread of its own, while the window
/// goes on.
pub struct Making<T>(std::sync::mpsc::Receiver<T>);

impl<T: Send + 'static> Making<T> {
    /// Begins `work`, which wakes the window when it is done. The web app
    /// has no other thread, and does it at once.
    pub fn start(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Making<T> {
        let (send, done) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        crate::platform::on_thread(move || {
            // (nobody waits for it any more, or it failed: see `take`)
            let _ = send.send(work());
            ctx.request_repaint();
        });
        Making(done)
    }

    /// Waits for the work, for a limited time. False: it still goes on.
    pub fn wait(self, longest: std::time::Duration) -> bool {
        use std::sync::mpsc::RecvTimeoutError;
        !matches!(self.0.recv_timeout(longest), Err(RecvTimeoutError::Timeout))
    }

    /// What was made, once: `None` until it is there, `Some(None)` when the
    /// work failed.
    pub fn take(&self) -> Option<Option<T>> {
        use std::sync::mpsc::TryRecvError;
        match self.0.try_recv() {
            Ok(made) => Some(Some(made)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

impl<T> std::fmt::Debug for Making<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Making(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn one_processor_stays_free() {
        assert_eq!(count(1), 1);
        assert_eq!(count(2), 1);
        assert_eq!(count(4), 3);
        assert_eq!(count(64), MOST);
    }

    #[test]
    fn what_is_made_comes_once() {
        let ctx = egui::Context::default();
        let wait = |m: &Making<u8>| loop {
            if let Some(made) = m.take() {
                return made;
            }
            std::thread::yield_now();
        };
        assert_eq!(wait(&Making::start(&ctx, || 7)), Some(7));
        assert_eq!(wait(&Making::start(&ctx, || panic!("on purpose"))), None);
    }

    #[test]
    fn many_jobs_share_a_few_threads() {
        let (send, done) = std::sync::mpsc::channel();
        for n in 0..500 {
            let send = send.clone();
            run(move || {
                // a job that fails does not take its thread along
                if n % 100 == 7 {
                    panic!("job {n} fails, as it should");
                }
                let _ = send.send((n, std::thread::current().id()));
            });
        }
        drop(send);
        let all: Vec<_> = done.iter().collect();
        assert_eq!(all.len(), 495);
        let threads: HashSet<_> = all.iter().map(|(_, t)| *t).collect();
        assert!(threads.len() <= MOST);
    }
}
