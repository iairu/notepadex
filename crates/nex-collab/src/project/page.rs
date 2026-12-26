//! The folder in the web app. There is no disk to look at: the browser hands
//! over names and contents a moment after they were asked for
//! ([`nex_core::fs`]), and the page has one thread, so everything is done in
//! small steps ([`Folder::poll`]).
//!
//! A folder whose `.gitignore` has not arrived yet shows nothing.

use super::*;
use crate::MAX_TEXT;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use nex_core::fs;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The files with patterns to leave out, the stronger one first.
const RULES: [&str; 2] = [".ignore", ".gitignore"];

/// The patterns of a file, and the text they were made of.
struct Patterns {
    text: Vec<u8>,
    made: Arc<Gitignore>,
}

/// The patterns of a folder, by file.
type Rules = [Option<Arc<Gitignore>>; RULES.len()];

#[derive(Default)]
struct Seen {
    listing: Option<Arc<Listing>>,
    patterns: HashMap<PathBuf, Patterns>,
    /// Everything had arrived when it was listed last.
    whole: bool,
    /// The number of [`fs::changes`] then.
    changes: Option<u64>,
}

impl Seen {
    /// The patterns in `dir`; None while they are on their way, or when they
    /// cannot be read: nobody knows then what they would leave out.
    fn rules(&mut self, dir: &Path, names: &[fs::Item]) -> Option<Rules> {
        let mut out = Rules::default();
        for (file, out) in RULES.iter().zip(&mut out) {
            let path = dir.join(file);
            if !names.iter().any(|i| i.name == *file && !i.dir) {
                self.patterns.remove(&path);
                continue;
            }
            match fs::read(&path) {
                Ok(text) => {
                    if self.patterns.get(&path).is_none_or(|p| p.text != text) {
                        let mut b = GitignoreBuilder::new(dir);
                        for line in String::from_utf8_lossy(&text).lines() {
                            // (git passes over one it does not understand, too)
                            let _ = b.add_line(None, line);
                        }
                        let made = Arc::new(b.build().ok()?);
                        let new = Patterns { text, made };
                        self.patterns.insert(path.clone(), new);
                    }
                }
                Err(e) if fs::is_pending(&e) => {
                    // (until then as they were)
                    if !self.patterns.contains_key(&path) {
                        self.whole = false;
                    }
                }
                Err(_) => return None,
            }
            *out = Some(self.patterns.get(&path)?.made.clone());
        }
        Some(out)
    }

    /// Lists `dir`, which the others call `rel`; `above` has the rules of
    /// the folders down to it.
    fn walk(&mut self, dir: &Path, rel: &str, above: &mut Vec<Rules>, out: &mut Listing) {
        if !fs::is_listed(dir) {
            // (asks for it)
            let _ = fs::list(dir);
            self.whole = false;
            return;
        }
        let names = fs::known(dir);
        let Some(rules) = self.rules(dir, &names) else {
            return;
        };
        above.push(rules);
        for i in &names {
            if out.cut {
                break;
            }
            let hidden = i.name.starts_with('.') || i.name.chars().any(char::is_control);
            if hidden || i.link || i.special || ignored(above, &i.path, i.dir) {
                continue;
            }
            let rel = match rel {
                "" => i.name.clone(),
                _ => format!("{rel}/{}", i.name),
            };
            if i.dir {
                if !SKIPPED.contains(&i.name.as_str()) {
                    out.dirs.insert(rel.clone());
                    self.walk(&i.path, &rel, above, out);
                }
            } else if !holds_keys(&i.name) {
                if out.files.len() == MAX_FILES {
                    out.cut = true;
                } else {
                    out.files.push(rel);
                }
            }
        }
        above.pop();
    }
}

/// Whether one of the patterns leaves this out: those in the deepest folder
/// count first.
fn ignored(rules: &[Rules], path: &Path, dir: bool) -> bool {
    (0..RULES.len())
        .find_map(|kind| {
            let found = rules.iter().rev().filter_map(|r| r[kind].as_ref());
            found
                .map(|g| g.matched(path, dir))
                .find(|m| !m.is_none())
                .map(|m| m.is_ignore())
        })
        .unwrap_or(false)
}

