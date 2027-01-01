//! Commit, as VS Code's Source Control does it: what is committed when
//! nothing is staged, the questions before it, and what follows it.

use super::choose::{Check, Input, Question, Then};
use super::ops::{Ask, Dialog, Job, Step};
use super::prefs::After;
use super::{FileStatus, Status};
use crate::app::App;
use egui::Context;
use std::path::Path;

/// The title of the job of a commit.
pub const TITLE: &str = "Commit";
/// The title of the job that takes the last commit back.
pub const TAKE_BACK: &str = "Undo Last Commit";

/// How many messages are remembered.
const MESSAGES: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    /// What is staged, or everything.
    #[default]
    Auto,
    Staged,
    All,
}

/// A commit being put together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Commit {
    pub scope: Scope,
    pub amend: bool,
    pub sign_off: bool,
    pub no_verify: bool,
    pub empty: bool,
    pub after: Option<After>,
    /// The message; the one of the panel if there is none.
    pub message: String,
    /// Files were saved for it just now, which git has not seen yet.
    pub(super) wrote: bool,
    // what was asked already
    pub(super) saved: bool,
    pub(super) sure_empty: bool,
    pub(super) sure_branch: bool,
    pub(super) sure_no_verify: bool,
}

/// What stands between a [`Commit`] and git.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hurdle {
    Conflicts,
    NoneStaged,
    NoChanges,
    Empty,
    Branch,
    NoVerify,
    NoMessage,
}

impl Commit {
    /// The first thing to ask or say about this commit.
    pub fn hurdle(&self, s: &Status, p: &super::prefs::Prefs) -> Option<Hurdle> {
        if s.files.iter().any(FileStatus::conflicted) {
            return Some(Hurdle::Conflicts);
        }
        let staged = s.files.iter().any(FileStatus::staged);
        // a merge is committed without a change, and a message may be amended
        let nothing_needed = self.empty || self.amend || s.operation.is_some();
        if !nothing_needed && !staged {
            if (s.files.is_empty() && !self.wrote) || self.scope == Scope::Staged {
                return Some(Hurdle::NoChanges);
            }
            if self.scope == Scope::Auto && !p.smart_commit {
                return Some(Hurdle::NoneStaged);
            }
        }
        if self.empty && p.confirm_empty_commits && !self.sure_empty {
            return Some(Hurdle::Empty);
        }
        if p.is_protected(&s.branch) && !self.sure_branch {
            return Some(Hurdle::Branch);
        }
        if self.no_verify && !self.sure_no_verify {
            return Some(Hurdle::NoVerify);
        }
        self.message.is_empty().then_some(Hurdle::NoMessage)
    }

    /// The steps of it, when nothing is in its way.
    pub fn steps(&self, s: &Status, p: &super::prefs::Prefs) -> Vec<Step> {
        let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let staged = s.files.iter().any(FileStatus::staged);
        let all = match self.scope {
            Scope::All => true,
            Scope::Staged => false,
            Scope::Auto => {
                p.smart_commit && !staged && !self.empty && !self.amend && s.operation.is_none()
            }
        };
        let mut steps = Vec::new();
        if all {
            let which = if p.smart_commit_new_files { "-A" } else { "-u" };
            steps.push(Step::Git(words(&["add", which, "--", ":/"])));
        }
        let mut args = words(&["commit", "--file=-"]);
        let mut flag = |on: bool, flag: &str| {
            if on {
                args.push(flag.to_string());
            }
        };
        flag(self.amend, "--amend");
        flag(self.sign_off || p.sign_off, "--signoff");
        flag(p.sign_commits, "--gpg-sign");
        flag(self.no_verify, "--no-verify");
        flag(self.empty, "--allow-empty");
        steps.push(Step::Input(args, self.message.clone()));
        match self.after.unwrap_or(p.after_commit) {
            After::Nothing => {}
            After::Push => steps.push(Step::Push { tags: false }),
            After::Sync => {
                // (a branch that is nowhere else has nothing to pull)
                if s.upstream.is_some() {
                    steps.push(Step::Pull {
                        rebase: p.rebase_when_sync,
                        autostash: p.auto_stash,
                    });
                }
                steps.push(Step::Push {
                    tags: p.follow_tags,
                });
            }
        }
        steps
    }
}

