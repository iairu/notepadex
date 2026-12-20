//! Beyond Notepad++: git, as Zed and VS Code have it. The lines changed
//! since the last commit are marked in the margin, the branch is shown in
//! the status bar, and View > Git Panel stages, commits, pulls and pushes.
//!
//! The `git` program does the work, on threads of their own, so the editor
//! never waits for it. The web app has no git.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

pub mod blame;
pub mod branches;
pub mod conflicts;
pub mod hunks;

use crate::app::App;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const CMD_GIT_PANEL: i32 = 900_300;
pub const CMD_GIT_REFRESH: i32 = 900_301;
pub const CMD_GIT_DIFF_FILE: i32 = 900_302;
pub const CMD_GIT_BLAME_FILE: i32 = 900_303;
pub const CMD_GIT_LOG_FILE: i32 = 900_304;
pub const CMD_GIT_STAGE_FILE: i32 = 900_305;
pub const CMD_GIT_UNSTAGE_FILE: i32 = 900_306;
pub const CMD_GIT_PULL: i32 = 900_307;
pub const CMD_GIT_PUSH: i32 = 900_308;
pub const CMD_GIT_NEXT_CHANGE: i32 = 900_309;
pub const CMD_GIT_PREV_CHANGE: i32 = 900_310;
pub const CMD_GIT_INLINE_BLAME: i32 = 900_311;
pub const CMD_GIT_SWITCH_BRANCH: i32 = 900_312;
pub const CMD_GIT_STAGE_HUNK: i32 = 900_313;
pub const CMD_GIT_UNSTAGE_HUNK: i32 = 900_314;
pub const CMD_GIT_NEXT_CONFLICT: i32 = 900_315;
pub const CMD_GIT_PREV_CONFLICT: i32 = 900_316;
pub const CMD_GIT_ACCEPT_CURRENT: i32 = 900_317;
pub const CMD_GIT_ACCEPT_INCOMING: i32 = 900_318;
pub const CMD_GIT_ACCEPT_BOTH: i32 = 900_319;
pub const CMD_GIT_MARK_RESOLVED: i32 = 900_320;
pub const CMD_GIT_FIRST: i32 = CMD_GIT_PANEL;
pub const CMD_GIT_LAST: i32 = CMD_GIT_MARK_RESOLVED;

/// View > Git: its entries (a separator is "-").
pub const MENU: &[(&str, i32)] = &[
    ("Git Panel", CMD_GIT_PANEL),
    ("Switch Branch...", CMD_GIT_SWITCH_BRANCH),
    ("Inline Blame", CMD_GIT_INLINE_BLAME),
    ("-", 0),
    ("Next Change", CMD_GIT_NEXT_CHANGE),
    ("Previous Change", CMD_GIT_PREV_CHANGE),
    ("Stage Change at Caret", CMD_GIT_STAGE_HUNK),
    ("Unstage Change at Caret", CMD_GIT_UNSTAGE_HUNK),
    ("-", 0),
    ("Diff of Current File", CMD_GIT_DIFF_FILE),
    ("Blame of Current File", CMD_GIT_BLAME_FILE),
    ("History of Current File", CMD_GIT_LOG_FILE),
    ("-", 0),
    ("Next Conflict", CMD_GIT_NEXT_CONFLICT),
    ("Previous Conflict", CMD_GIT_PREV_CONFLICT),
    ("Accept Current Change", CMD_GIT_ACCEPT_CURRENT),
    ("Accept Incoming Change", CMD_GIT_ACCEPT_INCOMING),
    ("Accept Both Changes", CMD_GIT_ACCEPT_BOTH),
    ("Mark File as Resolved", CMD_GIT_MARK_RESOLVED),
    ("-", 0),
    ("Stage Current File", CMD_GIT_STAGE_FILE),
    ("Unstage Current File", CMD_GIT_UNSTAGE_FILE),
    ("Pull", CMD_GIT_PULL),
    ("Push", CMD_GIT_PUSH),
    ("Refresh", CMD_GIT_REFRESH),
];

pub fn handles(id: i32) -> bool {
    (CMD_GIT_FIRST..=CMD_GIT_LAST).contains(&id)
}

/// The palette's "Git: ..." entries.
pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Git: {t}"), *id))
}

// ----- line marks --------------------------------------------------------

/// The background of line `line` when it is part of a merge conflict:
/// the current side green, the incoming side blue, the markers stronger.
pub fn conflict_colour(list: &[conflicts::Conflict], line: usize) -> Option<egui::Color32> {
    use egui::Color32;
    let c = list.iter().find(|c| (c.start..=c.end).contains(&line))?;
    let (green, blue, grey) = (
        Color32::from_rgb(0x2E, 0xA0, 0x43),
        Color32::from_rgb(0x3B, 0x82, 0xD6),
        Color32::from_rgb(0x80, 0x80, 0x80),
    );
    let ours_end = c.base.unwrap_or(c.mid);
    let (colour, alpha) = if line == c.start {
        (green, 0.38)
    } else if line < ours_end {
        (green, 0.16)
    } else if line == ours_end || line == c.mid {
        // ||||||| and =======
        (grey, 0.30)
    } else if line < c.mid {
        // the base, between them
        (grey, 0.14)
    } else if line < c.end {
        (blue, 0.16)
    } else {
        (blue, 0.38)
    };
    Some(colour.gamma_multiply(alpha))
}

/// How a line differs from the last commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineMark {
    Added,
    Modified,
    /// Lines were deleted just above this one.
    Deleted,
}

pub type Marks = BTreeMap<usize, LineMark>;

/// The marks of the lines of `now` against `base` (the committed text).
/// Line endings do not count, so a CRLF checkout of an LF repository is
/// not all changed.
pub fn line_marks(base: &str, now: &str) -> Marks {
    use similar::{DiffOp, TextDiff};
    let base = base.replace('\r', "");
    let now = now.replace('\r', "");
    let diff = TextDiff::configure()
        .timeout(std::time::Duration::from_millis(200))
        .diff_lines(&base, &now);
    let mut marks = Marks::new();
    for op in diff.ops() {
        match *op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete { new_index, .. } => {
                marks.entry(new_index).or_insert(LineMark::Deleted);
            }
            DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for l in new_index..new_index + new_len {
                    marks.insert(l, LineMark::Added);
                }
            }
            DiffOp::Replace {
                new_index, new_len, ..
            } => {
                for l in new_index..new_index + new_len {
                    marks.insert(l, LineMark::Modified);
                }
            }
        }
    }
    marks
}

/// The first line of each run of marked lines: where a change starts.
pub fn hunk_starts(marks: &Marks) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut prev: Option<usize> = None;
    for &line in marks.keys() {
        if prev.is_none_or(|p| p + 1 != line) {
            starts.push(line);
        }
        prev = Some(line);
    }
    starts
}

// ----- repository status ---------------------------------------------------

/// A changed file of `git status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    /// Relative to the repository's root, with `/`.
    pub path: String,
    /// The staged change (`M`, `A`, `D`, `R`, `.` for none).
    pub index: char,
    /// The change in the working tree (`M`, `D`, `?` untracked, `.` none).
    pub worktree: char,
}

impl FileStatus {
    pub fn staged(&self) -> bool {
        !matches!(self.index, '.' | '?')
    }

    pub fn unstaged(&self) -> bool {
        self.worktree != '.'
    }