/// Whether there are only folders in this one, as far as is known.
fn bare(dir: &Path) -> bool {
    fs::is_listed(dir)
        && fs::known(dir)
            .iter()
            .all(|i| NOTHING.contains(&i.name.as_str()) || i.dir && bare(&i.path))
}

/// Whether what is known of a file is on its way.
fn is_loading<T>(r: &std::io::Result<T>) -> bool {
    r.as_ref().is_err_and(fs::is_pending)
}

/// The files as they were listed last.
#[derive(Clone)]
pub struct Files {
    root: PathBuf,
    seen: Arc<Mutex<Seen>>,
    /// The folder is no longer shared.
    over: Arc<AtomicBool>,
}

impl Files {
    fn new(root: &Path) -> Files {
        let f = Files {
            root: root.to_path_buf(),
            seen: Arc::default(),
            over: Arc::default(),
        };
        f.refresh();
        f
    }

    fn listed(&self) -> Option<Arc<Listing>> {
        self.seen.lock().unwrap().listing.clone()
    }

    fn all(&self) -> Arc<Listing> {
        self.listed().unwrap_or_default()
    }

    /// Lists the folder again when something in it changed.
    fn refresh(&self) {
        let mut seen = self.seen.lock().unwrap();
        let changes = fs::changes();
        if seen.whole && changes.is_some() && seen.changes == changes {
            return;
        }
        (seen.whole, seen.changes) = (true, changes);
        let mut new = Listing::default();
        seen.walk(&self.root, "", &mut Vec::new(), &mut new);
        new.files.sort();
        // (what comes later is added to what the others have already)
        if (seen.whole || seen.listing.is_some()) && seen.listing.as_deref() != Some(&new) {
            seen.listing = Some(Arc::new(new));
        }
    }

    /// Asks the browser to look again at some of the folders, and at the
    /// patterns: each `turn` at others.
    fn look_again(&self, turn: usize) {
        const SOME: usize = 40;
        let all = self.all();
        let n = all.dirs.len();
        let _ = fs::list(&self.root);
        let from = (turn * SOME) % n.max(1);
        for rel in all.dirs.iter().skip(from).take(SOME) {
            let _ = fs::list(&self.root.join(rel));
        }
        let patterns: Vec<PathBuf> = {
            let seen = self.seen.lock().unwrap();
            seen.patterns.keys().cloned().collect()
        };
        for p in patterns {
            let _ = fs::metadata(&p);
        }
    }

    /// Where a folder is that they see; the shared one itself is "".
    fn find_dir(&self, rel: &str) -> Option<PathBuf> {
        let path = if rel.is_empty() {
            self.root.clone()
        } else {
            self.root.join(rel)
        };
        ((rel.is_empty() || self.all().dirs.contains(rel)) && fs::is_dir(&path)).then_some(path)
    }

    /// Whether they see all that is in this folder: then nothing is lost
    /// or shown by accident when they delete or rename it.
    fn sees_all(&self, rel: &str) -> bool {
        fn all(dir: &Path, rel: &str, l: &Listing) -> bool {
            fs::is_listed(dir)
                && fs::known(dir).iter().all(|i| {
                    let rel = format!("{rel}/{}", i.name);
                    NOTHING.contains(&i.name.as_str())
                        || i.dir && l.dirs.contains(&rel) && all(&i.path, &rel, l)
                        || !i.dir && l.has(&rel)
                })
        }
        all(&self.root.join(rel), rel, &self.all())
    }

