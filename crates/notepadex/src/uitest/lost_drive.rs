//! Files on a drive that fails: broken, pulled out, full, read-only, or with
//! no memory left for it.
//!
//! What the program does is done again and again. Each time the drive fails
//! at the next one of its steps ([`super::robot::faults`]), for one step, for
//! some or until the end. Then it is well again, and what is there is looked
//! at: a file has its old content or the new one, what was said to be saved
//! is, and the next save works as if nothing had been.
//!
//! `power_cuts` does the same for what a disk forgets, `robot` for a program
//! that is killed, and `dead_drive` for a drive that does not answer.

use super::driver::Ui;
use super::robot::faults::{self, What};
use super::{isolated, Problems};
use egui::vec2;
use nex_core::safe_write;
use nex_session::store::Store;
use nex_session::{Session, TabState};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long the drive fails, in steps.
const LONG: [u32; 3] = [1, 3, u32::MAX];

/// The drive of one try.
struct Drive<'a> {
    dir: &'a Path,
    what: What,
    after: u32,
    long: u32,
    failed: Vec<String>,
}

impl Drive<'_> {
    /// Does `f` while the drive fails.
    fn fails<T>(&mut self, f: impl FnOnce() -> T) -> T {
        faults::begin(self.dir, self.what, self.after, self.long);
        let done = f();
        self.failed = faults::end();
        done
    }
}

/// Does `one` with a drive that fails at its first step, at its second one
/// and so on, until it does not fail any more. `every`: only each so many
/// steps, for what has many or takes long; other ones for each way to fail.
fn at_every_step(
    all: &mut Problems,
    name: &str,
    dir: &Path,
    every: u32,
    mut one: impl FnMut(&mut Drive) -> Result<(), String>,
) {
    let (mut tries, mut ways) = (0, 0);
    for what in faults::ALL {
        for long in LONG {
            let first = ways % every;
            ways += 1;
            for after in (first..).step_by(every as usize) {
                let failed = Vec::new();
                let mut drive = Drive {
                    dir,
                    what,
                    after,
                    long,
                    failed,
                };
                let result = one(&mut drive);
                tries += 1;
                if let Err(why) = result {
                    let first = drive.failed.first().cloned().unwrap_or_default();
                    all.add(format!(
                        "{name}: {what:?} for {long} from step {after} ({first}): {why}"
                    ));
                }
                if drive.failed.is_empty() {
                    break;
                }
            }
        }
    }
    println!("{name}: {tries} tries");
    all.check(tries > 20, || {
        format!("{name}: {tries} tries test too little")
    });
}

/// The `n`th text of a file, longer or shorter than the one before.
fn text(name: &str, n: usize) -> String {
    let lines = [300, 9, 700, 40][n % 4];
    (0..lines)
        .map(|l| format!("{name} version {n} line {l}\n"))
        .collect()
}

fn is_one_of(path: &Path, texts: &[String]) -> Result<(), String> {
    let there = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    match texts.iter().any(|t| t.as_bytes() == there) {
        true => Ok(()),
        false => {
            let start = String::from_utf8_lossy(&there[..there.len().min(30)]).into_owned();
            let len = there.len();
            Err(format!("{} has {len} bytes, {start:?}", path.display()))
        }
    }
}

fn empty(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
}

/// What the next start finds of writes that were cut short, some time later.
fn unfinished(saves: &Path) -> Vec<safe_write::Unfinished> {
    for copy in std::fs::read_dir(saves).into_iter().flatten().flatten() {
        let copy = std::fs::File::options().write(true).open(copy.path());
        copy.unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    }
    safe_write::unfinished(saves)
}

