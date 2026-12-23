//! Beyond Notepad++: Folder as Workspace follows the disk. The folders of
//! the workspace are watched (inotify, FSEvents, ReadDirectoryChangesW),
//! so a file made, renamed or deleted by another program shows up in the
//! tree at once; Notepad++'s panel shows it only when the folder is folded
//! and unfolded again.
//!
//! The tree reads each expanded folder from a cache that a change on disk
//! empties. Where the folders cannot be watched (the web app, or too many
//! files for inotify) the cache is read again every two seconds instead.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// How long a folder's listing is kept without a watcher.
const POLL: f64 = 2.0;
/// How long it is kept with one: a change the watcher missed still shows.
const KEEP: f64 = 30.0;

/// One file or folder of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub dir: bool,
    pub link: bool,
    pub name: String,
    pub path: PathBuf,
}

type Changes = Arc<std::sync::Mutex<HashMap<PathBuf, bool>>>;

/// The most changed files kept for the language servers.
#[cfg(not(target_arch = "wasm32"))]
const MAX_CHANGED: usize = 10_000;

/// The watcher of the workspace folders and the listings it keeps fresh.
#[derive(Default)]
pub struct FolderWatch {
    /// The roots being watched (or being set up to be).
    roots: Vec<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    watcher: Option<notify::RecommendedWatcher>,
    /// The watcher being made on a thread: watching a big tree recursively
    /// walks it (inotify), which must not hold the window.
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<std::sync::mpsc::Receiver<Option<notify::RecommendedWatcher>>>,
    /// Set by the watcher's thread when something under a root changed.
    changed: Arc<AtomicBool>,
    /// The files that changed, and whether each is new, for the language
    /// servers.
    files: Changes,
    /// The listings read, by folder, with the time each was read.
    listings: HashMap<PathBuf, (f64, Vec<Entry>)>,
    /// The folders of servers (crate::remote), listed over SFTP.
    pub remote: crate::remote::Listings,
}

impl std::fmt::Debug for FolderWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FolderWatch")
            .field("roots", &self.roots)
            .field("watching", &self.watching())
            .field("listings", &self.listings.len())
            .finish()
    }
}

impl FolderWatch {
    /// Whether the disk is being watched.
    pub fn watching(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let watching = self.watcher.is_some();
        #[cfg(target_arch = "wasm32")]
        let watching = false;
        watching
    }

