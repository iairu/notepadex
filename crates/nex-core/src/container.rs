//! Beyond Notepad++: dev containers as servers. A container of Docker or
//! Podman is a [`Server`] of its own [`Kind`], so what NotepadEX does on an
//! SSH server (crate::ssh: files, git, the terminal, language servers) it
//! does in a container with `docker exec`.
//!
//! What is known of a container comes from the container itself: the
//! labels that the Dev Containers specification gives it
//! (<https://containers.dev/implementors/reference/>), so one made by
//! VS Code or the `devcontainer` command works as well as one of ours.
//! The first time it is reached, a stopped container is started and the
//! environment of its user's shell is read ([`info`]); every command then
//! runs with it, as a terminal there would.
//!
//! A container may run on an SSH server ([`Server::via`]): `docker` is then
//! run there, over `ssh` ([`command`]).

use crate::ssh::{Kind, Server};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use web_time::Instant;

/// The labels of the specification.
pub const LABEL_FOLDER: &str = "devcontainer.local_folder";
pub const LABEL_CONFIG: &str = "devcontainer.config_file";
pub const LABEL_METADATA: &str = "devcontainer.metadata";
/// Ours: the folder opened in the container, the name of the
/// configuration, and a hash of its files (to see that they changed).
pub const LABEL_WORKSPACE: &str = "notepadex.workspace";
pub const LABEL_NAME: &str = "notepadex.name";
pub const LABEL_HASH: &str = "notepadex.hash";

/// How long the user's shell may take to say its environment.
const PROBE_TIME: Duration = Duration::from_secs(10);

/// What is known of a container that runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// Who commands run as.
    pub user: String,
    /// Set for every command, besides what the container sets itself.
    pub env: Vec<(String, String)>,
    /// The folder it was made for, of the computer it runs on.
    pub local_folder: String,
    pub config_file: String,
    /// The folder opened in it (containers of ours).
    pub workspace: String,
    /// That folder is `local_folder`, mounted: not a volume's or the
    /// image's.
    pub mounted: bool,
    /// The `name` of its devcontainer.json.
    pub name: String,
    pub hash: String,
    /// `forwardPorts` of its configuration.
    pub forward_ports: Vec<Value>,
}

// ----- the program ---------------------------------------------------------------

/// `docker` or `podman`: `NOTEPADEX_DOCKER` or `NOTEPADEX_PODMAN`, else the
/// one on PATH, else where their installers put it (a program started from
/// the desktop often has a short PATH).
pub fn program(kind: Kind) -> PathBuf {
    static DOCKER: OnceLock<PathBuf> = OnceLock::new();
    static PODMAN: OnceLock<PathBuf> = OnceLock::new();
    let (cell, name, var) = match kind {
        Kind::Podman => (&PODMAN, "podman", "NOTEPADEX_PODMAN"),
        _ => (&DOCKER, "docker", "NOTEPADEX_DOCKER"),
    };
    cell.get_or_init(|| {
        if let Some(p) = std::env::var_os(var).filter(|p| !p.is_empty()) {
            return PathBuf::from(p);
        }
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        if cfg!(windows) {
            if let Some(p) = env("ProgramFiles") {
                dirs.push(p.join(r"Docker\Docker\resources\bin"));
                dirs.push(p.join(r"RedHat\Podman"));
            }
        } else {
            dirs.extend(
                ["/usr/local/bin", "/opt/homebrew/bin", "/opt/podman/bin"].map(PathBuf::from),
            );
            if let Some(h) = env("HOME") {
                dirs.push(h.join(".docker/bin"));
            }
        }
        dirs.into_iter()
            .map(|d| d.join(&file))
            .find(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from(name))
    })
    .clone()
}

