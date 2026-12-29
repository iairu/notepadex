//! Synced folders: whole folders of this device kept the same on every
//! device that has them, whether their files are open or not.
//!
//! In the cloud a folder is `/folders/v1/<folder id>/`: `folder.json` with
//! its name, and its files under `files/`, at the paths they have in the
//! folder. Older versions of NotepadEX ignore it (it is deeper than
//! documents).
//!
//! Each file is compared with the state this device and the cloud last
//! agreed on (the folder's index, which the host keeps between runs):
//!
//! * changed or created on one side: copied to the other;
//! * deleted on one side and unchanged on the other: deleted there too. A
//!   change wins over a deletion;
//! * changed on both sides: merged line by line ([`merge_text`]). When that
//!   is not possible, or the two never agreed (a folder joined with files
//!   already in it), the cloud's version keeps the name and this device's
//!   goes on as a file "name (conflicted copy, device)" beside it.
//!
//! Whatever is replaced or deleted here is kept as a version first
//! ([`FolderHost::keep`]).
//!
//! Safeguards, because deleting is contagious:
//!
//! * a folder that is not there, or cannot be read, deletes nothing;
//! * a folder that is suddenly empty waits for the user's word
//!   ([`FolderState::Emptied`]);
//! * a folder without `folder.json` was removed from the cloud: it is no
//!   longer synced and its files stay ([`Action::FolderGone`]). Removing
//!   deletes `folder.json` first for that reason.

use super::{clean_name, Action, Remote, SyncEngine};
use crate::files::{bad_name, FolderHost, LocalFile, Stamp};
use crate::merge::{merge_text, MAX_MERGE_BYTES};
use crate::platform::{Platform, Progress, Step, SyncError};
use crate::provider::Provider;
use crate::store::{FileMeta, WriteMode};
use serde::{Deserialize, Serialize};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use unicode_normalization::UnicodeNormalization as _;

pub(super) const FOLDER: &str = "folders";
const VERSION: &str = "v1";
const MANIFEST: &str = "folder.json";
const FILES: &str = "files";

/// A round copies files for this long, or this many: the documents that
/// are open must not wait for a large folder.
const ROUND_MS: u64 = 5_000;
const ROUND_FILES: usize = 100;
/// A file that could not be synced is tried again after this long.
const RETRY_MS: u64 = 60_000;
/// Google Drive's listing can lag behind its own answers: a file that was
/// written this recently and is not listed is not taken for deleted.
const SETTLE_MS: u64 = 120_000;
/// Files changed this shortly before they were looked at may change again
/// without a new time.
const RACY_MS: u64 = 2_000;
/// The refusals of the cloud after which a folder rests for a while.
const MAX_REFUSALS: usize = 3;

/// What [`FolderHost`] fails with when a file is not as it was when the
/// folder was scanned: the next round looks again.
pub(crate) const CHANGED: &str = "it is being changed";

/// Said of files that the engine leaves alone (`newest.rs`).
const HELD: &str = "the cloud does not have its newest version";

/// A folder of this device that is synced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalFolder {
    /// The same on every device: 16 hexadecimal digits.
    pub id: String,
    pub name: String,
    /// Where it is on this device.
    pub root: String,
    /// When it was added on this device, in milliseconds since 1970. What
    /// was noted about the folder before that no longer counts.
    #[serde(default)]
    pub since: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FolderState {
    /// Not looked at yet.
    #[default]
    Waiting,
    /// Another window of this device syncs it.
    Elsewhere,
    /// Everything is the same here and in the cloud, but for the
    /// [`problems`](FolderHere::problems).
    UpToDate,
    /// This many files wait for the next round.
    Left(usize),
    /// All of its files, this many, are gone from this device. Nothing
    /// happens until [`SyncEngine::answer_folder`].
    Emptied(usize),
    Failed(String),
}

/// A synced folder on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderHere {
    pub root: String,
    pub state: FolderState,
    /// Files that are not synced, and why.
    pub problems: Vec<(String, String)>,
}

/// A synced folder of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInfo {
    pub id: String,
    pub name: String,
    /// The device that added it.
    pub device: String,
    /// What is in the cloud.
    pub files: usize,
    pub bytes: u64,
    /// `None`: this device does not have it.
    pub here: Option<FolderHere>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct FolderFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    device: String,
}

#[derive(Debug, Default)]
struct RemoteFolder {
    manifest: Option<Remote>,
    /// By [`key`]. The name is the path in the folder.
    files: BTreeMap<String, Remote>,
}

/// The state of a file that this device and the cloud last agreed on.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Agreed {
    path: String,
    rev: String,
    hash: String,
    size: u64,
    modified_ns: u64,
    /// When they agreed.
    at: u64,
    /// The kept version with this content, which a merge starts from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content: Option<String>,
}

impl Agreed {
    fn stamp(&self) -> Stamp {
        Stamp {
            size: self.size,
            modified_ns: self.modified_ns,
        }
    }

    /// The file is surely as it was, without reading it.
    fn untouched(&self, file: &LocalFile) -> bool {
        self.stamp() == file.stamp && self.modified_ns / 1_000_000 + RACY_MS < self.at
    }

