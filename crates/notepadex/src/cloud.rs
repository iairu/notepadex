//! Dropbox sync of the open documents (see the `nex-sync` crate): this
//! module mirrors the tabs into the sync engine and applies what the other
//! devices did to the tabs.
//!
//! * A tab is tracked as soon as it has a file or some text; an untouched
//!   "new 1" is nobody's work and stays local.
//! * Closing a tab closes the document everywhere. Quitting does not.
//! * A document closed on another device closes here too, unless it has
//!   changes that are saved nowhere on this device: then the tab stays.

use crate::app::{App, Tab};
use nex_core::{decode, Document, Encoding};
use nex_sync::host::{Command, Event, Host};
use nex_sync::{content_hash, Action, DocId, SessionId, SessionInfo, Status};

mod sessions;
use std::collections::HashMap;

/// Pseudo command: Settings > Dropbox Sync...
pub const CMD_CLOUD_SYNC: i32 = 900_000;
pub const CLOUD_SYNC_TITLE: &str = "Dropbox Sync...";
/// Pseudo command: Settings > Synced Sessions...
pub const CMD_CLOUD_SESSIONS: i32 = 900_001;
pub const CLOUD_SESSIONS_TITLE: &str = "Synced Sessions...";

/// The app key of the "NotepadEX" Dropbox app. It is public by design: the
/// link uses PKCE and no secret. Can be replaced at build time and, on the
/// desktop, at run time, with `NOTEPADEX_DROPBOX_APP_KEY`, and by the user
/// with an app of their own (Settings > Dropbox Sync... > Your own Dropbox
/// app), which lifts the limit of linked users of an app in development.
const DEFAULT_APP_KEY: Option<&str> = Some("4kjc4022n26oapc");

/// Where the key of the user's own Dropbox app is kept (configuration
/// folder on the desktop, `localStorage` in the web app).
const OWN_KEY_NAME: &str = "dropbox-app-key";

/// Seconds without typing before a change is sent.
const QUIET: f64 = 1.0;
/// Seconds between two looks at what the other devices did.
const POLL: f64 = 8.0;
const POLL_AFTER_ERROR: f64 = 30.0;

/// Where the key in use comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KeySource {
    /// `NOTEPADEX_DROPBOX_APP_KEY` in the environment (desktop).
    Environment,
    /// The user's own Dropbox app.
    Own,
    /// The key this build came with.
    BuiltIn,
}

fn env_key() -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(key) = std::env::var("NOTEPADEX_DROPBOX_APP_KEY") {
        if !key.trim().is_empty() {
            return Some(key.trim().to_owned());
        }
    }
    None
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

/// The key to link with: the environment, then the user's own app, then
/// the built-in one.
fn app_key() -> Option<(String, KeySource)> {
    env_key()
        .map(|k| (k, KeySource::Environment))
        .or_else(|| own_key().map(|k| (k, KeySource::Own)))
        .or_else(|| built_in_key().map(|k| (k, KeySource::BuiltIn)))
}

