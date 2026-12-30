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
//!
//! A project's own code (its tasks, tests...) runs inside a narrower fence,
//! [`Limits`]: such a program may mean harm, so what the project's files
//! name is not opened, and it gets none of the keys in the environment. It
//! is also kept from the services that start programs for whoever asks, and
//! it can be limited to some sites too ([`Sites`]). It still reaches other
//! programs on this computer, and is reached by them: on Linux NotepadEX
//! decides about each of its connections (`linux/connects.rs`). On servers,
//! in WSL and in dev containers it is kept inside the same fence ([`there`]).
//!
//! Language servers and agents that run there are fenced in by the same
//! program, as they are here ([`there::Helper`]).
//!
//! Narrower still is that of a terminal in which others type ([`Guest`]).

mod guest;
mod log;
mod places;
mod proxy;
mod rules;
mod sites;
pub mod there;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(windows)]
mod windows;

pub use guest::{guest_sites_support, guest_support, guests_kept_from_here, holds_home, Guest};
pub use places::is_tool;
use rules::{Access, Rules};

#[cfg(target_os = "linux")]
pub use linux::there_main;
pub use log::{Connection, Outcome};
pub use sites::site;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use web_time::Instant;

/// What a program is to NotepadEX.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    /// An external agent (Agent Client Protocol).
    Agent,
    /// An MCP server.
    Mcp,
    /// A language server.
    Server,
    /// A Notepad++ plugin in a process of its own (on Windows). It gets
    /// what [`Needs`] says and the system, none of the user's tools.
    Plugin,
    /// A project's own code ([`Limits`]), which the settings here say
    /// nothing about.
    Code,
}

impl Kind {
    fn of(key: &str) -> Option<Kind> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// Those of the settings.
    pub const ALL: [Kind; 4] = [Kind::Agent, Kind::Mcp, Kind::Server, Kind::Plugin];

    /// Its name in the settings.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Agent => "agents",
            Kind::Mcp => "mcpServers",
            Kind::Server => "languageServers",
            Kind::Plugin => "plugins",
            Kind::Code => "projectCode",
        }
    }
}

/// How a program is kept in the settings: `agents:claude-code`.
pub fn key(kind: Kind, id: &str) -> String {
    format!("{}:{id}", kind.key())
}

/// A folder or file the user opened to every fenced program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
    pub write: bool,
}

/// The user's choices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The kinds that are fenced.
    pub fenced: BTreeSet<Kind>,
    /// Programs that run without the fence ([`key`]).
    pub outside: BTreeSet<String>,
    /// Programs ([`key`]) that are fenced on Windows without the account too
    /// ([`works_without_account`]).
    pub inside: BTreeSet<String>,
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
            inside: BTreeSet::new(),
            folders: Vec::new(),
            sites: BTreeMap::new(),
            log: true,
        }
    }

    /// Whether the user wants the program fenced.
    pub fn fences(&self, kind: Kind, id: &str) -> bool {
        self.fenced.contains(&kind) && !self.outside.contains(&key(kind, id))
    }

    /// Whether that also holds where Windows has no account for it.
    pub fn fences_without_account(&self, kind: Kind, id: &str) -> bool {
        self.fences(kind, id)
            && !matches!(kind, Kind::Plugin | Kind::Code)
            && (self.inside.contains(&key(kind, id)) || works_without_account(kind, id))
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// The sites of each project's code ([`set_code_sites`]), by [`key`].
    code_sites: BTreeMap<String, Option<Vec<String>>>,
    seen: Vec<Seen>,
    /// Connections that were refused, until [`refusals`] takes them.
    refused: Vec<Connection>,
    wake: Option<Wake>,
}

