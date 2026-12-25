//! Kernels on an SSH server, in a dev container or in a WSL distro
//! (nex_core::ssh), for the documents that are there.
//!
//! A small Python program (`bridge.py`) starts the kernel there and carries
//! its ZeroMQ sockets over its own input and output, so one connection to
//! the server is enough, and the kernel ends when that connection does.
//! Here each socket is a pair of local ones that [`crate::zmtp`] talks
//! through. `discover.py` finds the kernels.

use crate::jupyter::{forward, reason, serve, Chan4, In, Link, Process, Zmq, START_TIMEOUT};
use crate::kernel::{Cmd, Emit, Event, Tail};
use crate::kernelspec::{KernelSpec, Launch, Place};
use crate::zmtp::Socket;
use nex_core::ssh::{self, quote, Server};
use nex_core::there::{label, sh};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BRIDGE: &str = include_str!("bridge.py");
const DISCOVER: &str = include_str!("discover.py");
/// What our programs start their answer with, after what a login shell
/// may have said.
const MARK: &str = "\u{1e}NEX";
/// The channel of the bridge that is about the kernel itself, and that of
/// its stderr.
const ABOUT: u8 = 9;
const STDERR: u8 = 8;

/// `args` of a program in folder `dir` on `server`, with the PATH of a
/// terminal there, within `limits` when there are some.
pub(crate) fn command(
    server: &Server,
    dir: Option<&str>,
    script: &str,
    limits: Option<&nex_fence::Limits>,
) -> Command {
    let script = match dir {
        // (a folder that is gone is no reason not to run)
        Some(d) => format!("cd {} 2>/dev/null; {script}", quote(d)),
        None => script.to_string(),
    };
    let script = match limits {
        Some(l) => l.there(&script),
        None => script,
    };
    ssh::command(server, &ssh::login_shell(server, &sh(&script)))
}

/// Shell code that runs Python program `code` there.
fn python(code: &str) -> String {
    // its comments are for us
    let code: Vec<&str> = code.lines().filter(|l| !l.starts_with('#')).collect();
    format!(
        "P=$(command -v python3 || command -v python) || {{ echo \"There is no Python 3, which running kernels here needs.\" >&2; exit 127; }}; exec \"$P\" -u -c {}",
        quote(&code.join("\n"))
    )
}

/// Starts a container that is stopped.
fn wake(server: &Server) -> Result<(), String> {
    if server.is_container() {
        nex_core::container::info(server)?;
    }
    Ok(())
}

/// The kernels of `server`, those of the project folder `dir` is in first,
/// and the built-in REPLs it has the interpreters for. With `limits`, the
/// project's own environment is looked at within them, and only that: what it
/// says of others is not to be trusted.
pub fn discover(
    server: &Server,
    dir: Option<&str>,
    limits: Option<&nex_fence::Limits>,
) -> Result<Vec<KernelSpec>, String> {
    if limits.is_none() {
        return ask(server, dir, None);
    }
    let mut all = ask(server, dir, limits)?;
    all.retain(KernelSpec::is_environment);
    let installed = ask(server, None, None)?;
    all.extend(installed.into_iter().filter(|k| !k.is_environment()));
    Ok(all)
}

fn ask(
    server: &Server,
    dir: Option<&str>,
    limits: Option<&nex_fence::Limits>,
) -> Result<Vec<KernelSpec>, String> {
    let there = |e: String| format!("{}: {e}", label(server));
    wake(server).map_err(there)?;
    let out = command(server, dir, &python(DISCOVER), limits)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| there(ssh::cannot_start(&e)))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let found = text
        .split_once(MARK)
        .and_then(|(_, json)| serde_json::from_str::<Value>(json.lines().next()?).ok());
    let Some(found) = found else {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(there(ssh::explain(&err, "it did not answer").0));
    };
    Ok(specs(server, &found))
}