    /// The file or folder that somebody wants to rename or delete.
    fn changeable(&self, rel: &str) -> Result<PathBuf, String> {
        if self.over.load(Ordering::Relaxed) {
            return Err(OVER.into());
        }
        self.refresh();
        if let Some(file) = self.find(rel) {
            return Ok(file);
        }
        let dir = self.find_dir(rel).filter(|_| !rel.is_empty()).ok_or(GONE)?;
        if !self.sees_all(rel) {
            return Err(NOT_ALL.into());
        }
        Ok(dir)
    }

    /// The same, without touching anything: why it could not be deleted.
    pub fn may_delete(&self, rel: &str) -> Result<(), String> {
        self.changeable(rel).map(|_| ())
    }

    /// Whether there is something with this name in `dir`, for systems that
    /// take capital letters for small ones too.
    fn taken(dir: &Path, name: &str, but: Option<&str>) -> bool {
        let name = name.to_lowercase();
        fs::known(dir)
            .iter()
            .any(|i| i.name.to_lowercase() == name && Some(i.name.as_str()) != but)
    }

    /// Whether the others would see this, going by the patterns.
    fn is_shown(&self, rel: &str, folder: bool) -> bool {
        self.refresh();
        let l = self.all();
        if folder {
            l.dirs.contains(rel)
        } else {
            l.has(rel)
        }
    }

    /// Makes an empty file or a folder, and the folders on the way to it.
    /// Nothing that is there is touched. Returns where it is.
    pub fn create(&self, rel: &str, folder: bool) -> Result<PathBuf, String> {
        if self.over.load(Ordering::Relaxed) {
            return Err(OVER.into());
        }
        nameable_path(rel)?;
        self.refresh();
        let path = self.root.join(rel);
        // the folders to make, the outermost first
        let mut missing = Vec::new();
        let mut at = rel;
        loop {
            let (dir, name) = at.rsplit_once('/').unwrap_or(("", at));
            if let Some(d) = self.find_dir(dir) {
                if !fs::is_listed(&d) || Files::taken(&d, name, None) {
                    return Err(format!("\"{at}\" already exists."));
                }
                break;
            }
            if dir.is_empty() || fs::exists(&self.root.join(dir)) {
                return Err(format!("Nothing can be made in \"{dir}\"."));
            }
            missing.insert(0, self.root.join(dir));
            at = dir;
        }
        // (nothing has to be undone when the patterns are asked first)
        let names = rel.split('/').count();
        let mut above = Vec::new();
        let mut dir = self.root.clone();
        for (i, name) in rel.split('/').enumerate() {
            let known = fs::known(&dir);
            let rules = self.seen.lock().unwrap().rules(&dir, &known);
            // (a folder on the way that is not there yet has none)
            let Some(rules) = rules else {
                return Err(format!("Nothing can be made in \"{rel}\" yet."));
            };
            above.push(rules);
            dir.push(name);
            if ignored(&above, &dir, folder || i + 1 < names) {
                return Err(format!("\"{rel}\" is not shared: a .gitignore names it."));
            }
        }
        if folder {
            missing.push(path.clone());
        }
        for d in &missing {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        if !folder {
            fs::create_new(&path).map_err(|e| e.to_string())?;
        }
        self.refresh();
        Ok(path)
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
        let folder = fs::is_dir(&old);
        let parts = |rel: &str| -> (String, String) {
            let (up, name) = rel.rsplit_once('/').unwrap_or(("", rel));
            (up.into(), name.into())
        };
        let ((from_up, from_name), (up, name)) = (parts(from), parts(to));
        let Some(dir) = self.find_dir(&up) else {
            return Err(format!("There is no folder \"{up}\"."));
        };
        // (another case of the same name is this file itself)
        let own = (from_up == up).then_some(from_name.as_str());
        if !fs::is_listed(&dir) || Files::taken(&dir, &name, own) {
            return Err(format!("\"{to}\" already exists."));
        }
        let new = self.root.join(to);
        fs::rename(&old, &new).map_err(|e| e.to_string())?;
        if self.is_shown(to, folder) && (!folder || self.sees_all(to)) {
            return Ok((old, new));
        }
        let back = fs::rename(&new, &old);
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
        (self.all().has(rel) && fs::is_file(&path)).then_some(path)
    }

    /// Whether this file is on its way: [`Files::find_text`] has it a
    /// moment later.
    pub fn is_loading(&self, rel: &str) -> bool {
        let Some(path) = self.find(rel) else {
            return false;
        };
        let size = fs::metadata(&path);
        let fits = size.as_ref().is_ok_and(|m| m.len <= MAX_TEXT as u64);
        is_loading(&size) || fits && is_loading(&fs::read(&path))
    }

    /// The same for a file that is to be opened: it has to be text.
    pub fn find_text(&self, rel: &str) -> Result<PathBuf, String> {
        let path = self.find(rel).ok_or(GONE)?;
        let size = fs::metadata(&path).map_err(|_| UNREADABLE)?.len;
        if size > MAX_TEXT as u64 {
            return Err(TOO_LARGE.into());
        }
        text_of(fs::read(&path).map_err(|_| UNREADABLE)?)?;
        Ok(path)
    }
}

/// A search under way.
struct Search {
    ask: u32,
    re: regex::Regex,
    /// The text of files that are being edited.
    open: HashMap<String, String>,
    listing: Arc<Listing>,
    /// The first file that was not begun, and those that are on their way.
    next: usize,
    coming: Vec<String>,
    hits: Hits,
}

impl Search {
    /// So many files are read at once.
    const AT_ONCE: usize = 8;
    /// Larger files are not searched: the page would stand still.
    const LARGEST: u64 = 2 << 20;

