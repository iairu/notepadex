//! Beyond Notepad++: SSH servers, shared by File > Open from Server (SFTP),
//! remote folders in the Explorer, and the terminal, git and language
//! servers that run on such a server.
//!
//! A remote file or folder has a local stand-in: the same path under the
//! cache folder, `<cache>/sftp/<user@host:port>/<path on the server>`
//! ([`local_path`], [`locate`]). The editor, the Explorer and the language
//! servers name remote files by these paths, and whatever runs on the
//! server is given the real one.
//!
//! Programs run on the server with the system's own `ssh` (OpenSSH), so
//! `~/.ssh/config`, keys, the agent and `known_hosts` work as in a
//! terminal. A password typed in NotepadEX reaches `ssh` through
//! `SSH_ASKPASS` (NotepadEX itself, started with [`ASKPASS_ENV`]), and so
//! does the question about a server that is not known yet
//! (crate::ssh_key).
//!
//! The commands that run and answer ([`run`]) share one connection a server
//! (`shared`); what stays open or sends a lot has its own ([`command`],
//! [`run_bytes`]).
//!
//! A dev container is a server too ([`Kind`]): the same functions reach it
//! with `docker exec` or `podman exec` (crate::container). One that runs on
//! an SSH server ([`Server::via`]) is reached with that command over `ssh`.

#[cfg(not(target_arch = "wasm32"))]
mod shared;
#[cfg(not(target_arch = "wasm32"))]
pub use shared::{watch, News, Watch};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, RwLock};

// ----- servers -----------------------------------------------------------------

/// How a server is reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    #[default]
    Ssh,
    /// A container of Docker or Podman, named by `host`.
    Docker,
    Podman,
    /// A WSL distro, named by `host`; `user` is the name Windows has for
    /// its share (crate::there makes these; no stand-ins, no SFTP).
    Wsl,
}

impl Kind {
    /// What a container's name starts with where a server is written. An
    /// SSH server never reads so: its port would not be a number.
    fn prefix(self) -> &'static str {
        match self {
            Kind::Ssh => "",
            Kind::Docker => "docker-container:",
            Kind::Podman => "podman-container:",
            Kind::Wsl => "wsl:",
        }
    }
}

/// A server: what `ssh` is given. `user` and `port` may be left out, for
/// `ssh` to take them from `~/.ssh/config` or its defaults.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Server {
    pub user: String,
    pub host: String,
    /// 0: not given.
    pub port: u16,
    pub kind: Kind,
    /// The SSH server a container runs on; none: this computer.
    pub via: Option<Box<Server>>,
}

