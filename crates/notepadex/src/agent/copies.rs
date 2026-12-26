//! A job's own copy of the project, so that several agents can work at
//! once without getting in each other's way, or the user's.
//!
//! The copy is a git worktree for each repository of the project, in
//! [`root`], outside the project. It starts as the project is now:
//! uncommitted changes, new files and the unsaved text of open documents
//! included, what git ignores left out. That state is the copy's `base`.
//! What the job changed since is the difference from it ([`gather`]), and
//! goes into the project when the user says so ([`merge`]), merged with
//! what happened there meanwhile.
//!
//! Nothing here touches the repository's branches, index or files: a
//! worktree has its own index, and the base is a commit of no branch.
//! The functions run git and wait for it; the panel calls the slow ones
//! on a thread of their own.

use super::{diff_lines, DiffLine};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Files over this size that git does not know are left out of the copy.
const MAX_UNTRACKED: u64 = 50 * 1024 * 1024;
/// The most lines of a file's changes that the review shows.
const MAX_SHOWN_LINES: usize = 2000;
/// How long the folder of a copy that no thread knows is kept.
const KEEP_LOST: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// One repository's copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    /// The project's repository.
    pub repo: PathBuf,
    /// The copy's folder, named as the repository's.
    pub dir: PathBuf,
    /// The commit the job's changes are counted from.
    pub base: String,
}

impl Tree {
    pub fn to_json(&self) -> Value {
        json!({ "repo": self.repo, "dir": self.dir, "base": self.base })
    }

    pub fn from_json(v: &Value) -> Option<Tree> {
        let base = v["base"].as_str()?;
        // it is given to git as an argument
        if base.is_empty() || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Tree {
            repo: PathBuf::from(v["repo"].as_str()?),
            dir: PathBuf::from(v["dir"].as_str()?),
            base: base.to_string(),
        })
    }
}

/// Where the copies are: on this computer, not in the settings folder,
/// which may be synced.
pub fn root() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(|d| PathBuf::from(d).join("NotepadEX"))
    } else {
        None
    };
    #[cfg(not(target_arch = "wasm32"))]
    let base = base.unwrap_or_else(crate::app::local_config_dir);
    // (the web app makes no copies)
    #[cfg(target_arch = "wasm32")]
    let base: PathBuf = base.unwrap_or_else(crate::app::config_dir);
    base.join("agentCopies")
}

/// The path as git takes it (Git for Windows does not take `\\?\`).
fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

