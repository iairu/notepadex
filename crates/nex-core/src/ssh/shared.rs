//! One connection a server for the commands NotepadEX runs there.
//!
//! Signing in takes several trips to the server and back, many times as
//! long as most commands. So `ssh` is started once, with a small shell
//! script (helper.sh) on the other end that runs the commands it is sent,
//! several at a time, and sends back what each said. OpenSSH can share
//! connections itself (`ControlMaster`), but not on Windows. The script needs
//! nothing installed and leaves nothing behind: it goes, with its folder in
//! `/tmp`, when the connection ends.
//!
//! * A connection that broke is made again by the next command. One that
//!   was quiet for a while is tried first ([`QUIET`]): after a laptop slept,
//!   a command would wait for an answer that cannot come. A command that was
//!   under way when it broke is not run again, unless it only reads.
//! * The script also looks for changed files ([`watch`]).
//! * Where it does not run (a server without a POSIX shell or a writable
//!   `/tmp`), each command has its own connection, as before.
//!
//! Terminals, language servers and SFTP have connections of their own.

use super::Server;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::{Duration, Instant};

const HELPER: &str = include_str!("helper.sh");
/// What the script says first; a login may greet before it.
const HELLO: &str = "NEX-HELPER ";
/// A connection not heard of for this long is asked for a sign of life
/// before a command is trusted to it.
const QUIET: Duration = Duration::from_secs(20);
/// How long it has for that.
const PATIENCE: Duration = Duration::from_secs(10);
/// Commands at a time; the others wait.
const AT_ONCE: usize = 16;
/// Input larger than this goes over a connection of its own: the other
/// commands would wait behind it.
pub(super) const LARGEST_INPUT: usize = 1 << 20;
/// As many changes as the script reports at once: there may be more.
const MOST_NEWS: usize = 2000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a command said.
pub(super) struct Output {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

enum Waiting {
    Command(Sender<Output>),
    Pong(Sender<()>),
    News(Sender<Vec<u8>>),
}

struct Connection {
    /// None once it ended.
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Child>,
    /// Who waits for an answer, by number; none once the connection ended.
    waiting: Mutex<Option<HashMap<u64, Waiting>>>,
    next: AtomicU64,
    started: Instant,
    /// Milliseconds after `started` when the server was last heard of.
    heard: AtomicU64,
    running: Mutex<usize>,
    finished: Condvar,
}

/// A place among the [`AT_ONCE`] commands.
struct Place<'a>(&'a Connection);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        *lock(&self.0.running) -= 1;
        self.0.finished.notify_one();
    }
}

/// Notes when something comes.
struct Heard<R>(R, Arc<Connection>);

impl<R: Read> Read for Heard<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.hear();
        Ok(n)
    }
}

impl Connection {
    fn hear(&self) {
        let now = self.started.elapsed().as_millis() as u64;
        self.heard.store(now, Ordering::Relaxed);
    }

    fn quiet_for(&self) -> Duration {
        let heard = Duration::from_millis(self.heard.load(Ordering::Relaxed));
        self.started.elapsed().saturating_sub(heard)
    }

    fn alive(&self) -> bool {
        lock(&self.waiting).is_some()
    }

    /// Ends it: whoever waits is told that no answer comes.
    fn end(&self) {
        *lock(&self.waiting) = None;
        {
            let mut child = lock(&self.child);
            let _ = child.kill();
            let _ = child.wait();
        }
        *lock(&self.stdin) = None;
    }

    fn write(&self, message: &[u8]) -> std::io::Result<()> {
        match lock(&self.stdin).as_mut() {
            Some(stdin) => stdin.write_all(message),
            None => Err(std::io::ErrorKind::BrokenPipe.into()),
        }
    }

