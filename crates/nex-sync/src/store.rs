//! The cloud folder as the engine sees it: files at paths like Dropbox's,
//! whichever service actually holds them.

//!
//! With keys ([`Store::set_keys`]) it is the encrypted folder the engine
//! sees: contents and names are sealed and opened here (`crypt.rs`), and
//! the rest of the engine works with plain paths and contents.

use crate::crypt::{self, Keys};
use crate::newest::{Newest, LOG_PATH};
use crate::platform::{Platform, Progress, Step, SyncError};
use crate::provider::Provider;
use crate::{dropbox, gdrive, onedrive};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// Metadata of a file, as upload, download, move and list return it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct FileMeta {
    pub path_display: String,
    #[serde(default)]
    pub path_lower: String,
    pub rev: String,
    #[serde(default)]
    pub content_hash: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone)]
pub(crate) enum Entry {
    File(FileMeta),
    /// `path_lower` of a file or folder that is gone.
    Deleted(String),
}

pub(crate) struct Page {
    pub entries: Vec<Entry>,
    pub cursor: String,
    pub has_more: bool,
}

pub(crate) enum WriteMode<'a> {
    /// Only where there is nothing yet; anything there is a conflict.
    Create,
    /// Replace whatever is there.
    Overwrite,
    /// Replace only this revision; anything else is a conflict.
    Update(&'a str),
}

/// What a download of something that is not there fails with, as Dropbox
/// says it.
pub(crate) fn not_found() -> SyncError {
    SyncError::Api {
        status: 409,
        summary: "path/not_found/".into(),
    }
}

/// What a write over a revision that is no longer the current one fails
/// with, as Dropbox says it.
pub(crate) fn conflict() -> SyncError {
    SyncError::Api {
        status: 409,
        summary: "path/conflict/file/".into(),
    }
}

/// A file of Google Drive, by its path.
#[derive(Debug, Clone)]
struct DriveEntry {
    id: String,
    /// Other files with the same name, which two devices that created the
    /// same file at once leave behind; deleted with it.
    extra: Vec<String>,
    meta: FileMeta,
}

pub(crate) struct Store {
    provider: Provider,
    /// Google Drive: the files of the last listing, by lowercase path.
    drive: BTreeMap<String, DriveEntry>,
    /// Google Drive: where the changes since the last listing begin, and
    /// when that listing was made.
    drive_since: Option<(String, u64)>,
    onedrive: onedrive::State,
    /// Every file that is in the cloud, by lowercase path, as it is there.
    all: BTreeMap<String, FileMeta>,
    /// The encrypted folder is the one the engine sees.
    keys: Option<Keys>,
    /// With keys: where the files of each path are (keys of `all`). Two
    /// are left behind by devices that create "a" and "A" at once; all
    /// devices take the first.
    sealed: BTreeMap<String, BTreeSet<String>>,
    /// With keys: what this device knows of the newest state.
    pub newest: Newest,
    /// Files that were downloaded several at a time before they are asked
    /// for, by lowercase path ([`Store::fetch_ahead`]).
    ahead: BTreeMap<String, (FileMeta, Vec<u8>)>,
}

/// Larger files are not downloaded ahead, and no more than this in all: they
/// wait in memory.
const AHEAD_FILE: u64 = 1024 * 1024;
const AHEAD_ALL: u64 = 64 * 1024 * 1024;

/// Google Drive: with more files than this, a round first asks whether
/// anything changed. The whole folder is still listed now and then, in
/// case a listing lagged behind.
const MANY: usize = 200;
const LIST_AGAIN_MS: u64 = 60_000;

fn rev_number(rev: &str) -> u64 {
    rev.parse().unwrap_or(0)
}

impl Store {
    pub fn new(provider: Provider) -> Store {
        Store {
            provider,
            drive: BTreeMap::new(),
            drive_since: None,
            onedrive: onedrive::State::default(),
            all: BTreeMap::new(),
            keys: None,
            sealed: BTreeMap::new(),
            newest: Newest::default(),
            ahead: BTreeMap::new(),
        }
    }

