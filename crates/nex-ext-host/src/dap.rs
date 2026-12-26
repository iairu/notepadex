//! A Debug Adapter Protocol client: starts the adapter of an extension (or
//! connects to it over TCP), and runs one debug session on a thread of its
//! own. The UI sends [`Command`]s and gets [`Update`]s back.
//!
//! Messages are JSON with a `Content-Length` header, as in LSP.
//!
//! Breakpoints may have a condition, a hit count and a log message
//! (a logpoint). What the adapter cannot do itself is done here: the
//! adapter stops on the line, and the session checks the condition and the
//! hit count, writes the log message, and goes on without showing the stop.
//!
//! The session follows every thread of the program and which of them are
//! stopped; one is selected, and the call stack, the variables and the step
//! commands are its.
//!
//! An adapter may run on a server, in a container or in a WSL distro
//! ([`AdapterStart::server`], `there`): it is given the paths files have
//! there, and what it says of files comes back as the editor names them.

mod low_level;

pub use low_level::{parse_address, Access, DataBreakpoint, DataTarget, Instruction, Memory};

use crate::there::{self, Paths};
use nex_core::ssh::Server;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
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
    /// Where it runs, when not on this computer: the program, its folder
    /// and the address are that server's then, and so are the paths in the
    /// session's configuration.
    pub server: Option<Server>,
    /// What the adapter, and the program it debugs, may open where they
    /// run; everything without.
    pub limits: Option<nex_fence::Limits>,
}

/// `program`, within `limits` when there are some.
fn process(program: &Path, limits: Option<&nex_fence::Limits>) -> Result<Process, String> {
    match limits {
        Some(l) => l.command(program),
        None => Ok(Process::new(program)),
    }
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
    /// Breakpoints by file.
    pub breakpoints: BTreeMap<PathBuf, Vec<SourceBreakpoint>>,
    /// Watch expressions, evaluated at each stop.
    pub watches: Vec<String>,
    /// Which exceptions to stop on, by [`ExceptionFilter::id`]; the
    /// adapter's defaults for those not named.
    pub exceptions: BTreeMap<String, ExceptionChoice>,
}

/// A kind of exception the adapter can stop on
/// (`ExceptionBreakpointsFilter` of the protocol).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExceptionFilter {
    pub id: String,
    pub label: String,
    pub description: String,
    /// On when the user chose nothing.
    pub default: bool,
    /// Takes a condition, and what the adapter says of it.
    pub conditions: bool,
    pub condition_hint: String,
}

/// What the user chose for an [`ExceptionFilter`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExceptionChoice {
    pub on: bool,
    /// Empty for none.
    pub condition: String,
}

/// The exception a thread stopped on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExceptionInfo {
    /// Its type, as `ValueError`.
    pub name: String,
    pub message: String,
    /// The stack trace the adapter gives, or empty.
    pub trace: String,
}

/// A thread of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub id: i64,
    pub name: String,
    pub stopped: bool,
}

/// A breakpoint on a line (`SourceBreakpoint` of the protocol).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceBreakpoint {
    /// 1-based.
    pub line: usize,
    /// Stop only when this expression is true.
    pub condition: Option<String>,
    /// Stop only when the hit count meets this: `5` (from the 5th hit
    /// on), `>5`, `>=5`, `<5`, `<=5`, `==5`, `%5` (every 5th).
    pub hit_condition: Option<String>,
    /// A logpoint: write this message instead of stopping; `{expression}`
    /// parts are evaluated.
    pub log_message: Option<String>,
}

impl SourceBreakpoint {
    /// A plain breakpoint on `line` (1-based).
    pub fn at(line: usize) -> Self {
        SourceBreakpoint {
            line,
            ..Default::default()
        }
    }
}

/// What the adapter does itself (the rest is done by the session).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub conditional_breakpoints: bool,
    pub hit_conditional_breakpoints: bool,
    pub log_points: bool,
    pub set_variable: bool,
    pub set_expression: bool,
    /// Can stop when a value changes.
    pub data_breakpoints: bool,
    pub read_memory: bool,
    pub write_memory: bool,
    pub disassemble: bool,
    pub instruction_breakpoints: bool,
    /// Can step a single machine instruction.
    pub step_instructions: bool,
}

/// A watch expression and its value in the selected frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Watch {
    pub expression: String,
    /// The value (named by the expression), or why it has none.
    pub result: Result<Variable, String>,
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
    Breakpoints(PathBuf, Vec<SourceBreakpoint>),
    /// The watch expressions changed: they are evaluated now when stopped,
    /// and at each stop and change of frame.
    Watches(Vec<String>),
    /// Show the scopes of another stack frame.
    Frame(i64),
    /// The children of a variable.
    Expand(i64),
    /// Evaluate an expression in the selected frame (the console).
    Evaluate(String),
    /// Select another thread, by its id.
    Thread(i64),
    /// Which exceptions to stop on changed.
    Exceptions(BTreeMap<String, ExceptionChoice>),
    /// Give a variable another value (an expression of the program's
    /// language).
    SetVariable {
        /// The reference of the scope or variable it is in.
        container: i64,
        name: String,
        evaluate_name: Option<String>,
        value: String,
    },
    /// Assign to an expression (a watch).
    SetExpression {
        expression: String,
        value: String,
    },
    /// Step over, and into, one machine instruction.
    NextInstruction,
    StepInstruction,
    /// Stop when a value changes, or is read.
    WatchData(DataTarget, Access),
    /// Take a data breakpoint away, by its key.
    UnwatchData(u64),
    /// Read memory at an address or an expression.
    Memory {
        at: String,
        /// The reference `at` had, when it need not be worked out again.
        reference: Option<String>,
        offset: i64,
        count: usize,
    },
    WriteMemory(u64, Vec<u8>),
    /// The instructions around an address or an expression: how many
    /// below it, and from it on.
    Disassemble {
        at: String,
        before: usize,
        after: usize,
    },
    /// The breakpoints on instructions changed.
    InstructionBreakpoints(Vec<u64>),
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
    /// The address of the instruction it is at.
    pub pointer: Option<u64>,
}

