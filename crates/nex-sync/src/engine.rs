//! The sync engine: compares the open documents with the app folder and
//! brings both to the same state.

use crate::auth::{self, PendingAuth, Tokens};
use crate::crypt;
use crate::dropbox::{self, Watched};
use crate::hash::hex;
use crate::merge::{merge_text, MAX_MERGE_BYTES};
use crate::platform::{HttpRequest, HttpResponse, Platform, Progress, Step, SyncError};
use crate::provider::{Client, Provider};
use crate::store::{Entry, FileMeta, Store, WriteMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod embedded;
mod encryption;
mod folders;
mod held;
mod sessions;
mod settings;
use embedded::Embedded;
pub use embedded::{LeftOut, MAX_EMBEDDED_BYTES};
use encryption::{Crypt, Next};
pub use encryption::{Encryption, MIN_PASSWORD_CHARS};
use folders::Folders;
pub(crate) use folders::CHANGED;
pub use folders::{FolderHere, FolderInfo, FolderState, LocalFolder};
pub use held::HeldFile;
use sessions::{LocalSession, Merge, Scope};
pub use sessions::{Manifest, SessionId, SessionInfo};
pub use settings::MAX_SETTING_BYTES;
use settings::{LocalSetting, SettingBase};

/// Identifies a document on every device: 16 hexadecimal digits, which is
/// also the name of its folder in Dropbox.
pub type DocId = String;

/// The most the size limit of synced files can be raised to: one upload
/// request of Dropbox ends at 150 MB.
pub const MAX_DOC_BYTES: usize = 150 * 1024 * 1024;

/// Larger files stay on the device unless the user raises the limit
/// ([`SyncEngine::set_max_doc_bytes`]): pictures and PDFs open in tabs too.
pub const DEFAULT_MAX_DOC_BYTES: usize = 20 * 1024 * 1024;

/// In the place of a revision in [`SyncEngine::closed`]: the hash of the
/// content, as the host knows it, follows.
const SEEN: &str = "seen:";

/// What the host has to do to its tabs after a sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Another device opened a document: open a tab for it.
    Open {
        id: DocId,
        name: String,
        bytes: Vec<u8>,
        /// The content this device and the cloud agreed on in an earlier
        /// run, if it was kept: a host that finds the document among its
        /// own tabs merges with it ([`merge_text`]).
        base: Option<Vec<u8>>,
        /// The file of a synced folder of this device that has the same
        /// name and content: what the document is here.
        file: Option<String>,
    },
    /// Another device changed a document: replace the content. When this
    /// device had changed other lines of it, `bytes` has both changes.
    Update {
        id: DocId,
        name: String,
        bytes: Vec<u8>,
        /// The content that `bytes` replaces, as the host last reported
        /// it. If the tab holds something else by now (the user went on
        /// typing), the host has to merge the two ([`merge_text`]) instead
        /// of losing it. `None` when it is not known (a large document).
        over: Option<Vec<u8>>,
    },
    /// Another device renamed a document ("Save As", "Rename").
    Rename { id: DocId, name: String },
    /// Another device closed a document: close the tab. The engine has
    /// already forgotten the document; a host that keeps the tab (because
    /// it has changes not saved to a local file) just leaves it untracked.
    Close { id: DocId },
    /// This device and another one changed the same lines of a document
    /// (or it cannot be merged). The local
    /// content won and was uploaded; `bytes` is the other version, which
    /// the host opens as a document of its own so that nothing is lost.
    Conflict {
        id: DocId,
        name: String,
        bytes: Vec<u8>,
    },
    /// Another device changed a settings file ([`SyncEngine::set_setting`]):
    /// write this content to it and apply it.
    Setting { name: String, bytes: Vec<u8> },
    /// A file that a document embeds ([`SyncEngine::set_embedded`]) arrived
    /// or changed, and is in its place: show it anew.
    Embedded { id: DocId, path: String },
    /// A file of a synced folder was changed here and on another device in
    /// a way that cannot be merged: this device's version is in `copy` now.
    FolderConflict {
        folder: String,
        path: String,
        copy: String,
    },
    /// A synced folder was removed from the cloud. Its files are still
    /// here, and are no longer synced: the host stops naming the folder.
    FolderGone { id: String, name: String },
}

#[derive(Debug, Default)]
pub struct SyncReport {
    pub actions: Vec<Action>,
    /// The first thing that went wrong. Actions gathered before it are
    /// valid and have to be applied.
    pub error: Option<SyncError>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub linked: bool,
    /// Documents with changes that are not in the cloud yet.
    pub pending: usize,
    /// Documents this device tracks.
    pub documents: usize,
    /// End of the last sync without an error, in milliseconds since 1970.
    pub last_sync_ms: Option<u64>,
    pub last_error: Option<String>,
    /// Files of synced folders, and embedded ones, that wait for the next round.
    pub files_left: usize,
    /// End-to-end encryption.
    pub encryption: Encryption,
    /// With encryption on: readable files in the cloud, which a device with
    /// an older version puts there ([`SyncEngine::encrypt_rest`]).
    pub unencrypted: usize,
    /// With encryption on: files that the cloud leaves out or has an old
    /// version of. Nothing is done with them until the user decides:
    /// [`SyncEngine::keep_held`] or [`SyncEngine::accept_held`].
    pub held: Vec<HeldFile>,
    /// The cloud keeps giving out an old record of the changes, or none.
    pub record_behind: bool,
    /// Linked, but nothing is synced: [`SyncEngine::set_paused`].
    pub paused: bool,
}

/// The state of a document in the cloud when this device last agreed
/// with it.
#[derive(Debug, Clone)]
struct Base {
    rev: String,
    hash: String,
    name: String,
    path: String,
}

#[derive(Debug)]
struct Doc {
    name: String,
    /// Content that still has to be uploaded.
    pending: Option<Vec<u8>>,
    /// Hash of the content the host has now, as the service would report
    /// it: with encryption, of the encrypted content.
    hash: String,
    /// The same without encryption, which is what the host knows.
    plain: String,
    base: Option<Base>,
    /// The content `base` stands for, which a merge starts from. Not kept
    /// for documents over [`MAX_MERGE_BYTES`].
    base_bytes: Option<Vec<u8>>,
    /// For a document tracked under an id it had before: the hash of the
    /// content this device and the cloud last agreed on, if known, as the
    /// host knows it (see `plain`).
    seen: Option<String>,
    /// Brought back by the host's session rather than opened by the user.
    restored: bool,
    too_large: bool,
}

