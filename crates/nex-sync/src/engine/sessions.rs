//! Sessions: the documents of one window.
//!
//! Every window (a desktop window, a browser tab of the web app) shows one
//! session, and each session that has documents is a manifest in the app
//! folder, `/sessions/<session id>/session.json`, listing its documents in
//! tab order. A device opens the documents of the session it is attached
//! to and leaves those of the other sessions alone, which is how several
//! windows, here and on other devices, share one Dropbox.
//!
//! Older versions of NotepadEX know no sessions: they ignore the manifests
//! (which are one folder deeper than documents), and the documents they
//! open belong to no session. Such documents are taken in by the first
//! session that sees them.

use super::{DocId, Remote, SyncEngine};
use crate::crypt;
use crate::platform::{Platform, Progress, Step, SyncError};
use crate::store::{FileMeta, WriteMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Identifies a session: 16 hexadecimal digits, like a document.
pub type SessionId = String;

const FOLDER: &str = "sessions";
const FILE: &str = "session.json";

/// What a session's manifest holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default = "one")]
    pub version: u32,
    /// The device that wrote it last, for the user: "Windows", "iPhone"...
    #[serde(default)]
    pub device: String,
    /// When it was written, in milliseconds since 1970.
    #[serde(default)]
    pub updated_ms: u64,
    /// The documents, in tab order.
    #[serde(default)]
    pub docs: Vec<DocId>,
    /// The document of the active tab.
    #[serde(default)]
    pub active: Option<DocId>,
    /// The user closed the session's window while others stayed open: the
    /// session is kept, but no device opens it on its own any more (only
    /// when the user picks it in the session manager).
    #[serde(default, skip_serializing_if = "is_false")]
    pub closed: bool,
}

fn one() -> u32 {
    1
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Manifest {
    /// Equal but for the time of writing.
    fn same(&self, other: &Manifest) -> bool {
        self.device == other.device
            && self.docs == other.docs
            && self.active == other.active
            && self.closed == other.closed
    }
}

/// How long a session whose documents are all empty is left alone before
/// it is removed from the cloud: the window that wrote it may still be
/// about to type into it.
pub const EMPTY_GRACE_MS: u64 = 10 * 60 * 1000;

/// A session as a session picker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub device: String,
    pub updated_ms: u64,
    /// The documents that are in the cloud, in tab order, with their names.
    pub docs: Vec<(DocId, String)>,
    /// The size of each document of `docs`, in bytes.
    pub sizes: Vec<u64>,
    pub active: Option<DocId>,
    /// The window of the session was closed (see [`Manifest::closed`]).
    pub closed: bool,
}

impl SessionInfo {
    /// The size of all its documents, in bytes.
    pub fn bytes(&self) -> u64 {
        self.sizes.iter().sum()
    }
}

/// Which documents of the cloud this device opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Scope {
    /// All of them: a host that knows no sessions.
    All,
    /// None: the user has not picked a session yet.
    Undecided,
    /// Those of this session, and those of no session.
    Session(SessionId),
}

#[derive(Debug, Default)]
pub(super) struct LocalSession {
    pub order: Vec<DocId>,
    pub active: Option<DocId>,
    pub device: String,
    /// The window was closed: see [`Manifest::closed`].
    pub closed: bool,
}

/// Sessions to fold into another one: see [`SyncEngine::merge_sessions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Merge {
    /// `None` for the session the engine is attached to.
    pub into: Option<SessionId>,
    pub from: Vec<SessionId>,
}

fn manifest_path(sid: &str) -> String {
    format!("/{FOLDER}/{sid}/{FILE}")
}

fn session_folder(sid: &str) -> String {
    format!("/{FOLDER}/{sid}")
}

/// True for the first folder of a path that holds manifests, which is
/// therefore no document.
pub(super) fn is_folder(name: &str) -> bool {
    name.eq_ignore_ascii_case(FOLDER)
}

