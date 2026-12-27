//! Synced folders on the desktop: their files, the engine's notes about
//! them and the versions it keeps, in the configuration folder:
//!
//! * `sync-folders/<folder id>.json`: the engine's notes.
//! * `sync-folders/lock`: locked by the program that syncs the folders.
//! * `sync-versions/<folder id>/log.jsonl`: one line for each version, the
//!   newest last; `objects/<SHA-256>`: their content, once each.

use super::native::write_file;
use crate::files::{EmbeddedHost, FolderHost, LocalFile, Place, Scan, Stamp, Version};
use crate::CHANGED;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// A folder with more files than this is not synced.
const MAX_FILES: usize = 50_000;
/// Versions are kept this long, and this many of a file. The latest one of
/// a file that is still there stays as long as its folder is synced.
const KEEP_MS: u64 = 30 * 24 * 3600 * 1000;
const KEEP_VERSIONS: usize = 50;

/// The insides of version control belong to one device, and some systems
/// leave files of their own everywhere.
const SKIPPED_FOLDERS: [&str; 5] = [".git", ".hg", ".svn", ".jj", "node_modules"];
const SKIPPED_FILES: [&str; 3] = [".ds_store", "thumbs.db", "desktop.ini"];
/// What this writes before it takes the place of a file.
const TEMPORARY: &str = ".nex-sync-";

pub struct DiskFolders {
    config: PathBuf,
    lock: Mutex<Option<File>>,
    /// The last version of each file, by folder.
    last: Mutex<BTreeMap<String, BTreeMap<String, Option<String>>>>,
}

#[derive(Serialize, Deserialize)]
struct Line {
    path: String,
    at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    arrived: bool,
}

fn error(e: std::io::Error) -> String {
    e.to_string()
}

fn stamp_of(meta: &fs::Metadata) -> Stamp {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    Stamp {
        size: meta.len(),
        modified_ns: modified.map_or(0, |d| d.as_nanos() as u64),
    }
}

/// The path with `/` between its parts; `None` when it is not Unicode.
fn relative(path: &Path, root: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.strip_prefix(root).ok()?.components() {
        match part {
            Component::Normal(p) => parts.push(p.to_str()?),
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// A file of a synced folder. Its path comes from the cloud: it must not
/// lead out of the folder, not through a link either.
fn inside(root: &str, path: &str) -> Result<PathBuf, String> {
    if let Some(why) = crate::bad_name(path) {
        return Err(why.into());
    }
    let mut at = PathBuf::from(root);
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        if parts.peek().is_some() && fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink()) {
            return Err("a link leads there".into());
        }
    }
    Ok(at)
}

/// The state of a plain file; nothing else is read or replaced.
fn look(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m)),
        Ok(_) => Err("there is something else of that name".into()),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(error(e)),
    }
}

/// Ids and names of contents come from files: only what looks like one
/// names a file.
fn plain(id: &str) -> Result<&str, String> {
    let ok = (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric());
    ok.then_some(id).ok_or_else(|| "not an id".into())
}

impl DiskFolders {
    /// `config` is the configuration folder.
    pub fn new(config: PathBuf) -> DiskFolders {
        DiskFolders {
            config,
            lock: Mutex::new(None),
            last: Mutex::default(),
        }
    }

    fn index(&self, folder: &str) -> Option<PathBuf> {
        let name = format!("{}.json", plain(folder).ok()?);
        Some(self.config.join("sync-folders").join(name))
    }

    fn store(&self, folder: &str) -> Result<PathBuf, String> {
        Ok(self.config.join("sync-versions").join(plain(folder)?))
    }

