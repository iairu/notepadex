//! Beyond Notepad++: Find in Files does not read files that cannot hold a
//! match. The files of the workspace folders are indexed in the background
//! (`nex-index`), and so is another folder once it is searched for the
//! second time.
//!
//! The index is never trusted to be up to date: a search asks the disk for
//! the size and the times of each file, and reads those that are not as
//! they were indexed. Being told of changes only makes the next search
//! faster. The indexes are in `search-index/` in this computer's settings
//! folder. They hold the names of the files and which sequences of three
//! characters are in them, not their text.
//!
//! The windows of NotepadEX have one index together: it is in the memory of
//! the process they share (crate nex-share), and each search asks that one
//! ([`shared`]). Without it a window keeps its own.

use crate::disk_watch::Subscription;
use crate::file_search::{read_text, LARGE};
pub use shared::{serve, serve_search, SearchIndex, SEARCH, SERVICE};

use nex_core::fs::SKIPPED;
use nex_index::{Entry, Folder, Maker, Need, Signature, Stamp, Verdict};
use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant, SystemTime};

mod shared;

/// The most an index holds: about three gigabytes of source code. What is
/// beyond is read by each search.
const MAX_SIZE: usize = 256 * 1024 * 1024;
const MAX_FILES: usize = 1_000_000;
/// The folders indexed because they are searched again and again.
const MAX_SEARCHED: usize = 3;
/// More changed files than this at once: the folder is gone through again.
const MANY: usize = 5_000;
/// Changes are taken in when there were none for this long: a build or a
/// checkout is over then.
const QUIET: Duration = Duration::from_secs(3);
/// Between two writes of an index to disk, for a few changes.
const SAVE_EVERY: Duration = Duration::from_secs(300);
/// An index nobody used for this long is deleted.
const KEPT: Duration = Duration::from_secs(60 * 24 * 3600);

/// How bytes become text now: other settings read other text in a file.
fn decoder() -> u32 {
    // counts up when the same settings read other text than before: an index
    // of 0 had UTF-16 files as files without text
    const READER: u32 = 1;
    u32::from(nex_core::ansi_code_page())
        | u32::from(nex_core::detects_encoding()) << 16
        | READER << 17
}

/// An indexed folder.
struct Indexed {
    /// As the workspace or the search names it, and without links.
    root: PathBuf,
    real: PathBuf,
    /// The index, and the [`decoder`] it was made with.
    index: RwLock<(u32, Folder)>,
    /// Not wanted any more.
    gone: AtomicBool,
    /// Indexed because it was searched, not as a workspace folder.
    searched: bool,
    /// Tells of changes in a workspace folder. (Another one is left to its
    /// searches: Linux watches only so many folders.)
    watch: OnceLock<Subscription>,
}

impl Indexed {
    fn read(&self) -> RwLockReadGuard<'_, (u32, Folder)> {
        self.index.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, (u32, Folder)> {
        self.index.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells the thread that indexes of every change in the folder.
    fn follow(self: &Arc<Indexed>, tell: Sender<Message>) {
        let (weak, root) = (Arc::downgrade(self), self.root.clone());
        let hear = move |event: &notify::Event| {
            let Some(folder) = weak.upgrade() else { return };
            if event.need_rescan() {
                let _ = tell.send(Message::Rescan(folder));
                return;
            }
            let changed: Vec<PathBuf> = event
                .paths
                .iter()
                .filter_map(|p| p.strip_prefix(&root).ok())
                .filter(|rel| !is_passed_over(rel))
                .map(Path::to_path_buf)
                .collect();
            if !changed.is_empty() {
                let _ = tell.send(Message::Changed(folder, changed));
            }
        };
        let _ = self
            .watch
            .set(crate::disk_watch::subscribe(&self.root, hear));
    }

    fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }
}

/// What the searches and the thread that indexes share.
#[derive(Default)]
struct Shared {
    folders: RwLock<Vec<Arc<Indexed>>>,
    /// The searches at work: indexing waits for them.
    searches: AtomicUsize,
}

