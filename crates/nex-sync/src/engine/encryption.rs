//! End-to-end encryption: turning it on and off, and the password.
//!
//! With encryption on, everything is in `/encrypted/v1/`, at the paths it
//! had before with sealed names (`crypt.rs`), beside `key.json`: the key,
//! locked with the user's password. [`Store`](crate::store::Store) seals
//! and opens, and the rest of the engine does not notice.
//!
//! `key.json` also says how far encryption is ([`KeyState`]), and every
//! device goes by it:
//!
//! * No `key.json`: nothing is encrypted.
//! * A `key.json` and no key here: nothing is synced until the user gives
//!   the password ([`Encryption::Locked`]). Above all, nothing readable is
//!   uploaded, and what left the readable part of the cloud does not count
//!   as closed or deleted.
//! * Turning on: a device with the key copies every readable file to an
//!   encrypted one. Only when a new listing shows all the copies, with the
//!   hashes they must have, are the readable ones deleted; then the state
//!   becomes "on". Until then the readable files are the ones that count,
//!   so that this can stop at any point and go on later, on any device that
//!   has the key.
//! * Turning off is the same the other way round, and ends with deleting
//!   `key.json`.
//!
//! Nothing else is synced meanwhile. What the devices did in between is
//! compared afterwards, as after a time without a network.
//!
//! The service could take `key.json` away to get readable files again. So a
//! device that has the key never goes back by itself
//! ([`Encryption::KeyGone`]), and believes a state only from someone who
//! has the key too.
//!
//! Older versions of NotepadEX do not know any of this. They see documents
//! and folders disappear, which closes tabs without unsaved text and stops
//! syncing folders (whose files stay). What they upload later is readable;
//! it is left alone and counted ([`Status::unencrypted`](super::Status))
//! until the user has it encrypted ([`SyncEngine::encrypt_rest`]).

