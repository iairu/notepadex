//! A Debug Adapter Protocol client: starts the adapter of an extension (or
//! connects to it over TCP), and runs one debug session on a thread of its
//! own. The UI sends [`Command`]s and gets [`Update`]s back.
//!
//! Messages are JSON with a `Content-Length` header, as in LSP.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a request may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// How to reach the adapter.
#[derive(Debug, Clone, Default)]
pub struct AdapterStart {
    /// The adapter program; None with `tcp` for an adapter that runs
    /// already.
    pub program: Option<PathBuf>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    /// Connect to this address instead of talking over stdio.
    pub tcp: Option<(String, u16, Option<Duration>)>,
}

/// A debug session to start.
#[derive(Debug, Clone, Default)]
pub struct SessionStart {
    /// `adapterID` of `initialize`.
    pub adapter_id: String,
    pub adapter: AdapterStart,
    /// `"launch"` or `"attach"`.
    pub request: String,
    /// The arguments of the launch or attach request.
    pub configuration: Value,
    /// Breakpoint lines (1-based) by file.
    pub breakpoints: BTreeMap<PathBuf, Vec<usize>>,
}

/// What the UI asks of the session.
#[derive(Debug, Clone)]
pub enum Command {
    Continue,
    Next,
    StepIn,
    StepOut,
    Pause,
    /// The breakpoints of one file changed.
    Breakpoints(PathBuf, Vec<usize>),
    /// Show the scopes of another stack frame.
    Frame(i64),
    /// The children of a variable.
    Expand(i64),
    /// Evaluate an expression in the selected frame (the console).
    Evaluate(String),
    Stop,
}

/// A stack frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub id: i64,
    pub name: String,
    pub path: Option<PathBuf>,
    /// 1-based.
    pub line: usize,
}

/// A variable (or a scope, which has children only).
#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub kind: Option<String>,
    /// Non-zero when it has children (`variablesReference`).
    pub reference: i64,
}

/// What the session tells the UI.
#[derive(Debug, Clone)]
pub enum Update {
    /// Started; the adapter's capabilities.
    Running,
    /// Stopped (breakpoint, step, pause, exception).
    Stopped {
        reason: String,
        thread: i64,
        frames: Vec<Frame>,
        /// The scopes of the first frame, with their variables.
        scopes: Vec<(Variable, Vec<Variable>)>,
    },
    /// The scopes of another frame.
    Scopes(i64, Vec<(Variable, Vec<Variable>)>),
    /// The children of a variable.
    Children(i64, Vec<Variable>),
    /// Program output, or a message of the session.
    Output(String, String),
    /// Which breakpoints the adapter accepted, by file (1-based lines).
    Verified(PathBuf, Vec<(usize, bool)>),
    /// The session ended, with why if it failed.
    Ended(Option<String>),
}

enum In {
    Ui(Command),
    Event(String, Value),
    Reverse(i64, String, Value),
    Closed,
}

type Pending = Arc<Mutex<HashMap<i64, Sender<Result<Value, String>>>>>;

/// A connection to an adapter.
pub struct Connection {
    writer: Mutex<Box<dyn Write + Send>>,
    seq: Mutex<i64>,
    pending: Pending,
    child: Option<Child>,
}

