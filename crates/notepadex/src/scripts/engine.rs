//! The Lua interpreter of NPP Plug-Ins > Lua Scripts, on a thread of its own.
//!
//! Scripts never touch the app: what they ask for (`npp.open`,
//! `editor:insert`...) goes to the window's thread as a [`FromWorker::Call`]
//! and the script waits for the [`ToWorker::Reply`]. So a long script
//! leaves the window usable, can wait for an answer from the user, and can
//! be stopped.
//!
//! While a script waits it still handles events that need an answer
//! (`beforesave`): the reply it waits for may depend on them, as when it
//! runs File > Save itself.

use mlua::{HookTriggers, Lua, MultiValue, Table, Value, VmState};
use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PRELUDE: &str = include_str!("prelude.lua");
/// How often a running script looks whether it is to stop.
const HOOK_INSTRUCTIONS: u32 = 10_000;
/// More memory than this is a runaway script, not a big document.
const MEMORY_LIMIT: usize = 1 << 30;
/// The error `os.exit()` raises: the script ends, NotepadEX does not.
const EXIT: &str = "\u{1}exit";
/// Tables deeper than this are not passed on (they may hold themselves).
const MAX_DEPTH: usize = 16;

/// A value passed between a script and the app.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Val {
    #[default]
    Nil,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    List(Vec<Val>),
    Map(Vec<(String, Val)>),
}

impl From<usize> for Val {
    fn from(n: usize) -> Val {
        Val::Int(n as i64)
    }
}

impl From<u64> for Val {
    fn from(n: u64) -> Val {
        Val::Int(n as i64)
    }
}

impl From<bool> for Val {
    fn from(b: bool) -> Val {
        Val::Bool(b)
    }
}

impl From<String> for Val {
    fn from(s: String) -> Val {
        Val::Str(s)
    }
}

impl From<&str> for Val {
    fn from(s: &str) -> Val {
        Val::Str(s.to_string())
    }
}

/// What to run.
#[derive(Debug, Clone)]
pub enum Job {
    /// A script: the name errors show, its text, and the folder `require`
    /// looks in first.
    Script {
        name: String,
        text: String,
        dir: Option<PathBuf>,
    },
    /// A line typed in the console.
    Console(String),
}

pub enum ToWorker {
    Run(Job),
    /// Something happened: the handlers of `npp.on(name, ...)` run. With an
    /// id the app waits for [`FromWorker::EventDone`].
    Event {
        name: &'static str,
        args: Vec<Val>,
        sync: Option<u64>,
    },
    Reply(Result<Val, String>),
    /// Forget every event handler and timer.
    Reset,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Input,
    Output,
    Error,
}

/// Why something of a script's runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A script or a console line.
    Job,
    Event,
    /// An event the app waits for.
    SyncEvent,
    Timer,
}

#[derive(Debug)]
pub enum FromWorker {
    Call {
        op: String,
        args: Vec<Val>,
    },
    Print(Kind, String),
    /// A script, a console line, handlers or a timer start and end.
    Begin(Why),
    End,
    EventBegin(u64),
    EventDone(u64),
    /// The events that have handlers now, and how many timers run.
    Handlers(HashSet<String>, usize),
}

/// What both threads look at.
#[derive(Default)]
pub struct Shared {
    /// The running script is to stop.
    pub stop: AtomicBool,
    /// The app is taking messages right now: no need to wake it.
    pub serving: AtomicBool,
    /// Events up to this id are not waited for any more.
    pub cancelled: AtomicU64,
}

/// The app's end of the interpreter.
pub struct Engine {
    tx: Sender<ToWorker>,
    pub rx: Receiver<FromWorker>,
    pub shared: Arc<Shared>,
}

impl Engine {
    /// Starts the interpreter. `wake` is called when it has something for
    /// the app; `scripts` is the folder `require` looks in.
    pub fn start(scripts: PathBuf, wake: impl Fn() + Send + 'static) -> std::io::Result<Engine> {
        let (tx, worker_rx) = channel();
        let (worker_tx, rx) = channel();
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        std::thread::Builder::new()
            .name("lua".into())
            .stack_size(8 << 20)
            .spawn(move || {
                let w = Rc::new(Worker {
                    rx: worker_rx,
                    tx: worker_tx,
                    wake: Box::new(wake),
                    shared: s,
                    pending: RefCell::default(),
                    quit: Cell::new(false),
                    depth: Cell::new(0),
                });
                if let Err(e) = w.clone().main(scripts) {
                    w.send(FromWorker::Print(
                        Kind::Error,
                        format!("Lua could not start: {e}"),
                    ));
                }
            })?;
        Ok(Engine { tx, rx, shared })
    }

