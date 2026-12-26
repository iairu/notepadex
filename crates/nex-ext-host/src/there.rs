//! Debug adapters on another computer: an SSH server, a container or a WSL
//! distro (`nex_core::there`).
//!
//! The adapter is started there with a shell script, over `ssh`, `docker
//! exec` or `wsl.exe`, and talked to over that program's standard streams.
//! One that listens on a port is reached through a second such program, so
//! no port of the server is opened to anybody. The script ends the adapter
//! and what it started once its input closes: when the session ends, and
//! also when the connection is lost.
//!
//! Extensions run here and are told that they are there: they see that
//! system's name, programs and environment. What they download is kept in a
//! folder of its own, and copied over when it is needed ([`push`]).

use crate::dap::{follow_errors, with_said, AdapterStart, Frame, In, Said};
use crate::extension::WorktreeDelegate;
use nex_core::ssh::{command, login_shell, quote, Server};
use nex_core::there::{label, listening, local_of, path_on, relay_script, run, sh};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

// ---- processes ------------------------------------------------------------------

/// A program that runs on a server; it is ended when this is dropped.
pub(crate) struct Process {
    child: Child,
    input: Option<ChildStdin>,
    /// How long it may take to end by itself.
    grace: Duration,
}

/// A script that ends what it started takes up to four seconds.
const GRACE: Duration = Duration::from_secs(6);

