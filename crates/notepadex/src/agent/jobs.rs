//! Several jobs at once: every thread goes on while another one is shown,
//! and a job can work in its own copy of the project ([`copies`]), with
//! one review of all it changed at the end.
//!
//! The panel's functions work on the thread shown, `Agent::thread`. What
//! arrives for another thread is handled by the same functions, with that
//! thread, its model and its profile in their place for the moment
//! ([`on`]).

use super::checkpoints::{Checkpoint, Saved};
use super::copies::{self, Outcome, Review, Tree};
use super::{Action, Agent, Entry, Profile, Provider, Thread};
use crate::app::App;
use crate::motion::UiExt as _;
use egui::{RichText, Ui};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

/// Where a thread's agent works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// In the project itself, each change after Allow.
    Project,
    /// In a copy of its own, reviewed at the end.
    Copy,
}

impl Place {
    fn name(self) -> &'static str {
        match self {
            Place::Project => "In the project",
            Place::Copy => "In its own copy",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Place::Project => "The agent changes your files. Each change waits for your Allow.",
            Place::Copy => "The agent works in a copy of the project (a git worktree) without asking for each change, while you and other agents go on. You review all its changes at the end.",
        }
    }
}

/// What a thread is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Status {
    #[default]
    Idle,
    Working,
    /// It waits for Allow, or to be signed in to.
    Asks,
    /// Its changes wait to be reviewed.
    Review,
}

/// The model and profile of a thread that is not shown.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Using {
    provider: Provider,
    model: String,
    profile: Profile,
}

/// What starts when the copy is ready.
#[derive(Debug)]
pub(super) enum Then {
    /// The built-in agent answers.
    Job,
    /// The external agent gets this message.
    External(String),
}

/// The copy is being made.
#[derive(Debug)]
pub(super) struct Preparing {
    rx: Receiver<Result<Vec<Tree>, String>>,
    /// `None` once the user pressed Stop.
    pub then: Option<Then>,
}

/// Takes back the last Apply or Discard.
#[derive(Debug)]
pub(super) enum Undo {
    Applied {
        checkpoint: Checkpoint,
        trees: Vec<Tree>,
    },
    Discarded {
        snapshots: Vec<String>,
    },
}

/// The copies as they are now, and what changed in them.
type Gathered = (Vec<Tree>, Review);

/// The part of a thread that is about its copy.
#[derive(Debug, Default)]
pub(super) struct Reviewing {
    /// Being looked at.
    rx: Option<Receiver<Gathered>>,
    /// What the job changed; `None` until it was looked at.
    pub review: Option<Review>,
    pub undo: Option<Undo>,
}

impl Thread {
    pub(super) fn busy(&self) -> bool {
        self.stream.is_some() || self.acp_busy || self.running() || self.preparing.is_some()
    }

    pub(super) fn status(&self) -> Status {
        if self.waiting() > 0 || self.auth {
            Status::Asks
        } else if self.busy()
            || !self.trees.is_empty() && self.reviewing.review.is_none() && !self.restored
        {
            Status::Working
        } else if self.to_review() {
            Status::Review
        } else {
            Status::Idle
        }
    }

    fn to_review(&self) -> bool {
        let r = self.reviewing.review.as_ref();
        r.is_some_and(|r| !r.changes.is_empty() || r.error.is_some())
    }

    /// Nothing is lost when the thread is deleted.
    pub(super) fn deletable(&self) -> bool {
        self.status() == Status::Idle && (self.trees.is_empty() || self.reviewing.review.is_some())
    }

