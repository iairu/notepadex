//! The search index of all windows, in the process they share.
//!
//! A window has one connection to it for as long as it lives, which says the
//! folders of its workspace ([`SERVICE`]), and one more for each search
//! ([`SEARCH`]). The answer to that is a table of the files that need not be
//! read, by a number made of the name and the [`Stamp`] of each. So the disk
//! is still asked for every file, and by the window: a file that is not as
//! it was indexed is not in the table. In the end the window says which
//! files it did not find there, and they are indexed.

use super::{decoder, lock, Engine, Near};
use nex_index::{Stamp, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::Metadata;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read as _;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// The names of the services in the shared process.
pub const SERVICE: &str = "search index";
pub const SEARCH: &str = "search";

/// How long a search waits for the index: then it reads every file.
const PATIENCE: Duration = Duration::from_secs(3);

/// A window says this first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Workspace {
    store: PathBuf,
    roots: Vec<PathBuf>,
    /// Preferences > MISC. > Autodetect character encoding: it decides what
    /// text a file has.
    detects: bool,
}

#[derive(Serialize, Deserialize)]
struct Question {
    dir: Option<PathBuf>,
    pattern: String,
    decoder: u32,
    /// Mixed into the numbers of the files.
    salt: u64,
}

#[derive(Serialize, Deserialize)]
struct Report {
    unknown: Vec<(usize, PathBuf)>,
}

fn number_of(salt: u64, file: &str, stamp: Stamp) -> u64 {
    let mut h = DefaultHasher::new();
    let Stamp {
        len,
        modified,
        changed,
    } = stamp;
    (salt, file, len, modified, changed).hash(&mut h);
    h.finish()
}

// ---- the shared process ------------------------------------------------

#[derive(Default)]
struct Host {
    engine: Option<Engine>,
    /// The folders of each window.
    windows: BTreeMap<u64, Vec<PathBuf>>,
}

static HOST: Mutex<Host> = Mutex::new(Host {
    engine: None,
    windows: BTreeMap::new(),
});

impl Host {
    /// Has the folders of all windows indexed; false when it is to be asked
    /// again, as a disk has not answered yet.
    fn update(&mut self) -> bool {
        let mut roots: Vec<PathBuf> = self.windows.values().flatten().cloned().collect();
        roots.sort();
        roots.dedup();
        let Some(engine) = &self.engine else {
            return true;
        };
        engine.set_roots(&roots);
        engine.is_settled(&roots)
    }
}

/// Keeps the index of one window's folders until that hangs up
/// ([`nex_share::Service`]).
pub fn serve(mut stream: TcpStream, hello: Value) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let Ok(w) = serde_json::from_value::<Workspace>(hello) else {
        return;
    };
    nex_core::set_detect_encoding(w.detects);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut settled = {
        let mut host = lock(&HOST);
        host.engine.get_or_insert_with(|| Engine::new(w.store));
        host.windows.insert(id, w.roots);
        host.update()
    };
    if nex_share::put(&mut stream, &Value::Null).is_ok() {
        loop {
            let wait = (!settled).then_some(Duration::from_millis(250));
            let _ = stream.set_read_timeout(wait);
            match stream.read(&mut [0]) {
                Err(e) if !settled && is_late(&e) => settled = lock(&HOST).update(),
                _ => break,
            }
        }
    }
    let mut host = lock(&HOST);
    host.windows.remove(&id);
    host.update();
}

fn is_late(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{TimedOut, WouldBlock};
    matches!(e.kind(), TimedOut | WouldBlock)
}

/// Answers one search ([`nex_share::Service`]).
pub fn serve_search(mut stream: TcpStream, hello: Value) {
    let engine = lock(&HOST).engine.clone();
    let asked = serde_json::from_value::<Question>(hello).ok();
    let (Some(engine), Some(q)) = (engine, asked) else {
        let _ = nex_share::put(&mut stream, &"no index");
        return;
    };
    // (indexing waits as long as this lives)
    let mut near = engine.search(q.dir.as_deref(), &q.pattern);
    // (a search that is broken off does not count)
    let again = near.again.take();
    let mut send = || -> std::io::Result<()> {
        nex_share::put(&mut stream, &Value::Null)?;
        let places: Vec<(&Path, &Path)> = (near.places.iter())
            .map(|p| (p.from.as_path(), p.to.as_path()))
            .collect();
        nex_share::put(&mut stream, &places)?;
        for p in &near.places {
            let (mut skip, mut read) = (Vec::new(), Vec::new());
            let index = p.folder.read();
            let known = (index.1.iter()).filter(|_| index.0 == q.decoder);
            for (file, entry) in known.filter(|(f, _)| Path::new(f).starts_with(&p.to)) {
                let n = number_of(q.salt, file, entry.stamp);
                match entry.verdict(&near.need) {
                    Verdict::Skip => skip.push(n),
                    _ => read.push(n),
                }
            }
            drop(index);
            for mut list in [skip, read] {
                list.sort_unstable();
                let bytes: Vec<u8> = list.iter().flat_map(|n| n.to_le_bytes()).collect();
                nex_share::put_bytes(&mut stream, &bytes)?;
            }
        }
        Ok(())
    };
    if send().is_err() {
        return;
    }
    // (or it hangs up, when its search ended with it)
    let report = nex_share::get(&mut stream).and_then(|v| Ok(serde_json::from_value(v)?));
    if let Ok(Report { unknown }) = report {
        near.again = again;
        *lock(&near.unknown) = unknown;
    }
}

