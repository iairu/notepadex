//! A robot that uses NotepadEX at random, kills it in the middle of things,
//! starts it again and looks whether any text was lost.
//!
//! * A *run* has a folder of its own and follows from its number, the seed.
//!   In it the program is started several times, each time in a process of
//!   its own ([`life`]). Each start brings back the session of the one before.
//! * [`steps`] chooses what to do from what is on the screen: typing, keys,
//!   menus, dialogs, files, other programs that change them.
//! * [`journal`] writes down what the documents had, outside of the reach
//!   of the program. What the program says is stored, and what counts as
//!   saved, has to be there after the next start.
//! * What other programs do comes from the robot, too: [`server`] is one to
//!   open files from, over a stand-in for `ssh`, [`adapter`] a debug adapter,
//!   and [`plugin`] sends what Notepad++ plugins send. Both go on when the
//!   program is killed, as the real ones do.
//! * [`shells`] are in the terminal, go on as well, and have to be there again
//!   (on Linux).
//! * [`kill`] ends the program, on Linux also at a certain write, rename or
//!   removal of a file.
//! * [`power`] turns some of these kills into power cuts (on Linux): what
//!   the program did to files is written down ([`disk`]), and what it did not
//!   wait for may be missing at the next start.
//! * Every step is written down before it is done ([`trace`]). A failure
//!   keeps its folder, with `steps.jsonl` to repeat it and `shorter.jsonl`,
//!   the same without the steps that do not matter.
//!
//! `cargo test` does a few short runs, always the same ones. docs/ROBOT.md
//! says how to let it run for hours, and how to repeat a failure.

mod adapter;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub mod disk;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub mod faults;
mod journal;
mod kill;
mod life;
mod plugin;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub mod power;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(super) mod server;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod shells;
mod steps;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub mod touch;
mod trace;

use nex_damaged::Rng;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use trace::Trace;

/// For the process of one start: the folder of the run, its seed, the
/// number of the start, and the steps to repeat, if any.
const DIR: &str = "NEX_ROBOT_DIR";
const SEED: &str = "NEX_ROBOT_RUN";
const LIFE: &str = "NEX_ROBOT_LIFE";
const PLAY: &str = "NEX_ROBOT_PLAY";
/// Where it writes down what it does to files, for [`power`].
const RECORD: &str = "NEX_ROBOT_RECORD";

/// The port of the debug adapter.
const ADAPTER: &str = "NEX_ROBOT_ADAPTER";

/// How a start ended as it should: closed, or killed by the robot.
const END: &str = "end.txt";
/// What was wrong.
const FAILURE: &str = "failure.txt";

/// Starts in one run, but for the last, which only looks.
const LIVES: usize = 5;
/// A start that does no step for so long hangs.
const PATIENCE: Duration = Duration::from_secs(90);

/// NotepadEX is about to save `bytes` as the file `path`.
pub fn writes(path: &Path, bytes: &[u8]) {
    journal::writes(path, bytes);
}

/// The session is about to be stored as `app` is now.
pub fn stores(app: &crate::app::App) {
    life::stores(app);
}

/// The process of one start.
#[test]
#[ignore = "the robot below starts it"]
fn one_start() {
    life::run();
}

