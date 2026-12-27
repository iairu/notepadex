//! The files that open documents embed: the pictures, handwriting and
//! recordings of a Markdown note. They go where the note goes, up to
//! [`MAX_EMBEDDED_BYTES`] each.
//!
//! The engine does not read notes. The host says which files a document
//! embeds ([`SyncEngine::set_embedded`]), as paths from the folder the
//! document is in, and only ever names files in that folder: a note from
//! somebody else must not get other files of the user uploaded.
//!
//! In the cloud they are at `/<document id>/.embedded/<path>`, so that they
//! leave it together with the document, also when a version of NotepadEX
//! that does not know them closes it. (To such a version they are nothing: a
//! document has two parts to its path.)
//!
//! On a device they are beside the file of the document ([`Place::Beside`]).
//! A document that has no file here has a folder of its own in the
//! configuration folder ([`Place::Kept`]).
//!
//! | here | in the cloud | |
//! | --- | --- | --- |
//! | new | - | sent |
//! | - | there | fetched |
//! | changed | as last seen | sent |
//! | as last seen | changed | fetched |
//! | changed | changed | this device's is sent, the other opens as a document ([`Action::Conflict`]) |
//! | no longer embedded | as last seen | deleted from the cloud, kept here |

use super::{folders, sessions, settings, Action, DocId, Remote, SyncEngine};
use crate::crypt::{self, fold};
use crate::files::{bad_name, EmbeddedHost, Place, Stamp};
use crate::platform::{Platform, SyncError};
use crate::provider::Provider;
use crate::store::{FileMeta, WriteMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const FOLDER: &str = ".embedded";

/// Larger embedded files stay on the device that has them.
pub const MAX_EMBEDDED_BYTES: u64 = 50 * 1024 * 1024;

/// As synced folders do it (`folders.rs`): files are copied for this long,
/// so that the open documents do not wait for many of them.
const ROUND_MS: u64 = 5_000;
/// A file that could not be synced is tried again after this long.
const RETRY_MS: u64 = 60_000;
/// Google Drive's listing can lag behind its own answers.
const SETTLE_MS: u64 = 120_000;
/// A file changed this shortly before it was read may change again without
/// a new time.
const RACY_MS: u64 = 2_000;

/// An embedded file that is not synced because of its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub doc: DocId,
    /// As the host named it.
    pub path: String,
    pub size: u64,
}

/// What this device and the cloud last agreed on.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Known {
    /// How the file here looked then; `None`: it has to be read again.
    stamp: Option<(u64, u64)>,
    /// It is beside the document.
    beside: bool,
    /// The hash of the content, as the service would report it, and without
    /// encryption. The first is empty when the encryption changed since.
    hash: String,
    plain: String,
    rev: String,
    at: u64,
}

/// [`Known`] of all files of a document, as the host keeps it.
#[derive(Default, Serialize, Deserialize)]
struct Index {
    /// What the hashes were made with.
    made_with: String,
    files: BTreeMap<String, Known>,
}

#[derive(Default)]
struct Note {
    /// The folder of the document, if it is a file of this device.
    folder: Option<String>,
    files: Vec<String>,
    /// The document changed in the cloud since `files` was said.
    stale: bool,
    index: Option<Index>,
    too_large: BTreeMap<String, u64>,
    /// What failed, by path, and when to try it again.
    failed: BTreeMap<String, (u64, SyncError)>,
}

#[derive(Default)]
pub(super) struct Embedded {
    notes: BTreeMap<DocId, Note>,
    /// Those in the cloud, by document and folded path.
    remote: BTreeMap<DocId, BTreeMap<String, Remote>>,
    /// How many wait for the next round.
    pub left: usize,
}

fn cloud_path(id: &str, path: &str) -> String {
    format!("/{id}/{FOLDER}/{path}")
}

/// The document and the path that a path of the cloud stands for.
pub(super) fn split(path: &str) -> Option<(&str, &str)> {
    let mut parts = path.strip_prefix('/')?.splitn(3, '/');
    let (id, folder, path) = (parts.next()?, parts.next()?, parts.next()?);
    let reserved = sessions::is_folder(id) || settings::is_folder(id) || folders::is_folder(id);
    let is_one = !id.is_empty() && !reserved && folder.eq_ignore_ascii_case(FOLDER);
    (is_one && !path.is_empty()).then_some((id, path))
}

