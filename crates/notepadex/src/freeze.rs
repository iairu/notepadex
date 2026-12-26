//! Notices when the window hangs, and records what was running.
//!
//! A panic leaves a report by itself ([`crate::crash`]); a window that
//! stops answering does not. So the window's thread says what it is doing
//! ([`doing`]; every [`crate::crash::part`] does), and a second thread looks
//! at that every [`TICK`]. Work that takes longer than [`FROZEN`] without a
//! break gets a report in the same folder, with what ran and for how long,
//! and with the place in the code:
//!
//! * The second thread copies the stack of the window's thread at each look
//!   (`nex_profile::stack`), from [`LOOKED_AT`] on, and works out the calls
//!   once it is a freeze. A shipped program has a table of its functions
//!   for that (`nex_profile::names`).
//! * It is written while the window hangs, so it is there when the user
//!   ends the program. The next start then shows it, as after a crash.
//! * When the window answers again, the report gets the time it took. After
//!   [`TOLD`] the status bar says so (once in a run).
//! * Closing counts too ([`closing`]), until the window is gone. What then
//!   still waits for other programs to end may take [`UNSEEN`].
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
//! seconds, the first time it runs; `closing:6` does it at the end.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use std::borrow::Cow;
use std::time::Duration;

/// How often the watching thread looks.
const TICK: Duration = Duration::from_millis(250);
/// Work that takes this long is a freeze. Windows itself says "not
/// responding" after five seconds.
const FROZEN: Duration = Duration::from_secs(1);
/// From here on it is likely to become one: the stack is copied.
const LOOKED_AT: Duration = Duration::from_millis(500);
/// A freeze this long is worth a word in the status bar.
const TOLD: Duration = Duration::from_secs(3);
/// The same as [`FROZEN`], once the window is gone and NotepadEX ends.
const UNSEEN: Duration = Duration::from_secs(10);
/// The stacks of one freeze that are looked at: a minute.
const STACKS: u32 = 240;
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
    /// `at`.
    fn look(&mut self, serial: u64, at: String, since: Duration) {
        if self.serial != serial {
            *self = Tally {
                serial,
                ..Default::default()
            };
        } else {
            self.took += since;
        }
        let known = self.seen.iter_mut().find(|(s, _)| *s == at);
        if let Some((_, n)) = known {
            *n += 1;
        } else if self.seen.len() < SAMPLES {
            self.seen.push((at, 1));
        }
    }

    /// The time between two looks: `waited`, and before that `worked` on
    /// the report.
    fn between(waited: Duration, worked: Duration) -> Duration {
        // more than that and the computer slept, or this thread did not get
        // its turn
        waited.min(TICK * 2) + worked.min(TICK * 40)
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

/// What the stacks of a freeze say.
#[cfg(not(target_arch = "wasm32"))]
mod stacks {
    use nex_profile::stack::{At, Copied, Place, Walker, Watched, ROOM};

    #[derive(Default)]
    pub struct Stacks {
        /// Copied before it was a freeze.
        copies: Vec<Copied>,
        /// The calls, the innermost first, and at how many looks.
        seen: Vec<(Vec<At>, u32)>,
        looks: u32,
        walker: Option<Walker>,
    }

    /// The outcome.
    #[derive(Default)]
    pub struct Found {
        /// The function that everything else ran in; empty when the stack
        /// could not be read.
        pub function: String,
        /// The same with its file and line.
        pub place: String,
        /// The call stack.
        pub stack: String,
    }

    impl Stacks {
        /// Looks at `thread`. `freeze`: it is one, so the copies are worth
        /// the work.
        pub fn look(&mut self, thread: Option<&Watched>, freeze: bool) {
            if self.looks < super::STACKS {
                let copy = thread.and_then(|t| t.copy(ROOM));
                self.looks += u32::from(copy.is_some());
                self.copies.extend(copy);
            }
            if !freeze {
                return;
            }
            for c in std::mem::take(&mut self.copies) {
                let calls = self.walker.get_or_insert_default().calls(&c);
                match self.seen.iter_mut().find(|(s, _)| *s == calls) {
                    Some((_, n)) => *n += 1,
                    None => self.seen.push((calls, 1)),
                }
            }
        }

        pub fn found(&mut self) -> Found {
            let Some(walker) = &mut self.walker else {
                return Found::default();
            };
            let all: Vec<_> = self
                .seen
                .iter()
                .map(|(s, n)| (walker.places(s).concat(), *n))
                .collect();
            sum_up(&all)
        }
    }

    /// `all`: the functions of each stack, the innermost first, and how
    /// often it was seen.
    pub fn sum_up(all: &[(Vec<Place>, u32)]) -> Found {
        let looks: u32 = all.iter().map(|(_, n)| n).sum();
        let count = |p: &Place| -> u32 {
            let same = |q: &Place| q.name == p.name;
            let with = all.iter().filter(|(s, _)| s.iter().any(same));
            with.map(|(_, n)| n).sum()
        };
        // the last one of those seen most often
        let Some((typical, times)) = all.iter().max_by_key(|(_, n)| *n) else {
            return Found::default();
        };
        // What runs inside changes from look to look. The innermost
        // function of ours that was there most of the time is where it hung.
        let ours = |p: &&Place| p.file.starts_with("crates/");
        let main = typical
            .iter()
            .filter(ours)
            .find(|p| count(p) * 10 >= looks * 6)
            .or_else(|| typical.iter().find(|p| !p.name.is_empty()))
            .or(typical.first());
        let mut stack = format!("Call stack (at {times} of {looks} looks), the innermost first:\n");
        for (i, p) in typical.iter().enumerate() {
            stack += &format!("{i:>4}: {}\n", text(p));
        }
        Found {
            function: main.map(name).unwrap_or_default(),
            place: main.map(text).unwrap_or_default(),
            stack,
        }
    }

    fn name(p: &Place) -> String {
        if p.name.is_empty() {
            return format!("{}+{:#x}", p.module, p.offset);
        }
        // one that was put into another has but its last name on Linux
        let file = p.file.rsplit('/').next().unwrap_or_default();
        match file.strip_suffix(".rs") {
            Some(file) if !p.name.contains("::") => format!("{file}::{}", p.name),
            _ => p.name.clone(),
        }
    }

    fn text(p: &Place) -> String {
        let name = name(p);
        if p.name.is_empty() {
            name
        } else if p.file.is_empty() {
            format!("{name} ({})", p.module)
        } else if p.line == 0 {
            format!("{name} ({})", p.file)
        } else {
            format!("{name} ({}:{})", p.file, p.line)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::stacks::{Found, Stacks};
    use super::*;
    use crate::crash::report;
    use nex_profile::stack::Watched;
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
        end: End,
        /// The piece of work that the watching thread looked at last, and
        /// when that was over.
        looked_at: u64,
        ended: Option<Instant>,
    }

    impl Now {
        /// This piece of work is over.
        fn done(&mut self) {
            if self.looked_at == self.serial && self.ended.is_none() {
                self.ended = Some(Instant::now());
            }
        }
    }

    /// How far closing got.
    #[derive(Clone, Copy, PartialEq)]
    enum End {
        No,
        Closing,
        /// The window is gone.
        Unseen,
        /// The program is about to end by itself.
        Over,
    }

    static NOW: Mutex<Now> = Mutex::new(Now {
        running: Vec::new(),
        serial: 0,
        waiting: 0,
        asleep: false,
        end: End::No,
        looked_at: 0,
        ended: None,
    });
    static WORK: Condvar = Condvar::new();
    /// The open tabs, and the characters of the active one.
    static DOCUMENTS: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));
    static WINDOW: OnceLock<egui::Context> = OnceLock::new();
    /// A freeze is over that the user was not told about.
    static OVER: AtomicBool = AtomicBool::new(false);
    /// There is a report that says the freeze goes on.
    static OPEN: AtomicBool = AtomicBool::new(false);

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
                let mut n = now();
                n.running.pop();
                if n.running.is_empty() {
                    n.done();
                }
            }
        }
    }

    fn end(how: End, running: &'static str) {
        if !WATCHED.get() {
            return;
        }
        let mut n = now();
        n.end = how;
        n.done();
        n.serial += 1;
        n.running.clear();
        if !running.is_empty() {
            n.running.push(running.into());
        }
        n.asleep = false;
        WORK.notify_one();
    }

    /// NotepadEX closes: from here on until [`out_of_sight`], all that the
    /// window's thread does is closing.
    pub fn closing() {
        end(End::Closing, "closing");
        on_request("closing");
    }

    /// The window is gone. What is left to do may take longer.
    pub fn out_of_sight() {
        end(End::Unseen, "ending");
    }

    /// The window is back: something is to be asked before it closes.
    pub fn in_sight() {
        end(End::No, "");
    }

    /// The program ends now, by itself: a freeze is over, too.
    pub fn over() {
        end(End::Over, "");
        let since = Instant::now();
        // (nobody sees this: the window is gone)
        while OPEN.load(Relaxed) && since.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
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
        let thread = Watched::this_thread();
        let _ = std::thread::Builder::new()
            .name("freeze watch".into())
            .spawn(move || watch(window, thread));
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

    /// A piece of work that takes long.
    struct Work {
        tally: Tally,
        end: End,
        stacks: Stacks,
        /// Once it is a freeze.
        report: Option<report::Freeze>,
        /// No report: there is one of the same, or there are enough.
        known: bool,
    }

    impl Work {
        fn new(serial: u64, end: End) -> Work {
            Work {
                tally: Tally {
                    serial,
                    ..Default::default()
                },
                end,
                stacks: Stacks::default(),
                report: None,
                known: false,
            }
        }

        fn write(&mut self, over: bool) -> Found {
            let found = self.stacks.found();
            if let Some(report) = &self.report {
                let error = error(self.tally.took, self.end, over, &found.function);
                report.write(&error, &details(&self.tally, &found), over);
                OPEN.store(!over, Relaxed);
            }
            found
        }

        /// The end of it. Whether it was long enough to tell the user.
        fn finish(mut self) -> bool {
            if self.report.is_none() {
                return false;
            }
            self.write(true);
            self.tally.took >= TOLD && self.end == End::No
        }
    }

    fn watch(window: pump::Thread, thread: Option<Watched>) {
        let mut work = Work::new(0, End::No);
        let mut written = 0;
        let mut told = false;
        // the parts and the functions that hung
        let mut parts: Vec<String> = Vec::new();
        let mut functions: Vec<String> = Vec::new();
        // since when this thread waits, and how long it worked before
        let mut last = Instant::now();
        let mut worked = Duration::ZERO;
        let mut looked = last;
        loop {
            // what runs now; None: nothing, or it waits for the user
            let (at, end, ended) = {
                let mut n = now();
                let ended = n.ended.take();
                if n.running.is_empty() && work.report.is_none() {
                    // (what was copied of the work before)
                    work.stacks = Stacks::default();
                    while n.running.is_empty() {
                        n.asleep = true;
                        n = WORK.wait(n).unwrap_or_else(|e| e.into_inner());
                    }
                    last = Instant::now();
                }
                let busy = !n.running.is_empty() && n.waiting == 0;
                n.looked_at = if busy { n.serial } else { 0 };
                let at = busy.then(|| (n.serial, n.running.join(" > ")));
                (at, n.end, ended)
            };
            let since = Tally::between(last.elapsed(), worked);
            let before = std::mem::replace(&mut looked, Instant::now());
            let serial = at.as_ref().map(|(s, _)| *s);
            if serial != Some(work.tally.serial) {
                // from the last look to its end
                let rest = ended.map_or(Duration::ZERO, |t| t.saturating_duration_since(before));
                work.tally.took += rest.min(TICK * 40);
                let before = std::mem::replace(&mut work, Work::new(serial.unwrap_or(0), end));
                if before.finish() && !std::mem::replace(&mut told, true) {
                    OVER.store(true, Relaxed);
                    if let Some(ctx) = WINDOW.get() {
                        ctx.request_repaint();
                    }
                }
            }
            if let Some((serial, at)) = at {
                let before = work.tally.took.as_secs();
                work.tally.look(serial, at, since);
                let took = work.tally.took;
                let limit = if end == End::Unseen { UNSEEN } else { FROZEN };
                if took >= limit && pump::answers(&window) {
                    // a box of a plugin, or of the system: what comes
                    // after it counts from the start
                    std::mem::replace(&mut work, Work::new(serial, end)).finish();
                } else if work.known || took < limit - (FROZEN - LOOKED_AT) {
                    // nothing to write (yet)
                } else if took < limit {
                    work.stacks.look(thread.as_ref(), false);
                } else if work.report.is_some() {
                    work.stacks.look(thread.as_ref(), true);
                    // the time so far, in case the program is ended
                    if took.as_secs() / 5 != before / 5 {
                        work.write(false);
                    }
                } else if written == PER_RUN {
                    work.known = true;
                } else {
                    let part = work.tally.by_time()[0].0.clone();
                    let new = !parts.contains(&part);
                    if new {
                        // At once, without the stack: to read that takes a
                        // moment, and it needs the system's locks, which
                        // the window's thread may hold.
                        work.report = report::Freeze::new(written);
                        work.write(false);
                    }
                    work.stacks.look(thread.as_ref(), true);
                    let function = work.stacks.found().function;
                    if new || !(function.is_empty() || functions.contains(&function)) {
                        if work.report.is_none() {
                            work.report = report::Freeze::new(written);
                        }
                        work.write(false);
                        written += 1;
                        parts.push(part);
                        functions.push(function);
                    }
                    work.known = work.report.is_none();
                }
            }
            last = Instant::now();
            worked = last - looked;
            // `over` does not wait for the next look
            let n = now();
            if n.end != End::Over {
                drop(WORK.wait_timeout_while(n, TICK, |n| n.end != End::Over));
            }
        }
    }

    fn error(took: Duration, end: End, over: bool, function: &str) -> String {
        let s = took.as_secs_f32();
        let mut text = match (end, over) {
            (End::No, true) => format!("The window did not respond for {s:.1} seconds"),
            (End::No, false) => {
                format!("The window stopped responding (for {s:.0} seconds so far)")
            }
            (_, true) => format!("NotepadEX took {s:.1} seconds to close"),
            (_, false) => format!("NotepadEX did not finish closing (for {s:.0} seconds so far)"),
        };
        if !function.is_empty() {
            text += &format!(", in {function}");
        }
        text
    }

    fn details(tally: &Tally, found: &Found) -> report::Details {
        let looks: u32 = tally.seen.iter().map(|(_, n)| n).sum();
        let seen = tally.by_time();
        report::Details {
            part: seen.first().map(|(s, _)| s.clone()).unwrap_or_default(),
            place: match &found.place {
                p if p.is_empty() => "not known".to_owned(),
                p => p.clone(),
            },
            documents: format!(
                "{} open, the active one has {} characters",
                DOCUMENTS.0.load(Relaxed),
                DOCUMENTS.1.load(Relaxed)
            ),
            running: seen
                .iter()
                .map(|(s, n)| format!("{:>4}%  {s}\n", n * 100 / looks.max(1)))
                .collect(),
            stack: found.stack.clone(),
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

#[cfg(not(target_arch = "wasm32"))]
pub use imp::{closing, in_sight, install, on_request, out_of_sight, over};
pub use imp::{doing, frame};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_work_is_a_freeze_and_frames_are_not() {
        let mut t = Tally::default();
        // frames, each its own piece of work
        for serial in 1..100 {
            t.look(serial, "window".into(), TICK);
            assert!(t.took < FROZEN);
        }
        let looks = (FROZEN.as_millis() / TICK.as_millis()) as u32;
        for i in 0..=looks {
            let at = if i < 2 { "window" } else { "window > command" };
            t.look(100, at.into(), TICK);
            assert_eq!(t.took >= FROZEN, i == looks, "look {i}");
        }
        assert_eq!(t.by_time()[0].0, "window > command");
        t.look(101, "window".into(), TICK);
        assert!(t.took < FROZEN, "the next frame");
        assert_eq!(t.seen.len(), 1);
    }

    #[test]
    fn a_computer_that_slept_did_not_freeze() {
        let mut t = Tally::default();
        t.look(1, "window".into(), TICK);
        let night = Duration::from_secs(8 * 3600);
        t.look(1, "window".into(), Tally::between(night, Duration::ZERO));
        assert!(t.took < FROZEN);
    }

    #[test]
    fn the_place_is_the_function_of_ours_that_was_always_there() {
        use nex_profile::stack::Place;
        let place = |name: &str, file: &str, line| Place {
            module: "notepadex.exe".into(),
            name: name.into(),
            file: file.into(),
            line,
            offset: 0x10,
        };
        let system = Place {
            module: "ntdll.dll".into(),
            name: "NtWaitForSingleObject".into(),
            ..Default::default()
        };
        let compare = place(
            "notepadex::compare::lines",
            "crates/notepadex/src/compare.rs",
            8,
        );
        let main = place("notepadex::main", "crates/notepadex/src/main.rs", 1);
        let helper = |n| {
            place(
                &format!("nex_core::helper{n}"),
                "crates/nex-core/src/h.rs",
                n,
            )
        };
        // a loop that calls this and that
        let all: Vec<_> = (0..4)
            .map(|n| (vec![helper(n), compare.clone(), main.clone()], 1))
            .collect();
        let found = stacks::sum_up(&all);
        assert_eq!(found.function, "notepadex::compare::lines");
        assert_eq!(
            found.place,
            "notepadex::compare::lines (crates/notepadex/src/compare.rs:8)"
        );
        // a wait: the system's function is in the stack, ours is the place
        let found = stacks::sum_up(&[(vec![system, compare, main], 5)]);
        assert_eq!(found.function, "notepadex::compare::lines");
        assert!(found
            .stack
            .contains("   0: NtWaitForSingleObject (ntdll.dll)\n"));
        assert!(found.stack.starts_with("Call stack (at 5 of 5 looks)"));
        let short = place("lines", "crates/notepadex/src/compare.rs", 8);
        assert_eq!(
            stacks::sum_up(&[(vec![short], 1)]).function,
            "compare::lines"
        );
        // no names at all: at least where in the program
        let unknown = Place {
            module: "notepadex.exe".into(),
            offset: 0x1234,
            ..Default::default()
        };
        assert_eq!(
            stacks::sum_up(&[(vec![unknown], 1)]).place,
            "notepadex.exe+0x1234"
        );
        assert_eq!(stacks::sum_up(&[]).place, "");
    }
}
