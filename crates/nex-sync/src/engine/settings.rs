//! Settings Sync: the user's settings files (preferences, keyboard
//! shortcuts, themes...) kept the same on every device.
//!
//! The host names each file it wants synced and gives its content
//! ([`SyncEngine::set_setting`]); the engine keeps one copy of it in the
//! app folder, `/settings/v1/<name>`, and hands back the content another
//! device wrote ([`Action::Setting`]). Names are the host's own (relative
//! paths like `config.xml` or `themes/Monokai.xml`); a `/` in a name is
//! stored as `%2F`, so that every setting is one file of one folder.
//!
//! Each file is compared with the state this device and the cloud last
//! agreed on:
//!
//! * changed here only: uploaded, over that revision only;
//! * changed in the cloud only: downloaded;
//! * changed on both sides, or never agreed on (the first sync of a
//!   device that already has the file): the cloud's copy wins. A device
//!   that turns Settings Sync on therefore takes the settings of the
//!   devices that had it on before, and the first device uploads its own.
//!
//! The host also says which names it takes from the cloud
//! ([`SyncEngine::set_setting_scope`]): a file in scope that this device
//! does not have comes down, unless this device had agreed on it before
//! and it has not changed since (the user removed it here).
//!
//! Settings are never deleted from the cloud: a file the host stops
//! naming ([`SyncEngine::forget_setting`]) stays for the other devices.
//!
//! Older versions of NotepadEX ignore the folder, whose files are one
//! folder deeper than documents.