// ---- a window ----------------------------------------------------------

/// Which files a search need not read. Dropped, the window needs no index
/// any more.
#[derive(Debug, Clone)]
pub struct SearchIndex(Arc<Window>);

#[derive(Debug)]
struct Window {
    store: PathBuf,
    now: Mutex<Now>,
    changed: Condvar,
}

#[derive(Debug)]
struct Now {
    side: Side,
    /// What the shared process was told last, and how often.
    told: Option<Workspace>,
    times: u64,
}

/// Who has the index.
#[derive(Debug)]
enum Side {
    Asking,
    Far(TcpStream),
    Own(Engine),
}

impl Drop for Window {
    fn drop(&mut self) {
        let now = self.now.get_mut().unwrap_or_else(PoisonError::into_inner);
        now.hang_up();
    }
}

impl Now {
    fn hang_up(&mut self) {
        if let Side::Far(s) = &self.side {
            let _ = s.shutdown(Shutdown::Both);
            self.side = Side::Asking;
        }
    }
}

impl SearchIndex {
    /// `store`: where the indexes are kept.
    pub fn new(store: PathBuf) -> SearchIndex {
        let own = crate::shared::is_host() || !nex_share::is_available();
        let side = if own {
            Side::Own(Engine::new(store.clone()))
        } else {
            Side::Asking
        };
        SearchIndex::on(store, side)
    }

    #[cfg(test)]
    pub fn with(engine: Engine) -> SearchIndex {
        SearchIndex::on(PathBuf::new(), Side::Own(engine))
    }

    fn on(store: PathBuf, side: Side) -> SearchIndex {
        SearchIndex(Arc::new(Window {
            store,
            now: Mutex::new(Now {
                side,
                told: None,
                times: 0,
            }),
            changed: Condvar::new(),
        }))
    }

    /// How many files are indexed, if that is known here.
    #[cfg(test)]
    pub fn files(&self) -> usize {
        match &lock(&self.0.now).side {
            Side::Own(e) => e.files(),
            _ => 0,
        }
    }