/// Commits, once every question about it is answered.
pub fn go(app: &mut App, ctx: &Context, root: &Path, mut c: Commit) {
    let Some(status) = app.git.repos.get(root).cloned() else {
        return;
    };
    if c.message.is_empty() {
        c.message = app.git.message.trim().to_string();
    }
    let prefs = app.git.prefs.clone();
    if prefs.ask_unsaved && !c.saved {
        let unsaved = unsaved(app, root, &status, &c);
        if !unsaved.is_empty() {
            app.git
                .ask_now(root, Dialog::Question(ask_unsaved(app, &unsaved, c)));
            return;
        }
    }
    let Some(hurdle) = c.hurdle(&status, &prefs) else {
        let steps = c.steps(&status, &prefs);
        app.git.committing = Some(c.message.clone());
        app.git.start(ctx, root, Job::Steps(TITLE, steps));
        return;
    };
    let again = |c: Commit| Then::new(move |app, ctx, root, _| go(app, ctx, root, c.clone()));
    let question = |text: String, choices| {
        Dialog::Question(Question {
            title: TITLE,
            text,
            warning: None,
            choices,
        })
    };
    let dialog = match hurdle {
        Hurdle::Conflicts => {
            app.notify(
                ctx,
                "Git: resolve the merge conflicts before you commit",
            );
            return;
        }
        Hurdle::NoChanges => {
            let c = Commit {
                empty: true,
                sure_empty: true,
                ..c
            };
            question(
                "There are no changes to commit.".into(),
                vec![("Create Empty Commit", false, again(c))],
            )
        }
        Hurdle::NoneStaged if !prefs.suggest_smart_commit => {
            app.notify(ctx, "Git: no changes are staged");
            return;
        }
        Hurdle::NoneStaged => {
            let all = Commit {
                scope: Scope::All,
                ..c
            };
            let always = all.clone();
            question(
                "There are no staged changes to commit.\n\nWould you like to stage all your changes and commit them directly?".into(),
                vec![
                    ("Yes", false, again(all)),
                    (
                        "Always",
                        false,
                        Then::new(move |app, ctx, root, _| {
                            app.git.prefs.smart_commit = true;
                            go(app, ctx, root, always.clone());
                        }),
                    ),
                    (
                        "Never",
                        false,
                        Then::new(|app, _, _, _| app.git.prefs.suggest_smart_commit = false),
                    ),
                ],
            )
        }
        Hurdle::Empty => {
            let c = Commit {
                sure_empty: true,
                ..c
            };
            let always = c.clone();
            question(
                "Are you sure you want to create an empty commit?".into(),
                vec![
                    ("Yes", false, again(c)),
                    (
                        "Yes, Don't Ask Again",
                        false,
                        Then::new(move |app, ctx, root, _| {
                            app.git.prefs.confirm_empty_commits = false;
                            go(app, ctx, root, always.clone());
                        }),
                    ),
                ],
            )
        }
        Hurdle::Branch => {
            let c = Commit {
                sure_branch: true,
                ..c
            };
            let elsewhere = c.clone();
            question(
                crate::said!(
                    "You are trying to commit to a protected branch: {}. How would you like to proceed?",
                    status.branch
                ),
                vec![
                    (
                        "Commit to a New Branch...",
                        false,
                        Then::new(move |app, _, root, _| new_branch(app, root, elsewhere.clone())),
                    ),
                    ("Commit Anyway", false, again(c)),
                ],
            )
        }
        Hurdle::NoVerify => question(
            "You are about to commit your changes without verification, this skips pre-commit hooks and can be undesirable.\n\nAre you sure to continue?".into(),
            vec![(
                "Yes",
                false,
                again(Commit {
                    sure_no_verify: true,
                    ..c
                }),
            )],
        ),
        Hurdle::NoMessage => {
            let amend = c.amend;
            let then = Then::new(move |app, ctx, root, text| {
                let c = Commit {
                    message: text.to_string(),
                    ..c.clone()
                };
                go(app, ctx, root, c);
            });
            if amend {
                app.git.ask_dialog(ctx, root, Ask::LastMessage(then));
                return;
            }
            Dialog::Input(Input {
                title: TITLE,
                label: "Please provide a commit message",
                hint: "Commit message",
                text: String::new(),
                lines: true,
                button: "Commit",
                check: Check::Some,
                then,
            })
        }
    };
    app.git.ask_now(root, dialog);
}