#[test]
fn saved_files() {
    isolated("lost_drive::saved_files", || {
        let home = std::env::current_dir().unwrap();
        let (work, saves) = (home.join("work"), home.join("saves"));
        safe_write::set_recovery_dir(Some(saves.clone()));
        let mut all = Problems::default();
        // only the drive of the files, or the one with the settings too
        for dir in [&work, &home] {
            for name in ["a.txt", "linked.txt", "new.txt"] {
                let path = work.join(name);
                let label = format!("{name} in {}", dir.display());
                at_every_step(&mut all, &label, dir, 1, |drive| {
                    empty(&work);
                    empty(&saves);
                    if name != "new.txt" {
                        std::fs::write(&path, text(name, 0)).unwrap();
                    }
                    if name == "linked.txt" {
                        std::fs::hard_link(&path, work.join("second")).unwrap();
                    }
                    let saved = drive.fails(|| safe_write::write(&path, text(name, 1)));
                    // (nothing is known of what it could not flush)
                    let unflushed = drive.failed.iter().any(|f| f.starts_with("Flush"));
                    if saved.is_ok() && unflushed && name != "linked.txt" {
                        return Err("said to be saved, and it was not flushed".into());
                    }
                    let kept = unfinished(&saves);
                    if saved.is_ok() {
                        is_one_of(&path, &[text(name, 1)])?;
                    } else if path.exists() || name != "new.txt" {
                        let whole = is_one_of(&path, &[text(name, 0), text(name, 1)]);
                        // what is damaged comes back at the next start
                        let back = |k: &safe_write::Unfinished| k.bytes == text(name, 1).as_bytes();
                        if whole.is_err() && !(name == "linked.txt" && kept.iter().any(back)) {
                            return whole;
                        }
                    }
                    // the user saves again, and starts again
                    safe_write::write(&path, text(name, 2)).map_err(|e| format!("again: {e}"))?;
                    is_one_of(&path, &[text(name, 2)])?;
                    match unfinished(&saves).is_empty() {
                        true => Ok(()),
                        false => Err("an older text comes back over the one saved last".into()),
                    }
                });
            }
        }
        all.finish();
    });
}

const SESSION: &str = "0123456789abcdef";

/// The session `n`: one text stays, one changes.
fn session(n: usize) -> Session {
    let tab = |name: &str, n: usize| TabState {
        untitled: name.into(),
        dirty: true,
        text: Some(text(name, n)),
        ..TabState::default()
    };
    let mut s = Session::new(SESSION);
    s.updated_ms = n as u64;
    s.open = true;
    s.tabs = vec![tab("stays", 0), tab("changes", n)];
    s
}

/// Stores session `n` as the window does (`platform::Unwritten`), which
/// gives only the texts that have no file yet, and tries again when one of
/// those files turned out to be gone. `files` are those of the last one.
fn store(store: &Store, n: usize, files: &mut Vec<Option<String>>) -> std::io::Result<()> {
    let mut s = session(n);
    if let Some(Some(file)) = files.first().filter(|f| f.is_some()) {
        if store.holds(SESSION, file) {
            s.tabs[0].text_file = Some(file.clone());
            s.tabs[0].text = None;
        }
    }
    *files = store.save(&s)?;
    match files[0].is_some() {
        true => Ok(()),
        false => Err(std::io::ErrorKind::NotFound.into()),
    }
}

fn texts(s: &Session) -> Vec<Option<String>> {
    s.tabs.iter().map(|t| t.text.clone()).collect()
}

#[test]
fn sessions() {
    isolated("lost_drive::sessions", || {
        let home = std::env::current_dir().unwrap();
        let dir = home.join("sessions");
        let there = Store::at(&dir);
        let mut all = Problems::default();
        at_every_step(&mut all, "storing", &dir, 1, |drive| {
            empty(&dir);
            let mut files = Vec::new();
            store(&there, 1, &mut files).unwrap();
            let stored = drive.fails(|| store(&there, 2, &mut files));
            let now = there.load(SESSION).ok_or("no session")?;
            let is = |n| texts(&now) == texts(&session(n));
            // (one text can be missing until the next try: the window has it)
            let gone = drive.what == What::Gone && stored.is_err();
            let gone = gone && now.tabs[1].text == session(2).tabs[1].text;
            if !(is(2) || (is(1) || gone) && stored.is_err()) {
                let lens: Vec<_> = texts(&now)
                    .iter()
                    .map(|t| t.as_ref().map(String::len))
                    .collect();
                return Err(format!("{stored:?}, and there are texts of {lens:?}"));
            }
            store(&there, 3, &mut files).map_err(|e| format!("again: {e}"))?;
            match there.load(SESSION).map(|s| texts(&s)) == Some(texts(&session(3))) {
                true => Ok(()),
                false => Err("the next session is not whole".into()),
            }
        });
        all.finish();
    });
}

