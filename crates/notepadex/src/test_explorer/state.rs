//! The Test Explorer's state, its commands and what it marks in the
//! editor.

use super::affected;
use super::coverage::{self, FileCoverage};
use super::model::{self, CaseId, Framework, Outcome, Project, Tree};
use super::run::{self, Event, Problem, Tools};
use super::*;
use crate::panels::Panel;
use crate::roles::roles;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

/// What to do with tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Run,
    Cover,
    Debug,
    Profile,
}

/// Tests chosen in a project, by its folder and tool: the list of
/// projects may change before they run. No ids: all of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub framework: Framework,
    pub dir: PathBuf,
    pub ids: Vec<CaseId>,
}

/// A run that goes on.
pub struct Running {
    rx: Receiver<Event>,
    pub stop: Arc<AtomicBool>,
    of: (Framework, PathBuf),
    pub mode: Mode,
    pub name: String,
    started: f64,
    /// Started by a save, not by the user.
    on_save: bool,
}

/// What the lower half of the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Detail {
    #[default]
    Result,
    Log,
    Coverage,
}

/// What a search found: on this computer, or in the remote folders, with
/// why any could not be searched.
pub enum Found {
    Here(Vec<Project>),
    There(Vec<Project>, Vec<String>),
}

/// A tab's id: its document's revision, the state's and its path.
type Marked = HashMap<u64, (u64, u64, Option<PathBuf>)>;

pub struct TestExplorer {
    pub projects: Vec<Project>,
    pub tree: Tree,
    /// Changes with everything shown.
    generation: u64,
    tree_of: Option<(u64, String, bool)>,
    /// Someone looked at the tests: they are kept up to date.
    wanted: bool,
    /// The folders the tests were found in.
    roots: Option<Vec<PathBuf>>,
    /// The folders and documents `roots` was worked out from.
    roots_of: Option<(Vec<PathBuf>, Vec<PathBuf>)>,
    pub searching: Option<Receiver<Found>>,
    /// Why remote folders could not be searched.
    pub unread: Vec<String>,
    /// A command that waits for the tests to be found.
    waiting: Option<i32>,
    pub running: Option<Running>,
    /// The other projects still to run, and how.
    queue: Vec<(Selection, Mode)>,
    pub last: Vec<(Selection, Mode)>,
    /// What runs now, or ran last.
    pub current: Vec<(Selection, Mode)>,
    /// Run > Tests > Run Affected Tests on Save.
    pub on_save: bool,
    /// The files saved since the tests they affect were looked for, and
    /// when the last was.
    saved: Vec<PathBuf>,
    saved_at: f64,
    index: Arc<Mutex<affected::Index>>,
    finding: Option<Receiver<Vec<Selection>>>,
    /// The affected tests that are to run.
    affected: Vec<Selection>,
    /// What the last run after a save said, not to say it again.
    told: String,
    pub log: String,
    pub problem: Option<(Problem, PathBuf)>,
    /// The debug adapters the user let be downloaded.
    pub allowed: Vec<&'static str>,
    pub coverage: BTreeMap<PathBuf, FileCoverage>,
    pub show_coverage: bool,
    marked: Marked,
    /// The documents read again as they are edited: revision and when it
    /// was first seen.
    edited: HashMap<u64, (u64, f64, bool)>,

    // the panel
    pub filter: String,
    pub only_failed: bool,
    /// Rows opened or closed by hand, against how they start.
    pub toggled: HashSet<(PathBuf, Option<CaseId>)>,
    pub selected: Option<(Framework, PathBuf, Option<CaseId>)>,
    pub detail: Detail,
    pub split: f32,
}

impl Default for TestExplorer {
    fn default() -> Self {
        TestExplorer {
            projects: Vec::new(),
            tree: Tree::default(),
            generation: 1,
            tree_of: None,
            wanted: false,
            roots: None,
            roots_of: None,
            searching: None,
            unread: Vec::new(),
            waiting: None,
            running: None,
            queue: Vec::new(),
            last: Vec::new(),
            current: Vec::new(),
            on_save: false,
            saved: Vec::new(),
            saved_at: 0.0,
            index: Default::default(),
            finding: None,
            affected: Vec::new(),
            told: String::new(),
            log: String::new(),
            problem: None,
            allowed: Vec::new(),
            coverage: BTreeMap::new(),
            show_coverage: true,
            marked: HashMap::new(),
            edited: HashMap::new(),
            filter: String::new(),
            only_failed: false,
            toggled: HashSet::new(),
            selected: None,
            detail: Detail::default(),
            split: 0.6,
        }
    }
}

impl TestExplorer {
    pub fn changed(&mut self) {
        self.generation += 1;
    }

