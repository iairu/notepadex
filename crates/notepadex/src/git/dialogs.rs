//! The windows of the git actions: interactive rebase, reset, a new tag,
//! branch or worktree, the questions before work is lost, and the undo of
//! the last action. Also the Git Panel's Tags and Worktrees, and a
//! commit's menu in the History.
#![cfg_attr(target_arch = "wasm32", allow(unused_variables))]

use super::ops::{self, Ask, Checkout, Confirm, Dialog, From, Job, ResetMode};
use super::rebase::{Plan, Step};
use super::{branches, graph, Git, History, PanelActs};
use crate::app::App;
use crate::motion::UiExt as _;
use crate::roles::roles;
use crate::scroll_menu::ResponseExt as _;
use egui::{Button, RichText, Ui};
use std::path::Path;
use std::sync::Arc;

// ----- what opens them -----------------------------------------------------

/// The title of the job that makes a folder a repository.
pub(super) const INIT: &str = "Initialize Git repository";

/// Why a folder should be a git repository.
pub(super) const WHY_GIT: &str = "To go back to earlier versions of your files, keep them in git. Every commit is a version of the whole folder, deleted files included, with a note on what changed. You can compare it, restore it, and copy it to a server such as GitHub.";

/// Initialize Git Repository: says for which folder and why, and asks.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn open_init(app: &mut App, ctx: &egui::Context) {
    let file = app.tab().doc.path.clone();
    let folders = &app.panels.folders;
    // the project's folder rather than one inside it
    let folder = match &file {
        Some(f) => (folders.iter().find(|d| f.starts_with(d)).cloned())
            .or_else(|| f.parent().map(Path::to_path_buf)),
        None => folders.first().cloned(),
    };
    let Some(folder) = folder else {
        app.notify(ctx, "Git: open a folder or save the document first");
        return;
    };
    let there = match &file {
        Some(f) => app.git.root_of(f).map(Path::to_path_buf),
        None => app.git.roots.get(&folder).cloned().flatten(),
    };
    if let Some(root) = there {
        app.notify(
            ctx,
            format!("Git: {} is a git repository already", root.display()),
        );
        return;
    }
    ask_init(app, folder);
}

/// Asks whether to make `folder` a repository.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ask_init(app: &mut App, folder: std::path::PathBuf) {
    // everything on a drive, or all of the user's own files
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let whole = folder.parent().is_none() || home.is_some_and(|h| folder == Path::new(&h));
    let confirm = Confirm {
        title: crate::native_lang::ui("Initialize Git Repository").into_owned(),
        text: format!(
            "{}\n\n{WHY_GIT}\n\nThis adds a hidden .git folder and changes none of your files. Nothing is kept until your first commit, which you make in the Git Panel.",
            folder.display()
        ),
        warning: whole.then(|| {
            "This folder holds much more than one project. Open the project's own folder first.".into()
        }),
        button: "Initialize",
        job: Job::Run(INIT, vec!["init".into()]),
    };
    app.git.dialog = Some((folder, Dialog::Confirm(confirm)));
    app.git.dialog_new = true;
}

/// The title of the job that has git open another user's repository.
pub(super) const TRUST: &str = "Trust This Repository";

/// Why git does not open a repository.
pub(super) const WHY_REFUSED: &str = "The repository belongs to another user. Git does not open it, because a repository can name programs that git runs.";

/// Asks whether git may open the repository of `folder`, which is another
/// user's. `safe` is what git wants to be told.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ask_trust(app: &mut App, folder: std::path::PathBuf, safe: String) {
    let confirm = Confirm {
        title: crate::native_lang::ui("Trust This Repository").into_owned(),
        text: format!(
            "{}\n\n{WHY_REFUSED} Trust it only if you know where it comes from.\n\nThis adds the folder to safe.directory in your global git configuration, so other programs that use git open it too.",
            folder.display()
        ),
        warning: None,
        button: "Trust",
        job: Job::Run(
            TRUST,
            ["config", "--global", "--add", "safe.directory", &safe]
                .map(String::from)
                .to_vec(),
        ),
    };
    app.git.dialog = Some((folder, Dialog::Confirm(confirm)));
    app.git.dialog_new = true;
}

/// Undo Last Git Action: asks first.
pub fn open_undo(app: &mut App, ctx: &egui::Context, root: &Path) {
    let some = app
        .git
        .journals
        .get(root)
        .is_some_and(|j| !j.entries.is_empty());
    if some {
        app.git.dialog = Some((root.to_path_buf(), Dialog::Undo));
        app.git.dialog_new = true;
    } else {
        app.notify(
            ctx,
            "Git: nothing to undo (only actions made here since NotepadEX started)",
        );
    }
}