#[test]
fn settings() {
    isolated("lost_drive::settings", || {
        let config = |n: usize| {
            format!("<NotepadPlus><GUIConfigs><GUIConfig name=\"lost\">{n}</GUIConfig></GUIConfigs></NotepadPlus>")
        };
        let dir = std::env::current_dir().unwrap().join("notepadex");
        let path = dir.join("config.xml");
        let mut all = Problems::default();
        at_every_step(&mut all, "writing", &dir, 1, |drive| {
            empty(&dir);
            crate::app::write_config("config.xml", &config(1)).unwrap();
            let done = drive.fails(|| crate::app::write_config("config.xml", &config(2)));
            is_one_of(&path, &[config(2)]).or_else(|e| match done {
                Ok(()) => Err(format!("said to be written: {e}")),
                Err(_) => is_one_of(&path, &[config(1)]),
            })?;
            crate::app::write_config("config.xml", &config(3))
                .map_err(|e| format!("again: {e}"))?;
            is_one_of(&path, &[config(3)])
        });
        at_every_step(&mut all, "reading", &dir, 1, |drive| {
            empty(&dir);
            crate::app::write_config("config.xml", &config(1)).unwrap();
            crate::app::write_config("config.xml", &config(2)).unwrap();
            drive.fails(|| crate::good_copies::read_config("config.xml"));
            is_one_of(&path, &[config(2)])?;
            match crate::good_copies::read_config("config.xml") == Some(config(2)) {
                true => Ok(()),
                false => Err("other settings are read".into()),
            }
        });
        // a damaged file, whose copy takes its place meanwhile. (Each time the
        // program waits a moment, for one that is only being written.)
        let path = dir.join("shortcuts.xml");
        let mut n = 0;
        at_every_step(&mut all, "repairing", &dir, 4, |drive| {
            empty(&dir);
            // (another text each time: the program knows which one it copied)
            n += 1;
            let text = format!("<NotepadPlus><Macros /><!-- {n} --></NotepadPlus>");
            crate::app::write_config("shortcuts.xml", &text).unwrap();
            std::fs::write(&path, &text[..20]).unwrap();
            drive.fails(|| crate::good_copies::read_config("shortcuts.xml"));
            match crate::good_copies::read_config("shortcuts.xml") {
                Some(read) if read == text => is_one_of(&path, &[text]),
                read => Err(format!("the copy is not used, but {read:?}")),
            }
        });
        all.finish();
    });
}

/// A window with the session of the last one.
fn start(files: &[PathBuf]) -> Ui {
    let mut ui = Ui::sized(false, files, vec2(1000.0, 700.0));
    super::session::keep_session(&mut ui);
    ui
}

/// Draws until `done`. False after a while.
fn until(ui: &mut Ui, done: impl Fn(&mut Ui) -> bool) -> bool {
    let began = Instant::now();
    while !done(ui) {
        if began.elapsed() > Duration::from_secs(20) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
        ui.frame();
    }
    true
}

/// Closes the message box, if there is one.
fn answer(ui: &mut Ui) {
    ui.settle();
    if ui.app().dialogs.has_message() {
        let ok = ui.seen().into_iter().rfind(|s| s.label == "OK");
        ui.click_at(ok.expect("a message has OK").rect.center());
        ui.settle();
    }
}

