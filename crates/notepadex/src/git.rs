//! Beyond Notepad++: git, as Zed and VS Code have it. The lines changed
//! since the last commit are marked in the margin, the branch is shown in
//! the status bar, and View > Git Panel stages, commits, pulls and pushes,
//! rebases, resets and tags, and undoes the last of these.
//!
//! The `git` program does the work, on threads of their own, so the editor
//! never waits for it. The web app has no git.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

pub mod blame;
pub mod branches;
pub mod conflicts;
pub mod dialogs;
#[cfg(not(target_arch = "wasm32"))]
pub mod github;
#[cfg(target_arch = "wasm32")]
#[path = "git/github_web.rs"]
pub mod github;
pub mod graph;
pub mod hunks;
pub mod ops;
pub mod permalink;
pub mod rebase;
pub mod refs;
pub mod stash;
pub mod undo;
#[cfg(not(target_arch = "wasm32"))]
mod watch;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod watch_tests;

use crate::app::App;
use crate::motion::UiExt as _;
use crate::roles::roles;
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
pub const CMD_GIT_COPY_PERMALINK: i32 = 900_321;
pub const CMD_GIT_OPEN_ON_REMOTE: i32 = 900_322;
pub const CMD_GIT_HISTORY: i32 = 900_323;
pub const CMD_GIT_STASHES: i32 = 900_324;
pub const CMD_GIT_STASH: i32 = 900_325;
pub const CMD_GIT_STASH_POP: i32 = 900_326;
pub const CMD_GIT_REBASE: i32 = 900_340;
pub const CMD_GIT_UNDO: i32 = 900_341;
pub const CMD_GIT_RESET: i32 = 900_342;
pub const CMD_GIT_TAGS: i32 = 900_343;
pub const CMD_GIT_NEW_TAG: i32 = 900_344;
pub const CMD_GIT_WORKTREES: i32 = 900_345;
pub const CMD_GIT_NEW_WORKTREE: i32 = 900_346;
pub const CMD_GIT_FORCE_PUSH: i32 = 900_347;
pub const CMD_GIT_FIRST: i32 = CMD_GIT_PANEL;
pub const CMD_GIT_INIT: i32 = 900_348;
pub const CMD_GIT_LAST: i32 = CMD_GIT_INIT;
/// The pull request panel (crate::git::github).
pub const CMD_GITHUB_PANEL: i32 = 917_500;
pub const CMD_GITHUB_NEW_PULL: i32 = 917_501;
pub const CMD_GITHUB_OF_BRANCH: i32 = 917_502;

/// View > Git: its entries (a separator is "-").
pub const MENU: &[(&str, i32)] = &[
    ("Git Panel", CMD_GIT_PANEL),
    ("Initialize Git Repository...", CMD_GIT_INIT),
    ("Commit Graph", CMD_GIT_HISTORY),
    ("Stashes", CMD_GIT_STASHES),
    ("Tags", CMD_GIT_TAGS),
    ("Worktrees", CMD_GIT_WORKTREES),
    ("Switch Branch...", CMD_GIT_SWITCH_BRANCH),
    ("Pull Requests and Issues", CMD_GITHUB_PANEL),
    ("Pull Request of This Branch", CMD_GITHUB_OF_BRANCH),
    ("New Pull Request...", CMD_GITHUB_NEW_PULL),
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
    ("Copy Permalink to Line", CMD_GIT_COPY_PERMALINK),
    ("Open Line on Remote", CMD_GIT_OPEN_ON_REMOTE),
    ("-", 0),
    ("Next Conflict", CMD_GIT_NEXT_CONFLICT),
    ("Previous Conflict", CMD_GIT_PREV_CONFLICT),
    ("Accept Current Change", CMD_GIT_ACCEPT_CURRENT),
    ("Accept Incoming Change", CMD_GIT_ACCEPT_INCOMING),
    ("Accept Both Changes", CMD_GIT_ACCEPT_BOTH),
    ("Open in Merge Editor", crate::merge::CMD_MERGE_EDITOR),
    ("Mark File as Resolved", CMD_GIT_MARK_RESOLVED),
    (
        "Use NotepadEX as Git's Merge Tool...",
        crate::merge::CMD_MERGE_SETUP,
    ),
    ("-", 0),
    ("Stage Current File", CMD_GIT_STAGE_FILE),
    ("Unstage Current File", CMD_GIT_UNSTAGE_FILE),
    ("Stash Changes", CMD_GIT_STASH),
    ("Pop Latest Stash", CMD_GIT_STASH_POP),
    ("-", 0),
    ("Interactive Rebase...", CMD_GIT_REBASE),
    ("Reset to Previous Commit...", CMD_GIT_RESET),
    ("New Tag...", CMD_GIT_NEW_TAG),
    ("New Worktree...", CMD_GIT_NEW_WORKTREE),
    ("Undo Last Git Action...", CMD_GIT_UNDO),
    ("-", 0),
    ("Pull", CMD_GIT_PULL),
    ("Push", CMD_GIT_PUSH),
    ("Force Push...", CMD_GIT_FORCE_PUSH),
    ("Refresh", CMD_GIT_REFRESH),
];

pub fn handles(id: i32) -> bool {
    (CMD_GIT_FIRST..=CMD_GIT_LAST).contains(&id)
        || (CMD_GITHUB_PANEL..=CMD_GITHUB_OF_BRANCH).contains(&id)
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
    let c = list.iter().find(|c| (c.start..=c.end).contains(&line))?;
    let r = roles();
    if crate::roles::high() {
        // the markers stand out by their own signs
        return Some(if line < c.base.unwrap_or(c.mid) {
            r.added
        } else if line <= c.mid {
            r.faint
        } else {
            r.search_row
        });
    }
    let (green, blue, grey) = (r.good, r.changed, r.neutral);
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

/// Documents of more bytes are compared with their commit in the
/// background.
#[cfg(not(target_arch = "wasm32"))]
const QUICK: usize = 32 << 10;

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
    parse_all(out).0
}