fn specs(server: &Server, found: &Value) -> Vec<KernelSpec> {
    let mut out = Vec::new();
    for k in found["kernels"].as_array().into_iter().flatten() {
        let dir = k["dir"].as_str().filter(|d| !d.is_empty()).map(Path::new);
        let name = k["name"].as_str().unwrap_or("");
        out.extend(KernelSpec::parse(name, dir, &k["spec"].to_string()));
    }
    for (program, language, display_name) in [
        ("python", "python", "Python (built-in REPL)"),
        ("node", "javascript", "JavaScript (built-in Node.js REPL)"),
    ] {
        if let Some(p) = found[program].as_str() {
            // the project's environment has no Jupyter kernel, but it is
            // what the project runs with
            let own = found["own"].as_str().filter(|_| program == "python");
            out.push(KernelSpec {
                name: match own {
                    Some(_) => format!("env:{p}"),
                    None => format!("builtin-{program}"),
                },
                display_name: match own {
                    Some(name) => format!("Python ({name}), built-in REPL"),
                    None => display_name.into(),
                },
                language: language.into(),
                launch: Launch::BuiltIn {
                    program: p.to_string(),
                    language: language.into(),
                    env: Default::default(),
                },
                dir: None,
                place: Place::Here,
            });
        }
    }
    for k in &mut out {
        k.place = Place::On(server.clone());
    }
    out
}

/// Writes frames of the bridge.
type Up = Arc<Mutex<std::process::ChildStdin>>;

fn put(up: &Up, chan: u8, data: &[u8]) -> std::io::Result<()> {
    let mut up = up.lock().unwrap_or_else(|e| e.into_inner());
    up.write_all(&[chan])?;
    up.write_all(&(data.len() as u32).to_be_bytes())?;
    up.write_all(data)?;
    up.flush()
}

/// A kernel behind its bridge.
struct Bridge {
    child: Child,
    up: Option<Up>,
    tail: Tail,
    /// How the kernel ended, once it has.
    exit: Arc<Mutex<Option<String>>>,
    interrupt_message: bool,
    server: Server,
}

impl Process for Bridge {
    fn stopped(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_some()
    }

    fn interrupt(&mut self) -> bool {
        let about = json!({"op": "interrupt"}).to_string();
        !self.interrupt_message
            && self
                .up
                .as_ref()
                .is_some_and(|up| put(up, ABOUT, about.as_bytes()).is_ok())
    }

    fn why(&mut self, what: &str) -> String {
        std::thread::sleep(Duration::from_millis(300));
        let exit = self.exit.lock().unwrap_or_else(|e| e.into_inner()).take();
        reason(
            &format!("on {} {what}", label(&self.server)),
            exit,
            &self.tail.get(),
        )
    }

