//! Which files of a repository changed on disk since git was last asked, so
//! that git looks at those alone. `git status` of a whole repository looks
//! at every file in it, which takes long in a large one.
//!
//! The folder is watched (crate::disk_watch). A change to a file has git
//! look at that file; one to the index, a branch or a `.gitignore` can
//! change what is said of any file, and has it look at all of them.

use super::{git, FileStatus, Status};
use crate::disk_watch::{subscribe, State, Subscription};
use notify::event::{EventKind, ModifyKind};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Git is asked once nothing changed for this long,
const QUIET: Duration = Duration::from_millis(200);
/// or, when files keep changing, this long after the first change.
const LONGEST: Duration = Duration::from_secs(1);
/// How many paths git is asked about. When more changed, it is asked about
/// the folders they are in.
const MOST: usize = 100;
/// The longest list of paths, in bytes: Windows allows 32,767 characters.
const LONGEST_LIST: usize = 20_000;

/// What to ask git about.
#[derive(Debug, PartialEq, Eq)]
pub enum Ask {
    All,
    /// These files and folders, and whether all in a folder is meant.
    Paths(Vec<(String, bool)>),
}

/// What changed since git was last asked. Paths are relative to the
/// repository, with `/`.
#[derive(Debug, Default)]
pub struct Dirty {
    all: bool,
    /// Whether all in it is meant, should it be a folder: not when it is
    /// only said to be modified, as Windows says of the folder of every
    /// changed file.
    paths: BTreeMap<String, bool>,
    /// When the first and the last of these changes came.
    times: Option<(Instant, Instant)>,
    /// Files and folders git is known to ignore, such as the one a build
    /// writes to.
    ignored: HashSet<String>,
    /// The folders of submodules: git does not say what changed in them.
    submodules: Vec<String>,
}

impl Dirty {
    /// Takes in an event about the repository's folder `root`; whether it
    /// matters.
    fn note(&mut self, root: &Path, event: &notify::Event, now: Instant) -> bool {
        if event.need_rescan() {
            self.all = true;
            self.touch(now);
            return true;
        }
        let only_modified = matches!(
            event.kind,
            EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Metadata(_))
        );
        let mut matters = false;
        for path in &event.paths {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let Some(rel) = rel.to_str() else {
                self.all = true;
                matters = true;
                continue;
            };
            let rel = if cfg!(windows) {
                rel.replace('\\', "/")
            } else {
                rel.to_string()
            };
            matters |= self.note_path(rel, !only_modified);
        }
        if matters {
            self.touch(now);
        }
        matters
    }

    fn touch(&mut self, now: Instant) {
        let first = self.times.map_or(now, |(first, _)| first);
        self.times = Some((first, now));
    }

    fn note_path(&mut self, rel: String, deep: bool) -> bool {
        if rel.is_empty() {
            self.all |= deep;
            return deep;
        }
        // inside a `.git` folder: the repository's, or one of a repository
        // in it
        let mut parts = rel.split('/');
        if parts.any(|p| p == ".git") {
            let inside: Vec<&str> = parts.collect();
            let matters = if inside.is_empty() {
                deep
            } else {
                git_file_matters(&inside)
            };
            self.all |= matters;
            return matters;
        }
        if self.is_ignored(&rel) {
            return false;
        }
        let name = rel.rsplit('/').next().unwrap_or(&rel);
        if matches!(name, ".gitignore" | ".gitattributes" | ".gitmodules") {
            self.all = true;
            return true;
        }
        if self.all {
            return true;
        }
        let (rel, deep) = match self.submodules.iter().find(|s| under(&rel, s)) {
            Some(s) => (s.clone(), true),
            None => (rel, deep),
        };
        *self.paths.entry(rel).or_default() |= deep;
        if self.paths.len() > MOST {
            self.shorten();
        }
        true
    }

    fn is_ignored(&self, rel: &str) -> bool {
        if self.ignored.is_empty() {
            return false;
        }
        let folders = rel.match_indices('/').map(|(at, _)| &rel[..at]);
        folders
            .chain([rel])
            .any(|folder| self.ignored.contains(folder))
    }

    /// Puts the folders of the deepest paths in their place, until half of
    /// what is allowed is left.
    fn shorten(&mut self) {
        while self.paths.len() > MOST / 2 {
            let depth = |p: &str| p.matches('/').count();
            let deepest = self.paths.keys().map(|p| depth(p)).max().unwrap_or(0);
            if deepest == 0 {
                self.all = true;
                self.paths.clear();
                return;
            }
            let mut shorter = BTreeMap::new();
            for (p, deep) in std::mem::take(&mut self.paths) {
                match p.rsplit_once('/') {
                    Some((folder, _)) if depth(&p) == deepest => {
                        shorter.insert(folder.to_string(), true);
                    }
                    _ => *shorter.entry(p).or_default() |= deep,
                }
            }
            self.paths = shorter;
        }
    }

    /// How long until git is to be asked (None: nothing changed).
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let (first, last) = self.times?;
        let at = (last + QUIET).min(first + LONGEST);
        Some(at.saturating_duration_since(now))
    }

    /// What changed. From here on it counts as asked about.
    pub fn take(&mut self) -> Ask {
        self.times = None;
        let paths = std::mem::take(&mut self.paths);
        let long = paths.keys().map(|p| p.len() + 20).sum::<usize>() > LONGEST_LIST;
        if std::mem::take(&mut self.all) || long {
            // what is ignored may have changed too
            self.ignored.clear();
            return Ask::All;
        }
        // (a folder stands for what is in it)
        let mut out: Vec<(String, bool)> = Vec::new();
        for (p, deep) in &paths {
            let mut folders = p.match_indices('/').map(|(at, _)| &p[..at]);
            if !folders.any(|f| paths.get(f) == Some(&true)) {
                out.push((p.clone(), *deep));
            }
        }
        Ask::Paths(out)
    }

    /// Everything has to be looked at.
    pub fn set_all(&mut self, now: Instant) {
        self.all = true;
        self.touch(now);
    }
}