/// The same, and the files and folders it says are ignored.
fn parse_all(out: &str) -> (Status, Vec<String>) {
    let mut s = Status::default();
    let mut ignored = Vec::new();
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
            Some('!') => {
                ignored.push(entry[2..].to_string());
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
    (s, ignored)
}

// ----- state ---------------------------------------------------------------

/// What a job running `git` found.
enum Reply {
    /// The repository a folder is in (None: none), or why git did not say.
    Root(PathBuf, Result<Option<PathBuf>, String>),
    /// The committed texts of files.
    Bases(Vec<(PathBuf, Base)>),
    /// The status of a repository, and how long git took.
    Status(PathBuf, Option<Status>, std::time::Duration),
    /// The status of some of its files (None: all have to be asked about).
    #[cfg(not(target_arch = "wasm32"))]
    Part(PathBuf, Option<watch::Part>, std::time::Duration),
    /// The blame of a tab's text at a revision.
    Blame(u64, u64, Option<blame::Blame>),
    /// The branches of a repository.
    Branches(PathBuf, Vec<branches::Branch>),
    /// The diff of a file (repository, path, staged).
    Diff(PathBuf, String, bool, hunks::FileDiff),
    /// The commits of a repository, laid out as a graph.
    Log(PathBuf, Arc<History>),
    /// The stashes of a repository.
    Stashes(PathBuf, Vec<stash::Stash>),
    /// A permalink was made: the address and a warning, or why not; to
    /// open in the browser (true) or copy.
    Link(Result<(String, Option<String>), String>, bool),
    /// A command finished: its repository, title and output.
    Done {
        root: PathBuf,
        title: String,
        result: Result<String, String>,
        show: Show,
        /// How it is undone.
        note: Box<undo::Note>,
        /// A folder to open (a new worktree).
        open: Option<PathBuf>,
    },
    Tags(PathBuf, Vec<refs::Tag>),
    Worktrees(PathBuf, Vec<refs::Worktree>),
    /// What a dialog shows is known.
    Dialog(PathBuf, Box<Result<ops::Dialog, String>>),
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

/// What tells the marks of a tab from older ones: the document's revision,
/// and the base.
type Key = (u64, usize);

/// The marks of a tab that are being made in the background.
#[cfg(not(target_arch = "wasm32"))]
struct Making {
    of: Key,
    done: std::sync::mpsc::Receiver<Made>,
    /// Asked for while the tab was not on screen: it waits in a line with
    /// those of the other tabs.
    hidden: bool,
}

/// What was made: the marks, if the file has any, and the merge conflicts,
/// if they were looked for as well.
#[cfg(not(target_arch = "wasm32"))]
struct Made {
    marks: Option<Marks>,
    conflicts: Option<Vec<conflicts::Conflict>>,
}

/// What to do with a command's output.
#[derive(Debug, Clone, PartialEq)]
enum Show {
    /// A message in the status bar.
    Notify,
    /// A new read-only tab of this name and language.
    Tab(String, Option<&'static str>),
}

/// What the Git Panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelView {
    #[default]
    Changes,
    History,
    Stashes,
    Tags,
    Worktrees,
}

/// The commits of the History and how their graph is drawn.
#[derive(Debug, Default)]
pub struct History {
    pub commits: Vec<graph::Commit>,
    pub rows: Vec<graph::Row>,
    /// The widest row, in lanes.
    pub width: usize,
}

/// How many commits the History shows.
const LOG_LIMIT: usize = 1000;

#[derive(Default)]
pub struct Git {
    /// What the Git Panel shows: the changes, the commit graph or the
    /// stashes.
    pub view: PanelView,
    /// The commit graph of each repository.
    logs: HashMap<PathBuf, Arc<History>>,
    /// The History shows the current branch alone, not every branch.
    pub log_current_only: bool,
    /// The commit picked in the History.
    pub picked: Option<String>,
    /// The other commits picked in the History with Ctrl or Shift.
    pub chosen: Vec<String>,
    /// The tags and the worktrees of each repository.
    tags: HashMap<PathBuf, Vec<refs::Tag>>,
    worktrees: HashMap<PathBuf, Vec<refs::Worktree>>,
    /// What can be undone in each repository.
    pub journals: HashMap<PathBuf, undo::Journal>,
    /// The dialog open (rebase, reset, a new tag...) and its repository.
    pub dialog: Option<(PathBuf, ops::Dialog)>,
    /// The dialog was opened this frame.
    dialog_new: bool,
    /// The stashes of each repository.
    stashes: HashMap<PathBuf, Vec<stash::Stash>>,
    /// The message of the next stash.
    pub stash_message: String,
    /// Stash the changed tracked files alone, not new files.
    pub stash_tracked_only: bool,
    /// The stash whose Drop was clicked once, to be clicked again.
    drop_armed: Option<String>,
    /// The repository of the last active document that is in one.
    last_root: Option<PathBuf>,
    /// The repository of each folder asked about.
    roots: HashMap<PathBuf, Option<PathBuf>>,
    /// Why git did not say which repository a folder is in: it is not
    /// installed, or refuses the repository.
    failed: HashMap<PathBuf, String>,
    /// The folders with no repository: when git was asked last, and how
    /// often. They are asked about again ([`Git::due`]).
    none_at: HashMap<PathBuf, (f64, u32)>,
    /// The committed text of each file.
    bases: HashMap<PathBuf, Base>,
    /// The status of each repository.
    pub repos: HashMap<PathBuf, Status>,
    /// What the marks of each tab were made from: revision and base.
    made: HashMap<u64, Key>,
    /// The text the marks of each tab fit.
    #[cfg(not(target_arch = "wasm32"))]
    marks_at: HashMap<u64, nex_core::TextState>,
    /// The marks of long documents that are being made in the background,
    /// and what from.
    #[cfg(not(target_arch = "wasm32"))]
    making: HashMap<u64, Making>,
    /// Questions asked and not answered yet.
    asked: std::collections::HashSet<String>,
    /// When the status of all files of each repository was last asked for.
    polled: HashMap<PathBuf, f64>,
    /// The repositories watched for changes.
    #[cfg(not(target_arch = "wasm32"))]
    watches: HashMap<PathBuf, watch::Watch>,
    /// What had been found on servers when the status was asked for last
    /// ([`crate::folder_watch::FolderWatch::reports_on_server`]).
    #[cfg(not(target_arch = "wasm32"))]
    reports: Option<u64>,
    /// When `poll_now` last cleared `polled`.
    forced: f64,
    /// Commands running.
    pub busy: usize,
    /// The Git Panel's commit message.
    pub message: String,
    /// The last command's output, shown in the Git Panel.
    pub output: Option<(String, bool)>,
    /// The GitHub panel.
    pub github: github::GitHub,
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
    /// The text of file `path` in the last commit, when it is in one and
    /// was read.
    pub fn committed(&self, path: &Path) -> Option<Arc<String>> {
        match self.bases.get(path)? {
            Base::Text(text) => Some(text.clone()),
            _ => None,
        }
    }

    /// The repository `path` (a file) is in, once known.
    pub fn root_of(&self, path: &Path) -> Option<&Path> {
        self.roots.get(path.parent()?)?.as_deref()
    }

    /// Whether git has answered if file `path` is in a repository.
    pub fn root_known(&self, path: &Path) -> bool {
        path.parent().is_some_and(|d| self.roots.contains_key(d))
    }

    /// Asks for the status again soon (files changed on disk), at most
    /// once a second however often they change (a build writing files). Not
    /// for a repository that is watched, which knows what changed.
    pub fn poll_now(&mut self, now: f64) {
        if now - self.forced > 1.0 {
            self.forced = now;
            #[cfg(not(target_arch = "wasm32"))]
            {
                let watches = &self.watches;
                (self.polled).retain(|root, _| watches.get(root).is_some_and(|w| w.on()));
            }
        }
    }

    /// How many repositories are watched, and when the status of all files
    /// was last asked for.
    #[cfg(test)]
    pub fn watched(&self) -> usize {
        self.watches.values().filter(|w| w.on()).count()
    }

    #[cfg(test)]
    pub fn asked_all(&self) -> Vec<f64> {
        self.polled.values().copied().collect()
    }

    /// View > Git > Inline Blame.
    pub fn show_blame(&mut self, tabs: &mut [crate::app::Tab], on: bool) {
        self.blame_off = !on;
        if !on {
            for t in tabs {
                t.view.git_blame = None;
            }
        }
    }

    /// Asks for the status of all files again: Refresh.
    pub fn refresh(&mut self) {
        self.polled.clear();
    }
}

/// The repository whose status the Git Panel and the status bar show: the
/// active document's (or for one with no file, the last that had one), else
/// the first folder of Folder as Workspace.
pub fn current_root(app: &App) -> Option<PathBuf> {
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    if let Some(r) = tab.doc.path.as_deref().and_then(|p| app.git.root_of(p)) {
        return Some(r.to_path_buf());
    }
    // a diff opened from the Git Panel, or a new document: the repository
    // of the document before it
    if tab.doc.path.is_none() {
        if let Some(r) = &app.git.last_root {
            return Some(r.clone());
        }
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

/// Why there is no repository to work with: what git said about the active
/// document's folder or those of Folder as Workspace, or that there is none.
#[cfg(not(target_arch = "wasm32"))]
fn why_none(app: &App) -> String {
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let mut dirs = (tab.doc.path.as_deref().and_then(Path::parent))
        .into_iter()
        .chain(app.panels.folders.iter().map(PathBuf::as_path));
    match dirs.find_map(|d| app.git.failed.get(d)) {
        Some(e) => format!("Git: {}", e.lines().next().unwrap_or_default()),
        None => "Git: the document is not in a git repository".into(),
    }
}

// ----- running git ---------------------------------------------------------

/// The repository `dir` is in, none, or why git did not say.
#[cfg(not(target_arch = "wasm32"))]
fn find_root(dir: &Path) -> Result<Option<PathBuf>, String> {
    let root = match git(dir, &["rev-parse", "--show-toplevel"]) {
        Ok(root) => root,
        Err(e) if is_none(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let root = root.trim();
    if root.is_empty() {
        return Ok(None);
    }
    Ok(Some(match nex_core::wsl::locate(dir) {
        // the distro's git answers with a Linux path
        Some((distro, _)) => distro.windows_path(root),
        None => match nex_core::ssh::locate(dir) {
            // the server's, with a path there
            Some((server, _)) => nex_core::ssh::local_of(&server, root),
            None => nex_core::fs::canonicalize(Path::new(root)).unwrap_or_else(|_| root.into()),
        },
    }))
}

/// Whether git's error (in English) says that a folder has no files in a
/// repository, and not that something is wrong. The second is the inside of
/// `.git`, or a bare repository.
#[cfg(not(target_arch = "wasm32"))]
fn is_none(error: &str) -> bool {
    error.contains("not a git repository") || error.contains("must be run in a work tree")
}

/// The folder git refuses as it belongs to another user, from its error:
/// what git wants as `safe.directory`.
#[cfg(not(target_arch = "wasm32"))]
fn refused(error: &str) -> Option<String> {
    const ADD: &str = "git config --global --add safe.directory ";
    let dir = error.lines().find_map(|l| l.trim().strip_prefix(ADD))?;
    // quoted for a shell where it has to be
    let bare = dir.strip_prefix('\'').and_then(|d| d.strip_suffix('\''));
    let dir = bare.map_or(dir.to_string(), |d| {
        d.replace("'\\''", "'").replace("'\\!'", "!")
    });
    (!dir.is_empty() && dir != "*").then_some(dir)
}

#[cfg(not(target_arch = "wasm32"))]
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_input(dir, args, None)
}

/// Runs `git args` in `dir`, with `input` on its standard input.
#[cfg(not(target_arch = "wasm32"))]
fn git_input(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<String, String> {
    git_bytes(dir, args, input).map(|out| match String::from_utf8(out) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// The same, with the output as git wrote it. In a folder that is not
/// trusted git only reads, and starts none of the repository's programs
/// (crate::trust).
#[cfg(not(target_arch = "wasm32"))]
fn git_bytes(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let args = crate::trust::git_args(dir, args, |a| {
        git_unguarded(dir, a, None).map(|out| String::from_utf8_lossy(&out).into_owned())
    })?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    git_unguarded(dir, &args, input)
}

#[cfg(not(target_arch = "wasm32"))]
fn git_unguarded(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    // what [`is_none`] reads is not translated
    let english = args.contains(&"--show-toplevel");
    // A remote folder: the server's git, over ssh (crate::remote).
    if let Some((server, remote)) = nex_core::ssh::locate(dir) {
        let mut line =
            String::from("GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0 GIT_EDITOR=true git -C ");
        if english {
            line.insert_str(0, "LC_ALL=C ");
        }
        line.push_str(&nex_core::ssh::quote(&remote));
        for a in args {
            line.push(' ');
            line.push_str(&nex_core::ssh::quote(a));
        }
        if crate::trust::only_reads(args) {
            return nex_core::ssh::read(&server, &line, input);
        }
        return nex_core::ssh::run_input(&server, &line, input).map(String::into_bytes);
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
            if english {
                args.insert(0, "LC_ALL=C".into());
            }
            let mut c = nex_core::wsl::wsl_exe();
            c.args(["-d", &distro.name]);
            // in a distro that starts as root: as who owns the files
            if let Some(user) = nex_core::wsl::owner(&distro.name, &linux) {
                c.args(["-u", &user]);
            }
            c.args(["--cd", &linux, "-e", "env"]).args(args);
            // its own errors, which are UTF-16 otherwise
            c.env("WSL_UTF8", "1");
            c
        }
        None => {
            let mut c = std::process::Command::new("git");
            c.arg("-C").arg(dir).args(args);
            if english {
                c.env("LC_ALL", "C");
            }
            c
        }
    };
    command
        // it would go before the sequence.editor of a rebase
        .env_remove("GIT_SEQUENCE_EDITOR")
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
        Ok(out.stdout)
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

/// How many repositories are watched at once.
#[cfg(not(target_arch = "wasm32"))]
const WATCHED: usize = 4;
/// How often all files of a watched repository are looked at, in seconds,
/// in case the system missed a change.
#[cfg(not(target_arch = "wasm32"))]
const CHECK: f64 = 120.0;

/// How many files one git reads the committed texts of.
#[cfg(not(target_arch = "wasm32"))]
const BATCH: usize = 50;

/// The committed texts of `files`, all of them in the folder `dir`.
#[cfg(not(target_arch = "wasm32"))]
fn read_bases(dir: &Path, files: &[PathBuf]) -> Vec<Base> {
    let names: Vec<String> = files
        .iter()
        .map(|f| f.file_name().unwrap_or_default().to_string_lossy().into())
        .collect();
    // not trusted, and git does not run there: that says nothing about the
    // files, which are not all new
    let run = |a: &[&str]| {
        git_unguarded(dir, a, None).map(|out| String::from_utf8_lossy(&out).into_owned())
    };
    if crate::trust::git_args(dir, &["cat-file"], run).is_err() {
        return vec![Base::Ignored; files.len()];
    }
    let mut texts = None;
    // git takes a name a line
    if names.len() > 1 && !names.iter().any(|n| n.contains('\n')) {
        let asked: String = names.iter().map(|n| format!("HEAD:./{n}\n")).collect();
        let out = git_bytes(dir, &["cat-file", "--batch"], Some(asked.as_bytes()));
        texts = out.ok().and_then(|out| parse_batch(&out, names.len()));
    }
    // one by one, should that not work
    let texts = texts.unwrap_or_else(|| {
        let show = |n: &String| git(dir, &["show", &format!("HEAD:./{n}")]).ok();
        names.iter().map(show).collect()
    });
    // the others are new, or ignored
    let missing: Vec<&str> = (names.iter().zip(&texts))
        .filter(|(_, text)| text.is_none())
        .map(|(n, _)| n.as_str())
        .collect();
    let ignored = if missing.is_empty() {
        String::new()
    } else {
        // (an error when there are none)
        let asked = missing.join("\0");
        let args = ["check-ignore", "-z", "--stdin"];
        git_input(dir, &args, Some(asked.as_bytes())).unwrap_or_default()
    };
    let ignored: HashSet<&str> = ignored.split('\0').collect();
    (names.iter().zip(texts))
        .map(|(name, text)| match text {
            Some(text) => Base::Text(Arc::new(text)),
            None if ignored.contains(name.as_str()) => Base::Ignored,
            None => Base::New,
        })
        .collect()
}

/// Reads what `git cat-file --batch` wrote about `count` files: the text of
/// each, none for one that is not there. `None` when it is not that.
#[cfg(not(target_arch = "wasm32"))]
fn parse_batch(mut out: &[u8], count: usize) -> Option<Vec<Option<String>>> {
    let mut texts = Vec::with_capacity(count);
    for _ in 0..count {
        // "<object> blob <size>", the text and a line end, or
        // "<name> missing"
        let end = out.iter().position(|b| *b == b'\n')?;
        let head = String::from_utf8_lossy(&out[..end]);
        out = &out[end + 1..];
        if head.ends_with(" missing") {
            texts.push(None);
            continue;
        }
        let mut words = head.rsplit(' ');
        let size: usize = words.next()?.parse().ok()?;
        let blob = words.next()? == "blob";
        let text = out.get(..size)?;
        texts.push(blob.then(|| String::from_utf8_lossy(text).into_owned()));
        out = out.get(size + 1..)?;
    }
    Some(texts)
}

/// The marks and the conflicts of `text`, a document of `lines` lines,
/// against its base.
#[cfg(not(target_arch = "wasm32"))]
fn make(base: &Base, text: &str, lines: usize) -> Made {
    let marks = match base {
        Base::Text(b) => Some(line_marks(b, text)),
        Base::New => Some((0..lines).map(|l| (l, LineMark::Added)).collect()),
        Base::Ignored => None,
    };
    let conflicts = if text.contains("<<<<<<<") {
        conflicts::find(text.split('\n'))
    } else {
        Vec::new()
    };
    Made {
        marks,
        conflicts: Some(conflicts),
    }
}

/// The three versions of a file git could not merge: ours, the base and
/// theirs. The base is empty for a file both sides added. An error when it
/// has no conflict, or when one side deleted it.
#[cfg(not(target_arch = "wasm32"))]
pub fn conflict_versions(root: &Path, rel: &str) -> Result<[Vec<u8>; 3], String> {
    let list = git(root, &["ls-files", "-u", "-z", "--", rel])?;
    // "<mode> <object> <stage>\t<path>"
    let object = |stage: &str| {
        list.split('\0').find_map(|e| {
            let (head, path) = e.split_once('\t')?;
            let mut f = head.split(' ').skip(1);
            let object = f.next()?;
            (path == rel && f.next()? == stage).then(|| object.to_string())
        })
    };
    let read = |o: String| git_bytes(root, &["cat-file", "blob", &o], None);
    match (object("2"), object("3")) {
        (Some(ours), Some(theirs)) => Ok([
            read(ours)?,
            object("1").map(read).transpose()?.unwrap_or_default(),
            read(theirs)?,
        ]),
        (None, None) => Err("git has no merge conflict in this file".into()),
        _ => Err(
            "One side deleted this file and the other changed it: keep it as it is now, or delete it, and mark it as resolved"
                .into(),
        ),
    }
}

/// Stages a file whose merge is complete.
#[cfg_attr(target_arch = "wasm32", allow(dead_code, unused_variables))]
pub fn mark_resolved(app: &mut App, ctx: &egui::Context, root: &Path, rel: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    app.git.command(
        ctx,
        root,
        "Mark as resolved",
        vec!["add".into(), "--".into(), rel.into()],
        Show::Notify,
    );
}

/// A file's path in its repository, as git writes it.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// `git config --global`: reads (one argument) or sets (two).
#[cfg(not(target_arch = "wasm32"))]
pub fn global_config(args: &[&str]) -> Result<String, String> {
    let mut all = vec!["config", "--global"];
    all.extend(args);
    git(&std::env::temp_dir(), &all)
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

/// The web address of a file's lines, or of a commit (`rel` empty), at
/// the remote the branch tracks, with a warning when the link may not
/// show what the editor does.
#[cfg(not(target_arch = "wasm32"))]
fn make_link(
    root: &Path,
    rel: &str,
    oid: &str,
    (first, last): (usize, usize),
) -> Result<(String, Option<String>), String> {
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
    let name = permalink::pick_remote(upstream.as_deref(), &remotes)
        .ok_or_else(|| "The repository has no remote".to_string())?;
    let url = git(root, &["remote", "get-url", name])?;
    let remote = permalink::parse_remote(&url).ok_or_else(|| {
        format!(
            "The remote \"{name}\" ({}) is not on GitHub, GitLab or Bitbucket",
            url.trim()
        )
    })?;
    let oid = git(
        root,
        &[
            "rev-parse",
            "--verify",
            if oid.is_empty() { "HEAD" } else { oid },
        ],
    )
    .map_err(|_| "The repository has no commits yet".to_string())?
    .trim()
    .to_string();
    let mut warn = None;
    // a commit no remote branch has: the link shows nothing until pushed
    let pushed = git(root, &["branch", "-r", "--contains", &oid])
        .map(|o| !o.trim().is_empty())
        .unwrap_or(true);
    if !pushed {
        warn = Some("the commit is not pushed yet".to_string());
    }
    if rel.is_empty() {
        return Ok((permalink::commit_url(&remote, &oid), warn));
    }
    if git(root, &["cat-file", "-e", &format!("{oid}:{rel}")]).is_err() {
        return Err("The file is not in the last commit".into());
    }
    if warn.is_none() && git(root, &["diff", "--quiet", "--no-ext-diff", &oid, "--", rel]).is_err()
    {
        warn = Some("the file has uncommitted changes, so the lines may differ".into());
    }
    Ok((permalink::file_url(&remote, &oid, rel, first, last), warn))
}

/// What is under way in repository `root` (stopped for conflicts).
#[cfg(not(target_arch = "wasm32"))]
fn operation(root: &Path) -> Option<&'static str> {
    if let Some((server, remote)) = nex_core::ssh::locate(root) {
        // the files git leaves while it is stopped, in one round trip
        let script = format!(
            "d=$(git -C {} rev-parse --absolute-git-dir) || exit 1; for f in rebase-merge rebase-apply MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD; do [ -e \"$d/$f\" ] && echo $f; done; exit 0",
            nex_core::ssh::quote(&remote)
        );
        let found = nex_core::ssh::read(&server, &script, None).ok()?;
        let found = String::from_utf8_lossy(&found);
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
    /// Asks for everything again: Refresh, and a container that came up
    /// (what was asked before then failed).
    pub fn ask_again(&mut self) {
        self.bases.clear();
        self.roots.clear();
        self.failed.clear();
        self.none_at.clear();
        nex_core::wsl::forget_owners();
        self.polled.clear();
        self.made.clear();
        // those that could not be watched may be now
        self.watches.retain(|_, w| w.on());
    }

    /// The tab `id` closed: what is known of its text goes too.
    pub fn forget(&mut self, id: u64) {
        self.made.remove(&id);
        self.blames.remove(&id);
        self.conflicts_made.remove(&id);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.marks_at.remove(&id);
            self.making.remove(&id);
        }
    }

    fn spawn(
        &mut self,
        ctx: &egui::Context,
        key: String,
        job: impl FnOnce() -> Reply + Send + 'static,
    ) {
        if !self.asked.insert(key) {
            return;
        }
        let job = self.answering(ctx, job);
        std::thread::spawn(move || {
            // git sees what was just saved
            crate::saving::settled();
            job()
        });
    }

    /// `job`, with its answer sent to [`frame`].
    fn answering(
        &mut self,
        ctx: &egui::Context,
        job: impl FnOnce() -> Reply + Send + 'static,
    ) -> impl FnOnce() + Send + 'static {
        let tx = self
            .channel
            .get_or_insert_with(std::sync::mpsc::channel)
            .0
            .clone();
        let ctx = ctx.clone();
        move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        }
    }

    /// Does `job`, one of perhaps very many, about the folder `dir`: in
    /// line with the others, unless it is for a document on screen (`now`)
    /// or a server has to answer. That may take long, and gets a thread of
    /// its own.
    fn share(
        &mut self,
        ctx: &egui::Context,
        dir: &Path,
        now: bool,
        job: impl FnOnce() -> Reply + Send + 'static,
    ) {
        let job = self.answering(ctx, job);
        if now || nex_core::ssh::locate(dir).is_some() {
            std::thread::spawn(job);
        } else {
            crate::workers::run(job);
        }
    }

    /// In how many seconds git is asked about `dir` again, where it found no
    /// repository: while the Git Panel shows that (`shown`), as one may be
    /// made in a terminal, and a few times after an error, as a distro or a
    /// server may only be starting.
    fn due(&self, dir: &Path, shown: bool, now: f64) -> Option<f64> {
        let (at, tries) = *self.none_at.get(dir)?;
        if self.asked.contains(&format!("root {}", dir.display())) {
            return None;
        }
        let wait = if self.failed.contains_key(dir) && tries <= 4 {
            5.0 * f64::from(tries)
        } else if shown {
            10.0
        } else {
            return None;
        };
        Some(at + wait - now)
    }

    fn ask_root(&mut self, ctx: &egui::Context, dir: &Path, now: bool) {
        if !self.asked.insert(format!("root {}", dir.display())) {
            return;
        }
        let dir = dir.to_path_buf();
        self.share(ctx, &dir.clone(), now, move || {
            let root = find_root(&dir);
            Reply::Root(dir, root)
        });
    }

    /// Asks for the committed texts of `files`. One git reads those of a
    /// folder, [`BATCH`] at a time: a git for each file of a thousand open
    /// ones would keep the computer busy for a long time.
    fn ask_bases(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, now: bool) {
        let mut folders: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for file in files {
            if self.asked.insert(format!("base {}", file.display())) {
                let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
                folders.entry(dir).or_default().push(file);
            }
        }
        for (dir, files) in folders {
            for files in files.chunks(BATCH) {
                let (dir, files) = (dir.clone(), files.to_vec());
                self.share(ctx, &dir.clone(), now, move || {
                    let bases = read_bases(&dir, &files);
                    Reply::Bases(files.into_iter().zip(bases).collect())
                });
            }
        }
    }

    /// Asks for the status of repository `root` when it may have changed: of
    /// the files that did, or of all when it is not known which, and where
    /// the disk cannot be watched every `every` seconds. A git that takes
    /// long is asked less often. Returns whether all were asked about.
    fn keep_status(&mut self, ctx: &egui::Context, root: &Path, now: f64, every: f64) -> bool {
        use std::time::{Duration, Instant};
        let clock = Instant::now();
        if !self.watches.contains_key(root) {
            // the least recently used one makes room
            if self.watches.len() >= WATCHED {
                let oldest = self.watches.iter().min_by_key(|(_, w)| w.used);
                if let Some(oldest) = oldest.map(|(r, _)| r.clone()) {
                    self.watches.remove(&oldest);
                    self.polled.remove(&oldest);
                }
            }
            (self.watches).insert(root.to_path_buf(), watch::Watch::new(root, ctx));
        }
        let Some(w) = self.watches.get_mut(root) else {
            return false;
        };
        w.used = clock;
        if self.asked.contains(&format!("status {}", root.display())) {
            return false;
        }
        let polled = self.polled.get(root).copied();
        let on = w.on();
        let every = if on {
            CHECK
        } else {
            every.max(w.took.as_secs_f64() * 5.0)
        };
        let left = polled.map_or(0.0, |at| at + every - now);
        if left <= 0.0 {
            let _ = w.dirty().take();
            self.polled.insert(root.to_path_buf(), now);
            self.ask_status(ctx, root);
            return true;
        }
        let mut again = Duration::from_secs_f64(left);
        let wait = w.dirty().wait(clock).filter(|_| on);
        if let Some(wait) = wait {
            let rested = (w.done + w.took * 3).saturating_duration_since(clock);
            let wait = wait.max(rested);
            if wait.is_zero() {
                let ask = w.dirty().take();
                match ask {
                    watch::Ask::All => {
                        self.polled.insert(root.to_path_buf(), now);
                        self.ask_status(ctx, root);
                        return true;
                    }
                    watch::Ask::Paths(paths) => self.ask_part(ctx, root, paths),
                }
                return false;
            }
            again = again.min(wait);
        }
        ctx.request_repaint_after(again);
        false
    }

    /// Asks for the status of these files alone.
    fn ask_part(&mut self, ctx: &egui::Context, root: &Path, paths: Vec<(String, bool)>) {
        let Some(dirty) = self.watches.get(root).map(watch::Watch::shared) else {
            return;
        };
        let root = root.to_path_buf();
        self.spawn(ctx, format!("status {}", root.display()), move || {
            let start = std::time::Instant::now();
            let part = watch::ask(&root, paths, &dirty);
            Reply::Part(root, part, start.elapsed())
        });
    }

    fn ask_status(&mut self, ctx: &egui::Context, root: &Path) {
        let dirty = self.watches.get(root).map(watch::Watch::shared);
        let root = root.to_path_buf();
        self.spawn(ctx, format!("status {}", root.display()), move || {
            let start = std::time::Instant::now();
            if let Some(dirty) = &dirty {
                watch::read_submodules(&root, dirty);
            }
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
            Reply::Status(root, status, start.elapsed())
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

    /// The commit graph of `root`: every branch's commits, or with
    /// `current_only` the checked-out branch's.
    fn ask_log(&mut self, ctx: &egui::Context, root: &Path, current_only: bool) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("log {}", root.display()), move || {
            let limit = format!("-n{LOG_LIMIT}");
            let mut args = vec![
                "-c",
                "log.showSignature=false",
                "log",
                "--topo-order",
                "--no-color",
                "--date=format:%Y-%m-%d %H:%M",
                "--decorate=short",
                graph::FORMAT,
                &limit,
            ];
            // every branch and tag, not the stash's commits as --all has
            if !current_only {
                args.extend(["--branches", "--remotes", "--tags"]);
            }
            args.push("HEAD");
            let commits = git(&root, &args)
                .map(|o| graph::parse(&o))
                .unwrap_or_default();
            let rows = graph::layout(&commits);
            let width = rows.iter().map(|r| r.width).max().unwrap_or(1);
            Reply::Log(
                root,
                Arc::new(History {
                    commits,
                    rows,
                    width,
                }),
            )
        });
    }

    fn ask_stashes(&mut self, ctx: &egui::Context, root: &Path) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("stashes {}", root.display()), move || {
            let list = git(&root, &["stash", "list", stash::FORMAT])
                .map(|o| stash::parse(&o))
                .unwrap_or_default();
            Reply::Stashes(root, list)
        });
    }

    /// Makes the permalink of lines `first..=last` (from 1) of file `rel`,
    /// or with `rel` empty of commit `oid` (empty: HEAD), and copies or
    /// opens it.
    fn ask_link(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        rel: String,
        oid: String,
        lines: (usize, usize),
        open: bool,
    ) {
        let root = root.to_path_buf();
        let key = format!("link {} {rel} {oid} {lines:?} {open}", root.display());
        self.spawn(ctx, key, move || {
            Reply::Link(make_link(&root, &rel, &oid, lines), open)
        });
    }

    /// Whether the blame of a tab is known.
    #[cfg(test)]
    pub fn has_blame(&self, tab: u64) -> bool {
        self.blames.contains_key(&tab)
    }

    /// Blames the text of tab `tab` at `revision`: `text`, the document
    /// as it would be saved, stands in for the file.
    fn ask_blame(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        rel: String,
        tab: u64,
        revision: u64,
        text: nex_core::FrozenBytes,
    ) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("blame {tab} {revision}"), move || {
            let blame = git_input(
                &root,
                &["blame", "--porcelain", "--contents", "-", "--", &rel],
                Some(&text.to_bytes()),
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
                note: Box::new(undo::Note::None),
                open: None,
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
        let pending = self.journals.get(&root).and_then(|j| j.pending.clone());
        self.spawn(ctx, key, move || {
            let (result, note) = undo::tracked(&root, &title, &args, None, pending, || {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                git(&root, &args)
            });
            Reply::Done {
                root,
                title,
                result,
                show,
                note: Box::new(note),
                open: None,
            }
        });
    }

    fn ask_tags(&mut self, ctx: &egui::Context, root: &Path) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("tags {}", root.display()), move || {
            let list = ops::tags(&root);
            Reply::Tags(root, list)
        });
    }

    fn ask_worktrees(&mut self, ctx: &egui::Context, root: &Path) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("worktrees {}", root.display()), move || {
            let list = ops::worktrees(&root);
            Reply::Worktrees(root, list)
        });
    }

    /// Opens a dialog once what it shows is known.
    fn ask_dialog(&mut self, ctx: &egui::Context, root: &Path, what: ops::Ask) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("dialog {}", root.display()), move || {
            let dialog = ops::ask(&root, &what);
            Reply::Dialog(root, Box::new(dialog))
        });
    }

    /// Carries out what a dialog or a menu asked for.
    fn start(&mut self, ctx: &egui::Context, root: &Path, job: ops::Job) {
        let root = root.to_path_buf();
        // one at a time: they all move the same branch
        let key = format!("cmd {} job", root.display());
        if self.asked.contains(&key) {
            return;
        }
        self.busy += 1;
        let pending = self.journals.get(&root).and_then(|j| j.pending.clone());
        self.spawn(ctx, key, move || {
            let (result, note, open) = ops::carry_out(&root, &job, pending);
            Reply::Done {
                root,
                title: job.title(),
                result,
                show: Show::Notify,
                note: Box::new(note),
                open,
            }
        });
    }
}