impl Shared {
    fn folders(&self) -> Vec<Arc<Indexed>> {
        self.folders
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Lets the searches have the disk and the processor.
    fn give_way(&self, folder: &Indexed) {
        while self.searches.load(Ordering::Relaxed) > 0 && !folder.is_gone() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

enum Message {
    /// A folder to index.
    Folder(Arc<Indexed>),
    /// Files that may have changed, by their paths from the folder.
    Changed(Arc<Indexed>, Vec<PathBuf>),
    /// Something changed, not said what.
    Rescan(Arc<Indexed>),
    /// The window is gone. (The watchers hold the other end too, so that
    /// alone does not end the thread.)
    Stop,
}

/// The indexes, as this process keeps them. Dropped, the indexing ends.
#[derive(Clone)]
pub struct Engine(Arc<Inner>);

struct Inner {
    shared: Arc<Shared>,
    tell: Mutex<Sender<Message>>,
    /// The workspace folders last given.
    roots: Mutex<Vec<PathBuf>>,
    /// How often each other folder was searched.
    times: Mutex<HashMap<PathBuf, u32>>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Engine").field(&self.files()).finish()
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        for f in self.shared.folders() {
            f.gone.store(true, Ordering::Relaxed);
        }
        let _ = lock(&self.tell).send(Message::Stop);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    /// `store`: where the indexes are kept.
    pub fn new(store: PathBuf) -> Engine {
        let shared = Arc::new(Shared::default());
        let (tell, told) = channel();
        let s = shared.clone();
        let made = std::thread::Builder::new().name("search index".into());
        // (without the thread, every search reads every file)
        let _ = made.spawn(move || Worker::new(s, store).run(&told));
        Engine(Arc::new(Inner {
            shared,
            tell: Mutex::new(tell),
            roots: Mutex::default(),
            times: Mutex::default(),
        }))
    }

    fn tell(&self, m: Message) {
        let _ = lock(&self.0.tell).send(m);
    }

    /// How many files are indexed.
    pub fn files(&self) -> usize {
        let folders = self.0.shared.folders();
        folders.iter().map(|f| f.read().1.len()).sum()
    }

    /// Whether all folders last given are found: otherwise they are to be
    /// given again.
    fn is_settled(&self, roots: &[PathBuf]) -> bool {
        *lock(&self.0.roots) == roots
    }

    /// Indexes the workspace folders `roots`, and no longer those that
    /// left the workspace.
    pub fn set_roots(&self, roots: &[PathBuf]) {
        let mut have = lock(&self.0.roots);
        if *have == roots {
            return;
        }
        *have = roots.to_vec();
        drop(have);
        let mut folders = self
            .0
            .shared
            .folders
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        folders.retain(|f| {
            let keep = f.searched || roots.contains(&f.root);
            f.gone.store(!keep, Ordering::Relaxed);
            keep
        });
        drop(folders);
        for root in roots {
            // (a folder of a server is searched there)
            if nex_core::ssh::locate(root).is_none() {
                let asked = root.clone();
                let real = move || std::fs::canonicalize(&asked).ok();
                match crate::drives::ask(root, real) {
                    Some(Some(real)) => self.add(root, real, false),
                    Some(None) => {}
                    // the next frame asks again
                    None => lock(&self.0.roots).clear(),
                }
            }
        }
    }

    fn add(&self, root: &Path, real: PathBuf, searched: bool) {
        let mut folders = self
            .0
            .shared
            .folders
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if folders.iter().any(|f| real.starts_with(&f.real)) {
            return;
        }
        if searched {
            let old = |f: &Arc<Indexed>| f.searched;
            if folders.iter().filter(|f| old(f)).count() >= MAX_SEARCHED {
                if let Some(i) = folders.iter().position(old) {
                    folders.remove(i).gone.store(true, Ordering::Relaxed);
                }
            }
        }
        let folder = Arc::new(Indexed {
            root: root.to_path_buf(),
            real,
            index: RwLock::new((decoder(), Folder::default())),
            gone: AtomicBool::new(false),
            searched,
            watch: OnceLock::new(),
        });
        folders.push(folder.clone());
        drop(folders);
        if !searched {
            folder.follow(lock(&self.0.tell).clone());
        }
        self.tell(Message::Folder(folder));
    }

    /// The files a search of `dir` (or of files anywhere) for the regular
    /// expression `pattern` need not read.
    pub fn search(&self, dir: Option<&Path>, pattern: &str) -> Near {
        self.0.shared.searches.fetch_add(1, Ordering::Relaxed);
        let real = dir.and_then(|d| std::fs::canonicalize(d).ok());
        let mut places = Vec::new();
        for folder in self.0.shared.folders() {
            let place = |from: &Path, to: &Path| (from.to_path_buf(), to.to_path_buf());
            let found = match (dir, &real) {
                (None, _) => {
                    places.push(Place {
                        from: folder.real.clone(),
                        to: PathBuf::new(),
                        folder: folder.clone(),
                    });
                    Some(place(&folder.root, Path::new("")))
                }
                // the folder, or one in it
                (Some(dir), Some(real)) if real.starts_with(&folder.real) => real
                    .strip_prefix(&folder.real)
                    .ok()
                    .map(|inner| place(dir, inner)),
                // a folder it is in
                (Some(dir), Some(real)) => folder
                    .real
                    .strip_prefix(real)
                    .ok()
                    .map(|inner| place(&dir.join(inner), Path::new(""))),
                _ => None,
            };
            if let Some((from, to)) = found {
                places.push(Place { from, to, folder });
            }
        }
        let covered = |d: &PathBuf| places.iter().any(|p| d.starts_with(&p.folder.real));
        Near {
            again: real.filter(|d| !covered(d)).and(dir).map(Into::into),
            index: self.clone(),
            decoder: decoder(),
            need: Need::of_pattern(pattern),
            places,
            unknown: Mutex::default(),
        }
    }
}

/// Whether changes at `rel` are left to the next search: hidden folders are
/// indexed only when they are searched, and builds and package managers
/// write files by the thousand.
fn is_passed_over(rel: &Path) -> bool {
    is_hidden(rel)
        || rel
            .components()
            .any(|c| c.as_os_str().to_str().is_some_and(|c| SKIPPED.contains(&c)))
}

fn is_hidden(rel: &Path) -> bool {
    rel.components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

/// Files under `from` are those under `to` in `folder`.
struct Place {
    from: PathBuf,
    to: PathBuf,
    folder: Arc<Indexed>,
}

impl Place {
    fn rel(&self, path: &Path) -> Option<PathBuf> {
        Some(plain(&self.to.join(path.strip_prefix(&self.from).ok()?)))
    }
}

/// `rel` as the index names files: on Windows a path may be written with
/// `/` in places, and is another name then.
fn plain(rel: &Path) -> PathBuf {
    rel.components().collect()
}

/// The index as one search uses it.
pub struct Near {
    index: Engine,
    decoder: u32,
    need: Need,
    places: Vec<Place>,
    /// The files the index did not know or knew as they were before: they
    /// are indexed after the search.
    unknown: Mutex<Vec<(usize, PathBuf)>>,
    /// The folder searched, when no index covers it.
    again: Option<PathBuf>,
}

impl Near {
    /// Whether the file `path`, which is as `meta` says, has no match.
    pub fn rules_out(&self, path: &Path, meta: &Metadata) -> bool {
        let Some((at, rel)) = self
            .places
            .iter()
            .enumerate()
            .find_map(|(i, p)| Some((i, p.rel(path)?)))
        else {
            return false;
        };
        let (Some(name), Some(stamp)) = (rel.to_str(), Stamp::of(meta)) else {
            return false;
        };
        let verdict = {
            let index = self.places[at].folder.read();
            if index.0 == self.decoder {
                index.1.check(name, stamp, &self.need)
            } else {
                Verdict::Unknown
            }
        };
        if verdict == Verdict::Unknown {
            lock(&self.unknown).push((at, rel));
        }
        verdict == Verdict::Skip
    }
}

impl Drop for Near {
    fn drop(&mut self) {
        let shared = &self.index.0.shared;
        shared.searches.fetch_sub(1, Ordering::Relaxed);
        let mut unknown = std::mem::take(&mut *lock(&self.unknown));
        for (at, place) in self.places.iter().enumerate() {
            let mine: Vec<PathBuf> = unknown
                .extract_if(.., |(i, _)| *i == at)
                .map(|(_, rel)| rel)
                .collect();
            if !mine.is_empty() {
                let m = Message::Changed(place.folder.clone(), mine);
                self.index.tell(m);
            }
        }
        if let Some(dir) = self.again.take() {
            let mut times = lock(&self.index.0.times);
            let n = times.entry(dir.clone()).or_default();
            *n += 1;
            if *n >= 2 {
                *n = 0;
                drop(times);
                if let Ok(real) = std::fs::canonicalize(&dir) {
                    self.index.add(&dir, real, true);
                }
            }
        }
    }
}

/// The thread that indexes.
struct Worker {
    shared: Arc<Shared>,
    store: PathBuf,
    /// What each folder has waiting.
    waiting: Vec<Waiting>,
}

struct Waiting {
    folder: Arc<Indexed>,
    changed: HashSet<PathBuf>,
    /// Files changed a moment ago: looked at once more.
    fresh: HashSet<PathBuf>,
    rescan: bool,
    /// Not gone through since it was opened: that does not wait until
    /// nothing changes in it.
    new: bool,
    /// When the last change was told.
    at: Instant,
    /// The files indexed or forgotten since the index was written.
    unsaved: usize,
    saved: Instant,
}

/// What came of looking at a file.
enum Seen {
    Same,
    Indexed,
    /// It was changed so lately that its next change might not show.
    Fresh,
    Left,
}

impl Worker {
    fn new(shared: Arc<Shared>, store: PathBuf) -> Worker {
        Worker {
            shared,
            store,
            waiting: Vec::new(),
        }
    }

    fn run(mut self, told: &Receiver<Message>) {
        self.clean_up();
        loop {
            let busy = |w: &Waiting| {
                w.rescan || w.unsaved > 0 || !w.changed.is_empty() || !w.fresh.is_empty()
            };
            let message = if self.waiting.iter().any(busy) {
                told.recv_timeout(Duration::from_secs(1))
            } else {
                told.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match message {
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(m) => self.take(m),
                Err(RecvTimeoutError::Timeout) => {}
            }
            while let Ok(m) = told.try_recv() {
                if matches!(m, Message::Stop) {
                    return;
                }
                self.take(m);
            }
            self.waiting.retain(|w| !w.folder.is_gone());
            for w in &mut self.waiting {
                work(&self.shared, &self.store, w);
            }
        }
    }

    fn take(&mut self, m: Message) {
        let (folder, paths) = match m {
            Message::Folder(folder) => {
                load(&self.store, &folder);
                (folder, None)
            }
            Message::Rescan(folder) => (folder, None),
            Message::Changed(folder, paths) => (folder, Some(paths)),
            Message::Stop => return,
        };
        let mine = |w: &Waiting| Arc::ptr_eq(&w.folder, &folder);
        let at = self.waiting.iter().position(mine).unwrap_or_else(|| {
            self.waiting.push(Waiting {
                folder,
                changed: HashSet::new(),
                fresh: HashSet::new(),
                rescan: false,
                new: true,
                at: Instant::now(),
                unsaved: 0,
                saved: Instant::now(),
            });
            self.waiting.len() - 1
        });
        let w = &mut self.waiting[at];
        match paths {
            Some(paths) => {
                w.changed.extend(paths);
                w.at = Instant::now();
            }
            None => w.rescan = true,
        }
        if w.changed.len() > MANY {
            w.changed.clear();
            w.rescan = true;
        }
    }

    /// Deletes the indexes of folders not opened for long.
    fn clean_up(&self) {
        let Ok(files) = std::fs::read_dir(&self.store) else {
            return;
        };
        for f in files.flatten() {
            let old = f
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > KEPT));
            if old && f.path().extension().is_some_and(|e| e == "idx") {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

/// Where the index of `folder` is on disk.
fn stored(store: &Path, folder: &Indexed) -> PathBuf {
    use sha2::Digest;
    let name = sha2::Sha256::digest(folder.real.as_os_str().as_encoded_bytes());
    let name: String = name[..12].iter().map(|b| format!("{b:02x}")).collect();
    store.join(name + ".idx")
}

/// What an index on disk is about: see [`Folder::to_bytes`].
fn about(folder: &Indexed, decoder: u32) -> String {
    format!("{decoder} {}", folder.real.display())
}

fn load(store: &Path, folder: &Indexed) {
    let path = stored(store, folder);
    let decoder = decoder();
    if let Ok(Some(index)) = Folder::load(&path, &about(folder, decoder)) {
        *folder.write() = (decoder, index);
        // it is in use: see `clean_up`
        if let Ok(f) = std::fs::File::options().append(true).open(&path) {
            let _ = f.set_modified(SystemTime::now());
        }
    }
}

fn save(store: &Path, folder: &Indexed) {
    let bytes = {
        let index = folder.read();
        index.1.to_bytes(&about(folder, index.0))
    };
    let _ = std::fs::create_dir_all(store);
    let _ = nex_core::safe_write::write_quick(stored(store, folder), bytes);
}

/// Does what is waiting for a folder, if it is time.
fn work(shared: &Shared, store: &Path, w: &mut Waiting) {
    let folder = w.folder.clone();
    let now = decoder();
    if folder.read().0 != now {
        // the texts are read in another way since
        *folder.write() = (now, Folder::default());
        w.rescan = true;
    }
    if w.at.elapsed() >= QUIET || (w.new && w.rescan) {
        if w.rescan {
            (w.rescan, w.new) = (false, false);
            // (it leaves out hidden folders: what a search found there is
            // looked at after it)
            w.changed.retain(|rel| is_hidden(rel));
            let (n, fresh) = scan(shared, &folder, Path::new(""));
            w.unsaved += n;
            w.fresh = fresh;
            w.at = Instant::now();
            if w.unsaved > 0 && !folder.is_gone() {
                save(store, &folder);
                (w.unsaved, w.saved) = (0, Instant::now());
            }
            return;
        }
        // (a file that is written all the time is not looked at again and
        // again: only after its next change)
        let again = std::mem::take(&mut w.fresh);
        let changed = std::mem::take(&mut w.changed);
        if !again.is_empty() || !changed.is_empty() {
            let (n, fresh) = look(shared, &folder, again.iter().chain(&changed));
            w.unsaved += n;
            w.fresh = fresh;
            w.fresh.retain(|f| !again.contains(f));
            w.at = Instant::now();
        }
    }
    // (a tenth of it is new: a project that was just cloned)
    let much = w.unsaved > folder.read().1.len() / 10;
    if w.unsaved > 0 && (much || w.saved.elapsed() > SAVE_EVERY) {
        save(store, &folder);
        (w.unsaved, w.saved) = (0, Instant::now());
    }
}

/// Looks at `files` again; how many were indexed or forgotten, and which
/// are to be looked at once more.
fn look<'a>(
    shared: &Shared,
    folder: &Indexed,
    files: impl Iterator<Item = &'a PathBuf>,
) -> (usize, HashSet<PathBuf>) {
    let mut count = 0;
    let mut fresh = HashSet::new();
    let mut found = Vec::new();
    for rel in files {
        match std::fs::metadata(folder.real.join(rel)) {
            Ok(m) if m.is_dir() => {
                let (n, f) = scan(shared, folder, rel);
                count += n;
                fresh.extend(f);
            }
            Ok(_) => found.push(rel.clone()),
            Err(_) => {
                if let Some(rel) = rel.to_str() {
                    // (after a folder, its files are left: they cost no
                    // search anything, and the next scan forgets them)
                    count += usize::from(folder.write().1.remove(rel));
                }
            }
        }
    }
    let (n, f) = index_all(shared, folder, |each| {
        found.into_iter().all(each);
    });
    fresh.extend(f);
    (count + n, fresh)
}

/// Goes through the folder `below` (a path from `folder`): see [`look`].
fn scan(shared: &Shared, folder: &Indexed, below: &Path) -> (usize, HashSet<PathBuf>) {
    let mut there: HashSet<String> = HashSet::new();
    if std::fs::read_dir(folder.real.join(below)).is_err() {
        // (a disk that is away: what it holds is still known when it is back)
        return Default::default();
    }
    let (mut count, fresh) = index_all(shared, folder, |each| {
        let mut stack = vec![below.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = nex_core::fs::list(&folder.real.join(&dir)) else {
                continue;
            };
            // links may lead around in circles, and reading a pipe or a
            // device may never end
            for e in entries.into_iter().filter(|e| !e.link && !e.special) {
                let rel = dir.join(&e.name);
                if e.dir {
                    if !e.name.starts_with('.') {
                        stack.push(rel);
                    }
                    continue;
                }
                let Some(name) = rel.to_str() else { continue };
                there.insert(name.to_string());
                if !each(rel) {
                    return;
                }
            }
        }
    });
    if !folder.is_gone() && there.len() < MAX_FILES {
        let all = below.as_os_str().is_empty();
        // (files in hidden folders are there when they were searched)
        count += folder.write().1.retain(|f| {
            there.contains(f)
                || (!all && !Path::new(f).starts_with(below))
                || (is_hidden(Path::new(f)) && folder.real.join(f).exists())
        });
    }
    (count, fresh)
}

/// Indexes the files `list` hands over, on a few threads.
fn index_all(
    shared: &Shared,
    folder: &Indexed,
    list: impl FnOnce(&mut dyn FnMut(PathBuf) -> bool),
) -> (usize, HashSet<PathBuf>) {
    let (queue, files) = channel::<PathBuf>();
    let files = Mutex::new(files);
    let count = AtomicUsize::new(0);
    let fresh = Mutex::new(HashSet::new());
    let worker = || {
        let mut maker = Maker::default();
        loop {
            let next = lock(&files).recv();
            let Ok(rel) = next else { break };
            if folder.is_gone() {
                break;
            }
            shared.give_way(folder);
            // a file that breaks its reading must not end the rest
            let seen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                index_one(folder, &rel, &mut maker)
            }));
            match seen {
                Ok(Seen::Indexed) => {
                    count.fetch_add(1, Ordering::Relaxed);
                }
                Ok(Seen::Fresh) => {
                    lock(&fresh).insert(rel);
                }
                Ok(Seen::Same | Seen::Left) => {}
                Err(_) => maker = Maker::default(),
            }
        }
    };
    // half of the cores: the program is in use meanwhile
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..(cores / 2).clamp(1, 4) {
            s.spawn(worker);
        }
        let mut sent = 0;
        list(&mut |rel| {
            sent += 1;
            sent < MAX_FILES && !folder.is_gone() && queue.send(rel).is_ok()
        });
        drop(queue);
    });
    let fresh = fresh.into_inner().unwrap_or_else(PoisonError::into_inner);
    (count.into_inner(), fresh)
}

/// Brings the index up to date with one file.
fn index_one(folder: &Indexed, rel: &Path, maker: &mut Maker) -> Seen {
    let Some(name) = rel.to_str() else {
        return Seen::Left;
    };
    let path = folder.real.join(rel);
    let now = SystemTime::now();
    let Some((meta, stamp)) = std::fs::metadata(&path)
        .ok()
        .filter(|m| m.is_file() && !in_cloud(m))
        .and_then(|m| Some((Stamp::of(&m)?, m)))
        .map(|(stamp, m)| (m, stamp))
    else {
        return Seen::Left;
    };
    {
        let index = folder.read();
        if index.1.get(name).is_some_and(|e| e.stamp == stamp) {
            return Seen::Same;
        }
        if index.1.len() >= MAX_FILES || index.1.size() >= MAX_SIZE {
            return Seen::Left;
        }
    }
    if !stamp.settled(now) {
        return Seen::Fresh;
    }
    let decoder = decoder();
    let Some(signature) = sign(&path, &meta, stamp, maker) else {
        return Seen::Left;
    };
    let mut index = folder.write();
    if index.0 != decoder {
        return Seen::Left;
    }
    index.1.insert(name, Entry { stamp, signature });
    Seen::Indexed
}

/// The signature of a file, if it still is as `stamp` says after it was
/// read. The inner None: it has no text.
fn sign(
    path: &Path,
    meta: &Metadata,
    stamp: Stamp,
    maker: &mut Maker,
) -> Option<Option<Signature>> {
    let mut file = std::fs::File::open(path).ok()?;
    // (a text this large is read by each search: its signature would be
    // large too, and rule out little)
    let text = read_text(&mut file, meta.len(), LARGE).ok()?;
    let after = file.metadata().ok()?;
    if Stamp::of(&after)? != stamp {
        return None;
    }
    Some(text.map(|t| maker.make(&t)))
}

/// Whether reading the file would download it (OneDrive, iCloud Drive).
fn in_cloud(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_OFFLINE, _RECALL_ON_OPEN, _RECALL_ON_DATA_ACCESS
        meta.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        // SF_DATALESS
        meta.st_flags() & 0x4000_0000 != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = meta;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk_watch::State;
    use crate::file_search::{start, Event, Matcher, Request, Source};
    use crate::find::{Mode, Query};

    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Place {
            let id = std::process::id();
            let dir = std::env::temp_dir().join(format!("nex-search-index-{name}-{id}"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("w")).unwrap();
            Place(dir)
        }

        fn root(&self) -> PathBuf {
            self.0.join("w")
        }

        fn store(&self) -> PathBuf {
            self.0.join("store")
        }

        /// Writes a file as if long ago.
        fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) {
            let path = self.root().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            let file = std::fs::File::options().append(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(1000))
                .unwrap();
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wait(what: &str, done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn knows(index: &SearchIndex, rel: &str, text: &str) -> bool {
        let need = Need::of_pattern(text);
        let name = plain(Path::new(rel));
        let name = name.to_str().unwrap();
        index.own().0.shared.folders().iter().any(|f| {
            let stamp = std::fs::metadata(f.real.join(rel))
                .ok()
                .and_then(|m| Stamp::of(&m));
            stamp.is_some_and(|s| f.read().1.check(name, s, &need) == Verdict::Read)
        })
    }

    fn query(text: &str, mode: Mode) -> Query {
        Query {
            text: text.into(),
            mode,
            ..Default::default()
        }
    }

    fn found(dir: &Path, q: &Query, index: Option<&SearchIndex>) -> Vec<(PathBuf, usize)> {
        let request = Request {
            matcher: Matcher::new(q).unwrap(),
            query: q.clone(),
            source: Source::Folder {
                dir: dir.into(),
                filters: String::new(),
                recursive: true,
                hidden: true,
            },
            open: HashMap::new(),
            one_per_line: false,
            index: index.cloned(),
        };
        let (progress, events) = start(request, || {});
        let hits = events
            .iter()
            .map(|e| match e {
                Event::Hits(h) => (h.path.clone().unwrap(), h.count()),
                Event::Failed(e) => panic!("{e}"),
            })
            .collect();
        // files that are not read count as searched
        assert_eq!(progress.searched(), progress.total());
        hits
    }

    /// Whether a search of `dir` leaves `rel` unread.
    fn skips(index: &SearchIndex, dir: &Path, rel: &str, text: &str) -> bool {
        let path = dir.join(rel);
        let meta = std::fs::metadata(&path).unwrap();
        index.search(Some(dir), text).rules_out(&path, &meta)
    }

    #[test]
    fn finds_what_a_search_without_it_finds() {
        let p = Place::new("same");
        p.write("a.txt", "one Needle here\r\nand a needle");
        p.write("b/latin.txt", b"caf\xe9 needle");
        p.write("b/utf16.txt", {
            let units = "\u{feff}needle čaj".encode_utf16();
            units.flat_map(u16::to_le_bytes).collect::<Vec<u8>>()
        });
        p.write("b/binary.bin", b"needle\0needle");
        p.write("b/kelvin.txt", "\u{212A}ilo");
        p.write("b/none.txt", "nothing of the kind");
        p.write("empty.txt", "");
        p.write(".hidden/c.txt", "needle");
        for i in 0..300 {
            p.write(&format!("many/{i}.txt"), format!("file number {i} žltý"));
        }
        let index = SearchIndex::new(p.store());
        index.set_roots(&[p.root()]);
        wait("indexed", || index.files() >= 306);
        let (normal, regex) = (Mode::Normal, Mode::Regex);
        for q in [
            query("needle", normal),
            query("kilo", normal),
            query("ŽLTÝ", normal),
            query("number 29", normal),
            query("čaj", normal),
            query("café", normal),
            query("ne", normal),
            query("absent", normal),
            query("needle|kind", regex),
            query("^one.*$", regex),
            query("^", regex),
        ] {
            for dir in [
                p.root(),
                p.root().join("b"),
                p.root().join("many/../b"),
                p.0.clone(),
            ] {
                let without = found(&dir, &q, None);
                assert_eq!(found(&dir, &q, Some(&index)), without, "{q:?} {dir:?}");
            }
        }
        assert!(skips(&index, &p.root(), "b/none.txt", "needle"));
        assert!(skips(&index, &p.root().join("b"), "none.txt", "needle"));
        assert!(skips(&index, &p.0, "w/b/none.txt", "needle"));
        assert!(!skips(&index, &p.root(), "b/none.txt", "kind"));
        // a file in a hidden folder is known once it was searched
        wait("hidden", || knows(&index, ".hidden/c.txt", "needle"));
    }

    /// Nobody tells the index of these changes.
    #[test]
    fn sees_changes_it_was_not_told_of() {
        let p = Place::new("untold");
        p.write("a.txt", "nothing here");
        p.write("b.txt", "nothing here");
        let index = SearchIndex::new(p.store());
        index.set_roots(&[p.root()]);
        wait("indexed", || index.files() == 2);
        let q = query("needle", Mode::Normal);
        assert!(found(&p.root(), &q, Some(&index)).is_empty());
        assert!(skips(&index, &p.root(), "a.txt", "needle"));
        // of the same size, and (on Unix) with its old time put back
        if cfg!(unix) {
            p.write("a.txt", "needle, here");
        } else {
            std::fs::write(p.root().join("a.txt"), "needle, here").unwrap();
        }
        std::fs::write(p.root().join("new.txt"), "a needle").unwrap();
        std::fs::remove_file(p.root().join("b.txt")).unwrap();
        let names: Vec<PathBuf> = found(&p.root(), &q, Some(&index))
            .into_iter()
            .map(|f| f.0)
            .collect();
        assert_eq!(names, [p.root().join("a.txt"), p.root().join("new.txt")]);
        // the search made them known
        wait("indexed again", || {
            knows(&index, "a.txt", "needle") && knows(&index, "new.txt", "needle")
        });
    }

    /// Without a search.
    #[test]
    fn follows_changes_on_disk() {
        let p = Place::new("told");
        p.write("a.txt", "nothing here");
        p.write("gone/b.txt", "nothing here");
        let index = SearchIndex::new(p.store());
        index.set_roots(&[p.root()]);
        wait("indexed", || index.files() == 2);
        wait("watched", || {
            let folders = index.own().0.shared.folders();
            folders[0]
                .watch
                .get()
                .is_some_and(|w| w.state() == State::On)
        });
        p.write("made/c.txt", "a needle");
        p.write("target/d.txt", "a needle");
        std::fs::remove_file(p.root().join("a.txt")).unwrap();
        wait("followed", || knows(&index, "made/c.txt", "needle"));
        wait("forgotten", || {
            index.own().0.shared.folders()[0]
                .read()
                .1
                .get("a.txt")
                .is_none()
        });
        // the thread ends with the last of those who hold the index
        let folder = Arc::downgrade(&index.own().0.shared.folders()[0]);
        drop(index);
        wait("ended", || folder.upgrade().is_none());
    }

    /// Files that are searched or change all the time do not put off the
    /// first look at their folder.
    #[test]
    fn a_new_folder_does_not_wait_for_quiet() {
        let p = Place::new("restless");
        p.write("a.txt", "a needle");
        // (a file changed a moment ago is not trusted)
        std::thread::sleep(Duration::from_millis(2500));
        let (tell, told) = channel();
        let shared = Arc::new(Shared::default());
        let engine = Engine(Arc::new(Inner {
            shared: shared.clone(),
            tell: Mutex::new(tell),
            roots: Mutex::default(),
            times: Mutex::default(),
        }));
        engine.set_roots(&[p.root()]);
        let change = || {
            let folder = engine.0.shared.folders()[0].clone();
            engine.tell(Message::Changed(folder, vec!["b.txt".into()]));
        };
        // told before the thread takes the folder, as on a busy computer
        change();
        let store = p.store();
        std::thread::spawn(move || Worker::new(shared, store).run(&told));
        wait("indexed", || {
            change();
            engine.files() == 1
        });
    }

    #[test]
    fn is_kept_for_the_next_start() {
        let p = Place::new("kept");
        p.write("a.txt", "a needle");
        let first = SearchIndex::new(p.store());
        first.set_roots(&[p.root()]);
        // (by its name: a file next to it is written first)
        let file = stored(&p.store(), &first.own().0.shared.folders()[0]);
        wait("saved", || file.exists());
        drop(first);
        let shared = Shared::default();
        let index = SearchIndex::with(Engine(Arc::new(Inner {
            shared: Arc::new(shared),
            // no thread: only what was kept
            tell: Mutex::new(channel().0),
            roots: Mutex::default(),
            times: Mutex::default(),
        })));
        index.set_roots(&[p.root()]);
        assert_eq!(index.files(), 0);
        load(&p.store(), &index.own().0.shared.folders()[0]);
        assert!(knows(&index, "a.txt", "needle"));
        // another folder's index is not taken for this one's
        index.set_roots(std::slice::from_ref(&p.0));
        let folders = index.own().0.shared.folders();
        let own = std::fs::read_dir(p.store()).unwrap().next().unwrap();
        std::fs::copy(own.unwrap().path(), stored(&p.store(), &folders[0])).unwrap();
        load(&p.store(), &folders[0]);
        assert_eq!(index.files(), 0);
    }

    #[test]
    fn a_folder_searched_twice_is_indexed() {
        let p = Place::new("twice");
        p.write("a.txt", "a needle");
        let index = SearchIndex::new(p.store());
        let q = query("needle", Mode::Normal);
        for times in 1..=2 {
            assert_eq!(found(&p.root(), &q, Some(&index)).len(), 1);
            // (the search ends a moment after its last result)
            wait("over", || {
                index.own().0.shared.searches.load(Ordering::Relaxed) == 0
            });
            wait("indexed", || times == 1 || index.files() == 1);
            assert_eq!(index.files(), times - 1);
        }
        // a change of the workspace leaves it
        index.set_roots(&[p.store()]);
        assert_eq!(index.files(), 1);
    }
}
