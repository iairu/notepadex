//! The folder that is shared, on the computer of the person who shares:
//! which of its files the others see, the search in them, and the files and
//! folders they make, rename and delete.
//!
//! What the others name is only ever looked up in the list made here. So
//! hidden files, those that `.gitignore` names and those that hold keys
//! can be neither seen nor opened nor searched, and nothing outside of the
//! folder can be reached: not with `..`, and not through a link.

use crate::hub::{Control, Line};
use crate::wire::{clean_name, Answer, Found, PersonId, ProjectInfo, Query, MAX_FILES};
use crate::{Wake, MAX_TEXT};
use nex_core::Document;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// Folders with the code of other people, which often no `.gitignore`
/// names.
const SKIPPED: &[&str] = &[
    "node_modules",
    "bower_components",
    "site-packages",
    "__pycache__",
];
/// Files that hold keys, by extension and by name.
const KEY_EXTS: &[&str] = &[
    "pem", "key", "p12", "pfx", "p8", "kdbx", "keystore", "jks", "ppk", "asc", "gpg", "age", "env",
    "tfstate", "tfvars", "ovpn",
];
const KEY_NAMES: &[&str] = &[
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.toml",
    "secrets.yaml",
    "secrets.yml",
];
/// Files that systems and git put into folders: a folder with nothing else
/// is empty.
const NOTHING: &[&str] = &[".DS_Store", ".gitkeep", "Thumbs.db", "desktop.ini"];
/// The longest path of a file somebody makes.
const MAX_PATH: usize = 1024;
/// The folder is listed again this long after the last time.
const AGAIN: Duration = Duration::from_secs(5);
/// Larger files are not searched.
const SEARCHED: u64 = 8 << 20;
/// A search ends after this many lines.
pub const MAX_FOUND: usize = 1000;
/// The bytes shown of a long line.
const EXCERPT: usize = 200;

/// Whether a file with this name may hold a key or a password.
fn holds_keys(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    KEY_EXTS.contains(&ext) || KEY_NAMES.contains(&name.as_str())
}

/// Whether others may give this name to a file or folder: it has to be one
/// that they see then, and that every system can have.
fn nameable(name: &str) -> Result<(), String> {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if name.is_empty() {
        return Err("Type a name.".into());
    }
    if name.starts_with('.') {
        return Err("Names that start with a dot are hidden, and not shared.".into());
    }
    if holds_keys(name) || SKIPPED.contains(&name) {
        return Err(format!("\"{name}\" is a name that is not shared."));
    }
    let odd = |c: char| c.is_control() || "<>:\"/\\|?*".contains(c);
    if name.contains(odd) || name.ends_with(['.', ' ']) || name.starts_with(' ') || device {
        return Err(format!("\"{name}\" cannot be the name of a file."));
    }
    Ok(())
}

/// The same for each part of a path in the folder.
fn nameable_path(rel: &str) -> Result<(), String> {
    if rel.len() > MAX_PATH {
        return Err("The name is too long.".into());
    }
    rel.split('/').try_for_each(nameable)
}

/// What the others see of the folder.
#[derive(Debug, Default, PartialEq, Eq)]
struct Listing {
    /// Sorted.
    files: Vec<String>,
    /// All folders in it that were looked into.
    dirs: BTreeSet<String>,
    /// There are more files than fit.
    cut: bool,
}

impl Listing {
    fn has(&self, rel: &str) -> bool {
        self.files.binary_search_by(|f| f.as_str().cmp(rel)).is_ok()
    }

    /// The folders without any file. One whose files are not shown is left
    /// out: its name is not shown either.
    fn empty(&self, root: &Path) -> Vec<String> {
        let mut full = BTreeSet::new();
        for f in &self.files {
            let mut dir = f.as_str();
            while let Some((up, _)) = dir.rsplit_once('/') {
                if !full.insert(up) {
                    break;
                }
                dir = up;
            }
        }
        self.dirs
            .iter()
            .filter(|d| !full.contains(d.as_str()) && bare(&root.join(d)))
            .take(MAX_FILES)
            .cloned()
            .collect()
    }
}