impl Server {
    /// `user@host:port`, `user@host`, `host`, `[::1]:22`, with or without
    /// `sftp://` (and a path after it, which is dropped).
    /// Also `docker-container:name` and `podman-container:name`, with
    /// `@user@host:port` after it for a container on that server.
    pub fn parse(text: &str) -> Option<Server> {
        let mut s = text.trim();
        for kind in [Kind::Docker, Kind::Podman] {
            if let Some(name) = s.strip_prefix(kind.prefix()) {
                // no container's name has an @
                let Some((name, on)) = name.split_once('@') else {
                    return Server::container(kind, name);
                };
                let on = Server::parse(on).filter(|s| !s.is_container())?;
                return Some(Server::container(kind, name)?.on(Some(&on)));
            }
        }
        if let Some(rest) = strip_prefix_ci(s, "sftp://").or_else(|| strip_prefix_ci(s, "ssh://")) {
            s = rest;
            if let Some(i) = s.find('/') {
                s = &s[..i];
            }
        }
        let (user, hostport) = match s.rfind('@') {
            Some(i) => (&s[..i], &s[i + 1..]),
            None => ("", s),
        };
        let (host, port) = if let Some(rest) = hostport.strip_prefix('[') {
            let end = rest.find(']')?;
            let after = &rest[end + 1..];
            let port = match after.strip_prefix(':') {
                Some(p) => p.parse().ok()?,
                None if after.is_empty() => 0,
                None => return None,
            };
            (&rest[..end], port)
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) if !h.contains(':') => (h, p.parse().ok()?),
                _ => (hostport, 0),
            }
        };
        let ok = |c: char| !c.is_whitespace() && !c.is_control() && c != '/' && c != '\\';
        if host.is_empty()
            || !host.chars().all(ok)
            || host.starts_with('-')
            || !user.chars().all(ok)
            || user.starts_with('-')
        {
            return None;
        }
        Some(Server {
            user: user.to_string(),
            host: host.to_string(),
            port,
            kind: Kind::Ssh,
            via: None,
        })
    }

    /// The container `name` (the names Docker and Podman allow).
    pub fn container(kind: Kind, name: &str) -> Option<Server> {
        let ok = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) || !name.chars().all(ok) {
            return None;
        }
        Some(Server {
            user: String::new(),
            host: name.to_string(),
            port: 0,
            kind,
            via: None,
        })
    }

    /// This container as one of SSH server `via` (none: of this computer).
    pub fn on(mut self, via: Option<&Server>) -> Server {
        self.via = via.cloned().map(Box::new);
        self
    }

    /// The SSH server that is connected to: this one, or the one this
    /// container runs on. None for a container or a distro of this computer.
    pub fn transport(&self) -> Option<&Server> {
        match self.kind {
            Kind::Ssh => Some(self),
            Kind::Docker | Kind::Podman => self.via.as_deref(),
            Kind::Wsl => None,
        }
    }

    pub fn is_container(&self) -> bool {
        matches!(self.kind, Kind::Docker | Kind::Podman)
    }

    /// A WSL distro.
    pub fn wsl(distro: &crate::wsl::Distro) -> Server {
        Server {
            user: distro.host.clone(),
            host: distro.name.clone(),
            port: 0,
            kind: Kind::Wsl,
            via: None,
        }
    }

    /// The distro of [`Server::wsl`].
    pub fn distro(&self) -> Option<crate::wsl::Distro> {
        (self.kind == Kind::Wsl).then(|| crate::wsl::Distro {
            host: self.user.clone(),
            name: self.host.clone(),
        })
    }

    /// `sftp://user@host:port/path`; for a container,
    /// `docker-container:name/path`.
    pub fn url(&self, path: &str) -> String {
        if self.is_container() {
            format!("{self}{path}")
        } else {
            format!("sftp://{self}{path}")
        }
    }
}

impl std::fmt::Display for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.kind.prefix())?;
        if self.kind == Kind::Wsl {
            return write!(f, "{}", self.host);
        }
        if !self.user.is_empty() {
            write!(f, "{}@", self.user)?;
        }
        if self.host.contains(':') {
            write!(f, "[{}]", self.host)?;
        } else {
            write!(f, "{}", self.host)?;
        }
        if self.port != 0 {
            write!(f, ":{}", self.port)?;
        }
        if let Some(via) = &self.via {
            write!(f, "@{via}")?;
        }
        Ok(())
    }
}

pub fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    // (a text of the user: its first bytes may end inside a character)
    let (start, rest) = s.split_at_checked(prefix.len())?;
    start.eq_ignore_ascii_case(prefix).then_some(rest)
}

