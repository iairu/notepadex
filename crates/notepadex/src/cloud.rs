//! Cloud sync of the open documents, with Dropbox, Google Drive or
//! OneDrive (see the `nex-sync` crate): this
//! module mirrors the tabs into the sync engine and applies what the other
//! devices did to the tabs.
//!
//! * A tab is tracked as soon as it has a file or some text; an untouched
//!   "new 1" is nobody's work and stays local.
//! * Closing a tab closes the document everywhere. Quitting does not.
//! * A document closed on another device closes here too, unless it has
//!   changes that are saved nowhere on this device: then the tab stays.

use crate::app::{App, Tab};
use icons::Icon;
use nex_core::{decode, Document, Encoding};
use nex_sync::host::{Command, Event, Host};
use nex_sync::{merge_text, Action, Client, DocId, Provider, SessionId, SessionInfo, Status};

mod encryption;
#[cfg(not(target_arch = "wasm32"))]
mod folders;
mod icons;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use folders::file_changed;
mod sessions;
#[cfg(not(target_arch = "wasm32"))]
pub use sessions::device_name;
pub(crate) use sessions::{ago, now_ms};
mod settings;
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

/// Pseudo command: Settings > Cloud Sync...
pub const CMD_CLOUD_SYNC: i32 = 900_000;
pub const CLOUD_SYNC_TITLE: &str = "Cloud Sync...";
/// Pseudo command: Settings > Synced Sessions...
pub const CMD_CLOUD_SESSIONS: i32 = 900_001;
pub const CLOUD_SESSIONS_TITLE: &str = "Synced Sessions...";

/// The app key of the "NotepadEX" Dropbox app. It is public by design: the
/// link uses PKCE and no secret. Can be replaced at build time and, on the
/// desktop, at run time, with `NOTEPADEX_DROPBOX_APP_KEY`, and by the user
/// with an app of their own (Settings > Cloud Sync... > Your own Dropbox
/// app), which lifts the limit of linked users of an app in development.
const DEFAULT_APP_KEY: Option<&str> = Some("4kjc4022n26oapc");

/// Where the key of the user's own Dropbox app is kept (configuration
/// folder on the desktop, `localStorage` in the web app).
const OWN_KEY_NAME: &str = "dropbox-app-key";

/// Where the service the user picked is kept.
const PROVIDER_NAME: &str = "cloud-provider";

/// The OAuth client of Google Drive and OneDrive that a build comes with,
/// if any: set at build time with these variables (desktop builds take a
/// Google "Desktop app" client, the web app a "Web application" one), and
/// on the desktop at run time too. Without one, the user registers a
/// client of their own (Settings > Cloud Sync...).
const GOOGLE_ID_VAR: &str = "NOTEPADEX_GOOGLE_CLIENT_ID";
const GOOGLE_SECRET_VAR: &str = "NOTEPADEX_GOOGLE_CLIENT_SECRET";
const ONEDRIVE_ID_VAR: &str = "NOTEPADEX_ONEDRIVE_CLIENT_ID";

/// Seconds without typing before a change is sent.
const QUIET: f64 = 1.0;
/// Seconds between two looks at what the other devices did. (Dropbox says
/// by itself when something changed: [`Event::Changed`].)
const POLL: f64 = 8.0;
/// The same with a service that cannot say so, while the window is used.
const POLL_FOCUSED: f64 = 3.0;
const POLL_AFTER_ERROR: f64 = 30.0;

/// Where the key in use comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KeySource {
    /// `NOTEPADEX_DROPBOX_APP_KEY` (or the Google and OneDrive variables)
    /// in the environment (desktop).
    Environment,
    /// The user's own app.
    Own,
    /// The key this build came with.
    BuiltIn,
}

/// A variable of the environment, on the desktop.
fn env_var(name: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(value) = std::env::var(name) {
        if !value.trim().is_empty() {
            return Some(value.trim().to_owned());
        }
    }
    let _ = name;
    None
}

fn env_key() -> Option<String> {
    env_var("NOTEPADEX_DROPBOX_APP_KEY")
}

fn built_in(value: Option<&'static str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

fn built_in_key() -> Option<String> {
    option_env!("NOTEPADEX_DROPBOX_APP_KEY")
        .or(DEFAULT_APP_KEY)
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_owned)
}

/// The key of the user's own app, if they set one.
fn own_key() -> Option<String> {
    Host::load(OWN_KEY_NAME)
        .and_then(|t| serde_json::from_str::<String>(&t).ok())
        .map(|k| k.trim().to_owned())
        .filter(|k| valid_app_key(k))
}

fn save_own_key(key: Option<&str>) {
    let text = serde_json::to_string(&key.unwrap_or_default()).unwrap_or_default();
    Host::save(OWN_KEY_NAME, &text);
}

/// The service the user picked; Dropbox until they pick another.
fn load_provider() -> Provider {
    Host::load(PROVIDER_NAME)
        .and_then(|t| Provider::from_key(&t))
        .unwrap_or_default()
}

fn save_provider(provider: Provider) {
    Host::save(PROVIDER_NAME, provider.key());
}

/// Where the user's own client of a service is kept.
fn own_client_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Dropbox => OWN_KEY_NAME,
        Provider::GoogleDrive => "google-drive-client",
        Provider::OneDrive => "onedrive-client",
    }
}

fn own_client(provider: Provider) -> Option<Client> {
    if provider == Provider::Dropbox {
        return own_key().map(Client::dropbox);
    }
    let text = Host::load(own_client_name(provider))?;
    let client: Client = serde_json::from_str(&text).ok()?;
    (client.provider == provider && valid_client_id(provider, &client.id)).then_some(client)
}

/// `None` goes back to the client the build comes with.
fn save_own_client(provider: Provider, client: Option<&Client>) {
    if provider == Provider::Dropbox {
        save_own_key(client.map(|c| c.id.as_str()));
        return;
    }
    let text = client
        .and_then(|c| serde_json::to_string(c).ok())
        .unwrap_or_default();
    Host::save(own_client_name(provider), &text);
}

fn env_client(provider: Provider) -> Option<Client> {
    match provider {
        Provider::Dropbox => env_key().map(Client::dropbox),
        Provider::GoogleDrive => Some(Client::new(
            provider,
            env_var(GOOGLE_ID_VAR)?,
            env_var(GOOGLE_SECRET_VAR),
        )),
        Provider::OneDrive => Some(Client::new(provider, env_var(ONEDRIVE_ID_VAR)?, None)),
    }
}

fn built_in_client(provider: Provider) -> Option<Client> {
    match provider {
        Provider::Dropbox => built_in_key().map(Client::dropbox),
        Provider::GoogleDrive => Some(Client::new(
            provider,
            built_in(option_env!("NOTEPADEX_GOOGLE_CLIENT_ID"))?,
            built_in(option_env!("NOTEPADEX_GOOGLE_CLIENT_SECRET")),
        )),
        Provider::OneDrive => Some(Client::new(
            provider,
            built_in(option_env!("NOTEPADEX_ONEDRIVE_CLIENT_ID"))?,
            None,
        )),
    }
}

/// The client to link with: the environment, then the user's own, then
/// the one the build comes with.
fn client_for(provider: Provider) -> Option<(Client, KeySource)> {
    env_client(provider)
        .map(|c| (c, KeySource::Environment))
        .or_else(|| own_client(provider).map(|c| (c, KeySource::Own)))
        .or_else(|| built_in_client(provider).map(|c| (c, KeySource::BuiltIn)))
}

/// The shape of a client id of each service: a Dropbox app key, a Google
/// OAuth client ID (`….apps.googleusercontent.com`) or a Microsoft
/// application ID (a GUID).
fn valid_client_id(provider: Provider, id: &str) -> bool {
    match provider {
        Provider::Dropbox => valid_app_key(id),
        Provider::GoogleDrive => {
            id.ends_with(".apps.googleusercontent.com")
                && id.len() < 200
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
        }
        Provider::OneDrive => {
            id.len() == 36
                && id.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => b.is_ascii_hexdigit(),
                })
        }
    }
}

/// Where the documents are, for the user.
fn folder_text(provider: Provider) -> &'static str {
    match provider {
        Provider::Dropbox => "in your Dropbox, in the folder Apps/NotepadEX",
        Provider::GoogleDrive => {
            "in your Google Drive, in a hidden folder that only NotepadEX can read"
        }
        Provider::OneDrive => "in your OneDrive, in the folder Apps/NotepadEX",
    }
}