/// The Git Panel's Undo button.
pub(super) fn undo_button(app: &App, ui: &mut Ui, root: &Path, act: &mut PanelActs) {
    let last = app.git.journals.get(root).and_then(|j| j.entries.last());
    let resp = ui.add_enabled(last.is_some(), Button::new("Undo..."));
    let resp = match last {
        Some(e) => resp.on_hover_text(format!("Undo the last action: {}", e.title)),
        None => resp.on_disabled_hover_text("No git action to undo yet"),
    };
    if resp.clicked() {
        act.dialog = Some(Dialog::Undo);
    }
}

/// Ctrl+click adds commit `i` to those picked or takes it out; Shift+click
/// picks every commit up to it.
pub(super) fn choose(git: &mut Git, history: &History, i: usize, range: bool) {
    let place = |oid: &str| history.commits.iter().position(|c| c.oid == oid);
    let anchor = git.picked.as_deref().and_then(place);
    if git.chosen.is_empty() {
        git.chosen
            .extend(anchor.map(|a| history.commits[a].oid.clone()));
    }
    if range {
        let a = anchor.unwrap_or(i);
        git.chosen = history.commits[a.min(i)..=a.max(i)]
            .iter()
            .map(|c| c.oid.clone())
            .collect();
        if anchor.is_some() {
            return;
        }
    } else {
        let oid = &history.commits[i].oid;
        if let Some(at) = git.chosen.iter().position(|o| o == oid) {
            git.chosen.remove(at);
        } else {
            git.chosen.push(oid.clone());
        }
    }
    git.picked = Some(history.commits[i].oid.clone());
}

/// The commits picked, newest first, as the History has them.
fn chosen<'a>(git: &Git, history: &'a History) -> Vec<&'a graph::Commit> {
    history
        .commits
        .iter()
        .filter(|c| git.chosen.contains(&c.oid))
        .collect()
}

/// `git cherry-pick` or `git revert` of commits listed newest first.
fn replay(command: &str, list: &[&graph::Commit]) -> Vec<String> {
    let mut oids: Vec<&str> = list.iter().map(|c| c.oid.as_str()).collect();
    if command == "cherry-pick" {
        // the oldest goes first; a revert starts with the newest
        oids.reverse();
    }
    let merge = list.len() == 1 && list[0].parents.len() > 1;
    ops::replay_args(command, &oids, merge)
}

/// Above the History while several commits are picked: how many, and what
/// can be done with all of them (in a horizontal layout).
pub(super) fn chosen_bar(app: &mut App, ui: &mut Ui, history: &Arc<History>, act: &mut PanelActs) {
    let list = chosen(&app.git, history);
    ui.strong(crate::said!("{} commits", list.len()));
    let merges = list.iter().any(|c| c.parents.len() > 1);
    let why = "Merge commits can only be picked or reverted one at a time";
    if ui
        .add_enabled(!merges, Button::new("Cherry-Pick").small())
        .on_hover_text("Apply their changes on the current branch, the oldest first")
        .on_disabled_hover_text(why)
        .clicked()
    {
        act.run = Some(("Cherry-pick", replay("cherry-pick", &list)));
    }
    if ui
        .add_enabled(!merges, Button::new("Revert").small())
        .on_hover_text("Commit the opposite of each, the newest first")
        .on_disabled_hover_text(why)
        .clicked()
    {
        act.run = Some(("Revert", replay("revert", &list)));
    }
    if ui
        .small_button("✖")
        .on_hover_text("Pick no commits")
        .clicked()
    {
        app.git.chosen.clear();
    }
}