impl Doc {
    /// Keeps the content that the cloud has too, in this run and for the
    /// next one.
    fn agreed_on<P: Platform>(&mut self, platform: &P, id: &str, bytes: Vec<u8>) {
        if bytes.len() <= MAX_MERGE_BYTES {
            platform.store_base(id, &bytes);
            self.base_bytes = Some(bytes);
        } else {
            platform.drop_base(Some(id));
            self.base_bytes = None;
        }
    }
}

#[derive(Debug, Clone)]
struct Remote {
    name: String,
    path: String,
    path_lower: String,
    rev: String,
    hash: String,
    size: u64,
}

impl Remote {
    fn from_meta(meta: &FileMeta) -> Option<(DocId, Remote)> {
        let mut parts = meta.path_display.strip_prefix('/')?.split('/');
        let (id, name) = (parts.next()?, parts.next()?);
        if parts.next().is_some()
            || id.is_empty()
            || name.is_empty()
            || sessions::is_folder(id)
            || settings::is_folder(id)
            || folders::is_folder(id)
        {
            return None;
        }
        let path_lower = if meta.path_lower.is_empty() {
            meta.path_display.to_lowercase()
        } else {
            meta.path_lower.clone()
        };
        Some((
            id.to_lowercase(),
            Remote {
                name: name.to_owned(),
                path: meta.path_display.clone(),
                path_lower,
                rev: meta.rev.clone(),
                hash: meta.content_hash.clone(),
                size: meta.size,
            },
        ))
    }

    fn base(&self) -> Base {
        Base {
            rev: self.rev.clone(),
            hash: self.hash.clone(),
            name: self.name.clone(),
            path: self.path.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    /// The service the link is with; older versions knew only Dropbox.
    #[serde(default)]
    provider: Provider,
    #[serde(default)]
    tokens: Option<Tokens>,
    #[serde(default)]
    pending_auth: Option<PendingAuth>,
    /// Documents closed here that may still be in the cloud: see
    /// [`SyncEngine::close`]. Kept across restarts, so that a close that
    /// had no chance to reach the cloud before the application quit still
    /// does at the next start.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    closed: BTreeMap<DocId, Option<String>>,
    /// The settings files as this device and the cloud last agreed on
    /// them, by lowercase name: see [`SyncEngine::set_setting`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    settings: BTreeMap<String, SettingBase>,
    /// The key the hashes of `settings` were made with, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings_key: Option<String>,
}

pub struct SyncEngine {
    client: Client,
    /// The cloud folder, in the service of `client`.
    store: Store,
    /// Which documents of the cloud this device opens.
    scope: Scope,
    /// What the host said about the window's session.
    local_session: LocalSession,
    /// Session manifests in the cloud, by session id.
    remote_sessions: BTreeMap<SessionId, Remote>,
    /// Their content, with the revision it was read at.
    manifests: BTreeMap<SessionId, (String, Manifest)>,
    /// Sessions the user removed, to delete at the next round.
    removing: BTreeSet<SessionId>,
    /// Documents the user closed, to delete from the cloud at the next
    /// round, with the revision of the cloud this device last agreed on
    /// (if it knew one): see [`close`](SyncEngine::close).
    closed: BTreeMap<DocId, Option<String>>,
    /// Sessions the user merged, to fold together at the next round.
    merging: Vec<Merge>,
    tokens: Option<Tokens>,
    pending_auth: Option<PendingAuth>,
    docs: BTreeMap<DocId, Doc>,
    remote: BTreeMap<DocId, Remote>,
    cursor: Option<String>,
    last_sync_ms: Option<u64>,
    last_error: Option<String>,
    /// Larger files are not synced.
    max_doc_bytes: usize,
    /// The open documents are synced ([`SyncEngine::set_documents`]).
    documents: bool,
    /// Nothing is synced for now ([`SyncEngine::set_paused`]).
    paused: bool,
    /// The settings files the host syncs, by name.
    settings: BTreeMap<String, LocalSetting>,
    /// Settings files in the cloud, by lowercase name.
    remote_settings: BTreeMap<String, Remote>,
    /// What this device and the cloud last agreed on, by lowercase name.
    settings_base: BTreeMap<String, SettingBase>,
    settings_key: Option<String>,
    /// The settings files taken from the cloud even when this device has
    /// none ([`SyncEngine::set_setting_scope`]).
    setting_scope: Vec<String>,
    /// Synced folders ([`SyncEngine::set_folders`]).
    folders: Folders,
    /// The files that documents embed ([`SyncEngine::set_embedded`]).
    embedded: Embedded,
    /// End-to-end encryption.
    crypt: Crypt,
}

/// A file name Dropbox accepts on every platform it syncs to.
fn clean_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while out.ends_with([' ', '.']) {
        out.pop();
    }
    let out = out.trim_start().to_owned();
    if out.is_empty() {
        "untitled".into()
    } else {
        out
    }
}

fn path_of(id: &str, name: &str) -> String {
    format!("/{id}/{name}")
}

impl SyncEngine {
    /// A Dropbox engine: see [`with_client`](Self::with_client).
    pub fn new(app_key: impl Into<String>, saved: Option<&str>) -> Self {
        Self::with_client(Client::dropbox(app_key), saved)
    }

    /// `saved` is what [`state_json`](Self::state_json) returned in the
    /// previous run; anything unreadable, or a link with another service,
    /// counts as "never linked".
    pub fn with_client(client: Client, saved: Option<&str>) -> Self {
        let mut saved: Saved = saved
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        if saved.provider != client.provider {
            saved = Saved::default();
        }
        let linked = saved.tokens.is_some();
        SyncEngine {
            store: Store::new(client.provider),
            client,
            scope: Scope::All,
            local_session: LocalSession::default(),
            remote_sessions: BTreeMap::new(),
            manifests: BTreeMap::new(),
            removing: BTreeSet::new(),
            closed: if linked {
                saved.closed
            } else {
                BTreeMap::new()
            },
            settings_base: if linked {
                saved.settings
            } else {
                BTreeMap::new()
            },
            settings_key: saved.settings_key,
            crypt: Crypt::default(),
            documents: true,
            paused: false,
            settings: BTreeMap::new(),
            remote_settings: BTreeMap::new(),
            setting_scope: Vec::new(),
            folders: Folders::default(),
            embedded: Embedded::default(),
            merging: Vec::new(),
            tokens: saved.tokens,
            pending_auth: saved.pending_auth,
            docs: BTreeMap::new(),
            remote: BTreeMap::new(),
            cursor: None,
            last_sync_ms: None,
            last_error: None,
            max_doc_bytes: DEFAULT_MAX_DOC_BYTES,
        }
    }