/// Dropbox app keys are 15 lowercase letters and digits; anything of that
/// shape, a little longer or shorter, is accepted.
fn valid_app_key(key: &str) -> bool {
    (8..=32).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// What decides whether a tab has to be sent again.
type Key = (u64, u64, Encoding);

fn key(doc: &Document) -> Key {
    // (A file that is read again is another text, which counts from 0.)
    (doc.lineage(), doc.revision(), doc.encoding)
}

fn bytes(doc: &Document) -> Vec<u8> {
    doc.to_bytes()
}

struct Tracked {
    doc: DocId,
    /// State of the tab that the engine knows.
    sent: Key,
    name: String,
    /// A newer state, and when it was first seen.
    changed: Option<(Key, f64)>,
    /// The state in which its text was that of another device.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    from_cloud: Option<Key>,
}

/// Remembers which document a tab was, so that a file opened again (or a
/// tab restored by the session) continues the same document in the cloud
/// instead of starting a second one.
#[derive(Clone, PartialEq)]
struct Link {
    doc: DocId,
    /// Desktop: the file of the tab.
    path: Option<String>,
    name: String,
    /// Hash of the content this device and the cloud last agreed on;
    /// empty before the first sync.
    hash: String,
}

fn links_to_text(links: &[Link]) -> String {
    let rows: Vec<String> = links
        .iter()
        .map(|l| {
            format!(
                "{}\t{}\t{}\t{}",
                l.doc,
                l.hash,
                l.name.replace(['\t', '\n'], " "),
                l.path
                    .as_deref()
                    .unwrap_or_default()
                    .replace(['\t', '\n'], " ")
            )
        })
        .collect();
    rows.join("\n")
}

fn links_from_text(text: &str) -> Vec<Link> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            Some(Link {
                doc: parts.next()?.to_owned(),
                hash: parts.next()?.to_owned(),
                name: parts.next()?.to_owned(),
                path: (parts.next().filter(|p| !p.is_empty())).map(|p| {
                    let path = nex_core::fs::plain(p.into());
                    path.display().to_string()
                }),
            })
        })
        .collect()
}

/// "plan.md" becomes "plan (conflicted copy).md".
fn conflict_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} (conflicted copy).{ext}"),
        _ => format!("{name} (conflicted copy)"),
    }
}

/// Puts the content another device sent into a document.
fn apply(doc: &mut Document, bytes: &[u8]) {
    let was_clean = !doc.is_dirty();
    let (text, encoding) = decode(bytes);
    doc.set_text(&text);
    doc.encoding = encoding;
    // Without a file the cloud is where the document is saved; with one,
    // the text now differs from the file and the tab says so.
    if was_clean && doc.path.is_none() {
        doc.mark_clean();
    }
}

/// Brings a document of this device together with the version the cloud
/// holds for it. `seen` is the hash both last agreed on, `base` that
/// content if it was kept. Returns whether the document has something the
/// cloud does not and has to be sent, or `None` when both changed the same
/// lines and neither may replace the other.
fn merge(
    provider: Provider,
    doc: &mut Document,
    bytes: &[u8],
    seen: &str,
    base: Option<&[u8]>,
) -> Option<bool> {
    let local = provider.content_hash(&doc.to_bytes());
    let remote = provider.content_hash(bytes);
    if local == remote {
        Some(false)
    } else if local == seen {
        apply(doc, bytes);
        Some(false)
    } else if remote == seen {
        Some(true)
    } else {
        let base = base.filter(|b| provider.content_hash(b) == seen)?;
        let merged = merge_text(base, &doc.to_bytes(), bytes)?;
        apply(doc, &merged);
        Some(true)
    }
}

/// What became of a tab whose document changed on another device.
#[derive(Debug, PartialEq, Eq)]
enum Arrived {
    /// It has the content that arrived.
    Taken,
    /// It had changes the engine does not know: it has both now.
    Merged,
    /// It had such changes in the same lines, and still has them alone.
    Kept,
}

/// Puts the content of [`Action::Update`] into a tab. `over` is what the
/// engine thinks the tab has; `unsent` says that the user typed since the
/// tab was last reported.
fn arrive(doc: &mut Document, bytes: &[u8], over: Option<&[u8]>, unsent: bool) -> Arrived {
    // As this program writes it, which may differ from what arrived.
    let written = |b: &[u8]| Document::from_bytes(b).to_bytes();
    let now = doc.to_bytes();
    let over = over.map(written);
    let known = match &over {
        // (A report may still be under way to the engine.)
        Some(over) => *over == now,
        None => !unsent,
    };
    if known {
        apply(doc, bytes);
        return Arrived::Taken;
    }
    let theirs = written(bytes);
    match over.and_then(|over| merge_text(&over, &now, &theirs)) {
        Some(merged) if merged == theirs => {
            apply(doc, bytes);
            Arrived::Taken
        }
        Some(merged) => {
            if merged != now {
                apply(doc, &merged);
            }
            Arrived::Merged
        }
        None => Arrived::Kept,
    }
}

/// Opens the other version of a document that was changed on two devices.
fn open_conflict(app: &mut App, ctx: &egui::Context, name: &str, bytes: &[u8]) {
    // A tab like any other: it is synced as a document of its own.
    let name = conflict_name(name);
    open_tab(app, Document::from_bytes(bytes), &name);
    app.notify(
        ctx,
        format!("Changed on two devices: the other version is in \"{name}\""),
    );
}

#[derive(Default)]
pub struct Cloud {
    host: Option<Host>,
    status: Status,
    /// By tab id.
    tracked: HashMap<u64, Tracked>,
    /// Tabs kept after their document was closed elsewhere, with the state
    /// they had then: they are tracked again once the user changes them.
    detached: HashMap<u64, Key>,
    links: Vec<Link>,
    saved_links: Vec<Link>,
    /// Tabs the session brought back, with the document each one was.
    restored: HashMap<u64, DocId>,
    pub window_open: bool,
    /// The approval page, while a link is in progress.
    auth_url: Option<String>,
    /// Why the browser did not open the approval page, when it did not.
    open_error: Option<String>,
    /// The service shows a code that the user pastes, instead of coming
    /// back (Dropbox only).
    paste_code: bool,
    code: String,
    /// "Copy address" was pressed.
    copied: bool,
    link_error: Option<String>,
    syncing: bool,
    next_sync: f64,
    /// True once the first answer of the engine arrived.
    ready: bool,
    /// The session of this window; none while the user picks one.
    session: Option<SessionId>,
    /// The session this window had before (web), whose tabs it restored.
    previous_session: Option<SessionId>,
    /// The sessions in the cloud, as of the last sync.
    sessions: Vec<SessionInfo>,
    /// What the engine was told about the window's tabs.
    sent_session: Option<(Vec<DocId>, Option<DocId>)>,
    /// Desktop: the first window, which opens the others.
    home: bool,
    /// The window's session is known (the first frame has run).
    initialized: bool,
    windows_launched: bool,
    manager: sessions::Manager,
    /// Where the links of this window are kept.
    links_name: String,
    /// Where the app key in use comes from.
    key_source: Option<KeySource>,
    /// The service picked in the window.
    provider: Provider,
    /// The service of the running host, whose link the status shows.
    active: Option<Provider>,
    /// "Your own app": the key (client id) being typed, and why it was
    /// refused.
    own_key_input: String,
    /// "Your own app" of Google: the client secret being typed.
    own_secret_input: String,
    own_key_error: Option<String>,
    /// The window is closing while others stay open: its session is marked
    /// closed in the cloud before the program ends.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    closing_session: bool,
    /// The size limit of synced files, in MB per file.
    max_mb: u32,
    /// Settings Sync: what is synced besides the documents.
    settings: settings::SettingsSync,
    /// End-to-end encryption: what is typed in the window.
    encryption: encryption::Ui,
    /// Synced folders (desktop).
    #[cfg(not(target_arch = "wasm32"))]
    folders: folders::FolderSync,
    /// A close was sent that no sync has carried to the cloud yet.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    unsynced_close: bool,
    /// The window closes once this last sync is done.
    #[cfg(not(target_arch = "wasm32"))]
    leaving: Option<Leaving>,
    /// Shown as linked in a picture ([`pose_linked`]).
    #[cfg(test)]
    posed: bool,
}

/// Where the token of the link is kept. Without a credential store it
/// stays in `sync.json`, which only the user can read.
#[cfg(not(target_arch = "wasm32"))]
fn credential_store() -> Option<nex_sync::host::Vault> {
    use crate::agent::secrets;
    // The tests of the interface leave the user's store alone.
    if cfg!(test) {
        return None;
    }
    Some(nex_sync::host::Vault {
        read: secrets::read_password,
        write: |account, token| {
            secrets::store_password(account, token, "NotepadEX cloud sync").map(|_| ())
        },
        delete: secrets::delete_password,
    })
}

/// The web app's: encrypted in the browser.
#[cfg(target_arch = "wasm32")]
fn credential_store() -> nex_sync::host::Vault {
    use crate::agent::secrets::sync;
    nex_sync::host::Vault {
        read: sync::read,
        write: sync::write,
        delete: sync::delete,
        stored: crate::platform::web_settings::secrets_stored,
    }
}

/// Where the size limit of synced files is kept.
const MAX_MB_NAME: &str = "max-file-mb";

fn load_max_mb() -> u32 {
    Host::load(MAX_MB_NAME)
        .and_then(|t| t.trim().parse().ok())
        .filter(|mb| (1..=MAX_MB).contains(mb))
        .unwrap_or((nex_sync::DEFAULT_MAX_DOC_BYTES / MB) as u32)
}

const MB: usize = 1024 * 1024;
const MAX_MB: u32 = (nex_sync::MAX_DOC_BYTES / MB) as u32;

impl Cloud {
    pub fn new(ctx: &egui::Context) -> Cloud {
        let provider = load_provider();
        let mut cloud = Cloud {
            provider,
            ..Cloud::default()
        };
        cloud.fill_own_inputs();
        if let Some((client, source)) = client_for(provider) {
            cloud.start(ctx, client, source);
        }
        cloud
    }

    /// "Your own app" shows the client of the picked service.
    fn fill_own_inputs(&mut self) {
        let own = own_client(self.provider);
        self.own_key_input = own.as_ref().map(|c| c.id.clone()).unwrap_or_default();
        self.own_secret_input = own.and_then(|c| c.secret).unwrap_or_default();
        self.own_key_error = None;
    }