/// Asks again about the folders of the workspace and of the active document
/// where no repository was found.
#[cfg(not(target_arch = "wasm32"))]
fn look_again(app: &mut App, ctx: &egui::Context, now: f64) {
    let shown = app.panels.is_open(crate::panels::Panel::Git) && current_root(app).is_none();
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let dir = tab.doc.path.as_deref().and_then(Path::parent);
    let dirs: Vec<PathBuf> = (dir.into_iter())
        .chain(app.panels.folders.iter().map(PathBuf::as_path))
        .map(Path::to_path_buf)
        .collect();
    for d in dirs {
        let Some(wait) = app.git.due(&d, shown, now) else {
            continue;
        };
        if wait <= 0.0 {
            app.git.ask_root(ctx, &d, true);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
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
        github::frame(app, ctx);
        // the folders of the open documents and of Folder as Workspace:
        // the active document's first, the others wait in line behind it
        let active = app.active.min(app.tabs.len() - 1);
        let dirs: Vec<PathBuf> = std::iter::once(&app.tabs[active])
            .chain(&app.tabs)
            .filter_map(|t| t.doc.path.as_deref()?.parent())
            .chain(app.panels.folders.iter().map(PathBuf::as_path))
            .filter(|d| !app.git.roots.contains_key(*d))
            .map(Path::to_path_buf)
            .collect();
        for (n, d) in dirs.iter().enumerate() {
            app.git.ask_root(ctx, d, n == 0);
        }
        look_again(app, ctx, now);
        let active = &app.tabs[app.active.min(app.tabs.len() - 1)];
        if let Some(path) = &active.doc.path {
            app.git.last_root = app.git.root_of(path).map(Path::to_path_buf);
        }
        // the active repository's status: as its files change, or where they
        // cannot be watched every few seconds
        if let Some(root) = current_root(app) {
            // a folder watched on its server: when something changed there
            let reports = app.panels.watch.reports_on_server(&root);
            let news = reports.is_some() && app.git.reports != reports;
            let every = if news {
                1.0
            } else if reports.is_some() {
                30.0
            } else if app.panels.is_open(crate::panels::Panel::Git)
                || app.panels.is_open(crate::panels::Panel::GitHub)
            {
                3.0
            } else {
                10.0
            };
            let asked = app.git.keep_status(ctx, &root, now, every);
            if asked {
                app.git.reports = reports;
            }
        }
        // the committed texts of the documents in a repository: those of the
        // documents on screen first, the others wait in line behind them
        let shown: Vec<usize> = (app.views.layout.views().into_iter())
            .filter_map(|v| crate::views::shown_in(app, v))
            .map(|i| crate::views::document_index(app, i))
            .collect();
        let wanted = |i: &usize| {
            let doc = &app.tabs[*i].doc;
            let path = doc.path.as_ref().filter(|_| !doc.is_outside())?;
            let ask = !app.git.bases.contains_key(path) && app.git.root_of(path).is_some();
            ask.then(|| path.clone())
        };
        let first: Vec<PathBuf> = shown.iter().filter_map(wanted).collect();
        let others: Vec<PathBuf> = (0..app.tabs.len())
            .filter(|i| !shown.contains(i))
            .filter_map(|i| wanted(&i))
            .collect();
        app.git.ask_bases(ctx, first, true);
        app.git.ask_bases(ctx, others, false);
        // the marks of those documents
        for i in 0..app.tabs.len() {
            // a huge file has none: its text is not in memory
            if app.tabs[i].doc.is_outside() {
                continue;
            }
            let Some(path) = app.tabs[i].doc.path.clone() else {
                continue;
            };
            if app.git.root_of(&path).is_none() {
                if app.tabs[i].view.git.is_some() {
                    app.tabs[i].view.git = None;
                }
                continue;
            }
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
            let made = app.git.made.get(&tab.id);
            if made == Some(&key) {
                continue;
            }
            // a file that is followed, and grows while its tab sleeps: that
            // is no reason to wake it
            let grew = made.is_some_and(|(_, base)| *base == key.1);
            if grew && tab.doc.is_asleep() && !shown.contains(&i) {
                continue;
            }
            // while it is typed in the marks move along with the text
            if tab.view.conflicts.is_none() && app.pace.busy(tab.id, &tab.doc) {
                let at = app.git.marks_at.get(&tab.id);
                let change = at.and_then(|at| tab.doc.change_since(at));
                if let (Some(c), Some(marks)) = (change, &tab.view.git) {
                    let moved = marks
                        .iter()
                        .filter_map(|(l, m)| match c.line_now(*l) {
                            Some(l) => Some((l, *m)),
                            None => (*l == c.start_point.0).then_some((*l, *m)),
                        })
                        .collect();
                    app.git.marks_at.insert(tab.id, tab.doc.text_state());
                    app.tabs[i].view.git = Some(Arc::new(moved));
                }
                continue;
            }
            // marks made in the background: they have come, or they are
            // waited for
            let hidden = !shown.contains(&i);
            if let Some(making) = app.git.making.get(&tab.id) {
                use std::sync::mpsc::TryRecvError;
                let id = tab.id;
                match making.done.try_recv() {
                    Ok(made) => {
                        let current = making.of == key;
                        app.git.making.remove(&id);
                        if current {
                            app.git.marks_at.insert(id, app.tabs[i].doc.text_state());
                            let view = &mut app.tabs[i].view;
                            view.git = made.marks.map(Arc::new);
                            if let Some(found) = made.conflicts {
                                view.conflicts = (!found.is_empty()).then(|| Arc::new(found));
                                app.git.conflicts_made.insert(id, key.0);
                            }
                            app.git.made.insert(id, key);
                            continue;
                        }
                    }
                    // it is on screen now: not to wait for the others
                    Err(TryRecvError::Empty) if making.hidden && !hidden => {
                        app.git.making.remove(&id);
                    }
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => {
                        app.git.making.remove(&id);
                    }
                }
            }
            let tab = &app.tabs[i];
            let small = tab.doc.len_bytes() < 4 << 20;
            // a document that is not on screen: in line with the others. So is
            // one whose text takes a while to copy.
            if small && (hidden || tab.doc.len_bytes() > crate::workers::SMALL) {
                let (send, done) = std::sync::mpsc::channel();
                let (text, ctx) = (tab.doc.frozen_text(), ctx.clone());
                let lines = tab.doc.len_lines();
                crate::workers::run(move || {
                    let _ = send.send(make(&base, &text.into_text(), lines));
                    // nobody waits for a hidden one: a frame takes in many
                    let soon = if hidden { 100 } else { 0 };
                    ctx.request_repaint_after(std::time::Duration::from_millis(soon));
                });
                let making = Making {
                    of: key,
                    done,
                    hidden,
                };
                app.git.making.insert(tab.id, making);
                continue;
            }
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
            if let (Base::Text(b), true, true) = (&base, small, text.len() > QUICK) {
                let (send, done) = std::sync::mpsc::channel();
                let (base, ctx) = (b.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = send.send(Made {
                        marks: Some(line_marks(&base, &text)),
                        conflicts: None,
                    });
                    ctx.request_repaint();
                });
                let making = Making {
                    of: key,
                    done,
                    hidden,
                };
                app.git.making.insert(tab.id, making);
                continue;
            }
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
            app.git.marks_at.insert(id, app.tabs[i].doc.text_state());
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
            crate::native_lang::ui("You, uncommitted changes").into_owned(),
            crate::native_lang::ui("Not committed yet").into_owned(),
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
                let text = tab.doc.frozen_bytes();
                app.git.ask_blame(ctx, &root, rel, id, revision, text);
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
    // (those of a long text are looked for in the background: until they are
    // found again, they may be in other lines now)
    if app.git.conflicts_made.get(&tab.id) != Some(&tab.doc.revision()) {
        return;
    }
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
            let git = &mut app.git;
            if let Ok(Some(_)) = root {
                git.none_at.remove(&dir);
            } else {
                let tries = git.none_at.get(&dir).map_or(0, |(_, n)| *n);
                let now = ctx.input(|i| i.time);
                git.none_at
                    .insert(dir.clone(), (now, tries.saturating_add(1)));
            }
            match root {
                Ok(root) => {
                    git.failed.remove(&dir);
                    git.roots.insert(dir, root);
                }
                Err(e) => {
                    git.failed.insert(dir.clone(), e);
                    git.roots.insert(dir, None);
                }
            }
        }
        Reply::Bases(bases) => {
            for (file, base) in bases {
                app.git.asked.remove(&format!("base {}", file.display()));
                app.git.bases.insert(file, base);
            }
        }
        Reply::Status(root, status, took) => {
            app.git.asked.remove(&format!("status {}", root.display()));
            if let Some(w) = app.git.watches.get_mut(&root) {
                (w.took, w.done) = (took, std::time::Instant::now());
                w.failed = status.is_none();
            }
            match status {
                Some(s) => take_status(app, root, s),
                None => {
                    app.git.repos.remove(&root);
                }
            }
        }
        Reply::Part(root, part, took) => {
            app.git.asked.remove(&format!("status {}", root.display()));
            // the changes of these files shown in the Git Panel are read
            // again, even if the files are listed as before
            if let Some(part) = &part {
                (app.git.diffs).retain(|(r, path, _), _| r != &root || !part.about(path));
            }
            let old = app.git.repos.get(&root);
            let status = part.and_then(|part| part.merge(old?));
            if let Some(w) = app.git.watches.get_mut(&root) {
                (w.took, w.done) = (took, std::time::Instant::now());
                if status.is_none() {
                    w.dirty().set_all(w.done);
                }
            }
            if let Some(s) = status {
                take_status(app, root, s);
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
        Reply::Log(root, history) => {
            app.git.asked.remove(&format!("log {}", root.display()));
            app.git.logs.insert(root, history);
        }
        Reply::Stashes(root, list) => {
            app.git.asked.remove(&format!("stashes {}", root.display()));
            app.git.stashes.insert(root, list);
        }
        Reply::Tags(root, list) => {
            app.git.asked.remove(&format!("tags {}", root.display()));
            app.git.tags.insert(root, list);
        }
        Reply::Worktrees(root, list) => {
            app.git
                .asked
                .remove(&format!("worktrees {}", root.display()));
            app.git.worktrees.insert(root, list);
        }
        Reply::Dialog(root, dialog) => {
            app.git.asked.remove(&format!("dialog {}", root.display()));
            match *dialog {
                Ok(d) => {
                    app.git.dialog = Some((root, d));
                    app.git.dialog_new = true;
                }
                Err(e) => app.notify(ctx, crate::said!("Git: {}", e.trim())),
            }
        }
        Reply::Link(result, open) => {
            app.git.asked.retain(|k| !k.starts_with("link "));
            match result {
                Ok((url, warn)) => {
                    let mut text = if open {
                        match crate::platform::open_url(ctx, &url) {
                            Ok(()) => "Git: opened on the remote".to_string(),
                            Err(e) => format!("{url}: {e}"),
                        }
                    } else {
                        ctx.copy_text(url.clone());
                        format!("Git: permalink copied: {url}")
                    };
                    if let Some(w) = warn {
                        text.push_str(&format!(" (note: {w})"));
                    }
                    app.notify(ctx, text);
                }
                Err(e) => app.notify(ctx, crate::said!("Git: {e}")),
            }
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
            note,
            open,
        } => {
            app.git
                .asked
                .retain(|k| !k.starts_with(&format!("cmd {} ", root.display())));
            app.git.busy = app.git.busy.saturating_sub(1);
            let stopped = matches!(*note, undo::Note::Begin(_));
            app.git
                .journals
                .entry(root.clone())
                .or_default()
                .take(*note);
            if stopped {
                // the files with conflicts are listed there
                app.git.view = PanelView::Changes;
            }
            let trusted = title == dialogs::TRUST;
            if let (true, Err(e)) = (trusted || title == dialogs::INIT, &result) {
                // (no panel shows the output outside a repository)
                app.notify(ctx, crate::said!("{title} failed: {}", e.trim()));
                return;
            }
            if trusted {
                app.git.ask_again();
            }
            if title == dialogs::INIT {
                // a repository now: its first commit is made in the panel
                app.git.ask_again();
                app.git.last_root = None;
                app.git.view = PanelView::Changes;
                if !app.panels.is_open(crate::panels::Panel::Git) {
                    app.panels.toggle(crate::panels::Panel::Git);
                }
            }
            if let Some(dir) = open {
                crate::file_finder::add_folder(app, dir);
            }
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
                    let title = crate::native_lang::ui(&title);
                    let end = crate::native_lang::ui(if stopped { "stopped" } else { "done" });
                    app.notify(ctx, format!("{title}: {end}"));
                    app.git.output = Some((
                        if text.is_empty() {
                            format!("{title}: {}", crate::native_lang::ui("done"))
                        } else {
                            text.to_string()
                        },
                        false,
                    ));
                }
                (Err(e), _) => {
                    app.notify(
                        ctx,
                        if stopped {
                            format!("{title} stopped: see the Git Panel")
                        } else {
                            crate::said!("{title} failed")
                        },
                    );
                    app.git.output = Some((e, true));
                }
            }
            forget_bases(app, &root);
            app.git.polled.remove(&root);
        }
    }
}

