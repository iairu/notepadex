//! What is recorded, the recordings kept, and the slow lines in the
//! editor.

use super::*;
use crate::editor::{AnnotationLook, AnnotationRun, PluginDecor};
use crate::panels::Panel;
use crate::tasks::Resolved;
use crate::test_explorer::{hash_lines, moved};
use egui::Color32;
use nex_profile::{LineTime, Missing, Profile, Raw, Recording};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// How many recordings are kept.
const KEPT: usize = 10;
/// Lines with less of the time than this are not marked.
const LEAST: f64 = 0.01;
/// How many lines are listed.
const LISTED: usize = 1000;

/// One of the slowest lines.
#[derive(Debug)]
pub struct SlowLine {
    pub path: PathBuf,
    /// From 0.
    pub line: usize,
    pub time: LineTime,
    pub text: String,
}

/// A recording that was read.
#[derive(Debug)]
pub struct Found {
    pub profile: Profile,
    /// The project's lines, the slowest first.
    pub lines: Vec<SlowLine>,
    /// The lines of the files as they were, so that marks follow edits.
    texts: HashMap<PathBuf, Vec<u64>>,
}

/// A recording on show, or that can be.
pub struct Kept {
    pub id: u64,
    pub name: String,
    pub found: Found,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Flame,
    Lines,
    Funcs,
}

/// What a list is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Own,
    Total,
}

struct Running {
    terminal: u64,
    name: String,
    /// The folder of the program.
    dir: PathBuf,
    recording: Recording,
    /// Stop was asked for; the next time it is not a question.
    stopping: bool,
}

/// The time of each marked line of a document.
type Marks = Rc<Vec<(usize, LineTime)>>;

pub struct Profiler {
    /// The next task chosen in the palette is profiled.
    armed: bool,
    /// The tab, with its name, whose program at the caret is profiled once
    /// its grammar is there.
    soon: Option<(u64, String)>,
    /// A task that is about to start.
    pending: Option<(Resolved, Recording)>,
    running: Option<Running>,
    reading: Option<(String, Receiver<Result<Found, String>>)>,
    last: Option<Resolved>,
    pub kept: Vec<Kept>,
    next_id: u64,
    /// The one of `kept` on show.
    pub shown: u64,
    pub problem: Option<Missing>,
    pub marks: bool,
    pub tab: Tab,
    /// Without what a test runner or a runtime does before the project's
    /// code is reached.
    pub only_mine: bool,
    pub filter: String,
    pub order: Order,
    /// The node of the flame graph that has all the room.
    pub zoom: usize,
    /// Marks by tab, with what they were made of.
    marked: HashMap<u64, (u64, Option<PathBuf>, u64, Marks)>,
}

impl Default for Profiler {
    fn default() -> Self {
        Profiler {
            armed: false,
            soon: None,
            pending: None,
            running: None,
            reading: None,
            last: None,
            kept: Vec::new(),
            next_id: 1,
            shown: 0,
            problem: None,
            marks: true,
            tab: Tab::default(),
            only_mine: true,
            filter: String::new(),
            order: Order::default(),
            zoom: 0,
            marked: HashMap::new(),
        }
    }
}

impl Profiler {
    pub fn current(&self) -> Option<&Kept> {
        self.kept.iter().find(|k| k.id == self.shown)
    }

    /// The task profiled last.
    #[cfg(test)]
    pub fn last_label(&self) -> Option<String> {
        self.last.as_ref().map(|t| t.label.clone())
    }

    /// What is under way, in words.
    pub fn status(&self) -> Option<String> {
        if let Some(r) = &self.running {
            return Some(match r.stopping {
                true => crate::said!("Stopping {}", r.name),
                false => crate::said!("Recording {}", r.name),
            });
        }
        if let Some((name, _)) = &self.reading {
            return Some(format!("Reading what was recorded of {name}"));
        }
        if let Some((_, name)) = &self.soon {
            return Some(crate::said!("Starting {}", name));
        }
        let (task, _) = self.pending.as_ref()?;
        Some(crate::said!("Starting {}", task.label))
    }

    pub fn show(&mut self, id: u64) {
        self.shown = id;
        self.zoom = 0;
    }

    fn keep(&mut self, name: String, found: Found) {
        let id = self.next_id;
        self.next_id += 1;
        self.kept.push(Kept { id, name, found });
        if self.kept.len() > KEPT {
            self.kept.remove(0);
        }
        self.problem = None;
        self.show(id);
    }
}