/// Asks for a new branch, and commits to it.
fn new_branch(app: &mut App, root: &Path, c: Commit) {
    let text = app.git.prefs.branch_prefix.clone();
    let then = Then::new(move |app, ctx, root, name| {
        let Some(status) = app.git.repos.get(root).cloned() else {
            return;
        };
        let mut c = c.clone();
        if c.message.is_empty() {
            app.notify(ctx, "Git: write the commit message first");
            return;
        }
        let mut steps = vec![Step::Git(vec!["switch".into(), "-c".into(), name.into()])];
        if c.scope == Scope::Auto && !status.files.iter().any(FileStatus::staged) {
            c.scope = Scope::All;
        }
        // (the new branch has no upstream)
        let status = Status {
            upstream: None,
            ..status
        };
        steps.extend(c.steps(&status, &app.git.prefs));
        app.git.committing = Some(c.message.clone());
        app.git.start(ctx, root, Job::Steps(TITLE, steps));
    });
    let input = Input {
        title: "Commit to a New Branch",
        label: "Please provide a new branch name",
        hint: "Branch name",
        text,
        lines: false,
        button: "Commit",
        check: Check::Name,
        then,
    };
    app.git.ask_now(root, Dialog::Input(input));
}

/// The open documents with changes that the commit would leave out.
fn unsaved(app: &App, root: &Path, s: &Status, c: &Commit) -> Vec<u64> {
    let staged = s.files.iter().any(FileStatus::staged);
    (app.tabs.iter())
        .filter(|t| t.doc.is_dirty())
        .filter(|t| {
            let rel = t.doc.path.as_deref().and_then(|p| super::relative(root, p));
            let Some(rel) = rel else { return false };
            // of a commit of the staged files, those alone count
            !(staged && c.scope != Scope::All)
                || s.files.iter().any(|f| f.staged() && f.path == rel)
        })
        .map(|t| t.id)
        .collect()
}

/// The open documents of the repository with changes that are not saved.
pub fn unsaved_tabs(app: &App, root: &Path) -> Vec<u64> {
    let all = Commit {
        scope: Scope::All,
        ..Commit::default()
    };
    unsaved(app, root, &Status::default(), &all)
}

/// Saves these tabs. Whether that went well.
pub fn save(app: &mut App, ids: &[u64]) -> bool {
    let mut all = true;
    for id in ids {
        if let Some(i) = app.tabs.iter().position(|t| t.id == *id) {
            all &= app.save_tab(i, false);
        }
    }
    all
}

