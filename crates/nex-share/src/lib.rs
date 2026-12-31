//! One process for all windows of NotepadEX. Every window is a process of
//! its own, so what they would each run or keep in memory for the same
//! project is in another one, which they share: language servers, the search
//! index, the watching of folders.
//!
//! This crate starts that process, finds it and connects to it; what it does
//! is up to the services it is given ([`run_if_asked`]).
//!
//! * The first window that needs it starts it. The others find it by a file
//!   in the settings folder with its port and a secret that only the user
//!   can read ([`meet`]). A NotepadEX of another version has one of its own.
//! * It ends when nobody has been connected for a moment ([`LINGER`]), so it
//!   never outlives the windows for long.
//! * It may crash. Whoever is connected sees the connection end, and either
//!   connects again, which starts another one, or does the work itself:
//!   nobody depends on it. After a few crashes in a row nobody tries any
//!   more for a while ([`Error::Unavailable`]).

mod host;
pub mod meet;

pub use host::{run_if_asked, serve, Service};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The argument that makes a program this process.
pub const ARGUMENT: &str = "--shared-host";
/// How long the process stays when nobody is connected any more.
pub const LINGER: Duration = Duration::from_millis(700);
/// How long it may take to start. (A virus scanner may read it first.)
const PATIENCE: Duration = Duration::from_secs(8);
/// It listens, so it answers at once.
const CONNECT: Duration = Duration::from_millis(500);
/// After this many crashes or failed starts within [`LATELY`]...
const TOO_MANY: usize = 3;
const LATELY: Duration = Duration::from_secs(300);
/// The longest greeting and answer to it.
const LONGEST: usize = 64 << 20;

/// The program that becomes the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Starter {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Where the process is found, and how it is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub dir: PathBuf,
    /// Tells versions of NotepadEX apart: each has a process of its own.
    pub version: String,
    pub starter: Starter,
}

#[derive(Debug)]
pub enum Error {
    /// There is no such process here: the work is to be done without it.
    Unavailable,
    /// The service said no, and why.
    Refused(String),
}

/// The file by which the process is found.
#[derive(Serialize, Deserialize)]
struct Record {
    port: u16,
    secret: String,
}

fn record(dir: &Path, version: &str) -> PathBuf {
    dir.join(format!("{version}.json"))
}

/// Locked as long as the process runs.
fn lock_file(dir: &Path, version: &str) -> PathBuf {
    dir.join(format!("{version}.lock"))
}

struct State {
    place: Option<Place>,
    /// When it crashed or did not start.
    failures: Vec<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State {
    place: None,
    failures: Vec::new(),
});
/// One thread at a time starts the process.
static STARTING: Mutex<()> = Mutex::new(());

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// From now on the process is used; `None`: not any more. (What is connected
/// stays so.)
pub fn configure(place: Option<Place>) {
    state().place = place;
}

/// Whether [`connect`] would try.
pub fn is_available() -> bool {
    let mut s = state();
    s.failures.retain(|t| t.elapsed() < LATELY);
    s.place.is_some() && s.failures.len() < TOO_MANY
}

/// A connection ended that should not have: the process crashed.
pub fn failed() {
    let mut s = state();
    // (all connections of this window end at once: that is one crash)
    if (s.failures.last()).is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
        s.failures.push(Instant::now());
    }
}

/// Connects to `service`, which gets `hello`. Starts the process if there is
/// none, so this may take seconds: never on the thread of the window.
pub fn connect(service: &str, hello: &impl Serialize) -> Result<TcpStream, Error> {
    if !is_available() {
        return Err(Error::Unavailable);
    }
    let place = state().place.clone().ok_or(Error::Unavailable)?;
    // (a path that is no text cannot be told)
    let hello = serde_json::to_value(hello).map_err(|_| Error::Unavailable)?;
    let greeting = serde_json::json!({ "service": service, "hello": hello });
    // (it may be about to end when it is reached: the next one is started)
    for _ in 0..3 {
        let Ok(mut stream) = reach(&place) else { break };
        let answer = put(&mut stream, &greeting)
            // (a language server may take a moment to start)
            .and_then(|_| stream.set_read_timeout(Some(PATIENCE)))
            .and_then(|_| get(&mut stream))
            .and_then(|a| stream.set_read_timeout(None).map(|_| a));
        match answer {
            Ok(Value::Null) => return Ok(stream),
            Ok(why) => return Err(Error::Refused(why.as_str().unwrap_or("refused").into())),
            Err(_) => {}
        }
    }
    failed();
    Err(Error::Unavailable)
}