static STATE: Mutex<State> = Mutex::new(State {
    setup: None,
    settings: Settings::new(),
    code_sites: BTreeMap::new(),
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

/// What [`configure`] was told.
pub fn setup() -> Option<Setup> {
    state().setup.clone()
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

/// The language servers that were tried on Windows without the account
/// (`cargo run -p nex-lsp --example check -- --limits`) and do all they do
/// without limits. The limits are on for them from the start. Others have
/// trouble with what `windows/token.rs` says does not work, or passed but
/// may miss it in a real project: gleam, serve-d, taplo, tinymist and tombi
/// may download with the TLS of Windows, and of those on Node.js,
/// bash-language-server starts ShellCheck, Pyright and basedpyright ask
/// Python where its packages are, and Svelte's preprocessors start esbuild.
pub const WITHOUT_ACCOUNT: &[&str] = &[
    "ada_language_server",
    "asm-lsp",
    "autotools-language-server",
    "clangd",
    "coffeesense",
    "dockerfile-language-server",
    "elp",
    "forth-lsp",
    "graphql",
    "intelephense",
    "jdtls",
    "kotlin-language-server",
    "lemminx",
    "marksman",
    "neocmakelsp",
    "powershell-editor-services",
    "pylsp",
    "ruby-lsp",
    "ruff",
    "sqls",
    "tailwindcss-language-server",
    "terraform-ls",
    "texlab",
    "verible",
    "vhdl_ls",
    "vscode-css-language-server",
    "vscode-html-language-server",
    "vscode-json-language-server",
    "vue-language-server",
    "yaml-language-server",
    "zls",
];

/// Whether a program is known to work with the limits that Windows keeps
/// without the account.
pub fn works_without_account(kind: Kind, id: &str) -> bool {
    kind == Kind::Server && WITHOUT_ACCOUNT.contains(&id)
}

/// Whether programs are fenced in here without the account that Windows
/// would need for all of it: only some ([`Settings::fences_without_account`]),
/// and none is limited to sites.
pub fn without_account() -> bool {
    cfg!(windows) && support().is_err()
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

/// Takes in a connection that was refused by this fence in another process
/// of NotepadEX's (the host of a terminal).
pub fn refused(c: Connection) {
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

/// The sites that program `key` ([`key`]) is limited to now; `None`: it is not.
pub fn allowed_sites(key: &str) -> Option<Vec<String>> {
    let s = state();
    let code = key
        .strip_prefix(Kind::Code.key())
        .is_some_and(|rest| rest.starts_with(':'));
    if code {
        // (one nobody said anything about gets nowhere)
        return s.code_sites.get(key).cloned().unwrap_or(Some(Vec::new()));
    }
    s.settings.sites_of(key).cloned()
}

/// The sites that the code of project `id` ([`Sites::id`]) may connect to
/// from now on, that which runs already included; `None` for any.
pub fn set_code_sites(id: &str, sites: Option<Vec<String>>) {
    state().code_sites.insert(key(Kind::Code, id), sites);
}

/// The projects whose code was limited to some sites since NotepadEX runs,
/// by [`Sites::id`].
pub fn code_projects() -> Vec<String> {
    let s = state();
    let ids = s.code_sites.keys().filter_map(|k| k.split_once(':'));
    ids.map(|(_, id)| id.to_string()).collect()
}

/// Whether this system can limit a project's code to some sites
/// ([`Limits::sites`]), or why not.
pub fn code_sites_support() -> Result<(), String> {
    support()?;
    proxy::Outer::from_env()
        .map_err(|e| format!("This computer uses {e}, which NotepadEX cannot use."))?;
    #[cfg(target_os = "linux")]
    return linux::code_sites_support();
    #[cfg(not(target_os = "linux"))]
    sites_support()
}

/// Whether that also holds a program that is made to get around it.
pub fn code_sites_hold() -> bool {
    #[cfg(target_os = "linux")]
    return linux::code_sites_hold();
    #[cfg(not(target_os = "linux"))]
    true
}

/// Makes the Windows account that fenced programs run as. Windows asks for
/// an administrator, so this takes as long as the user does.
#[cfg(windows)]
pub fn set_up() -> Result<(), String> {
    let data = data().ok_or("not configured")?;
    let result = windows::set_up(&data);
    if result.is_ok() {
        // the programs run in the account from now on
        windows::token::close_all(&data);
    }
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
    let s = state();
    if s.setup.is_none() || !s.settings.fences(kind, id) {
        return false;
    }
    let light = s.settings.fences_without_account(kind, id);
    drop(s);
    match without_account() {
        true => light,
        false => support().is_ok(),
    }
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
    command_by(kind, id, name, program, program, needs)
}

/// Lists a program among those that were started ([`seen`]).
pub fn saw(kind: Kind, id: &str, name: &str) {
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

/// [`command`] that starts `by`, such as a shell, which starts `program`.
fn command_by(
    kind: Kind,
    id: &str,
    name: &str,
    program: &Path,
    by: &Path,
    needs: &Needs,
) -> Result<Command, String> {
    saw(kind, id, name);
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
        return Ok(give(Command::new(by)));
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
    #[cfg(windows)]
    if without_account() {
        let cmd = windows::token::command(&key, by, &rules, &setup.data)?;
        return Ok(give(cmd));
    }
    fence(by, &rules, only, &setup.data, Held::Program).map(give)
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

/// The sites a project's code may connect to. Programs on this computer can
/// always be reached: tests and debuggers need that.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sites {
    /// Names the project in the log and for [`set_code_sites`].
    pub id: String,
    /// What the user is told that it is called.
    pub name: String,
    /// Each as [`site`] gives it.
    pub list: Vec<String>,
}

/// What a project's own code may open, besides the system and the tools.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// The project's folders.
    pub projects: Vec<PathBuf>,
    /// What the user opened to it.
    pub folders: Vec<Folder>,
    /// Variables that name tools (`PATH`, `VIRTUAL_ENV`). Only such as the
    /// user chose: what they name is opened.
    pub tools: Vec<(String, String)>,
    /// Where it may connect; anywhere without.
    pub sites: Option<Sites>,
    /// It runs on a server, which the paths are of then ([`there`]).
    pub server: Option<there::OnServer>,
    /// Others type in it. The rest of this structure opens nothing more
    /// than it says then.
    #[serde(default)]
    pub guest: Option<Guest>,
}

/// Whom a fence is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// A program the user chose.
    Program,
    /// A project's own code.
    Code,
    /// Other people ([`Guest`]).
    Guest,
}

impl Limits {
    /// A command that runs `program` inside the fence, or why it cannot: it
    /// is never run without.
    pub fn command(&self, program: &Path) -> Result<Command, String> {
        if self.server.is_some() {
            return Err("It cannot run here with the limits of a server.".into());
        }
        support().map_err(|e| format!("It cannot run restricted. {e}"))?;
        let setup = state().setup.clone();
        let setup = setup.ok_or("It cannot run restricted: not configured.")?;
        let _ = std::fs::create_dir_all(&setup.data);
        if let Some(g) = &self.guest {
            return guest::command(self, g, program, &setup);
        }
        let needs = Needs {
            write: self.projects.clone(),
            tools: self.tools.clone(),
            ..Default::default()
        };
        let rules = places::rules(Kind::Code, "", program, &needs, &setup, &self.folders);
        let door = self.sites.as_ref().map(Self::way_out).transpose()?;
        let mut cmd = fence(program, &rules, door.as_ref(), &setup.data, Held::Code)?;
        // (what is on this computer is reached without the proxy)
        for (name, value) in door.iter().flat_map(|d| proxy::variables(d, false)) {
            match value {
                Some(v) => cmd.env(name, v),
                None => cmd.env_remove(name),
            };
        }
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_none_or(is_secret) {
                cmd.env_remove(name);
            }
        }
        Ok(cmd)
    }

    fn way_out(sites: &Sites) -> Result<proxy::Door, String> {
        code_sites_support().map_err(|e| format!("Its connections cannot be limited. {e}"))?;
        Limits::door(sites)
    }

    fn door(sites: &Sites) -> Result<proxy::Door, String> {
        set_code_sites(&sites.id, Some(sites.list.clone()));
        proxy::door(proxy::Client {
            key: key(Kind::Code, &sites.id),
            name: sites.name.clone(),
        })
        .map_err(|e| format!("Its connections cannot be limited: {e}"))
    }
}

/// Has `cmd` run in the terminal `tty`, which is its own then.
#[cfg(unix)]
pub fn in_terminal(cmd: &mut Command, tty: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(tty)?;
    cmd.stdin(tty.try_clone()?)
        .stdout(tty.try_clone()?)
        .stderr(tty);
    // SAFETY: between fork and exec only plain system calls are made.
    unsafe {
        cmd.pre_exec(|| {
            for signal in [
                libc::SIGCHLD,
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGALRM,
            ] {
                libc::signal(signal, libc::SIG_DFL);
            }
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}

/// Whether variable `name` is likely to hold a key or a password.
pub fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "PASSPHRASE",
        "APIKEY",
        "API_KEY",
        "ACCESS_KEY",
        "ACCESS_KEY_ID",
        "PRIVATE_KEY",
        "SECRET_KEY",
        "CREDENTIALS",
        "_PAT",
        "_AUTH",
    ]
    .iter()
    .any(|end| name.ends_with(end))
}

/// The folder for temporary files that both NotepadEX and the fenced
/// programs open: on Windows theirs is another than the user's.
pub fn temp() -> PathBuf {
    match data() {
        Some(d) if cfg!(windows) => d.join("temp"),
        _ => std::env::temp_dir(),
    }
}

/// Whether a project's code is also kept from what starts programs for
/// others: the desktop's services, Docker, other terminals. Some Linux
/// systems do not let programs do that.
pub fn services_closed() -> bool {
    #[cfg(target_os = "linux")]
    return linux::hides();
    #[cfg(not(target_os = "linux"))]
    true
}

/// A command that runs `program` with exactly these rules, and with `only`
/// that way to the network.
#[allow(unused_variables)]
fn fence(
    program: &Path,
    rules: &Rules,
    only: Option<&proxy::Door>,
    data: &Path,
    held: Held,
) -> Result<Command, String> {
    #[cfg(target_os = "linux")]
    let mut cmd = linux::command(program, rules, only, held)?;
    #[cfg(target_os = "macos")]
    let mut cmd = macos::command(program, rules, only.map(|d| d.port), held);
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
    fn variables_with_keys() {
        for name in [
            "GITHUB_TOKEN",
            "AWS_ACCESS_KEY_ID",
            "OPENAI_API_KEY",
            "db_password",
        ] {
            assert!(is_secret(name), "{name}");
        }
        for name in ["PATH", "HOME", "KEYBOARD", "npm_config_cache", "XAUTHORITY"] {
            assert!(!is_secret(name), "{name}");
        }
    }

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
