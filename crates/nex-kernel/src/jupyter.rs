//! Jupyter kernels: started from their kernelspec with a connection file,
//! and spoken to over Jupyter's messaging protocol (version 5.3) on the
//! shell, control and IOPub channels, messages signed with HMAC-SHA256.

use crate::kernel::{no_window, sigint, Cmd, Emit, Event, Tail};
use crate::output::Output;
use crate::zmtp::{Socket, SocketType};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const DELIM: &[u8] = b"<IDS|MSG>";
/// How long a kernel may take to start.
const START_TIMEOUT: Duration = Duration::from_secs(90);

/// A message of the protocol, as far as we read it.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub msg_type: String,
    /// `msg_id` of the request it answers.
    pub parent: Option<String>,
    pub content: Value,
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

    /// The frames of a request, and its `msg_id`.
    pub fn request(&mut self, msg_type: &str, content: Value) -> (String, Vec<Vec<u8>>) {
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
        let parts: [Vec<u8>; 4] = [
            header.to_string().into_bytes(),
            b"{}".to_vec(),
            b"{}".to_vec(),
            content.to_string().into_bytes(),
        ];
        let sig = self.sign(&parts);
        let mut frames = vec![DELIM.to_vec(), sig.into_bytes()];
        frames.extend(parts);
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
    })
}