fn problem(text: impl Into<String>) -> Missing {
    Missing {
        text: text.into(),
        command: None,
    }
}

// ---- reading ---------------------------------------------------------------------

/// The project a folder belongs to: the repository around it, if there is
/// one.
fn root_of(dir: &Path) -> PathBuf {
    let root = dir.ancestors().find(|d| d.join(".git").exists());
    root.unwrap_or(dir).to_path_buf()
}

fn found(raw: &Raw, dir: &Path) -> Found {
    let profile = Profile::new(raw, &root_of(dir));
    let mut texts = HashMap::new();
    let mut lines = Vec::new();
    let mut read: HashMap<PathBuf, String> = HashMap::new();
    for path in profile.files.keys() {
        if let Ok(bytes) = std::fs::read(path) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_string();
            texts.insert(path.clone(), hash_lines(&text));
            read.insert(path.clone(), text);
        }
    }
    let split: HashMap<&Path, Vec<&str>> = read
        .iter()
        .map(|(p, t)| (p.as_path(), t.lines().collect()))
        .collect();
    for (path, line, time) in profile.slowest_lines().into_iter().take(LISTED) {
        let text = split.get(path).and_then(|t| t.get(line));
        lines.push(SlowLine {
            path: path.to_path_buf(),
            line,
            time,
            text: text.map(|t| t.trim().to_string()).unwrap_or_default(),
        });
    }
    Found {
        profile,
        lines,
        texts,
    }
}

/// Reads a recording of a program in `dir`. It can take a while: not for
/// the thread that draws.
pub fn read(recording: Recording, dir: &Path) -> Result<Found, String> {
    let raw = recording
        .finish()
        .map_err(|e| format!("What was recorded could not be read: {e}"))?;
    if raw.is_empty() {
        return Err(
            "Nothing was recorded. The program may have ended too soon to be seen, or been \
             stopped before it could write what it had. Programs of .NET and PHP cannot be \
             profiled."
                .into(),
        );
    }
    Ok(found(&raw, dir))
}

fn read_later(
    app: &mut App,
    ctx: &egui::Context,
    name: String,
    work: impl FnOnce() -> Result<Found, String> + Send + 'static,
) {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    app.profiler.reading = Some((name, rx));
}

// ---- a task ----------------------------------------------------------------------

/// Has a C or C++ compiler write down which line each instruction is of.
fn with_lines(task: &mut Resolved) {
    for compiler in ["cc", "c++", "gcc", "g++", "clang", "clang++"] {
        let rest = task.command.strip_prefix(compiler);
        if let Some(rest) = rest.filter(|r| r.is_empty() || r.starts_with(' ')) {
            task.command = format!("{compiler} -g{rest}");
            return;
        }
    }
}

/// Runs `task` and records it.
fn profile(app: &mut App, ctx: &egui::Context, task: Resolved) {
    if app.profiler.status().is_some() {
        app.notify(ctx, "The profiler is still at work");
        return;
    }
    app.panels.show(Panel::Profiler);
    app.profiler.problem = None;
    let there = |d: &Path| nex_core::there::locate(d).is_some();
    if task.cwd.as_deref().is_some_and(there) {
        app.profiler.problem = Some(problem(
            "Programs on servers, in containers and in WSL cannot be profiled yet.",
        ));
        return;
    }
    let line = crate::tasks::command_line(&task, cfg!(windows));
    let recording = match Recording::new(!nex_profile::is_inside(&line)) {
        Ok(r) => r,
        Err(m) => {
            app.profiler.last = Some(task);
            app.profiler.problem = Some(m);
            return;
        }
    };
    app.profiler.last = Some(task.clone());
    let mut task = task;
    with_lines(&mut task);
    app.profiler.pending = Some((task.clone(), recording));
    crate::tasks::run_task_with(app, ctx, task, false);
}

/// `task` is about to start: how it is recorded, if it is to be.
pub fn take(app: &mut App, task: &Resolved) -> Option<Recording> {
    let p = &mut app.profiler.pending;
    // (those it depends on run first, and are not recorded)
    p.take_if(|(t, _)| t == task).map(|(_, r)| r)
}

/// `task` started in task terminal `terminal`.
pub fn started(app: &mut App, terminal: u64, task: &Resolved, mut recording: Recording) {
    if let Some(pid) = crate::terminal::task_process(app, terminal) {
        recording.attach(pid);
    }
    let dir = task.cwd.clone().or_else(|| {
        let path = app.tabs.get(app.active)?.doc.path.clone()?;
        Some(path.parent()?.to_path_buf())
    });
    app.profiler.running = Some(Running {
        terminal,
        name: task.label.clone(),
        dir: dir.unwrap_or_else(std::env::temp_dir),
        recording,
        stopping: false,
    });
}

