//! Notices when the window hangs, and records what was running.
//!
//! A panic leaves a report by itself ([`crate::crash`]); a window that
//! stops answering does not. So the window's thread says what it is doing
//! ([`doing`]; every [`crate::crash::part`] does), and a second thread looks
//! at that every [`TICK`]. Work that takes longer than [`FROZEN`] without a
//! break gets a report in the same folder, with what ran and for how long:
//!
//! * It is written while the window hangs, so it is there when the user
//!   ends the program. The next start then shows it, as after a crash.
//! * When the window answers again, the report gets the time it took, and
//!   the status bar says so (once in a run).
//!
//! A box that waits for the user is no freeze. The system's file and
//! message boxes say so themselves (crate `nex-dialogs`); on Windows, where
//! Notepad++ plugins show boxes of their own, a window that still takes
//! messages is not frozen either.
//!
//! The time the computer sleeps does not count. While nothing is drawn, the
//! second thread sleeps too.
//!
//! Development hook: `NOTEPADEX_FREEZE=command:6` makes that part take six
//! seconds, the first time it runs.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use std::borrow::Cow;
use std::time::Duration;

/// How often the watching thread looks.
const TICK: Duration = Duration::from_millis(250);
/// Work that takes this long is a freeze. Windows itself says "not
/// responding" after five seconds.
const FROZEN: Duration = Duration::from_secs(3);
/// Different things that were running, in one report.
const SAMPLES: usize = 30;

/// Counts how long the same piece of work has been going on.
#[derive(Default)]
struct Tally {
    /// Which piece of work, by its number.
    serial: u64,
    took: Duration,
    /// What was running, and at how many looks.
    seen: Vec<(String, u32)>,
}

impl Tally {
    /// A look, `since` after the one before: work number `serial` is at
    /// `at`. Whether it is a freeze by now.
    fn look(&mut self, serial: u64, at: String, since: Duration) -> bool {
        if self.serial != serial {
            *self = Tally {
                serial,
                ..Default::default()
            };
        } else {
            // more than that and the computer slept, or this thread did
            // not get its turn
            self.took += since.min(TICK * 2);
        }
        let known = self.seen.iter_mut().find(|(s, _)| *s == at);
        if let Some((_, n)) = known {
            *n += 1;
        } else if self.seen.len() < SAMPLES {
            self.seen.push((at, 1));
        }
        self.took >= FROZEN
    }

