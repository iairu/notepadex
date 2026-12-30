//! Watches folders for changes by any program (inotify, FSEvents,
//! ReadDirectoryChangesW), once for everyone who wants to know: Folder as
//! Workspace, git, the search. A folder inside one that is watched already
//! shares its watcher, as Linux allows only so many.
//!
//! What is not watched ([`State::Failed`]) has to be looked at from time to
//! time instead: folders of WSL, and on Linux those on network drives, where
//! the system does not tell what others change, and trees too big for
//! inotify.
//!
//! The windows of NotepadEX watch together too: the process they share (crate
//! nex-share) does it for them ([`serve`]). Without it, or when it is gone,
//! each does it itself.

use notify::event::{EventKindMask, Flag};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use serde_json::Value;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

/// Whether a folder is watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Being set up: a big tree is walked first (inotify).
    Starting,
    On,
    /// It cannot be watched, or it is gone.
    Failed,
}

type Hear = dyn Fn(&Event) + Send + Sync;

/// Someone who wants to know.
struct Listener {
    id: u64,
    /// Its folder, below the one watched.
    below: PathBuf,
    /// Its folder as it wrote it.
    spelled: PathBuf,
    hear: Arc<Hear>,
}

type Listeners = Mutex<Vec<Arc<Listener>>>;

/// One folder watched with all that is in it, by its real path.
struct Tree {
    root: PathBuf,
    state: Arc<AtomicU8>,
    listeners: Arc<Listeners>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// The shared process that watches it instead.
    far: Mutex<Option<TcpStream>>,
}