/// `docker` or `podman` on this computer, with no console window.
pub fn engine(kind: Kind) -> Command {
    let program = program(kind);
    let mut c = Command::new(&program);
    // its credential helpers and plugins lie beside it
    if let Some(dir) = program.parent().filter(|d| d.is_absolute()) {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        if !dirs.iter().any(|d| d == dir) {
            dirs.push(dir.to_path_buf());
            if let Ok(path) = std::env::join_paths(dirs) {
                c.env("PATH", path);
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

pub fn engine_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Podman => "Podman",
        _ => "Docker",
    }
}

pub(crate) fn cannot_start(kind: Kind, e: &std::io::Error) -> String {
    let name = engine_name(kind);
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("{name} was not found. Install Docker (Docker Desktop on Windows and macOS) or Podman, and start it.")
    } else {
        format!("{name} could not start: {e}")
    }
}

/// `docker args` as words of the shell of SSH server `via`.
pub fn words<S: AsRef<str>>(via: &Server, kind: Kind, args: &[S]) -> Vec<String> {
    let name = match kind {
        Kind::Podman => "podman",
        _ => "docker",
    };
    // the PATH of a command over ssh is often shorter than a terminal's
    let program = crate::ssh::which(via, name).unwrap_or_else(|| name.into());
    let mut out = Vec::new();
    match program.rsplit_once('/').map(|(dir, _)| dir) {
        None | Some("" | "/bin" | "/usr/bin") => {}
        // its credential helpers and plugins lie beside it
        Some(dir) => {
            out.push("env".into());
            out.push(format!("PATH=\"$PATH\":{}", crate::ssh::quote(dir)));
        }
    }
    out.push(crate::ssh::quote(&program));
    out.extend(args.iter().map(|a| crate::ssh::quote(a.as_ref())));
    out
}

/// `docker args` on this computer, or on SSH server `via`.
pub fn command<S: AsRef<str>>(via: Option<&Server>, kind: Kind, args: &[S]) -> Command {
    match via {
        Some(via) => crate::ssh::command(via, &words(via, kind, args).join(" ")),
        None => {
            let mut c = engine(kind);
            c.args(args.iter().map(AsRef::as_ref));
            c
        }
    }
}

/// Runs `docker args`, on SSH server `via` when there is one, and waits:
/// its output, or what it said was wrong.
pub fn run_engine(via: Option<&Server>, kind: Kind, args: &[&str]) -> Result<String, String> {
    if let Some(via) = via {
        return crate::ssh::run(via, &words(via, kind, args).join(" "));
    }
    let out = engine(kind)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| cannot_start(kind, &e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

// ----- what is known of a container ----------------------------------------------

#[derive(Default)]
struct State {
    info: Option<Arc<Info>>,
    /// It was reached before: found stopped now, someone stopped it, and
    /// it stays so until [`start`].
    reached: bool,
}

type States = HashMap<Server, Arc<Mutex<State>>>;
static STATES: Mutex<Option<States>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn state(server: &Server) -> Arc<Mutex<State>> {
    lock(&STATES)
        .get_or_insert_with(HashMap::new)
        .entry(server.clone())
        .or_default()
        .clone()
}

/// What is known of `server` already; never waits.
pub fn cached(server: &Server) -> Option<Arc<Info>> {
    let state = state(server);
    let info = state.try_lock().ok()?.info.clone();
    info
}

/// The file or folder of this computer that `local`, the stand-in of one
/// in a container's workspace, is a mount of.
pub fn mounted_from(local: &Path) -> Option<PathBuf> {
    let (server, path) = crate::ssh::locate(local)?;
    if !server.is_container() {
        return None;
    }
    source_of(&*cached(&server)?, &path)
}

/// The folder of the container that holds the project: where VS Code
/// mounts it, for a container of other programs.
fn workspace_of(workspace: &str, local_folder: &str) -> String {
    let from = local_folder.trim_end_matches(['/', '\\']);
    let name = from.rsplit(['/', '\\']).next().unwrap_or_default();
    match workspace.trim_end_matches('/') {
        "" => format!("/workspaces/{name}"),
        w => w.to_string(),
    }
}

/// Whether `folder` is, or is in, a folder of this computer, by the
/// `Mounts` of `docker inspect`.
fn is_mounted(mounts: &Value, folder: &str) -> bool {
    let holds = |m: &&Value| {
        let rest = m["Destination"]
            .as_str()
            .and_then(|d| folder.strip_prefix(d.trim_end_matches('/')));
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    // the innermost one counts
    mounts
        .as_array()
        .into_iter()
        .flatten()
        .filter(holds)
        .max_by_key(|m| m["Destination"].as_str().map_or(0, str::len))
        .is_some_and(|m| m["Type"] == "bind")
}

fn source_of(info: &Info, path: &str) -> Option<PathBuf> {
    if !info.mounted || info.local_folder.is_empty() {
        return None;
    }
    let to = workspace_of(&info.workspace, &info.local_folder);
    let rest = path.strip_prefix(&to)?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    let mut out = PathBuf::from(&info.local_folder);
    out.extend(rest.split('/').filter(|s| !s.is_empty()));
    Some(out)
}

/// What is known of `server`; the first time, it is started when it is
/// stopped and its user's shell is asked for the environment, which takes
/// a moment (so not on the thread that draws).
pub fn info(server: &Server) -> Result<Arc<Info>, String> {
    let state = state(server);
    let mut state = lock(&state);
    if let Some(i) = &state.info {
        return Ok(i.clone());
    }
    let info = Arc::new(prepare(server, !state.reached)?);
    state.reached = true;
    state.info = Some(info.clone());
    Ok(info)
}

/// Asks again what `server` is the next time (it stopped, or was rebuilt).
pub fn forget(server: &Server) {
    lock(&state(server)).info = None;
    crate::ssh::forget(server);
}

/// Lets [`info`] start `server` when it is stopped.
pub fn allow_start(server: &Server) {
    let state = state(server);
    let mut state = lock(&state);
    state.info = None;
    state.reached = false;
}

/// The containers this run of NotepadEX started, with what stops them.
static STARTED: Mutex<Vec<(Server, Vec<String>)>> = Mutex::new(Vec::new());

/// Notes that NotepadEX started `server`; `stop`: the arguments of `docker`
/// that stop it when NotepadEX quits (none: it is left running).
pub fn started(server: &Server, stop: Vec<String>) {
    let mut list = lock(&STARTED);
    list.retain(|(s, _)| s != server);
    if !stop.is_empty() {
        list.push((server.clone(), stop));
    }
}

/// Whether NotepadEX started `server` in this run, and would stop it.
pub fn was_started(server: &Server) -> bool {
    lock(&STARTED).iter().any(|(s, _)| s == server)
}

/// Stops the containers this run started (`shutdownAction`), without
/// waiting for them.
pub fn stop_started() {
    for (server, stop) in lock(&STARTED).drain(..) {
        let _ = command(server.via.as_deref(), server.kind, &stop)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Stops `server` now; it stays stopped until [`allow_start`].
pub fn stop(server: &Server) -> Result<(), String> {
    let list: Vec<String> = lock(&STARTED)
        .iter()
        .find(|(s, _)| s == server)
        .map(|(_, a)| a.clone())
        .unwrap_or_else(|| vec!["stop".into(), server.host.clone()]);
    let args: Vec<&str> = list.iter().map(String::as_str).collect();
    let result = run_engine(server.via.as_deref(), server.kind, &args);
    let state = state(server);
    let mut state = lock(&state);
    state.info = None;
    state.reached = true;
    result?;
    lock(&STARTED).retain(|(s, _)| s != server);
    Ok(())
}

/// `docker inspect` of container `server`.
pub fn inspect(server: &Server) -> Result<Value, String> {
    let (kind, name) = (server.kind, &server.host);
    let args = ["container", "inspect", name];
    let out = run_engine(server.via.as_deref(), kind, &args).map_err(|e| {
        if e.to_lowercase().contains("no such container") {
            format!("The container {name} does not exist any more. File > Dev Containers > Rebuild Dev Container makes it again.")
        } else {
            e
        }
    })?;
    serde_json::from_str::<Value>(&out)
        .ok()
        .and_then(|v| v.get(0).cloned())
        .ok_or_else(|| format!("{} gave no details of {name}", engine_name(kind)))
}

/// The entries of the `devcontainer.metadata` label: of the image, its
/// features and devcontainer.json, in this order.
pub fn metadata(label: Option<&str>) -> Vec<Value> {
    match label.and_then(|l| serde_json::from_str(l).ok()) {
        Some(Value::Array(a)) => a,
        Some(v @ Value::Object(_)) => vec![v],
        _ => Vec::new(),
    }
}

/// The last entry that has a text for `key` wins.
pub fn last_text(meta: &[Value], key: &str) -> Option<String> {
    meta.iter()
        .rev()
        .find_map(|m| m.get(key)?.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `KEY=value` lines of `docker inspect`.
pub fn env_pairs(list: &Value) -> Vec<(String, String)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str()?.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The arguments that stop a container when NotepadEX quits, as its
/// `shutdownAction` has it.
pub fn stop_args(name: &str, meta: &[Value], labels: &Value) -> Vec<String> {
    let action = last_text(meta, "shutdownAction").unwrap_or_default();
    let project = labels
        .get("com.docker.compose.project")
        .and_then(Value::as_str);
    match (action.as_str(), project) {
        ("none", _) => Vec::new(),
        ("stopContainer", _) | (_, None) => vec!["stop".into(), name.into()],
        (_, Some(p)) => ["compose", "-p", p, "stop"].map(String::from).to_vec(),
    }
}

fn prepare(server: &Server, may_start: bool) -> Result<Info, String> {
    let name = &server.host;
    let run = |args: &[&str]| run_engine(server.via.as_deref(), server.kind, args);
    let mut v = inspect(server)?;
    let meta = metadata(v["Config"]["Labels"][LABEL_METADATA].as_str());
    let mut fresh = false;
    if v["State"]["Running"].as_bool() != Some(true) {
        if !may_start {
            return Err(
                "The dev container is stopped. File > Dev Containers > Start Dev Container starts it."
                    .into(),
            );
        }
        // the other services of a Compose project come up with it
        let labels = &v["Config"]["Labels"];
        match labels["com.docker.compose.project"].as_str() {
            Some(p) => run(&["compose", "-p", p, "start"]).or_else(|_| run(&["start", name]))?,
            None => run(&["start", name])?,
        };
        started(server, stop_args(name, &meta, labels));
        v = inspect(server)?;
        fresh = true;
    }
    let config = &v["Config"];
    let label = |k: &str| config["Labels"][k].as_str().unwrap_or("").to_string();
    let user = last_text(&meta, "remoteUser")
        .or_else(|| last_text(&meta, "containerUser"))
        .or_else(|| config["User"].as_str().map(str::to_string))
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "root".into());
    let own = env_pairs(&config["Env"]);
    let how = last_text(&meta, "userEnvProbe").unwrap_or_default();
    let env = environment(&own, probe(server, &user, &how), &user, &meta);
    let (local_folder, workspace) = (label(LABEL_FOLDER), label(LABEL_WORKSPACE));
    let info = Info {
        env,
        // the files of a server are not this computer's
        mounted: server.via.is_none()
            && is_mounted(&v["Mounts"], &workspace_of(&workspace, &local_folder)),
        local_folder,
        config_file: label(LABEL_CONFIG),
        workspace,
        name: label(LABEL_NAME),
        hash: label(LABEL_HASH),
        // on this computer's own network its ports are here already, and a
        // forwarded one would lead to itself
        forward_ports: meta
            .iter()
            .filter(|_| server.via.is_some() || v["HostConfig"]["NetworkMode"] != "host")
            .filter_map(|m| m.get("forwardPorts")?.as_array())
            .flatten()
            .cloned()
            .collect(),
        user,
    };
    if fresh {
        for script in meta
            .iter()
            .filter_map(|m| m.get("postStartCommand"))
            .flat_map(scripts)
        {
            let script = crate::ssh::in_dir(&info.workspace, &script.1);
            let args = args_with(&info, name, &script, false);
            let _ = command(server.via.as_deref(), server.kind, &args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    Ok(info)
}

/// The shell scripts of a lifecycle command: a line for the shell, a
/// program with its arguments, or several of these by name.
pub fn scripts(command: &Value) -> Vec<(String, String)> {
    let one = |v: &Value| match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Array(a) => Some(
            a.iter()
                .filter_map(Value::as_str)
                .map(crate::ssh::quote)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => None,
    };
    let all: Vec<(String, String)> = match command {
        Value::Object(m) => m
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), one(v)?)))
            .collect(),
        v => one(v).map(|s| (String::new(), s)).into_iter().collect(),
    };
    all.into_iter().filter(|(_, s)| !s.is_empty()).collect()
}

// ----- the environment -----------------------------------------------------------

const SHELL_IS: &str = "__NEX_SHELL__";
const START: &str = "__NEX_ENV_START__";
const END: &str = "__NEX_ENV_END__";

/// The environment of the user's shell in the container (`userEnvProbe`),
/// `SHELL` included.
fn probe(server: &Server, user: &str, how: &str) -> Vec<(String, String)> {
    let flags = match how {
        "none" => "",
        "loginShell" => "-lc",
        "interactiveShell" => "-ic",
        _ => "-lic",
    };
    let find = "u=$(id -un 2>/dev/null); \
        s=$( (getent passwd \"$u\" || grep \"^$u:\" /etc/passwd) 2>/dev/null | head -n 1 | cut -d: -f7); \
        case \"$s\" in */nologin|*/false) s=;; esac; [ -x \"$s\" ] || s=/bin/sh; ";
    let mut script = format!("{find} printf '{SHELL_IS}%s\\n' \"$s\"");
    if !flags.is_empty() {
        script.push_str(&format!(
            "; SHELL=\"$s\" exec \"$s\" {flags} 'printf {START}; cat /proc/self/environ; printf {END}'"
        ));
    }
    let args = ["exec", "-u", user, &server.host, "/bin/sh", "-c", &script];
    let mut child = match command(server.via.as_deref(), server.kind, &args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let mut stdout = child.stdout.take().expect("stdout");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut all = Vec::new();
        let mut buf = [0u8; 8192];
        // sent as it comes: a shell that hangs has said some of it
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            all.extend_from_slice(&buf[..n]);
            if tx.send(all.clone()).is_err() {
                break;
            }
        }
    });
    let until = Instant::now() + PROBE_TIME;
    let mut out = Vec::new();
    while let Ok(all) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        out = all;
    }
    let _ = child.kill();
    let _ = child.wait();
    parse_probe(&out)
}

fn parse_probe(out: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(out);
    let mut env = Vec::new();
    if let Some(shell) = text
        .find(SHELL_IS)
        .and_then(|i| text[i + SHELL_IS.len()..].lines().next())
    {
        env.push(("SHELL".to_string(), shell.to_string()));
    }
    let Some(from) = text.find(START).map(|i| i + START.len()) else {
        return env;
    };
    let Some(to) = text[from..].find(END).map(|i| i + from) else {
        return env;
    };
    for pair in text[from..to].split('\0') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let own = ["_", "PWD", "OLDPWD", "SHLVL", "TERM", "HOSTNAME", "SHELL"].contains(&k);
        if !own && !k.is_empty() && !k.starts_with("BASH_FUNC_") {
            env.push((k.to_string(), v.to_string()));
        }
    }
    env
}

/// What commands get besides the container's own environment `own`: the
/// shell's, then `remoteEnv`.
fn environment(
    own: &[(String, String)],
    probed: Vec<(String, String)>,
    user: &str,
    meta: &[Value],
) -> Vec<(String, String)> {
    let of_own = |k: &str| own.iter().find(|(o, _)| o == k).map(|(_, v)| v.as_str());
    let mut env: Vec<(String, String)> = Vec::new();
    let mut set = |k: &str, v: String| {
        env.retain(|(e, _)| e != k);
        if of_own(k) != Some(v.as_str()) {
            env.push((k.to_string(), v));
        }
    };
    let mut path = of_own("PATH").map(str::to_string);
    for (k, v) in probed {
        if k == "PATH" {
            let v = match of_own("PATH") {
                Some(p) => merge_paths(&v, p, user == "root" || user == "0"),
                None => v,
            };
            path = Some(v.clone());
            set(&k, v);
        } else {
            set(&k, v);
        }
    }
    let lookup = |k: &str| {
        if k == "PATH" {
            path.clone()
        } else {
            of_own(k).map(str::to_string)
        }
    };
    for m in meta {
        for (k, v) in m
            .get("remoteEnv")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(v) = v.as_str() {
                set(k, substitute_container_env(v, &lookup));
            }
        }
    }
    env
}

/// `${containerEnv:NAME}` and `${containerEnv:NAME:default}` filled in.
pub fn substitute_container_env(text: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("${containerEnv:") {
        out.push_str(&rest[..i]);
        let after = &rest[i + "${containerEnv:".len()..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let (name, default) = after[..end].split_once(':').unwrap_or((&after[..end], ""));
        out.push_str(&env(name).unwrap_or_else(|| default.to_string()));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The shell's PATH with the folders of the container's put back that a
/// login shell dropped (`/etc/profile` sets PATH anew on Debian), each
/// after the one it followed.
fn merge_paths(shell: &str, container: &str, root: bool) -> String {
    let mut out: Vec<&str> = shell.split(':').collect();
    let mut at = 0;
    for dir in container.split(':') {
        if let Some(i) = out.iter().position(|d| *d == dir) {
            at = i + 1;
        } else if root || !dir.split('/').any(|s| s == "sbin") {
            out.insert(at, dir);
            at += 1;
        }
    }
    out.join(":")
}

// ----- running commands ------------------------------------------------------------

fn args_with(info: &Info, name: &str, script: &str, tty: bool) -> Vec<String> {
    let mut a: Vec<String> = vec!["exec".into(), "-i".into()];
    if tty {
        a.push("-t".into());
        for (k, v) in [
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "NotepadEX"),
        ] {
            a.push("-e".into());
            a.push(format!("{k}={v}"));
        }
    }
    if !info.user.is_empty() {
        a.push("-u".into());
        a.push(info.user.clone());
    }
    for (k, v) in &info.env {
        a.push("-e".into());
        a.push(format!("{k}={v}"));
    }
    a.extend([name, "/bin/sh", "-c", script].map(String::from));
    a
}

/// The arguments of `docker` running shell command `script` in the
/// container, as its user and with the environment of a terminal there.
pub fn exec_args(server: &Server, script: &str, tty: bool) -> Vec<String> {
    // what is wrong with a container that cannot be reached, `docker
    // exec` says itself
    let info = info(server).unwrap_or_default();
    args_with(&info, &server.host, script, tty)
}

/// The arguments of `docker` running `script` as `user`, with nothing of
/// the shell's environment (setting the container up).
pub fn exec_as(server: &Server, user: &str, script: &str) -> Vec<String> {
    let info = Info {
        user: user.into(),
        ..Info::default()
    };
    args_with(&info, &server.host, script, false)
}

/// The variable that names a terminal's processes in a container.
const TERMINAL: &str = "NOTEPADEX_TERMINAL";

/// Marks the terminal command `argv` when it is one of [`exec_args`], and
/// answers the command that hangs that terminal up. The programs in a
/// container outlive the `docker exec` that started them, and are not told
/// that its terminal has closed.
pub fn hang_up(argv: &mut Vec<String>) -> Option<Vec<String>> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // after `docker`, or after `ssh ... -- host docker`
    let at = argv.windows(3).position(|w| w == ["exec", "-i", "-t"])?;
    let ours =
        argv.len() > at + 7 && argv[..argv.len() - 1].ends_with(&["/bin/sh".into(), "-c".into()]);
    if !ours {
        return None;
    }
    let mark = format!(
        "{TERMINAL}={}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    // as the same user, and without a terminal of its own
    let mut stop = argv.clone();
    stop.remove(at + 2);
    // the processes of the terminal, less those that left it (daemons)
    let script = format!(
        r#"for p in /proc/[0-9]*; do
tr '\0' '\n' < $p/environ 2>/dev/null | grep -qx '{mark}' || continue
set -- $(sed 's/^.*) //' $p/stat 2>/dev/null)
[ "${{5:-0}}" = 0 ] || kill -HUP "${{p#/proc/}}" 2>/dev/null
done"#
    );
    match ssh_target(argv) {
        Some((via, host)) => {
            *stop.last_mut()? = crate::ssh::quote(&script);
            let program = stop[0].clone();
            stop = crate::ssh::ssh_args(&via, false, stop.split_off(host + 1));
            stop.insert(0, program);
        }
        None => *stop.last_mut()? = script,
    }
    argv.splice(at + 3..at + 3, ["-e".to_string(), mark]);
    Some(stop)
}

/// The server that `argv`, a command of [`crate::ssh::args`], runs `docker`
/// on, and where in it the server's name is.
fn ssh_target(argv: &[String]) -> Option<(Server, usize)> {
    let exec = argv.iter().position(|a| a == "exec")?;
    let host = argv[..exec].iter().position(|a| a == "--")? + 1;
    let of = |flag: &str| {
        let i = argv[..host].iter().position(|a| a == flag)?;
        argv.get(i + 1)
    };
    let mut server = Server {
        user: of("-l").cloned().unwrap_or_default(),
        host: argv.get(host)?.clone(),
        port: 0,
        kind: Kind::Ssh,
        via: None,
    };
    server.port = of("-p").and_then(|p| p.parse().ok()).unwrap_or(0);
    Some((server, host))
}

/// Runs `argv` and does not wait for it.
pub fn launch(argv: &[String]) {
    let Some((program, args)) = argv.split_first() else {
        return;
    };
    let mut c = Command::new(program);
    if let Some((via, _)) = ssh_target(argv) {
        c.envs(crate::ssh::askpass_env(&via));
    }
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    if let Ok(mut child) = c.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn files_of_the_workspace_here() {
        let mut info = Info {
            local_folder: "/home/me/app".into(),
            mounted: true,
            ..Info::default()
        };
        let of = |info: &Info, p: &str| source_of(info, p);
        let here = |p: &str| Some(PathBuf::from(p));
        assert_eq!(of(&info, "/workspaces/app"), here("/home/me/app"));
        assert_eq!(of(&info, "/workspaces/app2/x"), None);
        info.workspace = "/work".into();
        assert_eq!(
            of(&info, "/work/.vscode/tasks.json"),
            here("/home/me/app/.vscode/tasks.json")
        );
        assert_eq!(of(&info, "/etc/passwd"), None);
        info.mounted = false;
        assert_eq!(of(&info, "/work/a"), None);
        assert_eq!(of(&Info::default(), "/work"), None);

        let mounts = json!([
            {"Type": "bind", "Destination": "/work"},
            {"Type": "volume", "Destination": "/work/target"},
            {"Type": "bind", "Destination": "/workspace2"},
        ]);
        assert!(is_mounted(&mounts, "/work") && is_mounted(&mounts, "/work/app"));
        assert!(!is_mounted(&mounts, "/work/target/x"));
        assert!(!is_mounted(&mounts, "/workspace") && !is_mounted(&json!(null), "/work"));
    }

    /// The terminal of a container on a server: the command that ends it
    /// goes over ssh as well.
    #[test]
    fn terminals_hang_up_over_ssh() {
        let via = Server::parse("me@box:2222").unwrap();
        let exec = args_with(&Info::default(), "app", "echo 'a b'", true);
        let mut argv = vec!["ssh".to_string()];
        let words =
            std::iter::once("docker".to_string()).chain(exec.iter().map(|a| crate::ssh::quote(a)));
        argv.extend(crate::ssh::ssh_args(&via, true, words));
        assert_eq!(*argv.last().unwrap(), crate::ssh::quote("echo 'a b'"));
        assert_eq!(ssh_target(&argv).unwrap().0, via);
        let stop = hang_up(&mut argv).expect("a terminal");
        assert!(argv.iter().any(|a| a.starts_with("NOTEPADEX_TERMINAL=")));
        assert_eq!(stop[..2], ["ssh", "-T"]);
        assert!(stop.contains(&"BatchMode=yes".into()) && !stop.contains(&"-tt".into()));
        let at = stop.iter().position(|a| a == "box").unwrap();
        assert_eq!(stop[at + 1..at + 4], ["docker", "exec", "-i"]);
        assert!(!stop[at..].contains(&"-t".into()));
        assert!(stop.last().unwrap().starts_with("'for p in"));
        // a shell of the server itself is not one of a container
        let mut shell = vec!["ssh".to_string()];
        shell.extend(crate::ssh::ssh_args(&via, true, ["exec sh -l".to_string()]));
        assert_eq!(hang_up(&mut shell), None);
    }

    #[test]
    fn terminals_hang_up() {
        let server = Info::default();
        let mut argv = vec!["docker".to_string()];
        argv.extend(args_with(&server, "box", "exec bash", true));
        let stop = hang_up(&mut argv).expect("a terminal");
        assert!(argv[5].starts_with("NOTEPADEX_TERMINAL="));
        assert_eq!(argv.last().map(String::as_str), Some("exec bash"));
        assert!(!stop.iter().any(|a| a == "-t" || *a == argv[5]));
        assert!(stop.last().is_some_and(|s| s.contains(&argv[5])));
        let mut other = vec!["bash".to_string()];
        assert_eq!(hang_up(&mut other), None);
        assert_eq!(other, ["bash"]);
    }

    #[test]
    fn paths_dropped_by_a_login_shell_come_back() {
        let debian = "/usr/local/bin:/usr/bin:/bin:/usr/local/games";
        let image = "/usr/local/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/bin:/bin";
        assert_eq!(
            merge_paths(debian, image, false),
            "/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin:/usr/local/games"
        );
        assert_eq!(
            merge_paths("/home/me/bin:/usr/bin", "/usr/bin:/usr/sbin:/opt/x", true),
            "/home/me/bin:/usr/bin:/usr/sbin:/opt/x"
        );
    }

    #[test]
    fn environment_of_commands() {
        let own = pairs(&[("PATH", "/opt/go/bin:/usr/bin"), ("LANG", "C.UTF-8")]);
        let out = format!(
            "motd\n{SHELL_IS}/bin/zsh\nnoise{START}PATH=/usr/bin:/home/me/bin\0LANG=C.UTF-8\0PWD=/x\0A=b=c\nd\0{END}"
        );
        let probed = parse_probe(out.as_bytes());
        assert_eq!(probed[0], ("SHELL".into(), "/bin/zsh".into()));
        let meta = [
            json!({"remoteEnv": {"X": "1", "PATH": "${containerEnv:PATH}:/more"}}),
            json!({"remoteEnv": {"X": "${containerEnv:LANG}", "Y": "${containerEnv:NO:dflt}", "Z": null}}),
        ];
        let mut env = environment(&own, probed, "me", &meta);
        env.sort();
        assert_eq!(
            env,
            pairs(&[
                ("A", "b=c\nd"),
                ("PATH", "/opt/go/bin:/usr/bin:/home/me/bin:/more"),
                ("SHELL", "/bin/zsh"),
                ("X", "C.UTF-8"),
                ("Y", "dflt"),
            ])
        );
        // a shell that never finished
        assert_eq!(
            parse_probe(format!("{SHELL_IS}/bin/bash\n{START}PATH=/x").as_bytes()),
            pairs(&[("SHELL", "/bin/bash")])
        );
    }

    #[test]
    fn lifecycle_scripts() {
        let one = |v: Value| scripts(&v);
        assert_eq!(one(json!("npm i && x")), pairs(&[("", "npm i && x")]));
        assert_eq!(
            one(json!(["echo", "a b", "$X"])),
            pairs(&[("", "echo 'a b' '$X'")])
        );
        assert_eq!(
            one(json!({"db": "up", "web": ["npm", "i"]})),
            pairs(&[("db", "up"), ("web", "npm i")])
        );
        assert!(one(json!("")).is_empty() && one(Value::Null).is_empty());
    }

    #[test]
    fn metadata_and_stopping() {
        let meta = metadata(Some(
            r#"[{"remoteUser":"vscode"},{"id":"x"},{"remoteUser":"node","shutdownAction":"none"}]"#,
        ));
        assert_eq!(last_text(&meta, "remoteUser").as_deref(), Some("node"));
        assert!(stop_args("c", &meta, &Value::Null).is_empty());
        assert_eq!(metadata(Some(r#"{"remoteUser":"a"}"#)).len(), 1);
        assert!(metadata(Some("nonsense")).is_empty());
        assert_eq!(stop_args("c", &[], &Value::Null), ["stop", "c"]);
        let compose = json!({"com.docker.compose.project": "app"});
        assert_eq!(
            stop_args("c", &[], &compose),
            ["compose", "-p", "app", "stop"]
        );
    }

    #[test]
    fn exec_arguments() {
        let info = Info {
            user: "vscode".into(),
            env: pairs(&[("A", "1 2")]),
            ..Info::default()
        };
        assert_eq!(
            args_with(&info, "app", "ls", false),
            ["exec", "-i", "-u", "vscode", "-e", "A=1 2", "app", "/bin/sh", "-c", "ls"]
        );
        assert!(args_with(&info, "app", "ls", true).contains(&"-t".to_string()));
    }
}
