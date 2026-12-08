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
use crate::dropbox::{self, FileMeta, WriteMode};
use crate::platform::{Platform, SyncError};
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
}

fn one() -> u32 {
    1
}

impl Manifest {
    /// Equal but for the time of writing.
    fn same(&self, other: &Manifest) -> bool {
        self.device == other.device && self.docs == other.docs && self.active == other.active
    }
}

/// A session as a session picker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub device: String,
    pub updated_ms: u64,
    /// The documents that are in the cloud, in tab order, with their names.
    pub docs: Vec<(DocId, String)>,
    pub active: Option<DocId>,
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
        self.local_session = LocalSession {
            order,
            active,
            device: device.to_owned(),
        };
    }

    /// Deletes a session and its documents from the cloud at the next sync
    /// (the user chose so in a session picker). Documents open in this
    /// window are kept.
    pub fn remove_session(&mut self, session: &str) {
        self.removing.insert(session.to_lowercase());
    }

    /// The sessions in the cloud that have documents, most recent first.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        let mut out: Vec<SessionInfo> = self
            .manifests
            .iter()
            .filter(|(sid, _)| !self.removing.contains(*sid))
            .map(|(sid, (_, m))| SessionInfo {
                id: sid.clone(),
                device: m.device.clone(),
                updated_ms: m.updated_ms,
                docs: m
                    .docs
                    .iter()
                    .filter_map(|d| Some((d.clone(), self.remote.get(d)?.name.clone())))
                    .collect(),
                active: m.active.clone(),
            })
            .filter(|s| !s.docs.is_empty())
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
                    dropbox::delete(platform, token, &format!("/{doc}")).await?;
                    self.remote.remove(&doc);
                }
            }
            dropbox::delete(platform, token, &session_folder(&sid)).await?;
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
        for (sid, remote) in changed {
            match dropbox::download(platform, token, &remote.path).await {
                Ok((meta, bytes)) => {
                    let manifest = serde_json::from_slice(&bytes).unwrap_or_default();
                    self.manifests.insert(sid, (meta.rev, manifest));
                }
                Err(e) if e.is_conflict("not_found") => {
                    self.remote_sessions.remove(&sid);
                }
                Err(e) => return Err(e),
            }
        }
        let remote_sessions = &self.remote_sessions;
        self.manifests
            .retain(|sid, _| remote_sessions.contains_key(sid));

        let Scope::Session(sid) = self.scope.clone() else {
            return Ok(None);
        };
        // The tabs here, then what other devices added and is not here yet.
        let open = |d: &DocId| self.docs.get(d).is_some_and(|doc| !doc.closing);
        let mut docs: Vec<DocId> = Vec::new();
        for d in self.local_session.order.iter().chain(self.docs.keys()) {
            if open(d) && !docs.contains(d) {
                docs.push(d.clone());
            }
        }
        if let Some((_, theirs)) = self.manifests.get(&sid) {
            for d in &theirs.docs {
                if !docs.contains(d) && !self.docs.contains_key(d) && self.remote.contains_key(d) {
                    docs.push(d.clone());
                }
            }
        }
        if docs.is_empty() {
            // Every document is closed: the session ends.
            if self.remote_sessions.contains_key(&sid) {
                match dropbox::delete(platform, token, &session_folder(&sid)).await {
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
        };
        if self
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
        match dropbox::upload(platform, token, &manifest_path(&sid), mode, &bytes).await {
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
