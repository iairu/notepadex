//! What is left when the power goes in the middle of writing files.
//!
//! A program writes files in a process of its own and says when something
//! has to be safe. Then its files are looked at as they may be after a power
//! cut at each of its steps on the disk, in several ways for each
//! ([`super::robot::power`]). The robot does the same with the whole
//! program, at random.

use super::robot::disk;
use super::robot::power::{self, Disk, Files, Step};
use nex_damaged::Rng;
use nex_session::store::Store;
use nex_session::{Session, TabState};
use std::path::{Path, PathBuf};

/// The states of the disk that are looked at for each cut.
const STATES: u64 = 12;

const RECORD: &str = "NEX_POWER_RECORD";

/// A program that writes files, and what they looked like before.
struct Written {
    home: PathBuf,
    before: Files,
    steps: Vec<Step>,
}

/// What the program said before step `n`, last first.
fn said(steps: &[Step]) -> impl Iterator<Item = &str> {
    steps.iter().rev().filter_map(|s| match &s.op {
        power::Op::Said(what) => Some(&what[..]),
        _ => None,
    })
}

/// Runs `body` in a process of its own, in a home that has the files of
/// `prepare`. None in that process.
fn written(name: &str, prepare: impl FnOnce(&Path), body: impl FnOnce(&Path)) -> Option<Written> {
    if let Some(record) = std::env::var_os(RECORD) {
        let home = std::env::current_dir().unwrap();
        disk::record(Path::new(&record), &home);
        body(&home);
        return None;
    }
    let dir = std::env::temp_dir().join(format!("nex-power-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("notepadex")).unwrap();
    std::fs::create_dir_all(home.join("work")).unwrap();
    prepare(&home);
    let before = Files::of(&home);
    let out = super::child(&format!("power_cuts::{name}"), &home)
        .env(RECORD, dir.join("record"))
        .output()
        .unwrap();
    let told = [&out.stdout[..], &out.stderr].concat();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&told));
    let steps = power::read(&dir.join("record"));
    // the record has to have everything, or the test tests nothing
    let unseen = power::unseen(&power::all(&before, &steps), &Files::of(&home));
    assert!(unseen.is_empty(), "not in the record: {unseen:?}");
    assert!(steps.len() > 5, "{} steps", steps.len());
    Some(Written {
        home,
        before,
        steps,
    })
}

impl Written {
    /// Cuts the power after each step, and lets `check` look at the home,
    /// with the steps that were done.
    fn at_every_step(&self, check: impl Fn(&Path, &[Step]) -> Result<(), String>) {
        let mut wrong = Vec::new();
        for n in 0..=self.steps.len() {
            for state in 0..STATES {
                let steps = &self.steps[..n];
                let mut rng = Rng::new(n as u64 * 1009 + state);
                let disk = if state % 2 == 0 {
                    Disk::Journal
                } else {
                    Disk::Loose
                };
                power::after(&self.before, steps, disk, &mut rng).put(&self.home);
                if let Err(what) = check(&self.home, steps) {
                    let last = steps.last().map(|s| &s.op);
                    wrong.push(format!(
                        "cut after step {n}, {last:?}, {disk:?} {state}: {what}"
                    ));
                }
            }
        }
        let cuts = (self.steps.len() as u64 + 1) * STATES;
        assert!(
            wrong.is_empty(),
            "wrong after {} of {cuts} power cuts:\n{}",
            wrong.len(),
            wrong[..wrong.len().min(12)].join("\n")
        );
        let _ = std::fs::remove_dir_all(self.home.parent().unwrap());
    }
}

/// The `n`th text of a file, longer or shorter than the one before.
fn text(name: &str, n: usize) -> String {
    let lines = [3, 900, 40, 2000][n % 4];
    (0..lines)
        .map(|l| format!("{name} version {n} line {l}\n"))
        .collect()
}

