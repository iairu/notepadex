//! Beyond Notepad++: Folder as Workspace follows the disk. The folders of
//! the workspace are watched (inotify, FSEvents, ReadDirectoryChangesW),
//! so a file made, renamed or deleted by another program shows up in the
//! tree at once; Notepad++'s panel shows it only when the folder is folded
//! and unfolded again.
//!
//! The tree reads each expanded folder from a cache that a change on disk
//! empties. Where the folders cannot be watched (the web app, or too many
//! files for inotify) the cache is read again every two seconds instead.
//!
//! A folder of a server is watched there (nex_core::ssh::watch); its
//! listings come over SFTP (crate::remote).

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
    /// By a dot in front of its name or the attribute of Windows.
    pub hidden: bool,
    pub name: String,
    pub path: PathBuf,
}

type Changes = Arc<std::sync::Mutex<HashMap<PathBuf, bool>>>;

/// By folder: the generation it was asked in, and the answer once it is there.
#[cfg(not(target_arch = "wasm32"))]
type Late = Arc<std::sync::Mutex<HashMap<PathBuf, (u64, Option<std::io::Result<Vec<Entry>>>)>>>;

/// The most changed files kept for the language servers.
#[cfg(not(target_arch = "wasm32"))]
const MAX_CHANGED: usize = 10_000;