/// Takes in the status of repository `root`.
#[cfg(not(target_arch = "wasm32"))]
fn take_status(app: &mut App, root: PathBuf, s: Status) {
    let old = app.git.repos.get(&root);
    if old == Some(&s) {
        return;
    }
    let (commit, branch) = old.map_or((false, false), |o| (o.oid != s.oid, o.branch != s.branch));
    // a new commit: the committed texts are read again
    if commit {
        forget_bases(app, &root);
    }
    if commit || branch {
        app.git.logs.remove(&root);
    }
    // the changes shown in the Git Panel are read again
    app.git.diffs.retain(|(r, _, _), _| r != &root);
    app.git.branches.remove(&root);
    app.git.repos.insert(root, s);
}

/// Reads the committed texts of a repository's files again.
#[cfg(not(target_arch = "wasm32"))]
fn forget_bases(app: &mut App, root: &Path) {
    app.git.bases.retain(|f, _| !f.starts_with(root));
    app.git.diffs.retain(|(r, _, _), _| r != root);
    app.git.blames.clear();
    app.git.branches.remove(root);
    app.git.logs.remove(root);
    app.git.stashes.remove(root);
    app.git.tags.remove(root);
    app.git.worktrees.remove(root);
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

/// Opens file `path` with the caret on line `line` (from 0).
fn open_at(app: &mut App, path: &Path, line: Option<usize>) {
    let Some(line) = line else {
        app.open_path(path);
        return;
    };
    let at = path.to_path_buf();
    app.open_path_then(path, move |app| caret_at(app, &at, line));
}

fn caret_at(app: &mut App, path: &Path, line: usize) {
    if app.tab().doc.path.as_deref() == Some(path) {
        let tab = app.tab();
        let l = line.min(tab.doc.len_lines().saturating_sub(1));
        let pos = tab.doc.line_start(l);
        tab.doc.set_caret(pos, false);
        tab.view.reveal_caret = true;
        tab.view.focus = true;
    }
}

/// Runs a command of [`MENU`].
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_GIT_PANEL => app.panels.toggle(crate::panels::Panel::Git),
        CMD_GITHUB_PANEL | CMD_GITHUB_NEW_PULL | CMD_GITHUB_OF_BRANCH => github::run(app, ctx, id),
        CMD_GIT_HISTORY | CMD_GIT_STASHES | CMD_GIT_TAGS | CMD_GIT_WORKTREES => {
            if !app.panels.is_open(crate::panels::Panel::Git) {
                app.panels.toggle(crate::panels::Panel::Git);
            }
            app.git.view = match id {
                CMD_GIT_HISTORY => PanelView::History,
                CMD_GIT_TAGS => PanelView::Tags,
                CMD_GIT_WORKTREES => PanelView::Worktrees,
                _ => PanelView::Stashes,
            };
        }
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
            let on = app.git.blame_off;
            app.git.show_blame(&mut app.tabs, on);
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
    if id == CMD_GIT_INIT {
        dialogs::open_init(app, ctx);
        return;
    }
    let path = app.tab().doc.path.clone();
    if id == CMD_GIT_REFRESH {
        app.git.ask_again();
        return;
    }
    let Some(root) = current_root(app) else {
        app.notify(ctx, why_none(app));
        return;
    };
    let ask = match id {
        CMD_GIT_REBASE => Some(ops::Ask::Rebase(ops::From::Local)),
        CMD_GIT_RESET => Some(ops::Ask::Reset("HEAD~1".into())),
        CMD_GIT_NEW_WORKTREE => Some(ops::Ask::Worktree("HEAD".into())),
        CMD_GIT_NEW_TAG => Some(ops::Ask::Tag("HEAD".into())),
        CMD_GIT_FORCE_PUSH => Some(ops::Ask::ForcePush),
        _ => None,
    };
    if let Some(what) = ask {
        app.git.ask_dialog(ctx, &root, what);
        return;
    }
    if id == CMD_GIT_UNDO {
        dialogs::open_undo(app, ctx, &root);
        return;
    }
    if matches!(id, CMD_GIT_STASH | CMD_GIT_STASH_POP) {
        let (title, args) = if id == CMD_GIT_STASH {
            ("Stash", stash::push_args("", true, false))
        } else {
            ("Pop stash", vec!["stash".into(), "pop".into()])
        };
        app.git.command(ctx, &root, title, args, Show::Notify);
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
        app.notify(ctx, why_none(app));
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
    if matches!(id, CMD_GIT_COPY_PERMALINK | CMD_GIT_OPEN_ON_REMOTE) {
        let lines = {
            let doc = &app.tab().doc;
            let (start, end) = (doc.sel.start(), doc.sel.end());
            let first = doc.line_of(start);
            let mut last = doc.line_of(end);
            // a selection that ends at the start of a line leaves it out
            if last > first && doc.line_start(last) == end {
                last -= 1;
            }
            (first + 1, last + 1)
        };
        app.git.ask_link(
            ctx,
            &root,
            rel,
            String::new(),
            lines,
            id == CMD_GIT_OPEN_ON_REMOTE,
        );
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
            note: Box::new(undo::Note::None),
            open: None,
        }
    });
}