/// A manifest in a listing.
pub(super) fn manifest_meta(meta: &FileMeta) -> Option<(SessionId, Remote)> {
    let mut parts = meta.path_display.strip_prefix('/')?.split('/');
    let (folder, sid, file) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || !is_folder(folder)
        || !file.eq_ignore_ascii_case(FILE)
        || sid.is_empty()
    {
        return None;
    }
    let path_lower = if meta.path_lower.is_empty() {
        meta.path_display.to_lowercase()
    } else {
        meta.path_lower.clone()
    };
    Some((
        sid.to_lowercase(),
        Remote {
            name: file.to_owned(),
            path: meta.path_display.clone(),
            path_lower,
            rev: meta.rev.clone(),
            hash: meta.content_hash.clone(),
            size: meta.size,
        },
    ))
}

/// Applies a deletion of the listing that concerns manifests; false when
/// it concerns something else.
pub(super) fn deleted(sessions: &mut BTreeMap<SessionId, Remote>, path: &str) -> bool {
    let mut parts = path.trim_start_matches('/').split('/');
    if !parts.next().is_some_and(is_folder) {
        return false;
    }
    match parts.next() {
        None => sessions.clear(),
        Some(sid) => {
            sessions.remove(sid);
        }
    }
    true
}

impl SyncEngine {
    /// Attaches the engine to the session of the host's window: from now on
    /// it opens the documents of that session only (and those of no
    /// session). `None` holds everything back until the user has picked a
    /// session. A host that never calls this gets every document.
    pub fn attach(&mut self, session: Option<&str>) {
        self.scope = match session {
            Some(sid) => Scope::Session(sid.to_lowercase()),
            None => Scope::Undecided,
        };
        self.local_session = LocalSession::default();
    }

    /// The session the engine is attached to.
    pub fn attached(&self) -> Option<&str> {
        match &self.scope {
            Scope::Session(sid) => Some(sid),
            _ => None,
        }
    }

    /// The tabs of the window, in order, and its active one. The engine
    /// writes the session's manifest from them at the next sync, adding
    /// the documents other devices put in the session that have no tab
    /// here yet (they open with that sync). A session without documents
    /// has no manifest.
    pub fn set_session(&mut self, order: Vec<DocId>, active: Option<DocId>, device: &str) {
        let closed = self.local_session.closed;
        self.local_session = LocalSession {
            order,
            active,
            device: device.to_owned(),
            closed,
        };
    }

    /// The user closed the window of the session while other windows stay
    /// open: the next sync marks it closed in the cloud, so that no device
    /// opens it again on its own. Opening it again (attaching to it) ends
    /// that.
    pub fn close_session(&mut self) {
        self.local_session.closed = true;
    }

    /// Moves the documents of the sessions `from` into the session `into`
    /// (`None`: the one the engine is attached to) at the next sync, and
    /// removes the sessions `from`. Their documents stay in the cloud; the
    /// ones that join the attached session open with that sync.
    pub fn merge_sessions(&mut self, into: Option<&str>, from: &[SessionId]) {
        let into = into.map(str::to_lowercase);
        let target = into.clone().or_else(|| self.attached().map(str::to_owned));
        let from: Vec<SessionId> = from
            .iter()
            .map(|s| s.to_lowercase())
            .filter(|s| Some(s) != target.as_ref())
            .collect();
        if target.is_some() && !from.is_empty() {
            self.merging.push(Merge { into, from });
        }
    }

    /// Deletes a session and its documents from the cloud at the next sync
    /// (the user chose so in a session manager). Documents open in this
    /// window are kept.
    pub fn remove_session(&mut self, session: &str) {
        self.removing.insert(session.to_lowercase());
    }