    /// Lists the whole folder (no cursor), or what changed since `cursor`.
    async fn raw_list<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        cursor: Option<&str>,
    ) -> Result<Page, SyncError> {
        let entries = match self.provider {
            Provider::Dropbox => return dropbox::list(platform, token, cursor).await,
            Provider::GoogleDrive => self.list_drive(platform, token, cursor.is_none()).await?,
            Provider::OneDrive => {
                onedrive::list(platform, token, &mut self.onedrive, cursor.is_none()).await?
            }
        };
        Ok(Page {
            entries,
            // The services keep their own place; the engine only needs to
            // know that there is one.
            cursor: self.provider.key().to_owned(),
            has_more: false,
        })
    }

    /// Drive's folder is flat and small: it is listed in full every round
    /// and compared with the previous listing.
    async fn list_drive<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        fresh: bool,
    ) -> Result<Vec<Entry>, SyncError> {
        let time = platform.now_ms();
        if let Some((since, listed)) = self.drive_since.take() {
            if !fresh && time < listed + LIST_AGAIN_MS {
                if let Ok(Some(next)) = gdrive::unchanged(platform, token, &since).await {
                    self.drive_since = Some((next, listed));
                    return Ok(Vec::new());
                }
            }
        }
        if self.drive.len() > MANY {
            // Before the listing: what changes meanwhile counts as new.
            let since = gdrive::start_token(platform, token).await.ok();
            self.drive_since = since.map(|s| (s, time));
        }
        let mut now: BTreeMap<String, DriveEntry> = BTreeMap::new();
        for file in gdrive::list(platform, token).await? {
            let key = file.meta.path_lower.clone();
            match now.get_mut(&key) {
                Some(e) => {
                    // The newest of files with the same name wins.
                    if rev_number(&file.meta.rev) > rev_number(&e.meta.rev) {
                        e.extra.push(std::mem::replace(&mut e.id, file.id));
                        e.meta = file.meta;
                    } else {
                        e.extra.push(file.id);
                    }
                }
                None => {
                    now.insert(
                        key,
                        DriveEntry {
                            id: file.id,
                            extra: Vec::new(),
                            meta: file.meta,
                        },
                    );
                }
            }
        }
        let mut entries: Vec<Entry> = if fresh {
            Vec::new()
        } else {
            self.drive
                .keys()
                .filter(|k| !now.contains_key(*k))
                .map(|k| Entry::Deleted(k.clone()))
                .collect()
        };
        entries.extend(now.values().map(|e| Entry::File(e.meta.clone())));
        self.drive = now;
        Ok(entries)
    }

    fn remember_drive(&mut self, file: gdrive::DriveFile) -> FileMeta {
        let meta = file.meta.clone();
        let extra = self
            .drive
            .remove(&meta.path_lower)
            .map(|e| e.extra)
            .unwrap_or_default();
        self.drive.insert(
            meta.path_lower.clone(),
            DriveEntry {
                id: file.id,
                extra,
                meta: meta.clone(),
            },
        );
        meta
    }

    async fn raw_upload<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
        mode: WriteMode<'_>,
        bytes: &[u8],
    ) -> Result<FileMeta, SyncError> {
        self.ahead.remove(&path.to_lowercase());
        match self.provider {
            Provider::Dropbox => dropbox::upload(platform, token, path, mode, bytes).await,
            Provider::OneDrive => onedrive::upload(platform, token, path, mode, bytes).await,
            Provider::GoogleDrive => {
                let id = self.drive.get(&path.to_lowercase()).map(|e| e.id.clone());
                // (Two devices that create the same file at once leave two
                // files of one name behind, which the listing sorts out.)
                if matches!(mode, WriteMode::Create) && id.is_some() {
                    return Err(conflict());
                }
                if let WriteMode::Update(rev) = mode {
                    // Drive has no conditional write: compare first. What
                    // changes between the two calls is overwritten, as
                    // with any write without a revision.
                    let current = match &id {
                        Some(id) => gdrive::get(platform, token, id).await?,
                        None => None,
                    };
                    if current.is_none_or(|c| c.meta.rev != rev) {
                        return Err(conflict());
                    }
                }
                let hash = self.provider.content_hash(bytes);
                let name = path.trim_start_matches('/');
                let file =
                    match gdrive::write(platform, token, id.as_deref(), name, &hash, bytes).await {
                        // Deleted since the listing: create it again.
                        Err(e) if id.is_some() && e.is_conflict("not_found") => {
                            if matches!(mode, WriteMode::Update(_)) {
                                return Err(conflict());
                            }
                            gdrive::write(platform, token, None, name, &hash, bytes).await?
                        }
                        other => other?,
                    };
                Ok(self.remember_drive(file))
            }
        }
    }

    async fn raw_download<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
    ) -> Result<(FileMeta, Vec<u8>), SyncError> {
        if let Some(file) = self.ahead.remove(&path.to_lowercase()) {
            return Ok(file);
        }
        match self.provider {
            Provider::Dropbox => dropbox::download(platform, token, path).await,
            Provider::OneDrive => onedrive::download(platform, token, path).await,
            Provider::GoogleDrive => {
                let Some(entry) = self.drive.get(&path.to_lowercase()) else {
                    return Err(not_found());
                };
                let id = entry.id.clone();
                let Some(mut file) = gdrive::get(platform, token, &id).await? else {
                    return Err(not_found());
                };
                let bytes = gdrive::download(platform, token, &id).await?;
                // The hash of the bytes received, whatever the metadata
                // says.
                file.meta.content_hash = self.provider.content_hash(&bytes);
                Ok((self.remember_drive(file), bytes))
            }
        }
    }

    /// Deletes a file or a folder. Something that is already gone is fine.
    async fn raw_delete<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
    ) -> Result<(), SyncError> {
        match self.provider {
            Provider::Dropbox => dropbox::delete(platform, token, path).await,
            Provider::OneDrive => onedrive::delete(platform, token, path).await,
            Provider::GoogleDrive => {
                let lower = path.to_lowercase();
                let prefix = format!("{lower}/");
                let keys: Vec<String> = self
                    .drive
                    .keys()
                    .filter(|k| **k == lower || k.starts_with(&prefix))
                    .cloned()
                    .collect();
                for key in keys {
                    let Some(entry) = self.drive.get(&key).cloned() else {
                        continue;
                    };
                    for id in std::iter::once(&entry.id).chain(&entry.extra) {
                        gdrive::delete(platform, token, id).await?;
                    }
                    self.drive.remove(&key);
                }
                Ok(())
            }
        }
    }

    async fn raw_rename<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        from: &str,
        to: &str,
    ) -> Result<FileMeta, SyncError> {
        match self.provider {
            Provider::Dropbox => dropbox::rename(platform, token, from, to).await,
            Provider::OneDrive => onedrive::rename(platform, token, from, to).await,
            Provider::GoogleDrive => {
                let Some(entry) = self.drive.remove(&from.to_lowercase()) else {
                    return Err(not_found());
                };
                let file =
                    gdrive::rename(platform, token, &entry.id, to.trim_start_matches('/')).await?;
                let meta = file.meta.clone();
                self.drive.insert(
                    meta.path_lower.clone(),
                    DriveEntry {
                        id: file.id,
                        extra: Vec::new(),
                        meta: meta.clone(),
                    },
                );
                // Same-named leftovers keep the old name: they go now.
                for id in entry.extra {
                    gdrive::delete(platform, token, &id).await?;
                }
                Ok(meta)
            }
        }
    }
}