    /// The hash of a document's content as the service in use reports it.
    fn hash(&self, bytes: &[u8]) -> String {
        self.active.unwrap_or_default().content_hash(bytes)
    }

    /// The service the open documents sync with, if linked.
    pub fn linked_provider(&self) -> Option<Provider> {
        self.status.linked.then(|| self.active.unwrap_or_default())
    }

    fn start(&mut self, ctx: &egui::Context, client: Client, source: KeySource) {
        let ctx = ctx.clone();
        self.active = Some(client.provider);
        let wake = move || ctx.request_repaint();
        let host = Host::with_client(client, credential_store(), wake);
        sessions::start(self, &host);
        settings::start(self, &host);
        #[cfg(not(target_arch = "wasm32"))]
        self.folders.reset();
        self.max_mb = load_max_mb();
        host.send(Command::SetMaxDocBytes {
            bytes: self.max_mb as usize * MB,
        });
        // Answers with the status: linked or not.
        host.send(Command::Sync);
        self.syncing = true;
        self.links = Host::load(&self.links_name)
            .map(|t| links_from_text(&t))
            .unwrap_or_default();
        self.saved_links = self.links.clone();
        self.host = Some(host);
        self.key_source = Some(source);
    }

    /// Links with another app of the picked service from now on: the
    /// user's own (`Some`) or the built-in one. Only while not linked: a
    /// link belongs to the app it was made with.
    fn use_app(&mut self, ctx: &egui::Context, own: Option<Client>) {
        save_own_client(self.provider, own.as_ref());
        self.apply_client(ctx);
    }

    /// Links with another service from now on. Only while not linked.
    fn use_provider(&mut self, ctx: &egui::Context, provider: Provider) {
        if provider == self.provider {
            return;
        }
        self.provider = provider;
        save_provider(provider);
        self.fill_own_inputs();
        self.apply_client(ctx);
    }

    /// Hands the client of the picked service to the host, starting the
    /// host if there is none yet.
    fn apply_client(&mut self, ctx: &egui::Context) {
        self.auth_url = None;
        self.open_error = None;
        self.paste_code = false;
        self.code.clear();
        self.link_error = None;
        let Some((client, source)) = client_for(self.provider) else {
            return;
        };
        match &self.host {
            Some(host) => {
                if self.active != Some(client.provider) {
                    // Hashes of one service mean nothing to another.
                    for link in &mut self.links {
                        link.hash.clear();
                    }
                }
                self.active = Some(client.provider);
                host.send(Command::SetClient { client });
                self.key_source = Some(source);
            }
            None => self.start(ctx, client, source),
        }
    }

    /// The window shows the link of the picked service.
    fn ready_for_provider(&self) -> bool {
        self.host.is_some() && self.active == Some(self.provider)
    }

    /// The document of a tab in the cloud, which a session stores with
    /// the tab and gives back through [`restore`](Self::restore).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn doc_id(&self, tab: u64) -> Option<&str> {
        self.tracked
            .get(&tab)
            .map(|t| t.doc.as_str())
            .or_else(|| self.restored.get(&tab).map(String::as_str))
    }

    /// Tells that a tab restored by the session was this document.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn restore(&mut self, tab: u64, doc: &str) {
        self.restored.insert(tab, doc.to_owned());
    }

    fn send(&mut self, command: Command) {
        if matches!(command, Command::Close { .. }) {
            self.unsynced_close = true;
        }
        if let Some(host) = &self.host {
            host.send(command);
        }
    }

    /// The user closed a tab that was a document of the cloud: it leaves
    /// the cloud, and the links forget it so that nothing brings it back.
    fn close_doc(&mut self, doc: DocId) {
        self.links.retain(|l| l.doc != doc);
        self.send(Command::Close { id: doc });
    }

    fn tab_of(&self, doc: &str) -> Option<u64> {
        self.tracked
            .iter()
            .find(|(_, t)| t.doc == doc)
            .map(|(tab, _)| *tab)
    }

    fn remember(&mut self, tab: &Tab, doc: &str, hash: String) {
        self.links.retain(|l| l.doc != doc);
        self.links.push(Link {
            doc: doc.to_owned(),
            path: tab.doc.path.as_ref().map(|p| p.display().to_string()),
            name: tab.name(),
            hash,
        });
    }

    fn track(&mut self, tab: &Tab, doc: DocId) {
        self.detached.remove(&tab.id);
        self.tracked.insert(
            tab.id,
            Tracked {
                doc,
                sent: key(&tab.doc),
                name: tab.name(),
                changed: None,
                from_cloud: None,
            },
        );
    }

    /// Finds the document a tab that just appeared was before.
    fn known_doc(&self, tab: &Tab, hash: &str) -> Option<DocId> {
        let path = tab.doc.path.as_ref().map(|p| p.display().to_string());
        let name = tab.name();
        self.links
            .iter()
            .find(|l| {
                let same = if cfg!(target_arch = "wasm32") || path.is_none() {
                    // No folders in the browser: same name, same content.
                    l.name == name && l.hash == hash
                } else {
                    l.path == path
                };
                same && self.tab_of(&l.doc).is_none()
            })
            .map(|l| l.doc.clone())
    }
}

/// Once a frame: applies what arrived and sends what changed.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if app.cloud.host.is_none() {
        return;
    }
    // the window closes: only the last sync counts (see `leaving_frame`)
    #[cfg(not(target_arch = "wasm32"))]
    if app.cloud.leaving.is_some() {
        return;
    }
    #[cfg(test)]
    if app.cloud.posed {
        return;
    }
    let mut cloud = std::mem::take(&mut app.cloud);
    if !cloud.initialized {
        sessions::init(app, &mut cloud);
    }
    let now = ctx.input(|i| i.time);
    let events = cloud.host.as_ref().map(Host::poll).unwrap_or_default();
    for event in events {
        match event {
            Event::OpenUrl(url) => {
                let navigated = cloud.host.as_ref().is_some_and(|h| h.open_url(&url));
                if !navigated {
                    cloud.open_error = crate::platform::open_url(ctx, &url)
                        .err()
                        .map(|e| e.to_string());
                    cloud.auth_url = Some(url);
                }
            }
            Event::LinkFailed(e) => {
                cloud.link_error = Some(e);
                cloud.auth_url = None;
            }
            Event::Status(status) => {
                if status.linked && !cloud.status.linked {
                    cloud.auth_url = None;
                    cloud.code.clear();
                    cloud.link_error = None;
                    if cloud.ready {
                        let text = format!(
                            "{} is linked: the open documents are synced",
                            cloud.active.unwrap_or_default()
                        );
                        app.notify(ctx, &text);
                    }
                }
                if !status.linked && cloud.status.linked {
                    // What is closed while unlinked stays in the cloud;
                    // linking again reports the tabs from scratch (the
                    // links tell which document each one was).
                    cloud.tracked.clear();
                    cloud.detached.clear();
                    cloud.sent_session = None;
                    #[cfg(not(target_arch = "wasm32"))]
                    cloud.folders.reset();
                }
                if let Some(text) = status
                    .linked
                    .then(|| encryption::news(cloud.status.encryption, status.encryption))
                    .flatten()
                {
                    app.notify(ctx, text);
                }
                if let Some(text) = encryption::old_files_news(&cloud.status, &status) {
                    app.notify(ctx, &text);
                }
                // After a sync: something still to send means that
                // commands arrived after the round started, so go again
                // right away. (A batch of commands without a sync answers
                // with a status too; it leaves the schedule alone.)
                if cloud.syncing {
                    cloud.next_sync = now
                        + if status.last_error.is_some() {
                            POLL_AFTER_ERROR
                        } else if let Some(pause) = encryption::pause(status.encryption) {
                            pause
                        } else if status.pending > 0 || status.files_left > 0 {
                            0.2
                        } else if cloud.active != Some(Provider::Dropbox)
                            && ctx.input(|i| i.focused)
                        {
                            POLL_FOCUSED
                        } else {
                            POLL
                        };
                }
                cloud.status = status;
                cloud.syncing = false;
                cloud.ready = true;
            }
            Event::Agreed(agreed) => {
                for (doc, hash) in agreed {
                    if let Some(link) = cloud.links.iter_mut().find(|l| l.doc == doc) {
                        link.hash = hash;
                    }
                }
            }
            Event::Actions(actions) => {
                for action in actions {
                    apply_action(app, &mut cloud, ctx, action);
                }
            }
            // A round that runs already sees the change, or is followed by
            // another event. After an error the pause is kept.
            Event::Changed => {
                if !cloud.syncing && cloud.status.last_error.is_none() {
                    cloud.next_sync = cloud.next_sync.min(now);
                }
            }
            Event::Sessions(list) => sessions::arrived(app, &mut cloud, list),
            #[cfg(not(target_arch = "wasm32"))]
            Event::Folders(list) => cloud.folders.arrived(list),
            // Folders are synced by the desktop program.
            #[cfg(target_arch = "wasm32")]
            Event::Folders(_) => {}
            Event::Encryption(result) => {
                if result.is_ok() {
                    cloud.next_sync = cloud.next_sync.min(now);
                }
                cloud.encryption.answered(result);
            }
            Event::Previews(list) => sessions::previews_arrived(&mut cloud, list),
        }
    }
    settings::notify(app, &mut cloud, ctx);

    if !app.is_exiting() {
        // A tab the session brought back that was closed before it was
        // reported (the first sync had not answered yet, or the user was
        // picking a session): its document leaves the cloud as well. The
        // engine deletes nothing while unlinked.
        let gone: Vec<u64> = cloud
            .restored
            .keys()
            .filter(|id| !cloud.tracked.contains_key(id) && !app.tabs.iter().any(|t| t.id == **id))
            .copied()
            .collect();
        for tab in gone {
            if let Some(doc) = cloud.restored.remove(&tab) {
                if cloud.tab_of(&doc).is_none() {
                    cloud.close_doc(doc);
                }
            }
        }
    }
    if cloud.status.linked && !app.is_exiting() {
        // Nothing is reported while the user picks a session.
        if cloud.session.is_some()
            && cloud.settings.choices.documents
            && (report_tabs(app, &mut cloud, now) | sessions::report(app, &mut cloud))
        {
            cloud.next_sync = cloud.next_sync.min(now + 0.2);
        }
        if settings::report(&mut cloud, now) {
            cloud.next_sync = cloud.next_sync.min(now + 0.2);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if folders::report(app, &mut cloud, now) {
            cloud.next_sync = cloud.next_sync.min(now + 0.2);
        }
        if cloud.links != cloud.saved_links {
            Host::save(&cloud.links_name, &links_to_text(&cloud.links));
            cloud.saved_links = cloud.links.clone();
        }
        if !cloud.syncing && now >= cloud.next_sync {
            cloud.send(Command::Sync);
            cloud.syncing = true;
            cloud.unsynced_close = false;
        }
        // Keep the clock running while nobody touches the window.
        let wait = if cloud.tracked.values().any(|t| t.changed.is_some()) {
            QUIET / 2.0
        } else {
            (cloud.next_sync - now).clamp(0.1, POLL)
        };
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
    }
    app.cloud = cloud;
}