/// The version of the last `<name>=<n>` that was said, 0 at first.
fn safe(steps: &[Step], name: &str) -> usize {
    said(steps)
        .find_map(|s| s.strip_prefix(name)?.strip_prefix('=')?.parse().ok())
        .unwrap_or(0)
}

/// A file has a whole version, and none from before the one that is safe.
fn is_whole(steps: &[Step], name: &str, there: Option<&[u8]>) -> Result<(), String> {
    let least = safe(steps, name);
    let there = match there {
        Some(b) => b,
        // (a new file)
        None if least == 0 => return Ok(()),
        None => return Err(format!("{name} is gone, version {least} was safe")),
    };
    match (0..9).find(|n| text(name, *n).as_bytes() == there) {
        Some(n) if n >= least => Ok(()),
        Some(n) => Err(format!("{name} has version {n}, and {least} was safe")),
        None => {
            let start = String::from_utf8_lossy(&there[..there.len().min(40)]).into_owned();
            let len = there.len();
            Err(format!("{name} is damaged: {len} bytes, {start:?}"))
        }
    }
}

#[test]
fn saved_files() {
    let prepare = |home: &Path| {
        for name in ["a.txt", "linked.txt"] {
            std::fs::write(home.join("work").join(name), text(name, 0)).unwrap();
        }
        // one that is written in place
        std::fs::hard_link(home.join("work/linked.txt"), home.with_file_name("second")).unwrap();
    };
    let body = |home: &Path| {
        let saves = home.join("notepadex/saves");
        nex_core::safe_write::set_recovery_dir(Some(saves));
        for n in 1..5 {
            for name in ["a.txt", "linked.txt", "new.txt"] {
                nex_core::safe_write::write(home.join("work").join(name), text(name, n)).unwrap();
                disk::say(&format!("{name}={n}"));
            }
        }
    };
    let Some(written) = written("saved_files", prepare, body) else {
        return;
    };
    written.at_every_step(|home, steps| {
        // the start after the power cut finds what was written in place
        let saves = home.join("notepadex/saves");
        for copy in std::fs::read_dir(&saves).into_iter().flatten().flatten() {
            let copy = std::fs::File::options()
                .write(true)
                .open(copy.path())
                .unwrap();
            copy.set_modified(std::time::UNIX_EPOCH).unwrap();
        }
        for u in nex_core::safe_write::unfinished(&saves) {
            std::fs::write(&u.path, &u.bytes).unwrap();
        }
        ["a.txt", "linked.txt", "new.txt"]
            .iter()
            .try_for_each(|name| {
                let there = std::fs::read(home.join("work").join(name)).ok();
                is_whole(steps, name, there.as_deref())
            })
    });
}

const SESSION: &str = "0123456789abcdef";

/// The session `n`: some texts stay, some change, one goes.
fn session(n: usize) -> Session {
    let tab = |name: &str, n: usize| TabState {
        untitled: name.into(),
        dirty: true,
        text: Some(text(name, n)),
        ..TabState::default()
    };
    let mut s = Session::new(SESSION);
    s.updated_ms = n as u64;
    s.tabs = vec![tab("stays", 0), tab("changes", n), tab("sometimes", n / 2)];
    if n % 2 == 1 {
        s.tabs.push(tab("goes", n));
    }
    s
}