    fn is(&self, remote: &Remote) -> bool {
        self.rev == remote.rev || self.hash == remote.hash
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    provider: Provider,
    root: String,
    since: u64,
    /// When the folder was seen in the cloud (or put there) first.
    #[serde(default)]
    created: Option<u64>,
    /// The key the hashes were made with, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    files: BTreeMap<String, Agreed>,
}

#[derive(Debug, Default)]
struct Sync {
    index: Option<Index>,
    /// The index is not as it was saved.
    dirty: bool,
    state: FolderState,
    problems: Vec<(String, String)>,
    /// Files that failed: when to try again, and why.
    failed: BTreeMap<String, (u64, String)>,
    /// The folder rests until then.
    pause_until: u64,
    /// What to do about an emptied folder: delete in the cloud too.
    answer: Option<bool>,
}

#[derive(Debug, Default)]
pub(super) struct Folders {
    local: Vec<LocalFolder>,
    /// This device, for the names of conflicted copies.
    device: String,
    remote: BTreeMap<String, RemoteFolder>,
    /// The content of each `folder.json`, with its revision.
    names: BTreeMap<String, (String, FolderFile)>,
    sync: BTreeMap<String, Sync>,
    removing: BTreeSet<String>,
}

/// Why a file was not synced.
enum Fail {
    Cloud(SyncError),
    Here(String),
}

impl From<SyncError> for Fail {
    fn from(e: SyncError) -> Fail {
        Fail::Cloud(e)
    }
}

impl From<String> for Fail {
    fn from(e: String) -> Fail {
        Fail::Here(e)
    }
}

/// What a round may still do.
struct Round {
    until: u64,
    files: usize,
}

impl Round {
    fn is_over<P: Platform>(&self, platform: &P) -> bool {
        self.files == 0 || platform.now_ms() > self.until
    }
}

/// Paths are compared as the services do: without case, and however the
/// accents are written (macOS takes them apart).
fn key(path: &str) -> String {
    path.nfc().collect::<String>().to_lowercase()
}

fn folder_path(id: &str) -> String {
    format!("/{FOLDER}/{VERSION}/{id}")
}

fn manifest_path(id: &str) -> String {
    format!("{}/{MANIFEST}", folder_path(id))
}

fn file_path(id: &str, path: &str) -> String {
    format!("{}/{FILES}/{path}", folder_path(id))
}

/// True for the first folder of a path that holds synced folders.
pub(super) fn is_folder(name: &str) -> bool {
    name.eq_ignore_ascii_case(FOLDER)
}

/// Worth keeping at every change: a text that a merge can start from.
fn mergeable(bytes: &[u8]) -> bool {
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    bytes.len() <= MAX_MERGE_BYTES && (utf16 || !bytes.iter().take(8192).any(|b| *b == 0))
}

/// "a/plan.md" becomes "a/plan (conflicted copy, device).md".
pub(super) fn copy_name(path: &str, device: &str, n: usize) -> String {
    let (folder, name) = match path.rsplit_once('/') {
        Some((folder, name)) => (format!("{folder}/"), name),
        None => (String::new(), path),
    };
    let device = clean_name(device);
    let n = if n > 1 {
        format!(" {n}")
    } else {
        String::new()
    };
    let mark = format!("(conflicted copy, {device}{n})");
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{folder}{stem} {mark}.{ext}"),
        _ => format!("{folder}{name} {mark}"),
    }
}

impl Folders {
    pub fn clear_listing(&mut self) {
        self.remote.clear();
    }

    pub fn forget_cloud(&mut self) {
        self.remote.clear();
        self.names.clear();
        self.removing.clear();
        self.sync.clear();
    }

    /// Forgets the cloud, but not what the user asked for: the account
    /// stays the same.
    pub fn forget_listing(&mut self) {
        let removing = std::mem::take(&mut self.removing);
        self.forget_cloud();
        self.removing = removing;
    }

    /// Files that wait for the next round.
    pub fn left(&self) -> usize {
        self.sync
            .values()
            .map(|s| match s.state {
                FolderState::Left(n) => n,
                _ => 0,
            })
            .sum()
    }

    /// Takes in a file of the listing; false when it is of something else.
    pub fn listed(&mut self, meta: &FileMeta) -> bool {
        let mut parts = meta.path_display.trim_start_matches('/').splitn(5, '/');
        if !parts.next().is_some_and(is_folder) {
            return false;
        }
        let (Some(version), Some(id), Some(what)) = (parts.next(), parts.next(), parts.next())
        else {
            return true;
        };
        if !version.eq_ignore_ascii_case(VERSION) || id.is_empty() {
            return true;
        }
        let remote = |name: &str| Remote {
            name: name.to_owned(),
            path: meta.path_display.clone(),
            path_lower: String::new(),
            rev: meta.rev.clone(),
            hash: meta.content_hash.clone(),
            size: meta.size,
        };
        let folder = self.remote.entry(id.to_lowercase()).or_default();
        match parts.next() {
            None if what.eq_ignore_ascii_case(MANIFEST) => folder.manifest = Some(remote(what)),
            Some(path) if what.eq_ignore_ascii_case(FILES) => {
                folder.files.insert(key(path), remote(path));
            }
            _ => {}
        }
        true
    }