    /// The tree for the filters of the panel, made again when needed.
    pub fn update_tree(&mut self) {
        let key = (self.generation, self.filter.clone(), self.only_failed);
        if self.tree_of.as_ref() != Some(&key) {
            self.tree = model::tree(&self.projects, &self.filter, self.only_failed);
            self.tree_of = Some(key);
        }
    }

    pub fn project(&self, framework: Framework, dir: &Path) -> Option<&Project> {
        self.projects
            .iter()
            .find(|p| p.framework == framework && p.dir == dir)
    }

    fn project_mut(&mut self, framework: Framework, dir: &Path) -> Option<&mut Project> {
        self.projects
            .iter_mut()
            .find(|p| p.framework == framework && p.dir == dir)
    }

    fn add_log(&mut self, line: &str) {
        self.log.push_str(line);
        self.log.push('\n');
        // the end of a long log
        if self.log.len() > 600_000 {
            let cut = self.log.len() - 400_000;
            let cut = self.log[..]
                .char_indices()
                .map(|(i, _)| i)
                .find(|i| *i >= cut)
                .unwrap_or(0);
            self.log.drain(..cut);
        }
    }

    fn failed(&self) -> Vec<Selection> {
        self.projects
            .iter()
            .filter_map(|p| {
                let ids: Vec<CaseId> = p
                    .cases
                    .iter()
                    .filter(|c| {
                        p.results
                            .get(&c.id)
                            .is_some_and(|o| o.status == Status::Failed)
                    })
                    .map(|c| c.id.clone())
                    .collect();
                // a Go test fails with its subtests: they run with it
                let ids: Vec<CaseId> = ids
                    .iter()
                    .filter(|id| {
                        !ids.iter().any(|o| {
                            o != *id && o.container == id.container && id.path.starts_with(&o.path)
                        })
                    })
                    .cloned()
                    .collect();
                (!ids.is_empty()).then(|| Selection {
                    framework: p.framework,
                    dir: p.dir.clone(),
                    ids,
                })
            })
            .collect()
    }

    /// Whether tests are recorded for the profiler.
    pub fn profiling(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|r| r.mode == Mode::Profile)
    }

    fn all(&self) -> Vec<Selection> {
        self.projects
            .iter()
            .map(|p| Selection {
                framework: p.framework,
                dir: p.dir.clone(),
                ids: Vec::new(),
            })
            .collect()
    }

    /// The tests of a file.
    fn of_file(&self, path: &Path) -> Vec<Selection> {
        self.projects
            .iter()
            .filter_map(|p| {
                let ids: Vec<CaseId> = p
                    .cases
                    .iter()
                    .filter(|c| c.found && !c.group && c.file == path)
                    // a subtest runs with its test
                    .filter(|c| p.framework != Framework::Go || c.id.path.len() == 1)
                    .map(|c| c.id.clone())
                    .collect();
                (!ids.is_empty()).then(|| Selection {
                    framework: p.framework,
                    dir: p.dir.clone(),
                    ids,
                })
            })
            .collect()
    }

    /// The test, else the group, the line of a file is in.
    fn at_line(&self, path: &Path, line: usize) -> Option<Selection> {
        let (p, c) = self
            .projects
            .iter()
            .flat_map(|p| p.cases.iter().map(move |c| (p, c)))
            .filter(|(_, c)| c.found && c.file == path && c.line <= line && line <= c.end)
            .max_by_key(|(_, c)| (!c.group, c.id.path.len()))?;
        Some(Selection {
            framework: p.framework,
            dir: p.dir.clone(),
            ids: vec![c.id.clone()],
        })
    }
}

// ---- commands ------------------------------------------------------------------

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_TEST_EXPLORER => app.panels.is_open(Panel::Tests),
        CMD_SHOW_COVERAGE => app.tests.show_coverage,
        CMD_ON_SAVE => app.tests.on_save,
        _ => false,
    }
}