use super::{Action, Remote, SyncEngine};
use crate::crypt;
use crate::platform::{Platform, Progress, Step, SyncError};
use crate::store::{FileMeta, WriteMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const FOLDER: &str = "settings";
const VERSION: &str = "v1";

/// Larger settings files are not synced.
pub const MAX_SETTING_BYTES: usize = 4 * 1024 * 1024;

/// The state of a setting in the cloud when this device last agreed with
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SettingBase {
    pub rev: String,
    pub hash: String,
}

/// What the host has now.
#[derive(Debug, Clone)]
pub(super) struct LocalSetting {
    pub bytes: Vec<u8>,
    pub hash: String,
}

fn encode(name: &str) -> String {
    name.replace('%', "%25").replace('/', "%2F")
}

pub(super) fn decode(file: &str) -> String {
    file.replace("%2F", "/")
        .replace("%2f", "/")
        .replace("%25", "%")
}

fn path_of(name: &str) -> String {
    format!("/{FOLDER}/{VERSION}/{}", encode(name))
}

/// The key of a setting: names are compared without case, as the
/// services do.
fn key(name: &str) -> String {
    name.to_lowercase()
}

/// True for the first folder of a path that holds settings.
pub(super) fn is_folder(name: &str) -> bool {
    name.eq_ignore_ascii_case(FOLDER)
}

/// A setting in a listing.
pub(super) fn setting_meta(meta: &FileMeta) -> Option<(String, Remote)> {
    let mut parts = meta.path_display.strip_prefix('/')?.split('/');
    let (folder, version, file) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || !is_folder(folder)
        || !version.eq_ignore_ascii_case(VERSION)
        || file.is_empty()
    {
        return None;
    }
    let name = decode(file);
    let path_lower = if meta.path_lower.is_empty() {
        meta.path_display.to_lowercase()
    } else {
        meta.path_lower.clone()
    };
    Some((
        key(&name),
        Remote {
            name,
            path: meta.path_display.clone(),
            path_lower,
            rev: meta.rev.clone(),
            hash: meta.content_hash.clone(),
            size: meta.size,
        },
    ))
}

/// Applies a deletion of the listing that concerns settings; false when
/// it concerns something else.
pub(super) fn deleted(settings: &mut BTreeMap<String, Remote>, path: &str) -> bool {
    let mut parts = path.trim_start_matches('/').split('/');
    if !parts.next().is_some_and(is_folder) {
        return false;
    }
    match (parts.next(), parts.next()) {
        (None, _) | (Some(_), None) => settings.clear(),
        (Some(_), Some(file)) => {
            settings.remove(&key(&decode(file)));
        }
    }
    true
}

impl SyncEngine {
    /// Syncs a settings file from now on, with this content; call it again
    /// whenever the file changes. Files larger than [`MAX_SETTING_BYTES`]
    /// are left alone.
    pub fn set_setting(&mut self, name: &str, bytes: Vec<u8>) {
        if name.is_empty() {
            return;
        }
        let hash = self.setting_hash(name, &bytes);
        self.settings
            .insert(name.to_owned(), LocalSetting { bytes, hash });
    }

    /// The hash the service reports for this settings file.
    fn setting_hash(&self, name: &str, bytes: &[u8]) -> String {
        self.store.hash(&crypt::context(&path_of(name)), bytes)
    }

    /// Another key is in use, or none: the hashes of what the host has.
    pub(super) fn hash_settings_again(&mut self) {
        let mut settings = std::mem::take(&mut self.settings);
        for (name, local) in &mut settings {
            local.hash = self.setting_hash(name, &local.bytes);
        }
        self.settings = settings;
    }

    /// What this device and the cloud agreed on, for the copies `moved`
    /// (path, hash and new revision and hash) that another key made; call
    /// it with the hashes of the host's files as they were before and as
    /// they are now. What is not known any more is taken from the cloud.
    pub(super) fn carry_settings(
        &mut self,
        before: &BTreeMap<String, LocalSetting>,
        moved: impl Fn(&str, &str) -> Option<SettingBase>,
    ) {
        let bases = std::mem::take(&mut self.settings_base);
        for (k, base) in bases {
            let local = before
                .iter()
                .find(|(name, old)| key(name) == k && old.hash == base.hash)
                .and_then(|(name, _)| self.settings.get(name));
            let base = moved(&path_of(&k), &base.hash).or_else(|| {
                Some(SettingBase {
                    rev: String::new(),
                    hash: local?.hash.clone(),
                })
            });
            if let Some(base) = base {
                self.settings_base.insert(k, base);
            }
        }
        self.settings_key = self.store.key_id().map(str::to_owned);
    }

    pub(super) fn local_settings(&self) -> BTreeMap<String, LocalSetting> {
        self.settings.clone()
    }

    /// Has this device's version of a settings file sent over the old one
    /// in the cloud. False when it has none.
    pub(super) fn keep_setting(&mut self, path: &str) -> bool {
        let found = self
            .settings
            .keys()
            .find(|name| crypt::fold(&path_of(name)) == path);
        let Some(k) = found.map(|name| key(name)) else {
            return false;
        };
        if let Some(remote) = self.remote_settings.get(&k) {
            let base = SettingBase {
                rev: remote.rev.clone(),
                hash: remote.hash.clone(),
            };
            self.settings_base.insert(k, base);
        }
        true
    }

    pub(super) fn has_setting(&self, path: &str) -> bool {
        let mut names = self.settings.keys();
        names.any(|name| crypt::fold(&path_of(name)) == path)
    }

    /// Stops syncing a settings file. Its copy in the cloud stays.
    pub fn forget_setting(&mut self, name: &str) {
        self.settings.remove(name);
    }

    /// The names of the settings files this device takes from the cloud
    /// even when it does not have them: exact names, and prefixes ending
    /// with `/` for every file of a folder.
    pub fn set_setting_scope(&mut self, scope: Vec<String>) {
        self.setting_scope = scope;
    }

    fn in_scope(&self, name: &str) -> bool {
        self.setting_scope.iter().any(|s| {
            if s.ends_with('/') {
                name.len() > s.len()
                    && name
                        .get(..s.len())
                        .is_some_and(|n| n.eq_ignore_ascii_case(s))
            } else {
                name.eq_ignore_ascii_case(s)
            }
        })
    }

    /// The names of the settings files this device syncs.
    pub fn settings(&self) -> Vec<String> {
        self.settings.keys().cloned().collect()
    }

    /// Settings with changes that are not in the cloud yet.
    pub(super) fn pending_settings(&self) -> usize {
        self.settings
            .iter()
            .filter(|(name, local)| {
                local.bytes.len() <= MAX_SETTING_BYTES
                    && self
                        .settings_base
                        .get(&key(name))
                        .is_none_or(|b| b.hash != local.hash)
                    && !self.store.newest.holds(&path_of(name))
            })
            .count()
    }

    /// Brings every setting the host names to the same state here and in
    /// the cloud. Returns the first error that concerned one file.
    pub(super) async fn sync_settings<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        actions: &mut Vec<Action>,
    ) -> Result<Option<SyncError>, SyncError> {
        if self.settings_key.as_deref() != self.store.key_id() {
            // Noted with another key: the hashes say nothing now.
            self.settings_base.clear();
            self.settings_key = self.store.key_id().map(str::to_owned);
        }
        let mut first = None;
        // Files of the cloud that this device does not have yet.
        let have: std::collections::BTreeSet<String> =
            self.settings.keys().map(|n| key(n)).collect();
        let missing: Vec<(String, Remote)> = self
            .remote_settings
            .iter()
            .filter(|(k, r)| !have.contains(*k) && self.in_scope(&r.name))
            .filter(|(_, r)| !self.store.newest.holds(&path_of(&r.name)))
            .map(|(k, r)| (k.clone(), r.clone()))
            .collect();
        let names: Vec<String> = self.settings.keys().cloned().collect();
        let to_do = |name: &&String| {
            let k = key(name);
            let remote = self.remote_settings.get(&k);
            remote.is_none_or(|r| r.hash.is_empty() || r.hash != self.settings[*name].hash)
        };
        let differ: Vec<String> = names.iter().filter(to_do).cloned().collect();
        let total = differ.len() + missing.len();
        // What the cloud's copy is taken of, most likely.
        let taken = differ.iter().filter_map(|name| {
            let k = key(name);
            let remote = self.remote_settings.get(&k)?;
            let base = self.settings_base.get(&k);
            let there = base.is_none_or(|b| b.rev != remote.rev && b.hash != remote.hash);
            there.then_some(remote)
        });
        let files: Vec<(String, u64)> = taken
            .chain(missing.iter().map(|(_, r)| r))
            .filter(|r| r.size as usize <= MAX_SETTING_BYTES)
            .map(|r| (r.path.clone(), r.size))
            .collect();
        let ahead = self
            .store
            .fetch_ahead(platform, token, files.into_iter(), Step::Settings, total)
            .await;
        let mut done = 0;
        for name in names {
            if differ.contains(&name) {
                platform.progress(Progress::new(Step::Settings, done.max(ahead), total));
                done += 1;
            }
            // (One that is missing is sent again, below.)
            if self.store.newest.holds(&path_of(&name))
                && self.remote_settings.contains_key(&key(&name))
            {
                continue;
            }
            match self.sync_setting(platform, token, &name, actions).await {
                Ok(()) => {}
                Err(e) if e.is_local_to_document() => {
                    first.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        for (k, remote) in missing {
            platform.progress(Progress::new(Step::Settings, done.max(ahead), total));
            done += 1;
            let removed_here = self
                .settings_base
                .get(&k)
                .is_some_and(|b| b.rev == remote.rev || b.hash == remote.hash);
            if removed_here || remote.size as usize > MAX_SETTING_BYTES {
                continue;
            }
            match self.store.download(platform, token, &remote.path).await {
                Ok((meta, bytes)) => {
                    let hash = self.setting_hash(&remote.name, &bytes);
                    self.agree_setting(&k, &meta, &hash);
                    self.settings.insert(
                        remote.name.clone(),
                        LocalSetting {
                            bytes: bytes.clone(),
                            hash,
                        },
                    );
                    actions.push(Action::Setting {
                        name: remote.name,
                        bytes,
                    });
                }
                Err(e) if e.is_local_to_document() => {
                    first.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(first)
    }

    async fn sync_setting<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        name: &str,
        actions: &mut Vec<Action>,
    ) -> Result<(), SyncError> {
        let Some(local) = self.settings.get(name).cloned() else {
            return Ok(());
        };
        if local.bytes.len() > MAX_SETTING_BYTES {
            return Ok(());
        }
        let k = key(name);
        let base = self.settings_base.get(&k).cloned();
        let Some(remote) = self.remote_settings.get(&k).cloned() else {
            // Not in the cloud yet (or removed there): this device's copy.
            let meta = self
                .store
                .upload(
                    platform,
                    token,
                    &path_of(name),
                    WriteMode::Overwrite,
                    &local.bytes,
                )
                .await?;
            self.agree_setting(&k, &meta, &local.hash);
            return Ok(());
        };
        if !remote.hash.is_empty() && remote.hash == local.hash {
            self.settings_base.insert(
                k,
                SettingBase {
                    rev: remote.rev,
                    hash: local.hash,
                },
            );
            return Ok(());
        }
        let changed_here = base.as_ref().is_none_or(|b| b.hash != local.hash);
        let changed_there = base
            .as_ref()
            .is_none_or(|b| b.rev != remote.rev && b.hash != remote.hash);
        if !changed_here && !changed_there {
            return Ok(());
        }
        if changed_here && !changed_there {
            match self
                .store
                .upload(
                    platform,
                    token,
                    &remote.path,
                    WriteMode::Update(&remote.rev),
                    &local.bytes,
                )
                .await
            {
                Ok(meta) => self.agree_setting(&k, &meta, &local.hash),
                // Another device wrote it in the meantime: its copy is
                // taken at the next round.
                Err(e) if e.is_conflict("conflict") => {
                    self.cursor = None;
                }
                Err(e) => return Err(e),
            }
            return Ok(());
        }
        // The cloud's copy wins.
        if remote.size as usize > MAX_SETTING_BYTES {
            return Ok(());
        }
        let (meta, bytes) = self.store.download(platform, token, &remote.path).await?;
        let hash = self.setting_hash(name, &bytes);
        self.agree_setting(&k, &meta, &hash);
        if let Some(local) = self.settings.get_mut(name) {
            local.bytes = bytes.clone();
            local.hash = hash;
        }
        actions.push(Action::Setting {
            name: name.to_owned(),
            bytes,
        });
        Ok(())
    }

    fn agree_setting(&mut self, k: &str, meta: &FileMeta, hash: &str) {
        self.settings_base.insert(
            k.to_owned(),
            SettingBase {
                rev: meta.rev.clone(),
                hash: hash.to_owned(),
            },
        );
        if let Some((key, mut remote)) = setting_meta(meta) {
            if remote.hash.is_empty() {
                remote.hash = hash.to_owned();
            }
            self.remote_settings.insert(key, remote);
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
    fn names_round_trip() {
        for name in ["config.xml", "themes/Monokai (Zed).xml", "a%2Fb/c"] {
            let path = path_of(name);
            assert_eq!(path.matches('/').count(), 3, "{path}");
            let (k, remote) = setting_meta(&meta(&path)).unwrap();
            assert_eq!(remote.name, name);
            assert_eq!(k, name.to_lowercase());
        }
    }

    #[test]
    fn only_settings_are_recognised() {
        assert!(setting_meta(&meta("/settings/v1/config.xml")).is_some());
        assert!(setting_meta(&meta("/settings/v2/config.xml")).is_none());
        assert!(setting_meta(&meta("/settings/config.xml")).is_none());
        assert!(setting_meta(&meta("/0123456789abcdef/config.xml")).is_none());
        assert!(setting_meta(&meta("/sessions/ab/session.json")).is_none());
    }

    #[test]
    fn deletions() {
        let mut map = BTreeMap::new();
        let (k, r) = setting_meta(&meta("/settings/v1/themes%2FA.xml")).unwrap();
        map.insert(k, r);
        assert!(!deleted(&mut map, "/0123/x.txt"));
        assert!(deleted(&mut map, "/settings/v1/themes%2Fb.xml"));
        assert_eq!(map.len(), 1);
        assert!(deleted(&mut map, "/settings/v1/themes%2fa.xml"));
        assert!(map.is_empty());
    }
}
