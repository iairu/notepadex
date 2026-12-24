//! The cloud folder as the engine sees it: files at paths like Dropbox's,
//! whichever service actually holds them.

use crate::platform::{Platform, SyncError};
use crate::provider::Provider;
use crate::{dropbox, gdrive, onedrive};
use serde::Deserialize;
use std::collections::BTreeMap;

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
}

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
        }
    }

    /// Lists the whole folder (no cursor), or what changed since `cursor`.
    pub async fn list<P: Platform>(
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

    pub async fn upload<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
        mode: WriteMode<'_>,
        bytes: &[u8],
    ) -> Result<FileMeta, SyncError> {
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

    pub async fn download<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
    ) -> Result<(FileMeta, Vec<u8>), SyncError> {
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
    pub async fn delete<P: Platform>(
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

    pub async fn rename<P: Platform>(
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