/// Whether `path` is `folder` or in it.
fn under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a file in a `.git` folder, by the parts of its path, says
/// something of the status: not the objects, the logs and the locks, which
/// git writes all the time.
fn git_file_matters(parts: &[&str]) -> bool {
    let Some(last) = parts.last() else {
        return false;
    };
    if last.ends_with(".lock") {
        return false;
    }
    match parts[0] {
        "HEAD" | "index" | "packed-refs" | "config" | "config.worktree" | "MERGE_HEAD"
        | "CHERRY_PICK_HEAD" | "REVERT_HEAD" => parts.len() == 1,
        // (while a rebase goes on, git writes many files in there)
        "rebase-merge" | "rebase-apply" => parts.len() == 1,
        "refs" | "reftable" => parts.len() > 1,
        "info" => matches!(*last, "exclude" | "sparse-checkout" | "attributes"),
        // a submodule's own
        "modules" => matches!(*last, "HEAD" | "index"),
        _ => false,
    }
}

/// The folders outside of `root` that hold its git files: a worktree's and
/// a submodule's `.git` is a file that names one.
fn git_dirs(root: &Path) -> Vec<PathBuf> {
    let named = |from: &Path, file: &str, prefix: &str| {
        let text = std::fs::read_to_string(from.join(file)).ok()?;
        let dir = from.join(text.trim().strip_prefix(prefix)?.trim());
        nex_core::fs::canonicalize(&dir).ok()
    };
    if !root.join(".git").is_file() {
        return Vec::new();
    }
    let Some(own) = named(root, ".git", "gitdir:").filter(|d| d.join("HEAD").is_file()) else {
        return Vec::new();
    };
    let shared = named(&own, "commondir", "")
        .filter(|d| *d != own && d.join("refs").is_dir() && d.join("objects").is_dir());
    let mut dirs = vec![own];
    dirs.extend(shared);
    dirs
}

/// Whether repository `root` can be watched. The home folder is not, nor
/// one it is in: too much is written there.
fn watchable(root: &Path, home: Option<&Path>) -> bool {
    // on a file server the system may miss changes
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if let Some(Component::Prefix(p)) = root.components().next() {
            if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)) {
                return false;
            }
        }
    }
    nex_core::ssh::locate(root).is_none()
        && nex_core::wsl::locate(root).is_none()
        && root.parent().is_some()
        && !home.is_some_and(|h| h.starts_with(root))
}

/// A repository that is watched, and how long git takes there.
pub struct Watch {
    folders: Vec<Subscription>,
    dirty: Arc<Mutex<Dirty>>,
    /// Git gave no status the last time.
    pub failed: bool,
    /// How long the last `git status` took, and when it was done.
    pub took: Duration,
    pub done: Instant,
    /// When its repository was last the current one.
    pub used: Instant,
}

impl Watch {
    pub fn new(root: &Path, ctx: &egui::Context) -> Watch {
        let dirty: Arc<Mutex<Dirty>> = Arc::default();
        let mut folders = Vec::new();
        let home = std::env::home_dir().and_then(|h| nex_core::fs::canonicalize(&h).ok());
        if watchable(root, home.as_deref()) {
            // the files of a `.git` elsewhere: its own, then the shared ones
            let others = git_dirs(root).into_iter().enumerate();
            let all = std::iter::once((root.to_path_buf(), false))
                .chain(others.map(|(n, dir)| (dir, n > 0)));
            for (dir, shared) in all {
                let (at, dirty, ctx) = (dir.clone(), dirty.clone(), ctx.clone());
                let is_root = at == root;
                folders.push(subscribe(&dir, move |event| {
                    let now = Instant::now();
                    let mut d = lock(&dirty);
                    let matters = if is_root || event.need_rescan() {
                        d.note(&at, event, now)
                    } else if event.paths.iter().any(|p| git_dir_matters(&at, p, shared)) {
                        d.set_all(now);
                        true
                    } else {
                        false
                    };
                    drop(d);
                    if matters {
                        ctx.request_repaint_after(QUIET);
                    }
                }));
            }
        }
        let now = Instant::now();
        Watch {
            folders,
            dirty,
            failed: false,
            took: Duration::ZERO,
            done: now,
            used: now,
        }
    }

