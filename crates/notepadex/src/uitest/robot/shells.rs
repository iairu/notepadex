//! Shells in the terminal, which go on when NotepadEX is killed or closed.
//! The next start has to have each of them again, and it has to do what is
//! typed. A power cut ends them, as it ends all else.
//!
//! What they are told to do harms nothing: they write, wait and end.

use super::kill;
use crate::terminal as term;
use crate::uitest::driver::Ui;
use crate::uitest::{terminals, work_dir};
use nex_damaged::Rng;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// So many at the same time.
const MOST: usize = 4;
/// The shells that the file of the session named after the last step.
const NAMED: &str = "shells.txt";

/// For the environment of the program: shells get a host.
pub fn vars() -> [(&'static str, &'static str); 1] {
    [(terminals::HOST, terminals::ARGS)]
}

// ----- the steps -----------------------------------------------------------------

/// Entries of the Terminal menu and the panel.
const ENTRIES: &[i32] = &[
    term::CMD_TERMINAL,
    term::CMD_TERMINAL_NEW,
    term::CMD_TERMINAL_HERE,
    term::CMD_TERMINAL_RUN_SELECTION,
    term::CMD_TERMINAL_SPLIT_RIGHT,
    term::CMD_TERMINAL_SPLIT_DOWN,
    term::CMD_TERMINAL_SPLIT_RIGHT,
    term::CMD_TERMINAL_FIND,
    term::CMD_TERMINAL_CLOSE,
    term::CMD_TERMINAL_PREV_COMMAND,
    term::CMD_TERMINAL_NEXT_COMMAND,
    term::CMD_TERMINAL_COPY_OUTPUT,
];

/// Nothing waits for long, so that a shell soon hears what is typed next.
const LINES: &[&str] = &[
    "echo w1 日本語 😀 שלום",
    "seq 1 3000",
    "cat long.txt",
    "cat gone.txt",
    "sleep 1",
    "sleep 600 &",
    "(sleep 1; echo later) &",
    "yes w2 | head -n 20000",
    "stty size",
    "cd ..",
    "cat",
    "exit 3",
    "kill -9 $$",
];

/// What a program may write to a terminal: text, escape sequences that
/// exist, others that nearly do, and any bytes.
fn output(rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..1 + rng.below(12) {
        match rng.below(10) {
            0..=1 => out.extend("w3 日本語 👩‍👧 e\u{301}\t".as_bytes()),
            2..=5 => {
                out.extend(b"\x1b[");
                out.extend([&b""[..], b"", b"?", b">", b"="][rng.below(5)]);
                for _ in 0..rng.below(4) {
                    let numbers = [0, 1, 2, 5, 7, 25, 47, 80, 1000, 1049, 2004, 65535];
                    let n: u32 = numbers[rng.below(numbers.len())];
                    out.extend(format!("{n};").bytes());
                }
                out.push(b'@' + rng.below(63) as u8);
            }
            6 => {
                let of = ["0;w4", "7;file:///w5", "8;;http://w6", "133;A", "4;1;red"];
                out.extend(format!("\x1b]{}\x07", of[rng.below(of.len())]).bytes());
            }
            7 => out.extend(b"\x1bPq#0;2;0;0;0#0~~@@vv$-\x1b\\"),
            8 => out.extend([0x1b, b' ' + rng.below(95) as u8]),
            _ => out.extend((0..rng.below(12)).map(|_| 1 + rng.below(255) as u8)),
        }
    }
    out
}

fn line(rng: &mut Rng) -> String {
    if rng.below(2) == 0 {
        return LINES[rng.below(LINES.len())].into();
    }
    let bytes: String = output(rng).iter().map(|b| format!("\\{b:03o}")).collect();
    format!("printf '{bytes}'")
}

pub fn choose(ui: &mut Ui, rng: &mut Rng) -> super::steps::Step {
    use super::steps::Step;
    let running = term::shells(ui.app()).len();
    match rng.below(10) {
        _ if running == 0 => Step::Shell,
        0 if running < MOST => Step::Shell,
        0..=6 => Step::ShellSays(line(rng)),
        // (a split starts one more)
        _ if running < MOST => Step::ShellEntry(ENTRIES[rng.below(ENTRIES.len())]),
        _ => Step::ShellEntry(term::CMD_TERMINAL_CLOSE),
    }
}

pub fn start(ui: &mut Ui) {
    let ctx = ui.h.ctx.clone();
    // (in Restricted Mode it needs what not every computer has)
    term::try_shell(ui.app(), &ctx, work_dir(), &["/bin/sh"]);
    ui.settle();
}

/// Types a line into the shell shown, if there is one.
pub fn says(ui: &mut Ui, line: &str) {
    let first = term::shells(ui.app()).into_iter().next();
    let shown = term::shown_shell(ui.app()).or(first);
    if let Some(host) = shown {
        term::type_into(ui.app(), &host, &format!("{line}\r"));
        // it answers soon, and is not waited for
        std::thread::sleep(Duration::from_millis(20));
    }
    ui.settle();
}

