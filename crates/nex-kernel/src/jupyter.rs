//! Jupyter's messaging protocol (version 5.3), and the kernels of this
//! computer: started from their kernelspec with a connection file, and
//! spoken to over ZeroMQ on the shell, control, stdin and IOPub channels,
//! messages signed with HMAC-SHA256.
//!
//! [`serve`] speaks it over any [`Link`]: kernels on servers
//! ([`crate::remote`]) and of a Jupyter server ([`crate::web`]) are reached
//! in other ways.

use crate::kernel::{no_window, Cmd, Emit, Event, Tail};
use crate::output::Output;
use crate::watch::Watch;
use crate::widgets::Comm;
use crate::zmtp::{Socket, SocketType};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const DELIM: &[u8] = b"<IDS|MSG>";
/// How long a kernel may take to start.
pub(crate) const START_TIMEOUT: Duration = Duration::from_secs(90);

/// A message of the protocol, as far as we read it.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub msg_type: String,
    /// `msg_id` of the request it answers.
    pub parent: Option<String>,
    pub content: Value,
    /// Bytes beside the content (a widget's picture).
    pub buffers: Vec<Vec<u8>>,
}

/// Signs and builds messages of one session.
pub struct Signer {
    key: Vec<u8>,
    session: String,
    counter: u64,
}

impl Signer {
    pub fn new(key: &str) -> Signer {
        Signer {
            key: key.as_bytes().to_vec(),
            session: random_hex(16),
            counter: 0,
        }
    }

    /// What kernels know us by: the routing identity of our sockets.
    pub fn identity(&self) -> &[u8] {
        self.session.as_bytes()
    }

    /// The header of a request, and its `msg_id`.
    pub fn header(&mut self, msg_type: &str) -> (String, Value) {
        self.counter += 1;
        let msg_id = format!("{}_{}", self.session, self.counter);
        let header = json!({
            "msg_id": msg_id,
            "session": self.session,
            "username": "notepadex",
            "date": iso_now(),
            "msg_type": msg_type,
            "version": "5.3",
        });
        (msg_id, header)
    }

    /// The frames of a request, and its `msg_id`.
    pub fn request(
        &mut self,
        msg_type: &str,
        content: Value,
        buffers: &[Vec<u8>],
    ) -> (String, Vec<Vec<u8>>) {
        let (msg_id, header) = self.header(msg_type);
        let parts: [Vec<u8>; 4] = [
            header.to_string().into_bytes(),
            b"{}".to_vec(),
            b"{}".to_vec(),
            content.to_string().into_bytes(),
        ];
        let sig = self.sign(&parts);
        let mut frames = vec![DELIM.to_vec(), sig.into_bytes()];
        frames.extend(parts);
        frames.extend(buffers.iter().cloned());
        (msg_id, frames)
    }

    /// The hex HMAC-SHA256 of the parts (empty without a key).
    pub fn sign(&self, parts: &[Vec<u8>]) -> String {
        use hmac::{Hmac, KeyInit, Mac};
        if self.key.is_empty() {
            return String::new();
        }
        let Ok(mut mac) = Hmac::<sha2::Sha256>::new_from_slice(&self.key) else {
            return String::new();
        };
        for p in parts {
            mac.update(p);
        }
        hex(&mac.finalize().into_bytes())
    }
}

/// Reads a message's frames (routing ids, then the delimiter, then the
/// signature, header, parent header, metadata and content).
pub fn parse(frames: &[Vec<u8>]) -> Option<Message> {
    let at = frames.iter().position(|f| f == DELIM)?;
    let json = |i: usize| -> Value {
        frames
            .get(at + i)
            .and_then(|f| serde_json::from_slice(f).ok())
            .unwrap_or(Value::Null)
    };
    let header = json(2);
    let parent = json(3);
    Some(Message {
        msg_type: header["msg_type"].as_str()?.to_string(),
        parent: parent["msg_id"].as_str().map(String::from),
        content: json(5),
        buffers: frames.iter().skip(at + 6).cloned().collect(),
    })
}

/// What the thread of a kernel waits for.
pub(crate) enum In {
    Cmd(Cmd),
    Shell(Message),
    IoPub(Message),
    Stdin(Message),
    /// The connection broke.
    Closed,
}