#[test]
fn no_text_is_lost() {
    // (within the process of another test)
    if crate::uitest::running() {
        return;
    }
    if let Some(file) = std::env::var_os("NEX_ROBOT_REPLAY") {
        return repeat(Path::new(&file));
    }
    let number = |name| std::env::var(name).ok()?.trim().parse::<f64>().ok();
    let first = number("NEX_ROBOT_SEED").unwrap_or(1.0) as u64;
    let time = number("NEX_ROBOT_MINUTES").map(|m| Duration::from_secs_f64(m * 60.0));
    let runs =
        number("NEX_ROBOT_RUNS").map_or(if time.is_some() { u64::MAX } else { 2 }, |n| n as u64);
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let at_once = number("NEX_ROBOT_AT_ONCE").map_or(cores.div_ceil(2), |n| n as usize);

    let began = Instant::now();
    let next = AtomicU64::new(0);
    let failures: Mutex<BTreeMap<String, Vec<String>>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..at_once.max(1) {
            scope.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::Relaxed);
                if n >= runs || time.is_some_and(|t| began.elapsed() > t) {
                    break;
                }
                let seed = first.wrapping_add(n);
                let dir = folder().join(format!("run-{seed}"));
                let (what, steps) = match run(&dir, seed, None) {
                    Ok(steps) => {
                        println!("run {seed}: {steps} steps, all text there");
                        let _ = std::fs::remove_dir_all(&dir);
                        continue;
                    }
                    Err(what) => (what, trace::read_all(&dir.join(trace::FILE))),
                };
                let kind = kind(&what);
                println!("run {seed}: FAILED after {} steps: {what}", steps.len());
                let is_new = {
                    let mut all = failures.lock().unwrap();
                    let same = all.entry(kind.clone()).or_default();
                    same.push(format!("{}\n    {what}", dir.display()));
                    same.len() == 1
                };
                // of failures of one kind, the first is made shorter
                if is_new && time.is_some() {
                    shorten(&dir, seed, steps, &kind);
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    let runs = next
        .load(Ordering::Relaxed)
        .saturating_sub(at_once.max(1) as u64);
    println!(
        "{runs} runs in {:.1} minutes",
        began.elapsed().as_secs_f64() / 60.0
    );
    let told: Vec<String> = failures
        .iter()
        .map(|(kind, all)| format!("{} times {kind}, first in {}", all.len(), all[0]))
        .collect();
    assert!(
        told.is_empty(),
        "{}\nTo repeat one: NEX_ROBOT_REPLAY=<folder>/{} (docs/ROBOT.md)",
        told.join("\n"),
        trace::FILE
    );
}

/// The robot itself is tested: it has to see text that is gone.
#[test]
fn notices_what_is_lost() {
    use steps::Step::*;
    if crate::uitest::running() {
        return;
    }
    let dir = folder().join("lost");
    let steps = vec![(0, Type("unsaved ".into())), (0, Rest), (0, Kill)];
    let play = Some(&steps);
    let run_with = |harm: fn(&Path)| run_harmed(&dir, 1, play, harm).map_err(|e| kind(&e));
    assert_eq!(run_with(|_| {}), Ok(3));
    // the session is gone
    let harmed = run_with(|home| {
        std::fs::remove_dir_all(home.join("notepadex/sessions")).unwrap();
    });
    assert_eq!(harmed, Err("text lost after the restart".into()));
    // a saved file is cut short
    let harmed = run_with(|home| std::fs::write(home.join("work/a.txt"), "half").unwrap());
    assert_eq!(harmed, Err("saved file damaged".into()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// What is saved into a file of a server gets there, though NotepadEX is
/// killed or closed right after, or in the middle of it.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn what_is_saved_gets_to_the_server() {
    use steps::Step::*;
    if crate::uitest::running() {
        return;
    }
    let save = Key {
        key: "S".into(),
        ctrl: true,
        shift: false,
        alt: false,
        times: 1,
    };
    let begin = |end: Vec<steps::Step>| {
        let mut steps = vec![OpenRemote("there.txt".into()), Rest, Type("mine ".into())];
        steps.extend(end);
        steps.into_iter().map(|s| (0, s)).collect::<Trace>()
    };
    let ends = [
        ("killed", begin(vec![Slow(150), save.clone(), Kill])),
        // (the file on the server is empty then)
        (
            "cut",
            begin(vec![Slow(150), save.clone(), KillAfter(200_000), Rest]),
        ),
        ("closed", begin(vec![Slow(150), save.clone(), Close])),
        ("down", begin(vec![Reachable(false), save, Close])),
    ];
    std::thread::scope(|scope| {
        for (name, steps) in &ends {
            scope.spawn(move || {
                let dir = folder().join(format!("server-{name}"));
                if let Err(what) = run(&dir, 1, Some(steps)) {
                    panic!("{name}: {what}\nkept in {}", dir.display());
                }
                let there = std::fs::read_to_string(server::home(&dir).join("there.txt"));
                // (what is refused at once is not saved, and shown so)
                if *name != "down" {
                    assert!(there.unwrap().contains("mine "), "{name}");
                }
                let _ = std::fs::remove_dir_all(&dir);
            });
        }
    });
}

fn folder() -> PathBuf {
    std::env::var_os("NEX_ROBOT_KEEP").map_or_else(
        || std::env::temp_dir().join(format!("notepadex-robot-{}", std::process::id())),
        PathBuf::from,
    )
}

/// A failure's kind: what it says before the first colon. A panic is of the
/// place where it happened.
fn kind(what: &str) -> String {
    let line = what.lines().next().unwrap_or_default();
    match line.strip_prefix("panicked at ") {
        Some(at) => format!("panicked at {}", at.trim_end_matches(':')),
        None => line.split(':').next().unwrap_or_default().to_owned(),
    }
}

/// Does the steps in `file` again, a few times when they do not fail at
/// once: threads are never as fast as before.
fn repeat(file: &Path) {
    let steps = trace::read_all(file);
    assert!(!steps.is_empty(), "no steps in {}", file.display());
    // the files at the beginning follow from the seed
    let of_folder =
        |f: &Path| -> Option<u64> { f.file_name()?.to_str()?.strip_prefix("run-")?.parse().ok() };
    let given = std::env::var("NEX_ROBOT_SEED").ok();
    let given = given.and_then(|s| s.trim().parse().ok());
    let seed = given.or_else(|| of_folder(file.parent()?));
    let seed = seed.expect("the folder is named run-<seed>, or set NEX_ROBOT_SEED");
    let dir = folder().join("again");
    for n in 1..=5 {
        if let Err(what) = run(&dir, seed, Some(&steps)) {
            panic!("time {n}: {what}\nkept in {}", dir.display());
        }
        println!("time {n}: nothing was lost");
    }
}

/// Leaves out steps for as long as the run fails in the same way, for some
/// minutes at most.
fn shorten(dir: &Path, seed: u64, mut steps: Trace, wanted: &str) {
    let until = Instant::now() + Duration::from_secs(300);
    let again = dir.with_extension("again");
    let fails = |steps: &Trace| run(&again, seed, Some(steps)).is_err_and(|e| kind(&e) == wanted);
    let before = steps.len();
    let mut size = steps.len().div_ceil(2);
    let found = fails(&steps);
    while found && size > 0 && Instant::now() < until {
        let mut from = 0;
        while from < steps.len() && Instant::now() < until {
            let mut fewer = steps.clone();
            fewer.drain(from..(from + size).min(steps.len()));
            match fails(&fewer) {
                true => steps = fewer,
                false => from += size,
            }
        }
        size /= 2;
    }
    let _ = std::fs::remove_dir_all(&again);
    let file = dir.join("shorter.jsonl");
    match found {
        true => {
            trace::write(&file, &steps);
            println!(
                "run {seed}: {} of {before} steps are enough: {}",
                steps.len(),
                file.display()
            );
        }
        false => println!("run {seed}: did not fail when repeated once"),
    }
}

/// The files the first start opens.
fn files(work: &Path, seed: u64) {
    std::fs::create_dir_all(work.join(".zed")).unwrap();
    std::fs::write(work.join(".zed/tasks.json"), steps::TASKS).unwrap();
    let mut rng = Rng::new(seed);
    let mut write = |name: &str, most: usize| {
        let text = steps::lines(&mut rng, most);
        std::fs::write(work.join(name), text).unwrap();
    };
    write("a.txt", 5);
    write("b.md", 30);
    write("long.txt", 3000);
    let latin: Vec<u8> = steps::lines(&mut rng, 5)
        .chars()
        .filter(char::is_ascii)
        .map(|c| c as u8)
        .chain(*b"\xe9\xe8\r\n")
        .collect();
    std::fs::write(work.join("latin.txt"), latin).unwrap();
}

/// One run: how many steps it had, or what was wrong. With `play`, those
/// steps are done; else they are chosen.
fn run(dir: &Path, seed: u64, play: Option<&Trace>) -> Result<usize, String> {
    run_harmed(dir, seed, play, |_| {})
}

/// `harm` is done to the program's home before the last start.
fn run_harmed(
    dir: &Path,
    seed: u64,
    play: Option<&Trace>,
    harm: impl Fn(&Path),
) -> Result<usize, String> {
    let _ = std::fs::remove_dir_all(dir);
    let home = dir.join("home");
    files(&home.join("work"), seed);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let _server = {
        let server = server::Server::start(dir);
        let mut rng = Rng::new(seed ^ 0x5e4e4);
        for name in ["there.txt", "there.rs"] {
            let text = steps::lines(&mut rng, 40);
            std::fs::write(server::home(dir).join(name), text).unwrap();
        }
        server
    };
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let _ends = shells::Ends(dir);
    let lives = match play {
        Some(steps) => {
            trace::write(&dir.join("play.jsonl"), steps);
            steps.iter().map(|(life, _)| life + 1).max().unwrap_or(0)
        }
        None => LIVES,
    };
    // the last one only looks at what the one before left
    trace::write(&dir.join("none.jsonl"), &Vec::new());
    #[allow(unused_mut)]
    let mut cuts = String::new();
    for life in 0..=lives {
        let play = match play {
            _ if life == lives => {
                harm(&home);
                Some("none.jsonl")
            }
            Some(_) => Some("play.jsonl"),
            None => None,
        };
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let before = (life < lives && loses_power(seed, life)).then(|| power::Files::of(&home));
        start(dir, &home, seed, life, play.map(|p| dir.join(p)))
            .map_err(|e| format!("{e}\nin start {life} of {}{cuts}", lives + 1))?;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if let Some(before) = before {
            if let Some(disk) = cut_power(dir, &home, &before, seed, life) {
                cuts += &format!(", the power was cut at the end of start {life} ({disk:?})");
            }
        }
    }
    // (the last start wrote its end down as a step)
    let steps = trace::read_all(&dir.join(trace::FILE));
    Ok(steps.iter().filter(|(life, _)| *life < lives).count())
}

/// Whether a kill at the end of this start is a power cut. Half of them are,
/// or as `NEX_ROBOT_POWER` says: 0 for none, 1 for all.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn loses_power(seed: u64, life: usize) -> bool {
    match std::env::var("NEX_ROBOT_POWER").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => Rng::new(seed.wrapping_mul(31) ^ life as u64).below(2) == 0,
    }
}

/// When the program was killed, not closed, its files are left as after a
/// power cut.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn cut_power(
    dir: &Path,
    home: &Path,
    before: &power::Files,
    seed: u64,
    life: usize,
) -> Option<power::Disk> {
    let end = std::fs::read_to_string(dir.join(END)).ok()?;
    if !end.starts_with("killed") {
        return None;
    }
    // the shells go with everything else that runs
    shells::end_all(dir);
    let steps = power::read(&dir.join(format!("disk-{life}")));
    let mut rng = Rng::new(seed.wrapping_mul(7919) ^ life as u64);
    let disk = match rng.below(2) {
        0 => power::Disk::Journal,
        _ => power::Disk::Loose,
    };
    power::cut(home, before, &steps, disk, &mut rng);
    // a write in place that was cut short is looked for a moment later
    if std::fs::read_dir(home.join("notepadex/saves")).is_ok_and(|d| d.count() > 0) {
        std::thread::sleep(Duration::from_millis(2100));
    }
    Some(disk)
}

