//! With encryption on: files that the cloud leaves out or has an old
//! version of (`newest.rs`), what the user is told about them, and what
//! becomes of them.

use super::{embedded, folders, sessions, settings, SyncEngine};
use crate::newest::{Wrong, LOG, LOG_PATH};
use crate::platform::{Platform, SyncError};
use crate::store::WriteMode;

/// A file that is left alone until the user decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFile {
    pub name: String,
    pub wrong: Wrong,
    /// [`SyncEngine::keep_held`] can put it right from here.
    pub here: bool,
}

/// What a path is of.
enum Of<'a> {
    Document(&'a str),
    /// A file that a document embeds.
    Embedded(&'a str, &'a str),
    Setting,
    /// A file of a synced folder; `None`: what makes the folder.
    Folder(&'a str, Option<&'a str>),
    Other,
}

fn of(path: &str) -> Of<'_> {
    if let Some((id, file)) = embedded::split(path) {
        return Of::Embedded(id, file);
    }
    let mut parts = path.trim_start_matches('/').splitn(5, '/');
    let first = parts.next().unwrap_or_default();
    if sessions::is_folder(first) {
        Of::Other
    } else if settings::is_folder(first) {
        Of::Setting
    } else if folders::is_folder(first) {
        match (parts.nth(1), parts.next(), parts.next()) {
            (Some(id), Some("files"), Some(file)) => Of::Folder(id, Some(file)),
            (Some(id), Some("folder.json"), None) => Of::Folder(id, None),
            _ => Of::Other,
        }
    } else if parts.count() == 1 {
        Of::Document(first)
    } else {
        Of::Other
    }
}

impl SyncEngine {
    // ----- for the host -----------------------------------------------------

    /// The user has the held files put right with what this device has: its
    /// versions are sent at the next round, and files that came back are
    /// deleted again. What this device does not have stays held.
    pub fn keep_held<P: Platform>(&mut self, platform: &P) {
        for (k, wrong) in self.held_here() {
            let kept = match of(&k) {
                Of::Document(id) if wrong == Wrong::Back && !self.docs.contains_key(id) => {
                    self.closed.insert(id.to_owned(), None);
                    continue;
                }
                Of::Document(id) => self.keep_document(platform, id),
                Of::Embedded(id, file) => self.keep_embedded(platform, id, file),
                Of::Setting => self.keep_setting(&k),
                Of::Folder(id, Some(file)) => self.keep_folder_file(platform, id, file),
                Of::Folder(_, None) | Of::Other => false,
            };
            if kept {
                self.store.newest.resend(&k);
            }
        }
    }

    /// The user says that the cloud is right: what is missing there was
    /// deleted, and what is old there is what counts now, on every device.
    pub fn accept_held(&mut self) {
        for (k, _) in self.held_here() {
            self.store.newest.accept(&k);
        }
    }

    // ----- helpers ----------------------------------------------------------

    /// The held files this window tells the user about.
    fn held_here(&self) -> Vec<(String, Wrong)> {
        self.store
            .newest
            .reported()
            .filter(|(k, _)| match of(k) {
                // Another window has it, or shows it.
                Of::Document(id) | Of::Embedded(id, _) => {
                    self.docs.contains_key(id) || self.wanted(id)
                }
                _ => true,
            })
            .map(|(k, s)| (k.clone(), s.wrong))
            .collect()
    }

    pub(super) fn held_files(&self) -> Vec<HeldFile> {
        let mut out = Vec::new();
        for (k, suspect) in self.store.newest.reported() {
            let last = suspect.path.rsplit('/').next().unwrap_or_default();
            let (name, here) = match of(k) {
                Of::Document(id) => {
                    let doc = self.docs.get(id);
                    if doc.is_none() && !self.wanted(id) {
                        continue;
                    }
                    let back = suspect.wrong == Wrong::Back && doc.is_none();
                    let kept = doc.is_some_and(|d| d.pending.is_some() || d.base_bytes.is_some());
                    (last.to_owned(), back || kept)
                }
                Of::Embedded(id, file) => {
                    if !self.docs.contains_key(id) && !self.wanted(id) {
                        continue;
                    }
                    (last.to_owned(), self.has_embedded(id, file))
                }
                Of::Setting => (
                    format!("{} (settings)", settings::decode(last)),
                    self.has_setting(k),
                ),
                Of::Folder(id, Some(file)) => {
                    let shown = suspect.path.splitn(6, '/').nth(5).unwrap_or(file);
                    (
                        format!("{}/{shown}", self.folder_name(id)),
                        suspect.wrong == Wrong::Back || self.has_folder_file(id, file),
                    )
                }
                Of::Folder(id, None) => {
                    (format!("{} (synced folder)", self.folder_name(id)), false)
                }
                Of::Other => continue,
            };
            out.push(HeldFile {
                name,
                wrong: suspect.wrong,
                here,
            });
        }
        out
    }

