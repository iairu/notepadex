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
//! In the web app there are no processes and no threads: the servers are
//! web workers (`web.rs`, their code in `web/`), and what the worker thread
//! does happens inside [`LspManager::send`] and [`LspManager::poll`].
//!
//! Positions on the wire are LSP positions (zero-based line, UTF-16
//! column); [`position`] converts them to and from char offsets.

pub mod builtin;
pub mod config;
#[cfg(not(target_arch = "wasm32"))]
pub mod copilot;
pub mod features;
#[cfg_attr(target_arch = "wasm32", path = "install_web.rs")]
pub mod install;
mod manager;
#[cfg(not(target_arch = "wasm32"))]
pub mod pins;
pub mod position;
#[cfg(not(target_arch = "wasm32"))]
pub mod process;
pub mod python;
#[cfg(not(target_arch = "wasm32"))]
pub mod python_packages;
mod rpc;
// the web app's documents are in no folder
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod scope;
pub mod servers;
#[cfg(not(target_arch = "wasm32"))]
pub mod share;
pub mod toolchain;
// a browser reaches neither WSL nor remote servers
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod uri;
#[cfg(target_arch = "wasm32")]
pub mod web;

/// Has a language server that runs on another computer keep to the limits
/// the user chose: given that computer, the kind, the server's id and
/// name, its program, what it needs and the script that starts it, the script to run
/// instead; `None` when it has no limits there. The application sets it.
#[cfg(not(target_arch = "wasm32"))]
pub static FENCE_THERE: std::sync::OnceLock<FenceThere> = std::sync::OnceLock::new();
#[cfg(not(target_arch = "wasm32"))]
pub type FenceThere = fn(
    &nex_core::ssh::Server,
    nex_fence::Kind,
    &str,
    &str,
    &str,
    nex_fence::Needs,
    &str,
) -> Result<Option<String>, String>;

pub use config::Config;
pub use features::{Answer, HierarchyItem, Query, Triggers, Way, WorkspaceEdit};
pub use manager::expand_snippet;
pub use manager::{
    Command, CompletionItem, Consent, Diagnostic, DocId, Event, Exit, Location, LspManager,
    Position, Range, ServerState, Severity, Text, TextEdit,
};
pub use servers::{ServerSpec, SERVERS};
pub use uri::{path_from_uri, path_to_uri};