    /// Unmerged: a merge conflict to resolve.
    pub fn conflicted(&self) -> bool {
        self.index == 'U'
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// The commit checked out ("(initial)" before the first one).
    pub oid: String,
    /// The branch, or "(detached)".
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<FileStatus>,
    /// What is under way and stopped for conflicts: "merge", "rebase",
    /// "cherry-pick" or "revert".
    pub operation: Option<&'static str>,
}

/// Reads `git status --porcelain=v2 --branch -z`.
pub fn parse_status(out: &str) -> Status {
    let mut s = Status::default();
    let mut fields = out.split('\0');
    while let Some(entry) = fields.next() {
        if let Some(h) = entry.strip_prefix("# ") {
            let (key, value) = h.split_once(' ').unwrap_or((h, ""));
            match key {
                "branch.oid" => s.oid = value.to_string(),
                "branch.head" => s.branch = value.to_string(),
                "branch.upstream" => s.upstream = Some(value.to_string()),
                "branch.ab" => {
                    for part in value.split(' ') {
                        if let Some(n) = part.strip_prefix('+') {
                            s.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = part.strip_prefix('-') {
                            s.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let kind = entry.chars().next();
        let (parts, path_at) = match kind {
            Some('1') => (9, 8),
            Some('2') => (10, 9),
            Some('u') => (11, 10),
            Some('?') => {
                s.files.push(FileStatus {
                    path: entry[2..].to_string(),
                    index: '?',
                    worktree: '?',
                });
                continue;
            }
            _ => continue,
        };
        let cols: Vec<&str> = entry.splitn(parts, ' ').collect();
        if cols.len() < parts {
            continue;
        }
        let mut xy = cols[1].chars();
        let (x, y) = (xy.next().unwrap_or('.'), xy.next().unwrap_or('.'));
        let (x, y) = if kind == Some('u') {
            ('U', 'U')
        } else {
            (x, y)
        };
        s.files.push(FileStatus {
            path: cols[path_at].to_string(),
            index: x,
            worktree: y,
        });
        if kind == Some('2') {
            // the name it had before, which follows
            fields.next();
        }
    }
    s
}

// ----- state ---------------------------------------------------------------

/// What a job running `git` found.
enum Reply {
    /// The repository a folder is in (None: none).
    Root(PathBuf, Option<PathBuf>),
    /// The committed text of a file.
    Base(PathBuf, Base),
    Status(PathBuf, Option<Status>),
    /// The blame of a tab's text at a revision.
    Blame(u64, u64, Option<blame::Blame>),
    /// The branches of a repository.
    Branches(PathBuf, Vec<branches::Branch>),
    /// The diff of a file (repository, path, staged).
    Diff(PathBuf, String, bool, hunks::FileDiff),
    /// A command finished: its repository, title and output.
    Done {
        root: PathBuf,
        title: String,
        result: Result<String, String>,
        show: Show,
    },
}

/// A file's text in the last commit.
#[derive(Debug, Clone)]
enum Base {
    Text(Arc<String>),
    /// In the repository but never committed: every line is new.
    New,
    /// Ignored by git (or unreadable): no marks.
    Ignored,
}

/// What to do with a command's output.
#[derive(Debug, Clone, PartialEq)]
enum Show {
    /// A message in the status bar.
    Notify,
    /// A new read-only tab of this name and language.
    Tab(String, Option<&'static str>),
}

#[derive(Default)]
pub struct Git {
    /// The repository of each folder asked about.
    roots: HashMap<PathBuf, Option<PathBuf>>,
    /// The committed text of each file.
    bases: HashMap<PathBuf, Base>,
    /// The status of each repository.
    pub repos: HashMap<PathBuf, Status>,
    /// What the marks of each tab were made from: revision and base.
    made: HashMap<u64, (u64, usize)>,
    /// Questions asked and not answered yet.
    asked: std::collections::HashSet<String>,
    /// When each repository's status was last asked for.
    polled: HashMap<PathBuf, f64>,
    /// When `poll_now` last cleared `polled`.
    forced: f64,
    /// Commands running.
    pub busy: usize,
    /// The Git Panel's commit message.
    pub message: String,
    /// The last command's output, shown in the Git Panel.
    pub output: Option<(String, bool)>,
    /// View > Git > Inline Blame unticked.
    pub blame_off: bool,
    /// The blame of each tab: the revision it is of, and the blame.
    blames: HashMap<u64, (u64, Arc<blame::Blame>)>,
    /// The tab and revision whose blame waits for typing to pause, since
    /// when.
    blame_wait: Option<(u64, u64, f64)>,
    /// The branches of each repository (the branch picker).
    branches: HashMap<PathBuf, Vec<branches::Branch>>,
    /// The branch picker is open.
    pub picker: bool,
    /// The branch picker was opened by a command this frame.
    picker_new: bool,
    /// The branch picker's text: a filter, and the name of a new branch.
    pub picker_text: String,
    /// The files of the Git Panel showing their changes (path, staged).
    expanded: HashSet<(String, bool)>,
    /// The diffs of those files, by repository, path and staged.
    diffs: HashMap<(PathBuf, String, bool), hunks::FileDiff>,
    /// What the conflicts of each tab were found at: revision.
    conflicts_made: HashMap<u64, u64>,
    #[cfg(not(target_arch = "wasm32"))]
    channel: Option<(
        std::sync::mpsc::Sender<Reply>,
        std::sync::mpsc::Receiver<Reply>,
    )>,
}

impl Git {
    /// The repository `path` (a file) is in, once known.
    pub fn root_of(&self, path: &Path) -> Option<&Path> {
        self.roots.get(path.parent()?)?.as_deref()
    }

    /// Asks for the status again soon (files changed on disk), at most
    /// once a second however often they change (a build writing files).
    pub fn poll_now(&mut self, now: f64) {
        if now - self.forced > 1.0 {
            self.forced = now;
            self.polled.clear();
        }
    }
}

/// The repository whose status the Git Panel and the status bar show: the
/// active document's, else the first folder of Folder as Workspace.
pub fn current_root(app: &App) -> Option<PathBuf> {
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    if let Some(r) = tab.doc.path.as_deref().and_then(|p| app.git.root_of(p)) {
        return Some(r.to_path_buf());
    }
    app.panels
        .folders
        .iter()
        .find_map(|f| app.git.roots.get(f).cloned().flatten())
}

/// The text of file `path` in the last commit, when git has been asked
/// (empty for a file added since); `None` outside a repository or for an
/// ignored file.
pub fn committed_text(app: &App, path: &Path) -> Option<String> {
    match app.git.bases.get(path)? {
        Base::Text(t) => Some(t.as_str().to_string()),
        Base::New => Some(String::new()),
        Base::Ignored => None,
    }
}

/// The status bar's branch: "⎇ main ↑1 ↓2".
pub fn status_text(app: &App) -> Option<String> {
    let root = current_root(app)?;
    let s = app.git.repos.get(&root)?;
    let mut t = format!("⎇ {}", s.branch);
    if s.ahead > 0 {
        t.push_str(&format!(" ↑{}", s.ahead));
    }
    if s.behind > 0 {
        t.push_str(&format!(" ↓{}", s.behind));
    }
    Some(t)
}

// ----- running git ---------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_input(dir, args, None)
}

/// Runs `git args` in `dir`, with `input` on its standard input.
#[cfg(not(target_arch = "wasm32"))]
fn git_input(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<String, String> {
    // A remote folder: the server's git, over ssh (crate::remote).
    if let Some((server, remote)) = nex_core::ssh::locate(dir) {
        let mut line =
            String::from("GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0 GIT_EDITOR=true git -C ");
        line.push_str(&nex_core::ssh::quote(&remote));
        for a in args {
            line.push(' ');
            line.push_str(&nex_core::ssh::quote(a));
        }
        return nex_core::ssh::run_input(&server, &line, input);
    }
    // A folder inside WSL: the distro's git, which sees Linux paths, file
    // modes and line endings, and owns the files (Git for Windows calls a
    // repository of \\wsl.localhost "dubious ownership" and is slow there).
    let mut command = match nex_core::wsl::locate(dir) {
        Some((distro, linux)) => {
            let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            args.insert(0, "GIT_EDITOR=true".into());
            args.insert(0, "GIT_OPTIONAL_LOCKS=0".into());
            args.insert(0, "GIT_TERMINAL_PROMPT=0".into());
            args.insert(3, "git".into());
            let mut c = nex_core::wsl::wsl_exe();
            c.args(["-d", &distro.name, "--cd", &linux, "-e", "env"])
                .args(args);
            c
        }
        None => {
            let mut c = std::process::Command::new("git");
            c.arg("-C").arg(dir).args(args);
            c
        }
    };
    command
        // never wait for a password typed in a console nobody sees
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        // `merge --continue` and the like take the message git proposes
        .env("GIT_EDITOR", "true")
        .stdin(if input.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|e| format!("git: {e}"))?;
    if let Some(input) = input {
        use std::io::Write;
        // written on a thread of its own, so a large output never blocks it
        let mut stdin = child.stdin.take();
        let input = input.to_vec();
        std::thread::spawn(move || {
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(&input);
            }
        });
    }
    let out = child.wait_with_output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let err = if err.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            err
        };
        Err(err)
    }
}

/// The arguments of `git diff` for one file's unstaged or staged changes,
/// whatever the user's configuration says (colours, prefixes, an external
/// diff tool).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn diff_args(path: &str, staged: bool) -> Vec<&str> {
    let mut args = vec![
        "-c",
        "diff.noprefix=false",
        "-c",
        "diff.mnemonicPrefix=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
    ];
    if staged {
        args.push("--cached");
    }
    args.extend(["--", path]);
    args
}

/// What is under way, from the names found in a remote `.git` folder.
#[cfg(not(target_arch = "wasm32"))]
fn operation_of<'a>(found: impl Iterator<Item = &'a str>) -> Option<&'static str> {
    let found: Vec<&str> = found.collect();
    let has = |n: &str| found.contains(&n);
    if has("rebase-merge") || has("rebase-apply") {
        Some("rebase")
    } else if has("MERGE_HEAD") {
        Some("merge")
    } else if has("CHERRY_PICK_HEAD") {
        Some("cherry-pick")
    } else if has("REVERT_HEAD") {
        Some("revert")
    } else {
        None
    }
}

/// What is under way in repository `root` (stopped for conflicts).
#[cfg(not(target_arch = "wasm32"))]
fn operation(root: &Path) -> Option<&'static str> {
    if let Some((server, remote)) = nex_core::ssh::locate(root) {
        // one round trip: the files git leaves while it is stopped
        let script = format!(
            "d=$(git -C {} rev-parse --absolute-git-dir) || exit 1; for f in rebase-merge rebase-apply MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD; do [ -e \"$d/$f\" ] && echo $f; done; exit 0",
            nex_core::ssh::quote(&remote)
        );
        let found = nex_core::ssh::run(&server, &script).ok()?;
        return operation_of(found.lines().map(str::trim));
    }
    let dir = git(root, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let dir = dir.trim();
    let dir = match nex_core::wsl::locate(root) {
        Some((distro, _)) => distro.windows_path(dir),
        None => PathBuf::from(dir),
    };
    if dir.join("rebase-merge").is_dir() || dir.join("rebase-apply").is_dir() {
        Some("rebase")
    } else if dir.join("MERGE_HEAD").is_file() {
        Some("merge")
    } else if dir.join("CHERRY_PICK_HEAD").is_file() {
        Some("cherry-pick")
    } else if dir.join("REVERT_HEAD").is_file() {
        Some("revert")
    } else {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Git {
    fn spawn(
        &mut self,
        ctx: &egui::Context,
        key: String,
        job: impl FnOnce() -> Reply + Send + 'static,
    ) {
        if !self.asked.insert(key) {
            return;
        }
        let tx = self
            .channel
            .get_or_insert_with(std::sync::mpsc::channel)
            .0
            .clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }

    fn ask_root(&mut self, ctx: &egui::Context, dir: &Path) {
        if self.roots.contains_key(dir) {
            return;
        }
        let dir = dir.to_path_buf();
        self.spawn(ctx, format!("root {}", dir.display()), move || {
            let root = git(&dir, &["rev-parse", "--show-toplevel"])
                .ok()
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty())
                .map(|r| match nex_core::wsl::locate(&dir) {
                    // the distro's git answers with a Linux path
                    Some((distro, _)) => distro.windows_path(&r),
                    None => match nex_core::ssh::locate(&dir) {
                        // the server's, with a path there
                        Some((server, _)) => nex_core::ssh::local_of(&server, &r),
                        None => std::fs::canonicalize(&r).unwrap_or_else(|_| PathBuf::from(r)),
                    },
                });
            Reply::Root(dir, root)
        });
    }

    fn ask_base(&mut self, ctx: &egui::Context, file: &Path) {
        if self.bases.contains_key(file) {
            return;
        }
        let file = file.to_path_buf();
        self.spawn(ctx, format!("base {}", file.display()), move || {
            let dir = file.parent().unwrap_or(Path::new("."));
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let base = match git(dir, &["show", &format!("HEAD:./{name}")]) {
                Ok(text) => Base::Text(Arc::new(text)),
                Err(_) if git(dir, &["check-ignore", "-q", "--", &name]).is_err() => Base::New,
                Err(_) => Base::Ignored,
            };
            Reply::Base(file, base)
        });
    }

    fn ask_status(&mut self, ctx: &egui::Context, root: &Path) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("status {}", root.display()), move || {
            let status = git(
                &root,
                &["status", "--porcelain=v2", "--branch", "-z", "-uall"],
            )
            .ok()
            .map(|o| parse_status(&o))
            .map(|mut s| {
                s.operation = operation(&root);
                s
            });
            Reply::Status(root, status)
        });
    }

    fn ask_branches(&mut self, ctx: &egui::Context, root: &Path) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("branches {}", root.display()), move || {
            let list = git(
                &root,
                &[
                    "for-each-ref",
                    "--sort=-committerdate",
                    branches::FORMAT,
                    "refs/heads",
                    "refs/remotes",
                ],
            )
            .map(|o| branches::parse(&o))
            .unwrap_or_default();
            Reply::Branches(root, list)
        });
    }

    fn ask_diff(&mut self, ctx: &egui::Context, root: &Path, path: &str, staged: bool) {
        let root = root.to_path_buf();
        let path = path.to_string();
        self.spawn(
            ctx,
            format!("diff {} {path} {staged}", root.display()),
            move || {
                let diff = git(&root, &diff_args(&path, staged))
                    .map(|o| hunks::parse(&o))
                    .unwrap_or_default();
                Reply::Diff(root, path, staged, diff)
            },
        );
    }

    /// Blames the text of tab `tab` at `revision`: `bytes`, the document
    /// as it would be saved, stands in for the file.
    fn ask_blame(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        rel: String,
        tab: u64,
        revision: u64,
        bytes: Vec<u8>,
    ) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("blame {tab} {revision}"), move || {
            let blame = git_input(
                &root,
                &["blame", "--porcelain", "--contents", "-", "--", &rel],
                Some(&bytes),
            )
            .ok()
            .map(|o| blame::parse(&o));
            Reply::Blame(tab, revision, blame)
        });
    }

    /// Applies hunk `hunk` of a diff to the index: stages it, or with
    /// `staged` (a hunk of the staged changes) unstages it.
    fn apply_hunk(&mut self, ctx: &egui::Context, root: &Path, patch: String, staged: bool) {
        let root = root.to_path_buf();
        let title = if staged {
            "Unstage change"
        } else {
            "Stage change"
        };
        self.busy += 1;
        let key = format!("cmd {} apply {}", root.display(), patch.len());
        self.spawn(ctx, key, move || {
            let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
            if staged {
                args.push("--reverse");
            }
            args.push("-");
            let result = git_input(&root, &args, Some(patch.as_bytes()));
            Reply::Done {
                root,
                title: title.into(),
                result,
                show: Show::Notify,
            }
        });
    }

    /// Runs `git args` in `root`; `show` says what becomes of the output.
    fn command(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        title: &str,
        args: Vec<String>,
        show: Show,
    ) {
        let root = root.to_path_buf();
        let title = title.to_string();
        let key = format!("cmd {} {}", root.display(), args.join(" "));
        if self.asked.contains(&key) {
            return;
        }
        self.busy += 1;
        self.spawn(ctx, key, move || {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let result = git(&root, &args);
            Reply::Done {
                root,
                title,
                result,
                show,
            }
        });
    }
}