/// A variable (or a scope, which has children only).
#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub kind: Option<String>,
    /// Non-zero when it has children (`variablesReference`).
    pub reference: i64,
    /// The expression that reads it, when the adapter gives one.
    pub evaluate_name: Option<String>,
    /// The adapter says that it cannot be changed.
    pub read_only: bool,
    /// The adapter's reference to its memory: for a pointer, what it
    /// points to.
    pub memory: Option<String>,
}

impl Variable {
    /// Reads a variable of the protocol; its value is in `value`, or in
    /// `result` for an evaluated expression.
    fn read(v: &Value, name: &str, value: &str) -> Variable {
        let read_only = v
            .pointer("/presentationHint/attributes")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x == "readOnly" || x == "constant"));
        Variable {
            name: name.to_string(),
            value: v[value].as_str().unwrap_or("").to_string(),
            kind: v["type"].as_str().map(str::to_string),
            reference: v["variablesReference"].as_i64().unwrap_or(0),
            evaluate_name: v["evaluateName"]
                .as_str()
                .filter(|e| !e.is_empty())
                .map(str::to_string),
            read_only,
            memory: v["memoryReference"]
                .as_str()
                .filter(|m| !m.is_empty())
                .map(str::to_string),
        }
    }
}

/// What the session tells the UI.
#[derive(Debug, Clone)]
pub enum Update {
    /// Started; the adapter's capabilities.
    Running,
    /// The selected thread is stopped (breakpoint, step, pause,
    /// exception), or a stopped thread was selected.
    Stopped {
        reason: String,
        thread: i64,
        frames: Vec<Frame>,
        /// The frame shown: the first whose source there is, else the
        /// first.
        frame: Option<i64>,
        /// The scopes of that frame, with their variables.
        scopes: Vec<(Variable, Vec<Variable>)>,
        exception: Option<ExceptionInfo>,
        /// The value a data breakpoint stopped on: `count: 3 → 4`.
        changed: Option<String>,
    },
    /// The threads of the program, and the selected one.
    Threads(Vec<Thread>, i64),
    /// The kinds of exceptions the adapter can stop on.
    ExceptionFilters(Vec<ExceptionFilter>),
    /// The scopes of the same frame again, after a value changed.
    Refreshed(i64, Vec<(Variable, Vec<Variable>)>),
    /// A value could not be changed, and why.
    NotSet(String),
    /// A data breakpoint could not be set or removed, and why.
    NotWatched(String),
    DataBreakpoints(Vec<DataBreakpoint>),
    /// What was read, or why nothing was.
    Memory(Result<Memory, String>),
    /// Memory read before may be another now.
    MemoryChanged,
    /// The instructions around an address, and the address.
    Disassembly(Result<(u64, Vec<Instruction>), String>),
    /// Which breakpoints on instructions are set.
    InstructionBreakpoints(Vec<(u64, bool)>),
    /// The scopes of another frame.
    Scopes(i64, Vec<(Variable, Vec<Variable>)>),
    /// The children of a variable.
    Children(i64, Vec<Variable>),
    /// Program output, or a message of the session.
    Output(String, String),
    /// Which breakpoints the adapter accepted, by file (1-based lines).
    Verified(PathBuf, Vec<(usize, bool)>),
    /// What the adapter does itself (after `initialize`).
    Capabilities(Capabilities),
    /// The values of the watch expressions.
    Watches(Vec<Watch>),
    /// The adapter asks for another session (`startDebugging`, as
    /// js-debug does for each process it debugs): start it beside this one.
    Child(Box<SessionStart>),
    /// The session ended, with why if it failed.
    Ended(Option<String>),
}

pub(crate) enum In {
    Ui(Command),
    Event(String, Value),
    Reverse(i64, String, Value),
    /// The answer to a `threads` request made while the program runs.
    Threads(Result<Vec<(i64, String)>, String>),
    Closed,
}

type Pending = Arc<Mutex<HashMap<i64, Sender<Result<Value, String>>>>>;

/// A connection to an adapter.
pub struct Connection {
    writer: Mutex<Box<dyn Write + Send>>,
    seq: Mutex<i64>,
    pending: Pending,
    child: Option<Child>,
    /// What runs on a server for it.
    there: Vec<there::Process>,
    /// The last the adapter wrote to its error output.
    said: Said,
}

/// The last lines of an error output.
pub(crate) type Said = Arc<Mutex<Vec<String>>>;

/// Passes the error output of an adapter on as output of the session.
pub(crate) fn follow_errors(from: impl Read + Send + 'static, tx: Sender<In>, said: Said) {
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            if line.starts_with("Warning: Permanently added") {
                continue; // ssh, of a new server
            }
            if let Ok(mut s) = said.lock() {
                if s.len() == 5 {
                    s.remove(0);
                }
                s.push(line.clone());
            }
            let _ = tx.send(In::Event(
                "output".into(),
                json!({"category": "stderr", "output": format!("{line}\n")}),
            ));
        }
    });
}

/// `e`, with what the adapter said last.
pub(crate) fn with_said(e: String, said: &Said) -> String {
    // its last words may still be on the way
    std::thread::sleep(Duration::from_millis(100));
    let said = said.lock().map(|s| s.join("\n")).unwrap_or_default();
    if said.trim().is_empty() {
        e
    } else {
        format!("{e}\n{said}")
    }
}

impl Connection {
    /// Starts or connects to the adapter; incoming events and reverse
    /// requests go to `tx`.
    fn open(start: &AdapterStart, tx: Sender<In>) -> Result<Connection, String> {
        let said = Said::default();
        if let Some(server) = &start.server {
            let (reader, writer, there) = there::open(server, start, &tx, &said)?;
            return Ok(Self::over(reader, writer, tx, None, there, said));
        }
        let mut child = None;
        if let Some(program) = &start.program {
            let mut cmd = process(program, start.limits.as_ref())?;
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
            follow_errors(err, tx.clone(), said.clone());
        }
        Ok(Self::over(reader, writer, tx, child, Vec::new(), said))
    }

