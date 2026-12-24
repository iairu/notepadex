//! The open documents and the files of the project they belong to.

use super::analyze::{is_word, Analysis, Role};
use super::spec::{self, Keywords, Kind};
use nex_core::fs;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
use std::time::{Duration, SystemTime};
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

/// Larger files of the project are not looked into.
const MAX_FILE: u64 = 2 << 20;
/// Files of one language, and folder entries, looked at in a project.
const MAX_FILES: usize = 400;
const MAX_ENTRIES: usize = 6000;
const MAX_DEPTH: usize = 6;
/// Files that can belong together through includes.
const MAX_INCLUDED: usize = 64;
/// How long the list of a project's files is good for.
const LIST_AGE: Duration = Duration::from_secs(5);

pub struct Open {
    pub language: String,
    pub analysis: Rc<Analysis>,
}

struct Cached {
    time: Option<SystemTime>,
    len: u64,
    analysis: Rc<Analysis>,
}

type FileList = (Instant, Rc<Vec<PathBuf>>);

pub struct Project {
    pub root: PathBuf,
    pub keywords: Option<Keywords>,
    pub open: HashMap<PathBuf, Open>,
    files: HashMap<PathBuf, Cached>,
    lists: HashMap<String, FileList>,
    /// A file or folder was asked for that has not been read yet (the web
    /// app): what was found out without it is not the whole answer.
    waiting: Cell<bool>,
}

/// A definition: the file and the index of its symbol.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub symbol: usize,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The path without `.` and `..`, so that a file has one name.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn decode(bytes: Vec<u8>) -> String {
    let plain = !bytes.starts_with(&[0xef, 0xbb, 0xbf]) && !bytes.contains(&0);
    match String::from_utf8(bytes) {
        Ok(s) if plain => s,
        Ok(s) => nex_core::Document::from_bytes(s.as_bytes()).text(),
        Err(e) => nex_core::Document::from_bytes(e.as_bytes()).text(),
    }
}

impl Project {
    pub fn new(root: PathBuf, keywords: Option<Keywords>) -> Project {
        Project {
            root,
            keywords,
            open: HashMap::new(),
            files: HashMap::new(),
            lists: HashMap::new(),
            waiting: Cell::new(false),
        }
    }

    /// Whether something was not read yet since the last call.
    pub fn take_waiting(&self) -> bool {
        self.waiting.take()
    }

    /// The result, unless it is still to come.
    fn arrived<T>(&self, result: std::io::Result<T>) -> Option<T> {
        if result.as_ref().is_err_and(fs::is_pending) {
            self.waiting.set(true);
        }
        result.ok()
    }

    pub fn set_text(&mut self, path: &Path, language: &str, text: String) -> bool {
        let Some(lang) = spec::lang(language, self.keywords.as_ref()) else {
            return false;
        };
        let analysis = Rc::new(Analysis::new(lang, &file_name(path), text));
        self.open.insert(
            path.to_path_buf(),
            Open {
                language: language.to_string(),
                analysis,
            },
        );
        true
    }

    /// The analysis of a file, open or on the disk.
    pub fn load(&mut self, path: &Path, language: &str) -> Option<Rc<Analysis>> {
        if let Some(o) = self.open.get(path) {
            return (o.language == language).then(|| o.analysis.clone());
        }
        // (in the web app the size and the time come with the content)
        if cfg!(target_arch = "wasm32") && !self.files.contains_key(path) {
            self.arrived(fs::read(path))?;
        }
        let meta = self.arrived(fs::metadata(path))?;
        if meta.dir || meta.len > MAX_FILE {
            return None;
        }
        let time = meta.modified;
        if let Some(c) = self.files.get(path) {
            if c.time == time && c.len == meta.len && c.analysis.spec().name == language {
                return Some(c.analysis.clone());
            }
        }
        let lang = spec::lang(language, self.keywords.as_ref())?;
        let text = decode(self.arrived(fs::read(path))?);
        let analysis = Rc::new(Analysis::new(lang, &file_name(path), text));
        self.files.insert(
            path.to_path_buf(),
            Cached {
                time,
                len: meta.len,
                analysis: analysis.clone(),
            },
        );
        Some(analysis)
    }