use super::settings::SettingBase;
use super::{embedded, folders, sessions, settings, SyncEngine};
use crate::crypt::{self, KeyFile, KeyState, Keys};
use crate::newest::LOG_PATH;
use crate::platform::{Platform, SyncError};
use crate::provider::Provider;
use crate::store::{FileMeta, WriteMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A round encrypts or decrypts for this long.
const ROUND_MS: u64 = 5_000;
/// Before anything is deleted, the other devices get this long to see that
/// encryption is being turned on or off, and to stop.
const NOTICE_MS: u64 = 30_000;
/// Listings can lag behind: a key written this recently that is not listed
/// is not gone.
const SETTLE_MS: u64 = 120_000;

/// The shortest password that is taken: whoever has the cloud's files can
/// try passwords as fast as their computers can.
pub const MIN_PASSWORD_CHARS: usize = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Encryption {
    #[default]
    Off,
    On,
    /// The cloud is encrypted and this device has no key: nothing is synced
    /// until [`SyncEngine::unlock`].
    Locked,
    /// This many files are still to be done. Nothing else is synced.
    TurningOn(usize),
    TurningOff(usize),
    /// This device has the key and the cloud has none any more: encryption
    /// was turned off on another device, or the file was deleted. Nothing
    /// is synced until the user decides: [`SyncEngine::stop_encryption`] or,
    /// if encrypted files are left, [`SyncEngine::restore_key`].
    KeyGone {
        files_left: bool,
    },
}

impl Encryption {
    /// Whether documents, settings and folders are synced.
    pub fn syncs(self) -> bool {
        matches!(self, Encryption::Off | Encryption::On)
    }
}

/// What to do after a look at `key.json`.
pub(super) enum Next {
    /// The listing is the one to sync with.
    Sync,
    /// List again.
    Again,
    /// Nothing is synced in this round.
    Wait,
}

/// A file that was encrypted (or decrypted).
#[derive(Debug, Clone)]
struct Moved {
    /// The revision and hash it was copied at.
    rev: String,
    hash: String,
    /// The path of the engine.
    path: String,
    /// The copy: its path in the cloud, revision and hash. `None` for an
    /// encrypted file that does not open, which stays where it is.
    copy: Option<(String, String, String)>,
}

/// The key as the host keeps it.
#[derive(Serialize, Deserialize)]
struct Kept {
    provider: Provider,
    key: String,
    /// `key.json`, should it have to be put back.
    #[serde(default)]
    file: Option<KeyFile>,
    /// Everything was encrypted when this device last looked.
    #[serde(default)]
    on: bool,
}

#[derive(Debug, Default)]
pub(super) struct Crypt {
    pub phase: Encryption,
    keys: Option<Keys>,
    /// `key.json` with its revision, as last read.
    file: Option<(String, KeyFile)>,
    /// The last `key.json` of `keys`.
    kept: Option<KeyFile>,
    /// The state was "on" with these keys: it cannot be "turning on" again.
    on: bool,
    /// When this device wrote `key.json`.
    written: u64,
    /// Nothing is deleted before this.
    delete_from: u64,
    /// By the path in the cloud, lowercase.
    moved: BTreeMap<String, Moved>,
    /// The cloud was listed after the last copy was made.
    listed: bool,
    /// [`SyncEngine::encrypt_rest`] was asked for.
    rest: bool,
}

impl Crypt {
    pub fn forget_cloud(&mut self) {
        self.file = None;
        self.moved.clear();
        self.listed = false;
        self.rest = false;
    }
}

fn api(status: u16, summary: impl Into<String>) -> SyncError {
    SyncError::Api {
        status,
        summary: summary.into(),
    }
}

/// A readable file of NotepadEX, rather than something the user put in the
/// app folder.
fn is_ours(path: &str) -> bool {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let first = parts[0];
    if crypt::is_encrypted_path(path) || parts.iter().any(|p| p.is_empty()) {
        false
    } else if sessions::is_folder(first) {
        parts.len() == 3 && parts[2].eq_ignore_ascii_case("session.json")
    } else if settings::is_folder(first) {
        parts.len() == 3 && parts[1].eq_ignore_ascii_case("v1")
    } else if folders::is_folder(first) {
        parts.len() > 3
            && parts[1].eq_ignore_ascii_case("v1")
            && match parts.len() {
                4 => parts[3].eq_ignore_ascii_case("folder.json"),
                _ => parts[3].eq_ignore_ascii_case("files"),
            }
    } else {
        parts.len() == 2 || embedded::is_embedded(path)
    }
}

fn is_folder_manifest(path: &str) -> bool {
    let mut parts = path.trim_start_matches('/').split('/');
    parts.next().is_some_and(folders::is_folder) && parts.count() == 3
}

fn is_document(path: &str) -> bool {
    let first = path.trim_start_matches('/').split('/').next();
    !first
        .is_some_and(|f| sessions::is_folder(f) || settings::is_folder(f) || folders::is_folder(f))
}

/// The folder that goes with a file: of its document, session or synced
/// folder. A settings file goes alone.
fn group(path: &str) -> String {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let n = if settings::is_folder(parts[0]) || folders::is_folder(parts[0]) {
        3
    } else if sessions::is_folder(parts[0]) {
        2
    } else {
        1
    };
    format!("/{}", parts[..n.min(parts.len())].join("/"))
}

/// Whether two hashes are the same, or the service has none for a file (it
/// has not computed it yet, or something else wrote the file).
fn hash_fits(listed: &str, expected: &str) -> bool {
    listed == expected || listed.starts_with("etag:") || listed.is_empty()
}

impl SyncEngine {
    // ----- for the host -----------------------------------------------------

    /// The key of the encryption, to be stored like the link to the
    /// account; `None` when there is none. It changes when encryption is
    /// turned on or off, with the password and with [`unlink`](Self::unlink).
    pub fn key_json(&self) -> Option<String> {
        let keys = self.crypt.keys.as_ref()?;
        serde_json::to_string(&Kept {
            provider: self.provider(),
            key: keys.to_text(),
            file: self.crypt.kept.clone(),
            on: self.crypt.on,
        })
        .ok()
    }

    /// Takes the key that [`key_json`](Self::key_json) gave: at the start,
    /// or later, when another window of this device was given the password.
    /// False when it is unreadable or of another service.
    pub fn load_key(&mut self, text: &str) -> bool {
        let Ok(kept) = serde_json::from_str::<Kept>(text) else {
            return false;
        };
        let Some(keys) = Keys::from_text(&kept.key) else {
            return false;
        };
        if kept.provider != self.provider() {
            return false;
        }
        self.crypt.on = kept.on;
        self.crypt.kept = kept.file;
        self.crypt.keys = Some(keys.clone());
        if kept.on && self.cursor.is_none() && self.docs.is_empty() {
            self.crypt.phase = Encryption::On;
            self.show(Some(keys));
        }
        true
    }

    /// Turns end-to-end encryption on: makes a key, locks it with
    /// `password` and puts it in the cloud. The next rounds encrypt what is
    /// there ([`Encryption::TurningOn`]).
    pub async fn encrypt<P: Platform>(
        &mut self,
        platform: &P,
        password: &str,
    ) -> Result<(), String> {
        if password.chars().count() < MIN_PASSWORD_CHARS {
            return Err(format!(
                "The password needs at least {MIN_PASSWORD_CHARS} characters."
            ));
        }
        if self.crypt.keys.is_some() {
            return Err("Encryption is on already.".into());
        }
        let provider = self.provider();
        let token = self.list_now(platform).await?;
        if self.store.all().contains_key(crypt::KEY_PATH) {
            return Err(
                "Another device has turned encryption on already: enter its password.".into(),
            );
        }
        let limit = (crate::MAX_DOC_BYTES - crypt::OVERHEAD) as u64;
        if let Some(large) = self.readable().find(|m| m.size > limit) {
            return Err(format!(
                "{} in the cloud is too large to be encrypted. Remove it from there first.",
                large.path_display
            ));
        }
        let mut master = nex_core::secret::Key::zero();
        platform.random_bytes(&mut *master);
        let keys = Keys::new(master);
        let file = KeyFile::new(&keys, password)?;
        // Everything depends on this password opening it.
        file.unlock(password)?;
        self.store
            .put(
                platform,
                &token,
                crypt::KEY_PATH,
                WriteMode::Create,
                &file.to_bytes(),
            )
            .await
            .map_err(|e| e.message(provider))?;
        let now = platform.now_ms();
        self.crypt = Crypt {
            phase: Encryption::TurningOn(self.readable().count()),
            keys: Some(keys),
            kept: Some(file),
            written: now,
            delete_from: now + NOTICE_MS,
            ..Crypt::default()
        };
        // The key is read back before anything is encrypted with it.
        self.cursor = None;
        Ok(())
    }

    /// The user gave the password of an encrypted cloud.
    pub async fn unlock<P: Platform>(
        &mut self,
        platform: &P,
        password: &str,
    ) -> Result<(), String> {
        let (_, file) = self.key_file_now(platform).await?;
        let keys = file.unlock(password)?;
        self.crypt.keys = Some(keys);
        self.crypt.kept = Some(file);
        self.crypt.on = false;
        self.crypt.delete_from = 0;
        self.cursor = None;
        Ok(())
    }

    /// Locks the key with another password. The old one is not needed, only
    /// the key, which this device has: so a forgotten password can be
    /// replaced. (Someone who has the old password and an old copy of
    /// `key.json` still has the key.)
    pub async fn change_password<P: Platform>(
        &mut self,
        platform: &P,
        password: &str,
    ) -> Result<(), String> {
        if password.chars().count() < MIN_PASSWORD_CHARS {
            return Err(format!(
                "The password needs at least {MIN_PASSWORD_CHARS} characters."
            ));
        }
        let (rev, file) = self.key_file_now(platform).await?;
        let keys = self.own_keys(&file)?;
        let file = file.with_password(&keys, password)?;
        file.unlock(password)?;
        self.write_key(platform, &rev, file).await
    }

    /// Turns encryption off: the next rounds decrypt what is in the cloud
    /// ([`Encryption::TurningOff`]).
    pub async fn decrypt<P: Platform>(&mut self, platform: &P) -> Result<(), String> {
        if self.crypt.phase != Encryption::On {
            return Err("Encryption is not on.".into());
        }
        if self.unencrypted() > 0 {
            return Err(
                "Files that are not encrypted are in the cloud too. Encrypt them first.".into(),
            );
        }
        let (rev, file) = self.key_file_now(platform).await?;
        let keys = self.own_keys(&file)?;
        if file.state != KeyState::On {
            return Err("Another device is turning encryption on or off.".into());
        }
        let file = file.with_state(&keys, KeyState::TurningOff);
        self.write_key(platform, &rev, file).await?;
        self.crypt.delete_from = platform.now_ms() + NOTICE_MS;
        self.crypt.phase = Encryption::TurningOff(self.sealed(&keys).len());
        Ok(())
    }

    /// The key is gone from the cloud ([`Encryption::KeyGone`]) and the
    /// user wants to sync without encryption.
    pub fn stop_encryption<P: Platform>(&mut self, platform: &P) {
        if matches!(self.crypt.phase, Encryption::KeyGone { .. }) {
            self.change_view(platform, None);
            self.crypt = Crypt::default();
        }
    }

    /// The key is gone from the cloud and the user wants it back there.
    pub async fn restore_key<P: Platform>(&mut self, platform: &P) -> Result<(), String> {
        let Encryption::KeyGone { files_left: true } = self.crypt.phase else {
            return Ok(());
        };
        let Some(file) = self.crypt.kept.clone() else {
            return Err("This device has no copy of the locked key.".into());
        };
        let provider = self.provider();
        let token = self.list_now(platform).await?;
        self.store
            .put(
                platform,
                &token,
                crypt::KEY_PATH,
                WriteMode::Create,
                &file.to_bytes(),
            )
            .await
            .map_err(|e| e.message(provider))?;
        self.crypt.written = platform.now_ms();
        self.cursor = None;
        Ok(())
    }

    /// How encryption stands.
    pub fn encryption(&self) -> Encryption {
        self.crypt.phase
    }

    /// This device needs a key: another window of it may have one.
    pub fn wants_key(&self) -> bool {
        self.crypt.phase == Encryption::Locked
    }

    /// Encrypts, at the next rounds, the readable files that devices with
    /// an older version put in the cloud after encryption was turned on
    /// ([`Status::unencrypted`](super::Status)). What differs from the
    /// encrypted file of the same path becomes a file of its own.
    pub fn encrypt_rest(&mut self) {
        self.crypt.rest = self.crypt.phase == Encryption::On;
    }

    pub(super) fn unencrypted(&self) -> usize {
        match self.crypt.phase {
            Encryption::On => self.readable().count(),
            _ => 0,
        }
    }

    // ----- helpers ----------------------------------------------------------

    /// The readable files in the cloud.
    fn readable(&self) -> impl Iterator<Item = &FileMeta> {
        self.store
            .all()
            .iter()
            .filter(|(at, _)| is_ours(at))
            .map(|(_, meta)| meta)
    }

    /// The encrypted files in the cloud that `keys` name, with the path
    /// each stands for.
    fn sealed(&self, keys: &Keys) -> Vec<(String, String, FileMeta)> {
        self.store
            .all()
            .iter()
            .filter(|(at, _)| crypt::is_encrypted_path(at) && *at != crypt::KEY_PATH)
            .filter_map(|(at, meta)| {
                let path = keys.open_path(&meta.path_display)?;
                Some((at.clone(), path, meta.clone()))
            })
            .collect()
    }

    /// Lists the cloud and gives the access token.
    async fn list_now<P: Platform>(&mut self, platform: &P) -> Result<String, String> {
        let provider = self.provider();
        let token = self
            .token(platform)
            .await
            .map_err(|e| e.message(provider))?;
        self.pull(platform, &token)
            .await
            .map_err(|e| e.message(provider))?;
        Ok(token)
    }

    /// `key.json` as it is in the cloud now.
    async fn key_file_now<P: Platform>(
        &mut self,
        platform: &P,
    ) -> Result<(String, KeyFile), String> {
        let provider = self.provider();
        let token = self.list_now(platform).await?;
        let (meta, bytes) = self
            .store
            .get(platform, &token, crypt::KEY_PATH)
            .await
            .map_err(|e| match e.is_conflict("not_found") {
                true => "The cloud has no encryption key.".to_owned(),
                false => e.message(provider),
            })?;
        let file = KeyFile::parse(&bytes).map_err(|e| e.message(provider))?;
        self.crypt.file = Some((meta.rev.clone(), file.clone()));
        Ok((meta.rev, file))
    }

    fn own_keys(&self, file: &KeyFile) -> Result<Keys, String> {
        self.crypt
            .keys
            .clone()
            .filter(|keys| file.is_of(keys))
            .ok_or_else(|| "This device does not have the key in the cloud.".to_owned())
    }

    async fn write_key<P: Platform>(
        &mut self,
        platform: &P,
        rev: &str,
        file: KeyFile,
    ) -> Result<(), String> {
        let provider = self.provider();
        let token = self
            .token(platform)
            .await
            .map_err(|e| e.message(provider))?;
        let written = self
            .store
            .put(
                platform,
                &token,
                crypt::KEY_PATH,
                WriteMode::Update(rev),
                &file.to_bytes(),
            )
            .await;
        match written {
            Ok(meta) => {
                self.crypt.kept = Some(file.clone());
                self.crypt.file = Some((meta.rev, file));
                self.crypt.written = platform.now_ms();
                Ok(())
            }
            Err(e) => {
                self.crypt.file = None;
                self.cursor = None;
                Err(match e.is_conflict("conflict") {
                    true => "Another device changed the encryption just now. Try again.".into(),
                    false => e.message(provider),
                })
            }
        }
    }

    /// Shows the engine the encrypted files, or the readable ones.
    pub(super) fn show(&mut self, keys: Option<Keys>) {
        self.store.set_keys(keys);
        self.cursor = None;
        self.hash_settings_again();
    }

    /// The same for an engine that is at work: what it knows about the
    /// documents and settings is carried over, so that afterwards only what
    /// really changed counts as changed.
    fn change_view<P: Platform>(&mut self, platform: &P, keys: Option<Keys>) {
        let was_plain = self.store.key_id().is_none();
        let before = self.local_settings();
        let moved = std::mem::take(&mut self.crypt.moved);
        if keys.is_none() {
            platform.drop_newest();
        }
        self.show(keys);

        let mut docs = std::mem::take(&mut self.docs);
        for (id, doc) in &mut docs {
            if let Some(base) = doc.base.take() {
                doc.seen = if base.hash == doc.hash {
                    Some(doc.plain.clone())
                } else if let Some(bytes) = &doc.base_bytes {
                    Some(self.content_hash(bytes))
                } else {
                    Some(base.hash).filter(|h| was_plain && !h.is_empty())
                };
            }
            let is_it = |b: &Vec<u8>| self.content_hash(b) == doc.plain;
            let bytes = doc.pending.take().or_else(|| {
                let kept = doc.base_bytes.clone().filter(is_it);
                kept.or_else(|| platform.load_base(id).filter(is_it))
            });
            match bytes {
                Some(bytes) => {
                    doc.hash = self.cloud_hash(&bytes);
                    doc.pending = (!doc.too_large).then_some(bytes);
                }
                // A large document: only the host has its content. The
                // cloud's is downloaded to compare the two.
                None => doc.hash = format!("unknown:{}", doc.plain),
            }
            // Rather opened once too often than closed by mistake.
            doc.restored = false;
        }
        self.docs = docs;

        for rev in self.closed.values_mut().flatten() {
            let copy = moved.values().find(|m| m.rev == *rev);
            if let Some((_, new, _)) = copy.and_then(|m| m.copy.as_ref()) {
                rev.clone_from(new);
            }
        }
        self.carry_settings(&before, |path, hash| {
            let path = crypt::fold(path);
            let one = moved
                .values()
                .find(|m| m.hash == hash && crypt::fold(&m.path) == path)?;
            let (_, rev, hash) = one.copy.clone()?;
            Some(SettingBase { rev, hash })
        });

        self.remote.clear();
        self.remote_sessions.clear();
        self.remote_settings.clear();
        self.manifests.clear();
        self.folders.forget_listing();
        self.embedded.clear_listing();
    }

    // ----- a round ----------------------------------------------------------

    /// After the cloud was listed: goes by what `key.json` says.
    pub(super) async fn check_encryption<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
    ) -> Result<Next, SyncError> {
        let Some(listed) = self.store.all().get(crypt::KEY_PATH) else {
            self.crypt.file = None;
            if self.crypt.keys.is_none() {
                self.crypt.phase = Encryption::Off;
                return Ok(Next::Sync);
            }
            if platform.now_ms() < self.crypt.written + SETTLE_MS {
                self.cursor = None;
                return Ok(Next::Wait);
            }
            let mut all = self.store.all().keys();
            let files_left = all.any(|at| crypt::is_encrypted_path(at) && at != LOG_PATH);
            self.crypt.phase = Encryption::KeyGone { files_left };
            return Ok(Next::Wait);
        };
        let known = self.crypt.file.as_ref();
        if known.is_none_or(|(rev, _)| *rev != listed.rev) {
            let (meta, bytes) = match self.store.get(platform, token, crypt::KEY_PATH).await {
                Err(e) if e.is_conflict("not_found") => {
                    self.cursor = None;
                    return Ok(Next::Wait);
                }
                other => other?,
            };
            // Nothing is synced with a key file that cannot be read.
            self.crypt.file = Some((meta.rev, KeyFile::parse(&bytes)?));
        }
        let Some((_, file)) = self.crypt.file.clone() else {
            return Ok(Next::Wait);
        };
        let Some(keys) = self.crypt.keys.clone().filter(|keys| file.is_of(keys)) else {
            self.crypt.phase = Encryption::Locked;
            return Ok(Next::Wait);
        };
        self.crypt.kept = Some(file.clone());
        match file.state {
            KeyState::TurningOn if !self.crypt.on => self.turn_on(platform, token, &keys).await,
            KeyState::TurningOff => self.turn_off(platform, token, &keys).await,
            KeyState::On | KeyState::TurningOn => {
                self.crypt.on = true;
                self.crypt.delete_from = 0;
                self.crypt.phase = Encryption::On;
                if self.store.key_id() == Some(keys.id()) {
                    return Ok(Next::Sync);
                }
                self.change_view(platform, Some(keys));
                Ok(Next::Again)
            }
        }
    }

    /// One window of a device does the work.
    fn may_move<P: Platform>(platform: &P) -> bool {
        platform.folders().is_none_or(|host| host.acquire())
    }

    /// Downloads a file as it is in the cloud, all of it; `None` when it is
    /// gone.
    async fn get_whole<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        meta: &FileMeta,
    ) -> Result<Option<(FileMeta, Vec<u8>)>, SyncError> {
        if meta.size > crate::MAX_DOC_BYTES as u64 {
            return Err(api(
                413,
                format!(
                    "{} is too large to be encrypted or decrypted. Remove it from the cloud to \
                     go on",
                    meta.path_display
                ),
            ));
        }
        let (now, bytes) = match self.store.get(platform, token, &meta.path_display).await {
            Err(e) if e.is_conflict("not_found") => {
                self.cursor = None;
                return Ok(None);
            }
            other => other?,
        };
        if now.size != bytes.len() as u64 {
            return Err(SyncError::Network(format!(
                "{} arrived incomplete",
                meta.path_display
            )));
        }
        Ok(Some((now, bytes)))
    }

    /// Writes a copy, unless it is there, and checks what the service says
    /// it stored. `replace`: a file with another content is replaced.
    async fn put_copy<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        path: &str,
        bytes: &[u8],
        replace: bool,
    ) -> Result<(String, String, String), SyncError> {
        let hash = self.provider().content_hash(bytes);
        let at = path.to_lowercase();
        let there = self.store.all().get(&at).cloned();
        let meta = match there {
            Some(there) if there.content_hash == hash || !replace => there,
            other => {
                let mode = match &other {
                    Some(there) => WriteMode::Update(&there.rev),
                    None => WriteMode::Create,
                };
                let meta = self.store.put(platform, token, path, mode, bytes).await?;
                if !hash_fits(&meta.content_hash, &hash) || meta.size != bytes.len() as u64 {
                    return Err(api(
                        422,
                        "the cloud stored something else than was sent. Nothing was deleted",
                    ));
                }
                meta
            }
        };
        Ok((at, meta.rev, hash))
    }

    /// Copies are in the listing, with the content they must have. Those
    /// that are not are made again.
    fn copies_are_there(&mut self, any_content: bool) -> bool {
        let all = self.store.all();
        let missing: Vec<String> = self
            .crypt
            .moved
            .iter()
            .filter(|(at, _)| all.contains_key(*at))
            .filter(|(_, m)| {
                m.copy.as_ref().is_some_and(|(copy, _, hash)| {
                    !all.get(copy)
                        .is_some_and(|c| any_content || hash_fits(&c.content_hash, hash))
                })
            })
            .map(|(at, _)| at.clone())
            .collect();
        for at in &missing {
            self.crypt.moved.remove(at);
        }
        missing.is_empty()
    }

    /// Whether the file is copied as it is now.
    fn is_moved(&self, at: &str, meta: &FileMeta) -> bool {
        let moved = self.crypt.moved.get(at);
        moved.is_some_and(|m| m.rev == meta.rev)
    }

    /// An answer that means that another device was faster: look again.
    fn look_again(&mut self, e: SyncError) -> Result<Next, SyncError> {
        if e.is_conflict("conflict") {
            self.cursor = None;
            self.crypt.file = None;
            self.crypt.listed = false;
            return Ok(Next::Wait);
        }
        Err(e)
    }

    async fn turn_on<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        keys: &Keys,
    ) -> Result<Next, SyncError> {
        let ours: Vec<(String, FileMeta)> = self
            .store
            .all()
            .iter()
            .filter(|(at, _)| is_ours(at))
            .map(|(at, meta)| (at.clone(), meta.clone()))
            .collect();
        self.crypt.phase = Encryption::TurningOn(ours.len());
        if !Self::may_move(platform) {
            return Ok(Next::Wait);
        }
        // After a restart, or on another device than the one that began.
        if self.crypt.delete_from == 0 {
            self.crypt.delete_from = platform.now_ms() + NOTICE_MS;
        }
        let until = platform.now_ms() + ROUND_MS;
        let mut left = ours
            .iter()
            .filter(|(at, meta)| !self.is_moved(at, meta))
            .count();
        for (at, meta) in &ours {
            if self.is_moved(at, meta) {
                continue;
            }
            if platform.now_ms() > until {
                break;
            }
            self.crypt.listed = false;
            if let Some((now, bytes)) = self.get_whole(platform, token, meta).await? {
                let path = now.path_display.clone();
                let context = crypt::context(&path);
                let sealed = keys.seal(&context, &bytes);
                let to = keys.seal_path(&path);
                // The readable file is going to be deleted: be sure that
                // this one opens.
                if keys.open(&context, &sealed).as_ref() != Some(&bytes)
                    || keys.open_path(&to).as_ref() != Some(&path)
                {
                    return Err(api(422, format!("{path} could not be encrypted")));
                }
                let copy = match self.put_copy(platform, token, &to, &sealed, true).await {
                    Ok(copy) => copy,
                    Err(e) => return self.look_again(e),
                };
                let moved = Moved {
                    rev: now.rev,
                    hash: self.content_hash(&bytes),
                    path,
                    copy: Some(copy),
                };
                self.crypt.moved.insert(at.clone(), moved);
            }
            left -= 1;
            self.crypt.phase = Encryption::TurningOn(left + 1);
        }
        if left > 0 {
            return Ok(Next::Wait);
        }
        if !ours.is_empty() {
            if !self.crypt.listed {
                self.crypt.listed = true;
                self.cursor = None;
                return Ok(Next::Again);
            }
            if !self.copies_are_there(false) {
                self.crypt.listed = false;
                return Ok(Next::Wait);
            }
            if platform.now_ms() < self.crypt.delete_from {
                return Ok(Next::Wait);
            }
            return match self.delete_readable(platform, token, ours, until).await {
                Ok(next) => Ok(next),
                Err(e) => self.look_again(e),
            };
        }

        // Nothing readable is left.
        let Some((rev, file)) = self.crypt.file.clone() else {
            return Ok(Next::Wait);
        };
        let file = file.with_state(keys, KeyState::On);
        let bytes = file.to_bytes();
        let mode = WriteMode::Update(&rev);
        let written = self
            .store
            .put(platform, token, crypt::KEY_PATH, mode, &bytes)
            .await;
        match written {
            Ok(meta) => {
                self.crypt.file = Some((meta.rev, file));
                Ok(Next::Again)
            }
            Err(e) => self.look_again(e),
        }
    }

    /// Deletes the readable files, all of which have an encrypted copy.
    async fn delete_readable<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        ours: Vec<(String, FileMeta)>,
        until: u64,
    ) -> Result<Next, SyncError> {
        // First what makes the synced folders: devices with an older
        // version stop syncing one without it, and keep its files. They get
        // the time to notice before the files go.
        let mut any = false;
        for (_, meta) in ours.iter().filter(|(at, _)| is_folder_manifest(at)) {
            self.store
                .remove(platform, token, &meta.path_display)
                .await?;
            any = true;
        }
        if any {
            self.crypt.delete_from = platform.now_ms() + NOTICE_MS;
            self.crypt.listed = false;
            return Ok(Next::Wait);
        }
        let mut done = BTreeSet::new();
        let mut left = ours.len();
        for (at, meta) in &ours {
            if platform.now_ms() > until {
                break;
            }
            left -= 1;
            self.crypt.phase = Encryption::TurningOn(left);
            let group = group(at);
            if done.contains(&group) {
                continue;
            }
            if is_document(at) {
                // Only what was copied: a device with an older version may
                // have changed it this moment.
                self.store
                    .remove_revision(platform, token, &meta.path_display, &meta.rev)
                    .await?;
            }
            if self
                .delete_group(platform, token, &group, &meta.path_display)
                .await?
            {
                done.insert(group);
            }
        }
        // The next round sees whether something is left or new.
        Ok(Next::Wait)
    }

    /// Deletes a folder with everything in it (true), unless there is
    /// something in it that is not NotepadEX's: then only the file `path`.
    /// For a document, whose file is gone already, only an empty folder.
    async fn delete_group<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        group: &str,
        path: &str,
    ) -> Result<bool, SyncError> {
        let inside = format!("{}/", group.to_lowercase());
        let mut files = self
            .store
            .all()
            .range(inside.clone()..)
            .map(|(at, _)| at)
            .take_while(|at| at.starts_with(&inside))
            .peekable();
        let document = is_document(group);
        let whole = match document {
            true => files.peek().is_none(),
            false => files.all(|at| is_ours(at)),
        };
        if whole {
            self.store.remove(platform, token, group).await?;
        } else if !document {
            self.store.remove(platform, token, path).await?;
        }
        Ok(whole && !document)
    }

    async fn turn_off<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        keys: &Keys,
    ) -> Result<Next, SyncError> {
        let sealed = self.sealed(keys);
        self.crypt.phase = Encryption::TurningOff(sealed.len());
        if !Self::may_move(platform) {
            return Ok(Next::Wait);
        }
        // Another device may be the one that turns it off: this one has
        // just seen it.
        if self.crypt.delete_from == 0 {
            self.crypt.delete_from = platform.now_ms() + NOTICE_MS;
        }
        let until = platform.now_ms() + ROUND_MS;
        let mut left = sealed
            .iter()
            .filter(|(at, _, meta)| !self.is_moved(at, meta))
            .count();
        for (at, path, meta) in &sealed {
            if self.is_moved(at, meta) {
                continue;
            }
            if platform.now_ms() > until {
                break;
            }
            self.crypt.listed = false;
            if let Some((now, bytes)) = self.get_whole(platform, token, meta).await? {
                let copy = match keys.open(&crypt::context(path), &bytes) {
                    // What is there already with another content is newer: a
                    // device with an older version is at work on it.
                    Some(plain) => {
                        match self.put_copy(platform, token, path, &plain, false).await {
                            Ok(copy) => Some(copy),
                            Err(e) => return self.look_again(e),
                        }
                    }
                    None => None,
                };
                let moved = Moved {
                    rev: now.rev,
                    hash: self.content_hash(&bytes),
                    path: path.clone(),
                    copy,
                };
                self.crypt.moved.insert(at.clone(), moved);
            }
            left -= 1;
            self.crypt.phase = Encryption::TurningOff(left + 1);
        }
        if left > 0 {
            return Ok(Next::Wait);
        }
        let damaged: BTreeSet<String> = sealed
            .iter()
            .map(|(at, _, _)| at)
            .filter(|at| self.crypt.moved.get(*at).is_none_or(|m| m.copy.is_none()))
            .cloned()
            .collect();
        let good: Vec<_> = sealed
            .iter()
            .filter(|(at, _, _)| !damaged.contains(at))
            .collect();
        if !good.is_empty() {
            if !self.crypt.listed {
                self.crypt.listed = true;
                self.cursor = None;
                return Ok(Next::Again);
            }
            if !self.copies_are_there(true) {
                self.crypt.listed = false;
                return Ok(Next::Wait);
            }
            if platform.now_ms() < self.crypt.delete_from {
                return Ok(Next::Wait);
            }
            let known: BTreeSet<String> = good.iter().map(|(at, _, _)| at.clone()).collect();
            let mut left = good.len();
            for (at, path, meta) in good {
                if platform.now_ms() > until {
                    break;
                }
                left -= 1;
                self.crypt.phase = Encryption::TurningOff(left);
                if !self.store.all().contains_key(at) {
                    continue;
                }
                let mut parts = path.trim_start_matches('/').split('/');
                let place = if parts.next().is_some_and(settings::is_folder) {
                    // The last part of its path is a sealed name.
                    meta.path_display.clone()
                } else {
                    format!("{}{}", crypt::ROOT, group(path))
                };
                let inside = format!("{}/", place.to_lowercase());
                let whole = self
                    .store
                    .all()
                    .range(inside.clone()..)
                    .take_while(|(k, _)| k.starts_with(&inside))
                    .all(|(k, _)| known.contains(k));
                let target = if whole { &place } else { &meta.path_display };
                self.store.remove(platform, token, target).await?;
            }
            return Ok(Next::Wait);
        }

        // Everything is readable again: the key goes last.
        let only_key = !self
            .store
            .all()
            .keys()
            .any(|at| crypt::is_encrypted_path(at) && at != crypt::KEY_PATH && at != LOG_PATH);
        let target = if only_key {
            "/encrypted"
        } else {
            crypt::KEY_PATH
        };
        self.store.remove(platform, token, target).await?;
        self.change_view(platform, None);
        self.crypt = Crypt::default();
        Ok(Next::Again)
    }

    /// Encrypts readable files that came after encryption was turned on, if
    /// the user asked for it.
    pub(super) async fn sync_rest<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
    ) -> Result<(), SyncError> {
        if !self.crypt.rest {
            return Ok(());
        }
        // Tried once: what fails is counted, and can be asked for again.
        let mut ours: Vec<FileMeta> = self.readable().cloned().collect();
        ours.sort_by_key(|m| !is_folder_manifest(&m.path_display));
        let until = platform.now_ms() + ROUND_MS;
        for meta in ours {
            if platform.now_ms() > until {
                return Ok(());
            }
            if let Err(e) = self.encrypt_one(platform, token, &meta).await {
                self.crypt.rest = false;
                return Err(e);
            }
        }
        self.crypt.rest = false;
        Ok(())
    }

    async fn encrypt_one<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        meta: &FileMeta,
    ) -> Result<(), SyncError> {
        let first = |path: &str| {
            let first = path.trim_start_matches('/').split('/').next();
            first.unwrap_or_default().to_owned()
        };
        let Some((now, bytes)) = self.get_whole(platform, token, meta).await? else {
            return Ok(());
        };
        let path = now.path_display.clone();
        let kind = first(&path);
        let to = if embedded::is_embedded(&path) && self.store.has(&path) {
            // (The versions that leave readable files do not write these.)
            None
        } else if sessions::is_folder(&kind) {
            // The list of an older device's tabs; they open here as
            // documents of no session.
            None
        } else if !self.store.has(&path) {
            Some(path.clone())
        } else if settings::is_folder(&kind) || is_folder_manifest(&path) {
            None
        } else {
            let (_, there) = self.store.download(platform, token, &path).await?;
            if there == bytes {
                None
            } else if folders::is_folder(&kind) {
                (1..100)
                    .map(|n| folders::copy_name(&path, "older version", n))
                    .find(|p| !self.store.has(p))
            } else {
                let name = path.rsplit('/').next().unwrap_or_default();
                Some(format!("/{}/{name}", Self::new_id(platform)))
            }
        };
        if let Some(to) = to {
            self.store
                .upload(platform, token, &to, WriteMode::Create, &bytes)
                .await?;
        }
        self.store
            .remove_revision(platform, token, &path, &now.rev)
            .await?;
        if is_document(&path) {
            self.delete_group(platform, token, &group(&path), &path)
                .await?;
        }
        Ok(())
    }
}