    /// The files the agent wrote, as far as they are known.
    fn touched(&self) -> Vec<PathBuf> {
        self.checkpoints
            .iter()
            .flat_map(|m| &m.checkpoint.saved)
            .filter_map(|s| match s {
                Saved::File { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    fn copy_dir(&self) -> PathBuf {
        copies::root().join(&self.copy_id)
    }

    /// Removes the copy, on a thread of its own.
    pub(super) fn remove_copy(&mut self) {
        let trees = std::mem::take(&mut self.trees);
        self.reviewing = Reviewing::default();
        if !trees.is_empty() {
            let at = self.copy_dir();
            crate::platform::on_thread(move || copies::remove(&at, &trees));
        }
    }

    /// Does `work` with the copies on a thread of its own, then looks at
    /// what is changed in them.
    fn look(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(&mut Vec<Tree>) -> Result<(), String> + Send + 'static,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (mut trees, touched, wake) = (self.trees.clone(), self.touched(), ctx.clone());
        crate::platform::on_thread(move || {
            let done = work(&mut trees);
            let mut review = copies::gather(&trees, &touched);
            if let Err(e) = done {
                review.error = Some(e);
            }
            let _ = tx.send((trees, review));
            wake.request_repaint();
        });
        self.reviewing.review = None;
        self.reviewing.rx = Some(rx);
    }
}

impl Agent {
    fn using(&self) -> Using {
        Using {
            provider: self.settings.provider,
            model: self.settings.model.clone(),
            profile: self.settings.profile,
        }
    }

    fn use_these(&mut self, u: Using) {
        self.settings.provider = u.provider;
        self.settings.model = u.model;
        self.settings.profile = u.profile;
    }

    /// Every thread, the one shown first.
    pub(super) fn threads(&self) -> impl Iterator<Item = &Thread> {
        std::iter::once(&self.thread).chain(&self.history)
    }

    fn threads_mut(&mut self) -> impl Iterator<Item = &mut Thread> {
        std::iter::once(&mut self.thread).chain(&mut self.history)
    }

    /// Shows `next`; the thread shown so far goes on behind it.
    pub(super) fn show_thread(&mut self, mut next: Thread) {
        if let Some(u) = next.using.take() {
            self.thread.using = Some(self.using());
            self.use_these(u);
        } else {
            self.thread.using = Some(self.using());
        }
        let old = std::mem::replace(&mut self.thread, next);
        if !old.entries.is_empty() {
            self.history.insert(0, old);
        }
        self.show_history = false;
    }

    /// Where the thread shown works, or will when its first message is
    /// sent.
    pub(super) fn place(&self) -> Place {
        if let Some(p) = self.thread.place {
            return p;
        }
        let changes = !self.settings.external.is_empty() || self.settings.profile == Profile::Write;
        let others = self
            .history
            .iter()
            .any(|t| matches!(t.status(), Status::Working | Status::Asks));
        if self.copyable.1 && changes && (self.settings.own_copy || others) {
            Place::Copy
        } else {
            Place::Project
        }
    }

    /// Looks whether the project can be copied, when it changed.
    pub(super) fn look_at_project(&mut self, roots: &[PathBuf]) {
        if self.copyable.0 != roots {
            let of = |r: &PathBuf| {
                let folder = r.clone();
                crate::drives::ask(r, move || copies::repo_of(&folder))
            };
            let repos: Vec<Option<Option<PathBuf>>> = roots.iter().map(of).collect();
            let can = repos.iter().flatten().flatten().next().is_some();
            // (a drive that does not answer is asked again)
            let known = repos.iter().all(Option::is_some);
            self.copyable = (if known { roots.to_vec() } else { Vec::new() }, can);
        }
    }
}

/// Does `f` for the thread `serial` as if it was the one shown: with its
/// model and profile, and without changing the document in front.
pub(super) fn on(app: &mut App, serial: u64, f: impl FnOnce(&mut App)) {
    let shown = app.agent.thread.serial;
    if shown == serial {
        return f(app);
    }
    let at = |a: &Agent, serial| a.history.iter().position(|t| t.serial == serial);
    let Some(i) = at(&app.agent, serial) else {
        return;
    };
    let front = app.tabs.get(app.active).map(|t| t.id);
    let a = &mut app.agent;
    let own = a.using();
    if let Some(u) = a.history[i].using.clone() {
        a.use_these(u);
    }
    std::mem::swap(&mut a.thread, &mut a.history[i]);
    f(app);
    let a = &mut app.agent;
    if let Some(i) = at(a, shown) {
        std::mem::swap(&mut a.thread, &mut a.history[i]);
    }
    a.use_these(own);
    if app.tabs.get(app.active).map(|t| t.id) != front {
        if let Some(i) = app.tabs.iter().position(|t| Some(t.id) == front) {
            app.activate(i);
        }
    }
}

/// The message just added to the thread shown is answered: at once, or
/// when the thread's copy of the project is ready.
pub(super) fn begin(app: &mut App, ctx: &egui::Context, then: Then) {
    let place = app.agent.place();
    let roots = super::tools::project_roots(app);
    let t = &mut app.agent.thread;
    t.place = Some(place);
    let r = std::mem::take(&mut t.reviewing);
    t.restored = false;
    // nothing of the job's is in the copy: it starts from the project as
    // it is now
    let clean = r
        .review
        .is_some_and(|r| r.changes.is_empty() && r.error.is_none());
    if place == Place::Project || !t.trees.is_empty() && !clean {
        return go(app, ctx, then);
    }
    for m in &mut t.checkpoints {
        m.checkpoint = Checkpoint::default();
    }
    if t.copy_id.is_empty() {
        t.copy_id = format!(
            "{:x}-{:x}-{}",
            super::store::now(),
            super::process_id(),
            t.serial
        );
    }
    let at = t.copy_dir();
    let unsaved: Vec<(PathBuf, Vec<u8>)> = app
        .tabs
        .iter()
        .filter(|t| !t.split.shadow && t.doc.is_dirty() && !t.doc.is_encrypted())
        .filter_map(|t| Some((t.doc.path.clone()?, t.doc.whole_bytes().ok()?)))
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = ctx.clone();
    crate::platform::on_thread(move || {
        let _ = tx.send(copies::prepare(&at, &roots, &unsaved));
        wake.request_repaint();
    });
    app.agent.thread.preparing = Some(Preparing {
        rx,
        then: Some(then),
    });
}

fn go(app: &mut App, ctx: &egui::Context, then: Then) {
    match then {
        Then::Job => super::start_job(app, ctx),
        Then::External(text) => super::acp::send(app, ctx, text),
    }
}

/// The copy of the thread in place is ready, or could not be made.
fn prepared(app: &mut App, ctx: &egui::Context) {
    let Some(p) = &app.agent.thread.preparing else {
        return;
    };
    let got = match p.rx.try_recv() {
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("The copy could not be made.".into()),
        Ok(r) => r,
    };
    let roots = super::tools::project_roots(app);
    let t = &mut app.agent.thread;
    let then = t.preparing.take().and_then(|p| p.then);
    match got {
        Ok(trees) => {
            let first = t.trees.is_empty();
            t.trees = trees;
            let shared: Vec<String> = roots
                .iter()
                .filter(|r| copies::mapped(&t.trees, r) == **r)
                .map(|r| r.display().to_string())
                .collect();
            if first && !shared.is_empty() {
                t.entries.push(Entry::Note(format!(
                    "Not in a git repository on this computer, so there is no copy of: {}",
                    shared.join(", ")
                )));
            }
            if let Some(then) = then {
                go(app, ctx, then);
            }
        }
        Err(e) => t
            .entries
            .push(Entry::Error(format!("No copy of the project: {e}"))),
    }
}

/// Every frame, after the answers were handled.
pub(super) fn frame(app: &mut App, ctx: &egui::Context) {
    let preparing: Vec<u64> = app
        .agent
        .threads()
        .filter(|t| t.preparing.is_some())
        .map(|t| t.serial)
        .collect();
    for serial in preparing {
        on(app, serial, |app| prepared(app, ctx));
    }
    let a = &mut app.agent;
    for t in a.threads_mut() {
        let Some(rx) = &t.reviewing.rx else { continue };
        let got = match rx.try_recv() {
            Err(TryRecvError::Empty) => continue,
            Err(TryRecvError::Disconnected) => (
                t.trees.clone(),
                Review {
                    error: Some("The changes could not be read.".into()),
                    ..Review::default()
                },
            ),
            Ok(g) => g,
        };
        t.reviewing.rx = None;
        let nothing = got.1.changes.is_empty() && got.1.error.is_none();
        t.trees = got.0;
        t.reviewing.review = Some(got.1);
        if t.restored && nothing {
            // of an earlier run, and not needed any more
            t.remove_copy();
        }
    }
    // one at a time: there may be many of earlier runs
    if !a.threads().any(|t| t.reviewing.rx.is_some()) {
        let next = a.threads_mut().find(|t| {
            !t.trees.is_empty() && t.reviewing.review.is_none() && !t.busy() && t.waiting() == 0
        });
        if let Some(t) = next {
            t.look(ctx, |_| Ok(()));
        }
    }
    // the threads out of sight say when they need the user
    let mut says = Vec::new();
    let open = a.open || app.panels.visible(crate::panels::Panel::Agent);
    let shown = a.thread.serial;
    let notify = a.settings.notify_done;
    for t in a.threads_mut() {
        let now = t.status();
        let before = std::mem::replace(&mut t.was, now);
        if before == now {
            continue;
        }
        if open && t.serial == shown {
            // in sight, unless the user is in another window
            if notify && before == Status::Working {
                says.push(if now == Status::Asks {
                    "Agent: waits for your answer".to_string()
                } else {
                    crate::native_lang::ui("Agent: done").into_owned()
                });
                if !ctx.input(|i| i.focused) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Informational,
                    ));
                }
            }
            continue;
        }
        let title = &t.title;
        match (before, now) {
            (_, Status::Asks) => says.push(format!("Agent: \"{title}\" waits for your answer")),
            (Status::Working, Status::Review) => {
                says.push(format!("Agent: \"{title}\" is done; review its changes"))
            }
            (Status::Working, Status::Idle) => {
                says.push(format!("Agent: \"{title}\" has stopped working"))
            }
            _ => {}
        }
    }
    if !says.is_empty() {
        app.notify(ctx, says.join(". "));
    }
}

// ----- the review ----------------------------------------------------------

/// Puts the chosen changes of the thread shown into the project.
pub(super) fn apply(app: &mut App, ctx: &egui::Context) {
    if app.agent.thread.busy() {
        return;
    }
    let Some(review) = app.agent.thread.reviewing.review.take() else {
        return;
    };
    let trees = app.agent.thread.trees.clone();
    let mut checkpoint = Checkpoint::default();
    let mut done: Vec<Vec<String>> = vec![Vec::new(); trees.len()];
    let mut conflicts = Vec::new();
    let mut refused = Vec::new();
    for c in review.changes.iter().filter(|c| c.chosen) {
        let r = match copies::target(&trees[c.tree], c) {
            Some(path) => {
                apply_one(app, &path, c, &mut checkpoint).map(|conflict| (path, conflict))
            }
            None => Err("a link leads out of the project".into()),
        };
        match r {
            Ok((path, conflict)) => {
                done[c.tree].push(c.path.clone());
                if conflict {
                    conflicts.push((c.path.clone(), path));
                }
            }
            Err(why) => refused.push(format!("{} ({why})", c.path)),
        }
    }
    let n: usize = done.iter().map(Vec::len).sum();
    let mut note = format!(
        "Applied the changes of {n} file{} to the project.",
        if n == 1 { "" } else { "s" }
    );
    if !conflicts.is_empty() {
        let names: Vec<&str> = conflicts.iter().map(|c| c.0.as_str()).collect();
        note.push_str(&format!(
            " You changed the same lines: choose what stays, in {}.",
            names.join(", ")
        ));
    }
    if !refused.is_empty() {
        note.push_str(&crate::said!(" Not applied: {}.", refused.join("; ")));
    }
    let t = &mut app.agent.thread;
    t.entries.push(Entry::Note(note));
    if n > 0 {
        t.reviewing.undo = Some(Undo::Applied { checkpoint, trees });
    }
    t.look(ctx, move |trees| {
        for (tree, paths) in trees.iter_mut().zip(&done) {
            if !paths.is_empty() {
                tree.base = copies::settled(tree, paths)?;
            }
        }
        Ok(())
    });
    if let Some((_, path)) = conflicts.first() {
        app.open_path(path);
    }
    #[cfg(not(target_arch = "wasm32"))]
    app.git.ask_again();
}

/// Brings one change into the project's file, or its open document when
/// that has unsaved changes. True when there are conflicts to resolve.
fn apply_one(
    app: &mut App,
    path: &Path,
    c: &copies::Change,
    checkpoint: &mut Checkpoint,
) -> Result<bool, String> {
    let tab = super::tools::tab_of(app, path);
    if let Some(i) = tab.filter(|&i| app.tabs[i].doc.is_dirty()) {
        let text = |b: &Option<Vec<u8>>| {
            b.as_ref()
                .map(|b| nex_core::Document::from_bytes(b).text().into_bytes())
        };
        let before = app.tabs[i].doc.text();
        let (base, new) = (text(&c.base), text(&c.new));
        let (merged, conflict) =
            match copies::merge(base.as_deref(), new.as_deref(), Some(before.as_bytes())) {
                Outcome::Same => return Ok(false),
                Outcome::Write(b) => (b, false),
                Outcome::Conflict(b) => (b, true),
                Outcome::Remove => return Err("it is open with unsaved changes".into()),
                Outcome::Refused(why) => return Err(why),
            };
        let merged = String::from_utf8(merged).map_err(|e| e.to_string())?;
        let t = &mut app.tabs[i];
        checkpoint.keep_doc(t.id, before, false);
        t.doc.begin_undo_group();
        t.doc.set_text(&merged);
        t.doc.end_undo_group();
        return Ok(conflict);
    }
    let ours = match std::fs::read(path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let outcome = copies::merge(c.base.as_deref(), c.new.as_deref(), ours.as_deref());
    let conflict = matches!(outcome, Outcome::Conflict(_));
    match outcome {
        Outcome::Same => {}
        Outcome::Refused(why) => return Err(why),
        Outcome::Remove => {
            checkpoint.keep_path(path);
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        Outcome::Write(bytes) | Outcome::Conflict(bytes) => {
            checkpoint.keep_path(path);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            nex_core::safe_write::write(path, bytes).map_err(|e| e.to_string())?;
            if let Some(i) = tab {
                reload(app, i, path);
            }
        }
    }
    // (Windows has no such mark)
    #[cfg(not(unix))]
    let _ = c.executable;
    #[cfg(unix)]
    if let Some(on) = c.executable {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(path) {
            let mode = m.permissions().mode();
            let mode = if on { mode | 0o111 } else { mode & !0o111 };
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
        }
    }
    Ok(conflict)
}

/// Shows a file written here in its tab `i`.
pub(super) fn reload(app: &mut App, i: usize, path: &Path) {
    if let Ok(doc) = nex_core::Document::load(path) {
        app.tabs[i].doc.set_text(&doc.text());
        app.tabs[i].doc.mark_clean();
        let id = app.tabs[i].id;
        app.watch.synced(id, path.to_path_buf());
    }
}

/// Drops what the thread shown changed in its copy.
pub(super) fn discard(app: &mut App, ctx: &egui::Context) {
    let t = &mut app.agent.thread;
    if t.busy() {
        return;
    }
    let Some(review) = t.reviewing.review.take() else {
        return;
    };
    t.entries
        .push(Entry::Note("Discarded the agent's changes.".into()));
    t.reviewing.undo = (review.snapshots.len() == t.trees.len()).then_some(Undo::Discarded {
        snapshots: review.snapshots,
    });
    t.look(ctx, |trees| {
        trees.iter().try_for_each(|t| copies::reset(t, &t.base))
    });
}

/// Takes back the last Apply or Discard: the changes wait for review
/// again.
pub(super) fn undo(app: &mut App, ctx: &egui::Context) {
    let t = &mut app.agent.thread;
    if t.busy() || t.reviewing.rx.is_some() {
        return;
    }
    match t.reviewing.undo.take() {
        Some(Undo::Applied { checkpoint, trees }) => {
            t.trees = trees;
            let r = super::put_back(app, &[checkpoint]);
            let mut note = "Took the changes out of the project again.".to_string();
            if !r.errors.is_empty() {
                note.push_str(&crate::said!(" Except: {}", r.errors.join("; ")));
            }
            let t = &mut app.agent.thread;
            t.entries.push(Entry::Note(note));
            t.look(ctx, |_| Ok(()));
        }
        Some(Undo::Discarded { snapshots }) => {
            t.entries
                .push(Entry::Note("Brought the agent's changes back.".into()));
            t.look(ctx, move |trees| {
                trees
                    .iter()
                    .zip(&snapshots)
                    .try_for_each(|(t, s)| copies::reset(t, s))
            });
        }
        None => {}
    }
}

/// Compares the project's file of a change with the agent's.
pub(super) fn compare(app: &mut App, n: usize) {
    let t = &app.agent.thread;
    let Some(c) = t.reviewing.review.as_ref().and_then(|r| r.changes.get(n)) else {
        return;
    };
    let tree = &t.trees[c.tree];
    let Some(path) = copies::target(tree, c) else {
        return;
    };
    let (theirs, title) = (tree.dir.join(&c.path), format!("{} (agent)", c.path));
    app.open_path_then(&path, move |app| {
        crate::compare::compare_with_file_titled(app, theirs, title)
    });
}

// ----- the panel -----------------------------------------------------------

fn tr(s: &str) -> String {
    crate::native_lang::ui(s).into_owned()
}

/// The threads at work or waiting for the user, once there is one besides
/// the thread shown.
pub(super) fn jobs_ui(ui: &mut Ui, a: &Agent, t: &crate::theme::Theme, actions: &mut Vec<Action>) {
    if a.history.iter().all(|h| h.status() == Status::Idle) {
        return;
    }
    let mut jobs: Vec<&Thread> = a
        .threads()
        .filter(|x| x.status() != Status::Idle || x.serial == a.thread.serial)
        .collect();
    // in the order they were started, whichever is shown
    jobs.sort_by_key(|x| x.serial);
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, t.edge))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("agent_jobs")
                .max_height(140.0)
                .show(ui, |ui| {
                    for x in jobs {
                        let shown = x.serial == a.thread.serial;
                        let title = if x.title.is_empty() {
                            tr("New Thread")
                        } else {
                            x.title.clone()
                        };
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (text, colour) = match x.status() {
                                        Status::Working => ("Working", t.dim_text),
                                        Status::Asks => ("Needs your answer", t.accent),
                                        Status::Review => ("Review changes", t.accent),
                                        Status::Idle => ("", t.dim_text),
                                    };
                                    ui.label(RichText::new(tr(text)).small().color(colour));
                                    if x.status() == Status::Working {
                                        ui.busy();
                                    }
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            let b = egui::Button::selectable(shown, title);
                                            if ui.add(b.truncate()).clicked() && !shown {
                                                actions.push(Action::OpenThread(x.serial));
                                            }
                                        },
                                    );
                                },
                            );
                        });
                    }
                });
        });
}