    /// Sends `message(number)`, to be answered to `who`: the number, or none
    /// when the connection ended.
    fn send(&self, who: Waiting, message: impl FnOnce(u64) -> Vec<u8>) -> Option<u64> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.waiting).as_mut()?.insert(id, who);
        let message = message(id);
        let sent = self.write(&message);
        if sent.is_err() {
            self.end();
            return None;
        }
        Some(id)
    }

    /// Whether the server still answers.
    fn responds(&self) -> bool {
        if self.quiet_for() < QUIET {
            return self.alive();
        }
        let (tx, rx) = channel();
        let ping = |id| format!("ping {id}\n").into_bytes();
        if self.send(Waiting::Pong(tx), ping).is_none() {
            return false;
        }
        loop {
            match rx.recv_timeout(PATIENCE) {
                Ok(()) => return true,
                // a long answer to another command is on its way
                Err(RecvTimeoutError::Timeout) if self.quiet_for() < PATIENCE => {}
                Err(_) => {
                    self.end();
                    return false;
                }
            }
        }
    }

    /// Runs `command`; none when the connection broke before it answered.
    fn run(&self, command: &str, input: &[u8]) -> Option<Output> {
        let _place = {
            let mut running = lock(&self.running);
            while *running >= AT_ONCE {
                running = self
                    .finished
                    .wait(running)
                    .unwrap_or_else(|e| e.into_inner());
            }
            *running += 1;
            Place(self)
        };
        let (tx, rx) = channel();
        self.send(Waiting::Command(tx), |id| {
            let lines = command.split('\n').count();
            let mut m = format!("run {id} {lines} {}\n{command}\n", input.len()).into_bytes();
            m.extend_from_slice(input);
            m
        })?;
        rx.recv().ok()
    }

    /// Hands out the answers until the connection ends.
    fn listen(&self, mut from: impl BufRead) -> std::io::Result<()> {
        let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
        loop {
            let mut line = String::new();
            if from.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let mut words = line.split_whitespace();
            let what = words.next().ok_or_else(bad)?;
            let numbers: Vec<u64> = words.filter_map(|w| w.parse().ok()).collect();
            let mut read = |size: u64| -> std::io::Result<Vec<u8>> {
                let mut bytes = Vec::new();
                (&mut from).take(size).read_to_end(&mut bytes)?;
                if bytes.len() as u64 == size {
                    Ok(bytes)
                } else {
                    Err(std::io::ErrorKind::UnexpectedEof.into())
                }
            };
            let answered = |id: u64| lock(&self.waiting).as_mut()?.remove(&id);
            match (what, numbers.as_slice()) {
                ("done", &[id, status, out, err]) => {
                    let output = Output {
                        ok: status == 0,
                        stdout: read(out)?,
                        stderr: read(err)?,
                    };
                    if let Some(Waiting::Command(tx)) = answered(id) {
                        let _ = tx.send(output);
                    }
                }
                ("pong", &[id]) => {
                    if let Some(Waiting::Pong(tx)) = answered(id) {
                        let _ = tx.send(());
                    }
                }
                ("news", &[id, size]) => {
                    let news = read(size)?;
                    if let Some(Waiting::News(tx)) =
                        lock(&self.waiting).as_ref().and_then(|w| w.get(&id))
                    {
                        let _ = tx.send(news);
                    }
                }
                _ => return Err(bad()),
            }
        }
    }
}

/// Why there is no connection.
#[derive(Clone)]
struct Failed {
    text: String,
    /// Nothing changes by trying again: the login or the server's key was
    /// refused.
    refused: bool,
}

enum Made {
    Up(Arc<Connection>),
    /// The script does not run there.
    No,
    Failed(Failed),
}

/// The connection to one server.
#[derive(Default)]
struct Slot {
    up: Option<Arc<Connection>>,
    /// The script does not run there.
    no: bool,
    failed: Option<(Instant, Failed)>,
}

fn slot(server: &Server) -> Arc<Mutex<Slot>> {
    static SLOTS: OnceLock<Mutex<HashMap<Server, Arc<Mutex<Slot>>>>> = OnceLock::new();
    lock(SLOTS.get_or_init(Default::default))
        .entry(server.clone())
        .or_default()
        .clone()
}

/// Tries the script on `server` again (it changed: other shell, other user).
pub(super) fn forget(server: &Server) {
    if let Some(server) = server.transport() {
        lock(&slot(server)).no = false;
    }
}

/// The connection to `server`, made when there is none.
fn connection(server: &Server) -> Made {
    let asked = Instant::now();
    let slot = slot(server);
    let mut slot = if crate::ssh_key::on_window() {
        // the window cannot wait for a connection that is being made: it
        // may have to ask about the server's key
        match slot.try_lock() {
            Ok(s) if s.up.as_ref().is_some_and(|c| c.quiet_for() < QUIET) => s,
            Ok(_) | Err(TryLockError::WouldBlock) => return Made::No,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
        }
    } else {
        lock(&slot)
    };
    if slot.no {
        return Made::No;
    }
    if let Some(c) = slot.up.take() {
        if c.responds() {
            slot.up = Some(c.clone());
            return Made::Up(c);
        }
    }
    // others waited for the same attempt
    if let Some((at, failed)) = &slot.failed {
        if *at > asked {
            return Made::Failed(failed.clone());
        }
    }
    let made = connect(server);
    slot.failed = None;
    match &made {
        Made::Up(c) => slot.up = Some(c.clone()),
        Made::No => slot.no = true,
        Made::Failed(f) => slot.failed = Some((Instant::now(), f.clone())),
    }
    made
}