/// Task terminal `terminal` ended.
pub fn ended(app: &mut App, ctx: &egui::Context, terminal: u64) {
    let running = &mut app.profiler.running;
    if let Some(r) = running.take_if(|r| r.terminal == terminal) {
        let (recording, dir) = (r.recording, r.dir);
        read_later(app, ctx, r.name, move || read(recording, &dir));
    }
}

/// A task was chosen in the palette; whether it is profiled.
pub fn picked(app: &mut App, ctx: &egui::Context, task: &Resolved) -> bool {
    let armed = std::mem::take(&mut app.profiler.armed);
    if armed {
        profile(app, ctx, task.clone());
    }
    armed
}

fn stop(app: &mut App, ctx: &egui::Context) {
    let Some(r) = &mut app.profiler.running else {
        if app.tests.profiling() {
            crate::test_explorer::run(app, ctx, crate::test_explorer::CMD_STOP);
        }
        return;
    };
    let now = std::mem::replace(&mut r.stopping, true);
    let terminal = r.terminal;
    if !now && r.recording.stops() {
        if let Some(pid) = crate::terminal::task_process(app, terminal) {
            if let Some(r) = &app.profiler.running {
                r.recording.stop(pid);
            }
        }
    }
    crate::terminal::stop_task_of(app, terminal, now);
}

// ---- tests -----------------------------------------------------------------------

/// What runs restricted is not recorded: the recording would be outside of
/// what it may open, and the tools that read it would not be restricted.
pub fn restricted() -> Missing {
    problem(
        "This project's code runs in Restricted Mode, where it cannot be profiled. If you trust \
         the project, allow it in Run > Restricted Mode and profile again.",
    )
}

/// Something is needed before tests can be recorded.
pub fn missing(app: &mut App, missing: Missing) {
    app.panels.show(Panel::Profiler);
    app.profiler.problem = Some(missing);
}

/// How the tests of `project` are recorded.
pub fn record_tests(
    project: &crate::test_explorer::Project,
    limited: bool,
) -> Result<Recording, Missing> {
    if limited {
        return Err(restricted());
    }
    if nex_core::there::locate(&project.dir).is_some() {
        return Err(problem(
            "Tests on servers, in containers and in WSL cannot be profiled yet.",
        ));
    }
    if !project.framework.profiles() {
        return Err(problem(format!(
            "Tests of {} cannot be profiled.",
            project.framework.name()
        )));
    }
    Recording::new(project.framework.compiled())
}

/// The tests called `name` were recorded.
pub fn recorded_tests(app: &mut App, name: &str, found: Result<Found, String>) {
    app.panels.show(Panel::Profiler);
    match found {
        Ok(f) => app.profiler.keep(crate::said!("Test: {name}"), f),
        Err(e) => app.profiler.problem = Some(problem(e)),
    }
}

// ---- commands --------------------------------------------------------------------

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_PANEL => app.panels.is_open(Panel::Profiler),
        CMD_SHOW_LINES => app.profiler.marks,
        _ => false,
    }
}