    /// Applies a deletion of the listing, of a file or a whole folder;
    /// false when it concerns something else.
    pub fn deleted(&mut self, path: &str) -> bool {
        let path = key(path);
        let mut parts = path.trim_start_matches('/').splitn(5, '/');
        if !parts.next().is_some_and(is_folder) {
            return false;
        }
        let version = parts.next();
        if version.is_some_and(|v| v != VERSION) {
            return true;
        }
        let Some(id) = parts.next() else {
            self.remote.clear();
            return true;
        };
        let Some(what) = parts.next() else {
            self.remote.remove(id);
            return true;
        };
        let Some(folder) = self.remote.get_mut(id) else {
            return true;
        };
        match parts.next() {
            None if what == MANIFEST => folder.manifest = None,
            None if what == FILES => folder.files.clear(),
            Some(file) if what == FILES && folder.files.remove(file).is_none() => {
                let inside = format!("{file}/");
                folder.files.retain(|k, _| !k.starts_with(&inside));
            }
            _ => {}
        }
        true
    }
}

impl SyncEngine {
    /// The folders of this device to sync from now on, all of them. One
    /// whose id the cloud does not have is put there; the files of one it
    /// has come down. `device` names this device in conflicted copies.
    pub fn set_folders(&mut self, folders: Vec<LocalFolder>, device: &str) {
        let before = std::mem::take(&mut self.folders.local);
        self.folders
            .sync
            .retain(|id, _| folders.iter().any(|f| f.id == *id && before.contains(f)));
        self.folders.local = folders;
        self.folders.device = device.to_owned();
    }

    /// Deletes a synced folder from the cloud at the next round. The
    /// devices that have it keep their files and stop syncing them.
    pub fn remove_folder(&mut self, id: &str) {
        self.folders.removing.insert(id.to_lowercase());
        self.folders.local.retain(|f| f.id != id);
    }

    /// What to do about a folder whose files are all gone from this device
    /// ([`FolderState::Emptied`]): delete them in the cloud and on the
    /// other devices too, or bring them back.
    pub fn answer_folder(&mut self, id: &str, delete: bool) {
        if let Some(sync) = self.folders.sync.get_mut(id) {
            if matches!(sync.state, FolderState::Emptied(_)) {
                sync.answer = Some(delete);
            }
        }
    }

    /// The synced folders of the account, and those of this device, by
    /// name.
    pub fn folders(&self) -> Vec<FolderInfo> {
        let f = &self.folders;
        let here = |id: &str| {
            let local = f.local.iter().find(|l| l.id == id)?;
            let sync = f.sync.get(id);
            Some(FolderHere {
                root: local.root.clone(),
                state: sync.map(|s| s.state.clone()).unwrap_or_default(),
                problems: sync.map(|s| s.problems.clone()).unwrap_or_default(),
            })
        };
        let mut out: Vec<FolderInfo> = f
            .names
            .iter()
            .filter(|(id, _)| !f.removing.contains(*id))
            .filter_map(|(id, (_, file))| {
                let remote = f.remote.get(id).filter(|r| r.manifest.is_some())?;
                Some(FolderInfo {
                    id: id.clone(),
                    name: file.name.clone(),
                    device: file.device.clone(),
                    files: remote.files.len(),
                    bytes: remote.files.values().map(|r| r.size).sum(),
                    here: here(id),
                })
            })
            .collect();
        for local in &f.local {
            if !out.iter().any(|i| i.id == local.id) {
                out.push(FolderInfo {
                    id: local.id.clone(),
                    name: local.name.clone(),
                    device: f.device.clone(),
                    files: 0,
                    bytes: 0,
                    here: here(&local.id),
                });
            }
        }
        out.sort_by_key(|i| (i.name.to_lowercase(), i.id.clone()));
        out
    }

    /// The one file of the synced folders that has this name and content.
    pub(super) fn folder_file<P: Platform>(
        &self,
        platform: &P,
        name: &str,
        hash: &str,
    ) -> Option<String> {
        let host = platform.folders()?;
        let mut found = None;
        for folder in &self.folders.local {
            let loaded;
            let index = match self.folders.sync.get(&folder.id).map(|s| &s.index) {
                Some(Some(index)) => index,
                _ => {
                    loaded = self.load_index(host, folder);
                    &loaded
                }
            };
            if index.key.as_deref() != self.store.key_id() {
                continue;
            }
            for file in index.files.values().filter(|f| f.hash == hash) {
                let its = file.path.rsplit('/').next().unwrap_or_default();
                if clean_name(its) != name {
                    continue;
                }
                if found.is_some() {
                    return None;
                }
                let mut path = std::path::PathBuf::from(&folder.root);
                path.extend(file.path.split('/'));
                found = Some(path.to_string_lossy().into_owned());
            }
        }
        found
    }

    /// What was noted about a folder, if it is about this folder, here,
    /// since it was added, with this service.
    fn load_index(&self, host: &dyn FolderHost, folder: &LocalFolder) -> Index {
        host.load_index(&folder.id)
            .and_then(|text| serde_json::from_str::<Index>(&text).ok())
            .filter(|i| {
                i.provider == self.provider() && i.root == folder.root && i.since == folder.since
            })
            .unwrap_or_else(|| Index {
                provider: self.provider(),
                root: folder.root.clone(),
                since: folder.since,
                ..Index::default()
            })
    }