fn connect(server: &Server) -> Made {
    let script = format!("exec /bin/sh -c {}", super::quote(HELPER));
    // the first value of an option counts: a dead connection is noticed
    // sooner than by the commands that have one each
    let mut args = vec!["-o".to_string(), "ServerAliveInterval=10".to_string()];
    args.extend(super::ssh_args(server, false, [script]));
    let mut cmd = std::process::Command::new(super::ssh_program());
    cmd.args(args)
        .envs(super::askpass_env(server))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    super::no_window(&mut cmd);
    let failed = |text: String| {
        let (explained, auth) = super::explain(&text, "The SSH connection failed.");
        let refused = auth || text.contains("Host key verification failed");
        // as a connection for one command says it
        let text = if refused && !auth {
            explained
        } else {
            super::said(&text)
        };
        Made::Failed(Failed {
            text: if text.is_empty() {
                "The SSH connection failed.".into()
            } else {
                text
            },
            refused,
        })
    };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(super::cannot_start(&e)),
    };
    let (Some(stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Made::No;
    };
    let said = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut stderr).take(64 * 1024).read_to_end(&mut text);
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        String::from_utf8_lossy(&text).into_owned()
    });
    let mut stdout = BufReader::new(stdout);
    if !ready(&mut stdout) {
        drop(stdin);
        // 255: ssh itself failed; all else is the shell there
        return match child.wait().ok().and_then(|s| s.code()) {
            Some(255) | None => failed(said.join().unwrap_or_default()),
            Some(_) => Made::No,
        };
    }
    listen(child, stdin, stdout, &server.to_string()).map_or(Made::No, Made::Up)
}

/// Waits for the script's word that it runs; false when it does not.
fn ready(from: &mut impl BufRead) -> bool {
    loop {
        let mut line = Vec::new();
        match from.read_until(b'\n', &mut line) {
            Ok(n) if n > 0 => {}
            _ => return false,
        }
        if let Some(rest) = String::from_utf8_lossy(&line).trim().strip_prefix(HELLO) {
            return rest == "ready";
        }
    }
}

/// The connection of a script that is ready, listened to on a thread.
fn listen(
    child: Child,
    stdin: ChildStdin,
    stdout: impl BufRead + Send + 'static,
    name: &str,
) -> Option<Arc<Connection>> {
    let c = Arc::new(Connection {
        stdin: Mutex::new(Some(stdin)),
        child: Mutex::new(child),
        waiting: Mutex::new(Some(HashMap::new())),
        next: AtomicU64::new(1),
        started: Instant::now(),
        heard: AtomicU64::new(0),
        running: Mutex::new(0),
        finished: Condvar::new(),
    });
    let listening = c.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("ssh {name}"))
        .spawn(move || {
            let from = BufReader::new(Heard(stdout, listening.clone()));
            let _ = listening.listen(from);
            listening.end();
        });
    if spawned.is_err() {
        c.end();
        return None;
    }
    Some(c)
}

/// Runs shell command `command` on `server` over the shared connection.
/// None: there is none, and the command needs its own. `reads`: it changes
/// nothing, and is run again when the connection broke meanwhile.
pub(super) fn run(
    server: &Server,
    command: &str,
    input: &[u8],
    reads: bool,
) -> Option<Result<Output, String>> {
    for _ in 0..2 {
        let c = match connection(server) {
            Made::Up(c) => c,
            Made::No => return None,
            Made::Failed(f) => return Some(Err(f.text)),
        };
        if let Some(output) = c.run(command, input) {
            return Some(Ok(output));
        }
        if !reads {
            break;
        }
    }
    Some(Err(format!(
        "The connection to {server} was lost before the answer came{}.",
        if reads {
            ""
        } else {
            ". What was asked may have been done"
        }
    )))
}

// ----- changed files -------------------------------------------------------------