/// Every frame: takes in what the jobs found, asks about the documents'
/// repositories and remakes the margin marks of documents that changed.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let now = ctx.input(|i| i.time);
        let replies: Vec<Reply> = match &app.git.channel {
            Some((_, rx)) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        for reply in replies {
            take_reply(app, ctx, reply);
        }
        // the folders of the open documents and of Folder as Workspace
        let mut dirs: Vec<PathBuf> = app
            .tabs
            .iter()
            .filter_map(|t| t.doc.path.as_deref()?.parent().map(Path::to_path_buf))
            .collect();
        dirs.extend(app.panels.folders.iter().cloned());
        for d in &dirs {
            app.git.ask_root(ctx, d);
        }
        // the active repository's status every few seconds
        if let Some(root) = current_root(app) {
            let last = app.git.polled.get(&root).copied().unwrap_or(f64::MIN);
            let every = if app.panels.is_open(crate::panels::Panel::Git) {
                3.0
            } else {
                10.0
            };
            if now - last > every {
                app.git.polled.insert(root.clone(), now);
                app.git.ask_status(ctx, &root);
            }
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(every));
        }
        // the marks of the documents in a repository
        for i in 0..app.tabs.len() {
            let Some(path) = app.tabs[i].doc.path.clone() else {
                continue;
            };
            if app.git.root_of(&path).is_none() {
                if app.tabs[i].view.git.is_some() {
                    app.tabs[i].view.git = None;
                }
                continue;
            }
            app.git.ask_base(ctx, &path);
            let tab = &app.tabs[i];
            let Some(base) = app.git.bases.get(&path).cloned() else {
                continue;
            };
            let key = (
                tab.doc.revision(),
                match &base {
                    Base::Text(b) => Arc::as_ptr(b) as usize,
                    Base::New => 1,
                    Base::Ignored => 2,
                },
            );
            if app.git.made.get(&tab.id) == Some(&key) {
                continue;
            }
            let small = tab.doc.len_bytes() < 4 << 20;
            let text = if small { tab.doc.text() } else { String::new() };
            // the merge conflicts, when the text changed
            if app.git.conflicts_made.get(&tab.id) != Some(&key.0) {
                let found = if small && text.contains("<<<<<<<") {
                    conflicts::find(text.split('\n'))
                } else {
                    Vec::new()
                };
                let id = tab.id;
                app.git.conflicts_made.insert(id, key.0);
                let tab = &mut app.tabs[i];
                tab.view.conflicts = (!found.is_empty()).then(|| Arc::new(found));
            }
            let tab = &app.tabs[i];
            // large files are left alone
            let marks = match &base {
                Base::Text(b) if small => Some(Arc::new(line_marks(b, &text))),
                // a file in a repository but never committed: all new
                Base::New if tab.doc.len_bytes() < 4 << 20 => {
                    let lines = tab.doc.len_lines();
                    Some(Arc::new((0..lines).map(|l| (l, LineMark::Added)).collect()))
                }
                _ => None,
            };
            let id = tab.id;
            app.tabs[i].view.git = marks;
            app.git.made.insert(id, key);
        }
        // a conflict's action clicked in the editor
        for i in 0..app.tabs.len() {
            if let Some((n, how)) = app.tabs[i].view.conflict_clicked.take() {
                resolve_conflict(app, i, n, how);
            }
        }
        // the changes of the files opened in the Git Panel
        if !app.git.expanded.is_empty() {
            if let Some(root) = current_root(app) {
                let wanted: Vec<(String, bool)> = app.git.expanded.iter().cloned().collect();
                for (path, staged) in wanted {
                    if !app
                        .git
                        .diffs
                        .contains_key(&(root.clone(), path.clone(), staged))
                    {
                        app.git.ask_diff(ctx, &root, &path, staged);
                    }
                }
            }
        }
        inline_blame(app, ctx, now);
    }
}

