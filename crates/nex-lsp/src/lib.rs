//! Language server support for NotepadEX.
//!
//! The same model as zedex (the Zed fork NotepadEX takes its editing core
//! from): each language has a list of language servers it can use, the
//! first one installed wins, and one server process runs per server and
//! project root. Unlike zedex this crate does not depend on an async
//! runtime or on the UI toolkit: a worker thread owns the servers, the
//! editor sends it [`Command`]s through [`LspManager`] and polls
//! [`Event`]s back once per frame.
//!
//! Positions on the wire are LSP positions (zero-based line, UTF-16
//! column); [`position`] converts them to and from char offsets.

pub mod builtin;
pub mod config;
pub mod features;
pub mod install;
mod manager;
pub mod position;
mod process;
pub mod python;
mod rpc;
pub mod servers;
mod uri;

pub use config::Config;
pub use features::{Answer, HierarchyItem, Query, Triggers, Way, WorkspaceEdit};
pub use manager::{
    Command, CompletionItem, Diagnostic, DocId, Event, Exit, Location, LspManager, Position, Range,
    ServerState, Severity, TextEdit,
};
pub use servers::{ServerSpec, SERVERS};
pub use uri::{path_from_uri, path_to_uri};