/// The entries of a commit's menu that change the repository.
pub(super) fn commit_menu(
    app: &App,
    ui: &mut Ui,
    root: &Path,
    c: &graph::Commit,
    history: &History,
    act: &mut PanelActs,
) {
    let many = chosen(&app.git, history);
    let list = if many.len() > 1 { many } else { vec![c] };
    let status = app.git.repos.get(root);
    let idle = status.is_none_or(|s| s.operation.is_none());
    let branch = status.map_or("HEAD", |s| s.branch.as_str()).to_string();
    let branch = if branch == "(detached)" {
        "HEAD".to_string()
    } else {
        branch
    };
    let at_head = status.is_some_and(|s| s.oid == c.oid);
    let pick = |ui: &mut Ui, enabled: bool, label: String, tip: &str| {
        let clicked = ui
            .add_enabled(enabled && idle, Button::new(label))
            .on_hover_text(tip)
            .on_disabled_hover_text(if idle {
                "Not possible for this commit"
            } else {
                "Finish or abort what is in progress first"
            })
            .clicked();
        if clicked {
            ui.close();
        }
        clicked
    };
    let single = list.len() == 1 || !list.iter().any(|c| c.parents.len() > 1);
    let name = |what: &str| {
        if list.len() > 1 {
            crate::said!("{what} {} Commits", list.len())
        } else {
            what.to_string()
        }
    };
    if pick(
        ui,
        single,
        name("Cherry-Pick"),
        "Apply the changes on the current branch",
    ) {
        act.run = Some(("Cherry-pick", replay("cherry-pick", &list)));
    }
    if pick(
        ui,
        single,
        name("Revert"),
        "Commit the opposite of the changes",
    ) {
        act.run = Some(("Revert", replay("revert", &list)));
    }
    ui.separator();
    if pick(
        ui,
        true,
        "Interactive Rebase from Here...".into(),
        "Reorder, squash, reword or drop this commit and those after it",
    ) {
        act.ask = Some(Ask::Rebase(From::Here(c.oid.clone())));
    }
    if pick(
        ui,
        !at_head,
        format!("Rebase {branch} onto This..."),
        "Put the branch's own commits on this commit",
    ) {
        act.ask = Some(Ask::Rebase(From::Onto(c.oid.clone())));
    }
    if pick(
        ui,
        true,
        format!("Reset {branch} to Here..."),
        "Move the branch to this commit",
    ) {
        act.ask = Some(Ask::Reset(c.oid.clone()));
    }
    ui.separator();
    let label = format!("{} {}", c.short(), c.subject);
    if pick(
        ui,
        true,
        "New Branch Here...".into(),
        "Create a branch at this commit",
    ) {
        act.dialog = Some(Dialog::Branch(ops::NewBranch {
            oid: c.oid.clone(),
            label: label.clone(),
            switch: true,
            ..Default::default()
        }));
    }
    if ui
        .button("New Tag Here...")
        .on_hover_text("Tag this commit")
        .clicked()
    {
        act.dialog = Some(Dialog::Tag(ops::NewTag {
            oid: c.oid.clone(),
            label,
            ..Default::default()
        }));
        ui.close();
    }
    if ui
        .button("New Worktree Here...")
        .on_hover_text("Check this commit out in another folder")
        .clicked()
    {
        act.ask = Some(Ask::Worktree(c.oid.clone()));
        ui.close();
    }
}

// ----- the Git Panel's Tags and Worktrees ----------------------------------

/// The tags: click one to see it, right-click for more.
pub(super) fn tags_ui(app: &mut App, ui: &mut Ui, root: &Path, act: &mut PanelActs) {
    if ui
        .button("New Tag...")
        .on_hover_text("Tag the commit checked out")
        .clicked()
    {
        act.ask = Some(Ask::Tag("HEAD".into()));
    }
    ui.separator();
    let Some(list) = app.git.tags.get(root) else {
        #[cfg(not(target_arch = "wasm32"))]
        app.git.ask_tags(&ui.ctx().clone(), root);
        ui.busy();
        return;
    };
    if list.is_empty() {
        ui.label("No tags.");
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("git_tags")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for t in list {
                let mut push = false;
                let mut delete = false;
                ui.horizontal(|ui| {
                    let resp = ui
                        .add(
                            egui::Label::new(RichText::new(&t.name).strong())
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text(format!(
                            "{}\n{}\n{}\nClick to see it, right-click for more",
                            t.commit,
                            t.subject,
                            if t.annotated {
                                "Annotated tag"
                            } else {
                                "Lightweight tag"
                            }
                        ));
                    if resp.clicked() {
                        act.show = Some((
                            "Show tag",
                            [
                                "show",
                                "--no-color",
                                "--no-ext-diff",
                                "--stat",
                                "--patch",
                                &format!("refs/tags/{}", t.name),
                            ]
                            .map(String::from)
                            .to_vec(),
                            format!("{}.diff", t.name),
                        ));
                    }
                    resp.scroll_context_menu(|ui| {
                        if ui.button("Copy Commit Hash").clicked() {
                            act.copy = Some(t.commit.clone());
                            ui.close();
                        }
                        if ui.button("Check Out (Detached)").clicked() {
                            act.run = Some((
                                "Check out",
                                vec!["switch".into(), "--detach".into(), t.commit.clone()],
                            ));
                            ui.close();
                        }
                        if ui.button("New Worktree Here...").clicked() {
                            act.ask = Some(Ask::Worktree(t.commit.clone()));
                            ui.close();
                        }
                        ui.separator();
                        push |= ui.button("Push Tag").clicked();
                        delete |= ui.button("Delete Tag...").clicked();
                        if push || delete {
                            ui.close();
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        delete |= ui
                            .small_button("🗑")
                            .on_hover_text("Delete the tag")
                            .clicked();
                        push |= ui
                            .small_button("Push")
                            .on_hover_text("Push the tag to the remote")
                            .clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{} · {}", t.when, t.subject))
                                        .small()
                                        .weak(),
                                )
                                .truncate(),
                            );
                        });
                    });
                });
                if push {
                    act.job = Some(Job::PushTag(t.name.clone()));
                }
                if delete {
                    act.dialog = Some(Dialog::Confirm(Confirm {
                        title: crate::native_lang::ui("Delete Tag").into_owned(),
                        text: format!(
                            "Delete the tag {}?\n\nThe commit stays. If the tag was pushed, the remote keeps it.",
                            t.name
                        ),
                        warning: None,
                        button: "Delete",
                        job: Job::DeleteTag(t.name.clone()),
                    }));
                }
            }
        });
}