/// Inline blame: the caret line's author, date and commit summary, once
/// typing pauses.
#[cfg(not(target_arch = "wasm32"))]
fn inline_blame(app: &mut App, ctx: &egui::Context, now: f64) {
    let active = app.active.min(app.tabs.len() - 1);
    // only the active tab shows it
    for (i, t) in app.tabs.iter_mut().enumerate() {
        if i != active {
            t.view.git_blame = None;
        }
    }
    let tab = &app.tabs[active];
    let Some(path) = tab.doc.path.clone() else {
        app.tabs[active].view.git_blame = None;
        return;
    };
    let root = app.git.root_of(&path).map(Path::to_path_buf);
    let committed = matches!(app.git.bases.get(&path), Some(Base::Text(_)));
    let (Some(root), true, false) = (root, committed, app.git.blame_off) else {
        app.tabs[active].view.git_blame = None;
        return;
    };
    let (id, revision) = (tab.id, tab.doc.revision());
    let line = tab.doc.line_of(tab.doc.sel.caret);
    let changed = tab
        .view
        .git
        .as_ref()
        .and_then(|m| m.get(&line))
        .is_some_and(|m| *m != LineMark::Deleted);
    let blame = match app.git.blames.get(&id) {
        Some((r, b)) if *r == revision => Some(b.clone()),
        _ => None,
    };
    let shown = if changed {
        // a line changed since the last commit is the user's own
        Some((
            line,
            "You, uncommitted changes".to_string(),
            "Not committed yet".to_string(),
        ))
    } else {
        blame
            .as_ref()
            .and_then(|b| b.lines.get(line).cloned().flatten())
            .map(|c| {
                (
                    line,
                    blame::inline_text(&c, blame::now()),
                    blame::tooltip(&c),
                )
            })
    };
    // nothing to show on a multi-line selection
    let shown = shown.filter(|_| tab.doc.sel.is_empty() && !tab.doc.has_multiple());
    let big = tab.doc.len_bytes() >= 4 << 20;
    if app.tabs[active].view.git_blame != shown {
        app.tabs[active].view.git_blame = shown;
    }
    if blame.is_some() || big {
        return;
    }
    let tab = &app.tabs[active];
    // ask once the text has stayed the same for a moment
    match app.git.blame_wait {
        Some((t, r, since)) if t == id && r == revision => {
            if now - since >= 0.6 {
                let rel = path
                    .strip_prefix(&root)
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let bytes = tab.doc.to_bytes();
                app.git.ask_blame(ctx, &root, rel, id, revision, bytes);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(0.65 - (now - since)));
            }
        }
        _ => {
            app.git.blame_wait = Some((id, revision, now));
            ctx.request_repaint_after(std::time::Duration::from_millis(650));
        }
    }
}

/// Resolves conflict `n` of tab `i` as `how`.
fn resolve_conflict(app: &mut App, i: usize, n: usize, how: conflicts::Resolve) {
    let tab = &mut app.tabs[i];
    let Some(c) = tab.view.conflicts.as_ref().and_then(|l| l.get(n)).cloned() else {
        return;
    };
    if tab.view.read_only || c.end >= tab.doc.len_lines() {
        return;
    }
    let doc = &mut tab.doc;
    let keep: String = conflicts::kept(&c, how)
        .into_iter()
        .filter(|r| !r.is_empty())
        .map(|r| doc.slice(doc.line_start(r.start), doc.line_start(r.end)))
        .collect();
    let (from, to) = (doc.line_start(c.start), doc.line_full_end(c.end));
    // the last line of the document has no line ending to keep
    let keep = if to == doc.len_chars() && doc.line_full_end(c.end) == doc.line_end(c.end) {
        keep.strip_suffix('\n')
            .map(|k| k.strip_suffix('\r').unwrap_or(k))
            .unwrap_or(&keep)
            .to_string()
    } else {
        keep
    };
    doc.begin_undo_group();
    doc.replace_range(from, to, &keep);
    doc.end_undo_group();
    doc.set_caret(from, false);
    tab.view.reveal_caret = true;
    tab.view.focus = true;
}

#[cfg(not(target_arch = "wasm32"))]
fn take_reply(app: &mut App, ctx: &egui::Context, reply: Reply) {
    match reply {
        Reply::Root(dir, root) => {
            app.git.asked.remove(&format!("root {}", dir.display()));
            app.git.roots.insert(dir, root);
        }
        Reply::Base(file, base) => {
            app.git.asked.remove(&format!("base {}", file.display()));
            app.git.bases.insert(file, base);
        }
        Reply::Status(root, status) => {
            app.git.asked.remove(&format!("status {}", root.display()));
            match status {
                Some(s) => {
                    // a new commit: the committed texts are read again
                    let old = app.git.repos.get(&root).map(|o| o.oid.clone());
                    if old.is_some_and(|o| o != s.oid) {
                        forget_bases(app, &root);
                    }
                    // the changes shown in the Git Panel are read again
                    if app.git.repos.get(&root) != Some(&s) {
                        app.git.diffs.retain(|(r, _, _), _| r != &root);
                        app.git.branches.remove(&root);
                    }
                    app.git.repos.insert(root, s);
                }
                None => {
                    app.git.repos.remove(&root);
                }
            }
        }
        Reply::Blame(tab, revision, blame) => {
            app.git.asked.remove(&format!("blame {tab} {revision}"));
            if let Some(b) = blame {
                app.git.blames.insert(tab, (revision, Arc::new(b)));
            } else {
                // not blamed (a new file): an empty blame, so not asked again
                app.git
                    .blames
                    .insert(tab, (revision, Arc::new(blame::Blame::default())));
            }
        }
        Reply::Branches(root, list) => {
            app.git
                .asked
                .remove(&format!("branches {}", root.display()));
            app.git.branches.insert(root, list);
        }
        Reply::Diff(root, path, staged, diff) => {
            app.git
                .asked
                .remove(&format!("diff {} {path} {staged}", root.display()));
            app.git.diffs.insert((root, path, staged), diff);
        }
        Reply::Done {
            root,
            title,
            result,
            show,
        } => {
            app.git
                .asked
                .retain(|k| !k.starts_with(&format!("cmd {} ", root.display())));
            app.git.busy = app.git.busy.saturating_sub(1);
            match (result, show) {
                (Ok(out), Show::Tab(name, lang)) => {
                    if out.trim().is_empty() {
                        app.notify(ctx, format!("{title}: nothing to show"));
                    } else {
                        open_text(app, &name, &out, lang);
                    }
                }
                (Ok(out), Show::Notify) => {
                    let text = out.trim();
                    app.notify(ctx, format!("{title}: done"));
                    app.git.output = Some((
                        if text.is_empty() {
                            format!("{title}: done")
                        } else {
                            text.to_string()
                        },
                        false,
                    ));
                }
                (Err(e), _) => {
                    app.notify(ctx, format!("{title} failed"));
                    app.git.output = Some((e, true));
                }
            }
            forget_bases(app, &root);
            app.git.polled.remove(&root);
        }
    }
}

/// Reads the committed texts of a repository's files again.
#[cfg(not(target_arch = "wasm32"))]
fn forget_bases(app: &mut App, root: &Path) {
    app.git.bases.retain(|f, _| !f.starts_with(root));
    app.git.diffs.retain(|(r, _, _), _| r != root);
    app.git.blames.clear();
    app.git.branches.remove(root);
}

/// Opens `text` in a new read-only tab.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn open_text(app: &mut App, name: &str, text: &str, lang: Option<&str>) {
    let mut doc = nex_core::Document::new();
    doc.set_text(text);
    doc.mark_clean();
    app.push_tab(doc, name.to_string());
    let tab = app.tab();
    tab.view.read_only = true;
    let id = tab.id;
    if let Some(l) = lang.and_then(nex_core::lang::by_name) {
        app.lsp.chosen.insert(id, l);
    }
}