impl Connection {
    /// Starts or connects to the adapter; incoming events and reverse
    /// requests go to `tx`.
    fn open(start: &AdapterStart, tx: Sender<In>) -> Result<Connection, String> {
        let mut child = None;
        if let Some(program) = &start.program {
            let mut cmd = Process::new(program);
            cmd.args(&start.args)
                .envs(start.env.iter().map(|(k, v)| (k, v)))
                .stdin(Stdio::piped())
                .stdout(if start.tcp.is_some() {
                    Stdio::null()
                } else {
                    Stdio::piped()
                })
                .stderr(Stdio::piped());
            if let Some(cwd) = &start.cwd {
                cmd.current_dir(cwd);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            child = Some(
                cmd.spawn()
                    .map_err(|e| format!("{}: {e}", program.display()))?,
            );
        }
        let (reader, writer): (Box<dyn Read + Send>, Box<dyn Write + Send>) = match &start.tcp {
            Some((host, port, timeout)) => {
                let deadline = Instant::now() + timeout.unwrap_or(Duration::from_secs(10));
                let stream = loop {
                    match std::net::TcpStream::connect((host.as_str(), *port)) {
                        Ok(s) => break s,
                        Err(e) if Instant::now() > deadline => {
                            if let Some(c) = &mut child {
                                let _ = c.kill();
                            }
                            return Err(format!("{host}:{port}: {e}"));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(100)),
                    }
                };
                let r = stream.try_clone().map_err(|e| e.to_string())?;
                (Box::new(r), Box::new(stream))
            }
            None => {
                let c = child.as_mut().ok_or("no adapter program")?;
                let out = c.stdout.take().ok_or("no stdout")?;
                let inp = c.stdin.take().ok_or("no stdin")?;
                (Box::new(out), Box::new(inp))
            }
        };
        if let Some(err) = child.as_mut().and_then(|c| c.stderr.take()) {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let _ = tx.send(In::Event(
                        "output".into(),
                        json!({"category": "stderr", "output": format!("{line}\n")}),
                    ));
                }
            });
        }
        let pending: Pending = Default::default();
        let p = pending.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reader);
            while let Some(msg) = read_message(&mut reader) {
                route(msg, &p, &tx);
            }
            for (_, s) in p.lock().unwrap().drain() {
                let _ = s.send(Err("the debug adapter closed the connection".into()));
            }
            let _ = tx.send(In::Closed);
        });
        Ok(Connection {
            writer: Mutex::new(writer),
            seq: Mutex::new(0),
            pending,
            child,
        })
    }

    fn send(&self, mut msg: Value) -> Result<i64, String> {
        let seq = {
            let mut s = self.seq.lock().unwrap();
            *s += 1;
            *s
        };
        msg["seq"] = json!(seq);
        let body = msg.to_string();
        let mut w = self.writer.lock().unwrap();
        write!(w, "Content-Length: {}\r\n\r\n{body}", body.len()).map_err(|e| e.to_string())?;
        w.flush().map_err(|e| e.to_string())?;
        Ok(seq)
    }

    /// Sends a request and returns a receiver for its response body.
    fn start_request(
        &self,
        command: &str,
        arguments: Value,
    ) -> Result<Receiver<Result<Value, String>>, String> {
        let (tx, rx) = channel();
        // the pending entry is made before the request can be answered
        let mut pending = self.pending.lock().unwrap();
        let msg = json!({"type": "request", "command": command, "arguments": arguments});
        let seq = self.send(msg)?;
        pending.insert(seq, tx);
        Ok(rx)
    }

    /// Sends a request and waits for its response body.
    pub fn request(&self, command: &str, arguments: Value) -> Result<Value, String> {
        let rx = self.start_request(command, arguments)?;
        wait(rx, command)
    }

    fn respond(&self, request_seq: i64, command: &str, body: Result<Value, String>) {
        let mut msg = json!({
            "type": "response",
            "request_seq": request_seq,
            "command": command,
            "success": body.is_ok(),
        });
        match body {
            Ok(b) => msg["body"] = b,
            Err(e) => msg["message"] = json!(e),
        }
        let _ = self.send(msg);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = c.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn wait(rx: Receiver<Result<Value, String>>, command: &str) -> Result<Value, String> {
    match rx.recv_timeout(TIMEOUT) {
        Ok(r) => r.map_err(|e| format!("{command}: {e}")),
        Err(RecvTimeoutError::Timeout) => Err(format!("{command}: no answer")),
        Err(RecvTimeoutError::Disconnected) => Err(format!("{command}: the adapter quit")),
    }
}

/// Reads one `Content-Length` framed message.
pub fn read_message(r: &mut impl BufRead) -> Option<Value> {
    let mut len = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            if len.is_some() {
                break;
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse::<usize>().ok();
            }
        }
    }
    let mut buf = vec![0; len?];
    r.read_exact(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

fn route(msg: Value, pending: &Pending, tx: &Sender<In>) {
    let str_of = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match msg.get("type").and_then(Value::as_str) {
        Some("response") => {
            let seq = msg.get("request_seq").and_then(Value::as_i64).unwrap_or(-1);
            if let Some(s) = pending.lock().unwrap().remove(&seq) {
                let ok = msg.get("success").and_then(Value::as_bool).unwrap_or(false);
                let body = msg.get("body").cloned().unwrap_or(Value::Null);
                let _ = s.send(if ok {
                    Ok(body)
                } else {
                    let m = body
                        .pointer("/error/format")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| str_of("message"));
                    Err(if m.is_empty() { "failed".into() } else { m })
                });
            }
        }
        Some("event") => {
            let body = msg.get("body").cloned().unwrap_or(Value::Null);
            let _ = tx.send(In::Event(str_of("event"), body));
        }
        Some("request") => {
            let seq = msg.get("seq").and_then(Value::as_i64).unwrap_or(0);
            let args = msg.get("arguments").cloned().unwrap_or(Value::Null);
            let _ = tx.send(In::Reverse(seq, str_of("command"), args));
        }
        _ => {}
    }
}

/// A running debug session.
pub struct Session {
    tx: Sender<In>,
    pub updates: Receiver<Update>,
}

