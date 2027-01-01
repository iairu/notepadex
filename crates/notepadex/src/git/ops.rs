//! The git actions that change history, refs and worktrees: what each
//! dialog has to know before it asks, and carrying them out.

use super::rebase::Plan;
use super::undo::Entry;

/// The title of the job that clones a repository.
pub const CLONE: &str = "Clone";

/// How `git reset` treats the changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResetMode {
    Soft,
    #[default]
    Mixed,
    Hard,
}

impl ResetMode {
    pub const ALL: [(ResetMode, &'static str, &'static str); 3] = [
        (
            ResetMode::Soft,
            "Soft",
            "Move the branch only. The changes of the commits left behind stay, staged.",
        ),
        (
            ResetMode::Mixed,
            "Mixed",
            "Move the branch. The files stay as they are, and nothing is staged.",
        ),
        (
            ResetMode::Hard,
            "Hard",
            "Move the branch and set the files to that commit. Uncommitted changes are discarded.",
        ),
    ];

    pub fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }
}

/// The Reset dialog.
#[derive(Debug, Clone, Default)]
pub struct Reset {
    pub oid: String,
    /// "1a2b3c4d Fix it".
    pub label: String,
    pub branch: String,
    pub mode: ResetMode,
    /// Commits of the branch that it no longer has afterwards.
    pub leaves: usize,
    /// Some of those are on no other branch, tag or remote.
    pub only_here: usize,
    /// Tracked files with uncommitted changes.
    pub changed: usize,
}

/// The New Tag dialog.
#[derive(Debug, Clone, Default)]
pub struct NewTag {
    pub oid: String,
    pub label: String,
    pub name: String,
    pub message: String,
}

/// The New Branch dialog of a commit.
#[derive(Debug, Clone, Default)]
pub struct NewBranch {
    pub oid: String,
    pub label: String,
    pub name: String,
    pub switch: bool,
}

/// What a new worktree checks out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Checkout {
    #[default]
    NewBranch,
    Branch,
    Detached,
}

/// The New Worktree dialog.
#[derive(Debug, Clone, Default)]
pub struct NewWorktree {
    /// The commit it starts from ("HEAD" or an id).
    pub oid: String,
    pub label: String,
    pub checkout: Checkout,
    /// The new branch's name.
    pub name: String,
    /// The local branches no worktree has checked out, and the one picked.
    pub branches: Vec<String>,
    pub branch: String,
    /// The folder, relative to the repository; None: named after the
    /// branch until the user types one.
    pub folder: Option<String>,
    pub open: bool,
}

impl NewWorktree {
    /// The folder it goes to.
    pub fn folder(&self, repo: &str) -> String {
        self.folder.clone().unwrap_or_else(|| {
            let after = match self.checkout {
                Checkout::NewBranch => self.name.trim(),
                Checkout::Branch => self.branch.as_str(),
                Checkout::Detached => &self.oid[..self.oid.len().min(8)],
            };
            super::refs::folder_for(repo, after)
        })
    }

    pub fn args(&self, repo: &str) -> Vec<String> {
        let folder = self.folder(repo);
        let mut args: Vec<String> = vec!["worktree".into(), "add".into()];
        match self.checkout {
            Checkout::NewBranch => args.extend([
                "-b".into(),
                self.name.trim().into(),
                folder,
                self.oid.clone(),
            ]),
            Checkout::Branch => args.extend([folder, self.branch.clone()]),
            Checkout::Detached => args.extend(["--detach".into(), folder, self.oid.clone()]),
        }
        args
    }

    /// Whether it can be created.
    pub fn ready(&self, repo: &str) -> bool {
        !self.folder(repo).trim().is_empty()
            && !self.folder(repo).starts_with('-')
            && match self.checkout {
                Checkout::NewBranch => super::branches::valid_name(self.name.trim()),
                Checkout::Branch => !self.branch.is_empty(),
                Checkout::Detached => true,
            }
    }
}

/// A question before an action that can lose work.
#[derive(Debug, Clone)]
pub struct Confirm {
    pub title: String,
    pub text: String,
    /// What is lost, in red.
    pub warning: Option<String>,
    /// The button that goes ahead.
    pub button: &'static str,
    pub job: Job,
}

/// The dialog open over a repository.
#[derive(Debug, Clone)]
pub enum Dialog {
    Rebase(Plan),
    Reset(Reset),
    Tag(NewTag),
    Branch(NewBranch),
    Worktree(NewWorktree),
    Confirm(Confirm),
    Undo,
    Question(super::choose::Question),
    Pick(super::choose::Pick),
    Input(super::choose::Input),
    /// Git Settings...
    Settings,
    Clone(NewClone),
}

/// The Clone dialog.
#[derive(Debug, Clone, Default)]
pub struct NewClone {
    pub url: String,
    /// The folder that the repository's own is made in.
    pub into: String,
    pub recursive: bool,
}

impl NewClone {
    /// The folder's name: the last part of the address.
    pub fn name(&self) -> String {
        let url = self.url.trim().trim_end_matches(['/', '\\']);
        let url = url.strip_suffix(".git").unwrap_or(url);
        let last = url.rsplit(['/', '\\', ':']).next().unwrap_or("");
        last.to_string()
    }

    pub fn ready(&self) -> bool {
        let name = self.name();
        let url = self.url.trim();
        !self.into.trim().is_empty()
            && !name.is_empty()
            && !matches!(name.as_str(), "." | "..")
            && !url.starts_with('-')
            // a program to run in place of an address
            && !url.contains("::")
    }
}

/// The commits an interactive rebase starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum From {
    /// This commit and those after it.
    Here(String),
    /// The branch's own commits, put on this one.
    Onto(String),
    /// The commits not pushed yet, or the last ones.
    Local,
}

/// A dialog to open once what it shows is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Rebase(From),
    /// Reset to a commit.
    Reset(String),
    /// A new tag at a commit.
    Tag(String),
    /// A new worktree from a commit.
    Worktree(String),
    /// Remove a worktree: its path.
    RemoveWorktree(String),
    ForcePush,
    /// A list to pick from, and what it says when it is empty.
    List {
        title: &'static str,
        hint: &'static str,
        source: super::choose::Source,
        by_name: bool,
        empty: &'static str,
        then: super::choose::Then,
    },
    /// The message of the last commit, to be changed.
    LastMessage(super::choose::Then),
}