/// The worktrees: the folders this repository is checked out in.
pub(super) fn worktrees_ui(app: &mut App, ui: &mut Ui, root: &Path, act: &mut PanelActs) {
    ui.horizontal(|ui| {
        if ui
            .button("New Worktree...")
            .on_hover_text("Check out a branch in a folder of its own, beside this one")
            .clicked()
        {
            act.ask = Some(Ask::Worktree("HEAD".into()));
        }
        let gone = app
            .git
            .worktrees
            .get(root)
            .is_some_and(|l| l.iter().any(|w| w.prunable));
        if gone
            && ui
                .button("Prune")
                .on_hover_text("Forget the worktrees whose folders are gone")
                .clicked()
        {
            act.run = Some(("Prune worktrees", vec!["worktree".into(), "prune".into()]));
        }
    });
    ui.separator();
    let Some(list) = app.git.worktrees.get(root) else {
        #[cfg(not(target_arch = "wasm32"))]
        app.git.ask_worktrees(&ui.ctx().clone(), root);
        ui.busy();
        return;
    };
    egui::ScrollArea::vertical()
        .id_salt("git_worktrees")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, w) in list.iter().enumerate() {
                let here = w.local == root;
                ui.horizontal(|ui| {
                    let name = RichText::new(w.name()).strong();
                    ui.add(egui::Label::new(name).truncate())
                        .on_hover_text(&w.path);
                    let mut notes = Vec::new();
                    if here {
                        notes.push("this folder");
                    } else if i == 0 {
                        notes.push("main worktree");
                    }
                    if w.locked.is_some() {
                        notes.push("locked");
                    }
                    if w.prunable {
                        notes.push("folder gone");
                    }
                    if !notes.is_empty() {
                        let notes: Vec<_> = notes.into_iter().map(crate::native_lang::ui).collect();
                        ui.label(RichText::new(notes.join(", ")).small().weak());
                    }
                });
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // the first one is the repository itself
                        let removable = i > 0 && !here && w.locked.is_none();
                        if i > 0
                            && ui
                                .add_enabled(removable, Button::new("Remove...").small())
                                .on_hover_text("Delete the folder; the branch stays")
                                .on_disabled_hover_text(if here {
                                    "Open another folder of the repository to remove this one"
                                } else {
                                    "Unlock it first"
                                })
                                .clicked()
                        {
                            act.ask = Some(Ask::RemoveWorktree(w.path.clone()));
                        }
                        if i > 0 && !w.prunable {
                            let (label, word, tip) = if w.locked.is_some() {
                                ("Unlock", "unlock", "Let it be removed again")
                            } else {
                                ("Lock", "lock", "Keep it from being removed or pruned")
                            };
                            if ui.small_button(label).on_hover_text(tip).clicked() {
                                act.run = Some((
                                    if word == "lock" {
                                        "Lock worktree"
                                    } else {
                                        "Unlock worktree"
                                    },
                                    vec!["worktree".into(), word.into(), w.path.clone()],
                                ));
                            }
                        }
                        if !here
                            && !w.prunable
                            && !w.bare
                            && ui
                                .small_button("Open")
                                .on_hover_text("Add the folder to Folder as Workspace")
                                .clicked()
                        {
                            act.folder = Some(w.local.clone());
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let at = match &w.branch {
                                Some(b) => format!("⎇ {b}"),
                                None if w.bare => "bare".into(),
                                None => {
                                    crate::said!("detached at {}", &w.oid[..w.oid.len().min(8)])
                                }
                            };
                            ui.add(egui::Label::new(RichText::new(at).small().weak()).truncate());
                        });
                    });
                });
                ui.add_space(4.0);
            }
        });
}

// ----- the windows ---------------------------------------------------------

/// What the user chose in a dialog.
enum Answer {
    Cancel,
    Do(Job),
}