    /// The file that `name`, written in `from`, means.
    pub fn find_file(&self, from: &Path, name: &str, ext: &str) -> Option<PathBuf> {
        if name.contains(['$', '%', '<', '>', '|', '\0']) {
            return None;
        }
        let name = if cfg!(windows) {
            name.to_string()
        } else {
            name.replace('\\', "/")
        };
        let dir = from.parent().unwrap_or(Path::new(""));
        let with_ext = (!ext.is_empty()).then(|| format!("{name}.{ext}"));
        // (no folder is open: only beside the file)
        let root = (!self.root.as_os_str().is_empty()).then_some(self.root.as_path());
        std::iter::once(dir)
            .chain(root)
            .flat_map(|d| {
                std::iter::once(d.join(&name)).chain(with_ext.as_ref().map(|n| d.join(n)))
            })
            .map(|p| clean(&p))
            .find(|p| {
                let listed = p
                    .parent()
                    .is_none_or(|d| !fs::is_dir(d) || fs::is_listed(d));
                if !listed {
                    self.waiting.set(true);
                }
                self.open.contains_key(p) || fs::is_file(p)
            })
    }

    /// `path` with the files it includes, and those include; whether all
    /// of them were found.
    pub fn included(
        &mut self,
        path: &Path,
        language: &str,
    ) -> (Vec<(PathBuf, Rc<Analysis>)>, bool) {
        let mut out = Vec::new();
        let mut complete = true;
        let mut seen: HashSet<PathBuf> = HashSet::from([path.to_path_buf()]);
        let mut queue = VecDeque::from([path.to_path_buf()]);
        while let Some(p) = queue.pop_front() {
            let Some(a) = self.load(&p, language) else {
                complete = false;
                continue;
            };
            for i in &a.includes {
                match self.find_file(&p, &i.name, a.spec().include_ext) {
                    Some(f) if seen.len() < MAX_INCLUDED => {
                        if seen.insert(f.clone()) {
                            queue.push_back(f);
                        }
                    }
                    _ => complete = false,
                }
            }
            out.push((p, a));
        }
        (out, complete)
    }

    /// The files of `language` in the project.
    pub fn files(&mut self, language: &str) -> Rc<Vec<PathBuf>> {
        if let Some((when, list)) = self.lists.get(language) {
            if when.elapsed() < LIST_AGE {
                return list.clone();
            }
        }
        let mut list: Vec<PathBuf> = self
            .open
            .iter()
            .filter(|(_, o)| o.language == language)
            .map(|(p, _)| p.clone())
            .collect();
        // links are not followed, so none leads round in circles; without
        // an opened folder there is nothing to search
        let mut queue = VecDeque::new();
        if !self.root.as_os_str().is_empty() {
            queue.push_back((self.root.clone(), 1));
        }
        let mut entries = 0;
        let mut complete = true;
        while let Some((dir, level)) = queue.pop_front() {
            let Some(items) = self.arrived(fs::list(&dir)) else {
                continue;
            };
            complete &= fs::is_listed(&dir);
            for e in items {
                entries += 1;
                if entries > MAX_ENTRIES || list.len() >= MAX_FILES {
                    queue.clear();
                    break;
                }
                let name = e.name.as_str();
                if e.dir {
                    // a link may lead back up
                    let skip = e.link
                        || name.starts_with('.')
                        || name == "node_modules"
                        || name == "target";
                    if level < MAX_DEPTH && !skip {
                        queue.push_back((e.path, level + 1));
                    }
                } else if nex_core::lang::detect(Path::new(name)).name == language
                    && !self.open.contains_key(&e.path)
                {
                    list.push(e.path);
                }
            }
        }
        list.sort();
        let list = Rc::new(list);
        if complete {
            self.lists
                .insert(language.to_string(), (Instant::now(), list.clone()));
        } else {
            self.waiting.set(true);
        }
        list
    }

