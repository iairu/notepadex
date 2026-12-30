//! Ready-made hosts for the engine. The user interface talks to the engine
//! through a [`Host`]: it sends [`Command`]s, which never block, and polls
//! for [`Event`]s once a frame.
//!
//! On the desktop the engine runs on a worker thread and uses blocking
//! HTTP; in the browser it runs as a task on the page's event loop and uses
//! `fetch`. Both keep the link to the account between runs: in
//! `sync.json` of the configuration folder (its token in the system's
//! credential store, if the application has one: `Vault`), and in
//! `localStorage` (the link and the key through the application's own
//! `Vault`).
//!
//! The redirect URIs below have to be registered, character for character,
//! with the application: in the Dropbox App Console, as authorized redirect
//! URIs of the Google OAuth clients, and as redirect URIs of the Microsoft
//! application (desktop: "Mobile and desktop applications"; web: "Single-page
//! application").

use crate::{
    Action, Client, DocId, FolderInfo, LeftOut, LocalFolder, Platform, Progress, SessionId,
    SessionInfo, Status, SyncEngine,
};
use std::collections::HashMap;

#[cfg(not(target_arch = "wasm32"))]
mod disk;
#[cfg(not(target_arch = "wasm32"))]
pub use disk::DiskFolders;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{Host, Vault};

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::{Host, Vault};

/// Where the service sends the browser back to on the desktop: a listener that
/// lives on this port of the machine itself while a link is in progress.
pub const DESKTOP_REDIRECT_PORT: u16 = 48735;
pub const DESKTOP_REDIRECT_URI: &str = "http://127.0.0.1:48735/";
/// The web application's own address.
pub const WEB_REDIRECT_URI: &str = "https://www.notepadex.com/app/";

/// The content of a document on its way to the engine.
pub enum Content {
    Bytes(Vec<u8>),
    /// Put together by the engine's thread: that takes a while for a long
    /// document, and the window does not wait for it.
    Later(Box<dyn FnOnce() -> Vec<u8> + Send>),
}

impl Content {
    pub fn later(make: impl FnOnce() -> Vec<u8> + Send + 'static) -> Content {
        Content::Later(Box::new(make))
    }

    fn into_bytes(self) -> Vec<u8> {
        match self {
            Content::Bytes(bytes) => bytes,
            Content::Later(make) => make(),
        }
    }
}

impl From<Vec<u8>> for Content {
    fn from(bytes: Vec<u8>) -> Content {
        Content::Bytes(bytes)
    }
}

impl std::fmt::Debug for Content {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Content::Bytes(bytes) => write!(f, "Content({} bytes)", bytes.len()),
            Content::Later(_) => f.write_str("Content(..)"),
        }
    }
}