/// Typing and saving in the window, with the files on the drive that fails.
#[test]
fn the_window_saves() {
    isolated("lost_drive::the_window_saves", || {
        let work = super::work_dir();
        let path = work.join("a.txt");
        let mut all = Problems::default();
        std::fs::write(&path, "text\n").unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&path), vec2(1000.0, 700.0));
        ui.settle();
        let mut n = 0;
        at_every_step(&mut all, "Ctrl+S", &work, 2, |drive| {
            n += 1;
            let before = std::fs::read_to_string(&path).unwrap();
            ui.type_text(&format!("{n} "));
            let text = ui.text();
            let save = |ui: &mut Ui| {
                let ctx = ui.h.ctx.clone();
                ui.app()
                    .run_command(&ctx, crate::resources::cmd::IDM_FILE_SAVE);
                until(ui, |ui| !crate::saving::of_tab(ui.app(), 0))
            };
            let ended = drive.fails(|| save(&mut ui));
            if !ended || ui.app().tabs.len() != 1 || ui.text() != text {
                return Err(format!("the document is not as it was ({ended})"));
            }
            let texts = [text.clone(), before];
            let saved = !ui.app().doc().is_dirty();
            is_one_of(&path, &texts[..if saved { 1 } else { 2 }])?;
            answer(&mut ui);
            ui.app().overwrites = Default::default();
            ui.settle();
            if !save(&mut ui) || ui.app().doc().is_dirty() {
                let told = ui.dialogs();
                return Err(format!("it cannot be saved afterwards: {told:?}"));
            }
            is_one_of(&path, &[text])
        });
        all.finish();
    });
}

/// NotepadEX starts while the drive with its session fails. Whatever it makes
/// of that, the text is there at a later start. Each try is two starts: only
/// some of the steps, chosen at random.
#[test]
fn the_window_starts() {
    isolated("lost_drive::the_window_starts", || {
        let number = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
        let mut rng = nex_damaged::Rng::new(number("NEX_LOST_SEED").unwrap_or(1));
        let sessions = Store::open_default().unwrap().dir().to_path_buf();
        let mut all = Problems::default();
        let words = ["first unsaved", "second unsaved"];
        let mut failed = 0;
        for _ in 0..number("NEX_LOST_STARTS").unwrap_or(20) {
            empty(&sessions);
            let there = Store::open_default().unwrap();
            let mut s = session(1);
            for (t, w) in s.tabs.iter_mut().zip(words) {
                t.text = Some(w.into());
            }
            there.save(&s).unwrap();
            let mut drive = Drive {
                dir: &sessions,
                what: faults::ALL[rng.below(faults::ALL.len())],
                after: rng.below(60) as u32,
                long: LONG[rng.below(LONG.len())],
                failed: Vec::new(),
            };
            drive.fails(|| {
                let mut ui = start(&[]);
                for _ in 0..12 {
                    ui.frame();
                }
                // (it ends, whatever it is doing, while the drive is away)
            });
            failed += u32::from(!drive.failed.is_empty());
            let mut ui = start(&[]);
            until(&mut ui, |ui| crate::session::is_stored(ui.app()));
            let mut found: Vec<String> = (0..ui.app().tabs.len())
                .map(|i| ui.app().tabs[i].doc.text())
                .collect();
            drop(ui);
            // (other sessions get windows of their own)
            for s in there.list() {
                found.extend(there.load(&s.id).iter().flat_map(texts).flatten());
            }
            for gone in words.iter().filter(|w| !found.iter().any(|f| f == *w)) {
                all.add(format!(
                    "{:?} for {} from step {} ({:?}): {gone:?} is gone, there are {found:?}",
                    drive.what,
                    drive.long,
                    drive.after,
                    drive.failed.first()
                ));
            }
        }
        println!("{failed} starts with a drive that failed");
        all.check(failed > 5, || format!("only {failed} starts failed"));
        all.finish();
    });
}

