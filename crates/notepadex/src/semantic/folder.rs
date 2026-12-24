//! One indexed folder: which of its files are read, keeping its index up
//! to date, and searching several folders at once.

use super::chunk::{self, cut_at};
use super::embed::{Embedder, BATCH};
use super::index::{self, count_words, File, Index, Passage, Vector};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Files larger than this are data, not text to read.
const MAX_BYTES: u64 = 512 * 1024;
const MAX_FILES: usize = 20_000;
const MAX_PASSAGES: usize = 80_000;
/// The index is saved this often while it is made.
const SAVE_EVERY: Duration = Duration::from_secs(60);
/// A folder looked at this short a time ago is not looked at again.
const FRESH: Duration = Duration::from_secs(2);

/// Folders of other people's code and of what builds make.
const SKIPPED_DIRS: &[&str] = &[
    "node_modules",
    "bower_components",
    "target",
    "__pycache__",
    "venv",
    "site-packages",
];
/// Files without prose or code: pictures, programs, archives, data,
/// generated files; and files that hold keys.
const SKIPPED_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "icns", "tif", "tiff", "tga", "svg", "psd",
    "mp3", "mp4", "wav", "ogg", "flac", "mov", "avi", "mkv", "webm", "woff", "woff2", "ttf", "otf",
    "eot", "zip", "gz", "bz2", "xz", "zst", "7z", "rar", "tar", "jar", "exe", "dll", "so", "dylib",
    "lib", "a", "o", "obj", "pdb", "class", "pyc", "wasm", "bin", "dat", "db", "sqlite", "sqlite3",
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "epub", "map", "lock", "log",
    "csv", "tsv", "ipynb", "age", "pem", "key", "p12", "pfx", "kdbx", "keystore", "jks", "ppk",
    "asc", "gpg",
];
const SKIPPED_NAMES: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "go.sum",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.yaml",
    "secrets.yml",
];

fn reads(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    !SKIPPED_EXTS.contains(&ext)
        && !SKIPPED_NAMES.contains(&name.as_str())
        && !crate::agent::reach::secret_name(&name)
        && !name.ends_with(".min.js")
        && !name.ends_with(".min.css")
}

struct Listed {
    rel: String,
    path: PathBuf,
    size: u64,
    modified: u64,
}

/// The files to read, without hidden ones and those `.gitignore` names;
/// and whether there were more than [`MAX_FILES`].
fn list(dir: &Path) -> (Vec<Listed>, bool) {
    let mut out = Vec::new();
    let walk = ignore::WalkBuilder::new(dir)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|e| {
            e.depth() == 0
                || !e.file_type().is_some_and(|t| t.is_dir())
                || !SKIPPED_DIRS.iter().any(|s| e.file_name() == *s)
        })
        .build();
    for e in walk.flatten() {
        if !e.file_type().is_some_and(|t| t.is_file()) || !reads(&e.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        let Ok(rel) = e.path().strip_prefix(dir) else {
            continue;
        };
        if m.len() == 0 || m.len() > MAX_BYTES {
            continue;
        }
        if out.len() == MAX_FILES {
            return (out, true);
        }
        out.push(Listed {
            rel: rel.to_string_lossy().replace('\\', "/"),
            path: e.path().to_path_buf(),
            size: m.len(),
            modified: m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64),
        });
    }
    (out, false)
}

/// The text of a file; `None` when it is not text.
fn read(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !utf16 && bytes.iter().take(8192).any(|b| *b == 0) {
        return None;
    }
    Some(nex_core::Document::from_bytes(&bytes).text())
}

/// How far the index is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub running: bool,
    /// The files read, of those that changed.
    pub done: usize,
    pub todo: usize,
    pub files: usize,
    pub passages: usize,
    /// The folder has more than an index holds.
    pub cut: bool,
    pub error: Option<String>,
    /// It was brought up to date at least once.
    pub complete: bool,
}

pub struct Folder {
    pub dir: PathBuf,
    /// The index's file.
    file: PathBuf,
    embedder: Embedder,
    index: RwLock<Index>,
    status: Mutex<Status>,
    busy: AtomicBool,
    stop: AtomicBool,
    looked: Mutex<Option<Instant>>,
}