/// A part of a [`Job::Steps`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Git(Vec<String>),
    /// With a text on its input.
    Input(Vec<String>, String),
    /// About these files, however many there are.
    Paths(Vec<String>, Vec<String>),
    /// Takes new files away: to the trash, or for good.
    Remove(Vec<String>, bool),
    /// Adds files to `.gitignore`.
    Ignore(Vec<String>),
    Pull {
        rebase: bool,
        autostash: bool,
    },
    /// Pushes the branch, and publishes it if it has no upstream.
    Push {
        tags: bool,
    },
    /// Switches to a branch, a remote one's own branch, or a tag.
    Checkout {
        to: String,
        detached: bool,
    },
    /// Takes the last commit back. What it says is the commit's message.
    TakeBack,
}

/// An action to carry out.
#[derive(Debug, Clone)]
pub enum Job {
    /// A plain git command.
    Run(&'static str, Vec<String>),
    Rebase(Box<Plan>),
    Reset(String, ResetMode),
    Tag(NewTag),
    DeleteTag(String),
    PushTag(String),
    Branch(NewBranch),
    AddWorktree(Vec<String>, bool),
    RemoveWorktree {
        path: String,
        force: bool,
    },
    Undo(Box<Entry>),
    /// One after the other. The first one that fails is the last.
    Steps(&'static str, Vec<Step>),
    DeleteBranch {
        name: String,
        force: bool,
    },
    Clone(NewClone),
}

impl Job {
    pub fn title(&self) -> String {
        match self {
            Job::Run(t, _) => (*t).into(),
            Job::Rebase(_) => crate::native_lang::ui("Rebase").into_owned(),
            Job::Reset(..) => crate::native_lang::ui("Reset").into_owned(),
            Job::Tag(t) => crate::said!("Create tag {}", t.name.trim()),
            Job::DeleteTag(n) => crate::said!("Delete tag {n}"),
            Job::PushTag(n) => crate::said!("Push tag {n}"),
            Job::Branch(b) => crate::said!("Create branch {}", b.name.trim()),
            Job::AddWorktree(..) => crate::native_lang::ui("Add worktree").into_owned(),
            Job::RemoveWorktree { .. } => crate::native_lang::ui("Remove worktree").into_owned(),
            Job::Undo(e) => crate::said!("Undo {}", e.title.to_lowercase()),
            Job::Steps(t, _) => (*t).into(),
            Job::DeleteBranch { name, .. } => crate::said!("Delete branch {name}"),
            Job::Clone(_) => CLONE.into(),
        }
    }
}

/// `git cherry-pick` or `git revert` of commits, in the order given.
pub fn replay_args(command: &str, oids: &[&str], merge: bool) -> Vec<String> {
    let mut args = vec![command.to_string()];
    if command == "revert" {
        args.push("--no-edit".into());
    }
    if merge {
        // against the branch the merge was made on
        args.extend(["-m".into(), "1".into()]);
    }
    args.extend(oids.iter().map(|o| o.to_string()));
    args
}

#[cfg(not(target_arch = "wasm32"))]
pub use run::{ask, carry_out, tags, worktrees};

#[cfg(not(target_arch = "wasm32"))]
mod run {
    use super::super::undo::{self, How, Note};
    use super::super::{branches, choose, git, git_input, operation, permalink, rebase, refs};
    use super::*;
    use std::path::{Path, PathBuf};

    /// The most commits an interactive rebase shows.
    const MOST: usize = 500;

    fn count(root: &Path, args: &[&str]) -> usize {
        let mut all = vec!["rev-list", "--count"];
        all.extend(args);
        git(root, &all)
            .ok()
            .and_then(|o| o.trim().parse().ok())
            .unwrap_or(0)
    }

    /// Tracked files with uncommitted changes.
    fn changed(root: &Path) -> usize {
        git(root, &["status", "--porcelain", "-uno"])
            .map(|o| o.lines().count())
            .unwrap_or(0)
    }

    /// "1a2b3c4d Fix it".
    fn label(root: &Path, oid: &str) -> String {
        let subject = git(root, &["log", "-1", "--no-color", "--format=%s", oid])
            .unwrap_or_default()
            .trim()
            .to_string();
        format!("{} {subject}", &oid[..oid.len().min(8)])
    }

    fn resolve(root: &Path, rev: &str) -> Result<String, String> {
        git(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{rev}^{{commit}}"),
            ],
        )
        .map(|o| o.trim().to_string())
        .map_err(|_| format!("There is no commit {rev}"))
    }

    fn idle(root: &Path) -> Result<(), String> {
        match operation(root) {
            Some(op) => Err(format!("A {op} is in progress: finish or abort it first")),
            None => Ok(()),
        }
    }

    pub fn tags(root: &Path) -> Vec<refs::Tag> {
        git(
            root,
            &[
                "for-each-ref",
                "--sort=-creatordate",
                refs::TAG_FORMAT,
                "refs/tags",
            ],
        )
        .map(|o| refs::parse_tags(&o))
        .unwrap_or_default()
    }

    pub fn worktrees(root: &Path) -> Vec<refs::Worktree> {
        let mut list = git(root, &["worktree", "list", "--porcelain"])
            .map(|o| refs::parse_worktrees(&o))
            .unwrap_or_default();
        for w in &mut list {
            w.local = match nex_core::wsl::locate(root) {
                Some((distro, _)) => distro.windows_path(&w.path),
                None => match nex_core::ssh::locate(root) {
                    Some((server, _)) => nex_core::ssh::local_of(&server, &w.path),
                    None => nex_core::fs::canonicalize(Path::new(&w.path))
                        .unwrap_or_else(|_| PathBuf::from(&w.path)),
                },
            };
        }
        list
    }

    /// The plan of an interactive rebase, every commit picked.
    fn plan(root: &Path, from: &From) -> Result<Plan, String> {
        idle(root)?;
        let head = resolve(root, "HEAD").map_err(|_| "There are no commits yet".to_string())?;
        let upstream = match from {
            From::Here(oid) => {
                git(root, &["merge-base", "--is-ancestor", oid, "HEAD"])
                    .map_err(|_| "The commit is not on the current branch".to_string())?;
                resolve(root, &format!("{oid}^")).ok()
            }
            From::Onto(oid) => Some(resolve(root, oid)?),
            From::Local => match resolve(root, "@{upstream}") {
                Ok(u) if count(root, &[&format!("{u}..HEAD")]) > 0 => {
                    // where the branch left it, not onto what is new there
                    let base = git(root, &["merge-base", &u, "HEAD"])?;
                    Some(base.trim().to_string())
                }
                _ => resolve(root, "HEAD~10").ok(),
            },
        };
        let range = match &upstream {
            Some(u) => format!("{u}..HEAD"),
            None => "HEAD".into(),
        };
        let total = count(root, &["--no-merges", &range]);
        if total == 0 {
            return Err("There are no commits to rebase".into());
        }
        if total > MOST {
            return Err(format!(
                "{total} commits are too many for an interactive rebase (at most {MOST})"
            ));
        }
        let out = git(
            root,
            &[
                "-c",
                "log.showSignature=false",
                "log",
                "--reverse",
                "--topo-order",
                "--no-merges",
                "--no-color",
                rebase::FORMAT,
                &range,
            ],
        )?;
        let changed = changed(root);
        Ok(Plan {
            onto: match &upstream {
                Some(u) => label(root, u),
                None => "the start of the history".into(),
            },
            branch: undo::point(root)
                .branch
                .unwrap_or_else(|| "(detached)".into()),
            items: rebase::parse(&out),
            merges: count(root, &["--merges", &range]),
            // fewer commits without those the remotes have
            pushed: count(root, &["--no-merges", &range, "--not", "--remotes"]) < total,
            changed,
            autostash: changed > 0,
            selected: 0,
            upstream,
            head,
        })
    }

    /// Finds out what a dialog shows.
    pub fn ask(root: &Path, what: &Ask) -> Result<Dialog, String> {
        match what {
            Ask::Rebase(from) => plan(root, from).map(Dialog::Rebase),
            Ask::Reset(rev) => {
                idle(root)?;
                let oid = resolve(root, rev)?;
                let away = format!("{oid}..HEAD");
                let point = undo::point(root);
                // the commits nothing else leads to
                let mut only = vec![away.as_str(), "--not"];
                let exclude;
                if let Some(b) = &point.branch {
                    exclude = format!("--exclude={b}");
                    only.push(&exclude);
                }
                only.extend(["--branches", "--tags", "--remotes"]);
                Ok(Dialog::Reset(Reset {
                    label: label(root, &oid),
                    leaves: count(root, &[&away]),
                    only_here: count(root, &only),
                    changed: changed(root),
                    branch: point.branch.unwrap_or_else(|| "HEAD".into()),
                    mode: ResetMode::default(),
                    oid,
                }))
            }
            Ask::Tag(rev) => {
                let oid = resolve(root, rev)?;
                Ok(Dialog::Tag(NewTag {
                    label: label(root, &oid),
                    oid,
                    ..NewTag::default()
                }))
            }
            Ask::Worktree(rev) => {
                let oid = resolve(root, rev)?;
                let used: Vec<String> = worktrees(root)
                    .into_iter()
                    .filter_map(|w| w.branch)
                    .collect();
                let list = git(
                    root,
                    &[
                        "for-each-ref",
                        "--sort=-committerdate",
                        branches::FORMAT,
                        "refs/heads",
                    ],
                )
                .map(|o| branches::parse(&o))
                .unwrap_or_default();
                let branches: Vec<String> = list
                    .into_iter()
                    .map(|b| b.name)
                    .filter(|b| !used.contains(b))
                    .collect();
                Ok(Dialog::Worktree(NewWorktree {
                    label: label(root, &oid),
                    branch: branches.first().cloned().unwrap_or_default(),
                    branches,
                    oid,
                    open: true,
                    ..NewWorktree::default()
                }))
            }
            Ask::RemoveWorktree(path) => {
                let tree = worktrees(root)
                    .into_iter()
                    .find(|w| w.path == *path)
                    .ok_or_else(|| format!("There is no worktree {path}"))?;
                // every file there that is in no commit
                let files = if tree.prunable {
                    0
                } else {
                    git(&tree.local, &["status", "--porcelain", "-uall"])?
                        .lines()
                        .count()
                };
                let stopped = if tree.prunable {
                    None
                } else {
                    operation(&tree.local)
                };
                let mut warning = Vec::new();
                if files > 0 {
                    warning.push(format!(
                        "{} with uncommitted changes will be deleted for good. This cannot be undone.",
                        files_text(files)
                    ));
                }
                if let Some(op) = stopped {
                    warning.push(format!("A {op} is in progress there and will be lost."));
                }
                let force = !warning.is_empty();
                Ok(Dialog::Confirm(Confirm {
                    title: crate::native_lang::ui("Remove Worktree").into_owned(),
                    text: format!(
                        "Remove the worktree and delete its folder?\n\n{path}\n\n{}",
                        match &tree.branch {
                            Some(b) => format!("The branch {b} and its commits stay."),
                            None => "It has no branch: commits made in it that no branch has are only in git's reflog.".into(),
                        }
                    ),
                    warning: force.then(|| warning.join("\n")),
                    button: if force {
                        "Delete Changes and Remove"
                    } else {
                        "Remove"
                    },
                    job: Job::RemoveWorktree {
                        path: path.clone(),
                        force,
                    },
                }))
            }
            Ask::List {
                title,
                hint,
                source,
                by_name,
                empty,
                then,
            } => {
                let items = choose::load(root, *source, *by_name)?;
                if items.is_empty() {
                    return Err(crate::native_lang::ui(empty).into_owned());
                }
                Ok(Dialog::Pick(choose::Pick {
                    title,
                    hint,
                    items,
                    filter: String::new(),
                    at: 0,
                    then: then.clone(),
                    skip: *source == choose::Source::Remote,
                }))
            }
            Ask::LastMessage(then) => {
                let last = ["log", "-1", "--no-color", "--format=%B"];
                Ok(Dialog::Input(choose::Input {
                    title: "Commit (Amend)",
                    label: "The message of the commit:",
                    hint: "Commit message",
                    text: git(root, &last)?.trim().to_string(),
                    lines: true,
                    button: "Commit",
                    check: choose::Check::Some,
                    then: then.clone(),
                }))
            }
            Ask::ForcePush => {
                idle(root)?;
                let branch = undo::point(root).branch.ok_or("No branch is checked out")?;
                let upstream = git(
                    root,
                    &[
                        "rev-parse",
                        "--abbrev-ref",
                        "--symbolic-full-name",
                        "@{upstream}",
                    ],
                )
                .map(|u| u.trim().to_string())
                .map_err(|_| format!("{branch} has no upstream branch to push to"))?;
                let gone = count(root, &["HEAD..@{upstream}"]);
                Ok(Dialog::Confirm(Confirm {
                    title: crate::native_lang::ui("Force Push").into_owned(),
                    text: format!(
                        "Make {upstream} the same as {branch} here?\n\nGit refuses if someone else pushed commits you have not fetched."
                    ),
                    warning: (gone > 0).then(|| {
                        format!(
                            "{gone} commit{} on {upstream} that {branch} does not have will be removed from it, for everyone who uses it.",
                            if gone == 1 { "" } else { "s" }
                        )
                    }),
                    button: "Force Push",
                    job: Job::Run(
                        "Force push",
                        vec![
                            "push".into(),
                            "--force-with-lease".into(),
                            "--force-if-includes".into(),
                        ],
                    ),
                }))
            }
        }
    }

    fn files_text(n: usize) -> String {
        crate::said!("{n} file{}", if n == 1 { "" } else { "s" })
    }

    fn blob(root: &Path, text: &str) -> Result<String, String> {
        git_input(
            root,
            &["hash-object", "-w", "--stdin"],
            Some(text.as_bytes()),
        )
        .map(|o| o.trim().to_string())
    }

    fn rebase_now(root: &Path, plan: &Plan) -> Result<String, String> {
        idle(root)?;
        if let Some(p) = plan.problem() {
            return Err(p);
        }
        if resolve(root, "HEAD")? != plan.head {
            return Err(
                "The branch changed while the rebase was being prepared. Start it again.".into(),
            );
        }
        let mut blobs = Vec::new();
        for (i, message) in plan.messages() {
            blobs.push((i, blob(root, &format!("{}\n", message.trim_end()))?));
        }
        let todo = blob(root, &plan.todo(&blobs))?;
        let args = rebase::args(plan, &todo);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        git(root, &args)?;
        Ok(if operation(root).is_some() {
            "The rebase stopped at a commit to edit. Stage your changes to it, then Continue."
                .into()
        } else {
            String::new()
        })
    }

    /// Files as git takes them: by their names, whatever is in those.
    fn literal(paths: &[String]) -> Vec<String> {
        let spec = |p: &String| format!(":(top,literal){p}");
        paths.iter().map(spec).collect()
    }

    /// Pushes the branch: to its upstream, or to the first remote, which
    /// becomes its upstream.
    fn push(root: &Path, tags: bool) -> Result<String, String> {
        let mut args = vec!["push"];
        if tags {
            args.push("--follow-tags");
        }
        let upstream = ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"];
        if git(root, &upstream).is_ok() {
            return git(root, &args);
        }
        let point = undo::point(root);
        let branch = point.branch.ok_or("No branch is checked out")?;
        let remote = choose::remotes(root)?.into_iter().next();
        let remote = remote.ok_or("The repository has no remote to publish to. Add one first.")?;
        args.extend(["--set-upstream", &remote, &branch]);
        git(root, &args)
    }

    /// `paths` as lines of a `.gitignore` beside them.
    pub fn ignore_lines(paths: &[String]) -> String {
        let mut out = String::new();
        for p in paths {
            out.push('/');
            for c in p.chars() {
                if matches!(c, '\\' | '*' | '?' | '[') {
                    out.push('\\');
                }
                out.push(c);
            }
            if p.ends_with(' ') {
                out.insert(out.len() - 1, '\\');
            }
            out.push('\n');
        }
        out
    }

    fn ignore(root: &Path, paths: &[String]) -> Result<String, String> {
        use std::io::Write as _;
        let mut lines = ignore_lines(paths);
        if let Some((server, remote)) = nex_core::ssh::locate(root) {
            let file =
                nex_core::ssh::quote(&format!("{}/.gitignore", remote.trim_end_matches('/')));
            // (a last line without its end gets one)
            let script = format!(
                "if [ -s {file} ] && [ -n \"$(tail -c1 {file})\" ]; then echo >> {file}; fi; cat >> {file}"
            );
            return nex_core::ssh::run_input(&server, &script, Some(lines.as_bytes()));
        }
        let file = root.join(".gitignore");
        let old = match std::fs::read(&file) {
            Ok(old) => old,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        if old.ends_with(b"\r\n") {
            lines = lines.replace('\n', "\r\n");
        } else if !old.is_empty() && !old.ends_with(b"\n") {
            lines.insert(0, '\n');
        }
        let open = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file);
        open.and_then(|mut f| f.write_all(lines.as_bytes()))
            .map(|()| String::new())
            .map_err(|e| format!("{}: {e}", file.display()))
    }

    fn step(root: &Path, step: &Step) -> Result<String, String> {
        let run = |args: &[String], input: Option<&[u8]>| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            git_input(root, &args, input)
        };
        match step {
            Step::Git(args) => run(args, None),
            Step::Input(args, text) => run(args, Some(text.as_bytes())),
            Step::Paths(args, paths) => {
                let mut args = args.clone();
                args.extend([
                    "--pathspec-from-file=-".into(),
                    "--pathspec-file-nul".into(),
                ]);
                run(&args, Some(literal(paths).join("\0").as_bytes()))
            }
            Step::Remove(paths, trash) => {
                // (a server and WSL have no trash that could be reached)
                let here =
                    nex_core::ssh::locate(root).is_none() && nex_core::wsl::locate(root).is_none();
                if *trash && here {
                    for p in paths {
                        crate::folder_ops::to_trash(&root.join(p))?;
                    }
                    return Ok(String::new());
                }
                for some in literal(paths).chunks(100) {
                    let mut args: Vec<String> = vec!["clean".into(), "-f".into(), "-q".into()];
                    args.push("--".into());
                    args.extend_from_slice(some);
                    run(&args, None)?;
                }
                Ok(String::new())
            }
            Step::Ignore(paths) => ignore(root, paths),
            Step::Pull { rebase, autostash } => {
                let mut args = vec!["pull"];
                if *rebase {
                    args.push("--rebase");
                }
                if *autostash {
                    args.push("--autostash");
                }
                git(root, &args)
            }
            Step::Push { tags } => push(root, *tags),
            Step::Checkout { to, detached } => {
                if *detached || to.starts_with("refs/tags/") {
                    return git(root, &["switch", "--detach", to]);
                }
                let Some(remote) = to.strip_prefix("refs/remotes/") else {
                    return git(root, &["switch", to]);
                };
                let local = branches::local_name(remote);
                if resolve(root, &format!("refs/heads/{local}")).is_ok() {
                    git(root, &["switch", local])
                } else {
                    git(root, &["switch", "--track", remote])
                }
            }
            Step::TakeBack => {
                let message = git(root, &["log", "-1", "--no-color", "--format=%B"])?;
                if resolve(root, "HEAD~1").is_ok() {
                    git(root, &["reset", "--soft", "HEAD~1"])?;
                } else {
                    git(root, &["update-ref", "-d", "HEAD"])?;
                }
                Ok(message.trim().to_string())
            }
        }
    }