    /// The files that see the definitions of `path` or whose definitions
    /// it sees: it comes first, then what it includes, then the files
    /// that include it.
    pub fn related(&mut self, path: &Path, language: &str) -> Vec<(PathBuf, Rc<Analysis>)> {
        let (mut out, _) = self.included(path, language);
        let shares = out.first().is_some_and(|(_, a)| shares(a));
        if !shares {
            out.truncate(1);
            return out;
        }
        for f in self.files(language).iter() {
            if out.len() >= MAX_INCLUDED {
                break;
            }
            if out.iter().any(|(p, _)| p == f) {
                continue;
            }
            // most files include nothing: that is quick to see
            match self.load(f, language) {
                Some(a) if !a.includes.is_empty() => {}
                _ => continue,
            }
            let (closure, _) = self.included(f, language);
            if closure.iter().any(|(p, _)| p == path) {
                for (p, a) in closure {
                    if !out.iter().any(|(q, _)| *q == p) {
                        out.push((p, a));
                    }
                }
            }
        }
        out
    }

    /// The definition of the word at `r` of `a`, the file `path`.
    pub fn definition(&mut self, path: &Path, a: &Analysis, r: &Range<usize>) -> Option<Found> {
        let role = a.role(r);
        if role == Role::Nothing || r.is_empty() {
            return None;
        }
        let word = a.text.get(r.clone())?;
        let key = a.key(word);
        if let Some(i) = a.resolve_here(&key, role, r.start) {
            return Some(Found {
                path: path.to_path_buf(),
                symbol: i,
            });
        }
        if !shares(a) {
            return None;
        }
        let accepts = |k: Kind| a.accepts(role, k);
        for (p, other) in self.related(path, a.spec().name) {
            if p == path {
                continue;
            }
            if let Some(i) = other.exported(&key, accepts) {
                return Some(Found { path: p, symbol: i });
            }
        }
        None
    }

    /// Every place that means the same definition as the word at `r`,
    /// each file's in order; the definition itself is among them.
    pub fn uses(
        &mut self,
        path: &Path,
        a: &Rc<Analysis>,
        r: &Range<usize>,
        this_file: bool,
    ) -> Vec<(PathBuf, Rc<Analysis>, Range<usize>)> {
        let Some(def) = self.definition(path, a, r) else {
            return Vec::new();
        };
        let language = a.spec().name;
        let Some(home) = self.load(&def.path, language) else {
            return Vec::new();
        };
        let symbol = &home.symbols[def.symbol];
        let key = home.key(&symbol.name);
        let files = if this_file || symbol.scope.is_some() {
            vec![(path.to_path_buf(), a.clone())]
        } else {
            self.related(&def.path, language)
        };
        let mut out = Vec::new();
        for (p, f) in files {
            for at in occurrences(&f, &key) {
                if self.definition(&p, &f, &at).as_ref() == Some(&def) {
                    out.push((p.clone(), f.clone(), at));
                }
            }
        }
        out
    }
}

/// Whether files of the language see each other's definitions. A batch
/// file called by another one is a program of its own.
fn shares(a: &Analysis) -> bool {
    !matches!(a.spec().name, "batch" | "ini" | "props" | "registry")
}

/// The places where the word `key` (folded) stands.
fn occurrences(a: &Analysis, key: &str) -> Vec<Range<usize>> {
    let spec = a.spec();
    if key.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = None;
    let text = &a.scan.text;
    // names with spaces in them (sections) are where a rule found them
    if key.chars().any(|c| !is_word(spec, c)) {
        out.extend(
            a.refs
                .iter()
                .map(|r| r.at.clone())
                .chain(a.symbols.iter().map(|s| s.at.clone()))
                .filter(|r| a.key(&a.text[r.clone()]) == key),
        );
        out.sort_by_key(|r| (r.start, r.end));
        out.dedup();
        return out;
    }
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if i < text.len() && is_word(spec, c) {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            if a.key(&text[s..i]) == key {
                out.push(s..i);
            }
        }
    }
    out
}