pub fn enabled(app: &App, id: i32) -> bool {
    let t = &app.tests;
    match id {
        CMD_STOP => t.running.is_some(),
        CMD_RUN_AGAIN => !t.last.is_empty(),
        CMD_RUN_FAILED => t
            .projects
            .iter()
            .any(|p| p.results.values().any(|o| o.status == Status::Failed)),
        CMD_CLEAR => !t.coverage.is_empty() || t.projects.iter().any(|p| !p.results.is_empty()),
        _ => true,
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_TEST_EXPLORER => {
            app.panels.toggle(Panel::Tests);
            return;
        }
        CMD_ON_SAVE => {
            let t = &mut app.tests;
            t.on_save = !t.on_save;
            t.saved.clear();
            t.affected.clear();
            let text = if t.on_save {
                // finds the tests before the first save
                t.wanted = true;
                "Run affected tests on save: on"
            } else {
                "Run affected tests on save: off"
            };
            app.notify(ctx, text);
            return;
        }
        CMD_STOP => {
            app.tests.queue.clear();
            app.tests.affected.clear();
            app.tests.saved.clear();
            if let Some(r) = &app.tests.running {
                r.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        CMD_SHOW_COVERAGE => {
            app.tests.show_coverage = !app.tests.show_coverage;
            app.tests.changed();
            return;
        }
        CMD_CLEAR => {
            for p in &mut app.tests.projects {
                p.results.retain(|_, o| o.status == Status::Running);
                p.finish_cleared();
            }
            app.tests.coverage.clear();
            app.tests.problem = None;
            app.tests.changed();
            return;
        }
        CMD_REFRESH => {
            app.tests.wanted = true;
            app.tests.roots = None;
            app.notify(ctx, "Looking for tests");
            return;
        }
        CMD_RUN_AGAIN => {
            let last = app.tests.last.clone();
            start(app, ctx, last);
            return;
        }
        CMD_RUN_FAILED => {
            let failed = app.tests.failed();
            start_all(app, ctx, failed, Mode::Run);
            return;
        }
        _ => {}
    }
    // the others need the tests to be found first
    app.tests.wanted = true;
    if app.tests.roots.is_none() || app.tests.searching.is_some() {
        app.tests.waiting = Some(id);
        ctx.request_repaint();
        return;
    }
    let mode = match id {
        CMD_COVER_ALL | CMD_COVER_FILE => Mode::Cover,
        CMD_DEBUG_AT_CARET => Mode::Debug,
        CMD_PROFILE_ALL | CMD_PROFILE_FILE | CMD_PROFILE_AT_CARET => Mode::Profile,
        _ => Mode::Run,
    };
    let here = (!app.tabs.is_empty()).then(|| {
        let i = app.active.min(app.tabs.len() - 1);
        let doc = &app.tabs[crate::views::document_index(app, i)].doc;
        (doc.path.clone(), doc.line_of(doc.sel.caret))
    });
    let path = here.as_ref().and_then(|(p, _)| p.clone());
    let chosen = match (id, path, here) {
        (CMD_RUN_ALL | CMD_COVER_ALL | CMD_PROFILE_ALL, _, _) => app.tests.all(),
        (CMD_RUN_FILE | CMD_COVER_FILE | CMD_PROFILE_FILE, Some(p), _) => app.tests.of_file(&p),
        (
            CMD_RUN_AT_CARET | CMD_DEBUG_AT_CARET | CMD_PROFILE_AT_CARET,
            Some(p),
            Some((_, line)),
        ) => app.tests.at_line(&p, line).into_iter().collect(),
        _ => Vec::new(),
    };
    if chosen.is_empty() {
        let text = match id {
            CMD_RUN_ALL | CMD_COVER_ALL | CMD_PROFILE_ALL => {
                "No tests were found in the open folders"
            }
            CMD_RUN_FILE | CMD_COVER_FILE | CMD_PROFILE_FILE => "No tests were found in this file",
            _ => "The caret is not in a test",
        };
        app.notify(ctx, text);
        return;
    }
    start_all(app, ctx, chosen, mode);
}

pub fn start_all(app: &mut App, ctx: &egui::Context, chosen: Vec<Selection>, mode: Mode) {
    start(app, ctx, chosen.into_iter().map(|s| (s, mode)).collect());
}

/// Starts runs, one project after the other.
fn start(app: &mut App, ctx: &egui::Context, runs: Vec<(Selection, Mode)>) {
    if runs.is_empty() {
        return;
    }
    if app.tests.running.is_some() {
        app.notify(ctx, "Tests are running: stop them first");
        return;
    }
    // these come first; what a save affected is run after them
    begin(app, ctx, runs, false);
}

/// [`start`], when nothing runs. `on_save`: not asked for by the user.
fn begin(app: &mut App, ctx: &egui::Context, runs: Vec<(Selection, Mode)>, on_save: bool) {
    if !on_save && !app.panels.is_open(Panel::Tests) {
        app.panels.toggle(Panel::Tests);
    }
    if !on_save {
        crate::saving::wait_all(app);
    }
    let t = &mut app.tests;
    t.log.clear();
    t.problem = None;
    if !on_save && runs.iter().all(|(_, m)| *m != Mode::Debug) {
        t.last = runs.clone();
    }
    t.current = runs.clone();
    if runs.iter().any(|(_, m)| *m == Mode::Cover) {
        t.coverage.clear();
        t.changed();
    }
    t.queue = runs;
    t.queue.reverse();
    let unsaved = app
        .tabs
        .iter()
        .filter(|t| t.doc.is_dirty() && t.doc.path.is_some())
        .count();
    if unsaved > 0 {
        app.tests
            .add_log("Note: some documents are not saved; the tests see the files as saved.");
    }
    next(app, ctx, on_save);
}

/// The Python that runs a project's tests: its environment's, else the
/// system's.
fn python(app: &mut App, dir: &Path) -> String {
    if let Some(e) = app.python_env.effective(dir) {
        return e.interpreter.display().to_string();
    }
    let names: &[&str] = if cfg!(windows) {
        &["python", "py", "python3"]
    } else {
        &["python3", "python"]
    };
    names
        .iter()
        .find_map(|n| nex_lsp::install::which(n, None, ""))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| names[0].to_string())
}

/// Starts the next run of the queue.
fn next(app: &mut App, ctx: &egui::Context, on_save: bool) {
    let Some((s, mode)) = app.tests.queue.pop() else {
        return;
    };
    let python = match s.framework {
        // a server's own is looked for there
        Framework::Pytest if !elsewhere(&s.dir) => python(app, &s.dir),
        _ => String::new(),
    };
    let env = crate::toolchains::activated(app, &s.dir);
    let limits = match nex_core::there::locate(&s.dir) {
        Some((server, _)) => crate::restricted::limits_there(app, &server, &[&s.dir]),
        None => crate::restricted::limits(app, &[&s.dir], &env),
    };
    let limits = match limits {
        Ok(l) => l,
        Err(e) => {
            app.tests.queue.clear();
            app.tests.problem = Some((e.into(), s.dir.clone()));
            app.tests.changed();
            return;
        }
    };
    let t = &mut app.tests;
    let Some(project) = t.project_mut(s.framework, &s.dir) else {
        return next(app, ctx, on_save);
    };
    let project = project.clone();
    let name = match s.ids.as_slice() {
        [one] if !one.path.is_empty() => s.framework.join(&one.path),
        [one] => one.container.clone(),
        _ => project.name.clone(),
    };
    let install = crate::lsp::config_dir().map(|d| d.join("debug-adapters"));
    // what the profiler needs is said by its panel
    let recording = match mode {
        Mode::Profile => match crate::profiler::record_tests(&project, limits.is_some()) {
            Ok(r) => Some(r),
            Err(missing) => {
                app.tests.queue.clear();
                crate::profiler::missing(app, missing);
                return;
            }
        },
        _ => None,
    };
    let t = &mut app.tests;
    let mut tools = Tools::new(python, install);
    tools.env = env;
    if limits.is_some() {
        t.add_log(crate::restricted::ABOUT);
    }
    tools.restrict(limits);
    tools.allowed = t.allowed.clone();
    if let Some(p) = t
        .project_mut(s.framework, &s.dir)
        .filter(|_| mode != Mode::Debug)
    {
        p.start(&s.ids);
    }
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    t.running = Some(Running {
        rx,
        stop: stop.clone(),
        of: (s.framework, s.dir.clone()),
        mode,
        name,
        started: ctx.input(|i| i.time),
        on_save,
    });
    t.changed();
    run::spawn(tx, ctx.clone(), stop, move |stop, tell| {
        if mode == Mode::Debug {
            let Some(id) = s.ids.first() else {
                return tell(Event::Done(None));
            };
            match run::debug(&project, id, &tools, stop, tell) {
                Ok(start) => {
                    tell(Event::Debug(Box::new(start)));
                    tell(Event::Done(None));
                }
                Err(p) => tell(Event::Done(Some(p))),
            }
        } else {
            run::run(
                &project,
                &s.ids,
                mode == Mode::Cover,
                recording,
                &tools,
                stop,
                tell,
            );
        }
    });
}

/// Takes in what the run said.
fn poll(app: &mut App, ctx: &egui::Context) {
    let Some(r) = &app.tests.running else {
        return;
    };
    let events: Vec<Event> = r.rx.try_iter().take(5000).collect();
    if events.is_empty() {
        return;
    }
    let (of, mode, name, started) = (r.of.clone(), r.mode, r.name.clone(), r.started);
    let on_save = r.on_save;
    let t = &mut app.tests;
    let mut done = None;
    let mut debug = None;
    let mut profile = None;
    for e in events {
        match e {
            Event::Line(l) => t.add_log(&l),
            Event::Report((id, outcome)) => {
                if let Some(p) = t.project_mut(of.0, &of.1) {
                    p.report(id, outcome);
                    t.changed();
                }
            }
            Event::Coverage(files) => {
                t.coverage.extend(files);
                t.show_coverage = true;
                t.changed();
            }
            Event::Debug(start) => debug = Some(start),
            Event::Profile(found) => profile = Some(found),
            Event::Done(problem) => done = Some(problem),
        }
    }
    if let Some(found) = profile {
        crate::profiler::recorded_tests(app, &name, found);
    }
    if let Some(start) = debug {
        crate::debugger::start_session(app, ctx, format!("Test: {name}"), *start);
    }
    let Some(problem) = done else {
        return;
    };
    let t = &mut app.tests;
    t.running = None;
    if let Some(p) = t.project_mut(of.0, &of.1) {
        p.finish();
    }
    t.changed();
    let stopped = problem.as_ref().is_some_and(|p| p.text == "Stopped");
    if stopped {
        t.queue.clear();
    }
    if let Some(p) = problem.filter(|_| !stopped) {
        if p.fix.is_none() && !on_save {
            t.detail = Detail::Log;
        }
        t.problem = Some((p, of.1.clone()));
    }
    if !t.queue.is_empty() {
        return next(app, ctx, on_save);
    }
    if mode == Mode::Debug {
        return;
    }
    if mode == Mode::Cover && !t.coverage.is_empty() {
        t.detail = Detail::Coverage;
    }
    if stopped && !t.affected.is_empty() {
        return; // for those of a newer save
    }
    let seconds = ctx.input(|i| i.time) - started;
    let mut failures = 0;
    let text = if stopped {
        "The tests were stopped".to_string()
    } else if t.problem.is_some() {
        "The tests could not run: see the Test Explorer".to_string()
    } else {
        // of what ran, not of everything known
        let mut n = [0usize; 2];
        for (s, _) in &t.current {
            let Some(p) = t.project(s.framework, &s.dir) else {
                continue;
            };
            let of = model::tree(std::slice::from_ref(p), "", false);
            for node in of.nodes.iter().filter(|n| n.children.is_empty()) {
                let Some(id) = &node.id else { continue };
                let chosen = s.ids.is_empty()
                    || s.ids
                        .iter()
                        .any(|c| c.container == id.container && id.path.starts_with(&c.path));
                match node.status {
                    Status::Passed if chosen => n[0] += 1,
                    Status::Failed if chosen => n[1] += 1,
                    _ => {}
                }
            }
        }
        failures = n[1];
        format!("Tests: {} passed, {} failed ({seconds:.1} s)", n[0], n[1])
    };
    if on_save {
        // a save is no question: only a change is told
        let state = match (&t.problem, failures) {
            (Some((p, _)), _) => p.text.clone(),
            (None, 0) => String::new(),
            (None, n) => format!("{n} failed"),
        };
        let same = state == t.told;
        t.told = state;
        if same || stopped {
            return;
        }
    }
    app.notify(ctx, text);
}

// ---- after a save ----------------------------------------------------------------

/// Tab `index` was just written to its file.
pub fn saved(app: &mut App, index: usize) {
    if !app.tests.wanted && !app.tests.on_save {
        return;
    }
    let doc = &app.tabs[index].doc;
    let Some(path) = doc.path.clone().filter(|p| affected::matters(p)) else {
        return;
    };
    // the first tests of a file that had none
    let known = |p: &Project| p.cases.iter().any(|c| c.file == path);
    if model::candidate(&path) && !app.tests.projects.iter().any(known) {
        let text = doc.text();
        let grammar = model::grammar(&path).unwrap_or("");
        if !nex_syntax::testcases::find(grammar, &text).is_empty() {
            app.tests.roots = None;
        }
    }
    let t = &mut app.tests;
    if t.on_save {
        t.wanted = true;
        if !t.saved.contains(&path) {
            t.saved.push(path);
        }
        t.saved_at = -1.0;
    }
}

/// Finds the tests the saved files affect, and runs them.
fn follow_saves(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let t = &mut app.tests;
    if !t.on_save {
        return;
    }
    if !t.saved.is_empty() && t.saved_at < 0.0 {
        t.saved_at = now;
    }
    if let Some(found) = t.finding.as_ref().map(|rx| rx.try_recv()) {
        match found {
            Ok(found) => {
                t.finding = None;
                affected::merge(&mut t.affected, found);
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => t.finding = None,
            Err(_) => {}
        }
    }
    // "Save All" is one save
    let wait = 0.3 - (now - t.saved_at);
    if !t.saved.is_empty() && wait > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
    } else if !t.saved.is_empty()
        && t.finding.is_none()
        && t.searching.is_none()
        && t.roots.is_some()
    {
        let saved = std::mem::take(&mut t.saved);
        // those of servers were just sent there: their text is known here
        let texts: Vec<(PathBuf, String)> = app
            .tabs
            .iter()
            .filter_map(|tab| Some((tab.doc.path.clone()?, tab)))
            .filter(|(p, _)| saved.contains(p) && elsewhere(p))
            .map(|(p, tab)| (p, tab.doc.text()))
            .collect();
        let projects: Vec<Project> = app
            .tests
            .projects
            .iter()
            .map(|p| Project {
                results: HashMap::new(),
                ..p.clone()
            })
            .collect();
        let roots = app.tests.roots.clone().unwrap_or_default();
        let roots: Vec<PathBuf> = roots.into_iter().filter(|r| !elsewhere(r)).collect();
        let index = app.tests.index.clone();
        let (tx, rx) = channel();
        app.tests.finding = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(affected::find(&index, &projects, &roots, &saved, &texts));
            drop(tx);
            ctx.request_repaint();
        });
    }
    let t = &mut app.tests;
    if t.affected.is_empty() {
        return;
    }
    if let Some(r) = &t.running {
        // the tests of an older save start again with the new ones; those
        // the user started end first
        if r.on_save && !r.stop.swap(true, Ordering::Relaxed) {
            let old = t.current.iter().map(|(s, _)| s.clone()).collect();
            affected::merge(&mut t.affected, old);
        }
        return;
    }
    let mut runs = std::mem::take(&mut t.affected);
    runs.retain(|s| {
        let trusted = crate::trust::is_trusted(&s.dir);
        if !trusted {
            crate::trust::held(&s.dir, "its tests after each save");
        }
        trusted
    });
    if runs.is_empty() {
        return;
    }
    let runs = runs.into_iter().map(|s| (s, Mode::Run)).collect();
    begin(app, ctx, runs, true);
}

