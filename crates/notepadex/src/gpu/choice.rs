//! Which way to draw was chosen on this computer, and what is known about
//! the ways: `<config dir>/graphics.json`. It stays on this computer, as
//! another one has other cards.
//!
//! A choice can only be one whose test went well ([`super::probe`]), and
//! still it is on trial:
//!
//! 1. The start with it asks whether to keep it. Without an answer in
//!    [`super::KEEP_SECS`], NotepadEX goes back to Automatic.
//! 2. While it starts, and until it was kept, a locked file in `<config
//!    dir>/drawing` says so. One that nobody holds any more is a start that
//!    crashed, or was ended because it hung: the next one takes Automatic,
//!    and the choice cannot be made again until the driver is another one
//!    (or, if it was kept once, until it passed its test again).
//! 3. A window that never comes is ended by [`watch`], with the same result.
//! 4. Another driver, card or NotepadEX: the test is run once more, before
//!    the window is made.

use super::cards::{self, Card};
use super::probe;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

const FILE: &str = "graphics.json";
/// The ending of the files in [`marks`].
const ENDING: &str = "way";
/// A test is over long before this, also of a card that sleeps.
pub const PATIENCE: Duration = Duration::from_secs(20);
/// The same while the window waits for it.
const START_PATIENCE: Duration = Duration::from_secs(10);
/// A window on trial that has not drawn [`ALIVE`] frames by then hangs.
const WINDOW_PATIENCE: Duration = Duration::from_secs(45);
const ALIVE: u32 = 5;

/// How the test of a way went.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Test {
    pub ok: bool,
    /// Why it cannot be chosen.
    pub why: String,
    /// Milliseconds to draw a window full of text.
    pub ms: f32,
    /// What the driver calls itself.
    pub renderer: String,
    /// NotepadEX ended with it: another test would not show that.
    pub last: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Stored {
    /// None: Automatic.
    pub choice: Option<String>,
    /// Those that the user saw working, and kept.
    kept: Vec<String>,
    /// The cards and drivers that `tests` is about.
    cards: String,
    pub tests: BTreeMap<String, Test>,
    /// What to tell the user at the next window.
    note: String,
}