    /// Searches until `end`, or as far as the files have arrived. Returns
    /// whether it is over, and then whether it ended at its limit.
    fn step(&mut self, files: &Files, end: Instant) -> Option<bool> {
        while Instant::now() < end {
            while self.coming.len() < Search::AT_ONCE {
                let Some(rel) = self.listing.files.get(self.next) else {
                    break;
                };
                self.next += 1;
                self.coming.push(rel.clone());
            }
            if self.coming.is_empty() {
                return Some(false);
            }
            // (one after another: each may take a while)
            let ready = self.coming.iter().enumerate().find_map(|(i, rel)| {
                if let Some(t) = self.open.get(rel) {
                    return Some((i, Some(t.clone())));
                }
                let Some(path) = files.find(rel) else {
                    return Some((i, None));
                };
                let size = fs::metadata(&path);
                if is_loading(&size) {
                    return None;
                }
                if !size.is_ok_and(|m| m.len <= Search::LARGEST) {
                    return Some((i, None));
                }
                let bytes = fs::read(&path);
                if is_loading(&bytes) {
                    return None;
                }
                let text = bytes.ok().and_then(|b| text_of(b).ok());
                Some((i, text.map(decoded)))
            });
            let Some((i, text)) = ready else {
                return None;
            };
            let rel = self.coming.remove(i);
            if text.is_some_and(|t| !self.hits.look(&self.re, &rel, &t)) {
                return Some(true);
            }
        }
        None
    }

    /// More can be done at once.
    #[cfg(target_arch = "wasm32")]
    fn is_ready(&self, files: &Files) -> bool {
        self.coming.iter().any(|rel| {
            self.open.contains_key(rel)
                || files.find(rel).is_none_or(|p| {
                    let size = fs::metadata(&p);
                    !is_loading(&size)
                        && !(size.is_ok_and(|m| m.len <= Search::LARGEST)
                            && is_loading(&fs::read(&p)))
                })
        })
    }
}

#[cfg(target_arch = "wasm32")]
pub use shared::Folder;

#[cfg(target_arch = "wasm32")]
mod shared {
    use super::*;
    use crate::hub::{Control, Line};
    use crate::wire::{clean_name, Answer, PersonId, ProjectInfo};
    use crate::Wake;
    use std::collections::BTreeMap;

    /// So long a frame of the page may be busy with searches.
    const BUSY: Duration = Duration::from_millis(8);
    /// So often some of the folders are looked at again.
    const TURN: Duration = Duration::from_secs(1);