pub fn entry(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    term::run(ui.app(), &ctx, id);
    ui.settle();
}

// ----- what has to be there again --------------------------------------------------

fn running_dir() -> PathBuf {
    crate::app::local_config_dir().join("terminal/running")
}

fn runs(host: &str) -> bool {
    nex_terminal::client::is_running(&running_dir(), host)
}

/// The hosts that the files of the sessions name, or what is wrong with one
/// of those files.
fn named() -> Result<BTreeSet<String>, String> {
    let dir = crate::app::local_config_dir().join("terminal/sessions");
    let mut hosts = BTreeSet::new();
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = f.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(text) = std::fs::read(&path) else {
            continue;
        };
        let v: serde_json::Value = serde_json::from_slice(&text)
            .map_err(|e| format!("terminals damaged: {}: {e}", path.display()))?;
        let panes = v["panes"].as_object().into_iter().flatten();
        hosts.extend(panes.filter_map(|(_, p)| Some(p["host"].as_str()?.to_owned())));
    }
    Ok(hosts)
}

/// After a step: writes down which shells the next start will know of.
pub fn note(ui: &mut Ui) {
    let dir = kill::dir().unwrap_or_default();
    let shells = term::shells(ui.app());
    let file = dir.join(NAMED);
    if shells.is_empty() && !file.exists() {
        return;
    }
    let named = named().unwrap_or_default();
    let both: Vec<String> = shells.into_iter().filter(|h| named.contains(h)).collect();
    let _ = std::fs::write(file, both.join("\n"));
}

/// Before NotepadEX starts: the shells it has to find.
pub fn left(dir: &Path) -> Result<Vec<String>, String> {
    let now = named()?;
    let before = std::fs::read_to_string(dir.join(NAMED)).unwrap_or_default();
    let forgotten = |h: &&str| !now.contains(*h) && runs(h);
    if before.lines().any(|h| forgotten(&h)) {
        // (one that was just closed ends)
        std::thread::sleep(Duration::from_millis(1500));
        if let Some(h) = before.lines().find(forgotten) {
            return Err(format!(
                "shell forgotten: {h} runs, and the file of the session does not name it any more"
            ));
        }
    }
    Ok(now.into_iter().filter(|h| runs(h)).collect())
}

/// After it started: they are there, and hear what is typed.
pub fn back(ui: &mut Ui, left: &[String]) -> Result<(), String> {
    if left.is_empty() {
        return Ok(());
    }
    ui.settle();
    for host in left {
        if !term::has_shell(ui.app(), host) {
            std::thread::sleep(Duration::from_millis(500));
            if runs(host) {
                return Err(format!("shell lost: {host} runs, and no terminal has it"));
            }
            continue;
        }
        let heard = work_dir().join(format!(".heard-{host}"));
        let quoted = crate::tasks::quote_posix(&heard.display().to_string());
        let end = Instant::now() + Duration::from_secs(20);
        // whatever it does, or was in the middle of being told, is over
        while !heard.exists() && term::shells(ui.app()).contains(host) {
            if Instant::now() > end {
                return Err(format!("shell deaf: {host} does not do what is typed"));
            }
            term::type_into(ui.app(), host, "\x03");
            // (what was typed before the shell took notice is thrown away)
            for _ in 0..20 {
                ui.frame();
                std::thread::sleep(Duration::from_millis(5));
            }
            // (`: >` is what a restricted shell, rbash, refuses to do)
            term::type_into(ui.app(), host, &format!("touch {quoted}\r"));
            let again = Instant::now() + Duration::from_secs(1);
            while !heard.exists() && Instant::now() < again {
                ui.frame();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let _ = std::fs::remove_file(&heard);
    }
    ui.settle();
    Ok(())
}

/// After a pause: the next start would find every shell.
pub fn all_named(ui: &mut Ui) -> Result<(), String> {
    let shells = term::shells(ui.app());
    if shells.is_empty() {
        return Ok(());
    }
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let named = named()?;
        let Some(h) = shells.iter().find(|h| !named.contains(*h) && runs(h)) else {
            return Ok(());
        };
        if Instant::now() > end {
            return Err(format!("shell not noted: {h} is not in the session's file"));
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.frame();
    }
}

// ----- the computer's side -----------------------------------------------------------

/// Ends all that NotepadEX has started in the run in `dir` and that still
/// goes on.
pub fn end_all(dir: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let mut wanted = format!("{}=", super::DIR).into_bytes();
    wanted.extend(dir.as_os_str().as_bytes());
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let mut any = false;
        for f in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = f.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else {
                continue;
            };
            let vars = std::fs::read(f.path().join("environ")).unwrap_or_default();
            if vars.split(|b| *b == 0).any(|v| v == wanted) {
                any = true;
                // SAFETY: a plain call.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
        if !any || Instant::now() > end {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Ends them when it is dropped.
pub struct Ends<'a>(pub &'a Path);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        end_all(self.0);
    }
}