pub fn enabled(app: &App, id: i32) -> bool {
    let p = &app.profiler;
    let idle = p.status().is_none();
    match id {
        CMD_AT_CARET | CMD_TASK => idle && !app.tabs.is_empty(),
        CMD_AGAIN => idle && p.last.is_some(),
        CMD_STOP => p.running.is_some() || app.tests.profiling(),
        CMD_CLEAR => !p.kept.is_empty(),
        _ => true,
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_PANEL => app.panels.toggle(Panel::Profiler),
        // (right after the start or the opening of a file)
        CMD_AT_CARET if crate::tasks::not_yet_known(app) => {
            if let Some(tab) = app.tabs.get(app.active) {
                app.profiler.soon = Some((tab.id, tab.doc.display_name(&tab.untitled)));
                app.panels.show(Panel::Profiler);
            }
        }
        CMD_AT_CARET => match crate::tasks::at_caret(app) {
            Some(task) => profile(app, ctx, task),
            None => app.notify(
                ctx,
                "Nothing at the caret can be run: choose a task with Profile Task\u{2026}",
            ),
        },
        CMD_TASK if app.profiler.status().is_some() => {
            app.notify(ctx, "The profiler is still at work");
        }
        CMD_TASK => {
            app.palette.show("!");
            app.profiler.armed = true;
        }
        CMD_AGAIN => match app.profiler.last.clone() {
            Some(task) => profile(app, ctx, task),
            None => app.notify(ctx, "Nothing was profiled yet"),
        },
        CMD_STOP => stop(app, ctx),
        CMD_SHOW_LINES => {
            app.profiler.marks = !app.profiler.marks;
            ctx.request_repaint();
        }
        CMD_OPEN => {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Open Profile")
                .add_filter(
                    "Profiles",
                    &["cpuprofile", "pprof", "pb.gz", "prof", "folded", "txt"],
                )
                .add_filter("All files", &["*"]);
            if let Some(dir) = crate::file_prefs::dialog_dir(app) {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.pick_file() {
                open(app, ctx, &path);
            }
        }
        CMD_CLEAR => {
            let p = &mut app.profiler;
            p.kept.clear();
            p.problem = None;
            p.zoom = 0;
        }
        _ => {}
    }
}

/// Reads a profile that another tool wrote.
pub fn open(app: &mut App, ctx: &egui::Context, path: &Path) {
    if app.profiler.status().is_some() {
        app.notify(ctx, "The profiler is still at work");
        return;
    }
    app.panels.show(Panel::Profiler);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // the paths in it are looked for in the open folder
    let folder = app.panels.folders.first().cloned();
    let dir = folder.or_else(|| path.parent().map(Path::to_path_buf));
    let path = path.to_path_buf();
    app.profiler.problem = None;
    read_later(app, ctx, name.to_string(), move || {
        let raw = nex_profile::open(&path)
            .map_err(|e| format!("{} is not a profile: {e}", path.display()))?;
        Ok(found(&raw, &dir.unwrap_or_default()))
    });
}

// ---- once a frame ----------------------------------------------------------------

pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.profiler.armed && !app.palette.open {
        app.profiler.armed = false;
    }
    if let Some((tab, _)) = &app.profiler.soon {
        let shown = app.tabs.get(app.active).is_some_and(|t| t.id == *tab);
        if !shown || !crate::tasks::not_yet_known(app) {
            app.profiler.soon = None;
            if shown {
                run(app, ctx, CMD_AT_CARET);
            }
        }
    }
    // what it depends on failed, or it did not start
    if app.profiler.pending.is_some() && !crate::tasks::busy(app) {
        app.profiler.pending = None;
    }
    // its terminal was closed
    if let Some(id) = app.profiler.running.as_ref().map(|r| r.terminal) {
        if crate::terminal::task_screen(app, id).is_none() {
            ended(app, ctx, id);
        }
    }
    if let Some((_, rx)) = &app.profiler.reading {
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The recording could not be read.".into()),
        };
        let Some((name, _)) = app.profiler.reading.take() else {
            return;
        };
        match result {
            Ok(f) => app.profiler.keep(name, f),
            Err(e) => app.profiler.problem = Some(problem(e)),
        }
    }
}

// ---- in the editor ---------------------------------------------------------------

/// The colour of time: `share` of it from 0 to 1, on `dark` or light.
pub fn heat(share: f32, dark: bool) -> Color32 {
    let (cool, hot) = match dark {
        // text has 7:1 on all of them
        true if crate::roles::high() => ([0x20, 0x16, 0x10], [0x80, 0x30, 0x10]),
        false if crate::roles::high() => ([0xFF, 0xF4, 0xEC], [0xF0, 0x94, 0x68]),
        true => ([0x46, 0x30, 0x24], [0xB8, 0x4A, 0x1C]),
        false => ([0xFB, 0xE6, 0xD8], [0xF0, 0x84, 0x52]),
    };
    // most of what is worth seeing has a small share
    let t = share.clamp(0.0, 1.0).sqrt();
    let mix = |i: usize| (cool[i] as f32 + (hot[i] as f32 - cool[i] as f32) * t).round() as u8;
    Color32::from_rgb(mix(0), mix(1), mix(2))
}

/// How a duration reads: `12 ms`, `3.4 s`.
pub fn duration(seconds: f64) -> String {
    match seconds {
        s if s < 0.0995 => format!("{:.0} ms", s * 1000.0),
        s if s < 60.0 => format!("{s:.1} s"),
        s => crate::said!(
            "{:.0} min {:02.0} s",
            (s / 60.0).floor(),
            (s % 60.0).floor()
        ),
    }
}