    /// Has this device's state of a file sent, in place of the old one in
    /// the cloud: its version or, if it has none, that it is deleted. False
    /// when this device never had the file and the cloud has none.
    pub(super) fn keep_folder_file<P: Platform>(
        &mut self,
        platform: &P,
        id: &str,
        k: &str,
    ) -> bool {
        let remote = self.folders.remote.get(id);
        let remote = remote.and_then(|r| r.files.get(k)).cloned();
        let Some(sync) = self.folders.sync.get_mut(id) else {
            return false;
        };
        let Some(index) = &mut sync.index else {
            return false;
        };
        let known = index.files.remove(k);
        // Without a file there, one that is here is as good as new.
        let done = known.is_some() || remote.is_some();
        if let Some(remote) = remote {
            // As if they agreed on the old one, and it was changed or
            // deleted here since.
            let agreed = Agreed {
                path: known.map_or_else(|| remote.name.clone(), |a| a.path),
                rev: remote.rev,
                hash: remote.hash,
                size: 0,
                modified_ns: 0,
                at: platform.now_ms(),
                content: None,
            };
            index.files.insert(k.to_owned(), agreed);
        }
        sync.dirty |= done;
        done
    }

    pub(super) fn has_folder_file(&self, id: &str, k: &str) -> bool {
        let index = self.folders.sync.get(id).and_then(|s| s.index.as_ref());
        index.is_some_and(|i| i.files.contains_key(k))
    }

    pub(super) fn folder_name(&self, id: &str) -> String {
        let local = self.folders.local.iter().find(|f| f.id == id);
        local.map_or_else(|| id.to_owned(), |f| f.name.clone())
    }

    /// The folders this window syncs.
    pub(super) fn folders_at_work<P: Platform>(&self, platform: &P) -> BTreeSet<String> {
        match platform.folders() {
            Some(host) if !self.folders.local.is_empty() && host.acquire() => {
                let ids = self.folders.local.iter().map(|f| f.id.to_lowercase());
                ids.collect()
            }
            _ => BTreeSet::new(),
        }
    }

    /// Encryption was turned on or off since the index was written: finds
    /// the hashes of the same contents as they are now. A file that is not
    /// in the cloud, or whose agreed content is not known, is forgotten: it
    /// is compared from scratch, which deletes nothing. True when the index
    /// changed.
    fn carry_index(
        &self,
        host: &dyn FolderHost,
        folder: &LocalFolder,
        index: &mut Index,
        now: u64,
    ) -> bool {
        if index.key.as_deref() == self.store.key_id() {
            return false;
        }
        let was_plain = index.key.is_none();
        index.key = self.store.key_id().map(str::to_owned);
        let remote = self.folders.remote.get(&folder.id);
        for (k, mut agreed) in std::mem::take(&mut index.files) {
            if !remote.is_some_and(|r| r.files.contains_key(&k)) {
                continue;
            }
            let is_it = |b: &Vec<u8>| !was_plain || self.content_hash(b) == agreed.hash;
            let kept = agreed.content.as_ref();
            let kept = kept.and_then(|c| host.kept(&folder.id, c)).filter(is_it);
            let bytes = kept.or_else(|| {
                if !was_plain {
                    return None;
                }
                let (_, bytes) = host.read(&folder.root, &agreed.path).ok()?;
                Some(bytes).filter(is_it)
            });
            let Some(bytes) = bytes else { continue };
            agreed.hash = self.cloud_hash(&bytes);
            agreed.rev = String::new();
            if agreed.modified_ns / 1_000_000 + RACY_MS >= agreed.at {
                // It may have changed since without a new time.
                (agreed.size, agreed.modified_ns) = (0, 0);
            }
            agreed.at = now;
            index.files.insert(k, agreed);
        }
        true
    }