    /// The link to the account, to be stored where only the user reads it.
    /// It changes when an authorization starts or ends and when the link is
    /// removed.
    pub fn state_json(&self) -> String {
        serde_json::to_string(&Saved {
            provider: self.client.provider,
            tokens: self.tokens.clone(),
            pending_auth: self.pending_auth.clone(),
            closed: self.closed.clone(),
            settings: self.settings_base.clone(),
            settings_key: self.settings_key.clone(),
        })
        .unwrap_or_default()
    }

    pub fn is_linked(&self) -> bool {
        self.tokens.is_some()
    }

    pub fn status(&self) -> Status {
        Status {
            linked: self.is_linked(),
            pending: self
                .docs
                .iter()
                .filter(|(_, d)| !d.too_large && (d.pending.is_some() || d.base.is_none()))
                .filter(|(id, _)| !self.holds_doc(id))
                .count()
                + self.closed.len()
                + self.pending_settings(),
            documents: self.docs.len(),
            last_sync_ms: self.last_sync_ms,
            last_error: self.last_error.clone(),
            files_left: self.folders.left() + self.embedded.left,
            encryption: self.crypt.phase,
            unencrypted: self.unencrypted(),
            held: self.held_files(),
            record_behind: self.store.newest.is_behind(),
            paused: self.is_paused(),
        }
    }

    // ----- account ---------------------------------------------------------

    /// Starts linking and returns the page to open in a browser. With a
    /// redirect URI Dropbox sends the browser there with `code` and `state`
    /// in the query; without one it shows the code to the user.
    pub fn begin_authorize<P: Platform>(
        &mut self,
        platform: &P,
        redirect_uri: Option<&str>,
    ) -> String {
        let (url, pending) = auth::begin(platform, &self.client, redirect_uri);
        self.pending_auth = Some(pending);
        url
    }

    /// True while an authorization waits for its code.
    pub fn is_authorizing(&self) -> bool {
        self.pending_auth.is_some()
    }

    pub fn cancel_authorize(&mut self) {
        self.pending_auth = None;
    }

    /// Ends linking. `state` is the query parameter of the redirect (`None`
    /// when the user pasted the code); a wrong one is refused, because then
    /// the redirect does not answer the authorization this engine started.
    pub async fn finish_authorize<P: Platform>(
        &mut self,
        platform: &P,
        code: &str,
        state: Option<&str>,
    ) -> Result<(), SyncError> {
        let Some(pending) = self.pending_auth.clone() else {
            return Err(SyncError::Auth("no authorization was started".into()));
        };
        if state.is_some_and(|s| s != pending.state) {
            return Err(SyncError::Auth(
                "the authorization state does not match".into(),
            ));
        }
        if state.is_none() && pending.redirect_uri.is_some() {
            return Err(SyncError::Auth("the redirect carried no state".into()));
        }
        platform.progress(Progress::new(Step::SigningIn, 0, 0));
        let result = auth::finish(platform, &self.client, &pending, code).await;
        // A code is good for one attempt only, whatever the outcome; but a
        // request that never reached Dropbox may be repeated.
        if !matches!(result, Err(SyncError::Network(_))) {
            self.pending_auth = None;
        }
        self.tokens = Some(result?);
        self.paused = false;
        self.forget_cloud();
        self.last_error = None;
        Ok(())
    }

    /// The Dropbox app this engine links with (or the client id of the
    /// other services).
    pub fn app_key(&self) -> &str {
        &self.client.id
    }

    /// The service and application this engine links with.
    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn provider(&self) -> Provider {
        self.client.provider
    }

    /// The hash of a document's content without encryption, which
    /// [`agreed`](Self::agreed) gives and [`open_with_id`](Self::open_with_id)
    /// takes: [`Provider::content_hash`].
    pub fn content_hash(&self, bytes: &[u8]) -> String {
        self.client.provider.content_hash(bytes)
    }

    /// The hash the service reports for a document or a file of a folder
    /// with this content: with encryption, that of the encrypted content.
    fn cloud_hash(&self, bytes: &[u8]) -> String {
        self.store.hash(crypt::FILE, bytes)
    }

    /// Switches to another Dropbox app: [`set_client`](Self::set_client).
    pub async fn set_app_key<P: Platform>(&mut self, platform: &P, app_key: &str) {
        let client = Client {
            id: app_key.to_owned(),
            ..self.client.clone()
        };
        self.set_client(platform, client).await;
    }

    /// Switches to another service or application. A link belongs to the
    /// application it was made with (its tokens refresh only with that
    /// client, and each has its own folder), so an existing link is
    /// removed first and an authorization in progress is dropped.
    pub async fn set_client<P: Platform>(&mut self, platform: &P, client: Client) {
        if client == self.client {
            return;
        }
        if self.is_linked() || self.is_authorizing() {
            self.unlink(platform).await;
        }
        self.crypt = Crypt::default();
        if client.provider != self.client.provider {
            self.store = Store::new(client.provider);
            // Hashes of one service mean nothing to another.
            self.docs.clear();
        }
        self.client = client;
        self.show(None);
        self.last_error = None;
    }

    /// Removes the link. The documents stay open in the host and stay in
    /// Dropbox, where the other devices keep using them; the engine itself
    /// forgets them.
    pub async fn unlink<P: Platform>(&mut self, platform: &P) {
        if let Some(tokens) = self.tokens.take() {
            auth::revoke(platform, self.client.provider, &tokens).await;
        }
        platform.drop_base(None);
        platform.drop_newest();
        if let Some(host) = platform.folders() {
            host.drop_index(None);
        }
        self.pending_auth = None;
        self.paused = false;
        self.crypt = Crypt::default();
        self.unlinked();
        self.show(None);
    }

    /// Without a link nothing is tracked: what the user closes while
    /// unlinked must not be deleted from the cloud by a later link. The
    /// host reports its documents again when it is linked again.
    fn unlinked(&mut self) {
        self.forget_cloud();
        self.docs.clear();
        self.closed.clear();
        self.settings_base.clear();
    }