    pub(super) fn holds_doc(&self, id: &str) -> bool {
        // (A picture that is held does not hold up its note.)
        let inside = format!("/{id}/{}/", embedded::FOLDER);
        self.store.newest.holds_in(&format!("/{id}"), &inside)
    }

    /// Has the content of a document sent again. False when it is not
    /// known here.
    fn keep_document<P: Platform>(&mut self, platform: &P, id: &str) -> bool {
        let remote = self.remote.get(id).cloned();
        let Some(bytes) = self.whole_content(platform, id) else {
            return false;
        };
        let Some(doc) = self.docs.get_mut(id) else {
            return false;
        };
        doc.pending = Some(bytes);
        doc.restored = false;
        doc.seen = None;
        // As if it was changed here since the old version, or is new.
        doc.base = remote.map(|r| r.base());
        doc.base_bytes = None;
        true
    }

    fn whole_content<P: Platform>(&self, platform: &P, id: &str) -> Option<Vec<u8>> {
        let pending = self.docs.get(id).and_then(|d| d.pending.clone());
        pending.or_else(|| self.last_reported(platform, id))
    }

    // ----- a round ----------------------------------------------------------

    /// After the cloud was listed: reads the record of the changes if it is
    /// a new one, and looks for files that are missing or old.
    pub(super) async fn look_for_old<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
    ) -> Result<(), SyncError> {
        if !self.store.newest.is_on() {
            return Ok(());
        }
        let now = platform.now_ms();
        if !self.store.newest.is_loaded() {
            let kept = platform.load_newest();
            let writer = Self::new_id(platform);
            self.store.newest.load(kept.as_deref(), writer);
        }
        let listed = self.store.all().get(LOG_PATH).map(|m| m.rev.clone());
        match listed {
            None => {
                self.store.newest.log_rev = None;
                self.store.newest.read(None, now);
            }
            Some(rev) if self.store.newest.log_rev.as_ref() != Some(&rev) => {
                let (meta, sealed) = match self.store.get(platform, token, LOG_PATH).await {
                    Err(e) if e.is_conflict("not_found") => {
                        self.cursor = None;
                        return Ok(());
                    }
                    other => other?,
                };
                let bytes = self.store.keys().and_then(|keys| keys.open(LOG, &sealed));
                self.store.newest.read(bytes.as_deref(), now);
                self.store.newest.log_rev = Some(meta.rev);
            }
            Some(_) => {}
        }
        if !self.store.newest.is_on() {
            return Ok(());
        }
        let folders = self.folders_at_work(platform);
        let documents = self.documents;
        let relevant = |path: &str| match of(path) {
            Of::Document(_) | Of::Embedded(..) => documents,
            Of::Setting => true,
            Of::Folder(id, _) => folders.contains(id),
            Of::Other => false,
        };
        self.store.check_newest(relevant, now);
        Ok(())
    }

    /// At the end of a round: records what this device did, for the others,
    /// and keeps the notes for the next run.
    pub(super) async fn record_changes<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
    ) -> Result<(), SyncError> {
        let now = platform.now_ms();
        if !self.store.newest.is_on() || !self.store.newest.is_loaded() {
            return Ok(());
        }
        let result = match self.store.newest.wants_write(now) {
            true => self.write_record(platform, token, now).await,
            false => Ok(()),
        };
        if self.store.newest.wants_save(now) {
            let kept = platform.load_newest();
            let folders = platform.folders().is_some();
            let text = self.store.newest.save(kept.as_deref(), folders, now);
            platform.store_newest(&text);
        }
        result
    }

    async fn write_record<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        now: u64,
    ) -> Result<(), SyncError> {
        let there = self.store.all().get(LOG_PATH).map(|m| m.rev.clone());
        if there != self.store.newest.log_rev {
            // Not read yet: the next round does.
            return Ok(());
        }
        let Some(keys) = self.store.keys().cloned() else {
            return Ok(());
        };
        let (log, bytes) = self.store.newest.compose(now);
        let sealed = keys.seal(LOG, &bytes);
        let mode = match &there {
            Some(rev) => WriteMode::Update(rev),
            None => WriteMode::Create,
        };
        let written = self
            .store
            .put(platform, token, LOG_PATH, mode, &sealed)
            .await;
        match written {
            Ok(meta) => {
                self.store.newest.recorded(log, meta.rev, now);
                Ok(())
            }
            // Another device was faster: the next round reads what it
            // wrote, and tries again.
            Err(e) if e.is_conflict("conflict") => Ok(()),
            Err(e) => {
                self.store.newest.tried(now);
                Err(e)
            }
        }
    }
}
