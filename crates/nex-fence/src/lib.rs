//! The fence around outside programs: external agents, MCP servers and
//! language servers reach the project, their own files and the tools
//! installed on the computer, not the rest of the user's files.
//!
//! What is closed is the home folder, other users' and other drives.
//! [`places`] says what of it is open again. The system keeps the rules, for the program
//! and everything it starts:
//!
//! * Linux: Landlock, from Linux 5.13 on.
//! * macOS: a sandbox profile, given to `sandbox-exec`.
//! * Windows: a user account of its own, which an administrator lets
//!   NotepadEX make once ([`set_up`]), and a restricted token. NotepadEX's
//!   own program starts the fenced one ([`run_if_asked`]).
//!
//! It is about files. Fenced programs use the network, and what other
//! programs do for them over a socket is not covered.
//!
//! Nothing is fenced until the application calls [`configure`] and [`set`].

mod places;
mod rules;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(windows)]
mod windows;

use rules::{Access, Rules};

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};

/// What a program is to NotepadEX.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// An external agent (Agent Client Protocol).
    Agent,
    /// An MCP server.
    Mcp,
    /// A language server.
    Server,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Agent, Kind::Mcp, Kind::Server];

    /// Its name in the settings.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Agent => "agents",
            Kind::Mcp => "mcpServers",
            Kind::Server => "languageServers",
        }
    }
}

/// How a program is kept in the settings: `agents:claude-code`.
pub fn key(kind: Kind, id: &str) -> String {
    format!("{}:{id}", kind.key())
}

/// A folder or file the user opened to every fenced program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    pub write: bool,
}

/// The user's choices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// The kinds that are fenced.
    pub fenced: BTreeSet<Kind>,
    /// Programs that run without the fence ([`key`]).
    pub outside: BTreeSet<String>,
    pub folders: Vec<Folder>,
}

/// What of NotepadEX's own the programs need.
#[derive(Debug, Clone, Default)]
pub struct Setup {
    /// A folder of the fence's own, for temporary files and notes.
    pub data: PathBuf,
    /// Where NotepadEX installs servers, extensions and Node.js: they are
    /// read there.
    pub read: Vec<PathBuf>,
}

/// What one program needs besides what every one gets.
#[derive(Debug, Clone, Default)]
pub struct Needs {
    /// The project.
    pub write: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    /// Variables it is started with that name tools: `PATH`, `VIRTUAL_ENV`.
    pub tools: Vec<(String, String)>,
    /// Its arguments and variables, as the user gave them: the files and
    /// folders they name are opened too.
    pub named: Vec<String>,
}

/// A program that was started since NotepadEX runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub kind: Kind,
    pub id: String,
    pub name: String,
}

struct State {
    setup: Option<Setup>,
    settings: Settings,
    seen: Vec<Seen>,
}

static STATE: Mutex<State> = Mutex::new(State {
    setup: None,
    settings: Settings {
        fenced: BTreeSet::new(),
        outside: BTreeSet::new(),
        folders: Vec::new(),
    },
    seen: Vec::new(),
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Said once, as the application starts.
pub fn configure(setup: Setup) {
    state().setup = Some(setup);
}

/// The user's choices, for the programs started from now on.
pub fn set(settings: Settings) {
    state().settings = settings;
}

/// The fence's own folder ([`Setup::data`]).
pub fn data() -> Option<PathBuf> {
    state().setup.as_ref().map(|s| s.data.clone())
}

pub fn settings() -> Settings {
    state().settings.clone()
}

/// The programs started since NotepadEX runs, by kind and name.
pub fn seen() -> Vec<Seen> {
    state().seen.clone()
}

/// Whether this system can fence programs in, or why not.
pub fn support() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    return linux::support();
    #[cfg(target_os = "macos")]
    return macos::support();
    #[cfg(windows)]
    return if data().is_some_and(|d| windows::is_set_up(&d)) {
        Ok(())
    } else {
        Err("Windows needs a user account of its own for these programs.".into())
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    Err("NotepadEX can do this on Linux, macOS and Windows only.".into())
}

/// Makes the Windows account that fenced programs run as. Windows asks for
/// an administrator, so this takes as long as the user does.
#[cfg(windows)]
pub fn set_up() -> Result<(), String> {
    windows::set_up(&data().ok_or("not configured")?)
}

/// Removes the Windows account again. Programs run without the fence then.
#[cfg(windows)]
pub fn remove() -> Result<(), String> {
    windows::remove(&data().ok_or("not configured")?)
}

/// On Windows, does what this process was started for when that is a part of
/// the fence, and never returns then. First thing in `main`.
pub fn run_if_asked() {
    #[cfg(windows)]
    windows::run_if_asked();
}

/// Whether program `id` is fenced in when it starts now.
pub fn is_fenced(kind: Kind, id: &str) -> bool {
    let wanted = {
        let s = state();
        s.setup.is_some()
            && s.settings.fenced.contains(&kind)
            && !s.settings.outside.contains(&key(kind, id))
    };
    wanted && support().is_ok()
}

/// A command that runs `program`, inside the fence when [`is_fenced`].
/// Arguments, variables and pipes are added to it as to any other.
pub fn command(
    kind: Kind,
    id: &str,
    name: &str,
    program: &Path,
    needs: &Needs,
) -> Result<Command, String> {
    {
        let mut s = state();
        let new = Seen {
            kind,
            id: id.to_string(),
            name: name.to_string(),
        };
        if !s.seen.contains(&new) {
            s.seen.push(new);
            s.seen
                .sort_by_cached_key(|s| (s.kind, s.name.to_lowercase()));
        }
    }
    if !is_fenced(kind, id) {
        return Ok(Command::new(program));
    }
    let (setup, folders) = {
        let s = state();
        (
            s.setup.clone().unwrap_or_default(),
            s.settings.folders.clone(),
        )
    };
    let _ = std::fs::create_dir_all(&setup.data);
    let rules = places::rules(kind, id, program, needs, &setup, &folders);
    fence(program, &rules, &setup.data)
}

/// A command that runs `program` with exactly these rules.
#[cfg_attr(not(windows), allow(unused_variables))]
fn fence(program: &Path, rules: &Rules, data: &Path) -> Result<Command, String> {
    #[cfg(target_os = "linux")]
    let mut cmd = linux::command(program, rules)?;
    #[cfg(target_os = "macos")]
    let mut cmd = macos::command(program, rules);
    #[cfg(windows)]
    let mut cmd = windows::command(program, rules, data)?;
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let mut cmd = Command::new(program);
    // others that act for whoever asks: the keys in ssh-agent, and the
    // desktop's services, which start programs outside the fence
    cmd.env_remove("SSH_AUTH_SOCK")
        .env_remove("DBUS_SESSION_BUS_ADDRESS");
    Ok(cmd)
}