    /// Whether every change is told, so that git need not be asked from
    /// time to time.
    pub fn on(&self) -> bool {
        !self.failed
            && !self.folders.is_empty()
            && self.folders.iter().all(|f| f.state() == State::On)
    }

    pub fn dirty(&self) -> MutexGuard<'_, Dirty> {
        lock(&self.dirty)
    }

    /// The same, for the thread that asks git.
    pub fn shared(&self) -> Arc<Mutex<Dirty>> {
        self.dirty.clone()
    }
}

/// Whether file `path` of the git folder `dir` matters. Of one `shared` by
/// worktrees, the index and HEAD are another worktree's.
fn git_dir_matters(dir: &Path, path: &Path, shared: bool) -> bool {
    let Ok(rel) = path.strip_prefix(dir) else {
        return false;
    };
    let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
    let common = matches!(
        parts.first(),
        Some(&("refs" | "reftable" | "packed-refs" | "config" | "info"))
    );
    git_file_matters(&parts) && (common || !shared)
}

pub fn lock(dirty: &Mutex<Dirty>) -> MutexGuard<'_, Dirty> {
    dirty.lock().unwrap_or_else(|e| e.into_inner())
}

/// Before git looks at everything: which folders are submodules.
pub fn read_submodules(root: &Path, dirty: &Mutex<Dirty>) {
    let text = std::fs::read_to_string(root.join(".gitmodules")).unwrap_or_default();
    let paths = text.lines().filter_map(|l| {
        let path = l.trim().strip_prefix("path")?.trim_start();
        Some(path.strip_prefix('=')?.trim().trim_matches('"').to_string())
    });
    lock(dirty).submodules = paths.filter(|p| !p.is_empty()).collect();
}

/// What git says of some of the files.
#[derive(Debug, Default)]
pub struct Part {
    status: Status,
    /// What it was asked about.
    paths: Vec<String>,
}

/// Asks git about `paths` alone, and learns which of them it ignores. None:
/// it has to be asked about everything.
pub fn ask(root: &Path, paths: Vec<(String, bool)>, dirty: &Mutex<Dirty>) -> Option<Part> {
    let paths: Vec<String> = paths
        .into_iter()
        .filter(|(p, deep)| *deep || !root.join(p).is_dir())
        .map(|(p, _)| p)
        .collect();
    if paths.is_empty() {
        return Some(Part::default());
    }
    let named: Vec<String> = (paths.iter())
        .map(|p| format!(":(top,literal){p}"))
        .collect();
    let mut args = vec![
        "status",
        "--porcelain=v2",
        "--branch",
        "--no-ahead-behind",
        "-z",
        "-uall",
        "--ignored=matching",
        "--",
    ];
    args.extend(named.iter().map(String::as_str));
    let out = git(root, &args).ok()?;
    let (status, ignored) = super::parse_all(&out);
    let ignored = ignored.iter().map(|p| p.trim_end_matches('/').to_string());
    lock(dirty).ignored.extend(ignored);
    Some(Part { status, paths })
}

impl Part {
    /// Whether git was asked about file `path`.
    pub fn about(&self, path: &str) -> bool {
        self.paths.iter().any(|p| under(path, p))
    }

    /// `old`, with what is said of these files in place of what it says of
    /// them. None: more than they changed.
    pub fn merge(self, old: &Status) -> Option<Status> {
        if self.paths.is_empty() {
            return Some(old.clone());
        }
        let new = self.status;
        if (&new.oid, &new.branch) != (&old.oid, &old.branch) {
            return None;
        }
        let asked: HashSet<&str> = self.paths.iter().map(String::as_str).collect();
        let was_asked = |path: &str| {
            let path = path.trim_end_matches('/');
            let folders = path.match_indices('/').map(|(at, _)| &path[..at]);
            folders.chain([path]).any(|p| asked.contains(p))
        };
        let mut now: BTreeMap<String, FileStatus> = BTreeMap::new();
        for f in new.files {
            now.insert(f.path.clone(), f);
        }
        let mut files = Vec::with_capacity(old.files.len() + now.len());
        for f in &old.files {
            match now.remove(&f.path) {
                Some(mut n) => {
                    if n.index != f.index && (n.staged() || f.staged()) {
                        // by itself a renamed file looks like a new one
                        if !matches!((f.index, n.index), ('R' | 'C', 'A')) {
                            return None;
                        }
                        n.index = f.index;
                        n.from = f.from.clone();
                    }
                    files.push(n);
                }
                None if was_asked(&f.path) => {
                    // the index changed as well
                    if f.staged() {
                        return None;
                    }
                }
                None => files.push(f.clone()),
            }
        }
        if now.values().any(FileStatus::staged) {
            return None;
        }
        files.extend(now.into_values());
        // in git's order: conflicts after changes, new files last
        files.sort_by(|a, b| {
            let group = |f: &FileStatus| match f.index {
                '?' => 2,
                'U' => 1,
                _ => 0,
            };
            (group(a), &a.path).cmp(&(group(b), &b.path))
        });
        Some(Status {
            files,
            ..old.clone()
        })
    }
}