fn ask_unsaved(app: &App, tabs: &[u64], c: Commit) -> Question {
    let name = |id: &u64| {
        let tab = app.tabs.iter().find(|t| t.id == *id);
        tab.map(|t| t.name()).unwrap_or_default()
    };
    let text = match tabs {
        [one] => crate::said!(
            "The following file has unsaved changes which won't be included in the commit if you proceed: {}.\n\nWould you like to save it before committing?",
            name(one)
        ),
        _ => crate::said!(
            "There are {} unsaved files.\n\nWould you like to save them before committing?",
            tabs.len()
        ),
    };
    let c = Commit { saved: true, ..c };
    let (ids, saved) = (tabs.to_vec(), c.clone());
    Question {
        title: TITLE,
        text,
        warning: None,
        choices: vec![
            (
                "Save All & Commit Changes",
                false,
                Then::new(move |app, ctx, root, _| {
                    let all = save(app, &ids);
                    let mut c = saved.clone();
                    // what was saved is staged with what was there of it
                    let staged = app
                        .git
                        .repos
                        .get(root)
                        .is_some_and(|s| s.files.iter().any(FileStatus::staged));
                    if !all {
                        app.notify(ctx, "Git: not every file could be saved");
                    } else if staged && c.scope != Scope::All {
                        let paths: Vec<String> = (app.tabs.iter())
                            .filter(|t| ids.contains(&t.id))
                            .filter_map(|t| super::relative(root, t.doc.path.as_deref()?))
                            .collect();
                        c.stage_first(app, ctx, root, paths);
                    } else {
                        c.wrote = true;
                        go(app, ctx, root, c);
                    }
                }),
            ),
            (
                "Commit Changes",
                false,
                Then::new(move |app, ctx, root, _| go(app, ctx, root, c.clone())),
            ),
        ],
    }
}

impl Commit {
    /// The commit with `paths` staged before it.
    fn stage_first(mut self, app: &mut App, ctx: &Context, root: &Path, paths: Vec<String>) {
        let Some(status) = app.git.repos.get(root).cloned() else {
            return;
        };
        self.scope = Scope::Staged;
        if self.hurdle(&status, &app.git.prefs).is_some() {
            // its questions come first, and the files are staged by then
            let add = Step::Paths(vec!["add".into()], paths);
            app.git.start(ctx, root, Job::Steps("Stage", vec![add]));
            go(app, ctx, root, self);
            return;
        }
        let mut steps = vec![Step::Paths(vec!["add".into()], paths)];
        steps.extend(self.steps(&status, &app.git.prefs));
        app.git.committing = Some(self.message.clone());
        app.git.start(ctx, root, Job::Steps(TITLE, steps));
    }
}

/// The commit was made: its message leaves the panel, and is remembered.
pub fn done(app: &mut App) {
    let Some(message) = app.git.committing.take() else {
        return;
    };
    if app.git.message.trim() == message {
        app.git.message.clear();
    }
    app.git.messages.retain(|m| *m != message);
    app.git.messages.push(message);
    if app.git.messages.len() > MESSAGES {
        app.git.messages.remove(0);
    }
    app.git.message_at = None;
}

/// The up and down arrows in the empty message, or at its ends: the
/// messages of the commits before.
pub fn recall(app: &mut App, older: bool) {
    let git = &mut app.git;
    let last = git.messages.len();
    let at = match (git.message_at, older) {
        (None, true) => last.checked_sub(1),
        (None, false) => return,
        (Some(i), true) => Some(i.saturating_sub(1)),
        (Some(i), false) if i + 1 < last => Some(i + 1),
        (Some(_), false) => {
            git.message_at = None;
            git.message = std::mem::take(&mut git.message_kept);
            return;
        }
    };
    let Some(at) = at else { return };
    if git.message_at.is_none() {
        git.message_kept = git.message.clone();
    }
    git.message_at = Some(at);
    git.message = git.messages[at].clone();
}

/// Undo Last Commit: its changes are staged again, and its message is back
/// in the panel.
pub fn take_back(app: &mut App, ctx: &Context, root: &Path) {
    let Some(status) = app.git.repos.get(root) else {
        return;
    };
    if status.oid == "(initial)" {
        app.notify(ctx, "Git: there is no commit to undo");
        return;
    }
    let commits = app.git.logs.get(root).map(|l| &l.commits);
    let merge = commits
        .and_then(|l| l.iter().find(|c| c.oid == status.oid))
        .is_some_and(|c| c.parents.len() > 1);
    let job = Job::Steps(TAKE_BACK, vec![Step::TakeBack]);
    if !merge {
        app.git.start(ctx, root, job);
        return;
    }
    let then = Then::new(move |app, ctx, root, _| app.git.start(ctx, root, job.clone()));
    let question = Question {
        title: TAKE_BACK,
        text: "The last commit was a merge commit. Are you sure you want to undo it?".into(),
        warning: None,
        choices: vec![(TAKE_BACK, false, then)],
    };
    app.git.ask_now(root, Dialog::Question(question));
}

