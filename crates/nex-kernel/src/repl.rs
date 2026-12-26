//! The built-in REPL: Python or Node.js run a small driver that reads
//! code as JSON lines and answers with JSON lines (marked with `\x1eNEX`
//! so other writes to the real stdout still show). It keeps one global
//! scope, shows the value of a cell's last expression, as Jupyter does,
//! and needs nothing installed beyond the interpreter.

use crate::kernel::{no_window, sigint, Cmd, Emit, Event, Tail};
use crate::output::Output;
use nex_core::ssh::{quote, Server};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

const MARK: &str = "\u{1e}NEX";

const PYTHON: &str = r#"
import sys, os, json, ast, traceback, time, builtins, getpass, collections
_p = sys.stdout
_in = sys.stdin
_todo = collections.deque()
_cur = [0]
def _send(m):
    m["id"] = _cur[0]
    _p.write("\x1eNEX" + json.dumps(m) + "\n")
    _p.flush()
class _W:
    encoding = "utf-8"
    def __init__(self, n): self.n = n
    def write(self, t):
        if t: _send({"stream": self.n, "text": t})
        return len(t)
    def flush(self): pass
    def isatty(self): return False
sys.stdout = _W("stdout")
sys.stderr = _W("stderr")
def _ask(prompt="", password=False):
    _send({"input": str(prompt), "password": password})
    while True:
        _l = _in.readline()
        if not _l:
            raise EOFError
        _m = json.loads(_l)
        if "input" in _m:
            return _m["input"]
        _todo.append(_l)
class _I:
    encoding = "utf-8"
    def readline(self, size=-1): return _ask() + "\n"
    def __iter__(self): return self
    def __next__(self): return self.readline()
    def isatty(self): return False
sys.stdin = _I()
builtins.input = lambda prompt="": _ask(prompt)
getpass.getpass = lambda prompt="Password: ", stream=None, **k: _ask(prompt, True)
_g = {"__name__": "__main__", "__builtins__": __builtins__}
_n = 0
_send({"ready": True, "info": "Python " + sys.version.split()[0], "pid": os.getpid()})
while True:
    try:
        _line = _todo.popleft() if _todo else _in.readline()
    except KeyboardInterrupt:
        continue
    if not _line:
        break
    _r = json.loads(_line)
    if "code" not in _r:
        continue
    _cur[0] = _r["id"]
    _n += 1
    _ok = True
    _t0 = time.perf_counter()
    try:
        try:
            _t = ast.parse(_r["code"], "<cell>", "exec")
        except SyntaxError as _e:
            _ok = False
            _send({"error": {"ename": "SyntaxError", "evalue": str(_e), "traceback": ["".join(traceback.format_exception_only(type(_e), _e))]}})
            _t = None
        if _t is not None:
            _last = None
            if _t.body and isinstance(_t.body[-1], ast.Expr):
                _last = ast.Expression(_t.body.pop().value)
            exec(compile(_t, "<cell>", "exec"), _g)
            if _last is not None:
                _v = eval(compile(_last, "<cell>", "eval"), _g)
                if _v is not None:
                    _g["_"] = _v
                    _send({"result": repr(_v), "count": _n})
    except BaseException as _e:
        _ok = False
        _tb = _e.__traceback__.tb_next if _e.__traceback__ else None
        _send({"error": {"ename": type(_e).__name__, "evalue": str(_e), "traceback": ["".join(traceback.format_exception(type(_e), _e, _tb))]}})
    _send({"done": True, "ok": _ok, "count": _n, "seconds": time.perf_counter() - _t0})
"#;