/// Shows the dialog open over a repository, if any.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some((root, mut dialog)) = app.git.dialog.take() else {
        return;
    };
    let fresh = std::mem::take(&mut app.git.dialog_new);
    let repo = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let last = app
        .git
        .journals
        .get(&root)
        .and_then(|j| j.entries.last().cloned());
    let status = app.git.repos.get(&root).cloned();
    // files changed in the editor and not on disk are not git's to see
    let unsaved = app
        .tabs
        .iter()
        .filter(|t| t.doc.is_dirty() && t.doc.path.as_deref().is_some_and(|p| p.starts_with(&root)))
        .count();
    let (title, size) = match &dialog {
        Dialog::Rebase(p) => (
            crate::said!("Interactive Rebase: {}", p.branch),
            egui::vec2(720.0, 520.0),
        ),
        Dialog::Reset(r) => (crate::said!("Reset {}", r.branch), egui::vec2(460.0, 0.0)),
        Dialog::Tag(_) => (
            crate::native_lang::ui("New Tag").into_owned(),
            egui::vec2(420.0, 0.0),
        ),
        Dialog::Branch(_) => (
            crate::native_lang::ui("New Branch").into_owned(),
            egui::vec2(420.0, 0.0),
        ),
        Dialog::Worktree(_) => (
            crate::native_lang::ui("New Worktree").into_owned(),
            egui::vec2(460.0, 0.0),
        ),
        Dialog::Confirm(c) => (c.title.clone(), egui::vec2(420.0, 0.0)),
        Dialog::Undo => ("Undo Last Git Action".into(), egui::vec2(420.0, 0.0)),
    };
    let mut answer = None;
    let mut open = true;
    let mut body = |ui: &mut Ui| match &mut dialog {
        Dialog::Rebase(p) => rebase_ui(ui, p, unsaved, &mut answer),
        Dialog::Reset(r) => reset_ui(ui, r, unsaved, &mut answer),
        Dialog::Tag(t) => tag_ui(ui, t, fresh, &mut answer),
        Dialog::Branch(b) => branch_ui(ui, b, fresh, &mut answer),
        Dialog::Worktree(w) => worktree_ui(ui, w, &repo, fresh, &mut answer),
        Dialog::Confirm(c) => {
            ui.label(&c.text);
            warn(ui, c.warning.as_deref());
            buttons(ui, c.button, true, c.warning.is_some(), &mut answer, || {
                c.job.clone()
            });
        }
        Dialog::Undo => {
            let Some(e) = &last else {
                answer = Some(Answer::Cancel);
                return;
            };
            ui.strong(&e.title);
            ui.label(e.describe());
            let blocked = status.as_ref().and_then(|s| match s.operation {
                Some(op) => Some(format!("A {op} is in progress: finish or abort it first.")),
                None => e.blocked(&s.branch, &s.oid),
            });
            warn(ui, blocked.as_deref());
            buttons(ui, "Undo", blocked.is_none(), false, &mut answer, || {
                Job::Undo(Box::new(e.clone()))
            });
        }
    };
    let style = ctx.global_style();
    let frame = if crate::os_window::native(ctx) {
        egui::Frame::central_panel(&style)
            .fill(style.visuals.window_fill)
            .inner_margin(10)
    } else {
        egui::Frame::window(&style)
    };
    let big = size.y > 0.0;
    let key = if big { "git-rebase" } else { "git-action" };
    // modal: what it says is of the repository as it was when it opened
    let mut spec =
        crate::os_window::Spec::new(key, title, size.max(egui::vec2(0.0, 200.0))).modal(true);
    spec.resizable = big;
    spec.auto_height = !big;
    let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        if !big {
            ui.set_width(crate::narrow::width(ui.ctx(), size.x));
        }
        body(ui)
    });
    open &= !shown.escape;
    match answer {
        Some(Answer::Do(job)) => {
            #[cfg(not(target_arch = "wasm32"))]
            app.git.start(ctx, &root, job);
        }
        Some(Answer::Cancel) => {}
        None if open => app.git.dialog = Some((root, dialog)),
        None => {}
    }
}

fn warn(ui: &mut Ui, text: Option<&str>) {
    if let Some(t) = text {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(format!("⚠ {t}")).color(roles().bad)).wrap());
    }
}

fn warn_unsaved(ui: &mut Ui, unsaved: usize) {
    if unsaved > 0 {
        let s = if unsaved == 1 { "" } else { "s" };
        warn(
            ui,
            Some(&format!(
                "{unsaved} open document{s} of this repository not saved. Save first, or the files here may differ from the text in the editor."
            )),
        );
    }
}