/// Whether there are only folders in this one.
fn bare(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|all| {
        all.into_iter().all(|e| {
            e.is_ok_and(|e| {
                NOTHING.iter().any(|n| e.file_name() == *n)
                    || e.file_type().is_ok_and(|t| t.is_dir()) && bare(&e.path())
            })
        })
    })
}

/// A path from the folder on, as the others have it.
fn shown(rel: &Path) -> Option<String> {
    // (a name that is not text could not be asked for)
    let rel = rel.to_str().filter(|r| !r.chars().any(char::is_control))?;
    Some(if cfg!(windows) {
        rel.replace('\\', "/")
    } else {
        rel.to_string()
    })
}

/// The files and folders the others see.
fn list(root: &Path) -> Listing {
    let mut out = Listing::default();
    let walk = ignore::WalkBuilder::new(root)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|e| {
            e.depth() == 0
                || !e.file_type().is_some_and(|t| t.is_dir())
                || !SKIPPED.iter().any(|s| e.file_name() == *s)
        })
        .build();
    for e in walk.flatten() {
        let Some(kind) = e.file_type().filter(|_| e.depth() > 0) else {
            continue;
        };
        let Some(rel) = e.path().strip_prefix(root).ok().and_then(shown) else {
            continue;
        };
        if kind.is_dir() {
            out.dirs.insert(rel);
        } else if kind.is_file() && !holds_keys(&e.file_name().to_string_lossy()) {
            if out.files.len() == MAX_FILES {
                out.cut = true;
                break;
            }
            out.files.push(rel);
        }
    }
    out.files.sort();
    out
}

/// The bytes of a file that is text.
fn text_bytes(path: &Path, most: u64) -> Result<Vec<u8>, &'static str> {
    let size = std::fs::metadata(path)
        .map_err(|_| "The file cannot be read.")?
        .len();
    if size > most {
        return Err("The file is too large to share.");
    }
    let bytes = std::fs::read(path).map_err(|_| "The file cannot be read.")?;
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !utf16 && bytes.iter().take(8192).any(|b| *b == 0) {
        return Err("Only text can be shared.");
    }
    if nex_core::age::is_encrypted(&bytes) {
        return Err("A password-protected document is not shared.");
    }
    Ok(bytes)
}

/// Tells the hub of the files.
#[derive(Clone)]
struct Tell {
    name: String,
    line: Line,
    wake: Wake,
}

/// The files as they were listed last.
#[derive(Clone)]
pub struct Files {
    root: PathBuf,
    listed: Arc<Mutex<Option<Arc<Listing>>>>,
    /// Held while the folder is listed: what was listed first is not told
    /// last.
    turn: Arc<Mutex<()>>,
    /// The folder is no longer shared.
    over: Arc<AtomicBool>,
    /// None in the tests.
    tell: Option<Tell>,
}

const GONE: &str = "This is not in the shared folder.";

impl Files {
    fn all(&self) -> Arc<Listing> {
        self.listed.lock().unwrap().clone().unwrap_or_default()
    }

    /// Lists the folder again, and tells the others when it changed.
    fn refresh(&self) {
        let _turn = self.turn.lock().unwrap();
        let new = list(&self.root);
        if self.over.load(Ordering::Relaxed) {
            return;
        }
        let new = Arc::new(new);
        let old = self.listed.lock().unwrap().replace(new.clone());
        if old.as_ref() == Some(&new) {
            return;
        }
        if let Some(t) = &self.tell {
            t.line.control(Control::Project(Some(ProjectInfo {
                name: t.name.clone(),
                files: new.files.clone(),
                cut: new.cut,
                empty: new.empty(&self.root),
            })));
            (t.wake)();
        }
    }

    /// Whether `rel` is where it says: not behind a link.
    fn is_there(&self, rel: &str) -> bool {
        let real = |p: &Path| p.canonicalize().ok();
        let Some(root) = real(&self.root) else {
            return false;
        };
        real(&self.root.join(rel)).is_some_and(|p| p == root.join(rel))
    }