    /// The files that changed since the last call, and whether each is new.
    pub fn take_files(&self) -> Vec<(PathBuf, bool)> {
        match self.files.lock() {
            Ok(mut files) => std::mem::take(&mut *files).into_iter().collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Watches `roots` (once per change of the roots) and takes in what
    /// changed on disk; returns whether anything did since the last call.
    pub fn sync(&mut self, ctx: &egui::Context, roots: &[PathBuf]) -> bool {
        if self.roots != roots {
            self.roots = roots.to_vec();
            self.listings.clear();
            nex_core::ssh::set_roots(
                roots
                    .iter()
                    .filter(|r| nex_core::ssh::locate(r).is_some())
                    .cloned()
                    .collect(),
            );
            self.start(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(w) => {
                    self.watcher = w;
                    self.pending = None;
                    // what changed while it was being set up
                    self.listings.clear();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let changed = self.changed.swap(false, Ordering::AcqRel);
        if changed {
            self.listings.clear();
        }
        changed
    }

    /// Forgets every listing: the tree reads the folders again.
    pub fn invalidate(&mut self) {
        self.listings.clear();
        #[cfg(target_arch = "wasm32")]
        for root in &self.roots {
            nex_core::fs::with(|f| f.refresh(root, true));
        }
        self.remote.invalidate();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(&mut self, ctx: &egui::Context) {
        self.watcher = None;
        self.pending = None;
        if self.roots.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        // a remote folder's stand-in is not where its files change
        let roots: Vec<PathBuf> = self
            .roots
            .iter()
            .filter(|r| nex_core::ssh::locate(r).is_none())
            .cloned()
            .collect();
        if roots.is_empty() {
            return;
        }
        let changed = self.changed.clone();
        let files = self.files.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(make_watcher(&roots, changed, files, ctx));
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn start(&mut self, _ctx: &egui::Context) {}

    /// The sub-folders and files of `dir`, read again when the disk
    /// changed (or, unwatched, every two seconds).
    pub fn list(&mut self, ctx: &egui::Context, dir: &Path) -> std::io::Result<&[Entry]> {
        if let Some((server, path)) = nex_core::ssh::locate(dir) {
            return self.remote.list(ctx, dir, &server, &path);
        }
        let now = ctx.input(|i| i.time);
        let keep = if self.watching() {
            KEEP
        } else if nex_core::fs::covers(dir) {
            // the web app's own mirror of the folder: nothing to save
            0.0
        } else {
            POLL
        };
        let fresh = self
            .listings
            .get(dir)
            .is_some_and(|(at, _)| now - *at < keep);
        if !fresh {
            let entries = read_dir(dir)?;
            self.listings.insert(dir.to_path_buf(), (now, entries));
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(keep.max(POLL)));
        Ok(&self.listings[dir].1)
    }
}

/// The entries of `dir`: sub-folders first, then files, each by name
/// (dot files left out).
pub fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = nex_core::fs::list(dir)?
        .into_iter()
        .map(|e| Entry {
            dir: e.dir,
            link: e.link,
            name: e.name,
            path: e.path,
        })
        .filter(|e| !e.name.starts_with('.'))
        .collect();
    entries.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Whether a change to `path` can change the tree: not one inside a `.git`
/// folder (git writes there all the time, the status poll included).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn shows(path: &Path) -> bool {
    !path.components().any(|c| c.as_os_str() == ".git")
}

/// Notes the files of `event` for the language servers, but not what
/// builds and package managers write by the thousand.
#[cfg(not(target_arch = "wasm32"))]
fn note_files(files: &Changes, event: &notify::Event, ctx: &egui::Context) {
    let written = |p: &Path| {
        p.components().any(|c| {
            let c = c.as_os_str();
            c == ".git" || c == "target" || c == "node_modules"
        })
    };
    let Ok(mut files) = files.lock() else { return };
    for p in event.paths.iter().filter(|p| !written(p)) {
        if files.len() < MAX_CHANGED {
            *files.entry(p.clone()).or_default() |= event.kind.is_create();
            // several changes at once are told together
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn make_watcher(
    roots: &[PathBuf],
    changed: Arc<AtomicBool>,
    files: Changes,
    ctx: egui::Context,
) -> Option<notify::RecommendedWatcher> {
    use notify::{EventKind, RecursiveMode, Watcher};
    // following links would walk folders that link to each other over and
    // over; what they lead to is listed again every 30 seconds
    let config = notify::Config::default().with_follow_symlinks(false);
    let changes = move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else {
            // an overflow: something changed, but not said what
            changed.store(true, Ordering::Release);
            ctx.request_repaint();
            return;
        };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        note_files(&files, &event, &ctx);
        // contents only: the tree shows names, not what files hold
        if matches!(
            event.kind,
            EventKind::Modify(notify::event::ModifyKind::Data(_))
        ) {
            return;
        }
        if event.need_rescan() || event.paths.iter().any(|p| shows(p)) {
            changed.store(true, Ordering::Release);
            ctx.request_repaint();
        }
    };
    let mut watcher = notify::RecommendedWatcher::new(changes, config).ok()?;
    let mut any = false;
    for root in roots {
        // documents are known by their real path: so should changes be
        let real = std::fs::canonicalize(root).ok().filter(|_| cfg!(unix));
        let root = real.as_deref().unwrap_or(root);
        any |= watcher.watch(root, RecursiveMode::Recursive).is_ok();
    }
    any.then_some(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_changes_hidden() {
        assert!(shows(Path::new("/w/src/a.rs")));
        assert!(!shows(Path::new("/w/.git/index")));
        assert!(!shows(Path::new("/w/.git")));
    }

    #[test]
    fn changed_files_are_noted_once() {
        use notify::event::{CreateKind, DataChange, ModifyKind};
        let watch = FolderWatch::default();
        let ctx = egui::Context::default();
        let note = |kind, path: &str| {
            let event = notify::Event::new(kind).add_path(PathBuf::from(path));
            note_files(&watch.files, &event, &ctx);
        };
        let written = notify::EventKind::Modify(ModifyKind::Data(DataChange::Any));
        note(notify::EventKind::Create(CreateKind::File), "/w/a.rs");
        note(written, "/w/a.rs");
        note(written, "/w/target/debug/x.rs");
        note(written, "/w/node_modules/x.js");
        assert_eq!(watch.take_files(), [(PathBuf::from("/w/a.rs"), true)]);
        assert!(watch.take_files().is_empty());
    }

    #[test]
    fn listing_order() {
        let dir = std::env::temp_dir().join(format!("nex_watch_order_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Zed")).unwrap();
        std::fs::write(dir.join("a.txt"), "").unwrap();
        std::fs::write(dir.join("B.txt"), "").unwrap();
        std::fs::write(dir.join(".hidden"), "").unwrap();
        let names: Vec<_> = read_dir(&dir)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["Zed", "a.txt", "B.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sees_outside_changes() {
        let dir = std::env::temp_dir().join(format!("nex_watch_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let mut watch = FolderWatch::default();
        watch.sync(&ctx, std::slice::from_ref(&dir));
        // wait for the watcher's thread
        let start = std::time::Instant::now();
        while !watch.watching() && start.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            watch.sync(&ctx, std::slice::from_ref(&dir));
        }
        assert!(watch.watching());
        assert!(watch.list(&ctx, &dir).unwrap().is_empty());
        std::fs::write(dir.join("new.txt"), "").unwrap();
        let start = std::time::Instant::now();
        while !watch.sync(&ctx, std::slice::from_ref(&dir)) && start.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let names: Vec<_> = watch
            .list(&ctx, &dir)
            .unwrap()
            .iter()
            .map(|e| e.name.clone())
            .collect();
        assert_eq!(names, ["new.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