    /// A folder that is shared. [`Folder::poll`] does its work.
    pub struct Folder {
        pub root: PathBuf,
        pub name: String,
        files: Files,
        line: Line,
        wake: Wake,
        watched: bool,
        /// What the others were told last.
        told: Option<Arc<Listing>>,
        /// When it was listed last, and how long that took.
        last: (Instant, Duration),
        looked: Instant,
        turn: usize,
        searches: BTreeMap<PersonId, Search>,
    }

    impl Folder {
        pub(crate) fn share(root: &Path, line: Line, wake: Wake) -> std::io::Result<Folder> {
            // says why when it is no folder, or not allowed
            fs::list(root)?;
            let name = root
                .file_name()
                .map_or_else(|| "folder".into(), |n| n.to_string_lossy().into_owned());
            Ok(Folder {
                root: root.to_path_buf(),
                name: clean_name(&name, "folder"),
                files: Files::new(root),
                line,
                wake,
                watched: false,
                told: None,
                last: (Instant::now(), Duration::ZERO),
                looked: Instant::now(),
                turn: 0,
                searches: BTreeMap::new(),
            })
        }

        /// Whether somebody is there to see the folder.
        pub(crate) fn watched(&mut self, yes: bool) {
            self.watched = yes;
        }

        /// Once a frame: tells the others of what changed, and goes on
        /// searching for them.
        pub(crate) fn poll(&mut self) {
            let known = self.files.listed().is_some();
            if self.watched && known && self.looked.elapsed() >= TURN {
                self.looked = Instant::now();
                self.turn += 1;
                self.files.look_again(self.turn);
            }
            let (at, took) = self.last;
            let pause = Duration::from_millis(100).max(took * 20);
            if (self.watched || !known) && at.elapsed() >= pause {
                let start = Instant::now();
                self.files.refresh();
                self.last = (Instant::now(), start.elapsed());
            }
            self.tell();
            self.go_on();
        }

        fn tell(&mut self) {
            let now = self.files.listed();
            if now.is_none() || now == self.told {
                return;
            }
            if let Some(l) = &now {
                self.line.control(Control::Project(Some(ProjectInfo {
                    name: self.name.clone(),
                    files: l.files.clone(),
                    cut: l.cut,
                    empty: l.empty(&self.root, bare),
                })));
            }
            self.told = now;
        }

        fn go_on(&mut self) {
            let end = Instant::now() + BUSY;
            let line = &self.line;
            let files = &self.files;
            self.searches.retain(|person, s| {
                let done = s.step(files, end);
                if let Some(some) = s.hits.take(done.is_some()) {
                    line.control(Control::Answer(*person, s.ask, Answer::Found(some)));
                }
                if let Some(cut) = done {
                    line.control(Control::Answer(*person, s.ask, Answer::Searched(cut)));
                }
                done.is_none()
            });
            // (files that arrive bring the next frame with them)
            if self.searches.values().any(|s| s.is_ready(files)) {
                (self.wake)();
            }
        }

        /// How many files the others see; None while they are first listed.
        pub fn len(&self) -> Option<usize> {
            self.files.listed().map(|l| l.files.len())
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
            self.searches.remove(&person);
        }