fn reach(place: &Place) -> io::Result<TcpStream> {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let end = Instant::now() + PATIENCE;
    let mut last = io::Error::from(io::ErrorKind::TimedOut);
    while Instant::now() < end {
        if runs(&place.dir, &place.version) {
            match find(place) {
                Ok(s) => return Ok(s),
                // it is only just starting, or about to end
                Err(e) => last = e,
            }
            std::thread::sleep(Duration::from_millis(15));
        } else {
            start(place)?;
        }
    }
    Err(last)
}

fn runs(dir: &Path, version: &str) -> bool {
    let lock = File::options().write(true).open(lock_file(dir, version));
    lock.is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

fn find(place: &Place) -> io::Result<TcpStream> {
    let r: Record = serde_json::from_slice(&std::fs::read(record(&place.dir, &place.version))?)?;
    let at = SocketAddr::from(([127, 0, 0, 1], r.port));
    let mut s = TcpStream::connect_timeout(&at, CONNECT)?;
    meet::greet(&mut s, GREETING, &r.secret)?;
    Ok(s)
}

const GREETING: &[u8; 8] = b"nexshar1";

/// Starts the process and waits until it listens, or ends because another
/// window was faster.
fn start(place: &Place) -> io::Result<()> {
    std::fs::create_dir_all(&place.dir)?;
    let dir = std::path::absolute(&place.dir)?;
    let mut command = Command::new(&place.starter.program);
    command
        .args(&place.starter.args)
        // it holds up no folder that is to be removed
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    apart(&mut command);
    let mut child = command.spawn()?;
    let order = serde_json::to_vec(&host::Order {
        dir,
        version: place.version.clone(),
    })?;
    if let Some(mut to) = child.stdin.take() {
        to.write_all(&order)?;
    }
    let out = child.stdout.take();
    let (tell, ready) = mpsc::channel();
    std::thread::spawn(move || {
        let mut lines = out.into_iter().flat_map(|o| BufReader::new(o).lines());
        let _ = tell.send(lines.any(|l| l.is_ok_and(|l| l == host::READY)));
        // (it ends before this window or after it)
        let _ = child.wait();
    });
    // (false: it ended, perhaps as there is one already)
    match ready.recv_timeout(PATIENCE) {
        Ok(true) => Ok(()),
        Ok(false) if runs(&place.dir, &place.version) => Ok(()),
        _ => Err(io::Error::other("the shared process did not start")),
    }
}

/// Waits until no process of any version runs in `dir`, or for this long:
/// before its program is replaced. False when one still does.
pub fn wait_until_gone(dir: &Path, time: Duration) -> bool {
    let end = Instant::now() + time;
    loop {
        let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
        let any = files.map(|f| f.path()).any(|p| {
            p.extension().is_some_and(|e| e == "lock")
                && p.file_stem()
                    .is_some_and(|v| runs(dir, &v.to_string_lossy()))
        });
        if !any || Instant::now() >= end {
            return !any;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The process has nothing of this one: not its terminal, its files or its
/// job.
pub fn apart(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: between fork and exec only plain system calls are made.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                // what others left open for programs that are started
                let most = libc::sysconf(libc::_SC_OPEN_MAX).clamp(256, 1 << 16) as i32;
                for fd in 3..most {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags >= 0 {
                        libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                    }
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
}

/// Sends a value: its length and its JSON.
pub fn put(to: &mut impl Write, v: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(v)?;
    put_bytes(to, &body)
}

/// Reads what [`put`] sent.
pub fn get(from: &mut impl Read) -> io::Result<Value> {
    Ok(serde_json::from_slice(&get_bytes(from)?)?)
}

/// Sends bytes, their length first.
pub fn put_bytes(to: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::InvalidData)?;
    let mut all = Vec::with_capacity(bytes.len() + 4);
    all.extend(len.to_le_bytes());
    all.extend(bytes);
    to.write_all(&all)?;
    to.flush()
}

pub fn get_bytes(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    from.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; len];
    from.read_exact(&mut body)?;
    Ok(body)
}