/// A drive of its own, in a file, that is torn away from a program that
/// writes files and its session on it as fast as it can. This is no model:
/// the system's own ext4 loses what was not on the drive.
#[test]
#[ignore = "needs Linux and root, as it mounts a drive"]
fn a_real_drive() {
    const NAME: &str = "lost_drive::a_real_drive";
    const ON: &str = "NEX_REAL_DRIVE";
    if let Some(drive) = std::env::var_os(ON) {
        return write_forever(Path::new(&drive));
    }
    let cuts = std::env::var("NEX_REAL_DRIVE_CUTS");
    let cuts: u32 = cuts.ok().and_then(|n| n.parse().ok()).unwrap_or(40);
    let dir = std::env::temp_dir().join(format!("nex-real-drive-{}", std::process::id()));
    let (home, drive, image) = (dir.join("home"), dir.join("drive"), dir.join("image"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&drive).unwrap();
    let size = std::fs::File::create(&image).unwrap();
    size.set_len(64 << 20).unwrap();
    let run = |program: &str, args: &[&std::ffi::OsStr]| {
        let out = std::process::Command::new(program).args(args).output();
        let out = out.unwrap();
        let told = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{program}: {told}");
    };
    run("mkfs.ext4", &["-q".as_ref(), image.as_ref()]);
    let mount = || {
        let args = [
            "-o".as_ref(),
            "loop".as_ref(),
            image.as_ref(),
            drive.as_ref(),
        ];
        run("mount", &args)
    };
    let mut all = Problems::default();
    let mut rng = nex_damaged::Rng::new(1);
    let mut saves = 0;
    for cut in 0..cuts {
        mount();
        let mut child = super::child(NAME, &home)
            .env(ON, &drive)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let said = home.join("said");
        let began = Instant::now();
        while std::fs::metadata(&said).map_or(0, |m| m.len()) == 0 {
            assert!(began.elapsed() < Duration::from_secs(30), "it saves");
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_micros(rng.below(120_000) as u64));
        tear_away(&drive);
        // it goes on for a while with a drive that is gone
        std::thread::sleep(Duration::from_millis(20));
        child.kill().unwrap();
        child.wait().unwrap();
        run("umount", &[drive.as_ref()]);
        mount();
        let said_so = std::fs::read_to_string(&said).unwrap();
        std::fs::remove_file(&said).unwrap();
        let last = |what: &str| {
            let mut lines = said_so.lines().rev();
            let n = lines.find_map(|l| l.strip_prefix(what)?.parse::<usize>().ok());
            n.unwrap_or(0)
        };
        saves += last("saved ");
        let (least, there) = (last("saved "), std::fs::read(drive.join("a.txt")));
        let there = there.unwrap_or_default();
        // (one more may be there: it was not said yet)
        if !(least..least + 3).any(|n| text("a.txt", n).as_bytes() == there) {
            let len = there.len();
            all.add(format!("cut {cut}: save {least} is gone, {len} bytes"));
        }
        let least = last("stored ");
        let there = Store::at(drive.join("sessions")).load(SESSION);
        // (the drive may go before the first one is stored)
        let none_yet = least == 0 && there.is_none();
        let is = |n| there.as_ref().map(texts) == Some(texts(&session(n)));
        if !none_yet && !(least..least + 3).any(is) {
            all.add(format!("cut {cut}: session {least} is gone"));
        }
        for old in ["a.txt", "sessions"] {
            let old = drive.join(old);
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::remove_dir_all(&old);
        }
        run("umount", &[drive.as_ref()]);
    }
    println!("{saves} saves, {cuts} times without a drive");
    let _ = std::fs::remove_dir_all(&dir);
    all.finish();
}

/// The program on the drive: saves and stores, and says so each time.
fn write_forever(drive: &Path) {
    use std::io::Write;
    let mut said = std::fs::File::create("said").unwrap();
    let there = Store::at(drive.join("sessions"));
    let mut files = Vec::new();
    for n in 1..=usize::MAX {
        if safe_write::write(drive.join("a.txt"), text("a.txt", n)).is_ok() {
            said.write_all(format!("saved {n}\n").as_bytes()).unwrap();
        }
        if store(&there, n, &mut files).is_ok() {
            said.write_all(format!("stored {n}\n").as_bytes()).unwrap();
        }
    }
}

/// From now on nothing gets to the drive any more, nor does what the system
/// did not write yet.
fn tear_away(drive: &Path) {
    use std::os::fd::AsRawFd;
    // EXT4_IOC_SHUTDOWN, without flushing the journal
    const SHUTDOWN: libc::c_ulong = 0x8004_587d;
    let folder = std::fs::File::open(drive).unwrap();
    let how: u32 = 2;
    // SAFETY: it reads the number.
    let done = unsafe { libc::ioctl(folder.as_raw_fd(), SHUTDOWN as _, &how) };
    assert_eq!(done, 0, "{}", std::io::Error::last_os_error());
}