impl Stored {
    fn read(file: &Path) -> Stored {
        std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write(&self, file: &Path) {
        let new = file.with_extension(format!("{}.new", std::process::id()));
        let Ok(text) = serde_json::to_vec_pretty(self) else {
            return;
        };
        if std::fs::write(&new, text).is_err() || std::fs::rename(&new, file).is_err() {
            let _ = std::fs::remove_file(&new);
        }
    }

    /// The milliseconds of the test that drew with this way ("opengl") and
    /// what the driver called itself there.
    pub fn tested(&self, (way, renderer): (&str, &str)) -> Option<f32> {
        // (the card itself, or OpenGL on Linux without one: "software")
        self.tests
            .iter()
            .filter(|(_, t)| t.ok && !renderer.is_empty() && t.renderer == renderer)
            .find(|(id, _)| cards::parts(id).0 == way || *id == "software")
            .map(|(_, t)| t.ms)
    }

    /// Tests of other drivers say nothing about these.
    fn fit(&mut self, cards: &str) {
        if self.cards != cards {
            self.cards = cards.to_owned();
            self.tests.clear();
        }
    }

    /// `id` ended NotepadEX, or the driver did with it.
    fn failed(&mut self, id: &str, why: &str) {
        let test = self.tests.entry(id.to_owned()).or_default();
        test.ok = false;
        test.last = true;
        test.why = why.to_owned();
        self.kept.retain(|k| k != id);
        if self.choice.as_deref() == Some(id) {
            self.choice = None;
        }
    }

    /// A start with `id` did not go well. One that has worked before may
    /// have ended with the computer: it is only tested again.
    fn did_not_start(&mut self, id: &str) {
        let worked = self.kept.iter().any(|k| k == id);
        self.failed(id, "NotepadEX did not start properly with it");
        if worked {
            self.tests.remove(id);
        }
    }
}

fn file() -> PathBuf {
    crate::app::local_config_dir().join(FILE)
}

fn marks() -> PathBuf {
    crate::app::local_config_dir().join("drawing")
}

/// What is stored about the cards there are now.
pub fn stored(cards: &[Card]) -> Stored {
    let mut s = Stored::read(&file());
    s.fit(&cards::fingerprint(cards));
    s
}

/// Changes what is stored. Other windows of NotepadEX may have written since.
fn change(cards: &[Card], f: impl FnOnce(&mut Stored)) {
    let _ = std::fs::create_dir_all(crate::app::local_config_dir());
    let mut s = stored(cards);
    f(&mut s);
    s.write(&file());
}

pub fn store_test(cards: &[Card], id: &str, test: Test) {
    change(cards, |s| {
        s.tests.insert(id.to_owned(), test);
    });
}

/// "Test Again": all but those that ended NotepadEX.
pub fn forget_tests(cards: &[Card]) {
    change(cards, |s| s.tests.retain(|_, t| t.last));
}

/// The next start draws with `id`.
pub fn choose(cards: &[Card], id: Option<&str>) {
    change(cards, |s| {
        s.choice = id
            .filter(|id| s.tests.get(*id).is_some_and(|t| t.ok))
            .map(str::to_owned);
    });
}

/// Said once.
pub fn take_note() -> Option<String> {
    let mut s = Stored::read(&file());
    if s.note.is_empty() {
        return None;
    }
    let note = std::mem::take(&mut s.note);
    s.write(&file());
    Some(note)
}

// ----- this start ------------------------------------------------------------

struct Active {
    id: String,
    cards: Vec<Card>,
    /// It is to be kept or not.
    trial: bool,
    mark: Option<(File, PathBuf)>,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
static FRAMES: AtomicU32 = AtomicU32::new(0);

fn active() -> MutexGuard<'static, Option<Active>> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What this window is drawn with, when it is not Automatic.
pub fn id() -> Option<String> {
    active().as_ref().map(|a| a.id.clone())
}

/// The window asks whether to keep it.
pub fn on_trial() -> bool {
    active().as_ref().is_some_and(|a| a.trial)
}

/// Notes that this process draws with `id`. The file has its name only once
/// it is locked, so nobody takes it for one that was left behind.
fn mark(dir: &Path, id: &str) -> Option<(File, PathBuf)> {
    std::fs::create_dir_all(dir).ok()?;
    let new = dir.join(format!("{}.new", std::process::id()));
    let path = new.with_extension(ENDING);
    let write = || -> std::io::Result<File> {
        let mut file = File::create(&new)?;
        file.try_lock().map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut file, id.as_bytes())?;
        std::fs::rename(&new, &path)?;
        Ok(file)
    };
    let file = write();
    if file.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    Some((file.ok()?, path))
}

/// Takes away the files that nobody holds, and says what they are about.
fn left_behind(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| x != ENDING) {
            continue;
        }
        let Ok(file) = File::options().read(true).write(true).open(&path) else {
            continue;
        };
        if file.try_lock().is_err() {
            continue;
        }
        let id = std::io::read_to_string(&file).unwrap_or_default();
        drop(file);
        let _ = std::fs::remove_file(&path);
        if !id.is_empty() {
            out.push(id);
        }
    }
    out
}

/// Before the last start is judged: true when it failed with a way that was
/// chosen. That way is given up, and the start needs no other question.
pub fn take_failed() -> bool {
    let failed = left_behind(&marks());
    if failed.is_empty() {
        return false;
    }
    let cards = cards::list();
    change(&cards, |s| {
        for id in &failed {
            s.did_not_start(id);
            s.note = format!(
                "NotepadEX did not start properly with {}, so it chooses by itself again how to draw.",
                name(id, &cards)
            );
        }
    });
    true
}

/// "OpenGL (NVIDIA T1200)".
pub fn name(id: &str, cards: &[Card]) -> String {
    cards::offers(cards)
        .into_iter()
        .find(|o| o.id == id)
        .map_or_else(
            || "the chosen graphics card".into(),
            |o| format!("{} ({})", o.name, o.what),
        )
}