/// What [`watch`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// A file was written (true: perhaps a new one), by its path there.
    File(String, bool),
    /// Something was made, renamed or deleted in this folder.
    Folder(String),
    /// Anything may have changed: too much did, or the connection was
    /// away.
    Everything,
}

/// The news of a report.
fn read_news(bytes: &[u8]) -> Vec<News> {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<(&str, &str)> = text
        .lines()
        .filter_map(|l| l.split_at_checked(1))
        .filter(|(_, path)| path.starts_with('/'))
        .collect();
    if lines.len() >= MOST_NEWS {
        return vec![News::Everything];
    }
    let folders: std::collections::HashSet<&str> = lines
        .iter()
        .filter(|(kind, _)| *kind == "d")
        .map(|(_, path)| *path)
        .collect();
    lines
        .iter()
        .map(|(kind, path)| {
            if *kind == "d" {
                return News::Folder(path.to_string());
            }
            let parent = path.rsplit_once('/').map_or("/", |(p, _)| p);
            let parent = if parent.is_empty() { "/" } else { parent };
            News::File(path.to_string(), folders.contains(parent))
        })
        .collect()
}

/// Looks for changes in folders of a server until it is dropped.
pub struct Watch {
    stop: Arc<AtomicBool>,
    live: Arc<AtomicBool>,
}

impl Watch {
    /// Whether changes are being looked for right now; not while the
    /// connection is away.
    pub fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Tells `tell` what changes in `folders` of `server` and under them, a few
/// seconds later. What is in `node_modules` and in git's store of objects
/// is left out, and so are other disks mounted there. A connection that
/// breaks is made again, less often the longer the server stays away.
pub fn watch(
    server: &Server,
    folders: Vec<String>,
    tell: impl Fn(Vec<News>) + Send + 'static,
) -> Watch {
    let watch = Watch {
        stop: Arc::default(),
        live: Arc::default(),
    };
    let (stop, live) = (watch.stop.clone(), watch.live.clone());
    // a name with a line break cannot be told to the script
    let folders: Vec<String> = folders.into_iter().filter(|f| !f.contains('\n')).collect();
    // a container's files are not where its server's commands run
    if server.kind != super::Kind::Ssh || folders.is_empty() {
        return watch;
    }
    let server = server.clone();
    let _ = std::thread::Builder::new()
        .name(format!("changes on {server}"))
        .spawn(move || {
            const SECOND: Duration = Duration::from_secs(1);
            let stopped = || stop.load(Ordering::Acquire);
            let mut pause = SECOND;
            let mut first = true;
            while !stopped() {
                let c = match connection(&server) {
                    Made::Up(c) => c,
                    Made::No => return,
                    Made::Failed(f) => {
                        let until = Instant::now() + pause;
                        pause = (pause * 2).min(SECOND * 60);
                        // a login that was refused is not tried on and on:
                        // servers lock such users out
                        while !stopped() && (f.refused || Instant::now() < until) {
                            std::thread::sleep(SECOND);
                            if up(&server) {
                                break;
                            }
                        }
                        continue;
                    }
                };
                let (tx, rx) = channel();
                let begin = |id| {
                    let list = folders.join("\n");
                    format!("watch {id} {}\n{list}\n", folders.len()).into_bytes()
                };
                let Some(id) = c.send(Waiting::News(tx), begin) else {
                    continue;
                };
                live.store(true, Ordering::Release);
                if !std::mem::take(&mut first) {
                    tell(vec![News::Everything]);
                }
                let since = Instant::now();
                while !stopped() {
                    match rx.recv_timeout(SECOND) {
                        Ok(news) => tell(read_news(&news)),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                live.store(false, Ordering::Release);
                if stopped() {
                    if let Some(w) = lock(&c.waiting).as_mut() {
                        w.remove(&id);
                    }
                    let _ = c.write(format!("unwatch {id}\n").as_bytes());
                } else if since.elapsed() > SECOND * 60 {
                    pause = SECOND;
                } else {
                    // it broke soon after it was made
                    std::thread::sleep(pause);
                    pause = (pause * 2).min(SECOND * 60);
                }
            }
        });
    watch
}

/// Whether there is a connection to `server`.
fn up(server: &Server) -> bool {
    let slot = slot(server);
    let up = slot.try_lock();
    up.is_ok_and(|s| s.up.as_ref().is_some_and(|c| c.alive()))
}

#[cfg(test)]
mod tests;