impl Drop for Tree {
    fn drop(&mut self) {
        if let Some(s) = lock(&self.far).take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

/// Where a subscription's tree goes once it is known.
#[derive(Default)]
struct Slot {
    tree: OnceLock<Arc<Tree>>,
    failed: AtomicU8,
}

/// Watches a folder for as long as it is kept.
pub struct Subscription {
    id: u64,
    slot: Arc<Slot>,
}

impl Subscription {
    pub fn state(&self) -> State {
        match self.slot.tree.get() {
            Some(tree) => tree.state(),
            None if self.slot.failed.load(Ordering::Acquire) != 0 => State::Failed,
            None => State::Starting,
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(tree) = self.slot.tree.get() {
            lock(&tree.listeners).retain(|l| l.id != self.id);
        }
    }
}

impl Tree {
    fn state(&self) -> State {
        match self.state.load(Ordering::Acquire) {
            0 => State::Starting,
            1 => State::On,
            _ => State::Failed,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The trees watched now.
static TREES: Mutex<Vec<Weak<Tree>>> = Mutex::new(Vec::new());

/// Calls `hear` for every change in the folder `root` and all below it, on
/// a thread of the watcher (so it has to be quick), until the subscription
/// is dropped. Returns at once: the watching starts a little later.
///
/// The paths of an event are those below `root`, spelled as `root` is. An
/// event that [needs a rescan](Event::need_rescan) says that anything may
/// have changed: one comes when the watching starts or fails, and when the
/// system lost count. Files being opened and read are not told.
pub fn subscribe(root: &Path, hear: impl Fn(&Event) + Send + Sync + 'static) -> Subscription {
    listen(root, false, Arc::new(hear))
}

/// The same, but with the real paths, as open documents have them. (Not on
/// Windows, where real paths look different, `\\?\C:\...`.)
pub fn subscribe_real(root: &Path, hear: impl Fn(&Event) + Send + Sync + 'static) -> Subscription {
    listen(root, cfg!(unix), Arc::new(hear))
}

fn listen(root: &Path, by_real_path: bool, hear: Arc<Hear>) -> Subscription {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let slot = Arc::new(Slot::default());
    let (weak, spelled) = (Arc::downgrade(&slot), root.to_path_buf());
    std::thread::spawn(move || {
        let real = std::fs::canonicalize(&spelled);
        let Some(real) = real.ok().filter(|r| r.is_dir() && !is_remote(r)) else {
            if let Some(slot) = weak.upgrade() {
                slot.failed.store(1, Ordering::Release);
                hear(&rescan());
            }
            return;
        };
        let (tree, new) = tree_of(&real);
        // (nobody waits for it any more: the tree goes too)
        let Some(slot) = weak.upgrade() else { return };
        lock(&tree.listeners).push(Arc::new(Listener {
            id,
            below: real
                .strip_prefix(&tree.root)
                .unwrap_or(Path::new(""))
                .to_path_buf(),
            spelled: if by_real_path { real } else { spelled },
            hear: hear.clone(),
        }));
        let _ = slot.tree.set(tree.clone());
        drop(slot);
        // dropped while it was put in
        if weak.strong_count() == 0 {
            lock(&tree.listeners).retain(|l| l.id != id);
        }
        if new {
            if !start_far(&tree) {
                start(&tree);
            }
        } else if tree.state() != State::Starting {
            hear(&rescan());
        }
    });
    Subscription { id, slot }
}

/// The tree `real` is in, or a new one that is still to be started.
fn tree_of(real: &Path) -> (Arc<Tree>, bool) {
    let mut trees = lock(&TREES);
    trees.retain(|t| t.strong_count() > 0);
    let found = trees
        .iter()
        .filter_map(Weak::upgrade)
        .find(|t| t.state() != State::Failed && real.starts_with(&t.root));
    if let Some(tree) = found {
        return (tree, false);
    }
    let tree = Arc::new(Tree {
        root: real.to_path_buf(),
        state: Arc::default(),
        listeners: Arc::default(),
        watcher: Mutex::new(None),
        far: Mutex::new(None),
    });
    trees.push(Arc::downgrade(&tree));
    (tree, true)
}

/// The name of the service in the shared process.
pub const SERVICE: &str = "folder";

/// Has the shared process watch the tree; false without one.
fn start_far(tree: &Arc<Tree>) -> bool {
    if crate::shared::is_host() {
        return false;
    }
    let Ok(mut stream) = nex_share::connect(SERVICE, &tree.root) else {
        return false;
    };
    *lock(&tree.far) = stream.try_clone().ok();
    let (root, state) = (tree.root.clone(), tree.state.clone());
    let (listeners, tree) = (tree.listeners.clone(), Arc::downgrade(tree));
    std::thread::spawn(move || {
        while let Ok(v) = nex_share::get(&mut stream) {
            let Ok((now, event)) = serde_json::from_value::<(u8, Event)>(v) else {
                continue;
            };
            state.store(now, Ordering::Release);
            tell(&listeners, &root, &event);
        }
        // nobody wants to know any more, or it crashed
        if let Some(tree) = tree.upgrade() {
            nex_share::failed();
            state.store(0, Ordering::Release);
            start(&tree);
        }
    });
    true
}

/// In the shared process: watches a folder for one window until that hangs
/// up ([`nex_share::Service`]).
pub fn serve(mut stream: TcpStream, hello: Value) {
    let Ok(root) = serde_json::from_value::<PathBuf>(hello) else {
        return;
    };
    let Ok(mut to) = stream.try_clone() else {
        return;
    };
    if nex_share::put(&mut to, &Value::Null).is_err() {
        return;
    }
    let (tx, events) = std::sync::mpsc::channel::<Event>();
    let subscription = Arc::new(subscribe(&root, move |e| drop(tx.send(e.clone()))));
    let watched = subscription.clone();
    let writes = std::thread::spawn(move || {
        for event in events {
            let state = match watched.state() {
                State::Starting => 0u8,
                State::On => 1,
                State::Failed => 2,
            };
            // (a name that is no text cannot be told)
            let sent = nex_share::put(&mut to, &(state, &event)).or_else(|e| match e.kind() {
                std::io::ErrorKind::InvalidData | std::io::ErrorKind::Other => {
                    nex_share::put(&mut to, &(state, &rescan()))
                }
                _ => Err(e),
            });
            if sent.is_err() {
                return;
            }
        }
    });
    // (it says nothing: this is the end)
    let _ = nex_share::get(&mut stream);
    drop(subscription);
    drop(writes);
}

fn start(tree: &Tree) {
    // the thread of the watcher does not keep the tree: it would be the
    // last to drop it, and wait for itself
    let (root, state) = (tree.root.clone(), tree.state.clone());
    let listeners = tree.listeners.clone();
    let on_event = move |event: notify::Result<Event>| {
        // an error: something may have been missed
        let event = event.unwrap_or_else(|_| rescan());
        let gone = !event.kind.is_create() && event.paths.contains(&root) && !root.exists();
        if gone {
            state.store(2, Ordering::Release);
            tell(&listeners, &root, &rescan());
        } else {
            tell(&listeners, &root, &event);
        }
    };
    // following links would walk folders that link to each other over and
    // over
    let config = notify::Config::default()
        .with_follow_symlinks(false)
        .with_event_kinds(EventKindMask::CORE);
    let watcher = notify::RecommendedWatcher::new(on_event, config).and_then(|mut w| {
        w.watch(&tree.root, RecursiveMode::Recursive)?;
        Ok(w)
    });
    let state = if watcher.is_ok() { 1 } else { 2 };
    *lock(&tree.watcher) = watcher.ok();
    let _ = (tree.state).compare_exchange(0, state, Ordering::AcqRel, Ordering::Acquire);
    tell(&tree.listeners, &tree.root, &rescan());
}

fn rescan() -> Event {
    Event::new(EventKind::Other).set_flag(Flag::Rescan)
}

/// Tells each listener what concerns it.
fn tell(listeners: &Listeners, root: &Path, event: &Event) {
    // not while they are locked: a listener may drop its subscription
    let all = lock(listeners).clone();
    for l in all {
        if event.need_rescan() {
            (l.hear)(&rescan());
        } else if let Some(event) = seen_by(&l, root, event) {
            (l.hear)(&event);
        }
    }
}

/// `event` as a listener sees it: with the paths in its folder alone.
fn seen_by(l: &Listener, root: &Path, event: &Event) -> Option<Event> {
    let mut paths = Vec::with_capacity(event.paths.len());
    for p in &event.paths {
        let Ok(rel) = p.strip_prefix(root) else {
            continue;
        };
        if let Ok(rest) = rel.strip_prefix(&l.below) {
            // (joining nothing would add a separator)
            paths.push(if rest.as_os_str().is_empty() {
                l.spelled.clone()
            } else {
                l.spelled.join(rest)
            });
        } else if l.below.starts_with(rel)
            && !matches!(
                event.kind,
                EventKind::Modify(
                    notify::event::ModifyKind::Any
                        | notify::event::ModifyKind::Data(_)
                        | notify::event::ModifyKind::Metadata(_)
                )
            )
        {
            // a folder its folder is in was moved or deleted
            return Some(rescan());
        }
    }
    (!paths.is_empty()).then(|| Event {
        paths,
        ..event.clone()
    })
}

/// Whether the system does not tell of every change in the folder (by its
/// real path): it is on another computer, or one a program makes up. Windows
/// file servers do tell.
fn is_remote(real: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(p)) = real.components().next() else {
            return false;
        };
        match p.kind() {
            Prefix::UNC(server, _) | Prefix::VerbatimUNC(server, _) => {
                server.eq_ignore_ascii_case("wsl$") || server.eq_ignore_ascii_case("wsl.localhost")
            }
            _ => false,
        }
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/self/mounts").is_ok_and(|m| remote_mount(&m, real).is_some())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = real;
        false
    }
}

/// Where the file system that holds `path` is mounted, if it is a remote one,
/// by the list of those mounted.
#[cfg(target_os = "linux")]
pub fn remote_mount(mounts: &str, path: &Path) -> Option<String> {
    let mut best: Option<(String, &str)> = None;
    for line in mounts.lines() {
        let mut cols = line.split(' ').skip(1);
        let (Some(at), Some(kind)) = (cols.next(), cols.next()) else {
            continue;
        };
        let at = at.replace("\\040", " ");
        // the last one mounted at a place hides the others
        if path.starts_with(&at) && best.as_ref().is_none_or(|(b, _)| at.len() >= b.len()) {
            best = Some((at, kind));
        }
    }
    let (at, kind) = best?;
    let remote = kind.starts_with("nfs")
        || kind.starts_with("smb")
        || kind.starts_with("fuse.")
        || matches!(
            kind,
            "autofs" | "cifs" | "9p" | "afs" | "ceph" | "virtiofs" | "vboxsf"
        );
    remote.then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    struct Heard {
        sub: Subscription,
        paths: Arc<Mutex<Vec<PathBuf>>>,
    }

    fn hear(root: &Path) -> Heard {
        let paths: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let heard = paths.clone();
        let sub = subscribe(root, move |e| lock(&heard).extend(e.paths.iter().cloned()));
        Heard { sub, paths }
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex_disk_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in/deep")).unwrap();
        dir
    }

    #[test]
    fn a_folder_inside_another_shares_its_watcher() {
        let dir = folder("share");
        let outer = hear(&dir);
        wait("outer starts", || outer.sub.state() == State::On);
        let inner = hear(&dir.join("in"));
        wait("inner starts", || inner.sub.state() == State::On);
        assert!(Arc::ptr_eq(
            outer.sub.slot.tree.get().unwrap(),
            inner.sub.slot.tree.get().unwrap()
        ));
        let (a, b) = (dir.join("a.txt"), dir.join("in/deep/b.txt"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        wait("inner hears", || lock(&inner.paths).contains(&b));
        wait("outer hears", || {
            lock(&outer.paths).contains(&a) && lock(&outer.paths).contains(&b)
        });
        assert!(!lock(&inner.paths).contains(&a));
        // the outer one goes: the inner one hears on
        drop(outer);
        let c = dir.join("in/c.txt");
        std::fs::write(&c, "c").unwrap();
        wait("inner hears on", || lock(&inner.paths).contains(&c));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_is_not_there_fails() {
        let none = hear(Path::new("/nex/no/such/folder"));
        wait("it fails", || none.sub.state() == State::Failed);
    }

    #[cfg(unix)]
    #[test]
    fn paths_are_spelled_as_the_folder_was() {
        let dir = folder("link");
        let link = dir.with_extension("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let heard = hear(&link.join("in"));
        wait("it starts", || heard.sub.state() == State::On);
        std::fs::write(dir.join("in/x"), "").unwrap();
        wait("it hears", || {
            lock(&heard.paths).contains(&link.join("in/x"))
        });
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_listener_sees() {
        let l = Listener {
            id: 0,
            below: "in".into(),
            spelled: "/other/in".into(),
            hear: Arc::new(|_| ()),
        };
        let root = Path::new("/w");
        let removed = EventKind::Remove(notify::event::RemoveKind::Any);
        let see = |kind, p: &str| seen_by(&l, root, &Event::new(kind).add_path(p.into()));
        assert_eq!(
            see(removed, "/w/in/a").unwrap().paths,
            [PathBuf::from("/other/in/a")]
        );
        assert_eq!(see(removed, "/w/out"), None);
        assert!(see(removed, "/w").unwrap().need_rescan());
        let touched = EventKind::Modify(notify::event::ModifyKind::Any);
        assert_eq!(see(touched, "/w"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn remote_file_systems() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\nnas:/v /mnt/nas nfs4 rw 0 0\n\
                      me@h:/ /home/me/my\\040server fuse.sshfs rw 0 0\n/dev/sdb1 /mnt/nas/disk ext4 rw 0 0\n";
        let remote = |p: &str| remote_mount(mounts, Path::new(p)).is_some();
        assert!(remote("/mnt/nas/project"));
        assert!(remote("/home/me/my server/x"));
        assert!(!remote("/mnt/nas/disk/x"));
        assert!(!remote("/home/me/project"));
        assert!(!remote("/mnt/nas2"));
    }
}