/// Tells the engine about new, changed, renamed and closed tabs. Returns
/// true when there is something to send to the cloud.
fn report_tabs(app: &App, cloud: &mut Cloud, now: f64) -> bool {
    let mut dirty = false;
    for tab in &app.tabs {
        // Password-protected documents stay off the cloud: their text
        // would leave this device unencrypted (crate::encryption). So do
        // huge files, which are not in memory.
        if tab.doc.is_encrypted() || tab.doc.is_outside() {
            if let Some(tracked) = cloud.tracked.remove(&tab.id) {
                cloud.close_doc(tracked.doc);
                dirty = true;
            }
            continue;
        }
        let state = key(&tab.doc);
        let Some(tracked) = cloud.tracked.get_mut(&tab.id) else {
            if blank(tab) || cloud.detached.get(&tab.id) == Some(&state) {
                continue;
            }
            let content = bytes(&tab.doc);
            let hash = cloud.hash(&content);
            // A document known from before continues, and the hash this
            // device last agreed on tells which side changed since.
            let restored = cloud
                .restored
                .remove(&tab.id)
                .filter(|doc| cloud.tab_of(doc).is_none());
            let was_restored = restored.is_some();
            let known = restored.or_else(|| cloud.known_doc(tab, &hash));
            let seen = known.as_ref().and_then(|doc| {
                let link = cloud.links.iter().find(|l| l.doc == *doc)?;
                Some(link.hash.clone()).filter(|h| !h.is_empty())
            });
            let doc = known.unwrap_or_else(Host::new_id);
            cloud.send(Command::Open {
                id: doc.clone(),
                name: tab.name(),
                bytes: content,
                seen: seen.clone(),
                restored: was_restored,
            });
            cloud.remember(tab, &doc, seen.unwrap_or_default());
            cloud.track(tab, doc);
            dirty = true;
            continue;
        };
        let name = tab.name();
        if name != tracked.name {
            tracked.name = name.clone();
            let doc = tracked.doc.clone();
            cloud.send(Command::Rename {
                id: doc.clone(),
                name,
            });
            if let Some(link) = cloud.links.iter_mut().find(|l| l.doc == doc) {
                link.name = tab.name();
                link.path = tab.doc.path.as_ref().map(|p| p.display().to_string());
            }
            dirty = true;
        }
        let tracked = cloud.tracked.get_mut(&tab.id).expect("still tracked");
        if state == tracked.sent {
            tracked.changed = None;
            continue;
        }
        match tracked.changed {
            Some((seen, since)) if seen == state => {
                if now - since >= QUIET && blank(tab) {
                    // An untitled document that was emptied: it leaves the
                    // cloud (and the tab stays here), so that no session is
                    // left holding nothing but empty documents. Typing into
                    // it again makes it a new document of the cloud.
                    let doc = tracked.doc.clone();
                    cloud.tracked.remove(&tab.id);
                    cloud.close_doc(doc);
                    cloud.detached.insert(tab.id, state);
                    dirty = true;
                } else if now - since >= QUIET {
                    tracked.sent = state;
                    tracked.changed = None;
                    let id = tracked.doc.clone();
                    cloud.send(Command::Update {
                        id,
                        bytes: bytes(&tab.doc),
                    });
                    dirty = true;
                }
            }
            _ => tracked.changed = Some((state, now)),
        }
    }
    // Tabs that are gone were closed by the user.
    let closed: Vec<u64> = cloud
        .tracked
        .keys()
        .filter(|id| !app.tabs.iter().any(|t| t.id == **id))
        .copied()
        .collect();
    for tab in closed {
        if let Some(tracked) = cloud.tracked.remove(&tab) {
            cloud.close_doc(tracked.doc);
            dirty = true;
        }
    }
    cloud
        .detached
        .retain(|id, _| app.tabs.iter().any(|t| t.id == *id));
    cloud
        .restored
        .retain(|id, _| app.tabs.iter().any(|t| t.id == *id));
    dirty
}

/// An untitled tab with nothing but blanks in it, which the cloud does not
/// keep: there is nothing in it to open on another device.
fn blank(tab: &Tab) -> bool {
    const LOOK: usize = 4096;
    tab.doc.path.is_none()
        && (tab.doc.len_chars() == 0
            || (tab.doc.len_chars() <= LOOK && tab.doc.text().trim().is_empty()))
}

/// Opens a tab for a document that arrived, without taking the user away
/// from the tab they are in.
fn open_tab(app: &mut App, mut doc: Document, name: &str) -> usize {
    let pristine = app.tabs.len() == 1
        && app.tabs[0].doc.path.is_none()
        && !app.tabs[0].doc.is_dirty()
        && app.tabs[0].doc.len_chars() == 0;
    let active = app.active;
    // In the browser a named document carries its name as path.
    if cfg!(target_arch = "wasm32") && doc.path.is_none() && !name.starts_with("new ") {
        doc.path = Some(name.into());
    }
    app.push_tab(doc, name.to_owned());
    if pristine {
        let id = app.tabs[0].id;
        app.remove_tab(id);
    } else {
        app.active = active;
    }
    app.tabs.len() - 1
}

