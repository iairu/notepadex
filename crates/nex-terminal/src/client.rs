//! NotepadEX's side of a terminal that outlives it.

use crate::host::{lock, record, Order, Record, PORT};
use crate::{wire, Info, Size, Spec};
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// How long a host may take to start. (A virus scanner may read it first.)
const PATIENCE: Duration = Duration::from_secs(8);
/// It listens, so it answers at once.
const CONNECT: Duration = Duration::from_millis(500);

/// The program that becomes the host.
#[derive(Debug, Clone)]
pub struct Starter {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Why there is no terminal.
#[derive(Debug)]
pub enum Error {
    /// The host did not start. The program may still run without one.
    Host(String),
    /// The program did not.
    Program(String),
}

/// What comes from the host, in this order: what was written before, `Now`,
/// and what is written then.
#[derive(Debug)]
pub enum Event {
    Past(Vec<u8>),
    PastSize(Size),
    Now,
    Output(Vec<u8>),
    Exit(i32),
    Refused(nex_fence::Connection),
}

/// A terminal whose program goes on without NotepadEX. Dropped, it is left
/// to itself ([`Kept::alone`]).
pub struct Kept {
    pub id: String,
    pub info: Info,
    keys: Keys,
    /// The host has heard everything, or is gone.
    over: mpsc::Receiver<()>,
}

/// Said to the thread that writes: nothing more comes.
const HANG_UP: u8 = 0;

/// Where the hosts' files are, how long a program goes on alone, and the
/// session it belongs to.
#[derive(Debug, Clone)]
pub struct Place {
    pub dir: PathBuf,
    pub session: String,
    pub alone: Duration,
}

fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Starts a host and the program in it. `before` is drawn first.
pub fn start(
    starter: &Starter,
    place: &Place,
    spec: &Spec,
    before: &[u8],
) -> Result<(Kept, Events), Error> {
    let host = |e: std::io::Error| Error::Host(e.to_string());
    std::fs::create_dir_all(&place.dir).map_err(host)?;
    let id = wire::hex(&wire::random().map_err(host)?[..16]);
    let secret = wire::hex(&wire::random().map_err(host)?);
    let order = Order {
        spec: spec.clone(),
        before: before.to_vec(),
        dir: std::path::absolute(&place.dir).map_err(host)?,
        id: id.clone(),
        secret: secret.clone(),
        session: place.session.clone(),
        alone: place.alone.as_secs(),
        fence: nex_fence::setup(),
    };
    // (fails for paths that are no text)
    let order = serde_json::to_vec(&order).map_err(|e| Error::Host(e.to_string()))?;
    let mut command = Command::new(&starter.program);
    command
        .args(&starter.args)
        // it holds up no folder that is to be removed
        .current_dir(&place.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    apart(&mut command);
    let mut child = command.spawn().map_err(host)?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let (tell, port) = mpsc::channel();
    std::thread::spawn(move || {
        if let Some(mut to) = stdin {
            let _ = to.write_all(&order);
        }
        let lines = stdout.into_iter().flat_map(|o| BufReader::new(o).lines());
        let port = lines
            .map_while(Result::ok)
            .find_map(|l| l.strip_prefix(PORT)?.trim().parse::<u16>().ok());
        let _ = tell.send(port);
    });
    let Ok(Some(port)) = port.recv_timeout(PATIENCE) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Error::Host("the terminal's process did not answer".into()));
    };
    // (it ends before NotepadEX or after it)
    std::thread::spawn(move || child.wait());
    connect(id, port, &secret)
}

/// The host has nothing of this process: not its terminal, its files or its
/// job.
fn apart(command: &mut Command) {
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

fn find(dir: &Path, id: &str) -> Option<Record> {
    if !is_id(id) || !is_running(dir, id) {
        return None;
    }
    serde_json::from_slice(&std::fs::read(record(dir, id)).ok()?).ok()
}

/// Whether the host `id` runs.
pub fn is_running(dir: &Path, id: &str) -> bool {
    if !is_id(id) {
        return false;
    }
    let lock = std::fs::File::options().write(true).open(lock(dir, id));
    lock.is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Connects to the host `id` that an earlier NotepadEX started.
pub fn attach(dir: &Path, id: &str) -> Option<(Kept, Events)> {
    let r = find(dir, id)?;
    connect(id.to_string(), r.port, &r.secret).ok()
}

/// Ends the terminals of `session` that are not among `known`: nothing leads
/// to them any more. Removes what hosts that are gone left.
pub fn tidy(dir: &Path, session: &str, known: &[&str]) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name();
        let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        if !is_id(id) {
            continue;
        }
        if !is_running(dir, id) {
            let _ = std::fs::remove_file(f.path());
            let _ = std::fs::remove_file(lock(dir, id));
        } else if !known.contains(&id) && find(dir, id).is_some_and(|r| r.session == session) {
            if let Some((k, events)) = attach(dir, id) {
                k.end();
                k.hang_up();
                std::thread::spawn(move || events.count());
            }
        }
    }
}