/// Before the window is made: what it is drawn with. `directx` is the
/// rendering mode that asks for DirectX, which counts while nothing else was
/// chosen. `asks`: somebody will see the question whether to keep it.
pub fn startup(directx: bool, asks: bool) {
    let file = file();
    let before = Stored::read(&file);
    let wanted = match before.choice {
        Some(id) => id,
        None if directx => "directx".into(),
        None => return,
    };
    let cards = cards::list();
    let mut s = stored(&cards);
    let trial = !s.kept.contains(&wanted);
    // its card is not there today, or nobody could say that it draws badly
    let there = cards::parts(&wanted).1;
    let there = there.is_none_or(|c| cards.iter().any(|card| card.id == c));
    if !there || (trial && !asks) {
        return;
    }
    if !s.tests.contains_key(&wanted) {
        let test = probe::test(&wanted, &cards, START_PATIENCE);
        if !test.ok {
            s.note = format!(
                "NotepadEX chooses by itself again how to draw: with {}, {}.",
                name(&wanted, &cards),
                test.why
            );
        }
        s.tests.insert(wanted.clone(), test);
        s.write(&file);
    }
    if !s.tests.get(&wanted).is_some_and(|t| t.ok) {
        s.choice = None;
        s.write(&file);
        return;
    }
    // without the file nobody would notice that it failed
    let Some(mark) = mark(&marks(), &wanted) else {
        return;
    };
    *active() = Some(Active {
        id: wanted,
        cards,
        trial,
        mark: Some(mark),
    });
    enter();
}

/// The window could not be made with it.
pub fn no_window(why: &str) {
    let taken = active().take();
    let Some(a) = taken else {
        return;
    };
    change(&a.cards, |s| {
        s.failed(&a.id, "there is no window with it");
        s.note = format!(
            "NotepadEX could not make its window with {}, so it chooses by itself again how to draw. ({why})",
            name(&a.id, &a.cards)
        );
    });
    drop_mark(a);
}

fn drop_mark(mut a: Active) {
    if let Some((file, path)) = a.mark.take() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
}

/// The user sees that it draws well.
pub fn keep() {
    if let Some(a) = active().as_mut() {
        a.trial = false;
        change(&a.cards, |s| {
            if !s.kept.contains(&a.id) {
                s.kept.push(a.id.clone());
            }
        });
    }
}

/// It was not kept: the next start is Automatic.
pub fn give_back(answered: bool) {
    let mut active = active();
    let Some(a) = active.as_mut() else {
        return;
    };
    a.trial = false;
    change(&a.cards, |s| {
        s.choice = None;
        if !answered {
            s.note = format!(
                "Nobody answered whether to keep {}, so NotepadEX chooses by itself again how to draw.",
                name(&a.id, &a.cards)
            );
        }
    });
    if let Some((file, path)) = a.mark.take() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
}

/// Another one was chosen, and NotepadEX starts again: this one is over, and
/// what was chosen stays.
pub fn keep_nothing_of_this_start() {
    if let Some(a) = active().as_mut() {
        a.trial = false;
    }
}