// ----- the Git Panel ---------------------------------------------------------

/// Why a folder should be a git repository, and the button that makes it
/// one. Whether it was clicked.
pub fn init_button(ui: &mut egui::Ui) -> bool {
    ui.add(egui::Label::new(dialogs::WHY_GIT).wrap());
    ui.add_space(4.0);
    ui.button("Initialize Git Repository...").clicked()
}

/// The last part of a path, or all of it for a drive.
fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// The Git Panel where git did not say whether the folders are in a
/// repository: what it said, and what can be done. Whether there was one.
#[cfg(not(target_arch = "wasm32"))]
fn failed_ui(app: &mut App, ui: &mut egui::Ui) -> bool {
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let dir = tab.doc.path.as_deref().and_then(Path::parent);
    let dirs = app.panels.folders.iter().map(PathBuf::as_path).chain(dir);
    let mut failed: Vec<(PathBuf, String)> = Vec::new();
    for d in dirs {
        // (without git, all of them say the same)
        let Some(e) = app.git.failed.get(d) else {
            continue;
        };
        if !failed.iter().any(|(_, other)| other == e) {
            failed.push((d.to_path_buf(), e.clone()));
        }
    }
    let (mut again, mut trust) = (false, None);
    for (d, e) in &failed {
        let said = crate::said!("Git cannot open the folder {}:", name_of(d));
        ui.add(egui::Label::new(said).wrap())
            .on_hover_text(d.display().to_string());
        ui.add_space(4.0);
        let safe = refused(e);
        let shown = match safe {
            Some(_) => e.lines().next().unwrap_or_default(),
            None => e.as_str(),
        };
        egui::Frame::group(ui.style())
            .fill(roles().caution)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(egui::RichText::as_is(shown)).wrap());
            });
        ui.add_space(4.0);
        if safe.is_some() {
            ui.add(egui::Label::new(dialogs::WHY_REFUSED).wrap());
            ui.add_space(4.0);
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(safe) = safe {
                if ui.button("Trust This Repository...").clicked() {
                    trust = Some((d.clone(), safe));
                }
            }
            again |= ui.button("Try Again").clicked();
        });
        ui.add_space(8.0);
    }
    if again {
        app.git.ask_again();
    }
    if let Some((folder, safe)) = trust {
        dialogs::ask_trust(app, folder, safe);
    }
    !failed.is_empty()
}