        /// Searches the files for somebody, in place of what they searched
        /// for before. `open` has the text of files that are being edited.
        pub fn search(
            &mut self,
            person: PersonId,
            ask: u32,
            query: &Query,
            open: HashMap<String, String>,
        ) {
            self.stop_search(person);
            match pattern(query) {
                Ok(re) => {
                    let new = Search {
                        ask,
                        re,
                        open,
                        listing: self.files.all(),
                        next: 0,
                        coming: Vec::new(),
                        hits: Hits::new(),
                    };
                    self.searches.insert(person, new);
                    (self.wake)();
                }
                Err(why) => {
                    let answer = Answer::Failed(why);
                    self.line.control(Control::Answer(person, ask, answer));
                }
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            self.files.over.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-page-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn leaves_out_what_the_desktop_leaves_out() {
        let dir = folder("list");
        for f in [
            "src/main.rs",
            "README.md",
            ".env",
            "server.KEY",
            ".git/config",
            "build/out.txt",
            "node_modules/a/index.js",
            "src/secrets.yaml",
            "src/a.log",
            "src/keep/b.log",
            "docs/draft.txt",
            "docs/x.tmp",
        ] {
            write(&dir, f, "x");
        }
        write(
            &dir,
            ".gitignore",
            "build/\n*.log\n/docs/draft.txt\n*.tmp\n",
        );
        write(&dir, "src/keep/.gitignore", "!*.log\n");
        write(&dir, ".ignore", "!*.tmp\n");
        let f = Files::new(&dir);
        let desktop = crate::project::disk::seen_files(&dir);
        assert_eq!(f.all().files, desktop);
        assert_eq!(
            desktop,
            ["README.md", "docs/x.tmp", "src/keep/b.log", "src/main.rs"]
        );
        for no in [".env", "src/../.env", "../x", "src", "", "src/a.log"] {
            assert_eq!(f.find(no), None, "{no}");
            assert!(f.find_text(no).is_err());
        }
        assert!(f.find_text("src/main.rs").is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn others_change_only_what_they_see() {
        let dir = folder("change");
        for f in ["src/main.rs", "keys/a.txt", "keys/server.pem"] {
            write(&dir, f, "x");
        }
        write(&dir, ".gitignore", "*.log\nout/\n");
        let f = Files::new(&dir);
        assert_eq!(f.create("a/b/c.txt", false), Ok(dir.join("a/b/c.txt")));
        assert!(f.all().has("a/b/c.txt"));
        assert_eq!(f.create("a/d", true), Ok(dir.join("a/d")));
        for bad in [
            "",
            "../x",
            "a/../x",
            "/x",
            ".env",
            "x.pem",
            "a/b/C.TXT",
            "nul.txt",
            "src/main.rs/x",
            "keys/server.pem",
            "new/x.log",
            "new/out/x.txt",
        ] {
            assert!(f.create(bad, false).is_err(), "{bad}");
        }
        assert!(!dir.join("new").exists());
        assert!(f.rename("src/main.rs", "src/lib.rs").is_ok());
        assert!(f.rename("src/lib.rs", "a/b/c.txt").is_err(), "it is there");
        assert!(f.rename("src/lib.rs", "a/b/C.txt").is_err(), "it may be");
        assert!(f.rename("src/lib.rs", "src/x.log").is_err());
        assert!(dir.join("src/lib.rs").exists());
        assert!(f.rename("src", "src/in").is_err());
        assert!(f.rename("src", "source").is_ok());
        assert!(f.all().has("source/lib.rs"));
        assert!(f.may_delete("keys").is_err() && f.rename("keys", "k").is_err());
        let gone = |p: &Path| std::fs::remove_dir_all(p).map_err(|e| e.to_string());
        assert!(f.delete("", gone).is_err() && f.delete("..", gone).is_err());
        assert!(f.delete("source", gone).is_ok() && !dir.join("source").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn searches_in_steps() {
        let dir = folder("search");
        for i in 0..30 {
            write(&dir, &format!("{i}.txt"), "one\ntwo\n");
        }
        write(&dir, "open.txt", "on disk");
        let f = Files::new(&dir);
        let q = Query {
            text: "two".into(),
            ..Default::default()
        };
        let mut s = Search {
            ask: 1,
            re: pattern(&q).unwrap(),
            open: HashMap::from([("open.txt".into(), "two, not saved".into())]),
            listing: f.all(),
            next: 0,
            coming: Vec::new(),
            hits: Hits::new(),
        };
        let end = Instant::now() + Duration::from_secs(30);
        assert_eq!(s.step(&f, end), Some(false));
        assert_eq!(s.hits.take(true).unwrap().len(), 31);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