/// The channels a message goes to a kernel on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chan {
    Shell,
    Control,
    Stdin,
}

/// The way messages take to a kernel.
pub(crate) trait Wire {
    /// Sends a message: its `msg_id`, None when it did not go.
    fn send(
        &mut self,
        chan: Chan,
        msg_type: &str,
        content: Value,
        buffers: &[Vec<u8>],
    ) -> Option<String>;
}

/// The kernel as something that runs.
pub(crate) trait Process {
    fn stopped(&mut self) -> bool;
    /// Interrupts it; false: a message has to.
    fn interrupt(&mut self) -> bool;
    /// "The kernel `what`", and the last it said.
    fn why(&mut self, what: &str) -> String;
    /// Ends it, `asked` when it was told to shut down.
    fn end(&mut self, asked: bool);
}

/// A kernel that is connected.
pub(crate) struct Link {
    pub wire: Box<dyn Wire>,
    pub process: Box<dyn Process>,
    pub inbox: Receiver<In>,
}

/// The ZeroMQ sockets of a kernel.
pub(crate) struct Zmq {
    signer: Signer,
    shell: Socket,
    control: Socket,
    stdin: Socket,
    iopub: Socket,
}

impl Wire for Zmq {
    fn send(
        &mut self,
        chan: Chan,
        msg_type: &str,
        content: Value,
        buffers: &[Vec<u8>],
    ) -> Option<String> {
        let (id, frames) = self.signer.request(msg_type, content, buffers);
        let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
        let sock = match chan {
            Chan::Shell => &mut self.shell,
            Chan::Control => &mut self.control,
            Chan::Stdin => &mut self.stdin,
        };
        sock.send(&refs).ok().map(|_| id)
    }
}

impl Drop for Zmq {
    fn drop(&mut self) {
        for s in [&self.shell, &self.control, &self.stdin, &self.iopub] {
            s.shutdown();
        }
    }
}

impl Zmq {
    /// Connects the four channels with `connect` and reads them into `tx`.
    /// `Err` is why not, empty when the kernel stopped.
    pub fn open(
        key: &str,
        mut connect: impl FnMut(Chan4, SocketType, &[u8]) -> Result<Socket, String>,
        tx: &Sender<In>,
    ) -> Result<Zmq, String> {
        let signer = Signer::new(key);
        let id = signer.identity().to_vec();
        let shell = connect(Chan4::Shell, SocketType::Dealer, &id)?;
        let mut iopub = connect(Chan4::IoPub, SocketType::Sub, b"")?;
        iopub.subscribe(b"").map_err(|e| e.to_string())?;
        let stdin = connect(Chan4::Stdin, SocketType::Dealer, &id)?;
        let control = connect(Chan4::Control, SocketType::Dealer, &id)?;
        let again = |s: &Socket| s.try_clone().map_err(|e| e.to_string());
        for (sock, wrap) in [
            (again(&shell)?, In::Shell as fn(Message) -> In),
            (again(&iopub)?, In::IoPub),
            (again(&stdin)?, In::Stdin),
        ] {
            let tx = tx.clone();
            let mut sock = sock;
            std::thread::spawn(move || {
                while let Ok(frames) = sock.recv() {
                    if let Some(m) = parse(&frames) {
                        if tx.send(wrap(m)).is_err() {
                            return;
                        }
                    }
                }
                let _ = tx.send(In::Closed);
            });
        }
        // control replies are not needed: read them so they do not pile up
        let mut replies = again(&control)?;
        std::thread::spawn(move || while replies.recv().is_ok() {});
        Ok(Zmq {
            signer,
            shell,
            control,
            stdin,
            iopub,
        })
    }
}

/// The channels of a kernel that are connected, in the order of the ports
/// of its connection file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chan4 {
    Shell = 0,
    IoPub = 1,
    Stdin = 2,
    Control = 3,
}

/// Passes on what the program asks for.
pub(crate) fn forward(cmds: Receiver<Cmd>, tx: Sender<In>) {
    std::thread::spawn(move || {
        for c in cmds {
            if tx.send(In::Cmd(c)).is_err() {
                return;
            }
        }
        let _ = tx.send(In::Cmd(Cmd::Shutdown));
    });
}