/// Runs a command of [`MENU`].
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_GIT_PANEL => app.panels.toggle(crate::panels::Panel::Git),
        CMD_GIT_NEXT_CHANGE | CMD_GIT_PREV_CHANGE => {
            let tab = app.tab();
            let Some(marks) = tab.view.git.clone() else {
                app.notify(ctx, "Git: no changes in this document");
                return;
            };
            let line = tab.doc.line_of(tab.doc.sel.caret);
            let starts = hunk_starts(&marks);
            let to = if id == CMD_GIT_NEXT_CHANGE {
                starts
                    .iter()
                    .copied()
                    .find(|&l| l > line)
                    .or(starts.first().copied())
            } else {
                starts
                    .iter()
                    .rev()
                    .copied()
                    .find(|&l| l < line)
                    .or(starts.last().copied())
            };
            match to {
                Some(l) => {
                    let l = l.min(tab.doc.len_lines().saturating_sub(1));
                    let pos = tab.doc.line_start(l);
                    tab.doc.set_caret(pos, false);
                    tab.view.reveal_caret = true;
                    tab.view.focus = true;
                }
                None => app.notify(ctx, "Git: no changes in this document"),
            }
        }
        CMD_GIT_INLINE_BLAME => {
            app.git.blame_off = !app.git.blame_off;
            if app.git.blame_off {
                for t in &mut app.tabs {
                    t.view.git_blame = None;
                }
            }
        }
        CMD_GIT_SWITCH_BRANCH => {
            if !app.panels.is_open(crate::panels::Panel::Git) {
                app.panels.toggle(crate::panels::Panel::Git);
            }
            app.git.picker = true;
            app.git.picker_new = true;
            app.git.picker_text.clear();
        }
        CMD_GIT_NEXT_CONFLICT | CMD_GIT_PREV_CONFLICT => {
            let tab = app.tab();
            let Some(list) = tab.view.conflicts.clone() else {
                app.notify(ctx, "Git: no merge conflicts in this document");
                return;
            };
            let line = tab.doc.line_of(tab.doc.sel.caret);
            let to = if id == CMD_GIT_NEXT_CONFLICT {
                list.iter().find(|c| c.start > line).or(list.first())
            } else {
                list.iter().rev().find(|c| c.end < line).or(list.last())
            };
            if let Some(c) = to {
                let pos = tab.doc.line_start(c.start);
                tab.doc.set_caret(pos, false);
                tab.view.reveal_caret = true;
                tab.view.focus = true;
            }
        }
        CMD_GIT_ACCEPT_CURRENT | CMD_GIT_ACCEPT_INCOMING | CMD_GIT_ACCEPT_BOTH => {
            let how = match id {
                CMD_GIT_ACCEPT_CURRENT => conflicts::Resolve::Current,
                CMD_GIT_ACCEPT_INCOMING => conflicts::Resolve::Incoming,
                _ => conflicts::Resolve::Both,
            };
            let i = app.active.min(app.tabs.len() - 1);
            let tab = &app.tabs[i];
            let line = tab.doc.line_of(tab.doc.sel.caret);
            let at = tab
                .view
                .conflicts
                .as_ref()
                .and_then(|l| l.iter().position(|c| (c.start..=c.end).contains(&line)));
            match at {
                Some(n) => resolve_conflict(app, i, n, how),
                None => app.notify(ctx, "Git: the caret is not in a merge conflict"),
            }
        }
        _ => run_repo_command(app, ctx, id),
    }
}

#[cfg(target_arch = "wasm32")]
fn run_repo_command(app: &mut App, ctx: &egui::Context, _id: i32) {
    app.notify(ctx, "Git is not available in the web app");
}

#[cfg(not(target_arch = "wasm32"))]
fn run_repo_command(app: &mut App, ctx: &egui::Context, id: i32) {
    let path = app.tab().doc.path.clone();
    let Some(root) = current_root(app) else {
        app.notify(ctx, "Git: the document is not in a git repository");
        return;
    };
    if id == CMD_GIT_REFRESH {
        app.git.bases.clear();
        app.git.roots.clear();
        app.git.polled.clear();
        app.git.made.clear();
        return;
    }
    if matches!(id, CMD_GIT_PULL | CMD_GIT_PUSH) {
        let (title, arg) = if id == CMD_GIT_PULL {
            ("Pull", "pull")
        } else {
            ("Push", "push")
        };
        app.git
            .command(ctx, &root, title, vec![arg.into()], Show::Notify);
        return;
    }
    let Some(path) = path.filter(|p| p.starts_with(&root)) else {
        app.notify(ctx, "Git: the document is not in a git repository");
        return;
    };
    let rel = path
        .strip_prefix(&root)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if matches!(id, CMD_GIT_STAGE_HUNK | CMD_GIT_UNSTAGE_HUNK) {
        if app.tab().doc.is_dirty() {
            app.notify(ctx, "Git: save the file first");
            return;
        }
        let line = {
            let doc = &app.tab().doc;
            doc.line_of(doc.sel.caret)
        };
        stage_at_line(app, ctx, &root, rel, line, id == CMD_GIT_UNSTAGE_HUNK);
        return;
    }
    if id == CMD_GIT_MARK_RESOLVED {
        if app.tab().doc.is_dirty() {
            app.notify(ctx, "Git: save the file first");
            return;
        }
        if app.tab().view.conflicts.is_some() {
            app.notify(ctx, "Git: the file still has conflict markers");
            return;
        }
        app.git.command(
            ctx,
            &root,
            "Mark as resolved",
            vec!["add".into(), "--".into(), rel],
            Show::Notify,
        );
        return;
    }
    let (title, args, show): (&str, Vec<&str>, Show) = match id {
        CMD_GIT_DIFF_FILE => (
            "Diff",
            vec!["diff", "HEAD", "--", &rel],
            Show::Tab(format!("{name}.diff"), Some("diff")),
        ),
        CMD_GIT_BLAME_FILE => (
            "Blame",
            vec!["blame", "--date=short", "--", &rel],
            Show::Tab(format!("{name} (blame)"), None),
        ),
        CMD_GIT_LOG_FILE => (
            "History",
            vec![
                "log",
                "--follow",
                "--stat",
                "--date=short",
                "-n",
                "200",
                "--",
                &rel,
            ],
            Show::Tab(format!("{name} (history)"), None),
        ),
        CMD_GIT_STAGE_FILE => ("Stage", vec!["add", "--", &rel], Show::Notify),
        CMD_GIT_UNSTAGE_FILE => (
            "Unstage",
            vec!["restore", "--staged", "--", &rel],
            Show::Notify,
        ),
        _ => return,
    };
    // diff of a file never committed: against nothing
    let args = if id == CMD_GIT_DIFF_FILE && matches!(app.git.bases.get(&path), Some(Base::New)) {
        vec![
            "diff",
            "--no-index",
            "--",
            if cfg!(windows) && !nex_core::wsl::is_wsl(&root) {
                "NUL"
            } else {
                "/dev/null"
            },
            &rel,
        ]
    } else {
        args
    };
    let args = args.into_iter().map(String::from).collect();
    app.git.command(ctx, &root, title, args, show);
}

/// Stages (or unstages) the change of file `rel` that line `line` (from 0)
/// is in.
#[cfg(not(target_arch = "wasm32"))]
fn stage_at_line(
    app: &mut App,
    ctx: &egui::Context,
    root: &Path,
    rel: String,
    line: usize,
    unstage: bool,
) {
    let root = root.to_path_buf();
    app.git.busy += 1;
    let key = format!("cmd {} hunk {rel}", root.display());
    app.git.spawn(ctx, key, move || {
        let title = if unstage {
            "Unstage change"
        } else {
            "Stage change"
        };
        let result = git(&root, &diff_args(&rel, unstage)).and_then(|out| {
            let diff = hunks::parse(&out);
            let at = diff
                .hunk_at_new_line(line)
                .ok_or_else(|| "No change at the caret".to_string())?;
            let patch = diff.patch(at).unwrap_or_default();
            let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
            if unstage {
                args.push("--reverse");
            }
            args.push("-");
            git_input(&root, &args, Some(patch.as_bytes()))
        });
        Reply::Done {
            root,
            title: title.into(),
            result,
            show: Show::Notify,
        }
    });
}

// ----- the Git Panel ---------------------------------------------------------

