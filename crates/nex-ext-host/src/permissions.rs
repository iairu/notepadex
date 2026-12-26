//! What an extension has to ask for before the host does it (see
//! [`nex_ext::permissions`]).

use nex_core::ssh::Server;
pub use nex_ext::permissions::{node, npm, text, web, Access, Request};
use std::path::Path;

/// A program that extension `work` (its own folder) wants to start, on
/// this computer or on `server`. `program` is a full path, or a name that
/// is looked up.
pub fn run(
    work: &Path,
    program: &str,
    args: &[String],
    env: &[(String, String)],
    server: Option<&Server>,
) -> Request {
    let found = match server {
        None if !program.contains(['/', '\\']) => {
            nex_lsp::install::which(program, None, "").map(|p| p.to_string_lossy().into_owned())
        }
        _ => None,
    };
    let there = server.map(nex_core::there::label);
    let program = found.as_deref().unwrap_or(program);
    nex_ext::permissions::run(work, program, args, env, there.as_deref())
}