// ---- finding the tests -----------------------------------------------------------

/// The folder of a document's project, when a file in it says that it is
/// one: a document in the home folder does not have all of it searched.
fn project_folder(path: &Path) -> Option<PathBuf> {
    const MARKERS: &[&str] = &[
        ".git",
        "Cargo.toml",
        "go.mod",
        "package.json",
        "pyproject.toml",
        "pytest.ini",
        "setup.py",
        "tox.ini",
        "setup.cfg",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "CMakeLists.txt",
        "composer.json",
        "phpunit.xml",
        "Gemfile",
    ];
    let marked = |d: &&Path| {
        MARKERS.iter().any(|m| d.join(m).exists())
            || path.extension().is_some_and(|e| e == "cs") && has_csproj(d)
    };
    let near = path.ancestors().skip(1).find(marked)?;
    // the whole repository, when it is in one
    let top = path.ancestors().skip(1).find(|d| d.join(".git").exists());
    Some(top.unwrap_or(near).to_path_buf())
}

fn has_csproj(dir: &Path) -> bool {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .map(|e| e.path())
        .any(|p| p.extension().is_some_and(|e| e == "csproj"))
}

fn in_wsl(path: &Path) -> bool {
    nex_core::wsl::locate(path).is_some()
}

/// Whether the tools of `path` run on a server or in WSL.
fn elsewhere(path: &Path) -> bool {
    nex_core::there::locate(path).is_some()
}