/// The Git Panel where neither the active document nor a folder of Folder
/// as Workspace is in a repository: says so, and offers to make one of the
/// folder, then of the document's own folder where that is another.
#[cfg(not(target_arch = "wasm32"))]
fn no_repository_ui(app: &mut App, ui: &mut egui::Ui) {
    if failed_ui(app, ui) {
        return;
    }
    let file = app.tab().doc.path.clone();
    let folders = &app.panels.folders;
    ui.add_space(6.0);
    let dir = file.as_deref().and_then(Path::parent);
    if (folders.iter().map(PathBuf::as_path).chain(dir)).any(|d| !app.git.roots.contains_key(d)) {
        // git has not answered yet
        ui.busy();
        return;
    }
    let is_in = |d: &Path| (file.as_deref()).is_some_and(|f| crate::autosave::is_in(f, d));
    let folder = folders.iter().find(|d| is_in(d)).or(folders.first());
    let text = |ui: &mut egui::Ui, text: String, path: &Path| {
        ui.add(egui::Label::new(text).wrap())
            .on_hover_text(path.display().to_string());
        ui.add_space(4.0);
    };
    if let Some(d) = folder {
        let more = match folders.len() - 1 {
            0 => "is not in a git repository.".to_string(),
            1 => "and the other folder in the Explorer are not in a git repository.".to_string(),
            n => format!("and the {n} other folders in the Explorer are not in a git repository."),
        };
        text(ui, crate::said!("The folder {} {more}", name_of(d)), d);
    }
    if let Some(f) = &file {
        let said = match folder {
            Some(_) => crate::said!("The file {} is not in a git repository either.", name_of(f)),
            None => crate::said!("The file {} is not in a git repository.", name_of(f)),
        };
        text(ui, said, f);
    }
    if folder.is_none() && file.is_none() {
        ui.add(egui::Label::new("Open a folder, or a file from a git repository.").wrap());
        return;
    }
    ui.add_space(2.0);
    ui.add(egui::Label::new(dialogs::WHY_GIT).wrap());
    ui.add_space(6.0);
    let mut init = None;
    let label = |d: &Path| format!("Initialize Git in {}...", name_of(d));
    let first = folder.map(PathBuf::as_path).or(dir);
    if let Some(d) = first {
        let button = crate::dialog::primary_button(ui.visuals(), &label(d)).truncate();
        if ui
            .add(button)
            .on_hover_text(d.display().to_string())
            .clicked()
        {
            init = Some(d.to_path_buf());
        }
    }
    // the document's folder is another one
    if let (Some(d), Some(f), Some(dir)) = (folder.filter(|d| !is_in(d)), &file, dir) {
        ui.add_space(8.0);
        egui::Frame::group(ui.style())
            .fill(roles().caution)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let warning = format!(
                    "{} is not in the folder that is open in the Explorer. A repository in {} will not keep this file, which needs one in its own folder.",
                    name_of(f),
                    name_of(d)
                );
                ui.add(egui::Label::new(warning).wrap())
                    .on_hover_text(f.display().to_string());
                ui.add_space(4.0);
                if ui
                    .add(egui::Button::new(label(dir)).truncate())
                    .on_hover_text(dir.display().to_string())
                    .clicked()
                {
                    init = Some(dir.to_path_buf());
                }
            });
    }
    if let Some(folder) = init {
        dialogs::ask_init(app, folder);
    }
}

/// View > Git Panel: the branch, the staged and unstaged files, a commit
/// message and the commands for them.
pub fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
    if crate::platform::IS_WEB {
        ui.label("Git is not available in the web app.");
        return;
    }
    let Some(root) = current_root(app) else {
        #[cfg(not(target_arch = "wasm32"))]
        no_repository_ui(app, ui);
        return;
    };
    let ctx = ui.ctx().clone();
    // the panel shows the folder's repository, not the document's
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let file =
        (tab.doc.path.as_deref()).filter(|f| app.git.root_known(f) && app.git.root_of(f).is_none());
    if let Some(file) = file {
        ui.add_space(2.0);
        let failed = file.parent().and_then(|d| app.git.failed.get(d));
        let note = match failed.and_then(|e| e.lines().next()) {
            Some(e) => format!("{}: {e}", name_of(file)),
            None => format!("{} is not in a git repository.", name_of(file)),
        };
        ui.add(egui::Label::new(egui::RichText::new(note).small().weak()).wrap())
            .on_hover_text(file.display().to_string());
    }
    let status = app.git.repos.get(&root).cloned();
    let name = name_of(&root);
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
            ui.busy();
        }
    });
    ui.horizontal(|ui| {
        if ui.button("⟳").on_hover_text("Refresh").clicked() {
            app.git.polled.remove(&root);
            app.git.diffs.retain(|(r, _, _), _| r != &root);
            app.git.logs.remove(&root);
            app.git.stashes.remove(&root);
            app.git.tags.remove(&root);
            app.git.worktrees.remove(&root);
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
        dialogs::undo_button(app, ui, &root, &mut act);
    });
    let files = status.as_ref().map(|s| s.files.clone()).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        let stashes = app.git.stashes.get(&root).map_or(0, Vec::len);
        let changes = files.len();
        for (view, label) in [
            (
                PanelView::Changes,
                if changes > 0 {
                    crate::said!("Changes ({changes})")
                } else {
                    crate::native_lang::ui("Changes").into_owned()
                },
            ),
            (
                PanelView::History,
                crate::native_lang::ui("History").into_owned(),
            ),
            (
                PanelView::Stashes,
                if stashes > 0 {
                    crate::said!("Stashes ({stashes})")
                } else {
                    crate::native_lang::ui("Stashes").into_owned()
                },
            ),
            (PanelView::Tags, crate::native_lang::ui("Tags").into_owned()),
            (
                PanelView::Worktrees,
                crate::native_lang::ui("Worktrees").into_owned(),
            ),
        ] {
            if ui.selectable_label(app.git.view == view, label).clicked() {
                app.git.view = view;
            }
        }
    });
    // the stash count of the tab above is known before the tab is opened
    #[cfg(not(target_arch = "wasm32"))]
    if !app.git.stashes.contains_key(&root) {
        app.git.ask_stashes(&ctx, &root);
    }
    operation_ui(ui, status.as_ref(), &mut act);
    if app.git.view != PanelView::Changes {
        output_ui(app, ui, true);
    }
    match app.git.view {
        PanelView::Tags => dialogs::tags_ui(app, ui, &root, &mut act),
        PanelView::Worktrees => dialogs::worktrees_ui(app, ui, &root, &mut act),
        PanelView::History => history_ui(app, ui, &root, &mut act),
        PanelView::Stashes => stashes_ui(app, ui, &root, !files.is_empty(), &mut act),
        PanelView::Changes => changes_ui(app, ui, &root, status.is_none(), &files, &mut act),
    }
    if app.git.picker {
        let fresh = picker_toggled || std::mem::take(&mut app.git.picker_new);
        branch_picker(app, &ctx, &root, picker_at, fresh, &mut act);
    }
    panel_acts(app, &ctx, &root, &files, act);
}

/// The output of the last command, or with `errors` only what went wrong.
fn output_ui(app: &mut App, ui: &mut egui::Ui, errors: bool) {
    let Some((text, error)) = &app.git.output else {
        return;
    };
    if errors && !*error {
        return;
    }
    let colour = if *error { roles().bad } else { app.theme.text };
    // git's hints name commands that the panel has buttons for
    let short = text
        .lines()
        .map(|l| l.rsplit('\r').next().unwrap_or(l))
        .filter(|l| !l.starts_with("hint:"))
        .take(4)
        .collect::<Vec<_>>()
        .join("\n");
    ui.add(egui::Label::new(egui::RichText::new(short).small().color(colour)).wrap())
        .on_hover_text(text.as_str());
}

/// A merge, rebase, cherry-pick or revert that stopped, for conflicts or
/// at a commit to edit: go on, skip the commit or abort.
fn operation_ui(ui: &mut egui::Ui, status: Option<&Status>, act: &mut PanelActs) {
    let Some((s, op)) = status.and_then(|s| Some((s, s.operation?))) else {
        return;
    };
    let conflicted = s.files.iter().filter(|f| f.conflicted()).count();
    ui.add_space(2.0);
    egui::Frame::group(ui.style())
        .fill(roles().caution)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let what = match op {
                "rebase" => "Rebase",
                "cherry-pick" => "Cherry-pick",
                "revert" => "Revert",
                _ => "Merge",
            };
            ui.label(if conflicted > 0 {
                format!(
                    "{what} in progress: {conflicted} file{} with conflicts",
                    if conflicted == 1 { "" } else { "s" }
                )
            } else if op == "rebase" {
                "Rebase in progress, no conflicts left. Stage any changes for this commit, then Continue.".into()
            } else {
                format!("{what} in progress: every conflict is resolved")
            });
            ui.horizontal(|ui| {
                let cont = ui
                    .add_enabled(conflicted == 0, egui::Button::new("Continue"))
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
                // the changes there are, resolved conflicts too, are lost
                let lost = s.files.iter().filter(|f| f.worktree != '?').count();
                let lost = (lost > 0).then(|| {
                    format!(
                        "{lost} changed file{} will be set back, with the conflicts you resolved.",
                        if lost == 1 { "" } else { "s" }
                    )
                });
                if op != "merge"
                    && ui
                        .button("Skip...")
                        .on_hover_text("Leave this commit out and go on with the next one")
                        .clicked()
                {
                    act.dialog = Some(ops::Dialog::Confirm(ops::Confirm {
                        title: crate::native_lang::ui("Skip Commit").into_owned(),
                        text: format!("Leave this commit out of the {op} and go on with the next one?"),
                        warning: lost.clone(),
                        button: "Skip Commit",
                        job: ops::Job::Run("Skip", vec![op.into(), "--skip".into()]),
                    }));
                }
                if ui
                    .button("Abort...")
                    .on_hover_text(format!("Stop the {op} and go back to where it started"))
                    .clicked()
                {
                    act.dialog = Some(ops::Dialog::Confirm(ops::Confirm {
                        title: crate::said!("Abort {what}"),
                        text: format!("Stop the {op} and go back to where it started?"),
                        warning: lost,
                        button: "Abort",
                        job: ops::Job::Run("Abort", vec![op.into(), "--abort".into()]),
                    }));
                }
            });
        });
}