fn connect(id: String, port: u16, secret: &str) -> Result<(Kept, Events), Error> {
    let host = |e: std::io::Error| Error::Host(e.to_string());
    let at = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&at, CONNECT).map_err(host)?;
    wire::greet(&mut stream, secret).map_err(host)?;
    stream.set_read_timeout(Some(PATIENCE)).map_err(host)?;
    let info = match wire::receive(&mut stream).map_err(host)? {
        (wire::INFO, b) => serde_json::from_slice(&b).map_err(|e| Error::Host(e.to_string()))?,
        (wire::FAILED, b) => return Err(Error::Program(String::from_utf8_lossy(&b).into_owned())),
        _ => {
            return Err(Error::Host(
                "the terminal's process said something else".into(),
            ))
        }
    };
    stream.set_read_timeout(None).map_err(host)?;
    let mut own = stream.try_clone().map_err(host)?;
    let (to, parts) = mpsc::channel::<(u8, Vec<u8>)>();
    let waiting = Arc::new(AtomicUsize::new(0));
    let left = waiting.clone();
    std::thread::spawn(move || {
        for (kind, bytes) in parts {
            if kind == HANG_UP {
                break;
            }
            let _ = wire::send(&mut own, kind, &bytes);
            left.fetch_sub(bytes.len(), Ordering::Relaxed);
        }
        // (The other way stays open: what was said could get lost when
        // there is still something to read.)
        let _ = own.shutdown(Shutdown::Write);
    });
    let (tell, over) = mpsc::channel();
    let kept = Kept {
        id,
        info,
        keys: Keys {
            to,
            waiting,
            closed: Arc::default(),
        },
        over,
    };
    Ok((kept, Events(stream, tell)))
}

/// What the host says, until it is gone. Reading waits, so it is for a
/// thread of its own.
pub struct Events(TcpStream, #[allow(dead_code)] mpsc::Sender<()>);

impl Iterator for Events {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        loop {
            let (kind, bytes) = wire::receive(&mut self.0).ok()?;
            return Some(match kind {
                wire::PAST => Event::Past(bytes),
                wire::PAST_SIZE => match serde_json::from_slice(&bytes) {
                    Ok(size) => Event::PastSize(size),
                    Err(_) => continue,
                },
                wire::NOW => Event::Now,
                wire::OUTPUT => Event::Output(bytes),
                wire::EXIT => match <[u8; 4]>::try_from(&bytes[..]) {
                    Ok(b) => Event::Exit(i32::from_le_bytes(b)),
                    Err(_) => continue,
                },
                wire::REFUSED => match serde_json::from_slice(&bytes) {
                    Ok(c) => Event::Refused(c),
                    Err(_) => continue,
                },
                // (from a newer host)
                _ => continue,
            });
        }
    }
}

/// Says something to the host from another thread.
#[derive(Clone)]
pub struct Keys {
    to: mpsc::Sender<(u8, Vec<u8>)>,
    closed: Arc<AtomicBool>,
    waiting: Arc<AtomicUsize>,
}

impl Keys {
    fn say(&self, kind: u8, bytes: Vec<u8>) {
        self.waiting.fetch_add(bytes.len(), Ordering::Relaxed);
        let _ = self.to.send((kind, bytes));
    }

    pub fn typed(&self, bytes: &[u8]) {
        self.say(wire::TYPED, bytes.to_vec());
    }

    /// Whether the host still hears it.
    pub fn is_open(&self) -> bool {
        !self.closed.load(Ordering::Relaxed)
    }

    /// The bytes that were not sent yet.
    pub fn waiting(&self) -> usize {
        self.waiting.load(Ordering::Relaxed)
    }

    /// The sites the program may connect to from now on, `None` for any.
    pub fn sites(&self, sites: &Option<Vec<String>>) {
        self.say(wire::SITES, serde_json::to_vec(sites).unwrap_or_default());
    }
}

impl Kept {
    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    pub fn resize(&self, size: Size) {
        let size = serde_json::to_vec(&size).unwrap_or_default();
        self.keys.say(wire::SIZE, size);
    }

    /// How long the program goes on once this NotepadEX is gone.
    pub fn alone(&self, time: Duration) {
        let time = time.as_secs().to_le_bytes();
        self.keys.say(wire::ALONE, time.to_vec());
    }

    /// Ends the program.
    pub fn end(&self) {
        self.keys.say(wire::END, Vec::new());
    }

    /// Leaves the program to itself.
    pub fn hang_up(&self) {
        self.keys.closed.store(true, Ordering::Relaxed);
        self.keys.say(HANG_UP, Vec::new());
    }

    /// Waits until the host has heard everything that was said up to
    /// [`Kept::hang_up`], or for this long. Its events have to be read
    /// meanwhile.
    pub fn wait(&self, time: Duration) {
        let _ = self.over.recv_timeout(time);
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.hang_up();
    }
}