    /// Brings the synced folders to the same state here and in the cloud,
    /// or closer to it: a round is short, and what is left waits for the
    /// next one.
    pub(super) async fn sync_folders<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        actions: &mut Vec<Action>,
    ) -> Result<(), SyncError> {
        for id in self.folders.removing.clone() {
            if self.folders.remote.contains_key(&id) {
                // Without it the files that follow are no longer those of
                // a synced folder, on any device.
                self.store
                    .delete(platform, token, &manifest_path(&id))
                    .await?;
                self.store
                    .delete(platform, token, &folder_path(&id))
                    .await?;
                self.folders.remote.remove(&id);
            }
            self.folders.removing.remove(&id);
        }

        let changed: Vec<(String, Remote)> = self
            .folders
            .remote
            .iter()
            .filter_map(|(id, r)| Some((id.clone(), r.manifest.clone()?)))
            .filter(|(id, m)| {
                self.folders
                    .names
                    .get(id)
                    .is_none_or(|(rev, _)| *rev != m.rev)
            })
            .collect();
        for (id, manifest) in changed {
            match self.store.download(platform, token, &manifest.path).await {
                Ok((meta, bytes)) => {
                    let file = serde_json::from_slice(&bytes).unwrap_or_default();
                    self.folders.names.insert(id, (meta.rev, file));
                }
                // Removed a moment ago: the next round sees it.
                Err(e) if e.is_local_to_document() => {}
                Err(e) => return Err(e),
            }
        }

        let Some(host) = platform.folders() else {
            return Ok(());
        };
        if self.folders.local.is_empty() {
            return Ok(());
        }
        if !host.acquire() {
            for folder in &self.folders.local {
                let sync = Sync {
                    state: FolderState::Elsewhere,
                    ..Sync::default()
                };
                self.folders.sync.insert(folder.id.clone(), sync);
            }
            return Ok(());
        }
        let mut round = Round {
            until: platform.now_ms() + ROUND_MS,
            files: ROUND_FILES,
        };
        for folder in self.folders.local.clone() {
            let mut sync = self.folders.sync.remove(&folder.id).unwrap_or_default();
            let result = self
                .sync_folder(
                    platform, host, token, &folder, &mut sync, &mut round, actions,
                )
                .await;
            if sync.dirty {
                if let Some(index) = &sync.index {
                    let text = serde_json::to_string(index).unwrap_or_default();
                    host.save_index(&folder.id, &text);
                }
                sync.dirty = false;
            }
            self.folders.sync.insert(folder.id.clone(), sync);
            result?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn sync_folder<P: Platform>(
        &mut self,
        platform: &P,
        host: &dyn FolderHost,
        token: &str,
        folder: &LocalFolder,
        sync: &mut Sync,
        round: &mut Round,
        actions: &mut Vec<Action>,
    ) -> Result<(), SyncError> {
        let now = platform.now_ms();
        if now < sync.pause_until {
            return Ok(());
        }
        let id = folder.id.as_str();
        let index = match &mut sync.index {
            Some(index) => index,
            empty => {
                let mut index = self.load_index(host, folder);
                sync.dirty |= self.carry_index(host, folder, &mut index, now);
                empty.insert(index)
            }
        };

        let there = self
            .folders
            .remote
            .get(id)
            .is_some_and(|r| r.manifest.is_some());
        match index.created {
            Some(_) if self.store.newest.holds(&manifest_path(id)) => {
                sync.state = FolderState::Failed(HELD.into());
                return Ok(());
            }
            Some(at) if !there => {
                if self.provider() == Provider::GoogleDrive && now < at + SETTLE_MS {
                    return Ok(());
                }
                host.drop_index(Some(id));
                self.folders.local.retain(|f| f.id != id);
                actions.push(Action::FolderGone {
                    id: id.to_owned(),
                    name: folder.name.clone(),
                });
                return Ok(());
            }
            Some(_) => {}
            None => {
                if !there {
                    let file = FolderFile {
                        version: 1,
                        name: folder.name.clone(),
                        device: self.folders.device.clone(),
                    };
                    let bytes = serde_json::to_vec_pretty(&file).unwrap_or_default();
                    let path = manifest_path(id);
                    let made = self
                        .store
                        .upload(platform, token, &path, WriteMode::Overwrite, &bytes)
                        .await;
                    let meta = match made {
                        Ok(meta) => meta,
                        Err(e) if e.is_local_to_document() => {
                            sync.pause_until = now + RETRY_MS;
                            sync.state = FolderState::Failed(e.message(self.provider()));
                            return Ok(());
                        }
                        Err(e) => return Err(e),
                    };
                    self.folders.listed(&meta);
                    self.folders.names.insert(id.to_owned(), (meta.rev, file));
                }
                index.created = Some(now);
                sync.dirty = true;
            }
        }

        let scan = match host.scan(&folder.root) {
            Ok(scan) => scan,
            Err(e) => {
                sync.state = FolderState::Failed(e);
                return Ok(());
            }
        };
        sync.problems.clear();
        let mut here: BTreeMap<String, LocalFile> = BTreeMap::new();
        // Files and folders whose state is unknown or that stay out.
        let mut blocked: BTreeSet<String> = scan.unreadable.iter().map(|p| key(p)).collect();
        // How the folders are written here.
        let mut folders: BTreeMap<String, String> = BTreeMap::new();
        for p in scan.unreadable {
            sync.problems.push((p, "it cannot be read".into()));
        }
        let limit = format!(
            "it is larger than {} MB, the largest file to sync",
            self.max_doc_bytes / (1024 * 1024)
        );
        for file in scan.files {
            let k = key(&file.path);
            if let Some(why) = bad_name(&file.path) {
                sync.problems.push((file.path, why.into()));
            } else if file.stamp.size > self.max_doc_bytes as u64 {
                sync.problems.push((file.path, limit.clone()));
                blocked.insert(k);
            } else if let Entry::Vacant(place) = here.entry(k) {
                let mut at = 0;
                while let Some(n) = file.path[at..].find('/') {
                    let dir = &file.path[..at + n];
                    folders.entry(key(dir)).or_insert_with(|| dir.to_owned());
                    at += n + 1;
                }
                place.insert(file);
            } else {
                let why = "another file differs from it only in upper and lower case";
                sync.problems.push((file.path, why.into()));
            }
        }

        let in_cloud = |k: &String| {
            let remote = self.folders.remote.get(id);
            remote.is_some_and(|r| r.files.contains_key(k))
        };
        if here.is_empty() && blocked.is_empty() && index.files.keys().any(in_cloud) {
            match sync.answer.take() {
                Some(true) => {}
                Some(false) => {
                    // As if the folder had just been added.
                    index.files.clear();
                    sync.dirty = true;
                }
                None => {
                    sync.state = FolderState::Emptied(index.files.len());
                    return Ok(());
                }
            }
        }

        let keys: BTreeSet<String> = here
            .keys()
            .chain(index.files.keys())
            .chain(
                self.folders
                    .remote
                    .get(id)
                    .iter()
                    .flat_map(|r| r.files.keys()),
            )
            .cloned()
            .collect();
        let is_blocked = |k: &str| {
            blocked.contains("")
                || blocked.contains(k)
                || k.match_indices('/')
                    .any(|(at, _)| blocked.contains(&k[..at]))
        };
        let (mut left, mut refusals, mut worked) = (0, 0, 0);
        for k in keys {
            let file = here.get(&k);
            let agreed = sync.index.as_ref().and_then(|i| i.files.get(&k)).cloned();
            let remote = self
                .folders
                .remote
                .get(id)
                .and_then(|r| r.files.get(&k))
                .cloned();
            let known = agreed.as_ref().zip(remote.as_ref());
            let same_there = known.is_some_and(|(a, r)| a.is(r));
            if same_there && file.is_some_and(|f| agreed.as_ref().is_some_and(|a| a.untouched(f))) {
                continue;
            }
            if file.is_none() && is_blocked(&k) {
                continue;
            }
            if self.store.newest.holds(&file_path(id, &k)) {
                let known = file.map(|f| &f.path).or(remote.as_ref().map(|r| &r.name));
                let known = known.or(agreed.as_ref().map(|a| &a.path));
                sync.problems
                    .push((known.unwrap_or(&k).clone(), HELD.into()));
                continue;
            }
            if let Some(remote) = remote.as_ref().filter(|_| !same_there) {
                let why = match bad_name(&remote.name) {
                    Some(why) => Some(why.to_owned()),
                    None => (remote.size > self.max_doc_bytes as u64).then(|| limit.clone()),
                };
                if let Some(why) = why {
                    sync.problems.push((remote.name.clone(), why));
                    continue;
                }
            }
            let shown = file
                .map(|f| f.path.clone())
                .or_else(|| remote.as_ref().map(|r| r.name.clone()))
                .unwrap_or_default();
            if let Some((until, why)) = sync.failed.get(&k) {
                if now < *until {
                    sync.problems.push((shown, why.clone()));
                    continue;
                }
                sync.failed.remove(&k);
            }
            if round.is_over(platform) {
                left += 1;
                continue;
            }
            let inside = format!("{k}/");
            let now_folder = here
                .range(inside.clone()..)
                .next()
                .is_some_and(|(next, _)| next.starts_with(&inside));
            let mut one = One {
                folder,
                host,
                now,
                key: &k,
                agreed,
                folders: &folders,
                round,
                now_folder,
                left: 0,
            };
            platform.progress(Progress::new(Step::Files, worked, 0));
            worked += 1;
            let result = self
                .sync_file(platform, token, &mut one, file, remote, sync, actions)
                .await;
            left += one.left;
            let why = match result {
                Ok(()) => continue,
                Err(Fail::Here(why)) if why == CHANGED => {
                    left += 1;
                    continue;
                }
                Err(Fail::Here(why)) => why,
                // Another device was faster: the next round sees what it
                // did.
                Err(Fail::Cloud(e))
                    if (e.is_conflict("conflict") && !e.is_conflict("conflict/folder"))
                        || e.is_conflict("not_found") =>
                {
                    continue
                }
                Err(Fail::Cloud(e)) if e.is_local_to_document() => {
                    refusals += 1;
                    e.message(self.provider())
                }
                Err(Fail::Cloud(e)) => {
                    sync.state = FolderState::Left(left + 1);
                    return Err(e);
                }
            };
            sync.failed.insert(k, (now + RETRY_MS, why.clone()));
            sync.problems.push((shown, why.clone()));
            if refusals >= MAX_REFUSALS {
                sync.pause_until = now + RETRY_MS;
                sync.state = FolderState::Failed(why);
                return Ok(());
            }
        }
        sync.state = match left {
            0 => FolderState::UpToDate,
            n => FolderState::Left(n),
        };
        Ok(())
    }

    /// Brings one file to the same state on both sides.
    #[allow(clippy::too_many_arguments)]
    async fn sync_file<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        one: &mut One<'_>,
        file: Option<&LocalFile>,
        remote: Option<Remote>,
        sync: &mut Sync,
        actions: &mut Vec<Action>,
    ) -> Result<(), Fail> {
        let (host, root, id) = (one.host, one.folder.root.as_str(), one.folder.id.as_str());
        let Some(file) = file else {
            let path = one
                .agreed
                .as_ref()
                .map(|a| a.path.clone())
                .or_else(|| remote.as_ref().map(|r| one.local_path(&r.name)))
                .unwrap_or_default();
            // There, and not to be synced: a file that .gitignore names
            // now, a link, an empty folder.
            if !one.now_folder && host.exists(root, &path) {
                return Ok(());
            }
            let deleted_here = one
                .agreed
                .as_ref()
                .is_some_and(|a| remote.as_ref().is_none_or(|r| a.is(r)));
            if deleted_here {
                if let Some(remote) = remote {
                    one.round.files -= 1;
                    self.store.delete(platform, token, &remote.path).await?;
                    if let Some(folder) = self.folders.remote.get_mut(id) {
                        folder.files.remove(one.key);
                    }
                    host.keep(id, &path, None, one.now, false)?;
                }
                one.forget(sync);
            } else if let Some(remote) = remote {
                // New, or changed there while deleted here.
                let (remote, bytes) = self.download_file(platform, token, one, &remote).await?;
                let content = one.keep(&path, &bytes, true, false)?;
                let stamp = host.write(root, &path, &bytes, None)?;
                let hash = self.cloud_hash(&bytes);
                one.agree(sync, path, stamp, remote.rev, hash, content);
            }
            return Ok(());
        };

        let path = file.path.clone();
        let untouched = one.agreed.as_ref().filter(|a| a.untouched(file));
        let (stamp, hash, bytes) = match untouched {
            Some(agreed) => (file.stamp, agreed.hash.clone(), None),
            None => {
                let (stamp, bytes) = host.read(root, &path)?;
                (stamp, self.cloud_hash(&bytes), Some(bytes))
            }
        };
        let changed_here = one.agreed.as_ref().is_none_or(|a| a.hash != hash);

        let Some(remote) = remote else {
            if changed_here {
                // New, or changed here while deleted there.
                let bytes = one.bytes(bytes, &path)?;
                return self
                    .upload_file(platform, token, one, sync, path, stamp, bytes, None)
                    .await;
            }
            let recent = |a: &Agreed| one.now < a.at + SETTLE_MS;
            if self.provider() == Provider::GoogleDrive && one.agreed.as_ref().is_some_and(recent) {
                return Ok(());
            }
            // Deleted on another device.
            let bytes = one.bytes(bytes, &path)?;
            if self.cloud_hash(&bytes) != hash {
                return Err(Fail::Here(CHANGED.into()));
            }
            host.keep(id, &path, Some(&bytes), one.now, false)?;
            host.remove(root, &path, stamp)?;
            host.keep(id, &path, None, one.now, true)?;
            one.forget(sync);
            return Ok(());
        };

        if remote.hash == hash {
            let content = match (&one.agreed, bytes) {
                (Some(a), _) if a.hash == hash => a.content.clone(),
                (_, bytes) => {
                    let bytes = one.bytes(bytes, &path)?;
                    one.keep(&path, &bytes, false, false)?
                }
            };
            one.agree(sync, path, stamp, remote.rev, hash, content);
            return Ok(());
        }
        let changed_there = one.agreed.as_ref().is_none_or(|a| !a.is(&remote));
        match (changed_here, changed_there) {
            (false, false) => {
                let content = one.agreed.as_ref().and_then(|a| a.content.clone());
                one.agree(sync, path, stamp, remote.rev, hash, content);
                Ok(())
            }
            (true, false) => {
                let bytes = one.bytes(bytes, &path)?;
                self.upload_file(
                    platform,
                    token,
                    one,
                    sync,
                    path,
                    stamp,
                    bytes,
                    Some(&remote),
                )
                .await
            }
            _ => {
                let (remote, theirs) = self.download_file(platform, token, one, &remote).await?;
                let ours = one.bytes(bytes, &path)?;
                if self.cloud_hash(&ours) != hash {
                    return Err(Fail::Here(CHANGED.into()));
                }
                let theirs_hash = self.cloud_hash(&theirs);
                if theirs_hash == hash {
                    let content = one.keep(&path, &ours, false, false)?;
                    one.agree(sync, path, stamp, remote.rev, hash, content);
                    return Ok(());
                }
                if changed_here {
                    let base = one
                        .agreed
                        .as_ref()
                        .and_then(|a| host.kept(id, a.content.as_ref()?));
                    let merged = base
                        .and_then(|base| merge_text(&base, &ours, &theirs))
                        .filter(|m| m.len() <= self.max_doc_bytes);
                    if let Some(merged) = merged {
                        let content = one.keep(&path, &theirs, true, false)?;
                        one.keep(&path, &ours, false, true)?;
                        one.keep(&path, &merged, true, false)?;
                        let stamp = if merged == ours {
                            stamp
                        } else {
                            host.write(root, &path, &merged, Some(stamp))?
                        };
                        // From here on this is a change made here to the
                        // cloud's version. Should sending it fail, the
                        // next round tries again.
                        let rev = remote.rev.clone();
                        let before = Stamp::default();
                        one.agree(sync, path.clone(), before, rev, theirs_hash, content);
                        if merged == theirs {
                            return Ok(());
                        }
                        return self
                            .upload_file(
                                platform,
                                token,
                                one,
                                sync,
                                path,
                                stamp,
                                merged,
                                Some(&remote),
                            )
                            .await;
                    }
                    let copy = (1..100)
                        .map(|n| copy_name(&path, &self.folders.device, n))
                        .find(|c| !host.exists(root, c))
                        .ok_or("there are too many conflicted copies of it".to_owned())?;
                    host.write(root, &copy, &ours, None)?;
                    actions.push(Action::FolderConflict {
                        folder: one.folder.name.clone(),
                        path: path.clone(),
                        copy,
                    });
                    // The copy goes to the cloud in the next round.
                    one.left += 1;
                }
                one.keep(&path, &ours, false, true)?;
                let content = one.keep(&path, &theirs, true, false)?;
                let stamp = host.write(root, &path, &theirs, Some(stamp))?;
                one.agree(sync, path, stamp, remote.rev, theirs_hash, content);
                Ok(())
            }
        }
    }

    async fn download_file<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        one: &mut One<'_>,
        remote: &Remote,
    ) -> Result<(Remote, Vec<u8>), SyncError> {
        one.round.files -= 1;
        let (meta, bytes) = self.store.download(platform, token, &remote.path).await?;
        let remote = Remote {
            rev: meta.rev,
            hash: self.cloud_hash(&bytes),
            size: bytes.len() as u64,
            ..remote.clone()
        };
        if let Some(folder) = self.folders.remote.get_mut(&one.folder.id) {
            folder.files.insert(one.key.to_owned(), remote.clone());
        }
        Ok((remote, bytes))
    }

    /// Sends a file: over the revision the cloud has, or as a new one.
    #[allow(clippy::too_many_arguments)]
    async fn upload_file<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        one: &mut One<'_>,
        sync: &mut Sync,
        path: String,
        stamp: Stamp,
        bytes: Vec<u8>,
        over: Option<&Remote>,
    ) -> Result<(), Fail> {
        one.round.files = one.round.files.saturating_sub(1);
        let id = one.folder.id.as_str();
        let (to, mode) = match over {
            Some(remote) => (remote.path.clone(), WriteMode::Update(&remote.rev)),
            None => (file_path(id, &path), WriteMode::Create),
        };
        let meta = self
            .store
            .upload(platform, token, &to, mode, &bytes)
            .await?;
        let hash = self.cloud_hash(&bytes);
        let remote = Remote {
            name: over.map_or_else(|| path.clone(), |r| r.name.clone()),
            path: to,
            path_lower: String::new(),
            rev: meta.rev.clone(),
            hash: hash.clone(),
            size: bytes.len() as u64,
        };
        if let Some(folder) = self.folders.remote.get_mut(id) {
            folder.files.insert(one.key.to_owned(), remote);
        }
        let content = one.keep(&path, &bytes, false, false)?;
        one.agree(sync, path, stamp, meta.rev, hash, content);
        Ok(())
    }
}

