//! Undo of the last git action. Each action the editor takes that moves a
//! branch or HEAD, or adds or removes a tag, stash or worktree, is noted
//! with where things were before, and can be taken back one by one.
//!
//! Undoing never overwrites uncommitted changes: branches are moved with
//! `git reset --keep`, which refuses instead. It also refuses when the
//! repository was changed since, by another program for example.

/// Where HEAD is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Point {
    /// The branch checked out; None: detached.
    pub branch: Option<String>,
    /// None: no commit yet.
    pub oid: Option<String>,
}

impl Point {
    pub fn short(&self) -> &str {
        let oid = self.oid.as_deref().unwrap_or("nothing");
        &oid[..oid.len().min(8)]
    }

    fn name(&self) -> &str {
        self.branch.as_deref().unwrap_or("HEAD")
    }
}

/// How an action is taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// A commit, or a soft reset: the changes stay, staged.
    Soft,
    /// A mixed reset: the files stay as they are.
    Mixed,
    /// The branch moved, and the files with it.
    Keep,
    /// A hard reset; the uncommitted changes it discarded are in a stash
    /// commit of their own.
    Hard {
        backup: Option<String>,
    },
    /// Another branch or commit was checked out.
    Switch,
    BranchCreated {
        name: String,
        at: String,
    },
    /// A branch was deleted.
    BranchDeleted {
        name: String,
        at: String,
    },
    TagCreated {
        name: String,
        object: String,
    },
    TagDeleted {
        name: String,
        object: String,
    },
    StashPushed {
        oid: String,
    },
    StashDropped {
        oid: String,
        message: String,
    },
    /// A worktree was added, perhaps with a new branch (its commit).
    WorktreeAdded {
        path: String,
        branch: Option<(String, String)>,
    },
    WorktreeRemoved {
        path: String,
        branch: Option<String>,
        oid: String,
    },
}

impl How {
    /// Whether undoing it depends on HEAD being where the action left it.
    fn moves_head(&self) -> bool {
        matches!(
            self,
            How::Soft | How::Mixed | How::Keep | How::Hard { .. } | How::Switch
        )
    }
}

/// An action that can be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// "Rebase", "Cherry-pick".
    pub title: String,
    pub before: Point,
    pub after: Point,
    pub how: How,
}

impl Entry {
    /// What undoing it does.
    pub fn describe(&self) -> String {
        let (branch, from, to) = (self.after.name(), self.after.short(), self.before.short());
        match &self.how {
            How::Soft if self.before.oid.is_none() => {
                "Takes back the first commit. Its changes stay, staged.".into()
            }
            How::Soft => format!(
                "Moves {branch} back from {from} to {to}. The files stay as they are, and the difference is staged."
            ),
            How::Mixed => format!(
                "Moves {branch} back from {from} to {to}. The files stay as they are."
            ),
            How::Keep => format!(
                "Moves {branch} back from {from} to {to}, and the files with it. Uncommitted changes are kept."
            ),
            How::Hard { backup } => format!(
                "Moves {branch} back from {from} to {to}{}",
                if backup.is_some() {
                    ", and brings back the uncommitted changes the reset discarded."
                } else {
                    "."
                }
            ),
            How::Switch => match &self.before.branch {
                Some(b) => format!("Switches back to {b}."),
                None => format!("Goes back to commit {to}, with no branch."),
            },
            How::BranchCreated { name, .. } => {
                format!("Deletes the new branch {name}, if nothing was committed to it since.")
            }
            How::BranchDeleted { name, .. } => format!("Puts the branch {name} back."),
            How::TagCreated { name, .. } => {
                format!("Deletes the tag {name} here. If it was pushed, the remote keeps it.")
            }
            How::TagDeleted { name, .. } => format!("Puts the tag {name} back."),
            How::StashPushed { .. } => "Brings the stashed changes back.".into(),
            How::StashDropped { message, .. } => format!("Puts the stash \"{message}\" back."),
            How::WorktreeAdded { path, .. } => {
                format!("Removes the worktree {path}. Git refuses if there are changes in it.")
            }
            How::WorktreeRemoved { path, .. } => format!("Adds the worktree {path} again."),
        }
    }

    /// Why it cannot be undone now, with HEAD at commit `oid`.
    pub fn blocked(&self, branch: &str, oid: &str) -> Option<String> {
        if !self.how.moves_head() {
            return None;
        }
        let same = self.after.oid.as_deref() == Some(oid)
            && self.after.branch.as_deref().unwrap_or("(detached)") == branch;
        (!same).then(|| {
            format!(
                "The repository has changed since: {} was at {} after this action. Use Reset in the History to go to another commit.",
                self.after.name(),
                self.after.short(),
            )
        })
    }
}