    pub fn send(&self, m: ToWorker) {
        // a worker that is gone has nothing left to run
        let _ = self.tx.send(m);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.stop.store(true, SeqCst);
        self.send(ToWorker::Quit);
    }
}

struct Worker {
    rx: Receiver<ToWorker>,
    tx: Sender<FromWorker>,
    wake: Box<dyn Fn()>,
    shared: Arc<Shared>,
    /// Came while a script was running: next.
    pending: RefCell<VecDeque<ToWorker>>,
    quit: Cell<bool>,
    /// How many runs are inside each other (an event during a script).
    depth: Cell<usize>,
}

fn stopped() -> mlua::Error {
    mlua::Error::runtime("the script was stopped")
}

impl Worker {
    fn send(&self, m: FromWorker) {
        let _ = self.tx.send(m);
        if !self.shared.serving.load(SeqCst) {
            (self.wake)();
        }
    }

    fn main(self: Rc<Self>, scripts: PathBuf) -> mlua::Result<()> {
        let lua = Lua::new();
        lua.set_memory_limit(MEMORY_LIMIT)?;
        let shared = self.shared.clone();
        lua.set_global_hook(
            HookTriggers::new().every_nth_instruction(HOOK_INSTRUCTIONS),
            move |_, _| {
                if shared.stop.load(SeqCst) {
                    Err(stopped())
                } else {
                    Ok(VmState::Continue)
                }
            },
        )?;
        let api = self.setup(&lua, &scripts)?;
        while !self.quit.get() {
            let next = self.pending.borrow_mut().pop_front();
            let msg = match next {
                Some(m) => Some(m),
                None => match self.next_timer(&api) {
                    // a timer is due when nothing comes before it
                    Some(wait) => match self.rx.recv_timeout(wait) {
                        Ok(m) => Some(m),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    },
                    None => match self.rx.recv() {
                        Ok(m) => Some(m),
                        Err(_) => break,
                    },
                },
            };
            match msg {
                Some(m) => self.handle(&lua, &api, m),
                None => {
                    self.run(Why::Timer, || {
                        api.get::<mlua::Function>("run_timers")?.call::<()>(())
                    });
                    self.tell_handlers(&api);
                }
            }
        }
        Ok(())
    }

    fn next_timer(&self, api: &Table) -> Option<Duration> {
        let ms = api
            .get::<mlua::Function>("next_timer")
            .and_then(|f| f.call::<Option<f64>>(()))
            .ok()
            .flatten()?;
        Some(Duration::from_secs_f64((ms / 1000.0).clamp(0.0, 86_400.0)))
    }

    fn handle(&self, lua: &Lua, api: &Table, m: ToWorker) {
        match m {
            ToWorker::Run(job) => {
                self.run(Why::Job, || self.job(lua, api, job));
                self.tell_handlers(api);
            }
            ToWorker::Event { name, args, sync } => self.event(lua, api, name, args, sync),
            ToWorker::Reset => {
                self.run(Why::Event, || {
                    api.get::<mlua::Function>("reset")?.call::<()>(())
                });
                self.tell_handlers(api);
            }
            // nobody waits for it any more
            ToWorker::Reply(_) => {}
            ToWorker::Quit => self.quit.set(true),
        }
    }

    /// Runs something of the script's, and shows its error.
    fn run(&self, why: Why, f: impl FnOnce() -> mlua::Result<()>) {
        self.send(FromWorker::Begin(why));
        self.depth.set(self.depth.get() + 1);
        if let Err(e) = f() {
            let text = error_text(&e);
            if !text.contains(EXIT) {
                self.send(FromWorker::Print(Kind::Error, text));
            }
        }
        self.depth.set(self.depth.get() - 1);
        if self.depth.get() == 0 && !self.quit.get() {
            self.shared.stop.store(false, SeqCst);
        }
        self.send(FromWorker::End);
    }