    /// The arguments of the git command that says how steps are undone: the
    /// first one that moves the branch.
    fn leading(steps: &[Step]) -> (Vec<String>, Option<How>) {
        for s in steps {
            match s {
                Step::Git(args) | Step::Input(args, _)
                    if matches!(
                        args[0].as_str(),
                        "commit" | "pull" | "merge" | "switch" | "stash"
                    ) =>
                {
                    return (args.clone(), None)
                }
                Step::Pull { .. } => return (vec!["pull".into()], None),
                Step::Checkout { .. } => return (vec!["switch".into()], None),
                Step::TakeBack => return (Vec::new(), Some(How::Soft)),
                _ => {}
            }
        }
        (Vec::new(), None)
    }

    fn clone(into: &Path, c: &NewClone) -> Result<PathBuf, String> {
        let name = c.name();
        let to = into.join(&name);
        if to.exists() {
            return Err(format!("{} is there already", to.display()));
        }
        let mut args = vec!["clone"];
        if c.recursive {
            args.push("--recurse-submodules");
        }
        args.extend(["--", c.url.trim(), &name]);
        git(into, &args)?;
        Ok(to)
    }

    /// Carries out `job`; `pending` is the action stopped halfway. The
    /// folder returned is one to open.
    pub fn carry_out(
        root: &Path,
        job: &Job,
        pending: Option<Entry>,
    ) -> (Result<String, String>, Note, Option<PathBuf>) {
        let title = job.title();
        let run = |args: &[String]| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            git(root, &args)
        };
        let tracked =
            |args: &[String], how: Option<How>, f: &dyn Fn() -> Result<String, String>| {
                let (result, note) = undo::tracked(root, &title, args, how, pending.clone(), f);
                (result, note, None)
            };
        let fail = |e: String| (Err(e), Note::None, None);
        match job {
            Job::Run(_, args) => tracked(args, None, &|| run(args)),
            Job::Rebase(plan) => tracked(&[], Some(How::Keep), &|| rebase_now(root, plan)),
            Job::Reset(oid, mode) => {
                if let Err(e) = idle(root) {
                    return fail(e);
                }
                let how = match mode {
                    ResetMode::Soft => How::Soft,
                    ResetMode::Mixed => How::Mixed,
                    ResetMode::Hard => {
                        // the uncommitted changes, kept to undo the reset
                        match git(root, &["stash", "create"]) {
                            Ok(o) => How::Hard {
                                backup: Some(o.trim().to_string()).filter(|o| !o.is_empty()),
                            },
                            Err(e) => return fail(e),
                        }
                    }
                };
                tracked(&[], Some(how), &|| {
                    git(root, &["reset", "--quiet", mode.flag(), oid])
                })
            }
            Job::Tag(t) => {
                let name = t.name.trim();
                let mut args: Vec<String> = vec!["tag".into()];
                let message = t.message.trim();
                if !message.is_empty() {
                    args.extend(["-a".into(), "-m".into(), message.into()]);
                }
                args.extend([name.into(), t.oid.clone()]);
                if let Err(e) = run(&args) {
                    return fail(e);
                }
                let object = git(root, &["rev-parse", &format!("refs/tags/{name}")])
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let how = How::TagCreated {
                    name: name.into(),
                    object,
                };
                tracked(&[], Some(how), &|| Ok(crate::said!("Tagged {}", t.label)))
            }
            Job::DeleteTag(name) => {
                let object = match git(root, &["rev-parse", &format!("refs/tags/{name}")]) {
                    Ok(o) => o.trim().to_string(),
                    Err(e) => return fail(e),
                };
                let how = How::TagDeleted {
                    name: name.clone(),
                    object,
                };
                tracked(&[], Some(how), &|| git(root, &["tag", "-d", name]))
            }
            Job::PushTag(name) => {
                let result = (|| {
                    let remotes: Vec<String> = git(root, &["remote"])?
                        .lines()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty())
                        .collect();
                    let upstream = git(
                        root,
                        &[
                            "rev-parse",
                            "--abbrev-ref",
                            "--symbolic-full-name",
                            "@{upstream}",
                        ],
                    )
                    .ok()
                    .map(|u| u.trim().to_string());
                    let remote = permalink::pick_remote(upstream.as_deref(), &remotes)
                        .ok_or("The repository has no remote")?;
                    git(root, &["push", remote, &format!("refs/tags/{name}")])?;
                    Ok(format!("Pushed the tag {name} to {remote}"))
                })();
                (result, Note::None, None)
            }
            Job::Branch(b) => {
                let name = b.name.trim();
                let how = How::BranchCreated {
                    name: name.into(),
                    at: resolve(root, &b.oid).unwrap_or_else(|_| b.oid.clone()),
                };
                tracked(&[], Some(how), &|| {
                    if b.switch {
                        git(root, &["switch", "--no-track", "-c", name, &b.oid])
                    } else {
                        git(root, &["branch", "--no-track", name, &b.oid])
                    }
                })
            }
            Job::AddWorktree(args, open) => {
                let had: Vec<String> = worktrees(root).into_iter().map(|w| w.path).collect();
                if let Err(e) = run(args) {
                    return fail(e);
                }
                let Some(new) = worktrees(root).into_iter().find(|w| !had.contains(&w.path)) else {
                    return (Ok(String::new()), Note::None, None);
                };
                let how = How::WorktreeAdded {
                    path: new.path.clone(),
                    branch: new
                        .branch
                        .clone()
                        .filter(|_| args.iter().any(|a| a == "-b"))
                        .map(|b| (b, new.oid.clone())),
                };
                let (result, note, _) = tracked(&[], Some(how), &|| Ok(new.path.clone()));
                (result, note, open.then(|| new.local.clone()))
            }
            Job::RemoveWorktree { path, force } => {
                let Some(tree) = worktrees(root).into_iter().find(|w| w.path == *path) else {
                    return fail(format!("There is no worktree {path}"));
                };
                let mut args = vec!["worktree", "remove"];
                if *force {
                    args.push("--force");
                }
                args.push(path);
                // deleted changes cannot be brought back, so no undo then
                if *force {
                    return (git(root, &args), Note::None, None);
                }
                let how = How::WorktreeRemoved {
                    path: path.clone(),
                    branch: tree.branch.clone(),
                    oid: tree.oid.clone(),
                };
                tracked(&[], Some(how), &|| git(root, &args))
            }
            Job::Steps(_, steps) => {
                let (args, how) = leading(steps);
                tracked(&args, how, &|| {
                    let mut said = String::new();
                    for s in steps {
                        let out = step(root, s)?;
                        if !out.trim().is_empty() {
                            said = out;
                        }
                    }
                    Ok(said)
                })
            }
            Job::DeleteBranch { name, force } => {
                let object = match git(root, &["rev-parse", &format!("refs/heads/{name}")]) {
                    Ok(o) => o.trim().to_string(),
                    Err(e) => return fail(e),
                };
                let how = How::BranchDeleted {
                    name: name.clone(),
                    at: object,
                };
                let flag = if *force { "-D" } else { "-d" };
                tracked(&[], Some(how), &|| git(root, &["branch", flag, name]))
            }
            Job::Clone(c) => match clone(root, c) {
                Ok(to) => (Ok(String::new()), Note::None, Some(to)),
                Err(e) => fail(e),
            },
            Job::Undo(entry) => match undo::perform(root, entry) {
                Ok(o) => (Ok(o), Note::Undone, None),
                Err(e) => fail(e),
            },
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::super::rebase::Step;
    use super::super::undo::{Journal, Note};
    use super::super::{git, operation, tests::repo, undo};
    use super::*;
    use std::path::{Path, PathBuf};