fn apply_action(app: &mut App, cloud: &mut Cloud, ctx: &egui::Context, action: Action) {
    match action {
        Action::Open {
            id,
            name,
            bytes,
            base,
            file,
        } => {
            if cloud.tab_of(&id).is_some() {
                return;
            }
            // The document may be a tab that is open already: a file of
            // this device, or a tab the session brought back.
            let link = cloud.links.iter().find(|l| l.doc == id).cloned();
            let path = link
                .as_ref()
                .and_then(|l| l.path.clone())
                // A new document that is a file of a synced folder here.
                .or_else(|| file.filter(|_| link.is_none()))
                .filter(|_| cfg!(not(target_arch = "wasm32")))
                .map(std::path::PathBuf::from);
            let seen = link.as_ref().map(|l| l.hash.as_str()).unwrap_or_default();
            let cloud_provider = cloud.active.unwrap_or_default();
            // Sure: the session says so, or it is the same file. A guess:
            // an untracked tab of the same name in the browser.
            let sure = app.tabs.iter().position(|t| {
                !cloud.tracked.contains_key(&t.id)
                    && (cloud.restored.get(&t.id) == Some(&id)
                        || path
                            .as_ref()
                            .is_some_and(|p| t.doc.path.as_ref() == Some(p)))
            });
            let guess = link
                .as_ref()
                .filter(|_| sure.is_none() && path.is_none())
                .and_then(|link| {
                    app.tabs.iter().position(|t| {
                        cfg!(target_arch = "wasm32")
                            && !cloud.tracked.contains_key(&t.id)
                            && !cloud.restored.contains_key(&t.id)
                            && t.name() == link.name
                    })
                });
            let mut push_local = false;
            let mut index = None;
            if let Some(i) = sure.or(guess) {
                let base = base.as_deref().filter(|_| sure.is_some());
                match merge(cloud_provider, &mut app.tabs[i].doc, &bytes, seen, base) {
                    // On a guess the tab never replaces what is in the cloud.
                    Some(true) if sure.is_none() => {}
                    Some(push) => {
                        index = Some(i);
                        push_local = push;
                    }
                    None => {}
                }
                // Either the tab is this document now, or both versions
                // stay, as two documents.
                cloud.restored.remove(&app.tabs[i].id);
            } else if let Some(path) = path.filter(|p| p.is_file()) {
                if let Ok(mut doc) = Document::load(&path) {
                    if let Some(push) =
                        merge(cloud_provider, &mut doc, &bytes, seen, base.as_deref())
                    {
                        index = Some(open_tab(app, doc, ""));
                        push_local = push;
                    }
                }
            }
            // Otherwise (also when both sides changed): a tab of its own.
            let index = index.unwrap_or_else(|| open_tab(app, Document::from_bytes(&bytes), &name));
            let tab = &app.tabs[index];
            let hash = cloud.hash(&bytes);
            cloud.remember(tab, &id, hash);
            cloud.track(tab, id);
            if push_local {
                // The tab is newer than the cloud: have it sent.
                if let Some(tracked) = cloud.tracked.get_mut(&tab.id) {
                    tracked.sent.1 = u64::MAX;
                }
            }
        }
        Action::Update {
            id,
            name,
            bytes,
            over,
        } => {
            let Some(tab_id) = cloud.tab_of(&id) else {
                return;
            };
            let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) else {
                return;
            };
            let unsent = cloud
                .tracked
                .get(&tab_id)
                .is_some_and(|t| t.sent != key(&tab.doc));
            let arrived = arrive(&mut tab.doc, &bytes, over.as_deref(), unsent);
            if tab.doc.path.is_none() {
                tab.untitled = name.clone();
            }
            tab.view.reveal_caret = false;
            let tab = &*tab;
            // Whether the cloud has this content is not said here: after
            // the actions comes what both agree on ([`Event::Agreed`]).
            let link = cloud.links.iter().find(|l| l.doc == id);
            let hash = link.map(|l| l.hash.clone()).unwrap_or_default();
            cloud.remember(tab, &id, hash);
            if let Some(tracked) = cloud.tracked.get_mut(&tab_id) {
                let state = key(&tab.doc);
                tracked.name = tab.name();
                if arrived == Arrived::Taken {
                    tracked.sent = state;
                    tracked.changed = None;
                    tracked.from_cloud = Some(state);
                } else {
                    // Reported in this frame, before the next sync: the
                    // engine has the content that arrived.
                    tracked.sent.1 = u64::MAX;
                    tracked.changed = Some((state, f64::NEG_INFINITY));
                }
            }
            if arrived == Arrived::Kept {
                open_conflict(app, ctx, &name, &bytes);
            }
        }
        Action::Rename { id, name } => {
            let Some(tab_id) = cloud.tab_of(&id) else {
                return;
            };
            let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) else {
                return;
            };
            // A file of this device keeps its name.
            if tab.doc.path.is_none() {
                tab.untitled = name;
            } else if cfg!(target_arch = "wasm32") {
                tab.doc.path = Some(name.into());
            }
            let name = tab.name();
            if let Some(tracked) = cloud.tracked.get_mut(&tab_id) {
                tracked.name = name.clone();
            }
            if let Some(link) = cloud.links.iter_mut().find(|l| l.doc == id) {
                link.name = name;
            }
        }
        Action::Close { id } => {
            let Some(tab_id) = cloud.tab_of(&id) else {
                return;
            };
            let tracked = cloud.tracked.remove(&tab_id);
            cloud.links.retain(|l| l.doc != id);
            let Some(tab) = app.tabs.iter().find(|t| t.id == tab_id) else {
                return;
            };
            // An untitled tab lives in the cloud: when everything typed in
            // it was sent, the cloud had all of it and the tab closes like
            // on the device where the user closed it. Changes the engine
            // has not been told about yet, or unsaved changes to a file of
            // this device, keep the tab.
            let unsent = tracked.is_none_or(|t| t.sent != key(&tab.doc));
            let keep = if tab.doc.path.is_none() {
                unsent
            } else {
                tab.doc.is_dirty()
            };
            if keep {
                // The only copy of these changes may be this tab.
                cloud.detached.insert(tab_id, key(&tab.doc));
                let name = tab.name();
                app.notify(
                    ctx,
                    format!("\"{name}\" was closed on another device; kept here, it has unsaved changes"),
                );
            } else {
                app.remove_tab(tab_id);
            }
        }
        Action::Setting { name, bytes } => settings::arrived(app, cloud, ctx, &name, bytes),
        Action::FolderConflict { folder, path, copy } => app.notify(
            ctx,
            format!(
                "\"{path}\" of {folder} was changed on two devices: this device's version is \
                 in \"{copy}\""
            ),
        ),
        #[cfg(not(target_arch = "wasm32"))]
        Action::FolderGone { id, name } => folders::gone(app, cloud, ctx, &id, &name),
        #[cfg(target_arch = "wasm32")]
        Action::FolderGone { .. } => {}
        Action::Conflict { name, bytes, .. } => open_conflict(app, ctx, &name, &bytes),
    }
}

/// How long the last sync may hold up closing.
#[cfg(not(target_arch = "wasm32"))]
const LEAVE_LIMIT: Duration = Duration::from_secs(4);
/// A last sync that takes longer than this is shown.
#[cfg(not(target_arch = "wasm32"))]
const LEAVE_SHOWN: Duration = Duration::from_millis(250);

/// The last sync, which the window waits for before it closes.
#[cfg(not(target_arch = "wasm32"))]
struct Leaving {
    began: Instant,
    /// The answers of the sync thread still to come.
    answers: u32,
    /// The window was told to close.
    over: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Leaving {
    fn count(&mut self, events: Vec<Event>) {
        for event in events {
            if matches!(event, Event::Status(_)) {
                self.answers = self.answers.saturating_sub(1);
            }
        }
    }

    fn left(&self) -> Duration {
        match self.answers {
            0 => Duration::ZERO,
            _ => LEAVE_LIMIT.saturating_sub(self.began.elapsed()),
        }
    }
}

/// Sends what was typed last. None: the cloud has everything.
#[cfg(not(target_arch = "wasm32"))]
fn send_last(app: &mut App) -> Option<Leaving> {
    let cloud = &mut app.cloud;
    if !cloud.status.linked {
        return None;
    }
    let host = cloud.host.as_ref()?;
    let mut changed = false;
    for tab in &app.tabs {
        if tab.doc.is_encrypted() || tab.doc.is_outside() {
            continue;
        }
        if let Some(tracked) = cloud.tracked.get_mut(&tab.id) {
            if key(&tab.doc) != tracked.sent {
                tracked.sent = key(&tab.doc);
                host.send(Command::Update {
                    id: tracked.doc.clone(),
                    bytes: bytes(&tab.doc),
                });
                changed = true;
            }
        }
    }
    if !changed && cloud.status.pending == 0 && !cloud.closing_session && !cloud.unsynced_close {
        return None;
    }
    host.send(Command::Sync);
    Some(Leaving {
        began: Instant::now(),
        answers: if cloud.syncing { 2 } else { 1 },
        over: false,
    })
}

/// The window is about to close: sends what was typed last, and keeps the
/// window for a moment until it has arrived. The documents stay in the
/// cloud.
#[cfg(not(target_arch = "wasm32"))]
pub fn leave(app: &mut App, ctx: &egui::Context) {
    match &app.cloud.leaving {
        Some(l) if l.over => return,
        // the close button once more
        Some(_) => {}
        None => {
            let Some(mut leaving) = send_last(app) else {
                return;
            };
            // nobody sees the window: nothing to show
            let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
            if hidden || app.tray.hidden {
                while !leaving.left().is_zero() {
                    let Some(host) = &app.cloud.host else { return };
                    leaving.count(host.wait(leaving.left()));
                }
                return;
            }
            app.cloud.leaving = Some(leaving);
        }
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    ctx.request_repaint();
}

/// Every frame: the window that waits for the last sync says so, and closes
/// after it.
#[cfg(not(target_arch = "wasm32"))]
pub fn leaving_frame(app: &mut App, ctx: &egui::Context) {
    let Some(leaving) = &mut app.cloud.leaving else {
        return;
    };
    if leaving.over {
        return;
    }
    if let Some(host) = &app.cloud.host {
        leaving.count(host.poll());
    }
    let mut now = false;
    if leaving.began.elapsed() >= LEAVE_SHOWN {
        let service = app.cloud.active.unwrap_or_default();
        now = leaving_box(ctx, &service.to_string(), leaving.began.elapsed());
    }
    if now || leaving.left().is_zero() {
        leaving.over = true;
        // not to the system tray: that was decided before
        app.tray.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    // the thread that syncs wakes the window; this moves the bar
    ctx.request_repaint_after(Duration::from_millis(30));
}

/// "Closing NotepadEX", with a bar that moves. Whether Close Now was
/// pressed.
#[cfg(not(target_arch = "wasm32"))]
fn leaving_box(ctx: &egui::Context, service: &str, since: Duration) -> bool {
    let mut now = false;
    egui::Modal::new(egui::Id::unique("closes_once_synced")).show(ctx, |ui| {
        ui.set_width(320.0);
        ui.heading("Closing NotepadEX");
        ui.add_space(8.0);
        ui.label(format!("Sending your last changes to {service}..."));
        ui.add_space(8.0);
        let (bar, _) = ui.allocate_exact_size(egui::vec2(320.0, 6.0), egui::Sense::hover());
        let colors = (
            ui.visuals().extreme_bg_color,
            ui.visuals().selection.bg_fill,
        );
        ui.painter().rect_filled(bar, 3.0, colors.0);
        // how long it takes is not known: a piece that goes to and fro
        let part = if crate::motion::off() {
            0.5
        } else {
            0.5 - 0.5 * (since.as_secs_f32() * 3.0).cos()
        };
        let mut piece = bar;
        piece.set_width(bar.width() * 0.3);
        let piece = piece.translate(egui::vec2(bar.width() * 0.7 * part, 0.0));
        ui.painter().rect_filled(piece, 3.0, colors.1);
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            now = ui
                .add_sized([110.0, 22.0], egui::Button::new("Close Now"))
                .on_hover_text("Closes without waiting for the rest to be sent")
                .clicked();
        });
    });
    now
}

/// Desktop: the window closes while others stay open. Its session is
/// marked closed in the cloud (by [`leave`], which follows), so that no
/// device opens it again on its own; the session manager still lists it.
#[cfg(not(target_arch = "wasm32"))]
pub fn close_session(app: &mut App) {
    let cloud = &mut app.cloud;
    if cloud.status.linked && cloud.session.is_some() && !cloud.closing_session {
        cloud.closing_session = true;
        cloud.send(Command::CloseSession);
    }
}

/// Development hook (`NOTEPADEX_DEMO_SESSIONS`): the session manager with
/// made-up sessions, for screenshots.
pub fn demo_sessions(app: &mut App) {
    sessions::demo(&mut app.cloud);
    // NOTEPADEX_DEMO_SESSIONS=right: docked on the right.
    if std::env::var("NOTEPADEX_DEMO_SESSIONS").as_deref() == Ok("right") {
        app.panels
            .dock
            .set_place("synced_sessions", crate::dock::Place::Right);
    }
}

/// The window as it is when linked, for the pictures of the documentation.
#[cfg(test)]
pub fn pose_linked(app: &mut App, documents: usize, folders: &[std::path::PathBuf]) {
    let cloud = &mut app.cloud;
    folders::pose(cloud, folders);
    cloud.status.linked = true;
    cloud.status.documents = documents;
    cloud.ready = true;
    cloud.posed = true;
    for tab in app.tabs.iter().take(documents) {
        cloud.tracked.insert(
            tab.id,
            Tracked {
                doc: tab.id.to_string(),
                sent: key(&tab.doc),
                name: tab.untitled.clone(),
                changed: None,
                from_cloud: None,
            },
        );
    }
}

/// A linked window whose last sync, when it closes, goes on until it is
/// `answered` or time is up.
#[cfg(test)]
pub fn pose_unsent(app: &mut App, answered: bool) {
    pose_linked(app, 0, &[]);
    let cloud = &mut app.cloud;
    // nothing is linked in truth: the thread answers a sync at once
    cloud.host = Some(Host::new("key", || {}));
    cloud.unsynced_close = true;
    // the answer of one that nobody sent never comes
    cloud.syncing = !answered;
}

/// The session manager as a pane of the main window (floating or docked).
pub fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
    sessions::panel_ui(app, ui);
}

