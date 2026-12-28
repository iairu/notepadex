//! Cloud sync of NotepadEX: the documents that are open right now live in
//! a folder of the user's Dropbox, Google Drive or OneDrive that belongs to
//! NotepadEX alone ([`Provider`]), and nothing else does.
//!
//! * Opening a document uploads it, editing it uploads the new content and
//!   closing it deletes it from the cloud.
//! * Every other device of the same user opens, updates and closes the same
//!   documents, so the open work follows the user from device to device.
//!
//! The crate has no user interface and does no input or output by itself:
//! the host hands it a [`Platform`] (HTTP, randomness and a clock), which
//! lets the same engine run in the desktop application and, compiled to
//! WebAssembly, in the web application.
//!
//! # Layout in the cloud
//!
//! Each open document is one file, `/<document id>/<file name>`, holding
//! exactly the bytes that "Save" would write. The folder makes two documents
//! with the same name distinct and keeps the files readable in Dropbox and
//! OneDrive. (Google Drive's application data folder is flat and hidden:
//! there the file is named `<document id>/<file name>`.)
//!
//! With end-to-end encryption on ([`SyncEngine::encrypt`]), everything is
//! in `/encrypted/v1/` instead, with sealed contents and names.
//!
//! # Host protocol
//!
//! 1. Create a [`SyncEngine`] with the [`Client`] (service and application)
//!    and the state saved by the previous run ([`SyncEngine::state_json`]).
//! 2. Link the account once: [`SyncEngine::begin_authorize`] gives the URL
//!    to show to the user, [`SyncEngine::finish_authorize`] takes the code.
//! 3. Report the documents: [`SyncEngine::open`], [`SyncEngine::update`],
//!    [`SyncEngine::rename`] and [`SyncEngine::close`].
//! 4. Call [`SyncEngine::sync_once`] on a timer and after edits, and apply
//!    the returned [`Action`]s to the tabs.
//!
//! 5. Optionally, Settings Sync: name the settings files to keep the same
//!    on every device with [`SyncEngine::set_setting`] and write back the
//!    [`Action::Setting`]s; [`SyncEngine::set_documents`] turns the sync of
//!    documents off for a host that wants only its settings synced.
//!
//! 6. Optionally, synced folders: name them with
//!    [`SyncEngine::set_folders`]. Their files are read and written through
//!    [`Platform::folders`], whether or not a document shows them.
//!
//! 7. Optionally, the files that documents embed (the pictures of a note):
//!    name them with [`SyncEngine::set_embedded`]. They are read and written
//!    through [`Platform::embedded`].
//!
//! Quitting the application is not closing: the documents stay in the cloud
//! and come back as [`Action::Open`] on the next start, here or elsewhere.

mod auth;
mod crypt;
mod dropbox;
mod engine;
mod files;
mod gdrive;
mod hash;
#[cfg(feature = "host")]
pub mod host;
mod merge;
mod newest;
mod onedrive;
mod platform;
mod provider;
mod quickxor;
mod store;

pub use dropbox::Watched;
pub use engine::HeldFile;
#[cfg(feature = "host")]
pub(crate) use engine::CHANGED;
pub use engine::{
    Action, DocId, Encryption, FolderHere, FolderInfo, FolderState, LeftOut, LocalFolder, Manifest,
    SessionId, SessionInfo, Status, SyncEngine, SyncReport, DEFAULT_MAX_DOC_BYTES, MAX_DOC_BYTES,
    MAX_EMBEDDED_BYTES, MAX_SETTING_BYTES, MIN_PASSWORD_CHARS,
};
pub use files::{bad_name, EmbeddedHost, FolderHost, LocalFile, Place, Scan, Stamp, Version};
pub use hash::content_hash;
pub use merge::{merge_text, MAX_MERGE_BYTES};
pub use newest::Wrong;
pub use platform::{HttpRequest, HttpResponse, Platform, Progress, Step, SyncError};
pub use provider::{Client, Provider};
pub use quickxor::quick_xor_hash;