fn command(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(plain(dir))
        // the user's hooks are for their own commits and checkouts
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.longpaths=true", "-c", "core.safecrlf=false"])
        .args([
            "-c",
            "core.quotePath=false",
            "-c",
            "advice.detachedHead=false",
        ])
        .args([
            "-c",
            "user.name=NotepadEX",
            "-c",
            "user.email=agent@localhost",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn git_bytes(dir: &Path, args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    let mut c = command(dir);
    c.args(args);
    if input.is_some() {
        c.stdin(Stdio::piped());
    }
    let mut child = c.spawn().map_err(|e| format!("git: {e}"))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let out = child.wait_with_output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if e.is_empty() {
            format!("git {} failed", args.first().unwrap_or(&""))
        } else {
            e
        })
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_bytes(dir, args, None).map(|o| String::from_utf8_lossy(&o).trim().to_string())
}

/// The repository a project folder is in, when a copy of it can be made:
/// on this computer (not on a server or in WSL).
pub fn repo_of(folder: &Path) -> Option<PathBuf> {
    if nex_core::ssh::locate(folder).is_some() || nex_core::wsl::locate(folder).is_some() {
        return None;
    }
    folder
        .ancestors()
        .find(|a| a.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The project's folder `path` in the copies; itself when it is in none.
pub fn mapped(trees: &[Tree], path: &Path) -> PathBuf {
    trees
        .iter()
        .find_map(|t| {
            let rest = path.strip_prefix(&t.repo).ok()?;
            Some(if rest.as_os_str().is_empty() {
                t.dir.clone()
            } else {
                t.dir.join(rest)
            })
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// Where `path` leads, whatever links are on the way: the part that
/// exists, resolved, and the names still to be made. `None` when that
/// cannot be told.
pub(super) fn real(path: &Path) -> Option<PathBuf> {
    let mut known = path;
    let mut rest = Vec::new();
    let mut real = loop {
        if std::fs::symlink_metadata(known).is_ok() {
            break nex_core::fs::canonicalize(known).ok()?;
        }
        match (known.parent(), known.components().next_back()) {
            (Some(up), Some(Component::Normal(name))) => {
                rest.push(name);
                known = up;
            }
            _ => return None,
        }
    };
    real.extend(rest.into_iter().rev());
    Some(real)
}

/// Whether `path` is a file or folder inside `dir`, whatever links lead
/// there, and not git's own.
fn within(dir: &Path, path: &Path) -> bool {
    let Ok(dir) = nex_core::fs::canonicalize(dir) else {
        return false;
    };
    let Some(real) = real(path) else {
        return false;
    };
    match real.strip_prefix(&dir) {
        Ok(r) => {
            r.components().next().is_some()
                && r.components().all(|c| {
                    matches!(c, Component::Normal(n)
                        if !n.to_string_lossy().eq_ignore_ascii_case(".git"))
                })
        }
        Err(_) => false,
    }
}

/// Whether `path` is in one of the copies: the job may change it without
/// asking, as the user reviews it at the end.
pub fn inside(trees: &[Tree], path: &Path) -> bool {
    trees.iter().any(|t| within(&t.dir, path))
}

fn head(repo: &Path) -> Result<String, String> {
    git(repo, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).map_err(|_| {
        format!(
            "{} has no commits yet: make one first, or let the agent work in the project itself.",
            repo.display()
        )
    })
}

/// Makes the copies of the repositories the project's `roots` are in, in
/// the folder `at`, or brings the ones there to the state of the project
/// now; what a job left in them is gone then. `unsaved` is the text of
/// open documents with unsaved changes, as their files would be written.
pub fn prepare(
    at: &Path,
    roots: &[PathBuf],
    unsaved: &[(PathBuf, Vec<u8>)],
) -> Result<Vec<Tree>, String> {
    let mut repos: Vec<PathBuf> = Vec::new();
    for r in roots.iter().filter_map(|r| repo_of(r)) {
        if !repos.contains(&r) {
            repos.push(r);
        }
    }
    if repos.is_empty() {
        return Err("The project is not in a git repository on this computer.".into());
    }
    let mut trees = Vec::new();
    // git runs the repository's filters as it fills a copy
    if let Some(repo) = repos.iter().find(|r| !crate::trust::is_trusted(r)) {
        crate::trust::ask(repo, "a copy of the project for the agent");
        return Err(format!(
            "{} is not trusted. Trust it first, then try again.",
            repo.display()
        ));
    }
    for (n, repo) in repos.into_iter().enumerate() {
        let name = repo.file_name().map_or("project".into(), |n| n.to_owned());
        let dir = at.join(n.to_string()).join(name);
        let base = fill(&repo, &dir, unsaved)?;
        trees.push(Tree { repo, dir, base });
    }
    for r in roots {
        let _ = std::fs::create_dir_all(mapped(&trees, r));
    }
    Ok(trees)
}

/// Makes `dir` a worktree with what `repo` has now; its base.
fn fill(repo: &Path, dir: &Path, unsaved: &[(PathBuf, Vec<u8>)]) -> Result<String, String> {
    let head = head(repo)?;
    let usable = dir.join(".git").is_file() && git(dir, &["rev-parse", "--git-dir"]).is_ok();
    if usable {
        git(dir, &["checkout", "-q", "--detach", "--force", &head])?;
        git(dir, &["clean", "-fdq"])?;
    } else {
        if dir.exists() {
            std::fs::remove_dir_all(dir)
                .map_err(|e| format!("Cannot clear {}: {e}", dir.display()))?;
        }
        if let Some(up) = dir.parent() {
            std::fs::create_dir_all(up)
                .map_err(|e| format!("Cannot make {}: {e}", up.display()))?;
        }
        git(repo, &["worktree", "prune"])?;
        let to = plain(dir).to_string_lossy().into_owned();
        git(repo, &["worktree", "add", "-q", "--detach", &to, &head])?;
    }
    carry_over(repo, dir)?;
    if let Ok(real) = nex_core::fs::canonicalize(repo) {
        for (path, bytes) in unsaved {
            let Ok(rest) = path.strip_prefix(&real).or(path.strip_prefix(repo)) else {
                continue;
            };
            // (a file git ignores is not in the copy)
            let to = dir.join(rest);
            if to.is_file() && within(dir, &to) {
                std::fs::write(&to, bytes)
                    .map_err(|e| format!("Cannot write {}: {e}", to.display()))?;
            }
        }
    }
    git(dir, &["add", "-A"])?;
    let tree = git(dir, &["write-tree"])?;
    if git(dir, &["rev-parse", &format!("{head}^{{tree}}")])? == tree {
        return Ok(head);
    }
    let base = commit(dir, &tree, &head)?;
    // so that an agent's own `git diff` shows its changes alone
    git(dir, &["update-ref", "--no-deref", "HEAD", &base])?;
    Ok(base)
}

fn commit(dir: &Path, tree: &str, parent: &str) -> Result<String, String> {
    let message = "The project as it was when the agent started";
    git(dir, &["commit-tree", tree, "-p", parent, "-m", message])
}

/// Copies the uncommitted changes of `repo` into the worktree `dir`.
fn carry_over(repo: &Path, dir: &Path) -> Result<(), String> {
    let status = git_bytes(
        repo,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ],
        None,
    )?;
    let status = String::from_utf8_lossy(&status).into_owned();
    let changed: Vec<(&str, &str)> = status
        .split('\0')
        .filter(|e| e.len() > 3 && e.is_char_boundary(3))
        .map(|e| (&e[..2], &e[3..]))
        .collect();
    // first what is in the way, so that nothing is written through a link
    for (_, path) in &changed {
        let to = dir.join(path);
        if std::fs::symlink_metadata(&to).is_ok_and(|m| !m.is_dir()) {
            let _ = std::fs::remove_file(&to);
        }
    }
    for (code, path) in &changed {
        let (from, to) = (repo.join(path), dir.join(path));
        let Ok(meta) = std::fs::symlink_metadata(&from) else {
            continue;
        };
        if meta.is_dir() || *code == "??" && meta.len() > MAX_UNTRACKED {
            continue;
        }
        let made = to
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                if meta.is_symlink() {
                    link(&from, &to)
                } else {
                    std::fs::copy(&from, &to).map(|_| ())
                }
            });
        made.map_err(|e| format!("Cannot copy {}: {e}", from.display()))?;
    }
    Ok(())
}

/// Makes the link `from` again at `to`.
#[cfg(unix)]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
}

/// Links need a right of their own on Windows: the file instead, when it
/// leads to one.
#[cfg(not(unix))]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = std::fs::copy(from, to);
    Ok(())
}

/// A file the job changed.
#[derive(Debug, Clone)]
pub struct Change {
    /// The index of its copy.
    pub tree: usize,
    /// Its path in the repository.
    pub path: String,
    /// Its content at the start and now; `None`: no such file.
    pub base: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
    /// It became executable, or stopped being so.
    pub executable: Option<bool>,
    /// A link or a submodule, which are not carried over.
    pub special: bool,
    pub added: usize,
    pub removed: usize,
    /// What the review shows; `None` for a file that is not text.
    pub lines: Option<Vec<DiffLine>>,
    /// Checked in the review.
    pub chosen: bool,
}

/// What a job changed.
#[derive(Debug, Clone, Default)]
pub struct Review {
    pub changes: Vec<Change>,
    /// Each copy's files as a git tree, to bring a discarded job back.
    pub snapshots: Vec<String>,
    pub error: Option<String>,
}

/// What the job changed in its copies. `touched` are files it wrote, for
/// the ones git ignores.
pub fn gather(trees: &[Tree], touched: &[PathBuf]) -> Review {
    let mut out = Review::default();
    for (n, t) in trees.iter().enumerate() {
        match gather_tree(n, t, touched) {
            Ok((snapshot, changes)) => {
                out.snapshots.push(snapshot);
                out.changes.extend(changes);
            }
            Err(e) => {
                out.error = Some(e);
                break;
            }
        }
    }
    out
}

fn gather_tree(n: usize, t: &Tree, touched: &[PathBuf]) -> Result<(String, Vec<Change>), String> {
    let dir = &t.dir;
    git(dir, &["add", "-A"])?;
    let ignored: Vec<String> = touched
        .iter()
        .filter(|p| p.is_file() && within(dir, p))
        .filter_map(|p| p.strip_prefix(dir).ok())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    add(dir, &ignored)?;
    let tree = git(dir, &["write-tree"])?;
    let raw = git_bytes(
        dir,
        &["diff-tree", "-r", "-z", "--no-renames", &t.base, &tree],
        None,
    )?;
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let mut fields = raw.split('\0');
    let mut changes = Vec::new();
    // ":100644 100644 <old> <new> M", then the path
    while let (Some(info), Some(path)) = (fields.next(), fields.next()) {
        let mut f = info.trim_start_matches(':').split(' ');
        let (old, new) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
        let file = |mode: &str| mode.starts_with("100");
        let content = |tree: &str| {
            git_bytes(
                dir,
                &["cat-file", "--filters", &format!("{tree}:{path}")],
                None,
            )
        };
        let special = [old, new].iter().any(|m| !file(m) && *m != "000000");
        let (base, now) = if special {
            (None, None)
        } else {
            (
                file(old).then(|| content(&t.base)).transpose()?,
                file(new).then(|| content(&tree)).transpose()?,
            )
        };
        let mut c = Change {
            tree: n,
            path: path.to_string(),
            executable: (old != new && file(new) && (file(old) || new == "100755"))
                .then_some(new == "100755"),
            special,
            added: 0,
            removed: 0,
            lines: None,
            chosen: !special,
            base,
            new: now,
        };
        c.compare();
        changes.push(c);
    }
    Ok((tree, changes))
}

/// The text of a file's bytes; `None` when it is not text.
fn text_of(bytes: &[u8]) -> Option<String> {
    let text = nex_core::Document::from_bytes(bytes).text();
    (!text.contains('\0')).then_some(text)
}

impl Change {
    fn compare(&mut self) {
        let side = |b: &Option<Vec<u8>>| match b {
            Some(b) => text_of(b),
            None => Some(String::new()),
        };
        let (Some(old), Some(new)) = (side(&self.base), side(&self.new)) else {
            return;
        };
        if self.special {
            return;
        }
        let mut lines = diff_lines(&old, &new, 3);
        for l in &lines {
            match l {
                DiffLine::Added(_) => self.added += 1,
                DiffLine::Removed(_) => self.removed += 1,
                DiffLine::Same(_) => {}
            }
        }
        if lines.len() > MAX_SHOWN_LINES {
            lines.truncate(MAX_SHOWN_LINES);
            lines.push(DiffLine::Same("⋯".into()));
        }
        self.lines = Some(lines);
    }
}

/// Adds these paths (deleted ones too) to the worktree's index, ignored
/// or not.
fn add(dir: &Path, paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    git_bytes(
        dir,
        &[
            "--literal-pathspecs",
            "add",
            "-A",
            "-f",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        Some(paths.join("\0").into_bytes()),
    )
    .map(|_| ())
}

/// The base after the changes of `paths` went into the project: they are
/// no longer the job's.
pub fn settled(t: &Tree, paths: &[String]) -> Result<String, String> {
    // the index knows the ignored files the job wrote: it is put back
    let index = git(&t.dir, &["write-tree"])?;
    git(&t.dir, &["read-tree", &t.base])?;
    add(&t.dir, paths)?;
    let tree = git(&t.dir, &["write-tree"])?;
    git(&t.dir, &["read-tree", &index])?;
    commit(&t.dir, &tree, &t.base)
}

/// Puts the copy's files back to `tree` (a commit or a tree).
pub fn reset(t: &Tree, tree: &str) -> Result<(), String> {
    git(&t.dir, &["add", "-A"])?;
    git(&t.dir, &["read-tree", "--reset", "-u", tree]).map(|_| ())
}

/// Removes the copies in the folder `at`.
pub fn remove(at: &Path, trees: &[Tree]) {
    for t in trees {
        let dir = plain(&t.dir).to_string_lossy().into_owned();
        let _ = git(&t.repo, &["worktree", "remove", "--force", &dir]);
    }
    // only ever a folder of ours
    if at.parent() == Some(&root()) {
        let _ = std::fs::remove_dir_all(at);
    }
    for t in trees {
        let _ = git(&t.repo, &["worktree", "prune"]);
    }
}

/// Removes old copies that no thread knows (`known`: their names).
pub fn remove_lost(root: &Path, known: &[String]) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|m| m.elapsed().is_ok_and(|d| d > KEEP_LOST));
        if old && !known.iter().any(|k| **k == *e.file_name()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// What a change does to the project's file.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Write(Vec<u8>),
    Remove,
    /// The project has it already.
    Same,
    /// Both changed the same lines: the text with git's conflict markers.
    Conflict(Vec<u8>),
    /// It cannot be merged: why.
    Refused(String),
}

/// Brings what the job made of a file (`base` to `new`) into the
/// project's (`ours`). `None` is no file.
pub fn merge(base: Option<&[u8]>, new: Option<&[u8]>, ours: Option<&[u8]>) -> Outcome {
    if ours == new {
        return Outcome::Same;
    }
    if ours == base {
        return match new {
            Some(n) => Outcome::Write(n.to_vec()),
            None => Outcome::Remove,
        };
    }
    match (base, new, ours) {
        (_, None, _) => Outcome::Refused("it changed in the project meanwhile".into()),
        (_, _, None) => Outcome::Refused("it was deleted in the project meanwhile".into()),
        (None, Some(new), Some(ours)) => merge_text(b"", new, ours),
        (Some(base), Some(new), Some(ours)) => merge_text(base, new, ours),
    }
}

fn merge_text(base: &[u8], new: &[u8], ours: &[u8]) -> Outcome {
    let run = || -> std::io::Result<Outcome> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nex-merge-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let out = [("ours", ours), ("base", base), ("new", new)]
            .into_iter()
            .try_for_each(|(name, bytes)| std::fs::write(dir.join(name), bytes))
            .and_then(|()| {
                command(&dir)
                    .args(["merge-file", "-p", "-L", "Project", "-L", "Start", "-L"])
                    .args(["Agent", "ours", "base", "new"])
                    .output()
            });
        let _ = std::fs::remove_dir_all(&dir);
        let out = out?;
        // the number of conflicts; from 128 on (255: binary files) an error
        Ok(match out.status.code() {
            Some(0) => Outcome::Write(out.stdout),
            Some(1..=127) => Outcome::Conflict(out.stdout),
            _ => Outcome::Refused("both changed it, and it is not text".into()),
        })
    };
    run().unwrap_or_else(|e| Outcome::Refused(e.to_string()))
}

/// The project's file of a change; `None` when a link leads out of the
/// repository.
pub fn target(t: &Tree, c: &Change) -> Option<PathBuf> {
    let p = t.repo.join(&c.path);
    within(&t.repo, &p).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository with a commit, in a folder of its own.
    fn project(name: &str) -> Option<(PathBuf, PathBuf)> {
        let base = std::env::temp_dir().join(format!("nex-copies-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("app");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let repo = nex_core::fs::canonicalize(&repo).unwrap();
        // no git on this computer: nothing to test
        git(&repo, &["init", "-q"]).ok()?;
        std::fs::write(repo.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(repo.join("src/a.txt"), "1\n2\n3\n4\n5\n6\n7\n8\n").unwrap();
        std::fs::write(repo.join("gone.txt"), "x\n").unwrap();
        std::fs::write(repo.join("open.txt"), "saved\n").unwrap();
        git(&repo, &["add", "-A"]).unwrap();
        git(&repo, &["commit", "-q", "-m", "one"]).unwrap();
        Some((base, repo))
    }

    fn read(p: PathBuf) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn a_copy_starts_as_the_project_is_and_leaves_it_alone() {
        let Some((base, repo)) = project("start") else {
            return;
        };
        std::fs::write(repo.join("src/a.txt"), "1\n2\n3\n4\n5\n6\n7\nchanged\n").unwrap();
        std::fs::write(repo.join("new file.txt"), "new\n").unwrap();
        std::fs::write(repo.join("x.log"), "ignored\n").unwrap();
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        let status = || git(&repo, &["status", "--porcelain"]).unwrap();
        let before = (
            status(),
            git(&repo, &["log", "--all", "--format=%H"]).unwrap(),
        );

        // the project is a folder of the repository
        let roots = [repo.join("src")];
        let unsaved = [
            (repo.join("open.txt"), b"typed\n".to_vec()),
            (repo.join("x.log"), b"typed\n".to_vec()),
        ];
        let at = base.join("copies/1");
        let mut trees = prepare(&at, &roots, &unsaved).unwrap();
        assert_eq!(trees.len(), 1);
        let dir = trees[0].dir.clone();
        assert_eq!(mapped(&trees, &roots[0]), dir.join("src"));
        assert!(read(dir.join("src/a.txt")).ends_with("changed\n"));
        assert_eq!(read(dir.join("new file.txt")), "new\n");
        assert_eq!(read(dir.join("open.txt")), "typed\n");
        assert!(!dir.join("gone.txt").exists() && !dir.join("x.log").exists());
        // none of that is the job's
        assert!(gather(&trees, &[]).changes.is_empty());
        assert_eq!(before.0, status());

        // the job changes, makes and deletes files, an ignored one too
        std::fs::write(dir.join("src/a.txt"), "one\n2\n3\n4\n5\n6\n7\nchanged\n").unwrap();
        std::fs::write(dir.join("made.txt"), "made\n").unwrap();
        std::fs::write(dir.join("job.log"), "log\n").unwrap();
        std::fs::remove_file(dir.join("new file.txt")).unwrap();
        let r = gather(&trees, &[dir.join("job.log")]);
        assert_eq!(r.error, None);
        let of = |r: &Review| -> Vec<String> { r.changes.iter().map(|c| c.path.clone()).collect() };
        assert_eq!(of(&r), ["job.log", "made.txt", "new file.txt", "src/a.txt"]);
        let a = &r.changes[3];
        assert_eq!((a.added, a.removed, a.special), (1, 1, false));
        assert_eq!(r.changes[2].new, None);
        assert_eq!(r.changes[1].base, None);

        // a.txt went into the project: the others are left
        let start = trees[0].base.clone();
        trees[0].base = settled(&trees[0], &["src/a.txt".into()]).unwrap();
        assert_eq!(
            of(&gather(&trees, &[])),
            ["job.log", "made.txt", "new file.txt"]
        );
        // discarded, and brought back
        reset(&trees[0], &trees[0].base).unwrap();
        assert!(gather(&trees, &[]).changes.is_empty());
        assert!(!dir.join("made.txt").exists());
        reset(&trees[0], &r.snapshots[0]).unwrap();
        trees[0].base = start;
        assert_eq!(of(&gather(&trees, &[])).len(), 4);

        // the next job of the thread starts from the project again
        std::fs::write(repo.join("open.txt"), "later\n").unwrap();
        let trees = prepare(&at, &roots, &[]).unwrap();
        assert_eq!(trees[0].dir, dir);
        assert_eq!(read(dir.join("open.txt")), "later\n");
        assert!(gather(&trees, &[]).changes.is_empty());

        remove(&at, &trees);
        assert!(!dir.exists());
        let left = git(&repo, &["worktree", "list"]).unwrap();
        assert_eq!(left.lines().count(), 1, "{left}");
        assert_eq!(
            git(&repo, &["log", "--all", "--format=%H"]).unwrap(),
            before.1
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn only_files_of_the_copy_are_inside() {
        let base = std::env::temp_dir().join(format!("nex-inside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("copy");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        std::fs::write(dir.join(".git"), "gitdir: x").unwrap();
        let trees = [Tree {
            repo: base.join("repo"),
            dir: dir.clone(),
            base: "aa".into(),
        }];
        assert!(inside(&trees, &dir.join("src/new/file.txt")));
        assert!(inside(&trees, &dir.join("src")));
        for out in [
            dir.clone(),
            dir.join(".git"),
            dir.join(".GIT/config"),
            dir.join("src/../../other/x"),
            dir.join("new/../../other/x"),
            base.join("other/x"),
            PathBuf::from("src/x"),
        ] {
            assert!(!inside(&trees, &out), "{}", out.display());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("other"), dir.join("way")).unwrap();
            std::os::unix::fs::symlink(base.join("none"), dir.join("dangling")).unwrap();
            assert!(!inside(&trees, &dir.join("way/x")));
            assert!(!inside(&trees, &dir.join("dangling")));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn both_sides_changes_are_merged() {
        let m = |b: Option<&str>, n: Option<&str>, o: Option<&str>| {
            merge(
                b.map(str::as_bytes),
                n.map(str::as_bytes),
                o.map(str::as_bytes),
            )
        };
        let w = |s: &str| Outcome::Write(s.as_bytes().to_vec());
        let base = "1\n2\n3\n4\n5\n";
        assert_eq!(m(Some("a"), Some("b"), Some("a")), w("b"));
        assert_eq!(m(Some("a"), Some("b"), Some("b")), Outcome::Same);
        assert_eq!(m(None, Some("b"), None), w("b"));
        assert_eq!(m(Some("a"), None, Some("a")), Outcome::Remove);
        assert!(matches!(m(Some("a"), None, Some("c")), Outcome::Refused(_)));
        assert!(matches!(m(Some("a"), Some("b"), None), Outcome::Refused(_)));
        assert_eq!(
            m(
                Some(base),
                Some("one\n2\n3\n4\n5\n"),
                Some("1\n2\n3\n4\nfive\n")
            ),
            w("one\n2\n3\n4\nfive\n")
        );
        let Outcome::Conflict(c) = m(Some(base), Some("x\n2\n3\n4\n5\n"), Some("y\n2\n3\n4\n5\n"))
        else {
            panic!("no conflict");
        };
        let c = String::from_utf8(c).unwrap();
        assert_eq!(crate::git::conflicts::find(c.lines()).len(), 1);
        assert!(matches!(
            merge(Some(b"\0a"), Some(b"\0b"), Some(b"\0c")),
            Outcome::Refused(_)
        ));
    }
}