/// The watcher of the workspace folders and the listings it keeps fresh.
#[derive(Default)]
pub struct FolderWatch {
    /// The roots being watched (or being set up to be).
    roots: Vec<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    watched: Vec<crate::disk_watch::Subscription>,
    /// Set by the watcher's thread when something under a root changed.
    changed: Arc<AtomicBool>,
    /// The files that changed, and whether each is new, for the language
    /// servers.
    files: Changes,
    /// The listings read, by folder, with the time each was read.
    listings: HashMap<PathBuf, (f64, Vec<Entry>)>,
    /// Goes up when the listings are forgotten.
    generation: u64,
    /// The listings of a drive that took its time, and the folders it has
    /// not listed yet.
    #[cfg(not(target_arch = "wasm32"))]
    late: Late,
    /// The folders of servers (crate::remote), listed over SFTP.
    pub remote: crate::remote::Listings,
    /// The watches of the folders on servers, each with its folders.
    #[cfg(not(target_arch = "wasm32"))]
    servers: Vec<(Vec<PathBuf>, nex_core::ssh::Watch)>,
    /// What those found and the listings have not been told yet.
    #[cfg(not(target_arch = "wasm32"))]
    news: Arc<std::sync::Mutex<Vec<nex_core::ssh::News>>>,
    /// How often they found something.
    #[cfg(not(target_arch = "wasm32"))]
    reports: Arc<std::sync::atomic::AtomicU64>,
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
        let watching = !self.watched.is_empty()
            && (self.watched.iter()).all(|w| w.state() == crate::disk_watch::State::On);
        #[cfg(target_arch = "wasm32")]
        let watching = false;
        watching
    }

    /// For a folder that is watched on its server right now: how often a
    /// change was found on servers so far.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn reports_on_server(&self, dir: &Path) -> Option<u64> {
        let watched = |(roots, watch): &(Vec<PathBuf>, nex_core::ssh::Watch)| {
            watch.live() && roots.iter().any(|r| dir.starts_with(r))
        };
        let live = self.servers.iter().any(watched);
        live.then(|| self.reports.load(Ordering::Acquire))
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
            self.generation += 1;
            nex_core::ssh::set_roots(
                roots
                    .iter()
                    .filter(|r| nex_core::ssh::locate(r).is_some())
                    .cloned()
                    .collect(),
            );
            self.start(ctx);
        }
        let changed = self.changed.swap(false, Ordering::AcqRel);
        if changed {
            self.stale();
        }
        changed
    }

    /// The folders are read again. Until then the listings stay as they are:
    /// a drive may not answer.
    fn stale(&mut self) {
        self.generation += 1;
        for (at, _) in self.listings.values_mut() {
            *at = f64::NEG_INFINITY;
        }
    }

    /// Every folder is read again for the tree.
    pub fn invalidate(&mut self) {
        self.stale();
        #[cfg(target_arch = "wasm32")]
        for root in &self.roots {
            nex_core::fs::with(|f| f.refresh(root, true));
        }
        self.remote.invalidate();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(&mut self, ctx: &egui::Context) {
        self.watched.clear();
        self.watch_servers(ctx);
        for root in &self.roots {
            // a remote folder's stand-in is not where its files change
            if nex_core::ssh::locate(root).is_some() {
                continue;
            }
            let (changed, files) = (self.changed.clone(), self.files.clone());
            let ctx = ctx.clone();
            // documents are known by their real path: so should changes be
            let on_event = move |event: &notify::Event| note(event, &changed, &files, &ctx);
            self.watched
                .push(crate::disk_watch::subscribe_real(root, on_event));
        }
    }

    /// Watches the roots that are on servers.
    #[cfg(not(target_arch = "wasm32"))]
    fn watch_servers(&mut self, ctx: &egui::Context) {
        use nex_core::ssh;
        self.servers.clear();
        let mut servers: HashMap<ssh::Server, (Vec<PathBuf>, Vec<String>)> = HashMap::new();
        for root in &self.roots {
            if let Some((server, path)) = ssh::locate(root) {
                let (roots, paths) = servers.entry(server).or_default();
                roots.push(root.clone());
                paths.push(path);
            }
        }
        for (server, (roots, paths)) in servers {
            let (files, changed) = (self.files.clone(), self.changed.clone());
            let (news, reports) = (self.news.clone(), self.reports.clone());
            let (ctx, of) = (ctx.clone(), server.clone());
            let tell = move |found: Vec<ssh::News>| {
                if let Ok(mut files) = files.lock() {
                    for n in &found {
                        if let ssh::News::File(path, new) = n {
                            note_file(&mut files, ssh::local_of(&of, path), *new);
                        }
                    }
                }
                if let Ok(mut news) = news.lock() {
                    let here = |path: &str| ssh::local_of(&of, path).to_string_lossy().into_owned();
                    news.extend(found.into_iter().filter_map(|n| match n {
                        ssh::News::File(..) => None,
                        ssh::News::Folder(path) => Some(ssh::News::Folder(here(&path))),
                        ssh::News::Everything => Some(n),
                    }));
                }
                reports.fetch_add(1, Ordering::AcqRel);
                changed.store(true, Ordering::Release);
                ctx.request_repaint();
            };
            self.servers.push((roots, ssh::watch(&server, paths, tell)));
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn start(&mut self, _ctx: &egui::Context) {}

    /// The sub-folders and files of `dir`, read again when the disk
    /// changed (or, unwatched, every two seconds).
    pub fn list(&mut self, ctx: &egui::Context, dir: &Path) -> std::io::Result<&[Entry]> {
        if let Some((server, path)) = nex_core::ssh::locate(dir) {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let news = match self.news.lock() {
                    Ok(mut news) => std::mem::take(&mut *news),
                    Err(_) => Vec::new(),
                };
                for n in news {
                    match n {
                        nex_core::ssh::News::Folder(dir) => self.remote.stale(Path::new(&dir)),
                        _ => self.remote.invalidate(),
                    }
                }
                self.remote.watched = self.reports_on_server(dir).is_some();
            }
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
            match self.read(dir) {
                Some(Ok(entries)) => {
                    self.listings.insert(dir.to_path_buf(), (now, entries));
                }
                Some(Err(e)) => {
                    self.listings.remove(dir);
                    return Err(e);
                }
                // (the drive does not answer now)
                None if self.listings.contains_key(dir) => {}
                None => return Err(std::io::ErrorKind::WouldBlock.into()),
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(keep.max(POLL)));
        Ok(&self.listings[dir].1)
    }
}

impl FolderWatch {
    #[cfg(target_arch = "wasm32")]
    fn read(&mut self, dir: &Path) -> Option<std::io::Result<Vec<Entry>>> {
        Some(read_dir(dir))
    }

    /// The entries of `dir`; None while its drive does not answer. What it
    /// answers later is there for the next call.
    #[cfg(not(target_arch = "wasm32"))]
    fn read(&mut self, dir: &Path) -> Option<std::io::Result<Vec<Entry>>> {
        let lock = |late: &Late| late.lock().unwrap_or_else(|e| e.into_inner()).remove(dir);
        match lock(&self.late) {
            Some((asked, Some(answer))) if asked == self.generation => return Some(answer),
            // (asked for before something changed: once more)
            Some((_, Some(_))) | None => {}
            Some(waits) => {
                let mut late = self.late.lock().unwrap_or_else(|e| e.into_inner());
                late.insert(dir.to_path_buf(), waits);
                return None;
            }
        }
        let (folder, name) = (dir.to_path_buf(), dir.to_path_buf());
        let (late, generation) = (self.late.clone(), self.generation);
        let put = move |answer| {
            let mut late = late.lock().unwrap_or_else(|e| e.into_inner());
            late.insert(name, (generation, answer));
        };
        let waits = put.clone();
        waits(None);
        let answer = crate::drives::elsewhere(
            dir,
            crate::drives::PATIENCE,
            move || read_dir(&folder),
            move |answer| {
                put(Some(answer));
                true
            },
        );
        if answer.is_some() {
            lock(&self.late);
        }
        answer
    }
}

/// The entries of `dir`: sub-folders first, then files, each by name
/// (the tree leaves out the hidden ones, unless they are to be shown).
pub fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = nex_core::fs::list(dir)?
        .into_iter()
        .map(|e| Entry {
            dir: e.dir,
            link: e.link,
            hidden: e.hidden,
            name: e.name,
            path: e.path,
        })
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

/// Notes a file for the language servers, but not what builds and package
/// managers write by the thousand; whether it did.
#[cfg(not(target_arch = "wasm32"))]
fn note_file(files: &mut HashMap<PathBuf, bool>, path: PathBuf, new: bool) -> bool {
    let written = path.components().any(|c| {
        let c = c.as_os_str();
        c == ".git" || c == "target" || c == "node_modules"
    });
    let kept = !written && files.len() < MAX_CHANGED;
    if kept {
        *files.entry(path).or_default() |= new;
    }
    kept
}

#[cfg(not(target_arch = "wasm32"))]
fn note_files(files: &Changes, event: &notify::Event, ctx: &egui::Context) {
    let Ok(mut files) = files.lock() else { return };
    for p in &event.paths {
        if note_file(&mut files, p.clone(), event.kind.is_create()) {
            // several changes at once are told together
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

/// Takes in a change on disk, on the watcher's thread.
#[cfg(not(target_arch = "wasm32"))]
fn note(event: &notify::Event, changed: &AtomicBool, files: &Changes, ctx: &egui::Context) {
    use notify::event::{EventKind, ModifyKind};
    note_files(files, event, ctx);
    // contents only: the tree shows names, not what files hold
    if matches!(event.kind, EventKind::Modify(ModifyKind::Data(_))) {
        return;
    }
    // a repository made or deleted: its `.git` is a row among the hidden files
    let made = event.kind.is_create() || event.kind.is_remove();
    let repository = |p: &Path| made && p.ends_with(".git");
    if event.need_rescan() || event.paths.iter().any(|p| shows(p) || repository(p)) {
        changed.store(true, Ordering::Release);
        ctx.request_repaint();
    }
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
        let (hidden, plain): (Vec<_>, Vec<_>) =
            (read_dir(&dir).unwrap().into_iter()).partition(|e| e.hidden);
        let names = |v: Vec<Entry>| v.into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names(plain), ["Zed", "a.txt", "B.txt"]);
        assert_eq!(names(hidden), [".hidden"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The attribute hides a file without a dot in front of its name.
    #[cfg(windows)]
    #[test]
    fn the_attribute_of_windows_hides() {
        let dir = std::env::temp_dir().join(format!("nex_watch_attribute_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["plain.txt", "secret.txt"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let set = std::process::Command::new("attrib")
            .arg("+h")
            .arg(dir.join("secret.txt"))
            .status();
        assert!(set.unwrap().success());
        let hidden: Vec<_> = (read_dir(&dir).unwrap().into_iter())
            .map(|e| (e.name, e.hidden))
            .collect();
        assert_eq!(
            hidden,
            [("plain.txt".into(), false), ("secret.txt".into(), true)]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_repository_shows() {
        use notify::event::{CreateKind, EventKind, MetadataKind, ModifyKind};
        let watch = FolderWatch::default();
        let ctx = egui::Context::default();
        let told = |kind, path: &str| {
            let event = notify::Event::new(kind).add_path(PathBuf::from(path));
            note(&event, &watch.changed, &watch.files, &ctx);
            watch.changed.swap(false, Ordering::AcqRel)
        };
        let made = EventKind::Create(CreateKind::Folder);
        let touched = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any));
        assert!(told(made, "/w/.git"));
        assert!(!told(touched, "/w/.git"));
        assert!(!told(made, "/w/.git/objects"));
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
        // (that it watches now counts as a change)
        std::thread::sleep(std::time::Duration::from_millis(100));
        watch.sync(&ctx, std::slice::from_ref(&dir));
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

    /// A folder on a server is watched there: against a local sshd
    /// (`NOTEPADEX_SFTP_TEST=user@host:port`).
    #[test]
    fn sees_changes_on_a_server() {
        use nex_core::ssh;
        let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
            return;
        };
        let server = ssh::Server::parse(&target).unwrap();
        // the same cache as crate::remote's test, which runs beside it
        let cache = std::env::temp_dir().join(format!("nex-remote-cache-{}", std::process::id()));
        std::env::set_var("NOTEPADEX_SFTP_CACHE", &cache);
        let dir = ssh::run(&server, "mktemp -d").unwrap().trim().to_string();
        ssh::run(
            &server,
            &format!("mkdir {dir}/src && echo 1 > {dir}/old.txt"),
        )
        .unwrap();
        let root = ssh::local_of(&server, &dir);
        let ctx = egui::Context::default();
        let mut watch = FolderWatch::default();
        let names = |watch: &mut FolderWatch, wanted: &[&str]| {
            let start = std::time::Instant::now();
            loop {
                watch.sync(&ctx, std::slice::from_ref(&root));
                let entries = watch.list(&ctx, &root).unwrap();
                let names: Vec<_> = entries.iter().map(|e| e.name.clone()).collect();
                if names == wanted {
                    return;
                }
                assert!(start.elapsed().as_secs() < 20, "{names:?}");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        };
        names(&mut watch, &["src", "old.txt"]);
        while watch.reports_on_server(&root.join("src")).is_none() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(watch.reports_on_server(Path::new("/elsewhere")), None);
        watch.take_files();
        std::thread::sleep(std::time::Duration::from_millis(500));
        // the frames' time stands still here: only the watch can tell
        ssh::run(
            &server,
            &format!("cd {dir} && echo 2 > old.txt && : > new.txt"),
        )
        .unwrap();
        names(&mut watch, &["src", "new.txt", "old.txt"]);
        let files: HashMap<_, _> = watch.take_files().into_iter().collect();
        assert!(files[&root.join("new.txt")]);
        assert!(files.contains_key(&root.join("old.txt")));
        assert!(watch.reports_on_server(&root) >= Some(1));
        let _ = ssh::run(&server, &format!("rm -rf {dir}"));
    }
}
