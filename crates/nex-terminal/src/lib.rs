//! Programs in terminals, and how they outlive the NotepadEX that started
//! them: an update, a restart, a crash.
//!
//! A pseudo-terminal ends with the process that holds it. So each shell gets
//! a process of its own, its host ([`host`]), which holds the terminal, runs
//! the program and remembers what it wrote ([`past`]). NotepadEX talks to it
//! ([`client`]) and may go away; the next one finds the host again by a file
//! in the settings folder and gets everything that was written.
//!
//! * They talk over a port of this computer. Whoever connects has to know
//!   the secret in that file, which only the user can read, and so does the
//!   host ([`wire`]).
//! * A host nobody is connected to ends its program after a while: how long
//!   is up to NotepadEX.
//! * A program in Restricted Mode is fenced in by its host (nex-fence), so
//!   the limits and what decides about its connections last as long as the
//!   program does.

pub mod client;
pub mod host;
mod past;
pub mod pty;
mod wire;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The argument that makes a program the host of a terminal.
pub const ARGUMENT: &str = "--terminal-host";

/// Rows and columns, and the whole in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
    pub width: u16,
    pub height: u16,
}

/// What runs in a terminal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Spec {
    pub argv: Vec<String>,
    /// On top of this process's variables.
    pub env: Vec<(String, String)>,
    pub dir: Option<PathBuf>,
    pub size: Size,
    /// It is a project's code and runs inside the fence.
    pub limits: Option<nex_fence::Limits>,
}

/// What a host tells the NotepadEX that connects.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Info {
    /// The program's process.
    pub pid: Option<u32>,
    pub restricted: bool,
    /// Others may type in it ([`nex_fence::Guest`]).
    #[serde(default)]
    pub guest: bool,
    /// The project whose sites it is limited to ([`nex_fence::Sites::id`]).
    pub sites: Option<String>,
}