/// Where a new thread works; for one that has begun, where it does.
pub(super) fn place_ui(ui: &mut Ui, a: &mut Agent, t: &crate::theme::Theme) {
    let place = a.place();
    if !a.thread.entries.is_empty() {
        if place == Place::Copy {
            ui.label(RichText::new(tr(place.name())).small().color(t.dim_text))
                .on_hover_text(tr(place.description()));
        }
        return;
    }
    if !a.copyable.1 {
        return;
    }
    egui::ComboBox::from_id_salt("agent_place")
        .selected_text(tr(place.name()))
        .show_ui(ui, |ui| {
            for p in [Place::Project, Place::Copy] {
                if ui
                    .selectable_label(p == place, tr(p.name()))
                    .on_hover_text(tr(p.description()))
                    .clicked()
                {
                    a.thread.place = Some(p);
                }
            }
        })
        .response
        .on_hover_text(tr(place.description()));
}

/// What the job changed, with Apply and Discard.
pub(super) fn review_ui(
    ui: &mut Ui,
    a: &mut Agent,
    t: &crate::theme::Theme,
    actions: &mut Vec<Action>,
) {
    if a.thread.trees.is_empty() || a.thread.busy() || a.thread.waiting() > 0 {
        return;
    }
    let looking = a.thread.reviewing.rx.is_some();
    if a.thread.reviewing.undo.is_some()
        && ui
            .add_enabled(!looking, egui::Button::new(format!("↺ {}", tr("Undo"))))
            .on_hover_text(tr("Take back the last Apply or Discard"))
            .clicked()
    {
        actions.push(Action::UndoReview);
    }
    if looking {
        ui.horizontal(|ui| {
            ui.busy();
            ui.label(RichText::new(tr("Looking at the changes…")).color(t.dim_text));
        });
        return;
    }
    if !a.thread.to_review() {
        return;
    }
    let many = a.thread.trees.len() > 1;
    let names: Vec<String> = a
        .thread
        .trees
        .iter()
        .map(|t| {
            let name = t.repo.file_name().unwrap_or_default();
            name.to_string_lossy().into_owned()
        })
        .collect();
    let Some(review) = &mut a.thread.reviewing.review else {
        return;
    };
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, t.accent))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(e) = &review.error {
                ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                if ui.button(tr("Retry")).clicked() {
                    actions.push(Action::LookAgain);
                }
                return;
            }
            ui.label(
                RichText::new(format!(
                    "{} ({})",
                    tr("Review the agent's changes"),
                    review.changes.len()
                ))
                .strong(),
            );
            for (n, c) in review.changes.iter_mut().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    let path = if many {
                        format!("{}/{}", names[c.tree], c.path)
                    } else {
                        c.path.clone()
                    };
                    let r = ui.add_enabled(!c.special, egui::Checkbox::new(&mut c.chosen, path));
                    if c.special {
                        r.on_disabled_hover_text(tr("Links and submodules are not applied"));
                    }
                    let what = match (&c.base, &c.new) {
                        _ if c.special => "link",
                        (None, _) => "new",
                        (_, None) => "deleted",
                        _ => "",
                    };
                    if !what.is_empty() {
                        ui.label(RichText::new(tr(what)).small().color(t.dim_text));
                    }
                    ui.label(
                        RichText::new(format!("+{} −{}", c.added, c.removed))
                            .small()
                            .color(t.dim_text),
                    );
                    if c.base.is_some()
                        && c.new.is_some()
                        && c.lines.is_some()
                        && ui
                            .small_button(tr("Compare"))
                            .on_hover_text(tr("Side by side with the project's file"))
                            .clicked()
                    {
                        actions.push(Action::CompareChange(n));
                    }
                });
                egui::CollapsingHeader::new(RichText::new(tr("Changes")).small())
                    .id_salt(("agent_change", n))
                    .show(ui, |ui| match &c.lines {
                        Some(l) => super::diff_ui(ui, ("agent_change_diff", n), l, 300.0),
                        None => {
                            ui.label(RichText::new(tr("Not a text file")).color(t.dim_text));
                        }
                    });
            }
            ui.horizontal_wrapped(|ui| {
                let some = review.changes.iter().any(|c| c.chosen);
                if ui
                    .add_enabled(
                        some,
                        egui::Button::new(RichText::new(tr("Apply to Project")).strong()),
                    )
                    .on_hover_text(tr(
                        "Merge the checked files into the project. The others stay here.",
                    ))
                    .clicked()
                {
                    actions.push(Action::ApplyReview);
                }
                if ui
                    .button(tr("Discard"))
                    .on_hover_text(tr("Drop all of these changes"))
                    .clicked()
                {
                    actions.push(Action::DiscardReview);
                }
            });
        });
    ui.add_space(6.0);
}

/// Looks at the changes again, after an error.
pub(super) fn look_again(app: &mut App) {
    app.agent.thread.reviewing.review = None;
}