/// The Git Panel's Changes: a commit message, the conflicted, staged and
/// changed files.
fn changes_ui(
    app: &mut App,
    ui: &mut egui::Ui,
    root: &Path,
    loading: bool,
    files: &[FileStatus],
    act: &mut PanelActs,
) {
    let root = root.to_path_buf();
    let conflicted: Vec<&FileStatus> = files.iter().filter(|f| f.conflicted()).collect();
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
    output_ui(app, ui, false);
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
                ui.strong(crate::said!("Merge Conflicts ({})", conflicted.len()));
                for f in &conflicted {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("!")
                                .monospace()
                                .strong()
                                .color(roles().unsaved),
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
                            if ui
                                .small_button("Merge")
                                .on_hover_text("Open in the three-way merge editor")
                                .clicked()
                            {
                                act.merge = Some(root.join(&f.path));
                            }
                        });
                    });
                }
                ui.add_space(6.0);
            }
            file_section(app, ui, &root, "Staged Changes", &staged, true, act);
            file_section(app, ui, &root, "Changes", &changed, false, act);
            if loading {
                ui.busy();
            }
        });
}

/// Does what the Git Panel's clicks asked for.
fn panel_acts(
    app: &mut App,
    ctx: &egui::Context,
    root: &Path,
    files: &[FileStatus],
    act: PanelActs,
) {
    let (ctx, root) = (ctx.clone(), root.to_path_buf());
    // the web app runs no git commands
    #[cfg(target_arch = "wasm32")]
    let _ = &root;
    if let Some(text) = act.copy {
        ctx.copy_text(text);
        app.notify(&ctx, "Git: copied");
    }
    if let Some(dir) = act.folder {
        crate::file_finder::add_folder(app, dir);
    }
    if let Some(d) = act.dialog {
        app.git.dialog = Some((root.clone(), d));
        app.git.dialog_new = true;
    }
    if let Some((p, line)) = act.open {
        open_at(app, &p, line);
    }
    if let Some(p) = act.merge {
        crate::merge::open_conflict(app, &ctx, &root, &p);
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
                let pending = app.git.journals.get(&root).and_then(|j| j.pending.clone());
                app.git.busy += 1;
                app.git.spawn(
                    &ctx,
                    format!("cmd {} commit-all", root.display()),
                    move || {
                        let how = Some(undo::How::Soft);
                        let (result, note) =
                            undo::tracked(&root2, "Commit", &[], how, pending, || {
                                git(&root2, &["add", "-A"])?;
                                git(&root2, &["commit", "-m", &message])
                            });
                        Reply::Done {
                            root: root2,
                            title: crate::native_lang::ui("Commit").into_owned(),
                            result,
                            show: Show::Notify,
                            note: Box::new(note),
                            open: None,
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
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(what) = act.ask {
            app.git.ask_dialog(&ctx, &root, what);
        }
        if let Some(job) = act.job {
            app.git.start(&ctx, &root, job);
        }
        if let Some((title, args, name)) = act.show {
            app.git
                .command(&ctx, &root, title, args, Show::Tab(name, Some("diff")));
        }
        if let Some(oid) = act.link {
            app.git
                .ask_link(&ctx, &root, String::new(), oid, (1, 1), false);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (
        ctx, files, act.diff, act.run, act.apply, act.show, act.link, act.ask, act.job,
    );
}

/// The colour of lane `lane` of the commit graph.
fn lane_colour(lane: usize) -> egui::Color32 {
    let lanes = &roles().lanes;
    lanes[lane % lanes.len()]
}

/// The Git Panel's History: the commits of every branch (or the current
/// one) with their graph. Click a commit to see it, right-click for more.
fn history_ui(app: &mut App, ui: &mut egui::Ui, root: &Path, act: &mut PanelActs) {
    let mut current_only = app.git.log_current_only;
    let known = app.git.logs.get(root).cloned();
    // one row of the same height either way, so the list stays in place
    ui.horizontal(|ui| match &known {
        Some(history) if app.git.chosen.len() > 1 => dialogs::chosen_bar(app, ui, history, act),
        _ => {
            ui.checkbox(&mut current_only, "Current branch only")
                .on_hover_text("Show the checked-out branch's commits, not every branch's");
        }
    });
    if current_only != app.git.log_current_only {
        app.git.log_current_only = current_only;
        app.git.logs.remove(root);
    }
    let Some(history) = app.git.logs.get(root).cloned() else {
        #[cfg(not(target_arch = "wasm32"))]
        app.git.ask_log(&ui.ctx().clone(), root, current_only);
        ui.busy();
        return;
    };
    if history.commits.is_empty() {
        ui.label("No commits yet.");
        return;
    }
    if history.commits.len() >= LOG_LIMIT {
        ui.label(
            egui::RichText::new(format!("The newest {LOG_LIMIT} commits"))
                .small()
                .weak(),
        );
    }
    let head = app.git.repos.get(root).map(|s| s.oid.clone());
    let row_h = (ui.text_style_height(&egui::TextStyle::Body) + 6.0).max(20.0);
    let lane_w = 12.0;
    let graph_w = lane_w * history.width.clamp(1, 12) as f32 + 4.0;
    let text = app.theme.text;
    egui::ScrollArea::vertical()
        .id_salt("git_history")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, history.commits.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let c = &history.commits[i];
                let row = &history.rows[i];
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), row_h),
                    egui::Sense::click(),
                );
                let picked = if app.git.chosen.is_empty() {
                    app.git.picked.as_deref() == Some(c.oid.as_str())
                } else {
                    app.git.chosen.contains(&c.oid)
                };
                let painter = ui.painter_at(rect);
                if picked {
                    painter.rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
                } else if resp.hovered() {
                    painter.rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
                }
                // the graph
                let gp = ui.painter_at(egui::Rect::from_min_size(
                    rect.min,
                    egui::vec2(graph_w, row_h),
                ));
                let x = |lane: usize| rect.left() + 2.0 + lane_w * (lane as f32 + 0.5);
                let (top, mid, bottom) = (rect.top(), rect.center().y, rect.bottom());
                for &(a, b) in &row.top {
                    gp.line_segment(
                        [egui::pos2(x(a), top), egui::pos2(x(b), mid)],
                        egui::Stroke::new(1.6, lane_colour(if a == b { a } else { b.max(a) })),
                    );
                }
                for &(a, b) in &row.bottom {
                    gp.line_segment(
                        [egui::pos2(x(a), mid), egui::pos2(x(b), bottom)],
                        egui::Stroke::new(1.6, lane_colour(if a == b { a } else { b.max(a) })),
                    );
                }
                let dot = egui::pos2(x(row.lane), mid);
                let colour = lane_colour(row.lane);
                if head.as_deref() == Some(c.oid.as_str()) {
                    gp.circle_filled(dot, 5.0, ui.visuals().panel_fill);
                    gp.circle_stroke(dot, 5.0, egui::Stroke::new(2.0, colour));
                    gp.circle_filled(dot, 2.5, colour);
                } else if c.parents.len() > 1 {
                    gp.circle_filled(dot, 4.0, ui.visuals().panel_fill);
                    gp.circle_stroke(dot, 4.0, egui::Stroke::new(1.6, colour));
                } else {
                    gp.circle_filled(dot, 4.0, colour);
                }
                // the branches and tags, then the subject
                let font = egui::TextStyle::Body.resolve(ui.style());
                let small = egui::TextStyle::Small.resolve(ui.style());
                let mut left = rect.left() + graph_w + 4.0;
                let right_text = format!("{} · {}", c.author, c.when);
                let right = painter.layout_no_wrap(
                    right_text,
                    small.clone(),
                    ui.visuals().weak_text_color(),
                );
                // the author and age when the row is wide enough for them
                let show_right = rect.width() - graph_w > right.size().x + 200.0;
                let right_x = if show_right {
                    rect.right() - right.size().x - 4.0
                } else {
                    rect.right()
                };
                for r in &c.refs {
                    let (label, fill) = if let Some(t) = r.strip_prefix("tag: ") {
                        (format!("🏷 {t}"), roles().warn)
                    } else if let Some(b) = r.strip_prefix("HEAD -> ") {
                        (b.to_string(), roles().good)
                    } else if r == "HEAD" {
                        ("HEAD".to_string(), roles().good)
                    } else if r.contains('/') {
                        (r.clone(), roles().neutral)
                    } else {
                        (r.clone(), colour)
                    };
                    let g = painter.layout_no_wrap(label, small.clone(), text);
                    let w = g.size().x + 8.0;
                    if left + w > right_x - 60.0 {
                        break;
                    }
                    let badge = egui::Rect::from_min_size(
                        egui::pos2(left, mid - g.size().y / 2.0 - 1.0),
                        egui::vec2(w, g.size().y + 2.0),
                    );
                    painter.rect_filled(badge, 3.0, fill.gamma_multiply(0.30));
                    painter.rect_stroke(
                        badge,
                        3.0,
                        egui::Stroke::new(1.0, fill.gamma_multiply(0.8)),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(egui::pos2(left + 4.0, mid - g.size().y / 2.0), g, text);
                    left += w + 4.0;
                }
                let room = (right_x - left - 8.0).max(0.0);
                let mut job =
                    egui::text::LayoutJob::simple_singleline(c.subject.clone(), font, text);
                job.wrap = egui::text::TextWrapping::truncate_at_width(room);
                let g = painter.layout_job(job);
                painter.galley(egui::pos2(left, mid - g.size().y / 2.0), g, text);
                if show_right {
                    painter.galley(egui::pos2(right_x, mid - right.size().y / 2.0), right, text);
                }
                let resp = resp.on_hover_text(format!(
                    "{}\n{} <{}>\n{}\n\n{}\n\nClick to show the commit, right-click for more\n{}",
                    c.oid,
                    c.author,
                    c.email,
                    c.date,
                    c.subject,
                    crate::shortcuts::shown("Ctrl+click or Shift+click to pick several")
                ));
                if resp.clicked() {
                    let keys = ui.input(|i| i.modifiers);
                    if keys.command || keys.shift {
                        dialogs::choose(&mut app.git, &history, i, keys.shift);
                    } else {
                        app.git.chosen.clear();
                        app.git.picked = Some(c.oid.clone());
                        act.show = Some(show_commit(c));
                    }
                }
                resp.context_menu(|ui| {
                    if !app.git.chosen.contains(&c.oid) {
                        app.git.chosen.clear();
                    }
                    app.git.picked = Some(c.oid.clone());
                    if ui.button("Show Commit").clicked() {
                        act.show = Some(show_commit(c));
                        ui.close();
                    }
                    if ui.button("Copy Commit Hash").clicked() {
                        act.copy = Some(c.oid.clone());
                        ui.close();
                    }
                    if ui.button("Copy Commit Permalink").clicked() {
                        act.link = Some(c.oid.clone());
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button("Check Out (Detached)")
                        .on_hover_text("Check out this commit, with no branch")
                        .clicked()
                    {
                        act.run = Some((
                            "Check out",
                            vec!["switch".into(), "--detach".into(), c.oid.clone()],
                        ));
                        ui.close();
                    }
                    dialogs::commit_menu(app, ui, root, c, &history, act);
                });
            }
        });
}

/// `git show` of commit `c`, for a tab.
fn show_commit(c: &graph::Commit) -> (&'static str, Vec<String>, String) {
    (
        "Show commit",
        vec![
            "show".into(),
            "--no-color".into(),
            "--no-ext-diff".into(),
            "--stat".into(),
            "--patch".into(),
            c.oid.clone(),
        ],
        format!("{}.diff", c.short()),
    )
}

/// The Git Panel's Stashes: stash the changes (with a message), and the
/// stashes to apply, pop, look at or drop.
fn stashes_ui(
    app: &mut App,
    ui: &mut egui::Ui,
    root: &Path,
    has_changes: bool,
    act: &mut PanelActs,
) {
    ui.add_space(2.0);
    ui.add(
        egui::TextEdit::singleline(&mut app.git.stash_message)
            .hint_text("Stash message (optional)")
            .desired_width(f32::INFINITY),
    );
    let mut untracked = !app.git.stash_tracked_only;
    ui.horizontal(|ui| {
        let stash = ui
            .add_enabled(has_changes, egui::Button::new("Stash"))
            .on_hover_text("Put the changes aside and go back to the last commit");
        if stash.clicked() {
            act.run = Some((
                "Stash",
                stash::push_args(&app.git.stash_message, untracked, false),
            ));
            app.git.stash_message.clear();
        }
        let staged = app
            .git
            .repos
            .get(root)
            .is_some_and(|s| s.files.iter().any(|f| f.staged()));
        let only = ui
            .add_enabled(staged, egui::Button::new("Stash Staged"))
            .on_hover_text("Put the staged changes aside, keep the others");
        if only.clicked() {
            act.run = Some((
                "Stash",
                stash::push_args(&app.git.stash_message, false, true),
            ));
            app.git.stash_message.clear();
        }
        ui.checkbox(&mut untracked, "New files too")
            .on_hover_text("Also stash files git does not track yet");
    });
    app.git.stash_tracked_only = !untracked;
    ui.separator();
    let Some(list) = app.git.stashes.get(root).cloned() else {
        ui.busy();
        return;
    };
    if list.is_empty() {
        ui.label("No stashes.");
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("git_stashes")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for s in &list {
                let resp = ui
                    .add(
                        egui::Label::new(egui::RichText::new(s.short_message()).strong())
                            .sense(egui::Sense::click())
                            .truncate(),
                    )
                    .on_hover_text(format!(
                        "{}\n{}\n{}\nClick to see its changes",
                        s.name, s.message, s.when
                    ));
                if resp.clicked() {
                    act.show = Some((
                        "Show stash",
                        vec![
                            "stash".into(),
                            "show".into(),
                            "--no-color".into(),
                            "--no-ext-diff".into(),
                            "--stat".into(),
                            "--patch".into(),
                            s.name.clone(),
                        ],
                        format!("{}.diff", s.name),
                    ));
                }
                ui.horizontal(|ui| {
                    let mut meta = s.when.clone();
                    if let Some(b) = s.branch() {
                        meta = format!("{b} · {meta}");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        stash_buttons(app, ui, s, act);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(meta).small().weak())
                                    .truncate(),
                            );
                        });
                    });
                });
                ui.add_space(4.0);
            }
        });
}