    /// The connection over an open pair of streams.
    fn over(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        tx: Sender<In>,
        child: Option<Child>,
        there: Vec<there::Process>,
        said: Said,
    ) -> Connection {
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
        Connection {
            writer: Mutex::new(writer),
            seq: Mutex::new(0),
            pending,
            child,
            there,
            said,
        }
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
        if !self.there.is_empty() {
            // an adapter on the standard streams ends with its input
            self.writer = Mutex::new(Box::new(std::io::sink()));
            self.there.clear();
        }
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
    wait_within(rx, command, TIMEOUT)
}

fn wait_within(
    rx: Receiver<Result<Value, String>>,
    command: &str,
    limit: Duration,
) -> Result<Value, String> {
    match rx.recv_timeout(limit) {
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
    /// `adapterID` of `initialize`.
    pub adapter_id: String,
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
        let adapter_id = start.adapter_id.clone();
        std::thread::spawn(move || {
            let send = |u: Update| {
                let _ = utx.send(u);
                wake();
            };
            let result = run(start, tx2, rx, &send);
            send(Update::Ended(result.err()));
        });
        Session {
            adapter_id,
            tx,
            updates: urx,
        }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(In::Ui(cmd));
    }
}

fn variables(conn: &Connection, reference: i64) -> Result<Vec<Variable>, String> {
    variables_within(conn, reference, TIMEOUT)
}

fn variables_within(
    conn: &Connection,
    reference: i64,
    limit: Duration,
) -> Result<Vec<Variable>, String> {
    let rx = conn.start_request("variables", json!({"variablesReference": reference}))?;
    let body = wait_within(rx, "variables", limit)?;
    Ok(body
        .get("variables")
        .and_then(Value::as_array)
        .map(|vs| {
            vs.iter()
                .map(|v| Variable::read(v, v["name"].as_str().unwrap_or(""), "value"))
                .collect()
        })
        .unwrap_or_default())
}

fn scopes(conn: &Connection, frame: i64) -> Result<Vec<(Variable, Vec<Variable>)>, String> {
    scopes_within(conn, frame, TIMEOUT)
}

/// `limit`: how long the variables of a scope may take.
fn scopes_within(
    conn: &Connection,
    frame: i64,
    limit: Duration,
) -> Result<Vec<(Variable, Vec<Variable>)>, String> {
    let body = conn.request("scopes", json!({"frameId": frame}))?;
    let mut out = Vec::new();
    for s in body
        .get("scopes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let scope = Variable::read(s, s["name"].as_str().unwrap_or(""), "value");
        let expensive = s["expensive"].as_bool().unwrap_or(false);
        let vars = if expensive || scope.reference == 0 {
            Vec::new()
        } else {
            variables_within(conn, scope.reference, limit)?
        };
        out.push((scope, vars));
    }
    Ok(out)
}

fn stack(conn: &Connection, paths: &Paths, thread: i64) -> Result<Vec<Frame>, String> {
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
                        .map(|p| paths.here(p)),
                    line: f["line"].as_u64().unwrap_or(0) as usize,
                    pointer: f["instructionPointerReference"]
                        .as_str()
                        .and_then(parse_address),
                })
                .collect()
        })
        .unwrap_or_default())
}

/// The breakpoints the adapter has, by its ids: the file, the line asked for
/// and whether it is set.
type Placed = HashMap<i64, (PathBuf, usize, bool)>;

/// The program's threads (id and name).
fn read_threads(body: &Value) -> Vec<(i64, String)> {
    body["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let id = t["id"].as_i64()?;
            let name = t["name"].as_str().unwrap_or("").to_string();
            Some((id, name))
        })
        .collect()
}

/// The threads of the program, and which are stopped.
#[derive(Default)]
struct Threads {
    list: Vec<(i64, String)>,
    /// All are stopped (`allThreadsStopped`).
    all: bool,
    /// Those said to be stopped, and why.
    stopped: HashMap<i64, String>,
}

impl Threads {
    fn set(&mut self, list: Vec<(i64, String)>) {
        self.stopped
            .retain(|id, _| list.iter().any(|(i, _)| i == id));
        self.list = list;
    }

    fn known(&self, id: i64) -> bool {
        self.list.iter().any(|(i, _)| *i == id)
    }

    fn is_stopped(&self, id: i64) -> bool {
        self.stopped.contains_key(&id) || self.all && self.known(id)
    }

    fn stop(&mut self, id: i64, reason: &str, all: bool) {
        if !self.known(id) {
            self.list.push((id, format!("Thread {id}")));
        }
        self.stopped.insert(id, reason.to_string());
        self.all = all;
    }

    /// Thread `id` goes on, or all do.
    fn resume(&mut self, id: i64, all: bool) {
        if all {
            self.stopped.clear();
        } else {
            if self.all {
                for (i, _) in &self.list {
                    self.stopped.entry(*i).or_insert_with(|| "paused".into());
                }
            }
            self.stopped.remove(&id);
        }
        self.all = false;
    }

    fn update(&self, selected: i64) -> Update {
        Update::Threads(
            self.list
                .iter()
                .map(|(id, name)| Thread {
                    id: *id,
                    name: name.clone(),
                    stopped: self.is_stopped(*id),
                })
                .collect(),
            selected,
        )
    }

    /// The thread to select when `selected` is gone.
    fn or_first(&self, selected: i64) -> i64 {
        match self.list.first() {
            Some((first, _)) if !self.known(selected) => *first,
            _ => selected,
        }
    }
}

/// Asks for the threads without waiting: some adapters answer only once
/// the program stops. The answer comes back as [`In::Threads`], a moment
/// later so that a burst of new threads makes few requests.
fn ask_threads(conn: &Connection, tx: &Sender<In>) -> bool {
    let Ok(rx) = conn.start_request("threads", json!({})) else {
        return false;
    };
    let tx = tx.clone();
    std::thread::spawn(move || {
        let answer = match rx.recv() {
            Ok(r) => r.map(|b| read_threads(&b)),
            Err(e) => Err(e.to_string()),
        };
        std::thread::sleep(Duration::from_millis(100));
        let _ = tx.send(In::Threads(answer));
    });
    true
}