/// The buttons at the bottom right: `label`, in red when work is lost, and
/// Cancel.
fn buttons(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    danger: bool,
    answer: &mut Option<Answer>,
    job: impl FnOnce() -> Job,
) {
    ui.add_space(10.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 24.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if ui.button("Cancel").clicked() {
                *answer = Some(Answer::Cancel);
            }
            let button = if danger {
                Button::new(RichText::new(label).color(roles().on_danger)).fill(roles().danger)
            } else {
                Button::new(label)
            };
            if ui.add_enabled(enabled, button).clicked() {
                *answer = Some(Answer::Do(job()));
            }
        },
    );
}

fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn reset_ui(ui: &mut Ui, r: &mut ops::Reset, unsaved: usize, answer: &mut Option<Answer>) {
    ui.label(crate::said!("Move {} to:", r.branch));
    ui.add(egui::Label::new(RichText::new(&r.label).strong()).truncate());
    ui.add_space(6.0);
    for (mode, name, tip) in ResetMode::ALL {
        ui.radio_value(&mut r.mode, mode, RichText::new(name).strong());
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.add(egui::Label::new(RichText::new(tip).small()).wrap());
        });
    }
    if r.leaves > 0 {
        ui.add_space(6.0);
        let mut text = crate::said!("{} will leave {}", plural(r.leaves, "commit"), r.branch);
        if r.only_here > 0 {
            text.push_str(&format!(
                ". {} on no other branch, tag or remote.",
                if r.only_here == 1 {
                    "1 is".to_string()
                } else {
                    crate::said!("{} are", r.only_here)
                }
            ));
        } else {
            text.push_str(", and stay on another branch, tag or remote.");
        }
        ui.label(text);
    }
    let hard = r.mode == ResetMode::Hard;
    let discards = hard && r.changed > 0;
    if discards {
        warn(
            ui,
            Some(&format!(
                "The uncommitted changes of {} will be discarded.",
                plural(r.changed, "file")
            )),
        );
    }
    if hard {
        warn_unsaved(ui, unsaved);
    }
    let label = if discards {
        "Discard Changes and Reset"
    } else {
        "Reset"
    };
    let (oid, mode) = (r.oid.clone(), r.mode);
    buttons(ui, label, true, discards, answer, || Job::Reset(oid, mode));
}

/// A one-line field with its label; whether Enter was pressed in it.
fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str, focus: bool) -> bool {
    let id = ui.label(label).id;
    let te = ui
        .add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(id);
    if focus {
        te.request_focus();
    }
    te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

fn name_problem(ui: &mut Ui, name: &str, what: &str) -> bool {
    let name = name.trim();
    let valid = branches::valid_name(name);
    if !valid && !name.is_empty() {
        ui.label(
            RichText::new(format!("Not a valid {what} name"))
                .small()
                .color(roles().bad),
        );
    }
    valid
}

fn tag_ui(ui: &mut Ui, t: &mut ops::NewTag, fresh: bool, answer: &mut Option<Answer>) {
    ui.add(egui::Label::new(crate::said!("At {}", t.label)).truncate());
    ui.add_space(4.0);
    let enter = field(ui, "Name:", &mut t.name, "v1.0", fresh);
    let valid = name_problem(ui, &t.name, "tag");
    let id = ui.label("Message (optional, makes an annotated tag):").id;
    ui.add(
        egui::TextEdit::multiline(&mut t.message)
            .desired_rows(3)
            .desired_width(f32::INFINITY),
    )
    .labelled_by(id);
    let t = t.clone();
    if enter && valid {
        *answer = Some(Answer::Do(Job::Tag(t.clone())));
    }
    buttons(ui, "Create Tag", valid, false, answer, || Job::Tag(t));
}

fn branch_ui(ui: &mut Ui, b: &mut ops::NewBranch, fresh: bool, answer: &mut Option<Answer>) {
    ui.add(egui::Label::new(crate::said!("At {}", b.label)).truncate());
    ui.add_space(4.0);
    let enter = field(ui, "Name:", &mut b.name, "", fresh);
    let valid = name_problem(ui, &b.name, "branch");
    ui.checkbox(&mut b.switch, "Switch to it");
    let b = b.clone();
    if enter && valid {
        *answer = Some(Answer::Do(Job::Branch(b.clone())));
    }
    buttons(ui, "Create Branch", valid, false, answer, || Job::Branch(b));
}

fn worktree_ui(
    ui: &mut Ui,
    w: &mut ops::NewWorktree,
    repo: &str,
    fresh: bool,
    answer: &mut Option<Answer>,
) {
    ui.add(egui::Label::new("Another folder of this repository, with a branch of its own.").wrap());
    ui.add_space(4.0);
    ui.radio_value(&mut w.checkout, Checkout::NewBranch, "New branch");
    if w.checkout == Checkout::NewBranch {
        ui.indent("new_branch", |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::said!("From {}", w.label))
                        .small()
                        .weak(),
                )
                .truncate(),
            );
            field(ui, "Name:", &mut w.name, "", fresh);
            name_problem(ui, &w.name, "branch");
        });
    }
    ui.add_enabled_ui(!w.branches.is_empty(), |ui| {
        ui.radio_value(&mut w.checkout, Checkout::Branch, "Existing branch")
            .on_disabled_hover_text("Every branch is checked out in a worktree already");
    });
    if w.checkout == Checkout::Branch {
        ui.indent("old_branch", |ui| {
            crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt("worktree_branch"))
                .selected_text(&w.branch)
                .width(crate::narrow::field(ui.ctx(), 260.0))
                .show_ui(ui, |ui| {
                    for b in &w.branches {
                        ui.selectable_value(&mut w.branch, b.clone(), b);
                    }
                });
        });
    }
    ui.radio_value(
        &mut w.checkout,
        Checkout::Detached,
        format!("No branch, only commit {}", &w.oid[..w.oid.len().min(8)]),
    );
    ui.add_space(4.0);
    let mut folder = w.folder(repo);
    let id = ui.label("Folder (relative to the repository):").id;
    let te = ui
        .add(egui::TextEdit::singleline(&mut folder).desired_width(f32::INFINITY))
        .labelled_by(id);
    if te.changed() {
        w.folder = Some(folder);
    }
    ui.checkbox(&mut w.open, "Open it in Folder as Workspace");
    let (args, open) = (w.args(repo), w.open);
    buttons(ui, "Create Worktree", w.ready(repo), false, answer, || {
        Job::AddWorktree(args, open)
    });
}