    /// A repository with commits that each add a file: c1, c2...
    fn commits(name: &str, n: usize) -> Option<PathBuf> {
        let dir = repo(name, "a\n")?;
        for i in 1..=n {
            add(&dir, &format!("c{i}"));
        }
        Some(dir)
    }

    fn add(dir: &Path, name: &str) {
        std::fs::write(dir.join(format!("{name}.txt")), format!("{name}\n")).unwrap();
        git(dir, &["add", "-A"]).unwrap();
        git(dir, &["commit", "-q", "-m", name]).unwrap();
    }

    fn log(dir: &Path) -> Vec<String> {
        git(dir, &["log", "--reverse", "--format=%s"])
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    }

    fn head(dir: &Path) -> String {
        git(dir, &["rev-parse", "HEAD"]).unwrap().trim().into()
    }

    /// Carries out a job and takes the note into the journal.
    fn go(dir: &Path, j: &mut Journal, job: Job) -> Result<String, String> {
        let (r, note, _) = carry_out(dir, &job, j.pending.clone());
        j.take(note);
        r
    }

    fn undo_last(dir: &Path, j: &mut Journal) -> Result<String, String> {
        let e = j.entries.last().cloned().expect("nothing to undo");
        go(dir, j, Job::Undo(Box::new(e)))
    }