    /// The index of this process itself.
    #[cfg(test)]
    pub fn own(&self) -> Engine {
        match &lock(&self.0.now).side {
            Side::Own(e) => e.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// Indexes the workspace folders `roots`, and no longer those that
    /// left the workspace.
    pub fn set_roots(&self, roots: &[PathBuf]) {
        let mut now = lock(&self.0.now);
        let engine = match &now.side {
            Side::Own(e) => e.clone(),
            _ => {
                let workspace = Workspace {
                    store: self.0.store.clone(),
                    roots: roots.to_vec(),
                    detects: nex_core::detects_encoding(),
                };
                if now.told.as_ref() != Some(&workspace) {
                    now.hang_up();
                    now.told = Some(workspace.clone());
                    now.times += 1;
                    let (window, turn) = (Arc::downgrade(&self.0), now.times);
                    drop(now);
                    // (it may have to be started)
                    std::thread::spawn(move || stay(&window, turn, &workspace));
                }
                return;
            }
        };
        // (not while others wait: it asks the disk)
        drop(now);
        engine.set_roots(roots);
    }

    /// The files a search of `dir` (or of files anywhere) for the regular
    /// expression `pattern` need not read. (Not for the thread that draws:
    /// it may wait.)
    pub fn search(&self, dir: Option<&Path>, pattern: &str) -> Lookup {
        let now = lock(&self.0.now);
        let asking = |n: &mut Now| matches!(n.side, Side::Asking) && n.told.is_some();
        let now = (self.0.changed).wait_timeout_while(now, PATIENCE, asking);
        let now = now.unwrap_or_else(PoisonError::into_inner).0;
        match &now.side {
            Side::Own(e) => {
                let e = e.clone();
                drop(now);
                Lookup::Near(e.search(dir, pattern))
            }
            Side::Far(_) => {
                drop(now);
                far(dir, pattern).map_or(Lookup::Nothing, Lookup::Far)
            }
            Side::Asking => Lookup::Nothing,
        }
    }
}

/// Keeps the connection of a window, on a thread of its own: until the
/// window tells of another workspace, or is gone.
fn stay(window: &std::sync::Weak<Window>, turn: u64, workspace: &Workspace) {
    loop {
        let connected = nex_share::connect(SERVICE, workspace);
        let own = connected.is_err().then(|| {
            let e = Engine::new(workspace.store.clone());
            e.set_roots(&workspace.roots);
            e
        });
        let Some(w) = window.upgrade() else { return };
        let mut now = lock(&w.now);
        if now.times != turn {
            return;
        }
        let far = connected.ok().and_then(|s| Some((s.try_clone().ok()?, s)));
        let mut stream = match (far, own) {
            (Some((own, stream)), _) => {
                now.side = Side::Far(own);
                stream
            }
            (None, own) => {
                let new = || Engine::new(workspace.store.clone());
                now.side = Side::Own(own.unwrap_or_else(new));
                w.changed.notify_all();
                return;
            }
        };
        w.changed.notify_all();
        drop(now);
        drop(w);
        // (it says nothing: this is the end)
        let _ = stream.read(&mut [0]);
        let Some(w) = window.upgrade() else { return };
        let mut now = lock(&w.now);
        if now.times != turn {
            return;
        }
        // it crashed
        now.side = Side::Asking;
        nex_share::failed();
    }
}

/// One search as the shared process answered it.
pub struct Far {
    stream: TcpStream,
    salt: u64,
    places: Vec<Table>,
    unknown: Mutex<Vec<(usize, PathBuf)>>,
}

/// Files under `from` are those under `to` in an index.
struct Table {
    from: PathBuf,
    to: PathBuf,
    /// The numbers of the files without a match and of the others, sorted.
    skip: Vec<u64>,
    read: Vec<u64>,
}

fn far(dir: Option<&Path>, pattern: &str) -> Option<Far> {
    let salt = u64::from_le_bytes(nex_share::meet::random().ok()?[..8].try_into().ok()?);
    let question = Question {
        dir: dir.map(Into::into),
        pattern: pattern.into(),
        decoder: decoder(),
        salt,
    };
    let mut stream = nex_share::connect(SEARCH, &question).ok()?;
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    let places = nex_share::get(&mut stream).ok()?;
    let places: Vec<(PathBuf, PathBuf)> = serde_json::from_value(places).ok()?;
    let mut numbers = || {
        let bytes = nex_share::get_bytes(&mut stream).ok()?;
        let each = bytes.chunks_exact(8);
        Some(each.filter_map(|b| Some(u64::from_le_bytes(b.try_into().ok()?))))
            .map(Iterator::collect::<Vec<u64>>)
    };
    let mut tables = Vec::new();
    for (from, to) in places {
        tables.push(Table {
            from,
            to,
            skip: numbers()?,
            read: numbers()?,
        });
    }
    Some(Far {
        stream,
        salt,
        places: tables,
        unknown: Mutex::default(),
    })
}

impl Far {
    fn rules_out(&self, path: &Path, meta: &Metadata) -> bool {
        let rel = |t: &Table| Some(super::plain(&t.to.join(path.strip_prefix(&t.from).ok()?)));
        let mut places = self.places.iter().enumerate();
        let Some((at, table, rel)) = places.find_map(|(i, t)| Some((i, t, rel(t)?))) else {
            return false;
        };
        let (Some(name), Some(stamp)) = (rel.to_str(), Stamp::of(meta)) else {
            return false;
        };
        let n = number_of(self.salt, name, stamp);
        if table.skip.binary_search(&n).is_ok() {
            return true;
        }
        if table.read.binary_search(&n).is_err() {
            lock(&self.unknown).push((at, rel));
        }
        false
    }
}

impl Drop for Far {
    fn drop(&mut self) {
        let report = Report {
            unknown: std::mem::take(&mut *lock(&self.unknown)),
        };
        let _ = nex_share::put(&mut self.stream, &report);
    }
}

/// The index as one search uses it.
pub enum Lookup {
    Near(Near),
    Far(Far),
    /// There is none: every file is read.
    Nothing,
}

impl Lookup {
    /// Whether the file `path`, which is as `meta` says, has no match.
    pub fn rules_out(&self, path: &Path, meta: &Metadata) -> bool {
        match self {
            Lookup::Near(l) => l.rules_out(path, meta),
            Lookup::Far(l) => l.rules_out(path, meta),
            Lookup::Nothing => false,
        }
    }
}