#[test]
fn sessions() {
    let store = |home: &Path| Store::at(home.join("notepadex/sessions"));
    let body = |home: &Path| {
        let mut files: Vec<(String, String)> = Vec::new();
        for n in 1..7 {
            let mut s = session(n);
            for t in &mut s.tabs {
                let text = t.text.as_ref().unwrap();
                let known = files.iter().find(|(t, _)| t == text);
                t.text_file = known.map(|(_, f)| f.clone());
            }
            let saved = store(home).save(&s).unwrap();
            files = (s.tabs.iter().zip(saved))
                .map(|(t, f)| (t.text.clone().unwrap(), f.unwrap()))
                .collect();
            disk::say(&format!("session={n}"));
        }
    };
    let Some(written) = written("sessions", |_| {}, body) else {
        return;
    };
    written.at_every_step(|home, steps| {
        let least = safe(steps, "session");
        let Some(there) = store(home).load(SESSION) else {
            return match least {
                0 => Ok(()),
                n => Err(format!("no session, and {n} was safe")),
            };
        };
        let n = there.updated_ms as usize;
        if n < least {
            return Err(format!("session {n}, and {least} was safe"));
        }
        // (without its JSON, the texts of a first one that never was safe)
        if least == 0
            && there
                .tabs
                .iter()
                .all(|t| t.untitled.starts_with("recovered"))
        {
            return Ok(());
        }
        let texts =
            |s: Session| -> Vec<_> { s.tabs.into_iter().map(|t| (t.untitled, t.text)).collect() };
        match texts(there) == texts(session(n)) {
            true => Ok(()),
            false => Err(format!("session {n} without its texts")),
        }
    });
}

#[test]
fn settings() {
    fn config(n: usize) -> String {
        let n = n.to_string();
        format!("<NotepadPlus><GUIConfigs><GUIConfig name=\"power\">{n}</GUIConfig></GUIConfigs></NotepadPlus>")
    }
    let body = |_: &Path| {
        for n in 1..6 {
            crate::app::write_config("config.xml", &config(n)).unwrap();
            disk::say(&format!("config={n}"));
            crate::vault::write_note("power", &n.to_string()).unwrap();
            disk::say(&format!("note={n}"));
        }
    };
    let Some(written) = written("settings", |_| {}, body) else {
        return;
    };
    written.at_every_step(|home, steps| {
        let there = |name: &str| std::fs::read_to_string(home.join("notepadex").join(name)).ok();
        for (name, there, all) in [
            ("config", there("config.xml"), config as fn(usize) -> String),
            ("note", there("keys/power"), |n| n.to_string()),
        ] {
            let least = safe(steps, name);
            let ok = match &there {
                None => least == 0,
                Some(t) => (least..6).any(|n| *t == all(n)),
            };
            if !ok {
                return Err(format!("{name} {least} was safe, now {there:?}"));
            }
        }
        Ok(())
    });
}

