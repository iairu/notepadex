//! The computer has no memory left while the program types, saves and stores
//! its session.
//!
//! The program runs in a process of its own, which may have only a little
//! more memory than it has, and that is taken away bit by bit. Whatever asks
//! for memory last ends the program, or fails. Then the file is looked at,
//! and the next start: what was saved and what was stored has to be there.

use super::driver::Ui;
use super::Problems;
use crate::resources::cmd::*;
use egui::vec2;
use nex_damaged::Rng;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

const NAME: &str = "no_memory::nothing_is_damaged";
/// The number of the run, for the process that runs out of memory.
const RUN: &str = "NEX_NO_MEMORY";
/// Where the next start writes what it has.
const LOOK: &str = "NEX_NO_MEMORY_LOOK";
const ROUNDS: usize = 400;

/// What the file has at first, and what the unsaved document has.
fn body(name: &str) -> String {
    format!("{name} and its text\n").repeat(40_000)
}

/// The text after the `n`th round, which types its number.
fn text(name: &str, n: usize) -> String {
    let mut all = String::new();
    for k in 1..=n {
        let _ = write!(all, "{k} ");
    }
    all + &body(name)
}

/// Which round a text is of.
fn round(name: &str, there: &str) -> Option<usize> {
    let typed = there.strip_suffix(&body(name))?;
    let n = typed.split_whitespace().count();
    (text(name, n) == there).then_some(n)
}

fn start(files: &[std::path::PathBuf]) -> Ui {
    let mut ui = Ui::sized(false, files, vec2(1000.0, 700.0));
    super::session::keep_session(&mut ui);
    ui.settle();
    ui
}

/// Lets this process have `spare` more bytes than it has.
fn limit(spare: u64) {
    let pages = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = pages.split(' ').next().unwrap().parse().unwrap();
    // SAFETY: plain calls of the C library.
    unsafe {
        let most = pages * libc::sysconf(libc::_SC_PAGESIZE) as u64 + spare;
        let limit = libc::rlimit {
            rlim_cur: most,
            rlim_max: most,
        };
        assert_eq!(libc::setrlimit(libc::RLIMIT_AS, &limit), 0);
        // no file of all its memory for each run
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &none);
    }
}

/// Takes `bytes` for good. Nothing happens when there are none.
fn take(bytes: usize) {
    let mut v: Vec<u8> = Vec::new();
    if v.try_reserve_exact(bytes).is_ok() {
        v.resize(bytes, 1);
        std::mem::forget(v);
    }
}

/// The program that runs out of memory.
fn run_out(run: u64) {
    let mut rng = Rng::new(run);
    let file = std::env::current_dir().unwrap().join("work/a.txt");
    let mut ui = start(&[file]);
    let ctx = ui.h.ctx.clone();
    // the second document is in no file
    ui.app().run_command(&ctx, IDM_FILE_NEW);
    ui.settle();
    let i = ui.app().active;
    ui.app().tabs[i].doc.set_text(&body("new"));
    ui.app().tabs[i].doc.select(0, 0);
    let mut said = std::fs::File::create("said").unwrap();
    limit((64 + rng.below(64) as u64) << 20);
    for n in 1..=ROUNDS {
        take(rng.below(4 << 20));
        for i in 0..2 {
            ui.app().activate(i);
            // (the editor has the keyboard a frame later)
            ui.settle();
            ui.type_text(&format!("{n} "));
        }
        ui.app().activate(0);
        ui.app().run_command(&ctx, IDM_FILE_SAVE);
        let began = Instant::now();
        let done = |ui: &mut Ui| {
            !crate::saving::of_tab(ui.app(), 0) && crate::session::is_stored(ui.app())
        };
        while !done(&mut ui) && began.elapsed() < Duration::from_secs(3) {
            ui.frame();
        }
        if !crate::saving::of_tab(ui.app(), 0) && !ui.app().tabs[0].doc.is_dirty() {
            let _ = said.write_all(format!("saved {n}\n").as_bytes());
        }
        if crate::session::is_stored(ui.app()) {
            let _ = said.write_all(format!("stored {n}\n").as_bytes());
        }
    }
}

/// The start after that.
fn look(to: &Path) {
    let mut ui = start(&[]);
    let mut out = String::new();
    for i in 0..ui.app().tabs.len() {
        let doc = &ui.app().tabs[i].doc;
        let name = if doc.path.is_some() { "a.txt" } else { "new" };
        let n = round(name, &doc.text());
        let _ = writeln!(
            out,
            "{name} {}",
            n.map_or("damaged".into(), |n| n.to_string())
        );
    }
    std::fs::write(to, out).unwrap();
}

/// The number after the last `what` in `lines`.
fn last(lines: &str, what: &str) -> Option<usize> {
    let mut found = lines.lines().rev().filter_map(|l| l.strip_prefix(what));
    found.next()?.trim().parse().ok()
}

fn one(home: &Path, run: u64, all: &mut Problems) -> bool {
    std::fs::create_dir_all(home.join("work")).unwrap();
    let file = home.join("work/a.txt");
    std::fs::write(&file, body("a.txt")).unwrap();
    let out = super::child(NAME, home)
        .env(RUN, run.to_string())
        .output()
        .unwrap();
    let said = std::fs::read_to_string(home.join("said")).unwrap_or_default();
    let (saved, stored) = (last(&said, "saved "), last(&said, "stored "));
    println!(
        "run {run}: {}, saved {saved:?}, stored {stored:?}",
        out.status
    );
    let there = std::fs::read_to_string(&file).unwrap_or_default();
    match round("a.txt", &there) {
        Some(n) if n >= saved.unwrap_or(0) => {}
        n => all.add(format!(
            "run {run}: the file has round {n:?} in {} bytes, {saved:?} was saved: {:?}",
            there.len(),
            there.get(..40)
        )),
    }
    let found = home.join("found");
    let next = super::child(NAME, home).env(LOOK, &found).output().unwrap();
    let found = std::fs::read_to_string(&found).unwrap_or_default();
    if !next.status.success() {
        all.add(format!("run {run}: the next start: {}", next.status));
    }
    if let Some(least) = stored {
        if last(&found, "new ").is_none_or(|n| n < least) {
            all.add(format!("run {run}: {least} was stored, now {found:?}"));
        }
    }
    !out.status.success() && stored.is_some()
}

#[test]
fn nothing_is_damaged() {
    if let Ok(run) = std::env::var(RUN) {
        return run_out(run.parse().unwrap());
    }
    if let Some(to) = std::env::var_os(LOOK) {
        return look(Path::new(&to));
    }
    let runs = std::env::var("NEX_NO_MEMORY_RUNS")
        .ok()
        .and_then(|n| n.parse().ok());
    let dir = std::env::temp_dir().join(format!("nex-no-memory-{}", std::process::id()));
    let mut all = Problems::default();
    let mut ended = 0;
    let runs = runs.unwrap_or(4);
    for run in 0..runs {
        let home = dir.join(run.to_string());
        ended += u32::from(one(&home, run, &mut all));
        let _ = std::fs::remove_dir_all(&home);
    }
    let _ = std::fs::remove_dir_all(&dir);
    all.check(ended > 0, || {
        format!("none of {runs} runs ran out of memory after it had stored")
    });
    all.finish();
}