impl Drop for Process {
    fn drop(&mut self) {
        // the script there sees its input close
        self.input = None;
        let until = Instant::now() + self.grace;
        while Instant::now() < until {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs `script` on `server`, within `limits` when there are some.
fn spawn(
    server: &Server,
    script: &str,
    limits: Option<&nex_fence::Limits>,
) -> Result<Child, String> {
    if server.is_container() {
        // a stopped container is started, and one that is gone says so
        nex_core::container::info(server)?;
    }
    let limited = limits.map(|l| l.there(script));
    let script = limited.as_deref().unwrap_or(script);
    command(server, &login_shell(server, &sh(script)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{}: {e}", label(server)))
}

/// The folder and the variables of a program.
fn setting(cwd: Option<&str>, env: &[(String, String)]) -> String {
    let mut s = String::new();
    if let Some(dir) = cwd.filter(|d| !d.is_empty()) {
        s.push_str(&format!("cd -- {} || exit 1; ", quote(dir)));
    }
    let name = |k: &str| {
        !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    for (k, v) in env.iter().filter(|(k, _)| name(k)) {
        s.push_str(&format!("export {k}={}; ", quote(v)));
    }
    s
}

/// The command that runs a program of `server` there.
pub(crate) fn command_line(
    server: &Server,
    program: &str,
    args: &[String],
    env: &[(String, String)],
) -> std::process::Command {
    let script = format!("{}exec {}", setting(None, env), words(program, args));
    let mut cmd = command(server, &login_shell(server, &sh(&script)));
    cmd.stdin(Stdio::null());
    cmd
}

fn words(program: &str, args: &[String]) -> String {
    std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Ends the whole group of the script, whose first process the shell is.
const END: &str = "kill -TERM -$$; sleep 2; kill -KILL -$$";

/// A program that is talked to over its standard streams.
fn streams_script(line: &str) -> String {
    format!(
        "exec 3<&0; {{ trap '' TERM HUP; cat <&3; exec >&-; sleep 2; {END}; }} 2>/dev/null | \
         {{ exec 3<&-; {line}; kill -KILL -$$; }}"
    )
}

/// Starts a program in the background of the script (`$a`), and watches
/// for the end of the script's input.
fn watched(line: &str) -> String {
    format!(
        "exec 3<&0 </dev/null; \
         {{ trap '' TERM HUP; while read -r _ <&3; do :; done; {END}; }} >/dev/null 2>&1 & \
         exec 3<&-; {line} & a=$!; "
    )
}

/// What the scripts end with: nothing the program left behind stays.
const LEAVE: &str = "wait $a; kill -KILL -$$";

const READY: &str = "NEX:ready";

/// An adapter that listens on `port`: says [`READY`] once it does.
fn listener_script(line: &str, port: u16, seconds: u64) -> String {
    format!(
        "{}i=0; while kill -0 $a 2>/dev/null; do \
         if {}; then echo {READY}; break; fi; \
         i=$((i+1)); if [ $i -gt {} ]; then echo {READY}; break; fi; sleep 0.2; done; {LEAVE}",
        watched(&format!("{line} >/dev/null")),
        listening(port),
        seconds * 5
    )
}

type Streams = (Box<dyn Read + Send>, Box<dyn Write + Send>, Vec<Process>);
type Started = (Box<dyn Read + Send>, Box<dyn Write + Send>, Process);

/// The standard streams of a program just started.
fn streams(mut child: Child, tx: &Sender<In>, said: &Said) -> Result<Started, String> {
    let out = child.stdout.take().ok_or("no stdout")?;
    let input = child.stdin.take().ok_or("no stdin")?;
    if let Some(err) = child.stderr.take() {
        follow_errors(err, tx.clone(), said.clone());
    }
    let process = Process {
        child,
        input: None,
        grace: GRACE,
    };
    Ok((Box::new(out), Box::new(input), process))
}

/// Starts the adapter on `server`, or connects to one that runs there.
pub(crate) fn open(
    server: &Server,
    start: &AdapterStart,
    tx: &Sender<In>,
    said: &Said,
) -> Result<Streams, String> {
    let cwd = start.cwd.as_ref().map(|c| c.to_string_lossy().into_owned());
    let line = start.program.as_ref().map(|p| {
        let line = words(&p.to_string_lossy(), &start.args);
        (setting(cwd.as_deref(), &start.env), line)
    });
    let limits = start.limits.as_ref();
    let Some((host, port, timeout)) = &start.tcp else {
        let (setting, line) = line.ok_or("no adapter program")?;
        let script = format!("{setting}{}", streams_script(&line));
        let child = spawn(server, &script, limits)?;
        let (r, w, p) = streams(child, tx, said)?;
        return Ok((r, w, vec![p]));
    };
    let mut there = Vec::new();
    if let Some((setting, line)) = line {
        let seconds = timeout.map_or(20, |t| t.as_secs().clamp(20, 120));
        let script = format!("{setting}{}", listener_script(&line, *port, seconds));
        let mut child = spawn(server, &script, limits)?;
        let out = child.stdout.take().ok_or("no stdout")?;
        if let Some(err) = child.stderr.take() {
            follow_errors(err, tx.clone(), said.clone());
        }
        let input = child.stdin.take();
        there.push(Process {
            child,
            input,
            grace: GRACE,
        });
        let ready = BufReader::new(out)
            .lines()
            .map_while(Result::ok)
            .any(|l| l.trim_end() == READY);
        if !ready {
            let e = format!("The debug adapter did not start on {}.", label(server));
            return Err(with_said(e, said));
        }
    }
    // names and addresses only: they go into a script
    let ok = |c: char| c.is_ascii_alphanumeric() || ".:_-".contains(c);
    if host.is_empty() || !host.chars().all(ok) {
        return Err(format!("{host} is not the address of a debug adapter"));
    }
    // (ours, not the project's)
    let child = spawn(server, &relay_script(host, *port), None)?;
    let (r, w, mut p) = streams(child, tx, said)?;
    // after the adapter: it ends when that hangs up
    p.grace = Duration::from_secs(1);
    there.push(p);
    Ok((r, w, there))
}

/// `runInTerminal` on `server`: the program runs without a terminal, and
/// what it writes is the session's output. Its process id is told first.
pub(crate) fn run_in_terminal(
    server: &Server,
    args: &Value,
    limits: Option<&nex_fence::Limits>,
    tx: &Sender<In>,
) -> Result<(Process, i64), String> {
    let argv: Vec<String> = args["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect();
    let (program, rest) = argv.split_first().ok_or("no program")?;
    let mut env = Vec::new();
    let mut unset = String::new();
    for (k, v) in args["env"].as_object().into_iter().flatten() {
        match v.as_str() {
            Some(v) => env.push((k.clone(), v.to_string())),
            None => unset.push_str(&format!("unset {}; ", quote(k))),
        }
    }
    let script = format!(
        "{}{unset}{}echo NEX:pid=$a; {LEAVE}",
        setting(args["cwd"].as_str(), &env),
        watched(&words(program, rest)),
    );
    let mut child = spawn(server, &script, limits)?;
    let out = child.stdout.take().ok_or("no stdout")?;
    let input = child.stdin.take();
    let said = Said::default();
    if let Some(err) = child.stderr.take() {
        follow_errors(err, tx.clone(), said.clone());
    }
    let process = Process {
        child,
        input,
        grace: GRACE,
    };
    let (pid_tx, pid_rx) = std::sync::mpsc::channel();
    let tx = tx.clone();
    std::thread::spawn(move || {
        let mut from = BufReader::new(out);
        let mut buf = Vec::new();
        while from.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            let line = String::from_utf8_lossy(&buf).into_owned();
            buf.clear();
            if let Some(pid) = line.strip_prefix("NEX:pid=") {
                let _ = pid_tx.send(pid.trim().parse::<i64>().unwrap_or(0));
                continue;
            }
            let _ = tx.send(In::Event(
                "output".into(),
                serde_json::json!({"category": "stdout", "output": line}),
            ));
        }
    });
    let pid = pid_rx
        .recv_timeout(Duration::from_secs(30))
        .map_err(|_| with_said(format!("{program} did not start"), &said))?;
    Ok((process, pid))
}

// ---- paths ----------------------------------------------------------------------

/// The names of files on both sides of a session.
pub(crate) struct Paths {
    server: Option<Server>,
    /// The folder of the session there: its files are taken to exist.
    dir: String,
    /// Whether other files exist there, as far as it was asked.
    known: RefCell<HashMap<String, bool>>,
}

impl Paths {
    pub(crate) fn new(start: &AdapterStart) -> Paths {
        let dir = start.cwd.as_ref().map(|c| c.to_string_lossy());
        let dir = dir.as_deref().unwrap_or("").trim_end_matches('/');
        Paths {
            server: start.server.clone(),
            dir: format!("{dir}/"),
            known: Default::default(),
        }
    }

    /// The adapter's name for a file of the editor; `None` for one that is
    /// not on its computer.
    pub(crate) fn there(&self, path: &Path) -> Option<String> {
        match &self.server {
            Some(s) => path_on(s, path),
            None => Some(path.to_string_lossy().into_owned()),
        }
    }

    /// The editor's name for a file of the adapter.
    pub(crate) fn here(&self, path: &str) -> PathBuf {
        match &self.server {
            Some(s) => local_of(s, path),
            None => PathBuf::from(path),
        }
    }

    /// The first frame whose source there is.
    pub(crate) fn first_with_source<'a>(&self, frames: &'a [Frame]) -> Option<&'a Frame> {
        let Some(server) = &self.server else {
            return frames
                .iter()
                .find(|f| f.path.as_ref().is_some_and(|p| p.is_file()));
        };
        let there: Vec<Option<String>> = frames
            .iter()
            .map(|f| path_on(server, f.path.as_ref()?))
            .collect();
        let own = |p: &str| self.dir != "/" && p.starts_with(&self.dir);
        // those before the first file of the project are asked for, at once
        let mut known = self.known.borrow_mut();
        let mut ask: Vec<&String> = there
            .iter()
            .flatten()
            .take_while(|p| !own(p))
            .filter(|p| !known.contains_key(*p))
            .collect();
        ask.dedup();
        if !ask.is_empty() {
            let list: Vec<String> = ask.iter().map(|p| quote(p)).collect();
            let script = format!(
                "for f in {}; do [ -f \"$f\" ] && printf 'NEX:%s\\n' \"$f\"; done; exit 0",
                list.join(" ")
            );
            if let Ok(out) = run(server, &script) {
                let found: Vec<&str> = out.lines().filter_map(|l| l.strip_prefix("NEX:")).collect();
                for p in ask {
                    known.insert(p.clone(), found.contains(&p.as_str()));
                }
            }
        }
        frames
            .iter()
            .zip(&there)
            .find(|(_, p)| {
                p.as_ref()
                    .is_some_and(|p| own(p) || known.get(p) == Some(&true))
            })
            .map(|(f, _)| f)
    }
}

// ---- what extensions see ----------------------------------------------------------

/// A folder on a server.
pub struct RemoteWorktree {
    id: u64,
    server: Server,
    root: String,
}

impl RemoteWorktree {
    /// `root`: the folder as the server names it.
    pub fn new(server: &Server, root: &str) -> RemoteWorktree {
        let id = crate::extension::LocalWorktree::new(&local_of(server, root)).id;
        RemoteWorktree {
            id,
            server: server.clone(),
            root: root.to_string(),
        }
    }
}

impl WorktreeDelegate for RemoteWorktree {
    fn id(&self) -> u64 {
        self.id
    }

    fn root_path(&self) -> String {
        self.root.clone()
    }

    fn read_text_file(&self, path: &str) -> anyhow::Result<String> {
        let inside = !path.starts_with('/') && path.split('/').all(|p| !p.is_empty() && p != "..");
        anyhow::ensure!(inside, "path {path:?} is not inside the worktree");
        let file = format!("{}/{path}", self.root.trim_end_matches('/'));
        nex_core::ssh::run(&self.server, &format!("cat -- {}", quote(&file)))
            .map_err(anyhow::Error::msg)
    }

    fn which(&self, binary_name: &str) -> Option<String> {
        nex_core::ssh::which(&self.server, binary_name)
    }

    fn shell_env(&self) -> Vec<(String, String)> {
        nex_core::there::environment(&self.server).unwrap_or_default()
    }
}

// ---- copying programs over ----------------------------------------------------------

/// What tells whether a folder is as it was copied: its files, with their
/// sizes and times.
fn stamp(files: &[(String, PathBuf, std::fs::Metadata)]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for (rel, _, m) in files {
        add(rel.as_bytes());
        add(&m.len().to_le_bytes());
        let time = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        add(&time.to_le_bytes());
    }
    format!("{h:016x}-{}", files.len())
}

/// The files under `dir`, links followed, by their paths with `/`.
fn files_of(dir: &Path) -> std::io::Result<Vec<(String, PathBuf, std::fs::Metadata)>> {
    let mut out = Vec::new();
    let mut dirs = vec![(String::new(), dir.to_path_buf(), 0)];
    while let Some((rel, at, depth)) = dirs.pop() {
        for e in std::fs::read_dir(&at)? {
            let path = e?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let rel = if rel.is_empty() {
                name.into_owned()
            } else {
                format!("{rel}/{name}")
            };
            // a link to nowhere is left out
            let Ok(m) = std::fs::metadata(&path) else {
                continue;
            };
            if m.is_dir() {
                if depth < 40 {
                    dirs.push((rel, path, depth + 1));
                }
            } else if m.is_file() {
                out.push((rel, path, m));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Whether a file is a program: Windows does not know, so its first bytes
/// say so too.
fn is_program(m: &std::fs::Metadata, start: &[u8]) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if m.permissions().mode() & 0o111 != 0 {
            return true;
        }
    }
    let _ = m;
    start.starts_with(b"\x7fELF")
        || start.starts_with(b"#!")
        || start.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        || start.starts_with(&[0xca, 0xfe, 0xba, 0xbe])
}

fn archive(files: &[(String, PathBuf, std::fs::Metadata)]) -> std::io::Result<Vec<u8>> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (rel, path, m) in files {
        let data = std::fs::read(path)?;
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(if is_program(m, &data) { 0o755 } else { 0o644 });
        h.set_mtime(
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs()),
        );
        tar.append_data(&mut h, rel, &data[..])?;
    }
    tar.into_inner()?.finish()
}

/// Copies folder `dir` of this computer to `server`, unless it is there as
/// it is here, and answers its path there. `name`: a name of its own under
/// NotepadEX's cache folder there. `tell` hears of a copy that is needed.
pub fn push(
    server: &Server,
    dir: &Path,
    name: &str,
    tell: &dyn Fn(String),
) -> Result<String, String> {
    let bad = |e: std::io::Error| format!("{}: {e}", dir.display());
    let files = files_of(dir).map_err(bad)?;
    let stamp = stamp(&files);
    let place = format!(
        "d=\"${{XDG_CACHE_HOME:-$HOME/.cache}}/notepadex/{name}\"; s=\"$d/.notepadex-copy\"; "
    );
    let out = run(
        server,
        &format!(
            "{place}printf 'NEX:dir=%s\\n' \"$d\"; [ \"$(cat \"$s\" 2>/dev/null)\" = {stamp} ] && echo NEX:same; exit 0"
        ),
    )?;
    let there = out
        .lines()
        .find_map(|l| l.strip_prefix("NEX:dir="))
        .ok_or_else(|| format!("{}: no answer", label(server)))?
        .to_string();
    if out.lines().any(|l| l == "NEX:same") {
        return Ok(there);
    }
    let data = archive(&files).map_err(bad)?;
    tell(format!(
        "Copying the debug adapter to {} ({} MB)...",
        label(server),
        data.len().div_ceil(1 << 20)
    ));
    let script = format!(
        "{place}n=\"$d.new.$$\"; trap 'rm -rf \"$n\"' EXIT; mkdir -p \"$n\" && gzip -dc | tar -xf - -C \"$n\" && \
         printf %s {stamp} > \"$n/.notepadex-copy\" && rm -rf \"$d\" && mv \"$n\" \"$d\""
    );
    nex_core::ssh::run_input(server, &login_shell(server, &sh(&script)), Some(&data)).map_err(
        |e| {
            format!(
                "The debug adapter could not be copied to {}: {e}",
                label(server)
            )
        },
    )?;
    Ok(there)
}

/// `text` with folder `here` of this computer in it as `there`, which it
/// was copied to.
pub fn moved(text: &str, here: &Path, there: &str) -> String {
    let real = here.canonicalize().unwrap_or_else(|_| here.to_path_buf());
    let mut names: Vec<String> = Vec::new();
    for p in [real.as_path(), here] {
        let s = p.to_string_lossy().into_owned();
        names.push(s.replace('\\', "/"));
        names.push(s.clone());
        if let Some(short) = s.strip_prefix(r"\\?\") {
            names.push(short.replace('\\', "/"));
            names.push(short.to_string());
        }
    }
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    names.dedup();
    for n in names.iter().filter(|n| n.len() > 3) {
        let Some(at) = text.find(n.as_str()) else {
            continue;
        };
        let (before, rest) = (&text[..at], &text[at + n.len()..]);
        let rest = if cfg!(windows) {
            rest.replace('\\', "/")
        } else {
            rest.to_string()
        };
        return format!("{before}{there}{rest}");
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_move_inside_texts() {
        let here = Path::new("/no/such/work/ext");
        assert_eq!(
            moved("--x=/no/such/work/ext/bin/a", here, "/r/ext"),
            "--x=/r/ext/bin/a"
        );
        assert_eq!(moved("node", here, "/r/ext"), "node");
    }

    #[test]
    fn programs_stay_programs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin/run"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("a.js"), "1").unwrap();
        let files = files_of(dir.path()).unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["a.js", "bin/run"]);
        assert_eq!(stamp(&files), stamp(&files_of(dir.path()).unwrap()));
        let data = archive(&files).unwrap();
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(&data[..]));
        let modes: Vec<u32> = tar
            .entries()
            .unwrap()
            .map(|e| e.unwrap().header().mode().unwrap())
            .collect();
        assert_eq!(modes, [0o644, 0o755]);
    }

    #[test]
    fn variables_and_folders() {
        assert_eq!(
            setting(
                Some("/a b"),
                &[("X".into(), "1 2".into()), ("a%%".into(), "".into())]
            ),
            "cd -- '/a b' || exit 1; export X='1 2'; "
        );
        assert_eq!(words("/x/node", &["a b".into()]), "/x/node 'a b'");
    }
}
