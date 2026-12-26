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
//! What gets None goes on without the answer, and does not keep that as if
//! it was one.
//!
//! [`PATIENCE`]: desktop::PATIENCE
//! [`COMMAND_PATIENCE`]: desktop::COMMAND_PATIENCE
//! [`KEEP`]: desktop::KEEP
//!
//! Other threads may wait: there [`ask`] just asks. So does the web app,
//! which has no drives.

use std::path::Path;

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

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{answered_lately, facts, forget, is_elsewhere, is_silent, patiently, start};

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
    use std::collections::{BTreeMap, HashMap};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::sync::{Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    /// How long the window waits for a drive.
    pub const PATIENCE: Duration = Duration::from_millis(100);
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
    }

    fn window() -> Option<egui::Context> {
        WINDOW.with(|w| w.borrow().clone())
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

    #[derive(Default)]
    struct Known {
        facts: Option<Facts>,
        /// When they were asked for last, unless that is still going on.
        at: Option<Instant>,
        asking: bool,
        used: bool,
    }

    static KNOWN: Mutex<BTreeMap<PathBuf, Known>> = Mutex::new(BTreeMap::new());

    fn known() -> MutexGuard<'static, BTreeMap<PathBuf, Known>> {
        KNOWN.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The facts of a file that are asked for in every frame. They are at
    /// most a second old, or as old as the last answer of its drive; None
    /// before the first one.
    pub fn facts(path: &Path) -> Option<Facts> {
        if drive(path).is_none() {
            return Some(Facts::of(path));
        }
        let mut all = known();
        let k = all.entry(path.to_path_buf()).or_default();
        k.used = true;
        if k.asking || k.at.is_some_and(|at| at.elapsed() < FRESH) {
            return k.facts;
        }
        let before = k.facts;
        k.asking = true;
        drop(all);
        let (asked, name) = (path.to_path_buf(), path.to_path_buf());
        #[cfg(test)]
        let asked_of = path.to_path_buf();
        let keep = move |f: Facts| {
            let mut all = known();
            // files nobody asked for since the last look are left out
            all.retain(|_, k| std::mem::take(&mut k.used) || k.asking);
            let k = all.entry(name).or_default();
            (k.facts, k.at, k.asking) = (Some(f), Some(Instant::now()), false);
            f
        };
        let late = keep.clone();
        let work = move || Facts::of(&asked);
        if let (Some(_), Some(ctx)) = (before, window()) {
            // (known well enough not to wait at all)
            let started = std::thread::Builder::new().spawn(move || {
                #[cfg(test)]
                crate::opening::tests::be_slow(&asked_of);
                let now = work();
                if Some(late(now)) != before {
                    ctx.request_repaint();
                }
            });
            if started.is_err() {
                forget(path);
            }
            return before;
        }
        let late = move |f| {
            late(f);
        };
        ask_or_later(path, work, late, true).map(keep)
    }

    /// `path` was changed here: [`facts`] looks again.
    pub fn forget(path: &Path) {
        known().remove(path);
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