/// Settings > Synced Sessions...
pub fn open_sessions(app: &mut App) {
    sessions::show_manager(&mut app.cloud);
}

/// The "Cloud Sync" window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    sessions::show_manager_window(app, ctx);
    #[cfg(not(target_arch = "wasm32"))]
    folders::show_versions(app, ctx);
    if !app.cloud.window_open {
        return;
    }
    let cloud = &mut app.cloud;
    let mut open = true;
    crate::os_window::simple(ctx, "dropbox-sync", "Cloud Sync", 460.0, &mut open, |ui| {
        ui.set_width(460.0);
        let ready = cloud.ready_for_provider();
        #[cfg_attr(target_arch = "wasm32", allow(unused_assignments, unused_variables))]
        let unlink = icons::card(ui, |ui| account_ui(ui, ctx, cloud, ready));
        if ready && cloud.status.linked {
            encryption::ui(ui, cloud);
        }
        if ready {
            documents_ui(ui, cloud);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if unlink {
            folders::stop_all(cloud);
        } else if ready && cloud.status.linked {
            folders::ui(ui, cloud);
        }
        if ready {
            settings::ui(ui, cloud);
        }
        ui.add_space(8.0);
        own_app(ui, ctx, cloud);
    });
    cloud.window_open = open;
}

/// The top of the window: the service, how syncing goes, linking and
/// unlinking. True when the user unlinked.
fn account_ui(ui: &mut egui::Ui, ctx: &egui::Context, cloud: &mut Cloud, ready: bool) -> bool {
    // The service can change only while nothing is linked: a link
    // belongs to the service and app it was made with.
    let linked = cloud.status.linked;
    let busy = linked || cloud.auth_url.is_some();
    let mut unlink = false;
    ui.horizontal(|ui| {
        let colour = match linked {
            true => ui.visuals().hyperlink_color,
            false => ui.visuals().weak_text_color(),
        };
        icons::show(ui, Icon::Cloud, 26.0, colour);
        let provider = cloud.provider;
        if busy {
            ui.label(egui::RichText::new(provider.name()).strong().size(16.0))
                .on_hover_text("Unlink first to sync with another service.");
        } else {
            let mut picked = provider;
            let list = egui::ComboBox::from_id_salt("cloud-provider")
                .selected_text(provider.name())
                .show_ui(ui, |ui| {
                    for p in Provider::ALL {
                        ui.selectable_value(&mut picked, p, p.name());
                    }
                });
            crate::a11y::rename(&list.response, "Service");
            if picked != provider {
                cloud.use_provider(ctx, picked);
            }
        }
        let provider = cloud.provider;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let Some(host) = cloud.host.as_ref().filter(|_| ready && cloud.ready) else {
                return;
            };
            if linked {
                let mut button = ui.add(icons::button(Icon::Unlink, "Unlink"));
                if cloud.status.encryption != nex_sync::Encryption::Off {
                    button = button.on_hover_text(
                        "Linking again asks for the encryption password. Without it, the files \
                         in the cloud are lost if no other device syncs them.",
                    );
                }
                if button.clicked() {
                    host.send(Command::Unlink);
                    unlink = true;
                }
                if ui.add(icons::button(Icon::Sync, "Sync now")).clicked() {
                    cloud.next_sync = 0.0;
                }
            } else if !busy {
                let text = format!("Link {provider}...");
                if ui.add(icons::button(Icon::Link, &text)).clicked() {
                    cloud.link_error = None;
                    cloud.paste_code = !host.begin_link() && provider.shows_code();
                }
            }
        });
    });
    let provider = cloud.provider;
    let error = ui.visuals().error_fg_color;
    let weak = ui.visuals().weak_text_color();
    let Some(host) = cloud.host.as_ref().filter(|_| ready) else {
        let text = format!(
            "This build of NotepadEX has no {provider} app. Sync works with an app of your \
             own: see below."
        );
        icons::line(ui, Icon::Warning, ui.visuals().warn_fg_color, text);
        return unlink;
    };
    if !cloud.ready {
        ui.label("Starting...");
    } else if linked {
        let held = encryption::status_line(cloud.status.encryption);
        match &cloud.status.last_error {
            None if held.is_some() => {
                if let Some((icon, text)) = held {
                    icons::line(ui, icon, weak, text);
                }
            }
            Some(e) => {
                let text = egui::RichText::new(e.as_str()).color(error);
                icons::line(ui, Icon::Warning, error, text);
            }
            None if !cloud.status.held.is_empty() => {
                let text = "Some files in the cloud are missing or old. See below.";
                icons::line(ui, Icon::Warning, ui.visuals().warn_fg_color, text);
            }
            None if cloud.status.pending > 0 => {
                icons::line(ui, Icon::Sync, weak, "Sending changes...");
            }
            None => {
                let fine = icons::fine(ui);
                icons::line(ui, Icon::Check, fine, "Everything is up to date.");
            }
        }
    } else if let Some(url) = cloud.auth_url.clone() {
        if let Some(e) = &cloud.open_error {
            ui.colored_label(error, format!("The browser could not be opened ({e})."));
            ui.label(format!(
                "Copy the address of the {provider} page into your browser:"
            ));
        } else {
            ui.label(format!(
                "Approve NotepadEX on the {provider} page that opened in your \
                     browser. If no page opened, copy its address into your browser:"
            ));
        }
        ui.add_space(4.0);
        // Selectable, not editable: the address of the approval page.
        let mut shown = url.as_str();
        ui.add(
            egui::TextEdit::singleline(&mut shown)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );
        ui.horizontal(|ui| {
            if ui.add(icons::button(Icon::Copy, "Copy address")).clicked() {
                ctx.copy_text(url.clone());
                cloud.copied = true;
            }
            if ui
                .add(icons::button(Icon::Open, "Open in browser"))
                .clicked()
            {
                cloud.open_error = crate::platform::open_url(ctx, &url)
                    .err()
                    .map(|e| e.to_string());
                cloud.copied = false;
            }
            if cloud.copied {
                ui.label("Copied.");
            }
        });
        ui.add_space(4.0);
        if cloud.paste_code {
            ui.add_space(6.0);
            ui.label("Dropbox shows a code at the end: paste it here.");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut cloud.code).desired_width(240.0));
                let ready = !cloud.code.trim().is_empty();
                if ui.add_enabled(ready, egui::Button::new("Finish")).clicked() {
                    host.send(Command::FinishLink {
                        code: cloud.code.trim().to_owned(),
                        state: None,
                    });
                }
            });
        } else {
            ui.label("NotepadEX continues by itself when you are done there.");
        }
        if ui.button("Cancel").clicked() {
            host.send(Command::CancelLink);
            cloud.auth_url = None;
            cloud.open_error = None;
            cloud.copied = false;
        }
    } else if let Some(e) = &cloud.link_error {
        let text = egui::RichText::new(e.as_str()).color(error);
        icons::line(ui, Icon::Warning, error, text);
    }
    unlink
}