    /// Forgets what is known about the app folder; the local documents are
    /// then compared with it from scratch.
    fn forget_cloud(&mut self) {
        self.store.reset();
        self.crypt.forget_cloud();
        self.cursor = None;
        self.remote.clear();
        self.remote_sessions.clear();
        self.remote_settings.clear();
        self.folders.forget_cloud();
        self.embedded.clear_listing();
        self.manifests.clear();
        for doc in self.docs.values_mut() {
            doc.base = None;
        }
    }

    // ----- documents -------------------------------------------------------

    pub fn new_id<P: Platform>(platform: &P) -> DocId {
        let mut bytes = [0u8; 8];
        platform.random_bytes(&mut bytes);
        hex(&bytes)
    }

    /// Starts tracking a document the user opened or created here.
    pub fn open<P: Platform>(&mut self, platform: &P, name: &str, bytes: Vec<u8>) -> DocId {
        let id = Self::new_id(platform);
        self.open_with_id(&id, name, bytes, None);
        id
    }

    /// Tracks a document that had this id before, for example a file that
    /// is opened again or a tab that the host restored from its session.
    /// `seen` is the hash ([`content_hash`]) of the content this device and
    /// the cloud last agreed on, as [`agreed`](Self::agreed) reported it.
    /// It decides what happens when the cloud holds something else: if only
    /// the cloud changed since, its version is taken; if only this content
    /// changed, it is sent; if both did, or `seen` is unknown, both are
    /// kept ([`Action::Conflict`]).
    pub fn open_with_id(&mut self, id: &str, name: &str, bytes: Vec<u8>, seen: Option<&str>) {
        let hash = self.cloud_hash(&bytes);
        let plain = self.content_hash(&bytes);
        let too_large = bytes.len() > self.max_doc_bytes;
        // Opened again before the close reached the cloud.
        self.closed.remove(&id.to_lowercase());
        self.docs.insert(
            id.to_lowercase(),
            Doc {
                name: clean_name(name),
                pending: (!too_large).then_some(bytes),
                hash,
                plain,
                base: None,
                base_bytes: None,
                seen: seen.map(str::to_owned),
                restored: false,
                too_large,
            },
        );
    }

    /// Like [`open_with_id`](Self::open_with_id), for a tab that the host
    /// brought back from its session without the user asking for it. The
    /// difference shows when the document is no longer in the cloud: it was
    /// closed on another device meanwhile, and unless this content changed
    /// since `seen`, it is closed here as well ([`Action::Close`]) instead
    /// of being uploaded again.
    pub fn restore(&mut self, id: &str, name: &str, bytes: Vec<u8>, seen: Option<&str>) {
        self.open_with_id(id, name, bytes, seen);
        if let Some(doc) = self.docs.get_mut(&id.to_lowercase()) {
            doc.restored = true;
        }
    }

    /// Reports the current content. Cheap to call when nothing changed,
    /// and what makes applying [`Action::Update`] and reporting the result
    /// back harmless.
    pub fn update(&mut self, id: &str, bytes: Vec<u8>) {
        let Some(doc) = self.docs.get_mut(id) else {
            return;
        };
        let plain = self.client.provider.content_hash(&bytes);
        if plain == doc.plain {
            return;
        }
        doc.plain = plain;
        doc.hash = self.store.hash(crypt::FILE, &bytes);
        doc.too_large = bytes.len() > self.max_doc_bytes;
        // Changed back to what the cloud has: nothing to send.
        let agreed = doc.base.as_ref().is_some_and(|b| b.hash == doc.hash);
        doc.pending = (!doc.too_large && !agreed).then_some(bytes);
    }

    /// Stops tracking a document without closing it: it stays in the cloud
    /// and open on the other devices (the window changed session).
    pub fn forget(&mut self, id: &str) {
        self.docs.remove(id);
    }

    pub fn rename(&mut self, id: &str, name: &str) {
        if let Some(doc) = self.docs.get_mut(id) {
            doc.name = clean_name(name);
        }
    }

    /// The user closed the document: it leaves the cloud at the next sync,
    /// and no device opens it again. A document that another device
    /// changed after this one last saw it stays in the cloud (the change
    /// wins) and is opened again.
    ///
    /// The close is kept until it reached the cloud, across restarts too
    /// ([`state_json`](Self::state_json)): a document closed right before
    /// the application quit, or while offline, still leaves the cloud at
    /// the next start instead of coming back. It holds for a document the
    /// engine does not track as well, such as a tab the host's session
    /// restored that was closed before it was reported. Without a link
    /// nothing is deleted: what the user closes while unlinked stays in
    /// the cloud.
    pub fn close(&mut self, id: &str) {
        let id = id.to_lowercase();
        let doc = self.docs.remove(&id);
        if !self.is_linked() {
            return;
        }
        let seen = doc.as_ref().and_then(|d| d.seen.clone());
        let rev = doc.and_then(|d| d.base).map(|b| b.rev);
        // Until syncing goes on, other devices have all the time to change
        // it: without a revision, the content tells whether they did.
        let seen = seen.filter(|_| self.paused).map(|s| format!("{SEEN}{s}"));
        self.closed.insert(id, rev.or(seen));
    }

    /// The size limit of synced files, per file (at most [`MAX_DOC_BYTES`]).
    /// A larger file stays on the device that has it, and is not opened
    /// from the cloud.
    pub fn set_max_doc_bytes(&mut self, bytes: usize) {
        self.max_doc_bytes = bytes.clamp(1024, MAX_DOC_BYTES);
    }

    pub fn max_doc_bytes(&self) -> usize {
        self.max_doc_bytes
    }

    /// Whether the open documents and sessions are synced; on by default.
    /// Off, a round syncs only the settings files
    /// ([`set_setting`](Self::set_setting)): nothing is opened, uploaded or
    /// closed, and the documents reported meanwhile wait for it to be on
    /// again.
    pub fn set_documents(&mut self, on: bool) {
        self.documents = on;
    }

    pub fn documents(&self) -> bool {
        self.documents
    }

    /// Stops syncing for a while, or goes on with it. The link stays, and
    /// what the host reports meanwhile is kept: [`sync_once`](Self::sync_once)
    /// does nothing and asks the service for nothing until then. The next
    /// round after it brings both sides together, as after a time offline.
    /// A new link is not paused. The host remembers it between runs.
    pub fn set_paused(&mut self, on: bool) {
        self.paused = on;
    }