#[derive(Debug)]
pub enum Command {
    /// Start linking; answered by [`Event::OpenUrl`].
    BeginLink {
        redirect_uri: Option<String>,
    },
    /// The code Dropbox gave, with the `state` of the redirect if any.
    FinishLink {
        code: String,
        state: Option<String>,
    },
    CancelLink,
    Unlink,
    /// Use another Dropbox app from now on: [`SyncEngine::set_app_key`].
    SetAppKey {
        app_key: String,
    },
    /// Use another service or application: [`SyncEngine::set_client`].
    SetClient {
        client: Client,
    },
    Open {
        id: DocId,
        name: String,
        content: Content,
        /// See [`SyncEngine::open_with_id`]; `None` for a new document.
        seen: Option<String>,
        /// The tab comes from the host's session: [`SyncEngine::restore`].
        restored: bool,
    },
    Update {
        id: DocId,
        content: Content,
    },
    Rename {
        id: DocId,
        name: String,
    },
    Close {
        id: DocId,
    },
    /// Stop tracking without closing: [`SyncEngine::forget`].
    Forget {
        id: DocId,
    },
    /// [`SyncEngine::attach`].
    Attach {
        session: Option<SessionId>,
    },
    /// [`SyncEngine::set_session`].
    SetSession {
        order: Vec<DocId>,
        active: Option<DocId>,
        device: String,
    },
    /// [`SyncEngine::remove_session`].
    RemoveSession {
        session: SessionId,
    },
    /// [`SyncEngine::close_session`].
    CloseSession,
    /// [`SyncEngine::set_max_doc_bytes`].
    SetMaxDocBytes {
        bytes: usize,
    },
    /// [`SyncEngine::merge_sessions`].
    MergeSessions {
        into: Option<SessionId>,
        from: Vec<SessionId>,
    },
    /// [`SyncEngine::set_documents`].
    SetDocuments {
        on: bool,
    },
    /// [`SyncEngine::set_paused`].
    SetPaused {
        on: bool,
    },
    /// [`SyncEngine::set_setting`].
    SetSetting {
        name: String,
        bytes: Vec<u8>,
    },
    /// [`SyncEngine::forget_setting`].
    ForgetSetting {
        name: String,
    },
    /// [`SyncEngine::set_setting_scope`].
    SetSettingScope {
        scope: Vec<String>,
    },
    /// [`SyncEngine::set_folders`].
    SetFolders {
        folders: Vec<LocalFolder>,
        device: String,
    },
    /// [`SyncEngine::set_embedded`].
    SetEmbedded {
        id: DocId,
        folder: Option<String>,
        files: Vec<String>,
    },
    /// [`SyncEngine::remove_folder`].
    RemoveFolder {
        id: String,
    },
    /// [`SyncEngine::answer_folder`].
    AnswerFolder {
        id: String,
        delete: bool,
    },
    /// [`SyncEngine::encrypt`]; like the four that follow, answered by
    /// [`Event::Encryption`].
    Encrypt {
        password: Password,
    },
    /// [`SyncEngine::unlock`].
    Unlock {
        password: Password,
    },
    /// [`SyncEngine::change_password`].
    ChangePassword {
        password: Password,
    },
    /// [`SyncEngine::decrypt`].
    Decrypt,
    /// [`SyncEngine::restore_key`].
    RestoreKey,
    /// [`SyncEngine::stop_encryption`].
    StopEncryption,
    /// [`SyncEngine::encrypt_rest`].
    EncryptRest,
    /// [`SyncEngine::keep_held`].
    KeepHeld,
    /// [`SyncEngine::accept_held`].
    AcceptHeld,
    /// The beginning of these documents: answered by [`Event::Previews`].
    Preview {
        docs: Vec<DocId>,
    },
    Sync,
}

/// A password on its way to the engine, which no log shows.
pub struct Password(pub String);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

#[derive(Debug)]
pub enum Event {
    /// Show this page to the user to approve the link.
    OpenUrl(String),
    LinkFailed(String),
    /// The user approved, and this device is linked. The first sync, which
    /// can take minutes, begins: its [`Event::Status`] follows. Until then
    /// the host reports no documents.
    Linked,
    /// What the engine is busy with, until the next [`Event::Status`].
    Progress(Progress),
    /// Apply these to the tabs.
    Actions(Vec<Action>),
    /// After a sync: the documents that are the same here and in the cloud
    /// with the hash of their content ([`SyncEngine::agreed`]).
    Agreed(Vec<(DocId, String)>),
    /// After a sync without error: the sessions in the cloud
    /// ([`SyncEngine::sessions`]).
    Sessions(Vec<SessionInfo>),
    /// After a sync: the synced folders ([`SyncEngine::folders`]).
    Folders(Vec<FolderInfo>),
    /// After a sync: the embedded files that are too large
    /// ([`SyncEngine::left_out`]).
    LeftOut(Vec<LeftOut>),
    /// Whether a change of the encryption was accepted.
    Encryption(Result<(), String>),
    /// The beginning of documents a [`Command::Preview`] asked for.
    Previews(Vec<(DocId, String)>),
    /// Sent after every batch of commands, but for one with [`Event::Linked`].
    Status(Status),
    /// The service says that something in the cloud changed: send
    /// [`Command::Sync`]. (Dropbox only: [`SyncEngine::watch_request`].)
    Changed,
}

/// How much of a document a session preview shows.
const PREVIEW_BYTES: usize = 2048;

/// Where the key of the encryption is kept between runs, apart from the
/// link: every window of a device writes the link, and one that does not
/// have the key yet must not take it from the others.
const KEY_NAME: &str = "sync-key";
/// What this device knows of the newest state of the encrypted cloud.
const NEWEST_NAME: &str = "sync-newest";

/// The key as it was last loaded or saved.
#[derive(Default)]
pub(crate) struct KeyKeeper {
    known: Option<String>,
}

