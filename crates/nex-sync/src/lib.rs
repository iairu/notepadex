//! Cloud sync of NotepadEX: the documents that are open right now live in
//! the user's Dropbox app folder, and nothing else does.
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
//! # Layout in Dropbox
//!
//! Each open document is one file, `/<document id>/<file name>`, holding
//! exactly the bytes that "Save" would write. The folder makes two documents
//! with the same name distinct and keeps the files readable in Dropbox.
//!
//! # Host protocol
//!
//! 1. Create a [`SyncEngine`] with the Dropbox app key and the state saved
//!    by the previous run ([`SyncEngine::state_json`]).
//! 2. Link the account once: [`SyncEngine::begin_authorize`] gives the URL
//!    to show to the user, [`SyncEngine::finish_authorize`] takes the code.
//! 3. Report the documents: [`SyncEngine::open`], [`SyncEngine::update`],
//!    [`SyncEngine::rename`] and [`SyncEngine::close`].
//! 4. Call [`SyncEngine::sync_once`] on a timer and after edits, and apply
//!    the returned [`Action`]s to the tabs.
//!
//! Quitting the application is not closing: the documents stay in the cloud
//! and come back as [`Action::Open`] on the next start, here or elsewhere.

mod auth;
mod dropbox;
mod engine;
mod hash;
#[cfg(feature = "host")]
pub mod host;
mod platform;

pub use engine::{
    Action, DocId, Manifest, SessionId, SessionInfo, Status, SyncEngine, SyncReport,
    DEFAULT_MAX_DOC_BYTES, MAX_DOC_BYTES,
};
pub use hash::content_hash;
pub use platform::{HttpRequest, HttpResponse, Platform, SyncError};
