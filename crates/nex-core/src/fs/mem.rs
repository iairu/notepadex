//! The web app's mirror of the folders and files the user opened.
//!
//! The mirror knows nothing of browsers: what has to happen outside is
//! queued as [`Op`]s, and the page's answers come back through the `took_`,
//! [`MemFs::listed`], [`MemFs::written`] and [`MemFs::failed`] calls. A
//! change shows in the mirror at once; one that fails outside makes the
//! folder be read again.

use super::{Item, Meta, SKIPPED};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A listing or a file's size and time older than this (seconds) is asked
/// for again when it is used.
const STALE: f64 = 4.0;
/// A file's content is good for this long after it was read.
const FRESH: f64 = 3.0;
/// The most files being read at a time.
const MAX_FETCHES: usize = 48;
/// The contents kept (bytes); those read already go first.
const MAX_KEPT: usize = 48 * 1024 * 1024;
/// Sub-folders are listed on their own up to this many folders: a home
/// folder opened by mistake stays usable.
const MAX_FOLDERS: usize = 20_000;

/// Something the page has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// List a folder; the number comes back with [`MemFs::listed`].
    List(PathBuf, u64),
    /// Read a file.
    Read(PathBuf),
    /// A file's size and time.
    Stat(PathBuf),
    Write(PathBuf, Vec<u8>),
    /// Make an empty file, if there is none of that name.
    Create(PathBuf),
    MakeDir(PathBuf),
    /// Delete a file, or a folder and everything in it.
    Remove(PathBuf),
    Rename(PathBuf, PathBuf),
    Copy(PathBuf, PathBuf),
}

/// A folder, or a single file, that the user handed to the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub path: PathBuf,
    pub folder: bool,
    /// The browser can write into it.
    pub writable: bool,
    /// The user allowed access on this visit.
    pub ready: bool,
}

#[derive(Debug, Default)]
struct Dir {
    /// Name -> whether it is a folder.
    entries: BTreeMap<String, bool>,
    listed: bool,
    asked: bool,
    at: f64,
    /// Grows with every change made here: a listing begun before one is
    /// out of date.
    version: u64,
}

#[derive(Debug, Default)]
struct File {
    /// Size and time (ms since 1970).
    stat: Option<(u64, f64)>,
    stat_at: f64,
    stat_asked: bool,
    body: Option<Vec<u8>>,
    body_at: f64,
    unread: bool,
    /// Kept, however old, until it is let go (see [`MemFs::hold`]).
    held: bool,
    fetching: bool,
    /// Why the last read failed (at `body_at`).
    error: Option<(io::ErrorKind, String)>,
    /// Writes under way.
    writes: u32,
}

#[derive(Debug, Default)]
pub struct MemFs {
    mounts: Vec<Mount>,
    dirs: HashMap<PathBuf, Dir>,
    files: HashMap<PathBuf, File>,
    ops: Vec<Op>,
    now: f64,
    fetches: usize,
    /// Folders being listed that never were before.
    first_listings: usize,
    versions: u64,
    /// Grows when something changed outside.
    changes: u64,
}

fn no_access(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "the browser has not allowed access to \"{}\" on this visit",
            path.display()
        ),
    )
}

fn read_only() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "this browser can only read folders, not change them",
    )
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Read as soon as its folder is listed and kept: these settings are
/// looked up without waiting.
fn is_pinned(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n == crate::editorconfig::FILE_NAME)
}

impl MemFs {
    // ----- mounts -------------------------------------------------------------

    pub fn mounts(&self) -> &[Mount] {
        &self.mounts
    }

    /// Adds a folder or file, or changes what is known of it. A folder
    /// that is ready is listed right away.
    pub fn mount(&mut self, m: Mount) {
        let was_ready = self.mounts.iter().any(|o| o.path == m.path && o.ready);
        self.mounts.retain(|o| o.path != m.path);
        if m.folder {
            self.dirs.entry(m.path.clone()).or_default();
            if m.ready && !was_ready {
                self.ask_list(&m.path);
            }
        }
        self.mounts.push(m);
    }