    pub fn is_paused(&self) -> bool {
        self.paused && self.is_linked()
    }

    pub fn is_tracked(&self, id: &str) -> bool {
        self.docs.contains_key(id)
    }

    /// The name the document has in the cloud, which differs from the one
    /// the host gave when that had characters Dropbox refuses.
    pub fn name(&self, id: &str) -> Option<&str> {
        self.docs.get(id).map(|d| d.name.as_str())
    }

    /// The documents that are the same here and in the cloud, with the
    /// hash of their content: what a host stores to pass as `seen` to
    /// [`open_with_id`](Self::open_with_id) in a later run.
    pub fn agreed(&self) -> Vec<(DocId, String)> {
        self.docs
            .iter()
            .filter(|(_, d)| d.base.as_ref().is_some_and(|b| b.hash == d.hash))
            .map(|(id, d)| (id.clone(), d.plain.clone()))
            .collect()
    }

    /// The request that the service answers as soon as something in the
    /// cloud folder changes after what this engine saw, or after a minute
    /// without a change ([`parse_watch`](Self::parse_watch) reads the
    /// answer). Only Dropbox has one; for the other services, and while
    /// nothing is linked or listed yet, the host looks on a timer.
    pub fn watch_request(&self) -> Option<HttpRequest> {
        if self.client.provider != Provider::Dropbox || !self.is_linked() || self.paused {
            return None;
        }
        self.cursor.as_deref().map(dropbox::watch_request)
    }

    /// What the answer to [`watch_request`](Self::watch_request) says.
    pub fn parse_watch(response: &HttpResponse) -> Watched {
        dropbox::parse_watch(response)
    }

    /// True when the next sync has something to send.
    pub fn has_pending(&self) -> bool {
        self.status().pending > 0
    }

    // ----- sync ------------------------------------------------------------

    /// One round: fetch what the other devices did, send what this one did.
    pub async fn sync_once<P: Platform>(&mut self, platform: &P) -> SyncReport {
        let mut report = SyncReport::default();
        if self.is_paused() {
            return report;
        }
        match self.run(platform, &mut report.actions).await {
            Ok(None) => {
                self.last_sync_ms = Some(platform.now_ms());
                self.last_error = None;
            }
            Ok(Some(e)) | Err(e) => {
                self.last_error = Some(e.message(self.client.provider));
                report.error = Some(e);
            }
        }
        report
    }

    async fn token<P: Platform>(&mut self, platform: &P) -> Result<String, SyncError> {
        let Some(tokens) = &mut self.tokens else {
            return Err(SyncError::NotLinked);
        };
        if tokens.expires_at_ms < platform.now_ms() + 60_000 {
            platform.progress(Progress::new(Step::Connecting, 0, 0));
            if let Err(e) = auth::refresh(platform, &self.client, tokens).await {
                if matches!(e, SyncError::Auth(_)) {
                    // The user removed the app in Dropbox.
                    self.tokens = None;
                    platform.drop_base(None);
                    platform.drop_newest();
                    if let Some(host) = platform.folders() {
                        host.drop_index(None);
                    }
                    self.unlinked();
                }
                return Err(e);
            }
        }
        Ok(self
            .tokens
            .as_ref()
            .map(|t| t.access_token.clone())
            .unwrap_or_default())
    }

    /// Returns the first error that concerned a single document; errors
    /// that stop the whole round are the `Err`.
    async fn run<P: Platform>(
        &mut self,
        platform: &P,
        actions: &mut Vec<Action>,
    ) -> Result<Option<SyncError>, SyncError> {
        let token = self.token(platform).await?;
        let result = async {
            loop {
                self.pull(platform, &token).await?;
                match self.check_encryption(platform, &token).await? {
                    Next::Sync => break,
                    Next::Again => {}
                    // Nothing is synced until the key is here, or while
                    // everything in the cloud is being encrypted.
                    Next::Wait => return Ok(None),
                }
            }
            self.look_for_old(platform, &token).await?;
            let mut first = self.sync_settings(platform, &token, actions).await?;
            if !self.documents {
                self.sync_folders(platform, &token, actions).await?;
                self.sync_rest(platform, &token).await?;
                return Ok(first);
            }
            // Closed documents leave the cloud before the session's manifest
            // is written without them: a document in the cloud that no
            // session lists counts as one of an older version, which every
            // window opens.
            if let Some(e) = self.delete_closed(platform, &token).await? {
                first.get_or_insert(e);
            }
            // Sessions next: they decide which documents are opened, and
            // a session lists a new document before the document exists.
            if let Some(e) = self.sync_sessions(platform, &token).await? {
                first.get_or_insert(e);
            }
            let ids: BTreeSet<DocId> = self
                .docs
                .keys()
                .chain(self.remote.keys())
                .cloned()
                .collect();
            let missing: Vec<(String, u64)> = ids
                .iter()
                .filter(|id| !self.docs.contains_key(*id) && !self.holds_doc(id))
                .filter_map(|id| self.to_open(id))
                .map(|r| (r.path.clone(), r.size))
                .collect();
            let to_do = |doc: &Doc| !doc.too_large && doc.pending.is_some();
            let total = missing.len() + self.docs.values().filter(|d| to_do(d)).count();
            let ahead = self
                .store
                .fetch_ahead(
                    platform,
                    token.as_str(),
                    missing.into_iter(),
                    Step::Documents,
                    total,
                )
                .await;
            let mut done = 0;
            for id in ids {
                if self.holds_doc(&id) {
                    continue;
                }
                if match self.docs.get(&id) {
                    Some(doc) => to_do(doc),
                    None => self.to_open(&id).is_some(),
                } {
                    platform.progress(Progress::new(Step::Documents, done.max(ahead), total));
                    done += 1;
                }
                match self.reconcile(platform, &token, &id, actions).await {
                    Ok(()) => {}
                    Err(e) if e.is_local_to_document() => {
                        first.get_or_insert(e);
                    }
                    Err(e) => return Err(e),
                }
            }
            if let Some(e) = self.sync_embedded(platform, &token, actions).await? {
                first.get_or_insert(e);
            }
            // Last: they can take long.
            self.sync_folders(platform, &token, actions).await?;
            self.sync_rest(platform, &token).await?;
            Ok(first)
        }
        .await;
        // What was done is recorded even if the round stopped halfway: the
        // other devices wait for it.
        let result = match (self.record_changes(platform, &token).await, result) {
            (Err(e), Ok(None)) => Ok(Some(e)),
            (_, result) => result,
        };
        if let Err(SyncError::Auth(_)) = &result {
            // The access token was refused: get a new one next time.
            if let Some(tokens) = &mut self.tokens {
                tokens.expires_at_ms = 0;
            }
        }
        result
    }