/// The first part of the names of a folder's index files.
fn stem(dir: &Path) -> String {
    format!("{:016x}-", index::hash(&dir.to_string_lossy()))
}

/// Deletes the indexes of a folder in `store`, all but the file `keep`.
pub fn delete(store: &Path, dir: &Path, keep: Option<&Path>) {
    let stem = stem(dir);
    for e in std::fs::read_dir(store).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&stem) && Some(e.path().as_path()) != keep {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// A file read, waiting for the vectors of its new passages.
struct Waiting {
    rel: String,
    file: File,
    /// The passages without a vector, and what the model reads of them.
    new: Vec<(usize, String)>,
}

impl Folder {
    pub fn new(store: &Path, dir: PathBuf, embedder: Embedder) -> Folder {
        let file = store.join(format!(
            "{}{:016x}.idx",
            stem(&dir),
            index::hash(&embedder.id())
        ));
        Folder {
            dir,
            file,
            embedder,
            index: RwLock::default(),
            status: Mutex::default(),
            busy: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            looked: Mutex::new(None),
        }
    }

    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Index> {
        self.index.write().unwrap_or_else(|e| e.into_inner())
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Index> {
        self.index.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends the work on it, for good.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Brings the index up to date on a thread of its own, unless that is
    /// going on or was just done.
    pub fn start(self: &Arc<Self>, wake: Arc<dyn Fn() + Send + Sync>) {
        let fresh = self
            .looked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|t| t.elapsed() < FRESH);
        if fresh || self.stop.load(Ordering::Relaxed) || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.set(|s| {
            s.running = true;
            (s.done, s.todo) = (0, 0);
        });
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.update(&*wake);
            me.set(|s| {
                s.running = false;
                s.complete |= r.is_ok();
                s.error = r.err();
            });
            *me.looked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
            me.busy.store(false, Ordering::Release);
            wake();
        });
    }

    fn count(&self) {
        let (files, passages) = {
            let i = self.read();
            (i.files.len(), i.passages())
        };
        self.set(|s| (s.files, s.passages) = (files, passages));
    }

    fn save(&self) -> Result<(), String> {
        if self.stop.load(Ordering::Relaxed) {
            // (its files may have been deleted)
            return Ok(());
        }
        self.read()
            .save(&self.file)
            .map_err(|e| format!("The index cannot be saved in {}: {e}", self.file.display()))
    }

    fn update(&self, wake: &dyn Fn()) -> Result<(), String> {
        if self.read().model.is_empty() {
            let model = self.embedder.id();
            let index = Index::load(&self.file, &model).unwrap_or(Index {
                model,
                ..Index::default()
            });
            *self.write() = index;
            self.count();
            wake();
        }
        // (a drive that is not connected is no reason to forget its files)
        if !self.dir.is_dir() {
            return Err(format!("{} is not there.", self.dir.display()));
        }
        let (files, more) = list(&self.dir);
        let mut changed = false;
        let todo: Vec<Listed> = {
            let mut index = self.write();
            let there: HashSet<&str> = files.iter().map(|f| f.rel.as_str()).collect();
            let before = index.files.len();
            index.files.retain(|rel, _| there.contains(rel.as_str()));
            changed |= index.files.len() != before;
            files
                .into_iter()
                .filter(|f| {
                    index
                        .files
                        .get(&f.rel)
                        .is_none_or(|k| (k.size, k.modified) != (f.size, f.modified))
                })
                .collect()
        };
        self.set(|s| (s.todo, s.cut) = (todo.len(), more));
        changed |= !todo.is_empty();
        let result = self.add(todo, wake);
        self.count();
        if changed {
            self.save()?;
        }
        result?;
        if !self.stop.load(Ordering::Relaxed) {
            // the indexes other models made of the folder
            if let Some(store) = self.file.parent() {
                delete(store, &self.dir, Some(&self.file));
            }
        }
        Ok(())
    }

    /// Reads the files and adds them to the index.
    fn add(&self, files: Vec<Listed>, wake: &dyn Fn()) -> Result<(), String> {
        let mut saved = Instant::now();
        let mut waiting: Vec<Waiting> = Vec::new();
        let mut passages = self.read().passages();
        let last = files.len();
        for (n, f) in files.into_iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            if passages >= MAX_PASSAGES {
                self.set(|s| s.cut = true);
                break;
            }
            let w = self.passages_of(&f);
            passages += w.new.len();
            waiting.push(w);
            let new: usize = waiting.iter().map(|w| w.new.len()).sum();
            if new >= BATCH || waiting.len() >= 256 || n + 1 == last {
                self.embed(std::mem::take(&mut waiting))?;
                self.set(|s| s.done = n + 1);
                self.count();
                wake();
                if saved.elapsed() > SAVE_EVERY {
                    self.save()?;
                    saved = Instant::now();
                }
            }
        }
        if !waiting.is_empty() {
            self.embed(waiting)?;
        }
        Ok(())
    }

    /// The passages of a file, with the vectors of the ones it had before.
    fn passages_of(&self, f: &Listed) -> Waiting {
        let name = f.rel.rsplit('/').next().unwrap_or(&f.rel);
        let mut text = read(&f.path).unwrap_or_default();
        if self.embedder.leaves().is_some() {
            // here, where a private key is still whole
            text = super::embed::without_secrets(&text);
        }
        // generated code and data: a few endless lines
        let dense = text.len() > 2000 && text.len() / text.lines().count().max(1) > 400;
        let note = crate::wiki::is_note_path(&f.path);
        let chunks = if dense && !note {
            Vec::new()
        } else {
            chunk::chunks(name, &text, note)
        };
        let known: HashMap<u64, Vector> = self
            .read()
            .files
            .get(&f.rel)
            .map(|k| {
                k.passages
                    .iter()
                    .map(|p| (p.hash, p.vector.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let mut file = File {
            size: f.size,
            modified: f.modified,
            passages: Vec::with_capacity(chunks.len()),
        };
        let mut new = Vec::new();
        for c in chunks {
            let input = c.input(&f.rel);
            let hash = index::hash(&input);
            let vector = known.get(&hash).cloned();
            if vector.is_none() {
                new.push((file.passages.len(), input.clone()));
            }
            file.passages.push(Passage {
                start: c.start as u32,
                end: c.end as u32,
                title: c.title,
                hash,
                words: count_words(&input),
                vector: vector.unwrap_or_default(),
            });
        }
        Waiting {
            rel: f.rel.clone(),
            file,
            new,
        }
    }

    /// Asks for the vectors that `files` wait for and puts them in the index.
    fn embed(&self, mut files: Vec<Waiting>) -> Result<(), String> {
        let texts: Vec<String> = files
            .iter()
            .flat_map(|w| w.new.iter().map(|n| n.1.clone()))
            .collect();
        let mut vectors = Vec::with_capacity(texts.len());
        for part in texts.chunks(BATCH) {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            vectors.extend(self.embedder.embed(part, false)?);
        }
        let dims = vectors.first().map(Vec::len);
        let mut vectors = vectors.into_iter();
        for w in &mut files {
            for (at, _) in &w.new {
                w.file.passages[*at].vector = Vector::new(&vectors.next().unwrap_or_default());
            }
        }
        let mut index = self.write();
        if dims.is_some_and(|d| index.dims() != 0 && index.dims() != d) {
            // the model was replaced by another of the same name
            index.files.clear();
            return Err(format!(
                "{} changed, so the index is made again.",
                self.embedder.model
            ));
        }
        for w in files {
            index.files.insert(w.rel, w.file);
        }
        Ok(())
    }
}

/// A passage found, with its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    /// Its path from the folder; from the folder's name when several are
    /// searched.
    pub rel: String,
    /// Its lines, from 0, the end not included.
    pub start: usize,
    pub end: usize,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    pub hits: Vec<Hit>,
    /// Why there may be more or better ones.
    pub note: Option<String>,
}

/// Searches the folders, brought up to date first when that takes no
/// longer than `wait`. `within`: only below this path.
pub fn find(
    folders: &[Arc<Folder>],
    question: &str,
    within: Option<&Path>,
    most: usize,
    wait: Duration,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Result<Answer, String> {
    let embedder = match folders.first() {
        Some(f) => f.embedder.clone(),
        None => return Err("No folder is indexed.".into()),
    };
    for f in folders {
        f.start(wake.clone());
    }
    let from = Instant::now();
    while folders.iter().any(|f| f.busy()) && from.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(20));
    }
    let status: Vec<Status> = folders.iter().map(|f| f.status()).collect();
    let error = status.iter().find_map(|s| s.error.clone());
    let mut notes = Vec::new();
    if status.iter().any(|s| s.running && !s.complete) {
        let (done, todo) = status
            .iter()
            .fold((0, 0), |a, s| (a.0 + s.done, a.1 + s.todo));
        notes.push(format!(
            "The index is still being made ({done} of {todo} files): there may be better results later."
        ));
    }
    let vector = if status.iter().all(|s| s.passages == 0) {
        None
    } else {
        match embedder.embed(&[question.to_string()], true) {
            Ok(v) => v.first().map(|v| Vector::new(v)),
            Err(e) => {
                notes.push(format!("Found by words only, not by meaning. {e}"));
                None
            }
        }
    };
    if let Some(e) = error {
        if status.iter().all(|s| s.passages == 0) {
            return Err(e);
        }
        if vector.is_some() {
            notes.push(format!("The index is not up to date. {e}"));
        }
    }
    let guards: Vec<_> = folders.iter().map(|f| f.read()).collect();
    let indexes: Vec<&Index> = guards.iter().map(|g| &**g).collect();
    let wanted = |i: usize, rel: &str| {
        within.is_none_or(|w| w == folders[i].dir || folders[i].dir.join(rel).starts_with(w))
    };
    let found = index::search(&indexes, question, vector.as_ref(), &wanted, most);
    drop(guards);
    let mut texts: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let hits = found
        .into_iter()
        .filter_map(|f| {
            let folder = &folders[f.index];
            let path = folder.dir.join(&f.rel);
            let lines = texts.entry(path.clone()).or_insert_with(|| {
                read(&path)
                    .map(|t| t.lines().map(str::to_string).collect())
                    .unwrap_or_default()
            });
            // (changed since: what is left of it)
            let text: Vec<&str> = lines
                .get(f.start..f.end.min(lines.len()))?
                .iter()
                .map(|l| cut_at(l, 400))
                .collect();
            let name = folder.dir.file_name().filter(|_| folders.len() > 1);
            Some(Hit {
                rel: match name {
                    Some(n) => format!("{}/{}", n.to_string_lossy(), f.rel),
                    None => f.rel,
                },
                path,
                start: f.start,
                end: f.end,
                title: f.title,
                text: text.join("\n"),
            })
        })
        .collect();
    Ok(Answer {
        hits,
        note: (!notes.is_empty()).then(|| notes.join(" ")),
    })
}

#[cfg(test)]
mod tests {
    use super::super::embed::tests::server;
    use super::*;
    use crate::agent::providers::Provider;

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Temp {
            let dir =
                std::env::temp_dir().join(format!("nex-semantic-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("project/src")).unwrap();
            Temp(dir)
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.0.join("project").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        fn folder(&self, url: &str) -> Arc<Folder> {
            Arc::new(Folder::new(
                &self.0.join("store"),
                self.0.join("project"),
                Embedder {
                    provider: Provider::Ollama,
                    url: url.into(),
                    model: "test-embed".into(),
                },
            ))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ask(f: &Arc<Folder>, q: &str) -> Result<Answer, String> {
        // (looked at again however short a time ago)
        *f.looked.lock().unwrap() = None;
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        find(
            std::slice::from_ref(f),
            q,
            None,
            10,
            Duration::from_secs(20),
            &wake,
        )
    }

    #[test]
    fn a_folder_is_indexed_searched_and_kept_up_to_date() {
        let t = Temp::new("whole");
        t.write(
            "src/pool.rs",
            "/// Fills the pool\nfn fill() {\n    open_valve(river, rain);\n}\n",
        );
        t.write(
            "notes/kitchen.md",
            "# Kitchen\n\nThe oven must heat up before the bread.\n",
        );
        t.write(".gitignore", "private/\n");
        t.write(
            "private/diary.md",
            "A flame of the oven that nobody may read\n",
        );
        t.write(".env", "PASSWORD=water flame price\n");
        t.write("server.pem", "water flame price certificate\n");
        t.write(
            "node_modules/x/index.js",
            "function water() { flame(price) }\n",
        );
        t.write("picture.dat2", "\0\0\0 water water water water\n");
        let (url, seen) = server();
        let f = t.folder(&url);

        // no word in common with the text, only the direction
        let a = ask(&f, "where do people swim").unwrap();
        assert_eq!(a.note, None);
        assert_eq!(a.hits[0].rel, "src/pool.rs");
        assert_eq!((a.hits[0].start, a.hits[0].end), (0, 4));
        assert!(a.hits[0].text.starts_with("/// Fills the pool"));
        let a = ask(&f, "burn").unwrap();
        assert_eq!(a.hits[0].rel, "notes/kitchen.md");
        assert_eq!(a.hits[0].title, "Kitchen");

        // what is ignored, hidden or a key was never sent
        let sent = seen.lock().unwrap().clone();
        assert!(!sent.iter().any(|s| s.contains("nobody may read")
            || s.contains("PASSWORD")
            || s.contains("certificate")
            || s.contains("flame(price)")
            || s.contains("\0")));
        assert_eq!(f.status().files, 3, "with the picture, which has no text");

        // nothing changed: only the question is sent
        let before = seen.lock().unwrap().len();
        ask(&f, "rain").unwrap();
        assert_eq!(seen.lock().unwrap().len(), before + 1);

        // a changed file, a new one and one that is gone
        t.write(
            "notes/kitchen.md",
            "# Kitchen\n\nWhat the new table did cost, by invoice.\n",
        );
        t.write("bank.txt", "The bank and the price of money\n");
        std::fs::remove_file(t.0.join("project/src/pool.rs")).unwrap();
        let a = ask(&f, "cost").unwrap();
        let mut rels: Vec<&str> = a.hits.iter().map(|h| h.rel.as_str()).collect();
        rels.sort();
        assert_eq!(rels, ["bank.txt", "notes/kitchen.md"]);

        // the next run reads the index and sends nothing but the question
        let again = t.folder(&url);
        let before = seen.lock().unwrap().len();
        assert_eq!(ask(&again, "cost").unwrap().hits.len(), 2);
        assert_eq!(seen.lock().unwrap().len(), before + 1);
    }

    #[test]
    fn only_a_changed_passage_is_sent_again() {
        let t = Temp::new("part");
        let part = |w: &str| format!("Words about {w} that fill the section. ").repeat(10);
        let text = |b: &str| format!("# A\n\n{}\n\n# B\n\n{}\n", part("rain"), part(b));
        t.write("n.md", &text("flame"));
        let (url, seen) = server();
        let f = t.folder(&url);
        ask(&f, "x y").unwrap();
        let before = seen.lock().unwrap().len();
        t.write("n.md", &text("the bank"));
        ask(&f, "x y").unwrap();
        let sent = seen.lock().unwrap()[before..].to_vec();
        assert_eq!(sent.len(), 2, "one passage and the question: {sent:?}");
        assert!(sent[0].contains("the bank"));
    }

    #[test]
    fn without_the_server_words_still_find() {
        let t = Temp::new("off");
        t.write("a.txt", "The river and the zebra crossing\n");
        t.write("b.txt", "Something else is written here\n");
        let (url, _) = server();
        ask(&t.folder(&url), "river").unwrap();
        // the same index with a server that is gone
        let mut f = t.folder("http://127.0.0.1:9");
        let a = ask(&f, "zebra").unwrap();
        assert_eq!(a.hits.len(), 1);
        assert_eq!(a.hits[0].rel, "a.txt");
        assert!(a.note.unwrap().contains("by words only"));
        // and nothing at all without an index
        std::fs::remove_dir_all(t.0.join("store")).unwrap();
        f = t.folder("http://127.0.0.1:9");
        assert!(ask(&f, "zebra")
            .unwrap_err()
            .contains("Cannot reach Ollama"));
    }
}