impl KeyKeeper {
    /// Before a batch: takes the key another window of this device was
    /// given, if the engine waits for one. `load` reads what is kept.
    pub fn before<P: Platform>(
        &mut self,
        engine: &mut SyncEngine,
        platform: &P,
        load: impl FnOnce() -> Option<String>,
    ) {
        let gone = matches!(engine.encryption(), crate::Encryption::KeyGone { .. });
        if !engine.wants_key() && !gone {
            return;
        }
        let kept = load();
        if gone {
            if kept.is_none() && self.known.is_some() {
                // Turned off in another window of this device, or the user
                // agreed to it there.
                engine.stop_encryption(platform);
                self.known = None;
            }
            return;
        }
        if kept.is_some() && kept != self.known {
            if let Some(text) = &kept {
                engine.load_key(text);
            }
            self.known = kept;
        }
    }

    /// At the start.
    pub fn start(&mut self, engine: &mut SyncEngine, kept: Option<String>) {
        if let Some(text) = &kept {
            engine.load_key(text);
        }
        self.known = kept;
    }

    /// After a batch: what is to be kept from now on (`Some(None)`:
    /// nothing), if that changed.
    pub fn after(&mut self, engine: &SyncEngine) -> Option<Option<String>> {
        let now = engine.key_json();
        if now == self.known {
            return None;
        }
        self.known.clone_from(&now);
        Some(now)
    }
}

/// Where in a batch each document is updated last.
fn last_updates(commands: &[Command]) -> HashMap<DocId, usize> {
    let updates = commands.iter().enumerate().filter_map(|(at, c)| match c {
        Command::Update { id, .. } => Some((id.clone(), at)),
        _ => None,
    });
    updates.collect()
}