/// The actions of a repository that can be undone.
#[derive(Debug, Clone, Default)]
pub struct Journal {
    pub entries: Vec<Entry>,
    /// An action stopped halfway, for conflicts: noted once it is finished.
    pub pending: Option<Entry>,
}

/// How many actions can be undone.
const LIMIT: usize = 50;

/// What a finished command means for the [`Journal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    None,
    /// An action to undo later.
    Push(Entry),
    /// An action that stopped halfway.
    Begin(Entry),
    /// Nothing is under way any more.
    End,
    /// The last action was undone.
    Undone,
}

impl Journal {
    pub fn take(&mut self, note: Note) {
        match note {
            Note::None => {}
            Note::Push(e) => {
                self.pending = None;
                self.entries.push(e);
                if self.entries.len() > LIMIT {
                    self.entries.remove(0);
                }
            }
            Note::Begin(e) => self.pending = Some(e),
            Note::End => self.pending = None,
            Note::Undone => {
                self.entries.pop();
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use run::{perform, point, tracked};

#[cfg(not(target_arch = "wasm32"))]
mod run {
    use super::super::{git, operation};
    use super::*;
    use std::path::Path;

    /// Where HEAD is now.
    pub fn point(root: &Path) -> Point {
        if let Ok(out) = git(root, &["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"]) {
            let mut lines = out.lines().map(str::trim);
            let oid = lines.next().map(String::from);
            let branch = lines
                .next()
                .and_then(|r| r.strip_prefix("refs/heads/"))
                .map(String::from);
            return Point { branch, oid };
        }
        Point {
            branch: git(root, &["symbolic-ref", "--short", "HEAD"])
                .ok()
                .map(|b| b.trim().to_string()),
            oid: None,
        }
    }

    fn oid_of(root: &Path, rev: &str) -> Option<String> {
        git(root, &["rev-parse", "--verify", "--quiet", rev])
            .ok()
            .map(|o| o.trim().to_string())
            .filter(|o| !o.is_empty())
    }

    /// How the git command `args` would be undone; None: it is not noted.
    fn how_of(root: &Path, args: &[String]) -> Option<How> {
        let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
        match arg(0) {
            "commit" => Some(How::Soft),
            "cherry-pick" | "revert" | "rebase" | "merge" | "pull" => Some(How::Keep),
            "switch" if arg(1) == "-c" => Some(How::BranchCreated {
                name: arg(2).to_string(),
                at: oid_of(root, "HEAD")?,
            }),
            "switch" => Some(How::Switch),
            "stash" if arg(1) == "push" => Some(How::StashPushed { oid: String::new() }),
            "stash" if arg(1) == "drop" => Some(How::StashDropped {
                oid: oid_of(root, arg(2))?,
                message: git(root, &["log", "-1", "--no-color", "--format=%s", arg(2)])
                    .ok()?
                    .trim()
                    .to_string(),
            }),
            _ => None,
        }
    }

    /// Runs `job` (the git command `args`, or anything that is undone as
    /// `how`) and notes how to undo it. `pending` is the action that was
    /// under way before.
    pub fn tracked(
        root: &Path,
        title: &str,
        args: &[String],
        how: Option<How>,
        pending: Option<Entry>,
        job: impl FnOnce() -> Result<String, String>,
    ) -> (Result<String, String>, Note) {
        let Some(mut how) = how.or_else(|| how_of(root, args)) else {
            return (job(), Note::None);
        };
        let under_way = operation(root);
        let before = point(root);
        let stash = matches!(how, How::StashPushed { .. }).then(|| oid_of(root, "refs/stash"));
        let result = job();
        let after = point(root);
        let still = operation(root);
        if under_way.is_some() {
            // it went on with something begun earlier
            if still.is_some() {
                return (result, Note::None);
            }
            let aborted = args.iter().any(|a| a == "--abort");
            let entry = pending.or_else(|| {
                // a merge begun in a terminal starts where HEAD is
                (under_way == Some("merge")).then(|| Entry {
                    title: crate::native_lang::ui("Merge").into_owned(),
                    before,
                    after: Point::default(),
                    how: How::Keep,
                })
            });
            let note = match entry {
                Some(e) if !aborted && e.before != after => Note::Push(Entry { after, ..e }),
                _ => Note::End,
            };
            return (result, note);
        }
        let entry = |how| Entry {
            title: title.to_string(),
            before: before.clone(),
            after: after.clone(),
            how,
        };
        if still.is_some() {
            return (result, Note::Begin(entry(How::Keep)));
        }
        if let Some(old) = stash {
            let new = oid_of(root, "refs/stash");
            return match new {
                Some(oid) if Some(&oid) != old.as_ref() => {
                    how = How::StashPushed { oid };
                    let note = Note::Push(entry(how));
                    (result, note)
                }
                _ => (result, Note::End),
            };
        }
        let done = if how.moves_head() {
            // before the first commit there is nowhere to go back to
            before != after && (before.oid.is_some() || how == How::Soft)
        } else {
            result.is_ok()
        };
        // a hard reset to the same commit discards changes all the same
        let done = done || (result.is_ok() && matches!(how, How::Hard { backup: Some(_) }));
        let note = if done {
            Note::Push(entry(how))
        } else {
            Note::End
        };
        (result, note)
    }

    /// Deletes branch `name` if it is still at commit `at`.
    fn delete_branch(root: &Path, name: &str, at: &str) -> Result<String, String> {
        if oid_of(root, &format!("refs/heads/{name}")).as_deref() != Some(at) {
            return Err(format!(
                "The branch {name} has commits made since, so it was kept."
            ));
        }
        git(root, &["branch", "-D", name])
    }

    fn switch_back(root: &Path, to: &Point) -> Result<String, String> {
        match (&to.branch, &to.oid) {
            (Some(b), _) => git(root, &["switch", b]),
            (None, Some(oid)) => git(root, &["switch", "--detach", oid]),
            _ => Err("There was no commit before.".into()),
        }
    }

    /// Undoes `e`.
    pub fn perform(root: &Path, e: &Entry) -> Result<String, String> {
        if let Some(op) = operation(root) {
            return Err(format!("A {op} is in progress: finish or abort it first."));
        }
        let now = point(root);
        if let Some(why) = e.blocked(
            now.branch.as_deref().unwrap_or("(detached)"),
            now.oid.as_deref().unwrap_or(""),
        ) {
            return Err(why);
        }
        let to = e.before.oid.as_deref();
        match &e.how {
            How::Soft => match to {
                Some(oid) => git(root, &["reset", "--soft", oid]),
                None => git(root, &["update-ref", "-d", "HEAD"]),
            },
            How::Mixed => git(root, &["reset", "--quiet", "--mixed", to.unwrap_or("HEAD")]),
            How::Keep => git(root, &["reset", "--keep", to.unwrap_or("HEAD")]),
            How::Hard { backup } => {
                git(root, &["reset", "--keep", to.unwrap_or("HEAD")])?;
                match backup {
                    Some(b) => git(root, &["stash", "apply", "--index", b]).map_err(|err| {
                        format!("The branch is back, but not the uncommitted changes. They are in the stash commit {b}.\n{err}")
                    }),
                    None => Ok(String::new()),
                }
            }
            How::Switch => switch_back(root, &e.before),
            How::BranchCreated { name, at } => {
                if now.branch.as_deref() == Some(name) {
                    if now.oid.as_deref() != Some(at) {
                        return Err(format!(
                            "The branch {name} has commits made since, so it was kept."
                        ));
                    }
                    switch_back(root, &e.before)?;
                }
                delete_branch(root, name, at)
            }
            How::BranchDeleted { name, at } => git(root, &["branch", "--no-track", name, at]),
            How::TagCreated { name, object } => git(
                root,
                &["update-ref", "-d", &format!("refs/tags/{name}"), object],
            ),
            How::TagDeleted { name, object } => {
                // the empty old value: only if there is no such tag now
                git(
                    root,
                    &["update-ref", &format!("refs/tags/{name}"), object, ""],
                )
            }
            How::StashPushed { oid } => {
                if oid_of(root, "refs/stash").as_ref() != Some(oid) {
                    return Err(
                        "The stash is not the latest one any more. Pop it in Stashes.".into(),
                    );
                }
                git(root, &["stash", "pop", "--index"])
            }
            How::StashDropped { oid, message } => {
                git(root, &["stash", "store", "-m", message, oid])
            }
            How::WorktreeAdded { path, branch } => {
                let out = git(root, &["worktree", "remove", path])?;
                match branch {
                    Some((name, at)) => delete_branch(root, name, at),
                    None => Ok(out),
                }
            }
            How::WorktreeRemoved { path, branch, oid } => match branch {
                Some(b) => git(root, &["worktree", "add", path, b]),
                None => git(root, &["worktree", "add", "--detach", path, oid]),
            },
        }
    }
}