    async fn pull<P: Platform>(&mut self, platform: &P, token: &str) -> Result<(), SyncError> {
        let mut listed = 0;
        loop {
            if self.cursor.is_none() {
                self.remote.clear();
                self.remote_sessions.clear();
                self.remote_settings.clear();
                self.folders.clear_listing();
                self.embedded.clear_listing();
                platform.progress(Progress::new(Step::Listing, 0, 0));
            }
            let page = match self
                .store
                .list(platform, token, self.cursor.as_deref())
                .await
            {
                Err(e) if self.cursor.is_some() && e.is_conflict("reset") => {
                    // Dropbox dropped the cursor: list everything again.
                    self.cursor = None;
                    continue;
                }
                other => other?,
            };
            listed += page.entries.len();
            if page.has_more {
                platform.progress(Progress::new(Step::Listing, listed, 0));
            }
            for entry in page.entries {
                match entry {
                    Entry::File(meta) => {
                        if let Some((sid, remote)) = sessions::manifest_meta(&meta) {
                            self.remote_sessions.insert(sid, remote);
                        } else if let Some((name, remote)) = settings::setting_meta(&meta) {
                            self.remote_settings.insert(name, remote);
                        } else if self.folders.listed(&meta) {
                            // (a file of a synced folder)
                        } else if self.embedded.listed(&meta) {
                            // (a file that a document embeds)
                        } else if let Some((id, remote)) = Remote::from_meta(&meta) {
                            self.remote.insert(id, remote);
                        }
                    }
                    Entry::Deleted(path) => {
                        if sessions::deleted(&mut self.remote_sessions, &path)
                            || settings::deleted(&mut self.remote_settings, &path)
                            || self.folders.deleted(&path)
                        {
                            continue;
                        }
                        self.embedded.deleted(&path);
                        let mut parts = path.trim_start_matches('/').split('/');
                        let id = parts.next().unwrap_or_default();
                        let gone = match (parts.next(), parts.next()) {
                            (None, _) => true,
                            (Some(_), None) => {
                                self.remote.get(id).is_some_and(|r| r.path_lower == path)
                            }
                            _ => false,
                        };
                        if gone {
                            self.remote.remove(id);
                        }
                    }
                }
            }
            self.cursor = Some(page.cursor);
            if !page.has_more {
                return Ok(());
            }
        }
    }

    async fn reconcile<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
        actions: &mut Vec<Action>,
    ) -> Result<(), SyncError> {
        let remote = self.remote.get(id).cloned();
        let Some(doc) = self.docs.get(id) else {
            // Open on another device, not here yet.
            let Some(remote) = self.to_open(id).cloned() else {
                return Ok(());
            };
            let base = platform.load_base(id);
            let (name, bytes) = self.fetch(platform, token, id, &remote).await?;
            let hash = self.cloud_hash(&bytes);
            let file = self.folder_file(platform, &name, &hash);
            actions.push(Action::Open {
                id: id.to_owned(),
                name,
                bytes,
                base,
                file,
            });
            return Ok(());
        };

        if doc.too_large {
            return Ok(());
        }

        let Some(remote) = remote else {
            return match &doc.base {
                // Closed on another device and untouched here since.
                Some(base) if base.hash == doc.hash => {
                    self.docs.remove(id);
                    platform.drop_base(Some(id));
                    actions.push(Action::Close { id: id.to_owned() });
                    Ok(())
                }
                // The same, noticed after a restart.
                None if doc.restored && doc.seen.as_deref() == Some(doc.plain.as_str()) => {
                    self.docs.remove(id);
                    platform.drop_base(Some(id));
                    actions.push(Action::Close { id: id.to_owned() });
                    Ok(())
                }
                // Closed there while encryption was turned on or off, and too
                // large for its content to be kept here: it waits for its
                // next change.
                None if doc.pending.is_none() => {
                    if let Some(doc) = self.docs.get_mut(id) {
                        doc.too_large = true;
                    }
                    Ok(())
                }
                // New here, or closed there while changed here: the
                // change wins.
                _ => self.push(platform, token, id, None).await,
            };
        };

        // Renamed on another device and not here: take the name over.
        if let Some(base) = &doc.base {
            if remote.name != base.name && doc.name == base.name {
                let doc = self.docs.get_mut(id).expect("checked above");
                doc.name = remote.name.clone();
                if let Some(base) = &mut doc.base {
                    base.name = remote.name.clone();
                    base.path = remote.path.clone();
                }
                actions.push(Action::Rename {
                    id: id.to_owned(),
                    name: remote.name.clone(),
                });
            }
        }
        let seen = self.seen(platform, id);
        let doc = &self.docs[id];

        match doc.base.clone() {
            None => {
                // Tracked under a known id, state of the cloud unknown.
                if remote.hash == doc.hash {
                    self.agree(platform, id, &remote, true);
                    Ok(())
                } else if seen.as_deref() == Some(remote.hash.as_str()) {
                    // The cloud still has what this device saw last.
                    if let Some(doc) = self.docs.get_mut(id) {
                        doc.base = Some(remote.base());
                    }
                    let kept = self.ancestor(platform, id, &remote.hash);
                    if let Some(doc) = self.docs.get_mut(id) {
                        doc.base_bytes = kept;
                    }
                    self.reconcile_known(platform, token, id).await
                } else if seen.as_deref() == Some(doc.hash.as_str()) {
                    self.take(platform, token, id, &remote, actions).await
                } else {
                    self.conflict(platform, token, id, &remote, actions).await
                }
            }
            Some(base) if base.rev == remote.rev => self.reconcile_known(platform, token, id).await,
            Some(base) => {
                // Changed in the cloud.
                if remote.hash == doc.hash {
                    let renamed_here = doc.name != base.name;
                    self.agree(platform, id, &remote, renamed_here);
                    Ok(())
                } else if doc.hash == base.hash {
                    self.take(platform, token, id, &remote, actions).await
                } else {
                    self.conflict(platform, token, id, &remote, actions).await
                }
            }
        }
    }

