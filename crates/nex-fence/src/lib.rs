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
//!   NotepadEX make once ([`set_up`]). NotepadEX's own program starts the
//!   fenced one ([`run_if_asked`]).
//!
//! A fenced program may also be limited to some sites ([`Settings::sites`]).
//! Its way out is a proxy in NotepadEX then (`proxy.rs`), and the system
//! closes every other:
//!
//! * Linux: a network of its own, with the proxy as all there is in it.
//!   Where programs may not have one, Landlock and a filter for system calls.
//! * macOS: the same sandbox profile.
//! * Windows: a rule of the Windows Firewall for a group of the account.
//!
//! The proxy keeps a log of connections ([`log()`]), also for programs that
//! may connect to any site, as far as they use it.
//!
//! What other programs do for a fenced one over a socket is not covered.
//!
//! Nothing is fenced until the application calls [`configure`] and [`set`].

mod log;
mod places;
mod proxy;
mod rules;
mod sites;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(windows)]
mod windows;

use rules::{Access, Rules};

pub use log::{Connection, Outcome};
pub use sites::site;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The kinds that are fenced.
    pub fenced: BTreeSet<Kind>,
    /// Programs that run without the fence ([`key`]).
    pub outside: BTreeSet<String>,
    pub folders: Vec<Folder>,
    /// The programs ([`key`]) that may only connect to these sites, each as
    /// [`site`] gives it. It counts for those that are fenced.
    pub sites: BTreeMap<String, Vec<String>>,
    /// Whether the connections of programs that may connect to any site go
    /// into the log. Those of limited ones always do.
    pub log: bool,
}

impl Settings {
    const fn new() -> Settings {
        Settings {
            fenced: BTreeSet::new(),
            outside: BTreeSet::new(),
            folders: Vec::new(),
            sites: BTreeMap::new(),
            log: true,
        }
    }

    /// Whether the user wants the program fenced.
    pub fn fences(&self, kind: Kind, id: &str) -> bool {
        self.fenced.contains(&kind) && !self.outside.contains(&key(kind, id))
    }

