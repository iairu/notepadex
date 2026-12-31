//! Small questions to the disk that the window has to have answered at once,
//! such as whether a file is there, without ever waiting long for them.
//!
//! A network drive whose server is gone answers nothing for a minute or
//! more. What opens, saves or watches files works on other threads
//! ([`crate::opening`], [`crate::saving`], [`crate::file_watch`]). For the
//! rest there is [`ask`]:
//!
//! * A question about a disk of this computer is asked directly.
//! * One about any other drive is asked by another thread, and the window
//!   waits [`PATIENCE`] for it.
//! * A drive that did not answer in that time is *silent*: until it does,
//!   the window asks it nothing more. So a dead drive costs the window one
//!   short wait, however many questions there are.
//! * An answer that comes late, from a drive that is only slow, is kept for
//!   [`KEEP`]. The window is drawn again then, and has it when it asks the
//!   same once more.
//! * For a command the user gave, the window waits [`COMMAND_PATIENCE`].
//!
//! A disk of this computer can take seconds as well, when another program or
//! a virus scanner keeps it busy. A command waits for it, but what the window
//! does by itself does not: what it looks at again and again it asks with
//! [`Look`], [`facts`] or [`elsewhere`], which have another thread look, on
//! any disk. The test `uitest::idle_disk` finds what forgets that.
//!
//! What gets None goes on without the answer, and does not keep that as if
//! it was one.
//!
//! [`COMMAND_PATIENCE`]: desktop::COMMAND_PATIENCE
//! [`KEEP`]: desktop::KEEP
//!
//! Other threads may wait: there [`ask`] just asks. So does the web app,
//! which has no drives.

use std::path::Path;

/// How long the window waits for a drive.
pub const PATIENCE: std::time::Duration = std::time::Duration::from_millis(100);

/// The answer of `work`, which looks at `path` or at files near it. None
/// when their drive does not answer now. The same `work` has to give the same
/// answer for a path, whatever it was given besides.
pub fn ask<T: Clone + Send + 'static>(
    path: &Path,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    #[cfg(not(target_arch = "wasm32"))]
    return desktop::ask(path, work);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Some(work())
    }
}

/// The same for what may take long, such as reading a file. After None,
/// `late` gets the answer, on another thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn ask_or_later<T: Send + 'static>(
    path: &Path,
    work: impl FnOnce() -> T + Send + 'static,
    late: impl FnOnce(T) + Send + 'static,
) -> Option<T> {
    desktop::ask_or_later(path, work, late, true)
}

/// The answer of `work`, which looks at `path`, before there is a window:
/// nothing shows yet that the program waits, so it does that for `patience`
/// at most. None when the drive did not answer.
#[cfg(not(target_arch = "wasm32"))]
pub fn in_time<T: Send + 'static>(
    path: &Path,
    patience: std::time::Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    desktop::in_time(path, patience, work)
}

pub fn exists(path: &Path) -> Option<bool> {
    let p = path.to_path_buf();
    ask(path, move || nex_core::fs::exists(&p))
}

pub fn is_file(path: &Path) -> Option<bool> {
    let p = path.to_path_buf();
    ask(path, move || nex_core::fs::is_file(&p))
}

pub fn is_dir(path: &Path) -> Option<bool> {
    let p = path.to_path_buf();
    ask(path, move || nex_core::fs::is_dir(&p))
}

/// The bytes of a small file; None when it cannot be read now.
pub fn read(path: &Path) -> Option<Vec<u8>> {
    let p = path.to_path_buf();
    ask(path, move || nex_core::fs::read(&p).ok()).flatten()
}

/// The text of a small file; None when it cannot be read now.
pub fn read_to_string(path: &Path) -> Option<String> {
    let p = path.to_path_buf();
    let text = move || String::from_utf8(nex_core::fs::read(&p).ok()?).ok();
    ask(path, text).flatten()
}

/// The time and size of a file, if its drive says so.
pub fn stamp(path: &Path) -> crate::file_watch::Stamp {
    let p = path.to_path_buf();
    ask(path, move || crate::app::file_stamp(&p)).flatten()
}

/// The real name of `path`; `path` itself when it has none or its drive does
/// not answer.
pub fn real(path: &Path) -> std::path::PathBuf {
    let p = path.to_path_buf();
    let real = ask(path, move || nex_core::fs::canonicalize(&p).ok());
    real.flatten().unwrap_or_else(|| path.to_path_buf())
}