/// View > Git Panel: the branch, the staged and unstaged files, a commit
/// message and the commands for them.
pub fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
    if crate::platform::IS_WEB {
        ui.label("Git is not available in the web app.");
        return;
    }
    let Some(root) = current_root(app) else {
        ui.add_space(6.0);
        ui.label("The active document is not in a git repository.");
        ui.add_space(4.0);
        ui.label("Open a file from a repository, or add its folder in Folder as Workspace.");
        return;
    };
    let ctx = ui.ctx().clone();
    let status = app.git.repos.get(&root).cloned();
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string());
    let mut act = PanelActs::default();
    let mut picker_at = ui.min_rect().left_top() + egui::vec2(0.0, 24.0);
    let mut picker_toggled = false;
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.strong(&name);
        if let Some(s) = &status {
            let mut b = format!("⎇ {} ⏷", s.branch);
            if s.ahead > 0 {
                b.push_str(&format!(" ↑{}", s.ahead));
            }
            if s.behind > 0 {
                b.push_str(&format!(" ↓{}", s.behind));
            }
            let resp = ui
                .add(egui::Button::new(b).frame(false))
                .on_hover_text(match &s.upstream {
                    Some(u) => format!("Tracking {u}\nClick to switch or create a branch"),
                    None => "No upstream branch\nClick to switch or create a branch".to_string(),
                });
            picker_at = resp.rect.left_bottom();
            if resp.clicked() {
                app.git.picker = !app.git.picker;
                app.git.picker_text.clear();
                picker_toggled = true;
            }
        }
        if app.git.busy > 0 {
            ui.spinner();
        }
    });
    ui.horizontal(|ui| {
        if ui.button("⟳").on_hover_text("Refresh").clicked() {
            app.git.polled.remove(&root);
            app.git.diffs.retain(|(r, _, _), _| r != &root);
        }
        if ui.button("Pull").clicked() {
            act.run = Some(("Pull", vec!["pull".into()]));
        }
        if ui.button("Push").clicked() {
            act.run = Some(("Push", vec!["push".into()]));
        }
        if ui.button("Fetch").clicked() {
            act.run = Some(("Fetch", vec!["fetch".into()]));
        }
    });
    let files = status.as_ref().map(|s| s.files.clone()).unwrap_or_default();
    let conflicted: Vec<&FileStatus> = files.iter().filter(|f| f.conflicted()).collect();
    // a merge, rebase, cherry-pick or revert stopped for conflicts
    if let Some(op) = status.as_ref().and_then(|s| s.operation) {
        ui.add_space(2.0);
        egui::Frame::group(ui.style())
            .fill(egui::Color32::from_rgb(0xE0, 0x90, 0x10).gamma_multiply(0.15))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let what = match op {
                    "rebase" => "Rebase",
                    "cherry-pick" => "Cherry-pick",
                    "revert" => "Revert",
                    _ => "Merge",
                };
                ui.label(if conflicted.is_empty() {
                    format!("{what} in progress: every conflict is resolved")
                } else {
                    format!(
                        "{what} in progress: {} file{} with conflicts",
                        conflicted.len(),
                        if conflicted.len() == 1 { "" } else { "s" }
                    )
                });
                ui.horizontal(|ui| {
                    let cont = ui
                        .add_enabled(conflicted.is_empty(), egui::Button::new("Continue"))
                        .on_hover_text(if op == "merge" {
                            "Commit the merge"
                        } else {
                            "Go on with the next commit"
                        });
                    if cont.clicked() {
                        act.run = Some(if op == "merge" {
                            ("Merge", vec!["commit".into(), "--no-edit".into()])
                        } else {
                            ("Continue", vec![op.into(), "--continue".into()])
                        });
                    }
                    if ui
                        .button("Abort")
                        .on_hover_text(format!("Stop the {op} and go back to where it started"))
                        .clicked()
                    {
                        act.run = Some(("Abort", vec![op.into(), "--abort".into()]));
                    }
                });
            });
    }
    ui.add_space(2.0);
    ui.add(
        egui::TextEdit::multiline(&mut app.git.message)
            .hint_text("Commit message")
            .desired_rows(3)
            .desired_width(f32::INFINITY),
    );
    let staged: Vec<&FileStatus> = files
        .iter()
        .filter(|f| f.staged() && !f.conflicted())
        .collect();
    let changed: Vec<&FileStatus> = files
        .iter()
        .filter(|f| f.unstaged() && !f.conflicted())
        .collect();
    let has_message = !app.git.message.trim().is_empty();
    ui.horizontal(|ui| {
        let commit = ui
            .add_enabled(
                has_message && !staged.is_empty() && conflicted.is_empty(),
                egui::Button::new("Commit"),
            )
            .on_hover_text("Commit the staged changes");
        if commit.clicked() {
            act.run = Some((
                "Commit",
                vec!["commit".into(), "-m".into(), app.git.message.trim().into()],
            ));
        }
        let all = ui
            .add_enabled(
                has_message && !changed.is_empty() && conflicted.is_empty(),
                egui::Button::new("Commit All"),
            )
            .on_hover_text("Stage every change, new files too, and commit");
        if all.clicked() {
            act.run = Some(("Commit All", Vec::new()));
        }
    });
    if let Some((text, error)) = &app.git.output {
        let colour = if *error {
            egui::Color32::from_rgb(0xD0, 0x30, 0x30)
        } else {
            app.theme.text
        };
        let short: String = text.lines().take(4).collect::<Vec<_>>().join("\n");
        ui.add(egui::Label::new(egui::RichText::new(short).small().color(colour)).wrap())
            .on_hover_text(text.as_str());
    }
    ui.separator();
    let open_tabs: HashMap<PathBuf, bool> = app
        .tabs
        .iter()
        .filter_map(|t| Some((t.doc.path.clone()?, t.view.conflicts.is_some())))
        .collect();
    egui::ScrollArea::vertical()
        .id_salt("git_files")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !conflicted.is_empty() {
                ui.strong(format!("Merge Conflicts ({})", conflicted.len()));
                for f in &conflicted {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("!")
                                .monospace()
                                .strong()
                                .color(egui::Color32::from_rgb(0xE0, 0x60, 0x00)),
                        );
                        let file = f.path.rsplit('/').next().unwrap_or(&f.path);
                        let resp = ui
                            .add(
                                egui::Label::new(file)
                                    .sense(egui::Sense::click())
                                    .truncate(),
                            )
                            .on_hover_text(format!(
                                "{}\nClick to open and resolve its conflicts",
                                f.path
                            ));
                        if resp.clicked() {
                            act.open = Some((root.join(&f.path), None));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let markers = open_tabs.get(&root.join(&f.path)) == Some(&true);
                            let tip = if markers {
                                "The file still has conflict markers"
                            } else {
                                "Mark as resolved (stage the file)"
                            };
                            if ui.small_button("✓").on_hover_text(tip).clicked() {
                                act.run = Some((
                                    "Mark as resolved",
                                    vec!["add".into(), "--".into(), f.path.clone()],
                                ));
                            }
                        });
                    });
                }
                ui.add_space(6.0);
            }
            file_section(app, ui, &root, "Staged Changes", &staged, true, &mut act);
            file_section(app, ui, &root, "Changes", &changed, false, &mut act);
            if status.is_none() {
                ui.spinner();
            }
        });
    if app.git.picker {
        let fresh = picker_toggled || std::mem::take(&mut app.git.picker_new);
        branch_picker(app, &ctx, &root, picker_at, fresh, &mut act);
    }
    if let Some((p, line)) = act.open {
        app.open_path(&p);
        if let Some(line) = line {
            if app.tab().doc.path.as_deref() == Some(p.as_path()) {
                let tab = app.tab();
                let l = line.min(tab.doc.len_lines().saturating_sub(1));
                let pos = tab.doc.line_start(l);
                tab.doc.set_caret(pos, false);
                tab.view.reveal_caret = true;
                tab.view.focus = true;
            }
        }
    }
    if let Some(key) = act.toggle {
        if !app.git.expanded.remove(&key) {
            app.git.expanded.insert(key);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some((patch, staged)) = act.apply {
            app.git.apply_hunk(&ctx, &root, patch, staged);
        }
        if let Some(rel) = act.diff {
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
            let untracked = files.iter().any(|f| f.path == rel && f.worktree == '?');
            let args: Vec<String> = if untracked {
                let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
                vec![
                    "diff".into(),
                    "--no-index".into(),
                    "--".into(),
                    null.into(),
                    rel.clone(),
                ]
            } else {
                vec!["diff".into(), "HEAD".into(), "--".into(), rel.clone()]
            };
            app.git.command(
                &ctx,
                &root,
                "Diff",
                args,
                Show::Tab(format!("{name}.diff"), Some("diff")),
            );
        }
        if let Some((title, args)) = act.run {
            if title == "Commit All" {
                // stage everything first, then commit
                let message = app.git.message.trim().to_string();
                let root2 = root.clone();
                app.git.busy += 1;
                app.git.spawn(
                    &ctx,
                    format!("cmd {} commit-all", root.display()),
                    move || {
                        let result = git(&root2, &["add", "-A"])
                            .and_then(|_| git(&root2, &["commit", "-m", &message]));
                        Reply::Done {
                            root: root2,
                            title: "Commit".into(),
                            result,
                            show: Show::Notify,
                        }
                    },
                );
                app.git.message.clear();
            } else {
                if title == "Commit" {
                    app.git.message.clear();
                }
                if matches!(title, "Switch branch" | "Create branch") {
                    app.git.picker = false;
                }
                app.git.command(&ctx, &root, title, args, Show::Notify);
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ctx, act.diff, act.run, act.apply);
}

/// What the Git Panel's clicks ask for, done once it is drawn.
#[derive(Default)]
struct PanelActs {
    /// A git command: its title and arguments.
    run: Option<(&'static str, Vec<String>)>,
    /// A file to open, at a line.
    open: Option<(PathBuf, Option<usize>)>,
    /// The diff of a file in a tab.
    diff: Option<String>,
    /// A hunk to stage (false) or unstage (true): its patch.
    apply: Option<(String, bool)>,
    /// A file whose changes to show or hide (path, staged).
    toggle: Option<(String, bool)>,
}

/// A list of the Git Panel: the staged or the unstaged files, each with
/// its changes (hunks) to stage or unstage one by one.
fn file_section(
    app: &App,
    ui: &mut egui::Ui,
    root: &Path,
    title: &str,
    list: &[&FileStatus],
    staged: bool,
    act: &mut PanelActs,
) {
    ui.horizontal(|ui| {
        ui.strong(format!("{title} ({})", list.len()));
        if !list.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (label, tip) = if staged {
                    ("−", "Unstage all")
                } else {
                    ("+", "Stage all")
                };
                if ui.small_button(label).on_hover_text(tip).clicked() {
                    act.run = Some(if staged {
                        ("Unstage", vec!["reset".into(), "-q".into()])
                    } else {
                        ("Stage", vec!["add".into(), "-A".into()])
                    });
                }
            });
        }
    });
    for f in list {
        let code = if staged { f.index } else { f.worktree };
        let (letter, colour) = match code {
            'A' | '?' => (
                if code == '?' { "U" } else { "A" },
                egui::Color32::from_rgb(0x2E, 0xA0, 0x43),
            ),
            'D' => ("D", egui::Color32::from_rgb(0xD0, 0x40, 0x40)),
            'R' => ("R", egui::Color32::from_rgb(0x40, 0x80, 0xE0)),
            _ => ("M", egui::Color32::from_rgb(0xD0, 0x90, 0x10)),
        };
        let key = (f.path.clone(), staged);
        let expanded = app.git.expanded.contains(&key);
        // an untracked file has no diff to take apart
        let can_expand = code != '?';
        ui.horizontal(|ui| {
            if can_expand {
                let arrow = if expanded { "⏷" } else { "⏵" };
                if ui
                    .add(egui::Button::new(egui::RichText::new(arrow).small()).frame(false))
                    .on_hover_text(if expanded {
                        "Hide the changes"
                    } else {
                        "Show the changes, to stage or unstage them one by one"
                    })
                    .clicked()
                {
                    act.toggle = Some(key.clone());
                }
            } else {
                ui.add_space(14.0);
            }
            ui.label(
                egui::RichText::new(letter)
                    .monospace()
                    .strong()
                    .color(colour),
            );
            let file = f.path.rsplit('/').next().unwrap_or(&f.path);
            let dir = f
                .path
                .strip_suffix(file)
                .unwrap_or("")
                .trim_end_matches('/');
            let resp = ui
                .add(
                    egui::Label::new(file)
                        .sense(egui::Sense::click())
                        .truncate(),
                )
                .on_hover_text(format!(
                    "{}\nClick to open, double-click for the diff",
                    f.path
                ));
            if resp.double_clicked() {
                act.diff = Some(f.path.clone());
            } else if resp.clicked() && code != 'D' {
                act.open = Some((root.join(&f.path), None));
            }
            if !dir.is_empty() {
                ui.label(egui::RichText::new(dir).small().weak());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (label, tip) = if staged {
                    ("−", "Unstage")
                } else {
                    ("+", "Stage")
                };
                if ui.small_button(label).on_hover_text(tip).clicked() {
                    act.run = Some(if staged {
                        (
                            "Unstage",
                            vec![
                                "restore".into(),
                                "--staged".into(),
                                "--".into(),
                                f.path.clone(),
                            ],
                        )
                    } else {
                        ("Stage", vec!["add".into(), "--".into(), f.path.clone()])
                    });
                }
            });
        });
        if expanded && can_expand {
            hunks_ui(app, ui, root, f, staged, act);
        }
    }
    ui.add_space(6.0);
}