    fn job(&self, lua: &Lua, api: &Table, job: Job) -> mlua::Result<()> {
        match job {
            Job::Script { name, text, dir } => {
                api.get::<mlua::Function>("begin_script")?
                    .call::<()>((name.as_str(), dir.map(|d| d.display().to_string())))?;
                // a "#!" line, as the lua program allows
                let text = match text.strip_prefix("#!") {
                    Some(_) => format!("--{text}"),
                    None => text,
                };
                lua.load(text)
                    .set_name(format!("@{name}"))
                    .set_mode(mlua::chunk::ChunkMode::Text)
                    .exec()
            }
            Job::Console(line) => {
                let line = line.trim();
                let line = line.strip_prefix('=').unwrap_or(line);
                // an expression shows its value
                let f = lua
                    .load(format!("return {line}"))
                    .set_name("=console")
                    .into_function()
                    .or_else(|_| lua.load(line).set_name("=console").into_function())?;
                let values: MultiValue = f.call(())?;
                if !values.is_empty() {
                    api.get::<mlua::Function>("show")?.call::<()>(values)?;
                }
                Ok(())
            }
        }
    }

    fn event(&self, lua: &Lua, api: &Table, name: &str, args: Vec<Val>, sync: Option<u64>) {
        if let Some(id) = sync {
            if id <= self.shared.cancelled.load(SeqCst) {
                return;
            }
            self.send(FromWorker::EventBegin(id));
        }
        let why = if sync.is_some() {
            Why::SyncEvent
        } else {
            Why::Event
        };
        self.run(why, || {
            let args = args
                .iter()
                .map(|v| to_lua(lua, v))
                .collect::<mlua::Result<Vec<_>>>()?;
            api.get::<mlua::Function>("dispatch")?
                .call::<()>((name, MultiValue::from_vec(args)))
        });
        self.tell_handlers(api);
        if let Some(id) = sync {
            self.send(FromWorker::EventDone(id));
        }
    }

    fn tell_handlers(&self, api: &Table) {
        let told = api
            .get::<mlua::Function>("events")
            .and_then(|f| f.call::<(Vec<String>, usize)>(()));
        if let Ok((names, timers)) = told {
            self.send(FromWorker::Handlers(names.into_iter().collect(), timers));
        }
    }

    /// Waits for the reply to a call, or until `until` (`npp.sleep`),
    /// handling the events that cannot wait.
    fn wait(&self, lua: &Lua, until: Option<Instant>) -> mlua::Result<Result<Val, String>> {
        loop {
            let m = match until {
                None => self.rx.recv().map_err(|_| stopped())?,
                Some(end) => {
                    if self.shared.stop.load(SeqCst) {
                        return Err(stopped());
                    }
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Ok(Ok(Val::Nil));
                    }
                    match self.rx.recv_timeout(left.min(Duration::from_millis(50))) {
                        Ok(m) => m,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => return Err(stopped()),
                    }
                }
            };
            match m {
                ToWorker::Reply(r) if until.is_none() => return Ok(r),
                ToWorker::Reply(_) => {}
                ToWorker::Event {
                    name,
                    args,
                    sync: Some(id),
                } => {
                    let api: Table = lua.named_registry_value("notepadex")?;
                    self.event(lua, &api, name, args, Some(id));
                }
                ToWorker::Quit => {
                    self.quit.set(true);
                    return Err(stopped());
                }
                other => self.pending.borrow_mut().push_back(other),
            }
        }
    }

    /// The functions of the prelude, and what it needs from here.
    fn setup(self: &Rc<Self>, lua: &Lua, scripts: &std::path::Path) -> mlua::Result<Table> {
        let host = lua.create_table()?;
        let w = self.clone();
        // call(op, ...) -> true, value | false, message
        host.set(
            "call",
            lua.create_function(move |lua, (op, args): (String, MultiValue)| {
                let args = args
                    .iter()
                    .map(|v| from_lua(v, 0))
                    .collect::<Result<Vec<_>, _>>();
                let args = match args {
                    Ok(a) => a,
                    Err(e) => return Ok((false, to_lua(lua, &Val::Str(e))?)),
                };
                w.send(FromWorker::Call { op, args });
                Ok(match w.wait(lua, None)? {
                    Ok(v) => (true, to_lua(lua, &v)?),
                    Err(e) => (false, to_lua(lua, &Val::Str(e))?),
                })
            })?,
        )?;
        let w = self.clone();
        host.set(
            "sleep",
            lua.create_function(move |lua, ms: f64| {
                let ms = Duration::from_secs_f64((ms / 1000.0).clamp(0.0, 86_400.0));
                w.wait(lua, Some(Instant::now() + ms)).map(|_| ())
            })?,
        )?;
        let w = self.clone();
        host.set(
            "print",
            lua.create_function(move |_, (text, error): (mlua::LuaString, bool)| {
                let kind = if error { Kind::Error } else { Kind::Output };
                w.send(FromWorker::Print(kind, text.to_string_lossy()));
                Ok(())
            })?,
        )?;
        let shared = self.shared.clone();
        host.set(
            "stopping",
            lua.create_function(move |_, ()| Ok(shared.stop.load(SeqCst)))?,
        )?;
        let start = Instant::now();
        host.set(
            "clock",
            lua.create_function(move |_, ()| Ok(start.elapsed().as_secs_f64() * 1000.0))?,
        )?;
        host.set("scripts", scripts.display().to_string())?;
        host.set("sep", std::path::MAIN_SEPARATOR_STR)?;
        host.set("version", env!("CARGO_PKG_VERSION"))?;
        host.set("exit", EXIT)?;
        host.set(
            "error_text",
            lua.create_function(|_, e: Value| {
                Ok(match e {
                    Value::Error(e) => error_text(&e),
                    other => other.to_string()?,
                })
            })?,
        )?;
        let api: Table = lua.load(PRELUDE).set_name("=notepadex").call(host)?;
        lua.set_named_registry_value("notepadex", &api)?;
        Ok(api)
    }
}