    fn end(&mut self, asked: bool) {
        let mut wait = |time: u64| {
            let until = Instant::now() + Duration::from_secs(time);
            while Instant::now() < until {
                if self.child.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        if asked {
            wait(3);
        }
        // the end of its input: the bridge ends the kernel
        self.up = None;
        wait(4);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Two ends of a local connection.
fn pair() -> std::io::Result<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let ours = TcpStream::connect(listener.local_addr()?)?;
    loop {
        let (theirs, from) = listener.accept()?;
        // nobody else's
        if from == ours.local_addr()? {
            ours.set_nodelay(true)?;
            theirs.set_nodelay(true)?;
            return Ok((ours, theirs));
        }
    }
}

/// Reads the bridge: the bytes of the channels, and its news.
fn read(
    mut from: impl Read,
    mut to: Vec<TcpStream>,
    tail: &Tail,
    exit: &Mutex<Option<String>>,
) -> std::io::Result<()> {
    loop {
        let mut head = [0u8; 5];
        from.read_exact(&mut head)?;
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
        let mut data = Vec::new();
        (&mut from).take(len as u64).read_to_end(&mut data)?;
        if data.len() < len as usize {
            return Ok(());
        }
        match head[0] {
            STDERR => tail.push(&String::from_utf8_lossy(&data)),
            ABOUT => {
                let v: Value = serde_json::from_slice(&data).unwrap_or_default();
                if let Some(said) = v["said"].as_str().filter(|s| !s.is_empty()) {
                    tail.push(said);
                }
                if let Some(code) = v["exit"].as_i64() {
                    let mut exit = exit.lock().unwrap_or_else(|e| e.into_inner());
                    *exit = Some(format!("exit status: {code}"));
                }
            }
            n => {
                if let Some(s) = to.get_mut(n as usize) {
                    let _ = s.write_all(&data);
                }
            }
        }
    }
}

/// Runs a Jupyter kernel of `server`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    server: &Server,
    name: &str,
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    interrupt_message: bool,
    cwd: Option<PathBuf>,
    limits: Option<nex_fence::Limits>,
    cmds: Receiver<Cmd>,
    emit: Emit,
) {
    let died = |message: String| emit.send(Event::Died { message });
    if let Err(e) = wake(server) {
        return died(e);
    }
    let dir = cwd.map(|d| d.to_string_lossy().into_owned());
    let child = command(server, dir.as_deref(), &python(BRIDGE), limits.as_ref())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return died(ssh::cannot_start(&e)),
    };
    let tail = Tail::default();
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        return;
    };
    tail.follow(stderr);
    let up: Up = Arc::new(Mutex::new(stdin));
    let exit = Arc::new(Mutex::new(None));
    let mut process = Bridge {
        child,
        up: Some(up.clone()),
        tail: tail.clone(),
        exit: exit.clone(),
        interrupt_message,
        server: server.clone(),
    };
    let key = crate::jupyter::random_hex(32);
    let about = json!({
        "argv": argv, "env": env, "key": key, "name": name, "limited": limits.is_some(),
    })
    .to_string();
    let (tx, inbox) = channel::<In>();
    let made = connect(&up, &about, stdout, &key, &tail, &exit, &tx);
    drop(up);
    let wire = match made {
        Ok(w) => w,
        Err(e) => {
            let m = process.why("did not start");
            process.end(false);
            return died(if tail.get().is_empty() {
                format!("{m}\n{e}")
            } else {
                m
            });
        }
    };
    forward(cmds, tx);
    serve(
        Link {
            wire: Box::new(wire),
            process: Box::new(process),
            inbox,
        },
        emit,
    );
}

/// Tells the bridge what to start and connects the kernel's channels
/// through it.
fn connect(
    up: &Up,
    about: &str,
    stdout: std::process::ChildStdout,
    key: &str,
    tail: &Tail,
    exit: &Arc<Mutex<Option<String>>>,
    tx: &Sender<In>,
) -> Result<Zmq, String> {
    let text = |e: std::io::Error| e.to_string();
    put(up, ABOUT, about.as_bytes()).map_err(text)?;
    let mut ours = Vec::new();
    let mut theirs = Vec::new();
    for n in 0..4u8 {
        let (a, b) = pair().map_err(text)?;
        let mut from = b.try_clone().map_err(text)?;
        // (weak: the bridge ends when its owner lets go of its input)
        let up = Arc::downgrade(up);
        std::thread::spawn(move || {
            let mut buf = [0u8; 32 * 1024];
            while let Ok(len) = from.read(&mut buf) {
                let Some(up) = up.upgrade().filter(|_| len > 0) else {
                    break;
                };
                if put(&up, n, &buf[..len]).is_err() {
                    break;
                }
            }
        });
        ours.push(Some(a));
        theirs.push(b);
    }
    {
        let (tail, exit) = (tail.clone(), exit.clone());
        let ends: Vec<TcpStream> = theirs.iter().filter_map(|s| s.try_clone().ok()).collect();
        std::thread::spawn(move || {
            let mut from = BufReader::new(stdout);
            // past what a login shell says
            let mut line = Vec::new();
            loop {
                line.clear();
                match from.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line.ends_with(b"\x1eNEX\n") => {
                        let _ = read(&mut from, theirs, &tail, &exit);
                        break;
                    }
                    Ok(_) => {}
                }
            }
            // the sockets here end with it
            for s in ends {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        });
    }
    let open = |chan: Chan4, kind, id: &[u8]| {
        let stream = ours[chan as usize].take().ok_or("no channel")?;
        Socket::handshake_as(stream, kind, id, START_TIMEOUT).map_err(|e| e.to_string())
    };
    Zmq::open(key, open, tx)
}