/// `sftp://user@host:port/path` -> the server and the absolute path.
pub fn parse_url(text: &str) -> Option<(Server, String)> {
    let rest = strip_prefix_ci(text.trim(), "sftp://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let server = Server::parse(authority)?;
    let path = percent_decode(path);
    // `sftp://host/~/x` is x in the home folder, as curl reads it
    let path = match path.strip_prefix("/~/") {
        Some(rel) => rel.to_string(),
        None => path,
    };
    Some((server, path))
}

// ----- the local copies --------------------------------------------------------

/// Where the copies of remote files are kept. `NOTEPADEX_SFTP_CACHE` moves
/// it (the tests use it).
pub fn cache_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("NOTEPADEX_SFTP_CACHE") {
        return PathBuf::from(dir);
    }
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        env("LOCALAPPDATA").map(|d| d.join("NotepadEX"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Caches/NotepadEX"))
    } else {
        env("XDG_CACHE_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".cache")))
            .map(|d| d.join("notepadex"))
    };
    base.unwrap_or_else(|| std::env::temp_dir().join("notepadex"))
        .join("sftp")
}

/// One name of a remote path as a file name every system takes: `%XX`
/// for anything unsafe, and for what Windows refuses (`CON`, a trailing
/// dot or space).
pub fn encode_segment(name: &str) -> String {
    let mut out = String::new();
    let all_dots = !name.is_empty() && name.chars().all(|c| c == '.');
    for c in name.chars() {
        let safe =
            !c.is_ascii() || c.is_ascii_alphanumeric() || "-_.@+,=~ ()[]{}#&'!$;".contains(c);
        if safe && !(all_dots && c == '.') && !c.is_control() {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    if out.is_empty() {
        out.push_str("%00");
    }
    if out.ends_with('.') || out.ends_with(' ') {
        let last = out.pop().unwrap();
        out.push_str(&format!("%{:02X}", last as u8));
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        let first = out.remove(0);
        out.insert_str(0, &format!("%{:02X}", first as u8));
    }
    out
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The local copy of `path` (absolute) on `server`, under `root`.
pub fn local_path(root: &Path, server: &Server, path: &str) -> PathBuf {
    let mut p = root.join(encode_segment(&server.to_string()));
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        p.push(encode_segment(seg));
    }
    p
}

/// The server and remote path of a local copy under `root`.
pub fn remote_of(root: &Path, local: &Path) -> Option<(Server, String)> {
    let rel = local.strip_prefix(root).ok()?;
    let mut parts = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned());
    let server = Server::parse(&percent_decode(&parts.next()?))?;
    let mut path = String::new();
    for seg in parts {
        path.push('/');
        path.push_str(&percent_decode(&seg));
    }
    if path.is_empty() {
        // the server's own folder: a remote folder of "/"
        path.push('/');
    }
    Some((server, path))
}

/// The server and remote path of `local`, when it is the stand-in of a
/// remote file or folder (under [`cache_root`]).
pub fn locate(local: &Path) -> Option<(Server, String)> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let root = cache_root();
    remote_of(&root, local).or_else(|| remote_of(&real_root(&root), local))
}

/// The real name of the folder `root`, which need not be there. It is looked
/// up once: [`locate`] is asked about every document in every frame, and the
/// disk may take its time.
fn real_root(root: &Path) -> PathBuf {
    static KNOWN: RwLock<Option<(PathBuf, PathBuf)>> = RwLock::new(None);
    if let Some((of, real)) = KNOWN.read().ok().as_deref().and_then(|k| k.as_ref()) {
        if of == root {
            return real.clone();
        }
    }
    let real = root.ancestors().find_map(|above| {
        let real = crate::fs::canonicalize(above).ok()?;
        Some(real.join(root.strip_prefix(above).ok()?))
    });
    let real = real.unwrap_or_else(|| root.to_path_buf());
    if let Ok(mut known) = KNOWN.write() {
        *known = Some((root.to_path_buf(), real.clone()));
    }
    real
}

/// The stand-in of `path` (absolute) on `server`; the file itself, as
/// Windows names it, for a WSL distro.
pub fn local_of(server: &Server, path: &str) -> PathBuf {
    if let Some(distro) = server.distro() {
        return distro.windows_path(path);
    }
    local_path(&cache_root(), server, path)
}

// ----- remote folders ------------------------------------------------------------

static ROOTS: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// The remote folders open in the workspace (their stand-ins): the
/// project of a remote file that has no root marker of its own.
pub fn set_roots(roots: Vec<PathBuf>) {
    if let Ok(mut r) = ROOTS.write() {
        *r = roots;
    }
}

/// The remote workspace folder holding `local`, the innermost one.
pub fn root_of(local: &Path) -> Option<PathBuf> {
    let roots = ROOTS.read().ok()?;
    roots
        .iter()
        .filter(|r| local.starts_with(r))
        .max_by_key(|r| r.as_os_str().len())
        .cloned()
}

/// Whether `local` is inside a remote folder open in the workspace.
pub fn in_workspace(local: &Path) -> bool {
    root_of(local).is_some()
}

// ----- running ssh ---------------------------------------------------------------

/// Set for `ssh`'s `SSH_ASKPASS`: NotepadEX started with it prints the
/// password and exits.
pub const ASKPASS_ENV: &str = "NOTEPADEX_SSH_ASKPASS";
pub const SECRET_ENV: &str = "NOTEPADEX_SSH_SECRET";

static PASSWORDS: Mutex<Option<HashMap<Server, String>>> = Mutex::new(None);

/// The password (or key passphrase) typed for `server` this run; an empty
/// one forgets it. Never written anywhere. A container has that of the
/// server it runs on.
pub fn set_password(server: &Server, password: &str) {
    let Some(server) = server.transport() else {
        return;
    };
    if let Ok(mut p) = PASSWORDS.lock() {
        let map = p.get_or_insert_with(HashMap::new);
        if password.is_empty() {
            map.remove(server);
        } else {
            map.insert(server.clone(), password.to_string());
        }
    }
}

pub fn password(server: &Server) -> Option<String> {
    let server = server.transport()?;
    PASSWORDS.lock().ok()?.as_ref()?.get(server).cloned()
}

/// `ssh`: `NOTEPADEX_SSH`, else Windows' own OpenSSH, else the one on PATH.
pub fn ssh_program() -> PathBuf {
    if let Some(p) = std::env::var_os("NOTEPADEX_SSH").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let p = PathBuf::from(root).join(r"System32\OpenSSH\ssh.exe");
            if p.exists() {
                return p;
            }
        }
    }
    PathBuf::from("ssh")
}