/// The port of the debug adapter, one for all runs.
fn adapter() -> u16 {
    static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *PORT.get_or_init(adapter::start)
}

/// One start of the program, until it ends.
fn start(
    dir: &Path,
    home: &Path,
    seed: u64,
    life: usize,
    play: Option<PathBuf>,
) -> Result<(), String> {
    for old in [END, FAILURE] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    let log = dir.join(format!("output-{life}.txt"));
    let out = std::fs::File::create(&log).unwrap();
    let mut command = crate::uitest::child("robot::one_start", home);
    command
        .env(DIR, dir)
        // the runs are in the folder of a repository, whose files they
        // would share
        .env("GIT_CEILING_DIRECTORIES", home)
        .env(SEED, seed.to_string())
        .env(LIFE, life.to_string())
        .env(RECORD, dir.join(format!("disk-{life}")))
        .env(ADAPTER, adapter().to_string())
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(out);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    command.envs(server::vars(dir)).envs(shells::vars());
    if let Some(play) = play {
        command.env(PLAY, play);
    }
    let mut child = command.spawn().unwrap();
    let steps = dir.join(trace::FILE);
    let (mut size, mut moved) = (0, Instant::now());
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        let now = std::fs::metadata(&steps).map_or(0, |m| m.len());
        if now != size {
            (size, moved) = (now, Instant::now());
        }
        if moved.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            let last = trace::read_all(&steps).pop();
            return Err(format!(
                "hangs: nothing happened for {PATIENCE:?} after {last:?}"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if let Ok(what) = std::fs::read_to_string(dir.join(FAILURE)) {
        return Err(what);
    }
    if dir.join(END).is_file() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).into_owned();
    // "thread 'main' (12) panicked at src/x.rs:1:2:" and the message
    let panic = text.find("panicked at ").map(|at| &text[at..]);
    let what: Vec<&str> = panic.unwrap_or(&text).lines().take(4).collect();
    Err(match panic {
        Some(_) => what.join("\n"),
        None => format!("ended by itself: {status}\n{}", what.join("\n")),
    })
}