fn local(message: String) -> SyncError {
    SyncError::Api {
        status: 0,
        summary: message,
    }
}

impl Embedded {
    pub fn clear_listing(&mut self) {
        self.remote.clear();
    }

    /// Takes in a file of the cloud; false: it is not an embedded one.
    pub fn listed(&mut self, meta: &FileMeta) -> bool {
        let Some((id, path)) = split(&meta.path_display) else {
            return false;
        };
        let remote = Remote {
            name: path.to_owned(),
            path: meta.path_display.clone(),
            path_lower: meta.path_display.to_lowercase(),
            rev: meta.rev.clone(),
            hash: meta.content_hash.clone(),
            size: meta.size,
        };
        let files = self.remote.entry(id.to_lowercase()).or_default();
        files.insert(fold(path), remote);
        true
    }

    /// Takes in that a file or a folder is gone (its lowercase path).
    pub fn deleted(&mut self, path: &str) {
        let mut parts = path.trim_start_matches('/').splitn(3, '/');
        let id = parts.next().unwrap_or_default();
        match (parts.next(), parts.next()) {
            (None, _) => {
                self.remote.remove(id);
            }
            (Some(folder), None) if folder == FOLDER => {
                self.remote.remove(id);
            }
            (Some(folder), Some(path)) if folder == FOLDER => {
                if let Some(files) = self.remote.get_mut(id) {
                    let path = fold(path);
                    let inside = format!("{path}/");
                    files.retain(|k, _| *k != path && !k.starts_with(&inside));
                }
            }
            _ => {}
        }
    }

    /// The document changed in the cloud: which files it embeds is not
    /// known until the host says so again.
    pub fn stale(&mut self, id: &str) {
        if let Some(note) = self.notes.get_mut(id) {
            note.stale = true;
        }
    }

    fn known(&mut self, id: &str) -> Option<&mut BTreeMap<String, Known>> {
        Some(&mut self.notes.get_mut(id)?.index.as_mut()?.files)
    }
}

impl Note {
    /// Where a file is, or belongs.
    fn places<'a>(&'a self, id: &'a str) -> impl Iterator<Item = Place<'a>> {
        let beside = self.folder.as_deref().map(Place::Beside);
        beside.into_iter().chain([Place::Kept(id)])
    }

    /// The file as it is here.
    fn find<'a>(
        &'a self,
        host: &dyn EmbeddedHost,
        id: &'a str,
        path: &str,
    ) -> Result<Option<(Place<'a>, Stamp)>, String> {
        for place in self.places(id) {
            if let Some(stamp) = host.stamp(place, path)? {
                return Ok(Some((place, stamp)));
            }
        }
        Ok(None)
    }
}

impl SyncEngine {
    // ----- for the host -----------------------------------------------------

    /// The files that a document embeds, as paths from its folder with `/`
    /// between their parts. `folder` is that folder, if the document is a
    /// file of this device. To be said again whenever the document changed,
    /// also by an [`Action::Update`].
    pub fn set_embedded(&mut self, id: &str, folder: Option<String>, files: Vec<String>) {
        let mut names = BTreeSet::new();
        let good = |p: &String| bad_name(p).is_none();
        let files = files.into_iter().filter(good);
        let note = self.embedded.notes.entry(id.to_lowercase()).or_default();
        note.files = files.filter(|p| names.insert(fold(p))).collect();
        note.too_large.retain(|p, _| names.contains(&fold(p)));
        note.failed.retain(|p, _| names.contains(&fold(p)));
        note.folder = folder;
        note.stale = false;
    }

    /// The embedded files that are too large to be synced, as of the last
    /// round.
    pub fn left_out(&self) -> Vec<LeftOut> {
        let notes = self.embedded.notes.iter();
        notes
            .filter(|(id, _)| self.docs.contains_key(*id))
            .flat_map(|(id, note)| {
                note.too_large.iter().map(|(path, size)| LeftOut {
                    doc: id.clone(),
                    path: path.clone(),
                    size: *size,
                })
            })
            .collect()
    }