    /// The sessions in the cloud that have something in them, most recent
    /// first. A session whose documents are all empty (or gone) is left
    /// out: there is nothing in it to open.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        let mut out: Vec<SessionInfo> = self
            .manifests
            .iter()
            .filter(|(sid, _)| !self.removing.contains(*sid))
            .filter(|(sid, _)| {
                !self
                    .merging
                    .iter()
                    .any(|m| m.from.iter().any(|f| f == *sid))
            })
            .map(|(sid, (_, m))| {
                let docs: Vec<(DocId, &Remote)> = m
                    .docs
                    .iter()
                    .filter_map(|d| Some((d.clone(), self.remote.get(d)?)))
                    .collect();
                SessionInfo {
                    id: sid.clone(),
                    device: m.device.clone(),
                    updated_ms: m.updated_ms,
                    sizes: docs.iter().map(|(_, r)| r.size).collect(),
                    docs: docs.into_iter().map(|(d, r)| (d, r.name.clone())).collect(),
                    active: m.active.clone(),
                    closed: m.closed,
                }
            })
            .filter(|s| s.bytes() > 0)
            .collect();
        out.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then(a.id.cmp(&b.id)));
        out
    }

    /// Whether a document that is in the cloud and not here is opened.
    pub(super) fn wanted(&self, id: &str) -> bool {
        match &self.scope {
            Scope::All => true,
            Scope::Undecided => false,
            Scope::Session(sid) => {
                let listed = |m: &Manifest| m.docs.iter().any(|d| d == id);
                if self.manifests.get(sid).is_some_and(|(_, m)| listed(m)) {
                    return true;
                }
                // A document of no session, from an older version.
                !self.manifests.values().any(|(_, m)| listed(m))
            }
        }
    }

    /// The beginning of each document, for a session manager to show what
    /// a session holds before it is opened: at most `max` bytes of each,
    /// cut at a character boundary. Documents that are not in the cloud,
    /// or could not be read, are left out.
    pub async fn preview<P: Platform>(
        &mut self,
        platform: &P,
        ids: &[DocId],
        max: usize,
    ) -> Vec<(DocId, String)> {
        let Ok(token) = self.token(platform).await else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in ids {
            let Some(remote) = self.remote.get(id) else {
                continue;
            };
            if remote.size as usize > self.max_doc_bytes {
                continue;
            }
            if let Ok((_, bytes)) = self.store.download(platform, &token, &remote.path).await {
                let mut text = String::from_utf8_lossy(&bytes[..bytes.len().min(max)]).into_owned();
                if bytes.len() > max {
                    // A character cut in two shows as one replacement mark.
                    text = text.trim_end_matches('\u{fffd}').to_owned();
                }
                out.push((id.clone(), text));
            }
        }
        out
    }

    /// Removes sessions, reads the manifests that changed and writes the
    /// one of this window. Returns the first error that concerned this
    /// window's manifest only.
    pub(super) async fn sync_sessions<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
    ) -> Result<Option<SyncError>, SyncError> {
        for sid in std::mem::take(&mut self.removing) {
            let docs = self
                .manifests
                .get(&sid)
                .map(|(_, m)| m.docs.clone())
                .unwrap_or_default();
            for doc in docs {
                if !self.docs.contains_key(&doc) && self.remote.contains_key(&doc) {
                    self.store
                        .delete(platform, token, &format!("/{doc}"))
                        .await?;
                    self.remote.remove(&doc);
                }
            }
            self.store
                .delete(platform, token, &session_folder(&sid))
                .await?;
            self.remote_sessions.remove(&sid);
            self.manifests.remove(&sid);
        }

        let changed: Vec<(SessionId, Remote)> = self
            .remote_sessions
            .iter()
            .filter(|(sid, r)| {
                self.manifests
                    .get(*sid)
                    .is_none_or(|(rev, _)| *rev != r.rev)
            })
            .map(|(sid, r)| (sid.clone(), r.clone()))
            .collect();
        // One for every window of every device: each start reads them all.
        let total = changed.len();
        let files = changed.iter().map(|(_, r)| (r.path.clone(), r.size));
        let ahead = self
            .store
            .fetch_ahead(platform, token, files, Step::Sessions, total)
            .await;
        for (done, (sid, remote)) in changed.into_iter().enumerate() {
            platform.progress(Progress::new(Step::Sessions, done.max(ahead), total));
            match self.store.download(platform, token, &remote.path).await {
                Ok((meta, bytes)) => {
                    let manifest = serde_json::from_slice(&bytes).unwrap_or_default();
                    self.manifests.insert(sid, (meta.rev, manifest));
                }
                Err(e) if e.is_conflict("not_found") => {
                    self.remote_sessions.remove(&sid);
                }
                // As one that is no JSON: its documents belong to no
                // session.
                Err(e) if crypt::is_damaged(&e) => {
                    self.manifests
                        .insert(sid, (remote.rev, Manifest::default()));
                }
                Err(e) => return Err(e),
            }
        }
        let remote_sessions = &self.remote_sessions;
        self.manifests
            .retain(|sid, _| remote_sessions.contains_key(sid));

        let own = match &self.scope {
            Scope::Session(sid) => Some(sid.clone()),
            _ => None,
        };
        let merged_into_own = self.apply_merges(platform, token, own.as_deref()).await?;
        self.sweep_empty(platform, token, own.as_deref()).await?;

        let Some(sid) = own else {
            return Ok(None);
        };
        // The tabs here, then what other devices added and is not here yet.
        let open = |d: &DocId| self.docs.contains_key(d);
        let mut docs: Vec<DocId> = Vec::new();
        for d in self.local_session.order.iter().chain(self.docs.keys()) {
            if open(d) && !docs.contains(d) {
                docs.push(d.clone());
            }
        }
        if let Some((_, theirs)) = self.manifests.get(&sid) {
            for d in &theirs.docs {
                // A document closed here whose delete failed stays listed
                // until it is gone: unlisted, every window would open it.
                if !docs.contains(d) && !self.docs.contains_key(d) && self.remote.contains_key(d) {
                    docs.push(d.clone());
                }
            }
        }
        if docs.is_empty() {
            // Every document is closed: the session ends.
            if self.remote_sessions.contains_key(&sid) {
                match self
                    .store
                    .delete(platform, token, &session_folder(&sid))
                    .await
                {
                    Ok(()) => {
                        self.remote_sessions.remove(&sid);
                        self.manifests.remove(&sid);
                    }
                    Err(e) if e.is_local_to_document() => return Ok(Some(e)),
                    Err(e) => return Err(e),
                }
            }
            return Ok(None);
        }
        let active = self
            .local_session
            .active
            .clone()
            .filter(|a| docs.contains(a));
        let desired = Manifest {
            version: 1,
            device: self.local_session.device.clone(),
            updated_ms: platform.now_ms(),
            docs,
            active,
            closed: self.local_session.closed,
        };
        if !merged_into_own
            && self
                .manifests
                .get(&sid)
                .is_some_and(|(_, m)| m.same(&desired))
        {
            return Ok(None);
        }
        let rev = self.remote_sessions.get(&sid).map(|r| r.rev.clone());
        let mode = match &rev {
            Some(rev) => WriteMode::Update(rev),
            None => WriteMode::Overwrite,
        };
        let bytes = serde_json::to_vec_pretty(&desired).unwrap_or_default();
        match self
            .store
            .upload(platform, token, &manifest_path(&sid), mode, &bytes)
            .await
        {
            Ok(meta) => {
                if let Some((sid, remote)) = manifest_meta(&meta) {
                    self.manifests
                        .insert(sid.clone(), (remote.rev.clone(), desired));
                    self.remote_sessions.insert(sid, remote);
                }
                Ok(None)
            }
            // Written elsewhere meanwhile: read again and merge next round.
            Err(e) if e.is_local_to_document() => Ok(Some(e)),
            Err(e) => Err(e),
        }
    }
}