    /// A document of the cloud that is not open here and has to be.
    fn to_open(&self, id: &str) -> Option<&Remote> {
        let remote = self.remote.get(id)?;
        let opens = remote.size as usize <= self.max_doc_bytes
            && self.wanted(id)
            && !self.closed.contains_key(id);
        opens.then_some(remote)
    }

    /// Deletes what was closed here from the cloud. A document another
    /// device changed after this one last saw it stays: the change wins,
    /// and it is opened again.
    async fn delete_closed<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
    ) -> Result<Option<SyncError>, SyncError> {
        let mut first = None;
        for (id, rev) in self.closed.clone() {
            let held = self.holds_doc(&id);
            if held && !self.remote.contains_key(&id) {
                // It is gone from the cloud, and now it should be.
                self.store.newest.deleted(&format!("/{id}"));
            }
            let same = |remote: &Remote| match rev.as_deref() {
                None => true,
                Some(rev) => match rev.strip_prefix(SEEN) {
                    Some(seen) => self.has_seen(platform, &id, seen, &remote.hash),
                    None => rev == remote.rev,
                },
            };
            let delete = self.remote.get(&id).is_some_and(|r| held || same(r));
            if delete {
                match self.store.delete(platform, token, &format!("/{id}")).await {
                    Ok(()) => {
                        self.remote.remove(&id);
                        self.embedded.deleted(&format!("/{id}"));
                    }
                    Err(e) if e.is_local_to_document() => {
                        first.get_or_insert(e);
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            self.closed.remove(&id);
            platform.drop_base(Some(&id));
        }
        Ok(first)
    }

    /// The cloud has the revision this device knows: send a new name and
    /// new content, if there are any.
    async fn reconcile_known<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
    ) -> Result<(), SyncError> {
        let doc = &self.docs[id];
        let Some(base) = doc.base.clone() else {
            return Ok(());
        };
        if doc.name != base.name {
            let to = path_of(id, &doc.name);
            let meta = self.store.rename(platform, token, &base.path, &to).await?;
            let hash = base.hash.clone();
            self.adopt_meta(id, &meta);
            if let Some(base) = self.docs.get_mut(id).and_then(|d| d.base.as_mut()) {
                // A move does not change the content.
                base.hash = hash;
            }
        }
        let doc = &self.docs[id];
        match &doc.base {
            Some(base) if doc.hash != base.hash => {
                let rev = base.rev.clone();
                self.push(platform, token, id, Some(&rev)).await
            }
            _ => Ok(()),
        }
    }

    /// Both sides have the same content: remember the cloud's revision.
    /// A name given here in the meantime is kept and sent by the next
    /// round.
    fn agree<P: Platform>(&mut self, platform: &P, id: &str, remote: &Remote, keep_name: bool) {
        if let Some(doc) = self.docs.get_mut(id) {
            doc.base = Some(remote.base());
            if let Some(bytes) = doc.pending.take() {
                doc.agreed_on(platform, id, bytes);
            }
            doc.seen = None;
            if !keep_name {
                doc.name = remote.name.clone();
            }
        }
    }

    /// The content with this hash that this device and the cloud last
    /// agreed on, if it was kept.
    fn ancestor<P: Platform>(&self, platform: &P, id: &str, hash: &str) -> Option<Vec<u8>> {
        let doc = self.docs.get(id)?;
        doc.base_bytes
            .clone()
            .or_else(|| platform.load_base(id))
            .filter(|b| self.cloud_hash(b) == hash)
    }

    /// The content this device and the cloud last agreed on, as `hash`
    /// names it. The host only knows its hash without encryption.
    fn seen<P: Platform>(&self, platform: &P, id: &str) -> Option<String> {
        let doc = self.docs.get(id)?;
        let seen = doc.seen.as_ref()?;
        if self.store.key_id().is_none() {
            return Some(seen.clone());
        }
        if *seen == doc.plain {
            return Some(doc.hash.clone());
        }
        let is_it = |b: &Vec<u8>| self.content_hash(b) == *seen;
        let kept = doc.base_bytes.clone().filter(is_it);
        let bytes = kept.or_else(|| platform.load_base(id).filter(is_it))?;
        Some(self.cloud_hash(&bytes))
    }

    /// Whether the cloud's content with the hash `there` is the one that the
    /// host knows as `seen`. False when that cannot be told.
    fn has_seen<P: Platform>(&self, platform: &P, id: &str, seen: &str, there: &str) -> bool {
        if self.store.key_id().is_none() {
            return seen == there;
        }
        let kept = platform.load_base(id);
        kept.is_some_and(|b| self.content_hash(&b) == seen && self.cloud_hash(&b) == there)
    }

    fn adopt_meta(&mut self, id: &str, meta: &FileMeta) {
        let Some((_, remote)) = Remote::from_meta(meta) else {
            return;
        };
        if let Some(doc) = self.docs.get_mut(id) {
            doc.base = Some(remote.base());
        }
        self.remote.insert(id.to_owned(), remote);
    }

    /// Downloads a document and records it as in agreement with the cloud.
    async fn fetch<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
        remote: &Remote,
    ) -> Result<(String, Vec<u8>), SyncError> {
        let (meta, bytes) = match self.store.download(platform, token, &remote.path).await {
            Err(e) if e.is_conflict("not_found") => {
                // Closed elsewhere a moment ago; the next round sees it.
                self.remote.remove(id);
                return Err(e);
            }
            other => other?,
        };
        let remote = Remote::from_meta(&meta)
            .map(|(_, r)| r)
            .unwrap_or_else(|| remote.clone());
        let mut doc = Doc {
            name: remote.name.clone(),
            pending: None,
            // The hash of the bytes the host receives, whatever the
            // metadata says.
            hash: self.cloud_hash(&bytes),
            plain: self.content_hash(&bytes),
            base: Some(remote.base()),
            base_bytes: None,
            seen: None,
            restored: false,
            too_large: false,
        };
        doc.agreed_on(platform, id, bytes.clone());
        self.docs.insert(id.to_owned(), doc);
        let name = remote.name.clone();
        self.remote.insert(id.to_owned(), remote);
        Ok((name, bytes))
    }

    /// The cloud is newer and this device has nothing to lose.
    async fn take<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
        remote: &Remote,
        actions: &mut Vec<Action>,
    ) -> Result<(), SyncError> {
        let over = self.last_reported(platform, id);
        let before = self.docs.get(id).map(|d| (d.name.clone(), d.plain.clone()));
        let (name, bytes) = self.fetch(platform, token, id, remote).await?;
        if before.is_some_and(|(n, plain)| n == name && plain == self.content_hash(&bytes)) {
            // Nothing new: only its hash was not known.
            return Ok(());
        }
        self.embedded.stale(id);
        actions.push(Action::Update {
            id: id.to_owned(),
            name,
            bytes,
            over,
        });
        Ok(())
    }

    /// The content of a document as the host last reported it.
    pub(super) fn last_reported<P: Platform>(&self, platform: &P, id: &str) -> Option<Vec<u8>> {
        let doc = self.docs.get(id)?;
        match &doc.pending {
            Some(bytes) if bytes.len() <= MAX_MERGE_BYTES => Some(bytes.clone()),
            Some(_) => None,
            None => self.ancestor(platform, id, &doc.hash),
        }
    }

    /// Both sides changed. Changes of different lines are put together;
    /// otherwise the cloud's version is handed to the host and the local
    /// one put in its place.
    async fn conflict<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
        remote: &Remote,
        actions: &mut Vec<Action>,
    ) -> Result<(), SyncError> {
        let (meta, bytes) = self.store.download(platform, token, &remote.path).await?;
        let theirs = Remote::from_meta(&meta)
            .map(|(_, r)| r)
            .unwrap_or_else(|| remote.clone());
        let plain = self.content_hash(&bytes);
        if let Some(doc) = self.docs.get(id) {
            // The hash of the content did not tell, but the content does.
            let same = doc.plain == plain;
            if same || (doc.base.is_none() && doc.seen.as_ref() == Some(&plain)) {
                let hash = self.cloud_hash(&bytes);
                let doc = self.docs.get_mut(id).expect("checked above");
                if same {
                    doc.hash = hash.clone();
                    doc.pending = None;
                }
                doc.base = Some(Base {
                    hash,
                    ..theirs.base()
                });
                doc.agreed_on(platform, id, bytes);
                doc.seen = None;
                self.remote.insert(id.to_owned(), theirs);
                return self.reconcile_known(platform, token, id).await;
            }
        }
        let agreed = self.docs.get(id).and_then(|doc| {
            let base = doc.base.as_ref().map(|b| b.hash.clone());
            let hash = base.or_else(|| self.seen(platform, id))?;
            self.ancestor(platform, id, &hash)
        });
        let ours = self.last_reported(platform, id);
        let merged = agreed
            .zip(ours.as_ref())
            .and_then(|(base, ours)| merge_text(&base, ours, &bytes))
            .filter(|m| m.len() <= self.max_doc_bytes);
        if let Some(merged) = merged {
            let hash = self.cloud_hash(&merged);
            let merged_plain = self.content_hash(&merged);
            let theirs_hash = self.cloud_hash(&bytes);
            self.remote.insert(id.to_owned(), theirs.clone());
            let Some(doc) = self.docs.get_mut(id) else {
                return Ok(());
            };
            // From here on this is a local change of the cloud's version.
            // Should sending it fail, the next round tries again.
            doc.base = Some(Base {
                hash: theirs_hash.clone(),
                ..theirs.base()
            });
            doc.agreed_on(platform, id, bytes);
            doc.seen = None;
            doc.pending = (hash != theirs_hash).then(|| merged.clone());
            doc.hash = hash;
            doc.plain = merged_plain;
            if ours.as_ref() != Some(&merged) {
                self.embedded.stale(id);
                actions.push(Action::Update {
                    id: id.to_owned(),
                    name: doc.name.clone(),
                    bytes: merged,
                    over: ours,
                });
            }
            return self.reconcile_known(platform, token, id).await;
        }
        // Handed over first: if the upload fails, the next round finds this
        // version known and replaces it.
        actions.push(Action::Conflict {
            id: id.to_owned(),
            name: theirs.name.clone(),
            bytes,
        });
        // Replace exactly the version that was downloaded: if yet another
        // change arrives in between, the upload fails and the next round
        // deals with it, instead of overwriting something nobody kept.
        if let Some(doc) = self.docs.get_mut(id) {
            doc.base = Some(Base {
                // The local content is not the cloud's, and saying so keeps
                // the document pending should the upload fail.
                hash: String::new(),
                ..theirs.base()
            });
        }
        self.remote.insert(id.to_owned(), theirs.clone());
        if theirs.name != self.docs[id].name {
            let to = path_of(id, &self.docs[id].name);
            let meta = self
                .store
                .rename(platform, token, &theirs.path, &to)
                .await?;
            let hash = String::new();
            self.adopt_meta(id, &meta);
            if let Some(base) = self.docs.get_mut(id).and_then(|d| d.base.as_mut()) {
                base.hash = hash;
            }
        }
        let rev = self.docs[id]
            .base
            .as_ref()
            .map(|b| b.rev.clone())
            .unwrap_or_default();
        self.push(platform, token, id, Some(&rev)).await
    }

    /// Uploads the local content, over revision `over` or as a new file.
    async fn push<P: Platform>(
        &mut self,
        platform: &P,
        token: &str,
        id: &str,
        over: Option<&str>,
    ) -> Result<(), SyncError> {
        let doc = &self.docs[id];
        let Some(bytes) = &doc.pending else {
            // Nothing to send: the host has to report the content again
            // (it does at its next change).
            return Ok(());
        };
        let path = path_of(id, &doc.name);
        let mode = match over {
            Some(rev) => WriteMode::Update(rev),
            None => WriteMode::Overwrite,
        };
        let sent = doc.hash.clone();
        let meta = self
            .store
            .upload(platform, token, &path, mode, bytes)
            .await?;
        self.adopt_meta(id, &meta);
        if let Some(doc) = self.docs.get_mut(id) {
            if let Some(base) = &mut doc.base {
                base.hash = sent;
            }
            if let Some(bytes) = doc.pending.take() {
                doc.agreed_on(platform, id, bytes);
            }
            doc.seen = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("a/b\\c:d.txt"), "a_b_c_d.txt");
        assert_eq!(clean_name("notes. "), "notes");
        assert_eq!(clean_name("  "), "untitled");
        assert_eq!(clean_name("new 1"), "new 1");
    }
}