/// Starts a search when the folders changed, and takes in its result.
fn search(app: &mut App, ctx: &egui::Context) {
    let paths: Vec<PathBuf> = app.tabs.iter().filter_map(|t| t.doc.path.clone()).collect();
    let mut folders = app.panels.folders.clone();
    // the repository of a document in WSL, once it is known: its folders
    // are slow to look through from here
    let in_wsl = paths.iter().filter(|p| in_wsl(p));
    folders.extend(in_wsl.filter_map(|p| crate::tasks::known_root(app, p)));
    folders.sort();
    folders.dedup();
    let of = (folders, paths);
    let known = app.tests.roots_of.as_ref() == Some(&of);
    if (!known || app.tests.roots.is_none()) && app.tests.searching.is_none() {
        let mut roots: Vec<PathBuf> = of.0.clone();
        let mut silent = false;
        for path in of.1.iter().filter(|p| !elsewhere(p)) {
            let file = path.clone();
            match crate::drives::ask(path, move || project_folder(&file)) {
                Some(root) => roots.extend(root),
                None => silent = true,
            }
        }
        // a folder in another is searched with it
        let all = roots.clone();
        roots.retain(|r| !all.iter().any(|o| o != r && r.starts_with(o)));
        roots.sort();
        roots.dedup();
        // (a drive that does not answer is asked again)
        app.tests.roots_of = (!silent).then_some(of);
        if app.tests.roots.as_ref() != Some(&roots) {
            app.tests.roots = Some(roots.clone());
            let (tx, rx) = channel();
            app.tests.searching = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let (there, here): (Vec<PathBuf>, Vec<PathBuf>) =
                    roots.into_iter().partition(|r| elsewhere(r));
                // a server takes its time: what is here is shown first
                let _ = tx.send(Found::Here(model::scan(&here)));
                ctx.request_repaint();
                let (mut found, mut unread) = (Vec::new(), Vec::new());
                for root in there {
                    let Some((server, path)) = nex_core::there::locate(&root) else {
                        continue;
                    };
                    match super::place::list(&server, &path) {
                        Ok(listing) => found.extend(model::scan_remote(&root, listing)),
                        Err(e) => unread.push(e),
                    }
                }
                let _ = tx.send(Found::There(found, unread));
                drop(tx);
                ctx.request_repaint();
            });
        }
    }
    let Some(found) = app.tests.searching.as_ref().map(|rx| rx.try_recv()) else {
        return;
    };
    let t = &mut app.tests;
    match found {
        Ok(found) => {
            let (mut projects, there) = match found {
                Found::Here(p) => (p, false),
                Found::There(p, unread) => {
                    t.searching = None;
                    t.unread = unread;
                    (p, true)
                }
            };
            let (mut old, others): (Vec<Project>, Vec<Project>) = std::mem::take(&mut t.projects)
                .into_iter()
                .partition(|p| p.remote.is_some() == there);
            for p in &mut projects {
                let same = |o: &Project| o.framework == p.framework && o.dir == p.dir;
                if let Some(i) = old.iter().position(same) {
                    p.keep_from(old.swap_remove(i));
                }
            }
            projects.extend(others);
            projects.sort_by(|a, b| a.dir.cmp(&b.dir));
            t.projects = projects;
            // the open documents may differ from their files
            t.edited.clear();
            t.changed();
        }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => t.searching = None,
        Err(_) => {}
    }
}