    fn lines(&self, folder: &str) -> Vec<Line> {
        let Ok(store) = self.store(folder) else {
            return Vec::new();
        };
        // (A line cut short by a crash is left out.)
        fs::read_to_string(store.join("log.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// The versions kept of the files of a folder, oldest first.
    pub fn versions(&self, folder: &str) -> Vec<Version> {
        self.lines(folder)
            .into_iter()
            .map(|l| Version {
                path: l.path,
                at_ms: l.at,
                content: l.content,
                size: l.size,
                arrived: l.arrived,
            })
            .collect()
    }

    /// The file with the content of a version.
    pub fn object(&self, folder: &str, content: &str) -> Option<PathBuf> {
        let objects = self.store(folder).ok()?.join("objects");
        Some(objects.join(plain(content).ok()?))
    }

    /// Lets go of the versions that are too old or too many.
    fn prune(&self, folder: &str, now: u64) {
        let Ok(store) = self.store(folder) else {
            return;
        };
        let lines = self.lines(folder);
        let synced = self.index(folder).is_some_and(|i| i.is_file());
        let mut newer: BTreeMap<&str, usize> = BTreeMap::new();
        let mut keep: Vec<&Line> = Vec::new();
        for line in lines.iter().rev() {
            let n = newer.entry(&line.path).or_default();
            // (Stopped, or removed on another device: all of them end.)
            let old = line.at + KEEP_MS < now;
            let current = synced && *n == 0 && line.content.is_some();
            if current || (!old && *n < KEEP_VERSIONS) {
                keep.push(line);
            }
            *n += 1;
        }
        if keep.len() < lines.len() {
            keep.reverse();
            let text: String = keep
                .iter()
                .filter_map(|l| serde_json::to_string(l).ok())
                .map(|l| l + "\n")
                .collect();
            write_file(&store.join("log.jsonl"), text.as_bytes());
        }
        let used: BTreeSet<&str> = keep.iter().filter_map(|l| l.content.as_deref()).collect();
        for entry in fs::read_dir(store.join("objects"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            if !name.to_str().is_some_and(|n| used.contains(n)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

impl FolderHost for DiskFolders {
    fn acquire(&self) -> bool {
        let Ok(mut lock) = self.lock.lock() else {
            return false;
        };
        if lock.is_some() {
            return true;
        }
        let dir = self.config.join("sync-folders");
        let file = fs::create_dir_all(&dir).and_then(|()| {
            File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join("lock"))
        });
        let Some(file) = file.ok().filter(|f| f.try_lock().is_ok()) else {
            return false;
        };
        *lock = Some(file);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let stores = fs::read_dir(self.config.join("sync-versions"));
        for store in stores.into_iter().flatten().flatten() {
            if let Some(folder) = store.file_name().to_str() {
                self.prune(folder, now);
            }
        }
        true
    }

    fn scan(&self, root: &str) -> Result<Scan, String> {
        let dir = Path::new(root);
        match fs::metadata(dir) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(format!("{root} is not a folder")),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(format!("The folder {root} is not there"));
            }
            Err(e) => return Err(format!("{root}: {e}")),
        }
        fs::read_dir(dir).map_err(|e| format!("{root}: {e}"))?;
        let walk = ignore::WalkBuilder::new(dir)
            .hidden(false)
            // Only the .gitignore files of the folder itself: those the
            // other devices have too.
            .parents(false)
            .git_global(false)
            .git_exclude(false)
            .ignore(false)
            .require_git(false)
            .follow_links(false)
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                let is_dir = e.file_type().is_some_and(|t| t.is_dir());
                e.depth() == 0
                    || if is_dir {
                        !SKIPPED_FOLDERS.contains(&&*name)
                    } else {
                        !name.starts_with(TEMPORARY)
                            && !name.starts_with("~$")
                            && !SKIPPED_FILES.contains(&name.to_lowercase().as_str())
                    }
            })
            .build();
        let mut scan = Scan::default();
        let unknown = |scan: &mut Scan, path: Option<&Path>| {
            let path = path.and_then(|p| relative(p, dir)).unwrap_or_default();
            scan.unreadable.push(path);
        };
        for entry in walk {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    unknown(&mut scan, path_of(&e));
                    continue;
                }
            };
            // A .gitignore with a line that means nothing: the rest of it
            // counts.
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Some(path) = relative(entry.path(), dir) else {
                // Not Unicode: it has no name in the cloud.
                continue;
            };
            match entry.metadata() {
                Ok(m) => scan.files.push(LocalFile {
                    path,
                    stamp: stamp_of(&m),
                }),
                Err(_) => unknown(&mut scan, Some(entry.path())),
            }
            if scan.files.len() > MAX_FILES {
                return Err(format!("It has more than {MAX_FILES} files"));
            }
        }
        scan.files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(scan)
    }

    fn exists(&self, root: &str, path: &str) -> bool {
        // A path that cannot be looked at is not free either.
        inside(root, path).map_or(true, |p| fs::symlink_metadata(p).is_ok())
    }

    fn read(&self, root: &str, path: &str) -> Result<(Stamp, Vec<u8>), String> {
        let path = inside(root, path)?;
        let Some(before) = look(&path)? else {
            return Err(CHANGED.into());
        };
        let bytes = fs::read(&path).map_err(error)?;
        let stamp = stamp_of(&before);
        let after = look(&path)?.map(|m| stamp_of(&m));
        if after != Some(stamp) || bytes.len() as u64 != stamp.size {
            return Err(CHANGED.into());
        }
        Ok((stamp, bytes))
    }

    fn write(
        &self,
        root: &str,
        path: &str,
        bytes: &[u8],
        over: Option<Stamp>,
    ) -> Result<Stamp, String> {
        let path = inside(root, path)?;
        let dir = path.parent().ok_or("it has no folder")?;
        // (Not the synced folder itself: it may be on a drive that is
        // gone.)
        if !Path::new(root).is_dir() {
            return Err(format!("The folder {root} is not there"));
        }
        fs::create_dir_all(dir).map_err(error)?;
        let name = format!("{TEMPORARY}{}", super::Host::new_id());
        let temporary = dir.join(name);
        let result = (|| {
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(error)?;
            file.write_all(bytes).map_err(error)?;
            file.sync_all().map_err(error)?;
            drop(file);
            let there = look(&path)?;
            if there.as_ref().map(stamp_of) != over {
                return Err(CHANGED.into());
            }
            if let Some(there) = there {
                if there.permissions().readonly() {
                    return Err("it is read-only".into());
                }
                let _ = fs::set_permissions(&temporary, there.permissions());
            }
            nex_core::safe_write::rename(&temporary, &path).map_err(error)?;
            look(&path)?.map(|m| stamp_of(&m)).ok_or(CHANGED.into())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn remove(&self, root: &str, path: &str, stamp: Stamp) -> Result<(), String> {
        let path = inside(root, path)?;
        if look(&path)?.map(|m| stamp_of(&m)) != Some(stamp) {
            return Err(CHANGED.into());
        }
        fs::remove_file(&path).map_err(error)?;
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != Path::new(root)) {
            // Fails when something is left in it.
            if fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
        Ok(())
    }

    fn load_index(&self, folder: &str) -> Option<String> {
        fs::read_to_string(self.index(folder)?).ok()
    }

    fn save_index(&self, folder: &str, text: &str) {
        if let Some(path) = self.index(folder) {
            write_file(&path, text.as_bytes());
        }
    }

    fn drop_index(&self, folder: Option<&str>) {
        if let Some(folder) = folder {
            if let Some(path) = self.index(folder) {
                let _ = fs::remove_file(path);
            }
            return;
        }
        let all = fs::read_dir(self.config.join("sync-folders"));
        for entry in all.into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "json") {
                let _ = fs::remove_file(path);
            }
        }
    }

    fn keep(
        &self,
        folder: &str,
        path: &str,
        bytes: Option<&[u8]>,
        at_ms: u64,
        arrived: bool,
    ) -> Result<Option<String>, String> {
        let store = self.store(folder)?;
        let content = bytes.map(|b| {
            let digest = Sha256::digest(b);
            digest
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        });
        let mut last = self.last.lock().map_err(|e| e.to_string())?;
        let last = last.entry(folder.to_owned()).or_insert_with(|| {
            self.lines(folder)
                .into_iter()
                .map(|l| (l.path, l.content))
                .collect()
        });
        if last.get(path) == Some(&content) {
            return Ok(content);
        }
        let objects = store.join("objects");
        fs::create_dir_all(&objects).map_err(error)?;
        if let (Some(content), Some(bytes)) = (&content, bytes) {
            let object = objects.join(content);
            if !object.is_file() {
                write_file(&object, bytes);
            }
            if fs::metadata(&object).map_or(0, |m| m.len()) != bytes.len() as u64 {
                return Err("the version that is there could not be kept".into());
            }
        }
        let line = Line {
            path: path.to_owned(),
            at: at_ms,
            content: content.clone(),
            size: bytes.map_or(0, |b| b.len() as u64),
            arrived,
        };
        // In front of the line too: the one before may have been cut
        // short.
        let text = format!("\n{}\n", serde_json::to_string(&line).unwrap_or_default());
        File::options()
            .create(true)
            .append(true)
            .open(store.join("log.jsonl"))
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(error)?;
        last.insert(path.to_owned(), content.clone());
        Ok(content)
    }

    fn kept(&self, folder: &str, content: &str) -> Option<Vec<u8>> {
        fs::read(self.object(folder, content)?).ok()
    }
}

/// Where the embedded files of documents without a file here are kept, by the
/// document's id, and beside each such folder the engine's notes.
pub(super) const EMBEDDED: &str = "sync-embedded";

impl DiskFolders {
    /// The folder of the embedded files of a document that has no file here.
    pub fn kept_folder(&self, doc: &str) -> Option<PathBuf> {
        Some(self.config.join(EMBEDDED).join(plain(doc).ok()?))
    }

    fn root(&self, place: Place) -> Result<String, String> {
        let root = match place {
            Place::Beside(folder) => return Ok(folder.to_owned()),
            Place::Kept(doc) => self.kept_folder(doc).ok_or("not an id")?,
        };
        let root = root.into_os_string().into_string();
        root.map_err(|_| "the settings folder has a name that is not Unicode".into())
    }
}

impl EmbeddedHost for DiskFolders {
    fn stamp(&self, place: Place, path: &str) -> Result<Option<Stamp>, String> {
        let path = inside(&self.root(place)?, path)?;
        Ok(look(&path)?.map(|m| stamp_of(&m)))
    }

    fn read(&self, place: Place, path: &str) -> Result<(Stamp, Vec<u8>), String> {
        FolderHost::read(self, &self.root(place)?, path)
    }

    fn write(
        &self,
        place: Place,
        path: &str,
        bytes: &[u8],
        over: Option<Stamp>,
    ) -> Result<Stamp, String> {
        let root = self.root(place)?;
        if matches!(place, Place::Kept(_)) {
            let mut new = fs::DirBuilder::new();
            new.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
            new.create(&root).map_err(error)?;
        }
        FolderHost::write(self, &root, path, bytes, over)
    }

    fn load_index(&self, doc: &str) -> Option<String> {
        fs::read_to_string(self.kept_folder(doc)?.with_extension("json")).ok()
    }

    fn save_index(&self, doc: &str, text: &str) {
        let Some(path) = self.kept_folder(doc) else {
            return;
        };
        if fs::create_dir_all(self.config.join(EMBEDDED)).is_ok() {
            write_file(&path.with_extension("json"), text.as_bytes());
        }
    }
}

/// What an error of the walk is about.
fn path_of(e: &ignore::Error) -> Option<&Path> {
    match e {
        ignore::Error::WithPath { path, .. } => Some(path),
        ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
            path_of(err)
        }
        _ => None,
    }
}