/// The interactive rebase: the commits, oldest first, each with what is to
/// become of it; drag them to reorder.
fn rebase_ui(ui: &mut Ui, p: &mut Plan, unsaved: usize, answer: &mut Option<Answer>) {
    ui.add(egui::Label::new(crate::said!("On top of {}", p.onto)).truncate());
    ui.label(
        RichText::new("Oldest first. Drag a commit, or press Alt+Up and Alt+Down, to move it.")
            .small()
            .weak(),
    );
    ui.separator();
    // the lower part first, so the list takes the room that is left
    egui::Panel::bottom("rebase_bottom")
        .frame(egui::Frame::NONE)
        .show_separator_line(false)
        .show(ui, |ui| rebase_bottom(ui, p, unsaved, answer));
    rebase_keys(ui, p);
    egui::ScrollArea::vertical()
        .id_salt("rebase_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut to = None;
            for i in 0..p.items.len() {
                rebase_row(ui, p, i, &mut to);
            }
            if let Some((from, to)) = to {
                p.move_item(from, to);
            }
        });
}

/// The keys of the list, while no field is typed in.
fn rebase_keys(ui: &Ui, p: &mut Plan) {
    if ui.memory(|m| m.focused().is_some()) || p.items.is_empty() {
        return;
    }
    let at = p.selected.min(p.items.len() - 1);
    use egui::Key;
    let (alt, up, down) = ui.input(|i| {
        (
            i.modifiers.alt,
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::ArrowDown),
        )
    });
    let to = if up {
        at.saturating_sub(1)
    } else if down {
        (at + 1).min(p.items.len() - 1)
    } else {
        at
    };
    if alt {
        p.move_item(at, to);
    } else {
        p.selected = to;
    }
    for (key, step) in [
        (Key::P, Step::Pick),
        (Key::R, Step::Reword),
        (Key::E, Step::Edit),
        (Key::S, Step::Squash),
        (Key::F, Step::Fixup),
        (Key::D, Step::Drop),
    ] {
        if ui.input(|i| i.modifiers.is_none() && i.key_pressed(key)) {
            p.items[p.selected].step = step;
        }
    }
}