    /// Where a folder is that they see; the shared one itself is "".
    fn find_dir(&self, rel: &str) -> Option<PathBuf> {
        if rel.is_empty() {
            return self.root.is_dir().then(|| self.root.clone());
        }
        let path = self.root.join(rel);
        let known = self.all().dirs.contains(rel) && self.is_there(rel);
        (known && path.is_dir()).then_some(path)
    }

    /// Whether they see all that is in this folder: then nothing is lost
    /// or shown by accident when they delete or rename it.
    fn sees_all(&self, rel: &str) -> bool {
        fn all(dir: &Path, rel: &str, l: &Listing) -> bool {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return false;
            };
            entries.into_iter().all(|e| {
                let Ok(e) = e else {
                    return false;
                };
                let name = e.file_name();
                if NOTHING.iter().any(|n| name == *n) {
                    return true;
                }
                let (Some(name), Ok(kind)) = (name.to_str(), e.file_type()) else {
                    return false;
                };
                let rel = format!("{rel}/{name}");
                if kind.is_dir() {
                    l.dirs.contains(&rel) && all(&e.path(), &rel, l)
                } else {
                    kind.is_file() && l.has(&rel)
                }
            })
        }
        all(&self.root.join(rel), rel, &self.all())
    }

    /// The file or folder that somebody wants to rename or delete.
    fn changeable(&self, rel: &str) -> Result<PathBuf, String> {
        if self.over.load(Ordering::Relaxed) {
            return Err("No folder is shared any more.".into());
        }
        if let Some(file) = self.find(rel) {
            return Ok(file);
        }
        // what came into it a moment ago counts
        self.refresh();
        let dir = self.find_dir(rel).filter(|_| !rel.is_empty()).ok_or(GONE)?;
        if !self.sees_all(rel) {
            return Err(
                "There are files in this folder that are not shared, so only the person who \
                 shares can do this."
                    .into(),
            );
        }
        Ok(dir)
    }

    /// Makes an empty file or a folder, and the folders on the way to it.
    /// Nothing that is there is touched. Returns where it is.
    pub fn create(&self, rel: &str, folder: bool) -> Result<PathBuf, String> {
        if self.over.load(Ordering::Relaxed) {
            return Err("No folder is shared any more.".into());
        }
        nameable_path(rel)?;
        self.refresh();
        let path = self.root.join(rel);
        if path.symlink_metadata().is_ok() {
            return Err(format!("\"{rel}\" already exists."));
        }
        // the folders to make, the outermost first
        let mut missing = Vec::new();
        let mut dir = rel;
        loop {
            dir = dir.rsplit_once('/').map_or("", |(up, _)| up);
            if self.find_dir(dir).is_some() {
                break;
            }
            if dir.is_empty() || self.root.join(dir).symlink_metadata().is_ok() {
                return Err(format!("Nothing can be made in \"{dir}\"."));
            }
            missing.insert(0, self.root.join(dir));
        }
        if folder {
            missing.push(path.clone());
        }
        let mut made: Vec<&PathBuf> = Vec::new();
        let mut make = || -> std::io::Result<()> {
            for d in &missing {
                std::fs::create_dir(d)?;
                made.push(d);
            }
            if !folder {
                std::fs::File::create_new(&path)?;
            }
            Ok(())
        };
        let done = make();
        self.refresh();
        let l = self.all();
        let seen = if folder {
            l.dirs.contains(rel)
        } else {
            l.has(rel)
        };
        let why = match done {
            Ok(()) if seen => return Ok(path),
            Ok(()) => {
                if !folder {
                    let _ = std::fs::remove_file(&path);
                }
                format!("\"{rel}\" is not shared: a .gitignore names it.")
            }
            Err(e) => e.to_string(),
        };
        // only what is empty goes
        for d in made.iter().rev() {
            let _ = std::fs::remove_dir(d);
        }
        self.refresh();
        Err(why)
    }

    /// Gives a file or a folder another path; nothing is written over.
    /// Returns where it was and where it is.
    pub fn rename(&self, from: &str, to: &str) -> Result<(PathBuf, PathBuf), String> {
        let old = self.changeable(from)?;
        nameable_path(to)?;
        if from == to {
            return Ok((old.clone(), old));
        }
        if to.strip_prefix(from).is_some_and(|r| r.starts_with('/')) {
            return Err("A folder cannot be moved into itself.".into());
        }
        let folder = old.is_dir();
        let up = to.rsplit_once('/').map_or("", |(up, _)| up);
        if self.find_dir(up).is_none() {
            return Err(format!("There is no folder \"{up}\"."));
        }
        let new = self.root.join(to);
        // another case of the same name is the same file on some systems
        let same = from.to_lowercase() == to.to_lowercase()
            && new.canonicalize().ok() == old.canonicalize().ok();
        if new.symlink_metadata().is_ok() && !same {
            return Err(format!("\"{to}\" already exists."));
        }
        std::fs::rename(&old, &new).map_err(|e| e.to_string())?;
        self.refresh();
        let l = self.all();
        let seen = if folder {
            l.dirs.contains(to) && self.sees_all(to)
        } else {
            l.has(to)
        };
        if seen {
            return Ok((old, new));
        }
        let back = std::fs::rename(&new, &old);
        self.refresh();
        back.map_err(|e| e.to_string())?;
        Err(format!(
            "\"{to}\" would not be shared: a .gitignore names it."
        ))
    }

    /// Has `delete` take a file or a folder away.
    pub fn delete(
        &self,
        rel: &str,
        delete: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        let path = self.changeable(rel)?;
        let done = delete(&path);
        self.refresh();
        done.map(|()| path)
    }

    /// Where a file is that somebody names; None when it is not among
    /// those they see.
    pub fn find(&self, rel: &str) -> Option<PathBuf> {
        let path = self.root.join(rel);
        // a link may have taken its place, or that of a folder above it
        (self.all().has(rel) && self.is_there(rel) && path.is_file()).then_some(path)
    }

    /// The same for a file that is to be opened: it has to be text.
    pub fn find_text(&self, rel: &str) -> Result<PathBuf, String> {
        let path = self
            .find(rel)
            .ok_or("This file is not in the shared folder.")?;
        text_bytes(&path, MAX_TEXT as u64)?;
        Ok(path)
    }
}