/// Whether the drive of `path` answers now. Asked before a command changes
/// something there on the window's thread.
pub fn answers(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // (what it answered before says nothing about now)
        let p = path.to_path_buf();
        desktop::ask_or_later(path, move || p.exists(), |_| (), false).is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        true
    }
}

/// The same, as an error for the user.
pub fn check(path: &Path) -> Result<(), String> {
    answers(path).then_some(()).ok_or_else(|| silent(path))
}

/// What the user is told of a file whose drive does not answer.
pub fn silent(path: &Path) -> String {
    format!("The drive of \"{}\" does not answer.", path.display())
}

/// Says so in a message box. Whether the command has to stop there.
pub fn refuses(app: &mut crate::app::App, path: &Path) -> bool {
    let checked = check(path);
    if let Err(e) = &checked {
        app.dialogs.message("Drive not available", e.clone());
    }
    checked.is_err()
}

/// The answer of `work`, which looks at `path`, from the thread that does this
/// for its disk, whatever disk that is. The window waits `patience` for it,
/// and not at all while that thread is stuck. After None `late` gets the
/// answer, on that thread, and says whether the window has to be drawn again.
pub fn elsewhere<T: Send + 'static>(
    path: &Path,
    patience: std::time::Duration,
    work: impl FnOnce() -> T + Send + 'static,
    late: impl FnOnce(T) -> bool + Send + 'static,
) -> Option<T> {
    #[cfg(not(target_arch = "wasm32"))]
    return desktop::elsewhere(path, patience, work, late);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, patience, late);
        Some(work())
    }
}

/// Something on a disk that the window looks at every now and then. Another
/// thread does, and the window goes on with what it knows until the answer is
/// there.
pub struct Look<T> {
    /// When the last answer came.
    at: Option<web_time::Instant>,
    coming: Option<std::sync::mpsc::Receiver<Option<T>>>,
}

impl<T> Default for Look<T> {
    fn default() -> Look<T> {
        Look::new()
    }
}

impl<T> Look<T> {
    pub const fn new() -> Look<T> {
        Look {
            at: None,
            coming: None,
        }
    }

    /// What was read just now, without this: the next look is after `every`.
    /// An answer that is still to come is of before, and is not taken.
    pub fn done(&mut self) {
        self.at = Some(web_time::Instant::now());
        self.coming = None;
    }

    /// The next call of [`Look::again`] looks at once.
    pub fn forget(&mut self) {
        *self = Look::new();
    }
}

impl<T: Send + 'static> Look<T> {
    /// Called in every frame. `every` so long after the last answer the work
    /// that `ask` makes looks at `path`. What it finds is returned once; it
    /// is None when nothing changed, which does not wake the window. For the
    /// first answer the window waits a moment.
    pub fn again<W: FnOnce() -> Option<T> + Send + 'static>(
        &mut self,
        path: &Path,
        every: std::time::Duration,
        ask: impl FnOnce() -> W,
    ) -> Option<T> {
        use std::sync::mpsc::TryRecvError;
        match self.coming.as_ref().map(|c| c.try_recv()) {
            Some(Ok(it)) => {
                self.done();
                return it;
            }
            Some(Err(TryRecvError::Empty)) => return None,
            // (it ended in a panic)
            Some(Err(TryRecvError::Disconnected)) => {
                self.done();
                return None;
            }
            None => {}
        }
        if self.at.is_some_and(|at| at.elapsed() < every) {
            return None;
        }
        let (send, coming) = std::sync::mpsc::channel();
        let late = move |it: Option<T>| {
            let new = it.is_some();
            send.send(it).is_ok() && new
        };
        let patience = match self.at {
            Some(_) => std::time::Duration::ZERO,
            None => PATIENCE,
        };
        match elsewhere(path, patience, ask(), late) {
            Some(it) => {
                self.done();
                it
            }
            None => {
                self.coming = Some(coming);
                None
            }
        }
    }
}

/// What is known of a file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Facts {
    pub exists: bool,
    pub dir: bool,
    pub read_only: bool,
    pub stamp: crate::file_watch::Stamp,
}