const NODE: &str = r#"
const vm = require('vm'), util = require('util'), readline = require('readline');
const out = process.stdout;
let cur = 0, count = 0;
const send = m => { m.id = cur; out.write('\x1eNEX' + JSON.stringify(m) + '\n'); };
const fmt = a => a.map(x => typeof x === 'string' ? x : util.inspect(x)).join(' ') + '\n';
for (const k of ['log', 'info', 'debug', 'dir', 'table']) console[k] = (...a) => send({ stream: 'stdout', text: fmt(a) });
for (const k of ['error', 'warn', 'trace']) console[k] = (...a) => send({ stream: 'stderr', text: fmt(a) });
process.on('uncaughtException', e => send({ stream: 'stderr', text: String((e && e.stack) || e) + '\n' }));
process.on('unhandledRejection', e => send({ stream: 'stderr', text: String((e && e.stack) || e) + '\n' }));
process.on('SIGINT', () => {});
let queue = Promise.resolve();
async function run(req) {
  cur = req.id; count++;
  let ok = true;
  const t0 = performance.now();
  try {
    let v = vm.runInThisContext(req.code, { filename: '<cell>' });
    if (v && typeof v.then === 'function') v = await v;
    if (v !== undefined) send({ result: util.inspect(v), count });
  } catch (e) {
    ok = false;
    send({ error: { ename: (e && e.name) || 'Error', evalue: (e && e.message) || String(e), traceback: [String((e && e.stack) || e)] } });
  }
  send({ done: true, ok, count, seconds: (performance.now() - t0) / 1000 });
}
readline.createInterface({ input: process.stdin }).on('line', l => { if (JSON.parse(l).code !== undefined) queue = queue.then(() => run(JSON.parse(l))); });
send({ ready: true, info: 'Node.js ' + process.version, pid: process.pid });
"#;

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    server: Option<&Server>,
    program: &str,
    language: &str,
    env: BTreeMap<String, String>,
    cwd: Option<PathBuf>,
    limits: Option<nex_fence::Limits>,
    cmds: Receiver<Cmd>,
    emit: Emit,
) {
    let args: &[&str] = if language == "python" {
        &["-u", "-c", PYTHON]
    } else {
        &["-e", NODE]
    };
    let mut cmd = match server {
        Some(s) => {
            let words: Vec<String> = args.iter().map(|a| quote(a)).collect();
            let script = format!(
                "PYTHONIOENCODING=utf-8 exec {} {}",
                quote(program),
                words.join(" ")
            );
            let dir = cwd.as_ref().map(|d| d.to_string_lossy());
            crate::remote::command(s, dir.as_deref(), &script, limits.as_ref())
        }
        None => {
            let mut cmd = match crate::kernel::command(program, limits.as_ref()) {
                Ok(c) => c,
                Err(e) => {
                    return emit.send(Event::Died {
                        message: format!("Cannot start {program}: {e}"),
                    })
                }
            };
            cmd.args(args).envs(&env).env("PYTHONIOENCODING", "utf-8");
            if let Some(d) = &cwd {
                cmd.current_dir(d);
            }
            cmd
        }
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            emit.send(Event::Died {
                message: format!("Cannot start {program}: {e}"),
            });
            return;
        }
    };
    // (there, the driver tells its own)
    let pid = Arc::new(AtomicU64::new(match server {
        Some(_) => 0,
        None => child.id() as u64,
    }));
    let current = Arc::new(AtomicU64::new(0));
    let tail = Tail::default();
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        return;
    };
    // stderr: the driver's own errors, and writes past sys.stderr
    {
        let (emit, current, tail) = (emit.clone(), current.clone(), tail.clone());
        std::thread::spawn(move || {
            let mut r = BufReader::new(stderr);
            let mut buf = [0u8; 4096];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                tail.push(&text);
                let exec = current.load(Ordering::Relaxed);
                if exec > 0 {
                    emit.send(Event::Output {
                        exec,
                        parent: String::new(),
                        display: None,
                        output: Output::Stream {
                            name: "stderr".into(),
                            text,
                        },
                    });
                }
            }
        });
    }
    // stdout: the driver's messages
    let reader = {
        let (emit, current, pid) = (emit.clone(), current.clone(), pid.clone());
        let far = server.is_some();
        let tail = tail.clone();
        let program = program.to_string();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match r.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                match line.strip_prefix(MARK) {
                    Some(m) => {
                        if let Ok(v) = serde_json::from_str::<Value>(m) {
                            if let Some(p) = v["pid"].as_u64().filter(|_| far) {
                                pid.store(p, Ordering::Relaxed);
                            }
                            if let Some(e) = event(&v) {
                                if let Event::Output { exec, .. } = &e {
                                    // stray writes belong to the run that writes
                                    current.store(*exec, Ordering::Relaxed);
                                }
                                if matches!(e, Event::Done { .. }) {
                                    current.store(0, Ordering::Relaxed);
                                    emit.send(e);
                                    emit.send(Event::Busy(false));
                                } else {
                                    emit.send(e);
                                }
                            }
                        }
                    }
                    None => {
                        let exec = current.load(Ordering::Relaxed);
                        if exec > 0 {
                            emit.send(Event::Output {
                                exec,
                                parent: String::new(),
                                display: None,
                                output: Output::Stream {
                                    name: "stdout".into(),
                                    text: line.clone(),
                                },
                            });
                        }
                    }
                }
            }
            // give stderr a moment to be read
            std::thread::sleep(std::time::Duration::from_millis(100));
            let why = tail.get();
            emit.send(Event::Died {
                message: if why.is_empty() {
                    format!("{program} stopped")
                } else {
                    format!("{program} stopped:\n{why}")
                },
            });
        })
    };
    for c in cmds {
        match c {
            Cmd::Execute { exec, code } => {
                let line = json!({"id": exec, "code": code}).to_string() + "\n";
                // the driver runs them in turn: the current run is the one
                // whose messages come (stray writes go to the first queued)
                if current.load(Ordering::Relaxed) == 0 {
                    current.store(exec, Ordering::Relaxed);
                }
                emit.send(Event::Busy(true));
                if stdin
                    .write_all(line.as_bytes())
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
            Cmd::Input(text) => {
                let line = json!({ "input": text }).to_string() + "\n";
                let sent = stdin.write_all(line.as_bytes());
                if sent.and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
            // widgets need a Jupyter kernel
            Cmd::Comm { .. } => emit.send(Event::CommDone),
            Cmd::Interrupt => {
                let pid = pid.load(Ordering::Relaxed);
                let stopped = match server {
                    Some(_) if pid == 0 => false,
                    Some(s) => nex_core::ssh::run(s, &format!("kill -INT {pid}")).is_ok(),
                    None => sigint(pid as u32),
                };
                if !stopped {
                    emit.send(Event::Output {
                        exec: current.load(Ordering::Relaxed),
                        parent: String::new(),
                        display: None,
                        output: Output::Stream {
                            name: "stderr".into(),
                            text: "The built-in REPL cannot be interrupted here: restart it instead.\n".into(),
                        },
                    });
                }
            }
            Cmd::Shutdown => break,
        }
    }
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
}

/// An event from a driver's message.
fn event(v: &Value) -> Option<Event> {
    let exec = v["id"].as_u64().unwrap_or(0);
    if v["ready"].as_bool() == Some(true) {
        return Some(Event::Ready {
            info: v["info"].as_str().unwrap_or("").to_string(),
        });
    }
    if let Some(name) = v["stream"].as_str() {
        return Some(Event::Output {
            exec,
            parent: String::new(),
            display: None,
            output: Output::Stream {
                name: name.to_string(),
                text: v["text"].as_str().unwrap_or("").to_string(),
            },
        });
    }
    if let Some(prompt) = v["input"].as_str() {
        return Some(Event::Input {
            exec,
            prompt: prompt.to_string(),
            password: v["password"].as_bool().unwrap_or(false),
        });
    }
    if let Some(r) = v["result"].as_str() {
        return Some(Event::Output {
            exec,
            parent: String::new(),
            display: None,
            output: Output::plain(r, v["count"].as_u64()),
        });
    }
    if v["error"].is_object() {
        let mut e = v["error"].clone();
        e["output_type"] = json!("error");
        return Some(Event::Output {
            exec,
            parent: String::new(),
            display: None,
            output: Output::from_json(&e)?,
        });
    }
    if v["done"].as_bool() == Some(true) {
        return Some(Event::Done {
            exec,
            ok: v["ok"].as_bool().unwrap_or(true),
            count: v["count"].as_u64(),
            seconds: v["seconds"].as_f64().map(|s| s as f32),
        });
    }
    None
}