    /// What ran most of the time, then the rest.
    fn by_time(&self) -> Vec<&(String, u32)> {
        let mut seen: Vec<_> = self.seen.iter().collect();
        seen.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        seen
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    //! The web app has one thread: nobody could watch it.
    use super::*;

    pub struct Doing;

    pub fn doing(_what: impl Into<Cow<'static, str>>) -> Doing {
        Doing
    }

    pub fn frame(_app: &mut crate::app::App, _ctx: &egui::Context) {}
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use crate::crash::report;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
    use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
    use std::time::Instant;

    /// Reports of one run, so that they leave room for those of crashes.
    const PER_RUN: usize = 3;

    /// What the window's thread is doing.
    struct Now {
        /// The innermost last. Empty between frames.
        running: Vec<Cow<'static, str>>,
        /// The number of this piece of work: from an empty `running` to
        /// the next.
        serial: u64,
        /// Boxes that wait for the user.
        waiting: usize,
        /// The watching thread sleeps until there is work.
        asleep: bool,
    }

    static NOW: Mutex<Now> = Mutex::new(Now {
        running: Vec::new(),
        serial: 0,
        waiting: 0,
        asleep: false,
    });
    static WORK: Condvar = Condvar::new();
    /// The open tabs, and the characters of the active one.
    static DOCUMENTS: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));
    static WINDOW: OnceLock<egui::Context> = OnceLock::new();
    /// A freeze is over that the user was not told about.
    static OVER: AtomicBool = AtomicBool::new(false);

    thread_local! {
        /// This is the window's thread.
        static WATCHED: Cell<bool> = const { Cell::new(false) };
    }

    fn now() -> MutexGuard<'static, Now> {
        NOW.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Until it is dropped, the window's thread does what was named.
    #[must_use]
    pub struct Doing(bool);

    /// Names what this thread does from here on. Never the name or the
    /// text of a document: it goes into the report.
    pub fn doing(what: impl Into<Cow<'static, str>>) -> Doing {
        if !WATCHED.get() {
            return Doing(false);
        }
        let mut n = now();
        if n.running.is_empty() {
            n.serial += 1;
        }
        n.running.push(what.into());
        if std::mem::take(&mut n.asleep) {
            WORK.notify_one();
        }
        Doing(true)
    }

    impl Drop for Doing {
        fn drop(&mut self) {
            if self.0 {
                now().running.pop();
            }
        }
    }

    /// Start of the program, on the window's thread.
    pub fn install() {
        WATCHED.set(true);
        rfd::on_wait(|waits| {
            if WATCHED.get() {
                let mut n = now();
                n.waiting = if waits {
                    n.waiting + 1
                } else {
                    n.waiting.saturating_sub(1)
                };
            }
        });
        let window = pump::this_thread();
        let _ = std::thread::Builder::new()
            .name("freeze watch".into())
            .spawn(move || watch(window));
    }

    /// Each frame.
    pub fn frame(app: &mut crate::app::App, ctx: &egui::Context) {
        let chars = app.tabs.get(app.active).map_or(0, |t| t.doc.len_chars());
        DOCUMENTS.0.store(app.tabs.len(), Relaxed);
        DOCUMENTS.1.store(chars, Relaxed);
        WINDOW.get_or_init(|| ctx.clone());
        if OVER.swap(false, Relaxed) {
            app.notify(
                ctx,
                "NotepadEX did not respond for a while. ? > Crash Reports... has what was running",
            );
        }
    }

    fn watch(window: pump::Thread) {
        let mut tally = Tally::default();
        // the report of the freeze going on
        let mut open: Option<report::Freeze> = None;
        let mut written = 0;
        let mut reported: Vec<String> = Vec::new();
        let mut last = Instant::now();
        loop {
            // what runs now; None: nothing, or it waits for the user
            let at = {
                let mut n = now();
                if n.running.is_empty() && open.is_none() {
                    while n.running.is_empty() {
                        n.asleep = true;
                        n = WORK.wait(n).unwrap_or_else(|e| e.into_inner());
                    }
                    last = Instant::now();
                }
                let busy = !n.running.is_empty() && n.waiting == 0;
                busy.then(|| (n.serial, n.running.join(" > ")))
            };
            let since = std::mem::replace(&mut last, Instant::now()).elapsed();
            let same = at.as_ref().is_some_and(|(s, _)| *s == tally.serial);
            if !same {
                if let Some(report) = open.take() {
                    report.write(&error(&tally, true), &details(&tally), true);
                    if written == 1 {
                        OVER.store(true, Relaxed);
                        if let Some(ctx) = WINDOW.get() {
                            ctx.request_repaint();
                        }
                    }
                }
                tally = Tally::default();
            }
            if let Some((serial, at)) = at {
                let before = tally.took.as_secs();
                if tally.look(serial, at, since) {
                    if pump::answers(&window) {
                        // a box of a plugin, or of the system: what comes
                        // after it counts from the start
                        if let Some(report) = open.take() {
                            report.write(&error(&tally, true), &details(&tally), true);
                        }
                        tally = Tally {
                            serial,
                            ..Default::default()
                        };
                    } else if let Some(report) = &open {
                        // the time so far, in case the program is ended
                        if tally.took.as_secs() / 5 != before / 5 {
                            report.write(&error(&tally, false), &details(&tally), false);
                        }
                    } else if written < PER_RUN {
                        let main = tally.by_time()[0].0.clone();
                        if !reported.contains(&main) {
                            if let Some(report) = report::Freeze::new(written) {
                                report.write(&error(&tally, false), &details(&tally), false);
                                open = Some(report);
                                written += 1;
                                reported.push(main);
                            }
                        }
                    }
                }
            }
            std::thread::sleep(TICK);
        }
    }

    fn error(tally: &Tally, over: bool) -> String {
        let s = tally.took.as_secs_f32();
        if over {
            format!("The window did not respond for {s:.1} seconds")
        } else {
            format!("The window stopped responding (for {s:.0} seconds so far)")
        }
    }

    fn details(tally: &Tally) -> report::Details {
        let looks: u32 = tally.seen.iter().map(|(_, n)| n).sum();
        let seen = tally.by_time();
        report::Details {
            part: seen.first().map(|(s, _)| s.clone()).unwrap_or_default(),
            documents: format!(
                "{} open, the active one has {} characters",
                DOCUMENTS.0.load(Relaxed),
                DOCUMENTS.1.load(Relaxed)
            ),
            running: seen
                .iter()
                .map(|(s, n)| format!("{:>4}%  {s}\n", n * 100 / looks.max(1)))
                .collect(),
        }
    }

    /// `NOTEPADEX_FREEZE=part:seconds`: `part` takes that long, once.
    pub fn on_request(name: &str) {
        static WANTED: OnceLock<Option<(String, f64)>> = OnceLock::new();
        static DONE: AtomicBool = AtomicBool::new(false);
        let wanted = WANTED.get_or_init(|| {
            let v = std::env::var("NOTEPADEX_FREEZE").ok()?;
            let (part, seconds) = v.rsplit_once(':')?;
            Some((part.to_owned(), seconds.parse().ok()?))
        });
        if let Some((part, seconds)) = wanted {
            if part == name && !DONE.swap(true, Relaxed) {
                std::thread::sleep(Duration::from_secs_f64(*seconds));
            }
        }
    }

    /// Whether a thread that is busy still answers its windows, because a
    /// box with a message loop of its own is open.
    #[cfg(not(windows))]
    mod pump {
        pub struct Thread;

        pub fn this_thread() -> Thread {
            Thread
        }

        pub fn answers(_: &Thread) -> bool {
            false
        }
    }

    #[cfg(windows)]
    mod pump {
        use windows_sys::core::BOOL;
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumThreadWindows, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_NULL,
        };

        pub struct Thread(u32);

        pub fn this_thread() -> Thread {
            // SAFETY: no conditions
            Thread(unsafe { GetCurrentThreadId() })
        }

        unsafe extern "system" fn first(window: HWND, found: LPARAM) -> BOOL {
            // SAFETY: `answers` passes a place for a window
            unsafe { *(found as *mut HWND) = window };
            0
        }

        pub fn answers(thread: &Thread) -> bool {
            let mut window: HWND = std::ptr::null_mut();
            // SAFETY: `first` writes to `window` during the call only.
            // WM_NULL does nothing; it is answered when the thread takes
            // messages.
            unsafe {
                EnumThreadWindows(thread.0, Some(first), &raw mut window as LPARAM);
                !window.is_null()
                    && SendMessageTimeoutW(
                        window,
                        WM_NULL,
                        0,
                        0,
                        SMTO_ABORTIFHUNG,
                        100,
                        std::ptr::null_mut(),
                    ) != 0
            }
        }
    }
}

pub use imp::{doing, frame};
#[cfg(not(target_arch = "wasm32"))]
pub use imp::{install, on_request};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_work_is_a_freeze_and_frames_are_not() {
        let mut t = Tally::default();
        // frames, each its own piece of work
        for serial in 1..100 {
            assert!(!t.look(serial, "window".into(), TICK));
        }
        let looks = (FROZEN.as_millis() / TICK.as_millis()) as u32;
        for i in 0..=looks {
            let at = if i < 2 { "window" } else { "window > command" };
            assert_eq!(t.look(100, at.into(), TICK), i == looks, "look {i}");
        }
        assert_eq!(t.by_time()[0].0, "window > command");
        assert!(!t.look(101, "window".into(), TICK), "the next frame");
        assert_eq!(t.seen.len(), 1);
    }

    #[test]
    fn a_computer_that_slept_did_not_freeze() {
        let mut t = Tally::default();
        t.look(1, "window".into(), TICK);
        assert!(!t.look(1, "window".into(), Duration::from_secs(8 * 3600)));
    }
}