enum In {
    Cmd(Cmd),
    Shell(Message),
    IoPub(Message),
    Closed,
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

pub(crate) fn run(
    name: &str,
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    interrupt_message: bool,
    cwd: Option<PathBuf>,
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
    let file = std::env::temp_dir().join(format!(
        "nex-kernel-{}-{}.json",
        std::process::id(),
        random_hex(4)
    ));
    if let Err(e) = std::fs::write(&file, conn.to_string()) {
        return died(format!("Cannot write the kernel's connection file: {e}"));
    }
    let _cleanup = RemoveOnDrop(file.clone());
    let args: Vec<String> = argv
        .iter()
        .map(|a| a.replace("{connection_file}", &file.to_string_lossy()))
        .collect();
    let mut cmd = Command::new(&args[0]);
    cmd.args(&args[1..])
        .envs(&env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(d) = &cwd {
        cmd.current_dir(d);
    }
    no_window(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return died(format!("Cannot start the kernel ({}): {e}", args[0])),
    };
    let tail = Tail::default();
    if let Some(mut err) = child.stderr.take() {
        let tail = tail.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                tail.push(&String::from_utf8_lossy(&buf[..n]));
            }
        });
    }
    let why = |child: &mut Child, what: &str| -> String {
        let status = child.try_wait().ok().flatten();
        std::thread::sleep(Duration::from_millis(150));
        let t = tail.get();
        let mut m = match status {
            Some(s) => format!("The kernel {what} ({s})."),
            None => format!("The kernel {what}."),
        };
        if !t.is_empty() {
            m.push('\n');
            m.push_str(&t);
        }
        m
    };
    let addr = |port: u16| SocketAddr::from(([127, 0, 0, 1], port));
    // the kernel listens once it has started: try until it does
    let started = Instant::now();
    let connect = |child: &mut Child, port: u16, kind| -> Result<Socket, String> {
        loop {
            match Socket::connect(addr(port), kind, Duration::from_secs(5)) {
                Ok(s) => return Ok(s),
                Err(e) => {
                    if child.try_wait().ok().flatten().is_some() {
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
    let sockets = (|| {
        let shell = connect(&mut child, ports[0], SocketType::Dealer)?;
        let mut iopub = connect(&mut child, ports[1], SocketType::Sub)?;
        iopub.subscribe(b"").map_err(|e| e.to_string())?;
        let control = connect(&mut child, ports[3], SocketType::Dealer)?;
        Ok::<_, String>((shell, iopub, control))
    })();
    let (mut shell, iopub, mut control) = match sockets {
        Ok(s) => s,
        Err(e) => {
            let m = if e.is_empty() {
                why(&mut child, "stopped while starting")
            } else {
                why(&mut child, &e)
            };
            let _ = child.kill();
            return died(m);
        }
    };
    let (tx, inbox) = channel::<In>();
    let reader = |sock: Socket, wrap: fn(Message) -> In| {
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
    };
    let shell_r = shell.try_clone();
    let control_r = control.try_clone();
    let (Ok(shell_r), Ok(control_r)) = (shell_r, control_r) else {
        let _ = child.kill();
        return died("Cannot read from the kernel".into());
    };
    let iopub_closer = iopub.try_clone().ok();
    reader(shell_r, In::Shell);
    reader(iopub, In::IoPub);
    {
        // control replies are not needed: read them so they do not pile up
        let mut c = control_r;
        std::thread::spawn(move || while c.recv().is_ok() {});
    }
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for c in cmds {
                if tx.send(In::Cmd(c)).is_err() {
                    return;
                }
            }
            let _ = tx.send(In::Cmd(Cmd::Shutdown));
        });
    }
    drop(tx);

    let mut signer = Signer::new(&key);
    let send = |sock: &mut Socket, signer: &mut Signer, t: &str, c: Value| -> Option<String> {
        let (id, frames) = signer.request(t, c);
        let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
        sock.send(&refs).ok().map(|_| id)
    };
    // ready once the kernel answers kernel_info and IOPub carries its
    // status (so no output of the first run is missed)
    let mut ready = false;
    let mut info = String::new();
    let mut replied = false;
    let mut queued: Vec<(u64, String)> = Vec::new();
    let mut last_ask = Instant::now() - Duration::from_secs(10);
    let mut pending: HashMap<String, Pending> = HashMap::new();
    let shutdown = |child: &mut Child, control: &mut Socket, signer: &mut Signer| {
        let _ = send(
            control,
            signer,
            "shutdown_request",
            json!({"restart": false}),
        );
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    loop {
        if !ready {
            if started.elapsed() > START_TIMEOUT {
                let m = why(&mut child, "did not answer in time");
                let _ = child.kill();
                return died(m);
            }
            if last_ask.elapsed() > Duration::from_secs(1) {
                last_ask = Instant::now();
                send(&mut shell, &mut signer, "kernel_info_request", json!({}));
            }
        }
        let msg = match inbox.recv_timeout(Duration::from_millis(200)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                if child.try_wait().ok().flatten().is_some() {
                    let m = why(&mut child, "stopped");
                    return died(m);
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match msg {
            In::Cmd(Cmd::Execute { exec, code }) => {
                if ready {
                    execute(&mut shell, &mut signer, &mut pending, exec, &code);
                } else {
                    queued.push((exec, code));
                }
            }
            In::Cmd(Cmd::Interrupt) => {
                if interrupt_message || cfg!(windows) || !sigint(child.id()) {
                    send(&mut control, &mut signer, "interrupt_request", json!({}));
                }
            }
            In::Cmd(Cmd::Shutdown) => {
                shutdown(&mut child, &mut control, &mut signer);
                break;
            }
            In::Closed => {
                if child.try_wait().ok().flatten().is_some() || ready {
                    let m = why(&mut child, "stopped");
                    let _ = child.kill();
                    return died(m);
                }
            }
            In::Shell(m) => {
                if m.msg_type == "kernel_info_reply" && info.is_empty() {
                    replied = true;
                    info = describe(&m.content);
                }
                if m.msg_type == "execute_reply" {
                    if let Some(id) = &m.parent {
                        if let Some(p) = pending.get_mut(id) {
                            let ok = m.content["status"].as_str() == Some("ok");
                            p.reply = Some((ok, m.content["execution_count"].as_u64()));
                            if p.idle {
                                finish(&emit, &mut pending, id);
                            }
                        }
                    }
                }
            }
            In::IoPub(m) => {
                if !ready && replied {
                    ready = true;
                    emit.send(Event::Ready { info: info.clone() });
                    for (exec, code) in queued.drain(..) {
                        execute(&mut shell, &mut signer, &mut pending, exec, &code);
                    }
                }
                iopub_message(&emit, &mut pending, m);
            }
        }
    }
    if let Some(s) = iopub_closer {
        s.shutdown();
    }
    shell.shutdown();
    control.shutdown();
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn execute(
    shell: &mut Socket,
    signer: &mut Signer,
    pending: &mut HashMap<String, Pending>,
    exec: u64,
    code: &str,
) {
    let (id, frames) = signer.request(
        "execute_request",
        json!({
            "code": code,
            "silent": false,
            "store_history": true,
            "user_expressions": {},
            "allow_stdin": false,
            "stop_on_error": true,
        }),
    );
    let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    if shell.send(&refs).is_ok() {
        pending.insert(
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

fn iopub_message(emit: &Emit, pending: &mut HashMap<String, Pending>, m: Message) {
    let Some(id) = m.parent.clone() else {
        return;
    };
    if m.msg_type == "status" {
        let state = m.content["execution_state"].as_str().unwrap_or("");
        if !pending.contains_key(&id) {
            return;
        }
        match state {
            "busy" => emit.send(Event::Busy(true)),
            "idle" => {
                if let Some(p) = pending.get_mut(&id) {
                    p.idle = true;
                    if p.reply.is_some() {
                        finish(emit, pending, &id);
                    }
                }
                if pending.is_empty() {
                    emit.send(Event::Busy(false));
                }
            }
            _ => {}
        }
        return;
    }
    let Some(exec) = pending.get(&id).map(|p| p.exec) else {
        return;
    };
    match m.msg_type.as_str() {
        "execute_input" => {
            if let Some(p) = pending.get_mut(&id) {
                p.began = Some(Instant::now());
            }
            emit.send(Event::Started {
                exec,
                count: m.content["execution_count"].as_u64(),
            })
        }
        "clear_output" => emit.send(Event::Clear { exec }),
        t => {
            if let Some(output) = Output::from_message(t, &m.content) {
                emit.send(Event::Output { exec, output });
            }
        }
    }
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

fn random_hex(bytes: usize) -> String {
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
        let (id, frames) = s.request("execute_request", json!({"code": "1"}));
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
