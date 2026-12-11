//! Beyond Notepad++: git, as Zed and VS Code have it. The lines changed
//! since the last commit are marked in the margin, the branch is shown in
//! the status bar, and View > Git Panel stages, commits, pulls and pushes.
//!
//! The `git` program does the work, on threads of their own, so the editor
//! never waits for it. The web app has no git.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use std::collections::{BTreeMap, HashMap};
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
pub const CMD_GIT_FIRST: i32 = CMD_GIT_PANEL;
pub const CMD_GIT_LAST: i32 = CMD_GIT_PREV_CHANGE;

/// View > Git: its entries (a separator is "-").
pub const MENU: &[(&str, i32)] = &[
    ("Git Panel", CMD_GIT_PANEL),
    ("-", 0),
    ("Next Change", CMD_GIT_NEXT_CHANGE),
    ("Previous Change", CMD_GIT_PREV_CHANGE),
    ("-", 0),
    ("Diff of Current File", CMD_GIT_DIFF_FILE),
    ("Blame of Current File", CMD_GIT_BLAME_FILE),
    ("History of Current File", CMD_GIT_LOG_FILE),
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
    /// Commands running.
    pub busy: usize,
    /// The Git Panel's commit message.
    pub message: String,
    /// The last command's output, shown in the Git Panel.
    pub output: Option<(String, bool)>,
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
    // A folder inside WSL: the distro's git, which sees Linux paths, file
    // modes and line endings, and owns the files (Git for Windows calls a
    // repository of \\wsl.localhost "dubious ownership" and is slow there).
    let mut command = match nex_core::wsl::locate(dir) {
        Some((distro, linux)) => {
            let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            args.insert(0, "GIT_OPTIONAL_LOCKS=0".into());
            args.insert(0, "GIT_TERMINAL_PROMPT=0".into());
            args.insert(2, "git".into());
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
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let out = command.output().map_err(|e| format!("git: {e}"))?;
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
                    None => std::fs::canonicalize(&r).unwrap_or_else(|_| PathBuf::from(r)),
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
            .map(|o| parse_status(&o));
            Reply::Status(root, status)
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
            // large files are left alone
            let marks = match &base {
                Base::Text(b) if tab.doc.len_bytes() < 4 << 20 => {
                    Some(Arc::new(line_marks(b, &tab.doc.text())))
                }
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
    }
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
                    app.git.repos.insert(root, s);
                }
                None => {
                    app.git.repos.remove(&root);
                }
            }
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
    let mut run: Option<(&'static str, Vec<String>)> = None;
    let mut open: Option<PathBuf> = None;
    let mut diff: Option<String> = None;
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.strong(&name);
        if let Some(s) = &status {
            let mut b = format!("⎇ {}", s.branch);
            if s.ahead > 0 {
                b.push_str(&format!(" ↑{}", s.ahead));
            }
            if s.behind > 0 {
                b.push_str(&format!(" ↓{}", s.behind));
            }
            ui.label(b).on_hover_text(match &s.upstream {
                Some(u) => format!("Tracking {u}"),
                None => "No upstream branch".to_string(),
            });
        }
        if app.git.busy > 0 {
            ui.spinner();
        }
    });
    ui.horizontal(|ui| {
        if ui.button("⟳").on_hover_text("Refresh").clicked() {
            app.git.polled.remove(&root);
        }
        if ui.button("Pull").clicked() {
            run = Some(("Pull", vec!["pull".into()]));
        }
        if ui.button("Push").clicked() {
            run = Some(("Push", vec!["push".into()]));
        }
        if ui.button("Fetch").clicked() {
            run = Some(("Fetch", vec!["fetch".into()]));
        }
    });
    ui.add_space(2.0);
    ui.add(
        egui::TextEdit::multiline(&mut app.git.message)
            .hint_text("Commit message")
            .desired_rows(3)
            .desired_width(f32::INFINITY),
    );
    let files = status.as_ref().map(|s| s.files.clone()).unwrap_or_default();
    let staged: Vec<&FileStatus> = files.iter().filter(|f| f.staged()).collect();
    let changed: Vec<&FileStatus> = files.iter().filter(|f| f.unstaged()).collect();
    let has_message = !app.git.message.trim().is_empty();
    ui.horizontal(|ui| {
        let commit = ui
            .add_enabled(
                has_message && !staged.is_empty(),
                egui::Button::new("Commit"),
            )
            .on_hover_text("Commit the staged changes");
        if commit.clicked() {
            run = Some((
                "Commit",
                vec!["commit".into(), "-m".into(), app.git.message.trim().into()],
            ));
        }
        let all = ui
            .add_enabled(
                has_message && !changed.is_empty(),
                egui::Button::new("Commit All"),
            )
            .on_hover_text("Stage every change, new files too, and commit");
        if all.clicked() {
            run = Some(("Commit All", Vec::new()));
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
    egui::ScrollArea::vertical()
        .id_salt("git_files")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut section = |ui: &mut egui::Ui,
                               title: &str,
                               list: &[&FileStatus],
                               staged: bool| {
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
                                run = Some(if staged {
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
                        'U' => ("!", egui::Color32::from_rgb(0xE0, 0x60, 0x00)),
                        _ => ("M", egui::Color32::from_rgb(0xD0, 0x90, 0x10)),
                    };
                    ui.horizontal(|ui| {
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
                            diff = Some(f.path.clone());
                        } else if resp.clicked() && code != 'D' {
                            open = Some(root.join(&f.path));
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
                                run = Some(if staged {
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
                }
                ui.add_space(6.0);
            };
            section(ui, "Staged Changes", &staged, true);
            section(ui, "Changes", &changed, false);
            if status.is_none() {
                ui.spinner();
            }
        });
    if let Some(p) = open {
        app.open_path(&p);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(rel) = diff {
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
        if let Some((title, args)) = run {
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
                app.git.command(&ctx, &root, title, args, Show::Notify);
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ctx, diff, run);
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
}