fn lower(meta: &FileMeta) -> String {
    if meta.path_lower.is_empty() {
        meta.path_display.to_lowercase()
    } else {
        meta.path_lower.clone()
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

/// The metadata of an encrypted file, as the engine sees it. The hash is
/// that of the encrypted content, which [`Store::hash`] compares with.
fn opened(meta: &FileMeta, path: String) -> FileMeta {
    FileMeta {
        path_lower: path.to_lowercase(),
        path_display: path,
        size: meta.size.saturating_sub(crypt::OVERHEAD as u64),
        ..meta.clone()
    }
}

/// What the engine sees.
impl Store {
    /// Shows the encrypted folder (`Some`) or the readable files from now
    /// on. What was listed is forgotten.
    pub fn set_keys(&mut self, keys: Option<Keys>) {
        let mut newest = match keys.as_ref().map(Keys::id) == self.key_id() {
            true => std::mem::take(&mut self.newest),
            false => Newest::new(keys.as_ref().map(Keys::id)),
        };
        newest.relist();
        *self = Store::new(self.provider);
        self.keys = keys;
        self.newest = newest;
    }

    /// Forgets what was listed.
    pub fn reset(&mut self) {
        self.set_keys(self.keys.clone());
    }

    /// Which key is in use, if any.
    pub fn key_id(&self) -> Option<&str> {
        self.keys.as_ref().map(Keys::id)
    }

    /// The hash the service reports for a file with this content.
    /// `context` as in [`crypt::context`].
    pub fn hash(&self, context: &str, bytes: &[u8]) -> String {
        match &self.keys {
            Some(keys) => self.provider.content_hash(&keys.seal(context, bytes)),
            None => self.provider.content_hash(bytes),
        }
    }

    /// Lists everything (no cursor), or what changed since `cursor`.
    pub async fn list<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        cursor: Option<&str>,
    ) -> Result<Page, SyncError> {
        if cursor.is_none() {
            self.all.clear();
            self.sealed.clear();
        }
        let page = self.raw_list(platform, token, cursor).await?;
        let mut entries = Vec::with_capacity(page.entries.len());
        for entry in page.entries {
            match entry {
                Entry::File(meta) => entries.extend(self.note(meta).map(Entry::File)),
                Entry::Deleted(path) => self.forget(&path, &mut entries),
            }
        }
        Ok(Page { entries, ..page })
    }

    pub async fn upload<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
        mode: WriteMode<'_>,
        bytes: &[u8],
    ) -> Result<FileMeta, SyncError> {
        let Some(keys) = self.keys.clone() else {
            return self.put(platform, token, path, mode, bytes).await;
        };
        let at = match self.place(path) {
            Some(_) if matches!(mode, WriteMode::Create) => return Err(conflict()),
            Some(at) => at,
            None => keys.seal_path(path),
        };
        let sealed = keys.seal(&crypt::context(path), bytes);
        let meta = self.put(platform, token, &at, mode, &sealed).await?;
        self.newest
            .wrote(path, &self.provider.content_hash(&sealed));
        let path = keys
            .open_path(&meta.path_display)
            .unwrap_or_else(|| path.to_owned());
        Ok(opened(&meta, path))
    }

    pub async fn download<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
    ) -> Result<(FileMeta, Vec<u8>), SyncError> {
        let Some(keys) = self.keys.clone() else {
            return self.get(platform, token, path).await;
        };
        let at = self.place(path).unwrap_or_else(|| keys.seal_path(path));
        let (meta, sealed) = self.raw_download(platform, token, &at).await?;
        // The listing may show the newest version and the service still
        // send an old one. (Checked before the answer is taken in: a copy
        // of the service that lags behind does the same for a moment.)
        let hash = self.provider.content_hash(&sealed);
        if self.newest.is_old(path, &hash) {
            return Err(SyncError::Api {
                status: 410,
                summary: "an old version of a file came instead of the newest one".into(),
            });
        }
        self.note(meta.clone());
        let bytes = keys
            .open(&crypt::context(path), &sealed)
            .ok_or_else(crypt::damaged)?;
        let path = keys
            .open_path(&meta.path_display)
            .unwrap_or_else(|| path.to_owned());
        Ok((opened(&meta, path), bytes))
    }

    /// Downloads files several at a time, where the service and the host can:
    /// the next [`download`](Self::download) of each finds it here. What
    /// fails is left to that. What an earlier call brought and nobody asked
    /// for is dropped. Returns how many came, and tells the user about them
    /// as a part of `total`.
    pub async fn fetch_ahead<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        files: impl Iterator<Item = (String, u64)>,
        step: Step,
        total: usize,
    ) -> usize {
        self.ahead.clear();
        let at_once = platform.at_once();
        if self.provider != Provider::Dropbox || at_once < 2 {
            return 0;
        }
        let mut all = 0;
        let files: Vec<String> = files
            .filter(|(_, size)| *size <= AHEAD_FILE)
            .take_while(|(_, size)| {
                all += size;
                all <= AHEAD_ALL
            })
            .filter_map(|(path, _)| match self.keys {
                Some(_) => self.place(&path),
                None => Some(path),
            })
            .collect();
        if files.len() < 2 {
            return 0;
        }
        for some in files.chunks(at_once) {
            let requests = some.iter().map(|p| dropbox::download_request(token, p));
            let answers = platform.http_all(requests.collect()).await;
            let mut slower = false;
            for (path, answer) in some.iter().zip(answers) {
                match answer.map(dropbox::downloaded) {
                    Ok(Ok(file)) => {
                        self.ahead.insert(path.to_lowercase(), file);
                    }
                    Ok(Err(SyncError::Api { .. })) => {}
                    // Offline, refused, or asked to slow down.
                    _ => slower = true,
                }
            }
            platform.progress(Progress::new(step, self.ahead.len(), total));
            if slower {
                break;
            }
        }
        self.ahead.len()
    }

    /// Deletes a file or a folder. Something that is already gone is fine.
    pub async fn delete<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
    ) -> Result<(), SyncError> {
        if self.keys.is_none() {
            return self.remove(platform, token, path).await;
        }
        let Some(places) = self.sealed.get(&crypt::fold(path)).cloned() else {
            // A folder, whose name is not secret.
            let at = format!("{}{path}", crypt::ROOT);
            self.remove(platform, token, &at).await?;
            self.newest.deleted(path);
            return Ok(());
        };
        for at in places {
            let at = self.all.get(&at).map_or(at, |m| m.path_display.clone());
            self.remove(platform, token, &at).await?;
        }
        self.newest.deleted(path);
        Ok(())
    }

    /// Renames a file within its folder.
    pub async fn rename<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        from: &str,
        to: &str,
    ) -> Result<FileMeta, SyncError> {
        let Some(keys) = self.keys.clone() else {
            return self.move_to(platform, token, from, to).await;
        };
        let old_name = from;
        let from = self.place(from).unwrap_or_else(|| keys.seal_path(from));
        let known = self.all.get(&from.to_lowercase());
        let hash = known.map(|m| m.content_hash.clone()).unwrap_or_default();
        let at = keys.seal_path(to);
        let meta = if parent(&from).eq_ignore_ascii_case(parent(&at)) {
            self.move_to(platform, token, &from, &at).await?
        } else {
            // The parts of a long name are folders.
            let (_, sealed) = self.get(platform, token, &from).await?;
            let meta = self
                .put(platform, token, &at, WriteMode::Overwrite, &sealed)
                .await?;
            self.remove(platform, token, &from).await?;
            meta
        };
        if crypt::fold(old_name) != crypt::fold(to) {
            self.newest.deleted(old_name);
        }
        self.newest.wrote(to, &hash);
        Ok(opened(&meta, to.to_owned()))
    }

    /// Compares the listing with what is known of the newest state.
    /// `relevant`: [`Newest::check`].
    pub fn check_newest(&mut self, relevant: impl Fn(&str) -> bool, now: u64) {
        let Some(keys) = &self.keys else { return };
        let all = &self.all;
        let listing = self.sealed.iter().filter_map(|(k, places)| {
            let meta = all.get(places.first()?)?;
            let path = move || {
                let path = keys.open_path(&meta.path_display);
                path.unwrap_or_else(|| k.clone())
            };
            Some((k.as_str(), path, meta.content_hash.as_str()))
        });
        self.newest.check(listing, relevant, now);
    }

    pub fn keys(&self) -> Option<&Keys> {
        self.keys.as_ref()
    }

    /// Whether there is a file at this path.
    pub fn has(&self, path: &str) -> bool {
        match self.keys {
            Some(_) => self.sealed.contains_key(&crypt::fold(path)),
            None => self.all.contains_key(&path.to_lowercase()),
        }
    }

    /// Where the encrypted file of a path is.
    fn place(&self, path: &str) -> Option<String> {
        let first = self.sealed.get(&crypt::fold(path))?.first()?;
        Some(self.all.get(first)?.path_display.clone())
    }

    /// Takes in a file as it is in the cloud, and says what the engine
    /// sees of it.
    fn note(&mut self, meta: FileMeta) -> Option<FileMeta> {
        let at = lower(&meta);
        self.newest.look = true;
        self.all.insert(at.clone(), meta.clone());
        let Some(keys) = &self.keys else {
            return (!crypt::is_encrypted_path(&at)).then_some(meta);
        };
        if !crypt::is_encrypted_path(&at) || at == crypt::KEY_PATH || at == LOG_PATH {
            return None;
        }
        let path = keys.open_path(&meta.path_display)?;
        let places = self.sealed.entry(crypt::fold(&path)).or_default();
        places.insert(at);
        self.first(&path)
    }

    /// The file that counts at a path.
    fn first(&self, path: &str) -> Option<FileMeta> {
        let first = self.sealed.get(&crypt::fold(path))?.first()?;
        let meta = self.all.get(first)?;
        let path = self.keys.as_ref()?.open_path(&meta.path_display)?;
        Some(opened(meta, path))
    }

    /// Takes in that a file or folder of the cloud is gone.
    fn forget(&mut self, path: &str, entries: &mut Vec<Entry>) {
        self.newest.look = true;
        let inside = format!("{path}/");
        let mut gone: Vec<String> = self
            .all
            .range(inside.clone()..)
            .take_while(|(k, _)| k.starts_with(&inside))
            .map(|(k, _)| k.clone())
            .collect();
        if self.all.contains_key(path) {
            gone.push(path.to_owned());
        }
        let metas: Vec<(String, FileMeta)> = gone
            .into_iter()
            .filter_map(|k| self.all.remove(&k).map(|m| (k, m)))
            .collect();
        let encrypted = crypt::is_encrypted_path(path);
        let Some(keys) = self.keys.clone() else {
            if !encrypted {
                entries.push(Entry::Deleted(path.to_owned()));
            }
            return;
        };
        if !encrypted {
            return;
        }
        for (at, meta) in metas {
            let Some(path) = keys.open_path(&meta.path_display) else {
                continue;
            };
            let folded = crypt::fold(&path);
            if let Some(places) = self.sealed.get_mut(&folded) {
                places.remove(&at);
                if places.is_empty() {
                    self.sealed.remove(&folded);
                }
            }
            entries.push(match self.first(&path) {
                Some(other) => Entry::File(other),
                None => Entry::Deleted(path.to_lowercase()),
            });
        }
    }
}