    // ----- a round ----------------------------------------------------------

    /// Brings the embedded files of the documents to the same state here and
    /// in the cloud. Returns the first error that concerned a single file.
    pub(super) async fn sync_embedded<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        actions: &mut Vec<Action>,
    ) -> Result<Option<SyncError>, SyncError> {
        self.embedded.left = 0;
        let Some(host) = platform.embedded() else {
            return Ok(None);
        };
        let until = platform.now_ms() + ROUND_MS;
        let docs = &self.docs;
        self.embedded.notes.retain(|id, _| docs.contains_key(id));
        let ids: Vec<DocId> = self.embedded.notes.keys().cloned().collect();
        let mut first = None;
        for id in ids {
            // Files go after their document: one without a document is
            // nobody's.
            let base = self.docs[&id].base.as_ref();
            let Some(base) = base.filter(|_| !self.holds_doc(&id)) else {
                continue;
            };
            let same = base.hash == self.docs[&id].hash;
            self.load_embedded(host, &id);
            let note = &self.embedded.notes[&id];
            // What it embeds is what the cloud's version of it embeds.
            let sure = same && !note.stale;
            let files = note.files.clone();
            let before = note.index.as_ref().map(to_text);
            let result = self
                .sync_files(platform, host, token, (&id, sure), &files, until, actions)
                .await;
            let index = self.embedded.notes[&id].index.as_ref();
            if let Some(text) = index.map(to_text) {
                if before.as_ref() != Some(&text) {
                    host.save_index(&id, &text);
                }
            }
            if let Some(e) = result? {
                first.get_or_insert(e);
            }
        }
        Ok(first)
    }

    /// Reads what was agreed on in an earlier run, or before the encryption
    /// changed: then the contents still say what is new, once they are read.
    fn load_embedded(&mut self, host: &dyn EmbeddedHost, id: &str) {
        let made_with = format!(
            "{}:{}",
            self.client.provider.key(),
            self.store.key_id().unwrap_or_default()
        );
        let Some(note) = self.embedded.notes.get_mut(id) else {
            return;
        };
        if note
            .index
            .as_ref()
            .is_some_and(|i| i.made_with == made_with)
        {
            return;
        }
        let kept = note.index.take().or_else(|| {
            let text = host.load_index(id)?;
            serde_json::from_str::<Index>(&text).ok()
        });
        let provider = |tag: &str| tag.split(':').next().map(str::to_owned);
        let mut files = kept
            .as_ref()
            .filter(|i| provider(&i.made_with) == provider(&made_with))
            .map(|i| i.files.clone())
            .unwrap_or_default();
        if kept.is_some_and(|i| i.made_with != made_with) {
            for f in files.values_mut() {
                (f.stamp, f.hash, f.rev) = (None, String::new(), String::new());
            }
        }
        note.index = Some(Index { made_with, files });
    }

    #[allow(clippy::too_many_arguments)]
    async fn sync_files<P: Platform>(
        &mut self,
        platform: &P,
        host: &dyn EmbeddedHost,
        token: &str,
        (id, sure): (&str, bool),
        files: &[String],
        until: u64,
        actions: &mut Vec<Action>,
    ) -> Result<Option<SyncError>, SyncError> {
        let mut first = None;
        for path in files {
            let now = platform.now_ms();
            if now > until {
                self.embedded.left += 1;
                continue;
            }
            let note = &self.embedded.notes[id];
            if let Some((_, e)) = note.failed.get(path).filter(|(at, _)| now < *at) {
                first.get_or_insert(e.clone());
                continue;
            }
            let result = self
                .sync_embedded_file(platform, host, token, (id, sure), path, actions)
                .await;
            let Some(note) = self.embedded.notes.get_mut(id) else {
                break;
            };
            note.failed.remove(path);
            match result {
                Ok(()) => {}
                // Another device was faster, or the file is being written:
                // the next round looks again.
                Err(e) if e.is_conflict("conflict") || e.is_conflict("not_found") => {}
                Err(SyncError::Api { status: 0, summary }) if summary == super::CHANGED => {}
                Err(e) if e.is_local_to_document() => {
                    let e = match e {
                        SyncError::Api { status, summary } => SyncError::Api {
                            status,
                            summary: format!("\"{path}\": {summary}"),
                        },
                        e => e,
                    };
                    let again = platform.now_ms() + RETRY_MS;
                    note.failed.insert(path.clone(), (again, e.clone()));
                    first.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        if sure {
            if let Err(e) = self.delete_unused(platform, token, id, files).await {
                if !e.is_local_to_document() {
                    return Err(e);
                }
                first.get_or_insert(e);
            }
        }
        Ok(first)
    }

    /// Deletes from the cloud what this device had there and the document no
    /// longer embeds. (What it never had may belong to a newer text.)
    async fn delete_unused<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
        files: &[String],
    ) -> Result<(), SyncError> {
        let used: BTreeSet<String> = files.iter().map(|p| fold(p)).collect();
        let known = self.embedded.known(id);
        let unused: Vec<(String, String)> = known
            .into_iter()
            .flatten()
            .filter(|(k, _)| !used.contains(*k))
            .map(|(k, f)| (k.clone(), f.rev.clone()))
            .collect();
        for (k, rev) in unused {
            let remote = self.embedded.remote.get(id).and_then(|r| r.get(&k));
            if let Some(remote) = remote.filter(|r| r.rev == rev) {
                let path = remote.path.clone();
                if self.store.newest.holds(&path) {
                    continue;
                }
                self.store.delete(platform, token, &path).await?;
                if let Some(files) = self.embedded.remote.get_mut(id) {
                    files.remove(&k);
                }
            }
            if let Some(known) = self.embedded.known(id) {
                known.remove(&k);
            }
        }
        Ok(())
    }

    async fn sync_embedded_file<P: Platform>(
        &mut self,
        platform: &P,
        host: &dyn EmbeddedHost,
        token: &str,
        (id, sure): (&str, bool),
        path: &str,
        actions: &mut Vec<Action>,
    ) -> Result<(), SyncError> {
        let k = fold(path);
        let at = cloud_path(id, path);
        if self.store.newest.holds(&at) {
            return Ok(());
        }
        let remote = self.embedded.remote.get(id).and_then(|r| r.get(&k));
        let remote = remote.cloned();
        let known = self.embedded.known(id).and_then(|f| f.get(&k)).cloned();
        let now = platform.now_ms();

        let note = &self.embedded.notes[id];
        let here = note.find(host, id, path).map_err(local)?;
        let too_large = here
            .map(|(_, s)| s.size)
            .filter(|s| *s > MAX_EMBEDDED_BYTES);
        let Some((place, stamp)) = here else {
            self.note_size(id, path, None);
            let Some(remote) = remote.filter(|r| r.size <= MAX_EMBEDDED_BYTES) else {
                return Ok(());
            };
            let (remote, bytes) = self.fetch_embedded(platform, token, &remote).await?;
            let note = &self.embedded.notes[id];
            let place = note.places(id).next().unwrap_or(Place::Kept(id));
            let beside = matches!(place, Place::Beside(_));
            let stamp = host.write(place, path, &bytes, None).map_err(local)?;
            let hash = self.hashes(&bytes);
            self.agree_embedded(id, &k, (stamp, beside), hash, &remote, now);
            actions.push(Action::Embedded {
                id: id.to_owned(),
                path: path.to_owned(),
            });
            return Ok(());
        };
        let beside = matches!(place, Place::Beside(_));
        // It is read only if it may have changed.
        let as_known = known
            .as_ref()
            .filter(|f| f.beside == beside && f.stamp == Some((stamp.size, stamp.modified_ns)));
        let (stamp, hash, bytes) = match as_known {
            Some(f) => (stamp, (f.hash.clone(), f.plain.clone()), None),
            None if too_large.is_some() => (stamp, Default::default(), None),
            None => {
                let (stamp, bytes) = host.read(place, path).map_err(local)?;
                (stamp, self.hashes(&bytes), Some(bytes))
            }
        };
        self.note_size(id, path, too_large);
        if too_large.is_some() {
            return Ok(());
        }
        let here = (stamp, beside);
        let load = |bytes: Option<Vec<u8>>, note: &Note| match bytes {
            Some(bytes) => Ok(bytes),
            None => {
                let place = note
                    .places(id)
                    .find(|p| matches!(p, Place::Beside(_)) == beside);
                let read = host.read(place.unwrap_or(Place::Kept(id)), path);
                read.map(|(_, bytes)| bytes).map_err(local)
            }
        };

        let Some(remote) = remote else {
            if let Some(known) = &known {
                // Another device deleted it because the document no longer
                // embeds it, as this one will learn. If it still does, it is
                // sent again.
                let lags = self.client.provider == Provider::GoogleDrive;
                if !sure || (lags && now < known.at + SETTLE_MS) {
                    return Ok(());
                }
            }
            let bytes = load(bytes, &self.embedded.notes[id])?;
            let sent = self
                .send_embedded(platform, token, id, &at, WriteMode::Create, &bytes)
                .await?;
            self.agree_embedded(id, &k, here, hash, &sent, now);
            return Ok(());
        };
        if hash.0 == remote.hash {
            self.agree_embedded(id, &k, here, hash, &remote, now);
            return Ok(());
        }
        let unchanged_here = known.as_ref().is_some_and(|f| f.plain == hash.1);
        let unchanged_there = known
            .as_ref()
            .is_some_and(|f| f.rev == remote.rev || f.hash == remote.hash);
        if unchanged_there {
            if !unchanged_here {
                let bytes = load(bytes, &self.embedded.notes[id])?;
                let mode = WriteMode::Update(&remote.rev);
                let sent = self
                    .send_embedded(platform, token, id, &remote.path, mode, &bytes)
                    .await?;
                self.agree_embedded(id, &k, here, hash, &sent, now);
            } else {
                // (a service without hashes, or only a newer time)
                self.agree_embedded(id, &k, here, hash, &remote, now);
            }
            return Ok(());
        }
        if remote.size > MAX_EMBEDDED_BYTES {
            return Ok(());
        }
        let (remote, theirs) = self.fetch_embedded(platform, token, &remote).await?;
        let their_hash = self.hashes(&theirs);
        if their_hash.1 == hash.1 {
            self.agree_embedded(id, &k, here, hash, &remote, now);
            return Ok(());
        }
        if unchanged_here {
            let note = &self.embedded.notes[id];
            let place = note
                .places(id)
                .find(|p| matches!(p, Place::Beside(_)) == beside);
            let place = place.unwrap_or(Place::Kept(id));
            let stamp = host
                .write(place, path, &theirs, Some(stamp))
                .map_err(local)?;
            self.agree_embedded(id, &k, (stamp, beside), their_hash, &remote, now);
            actions.push(Action::Embedded {
                id: id.to_owned(),
                path: path.to_owned(),
            });
            return Ok(());
        }
        if known.as_ref().is_some_and(|f| f.plain == their_hash.1) {
            // Only its revision is new. The next lines send this one.
            self.agree_embedded(id, &k, here, their_hash.clone(), &remote, now);
        } else {
            // Both changed. The other version is handed over first:
            // should sending this one fail, the next round finds it known.
            actions.push(Action::Conflict {
                id: id.to_owned(),
                name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                bytes: theirs,
            });
        }
        let bytes = load(bytes, &self.embedded.notes[id])?;
        self.agree_embedded(id, &k, here, their_hash, &remote, now);
        if let Some(f) = self.embedded.known(id).and_then(|f| f.get_mut(&k)) {
            f.stamp = None;
        }
        let mode = WriteMode::Update(&remote.rev);
        let sent = self
            .send_embedded(platform, token, id, &remote.path, mode, &bytes)
            .await?;
        self.agree_embedded(id, &k, here, hash, &sent, now);
        Ok(())
    }

    /// The hash of a content as the service reports it, and without
    /// encryption.
    fn hashes(&self, bytes: &[u8]) -> (String, String) {
        (self.cloud_hash(bytes), self.content_hash(bytes))
    }

    fn note_size(&mut self, id: &str, path: &str, too_large: Option<u64>) {
        if let Some(note) = self.embedded.notes.get_mut(id) {
            match too_large {
                Some(size) => note.too_large.insert(path.to_owned(), size),
                None => note.too_large.remove(path),
            };
        }
    }

    fn agree_embedded(
        &mut self,
        id: &str,
        k: &str,
        (stamp, beside): (Stamp, bool),
        (hash, plain): (String, String),
        remote: &Remote,
        now: u64,
    ) {
        let settled = stamp.modified_ns / 1_000_000 + RACY_MS < now;
        let next = Known {
            stamp: settled.then_some((stamp.size, stamp.modified_ns)),
            beside,
            hash,
            plain,
            rev: remote.rev.clone(),
            at: now,
        };
        if let Some(files) = self.embedded.known(id) {
            match files.get_mut(k) {
                // (so that nothing is saved when nothing changed)
                Some(f) if f.rev == next.rev && f.hash == next.hash => {
                    f.stamp = next.stamp;
                    f.beside = beside;
                }
                _ => {
                    files.insert(k.to_owned(), next);
                }
            }
        }
    }

    async fn fetch_embedded<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        remote: &Remote,
    ) -> Result<(Remote, Vec<u8>), SyncError> {
        let (meta, bytes) = self.store.download(platform, token, &remote.path).await?;
        self.embedded.listed(&meta);
        let remote = Remote {
            rev: meta.rev,
            hash: meta.content_hash,
            size: meta.size,
            ..remote.clone()
        };
        Ok((remote, bytes))
    }

    async fn send_embedded<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
        at: &str,
        mode: WriteMode<'_>,
        bytes: &[u8],
    ) -> Result<Remote, SyncError> {
        let meta = self.store.upload(platform, token, at, mode, bytes).await?;
        self.embedded.listed(&meta);
        let sent = split(at)
            .and_then(|(_, path)| self.embedded.remote.get(id)?.get(&fold(path)))
            .cloned();
        Ok(sent.unwrap_or_else(|| Remote {
            name: String::new(),
            path: at.to_owned(),
            path_lower: at.to_lowercase(),
            rev: meta.rev,
            hash: meta.content_hash,
            size: meta.size,
        }))
    }

    // ----- what is held (`held.rs`) ------------------------------------------

    pub(super) fn has_embedded(&self, id: &str, k: &str) -> bool {
        let index = self.embedded.notes.get(id).and_then(|n| n.index.as_ref());
        index.is_some_and(|i| i.files.contains_key(k))
    }

    /// Has a file sent again, or deleted again if the document does not
    /// embed it. False when it is not known here.
    pub(super) fn keep_embedded<P: Platform>(&mut self, platform: &P, id: &str, k: &str) -> bool {
        let remote = self.embedded.remote.get(id).and_then(|r| r.get(k)).cloned();
        let now = platform.now_ms();
        let Some(files) = self.embedded.known(id) else {
            return false;
        };
        let was = files.remove(k);
        let place = was.as_ref().is_some_and(|f| f.beside);
        let done = was.is_some() || remote.is_some();
        if let Some(remote) = remote {
            // As if they agreed on the old one, and it was changed or taken
            // out here since.
            let known = Known {
                stamp: None,
                beside: place,
                hash: remote.hash,
                // (what is here is another content)
                plain: String::new(),
                rev: remote.rev,
                at: now,
            };
            files.insert(k.to_owned(), known);
        }
        done
    }
}

fn to_text(index: &Index) -> String {
    serde_json::to_string(index).unwrap_or_default()
}

/// Whether a readable path of the cloud is that of an embedded file.
pub(super) fn is_embedded(path: &str) -> bool {
    !crypt::is_encrypted_path(path) && split(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_of_embedded_files() {
        assert_eq!(split("/00aa/.embedded/a.png"), Some(("00aa", "a.png")));
        assert_eq!(split("/00aa/.Embedded/i/a.png"), Some(("00aa", "i/a.png")));
        for other in [
            "/00aa/note.md",
            "/00aa/.embedded",
            "/00aa/.embedded/",
            "/00aa/other/a.png",
            "/sessions/.embedded/session.json",
            "/folders/.embedded/x",
            "/settings/.embedded/x",
        ] {
            assert_eq!(split(other), None, "{other}");
        }
        assert!(!is_embedded("/encrypted/.embedded/x"));
    }
}