impl SyncEngine {
    /// Folds the sessions the user merged into their target. Returns true
    /// when documents joined the attached session, whose manifest then has
    /// to be written.
    async fn apply_merges<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        own: Option<&str>,
    ) -> Result<bool, SyncError> {
        let mut into_own = false;
        for merge in std::mem::take(&mut self.merging) {
            let Some(target) = merge.into.clone().or_else(|| own.map(str::to_owned)) else {
                continue;
            };
            let from: Vec<SessionId> = merge
                .from
                .iter()
                .filter(|f| **f != target && self.manifests.contains_key(*f))
                .cloned()
                .collect();
            let mut joining: Vec<DocId> = Vec::new();
            for f in &from {
                for d in &self.manifests[f].1.docs {
                    if self.remote.contains_key(d) && !joining.contains(d) {
                        joining.push(d.clone());
                    }
                }
            }
            let is_own = Some(target.as_str()) == own;
            let mut manifest = match self.manifests.get(&target) {
                Some((_, m)) => m.clone(),
                // The attached session may have no documents yet.
                None if is_own => Manifest {
                    version: 1,
                    device: self.local_session.device.clone(),
                    ..Manifest::default()
                },
                // Gone meanwhile: nothing to merge into.
                None => continue,
            };
            for d in joining {
                if !manifest.docs.contains(&d) {
                    manifest.docs.push(d);
                }
            }
            if manifest.active.is_none() {
                manifest.active = manifest.docs.first().cloned();
            }
            manifest.updated_ms = platform.now_ms();
            if is_own {
                // Written with the tabs of this window, below; the documents
                // open in this same round.
                let rev = self
                    .manifests
                    .get(&target)
                    .map(|(rev, _)| rev.clone())
                    .unwrap_or_default();
                self.manifests.insert(target.clone(), (rev, manifest));
                into_own = true;
            } else {
                let mode_rev = self.remote_sessions.get(&target).map(|r| r.rev.clone());
                let mode = match &mode_rev {
                    Some(rev) => WriteMode::Update(rev),
                    None => WriteMode::Overwrite,
                };
                let bytes = serde_json::to_vec_pretty(&manifest).unwrap_or_default();
                match self
                    .store
                    .upload(platform, token, &manifest_path(&target), mode, &bytes)
                    .await
                {
                    Ok(meta) => {
                        if let Some((sid, remote)) = manifest_meta(&meta) {
                            self.manifests
                                .insert(sid.clone(), (remote.rev.clone(), manifest));
                            self.remote_sessions.insert(sid, remote);
                        }
                    }
                    // Written elsewhere meanwhile: again next round.
                    Err(e) if e.is_local_to_document() => {
                        self.merging.push(merge);
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            for f in from {
                self.store
                    .delete(platform, token, &session_folder(&f))
                    .await?;
                self.remote_sessions.remove(&f);
                self.manifests.remove(&f);
            }
        }
        Ok(into_own)
    }

    /// Removes the sessions of other windows that hold nothing: none of
    /// their documents is in the cloud any more, or (once their window was
    /// closed, or after a day without a change) every one is empty. Such
    /// sessions piled up and, on a device that had not seen them, opened
    /// as empty windows.
    async fn sweep_empty<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        own: Option<&str>,
    ) -> Result<(), SyncError> {
        const DAY_MS: u64 = 24 * 60 * 60 * 1000;
        let now = platform.now_ms();
        let empty: Vec<SessionId> = self
            .manifests
            .iter()
            .filter(|(sid, _)| Some(sid.as_str()) != own)
            .filter(|(_, (_, m))| {
                let age = now.saturating_sub(m.updated_ms);
                let present: Vec<&Remote> =
                    m.docs.iter().filter_map(|d| self.remote.get(d)).collect();
                age > EMPTY_GRACE_MS
                    && (present.is_empty()
                        || (present.iter().all(|r| r.size == 0) && (m.closed || age > DAY_MS)))
            })
            .map(|(sid, _)| sid.clone())
            .collect();
        for sid in empty {
            let docs = self.manifests[&sid].1.docs.clone();
            for doc in docs {
                let elsewhere = self
                    .manifests
                    .iter()
                    .any(|(other, (_, m))| *other != sid && m.docs.contains(&doc));
                let blank = self.remote.get(&doc).is_some_and(|r| r.size == 0);
                if blank && !elsewhere && !self.docs.contains_key(&doc) {
                    self.store
                        .delete(platform, token, &format!("/{doc}"))
                        .await?;
                    self.remote.remove(&doc);
                }
            }
            self.store
                .delete(platform, token, &session_folder(&sid))
                .await?;
            self.remote_sessions.remove(&sid);
            self.manifests.remove(&sid);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_are_recognised() {
        let meta = |path: &str| FileMeta {
            path_display: path.into(),
            path_lower: path.to_lowercase(),
            rev: "r".into(),
            content_hash: String::new(),
            size: 1,
        };
        assert_eq!(
            manifest_meta(&meta("/sessions/00ff/session.json")).map(|(s, _)| s),
            Some("00ff".into())
        );
        assert!(manifest_meta(&meta("/00ff/session.json")).is_none());
        assert!(manifest_meta(&meta("/sessions/00ff/other.json")).is_none());
        let mut sessions = BTreeMap::new();
        sessions.insert(
            "00ff".to_string(),
            manifest_meta(&meta("/sessions/00ff/session.json"))
                .unwrap()
                .1,
        );
        assert!(!deleted(&mut sessions, "/0a0b/x.txt"));
        assert!(deleted(&mut sessions, "/sessions/00ff/session.json"));
        assert!(sessions.is_empty());
        let old: Manifest = serde_json::from_str(r#"{"docs":["a"]}"#).unwrap();
        assert_eq!(old.version, 1);
    }
}
