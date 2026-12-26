//! The process that holds a terminal and outlives NotepadEX.
//!
//! It is told what to run on its standard input and answers with its port.
//! The program starts once NotepadEX has connected: what it asks the
//! terminal at its start is answered then.

use crate::past::{Past, Piece};
use crate::{pty, wire, Info, Size, Spec};
use portable_pty::{ChildKiller, MasterPty};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long it waits for the NotepadEX that started it.
const FIRST: Duration = Duration::from_secs(20);
/// What an answer on the standard output starts with.
pub(crate) const PORT: &str = "nex-terminal-port ";

/// What a host is started with.
#[derive(Serialize, Deserialize)]
pub(crate) struct Order {
    pub spec: Spec,
    /// Drawn before what the program writes.
    pub before: Vec<u8>,
    /// Where its file goes, and its name.
    pub dir: PathBuf,
    pub id: String,
    pub secret: String,
    /// The session of the window it is in.
    pub session: String,
    /// Seconds ([`wire::ALONE`]).
    pub alone: u64,
    pub fence: Option<nex_fence::Setup>,
}

/// The file by which it is found.
#[derive(Serialize, Deserialize)]
pub(crate) struct Record {
    pub port: u16,
    pub secret: String,
    pub session: String,
}

pub(crate) fn record(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// Locked as long as the host runs.
pub(crate) fn lock(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.lock"))
}

fn private() -> std::fs::OpenOptions {
    let mut o = File::options();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

/// Runs as the host when this process was started as one; the exit code.
pub fn run_if_asked() -> Option<i32> {
    if std::env::args_os().nth(1)? != crate::ARGUMENT {
        return None;
    }
    Some(serve())
}

/// Reads the order from the standard input and runs until the terminal is
/// over.
pub fn serve() -> i32 {
    let mut text = String::new();
    let order = std::io::stdin()
        .read_to_string(&mut text)
        .ok()
        .and_then(|_| serde_json::from_str::<Order>(&text).ok());
    let Some(order) = order else { return 2 };
    match Host::run(order) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("The terminal could not start: {e}");
            1
        }
    }
}

struct State {
    past: Past,
    client: Option<TcpStream>,
    /// Counts those who connected: only the last one counts.
    turn: u64,
    alone: Duration,
    /// When it ends, while nobody is connected.
    until: Option<Instant>,
    end: bool,
    /// The program, once it runs.
    program: Option<Program>,
    exit: Option<i32>,
}