/// "The kernel stopped (exit status: 1).", and the last it said.
pub(crate) fn reason(what: &str, status: Option<String>, tail: &str) -> String {
    let mut m = match status {
        Some(s) => format!("The kernel {what} ({s})."),
        None => format!("The kernel {what}."),
    };
    if !tail.is_empty() {
        m.push('\n');
        m.push_str(tail);
    }
    m
}

/// A kernel's process on this computer.
struct Local {
    child: Child,
    watch: Watch,
    tail: Tail,
    interrupt_message: bool,
}

impl Process for Local {
    fn stopped(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_some()
    }

    fn interrupt(&mut self) -> bool {
        !self.interrupt_message && self.watch.interrupt(self.child.id())
    }

    fn why(&mut self, what: &str) -> String {
        let status = self.child.try_wait().ok().flatten();
        std::thread::sleep(Duration::from_millis(150));
        reason(what, status.map(|s| s.to_string()), &self.tail.get())
    }

    fn end(&mut self, asked: bool) {
        if asked {
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until && !self.stopped() {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if !self.stopped() {
            self.watch.kill(&mut self.child);
            let _ = self.child.wait();
        }
    }
}

/// Runs a kernel of this computer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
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
    let ports = match free_ports(5) {
        Ok(p) => p,
        Err(e) => return died(format!("No free port for the kernel: {e}")),
    };
    let key = random_hex(32);
    let conn = json!({
        "shell_port": ports[0],
        "iopub_port": ports[1],
        "stdin_port": ports[2],
        "control_port": ports[3],
        "hb_port": ports[4],
        "ip": "127.0.0.1",
        "key": key,
        "transport": "tcp",
        "signature_scheme": "hmac-sha256",
        "kernel_name": name,
    });
    let temp = match &limits {
        Some(_) => nex_fence::temp(),
        None => std::env::temp_dir(),
    };
    let own = format!("nex-kernel-{}-{}", std::process::id(), random_hex(4));
    let file = temp.join(format!("{own}.json"));
    if let Err(e) = write_private(&file, &conn.to_string()) {
        return died(format!("Cannot write the kernel's connection file: {e}"));
    }
    let _cleanup = RemoveOnDrop(file.clone());
    let args: Vec<String> = argv
        .iter()
        .map(|a| a.replace("{connection_file}", &file.to_string_lossy()))
        .collect();
    // What IPython, Jupyter and Matplotlib keep in the home folder is closed
    // to a limited one: it gets an empty folder instead, made before its
    // limits are, which only open what is there.
    let settings = limits.as_ref().map(|_| temp.join(&own));
    if let Some(e) = settings.as_ref().and_then(|d| private_folder(d).err()) {
        return died(format!("Cannot make a folder for the kernel: {e}"));
    }
    let settings = settings.map(RemoveFolderOnDrop);
    let mut cmd = match crate::kernel::command(&args[0], limits.as_ref()) {
        Ok(c) => c,
        Err(e) => return died(format!("Cannot start the kernel ({}): {e}", args[0])),
    };
    if let Some(RemoveFolderOnDrop(dir)) = &settings {
        for name in [
            "IPYTHONDIR",
            "JUPYTER_CONFIG_DIR",
            "JUPYTER_DATA_DIR",
            "JUPYTER_RUNTIME_DIR",
            "MPLCONFIGDIR",
        ] {
            cmd.env(name, dir);
        }
    }
    cmd.args(&args[1..])
        .envs(&env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(d) = &cwd {
        cmd.current_dir(d);
    }
    no_window(&mut cmd);
    let mut watch = Watch::new(&mut cmd, limits.is_some());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return died(format!("Cannot start the kernel ({}): {e}", args[0])),
    };
    watch.started();
    let tail = Tail::default();
    if let Some(err) = child.stderr.take() {
        tail.follow(err);
    }
    let mut process = Local {
        child,
        watch,
        tail,
        interrupt_message,
    };
    // the kernel listens once it has started: try until it does
    let started = Instant::now();
    let (tx, inbox) = channel::<In>();
    let connect = |chan: Chan4, kind, id: &[u8]| -> Result<Socket, String> {
        let addr = SocketAddr::from(([127, 0, 0, 1], ports[chan as usize]));
        loop {
            match Socket::connect_as(addr, kind, id, Duration::from_secs(5)) {
                Ok(s) => return Ok(s),
                Err(e) => {
                    if process.stopped() {
                        return Err(String::new());
                    }
                    if started.elapsed() > START_TIMEOUT {
                        return Err(format!("did not start in time ({e})"));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    let wire = match Zmq::open(&key, connect, &tx) {
        Ok(w) => w,
        Err(e) => {
            let what = if e.is_empty() {
                "stopped while starting"
            } else {
                e.as_str()
            };
            let m = process.why(what);
            process.end(false);
            return died(m);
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

/// A run being waited for.
struct Pending {
    exec: u64,
    /// When it was sent, and when the kernel began it (execute_input).
    sent: Instant,
    began: Option<Instant>,
    reply: Option<(bool, Option<u64>)>,
    idle: bool,
}

/// What a kernel was asked for.
#[derive(Default)]
struct Asked {
    /// The runs that go on, by `msg_id`.
    pending: HashMap<String, Pending>,
    /// The run every request belongs to, also when it is over: threads
    /// print on.
    execs: HashMap<String, u64>,
    /// The comm messages being handled.
    comms: HashSet<String>,
    /// The comm messages in `execs`, oldest first: a slider that is dragged
    /// sends thousands, so only the last ones stay.
    recent: VecDeque<String>,
}

/// How many comm messages keep the run they belong to.
const RECENT: usize = 1000;

impl Asked {
    /// Remembers comm message `id`, sent for run `exec`.
    fn comm(&mut self, id: String, exec: u64) {
        self.execs.insert(id.clone(), exec);
        self.comms.insert(id.clone());
        self.recent.push_back(id);
        if self.recent.len() > RECENT {
            if let Some(old) = self.recent.pop_front() {
                self.execs.remove(&old);
            }
        }
    }
}

/// Speaks to a kernel until it stops or is shut down.
pub(crate) fn serve(link: Link, emit: Emit) {
    let Link {
        mut wire,
        mut process,
        inbox,
    } = link;
    // ready once the kernel answers kernel_info and IOPub carries its
    // status (so no output of the first run is missed)
    let started = Instant::now();
    let mut ready = false;
    let mut info = String::new();
    let mut replied = false;
    let mut queued: Vec<(u64, String)> = Vec::new();
    let mut last_ask: Option<Instant> = None;
    let mut asked = Asked::default();
    loop {
        if !ready {
            if started.elapsed() > START_TIMEOUT {
                let message = process.why("did not answer in time");
                process.end(false);
                return emit.send(Event::Died { message });
            }
            if last_ask.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                last_ask = Some(Instant::now());
                wire.send(Chan::Shell, "kernel_info_request", json!({}), &[]);
            }
        }
        let msg = match inbox.recv_timeout(Duration::from_millis(200)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                if process.stopped() {
                    let message = process.why("stopped");
                    return emit.send(Event::Died { message });
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match msg {
            In::Cmd(Cmd::Execute { exec, code }) => {
                if ready {
                    execute(wire.as_mut(), &mut asked, exec, &code);
                } else {
                    queued.push((exec, code));
                }
            }
            In::Cmd(Cmd::Input(value)) => {
                wire.send(Chan::Stdin, "input_reply", json!({"value": value}), &[]);
            }
            In::Cmd(Cmd::Comm {
                exec,
                id,
                data,
                buffers,
            }) => {
                let content = json!({"comm_id": id, "data": data});
                match wire.send(Chan::Shell, "comm_msg", content, &buffers) {
                    Some(id) => asked.comm(id, exec),
                    None => emit.send(Event::CommDone),
                }
            }
            In::Cmd(Cmd::Interrupt) => {
                if !process.interrupt() {
                    wire.send(Chan::Control, "interrupt_request", json!({}), &[]);
                }
            }
            In::Cmd(Cmd::Shutdown) => {
                let content = json!({"restart": false});
                wire.send(Chan::Control, "shutdown_request", content, &[]);
                process.end(true);
                return;
            }
            In::Closed => {
                let message = process.why("stopped");
                process.end(false);
                return emit.send(Event::Died { message });
            }
            In::Shell(m) => {
                if m.msg_type == "kernel_info_reply" && !replied {
                    replied = true;
                    info = describe(&m.content);
                }
                if m.msg_type == "execute_reply" {
                    if let Some(id) = &m.parent {
                        if let Some(p) = asked.pending.get_mut(id) {
                            let ok = m.content["status"].as_str() == Some("ok");
                            p.reply = Some((ok, m.content["execution_count"].as_u64()));
                            if p.idle {
                                finish(&emit, &mut asked.pending, id);
                            }
                        }
                    }
                }
            }
            In::Stdin(m) => {
                if m.msg_type == "input_request" {
                    let exec = m.parent.as_ref().and_then(|p| asked.execs.get(p));
                    emit.send(Event::Input {
                        exec: exec.copied().unwrap_or(0),
                        prompt: m.content["prompt"].as_str().unwrap_or("").to_string(),
                        password: m.content["password"].as_bool().unwrap_or(false),
                    });
                }
            }
            // a Jupyter server says so when its kernel crashed: it starts
            // another one, or gives up
            In::IoPub(m) if crashed(&m) => {
                let message = process.why("stopped");
                emit.send(Event::Died { message });
                return process.end(false);
            }
            In::IoPub(m) => {
                if !ready && replied {
                    ready = true;
                    emit.send(Event::Ready { info: info.clone() });
                    for (exec, code) in queued.drain(..) {
                        execute(wire.as_mut(), &mut asked, exec, &code);
                    }
                }
                iopub_message(&emit, &mut asked, m);
            }
        }
    }
    process.end(false);
}

fn execute(wire: &mut dyn Wire, asked: &mut Asked, exec: u64, code: &str) {
    let content = json!({
        "code": code,
        "silent": false,
        "store_history": true,
        "user_expressions": {},
        "allow_stdin": true,
        "stop_on_error": true,
    });
    if let Some(id) = wire.send(Chan::Shell, "execute_request", content, &[]) {
        asked.execs.insert(id.clone(), exec);
        asked.pending.insert(
            id,
            Pending {
                exec,
                sent: Instant::now(),
                began: None,
                reply: None,
                idle: false,
            },
        );
    }
}

fn finish(emit: &Emit, pending: &mut HashMap<String, Pending>, id: &str) {
    if let Some(p) = pending.remove(id) {
        let (ok, count) = p.reply.unwrap_or((true, None));
        emit.send(Event::Done {
            exec: p.exec,
            ok,
            count,
            seconds: Some(p.began.unwrap_or(p.sent).elapsed().as_secs_f32()),
        });
    }
}

fn iopub_message(emit: &Emit, asked: &mut Asked, m: Message) {
    let id = m.parent.clone().unwrap_or_default();
    if m.msg_type == "status" {
        let idle = m.content["execution_state"] == "idle";
        if idle && asked.comms.remove(&id) {
            emit.send(Event::CommDone);
            return;
        }
        let Some(p) = asked.pending.get_mut(&id) else {
            return;
        };
        if m.content["execution_state"] == "busy" {
            emit.send(Event::Busy(true));
        } else if idle {
            p.idle = true;
            if p.reply.is_some() {
                finish(emit, &mut asked.pending, &id);
            }
            if asked.pending.is_empty() {
                emit.send(Event::Busy(false));
            }
        }
        return;
    }
    let exec = asked.execs.get(&id).copied();
    match m.msg_type.as_str() {
        "comm_open" | "comm_msg" | "comm_close" => {
            if let Some(c) = Comm::from_message(&m.msg_type, &m.content, m.buffers) {
                emit.send(Event::Comm(c));
            }
        }
        "update_display_data" => {
            let display = display_of(&m.content);
            let output = Output::from_message("display_data", &m.content);
            if let (Some(display), Some(output)) = (display, output) {
                emit.send(Event::Update { display, output });
            }
        }
        "execute_input" => {
            // (without a run of ours, somebody else's on the same kernel)
            let Some(p) = asked.pending.get_mut(&id) else {
                return;
            };
            p.began = Some(Instant::now());
            emit.send(Event::Started {
                exec: p.exec,
                count: m.content["execution_count"].as_u64(),
            })
        }
        "clear_output" => emit.send(Event::Clear {
            exec: exec.unwrap_or(0),
            parent: id,
            wait: m.content["wait"].as_bool().unwrap_or(false),
        }),
        t => {
            if let Some(output) = Output::from_message(t, &m.content) {
                emit.send(Event::Output {
                    exec: exec.unwrap_or(0),
                    output,
                    parent: id,
                    display: display_of(&m.content),
                });
            }
        }
    }
}

fn crashed(m: &Message) -> bool {
    let state = m.content["execution_state"].as_str();
    m.msg_type == "status" && matches!(state, Some("restarting" | "autorestarting" | "dead"))
}

/// The name `update_display` changes an output by.
fn display_of(content: &Value) -> Option<String> {
    let id = &content["transient"]["display_id"];
    id.as_str().filter(|d| !d.is_empty()).map(String::from)
}

/// "Python 3.12.1 (ipykernel 6.29)" from a kernel_info_reply.
fn describe(c: &Value) -> String {
    let lang = &c["language_info"];
    let name = lang["name"].as_str().unwrap_or("");
    let version = lang["version"].as_str().unwrap_or("");
    let mut s = format!("{} {}", capitalize(name), version)
        .trim()
        .to_string();
    if let (Some(imp), Some(v)) = (
        c["implementation"].as_str(),
        c["implementation_version"].as_str(),
    ) {
        s.push_str(&format!(" ({imp} {v})"));
    }
    s
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// `n` distinct ports nobody listens on.
fn free_ports(n: usize) -> std::io::Result<Vec<u16>> {
    let listeners: Vec<TcpListener> = (0..n)
        .map(|_| TcpListener::bind("127.0.0.1:0"))
        .collect::<std::io::Result<_>>()?;
    listeners
        .iter()
        .map(|l| l.local_addr().map(|a| a.port()))
        .collect()
}

pub(crate) fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    if getrandom::fill(&mut b).is_err() {
        // no system randomness: the clock (the key only guards a local port)
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for (i, x) in b.iter_mut().enumerate() {
            *x = (t >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(31);
        }
    }
    hex(&b)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The time now, as ISO 8601 in UTC (`2026-12-20T19:48:50.123456Z`).
fn iso_now() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_micros()
    )
}

/// Writes a file only this user can read: whoever has the key in it can run
/// code in the kernel.
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

pub(crate) fn private_folder(dir: &std::path::Path) -> std::io::Result<()> {
    #[allow(unused_mut)]
    let mut options = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
    options.create(dir)
}

/// A folder, with what the kernel put in it.
pub(crate) struct RemoveFolderOnDrop(pub(crate) PathBuf);

impl Drop for RemoveFolderOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_as_jupyter_does() {
        // HMAC-SHA256 of the four parts with key "key"
        let s = Signer::new("key");
        let parts = vec![b"a".to_vec(), b"b".to_vec(), b"c".to_vec(), b"d".to_vec()];
        // python: hmac.new(b"key", b"abcd", hashlib.sha256).hexdigest()
        assert_eq!(
            s.sign(&parts),
            "2a31ec0ee8d878c9eece9fb0df79b3b90b2256240163aa5ee50d176d3d1121f8"
        );
        assert_eq!(Signer::new("").sign(&parts), "");
    }

    #[test]
    fn builds_and_reads_messages() {
        let mut s = Signer::new("k");
        let (id, frames) = s.request("execute_request", json!({"code": "1"}), &[]);
        assert_eq!(frames[0], DELIM);
        assert_eq!(frames[1].len(), 64);
        let mut routed = vec![b"routing-id".to_vec()];
        routed.extend(frames);
        let m = parse(&routed).unwrap();
        assert_eq!(m.msg_type, "execute_request");
        assert_eq!(m.parent, None);
        assert_eq!(m.content["code"], "1");
        assert!(id.ends_with("_1"));
    }

    #[test]
    fn dates() {
        let d = iso_now();
        assert_eq!(d.len(), 27);
        assert!(d.starts_with("20"));
        assert!(d.ends_with('Z'));
    }
}