/// Dropbox app keys are 15 lowercase letters and digits; anything of that
/// shape, a little longer or shorter, is accepted.
fn valid_app_key(key: &str) -> bool {
    (8..=32).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// What decides whether a tab has to be sent again.
type Key = (u64, Encoding);

fn key(doc: &Document) -> Key {
    (doc.revision(), doc.encoding)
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
                path: parts.next().filter(|p| !p.is_empty()).map(str::to_owned),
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
/// holds for it. `seen` is the hash both last agreed on. Returns whether
/// the local content is the newer one and has to be sent, or `None` when
/// both changed and neither may replace the other.
fn merge(doc: &mut Document, bytes: &[u8], seen: &str) -> Option<bool> {
    let local = content_hash(&doc.to_bytes());
    let remote = content_hash(bytes);
    if local == remote {
        Some(false)
    } else if local == seen {
        apply(doc, bytes);
        Some(false)
    } else if remote == seen {
        Some(true)
    } else {
        None
    }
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
    /// Dropbox shows a code that the user pastes, instead of coming back.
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
    /// "Your own Dropbox app": the key being typed, and why it was refused.
    own_key_input: String,
    own_key_error: Option<String>,
    /// The window is closing while others stay open: its session is marked
    /// closed in the cloud before the program ends.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    closing_session: bool,
    /// The size limit of synced files, in MB per file.
    max_mb: u32,
    /// A close was sent that no sync has carried to the cloud yet.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    unsynced_close: bool,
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
        let mut cloud = Cloud {
            own_key_input: own_key().unwrap_or_default(),
            ..Cloud::default()
        };
        if let Some((key, source)) = app_key() {
            cloud.start(ctx, &key, source);
        }
        cloud
    }

    fn start(&mut self, ctx: &egui::Context, key: &str, source: KeySource) {
        let ctx = ctx.clone();
        let host = Host::new(key, move || ctx.request_repaint());
        sessions::start(self, &host);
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

    /// Links with another Dropbox app from now on: the user's own (`Some`)
    /// or the built-in one. Only while not linked: a link belongs to the
    /// app it was made with.
    fn use_app(&mut self, ctx: &egui::Context, own: Option<String>) {
        save_own_key(own.as_deref());
        let Some((key, source)) = app_key() else {
            return;
        };
        self.auth_url = None;
        self.open_error = None;
        self.paste_code = false;
        self.code.clear();
        self.link_error = None;
        match &self.host {
            Some(host) => {
                host.send(Command::SetAppKey { app_key: key });
                self.key_source = Some(source);
            }
            None => self.start(ctx, &key, source),
        }
    }

    /// The document of a tab in the cloud, which a session stores with
    /// the tab and gives back through [`restore`](Self::restore).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    /// Linked to a Dropbox account.
    pub fn linked(&self) -> bool {
        self.status.linked
    }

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
                        app.notify(ctx, "Dropbox is linked: the open documents are synced");
                    }
                }
                if !status.linked && cloud.status.linked {
                    // What is closed while unlinked stays in the cloud;
                    // linking again reports the tabs from scratch (the
                    // links tell which document each one was).
                    cloud.tracked.clear();
                    cloud.detached.clear();
                    cloud.sent_session = None;
                }
                // After a sync: something still to send means that
                // commands arrived after the round started, so go again
                // right away. (A batch of commands without a sync answers
                // with a status too; it leaves the schedule alone.)
                if cloud.syncing {
                    cloud.next_sync = now
                        + if status.last_error.is_some() {
                            POLL_AFTER_ERROR
                        } else if status.pending > 0 {
                            0.2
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
            Event::Sessions(list) => sessions::arrived(app, &mut cloud, list),
            Event::Previews(list) => sessions::previews_arrived(&mut cloud, list),
        }
    }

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
            && (report_tabs(app, &mut cloud, now) | sessions::report(app, &mut cloud))
        {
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
        // would leave this device unencrypted (crate::encryption).
        if tab.doc.is_encrypted() {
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
            let hash = content_hash(&content);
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
        Action::Open { id, name, bytes } => {
            if cloud.tab_of(&id).is_some() {
                return;
            }
            // The document may be a tab that is open already: a file of
            // this device, or a tab the session brought back.
            let link = cloud.links.iter().find(|l| l.doc == id).cloned();
            let path = link
                .as_ref()
                .and_then(|l| l.path.clone())
                .filter(|_| cfg!(not(target_arch = "wasm32")))
                .map(std::path::PathBuf::from);
            let seen = link.as_ref().map(|l| l.hash.as_str()).unwrap_or_default();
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
                match merge(&mut app.tabs[i].doc, &bytes, seen) {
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
                    if let Some(push) = merge(&mut doc, &bytes, seen) {
                        index = Some(open_tab(app, doc, ""));
                        push_local = push;
                    }
                }
            }
            // Otherwise (also when both sides changed): a tab of its own.
            let index = index.unwrap_or_else(|| open_tab(app, Document::from_bytes(&bytes), &name));
            let tab = &app.tabs[index];
            cloud.remember(tab, &id, content_hash(&bytes));
            cloud.track(tab, id);
            if push_local {
                // The tab is newer than the cloud: have it sent.
                if let Some(tracked) = cloud.tracked.get_mut(&tab.id) {
                    tracked.sent.0 = u64::MAX;
                }
            }
        }
        Action::Update { id, name, bytes } => {
            let Some(tab_id) = cloud.tab_of(&id) else {
                return;
            };
            let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) else {
                return;
            };
            apply(&mut tab.doc, &bytes);
            if tab.doc.path.is_none() {
                tab.untitled = name;
            }
            tab.view.reveal_caret = false;
            let tab = &*tab;
            cloud.remember(tab, &id, content_hash(&bytes));
            if let Some(tracked) = cloud.tracked.get_mut(&tab_id) {
                tracked.sent = key(&tab.doc);
                tracked.name = tab.name();
                tracked.changed = None;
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
        Action::Conflict { name, bytes, .. } => {
            // A tab like any other: it is synced as a document of its own.
            let name = conflict_name(&name);
            open_tab(app, Document::from_bytes(&bytes), &name);
            app.notify(
                ctx,
                format!("Changed on two devices: the other version is in \"{name}\""),
            );
        }
    }
}

/// Before the application quits: send what was typed last and wait a
/// moment for it to arrive. The documents stay in the cloud.
#[cfg(not(target_arch = "wasm32"))]
pub fn flush(app: &mut App) {
    let cloud = &mut app.cloud;
    if !cloud.status.linked {
        return;
    }
    let Some(host) = &cloud.host else { return };
    let mut changed = false;
    for tab in &app.tabs {
        if tab.doc.is_encrypted() {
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
        return;
    }
    host.send(Command::Sync);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut answers = if cloud.syncing { 2 } else { 1 };
    while answers > 0 {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        for event in host.wait(left) {
            if matches!(event, Event::Status(_)) {
                answers -= 1;
            }
        }
    }
}

/// Desktop: the window closes while others stay open. Its session is
/// marked closed in the cloud (by [`flush`], which follows), so that no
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

/// The session manager as a pane of the main window (floating or docked).
pub fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
    sessions::panel_ui(app, ui);
}

/// Settings > Synced Sessions...
pub fn open_sessions(app: &mut App) {
    sessions::show_manager(&mut app.cloud);
}

/// The "Dropbox Sync" window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    sessions::show_manager_window(app, ctx);
    if !app.cloud.window_open {
        return;
    }
    let cloud = &mut app.cloud;
    let mut open = true;
    crate::os_window::simple(
        ctx,
        "dropbox-sync",
        "Dropbox Sync",
        380.0,
        &mut open,
        |ui| {
            ui.set_width(380.0);
            ui.label(
                "The documents that are open are kept in your Dropbox, in the folder \
                 Apps/NotepadEX, and open on every device where NotepadEX is linked to \
                 the same account. Closing a document removes it from Dropbox and closes \
                 it on the other devices. Nothing else is uploaded.",
            );
            ui.add_space(8.0);
            let Some(host) = &cloud.host else {
                ui.label(
                    "This build of NotepadEX has no Dropbox app key. Sync works with a \
                     Dropbox app of your own: see below.",
                );
                ui.add_space(8.0);
                own_app(ui, ctx, cloud);
                return;
            };
            ui.horizontal(|ui| {
                ui.label("Largest file to sync:");
                let changed = ui
                    .add(
                        egui::DragValue::new(&mut cloud.max_mb)
                            .range(1..=MAX_MB)
                            .suffix(" MB"),
                    )
                    .on_hover_text(
                        "Per file. A larger document, picture or PDF stays on the device \
                         that has it and is not opened from Dropbox.",
                    )
                    .changed();
                if changed {
                    Host::save(MAX_MB_NAME, &cloud.max_mb.to_string());
                    host.send(Command::SetMaxDocBytes {
                        bytes: cloud.max_mb as usize * MB,
                    });
                    cloud.next_sync = 0.0;
                }
            });
            ui.add_space(6.0);
            if !cloud.ready {
                ui.label("Starting...");
            } else if cloud.status.linked {
                ui.label(format!(
                    "Linked. {} open document(s) are synced.",
                    cloud.tracked.len()
                ));
                match &cloud.status.last_error {
                    Some(e) => {
                        ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                    }
                    None if cloud.status.pending > 0 => {
                        ui.label("Sending changes...");
                    }
                    None => {
                        ui.label("Everything is up to date.");
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Sync now").clicked() {
                        cloud.next_sync = 0.0;
                    }
                    if ui.button(CLOUD_SESSIONS_TITLE).clicked() {
                        cloud.manager.open = true;
                        cloud.next_sync = 0.0;
                    }
                    if ui.button("Unlink").clicked() {
                        host.send(Command::Unlink);
                    }
                });
            } else if let Some(url) = cloud.auth_url.clone() {
                if let Some(e) = &cloud.open_error {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("The browser could not be opened ({e})."),
                    );
                    ui.label("Copy the address of the Dropbox page into your browser:");
                } else {
                    ui.label(
                        "Approve NotepadEX on the Dropbox page that opened in your browser. \
                         If no page opened, copy its address into your browser:",
                    );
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
                    if ui.button("Copy address").clicked() {
                        ctx.copy_text(url.clone());
                        cloud.copied = true;
                    }
                    if ui.button("Open in browser").clicked() {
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
            } else {
                if let Some(e) = &cloud.link_error {
                    ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                }
                if ui.button("Link Dropbox...").clicked() {
                    cloud.link_error = None;
                    cloud.paste_code = !host.begin_link();
                }
            }
            ui.add_space(8.0);
            own_app(ui, ctx, cloud);
        },
    );
    cloud.window_open = open;
}

const APP_CONSOLE: &str = "https://www.dropbox.com/developers/apps/create";

/// "Your own Dropbox app": links with an app the user registered instead of
/// the built-in one, which in development status takes 500 users at most.
fn own_app(ui: &mut egui::Ui, ctx: &egui::Context, cloud: &mut Cloud) {
    let source = cloud.key_source;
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
                            cloud.use_app(ctx, Some(key));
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
        let seen = content_hash(b"v1");
        // Same content: nothing to do.
        let mut doc = Document::from_bytes(b"v1");
        assert_eq!(merge(&mut doc, b"v1", ""), Some(false));
        // Only the cloud changed: its version is taken.
        assert_eq!(merge(&mut doc, b"v2", &seen), Some(false));
        assert_eq!(doc.text(), "v2");
        // Only this device changed: its version is sent.
        let mut doc = Document::from_bytes(b"mine");
        assert_eq!(merge(&mut doc, b"v1", &seen), Some(true));
        assert_eq!(doc.text(), "mine");
        // Both changed, or nothing is known: both are kept.
        assert_eq!(merge(&mut doc, b"theirs", &seen), None);
        assert_eq!(merge(&mut doc, b"theirs", ""), None);
        assert_eq!(doc.text(), "mine");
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