/// Runs a batch of commands. Returns the events and, when the link to the
/// account changed, the state to save. After [`Event::Linked`] the caller
/// saves it, passes the events on and goes on with a [`Command::Sync`]: the
/// link is kept and shown before the first sync, however long that takes.
pub(crate) async fn handle<P: Platform>(
    engine: &mut SyncEngine,
    platform: &P,
    commands: Vec<Command>,
) -> (Vec<Event>, Option<String>) {
    let before = engine.state_json();
    let mut events = Vec::new();
    let mut sync = false;
    let mut linked = false;
    let last_update = last_updates(&commands);
    for (at, command) in commands.into_iter().enumerate() {
        match command {
            Command::BeginLink { redirect_uri } => {
                if redirect_uri.is_none() && !engine.provider().shows_code() {
                    events.push(Event::LinkFailed(format!(
                        "{} has to send the browser back to NotepadEX, on port {}, which \
                         another program uses. Close it and try again.",
                        engine.provider(),
                        DESKTOP_REDIRECT_PORT
                    )));
                    continue;
                }
                let url = engine.begin_authorize(platform, redirect_uri.as_deref());
                events.push(Event::OpenUrl(url));
            }
            Command::FinishLink { code, state } => {
                match engine
                    .finish_authorize(platform, &code, state.as_deref())
                    .await
                {
                    Ok(()) => linked = true,
                    Err(e) => events.push(Event::LinkFailed(e.message(engine.provider()))),
                }
            }
            Command::CancelLink => engine.cancel_authorize(),
            Command::Unlink => engine.unlink(platform).await,
            Command::SetAppKey { app_key } => engine.set_app_key(platform, &app_key).await,
            Command::SetClient { client } => engine.set_client(platform, client).await,
            Command::Open {
                id,
                name,
                content,
                seen,
                restored,
            } => {
                let bytes = content.into_bytes();
                if restored {
                    engine.restore(&id, &name, bytes, seen.as_deref());
                } else {
                    engine.open_with_id(&id, &name, bytes, seen.as_deref());
                }
            }
            Command::Update { id, content } => {
                // Only the last of several: while a round took long, more
                // was typed.
                if last_update.get(&id) == Some(&at) {
                    engine.update(&id, content.into_bytes());
                }
            }
            Command::Rename { id, name } => engine.rename(&id, &name),
            Command::Close { id } => engine.close(&id),
            Command::Forget { id } => {
                engine.forget(&id);
                platform.drop_base(Some(&id));
            }
            Command::Attach { session } => engine.attach(session.as_deref()),
            Command::SetSession {
                order,
                active,
                device,
            } => engine.set_session(order, active, &device),
            Command::RemoveSession { session } => engine.remove_session(&session),
            Command::CloseSession => engine.close_session(),
            Command::SetMaxDocBytes { bytes } => engine.set_max_doc_bytes(bytes),
            Command::MergeSessions { into, from } => {
                engine.merge_sessions(into.as_deref(), &from);
            }
            Command::SetDocuments { on } => engine.set_documents(on),
            Command::SetPaused { on } => engine.set_paused(on),
            Command::SetSetting { name, bytes } => engine.set_setting(&name, bytes),
            Command::ForgetSetting { name } => engine.forget_setting(&name),
            Command::SetSettingScope { scope } => engine.set_setting_scope(scope),
            Command::SetFolders { folders, device } => engine.set_folders(folders, &device),
            Command::SetEmbedded { id, folder, files } => engine.set_embedded(&id, folder, files),
            Command::RemoveFolder { id } => engine.remove_folder(&id),
            Command::AnswerFolder { id, delete } => engine.answer_folder(&id, delete),
            Command::Encrypt { password } => {
                let result = engine.encrypt(platform, &password.0).await;
                sync |= result.is_ok();
                events.push(Event::Encryption(result));
            }
            Command::Unlock { password } => {
                let result = engine.unlock(platform, &password.0).await;
                sync |= result.is_ok();
                events.push(Event::Encryption(result));
            }
            Command::ChangePassword { password } => {
                let result = engine.change_password(platform, &password.0).await;
                events.push(Event::Encryption(result));
            }
            Command::Decrypt => {
                let result = engine.decrypt(platform).await;
                sync |= result.is_ok();
                events.push(Event::Encryption(result));
            }
            Command::RestoreKey => {
                let result = engine.restore_key(platform).await;
                sync |= result.is_ok();
                events.push(Event::Encryption(result));
            }
            Command::StopEncryption => {
                engine.stop_encryption(platform);
                sync = true;
            }
            Command::EncryptRest => {
                engine.encrypt_rest();
                sync = true;
            }
            Command::KeepHeld => {
                engine.keep_held(platform);
                sync = true;
            }
            Command::AcceptHeld => {
                engine.accept_held();
                sync = true;
            }
            // (paused, nothing is asked of the service)
            Command::Preview { .. } if engine.is_paused() => {}
            Command::Preview { docs } => {
                let previews = engine.preview(platform, &docs, PREVIEW_BYTES).await;
                events.push(Event::Previews(previews));
            }
            Command::Sync => sync = true,
        }
    }
    if linked && engine.is_linked() {
        events.push(Event::Linked);
        let state = engine.state_json();
        return (events, (state != before).then_some(state));
    }
    if sync && engine.is_linked() && !engine.is_paused() {
        let report = engine.sync_once(platform).await;
        if !report.actions.is_empty() {
            events.push(Event::Actions(report.actions));
        }
        // (While nothing is synced, what is known of the cloud is old.)
        if engine.encryption().syncs() {
            events.push(Event::Agreed(engine.agreed()));
            if report.error.is_none() && engine.documents() {
                events.push(Event::Sessions(engine.sessions()));
            }
            events.push(Event::Folders(engine.folders()));
            events.push(Event::LeftOut(engine.left_out()));
        }
    }
    events.push(Event::Status(engine.status()));
    let after = engine.state_json();
    (events, (after != before).then_some(after))
}

/// Reads `code` and `state` from the query of a redirect.
pub(crate) fn parse_redirect(query: &str) -> Option<(String, Option<String>)> {
    let mut code = None;
    let mut state = None;
    for pair in query.trim_start_matches('?').split('&') {
        match pair.split_once('=') {
            Some(("code", v)) => code = Some(v.to_owned()),
            Some(("state", v)) => state = Some(v.to_owned()),
            _ => {}
        }
    }
    Some((code?, state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_content_of_a_batch_is_made() {
        let update = |id: &str, content| Command::Update {
            id: id.into(),
            content,
        };
        let batch = vec![
            update("a", Content::later(|| unreachable!("a newer one follows"))),
            update("b", b"b".to_vec().into()),
            Command::Sync,
            update("a", Content::later(|| b"new".to_vec())),
        ];
        let last = last_updates(&batch);
        assert_eq!(last[&DocId::from("a")], 3);
        assert_eq!(last[&DocId::from("b")], 1);
    }

    #[test]
    fn redirect_query() {
        assert_eq!(
            parse_redirect("?code=abc-1_2&state=ff00"),
            Some(("abc-1_2".into(), Some("ff00".into())))
        );
        assert_eq!(parse_redirect("?error=access_denied&state=ff00"), None);
        assert_eq!(parse_redirect(""), None);
    }
}