impl Facts {
    #[cfg(not(target_arch = "wasm32"))]
    fn of(path: &Path) -> Facts {
        let meta = std::fs::metadata(path).ok();
        let stamp = |m: &std::fs::Metadata| Some((m.modified().ok()?, m.len()));
        Facts {
            exists: meta.is_some(),
            dir: meta.as_ref().is_some_and(|m| m.is_dir()),
            read_only: meta.as_ref().is_some_and(|m| m.permissions().readonly()),
            stamp: meta.as_ref().and_then(stamp),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn of(path: &Path) -> Facts {
        Facts {
            exists: nex_core::fs::exists(path),
            dir: nex_core::fs::is_dir(path),
            read_only: false,
            stamp: crate::app::file_stamp(path),
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub use desktop::all_answered;
#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{
    answered_lately, facts, forget, is_elsewhere, is_silent, is_window, patiently, start,
};

/// The facts of a file that are asked for in every frame.
#[cfg(target_arch = "wasm32")]
pub fn facts(path: &Path) -> Option<Facts> {
    Some(Facts::of(path))
}

#[cfg(target_arch = "wasm32")]
pub fn forget(_: &Path) {}

#[cfg(target_arch = "wasm32")]
pub fn is_silent(_: &Path) -> bool {
    false
}

#[cfg(target_arch = "wasm32")]
pub fn answered_lately(_: &Path) -> bool {
    true
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::Facts;
    use std::any::{Any, TypeId};
    use std::cell::{Cell, RefCell};
    use std::collections::btree_map::Entry;
    use std::collections::{BTreeMap, HashMap};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    pub use super::PATIENCE;
    /// The same for a command: the user waits for that, and it should not
    /// fail on a drive that is only slow.
    pub const COMMAND_PATIENCE: Duration = Duration::from_millis(500);
    /// How long an answer that came late is good for.
    pub const KEEP: Duration = Duration::from_secs(5);

    thread_local! {
        /// Set on the window's thread alone.
        static WINDOW: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
        /// Until when it waits for a command.
        static WAITS: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    /// The window, for the threads that have something for it.
    static WAKE: Mutex<Option<egui::Context>> = Mutex::new(None);

    /// The thread that looks at things on one disk, one after the other.
    struct Looker {
        jobs: std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>,
        /// Since when it is busy with one of them.
        since: Arc<Mutex<Option<Instant>>>,
        /// The jobs it has not done.
        left: Arc<AtomicUsize>,
    }

    /// By disk; "": those of this computer.
    static LOOKERS: Mutex<BTreeMap<String, Looker>> = Mutex::new(BTreeMap::new());

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    impl Looker {
        fn new() -> std::io::Result<Looker> {
            let (jobs, all) = channel::<Box<dyn FnOnce() + Send>>();
            let since = Arc::new(Mutex::new(None));
            let left = Arc::new(AtomicUsize::new(0));
            let (busy, count) = (since.clone(), left.clone());
            let thread = std::thread::Builder::new().name("look at a disk".into());
            thread.spawn(move || {
                for job in all {
                    *lock(&busy) = Some(Instant::now());
                    // (what one of them does wrong is not for the others)
                    let _ = nex_core::panics::quietly(job);
                    *lock(&busy) = None;
                    count.fetch_sub(1, Ordering::AcqRel);
                }
            })?;
            Ok(Looker { jobs, since, left })
        }

        fn is_stuck(&self) -> bool {
            lock(&self.since).is_some_and(|at| at.elapsed() >= PATIENCE)
        }
    }

    /// See [`super::elsewhere`].
    pub fn elsewhere<T: Send + 'static>(
        path: &Path,
        patience: Duration,
        work: impl FnOnce() -> T + Send + 'static,
        late: impl FnOnce(T) -> bool + Send + 'static,
    ) -> Option<T> {
        // (without a window nobody waits)
        let Some(ctx) = lock(&WAKE).clone() else {
            return Some(work());
        };
        let (send, answer) = channel();
        #[cfg(test)]
        let place = path.to_path_buf();
        let given_up = Arc::new(Mutex::new(patience.is_zero()));
        let gone = given_up.clone();
        let job = move || {
            #[cfg(test)]
            crate::opening::tests::be_slow(&place);
            let it = work();
            // (the window gives up under this lock: the answer goes one way
            // or the other)
            let gone = lock(&gone);
            if *gone {
                drop(gone);
                if late(it) {
                    ctx.request_repaint();
                }
            } else {
                let _ = send.send(it);
            }
        };
        let mut patience = patience;
        {
            let mut all = lock(&LOOKERS);
            let disk = drive(path).unwrap_or_default();
            let looker = match all.entry(disk) {
                Entry::Occupied(l) => l.into_mut(),
                Entry::Vacant(place) => place.insert(Looker::new().ok()?),
            };
            if looker.is_stuck() {
                patience = Duration::ZERO;
            }
            looker.left.fetch_add(1, Ordering::AcqRel);
            looker.jobs.send(Box::new(job)).ok()?;
        }
        if let Ok(it) = answer.recv_timeout(patience) {
            return Some(it);
        }
        let mut gone = lock(&given_up);
        *gone = true;
        // (it may have answered just now)
        answer.try_recv().ok()
    }

    /// Waits until everything that was asked with [`elsewhere`] is answered,
    /// a second at most: what a test sees must not depend on how fast the
    /// disk is.
    #[cfg(test)]
    pub fn all_answered() {
        let began = Instant::now();
        let busy = |l: &Looker| l.left.load(Ordering::Acquire) > 0 && !l.is_stuck();
        while began.elapsed() < Duration::from_secs(1) && lock(&LOOKERS).values().any(busy) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Until this is dropped the window waits longer, for a command: once,
    /// however many questions the command has.
    pub struct Patient(Option<Instant>);

    pub fn patiently() -> Patient {
        let until = Instant::now() + COMMAND_PATIENCE;
        Patient(WAITS.replace(Some(WAITS.get().unwrap_or(until))))
    }

    impl Drop for Patient {
        fn drop(&mut self) {
            WAITS.set(self.0);
        }
    }

    /// See [`super::in_time`].
    pub fn in_time<T: Send + 'static>(
        path: &Path,
        patience: Duration,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        if drive(path).is_none() {
            return Some(work());
        }
        let (send, answer) = channel();
        #[cfg(test)]
        let place = path.to_path_buf();
        let thread = std::thread::Builder::new().name("ask a drive".into());
        let started = thread.spawn(move || {
            #[cfg(test)]
            crate::opening::tests::be_slow(&place);
            let _ = send.send(work());
        });
        started.ok()?;
        answer.recv_timeout(patience).ok()
    }

    /// Answers that came late: by path, and which question it was.
    type Kept = HashMap<(PathBuf, TypeId), (Instant, Box<dyn Any + Send>)>;
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

    fn kept() -> MutexGuard<'static, Option<Kept>> {
        KEPT.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The silent drives, each with the number of the question it still has
    /// to answer.
    static SILENT: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

    fn silent() -> MutexGuard<'static, BTreeMap<String, u64>> {
        SILENT.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called by the window's thread: from now on it does not wait.
    pub fn start(ctx: &egui::Context) {
        WINDOW.with(|w| *w.borrow_mut() = Some(ctx.clone()));
        *lock(&WAKE) = Some(ctx.clone());
    }

    fn window() -> Option<egui::Context> {
        WINDOW.with(|w| w.borrow().clone())
    }

    /// Whether this is the window's thread, which must not wait.
    pub fn is_window() -> bool {
        window().is_some()
    }

    /// Whether the drive of `path` was asked something it did not answer yet.
    pub fn is_silent(path: &Path) -> bool {
        window().is_some() && drive(path).is_some_and(|d| silent().contains_key(&d))
    }

    pub fn ask<T, W>(path: &Path, work: W) -> Option<T>
    where
        T: Clone + Send + 'static,
        W: FnOnce() -> T + Send + 'static,
    {
        // (each place in the code that asks has a type of its own)
        let key = (path.to_path_buf(), TypeId::of::<W>());
        if let Some((at, it)) = kept().as_ref().and_then(|k| k.get(&key)) {
            if at.elapsed() < KEEP && window().is_some() {
                return it.downcast_ref::<T>().cloned();
            }
        }
        let keep = move |it: T| {
            let mut all = kept();
            let all = all.get_or_insert_default();
            all.retain(|_, (at, _)| at.elapsed() < KEEP);
            all.insert(key, (Instant::now(), Box::new(it)));
        };
        ask_or_later(path, work, keep, false)
    }

    /// `anyway`: also when the drive is silent, for `late` alone.
    pub fn ask_or_later<T: Send + 'static>(
        path: &Path,
        work: impl FnOnce() -> T + Send + 'static,
        late: impl FnOnce(T) + Send + 'static,
        anyway: bool,
    ) -> Option<T> {
        let Some(ctx) = window() else {
            return Some(work());
        };
        let Some(drive) = drive(path) else {
            return Some(work());
        };
        let command = WAITS.get();
        let mut is_silent = silent().contains_key(&drive);
        while is_silent && command.is_some_and(|until| Instant::now() < until) {
            std::thread::sleep(Duration::from_millis(5));
            is_silent = silent().contains_key(&drive);
        }
        if is_silent && !anyway {
            return None;
        }
        let until = Instant::now() + PATIENCE;
        let until = command.map_or(until, |c| c.max(until));
        let (send, answer) = channel();
        #[cfg(test)]
        let place = path.to_path_buf();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let asked = drive.clone();
        let thread = std::thread::Builder::new().name("ask a drive".into());
        let started = thread.spawn(move || {
            // it answers, also when the question ends in a panic
            let _answered = Answered {
                drive: asked,
                number,
                ctx,
            };
            // (gone before that, also after a panic)
            let send = send;
            #[cfg(test)]
            crate::opening::tests::be_slow(&place);
            let it = work();
            // (the window gives up under the same lock: the answer goes one
            // way or the other)
            let giving = silent();
            let given = send.send(it);
            drop(giving);
            if let Err(it) = given {
                late(it.0);
            }
        });
        if started.is_err() || is_silent {
            return None;
        }
        match answer.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(it) => Some(it),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => {
                let mut all = silent();
                // (it may have answered just now)
                let it = answer.try_recv().ok();
                if it.is_none() {
                    all.insert(drive, number);
                }
                drop(answer);
                it
            }
        }
    }

    /// When each drive answered last.
    static ANSWERED: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());

    /// Whether the drive of `path` answered in the last second, or does now:
    /// asked before the window's thread itself reads a file that is open, as
    /// that of a huge document. A slow drive counts too, once it answered.
    pub fn answered_lately(path: &Path) -> bool {
        let Some(drive) = drive(path) else {
            return true;
        };
        let last = ANSWERED.lock().unwrap_or_else(|e| e.into_inner());
        let lately = last.get(&drive).is_some_and(|at| at.elapsed() < FRESH);
        drop(last);
        lately || super::answers(path)
    }

    /// How old what [`facts`] says may be.
    const FRESH: Duration = Duration::from_secs(1);
    /// They are looked at again after this long.
    const AGAIN: Duration = Duration::from_millis(250);

    #[derive(Default)]
    struct Known {
        facts: Option<Facts>,
        /// When they came.
        at: Option<Instant>,
        asking: bool,
        used: bool,
    }

    static KNOWN: Mutex<BTreeMap<PathBuf, Known>> = Mutex::new(BTreeMap::new());

    /// The facts of a file that are asked for in every frame. They are at
    /// most a second old, or as old as the last answer of its disk; None
    /// before the first one.
    pub fn facts(path: &Path) -> Option<Facts> {
        if window().is_none() {
            return Some(Facts::of(path));
        }
        let mut all = lock(&KNOWN);
        let k = all.entry(path.to_path_buf()).or_default();
        k.used = true;
        let before = k.facts;
        if k.asking || k.at.is_some_and(|at| at.elapsed() < AGAIN) {
            return before;
        }
        // (known well enough not to wait at all)
        let patience = match k.at.is_some_and(|at| at.elapsed() < FRESH) {
            true => Duration::ZERO,
            false => PATIENCE,
        };
        k.asking = true;
        drop(all);
        let (asked, name) = (path.to_path_buf(), path.to_path_buf());
        let work = move || {
            let f = Facts::of(&asked);
            let mut all = lock(&KNOWN);
            // files nobody asked for since the last look are left out
            all.retain(|_, k| std::mem::take(&mut k.used) || k.asking);
            // (nor one that was changed here meanwhile)
            if let Some(k) = all.get_mut(&name).filter(|k| k.asking) {
                (k.facts, k.at, k.asking) = (Some(f), Some(Instant::now()), false);
            }
            f
        };
        elsewhere(path, patience, work, move |f| Some(f) != before).or(before)
    }

    /// `path` was changed here: [`facts`] looks again.
    pub fn forget(path: &Path) {
        lock(&KNOWN).remove(path);
        kept()
            .iter_mut()
            .for_each(|k| k.retain(|(p, _), _| p != path));
    }

    /// Dropped when a question was answered.
    struct Answered {
        drive: String,
        number: u64,
        ctx: egui::Context,
    }

    impl Drop for Answered {
        fn drop(&mut self) {
            let mut last = ANSWERED.lock().unwrap_or_else(|e| e.into_inner());
            last.insert(self.drive.clone(), Instant::now());
            drop(last);
            let mut all = silent();
            if all.get(&self.drive) == Some(&self.number) {
                all.remove(&self.drive);
                drop(all);
                self.ctx.request_repaint();
            }
        }
    }

    /// The drive `path` is on, unless it is a disk of this computer. Asks
    /// only the system, never the drive.
    fn drive(path: &Path) -> Option<String> {
        #[cfg(test)]
        if let Some(slow) = crate::opening::tests::slow_dir().filter(|d| path.starts_with(d)) {
            return Some(slow.display().to_string());
        }
        of_system(path)
    }

    /// Whether `path` is not on a disk of this computer.
    pub fn is_elsewhere(path: &Path) -> bool {
        drive(path).is_some()
    }

    #[cfg(windows)]
    fn of_system(path: &Path) -> Option<String> {
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(p)) = path.components().next() else {
            // relative to the working folder
            let here = std::env::current_dir().ok()?;
            return here.has_root().then(|| of_system(&here)).flatten();
        };
        match p.kind() {
            Prefix::UNC(server, _) | Prefix::VerbatimUNC(server, _) => {
                Some(server.to_string_lossy().to_lowercase())
            }
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                let letter = letter.to_ascii_uppercase() as char;
                (!is_disk(letter, 0)).then(|| format!("{letter}:"))
            }
            _ => None,
        }
    }

    /// Whether a drive letter stands for a disk of this computer, by the name
    /// Windows has for it. (`GetDriveType` may ask the drive.)
    #[cfg(windows)]
    fn is_disk(letter: char, depth: u8) -> bool {
        use windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW;
        let name: Vec<u16> = format!("{letter}:\0").encode_utf16().collect();
        let mut buf = [0u16; 1024];
        // SAFETY: `name` ends in a zero, and `buf` is as long as it says.
        let n = unsafe { QueryDosDeviceW(name.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        let device = &buf[..(n as usize).min(buf.len())];
        let device = device.split(|c| *c == 0).next().unwrap_or_default();
        let device = String::from_utf16_lossy(device);
        match super::disk_name(&device) {
            super::Named::Disk => true,
            super::Named::Letter(of) => depth < 4 && is_disk(of, depth + 1),
            super::Named::Other => false,
        }
    }

    #[cfg(target_os = "linux")]
    fn of_system(path: &Path) -> Option<String> {
        // (the list is short, but read for every question)
        static MOUNTS: Mutex<Option<(Instant, String)>> = Mutex::new(None);
        let mut known = MOUNTS.lock().unwrap_or_else(|e| e.into_inner());
        if (known.as_ref()).is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(1)) {
            let now = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
            *known = Some((Instant::now(), now));
        }
        let (_, mounts) = known.as_ref()?;
        if path.is_absolute() {
            return crate::disk_watch::remote_mount(mounts, path);
        }
        let here = std::env::current_dir().ok()?;
        crate::disk_watch::remote_mount(mounts, &here.join(path))
    }

    /// Where macOS mounts other drives.
    #[cfg(not(any(windows, target_os = "linux")))]
    fn of_system(path: &Path) -> Option<String> {
        let mut parts = path.components().skip(1);
        let top = parts.next()?.as_os_str().to_str()?;
        matches!(top, "Volumes" | "Network" | "net").then(|| {
            let name = parts.next().map(|n| n.as_os_str().to_string_lossy());
            format!("/{top}/{}", name.unwrap_or_default())
        })
    }
}

/// What Windows' name of a drive letter's device says.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq)]
enum Named {
    Disk,
    /// Another name for a folder of this drive (`subst`).
    Letter(char),
    /// A network drive, or something unknown.
    Other,
}

#[cfg(any(windows, test))]
fn disk_name(device: &str) -> Named {
    let lower = device.to_ascii_lowercase();
    if lower.starts_with(r"\device\harddisk") {
        return Named::Disk;
    }
    let rest = lower.strip_prefix(r"\??\").unwrap_or_default();
    match rest.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => {
            Named::Letter(letter.to_ascii_uppercase() as char)
        }
        _ => Named::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_drives() {
        let name = disk_name;
        assert_eq!(name(r"\Device\HarddiskVolume3"), Named::Disk);
        assert_eq!(name(r"\??\C:\work"), Named::Letter('C'));
        assert_eq!(name(r"\??\UNC\server\share"), Named::Other);
        let mapped = r"\Device\LanmanRedirector\;Z:0000000000012345\server\share";
        assert_eq!(name(mapped), Named::Other);
        assert_eq!(name(r"\Device\CdRom0"), Named::Other);
        // no such drive
        assert_eq!(name(""), Named::Other);
    }
}