impl Session {
    /// Starts the adapter and the session on a thread; `wake` is called
    /// after each update.
    pub fn start(start: SessionStart, wake: impl Fn() + Send + 'static) -> Session {
        let (tx, rx) = channel();
        let (utx, urx) = channel();
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            let send = |u: Update| {
                let _ = utx.send(u);
                wake();
            };
            let result = run(start, tx2, rx, &send);
            send(Update::Ended(result.err()));
        });
        Session { tx, updates: urx }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(In::Ui(cmd));
    }
}

fn variables(conn: &Connection, reference: i64) -> Result<Vec<Variable>, String> {
    let body = conn.request("variables", json!({"variablesReference": reference}))?;
    Ok(body
        .get("variables")
        .and_then(Value::as_array)
        .map(|vs| {
            vs.iter()
                .map(|v| Variable {
                    name: v["name"].as_str().unwrap_or("").to_string(),
                    value: v["value"].as_str().unwrap_or("").to_string(),
                    kind: v["type"].as_str().map(str::to_string),
                    reference: v["variablesReference"].as_i64().unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default())
}

fn scopes(conn: &Connection, frame: i64) -> Result<Vec<(Variable, Vec<Variable>)>, String> {
    let body = conn.request("scopes", json!({"frameId": frame}))?;
    let mut out = Vec::new();
    for s in body
        .get("scopes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let scope = Variable {
            name: s["name"].as_str().unwrap_or("").to_string(),
            value: String::new(),
            kind: None,
            reference: s["variablesReference"].as_i64().unwrap_or(0),
        };
        let expensive = s["expensive"].as_bool().unwrap_or(false);
        let vars = if expensive || scope.reference == 0 {
            Vec::new()
        } else {
            variables(conn, scope.reference)?
        };
        out.push((scope, vars));
    }
    Ok(out)
}

fn stack(conn: &Connection, thread: i64) -> Result<Vec<Frame>, String> {
    let body = conn.request(
        "stackTrace",
        json!({"threadId": thread, "startFrame": 0, "levels": 100}),
    )?;
    Ok(body
        .get("stackFrames")
        .and_then(Value::as_array)
        .map(|fs| {
            fs.iter()
                .map(|f| Frame {
                    id: f["id"].as_i64().unwrap_or(0),
                    name: f["name"].as_str().unwrap_or("").to_string(),
                    path: f
                        .pointer("/source/path")
                        .and_then(Value::as_str)
                        .map(PathBuf::from),
                    line: f["line"].as_u64().unwrap_or(0) as usize,
                })
                .collect()
        })
        .unwrap_or_default())
}

fn set_breakpoints(
    conn: &Connection,
    path: &std::path::Path,
    lines: &[usize],
    send: &dyn Fn(Update),
) -> Result<(), String> {
    let body = conn.request(
        "setBreakpoints",
        json!({
            "source": {"path": path, "name": path.file_name().map(|n| n.to_string_lossy())},
            "breakpoints": lines.iter().map(|l| json!({"line": l})).collect::<Vec<_>>(),
            "lines": lines,
        }),
    )?;
    let verified = body
        .get("breakpoints")
        .and_then(Value::as_array)
        .map(|bs| {
            bs.iter()
                .zip(lines)
                .map(|(b, &l)| {
                    let line = b["line"].as_u64().map_or(l, |x| x as usize);
                    (line, b["verified"].as_bool().unwrap_or(false))
                })
                .collect()
        })
        .unwrap_or_default();
    send(Update::Verified(path.to_path_buf(), verified));
    Ok(())
}

fn run(
    start: SessionStart,
    tx: Sender<In>,
    rx: Receiver<In>,
    send: &dyn Fn(Update),
) -> Result<(), String> {
    let conn = Connection::open(&start.adapter, tx)?;
    let caps = conn.request(
        "initialize",
        json!({
            "clientID": "notepadex",
            "clientName": "NotepadEX",
            "adapterID": start.adapter_id,
            "locale": "en-US",
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "pathFormat": "path",
            "supportsVariableType": true,
            "supportsRunInTerminalRequest": true,
            "supportsStartDebuggingRequest": false,
        }),
    )?;
    // launch or attach, answered by many adapters only after
    // configurationDone; the breakpoints go in once `initialized` came
    let request = if start.request == "attach" {
        "attach"
    } else {
        "launch"
    };
    let launched = conn.start_request(request, start.configuration.clone())?;
    let mut queued = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(In::Event(e, _)) if e == "initialized" => break,
            Ok(In::Closed) => return Err("the debug adapter quit while starting".into()),
            Ok(other) => queued.push(other),
            Err(_) => {
                // a failed launch is answered without `initialized`
                if let Ok(Err(e)) = launched.try_recv() {
                    return Err(e);
                }
                return Err("the debug adapter did not get ready".into());
            }
        }
        if let Ok(Err(e)) = launched.try_recv() {
            return Err(format!("{request}: {e}"));
        }
    }
    for (path, lines) in &start.breakpoints {
        if let Err(e) = set_breakpoints(&conn, path, lines, send) {
            send(Update::Output("console".into(), format!("{e}\n")));
        }
    }
    if caps["supportsConfigurationDoneRequest"].as_bool() == Some(true) {
        conn.request("configurationDone", json!({}))?;
    }
    wait(launched, request)?;
    send(Update::Running);
    let mut thread = 1i64;
    let mut frame = None;
    let mut pending = queued.into_iter();
    loop {
        let msg = match pending.next() {
            Some(m) => m,
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => return Ok(()),
            },
        };
        match msg {
            In::Closed => return Ok(()),
            In::Event(event, body) => match event.as_str() {
                "stopped" => {
                    thread = body["threadId"].as_i64().unwrap_or(thread);
                    let reason = body["reason"].as_str().unwrap_or("paused").to_string();
                    let frames = stack(&conn, thread).unwrap_or_default();
                    frame = frames.first().map(|f| f.id);
                    let scopes = match frame {
                        Some(f) => scopes(&conn, f).unwrap_or_default(),
                        None => Vec::new(),
                    };
                    send(Update::Stopped {
                        reason,
                        thread,
                        frames,
                        scopes,
                    });
                }
                "continued" => send(Update::Running),
                "output" => {
                    let category = body["category"].as_str().unwrap_or("console");
                    if category != "telemetry" {
                        let text = body["output"].as_str().unwrap_or("").to_string();
                        send(Update::Output(category.into(), text));
                    }
                }
                "terminated" => {
                    let _ = conn.request("disconnect", json!({"terminateDebuggee": true}));
                    return Ok(());
                }
                "exited" => {
                    let code = body["exitCode"].as_i64().unwrap_or(0);
                    send(Update::Output(
                        "console".into(),
                        format!("The program exited with code {code}.\n"),
                    ));
                }
                _ => {}
            },
            In::Reverse(seq, command, args) => {
                let answer = match command.as_str() {
                    "runInTerminal" => run_in_terminal(&args),
                    _ => Err(format!("{command} is not supported")),
                };
                conn.respond(seq, &command, answer);
            }
            In::Ui(cmd) => {
                let t = json!({"threadId": thread});
                let result = match cmd {
                    Command::Continue => conn.request("continue", t).map(|_| send(Update::Running)),
                    Command::Next => conn.request("next", t).map(|_| send(Update::Running)),
                    Command::StepIn => conn.request("stepIn", t).map(|_| send(Update::Running)),
                    Command::StepOut => conn.request("stepOut", t).map(|_| send(Update::Running)),
                    Command::Pause => conn.request("pause", t).map(drop),
                    Command::Breakpoints(path, lines) => {
                        set_breakpoints(&conn, &path, &lines, send)
                    }
                    Command::Frame(id) => {
                        frame = Some(id);
                        scopes(&conn, id).map(|s| send(Update::Scopes(id, s)))
                    }
                    Command::Expand(r) => variables(&conn, r).map(|v| send(Update::Children(r, v))),
                    Command::Evaluate(expr) => {
                        let mut args = json!({"expression": expr, "context": "repl"});
                        if let Some(f) = frame {
                            args["frameId"] = json!(f);
                        }
                        conn.request("evaluate", args).map(|b| {
                            let r = b["result"].as_str().unwrap_or("").to_string();
                            send(Update::Output("result".into(), format!("{r}\n")));
                        })
                    }
                    Command::Stop => {
                        let _ = conn.request("disconnect", json!({"terminateDebuggee": true}));
                        return Ok(());
                    }
                };
                if let Err(e) = result {
                    send(Update::Output("console".into(), format!("{e}\n")));
                }
            }
        }
    }
}

/// `runInTerminal`: NotepadEX has no terminal; the program runs on its own.
fn run_in_terminal(args: &Value) -> Result<Value, String> {
    let argv: Vec<String> = args["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let (program, rest) = argv.split_first().ok_or("no program")?;
    let mut cmd = Process::new(program);
    cmd.args(rest);
    if let Some(cwd) = args["cwd"].as_str().filter(|c| !c.is_empty()) {
        cmd.current_dir(cwd);
    }
    if let Some(env) = args["env"].as_object() {
        for (k, v) in env {
            match v.as_str() {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            };
        }
    }
    let child = cmd.spawn().map_err(|e| format!("{program}: {e}"))?;
    Ok(json!({"processId": child.id()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_framed() {
        let body = r#"{"type":"event","event":"initialized"}"#;
        let text = format!("Content-Length: {}\r\n\r\n{body}", body.len());
        let mut r = BufReader::new(text.as_bytes());
        let msg = read_message(&mut r).unwrap();
        assert_eq!(msg["event"], "initialized");
        assert!(read_message(&mut r).is_none());
    }
}