/// The file a round is at.
struct One<'a> {
    folder: &'a LocalFolder,
    host: &'a dyn FolderHost,
    now: u64,
    key: &'a str,
    agreed: Option<Agreed>,
    /// The folders of this device, as they are written, by [`key`].
    folders: &'a BTreeMap<String, String>,
    round: &'a mut Round,
    /// There is a folder with files where this file was.
    now_folder: bool,
    /// What this left for the next round.
    left: usize,
}

impl One<'_> {
    /// Where a file of the cloud goes here: into the folder that is there,
    /// even if it is written in another case.
    fn local_path(&self, path: &str) -> String {
        for (at, _) in path.rmatch_indices('/') {
            if let Some(dir) = self.folders.get(&key(&path[..at])) {
                return format!("{dir}{}", &path[at..]);
            }
        }
        path.to_owned()
    }

    fn bytes(&self, read: Option<Vec<u8>>, path: &str) -> Result<Vec<u8>, String> {
        match read {
            Some(bytes) => Ok(bytes),
            None => Ok(self.host.read(&self.folder.root, path)?.1),
        }
    }

    /// Keeps a version of the file: every one of a text, others only
    /// before they are replaced (`always`).
    fn keep(
        &self,
        path: &str,
        bytes: &[u8],
        arrived: bool,
        always: bool,
    ) -> Result<Option<String>, String> {
        if !always && !mergeable(bytes) {
            return Ok(None);
        }
        self.host
            .keep(&self.folder.id, path, Some(bytes), self.now, arrived)
    }

    fn agree(
        &self,
        sync: &mut Sync,
        path: String,
        stamp: Stamp,
        rev: String,
        hash: String,
        content: Option<String>,
    ) {
        if let Some(index) = &mut sync.index {
            let agreed = Agreed {
                path,
                rev,
                hash,
                size: stamp.size,
                modified_ns: stamp.modified_ns,
                at: self.now,
                content,
            };
            index.files.insert(self.key.to_owned(), agreed);
            sync.dirty = true;
        }
    }

    fn forget(&self, sync: &mut Sync) {
        if let Some(index) = &mut sync.index {
            sync.dirty |= index.files.remove(self.key).is_some();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(path: &str) -> FileMeta {
        FileMeta {
            path_display: path.into(),
            path_lower: path.to_lowercase(),
            rev: "1".into(),
            content_hash: "h".into(),
            size: 3,
        }
    }

    #[test]
    fn listings_and_deletions() {
        let mut f = Folders::default();
        assert!(!f.listed(&meta("/00ff/a.txt")));
        assert!(!f.listed(&meta("/sessions/00ff/session.json")));
        for path in [
            "folder.json",
            "files/a.txt",
            "files/Sub/b.txt",
            "files/Sub/Deep/c.txt",
            "files/subway.txt",
        ] {
            assert!(f.listed(&meta(&format!("/folders/v1/00ff/{path}"))));
        }
        assert!(f.listed(&meta("/folders/v2/00ff/files/other.txt")));
        assert_eq!(f.remote.len(), 1);
        assert_eq!(
            f.remote["00ff"].files["sub/deep/c.txt"].name,
            "Sub/Deep/c.txt"
        );
        assert!(!f.deleted("/00ff/a.txt"));
        assert!(f.deleted("/folders/v1/00ff/files/a.txt"));
        assert_eq!(f.remote["00ff"].files.len(), 3);
        // A folder goes with everything in it, and nothing else.
        assert!(f.deleted("/folders/v1/00ff/files/sub"));
        assert_eq!(
            f.remote["00ff"].files.keys().collect::<Vec<_>>(),
            ["subway.txt"]
        );
        assert!(f.deleted("/folders/v1/00ff/folder.json"));
        assert!(f.remote["00ff"].manifest.is_none());
        assert!(f.deleted("/folders/v1/00ff"));
        assert!(f.remote.is_empty());
    }

    #[test]
    fn names_of_copies() {
        assert_eq!(
            copy_name("a/plan.md", "Linux, box", 1),
            "a/plan (conflicted copy, Linux, box).md"
        );
        assert_eq!(copy_name("x", "A/B", 2), "x (conflicted copy, A_B 2)");
        assert_eq!(copy_name(".env", "A", 1), ".env (conflicted copy, A)");
    }

    #[test]
    fn accents_compare_however_they_are_written() {
        assert_eq!(key("Re\u{301}sume\u{301}.txt"), key("R\u{e9}SUM\u{e9}.txt"));
    }
}