/// Reads the documents on screen again half a second after an edit.
fn follow_edits(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.tests.edited.retain(|id, _| open.contains(id));
    for v in crate::views::view_ids(app) {
        let Some(i) = crate::views::shown_in(app, v) else {
            continue;
        };
        let tab = &app.tabs[crate::views::document_index(app, i)];
        let Some(path) = tab.doc.path.clone() else {
            continue;
        };
        if model::grammar(&path).is_none() {
            continue;
        }
        let revision = tab.doc.revision();
        let first = !app.tests.edited.contains_key(&tab.id);
        let seen = app
            .tests
            .edited
            .entry(tab.id)
            .or_insert((revision, now, false));
        if seen.0 != revision {
            *seen = (revision, now, false);
        }
        if seen.2 {
            continue;
        }
        let wait = 0.5 - (now - seen.1);
        if wait > 0.0 && !first {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            continue;
        }
        seen.2 = true;
        let text = tab.doc.text();
        // the project it is in: the nearest one of its language
        let kind = model::kind(&path).unwrap_or("");
        let own = |p: &Project| path.starts_with(&p.dir) && p.framework.is_of(kind);
        let project = app
            .tests
            .projects
            .iter_mut()
            .filter(|p| own(p))
            .max_by_key(|p| p.dir.components().count());
        if project.is_some_and(|p| {
            // of files that were not taken for tests, none are added
            (p.framework == Framework::Cargo || p.cases.iter().any(|c| c.file == path))
                && p.rescan(&path, &text)
        }) {
            app.tests.changed();
        }
    }
}