/// An error as the console shows it: the message with its line first, and
/// the calls that led there without Lua's and NotepadEX's own.
pub fn error_text(e: &mlua::Error) -> String {
    let text = e.to_string();
    let text = text.strip_prefix("runtime error: ").unwrap_or(&text);
    let text = text.strip_prefix("syntax error: ").unwrap_or(text);
    let mut out: Vec<&str> = Vec::new();
    let mut calls = 0;
    let mut traceback = false;
    for line in text.lines() {
        let t = line.trim();
        if t == "stack traceback:" {
            traceback = true;
            continue;
        }
        if traceback {
            let own = ["[C]", "notepadex:", "...", "(...tail"];
            if t.is_empty() || own.iter().any(|p| t.starts_with(p)) {
                continue;
            }
            // the first is where the message says it is
            calls += 1;
            if calls == 1 {
                continue;
            }
        }
        out.push(line);
    }
    out.join("\n").trim_end().to_string()
}

fn to_lua(lua: &Lua, v: &Val) -> mlua::Result<Value> {
    Ok(match v {
        Val::Nil => Value::Nil,
        Val::Bool(b) => Value::Boolean(*b),
        Val::Int(n) => Value::Integer(*n),
        Val::Num(n) => Value::Number(*n),
        Val::Str(s) => Value::String(lua.create_string(s)?),
        Val::List(items) => {
            let t = lua.create_table_with_capacity(items.len(), 0)?;
            for (i, v) in items.iter().enumerate() {
                t.raw_set(i + 1, to_lua(lua, v)?)?;
            }
            Value::Table(t)
        }
        Val::Map(items) => {
            let t = lua.create_table_with_capacity(0, items.len())?;
            for (k, v) in items {
                t.raw_set(k.as_str(), to_lua(lua, v)?)?;
            }
            Value::Table(t)
        }
    })
}

fn from_lua(v: &Value, depth: usize) -> Result<Val, String> {
    Ok(match v {
        Value::Nil => Val::Nil,
        Value::Boolean(b) => Val::Bool(*b),
        Value::Integer(n) => Val::Int(*n),
        // 3.0 is a position as good as 3
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => Val::Int(*n as i64),
        Value::Number(n) => Val::Num(*n),
        Value::String(s) => Val::Str(s.to_string_lossy()),
        Value::Table(_) if depth >= MAX_DEPTH => return Err("the table is nested too deep".into()),
        Value::Table(t) => {
            let n = t.raw_len();
            if n > 0 {
                let mut out = Vec::with_capacity(n);
                for i in 1..=n {
                    let v: Value = t.raw_get(i).map_err(|e| e.to_string())?;
                    out.push(from_lua(&v, depth + 1)?);
                }
                Val::List(out)
            } else {
                let mut out = Vec::new();
                for pair in t.pairs::<Value, Value>() {
                    let (k, v) = pair.map_err(|e| e.to_string())?;
                    if let Value::String(k) = k {
                        out.push((k.to_string_lossy(), from_lua(&v, depth + 1)?));
                    }
                }
                Val::Map(out)
            }
        }
        other => return Err(format!("a {} cannot be used here", other.type_name())),
    })
}

/// The next message, waiting up to `wait` for it.
pub fn next(rx: &Receiver<FromWorker>, wait: Duration) -> Option<FromWorker> {
    match rx.try_recv() {
        Ok(m) => Some(m),
        Err(TryRecvError::Disconnected) => None,
        Err(TryRecvError::Empty) if wait.is_zero() => None,
        Err(TryRecvError::Empty) => rx.recv_timeout(wait).ok(),
    }
}