fn rebase_row(ui: &mut Ui, p: &mut Plan, i: usize, to: &mut Option<(usize, usize)>) {
    let height = 26.0;
    let (rect, row) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    if p.selected == i {
        ui.painter()
            .rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
    } else if row.hovered() {
        ui.painter()
            .rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    if row.clicked() {
        p.selected = i;
        ui.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
    }
    let item = &mut p.items[i];
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            // the same from frame to frame while it is dragged
            .id_salt(&item.oid)
            .max_rect(rect.shrink2(egui::vec2(4.0, 2.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut ui;
    let grip = ui
        .add(egui::Label::new(RichText::new("☰").weak()).selectable(false))
        .rect;
    let grip = ui
        .interact(
            grip,
            // the commit's own, so a drag goes on while its row moves
            egui::Id::unique(("rebase_grip", &item.oid)),
            egui::Sense::DRAG,
        )
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text("Drag to move the commit");
    if grip.dragged() {
        p.selected = i;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(at) = grip.interact_pointer_pos() {
            if at.y < rect.top() && i > 0 {
                *to = Some((i, i - 1));
            } else if at.y > rect.bottom() {
                *to = Some((i, i + 1));
            }
        }
    }
    if item.step.melds() {
        ui.add_space(14.0);
    }
    egui::ComboBox::from_id_salt("step")
        .selected_text(item.step.label())
        .width(82.0)
        .show_ui(ui, |ui| {
            for s in Step::ALL {
                if ui
                    .selectable_value(&mut item.step, s, s.label())
                    .on_hover_text(s.tip())
                    .clicked()
                {
                    p.selected = i;
                }
            }
        })
        .response
        .on_hover_text(item.step.tip());
    ui.label(RichText::new(item.short()).monospace().weak());
    let author = RichText::new(format!("{} · {}", item.author, item.when))
        .small()
        .weak();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add(egui::Label::new(author).selectable(false));
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let subject = match (&item.edited, item.step) {
                (Some(m), Step::Reword) => m.lines().next().unwrap_or("").to_string(),
                _ => item.subject.clone(),
            };
            let mut text = RichText::new(subject);
            if item.step == Step::Drop {
                text = text.strikethrough().weak();
            }
            ui.add(egui::Label::new(text).truncate().selectable(false));
        });
    });
}

/// Under the list: the message of the commit picked, what will happen, and
/// the buttons.
fn rebase_bottom(ui: &mut Ui, p: &mut Plan, unsaved: usize, answer: &mut Option<Answer>) {
    ui.add_space(4.0);
    ui.separator();
    let head = p.head_of(p.selected).filter(|&h| p.has_message(h));
    // always as tall, so the list does not jump when another is picked
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 112.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_min_height(112.0);
            let Some(h) = head else {
                let text = p.items.get(p.selected).map_or("", |i| i.message.as_str());
                egui::ScrollArea::vertical()
                    .id_salt("rebase_message")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
                    });
                return;
            };
            ui.horizontal(|ui| {
                ui.label(
                    if p.items[h].step == Step::Reword && p.proposed(h) == p.items[h].message {
                        format!("New message of {}:", p.items[h].short())
                    } else {
                        format!("Message of the joined commit ({}):", p.items[h].short())
                    },
                );
                if p.items[h].edited.is_some()
                    && ui
                        .small_button("Reset")
                        .on_hover_text("Take the original text again")
                        .clicked()
                {
                    p.items[h].edited = None;
                }
            });
            let mut text = p.message(h);
            egui::ScrollArea::vertical()
                .id_salt("rebase_message")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let te = ui.add(
                        egui::TextEdit::multiline(&mut text)
                            .id_salt(("message", &p.items[h].oid))
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    if te.changed() {
                        p.items[h].edited = Some(text);
                    }
                });
        },
    );
    ui.separator();
    let (dropped, joined) = p.counts();
    let mut text = plural(p.items.len(), "commit");
    if joined > 0 {
        text.push_str(&format!(", {joined} joined with another"));
    }
    if dropped > 0 {
        text.push_str(&format!(", {dropped} dropped"));
    }
    ui.label(text);
    if p.changed > 0 {
        ui.checkbox(
            &mut p.autostash,
            format!(
                "Put the uncommitted changes of {} aside meanwhile",
                plural(p.changed, "file")
            ),
        );
    }
    if p.merges > 0 {
        warn(
            ui,
            Some(&format!(
                "{} left out: the commits end up in one line, and conflicts resolved in a merge may come up again.",
                plural(p.merges, "merge commit")
            )),
        );
    }
    if p.pushed {
        warn(
            ui,
            Some("Some of these commits are on a remote already. The branch then needs a force push, and others who use it have to catch up."),
        );
    }
    if dropped > 0 {
        warn(
            ui,
            Some(&format!(
                "The changes of {} will be gone from the branch.",
                plural(dropped, "dropped commit")
            )),
        );
    }
    warn_unsaved(ui, unsaved);
    let problem = p.problem().or_else(|| {
        (p.changed > 0 && !p.autostash)
            .then(|| "Commit the changes first, or let them be put aside.".into())
    });
    if let Some(why) = &problem {
        ui.label(RichText::new(why).color(roles().bad));
    }
    let plan = p.clone();
    buttons(
        ui,
        "Start Rebase",
        problem.is_none(),
        false,
        answer,
        move || Job::Rebase(Box::new(plan)),
    );
}