// ---- in the editor -----------------------------------------------------------------

/// The marks of a document's tests: a test's own state, with what is in
/// it.
fn marks_of(tree: &Tree, path: &Path) -> TestMarks {
    let mut out = TestMarks::new();
    for n in &tree.nodes {
        // what a run added is told by the test it is of
        let own = n.id.as_ref().is_some_and(|id| !id.path.is_empty());
        if let Some((_, line)) = n.place.as_ref().filter(|(f, _)| own && f == path) {
            let mark = out.entry(*line).or_insert(n.status);
            if *mark == Status::None {
                *mark = n.status;
            }
        }
    }
    out
}

/// Once a frame: the search, the run and the marks of the documents on
/// screen.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.panels.is_open(Panel::Tests) {
        app.tests.wanted = true;
    }
    if !app.tests.wanted {
        return;
    }
    search(app, ctx);
    follow_edits(app, ctx);
    if app.tests.searching.is_none() {
        if let Some(id) = app.tests.waiting.take() {
            run(app, ctx, id);
        }
    }
    poll(app, ctx);
    follow_saves(app, ctx);
    // the marks do not depend on the panel's filters
    let mut all: Option<Tree> = None;
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.tests.marked.retain(|id, _| open.contains(id));
    for v in crate::views::view_ids(app) {
        let Some(i) = crate::views::shown_in(app, v) else {
            continue;
        };
        let doc = &app.tabs[crate::views::document_index(app, i)].doc;
        let key = (doc.revision(), app.tests.generation, doc.path.clone());
        if app.tests.marked.get(&app.tabs[i].id) == Some(&key) {
            continue;
        }
        let (mut tests, mut lines) = (None, None);
        if let Some(path) = &doc.path {
            let tree = all.get_or_insert_with(|| model::tree(&app.tests.projects, "", false));
            tests = Some(marks_of(tree, path)).filter(|m| !m.is_empty());
            lines = app
                .tests
                .coverage
                .get(path)
                .filter(|_| app.tests.show_coverage)
                .map(|c| coverage::on_lines(c, &coverage::hash_lines(&doc.text())));
        }
        let tab = &mut app.tabs[i];
        tab.view.tests = tests.map(Arc::new);
        tab.view.coverage = lines.map(Arc::new);
        app.tests.marked.insert(tab.id, key);
        ctx.request_repaint();
    }
}