/// What is wrong with the line of `message` that is too long: its number
/// (from 1), its length and how long it may be.
pub fn too_long(message: &str) -> Option<(usize, usize, usize)> {
    message.lines().enumerate().find_map(|(i, l)| {
        let (len, most) = (l.chars().count(), if i == 0 { 50 } else { 72 });
        (len > most).then_some((i + 1, len, most))
    })
}

#[cfg(test)]
mod tests {
    use super::super::parse_status;
    use super::super::prefs::Prefs;
    use super::*;

    fn status(files: &str) -> Status {
        parse_status(&format!("# branch.oid abc\0# branch.head main\0{files}"))
    }
    const STAGED: &str = "1 M. N... 100644 100644 100644 a b f.txt\0";
    const CHANGED: &str = "1 .M N... 100644 100644 100644 a b f.txt\0";

    fn commit(scope: Scope) -> Commit {
        Commit {
            scope,
            message: "m".into(),
            ..Commit::default()
        }
    }

    #[test]
    fn what_is_asked() {
        let mut p = Prefs::default();
        let c = commit(Scope::Auto);
        assert_eq!(c.hurdle(&status(STAGED), &p), None);
        assert_eq!(c.hurdle(&status(CHANGED), &p), Some(Hurdle::NoneStaged));
        assert_eq!(c.hurdle(&status(""), &p), Some(Hurdle::NoChanges));
        let staged = commit(Scope::Staged);
        assert_eq!(staged.hurdle(&status(CHANGED), &p), Some(Hurdle::NoChanges));
        assert_eq!(commit(Scope::All).hurdle(&status(CHANGED), &p), None);
        let amend = Commit {
            amend: true,
            message: String::new(),
            ..Commit::default()
        };
        assert_eq!(amend.hurdle(&status(""), &p), Some(Hurdle::NoMessage));
        p.smart_commit = true;
        p.protected_branches = "main".into();
        assert_eq!(c.hurdle(&status(CHANGED), &p), Some(Hurdle::Branch));
        let conflict = "u UU N... 100644 100644 100644 100644 a b c f.txt\0";
        assert_eq!(c.hurdle(&status(conflict), &p), Some(Hurdle::Conflicts));
    }

    #[test]
    fn what_runs() {
        let mut p = Prefs::default();
        let add = |w: &str| Step::Git(["add", w, "--", ":/"].map(String::from).to_vec());
        let run = |flags: &[&str]| {
            let mut args = vec!["commit".to_string(), "--file=-".into()];
            args.extend(flags.iter().map(|f| f.to_string()));
            Step::Input(args, "m".into())
        };
        let c = commit(Scope::Auto);
        assert_eq!(c.steps(&status(STAGED), &p), [run(&[])]);
        p.smart_commit = true;
        p.smart_commit_new_files = false;
        assert_eq!(c.steps(&status(CHANGED), &p), [add("-u"), run(&[])]);
        // what is staged is committed alone, whatever the setting
        assert_eq!(c.steps(&status(STAGED), &p), [run(&[])]);
        let c = Commit {
            amend: true,
            sign_off: true,
            after: Some(After::Sync),
            ..c
        };
        let push = Step::Push { tags: false };
        let steps = c.steps(&status(STAGED), &p);
        assert_eq!(steps, [run(&["--amend", "--signoff"]), push]);
    }

    #[test]
    fn long_lines() {
        assert_eq!(too_long("short\n\nalso short"), None);
        assert_eq!(too_long(&"x".repeat(51)), Some((1, 51, 50)));
        let second = format!("ok\n{}", "x".repeat(73));
        assert_eq!(too_long(&second), Some((2, 73, 72)));
    }
}