/// The start went well, or the program ends as it should. One that is closed
/// while it is on trial was not kept.
pub fn over() {
    let trial = on_trial();
    if trial {
        give_back(true);
    } else if let Some(a) = active().as_mut() {
        if let Some((file, path)) = a.mark.take() {
            drop(file);
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The driver ended NotepadEX (told by the process that waits for that).
/// `directx`: the window was drawn with it.
pub fn driver_failed(directx: bool) {
    let cards = cards::list();
    let id = match Stored::read(&file()).choice {
        Some(id) => id,
        None if directx => "directx".into(),
        None => return,
    };
    change(&cards, |s| {
        s.failed(&id, "its driver ended NotepadEX");
        s.note = format!(
            "The graphics driver ended NotepadEX, which drew with {}. It chooses by itself again how to draw.",
            name(&id, &cards)
        );
    });
}

/// Once per frame, also of a window that is hidden.
pub fn alive() {
    FRAMES.fetch_add(1, Relaxed);
}

/// While the window is made: one on trial that never comes is ended, which
/// starts NotepadEX again ([`crate::relaunch`]).
pub fn watch() {
    if !on_trial() {
        return;
    }
    let before = FRAMES.load(Relaxed);
    let _ = std::thread::Builder::new()
        .name("window on trial".into())
        .spawn(move || {
            std::thread::sleep(WINDOW_PATIENCE);
            if on_trial() && FRAMES.load(Relaxed).wrapping_sub(before) < ALIVE {
                // the file in `drawing` stays, and says why
                std::process::abort();
            }
        });
}

// ----- what the driver is told ---------------------------------------------------

static BEFORE: Mutex<Vec<(&str, Option<OsString>)>> = Mutex::new(Vec::new());

/// Until the driver has read it, the environment says which card to use.
pub fn enter() {
    let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let active = active();
    let Some(a) = active.as_ref().filter(|_| before.is_empty()) else {
        return;
    };
    for (name, value) in cards::environment(&a.id, &a.cards) {
        before.push((name, std::env::var_os(name)));
        std::env::set_var(name, value);
    }
}

/// As it was: the programs that NotepadEX starts choose for themselves.
pub fn leave() {
    let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    for (name, value) in before.drain(..) {
        match value {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
}

/// As if these had been tested on a computer with these cards.
#[cfg(test)]
pub fn pretend(cards: &[Card], tests: Vec<(&str, Test)>) {
    for (id, test) in tests {
        store_test(cards, id, test);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-gpu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn automatic_has_the_time_of_what_it_draws_with() {
        let mut s = Stored::default();
        let mut add = |id: &str, ok, ms, renderer: &str| {
            let renderer = renderer.to_owned();
            let test = Test {
                ok,
                ms,
                renderer,
                ..Test::default()
            };
            s.tests.insert(id.into(), test);
        };
        add("directx:10de:1fbc", true, 2.0, "NVIDIA T1200");
        add("opengl", true, 3.0, "NVIDIA T1200/PCIe/SSE2");
        add("software", true, 9.0, "llvmpipe");
        add("directx", false, 5.0, "Intel UHD");
        assert_eq!(s.tested(("opengl", "NVIDIA T1200/PCIe/SSE2")), Some(3.0));
        assert_eq!(s.tested(("directx", "NVIDIA T1200")), Some(2.0));
        assert_eq!(s.tested(("opengl", "llvmpipe")), Some(9.0));
        // another card, one that failed, one that says nothing
        assert_eq!(s.tested(("opengl", "Intel UHD")), None);
        assert_eq!(s.tested(("directx", "Intel UHD")), None);
        assert_eq!(s.tested(("opengl", "")), None);
    }

    #[test]
    fn a_start_that_crashed_is_found_once() {
        let dir = folder("marks");
        let held = mark(&dir, "opengl:0000:01:00.0").unwrap();
        assert!(left_behind(&dir).is_empty(), "it is running");
        drop(held.0);
        assert_eq!(left_behind(&dir), ["opengl:0000:01:00.0"]);
        assert!(left_behind(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_ended_the_program_cannot_be_chosen_until_the_driver_changes() {
        let dir = folder("stored");
        let file = dir.join(FILE);
        assert_eq!(Stored::read(&file), Stored::default());
        let mut s = Stored::default();
        s.fit("driver 1");
        let good = Test {
            ok: true,
            ..Test::default()
        };
        s.tests.insert("directx".into(), good.clone());
        s.tests.insert("software".into(), good);
        s.choice = Some("directx".into());
        s.kept = vec!["directx".into()];
        s.write(&file);
        assert_eq!(Stored::read(&file), s);

        s.failed("directx", "no");
        assert_eq!(s.choice, None);
        assert!(s.kept.is_empty());
        assert!(!s.tests["directx"].ok && s.tests["directx"].last);
        assert!(s.tests["software"].ok);
        s.fit("driver 1");
        assert_eq!(s.tests.len(), 2);
        // the first start with it, and one after it was kept
        s.did_not_start("software");
        assert!(s.tests["software"].last);
        s.kept = vec!["software".into()];
        s.did_not_start("software");
        assert!(!s.tests.contains_key("software") && s.kept.is_empty());
        s.fit("driver 2");
        assert!(s.tests.is_empty());

        // damaged: Automatic
        std::fs::write(&file, "{\"choice\":").unwrap();
        assert_eq!(Stored::read(&file), Stored::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