/// The Open Documents part of the window.
fn documents_ui(ui: &mut egui::Ui, cloud: &mut Cloud) {
    let provider = cloud.provider;
    let linked = cloud.ready && cloud.status.linked;
    icons::head(ui, Icon::Document, "Open Documents", |ui| {
        let sessions = icons::button(Icon::Windows, CLOUD_SESSIONS_TITLE);
        if linked && ui.add(sessions).clicked() {
            cloud.manager.open = true;
            cloud.next_sync = 0.0;
        }
    });
    if linked && !cloud.settings.choices.documents {
        ui.label("The documents of this device are not synced.");
    } else {
        let count = match cloud.tracked.len() {
            _ if !linked => String::new(),
            1 => "1 document is synced. ".into(),
            n => format!("{n} documents are synced. "),
        };
        ui.label(format!(
            "{count}They are kept {}, and open on every linked device. Closing one removes \
             it from {provider} and closes it on the other devices.",
            folder_text(provider)
        ));
    }
    ui.horizontal(|ui| {
        ui.label("Largest file to sync:");
        let changed = ui
            .add(
                egui::DragValue::new(&mut cloud.max_mb)
                    .range(1..=MAX_MB)
                    .suffix(" MB"),
            )
            .on_hover_text(format!(
                "Per file, in synced folders too. A larger document, picture or PDF stays \
                 on the device that has it and is not opened from {provider}."
            ))
            .changed();
        if changed {
            Host::save(MAX_MB_NAME, &cloud.max_mb.to_string());
            cloud.send(Command::SetMaxDocBytes {
                bytes: cloud.max_mb as usize * MB,
            });
            cloud.next_sync = 0.0;
        }
    });
}

/// "Your own ... app" of the picked service.
fn own_app(ui: &mut egui::Ui, ctx: &egui::Context, cloud: &mut Cloud) {
    match cloud.provider {
        Provider::Dropbox => own_dropbox_app(ui, ctx, cloud),
        Provider::GoogleDrive => own_google_client(ui, ctx, cloud),
        Provider::OneDrive => own_microsoft_app(ui, ctx, cloud),
    }
}

/// A link to a page, which opens in the browser.
fn page_link(ui: &mut egui::Ui, ctx: &egui::Context, url: &str) {
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        if ui.link(url).clicked() {
            let _ = crate::platform::open_url(ctx, url);
        }
    });
}

/// A value to copy into a form of the service.
fn copy_field(ui: &mut egui::Ui, ctx: &egui::Context, value: &str) {
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let mut shown = value;
        ui.add(
            egui::TextEdit::singleline(&mut shown)
                .desired_width(250.0)
                .font(egui::TextStyle::Monospace),
        );
        if ui.small_button("Copy").clicked() {
            ctx.copy_text(value.to_owned());
        }
    });
}

/// The redirect URI of this build: the listener of the desktop app, or
/// the web app's own address.
fn redirect_uri() -> &'static str {
    if cfg!(target_arch = "wasm32") {
        nex_sync::host::WEB_REDIRECT_URI
    } else {
        nex_sync::host::DESKTOP_REDIRECT_URI
    }
}

/// Which client is in use, for the "Your own app" sections.
fn source_text(source: Option<KeySource>, provider: Provider) -> String {
    match source {
        Some(KeySource::Own) => format!("In use: your own {provider} app."),
        Some(KeySource::Environment) => {
            "In use: the app of the environment variables, which win over this setting.".into()
        }
        Some(KeySource::BuiltIn) => {
            format!("In use: the NotepadEX {provider} app that comes with the program.")
        }
        None => "In use: none.".into(),
    }
}

/// The fields and buttons that end a "Your own app" section. `id_hint`
/// and `secret` describe the service's client.
fn own_client_form(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    cloud: &mut Cloud,
    id_hint: &str,
    wrong_id: &str,
    secret: bool,
) {
    let provider = cloud.provider;
    let source = cloud.key_source.filter(|_| cloud.active == Some(provider));
    let busy = cloud.status.linked || cloud.auth_url.is_some();
    ui.add_enabled_ui(!busy, |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut cloud.own_key_input)
                .hint_text(id_hint)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );
        if secret {
            ui.add(
                egui::TextEdit::singleline(&mut cloud.own_secret_input)
                    .hint_text("Client secret")
                    .password(true)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
        }
        ui.horizontal(|ui| {
            if ui.button("Use this app").clicked() {
                let id = cloud.own_key_input.trim().to_owned();
                let secret_text = cloud.own_secret_input.trim().to_owned();
                if !valid_client_id(provider, &id) {
                    cloud.own_key_error = Some(wrong_id.to_owned());
                } else if secret && secret_text.is_empty() {
                    cloud.own_key_error = Some("Google needs the client secret too.".into());
                } else {
                    cloud.own_key_error = None;
                    cloud.own_key_input = id.clone();
                    let client = Client::new(provider, id, secret.then_some(secret_text));
                    cloud.use_app(ctx, Some(client));
                }
            }
            let own = source == Some(KeySource::Own);
            let built_in = built_in_client(provider).is_some();
            if ui
                .add_enabled(own && built_in, egui::Button::new("Use the built-in app"))
                .clicked()
            {
                cloud.own_key_error = None;
                cloud.own_key_input.clear();
                cloud.own_secret_input.clear();
                cloud.use_app(ctx, None);
            }
        });
    });
    if let Some(e) = &cloud.own_key_error {
        ui.colored_label(ui.visuals().error_fg_color, e.as_str());
    }
    if busy {
        ui.label("Unlink first: a link belongs to the app it was made with.");
    }
}

const GOOGLE_DRIVE_API: &str = "https://console.cloud.google.com/apis/library/drive.googleapis.com";
const GOOGLE_AUTH_PLATFORM: &str = "https://console.cloud.google.com/auth/overview";

/// "Your own Google client": Google Drive needs an OAuth client that the
/// user registers in the Google Cloud console, unless the build has one.
fn own_google_client(ui: &mut egui::Ui, ctx: &egui::Context, cloud: &mut Cloud) {
    let provider = cloud.provider;
    let source = cloud.key_source.filter(|_| cloud.active == Some(provider));
    egui::CollapsingHeader::new("Your own Google app")
        .id_salt("google-own-app")
        .default_open(source != Some(KeySource::BuiltIn))
        .show(ui, |ui| {
            ui.label(source_text(source, provider));
            ui.add_space(4.0);
            ui.label(
                "Register an OAuth client of your own in the Google Cloud console (free, a \
                 few minutes) and enter it here:",
            );
            ui.add_space(4.0);
            ui.label("1. Create a project and enable the Google Drive API:");
            page_link(ui, ctx, GOOGLE_DRIVE_API);
            ui.label(
                "2. Google Auth Platform: set it up for \"External\" users, add the scope \
                 .../auth/drive.appdata under Data Access, and add your Google account \
                 under Audience > Test users:",
            );
            page_link(ui, ctx, GOOGLE_AUTH_PLATFORM);
            if cfg!(target_arch = "wasm32") {
                ui.label(
                    "3. Clients > Create client, type \"Web application\". Add this \
                     authorized JavaScript origin and this authorized redirect URI:",
                );
                copy_field(ui, ctx, "https://www.notepadex.com");
                copy_field(ui, ctx, nex_sync::host::WEB_REDIRECT_URI);
            } else {
                ui.label(
                    "3. Clients > Create client, type \"Desktop app\". Google sends the \
                     browser back to NotepadEX at this address, which needs no setting:",
                );
                copy_field(ui, ctx, nex_sync::host::DESKTOP_REDIRECT_URI);
            }
            ui.label(
                "4. Copy the client ID and the client secret and paste them here. (The \
                 secret of a desktop client is no secret for Google: it only goes with the \
                 ID.)",
            );
            own_client_form(
                ui,
                ctx,
                cloud,
                "Client ID (….apps.googleusercontent.com)",
                "That is not a client ID: it ends with .apps.googleusercontent.com.",
                true,
            );
            ui.add_space(4.0);
            ui.label(
                "Then press Link Google Drive... above. The documents go to the hidden \
                 application folder of your Drive, which only this client reads: every \
                 device that should share them needs the same client.",
            );
        });
}

const ENTRA_APPS: &str =
    "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade";

/// "Your own Microsoft app": OneDrive needs an application that the user
/// registers in Microsoft Entra, unless the build has one.
fn own_microsoft_app(ui: &mut egui::Ui, ctx: &egui::Context, cloud: &mut Cloud) {
    let provider = cloud.provider;
    let source = cloud.key_source.filter(|_| cloud.active == Some(provider));
    egui::CollapsingHeader::new("Your own Microsoft app")
        .id_salt("onedrive-own-app")
        .default_open(source != Some(KeySource::BuiltIn))
        .show(ui, |ui| {
            ui.label(source_text(source, provider));
            ui.add_space(4.0);
            ui.label(
                "Register an application of your own with Microsoft (free, a few minutes) \
                 and enter its ID here:",
            );
            ui.add_space(4.0);
            ui.label(
                "1. Open App registrations and press New registration. Supported account \
                 types: \"Accounts in any organizational directory and personal Microsoft \
                 accounts\".",
            );
            page_link(ui, ctx, ENTRA_APPS);
            if cfg!(target_arch = "wasm32") {
                ui.label(
                    "2. Authentication > Add a platform > \"Single-page application\", with \
                     this redirect URI:",
                );
            } else {
                ui.label(
                    "2. Authentication > Add a platform > \"Mobile and desktop \
                     applications\", with this custom redirect URI:",
                );
            }
            copy_field(ui, ctx, redirect_uri());
            ui.label(
                "3. API permissions > Add a permission > Microsoft Graph > Delegated: tick \
                 Files.ReadWrite.AppFolder and offline_access. No client secret is needed.",
            );
            ui.label("4. Copy the \"Application (client) ID\" from Overview and paste it here:");
            own_client_form(
                ui,
                ctx,
                cloud,
                "Application (client) ID",
                "That is not an application ID: it looks like \
                 01234567-89ab-cdef-0123-456789abcdef.",
                false,
            );
            ui.add_space(4.0);
            ui.label(
                "Then press Link OneDrive... above. The documents go to Apps/<your app's \
                 name> in your OneDrive, and every device that should share them needs the \
                 same application ID.",
            );
        });
}