/// A click on the mark of a test in the margin runs it here, once the
/// tests are known; before that, [`crate::tasks`] runs it in a terminal.
pub fn margin_clicked(app: &mut App, ctx: &egui::Context, index: usize, line: usize) -> bool {
    if !app.tests.wanted {
        return false;
    }
    let di = crate::views::document_index(app, index);
    let Some(path) = app.tabs[di].doc.path.clone() else {
        return false;
    };
    let found = app.tests.projects.iter().find_map(|p| {
        let c = p
            .cases
            .iter()
            .find(|c| c.found && c.file == path && c.line == line)?;
        Some(Selection {
            framework: p.framework,
            dir: p.dir.clone(),
            ids: vec![c.id.clone()],
        })
    });
    let Some(s) = found else {
        return false;
    };
    start(app, ctx, vec![(s, Mode::Run)]);
    true
}

/// Writes the failures after the lines they are on.
pub fn decorate(app: &App, index: usize, decor: &mut crate::editor::PluginDecor) {
    if app.tests.projects.is_empty() {
        return;
    }
    let doc = &app.tabs[crate::views::document_index(app, index)].doc;
    let Some(path) = &doc.path else {
        return;
    };
    let failures = app
        .tests
        .projects
        .iter()
        .flat_map(|p| p.results.values())
        .filter(|o| o.status == Status::Failed && !o.message.is_empty());
    let mut found: Vec<(usize, &Outcome)> = Vec::new();
    for o in failures {
        let Some((file, line, text)) = &o.at else {
            continue;
        };
        if file != path {
            continue;
        }
        // the line as it was then, wherever edits moved it
        let same = |l: usize| {
            l < doc.len_lines() && doc.line_text(l).trim_end_matches(['\r', '\n']) == text
        };
        let near = (0..200).find_map(|d| {
            if same(line + d) {
                Some(line + d)
            } else {
                line.checked_sub(d).filter(|l| same(*l))
            }
        });
        found.extend(near.map(|l| (l, o)));
    }
    found.sort_by(|a, b| (a.0, &a.1.message).cmp(&(b.0, &b.1.message)));
    for (line, o) in found {
        let mut text: String = o.message.chars().take(160).collect();
        if o.message.chars().count() > 160 {
            text.push('\u{2026}');
        }
        decor
            .eol_annotations
            .entry(line)
            .or_insert_with(|| crate::editor::AnnotationLook {
                rows: vec![vec![crate::editor::AnnotationRun {
                    text,
                    fore: roles().bad,
                    back: None,
                }]]
                .into(),
                visible: 1,
                ..Default::default()
            });
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::tests::{id, project};
    use super::*;

    fn explorer() -> TestExplorer {
        let mut t = TestExplorer::default();
        t.projects.push(project(
            Framework::Go,
            &[(
                "a/a_test.go",
                "package a\nfunc TestX(t *testing.T) {\n\tt.Run(\"one\", func(t *testing.T) {\n\t})\n}\n",
            )],
        ));
        t
    }

    #[test]
    fn tests_at_a_line_and_in_a_file() {
        let t = explorer();
        let path = Path::new("/p/a/a_test.go");
        assert_eq!(
            t.at_line(path, 3).unwrap().ids,
            [id("a", &["TestX", "one"])]
        );
        assert_eq!(t.at_line(path, 4).unwrap().ids, [id("a", &["TestX"])]);
        assert!(t.at_line(path, 0).is_none());
        assert_eq!(t.of_file(path)[0].ids, [id("a", &["TestX"])]);
    }

    #[test]
    fn failed_tests_run_with_what_is_in_them() {
        let mut t = explorer();
        for path in [&["TestX", "one"][..], &["TestX"]] {
            t.projects[0].report(
                id("a", path),
                Outcome {
                    status: Status::Failed,
                    ..Default::default()
                },
            );
        }
        assert_eq!(t.failed()[0].ids, [id("a", &["TestX"])]);
        let marks = marks_of(
            &model::tree(&t.projects, "", false),
            Path::new("/p/a/a_test.go"),
        );
        assert_eq!(marks[&1], Status::Failed);
        assert_eq!(marks[&2], Status::Failed);
    }
}
