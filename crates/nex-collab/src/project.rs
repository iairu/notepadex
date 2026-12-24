//! The folder that is shared, on the computer of the person who shares:
//! which of its files the others see, and the search in them.
//!
//! What the others name is only ever looked up in the list made here. So
//! hidden files, those that `.gitignore` names and those that hold keys
//! can be neither seen nor opened nor searched, and nothing outside of the
//! folder can be reached: not with `..`, and not through a link.

use crate::hub::{Control, Line};
use crate::wire::{clean_name, Answer, Found, PersonId, ProjectInfo, Query, MAX_FILES};
use crate::{Wake, MAX_TEXT};
use nex_core::Document;
use std::collections::{BTreeMap, HashMap};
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

/// The files the others see, and whether there are more than fit.
fn list(root: &Path) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let walk = ignore::WalkBuilder::new(root)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|e| {
            e.depth() == 0
                || !e.file_type().is_some_and(|t| t.is_dir())
                || !SKIPPED.iter().any(|s| e.file_name() == *s)
        })
        .build();
    let mut cut = false;
    for e in walk.flatten() {
        if !e.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        // (a name that is not text could not be asked for)
        let Some(rel) = e.path().strip_prefix(root).ok().and_then(Path::to_str) else {
            continue;
        };
        if holds_keys(&e.file_name().to_string_lossy()) || rel.chars().any(char::is_control) {
            continue;
        }
        if out.len() == MAX_FILES {
            cut = true;
            break;
        }
        out.push(if cfg!(windows) {
            rel.replace('\\', "/")
        } else {
            rel.to_string()
        });
    }
    out.sort();
    (out, cut)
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

/// The files as they were listed last.
#[derive(Clone)]
pub struct Files {
    root: PathBuf,
    listed: Arc<Mutex<Option<Arc<Vec<String>>>>>,
}

impl Files {
    fn all(&self) -> Arc<Vec<String>> {
        self.listed.lock().unwrap().clone().unwrap_or_default()
    }

    /// Where a file is that somebody names; None when it is not among
    /// those they see.
    pub fn find(&self, rel: &str) -> Option<PathBuf> {
        let all = self.all();
        all.binary_search_by(|f| f.as_str().cmp(rel)).ok()?;
        let path = self.root.join(rel);
        // a link may have taken its place, or that of a folder above it
        let real = path.canonicalize().ok()?;
        (real == self.root.canonicalize().ok()?.join(rel) && real.is_file()).then_some(path)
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
    stop: Arc<AtomicBool>,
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
        };
        let stop = Arc::new(AtomicBool::new(false));
        let watched = Arc::new(AtomicBool::new(false));
        let (again, look) = mpsc::channel();
        let (theirs, over, on) = (files.clone(), stop.clone(), watched.clone());
        let (to_hub, called) = (line.clone(), name.clone());
        std::thread::Builder::new()
            .name("collab-folder".into())
            .spawn(move || loop {
                let start = Instant::now();
                let (list, cut) = list(&theirs.root);
                if over.load(Ordering::Relaxed) {
                    return;
                }
                let mut had = theirs.listed.lock().unwrap();
                if had.as_deref() != Some(&list) {
                    *had = Some(Arc::new(list.clone()));
                    drop(had);
                    to_hub.control(Control::Project(Some(ProjectInfo {
                        name: called.clone(),
                        files: list,
                        cut,
                    })));
                    wake();
                } else {
                    drop(had);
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
            stop,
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
        self.files.listed.lock().unwrap().as_ref().map(|l| l.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    pub fn files(&self) -> Files {
        self.files.clone()
    }

    /// What the others call the file at `path`, if they see it.
    pub fn name_of(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.root).ok()?.to_str()?;
        let rel = if cfg!(windows) {
            rel.replace('\\', "/")
        } else {
            rel.to_string()
        };
        let all = self.files.all();
        all.binary_search(&rel).ok().map(|_| rel)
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
        self.stop.store(true, Ordering::Relaxed);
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
    for rel in files.all().iter() {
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
            listed: Arc::new(Mutex::new(Some(Arc::new(list(dir).0)))),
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
        assert_eq!(*f.all(), ["README.md", "src/main.rs"]);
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
        assert_eq!(*f.all(), ["b.txt", "sub/a.txt"]);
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
