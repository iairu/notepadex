//! One run of the program, from its start to its end: looks what came back,
//! uses it, and closes it or is killed.

use super::journal::{self, short, until_open, Doc, Journal};
use super::steps::{self, perform, wait, Step};
use super::{kill, trace, DIR, END, FAILURE};
use crate::uitest::driver::Ui;
use crate::uitest::{take_outside, take_ran, work_dir};
use egui::ViewportId;
use nex_damaged::Rng;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

thread_local! {
    static JOURNAL: RefCell<Option<Journal>> = const { RefCell::new(None) };
}

fn journal<R>(f: impl FnOnce(&mut Journal) -> R) -> R {
    JOURNAL.with(|j| f(j.borrow_mut().as_mut().expect("a journal")))
}

/// The next start may have the documents as they are now, in the middle of a
/// frame: the end can come before that is over.
pub fn stores(app: &crate::app::App) {
    JOURNAL.with(|j| {
        if let Some(j) = j.borrow_mut().as_mut() {
            j.look(app);
        }
    });
}

fn journal_file(dir: &Path, life: usize) -> PathBuf {
    dir.join(format!("documents-{life}.jsonl"))
}

/// Something is wrong: `what` begins with the kind of failure and a colon.
fn fail(what: &str) -> ! {
    println!("FAILURE {what}");
    if let Some(dir) = kill::dir() {
        let _ = std::fs::write(dir.join(FAILURE), what);
    }
    std::process::exit(3);
}

/// What other users wrote into files of the server, in all starts.
const BY_OTHERS: &str = "server-others.txt";

fn note_on_server(dir: &Path, text: &[u8]) {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    let file = options.create(true).append(true).open(dir.join(BY_OTHERS));
    let _ = file.and_then(|mut f| writeln!(f, "{}", journal::hash(text)));
}

fn on_server(dir: &Path) -> Vec<u64> {
    let text = std::fs::read_to_string(dir.join(BY_OTHERS)).unwrap_or_default();
    text.lines().filter_map(|l| l.parse().ok()).collect()
}

/// The path that a document opened from `path` has. The folder for temporary
/// files may have a short name on Windows (`RUNNER~1`), a document never.
fn as_opened(path: &Path) -> PathBuf {
    let real = nex_core::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    nex_core::wsl::normalize(&real)
}

/// The seconds between two frames, as the program sees them.
const STEP: f32 = 0.1;

/// The first start opens the files of the working folder.
fn start(life: usize) -> Ui {
    let mut args: Vec<std::ffi::OsString> = vec!["-multiInst".into()];
    if life == 0 {
        let mut files: Vec<PathBuf> = std::fs::read_dir(work_dir())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        args.extend(files.into_iter().map(Into::into));
    }
    let mut ui = Ui::launched(false, args, steps::SIZE, STEP);
    until_open(&mut ui);
    ui
}