/// How a share reads: `38%`, `0.4%`.
pub fn percent(share: f64) -> String {
    let p = share * 100.0;
    match p {
        p if p >= 9.95 => format!("{p:.0}%"),
        p if p >= 0.05 => format!("{p:.1}%"),
        _ => "0%".into(),
    }
}

/// What is said beside a line.
fn note(time: &LineTime, seconds: f64) -> String {
    let of = |t: f64| format!("{} \u{00B7} {}", percent(t / seconds), duration(t));
    if time.own * 2.0 >= time.total {
        return of(time.total);
    }
    crate::said!("{} in calls", of(time.total))
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || a.file_name() == b.file_name()
            && matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The slow lines of the document of tab `index`, where they are now.
fn marks_of(app: &mut App, index: usize) -> Option<Marks> {
    let p = &app.profiler;
    let kept = p.current().filter(|_| p.marks)?;
    let doc = &app.tabs[crate::views::document_index(app, index)].doc;
    let tab = app.tabs[index].id;
    let key = (doc.revision(), kept.id);
    if let Some((revision, path, id, marks)) = p.marked.get(&tab) {
        if (*revision, *id) == key && *path == doc.path {
            return Some(marks.clone());
        }
    }
    let f = &kept.found;
    let mut marks = Vec::new();
    let path = doc.path.as_deref();
    let file = path.and_then(|path| f.profile.files.iter().find(|(p, _)| same_file(p, path)));
    if let Some((file, lines)) = file {
        let least = f.profile.seconds * LEAST;
        if let Some(old) = f.texts.get(file) {
            let to = moved(old, &hash_lines(&doc.text()));
            let slow = lines.iter().filter(|(_, t)| t.total >= least);
            marks.extend(slow.filter_map(|(l, t)| Some((to(*l)?, *t))));
        }
    }
    let marks = Rc::new(marks);
    let entry = (key.0, doc.path.clone(), key.1, marks.clone());
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    let marked = &mut app.profiler.marked;
    marked.retain(|id, _| open.contains(id));
    marked.insert(tab, entry);
    Some(marks)
}

/// Marks the slow lines of tab `index`.
pub fn decorate(app: &mut App, index: usize, decor: &mut PluginDecor) {
    if app.profiler.kept.is_empty() {
        return;
    }
    let Some(marks) = marks_of(app, index) else {
        return;
    };
    let Some(kept) = app.profiler.current() else {
        return;
    };
    let seconds = kept.found.profile.seconds;
    let dark = app.theme.is_dark();
    for (line, time) in marks.iter() {
        let share = (time.own / seconds) as f32;
        if time.own >= seconds * LEAST {
            let look = decor.lines.entry(*line).or_default();
            // a breakpoint and the like are more important
            // and the colours of the code are to stay readable
            let tint = heat(share, dark).gamma_multiply(0.5);
            look.background.get_or_insert(tint);
        }
        let run = AnnotationRun {
            text: note(time, seconds),
            fore: match time.own * 2.0 >= time.total {
                true => app.theme.text,
                false => app.theme.dim_text,
            },
            back: None,
        };
        // what a test or a debugger says there stays
        decor
            .eol_annotations
            .entry(*line)
            .or_insert_with(|| AnnotationLook {
                rows: vec![vec![run]].into(),
                visible: 1,
                ..Default::default()
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_shares_read_well() {
        assert_eq!(duration(0.0124), "12 ms");
        assert_eq!(duration(0.0996), "0.1 s");
        assert_eq!(duration(3.42), "3.4 s");
        assert_eq!(duration(125.9), "2 min 05 s");
        assert_eq!(percent(0.3841), "38%");
        assert_eq!(percent(0.0042), "0.4%");
        assert_eq!(percent(0.00001), "0%");
        let time = |own, total| LineTime { own, total };
        assert_eq!(note(&time(1.0, 1.0), 4.0), "25% \u{00B7} 1.0 s");
        assert_eq!(note(&time(0.0, 3.0), 4.0), "75% \u{00B7} 3.0 s in calls");
    }

    #[test]
    fn a_c_compiler_keeps_the_lines() {
        let task = |command: &str| {
            let def = crate::tasks::one_off_def(command);
            let mut t = crate::tasks::resolve(&def, &Default::default()).unwrap();
            with_lines(&mut t);
            t.command
        };
        assert_eq!(task("cc a.c -o a && ./a"), "cc -g a.c -o a && ./a");
        assert_eq!(task("clang++ a.cc"), "clang++ -g a.cc");
        assert_eq!(task("ccache x"), "ccache x");
    }
}