const APP_CONSOLE: &str = "https://www.dropbox.com/developers/apps/create";

/// "Your own Dropbox app": links with an app the user registered instead of
/// the built-in one, which in development status takes 500 users at most.
fn own_dropbox_app(ui: &mut egui::Ui, ctx: &egui::Context, cloud: &mut Cloud) {
    let source = cloud
        .key_source
        .filter(|_| cloud.active == Some(Provider::Dropbox));
    egui::CollapsingHeader::new("Your own Dropbox app")
        .id_salt("dropbox-own-app")
        .default_open(source == Some(KeySource::Own))
        .show(ui, |ui| {
            ui.label(match source {
                Some(KeySource::Own) => "In use: your own Dropbox app.",
                Some(KeySource::Environment) => {
                    "In use: the app key of NOTEPADEX_DROPBOX_APP_KEY, which wins over \
                     this setting."
                }
                Some(KeySource::BuiltIn) => {
                    "In use: the NotepadEX app that comes with the program."
                }
                None => "In use: none.",
            });
            ui.add_space(4.0);
            ui.label(
                "The built-in app can be linked by a limited number of Dropbox users. If it \
                 refuses to link, or if you prefer an app that only you use, register your \
                 own (free, a few minutes) and enter its app key here:",
            );
            ui.add_space(4.0);
            ui.label("1. Open the Dropbox App Console and create an app:");
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                if ui.link(APP_CONSOLE).clicked() {
                    let _ = crate::platform::open_url(ctx, APP_CONSOLE);
                }
            });
            ui.label(
                "    \"Scoped access\", \"App folder\", and any name that does not contain \
                 \"Dropbox\" (for example \"NotepadEX sync <your name>\").",
            );
            ui.label(
                "2. Permissions tab: tick files.metadata.read, files.content.read and \
                 files.content.write, then Submit.",
            );
            ui.label("3. Settings tab, OAuth 2 > Redirect URIs: add both of these exactly:");
            for uri in [
                nex_sync::host::DESKTOP_REDIRECT_URI,
                nex_sync::host::WEB_REDIRECT_URI,
            ] {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let mut shown = uri;
                    ui.add(
                        egui::TextEdit::singleline(&mut shown)
                            .desired_width(250.0)
                            .font(egui::TextStyle::Monospace),
                    );
                    if ui.small_button("Copy").clicked() {
                        ctx.copy_text(uri.to_owned());
                    }
                });
            }
            ui.label(
                "    Leave \"Allow public clients (Implicit Grant & PKCE)\" on. No app secret \
                 is needed: NotepadEX never asks for one.",
            );
            ui.label("4. Copy the \"App key\" from the Settings tab and paste it here:");
            let busy = cloud.status.linked || cloud.auth_url.is_some();
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut cloud.own_key_input)
                            .hint_text("App key")
                            .desired_width(170.0)
                            .font(egui::TextStyle::Monospace),
                    );
                    if ui.button("Use this app").clicked() {
                        let key = cloud.own_key_input.trim().to_owned();
                        if valid_app_key(&key) {
                            cloud.own_key_error = None;
                            cloud.own_key_input = key.clone();
                            cloud.use_app(ctx, Some(Client::dropbox(key)));
                        } else {
                            cloud.own_key_error = Some(
                                "That is not an app key: it is 15 letters and digits, \
                                 shown as \"App key\" in the App Console."
                                    .into(),
                            );
                        }
                    }
                    let own = source == Some(KeySource::Own);
                    if ui
                        .add_enabled(own, egui::Button::new("Use the built-in app"))
                        .clicked()
                    {
                        cloud.own_key_error = None;
                        cloud.own_key_input.clear();
                        cloud.use_app(ctx, None);
                    }
                });
            });
            if let Some(e) = &cloud.own_key_error {
                ui.colored_label(ui.visuals().error_fg_color, e.as_str());
            }
            if busy {
                ui.label("Unlink first: a link belongs to the app it was made with.");
            }
            ui.add_space(4.0);
            ui.label(
                "Then press Link Dropbox... above. Your documents go to Apps/<your app's name> \
                 instead of Apps/NotepadEX, and every device that should share them needs the \
                 same app key. An app of your own can stay in development status: it links \
                 up to 500 Dropbox accounts, plenty for yours.",
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip() {
        let links = vec![
            Link {
                doc: "00ff".into(),
                path: Some("/home/u/a b.txt".into()),
                name: "a b.txt".into(),
                hash: "h1".into(),
            },
            Link {
                doc: "0a0b".into(),
                path: None,
                name: "new 1".into(),
                hash: "h2".into(),
            },
        ];
        assert!(links_from_text(&links_to_text(&links)) == links);
        assert!(links_from_text("").is_empty());
    }

    #[test]
    fn merging_a_local_document_with_the_cloud() {
        let seen = Provider::Dropbox.content_hash(b"v1");
        // Same content: nothing to do.
        let mut doc = Document::from_bytes(b"v1");
        assert_eq!(
            merge(Provider::Dropbox, &mut doc, b"v1", "", None),
            Some(false)
        );
        // Only the cloud changed: its version is taken.
        assert_eq!(
            merge(Provider::Dropbox, &mut doc, b"v2", &seen, None),
            Some(false)
        );
        assert_eq!(doc.text(), "v2");
        // Only this device changed: its version is sent.
        let mut doc = Document::from_bytes(b"mine");
        assert_eq!(
            merge(Provider::Dropbox, &mut doc, b"v1", &seen, None),
            Some(true)
        );
        assert_eq!(doc.text(), "mine");
        // Both changed, or nothing is known: both are kept.
        assert_eq!(
            merge(Provider::Dropbox, &mut doc, b"theirs", &seen, None),
            None
        );
        assert_eq!(
            merge(Provider::Dropbox, &mut doc, b"theirs", "", None),
            None
        );
        assert_eq!(doc.text(), "mine");
        // Both changed, other lines: with the common ancestor both changes
        // are kept.
        let base = b"1\n2\n3\n";
        let seen = Provider::Dropbox.content_hash(base);
        let mut doc = Document::from_bytes(b"one\n2\n3\n");
        let theirs = b"1\n2\nthree\n";
        assert_eq!(
            merge(Provider::Dropbox, &mut doc, theirs, "?", Some(base)),
            None
        );
        assert_eq!(
            merge(Provider::Dropbox, &mut doc, theirs, &seen, Some(base)),
            Some(true)
        );
        assert_eq!(doc.text(), "one\n2\nthree\n");
    }

    #[test]
    fn typing_goes_on_while_a_change_arrives() {
        let over = b"1\n2\n3\n";
        let mut doc = Document::from_bytes(over);
        // Nothing typed.
        assert_eq!(
            arrive(&mut doc, b"1\n2\nx\n", Some(over), false),
            Arrived::Taken
        );
        assert_eq!(doc.text(), "1\n2\nx\n");
        // Typed in another line since the last report.
        let mut doc = Document::from_bytes(b"typed\n2\n3\n");
        assert_eq!(
            arrive(&mut doc, b"1\n2\nx\n", Some(over), true),
            Arrived::Merged
        );
        assert_eq!(doc.text(), "typed\n2\nx\n");
        // In the same line: the tab stays as it is.
        let mut doc = Document::from_bytes(b"typed\n2\n3\n");
        assert_eq!(
            arrive(&mut doc, b"y\n2\n3\n", Some(over), true),
            Arrived::Kept
        );
        assert_eq!(doc.text(), "typed\n2\n3\n");
        // A document too large to merge.
        assert_eq!(arrive(&mut doc, b"y\n", None, true), Arrived::Kept);
        assert_eq!(arrive(&mut doc, b"y\n", None, false), Arrived::Taken);
    }

    #[test]
    fn app_keys() {
        assert!(valid_app_key("4kjc4022n26oapc"));
        assert!(!valid_app_key(""));
        assert!(!valid_app_key("abc"));
        assert!(!valid_app_key("4kjc4022n26oapc "));
        assert!(!valid_app_key("https://dropbox.com/x"));
    }

    #[test]
    fn conflict_names() {
        assert_eq!(conflict_name("plan.md"), "plan (conflicted copy).md");
        assert_eq!(conflict_name("new 1"), "new 1 (conflicted copy)");
        assert_eq!(conflict_name(".bashrc"), ".bashrc (conflicted copy)");
    }

    #[test]
    fn remote_content_keeps_a_cloud_document_clean() {
        let mut doc = Document::from_bytes(b"a");
        apply(&mut doc, b"ab");
        assert_eq!(doc.text(), "ab");
        assert!(!doc.is_dirty());
        // A file of this device now differs from what is on disk.
        let mut doc = Document::from_bytes(b"a");
        doc.path = Some("a.txt".into());
        apply(&mut doc, "\u{feff}ab".as_bytes());
        assert!(doc.is_dirty());
        assert_eq!(doc.encoding, Encoding::Utf8Bom);
    }
}