/// Runs in a process of its own.
pub fn run() {
    let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else {
        return;
    };
    let number = |name| std::env::var(name).unwrap().parse::<u64>().unwrap();
    let (seed, life) = (number(super::SEED), number(super::LIFE) as usize);
    let steps = std::env::var_os(super::PLAY).map(|file| trace::read(Path::new(&file), life));

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if let Some(record) = std::env::var_os(super::RECORD) {
        super::disk::record(Path::new(&record), &dir.join("home"));
    }
    let only_looks = steps.as_ref().is_some_and(Vec::is_empty);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if only_looks && seed % 2 == 1 {
        // (else it is back a little later)
        super::server::reachable(&dir, true);
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let shells = super::shells::left(&dir).unwrap_or_else(|what| fail(&what));
    let mut ui = start(life);
    let old = life
        .checked_sub(1)
        .and_then(|before| Journal::read(&journal_file(&dir, before)));
    let mut new = Journal::begin(&journal_file(&dir, life));
    new.look(ui.app());
    if let Some(old) = old {
        let lost = old.lost(new.last(), &new);
        if !lost.is_empty() {
            fail(&lost.join("\n"));
        }
        // the session is the one that was there
        new.stored = None;
    }
    JOURNAL.with(|j| *j.borrow_mut() = Some(new));
    ui.on_frame = Some(|app| journal(|j| j.look(app)));

    let mut robot = Robot { ui, life, dir };
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if let Err(what) = super::shells::back(&mut robot.ui, &shells) {
        fail(&what);
    }
    if only_looks {
        robot.arrived(true);
    }
    match steps {
        Some(steps) => {
            for step in &steps {
                robot.step(step);
            }
        }
        None => robot.wander(seed),
    }
    // what a kill that was planned did not come to
    robot.step(&Step::Kill);
}

struct Robot {
    ui: Ui,
    life: usize,
    dir: PathBuf,
}

impl Robot {
    fn wander(&mut self, seed: u64) {
        let mut rng = Rng::new(seed.wrapping_mul(1009) ^ (self.life as u64 + 1));
        // some starts are mostly about other programs
        let others = if rng.below(3) == 0 { 35 } else { 3 };
        for _ in 0..rng.below(60) + 5 {
            let step = steps::choose(&mut self.ui, &mut rng, others);
            self.step(&step);
        }
        let end = match rng.below(10) {
            0..=1 => Step::Close,
            2..=6 => Step::KillOnDisk(1 + rng.below(40) as u32),
            7..=8 => Step::KillAfter(rng.below(400_000) as u64),
            _ => Step::Kill,
        };
        self.step(&end);
        for _ in 0..12 {
            let step = steps::choose(&mut self.ui, &mut rng, others);
            self.step(&step);
        }
    }

    /// Does a step, written down first, and looks at what it did.
    fn step(&mut self, step: &Step) {
        trace::add(&self.dir, self.life, step);
        let before = Before::of(&mut self.ui);
        self.ui.window.clear();
        take_ran();
        take_outside();
        match step {
            Step::Rest => self.rest(),
            Step::Close => self.close(),
            Step::Outside(name, text) | Step::TaskWrites(name, text) => {
                let path = as_opened(&work_dir()).join(name).display().to_string();
                journal(|j| j.outside(path, text.as_bytes()));
                perform(&mut self.ui, step);
            }
            Step::OutsideRemote(_, text) => {
                note_on_server(&self.dir, text.as_bytes());
                perform(&mut self.ui, step);
            }
            _ => perform(&mut self.ui, step),
        }
        // saved over a file that another tab has: for that tab somebody else
        // changed it
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if let Step::SaveRemote(name) = step {
            let file = super::server::home(&self.dir).join(name);
            let of_it = |d: &&Doc| {
                crate::sftp::parse_url(&d.name).is_some_and(|(_, p)| Path::new(&p) == file)
            };
            let tabs = journal(|j| j.last().iter().filter(of_it).count());
            if let (2.., Ok(bytes)) = (tabs, std::fs::read(&file)) {
                note_on_server(&self.dir, &bytes);
            }
        }
        // File > Exit, or the last document was asked about
        while self.ui.window.iter().any(|w| w == "Close") {
            self.close();
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if let Some(what) = super::server::overwritten(&self.dir) {
            fail(&format!(
                "overwritten on the server: {what}, which somebody else wrote\nafter {step:?}"
            ));
        }
        if let Some(wrong) = before.wrong(&mut self.ui, step) {
            fail(&format!("{wrong}\nafter {step:?}"));
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        super::shells::note(&mut self.ui);
    }

    /// Unsaved text has to be stored some time after the last key, and what
    /// counts as saved has to be in its file.
    fn rest(&mut self) {
        let seconds = crate::file_prefs::snapshot_seconds(self.ui.app()).min(60.0);
        let began = Instant::now();
        wait(&mut self.ui, seconds as f32 + 2.0);
        while journal::keeps_text(self.ui.app()) && !crate::session::is_stored(self.ui.app()) {
            if began.elapsed() > Duration::from_secs(20) {
                fail("not stored: the unsaved text is not in the session 20 seconds after the last step");
            }
            std::thread::sleep(Duration::from_millis(5));
            self.ui.frame();
        }
        let wrong = journal(|j| {
            let docs = j.last().iter().filter(|d| d.in_file && !d.dirty);
            docs.filter(|d| !j.outside.iter().any(|(_, path, _)| *path == d.name))
                .find(|d| {
                    let there = std::fs::read(&d.name).ok().map(|b| journal::hash(&b));
                    there.is_some() && d.bytes.is_some() && there != d.bytes
                })
                .map(|d| (d.name.clone(), short(j.text(d))))
        });
        if let Some((name, text)) = wrong {
            fail(&format!(
                "not saved: {name} counts as saved with {text}, which is not in the file"
            ));
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if let Err(what) = super::shells::all_named(&mut self.ui) {
            fail(&what);
        }
        self.arrived(false);
    }

    /// What counts as saved in a file of the server has to be there, once it
    /// had time to get there. `connect`: the server can be reached again.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn arrived(&mut self, connect: bool) {
        use super::server;
        if connect {
            server::reachable(&self.dir, true);
            server::slow(&self.dir, 0);
        }
        if !server::is_reachable(&self.dir) {
            return;
        }
        let ui = &mut self.ui;
        // (it may try again only after a while)
        wait(ui, 1.0);
        if !steps::until_sent(ui, 30) {
            let app = self.ui.app();
            let (busy, saves) = (app.sftp.conns.busy, app.saves.any());
            let kept = app.sftp.kept.is_sending();
            fail(&format!(
                "not sent: after 30 seconds, jobs {busy}, saves {saves}, sending {kept}"
            ));
        }
        ui.settle();
        let others = on_server(&self.dir);
        let wrong = journal(|j| {
            let all = j.last();
            let here = |d: &&Doc| d.in_file && !d.dirty && d.bytes.is_some();
            // (of two documents of a file, one has the older text)
            let alone = |d: &&Doc| all.iter().filter(|o| o.name == d.name).count() == 1;
            let missing = |d: &&Doc| {
                let Some((_, path)) = crate::sftp::parse_url(&d.name) else {
                    return false;
                };
                let there = std::fs::read(path).ok().map(|b| journal::hash(&b));
                there.is_some_and(|t| Some(t) != d.bytes && !others.contains(&t))
            };
            let d = all.iter().filter(here).filter(alone).find(missing)?;
            Some((d.name.clone(), short(j.text(d))))
        });
        if let Some((name, text)) = wrong {
            fail(&format!(
                "not on the server: {name} counts as saved with {text}, which never got there"
            ));
        }
    }

    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    fn arrived(&mut self, _connect: bool) {}

    /// The window's close button, as the system tells of it. The program
    /// may ask something first; else it ends.
    fn close(&mut self) {
        self.ui.window.clear();
        let input = self.ui.h.input_mut();
        let window = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        window.events.push(egui::ViewportEvent::Close);
        self.ui.frame();
        let stays = |w: &String| w == "CancelClose" || w.starts_with("Visible(false");
        if self.ui.window.iter().any(stays) {
            self.ui.window.retain(|w| w == "Close");
            self.ui.settle();
            return;
        }
        eframe::App::on_exit(self.ui.app(), None);
        std::fs::write(self.dir.join(END), "closed").unwrap();
        std::process::exit(0);
    }
}

// ----- while it runs -------------------------------------------------------------

/// The documents before a step.
struct Before {
    docs: Vec<Doc>,
    moments: usize,
    dialog: bool,
    /// For a step that types into the document in front: its id, the text
    /// before and after the selection.
    typing: Option<(u64, String, String)>,
    front: u64,
}

fn asks(ui: &mut Ui) -> bool {
    !ui.app().close_queue.is_empty() || steps::question(ui).is_some() || !ui.dialogs().is_empty()
}

impl Before {
    fn of(ui: &mut Ui) -> Before {
        let dialog = asks(ui);
        let front = ui.app().doc().lineage();
        Before {
            docs: journal(|j| j.last().to_vec()),
            moments: journal(|j| j.moments.len()),
            dialog,
            typing: (!dialog).then(|| typing(ui)).flatten(),
            front,
        }
    }

    /// What must not happen in a step.
    fn wrong(&self, ui: &mut Ui, step: &Step) -> Option<String> {
        self.typed(ui, step)
            .or_else(|| self.redone(ui, step))
            .or_else(|| self.gone(step))
    }

    /// Typed text is in the document in front, where the caret was, and
    /// nothing else changed.
    fn typed(&self, ui: &mut Ui, step: &Step) -> Option<String> {
        let (Step::Type(text), Some((id, head, tail))) = (step, &self.typing) else {
            return None;
        };
        // (a file that arrives meanwhile may be in front now)
        let tabs = &ui.app().tabs;
        let doc = tabs.iter().find(|t| t.doc.lineage() == *id);
        let now = doc.map_or(String::new(), |t| t.doc.text());
        let wanted = format!("{head}{text}{tail}");
        (now != wanted).then(|| {
            format!(
                "typing: typed {text:?}, and the document has {}, not {}",
                short(&now),
                short(&wanted)
            )
        })
    }

    /// Undo and redo lead back to the same text.
    fn redone(&self, ui: &mut Ui, step: &Step) -> Option<String> {
        let (Step::UndoRedo(_), false) = (step, self.dialog) else {
            return None;
        };
        let before = self.docs.iter().find(|d| d.id == self.front)?;
        self.typing.as_ref()?;
        // (what a server answers meanwhile may ask something: the message
        // took the keys that were left)
        if asks(ui) {
            return None;
        }
        let now = ui.app().doc().text();
        let text = journal(|j| j.text(before).to_owned());
        (ui.app().doc().lineage() == self.front && now != text).then(|| {
            format!(
                "undo: undone and redone, {} became {}",
                short(&text),
                short(&now)
            )
        })
    }

    /// A document with unsaved text closes only when the user was asked, or
    /// when it is saved with that (the Scratchpad).
    fn gone(&self, step: &Step) -> Option<String> {
        // the answer to a question, or a tab that went to another window
        let outside = take_outside();
        if self.dialog || outside.iter().any(|o| o.starts_with("new window")) {
            return None;
        }
        journal(|j| {
            let mut known: &[Doc] = &self.docs;
            for now in &j.moments[self.moments..] {
                let gone = known.iter().find(|d| {
                    let there = now.iter().any(|n| n.id == d.id || n.text == d.text);
                    let saved =
                        || std::fs::read(&d.name).is_ok_and(|b| Some(journal::hash(&b)) == d.bytes);
                    d.dirty && !there && !j.text(d).is_empty() && !saved()
                });
                if let Some(d) = gone {
                    return Some(format!(
                        "closed unasked: {} with {} is gone after {step:?}",
                        d.name,
                        short(j.text(d))
                    ));
                }
                known = now;
            }
            None
        })
    }
}

/// The document in front and its text around the selection, when a key
/// pressed now is typed into it as it is.
fn typing(ui: &mut Ui) -> Option<(u64, String, String)> {
    let ctx = ui.h.ctx.clone();
    let app = ui.app();
    let i = app.active;
    let tab = app.tabs.get(i)?;
    let (doc, view) = (&tab.doc, &tab.view);
    let id = egui::Id::unique(("editor", tab.id));
    let plain = !tab.split.shadow
        && !view.read_only
        && !view.monitoring
        && !view.overtype
        && view.rect.is_none()
        && view.virtual_space.is_none()
        && view.preedit.is_empty()
        && view.popups.list.is_none()
        && !doc.has_multiple()
        && !doc.is_outside()
        && crate::shown_as::of(app, i).is_empty()
        && !crate::vim::enabled(app)
        && !crate::helix::enabled(app)
        // (its letters choose entries; one that cannot be seen takes none)
        && !app.menu_bar_state.shows_menu(&ctx)
        // (the second key of a command, as after Ctrl+X in Emacs's keys)
        && app.chords.pending.is_none()
        && ctx.memory(|m| m.has_focus(id));
    if !plain {
        return None;
    }
    let (from, to) = (
        doc.sel.anchor.min(doc.sel.caret),
        doc.sel.anchor.max(doc.sel.caret),
    );
    let head = doc.slice(0, from);
    let tail = doc.slice(to, doc.len_chars());
    Some((doc.lineage(), head, tail))
}