/// A folder that is shared; dropping it stops its threads.
pub struct Folder {
    pub root: PathBuf,
    pub name: String,
    files: Files,
    line: Line,
    /// Dropped with the folder.
    again: mpsc::Sender<()>,
    watched: Arc<AtomicBool>,
    /// The search of each person.
    searches: BTreeMap<PersonId, Arc<AtomicBool>>,
}

impl Folder {
    pub(crate) fn share(root: &Path, line: Line, wake: Wake) -> std::io::Result<Folder> {
        // says why when it is no folder
        std::fs::read_dir(root)?;
        let name = root
            .file_name()
            .map_or_else(|| "folder".into(), |n| n.to_string_lossy().into_owned());
        let name = clean_name(&name, "folder");
        let files = Files {
            root: root.to_path_buf(),
            listed: Arc::default(),
            turn: Arc::default(),
            over: Arc::default(),
            tell: Some(Tell {
                name: name.clone(),
                line: line.clone(),
                wake,
            }),
        };
        let watched = Arc::new(AtomicBool::new(false));
        let (again, look) = mpsc::channel();
        let (theirs, on) = (files.clone(), watched.clone());
        std::thread::Builder::new()
            .name("collab-folder".into())
            .spawn(move || loop {
                let start = Instant::now();
                theirs.refresh();
                if theirs.over.load(Ordering::Relaxed) {
                    return;
                }
                // a slow disk is not kept busy with it, and nothing is
                // listed while nobody looks
                let pause = AGAIN.max(start.elapsed() * 20);
                loop {
                    match look.recv_timeout(pause) {
                        Ok(()) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) if on.load(Ordering::Relaxed) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            })?;
        Ok(Folder {
            root: root.to_path_buf(),
            name,
            files,
            line,
            again,
            watched,
            searches: BTreeMap::new(),
        })
    }

    /// Whether somebody is there to see the folder.
    pub(crate) fn watched(&mut self, yes: bool) {
        if yes && !self.watched.swap(yes, Ordering::Relaxed) {
            let _ = self.again.send(());
        }
        self.watched.store(yes, Ordering::Relaxed);
    }

    /// How many files the others see; None while they are first listed.
    pub fn len(&self) -> Option<usize> {
        let listed = self.files.listed.lock().unwrap();
        listed.as_ref().map(|l| l.files.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    pub fn files(&self) -> Files {
        self.files.clone()
    }

    /// What the others call the file at `path`, if they see it.
    pub fn name_of(&self, path: &Path) -> Option<String> {
        let rel = shown(path.strip_prefix(&self.root).ok()?)?;
        self.files.all().has(&rel).then_some(rel)
    }

    pub fn stop_search(&mut self, person: PersonId) {
        if let Some(stop) = self.searches.remove(&person) {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// Searches the files for somebody, in the background, in place of
    /// what they searched for before. `open` has the text of files that
    /// are being edited.
    pub fn search(
        &mut self,
        person: PersonId,
        ask: u32,
        query: &Query,
        open: HashMap<String, String>,
    ) {
        self.stop_search(person);
        let line = self.line.clone();
        let answer = move |a| line.control(Control::Answer(person, ask, a));
        let re = match pattern(query) {
            Ok(re) => re,
            Err(why) => return answer(Answer::Failed(why)),
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.searches.insert(person, stop.clone());
        let files = self.files();
        let say = answer.clone();
        let started = std::thread::Builder::new()
            .name("collab-search".into())
            .spawn(move || {
                if let Some(cut) = search(&files, &re, &open, &stop, |f| say(Answer::Found(f))) {
                    say(Answer::Searched(cut));
                }
            });
        if started.is_err() {
            answer(Answer::Failed("The search could not start.".into()));
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        self.files.over.store(true, Ordering::Relaxed);
        for stop in self.searches.values() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

fn pattern(q: &Query) -> Result<regex::Regex, String> {
    if q.text.is_empty() || q.text.len() > 1000 {
        return Err("There is nothing to look for.".into());
    }
    let mut p = if q.regex {
        format!("(?:{})", q.text)
    } else {
        regex::escape(&q.text)
    };
    if q.word {
        // "-x" as a word begins anywhere
        let word = |c: Option<char>| q.regex || c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let left = if word(q.text.chars().next()) {
            r"\b"
        } else {
            ""
        };
        let right = if word(q.text.chars().last()) {
            r"\b"
        } else {
            ""
        };
        p = format!("{left}{p}{right}");
    }
    regex::RegexBuilder::new(&p)
        .case_insensitive(!q.case)
        .size_limit(4 << 20)
        .build()
        .map_err(|_| "This is not a regular expression that can be searched for.".into())
}

/// Gives `found` the lines that match, file by file. Returns whether it
/// ended at its limit; None when it was stopped.
fn search(
    files: &Files,
    re: &regex::Regex,
    open: &HashMap<String, String>,
    stop: &AtomicBool,
    found: impl Fn(Vec<Found>),
) -> Option<bool> {
    let mut some = Vec::new();
    let mut total = 0;
    let mut told = Instant::now();
    for rel in &files.all().files {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let read;
        let text = match open.get(rel) {
            Some(t) => t,
            None => {
                let bytes = files.find(rel).map(|p| text_bytes(&p, SEARCHED));
                let Some(Ok(bytes)) = bytes else {
                    continue;
                };
                read = String::from_utf8(bytes)
                    .unwrap_or_else(|e| Document::from_bytes(e.as_bytes()).text());
                &read
            }
        };
        // (nor can a secret be guessed by what is found)
        let text = nex_core::leaks::mask(text);
        for (n, line) in text.lines().enumerate() {
            let Some(m) = re.find(line) else {
                continue;
            };
            if total == MAX_FOUND {
                found(some);
                return Some(true);
            }
            total += 1;
            let (text, hit) = excerpt(line, m.start(), m.end());
            some.push(Found {
                path: rel.clone(),
                line: n as u32,
                text,
                hit,
            });
        }
        if !some.is_empty() && told.elapsed() > Duration::from_millis(150) {
            found(std::mem::take(&mut some));
            told = Instant::now();
        }
    }
    if !some.is_empty() {
        found(some);
    }
    Some(false)
}

/// The part of `line` around the bytes `a..b`, without its indent, and
/// where those are in it.
fn excerpt(line: &str, a: usize, b: usize) -> (String, (u32, u32)) {
    let mut from = (line.len() - line.trim_start().len()).min(a);
    if a - from > EXCERPT / 2 {
        from = a - EXCERPT / 4;
    }
    while !line.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = line.len().min(from + EXCERPT);
    while !line.is_char_boundary(to) {
        to -= 1;
    }
    let text = line[from..to].to_string();
    let end = b.min(to) - from;
    (text, ((a - from) as u32, end as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-project-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn files(dir: &Path) -> Files {
        Files {
            root: dir.to_path_buf(),
            listed: Arc::new(Mutex::new(Some(Arc::new(list(dir))))),
            turn: Arc::default(),
            over: Arc::default(),
            tell: None,
        }
    }

    #[test]
    fn secrets_and_ignored_files_stay_here() {
        let dir = folder("list");
        for f in [
            "src/main.rs",
            "README.md",
            ".env",
            "prod.env",
            "server.KEY",
            "id_rsa",
            ".git/config",
            "build/out.txt",
            "node_modules/a/index.js",
            "src/secrets.yaml",
        ] {
            write(&dir, f, "x");
        }
        write(&dir, ".gitignore", "build/\n");
        let f = files(&dir);
        assert_eq!(f.all().files, ["README.md", "src/main.rs"]);
        assert_eq!(f.find("src/main.rs"), Some(dir.join("src/main.rs")));
        let outside = dir.with_extension("outside");
        std::fs::write(&outside, "x").unwrap();
        let up = format!("../{}", outside.file_name().unwrap().to_str().unwrap());
        for no in [
            ".env",
            "build/out.txt",
            "src/../.env",
            "src",
            "",
            &up,
            outside.to_str().unwrap(),
        ] {
            assert_eq!(f.find(no), None, "{no}");
        }
        std::fs::remove_file(outside).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_lead_nowhere() {
        let dir = folder("links");
        let away = folder("links-away");
        write(&away, "a.txt", "private");
        write(&dir, "sub/a.txt", "public");
        write(&dir, "b.txt", "public");
        std::os::unix::fs::symlink(&away, dir.join("linked")).unwrap();
        let f = files(&dir);
        assert_eq!(f.all().files, ["b.txt", "sub/a.txt"]);
        // they become links after they were listed
        std::fs::remove_dir_all(dir.join("sub")).unwrap();
        std::os::unix::fs::symlink(&away, dir.join("sub")).unwrap();
        std::fs::remove_file(dir.join("b.txt")).unwrap();
        std::os::unix::fs::symlink(away.join("a.txt"), dir.join("b.txt")).unwrap();
        assert_eq!(f.find("sub/a.txt"), None);
        assert_eq!(f.find("b.txt"), None);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(away).unwrap();
    }

    #[test]
    fn searches_lines() {
        let dir = folder("search");
        write(&dir, "a.txt", "one\r\n    Two two\r\n");
        write(&dir, "b/c.txt", "twofold\n");
        write(&dir, "d.txt", "on disk");
        std::fs::write(dir.join("e.bin"), b"two\0").unwrap();
        let f = files(&dir);
        let open = HashMap::from([("d.txt".to_string(), "two, not saved".to_string())]);
        let run = |q: Query| {
            let out = Mutex::new(Vec::new());
            let re = pattern(&q).unwrap();
            let cut = search(&f, &re, &open, &AtomicBool::new(false), |mut v| {
                out.lock().unwrap().append(&mut v)
            });
            assert_eq!(cut, Some(false));
            out.into_inner().unwrap()
        };
        let q = Query {
            text: "two".into(),
            ..Default::default()
        };
        let all = run(q.clone());
        let at: Vec<_> = all.iter().map(|f| (f.path.as_str(), f.line)).collect();
        assert_eq!(at, [("a.txt", 1), ("b/c.txt", 0), ("d.txt", 0)]);
        assert_eq!((all[0].text.as_str(), all[0].hit), ("Two two", (0, 3)));
        let word = Query {
            word: true,
            case: true,
            ..q
        };
        let all = run(word);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].hit, (4, 7));
        let bad = Query {
            text: "(".into(),
            regex: true,
            ..Default::default()
        };
        assert!(pattern(&bad).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn others_change_only_what_they_see() {
        let dir = folder("change");
        for f in ["src/main.rs", "keys/a.txt", "keys/server.pem", "log/.keep"] {
            write(&dir, f, "x");
        }
        write(&dir, ".gitignore", "*.log\n");
        std::fs::create_dir(dir.join("empty")).unwrap();
        let f = files(&dir);
        assert_eq!(f.all().empty(&dir), ["empty"]);

        assert_eq!(f.create("a/b/c.txt", false), Ok(dir.join("a/b/c.txt")));
        assert!(f.all().has("a/b/c.txt"));
        assert!(f.create("a/b/c.txt", false).is_err(), "it is there");
        assert_eq!(f.create("a/d", true), Ok(dir.join("a/d")));
        for bad in [
            "",
            "../x",
            "a/../x",
            "/x",
            "a//x",
            ".env",
            "a/.git/x",
            "x.pem",
            "a\\b",
            "c:x",
            "nul.txt",
            "node_modules/x",
            "x.",
            "src/main.rs/x",
            "keys/server.pem",
        ] {
            assert!(f.create(bad, false).is_err(), "{bad}");
        }
        // what a .gitignore names would not be seen: nothing is left of it
        assert!(f.create("new/x.log", false).is_err());
        assert!(!dir.join("new").exists());

        let (_, to) = f.rename("src/main.rs", "src/lib.rs").unwrap();
        assert_eq!(std::fs::read_to_string(to).unwrap(), "x");
        assert!(f.rename("src/lib.rs", "a/b/c.txt").is_err(), "it is there");
        assert!(f.rename("src/lib.rs", "src/x.log").is_err());
        assert!(dir.join("src/lib.rs").exists());
        assert!(f.rename("src", "src/in").is_err());
        assert!(f.rename("src", "source").is_ok());
        assert!(f.all().has("source/lib.rs"));

        let gone = |p: &Path| {
            if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            }
            .map_err(|e| e.to_string())
        };
        // it has a key in it, which they do not know of
        assert!(f.delete("keys", gone).is_err() && f.rename("keys", "k").is_err());
        assert!(f.delete("keys/server.pem", gone).is_err());
        assert!(f.delete("", gone).is_err() && f.delete("..", gone).is_err());
        assert!(f.delete("source", gone).is_ok() && f.delete("empty", gone).is_ok());
        assert!(!dir.join("source").exists() && dir.join("keys/server.pem").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn long_lines_are_cut_around_the_hit() {
        let line = format!("{}needle{}", "ž".repeat(500), "ü".repeat(500));
        let (text, (a, b)) = excerpt(&line, 1000, 1006);
        assert_eq!(&text[a as usize..b as usize], "needle");
        assert!(text.len() <= EXCERPT);
        // a hit longer than what is shown
        let (text, (a, b)) = excerpt(&line, 0, 2000);
        assert!(text.get(a as usize..b as usize).is_some());
    }
}