struct Program {
    info: Info,
    master: Box<dyn MasterPty + Send>,
    typed: mpsc::Sender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

struct Host {
    spec: Spec,
    secret: String,
    state: Mutex<State>,
    changed: Condvar,
    /// Whoever is connected, to cut off when another comes and that one
    /// does not read.
    connected: Mutex<Option<TcpStream>>,
}

impl State {
    /// Tells who is connected.
    fn tell(&mut self, kind: u8, bytes: &[u8]) {
        if let Some(c) = &mut self.client {
            if wire::send(c, kind, bytes).is_err() {
                // (its thread notices)
                let _ = c.shutdown(Shutdown::Both);
                self.client = None;
            }
        }
    }
}

fn json(v: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(v).unwrap_or_default()
}

impl Host {
    fn run(order: Order) -> Result<(), String> {
        let text = |e: std::io::Error| e.to_string();
        if let Some(setup) = order.fence {
            nex_fence::configure(setup);
        }
        let held = private().open(lock(&order.dir, &order.id)).map_err(text)?;
        held.try_lock().map_err(|e| e.to_string())?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(text)?;
        let port = listener.local_addr().map_err(text)?.port();
        let file = record(&order.dir, &order.id);
        let part = file.with_extension("part");
        let found = Record {
            port,
            secret: order.secret.clone(),
            session: order.session,
        };
        (private().open(&part))
            .and_then(|mut f| f.write_all(&json(&found)))
            .and_then(|_| std::fs::rename(&part, &file))
            .map_err(text)?;
        let mut past = Past::new(order.spec.size);
        past.wrote(&order.before);
        let host = Arc::new(Host {
            spec: order.spec,
            secret: order.secret,
            state: Mutex::new(State {
                past,
                client: None,
                turn: 0,
                alone: Duration::from_secs(order.alone),
                until: Some(Instant::now() + FIRST),
                end: false,
                program: None,
                exit: None,
            }),
            changed: Condvar::new(),
            connected: Mutex::new(None),
        });
        let own = host.clone();
        nex_fence::on_refusal(move || {
            let mut s = own.state();
            for c in nex_fence::refusals() {
                s.tell(wire::REFUSED, &json(&c));
            }
        });
        let own = host.clone();
        std::thread::spawn(move || loop {
            match listener.accept() {
                Ok((s, _)) => {
                    let own = own.clone();
                    // (out of threads: this connection is dropped)
                    let _ = std::thread::Builder::new().spawn(move || own.meet(s));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        });
        {
            // (println! ends the program when nobody reads; on a line of its
            // own, whatever was written before)
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "\n{PORT}{port}").and_then(|_| out.flush());
        }
        host.wait();
        let _ = std::fs::remove_file(&file);
        host.finish();
        drop(held);
        let _ = std::fs::remove_file(lock(&order.dir, &order.id));
        Ok(())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Until it is told to end, or nobody came back in time.
    fn wait(&self) {
        let mut s = self.state();
        while !s.end {
            let left = s.until.map(|t| t.saturating_duration_since(Instant::now()));
            s = match left {
                Some(Duration::ZERO) => return,
                Some(t) => {
                    let r = self.changed.wait_timeout(s, t);
                    r.unwrap_or_else(|e| e.into_inner()).0
                }
                None => self.changed.wait(s).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    /// Ends the program: it is asked first.
    fn finish(&self) {
        let program = self.state().program.take();
        let Some(mut p) = program else { return };
        if self.state().exit.is_none() {
            let _ = p.killer.kill();
            let asked = Instant::now();
            while self.state().exit.is_none() && asked.elapsed() < Duration::from_millis(400) {
                std::thread::sleep(Duration::from_millis(20));
            }
            #[cfg(unix)]
            if let (None, Some(pid)) = (self.state().exit, p.info.pid) {
                // SAFETY: a plain call. The process was not waited for, so
                // the number is still its own.
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
        }
        // What else runs in the terminal is told that it is gone. (On
        // Windows this waits until the last of the output was read.)
        let (done, closed) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            drop(p);
            drop(done);
        });
        let _ = closed.recv_timeout(Duration::from_secs(2));
    }

    /// Somebody connects.
    fn meet(self: Arc<Self>, mut stream: TcpStream) {
        if wire::answer(&mut stream, &self.secret).is_err() {
            return;
        }
        let (Ok(own), Ok(cut)) = (stream.try_clone(), stream.try_clone()) else {
            return;
        };
        {
            let mut c = self.connected.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(before) = c.replace(cut) {
                let _ = before.shutdown(Shutdown::Both);
            }
        }
        let turn = {
            let mut s = self.state();
            if s.end {
                return;
            }
            s.client = Some(own);
            s.turn += 1;
            s.until = None;
            let new = s.program.is_none();
            if new {
                if let Err(e) = self.start(&mut s) {
                    s.tell(wire::FAILED, e.as_bytes());
                    s.end = true;
                    self.changed.notify_all();
                    return;
                }
            }
            let info = s.program.as_ref().map(|p| json(&p.info));
            s.tell(wire::INFO, &info.unwrap_or_default());
            self.tell_past(&mut s);
            self.changed.notify_all();
            s.turn
        };
        while let Ok((kind, bytes)) = wire::receive(&mut stream) {
            self.told(turn, kind, bytes);
        }
        let mut s = self.state();
        if s.turn == turn {
            // (closed, so that who hung up knows that all was heard)
            *self.connected.lock().unwrap_or_else(|e| e.into_inner()) = None;
            s.client = None;
            s.until = Some(Instant::now() + s.alone);
            self.changed.notify_all();
        }
    }

    fn tell_past(&self, s: &mut State) {
        let Some(mut c) = s.client.take() else { return };
        let (size, older, pieces) = s.past.all();
        let mut r = wire::send(&mut c, wire::PAST_SIZE, &json(&size))
            .and_then(|_| wire::send(&mut c, wire::PAST, older));
        for p in pieces {
            r = r.and_then(|_| match p {
                Piece::Bytes { bytes, .. } => wire::send(&mut c, wire::PAST, bytes),
                Piece::Size(size) => wire::send(&mut c, wire::PAST_SIZE, &json(size)),
            });
        }
        if r.and_then(|_| wire::send(&mut c, wire::NOW, &[])).is_ok() {
            s.client = Some(c);
        }
        if let Some(code) = s.exit {
            s.tell(wire::EXIT, &code.to_le_bytes());
        }
    }

    fn told(&self, turn: u64, kind: u8, bytes: Vec<u8>) {
        let mut s = self.state();
        if s.turn != turn {
            return;
        }
        match kind {
            wire::TYPED => {
                if let Some(p) = &s.program {
                    let _ = p.typed.send(bytes);
                }
            }
            wire::SIZE => {
                if let Ok(size) = serde_json::from_slice::<Size>(&bytes) {
                    if let Some(p) = &s.program {
                        let _ = p.master.resize(size.into());
                    }
                    s.past.resized(size);
                }
            }
            wire::SITES => {
                let id = s.program.as_ref().and_then(|p| p.info.sites.clone());
                if let (Some(id), Ok(sites)) = (id, serde_json::from_slice(&bytes)) {
                    nex_fence::set_code_sites(&id, sites);
                }
            }
            wire::ALONE => {
                if let Ok(b) = <[u8; 8]>::try_from(&bytes[..]) {
                    s.alone = Duration::from_secs(u64::from_le_bytes(b));
                }
            }
            wire::END => {
                s.end = true;
                self.changed.notify_all();
            }
            _ => {}
        }
    }

    /// Starts the program.
    fn start(self: &Arc<Self>, s: &mut State) -> Result<(), String> {
        let pty = pty::start(&self.spec)?;
        let pty::Pty {
            master,
            mut child,
            mut reader,
            mut writer,
        } = pty;
        let limits = self.spec.limits.as_ref();
        let (typed, keys) = mpsc::channel::<Vec<u8>>();
        s.program = Some(Program {
            info: Info {
                pid: child.process_id(),
                restricted: limits.is_some(),
                guest: limits.is_some_and(|l| l.guest.is_some()),
                sites: limits.and_then(|l| l.sites.as_ref()).map(|s| s.id.clone()),
            },
            master,
            typed,
            killer: child.clone_killer(),
        });
        // (a program that does not read holds up only this thread)
        std::thread::spawn(move || {
            for bytes in keys {
                let _ = writer.write_all(&bytes);
                let _ = writer.flush();
            }
        });
        let own = self.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                let mut s = own.state();
                s.past.wrote(&buf[..n]);
                s.tell(wire::OUTPUT, &buf[..n]);
            }
        });
        let own = self.clone();
        std::thread::spawn(move || {
            let code = child.wait().map_or(1, |s| s.exit_code() as i32);
            // the last of what it wrote comes first
            std::thread::sleep(Duration::from_millis(30));
            let mut s = own.state();
            s.exit = Some(code);
            s.tell(wire::EXIT, &code.to_le_bytes());
        });
        Ok(())
    }
}