/// The exception thread `thread` stopped on; `event` is the body of its
/// `stopped` event, for adapters without `exceptionInfo`.
fn exception_info(conn: &Connection, asks: bool, thread: i64, event: &Value) -> ExceptionInfo {
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let first = |a: String, b: String| if a.is_empty() { b } else { a };
    let said = first(text(&event["text"]), text(&event["description"]));
    let body = if asks {
        conn.request("exceptionInfo", json!({"threadId": thread}))
            .unwrap_or_default()
    } else {
        Value::Null
    };
    let details = &body["details"];
    let name = first(text(&body["exceptionId"]), text(&details["typeName"]));
    let message = first(text(&body["description"]), text(&details["message"]));
    ExceptionInfo {
        message: first(message, said),
        name,
        trace: text(&details["stackTrace"]),
    }
}

fn exception_filters(caps: &Value) -> Vec<ExceptionFilter> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    caps["exceptionBreakpointFilters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let id = f["filter"].as_str()?.to_string();
            Some(ExceptionFilter {
                label: f["label"].as_str().unwrap_or(&id).to_string(),
                description: text(&f["description"]),
                default: f["default"].as_bool().unwrap_or(false),
                conditions: caps["supportsExceptionFilterOptions"].as_bool() == Some(true)
                    && f["supportsCondition"].as_bool() == Some(true),
                condition_hint: text(&f["conditionDescription"]),
                id,
            })
        })
        .collect()
}

/// The arguments of `setExceptionBreakpoints`.
fn exception_arguments(
    filters: &[ExceptionFilter],
    choices: &BTreeMap<String, ExceptionChoice>,
) -> Value {
    let mut plain = Vec::new();
    let mut options = Vec::new();
    for f in filters {
        let choice = choices.get(&f.id);
        if !choice.map_or(f.default, |c| c.on) {
            continue;
        }
        match choice.map(|c| c.condition.trim()) {
            Some(c) if f.conditions && !c.is_empty() => {
                options.push(json!({"filterId": f.id, "condition": c}));
            }
            _ => plain.push(f.id.clone()),
        }
    }
    let mut args = json!({"filters": plain});
    if !options.is_empty() {
        args["filterOptions"] = json!(options);
    }
    args
}

fn set_exceptions(
    conn: &Connection,
    filters: &[ExceptionFilter],
    choices: &BTreeMap<String, ExceptionChoice>,
    send: &dyn Fn(Update),
) -> Result<(), String> {
    if filters.is_empty() {
        return Ok(());
    }
    let args = exception_arguments(filters, choices);
    let conditions = args.get("filterOptions").is_some();
    let body = conn.request("setExceptionBreakpoints", args)?;
    if !conditions {
        return Ok(());
    }
    // a condition that does not read is told of here
    for b in body["breakpoints"].as_array().into_iter().flatten() {
        if b["verified"].as_bool() == Some(false) {
            if let Some(m) = b["message"].as_str() {
                send(Update::Output("console".into(), format!("{m}\n")));
            }
        }
    }
    Ok(())
}

/// Whether an adapter is gdb itself.
pub fn is_gdb(adapter_id: &str) -> bool {
    adapter_id.to_lowercase().contains("gdb")
}

/// `gdb`: the adapter is gdb, whose console sets data breakpoints.
fn capabilities(caps: &Value, gdb: bool) -> Capabilities {
    let flag = |k: &str| caps[k].as_bool() == Some(true);
    Capabilities {
        conditional_breakpoints: flag("supportsConditionalBreakpoints"),
        hit_conditional_breakpoints: flag("supportsHitConditionalBreakpoints"),
        log_points: flag("supportsLogPoints"),
        set_variable: flag("supportsSetVariable"),
        set_expression: flag("supportsSetExpression"),
        data_breakpoints: gdb || flag("supportsDataBreakpoints"),
        read_memory: flag("supportsReadMemoryRequest"),
        write_memory: flag("supportsWriteMemoryRequest"),
        disassemble: flag("supportsDisassembleRequest"),
        instruction_breakpoints: flag("supportsInstructionBreakpoints"),
        step_instructions: flag("supportsSteppingGranularity"),
    }
}

/// Reads the call stack of a stopped thread and tells the UI; the frame
/// shown, and its thread's exception when that is why it stopped.
#[allow(clippy::too_many_arguments)]
fn show_thread(
    conn: &Connection,
    paths: &Paths,
    thread: i64,
    reason: &str,
    frames: Vec<Frame>,
    exception: Option<ExceptionInfo>,
    changed: Option<String>,
    send: &dyn Fn(Update),
) -> Option<i64> {
    // a thread often stops inside a library without source, as where a C++
    // exception is thrown: the frame that called it is shown
    let frame = paths
        .first_with_source(&frames)
        .or(frames.first())
        .map(|f| f.id);
    // where it stopped is shown without them when they take long: CodeLLDB
    // crashes on some classes of C++ and never answers
    let limit = Duration::from_secs(5);
    let scopes = match frame.map(|f| scopes_within(conn, f, limit)) {
        Some(Err(e)) => {
            send(Update::Output("console".into(), format!("{e}\n")));
            Vec::new()
        }
        Some(Ok(s)) => s,
        None => Vec::new(),
    };
    send(Update::Stopped {
        reason: reason.to_string(),
        thread,
        frames,
        frame,
        scopes,
        exception,
        changed,
    });
    frame
}