    pub fn unmount(&mut self, path: &Path) {
        self.mounts.retain(|m| m.path != path);
        self.forget(path);
    }

    /// The folder or file handed to the page that `path` is in.
    pub fn mount_of(&self, path: &Path) -> Option<&Mount> {
        self.mounts
            .iter()
            .filter(|m| {
                if m.folder {
                    path.starts_with(&m.path)
                } else {
                    path == m.path
                }
            })
            .max_by_key(|m| m.path.components().count())
    }

    fn open_mount(&self, path: &Path, write: bool) -> io::Result<()> {
        let m = self
            .mount_of(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if !m.ready {
            Err(no_access(&m.path))
        } else if write && !m.writable {
            Err(read_only())
        } else {
            Ok(())
        }
    }

    // ----- what the page does -------------------------------------------------

    /// Once a frame: the time, in seconds.
    pub fn tick(&mut self, now: f64) {
        self.now = now;
    }

    /// What the page has to do, in order.
    pub fn take_ops(&mut self) -> Vec<Op> {
        std::mem::take(&mut self.ops)
    }

    pub fn queued(&self) -> usize {
        self.ops.len()
    }

    /// Whether folders are being listed for the first time.
    pub fn scanning(&self) -> bool {
        self.first_listings > 0
    }

    /// Whether changes are on their way to the disk.
    pub fn writing(&self) -> bool {
        self.files.values().any(|f| f.writes > 0)
    }

    /// Whether what is known of `path` is about to change by our own doing,
    /// or nothing is known yet: not the time to compare it.
    pub fn unsettled(&self, path: &Path) -> bool {
        match self.mount_of(path) {
            Some(m) if m.ready => self
                .files
                .get(path)
                .map_or(self.exists(path), |f| f.writes > 0 || f.stat.is_none()),
            _ => true,
        }
    }

    /// The page listed `dir`: its names, and whether each is a folder.
    pub fn listed(&mut self, dir: &Path, version: u64, names: Vec<(String, bool)>) {
        let Some(d) = self.dirs.get_mut(dir) else {
            return;
        };
        d.asked = false;
        if !d.listed {
            self.first_listings = self.first_listings.saturating_sub(1);
        }
        if d.version != version {
            // changed here since: look again
            if !d.listed {
                self.first_listings += 1;
            }
            d.asked = true;
            let v = d.version;
            self.ops.push(Op::List(dir.to_path_buf(), v));
            return;
        }
        d.listed = true;
        d.at = self.now;
        let new: BTreeMap<String, bool> = names.into_iter().collect();
        let old = std::mem::replace(&mut d.entries, new.clone());
        self.changes += u64::from(old != new);
        for (name, was_dir) in &old {
            if new.get(name) != Some(was_dir) {
                self.forget(&dir.join(name));
            }
        }
        for (name, is_dir) in &new {
            let path = dir.join(name);
            if *is_dir {
                let known = self.dirs.contains_key(&path);
                self.dirs.entry(path.clone()).or_default();
                if !known
                    && !name.starts_with('.')
                    && !SKIPPED.contains(&name.as_str())
                    && self.dirs.len() < MAX_FOLDERS
                {
                    self.ask_list(&path);
                }
            } else if is_pinned(&path) && !self.files.contains_key(&path) {
                self.ask_read(&path);
            }
        }
    }

    /// The page read a file. Its size and time come with it.
    pub fn took_body(&mut self, path: &Path, bytes: Vec<u8>, modified: f64) {
        self.fetched(path);
        let now = self.now;
        let f = self.files.entry(path.to_path_buf()).or_default();
        // a newer version was written here in the meantime
        if f.writes > 0 {
            return;
        }
        let stat = Some((bytes.len() as u64, modified));
        self.changes += u64::from(f.stat.is_some() && f.stat != stat);
        f.stat = stat;
        f.stat_at = now;
        f.body = Some(bytes);
        f.body_at = now;
        f.unread = true;
        f.error = None;
        self.trim(path);
    }

    /// A file's size and time.
    pub fn took_stat(&mut self, path: &Path, len: u64, modified: f64) {
        let now = self.now;
        let f = self.files.entry(path.to_path_buf()).or_default();
        f.stat_asked = false;
        f.stat_at = now;
        if f.writes > 0 {
            return;
        }
        let new = Some((len, modified));
        if f.stat != new {
            self.changes += u64::from(f.stat.is_some());
            f.stat = new;
            if !is_pinned(path) {
                f.body = None;
            } else if f.body.is_some() {
                self.ask_read(path);
            }
        }
    }

    /// A write reached the disk.
    pub fn written(&mut self, path: &Path, len: u64, modified: f64) {
        let now = self.now;
        let f = self.files.entry(path.to_path_buf()).or_default();
        f.writes = f.writes.saturating_sub(1);
        if f.writes == 0 {
            f.stat = Some((len, modified));
            f.stat_at = now;
        }
        self.changes += 1;
    }

    /// Something the page tried failed. `gone`: there is no such file.
    pub fn failed(&mut self, op: &Op, gone: bool, why: &str) {
        let kind = if gone {
            io::ErrorKind::NotFound
        } else {
            io::ErrorKind::Other
        };
        match op {
            Op::List(dir, _) => {
                if let Some(d) = self.dirs.get_mut(dir) {
                    if !d.listed {
                        self.first_listings = self.first_listings.saturating_sub(1);
                    }
                    d.listed = true;
                    d.asked = false;
                    d.at = self.now;
                }
                if gone && !self.is_mount(dir) {
                    self.drop_entry(dir);
                }
            }
            Op::Read(path) => {
                self.fetched(path);
                let now = self.now;
                let f = self.files.entry(path.clone()).or_default();
                f.body_at = now;
                f.error = Some((kind, why.to_string()));
                if gone {
                    self.unlist(path);
                }
            }
            Op::Stat(path) => {
                if let Some(f) = self.files.get_mut(path) {
                    f.stat_asked = false;
                    f.stat_at = self.now;
                    if gone && f.writes == 0 {
                        self.drop_entry(path);
                    }
                }
            }
            Op::Write(path, _) | Op::Create(path) => {
                if let Some(f) = self.files.get_mut(path) {
                    f.writes = f.writes.saturating_sub(1);
                    f.body = None;
                    f.stat_at = f64::NEG_INFINITY;
                }
                self.relist_parent(path);
            }
            Op::MakeDir(path) | Op::Remove(path) => self.relist_parent(path),
            Op::Rename(from, to) | Op::Copy(from, to) => {
                self.relist_parent(from);
                self.relist_parent(to);
            }
        }
    }

    // ----- the file system ----------------------------------------------------

    pub fn exists(&self, path: &Path) -> bool {
        self.kind(path).is_some()
    }

    pub fn is_dir(&self, path: &Path) -> bool {
        self.kind(path) == Some(true)
    }

    /// Whether `path` is a folder; none when there is no such thing.
    fn kind(&self, path: &Path) -> Option<bool> {
        if let Some(m) = self.mounts.iter().find(|m| m.path == path) {
            return Some(m.folder);
        }
        self.mount_of(path)?;
        let name = path.file_name()?.to_string_lossy();
        self.dirs
            .get(path.parent()?)?
            .entries
            .get(name.as_ref())
            .copied()
    }

    pub fn list(&mut self, dir: &Path) -> io::Result<Vec<Item>> {
        self.open_mount(dir, false)?;
        if !self.is_dir(dir) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let items = self.known(dir);
        let d = self.dirs.entry(dir.to_path_buf()).or_default();
        if !d.asked && (!d.listed || self.now - d.at > STALE) {
            self.ask_list(dir);
        }
        Ok(items)
    }

    /// The names in `dir` as far as they are known; asks for nothing.
    pub fn known(&self, dir: &Path) -> Vec<Item> {
        let entries = self.dirs.get(dir).map(|d| &d.entries);
        entries
            .into_iter()
            .flatten()
            .map(|(name, is_dir)| Item {
                name: name.clone(),
                path: dir.join(name),
                dir: *is_dir,
                link: false,
                special: false,
                hidden: super::dot_name(name),
            })
            .collect()
    }

    /// A number that grows when files changed, came or went.
    pub fn changes(&self) -> u64 {
        self.changes + self.versions
    }

    /// Size and time (ms since 1970) of a file, if they are known; asks for
    /// them again when they are old.
    pub fn stamp(&mut self, path: &Path) -> Option<(u64, f64)> {
        let known = self.files.get(path)?.stat;
        if known.is_some() {
            let _ = self.metadata(path);
        }
        known
    }

    /// The names in `dir` are up to date enough to go by.
    pub fn is_listed(&self, dir: &Path) -> bool {
        self.dirs.get(dir).is_some_and(|d| d.listed)
    }

    /// Lists `dir` again now, and with `deep` what is under it.
    pub fn refresh(&mut self, dir: &Path, deep: bool) {
        let again: Vec<PathBuf> = self
            .dirs
            .iter()
            .filter(|(p, d)| !d.asked && (*p == dir || (deep && d.listed && p.starts_with(dir))))
            .map(|(p, _)| p.clone())
            .collect();
        for p in again {
            if self.open_mount(&p, false).is_ok() {
                self.ask_list(&p);
            }
        }
    }

    pub fn metadata(&mut self, path: &Path) -> io::Result<Meta> {
        self.open_mount(path, false)?;
        let dir = self
            .kind(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if dir {
            return Ok(Meta {
                len: 0,
                modified: None,
                dir,
            });
        }
        let now = self.now;
        let f = self.files.entry(path.to_path_buf()).or_default();
        if !f.stat_asked && f.writes == 0 && (f.stat.is_none() || now - f.stat_at > STALE) {
            f.stat_asked = true;
            self.ops.push(Op::Stat(path.to_path_buf()));
        }
        let (len, modified) = f
            .stat
            .ok_or_else(|| io::Error::from(io::ErrorKind::WouldBlock))?;
        Ok(Meta {
            len,
            modified: Some(
                SystemTime::UNIX_EPOCH + Duration::from_millis(modified.max(0.0) as u64),
            ),
            dir,
        })
    }

    pub fn read(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        self.open_mount(path, false)?;
        let now = self.now;
        if let Some(f) = self.files.get_mut(path) {
            if let Some((kind, why)) = &f.error {
                if now - f.body_at < FRESH {
                    return Err(io::Error::new(*kind, why.clone()));
                }
                f.error = None;
            }
            if let Some(body) = &f.body {
                let fresh = f.unread || f.held || f.writes > 0 || now - f.body_at < FRESH;
                if fresh || is_pinned(path) {
                    if std::mem::take(&mut f.unread) {
                        f.body_at = now;
                    }
                    let body = body.clone();
                    if !fresh {
                        self.ask_read(path);
                    }
                    return Ok(body);
                }
            }
        }
        match self.kind(path) {
            Some(false) => {
                self.ask_read(path);
                Err(io::ErrorKind::WouldBlock.into())
            }
            Some(true) => Err(io::Error::other("it is a folder")),
            // (its folder may not have been listed yet)
            None if path.parent().is_some_and(|d| {
                self.is_dir(d) && !self.is_listed(d) || self.first_listings > 0
            }) =>
            {
                Err(io::ErrorKind::WouldBlock.into())
            }
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }

    pub fn write(&mut self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.show_written(path, bytes)?;
        self.ops.push(Op::Write(path.to_path_buf(), bytes.to_vec()));
        Ok(())
    }

    /// Makes an empty file; fails when there is one.
    pub fn create_new(&mut self, path: &Path) -> io::Result<()> {
        if self.exists(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.show_written(path, b"")?;
        self.ops.push(Op::Create(path.to_path_buf()));
        Ok(())
    }

    fn show_written(&mut self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.open_mount(path, true)?;
        if self.kind(path) == Some(true) {
            return Err(io::Error::other("it is a folder"));
        }
        if !self.is_mount(path) {
            let parent = path.parent().unwrap_or(path);
            if !self.is_dir(parent) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "its folder does not exist",
                ));
            }
            self.enlist(path, false);
        }
        self.keep(path, bytes);
        let f = self.files.entry(path.to_path_buf()).or_default();
        f.writes += 1;
        Ok(())
    }

    /// Keeps the content of `path` while something works on several files,
    /// or lets it go again.
    pub fn hold(&mut self, path: &Path, on: bool) {
        if let Some(f) = self.files.get_mut(path) {
            f.held = on;
        }
    }

    /// Takes `bytes` as the content of `path` without writing them: a
    /// folder that can only be read keeps what was saved from it.
    pub fn keep(&mut self, path: &Path, bytes: &[u8]) {
        let now = self.now;
        let f = self.files.entry(path.to_path_buf()).or_default();
        f.body = Some(bytes.to_vec());
        f.body_at = now;
        f.unread = false;
        f.error = None;
        let modified = f.stat.map_or(0.0, |s| s.1);
        f.stat = Some((bytes.len() as u64, modified));
    }

    pub fn create_dir_all(&mut self, path: &Path) -> io::Result<()> {
        if self.is_dir(path) {
            return Ok(());
        }
        self.open_mount(path, true)?;
        if self.exists(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if let Some(parent) = path.parent() {
            self.create_dir_all(parent)?;
        }
        self.enlist(path, true);
        let d = self.dirs.entry(path.to_path_buf()).or_default();
        d.listed = true;
        d.at = self.now;
        self.ops.push(Op::MakeDir(path.to_path_buf()));
        Ok(())
    }

    pub fn remove(&mut self, path: &Path) -> io::Result<()> {
        self.may_replace(path)?;
        self.drop_entry(path);
        self.ops.push(Op::Remove(path.to_path_buf()));
        Ok(())
    }

    pub fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        self.may_replace(from)?;
        self.transfer(from, to, true)?;
        self.ops
            .push(Op::Rename(from.to_path_buf(), to.to_path_buf()));
        Ok(())
    }

    pub fn copy(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        self.open_mount(from, false)?;
        self.transfer(from, to, false)?;
        self.ops
            .push(Op::Copy(from.to_path_buf(), to.to_path_buf()));
        Ok(())
    }

    // ----- inside ---------------------------------------------------------------

    fn is_mount(&self, path: &Path) -> bool {
        self.mounts.iter().any(|m| m.path == path)
    }

    /// Whether `path` can be moved or deleted: there, writable and not one
    /// of the folders opened.
    fn may_replace(&self, path: &Path) -> io::Result<()> {
        self.open_mount(path, true)?;
        if self.is_mount(path) {
            return Err(io::Error::other(
                "a folder opened in the web app cannot be moved or deleted itself",
            ));
        }
        if !self.exists(path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(())
    }

    /// Shows what is at `from` at `to`, as a move or a copy will leave it.
    fn transfer(&mut self, from: &Path, to: &Path, moved: bool) -> io::Result<()> {
        self.open_mount(to, true)?;
        let dir = self
            .kind(from)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if !to.parent().is_some_and(|p| self.is_dir(p)) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the folder it goes to does not exist",
            ));
        }
        let place = |p: &Path| {
            p.strip_prefix(from).ok().map(|rest| {
                if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                }
            })
        };
        let dirs: Vec<(PathBuf, BTreeMap<String, bool>, bool)> = self
            .dirs
            .iter()
            .filter_map(|(p, d)| Some((place(p)?, d.entries.clone(), d.listed)))
            .collect();
        let bodies: Vec<(PathBuf, Vec<u8>)> = self
            .files
            .iter()
            .filter(|(p, f)| f.writes > 0 || is_pinned(p))
            .filter_map(|(p, f)| Some((place(p)?, f.body.clone()?)))
            .collect();
        if moved {
            self.drop_entry(from);
        }
        self.enlist(to, dir);
        for (path, entries, listed) in dirs {
            self.versions += 1;
            let version = self.versions;
            let d = self.dirs.entry(path).or_default();
            d.entries = entries;
            d.listed = listed;
            d.version = version;
            d.at = self.now;
        }
        for (path, body) in bodies {
            self.keep(&path, &body);
        }
        Ok(())
    }

    /// Puts `path` in its folder's listing.
    fn enlist(&mut self, path: &Path, dir: bool) {
        self.versions += 1;
        let version = self.versions;
        if let Some(d) = path.parent().and_then(|p| self.dirs.get_mut(p)) {
            if d.entries.insert(name_of(path), dir) != Some(dir) {
                d.version = version;
            }
        }
    }

    fn unlist(&mut self, path: &Path) {
        self.versions += 1;
        let version = self.versions;
        if let Some(d) = path.parent().and_then(|p| self.dirs.get_mut(p)) {
            if d.entries.remove(&name_of(path)).is_some() {
                d.version = version;
            }
        }
    }

    fn drop_entry(&mut self, path: &Path) {
        self.unlist(path);
        self.forget(path);
    }

    /// Forgets what is known at and under `path`.
    fn forget(&mut self, path: &Path) {
        let first = &mut self.first_listings;
        self.dirs.retain(|p, d| {
            let keep = !p.starts_with(path);
            if !keep && d.asked && !d.listed {
                *first = first.saturating_sub(1);
            }
            keep
        });
        let fetches = &mut self.fetches;
        self.files.retain(|p, f| {
            let keep = !p.starts_with(path);
            if !keep && f.fetching {
                *fetches = fetches.saturating_sub(1);
            }
            keep
        });
    }

    fn relist_parent(&mut self, path: &Path) {
        if let Some(p) = path.parent().map(Path::to_path_buf) {
            self.refresh(&p, false);
        }
    }

    fn ask_list(&mut self, dir: &Path) {
        let Some(d) = self.dirs.get_mut(dir) else {
            return;
        };
        if d.asked {
            return;
        }
        d.asked = true;
        if !d.listed {
            self.first_listings += 1;
        }
        self.ops.push(Op::List(dir.to_path_buf(), d.version));
    }

    fn ask_read(&mut self, path: &Path) {
        // (settings files are few, and nobody asks for them again)
        if self.fetches >= MAX_FETCHES && !is_pinned(path) {
            return;
        }
        let f = self.files.entry(path.to_path_buf()).or_default();
        if !f.fetching {
            f.fetching = true;
            self.fetches += 1;
            self.ops.push(Op::Read(path.to_path_buf()));
        }
    }

    fn fetched(&mut self, path: &Path) {
        if let Some(f) = self.files.get_mut(path) {
            if std::mem::take(&mut f.fetching) {
                self.fetches = self.fetches.saturating_sub(1);
            }
        }
    }

    /// Drops contents that were read, oldest first, when too much is kept.
    fn trim(&mut self, latest: &Path) {
        let size = |f: &File| f.body.as_ref().map_or(0, Vec::len);
        let mut kept: usize = self.files.values().map(size).sum();
        if kept <= MAX_KEPT {
            return;
        }
        let mut old: Vec<(f64, PathBuf)> = self
            .files
            .iter()
            .filter(|(p, f)| {
                f.body.is_some()
                    && !f.unread
                    && !f.held
                    && f.writes == 0
                    && !is_pinned(p)
                    && *p != latest
            })
            .map(|(p, f)| (f.body_at, p.clone()))
            .collect();
        old.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, p) in old {
            if kept <= MAX_KEPT {
                break;
            }
            if let Some(f) = self.files.get_mut(&p) {
                kept -= size(f);
                f.body = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(ready: bool, writable: bool) -> MemFs {
        let mut fs = MemFs::default();
        fs.mount(Mount {
            path: "/w".into(),
            folder: true,
            writable,
            ready,
        });
        fs
    }

    /// Answers the listings asked for from `tree`: folder -> names (a
    /// folder's with a `/`).
    fn answer(fs: &mut MemFs, tree: &[(&str, &[&str])]) -> Vec<Op> {
        let mut rest = Vec::new();
        loop {
            let ops = fs.take_ops();
            if ops.is_empty() {
                return rest;
            }
            for op in ops {
                match op {
                    Op::List(dir, v) => {
                        let names = tree
                            .iter()
                            .find(|(d, _)| Path::new(d) == dir)
                            .map_or(&[][..], |(_, n)| n);
                        let names = names
                            .iter()
                            .map(|n| (n.trim_end_matches('/').to_string(), n.ends_with('/')))
                            .collect();
                        fs.listed(&dir, v, names);
                    }
                    op => rest.push(op),
                }
            }
        }
    }

    const TREE: &[(&str, &[&str])] = &[
        ("/w", &["a.md", "sub/", "node_modules/"]),
        ("/w/sub", &["b.md"]),
        ("/w/node_modules", &["x.js"]),
    ];

    #[test]
    fn lists_folders_but_not_dependencies() {
        let mut fs = folder(true, true);
        assert!(fs.scanning());
        answer(&mut fs, TREE);
        assert!(!fs.scanning());
        assert!(fs.exists(Path::new("/w/sub/b.md")));
        assert!(fs.is_dir(Path::new("/w/node_modules")));
        assert!(!fs.exists(Path::new("/w/node_modules/x.js")));
        // unfolded, it is read
        assert!(fs.list(Path::new("/w/node_modules")).unwrap().is_empty());
        answer(&mut fs, TREE);
        assert_eq!(fs.list(Path::new("/w/node_modules")).unwrap().len(), 1);
    }

    #[test]
    fn reads_in_two_steps() {
        let mut fs = folder(true, true);
        answer(&mut fs, TREE);
        let a = Path::new("/w/a.md");
        assert!(super::super::is_pending(&fs.read(a).unwrap_err()));
        // asked for once
        let _ = fs.read(a);
        assert_eq!(fs.take_ops(), [Op::Read(a.into())]);
        fs.took_body(a, b"hello".to_vec(), 1000.0);
        fs.tick(100.0); // a slow frame: still there for the first reader
        assert_eq!(fs.read(a).unwrap(), b"hello");
        assert_eq!(fs.metadata(a).unwrap().len, 5);
        // later it is read again
        fs.tick(100.0 + FRESH + 1.0);
        assert!(fs.read(a).is_err());
        // a file that is gone
        fs.took_body(a, b"x".to_vec(), 1000.0);
        let _ = fs.read(a);
        fs.failed(&Op::Read(a.into()), true, "gone");
        assert_eq!(fs.read(a).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(fs.read(a).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(!fs.exists(a));
        assert_eq!(
            fs.read(Path::new("/w/none")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn writes_show_at_once() {
        let mut fs = folder(true, true);
        answer(&mut fs, TREE);
        let n = Path::new("/w/new/c.md");
        assert!(fs.write(n, b"c").is_err());
        fs.create_dir_all(Path::new("/w/new")).unwrap();
        fs.write(n, b"c").unwrap();
        assert!(fs.writing() && fs.unsettled(n));
        assert_eq!(fs.read(n).unwrap(), b"c");
        assert_eq!(
            fs.take_ops(),
            [
                Op::MakeDir("/w/new".into()),
                Op::Write(n.into(), b"c".to_vec())
            ]
        );
        // an old read does not undo it
        fs.took_body(n, b"old".to_vec(), 1.0);
        assert_eq!(fs.read(n).unwrap(), b"c");
        fs.written(n, 1, 5000.0);
        assert!(!fs.writing() && !fs.unsettled(n));
        assert_eq!(
            fs.metadata(n).unwrap().modified,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(5))
        );
    }

    #[test]
    fn a_listing_from_before_a_change_is_not_taken() {
        let mut fs = folder(true, true);
        answer(&mut fs, TREE);
        fs.tick(10.0);
        fs.list(Path::new("/w")).unwrap();
        let ops = fs.take_ops();
        let [Op::List(dir, v)] = ops.as_slice() else {
            panic!("{ops:?}")
        };
        fs.write(Path::new("/w/z.md"), b"").unwrap();
        fs.listed(dir, *v, vec![("a.md".into(), false)]);
        assert!(fs.exists(Path::new("/w/z.md")));
        // and is asked for again
        assert!(fs.take_ops().iter().any(|o| matches!(o, Op::List(..))));
    }

    #[test]
    fn renames_and_deletes() {
        let mut fs = folder(true, true);
        answer(&mut fs, TREE);
        fs.rename(Path::new("/w/sub"), Path::new("/w/two")).unwrap();
        assert!(fs.exists(Path::new("/w/two/b.md")));
        assert!(!fs.exists(Path::new("/w/sub")) && !fs.exists(Path::new("/w/sub/b.md")));
        fs.copy(Path::new("/w/two"), Path::new("/w/three")).unwrap();
        assert!(fs.exists(Path::new("/w/three/b.md")) && fs.exists(Path::new("/w/two/b.md")));
        fs.remove(Path::new("/w/two")).unwrap();
        assert!(!fs.exists(Path::new("/w/two/b.md")));
        assert_eq!(fs.take_ops().len(), 3);
        // the folder opened stays
        assert!(fs.remove(Path::new("/w")).is_err());
    }

    #[test]
    fn access_is_needed() {
        let mut fs = folder(false, true);
        assert!(fs.take_ops().is_empty());
        let e = fs.list(Path::new("/w")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert!(fs.mount_of(Path::new("/other/a")).is_none());
        let mut fs = folder(true, false);
        answer(&mut fs, TREE);
        assert!(fs.write(Path::new("/w/a.md"), b"").is_err());
        assert!(fs.remove(Path::new("/w/a.md")).is_err());
        fs.keep(Path::new("/w/a.md"), b"kept");
        assert_eq!(fs.read(Path::new("/w/a.md")).unwrap(), b"kept");
    }

    #[test]
    fn single_files() {
        let mut fs = MemFs::default();
        fs.mount(Mount {
            path: "a.txt".into(),
            folder: false,
            writable: true,
            ready: true,
        });
        let a = Path::new("a.txt");
        assert!(fs.exists(a) && !fs.is_dir(a));
        fs.write(a, b"x").unwrap();
        assert_eq!(fs.take_ops().len(), 1);
        assert!(!fs.exists(Path::new("b.txt")));
    }

    #[test]
    fn a_deleted_file_is_noticed() {
        let mut fs = folder(true, true);
        answer(&mut fs, TREE);
        let a = Path::new("/w/a.md");
        let _ = fs.metadata(a);
        fs.took_stat(a, 3, 1.0);
        assert!(!fs.unsettled(a));
        fs.failed(&Op::Stat(a.into()), true, "");
        assert!(!fs.exists(a) && !fs.unsettled(a));
        assert!(fs.metadata(a).is_err());
    }
}