#[test]
fn replaced_files() {
    use crate::replace_files::edit_file;
    use crate::undo_log::{take_over_in, Head, Log};
    const FILES: usize = 6;
    let name = |n: usize| format!("{n}.txt");
    let prepare = |home: &Path| {
        for n in 0..FILES {
            std::fs::write(home.join("work").join(name(n)), text(&name(n), 0)).unwrap();
        }
    };
    let body = |home: &Path| {
        let log = Log::new(Head::default(), true);
        for n in 0..FILES {
            let (path, was) = (home.join("work").join(name(n)), text(&name(n), 0));
            let all = 0..was.chars().count();
            let edits = [(all, text(&name(n), 1))];
            edit_file(&path, &name(n), &was, &edits, Some(&log)).unwrap();
        }
        log.done();
    };
    let Some(written) = written("replaced_files", prepare, body) else {
        return;
    };
    // A program that another test starts at this moment has a copy of the lock
    // on the file that was looked at last, until it runs.
    let take_over = |home: &Path| {
        let started = std::time::Instant::now();
        loop {
            let (found, held) = take_over_in(&home.join("notepadex/replacements"));
            if !held {
                return found;
            }
            assert!(started.elapsed().as_secs() < 30, "somebody holds the file");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    written.at_every_step(|home, steps| {
        let found = take_over(home);
        let undone: Vec<_> = found.iter().flat_map(|f| &f.files).collect();
        (0..FILES).try_for_each(|n| {
            let path = home.join("work").join(name(n));
            let there = std::fs::read(&path).ok();
            is_whole(steps, &name(n), Some(there.as_deref().unwrap_or_default()))?;
            // what was changed can be undone
            let is_new = there.unwrap() == text(&name(n), 1).as_bytes();
            match is_new && !undone.iter().any(|u| u.path().ends_with(name(n))) {
                true => Err(format!(
                    "{} was changed, and nothing takes that back",
                    name(n)
                )),
                false => Ok(()),
            }
        })
    });
}

/// A file too large to load: its changes, and saving it.
#[test]
fn huge_files() {
    use super::driver::Ui;
    use super::huge_edits as huge;
    const LOOK: &str = "NEX_POWER_LOOK";
    const TYPED: [&str; 4] = ["", "one ", "two ", "three "];
    let line = |n: usize| TYPED[..=n].concat() + huge::LINE.trim_end();
    let version = |there: &str| (0..TYPED.len()).find(|n| line(*n) == there);

    // the start after the power cut
    if let Some(to) = std::env::var_os(LOOK) {
        let mut ui = huge::open(&[]);
        let rows = huge::rows(&mut ui);
        std::fs::write(to, rows.first().map_or("", |r| r)).unwrap();
        return;
    }
    let prepare = |home: &Path| {
        std::fs::write(home.join("work/huge.txt"), huge::LINE.repeat(5000)).unwrap();
    };
    let body = |home: &Path| {
        let mut ui = huge::on_demand(&home.join("work/huge.txt"));
        let stored = |ui: &mut Ui, n: usize| {
            huge::stored(ui);
            disk::say(&format!("huge={n}"));
        };
        stored(&mut ui, 0);
        disk::say("begun");
        for (n, typed) in TYPED.iter().enumerate().skip(1) {
            ui.type_text(typed);
            stored(&mut ui, n);
            if n == 2 {
                huge::save(&mut ui);
                disk::say(&format!("file={n}"));
                stored(&mut ui, n);
            }
        }
    };
    let Some(written) = written("huge_files", prepare, body) else {
        return;
    };
    let steps = &written.steps;
    let begun = steps.len() - said_before(steps, "begun");
    // each look is a start of the program: only some of the cuts
    let cuts = std::env::var("NEX_POWER_CUTS")
        .ok()
        .and_then(|n| n.parse().ok());
    let mut wrong = Vec::new();
    for look in 0..cuts.unwrap_or(16) {
        let mut rng = Rng::new(look);
        let n = begun + rng.below(steps.len() - begun + 1);
        let disk = [Disk::Journal, Disk::Loose][look as usize % 2];
        let steps = &steps[..n];
        power::after(&written.before, steps, disk, &mut rng).put(&written.home);
        let result = written.home.with_file_name("row");
        let out = super::child("power_cuts::huge_files", &written.home)
            .env(LOOK, &result)
            .output()
            .unwrap();
        let row = std::fs::read_to_string(&result).unwrap_or_default();
        let _ = std::fs::remove_file(&result);
        let file = std::fs::read_to_string(written.home.join("work/huge.txt")).unwrap_or_default();
        let (first, rest) = file.split_once('\n').unwrap_or_default();
        let ok = out.status.success()
            && version(&row).is_some_and(|n| n >= safe(steps, "huge"))
            && version(first).is_some_and(|n| n >= safe(steps, "file"))
            && rest == huge::LINE.repeat(4999);
        if !ok {
            let last = steps.last().map(|s| &s.op);
            let (huge, saved) = (safe(steps, "huge"), safe(steps, "file"));
            wrong.push(format!(
                "cut after step {n}, {last:?}, {disk:?} {look}: {row:?} in the window, {first:?} in the file \
                 ({} bytes); {huge} and {saved} were safe",
                file.len()
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    let _ = std::fs::remove_dir_all(written.home.parent().unwrap());
}

/// How many steps there are after `what` was said.
fn said_before(steps: &[Step], what: &str) -> usize {
    let is = |s: &Step| matches!(&s.op, power::Op::Said(w) if w == what);
    steps.iter().rev().take_while(|s| !is(s)).count()
}