/// What to say when `ssh` did not start.
pub fn cannot_start(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "No ssh program was found. Install OpenSSH (on Windows: Settings > System > Optional features > OpenSSH Client).".to_string()
    } else {
        format!("ssh could not start: {e}")
    }
}

/// Said when the host key of a server was not accepted.
const UNKNOWN_KEY: &str = "NotepadEX did not connect, because the server's host key is not trusted. Connect again in File > Open from Server (SFTP) to see the key and decide. If no question comes, connect once with ssh in a terminal.";

/// The lines of ssh's error output worth showing, or `nothing` when it said
/// nothing, and whether the login was refused.
pub fn explain(stderr: &str, nothing: &str) -> (String, bool) {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .collect();
    let auth = lines
        .iter()
        .any(|l| l.contains("Permission denied") || l.contains("Too many authentication failures"));
    let text = if lines
        .iter()
        .any(|l| l.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"))
    {
        "The server's host key has changed since the last connection, which can mean someone is intercepting it. NotepadEX refuses to connect: if the change is expected, remove the old key with `ssh-keygen -R <host>`.".to_string()
    } else if lines
        .iter()
        .any(|l| l.contains("Host key verification failed"))
    {
        UNKNOWN_KEY.to_string()
    } else if lines.is_empty() {
        nothing.to_string()
    } else {
        lines[lines.len().saturating_sub(6)..].join("\n")
    };
    (text, auth)
}

/// The options of every `ssh` NotepadEX runs, and the port and user of
/// `server`; the host and the command come after them. `tty` asks for a
/// terminal (the terminal panel); `password`: a password can be asked.
/// The caller sets [`askpass_env`] too, which the questions go through.
pub fn options(server: &Server, password: bool, tty: bool) -> Vec<String> {
    let mut a: Vec<String> = vec![
        if tty { "-tt" } else { "-T" }.into(),
        "-x".into(),
        "-a".into(),
    ];
    for o in [
        "ConnectTimeout=15",
        "ServerAliveInterval=30",
        "ServerAliveCountMax=3",
    ] {
        a.push("-o".into());
        a.push(o.into());
    }
    // the terminal asks in the terminal; the rest asks about a new server
    // in a window (crate::ssh_key), and never waits for a prompt nobody
    // sees
    let asks = tty || crate::ssh_key::can_ask();
    a.push("-o".into());
    a.push(format!(
        "StrictHostKeyChecking={}",
        if asks { "ask" } else { "yes" }
    ));
    if !tty {
        a.push("-o".into());
        if password || asks {
            a.push("BatchMode=no".into());
            a.push("-o".into());
            a.push(format!("NumberOfPasswordPrompts={}", u8::from(password)));
        } else {
            a.push("BatchMode=yes".into());
        }
    }
    if server.port != 0 {
        a.push("-p".into());
        a.push(server.port.to_string());
    }
    if !server.user.is_empty() {
        a.push("-l".into());
        a.push(server.user.clone());
    }
    a
}

/// `s` as one word of a POSIX shell: `'it'\''s'`.
pub fn quote(s: &str) -> String {
    // (zsh takes `=ls` for the path of `ls`)
    if !s.is_empty()
        && !s.starts_with('=')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./=:@%+,".contains(&b))
    {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// `script` run by the user's login shell on the server, so that the
/// PATH of their profile (`~/.cargo/bin`, nvm, ...) is there, as in a
/// terminal. A container's commands have that environment already
/// (crate::container), and a login shell would drop what the image put on
/// the PATH; a WSL distro's have that PATH too (crate::wsl).
pub fn login_shell(server: &Server, script: &str) -> String {
    if server.kind != Kind::Ssh {
        return script.to_string();
    }
    format!("exec \"${{SHELL:-/bin/sh}}\" -lc {}", quote(script))
}

/// `script` in folder `dir` on the server (the home folder when empty).
pub fn in_dir(dir: &str, script: &str) -> String {
    if dir.is_empty() {
        script.to_string()
    } else {
        format!("cd {} && {script}", quote(dir))
    }
}

/// Sets what `ssh` needs to answer a password prompt for `server` with
/// the password typed this run, and to ask about a server that is not
/// known yet.
pub fn askpass_env(server: &Server) -> Vec<(String, String)> {
    askpass_env_with(server, password(server))
}

/// [`askpass_env`] with this password.
pub fn askpass_env_with(server: &Server, password: Option<String>) -> Vec<(String, String)> {
    let Some(to) = server.transport() else {
        return Vec::new();
    };
    let asks = crate::ssh_key::can_ask();
    if password.is_none() && !asks {
        return Vec::new();
    }
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    let mut env = vec![
        (
            "SSH_ASKPASS".to_string(),
            exe.to_string_lossy().into_owned(),
        ),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        (ASKPASS_ENV.into(), "1".into()),
    ];
    if let Some(password) = password {
        env.push((SECRET_ENV.into(), password));
    }
    if asks {
        env.extend(crate::ssh_key::env(&to.to_string()));
    }
    // ssh before 8.4 uses SSH_ASKPASS only with a DISPLAY
    if std::env::var_os("DISPLAY").is_none() {
        env.push(("DISPLAY".into(), ":0".into()));
    }
    env
}

/// The program that reaches `server`: `ssh`, `docker` or `podman`.
pub fn program(server: &Server) -> PathBuf {
    if server.is_container() && server.via.is_none() {
        crate::container::program(server.kind)
    } else {
        ssh_program()
    }
}

/// The arguments of [`program`] running shell command `remote` on `server`.
pub fn args(server: &Server, remote: &str, tty: bool) -> Vec<String> {
    if !server.is_container() {
        return ssh_args(server, tty, [remote.to_string()]);
    }
    let exec = crate::container::exec_args(server, remote, tty);
    match &server.via {
        Some(via) => ssh_args(via, tty, crate::container::words(via, server.kind, &exec)),
        None => exec,
    }
}

/// The arguments of `ssh` running `words` on `server`: ssh joins them with
/// spaces, for the shell there.
pub(crate) fn ssh_args(
    server: &Server,
    tty: bool,
    words: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut a = options(server, password(server).is_some(), tty);
    a.push("--".into());
    a.push(server.host.clone());
    a.extend(words);
    a
}

/// `ssh` running shell command `remote` on `server`, without a terminal
/// and never stopping at a prompt; its standard streams are the caller's
/// to set. No console window shows on Windows.
pub fn command(server: &Server, remote: &str) -> Command {
    #[cfg(not(target_arch = "wasm32"))]
    if server.kind == Kind::Wsl {
        return wsl_command(server, remote);
    }
    let mut cmd = Command::new(program(server));
    cmd.args(args(server, remote, false));
    for (k, v) in askpass_env(server) {
        cmd.env(k, v);
    }
    no_window(&mut cmd);
    cmd
}

/// No console window shows for `cmd` on Windows.
fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// [`command`] in a WSL distro. The shell is made the first process of its
/// group, as sshd and Docker do, so that a script can end what it started.
#[cfg(not(target_arch = "wasm32"))]
fn wsl_command(server: &Server, script: &str) -> Command {
    const LEAD: &str = "read -r _ _ _ _ g _ < /proc/$$/stat; \
        if [ \"$g\" != $$ ] && command -v setsid >/dev/null; then exec setsid /bin/sh -c \"$1\"; fi; \
        eval \"$1\"";
    let args = ["-c", LEAD, "sh", script].map(String::from);
    let mut c = crate::wsl::command(&server.host, None, "/bin/sh", &args, &[]);
    // its own messages, which are UTF-16 otherwise
    c.env("WSL_UTF8", "1");
    c
}

/// Runs shell command `remote` on `server` and waits: its output, or what
/// went wrong (ssh's or the command's error output).
pub fn run(server: &Server, remote: &str) -> Result<String, String> {
    run_input(server, remote, None)
}

/// [`run`] with `input` on the command's standard input.
pub fn run_input(server: &Server, remote: &str, input: Option<&[u8]>) -> Result<String, String> {
    run_shared(server, remote, input, false).map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// [`run_input`] for a command that only reads, its output as it came. It
/// is run once more when the connection breaks meanwhile.
pub fn read(server: &Server, remote: &str, input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    run_shared(server, remote, input, true)
}

/// Runs `remote` over the connection all such commands to `server` share;
/// over its own where there is none, and for a container or a distro of this
/// computer.
fn run_shared(
    server: &Server,
    remote: &str,
    input: Option<&[u8]>,
    reads: bool,
) -> Result<Vec<u8>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(to) = server.transport() {
        let given = input.unwrap_or_default();
        if given.len() <= shared::LARGEST_INPUT {
            if server.is_container() {
                crate::container::info(server)?;
            }
            // as ssh joins the words of a command
            let line = if server.is_container() {
                let exec = crate::container::exec_args(server, remote, false);
                crate::container::words(to, server.kind, &exec).join(" ")
            } else {
                remote.to_string()
            };
            if let Some(out) = shared::run(to, &line, given, reads) {
                let out = out?;
                return outcome(server, out.ok, out.stdout, &out.stderr);
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = reads;
    run_bytes(server, remote, input)
}

/// [`run_input`] over a connection of its own, for what sends or gets a lot
/// (an archive, a file); its output as it came.
pub fn run_bytes(server: &Server, remote: &str, input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    use std::process::Stdio;
    if server.is_container() {
        // a stopped container is started, and one that is gone says so
        crate::container::info(server)?;
    }
    let mut cmd = command(server, remote);
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        if server.is_container() && server.via.is_none() {
            crate::container::cannot_start(server.kind, &e)
        } else if server.kind == Kind::Wsl {
            format!("wsl.exe could not start: {e}")
        } else {
            cannot_start(&e)
        }
    })?;
    if let Some(input) = input {
        use std::io::Write;
        let mut stdin = child.stdin.take();
        let input = input.to_vec();
        std::thread::spawn(move || {
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(&input);
            }
        });
    }
    let out = child.wait_with_output().map_err(|e| format!("ssh: {e}"))?;
    outcome(server, out.status.success(), out.stdout, &out.stderr)
}

/// The lines of a command's error output, without what ssh adds.
fn said(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .collect();
    lines.join("\n")
}

/// The output of a command that went well, else what it or ssh said.
fn outcome(server: &Server, ok: bool, stdout: Vec<u8>, stderr: &[u8]) -> Result<Vec<u8>, String> {
    if ok {
        return Ok(stdout);
    }
    let mut err = said(&String::from_utf8_lossy(stderr));
    if err.contains("Host key verification failed") {
        err = explain(&err, "").0;
    }
    // Docker's words for a container that stopped, and Podman's
    let stopped = ["is not running", "container state improper"]
        .iter()
        .any(|m| err.contains(m));
    if server.is_container() && stopped {
        crate::container::forget(server);
    }
    Err(if err.is_empty() {
        String::from_utf8_lossy(&stdout).trim().to_string()
    } else {
        err
    })
}

type Found = HashMap<(Server, String), Option<String>>;
static FOUND: Mutex<Option<Found>> = Mutex::new(None);

/// Looks for the programs of `server` again (its container was rebuilt).
pub fn forget(server: &Server) {
    #[cfg(not(target_arch = "wasm32"))]
    shared::forget(server);
    if let Some(found) = FOUND.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        found.retain(|(s, _), _| s != server);
    }
}

/// Where `name` is on `server`'s PATH (its login shell's), cached.
pub fn which(server: &Server, name: &str) -> Option<String> {
    let key = (server.clone(), name.to_string());
    if let Some(found) = FOUND.lock().ok()?.as_ref().and_then(|m| m.get(&key)) {
        return found.clone();
    }
    let found = run(
        server,
        &login_shell(server, &format!("command -v {}", quote(name))),
    )
    .ok()
    .and_then(|o| {
        o.lines()
            .map(str::trim)
            .find(|l| l.starts_with('/'))
            .map(str::to_string)
    });
    if let Ok(mut m) = FOUND.lock() {
        m.get_or_insert_with(HashMap::new)
            .insert(key, found.clone());
    }
    found
}

/// The nearest folder at or above `dir` on `server` holding the first of
/// `markers` found (tried in order, as language servers' roots are), in
/// one round trip. `*.ext` markers match a file with that extension.
pub fn find_root(server: &Server, dir: &str, markers: &[String]) -> Option<String> {
    if markers.is_empty() {
        return None;
    }
    let tests: Vec<String> = markers
        .iter()
        .map(|m| match m.strip_prefix("*.") {
            Some(ext) => format!(
                "for f in \"$d\"/*.{}; do [ -e \"$f\" ] && exit 0; done; exit 1",
                quote(ext)
            ),
            None => format!("[ -e \"$d\"/{} ]", quote(m)),
        })
        .collect();
    let mut script = String::new();
    for t in tests {
        script.push_str(&format!(
            "d={}; while :; do if (d=\"$d\"; {t}); then printf '%s\\n' \"$d\"; exit 0; fi; [ \"$d\" = / ] && break; d=$(dirname \"$d\"); done; ",
            quote(dir)
        ));
    }
    script.push_str("exit 1");
    run(server, &script)
        .ok()
        .and_then(|o| o.lines().next().map(str::trim).map(str::to_string))
        .filter(|d| d.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        let s = Server::parse("me@example.com:2222").unwrap();
        assert_eq!(
            (s.user.as_str(), s.host.as_str(), s.port),
            ("me", "example.com", 2222)
        );
        assert_eq!(s.to_string(), "me@example.com:2222");
        let s = Server::parse("myalias").unwrap();
        assert_eq!((s.user.as_str(), s.port), ("", 0));
        let s = Server::parse("sftp://root@[::1]:22/etc/hosts").unwrap();
        assert_eq!(s.host, "::1");
        assert_eq!(s.to_string(), "root@[::1]:22");
        assert_eq!(s.transport(), Some(&s));

        // a container of an SSH server
        let text = "docker-container:nex-app-1@me@example.com:2222";
        let c = Server::parse(text).unwrap();
        assert_eq!((c.kind, c.host.as_str()), (Kind::Docker, "nex-app-1"));
        let on = Server::parse("me@example.com:2222").unwrap();
        assert_eq!(c.transport(), Some(&on));
        assert_eq!(c.to_string(), text);
        let root = Path::new("/cache");
        let local = local_path(root, &c, "/workspaces/app");
        assert_eq!(
            remote_of(root, &local),
            Some((c.clone(), "/workspaces/app".into()))
        );
        // another container than the one of that name here
        let here = Server::container(Kind::Docker, "nex-app-1").unwrap();
        assert!(here != c && here.transport().is_none());
        for bad in [
            "docker-container:a@",
            "docker-container:a@docker-container:b",
        ] {
            assert_eq!(Server::parse(bad), None, "{bad}");
        }
        assert_eq!(Server::parse("fe80::1").unwrap().host, "fe80::1");
        assert!(Server::parse("").is_none());
        assert!(Server::parse("-oProxyCommand=x").is_none());
        assert!(Server::parse("me@host:abc").is_none());
        assert!(Server::parse("a b").is_none());
    }

    #[test]
    fn containers() {
        let s = Server::parse("docker-container:nex-app-1a2b").unwrap();
        assert!(s.is_container());
        assert_eq!((s.kind, s.host.as_str()), (Kind::Docker, "nex-app-1a2b"));
        assert_eq!(s.to_string(), "docker-container:nex-app-1a2b");
        assert_eq!(s.url("/w/a.rs"), "docker-container:nex-app-1a2b/w/a.rs");
        assert_eq!(login_shell(&s, "x"), "x");
        let root = Path::new("/cache/sftp");
        for name in ["docker-container:a.b_c-1", "podman-container:x"] {
            let s = Server::parse(name).unwrap();
            let local = local_path(root, &s, "/workspaces/app/a.rs");
            assert_eq!(
                remote_of(root, &local),
                Some((s, "/workspaces/app/a.rs".to_string()))
            );
        }
        assert!(Server::parse("docker-container:--privileged").is_none());
        assert!(Server::parse("docker-container:a b").is_none());
        assert!(Server::parse("docker-container:").is_none());
        // a host of that name is still an SSH server
        assert_eq!(Server::parse("docker-container").unwrap().kind, Kind::Ssh);
    }

    #[test]
    fn urls() {
        let (s, p) = parse_url("sftp://me@host:2200/var/www/a%20b.html").unwrap();
        assert_eq!(s.to_string(), "me@host:2200");
        assert_eq!(p, "/var/www/a b.html");
        let (_, p) = parse_url("SFTP://host/~/notes.txt").unwrap();
        assert_eq!(p, "notes.txt");
        assert!(parse_url("/home/me").is_none());
        // (the seventh byte is inside a character)
        assert!(parse_url("abc日本.txt").is_none());
        assert!(Server::parse("ß 😀").is_none());
    }

    #[test]
    fn local_copies_round_trip() {
        let root = Path::new("/cache/sftp");
        let server = Server::parse("me@host:2222").unwrap();
        for path in [
            "/etc/nginx/nginx.conf",
            "/home/me/a b/c%d.txt",
            "/srv/CON.txt",
            "/x/trailing.",
            "/x/..",
            "/x/a:b*c?d\"e<f>g|h\\i",
            "/x/ünïcødé/日本.md",
        ] {
            let local = local_path(root, &server, path);
            for c in local.strip_prefix(root).unwrap().components() {
                let name = c.as_os_str().to_string_lossy();
                assert!(
                    !name.contains([':', '*', '?', '"', '<', '>', '|', '\\']),
                    "{name}"
                );
                assert!(!name.ends_with('.') && !name.ends_with(' '), "{name}");
                assert_ne!(name.to_uppercase().split('.').next(), Some("CON"));
            }
            assert_eq!(
                remote_of(root, &local),
                Some((server.clone(), path.to_string()))
            );
        }
        assert!(remote_of(root, Path::new("/elsewhere/x")).is_none());
        assert_eq!(
            local_path(root, &server, "/a/b.txt"),
            root.join("me@host%3A2222").join("a").join("b.txt")
        );
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("plain/path-1.txt"), "plain/path-1.txt");
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("$HOME;rm"), "'$HOME;rm'");
        assert_eq!(quote("=ls"), "'=ls'");
        assert_eq!(
            in_dir("/srv/my app", "git status"),
            "cd '/srv/my app' && git status"
        );
        assert_eq!(in_dir("", "ls"), "ls");
        let ssh = Server::parse("host").unwrap();
        assert!(login_shell(&ssh, "command -v x").starts_with("exec \"${SHELL:-/bin/sh}\" -lc "));
    }

    #[test]
    fn ssh_arguments() {
        let s = Server::parse("me@host:2222").unwrap();
        let a = args(&s, "ls", false).join(" ");
        assert!(a.starts_with("-T "), "{a}");
        assert!(a.contains("BatchMode=yes"));
        assert!(a.ends_with("-p 2222 -l me -- host ls"), "{a}");
        let a = args(&Server::parse("alias").unwrap(), "ls", true).join(" ");
        assert!(a.starts_with("-tt "), "{a}");
        assert!(!a.contains("BatchMode"), "{a}");
    }

    #[test]
    fn workspace_roots() {
        let root = PathBuf::from("/cache/sftp/me@host/srv");
        set_roots(vec![root.clone(), root.join("app")]);
        assert_eq!(
            root_of(&root.join("app/src/main.rs")),
            Some(root.join("app"))
        );
        assert_eq!(root_of(&root.join("x.txt")), Some(root.clone()));
        assert!(root_of(Path::new("/elsewhere")).is_none());
        set_roots(Vec::new());
    }
}