/// The hunks of a file opened in the Git Panel, each with a button that
/// stages or unstages it alone.
fn hunks_ui(
    app: &App,
    ui: &mut egui::Ui,
    root: &Path,
    f: &FileStatus,
    staged: bool,
    act: &mut PanelActs,
) {
    let Some(diff) = app
        .git
        .diffs
        .get(&(root.to_path_buf(), f.path.clone(), staged))
    else {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.spinner();
        });
        return;
    };
    let indent = 20.0;
    if diff.binary {
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new("Binary file").small().weak());
        });
        return;
    }
    if diff.hunks.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new("No changes to show").small().weak());
        });
        return;
    }
    let green = egui::Color32::from_rgb(0x2E, 0xA0, 0x43);
    let red = egui::Color32::from_rgb(0xD0, 0x40, 0x40);
    for (i, h) in diff.hunks.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(indent);
            let head = format!(
                "Lines {}–{}  +{} −{}",
                h.new.0,
                h.new.0 + h.new.1.saturating_sub(1),
                h.added(),
                h.removed()
            );
            let resp = ui
                .add(
                    egui::Label::new(egui::RichText::new(head).small().strong())
                        .sense(egui::Sense::click()),
                )
                .on_hover_text(format!("{}\nClick to go to the change", h.header));
            if resp.clicked() && f.worktree != 'D' {
                act.open = Some((root.join(&f.path), Some(h.new.0.saturating_sub(1))));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (label, tip) = if staged {
                    ("− Unstage", "Unstage this change alone")
                } else {
                    ("+ Stage", "Stage this change alone")
                };
                if ui.small_button(label).on_hover_text(tip).clicked() {
                    if let Some(p) = diff.patch(i) {
                        act.apply = Some((p, staged));
                    }
                }
            });
        });
        const MAX: usize = 30;
        let font = egui::FontId::monospace(11.0);
        ui.horizontal(|ui| {
            ui.add_space(indent);
            egui::Frame::new()
                .fill(app.theme.text.gamma_multiply(0.04))
                .inner_margin(egui::Margin::same(3))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for l in h.lines.iter().take(MAX) {
                            let colour = match l.chars().next() {
                                Some('+') => green,
                                Some('-') => red,
                                _ => app.theme.text.gamma_multiply(0.6),
                            };
                            let shown: String = l.chars().take(300).collect();
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(shown).font(font.clone()).color(colour),
                                )
                                .truncate(),
                            );
                        }
                        if h.lines.len() > MAX {
                            ui.label(
                                egui::RichText::new(format!(
                                    "… {} more lines",
                                    h.lines.len() - MAX
                                ))
                                .font(font.clone())
                                .weak(),
                            );
                        }
                    });
                });
        });
        ui.add_space(2.0);
    }
}