/// A stash's buttons, right to left: drop, pop, apply.
fn stash_buttons(app: &mut App, ui: &mut egui::Ui, s: &stash::Stash, act: &mut PanelActs) {
    let armed = app.git.drop_armed.as_deref() == Some(s.name.as_str());
    let drop = if armed {
        ui.small_button(egui::RichText::new("Drop?").color(roles().bad))
            .on_hover_text("Click again to delete the stash for good")
    } else {
        ui.small_button("🗑")
            .on_hover_text("Drop (delete) the stash")
    };
    if drop.clicked() {
        if armed {
            act.run = Some((
                "Drop stash",
                vec!["stash".into(), "drop".into(), s.name.clone()],
            ));
            app.git.drop_armed = None;
        } else {
            app.git.drop_armed = Some(s.name.clone());
        }
    }
    if ui
        .small_button("Pop")
        .on_hover_text("Apply the changes and drop the stash")
        .clicked()
    {
        act.run = Some((
            "Pop stash",
            vec!["stash".into(), "pop".into(), s.name.clone()],
        ));
    }
    if ui
        .small_button("Apply")
        .on_hover_text("Apply the changes and keep the stash")
        .clicked()
    {
        act.run = Some((
            "Apply stash",
            vec!["stash".into(), "apply".into(), s.name.clone()],
        ));
    }
}

/// What the Git Panel's clicks ask for, done once it is drawn.
#[derive(Default)]
struct PanelActs {
    /// A git command: its title and arguments.
    run: Option<(&'static str, Vec<String>)>,
    /// A file to open, at a line.
    open: Option<(PathBuf, Option<usize>)>,
    /// A file with conflicts for the merge editor.
    merge: Option<PathBuf>,
    /// The diff of a file in a tab.
    diff: Option<String>,
    /// A hunk to stage (false) or unstage (true): its patch.
    apply: Option<(String, bool)>,
    /// A file whose changes to show or hide (path, staged).
    toggle: Option<(String, bool)>,
    /// A git command whose output opens in a tab: its title, arguments
    /// and the tab's name.
    show: Option<(&'static str, Vec<String>, String)>,
    /// A commit whose permalink to copy.
    link: Option<String>,
    /// Text to copy.
    copy: Option<String>,
    /// A dialog to open: at once, or once what it shows is known.
    dialog: Option<ops::Dialog>,
    ask: Option<ops::Ask>,
    /// An action to carry out.
    job: Option<ops::Job>,
    /// A folder to add to Folder as Workspace.
    folder: Option<PathBuf>,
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
        ui.strong(format!(
            "{} ({})",
            crate::native_lang::ui(title),
            list.len()
        ));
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
            'A' | '?' => (if code == '?' { "U" } else { "A" }, roles().good),
            'D' => ("D", roles().bad),
            'R' => ("R", roles().changed),
            _ => ("M", roles().warn),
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
            ui.busy();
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
    let green = roles().good;
    let red = roles().bad;
    for (i, h) in diff.hunks.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(indent);
            let head = crate::said!(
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
                                egui::RichText::new(crate::said!(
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
                    ui.busy();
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
                            egui::Button::new(crate::said!("＋ Create branch \"{typed}\"")),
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
pub(crate) mod tests {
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
    pub(crate) fn repo(name: &str, text: &str) -> Option<PathBuf> {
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
    fn committed_texts_of_many_files_at_once() {
        let Some(dir) = repo("bases", "one\n") else {
            return; // no git here
        };
        let sub = dir.join("a folder");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("b c.txt"), "HEAD:./x missing\n\ntwo\n").unwrap();
        std::fs::write(sub.join("empty.txt"), "").unwrap();
        std::fs::write(sub.join("latin.txt"), b"caf\xe9\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "*.tmp\n").unwrap();
        git(&dir, &["add", "."]).unwrap();
        git(&dir, &["commit", "-q", "-m", "Second"]).unwrap();
        // changed since: the committed text counts
        std::fs::write(sub.join("b c.txt"), "changed\n").unwrap();
        let names = ["b c.txt", "new.txt", "empty.txt", "x.tmp", "latin.txt"];
        let files: Vec<PathBuf> = names.iter().map(|n| sub.join(n)).collect();
        let shown = |bases: Vec<Base>| -> Vec<String> {
            let show = |b| match b {
                Base::Text(t) => t.to_string(),
                Base::New => "(new)".into(),
                Base::Ignored => "(ignored)".into(),
            };
            bases.into_iter().map(show).collect()
        };
        let all = shown(read_bases(&sub, &files));
        let expected = [
            "HEAD:./x missing\n\ntwo\n",
            "(new)",
            "",
            "(ignored)",
            "caf\u{fffd}\n",
        ];
        assert_eq!(all, expected);
        // the same as one by one
        for (file, text) in files.iter().zip(expected) {
            let one = shown(read_bases(&sub, std::slice::from_ref(file)));
            assert_eq!(one, [text]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn why_git_refuses() {
        let said = |dir: &str| {
            format!(
                "fatal: detected dubious ownership in repository at '/w/x'\nTo add an exception for this directory, call:\n\n\tgit config --global --add safe.directory {dir}"
            )
        };
        for (dir, plain) in [
            ("/home/me/x", "/home/me/x"),
            ("'/w/a b'", "/w/a b"),
            ("'/w/it'\\''s'", "/w/it's"),
            ("'%(prefix)///nas/x'", "%(prefix)///nas/x"),
        ] {
            assert_eq!(refused(&said(dir)).as_deref(), Some(plain));
            assert!(!is_none(&said(dir)));
        }
        assert_eq!(refused("git: program not found"), None);
        assert!(is_none(
            "fatal: not a git repository (or any of the parent directories): .git"
        ));
    }

    #[test]
    fn a_batch_cut_short_is_not_read() {
        assert!(parse_batch(b"abc blob 10\nshort\n", 1).is_none());
        assert!(parse_batch(b"abc blob 2\nhi\n", 2).is_none());
        assert!(parse_batch(b"fatal: no\n", 1).is_none());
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
    fn permalink_of_lines() {
        let Some(dir) = repo("link", "one\ntwo\nthree\n") else {
            return;
        };
        assert!(make_link(&dir, "a.txt", "", (1, 1)).is_err()); // no remote
        git(
            &dir,
            &["remote", "add", "origin", "git@github.com:ada/thing.git"],
        )
        .unwrap();
        let head = git(&dir, &["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();
        let (url, warn) = make_link(&dir, "a.txt", "", (2, 3)).unwrap();
        assert_eq!(
            url,
            format!("https://github.com/ada/thing/blob/{head}/a.txt#L2-L3")
        );
        // nothing pushed to the remote
        assert!(warn.unwrap().contains("not pushed"));
        let (url, _) = make_link(&dir, "", "", (1, 1)).unwrap();
        assert_eq!(url, format!("https://github.com/ada/thing/commit/{head}"));
        assert!(make_link(&dir, "new.txt", "", (1, 1)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn graph_and_stashes_of_a_repository() {
        let Some(dir) = repo("graph", "one\n") else {
            return;
        };
        git(&dir, &["switch", "-q", "-c", "side"]).unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        git(&dir, &["add", "b.txt"]).unwrap();
        git(&dir, &["commit", "-q", "-m", "Side"]).unwrap();
        git(&dir, &["switch", "-q", "main"]).unwrap();
        std::fs::write(dir.join("c.txt"), "c\n").unwrap();
        git(&dir, &["add", "c.txt"]).unwrap();
        git(&dir, &["commit", "-q", "-m", "Main"]).unwrap();
        git(&dir, &["merge", "-q", "--no-edit", "side"]).unwrap();
        let out = git(
            &dir,
            &[
                "log",
                "--topo-order",
                "--all",
                "--decorate=short",
                "--date=format:%Y-%m-%d %H:%M",
                graph::FORMAT,
            ],
        )
        .unwrap();
        let commits = graph::parse(&out);
        assert_eq!(commits.len(), 4);
        assert_eq!(commits[0].parents.len(), 2);
        assert!(commits[0].refs.iter().any(|r| r == "HEAD -> main"));
        let rows = graph::layout(&commits);
        assert_eq!(rows.iter().map(|r| r.width).max(), Some(2));
        // stash a change and a new file, then pop it
        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        std::fs::write(dir.join("new.txt"), "new\n").unwrap();
        let args = stash::push_args("try it", true, false);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        git(&dir, &args).unwrap();
        assert!(!dir.join("new.txt").exists());
        let list = stash::parse(&git(&dir, &["stash", "list", stash::FORMAT]).unwrap());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].short_message(), "try it");
        assert_eq!(list[0].branch(), Some("main"));
        git(&dir, &["stash", "pop", &list[0].name]).unwrap();
        assert!(dir.join("new.txt").exists());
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