    fn plan_of(dir: &Path, from: From) -> Plan {
        match ask(dir, &Ask::Rebase(from)).unwrap() {
            Dialog::Rebase(p) => p,
            _ => unreachable!(),
        }
    }

    #[test]
    fn rebase_reorders_squashes_rewords_and_drops() {
        let Some(dir) = commits("rebase", 5) else {
            return;
        };
        // the user's own editors must not be asked
        git(&dir, &["config", "sequence.editor", "false"]).unwrap();
        git(&dir, &["config", "core.editor", "false"]).unwrap();
        git(&dir, &["config", "rebase.autoSquash", "true"]).unwrap();
        git(&dir, &["config", "rebase.missingCommitsCheck", "error"]).unwrap();
        let first = git(&dir, &["rev-parse", "HEAD~4"]).unwrap();
        let mut p = plan_of(&dir, From::Here(first.trim().into()));
        assert_eq!(p.items.len(), 5);
        assert!(!p.pushed);
        // c2, c1 + c3 squashed, c4 reworded, c5 dropped
        p.move_item(1, 0);
        p.items[2].step = Step::Squash;
        p.items[3].step = Step::Reword;
        p.items[3].edited = Some("It's \"new\" $HOME `x` %s\n\n#42 – body".into());
        p.items[4].step = Step::Drop;
        let old = head(&dir);
        let mut j = Journal::default();
        // an uncommitted change is put aside and comes back
        std::fs::write(dir.join("a.txt"), "mine\n").unwrap();
        p.autostash = true;
        go(&dir, &mut j, Job::Rebase(Box::new(p.clone()))).unwrap();
        assert_eq!(
            log(&dir),
            ["First", "c2", "c1", "It's \"new\" $HOME `x` %s"]
        );
        let body = git(&dir, &["log", "-1", "--format=%B", "HEAD~1"]).unwrap();
        assert_eq!(body.trim(), "c1\n\nc3");
        let body = git(&dir, &["log", "-1", "--format=%b"]).unwrap();
        assert_eq!(body.trim(), "#42 – body");
        assert!(dir.join("c3.txt").exists() && !dir.join("c5.txt").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "mine\n"
        );
        // the plan is of a branch that is gone
        assert!(go(&dir, &mut j, Job::Rebase(Box::new(p))).is_err());
        undo_last(&dir, &mut j).unwrap();
        assert_eq!(head(&dir), old);
        assert!(dir.join("c5.txt").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "mine\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebase_from_the_first_commit_and_onto_a_branch() {
        let Some(dir) = commits("root", 2) else {
            return;
        };
        let root = git(&dir, &["rev-list", "--max-parents=0", "HEAD"]).unwrap();
        let mut p = plan_of(&dir, From::Here(root.trim().into()));
        assert_eq!((p.items.len(), p.upstream.clone()), (3, None));
        p.items[0].step = Step::Reword;
        p.items[0].edited = Some("Start".into());
        let mut j = Journal::default();
        go(&dir, &mut j, Job::Rebase(Box::new(p))).unwrap();
        assert_eq!(log(&dir), ["Start", "c1", "c2"]);
        git(&dir, &["switch", "-q", "-c", "side", "HEAD~1"]).unwrap();
        add(&dir, "s1");
        let main = git(&dir, &["rev-parse", "main"]).unwrap();
        let p = plan_of(&dir, From::Onto(main.trim().into()));
        assert_eq!(p.items.len(), 1);
        go(&dir, &mut j, Job::Rebase(Box::new(p))).unwrap();
        assert_eq!(log(&dir), ["Start", "c1", "c2", "s1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skipping_a_reworded_commit_leaves_the_one_before_alone() {
        let Some(dir) = repo("skip", "one\n") else {
            return;
        };
        for t in ["two", "three", "four"] {
            std::fs::write(dir.join("a.txt"), format!("{t}\n")).unwrap();
            git(&dir, &["commit", "-qam", t]).unwrap();
        }
        let two = git(&dir, &["rev-parse", "HEAD~2"]).unwrap();
        let mut p = plan_of(&dir, From::Here(two.trim().into()));
        // four before three: a conflict
        p.items[1].step = Step::Drop;
        p.items[2].step = Step::Reword;
        p.items[2].edited = Some("Other".into());
        let old = head(&dir);
        let mut j = Journal::default();
        assert!(go(&dir, &mut j, Job::Rebase(Box::new(p.clone()))).is_err());
        assert_eq!(operation(&dir), Some("rebase"));
        assert!(j.entries.is_empty() && j.pending.is_some());
        assert!(ask(&dir, &Ask::Rebase(From::Local)).is_err());
        go(
            &dir,
            &mut j,
            Job::Run("Skip", vec!["rebase".into(), "--skip".into()]),
        )
        .unwrap();
        assert_eq!(log(&dir), ["First", "two"]);
        // undone from before the rebase, not from the skip
        undo_last(&dir, &mut j).unwrap();
        assert_eq!(head(&dir), old);
        // resolved instead: the new message is used
        assert!(go(&dir, &mut j, Job::Rebase(Box::new(p.clone()))).is_err());
        std::fs::write(dir.join("a.txt"), "both\n").unwrap();
        git(&dir, &["add", "a.txt"]).unwrap();
        go(
            &dir,
            &mut j,
            Job::Run("Continue", vec!["rebase".into(), "--continue".into()]),
        )
        .unwrap();
        assert_eq!(log(&dir), ["First", "two", "Other"]);
        undo_last(&dir, &mut j).unwrap();
        // aborted: nothing to undo
        assert!(go(&dir, &mut j, Job::Rebase(Box::new(p))).is_err());
        go(
            &dir,
            &mut j,
            Job::Run("Abort", vec!["rebase".into(), "--abort".into()]),
        )
        .unwrap();
        assert!(j.entries.is_empty() && j.pending.is_none());
        assert_eq!(head(&dir), old);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_stops_and_takes_staged_changes() {
        let Some(dir) = commits("edit", 2) else {
            return;
        };
        let mut p = plan_of(&dir, From::Here(head(&dir)));
        assert_eq!(p.items.len(), 1);
        p.items[0].step = Step::Edit;
        let mut j = Journal::default();
        let out = go(&dir, &mut j, Job::Rebase(Box::new(p))).unwrap();
        assert!(out.contains("stopped"));
        std::fs::write(dir.join("more.txt"), "x\n").unwrap();
        git(&dir, &["add", "more.txt"]).unwrap();
        go(
            &dir,
            &mut j,
            Job::Run("Continue", vec!["rebase".into(), "--continue".into()]),
        )
        .unwrap();
        assert_eq!(log(&dir), ["First", "c1", "c2"]);
        assert!(git(&dir, &["cat-file", "-e", "HEAD:more.txt"]).is_ok());
        assert_eq!(j.entries.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_and_undo() {
        let Some(dir) = commits("reset", 3) else {
            return;
        };
        let old = head(&dir);
        let mut j = Journal::default();
        std::fs::write(dir.join("a.txt"), "mine\n").unwrap();
        let Dialog::Reset(r) = ask(&dir, &Ask::Reset("HEAD~2".into())).unwrap() else {
            unreachable!()
        };
        assert_eq!((r.leaves, r.only_here, r.changed), (2, 2, 1));
        for mode in [ResetMode::Soft, ResetMode::Mixed, ResetMode::Hard] {
            go(&dir, &mut j, Job::Reset(r.oid.clone(), mode)).unwrap();
            assert_eq!(log(&dir), ["First", "c1"]);
            assert_eq!(dir.join("c3.txt").exists(), mode != ResetMode::Hard);
            let text = std::fs::read_to_string(dir.join("a.txt")).unwrap();
            assert_eq!(text == "mine\n", mode != ResetMode::Hard);
            undo_last(&dir, &mut j).unwrap();
            assert_eq!(head(&dir), old);
            let text = std::fs::read_to_string(dir.join("a.txt")).unwrap();
            assert_eq!(text, "mine\n", "{mode:?}");
            assert!(dir.join("c3.txt").exists());
        }
        // changed since, by another program: refused
        go(&dir, &mut j, Job::Reset(r.oid, ResetMode::Hard)).unwrap();
        add(&dir, "other");
        assert!(undo_last(&dir, &mut j).unwrap_err().contains("changed"));
        assert_eq!(j.entries.len(), 1);
        // the branch another one still leads to loses nothing
        git(&dir, &["branch", "keep"]).unwrap();
        let Dialog::Reset(r) = ask(&dir, &Ask::Reset("HEAD~1".into())).unwrap() else {
            unreachable!()
        };
        assert_eq!((r.leaves, r.only_here), (1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn picks_reverts_and_commits_are_undone() {
        let Some(dir) = commits("pick", 1) else {
            return;
        };
        git(&dir, &["switch", "-q", "-c", "side"]).unwrap();
        add(&dir, "s1");
        add(&dir, "s2");
        let (b, a) = (
            head(&dir),
            git(&dir, &["rev-parse", "HEAD~1"])
                .unwrap()
                .trim()
                .to_string(),
        );
        let mut j = Journal::default();
        let run = |t, args: &[&str]| Job::Run(t, args.iter().map(|a| a.to_string()).collect());
        go(&dir, &mut j, run("Switch branch", &["switch", "main"])).unwrap();
        go(
            &dir,
            &mut j,
            Job::Run("Cherry-pick", replay_args("cherry-pick", &[&a, &b], false)),
        )
        .unwrap();
        assert_eq!(log(&dir), ["First", "c1", "s1", "s2"]);
        go(
            &dir,
            &mut j,
            Job::Run("Revert", replay_args("revert", &["HEAD", "HEAD~1"], false)),
        )
        .unwrap();
        assert!(!dir.join("s1.txt").exists());
        std::fs::write(dir.join("new.txt"), "n\n").unwrap();
        git(&dir, &["add", "new.txt"]).unwrap();
        go(&dir, &mut j, run("Commit", &["commit", "-m", "New"])).unwrap();
        assert_eq!(j.entries.len(), 4);
        undo_last(&dir, &mut j).unwrap();
        // the commit's changes are staged again
        let s = git(&dir, &["status", "--porcelain"]).unwrap();
        assert_eq!(s.trim(), "A  new.txt");
        undo_last(&dir, &mut j).unwrap();
        assert!(dir.join("s1.txt").exists() && dir.join("new.txt").exists());
        undo_last(&dir, &mut j).unwrap();
        assert_eq!(log(&dir), ["First", "c1"]);
        undo_last(&dir, &mut j).unwrap();
        assert_eq!(undo::point(&dir).branch.as_deref(), Some("side"));
        assert!(j.entries.is_empty());
        // a stash dropped by mistake
        go(
            &dir,
            &mut j,
            run("Stash", &["stash", "push", "-u", "-m", "wip"]),
        )
        .unwrap();
        go(&dir, &mut j, run("Drop", &["stash", "drop", "stash@{0}"])).unwrap();
        undo_last(&dir, &mut j).unwrap();
        let list = git(&dir, &["stash", "list"]).unwrap();
        assert!(list.contains("wip"), "{list}");
        undo_last(&dir, &mut j).unwrap();
        assert!(dir.join("new.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tags_and_branches() {
        let Some(dir) = commits("tags", 1) else {
            return;
        };
        let mut j = Journal::default();
        for (name, message) in [("v1", ""), ("v2", "Release\n\nNotes")] {
            let t = NewTag {
                oid: head(&dir),
                name: name.into(),
                message: message.into(),
                ..NewTag::default()
            };
            go(&dir, &mut j, Job::Tag(t)).unwrap();
        }
        let list = tags(&dir);
        assert_eq!(list.len(), 2);
        let v2 = list.iter().find(|t| t.name == "v2").unwrap().clone();
        assert!(v2.annotated && v2.commit == head(&dir) && v2.subject == "Release");
        go(&dir, &mut j, Job::DeleteTag("v2".into())).unwrap();
        assert_eq!(tags(&dir).len(), 1);
        undo_last(&dir, &mut j).unwrap();
        // the same tag object, not only the name
        assert!(tags(&dir).iter().any(|t| t.object == v2.object));
        undo_last(&dir, &mut j).unwrap();
        undo_last(&dir, &mut j).unwrap();
        assert!(tags(&dir).is_empty());
        let b = NewBranch {
            oid: git(&dir, &["rev-parse", "HEAD~1"]).unwrap().trim().into(),
            name: "old".into(),
            switch: true,
            ..NewBranch::default()
        };
        go(&dir, &mut j, Job::Branch(b)).unwrap();
        assert_eq!(undo::point(&dir).branch.as_deref(), Some("old"));
        undo_last(&dir, &mut j).unwrap();
        assert_eq!(undo::point(&dir).branch.as_deref(), Some("main"));
        assert!(git(&dir, &["rev-parse", "--verify", "refs/heads/old"]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worktrees_are_added_and_removed() {
        // in a folder of its own, for the worktrees beside the repository
        let Some(made) = commits("trees", 1) else {
            return;
        };
        let home = made.with_extension("home");
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let dir = home.join("app");
        std::fs::rename(&made, &dir).unwrap();
        let mut j = Journal::default();
        let Dialog::Worktree(mut w) = ask(&dir, &Ask::Worktree("HEAD".into())).unwrap() else {
            unreachable!()
        };
        assert!(w.branches.is_empty() && !w.ready("app"));
        w.name = "feat/x".into();
        assert!(w.ready("app"));
        let job = Job::AddWorktree(w.args("app"), true);
        let (r, note, open) = carry_out(&dir, &job, None);
        r.unwrap();
        let open = open.unwrap();
        assert!(open.join("c1.txt").exists());
        assert!(open.ends_with("app-feat-x"));
        j.take(note);
        let list = worktrees(&dir);
        assert_eq!(list.len(), 2);
        let path = list[1].path.clone();
        // clean: removed without force, and put back
        let confirm = |dir: &Path| match ask(dir, &Ask::RemoveWorktree(path.clone())).unwrap() {
            Dialog::Confirm(c) => c,
            _ => unreachable!(),
        };
        let c = confirm(&dir);
        assert!(c.warning.is_none());
        go(&dir, &mut j, c.job).unwrap();
        assert_eq!(worktrees(&dir).len(), 1);
        undo_last(&dir, &mut j).unwrap();
        assert_eq!(worktrees(&dir)[1].branch.as_deref(), Some("feat/x"));
        // a file in no commit: a warning, and undoing the add refuses
        std::fs::write(open.join("mine.txt"), "x").unwrap();
        assert!(undo_last(&dir, &mut j).is_err());
        assert!(open.join("mine.txt").exists());
        let c = confirm(&dir);
        assert!(c.warning.as_deref().unwrap().starts_with("1 file with"));
        let (r, note, _) = carry_out(&dir, &c.job, None);
        r.unwrap();
        assert_eq!(note, Note::None);
        assert!(!open.exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn force_push_after_a_rebase() {
        let Some(dir) = commits("push", 2) else {
            return;
        };
        let bare = dir.with_extension("remote");
        let _ = std::fs::remove_dir_all(&bare);
        let url = bare.to_string_lossy().to_string();
        git(&dir, &["init", "-q", "--bare", &url]).unwrap();
        git(&dir, &["remote", "add", "origin", &url]).unwrap();
        assert!(ask(&dir, &Ask::ForcePush).is_err());
        git(&dir, &["push", "-q", "-u", "origin", "main"]).unwrap();
        let mut p = plan_of(&dir, From::Here(head(&dir)));
        assert!(p.pushed);
        p.items[0].step = Step::Reword;
        p.items[0].edited = Some("Better".into());
        let mut j = Journal::default();
        go(&dir, &mut j, Job::Rebase(Box::new(p))).unwrap();
        assert!(git(&dir, &["push"]).is_err());
        let Dialog::Confirm(c) = ask(&dir, &Ask::ForcePush).unwrap() else {
            unreachable!()
        };
        assert!(c.warning.unwrap().starts_with("1 commit on origin/main"));
        go(&dir, &mut j, c.job).unwrap();
        let t = NewTag {
            oid: head(&dir),
            name: "v1".into(),
            ..NewTag::default()
        };
        go(&dir, &mut j, Job::Tag(t)).unwrap();
        go(&dir, &mut j, Job::PushTag("v1".into())).unwrap();
        let there = git(&dir, &["ls-remote", "origin"]).unwrap();
        assert!(there.contains(&head(&dir)) && there.contains("refs/tags/v1"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&bare);
    }
}