fn set_breakpoints(
    conn: &Connection,
    paths: &Paths,
    caps: &Capabilities,
    path: &std::path::Path,
    bps: &[SourceBreakpoint],
    placed: &mut Placed,
    send: &dyn Fn(Update),
) -> Result<(), String> {
    let Some(source) = paths.there(path) else {
        return Ok(()); // a file of another computer
    };
    let list: Vec<Value> = bps
        .iter()
        .map(|b| {
            let mut v = json!({"line": b.line});
            if caps.conditional_breakpoints {
                if let Some(c) = &b.condition {
                    v["condition"] = json!(c);
                }
            }
            if caps.hit_conditional_breakpoints {
                if let Some(c) = &b.hit_condition {
                    v["hitCondition"] = json!(c);
                }
            }
            if caps.log_points {
                if let Some(m) = &b.log_message {
                    v["logMessage"] = json!(m);
                }
            }
            v
        })
        .collect();
    let lines: Vec<usize> = bps.iter().map(|b| b.line).collect();
    let body = conn.request(
        "setBreakpoints",
        json!({
            "source": {"path": source, "name": path.file_name().map(|n| n.to_string_lossy())},
            "breakpoints": list,
            "lines": lines,
        }),
    )?;
    placed.retain(|_, (p, _, _)| p != path);
    for (b, bp) in body["breakpoints"]
        .as_array()
        .into_iter()
        .flatten()
        .zip(bps)
    {
        if let Some(id) = b["id"].as_i64() {
            let ok = b["verified"].as_bool().unwrap_or(false);
            placed.insert(id, (path.to_path_buf(), bp.line, ok));
        }
    }
    let verified = body
        .get("breakpoints")
        .and_then(Value::as_array)
        .map(|bs| {
            bs.iter()
                .zip(&lines)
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

/// Whether a hit count meets a hit condition (`5`, `>5`, `>=5`, `<5`,
/// `<=5`, `==5`, `=5`, `%5`). A condition that does not read is met.
pub fn hit_condition_met(condition: &str, hits: u64) -> bool {
    let c = condition.trim();
    let (op, num) = ["==", ">=", "<=", "%", ">", "<", "="]
        .iter()
        .find_map(|op| c.strip_prefix(op).map(|rest| (*op, rest)))
        .unwrap_or((">=", c));
    let Ok(n) = num.trim().parse::<u64>() else {
        return true;
    };
    match op {
        "==" | "=" => hits == n,
        ">" => hits > n,
        "<" => hits < n,
        "<=" => hits <= n,
        "%" => n != 0 && hits.is_multiple_of(n),
        _ => hits >= n,
    }
}

/// Whether an evaluated condition counts as true: not false, zero, null
/// or empty, in the words of the common languages.
pub fn truthy(value: &str) -> bool {
    let v = value.trim();
    !matches!(
        v,
        "" | "false"
            | "False"
            | "FALSE"
            | "0"
            | "0.0"
            | "None"
            | "null"
            | "nil"
            | "undefined"
            | "NULL"
            | "#f"
    )
}

/// The parts of a log message: text, and `{expression}`s to evaluate
/// (`{{` and `}}` are braces).
pub fn log_parts(message: &str) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    let mut text = String::new();
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                text.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                text.push('}');
            }
            '{' => {
                let mut expr = String::new();
                let mut depth = 0;
                for c in chars.by_ref() {
                    match c {
                        '{' => depth += 1,
                        '}' if depth == 0 => break,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    expr.push(c);
                }
                if !text.is_empty() {
                    out.push((false, std::mem::take(&mut text)));
                }
                out.push((true, expr));
            }
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        out.push((false, text));
    }
    out
}

fn evaluate(
    conn: &Connection,
    expr: &str,
    frame: Option<i64>,
    context: &str,
) -> Result<Value, String> {
    let mut args = json!({"expression": expr, "context": context});
    if let Some(f) = frame {
        args["frameId"] = json!(f);
    }
    conn.request("evaluate", args)
}

fn watches(conn: &Connection, list: &[String], frame: Option<i64>) -> Vec<Watch> {
    list.iter()
        .map(|e| Watch {
            expression: e.clone(),
            result: evaluate(conn, e, frame, "watch").map(|b| Variable::read(&b, e, "result")),
        })
        .collect()
}

/// A stop on a breakpoint whose condition, hit count or log message the
/// adapter left to the session: whether to show it (else the session goes
/// on).
fn client_side_stop(
    conn: &Connection,
    caps: &Capabilities,
    breakpoints: &BTreeMap<PathBuf, Vec<SourceBreakpoint>>,
    hits: &mut HashMap<(PathBuf, usize), u64>,
    top: &Frame,
    send: &dyn Fn(Update),
) -> bool {
    let Some(path) = &top.path else {
        return true;
    };
    let Some(bp) = breakpoints
        .get(path)
        .and_then(|bs| bs.iter().find(|b| b.line == top.line))
    else {
        return true;
    };
    if !caps.conditional_breakpoints {
        if let Some(c) = bp.condition.as_deref().filter(|c| !c.trim().is_empty()) {
            match evaluate(conn, c, Some(top.id), "watch") {
                Ok(b) if truthy(b["result"].as_str().unwrap_or("")) => {}
                Ok(_) => return false,
                Err(e) => {
                    send(Update::Output(
                        "console".into(),
                        format!("The condition {c} did not evaluate: {e}\n"),
                    ));
                    return true;
                }
            }
        }
    }
    if !caps.hit_conditional_breakpoints {
        if let Some(c) = bp.hit_condition.as_deref().filter(|c| !c.trim().is_empty()) {
            let n = hits.entry((path.clone(), bp.line)).or_insert(0);
            *n += 1;
            if !hit_condition_met(c, *n) {
                return false;
            }
        }
    }
    if !caps.log_points {
        if let Some(m) = &bp.log_message {
            let mut line = String::new();
            for (is_expr, part) in log_parts(m) {
                if is_expr {
                    match evaluate(conn, &part, Some(top.id), "watch") {
                        Ok(b) => line.push_str(b["result"].as_str().unwrap_or("")),
                        Err(e) => line.push_str(&format!("<{e}>")),
                    }
                } else {
                    line.push_str(&part);
                }
            }
            line.push('\n');
            send(Update::Output("console".into(), line));
            return false;
        }
    }
    true
}

fn set_expression(
    conn: &Connection,
    caps: &Capabilities,
    expression: &str,
    value: &str,
    frame: Option<i64>,
) -> Result<Value, String> {
    if !caps.set_expression {
        return Err("this debug adapter cannot change it".into());
    }
    let mut args = json!({"expression": expression, "value": value});
    if let Some(f) = frame {
        args["frameId"] = json!(f);
    }
    conn.request("setExpression", args)
}

/// Reads the frame's variables and the watches again, after a value
/// changed: others may show the same object.
fn refresh(conn: &Connection, frame: Option<i64>, watch_list: &[String], send: &dyn Fn(Update)) {
    if let Some(f) = frame {
        if let Ok(s) = scopes(conn, f) {
            send(Update::Refreshed(f, s));
        }
    }
    if !watch_list.is_empty() {
        send(Update::Watches(watches(conn, watch_list, frame)));
    }
    send(Update::MemoryChanged);
}

fn run(
    start: SessionStart,
    tx: Sender<In>,
    rx: Receiver<In>,
    send: &dyn Fn(Update),
) -> Result<(), String> {
    let conn = Connection::open(&start.adapter, tx.clone())?;
    let paths = Paths::new(&start.adapter);
    // the programs `runInTerminal` started on a server
    let mut programs: Vec<there::Process> = Vec::new();
    let initialize = conn.request(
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
            "supportsStartDebuggingRequest": true,
            "supportsMemoryReferences": true,
            "supportsMemoryEvent": true,
        }),
    );
    let mut caps = initialize.map_err(|e| with_said(e, &conn.said))?;
    let is_gdb = is_gdb(&start.adapter_id);
    // gdb's console sets data breakpoints, unless the adapter does
    let by_console =
        |caps: &Value| is_gdb && caps["supportsDataBreakpoints"].as_bool() != Some(true);
    let mut abilities = capabilities(&caps, by_console(&caps));
    send(Update::Capabilities(abilities));
    let mut filters = exception_filters(&caps);
    send(Update::ExceptionFilters(filters.clone()));
    let mut breakpoints = start.breakpoints.clone();
    let mut exceptions = start.exceptions.clone();
    // where the adapter has each breakpoint, by its id there
    let mut placed: Placed = HashMap::new();
    let configure = |filters: &[ExceptionFilter], placed: &mut Placed| {
        for (path, bps) in &start.breakpoints {
            if let Err(e) = set_breakpoints(&conn, &paths, &abilities, path, bps, placed, send) {
                send(Update::Output("console".into(), format!("{e}\n")));
            }
        }
        if let Err(e) = set_exceptions(&conn, filters, &start.exceptions, send) {
            send(Update::Output("console".into(), format!("{e}\n")));
        }
    };
    // an adapter that is ready before the launch gets the breakpoints then:
    // gdb before 16 starts the program at once and takes none while it runs
    let mut queued = Vec::new();
    let mut ready = false;
    let early = Instant::now() + Duration::from_millis(150);
    while !ready {
        match rx.recv_timeout(early.saturating_duration_since(Instant::now())) {
            Ok(In::Event(e, _)) if e == "initialized" => ready = true,
            Ok(In::Closed) => return Err("the debug adapter quit while starting".into()),
            Ok(other) => queued.push(other),
            Err(_) => break,
        }
    }
    // Ruby's knows only from the attach request that its files are ours, and
    // refuses breakpoints before it; its program waits for the end of this
    let early = ready && start.adapter_id != "rdbg";
    if early {
        configure(&filters, &mut placed);
    }
    // launch or attach, answered by many adapters only after
    // configurationDone; else the breakpoints go in once `initialized` came
    let request = if start.request == "attach" {
        "attach"
    } else {
        "launch"
    };
    let launched = conn.start_request(request, start.configuration.clone())?;
    // some answer it before they are ready
    let mut answered = false;
    let deadline = Instant::now() + TIMEOUT;
    while !ready {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(In::Event(e, _)) if e == "initialized" => ready = true,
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
        match launched.try_recv() {
            Ok(Err(e)) => return Err(format!("{request}: {e}")),
            Ok(Ok(_)) => answered = true,
            Err(_) => {}
        }
    }
    if !early {
        configure(&filters, &mut placed);
    }
    if caps["supportsConfigurationDoneRequest"].as_bool() == Some(true) {
        match conn.request("configurationDone", json!({})) {
            // gdb before 16, whose program runs already
            Err(e) if e.ends_with(": notStopped") => {}
            r => drop(r?),
        }
    }
    if !answered {
        wait(launched, request)?;
    }
    send(Update::Running);
    let mut data = low_level::DataBreakpoints::default();
    // the call stack last shown
    let mut stack_shown: Vec<Frame> = Vec::new();
    let mut thread = 1i64;
    let mut frame = None;
    let mut threads = Threads::default();
    // the exceptions threads stopped on, since they stopped
    let mut raised: HashMap<i64, ExceptionInfo> = HashMap::new();
    // a `threads` request is on its way, and whether to ask once more
    let mut asking = ask_threads(&conn, &tx);
    let mut ask_again = false;
    let mut watch_list = start.watches.clone();
    let mut hits: HashMap<(PathBuf, usize), u64> = HashMap::new();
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
                    let id = body["threadId"].as_i64().unwrap_or(thread);
                    let reason = body["reason"].as_str().unwrap_or("paused").to_string();
                    let all = body["allThreadsStopped"].as_bool() == Some(true);
                    let mut frames = stack(&conn, &paths, id).unwrap_or_default();
                    // another thread that is stopped and looked at already
                    let looking = id != thread && threads.is_stopped(thread);
                    if reason == "breakpoint" {
                        if let Some(top) = frames.first() {
                            let show = client_side_stop(
                                &conn,
                                &abilities,
                                &breakpoints,
                                &mut hits,
                                top,
                                send,
                            );
                            if !show {
                                match conn.request("continue", json!({"threadId": id})) {
                                    Ok(b) => {
                                        let all = b["allThreadsContinued"].as_bool() != Some(false);
                                        threads.resume(id, all);
                                        if looking && all {
                                            raised.clear();
                                            send(Update::Running);
                                            send(threads.update(thread));
                                        }
                                    }
                                    Err(e) => {
                                        send(Update::Output("console".into(), format!("{e}\n")))
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    if let Ok(b) = conn.request("threads", json!({})) {
                        threads.set(read_threads(&b));
                    }
                    threads.stop(id, &reason, all);
                    if reason == "exception" {
                        let asks = caps["supportsExceptionInfoRequest"].as_bool() == Some(true);
                        raised.insert(id, exception_info(&conn, asks, id, &body));
                    } else {
                        raised.remove(&id);
                    }
                    if looking {
                        send(threads.update(thread));
                        continue;
                    }
                    let keep = body["preserveFocusHint"].as_bool() == Some(true)
                        && id != thread
                        && threads.is_stopped(thread);
                    if keep {
                        frames = stack(&conn, &paths, thread).unwrap_or_default();
                    } else {
                        thread = id;
                    }
                    send(threads.update(thread));
                    let exception = raised.get(&thread).cloned();
                    let changed = data.stopped(&conn, &reason, &body, &frames);
                    stack_shown = frames.clone();
                    frame = show_thread(
                        &conn, &paths, thread, &reason, frames, exception, changed, send,
                    );
                    if !watch_list.is_empty() {
                        send(Update::Watches(watches(&conn, &watch_list, frame)));
                    }
                }
                "continued" => {
                    let id = body["threadId"].as_i64().unwrap_or(thread);
                    let all = body["allThreadsContinued"].as_bool() != Some(false);
                    threads.resume(id, all);
                    raised.retain(|t, _| threads.is_stopped(*t));
                    if !threads.is_stopped(thread) {
                        send(Update::Running);
                    }
                    send(threads.update(thread));
                }
                "thread" => {
                    if body["reason"] == "exited" {
                        if let Some(id) = body["threadId"].as_i64() {
                            threads.list.retain(|(i, _)| *i != id);
                            threads.stopped.remove(&id);
                            thread = threads.or_first(thread);
                            send(threads.update(thread));
                        }
                    } else if asking {
                        ask_again = true;
                    } else {
                        asking = ask_threads(&conn, &tx);
                    }
                }
                "breakpoint" if body["reason"] == "removed" => {
                    if data.removed(body["breakpoint"]["id"].as_i64()) {
                        send(data.update());
                    }
                }
                "memory" => send(Update::MemoryChanged),
                "breakpoint" => {
                    // one that waited for its code to load is set now
                    let b = &body["breakpoint"];
                    let ok = b["verified"].as_bool().unwrap_or(false);
                    let file = b["id"].as_i64().and_then(|id| {
                        let at = placed.get_mut(&id)?;
                        (at.2 != ok).then(|| {
                            at.2 = ok;
                            at.0.clone()
                        })
                    });
                    if let Some(file) = file {
                        let lines = placed
                            .values()
                            .filter(|(p, _, _)| *p == file)
                            .map(|(_, l, ok)| (*l, *ok))
                            .collect();
                        send(Update::Verified(file, lines));
                    }
                }
                "capabilities" => {
                    // as CodeLLDB does once it knows the program's language
                    if let (Some(to), Some(new)) =
                        (caps.as_object_mut(), body["capabilities"].as_object())
                    {
                        to.extend(new.clone());
                    }
                    abilities = capabilities(&caps, by_console(&caps));
                    send(Update::Capabilities(abilities));
                    let new = exception_filters(&caps);
                    if new != filters {
                        filters = new;
                        send(Update::ExceptionFilters(filters.clone()));
                        if let Err(e) = set_exceptions(&conn, &filters, &exceptions, send) {
                            send(Update::Output("console".into(), format!("{e}\n")));
                        }
                    }
                }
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
            In::Threads(answer) => {
                asking = false;
                if let Ok(list) = answer {
                    threads.set(list);
                    thread = threads.or_first(thread);
                    send(threads.update(thread));
                }
                if std::mem::take(&mut ask_again) {
                    asking = ask_threads(&conn, &tx);
                }
            }
            In::Reverse(seq, command, args) => {
                let limits = start.adapter.limits.as_ref();
                let answer = match command.as_str() {
                    "runInTerminal" => match &start.adapter.server {
                        Some(server) => {
                            there::run_in_terminal(server, &args, limits, &tx).map(|(p, pid)| {
                                programs.push(p);
                                json!({"processId": pid})
                            })
                        }
                        None => run_in_terminal(&args, limits),
                    },
                    "startDebugging" => {
                        let mut adapter = start.adapter.clone();
                        if adapter.tcp.is_some() {
                            // a server: the child connects to the running one
                            adapter.program = None;
                        }
                        send(Update::Child(Box::new(SessionStart {
                            adapter_id: start.adapter_id.clone(),
                            adapter,
                            request: args["request"].as_str().unwrap_or("launch").to_string(),
                            configuration: args["configuration"].clone(),
                            breakpoints: breakpoints.clone(),
                            watches: watch_list.clone(),
                            exceptions: exceptions.clone(),
                        })));
                        Ok(json!({}))
                    }
                    _ => Err(format!("{command} is not supported")),
                };
                conn.respond(seq, &command, answer);
            }
            In::Ui(cmd) => {
                let t = json!({"threadId": thread});
                let one = json!({"threadId": thread, "granularity": "instruction"});
                let mut go = |command: &str, args: &Value| {
                    conn.request(command, args.clone()).map(|b| {
                        let all = b["allThreadsContinued"].as_bool() != Some(false);
                        threads.resume(thread, all);
                        raised.retain(|t, _| threads.is_stopped(*t));
                        send(Update::Running);
                        send(threads.update(thread));
                    })
                };
                let result = match cmd {
                    Command::Continue => go("continue", &t),
                    Command::Next => go("next", &t),
                    Command::StepIn => go("stepIn", &t),
                    Command::StepOut => go("stepOut", &t),
                    Command::NextInstruction => go("next", &one),
                    Command::StepInstruction => go("stepIn", &one),
                    Command::WatchData(target, access) => {
                        let console = by_console(&caps);
                        match data.add(&conn, console, target, access, frame, &stack_shown) {
                            Ok(()) => send(data.update()),
                            Err(e) => send(Update::NotWatched(e)),
                        }
                        Ok(())
                    }
                    Command::UnwatchData(key) => {
                        if let Err(e) = data.remove(&conn, by_console(&caps), key) {
                            send(Update::NotWatched(e));
                        }
                        send(data.update());
                        Ok(())
                    }
                    Command::Memory {
                        at,
                        reference,
                        offset,
                        count,
                    } => {
                        let read = match reference {
                            Some(r) => Ok(r),
                            None => low_level::resolve(&conn, &at, frame),
                        }
                        .and_then(|r| low_level::read_memory(&conn, &at, r, offset, count));
                        send(Update::Memory(read));
                        Ok(())
                    }
                    Command::WriteMemory(address, bytes) => {
                        match low_level::write_memory(&conn, address, &bytes) {
                            Ok(()) => refresh(&conn, frame, &watch_list, send),
                            Err(e) => send(Update::NotSet(e)),
                        }
                        data.read_again(&conn, &stack_shown);
                        Ok(())
                    }
                    Command::Disassemble { at, before, after } => {
                        let read = low_level::resolve(&conn, &at, frame).and_then(|r| {
                            let a = parse_address(&r).ok_or("no address")?;
                            low_level::disassemble(&conn, &paths, is_gdb, a, before, after)
                                .map(|list| (a, list))
                        });
                        send(Update::Disassembly(read));
                        Ok(())
                    }
                    Command::InstructionBreakpoints(list) => {
                        low_level::set_instruction_breakpoints(&conn, &list)
                            .map(|set| send(Update::InstructionBreakpoints(set)))
                    }
                    Command::Pause => conn.request("pause", t).map(drop),
                    Command::Breakpoints(path, bps) => {
                        hits.retain(|(p, _), _| *p != path);
                        let r = set_breakpoints(
                            &conn,
                            &paths,
                            &abilities,
                            &path,
                            &bps,
                            &mut placed,
                            send,
                        );
                        if bps.is_empty() {
                            breakpoints.remove(&path);
                        } else {
                            breakpoints.insert(path, bps);
                        }
                        r
                    }
                    Command::Watches(list) => {
                        watch_list = list;
                        if threads.is_stopped(thread) {
                            send(Update::Watches(watches(&conn, &watch_list, frame)));
                        }
                        Ok(())
                    }
                    Command::Frame(id) => {
                        frame = Some(id);
                        let r = scopes(&conn, id).map(|s| send(Update::Scopes(id, s)));
                        if !watch_list.is_empty() {
                            send(Update::Watches(watches(&conn, &watch_list, frame)));
                        }
                        r
                    }
                    Command::Expand(r) => variables(&conn, r).map(|v| send(Update::Children(r, v))),
                    Command::Evaluate(expr) => evaluate(&conn, &expr, frame, "repl").map(|b| {
                        let r = b["result"].as_str().unwrap_or("").to_string();
                        send(Update::Output("result".into(), format!("{r}\n")));
                        // it may have assigned something
                        if threads.is_stopped(thread) {
                            refresh(&conn, frame, &watch_list, send);
                            data.read_again(&conn, &stack_shown);
                        }
                    }),
                    Command::Thread(id) => {
                        thread = id;
                        send(threads.update(thread));
                        if threads.is_stopped(id) {
                            let reason = threads
                                .stopped
                                .get(&id)
                                .cloned()
                                .unwrap_or_else(|| "paused".into());
                            stack(&conn, &paths, id).map(|frames| {
                                let e = raised.get(&id).cloned();
                                stack_shown = frames.clone();
                                frame =
                                    show_thread(&conn, &paths, id, &reason, frames, e, None, send);
                                if !watch_list.is_empty() {
                                    send(Update::Watches(watches(&conn, &watch_list, frame)));
                                }
                            })
                        } else {
                            send(Update::Running);
                            Ok(())
                        }
                    }
                    Command::Exceptions(choices) => {
                        exceptions = choices;
                        set_exceptions(&conn, &filters, &exceptions, send)
                    }
                    Command::SetVariable {
                        container,
                        name,
                        evaluate_name,
                        value,
                    } => {
                        let r = match evaluate_name {
                            _ if abilities.set_variable => conn.request(
                                "setVariable",
                                json!({"variablesReference": container, "name": name,
                                       "value": value}),
                            ),
                            Some(e) => set_expression(&conn, &abilities, &e, &value, frame),
                            None => Err("this debug adapter cannot change it".into()),
                        };
                        match r {
                            Ok(_) => {
                                refresh(&conn, frame, &watch_list, send);
                                data.read_again(&conn, &stack_shown);
                            }
                            Err(e) => send(Update::NotSet(e)),
                        }
                        Ok(())
                    }
                    Command::SetExpression { expression, value } => {
                        match set_expression(&conn, &abilities, &expression, &value, frame) {
                            Ok(_) => {
                                refresh(&conn, frame, &watch_list, send);
                                data.read_again(&conn, &stack_shown);
                            }
                            Err(e) => send(Update::NotSet(e)),
                        }
                        Ok(())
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
/// The adapter asks for it, so it gets no more than the adapter.
fn run_in_terminal(args: &Value, limits: Option<&nex_fence::Limits>) -> Result<Value, String> {
    let argv: Vec<String> = args["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let (program, rest) = argv.split_first().ok_or("no program")?;
    let mut cmd = process(Path::new(program), limits)?;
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

    #[test]
    fn hit_conditions() {
        assert!(!hit_condition_met("3", 2));
        assert!(hit_condition_met("3", 3));
        assert!(hit_condition_met("3", 4));
        assert!(hit_condition_met("==3", 3));
        assert!(!hit_condition_met("==3", 4));
        assert!(hit_condition_met("> 3", 4));
        assert!(!hit_condition_met(">3", 3));
        assert!(hit_condition_met("<3", 2));
        assert!(hit_condition_met("<=3", 3));
        assert!(hit_condition_met("%2", 4));
        assert!(!hit_condition_met("%2", 3));
        assert!(!hit_condition_met("%0", 3));
        assert!(hit_condition_met("oops", 1));
    }

    #[test]
    fn conditions_and_log_messages() {
        assert!(truthy("True"));
        assert!(truthy("42"));
        assert!(!truthy("false"));
        assert!(!truthy(" 0 "));
        assert!(!truthy("None"));
        assert_eq!(
            log_parts("x is {x}, {{literal}} {a[{b}]}"),
            vec![
                (false, "x is ".to_string()),
                (true, "x".to_string()),
                (false, ", {literal} ".to_string()),
                (true, "a[{b}]".to_string()),
            ]
        );
    }
}