/// The branch picker: a list of the branches under the branch's name, a
/// filter, and the creation of a new branch from the text typed.
fn branch_picker(
    app: &mut App,
    ctx: &egui::Context,
    root: &Path,
    at: egui::Pos2,
    just_opened: bool,
    act: &mut PanelActs,
) {
    #[cfg(not(target_arch = "wasm32"))]
    if !app.git.branches.contains_key(root) {
        app.git.ask_branches(ctx, root);
    }
    let list = app.git.branches.get(root).cloned();
    let filter = app.git.picker_text.trim().to_lowercase();
    let mut close = false;
    let area = egui::Area::new(egui::Id::unique("git_branch_picker"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(300.0);
                let te = ui.add(
                    egui::TextEdit::singleline(&mut app.git.picker_text)
                        .hint_text("Find a branch, or name a new one")
                        .desired_width(f32::INFINITY),
                );
                if just_opened || !te.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    te.request_focus();
                }
                let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let typed = app.git.picker_text.trim().to_string();
                let Some(list) = list else {
                    ui.spinner();
                    return;
                };
                let shown: Vec<&branches::Branch> = list
                    .iter()
                    .filter(|b| filter.is_empty() || b.name.to_lowercase().contains(&filter))
                    .collect();
                let exists = list.iter().any(|b| !b.remote && b.name == typed);
                let mut chosen: Option<&branches::Branch> = None;
                if !typed.is_empty() && !exists {
                    let valid = branches::valid_name(&typed);
                    let create = ui
                        .add_enabled(
                            valid,
                            egui::Button::new(format!("＋ Create branch \"{typed}\"")),
                        )
                        .on_hover_text(
                            "Create the branch from the current commit and switch to it",
                        );
                    if create.clicked() || (enter && valid && shown.is_empty()) {
                        act.run = Some((
                            "Create branch",
                            vec!["switch".into(), "-c".into(), typed.clone()],
                        ));
                    }
                    ui.separator();
                }
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .min_scrolled_height((shown.len() as f32 * 24.0 + 24.0).min(320.0))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let mut remote_header = false;
                        for b in &shown {
                            if b.remote && !remote_header {
                                remote_header = true;
                                ui.label(egui::RichText::new("Remote branches").small().weak());
                            }
                            let mut label = egui::text::LayoutJob::default();
                            let normal = egui::TextFormat::simple(
                                egui::TextStyle::Body.resolve(ui.style()),
                                ui.visuals().text_color(),
                            );
                            let weak = egui::TextFormat::simple(
                                egui::TextStyle::Small.resolve(ui.style()),
                                ui.visuals().weak_text_color(),
                            );
                            label.append(if b.head { "✓ " } else { "   " }, 0.0, normal.clone());
                            label.append(&b.name, 0.0, normal);
                            label.append(&format!("   {}", b.when), 0.0, weak);
                            let resp = ui
                                .add(egui::Button::selectable(b.head, label).truncate())
                                .on_hover_text(if b.subject.is_empty() {
                                    b.name.clone()
                                } else {
                                    format!("{}\n{}", b.name, b.subject)
                                });
                            if resp.clicked() && !b.head {
                                chosen = Some(b);
                            }
                        }
                        if shown.is_empty() && typed.is_empty() {
                            ui.label(egui::RichText::new("No branches").weak());
                        }
                    });
                if enter && chosen.is_none() && act.run.is_none() {
                    chosen = shown.first().copied().filter(|b| !b.head);
                }
                if let Some(b) = chosen {
                    let args: Vec<String> = if !b.remote {
                        vec!["switch".into(), b.name.clone()]
                    } else {
                        let local = branches::local_name(&b.name);
                        if list.iter().any(|l| !l.remote && l.name == local) {
                            vec!["switch".into(), local.to_string()]
                        } else {
                            vec!["switch".into(), "--track".into(), b.name.clone()]
                        }
                    };
                    act.run = Some(("Switch branch", args));
                }
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    let outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !area.response.rect.contains(p))
    });
    if outside && !just_opened {
        close = true;
    }
    if close {
        app.git.picker = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_of_changed_lines() {
        let base = "a\nb\nc\nd\n";
        let now = "a\nB\nc\nnew\nd\n";
        let m = line_marks(base, now);
        assert_eq!(m.get(&1), Some(&LineMark::Modified));
        assert_eq!(m.get(&3), Some(&LineMark::Added));
        assert_eq!(m.get(&0), None);
        let m = line_marks(base, "a\nd\n");
        assert_eq!(m.get(&1), Some(&LineMark::Deleted));
        assert_eq!(m.len(), 1);
        // CRLF against LF is no change
        assert!(line_marks(base, "a\r\nb\r\nc\r\nd\r\n").is_empty());
    }

    #[test]
    fn hunks() {
        let m: Marks = [
            (2, LineMark::Added),
            (3, LineMark::Added),
            (7, LineMark::Modified),
        ]
        .into_iter()
        .collect();
        assert_eq!(hunk_starts(&m), vec![2, 7]);
    }

    /// A repository of its own in the temporary folder, with one commit
    /// of `a.txt`.
    #[cfg(not(target_arch = "wasm32"))]
    fn repo(name: &str, text: &str) -> Option<PathBuf> {
        let dir = std::env::temp_dir().join(format!("nex-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        git(&dir, &["init", "-q", "-b", "main"]).ok()?;
        git(&dir, &["config", "user.name", "Ada"]).ok()?;
        git(&dir, &["config", "user.email", "ada@example.com"]).ok()?;
        git(&dir, &["config", "core.autocrlf", "false"]).ok()?;
        std::fs::write(dir.join("a.txt"), text).ok()?;
        git(&dir, &["add", "a.txt"]).ok()?;
        git(&dir, &["commit", "-q", "-m", "First"]).ok()?;
        Some(dir)
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn stage_and_unstage_one_hunk() {
        let base: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let Some(dir) = repo("hunks", &base) else {
            return; // no git here
        };
        let now = base
            .replace("line 2\n", "line two\n")
            .replace("line 25\n", "line 25\nnew line\n");
        std::fs::write(dir.join("a.txt"), &now).unwrap();
        let d = hunks::parse(&git(&dir, &diff_args("a.txt", false)).unwrap());
        assert_eq!(d.hunks.len(), 2);
        assert_eq!(d.hunk_at_new_line(25), Some(1));
        // stage the second change alone
        let patch = d.patch(1).unwrap();
        git_input(&dir, &["apply", "--cached", "-"], Some(patch.as_bytes())).unwrap();
        let staged = git(&dir, &["diff", "--cached"]).unwrap();
        assert!(staged.contains("+new line"));
        assert!(!staged.contains("line two"));
        let left = hunks::parse(&git(&dir, &diff_args("a.txt", false)).unwrap());
        assert_eq!(left.hunks.len(), 1);
        // and unstage it again
        let s = hunks::parse(&git(&dir, &diff_args("a.txt", true)).unwrap());
        let patch = s.patch(0).unwrap();
        git_input(
            &dir,
            &["apply", "--cached", "--reverse", "-"],
            Some(patch.as_bytes()),
        )
        .unwrap();
        assert!(git(&dir, &["diff", "--cached"]).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn blame_of_unsaved_text() {
        let Some(dir) = repo("blame", "one\ntwo\n") else {
            return;
        };
        // the text in the editor, not the file: a line added at the top
        let out = git_input(
            &dir,
            &["blame", "--porcelain", "--contents", "-", "--", "a.txt"],
            Some(b"zero\none\ntwo\n"),
        )
        .unwrap();
        let b = blame::parse(&out);
        assert_eq!(b.lines.len(), 3);
        assert!(b.lines[0].as_ref().unwrap().uncommitted());
        let c = b.lines[1].as_ref().unwrap();
        assert_eq!((c.author.as_str(), c.summary.as_str()), ("Ada", "First"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn merge_conflicts() {
        let Some(dir) = repo("merge", "a\nb\nc\n") else {
            return;
        };
        git(&dir, &["switch", "-q", "-c", "feature"]).unwrap();
        std::fs::write(dir.join("a.txt"), "a\nfeature\nc\n").unwrap();
        git(&dir, &["commit", "-qam", "Feature"]).unwrap();
        git(&dir, &["switch", "-q", "main"]).unwrap();
        std::fs::write(dir.join("a.txt"), "a\nmain\nc\n").unwrap();
        git(&dir, &["commit", "-qam", "Main"]).unwrap();
        assert!(git(&dir, &["merge", "feature"]).is_err());
        assert_eq!(operation(&dir), Some("merge"));
        let s = parse_status(&git(&dir, &["status", "--porcelain=v2", "--branch", "-z"]).unwrap());
        assert!(s.files[0].conflicted());
        let text = std::fs::read_to_string(dir.join("a.txt")).unwrap();
        let c = conflicts::find(text.split('\n'));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].theirs, "feature");
        let fixed = conflicts::resolve_text(&text, &c[0], conflicts::Resolve::Both);
        assert_eq!(fixed, "a\nmain\nfeature\nc\n");
        std::fs::write(dir.join("a.txt"), fixed).unwrap();
        git(&dir, &["add", "a.txt"]).unwrap();
        git(&dir, &["commit", "--no-edit"]).unwrap();
        assert_eq!(operation(&dir), None);
        // the branches, the one checked out first
        let list = branches::parse(
            &git(
                &dir,
                &[
                    "for-each-ref",
                    "--sort=-committerdate",
                    branches::FORMAT,
                    "refs/heads",
                ],
            )
            .unwrap(),
        );
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|b| b.name == "main" && b.head));
        assert!(list.iter().any(|b| b.name == "feature" && !b.head));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_v2() {
        let out = "# branch.oid 1234\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aa bb src/a.rs\0\
1 A. N... 000000 100644 100644 00 cc new file.txt\0\
2 R. N... 100644 100644 100644 aa bb R100 b.rs\0old.rs\0\
? notes.md\0";
        let s = parse_status(out);
        assert_eq!(s.branch, "main");
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (2, 1));
        assert_eq!(s.files.len(), 4);
        assert_eq!(s.files[0].path, "src/a.rs");
        assert!(s.files[0].unstaged() && !s.files[0].staged());
        assert_eq!(s.files[1].path, "new file.txt");
        assert!(s.files[1].staged());
        assert_eq!(s.files[2].path, "b.rs");
        assert_eq!(s.files[3].path, "notes.md");
        assert_eq!(s.files[3].worktree, '?');
    }

    /// git on a server, against a local sshd (`NOTEPADEX_SFTP_TEST`).
    #[test]
    fn remote_git() {
        let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
            return;
        };
        let server = nex_core::ssh::Server::parse(&target).unwrap();
        // the same cache as crate::remote's test, which runs beside it
        let cache = std::env::temp_dir().join(format!("nex-remote-cache-{}", std::process::id()));
        std::env::set_var("NOTEPADEX_SFTP_CACHE", &cache);
        let home = nex_core::ssh::run(&server, "pwd")
            .unwrap()
            .trim()
            .to_string();
        let dir = format!("{home}/nex remote git");
        nex_core::ssh::run(
            &server,
            &format!(
                "rm -rf {0} && mkdir -p {0} && cd {0} && echo a > a.txt && git init -q -b main && git -c user.name=A -c user.email=a@b add -A && git -c user.name=A -c user.email=a@b commit -qm first && echo b >> a.txt",
                nex_core::ssh::quote(&dir)
            ),
        )
        .unwrap();
        let local = nex_core::ssh::local_of(&server, &dir);
        let top = git(&local, &["rev-parse", "--show-toplevel"]).unwrap();
        assert_eq!(top.trim(), dir);
        let s =
            parse_status(&git(&local, &["status", "--porcelain=v2", "--branch", "-z"]).unwrap());
        assert_eq!(s.branch, "main");
        let d = hunks::parse(&git(&local, &diff_args("a.txt", false)).unwrap());
        assert_eq!(d.hunks.len(), 1);
        // input on standard input (blame --contents -)
        let blame = git_input(
            &local,
            &["blame", "--porcelain", "--contents", "-", "--", "a.txt"],
            Some(b"a\nchanged\n"),
        )
        .unwrap();
        assert!(blame.contains("changed"));
        assert_eq!(operation(&local), None);
        let _ = nex_core::ssh::run(&server, &format!("rm -rf {}", nex_core::ssh::quote(&dir)));
    }
}