/// The cloud as it is, for turning encryption on and off
/// (`engine/encryption.rs`).
impl Store {
    pub fn all(&self) -> &BTreeMap<String, FileMeta> {
        &self.all
    }

    pub async fn put<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
        mode: WriteMode<'_>,
        bytes: &[u8],
    ) -> Result<FileMeta, SyncError> {
        let meta = self.raw_upload(platform, token, path, mode, bytes).await?;
        self.note(meta.clone());
        Ok(meta)
    }

    pub async fn get<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
    ) -> Result<(FileMeta, Vec<u8>), SyncError> {
        let (meta, bytes) = self.raw_download(platform, token, path).await?;
        self.note(meta.clone());
        Ok((meta, bytes))
    }

    pub async fn remove<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
    ) -> Result<(), SyncError> {
        self.raw_delete(platform, token, path).await?;
        self.ahead.clear();
        self.forget(&path.to_lowercase(), &mut Vec::new());
        Ok(())
    }

    /// Deletes a file only if it still has this revision; anything else is
    /// a conflict.
    pub async fn remove_revision<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
        rev: &str,
    ) -> Result<(), SyncError> {
        match self.provider {
            Provider::Dropbox => dropbox::delete_revision(platform, token, path, rev).await?,
            Provider::OneDrive => onedrive::delete_revision(platform, token, path, rev).await?,
            Provider::GoogleDrive => {
                // Drive has no conditional delete: compare first.
                let id = self.drive.get(&path.to_lowercase()).map(|e| e.id.clone());
                if let Some(id) = id {
                    match gdrive::get(platform, token, &id).await? {
                        Some(now) if now.meta.rev != rev => return Err(conflict()),
                        _ => self.raw_delete(platform, token, path).await?,
                    }
                }
            }
        }
        self.forget(&path.to_lowercase(), &mut Vec::new());
        Ok(())
    }

    async fn move_to<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        from: &str,
        to: &str,
    ) -> Result<FileMeta, SyncError> {
        let meta = self.raw_rename(platform, token, from, to).await?;
        self.ahead.remove(&from.to_lowercase());
        self.ahead.remove(&to.to_lowercase());
        self.forget(&from.to_lowercase(), &mut Vec::new());
        self.note(meta.clone());
        Ok(meta)
    }
}