    /// The sites that program `key` is limited to.
    fn sites_of(&self, key: &str) -> Option<&Vec<String>> {
        let fenced = Kind::ALL.into_iter().any(|k| {
            (key.strip_prefix(k.key()))
                .and_then(|rest| rest.strip_prefix(':'))
                .is_some_and(|id| self.fences(k, id))
        });
        self.sites.get(key).filter(|_| fenced)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}

/// What of NotepadEX's own the programs need.
#[derive(Debug, Clone, Default)]
pub struct Setup {
    /// A folder of the fence's own, for temporary files and notes.
    pub data: PathBuf,
    /// Where NotepadEX installs servers, extensions and Node.js: they are
    /// read there.
    pub read: Vec<PathBuf>,
    /// The log of connections, where the programs cannot change it. Without
    /// one there is none.
    pub log: Option<PathBuf>,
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

type Wake = Arc<dyn Fn() + Send + Sync>;

struct State {
    setup: Option<Setup>,
    settings: Settings,
    seen: Vec<Seen>,
    /// Connections that were refused, until [`refusals`] takes them.
    refused: Vec<Connection>,
    wake: Option<Wake>,
}

static STATE: Mutex<State> = Mutex::new(State {
    setup: None,
    settings: Settings::new(),
    seen: Vec::new(),
    refused: Vec::new(),
    wake: None,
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

type Known = Option<(Instant, Result<(), String>)>;
/// What [`sites_support`] found.
static KNOWN: Mutex<Known> = Mutex::new(None);

/// Whether this system can limit programs to some sites, or why not.
/// Looked up again after a few seconds.
pub fn sites_support() -> Result<(), String> {
    support()?;
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, answer)) = &*known {
        if at.elapsed() < Duration::from_secs(3) {
            return answer.clone();
        }
    }
    #[cfg(target_os = "linux")]
    let answer = linux::sites_support();
    #[cfg(windows)]
    let answer = data()
        .ok_or_else(|| "not configured".to_string())
        .and_then(|d| windows::sites_support(&d));
    #[cfg(not(any(target_os = "linux", windows)))]
    let answer = Ok(());
    *known = Some((Instant::now(), answer.clone()));
    answer
}

/// What the log of connections has, the newest first.
pub fn log() -> Vec<Connection> {
    log_file().map(|f| log::read(&f)).unwrap_or_default()
}

pub fn clear_log() -> std::io::Result<()> {
    log_file().map_or(Ok(()), |f| log::clear(&f))
}

pub fn log_file() -> Option<PathBuf> {
    state().setup.as_ref().and_then(|s| s.log.clone())
}

/// The connections that were refused since this was asked last.
pub fn refusals() -> Vec<Connection> {
    std::mem::take(&mut state().refused)
}

/// `wake` is called when there are [`refusals`].
pub fn on_refusal(wake: impl Fn() + Send + Sync + 'static) {
    state().wake = Some(Arc::new(wake));
}

fn refused(c: Connection) {
    let wake = {
        let mut s = state();
        // (a program may try for ever while nobody looks)
        if s.refused.len() < 100 {
            s.refused.push(c);
        }
        s.wake.clone()
    };
    if let Some(wake) = wake {
        wake();
    }
}

/// The sites that program `key` is limited to now.
fn allowed_sites(key: &str) -> Option<Vec<String>> {
    state().settings.sites_of(key).cloned()
}

/// Makes the Windows account that fenced programs run as. Windows asks for
/// an administrator, so this takes as long as the user does.
#[cfg(windows)]
pub fn set_up() -> Result<(), String> {
    let result = windows::set_up(&data().ok_or("not configured")?);
    *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    result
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
        s.setup.is_some() && s.settings.fences(kind, id)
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
    let key = key(kind, id);
    let limited = state().setup.is_some() && allowed_sites(&key).is_some();
    if limited {
        // never without the limits the user asked for
        sites_support().map_err(|e| {
            format!("{name} is limited to some sites, which is not possible now: {e} See File > Program Access.")
        })?;
    }
    let door = way_out(kind, id, name, limited)?;
    let variables = door.iter().flat_map(|d| proxy::variables(d, limited));
    let variables: Vec<_> = variables.collect();
    let give = |mut cmd: Command| {
        for (name, value) in variables {
            match value {
                Some(v) => cmd.env(name, v),
                None => cmd.env_remove(name),
            };
        }
        cmd
    };
    if !is_fenced(kind, id) {
        return Ok(give(Command::new(program)));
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
    let only = door.as_ref().filter(|_| limited);
    fence(program, &rules, only, &setup.data).map(give)
}

/// The proxy for a program; `None` when its connections are its own affair.
fn way_out(kind: Kind, id: &str, name: &str, limited: bool) -> Result<Option<proxy::Door>, String> {
    let wanted = {
        let s = state();
        limited || (s.settings.log && s.setup.as_ref().is_some_and(|s| s.log.is_some()))
    };
    if !wanted {
        return Ok(None);
    }
    let client = proxy::Client {
        key: key(kind, id),
        name: name.to_string(),
    };
    let door = proxy::Outer::from_env()
        .map_err(|e| format!("This computer uses {e}, which NotepadEX cannot use."))
        .and_then(|_| proxy::door(client).map_err(|e| e.to_string()));
    match door {
        Ok(d) => Ok(Some(d)),
        Err(e) if limited => Err(format!("{name} cannot be limited to its sites: {e}")),
        // (it connects as it would without NotepadEX)
        Err(_) => Ok(None),
    }
}

/// A command that runs `program` with exactly these rules, and with `only`
/// that way to the network.
#[cfg_attr(not(windows), allow(unused_variables))]
fn fence(
    program: &Path,
    rules: &Rules,
    only: Option<&proxy::Door>,
    data: &Path,
) -> Result<Command, String> {
    #[cfg(target_os = "linux")]
    let mut cmd = linux::command(program, rules, only)?;
    #[cfg(target_os = "macos")]
    let mut cmd = macos::command(program, rules, only.map(|d| d.port));
    #[cfg(windows)]
    let mut cmd = windows::command(program, rules, only.is_some(), data)?;
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let mut cmd = Command::new(program);
    // others that act for whoever asks: the keys in ssh-agent, and the
    // desktop's services, which start programs outside the fence
    cmd.env_remove("SSH_AUTH_SOCK")
        .env_remove("DBUS_SESSION_BUS_ADDRESS");
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_count_for_fenced_programs() {
        let mut s = Settings::default();
        let k = key(Kind::Agent, "a:b");
        s.sites.insert(k.clone(), vec!["example.com".into()]);
        assert!(s.sites_of(&k).is_none());
        s.fenced.insert(Kind::Agent);
        assert!(s.sites_of(&k).is_some());
        assert!(s.sites_of("agents:other").is_none());
        s.outside.insert(k.clone());
        assert!(s.sites_of(&k).is_none());
    }
}
