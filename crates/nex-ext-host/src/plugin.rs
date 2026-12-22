//! Runs NotepadEX's own plugins: core WebAssembly modules whose only import
//! is `nex.call` (the interface is described in the nex-plugin-api crate).
//!
//! Each plugin runs on a thread of its own, so a slow one never holds the
//! window up. What it asks for comes out of [`Running::next`] as a
//! [`Message::Call`], and the plugin waits until that is answered. The
//! sandbox has no WASI: no files, sockets, clock or environment. Memory,
//! tables and the time an event may take are limited.

use anyhow::{anyhow, bail, ensure, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wasmtime::{
    Caller, Engine, Extern, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc, UpdateDeadline,
};

/// What a plugin may use.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Bytes of memory.
    pub memory: usize,
    /// How long it may compute over one event; waiting for NotepadEX's
    /// answers does not count.
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            memory: 256 << 20,
            time: Duration::from_secs(10),
        }
    }
}

/// The longest JSON a plugin may send at once.
const MAX_CALL: usize = 64 << 20;

/// What comes from a plugin's thread.
pub enum Message {
    /// It was compiled and started.
    Ready,
    /// It asks for something, and waits for [`Answer::send`].
    Call(Vec<u8>, Answer),
    /// The event sent first is dealt with.
    Done,
    /// It stopped, and why. Nothing comes after this.
    Failed(String),
}

/// Where the answer to a call goes.
pub struct Answer(Sender<Vec<u8>>);

impl Answer {
    pub fn send(self, reply: Vec<u8>) {
        let _ = self.0.send(reply);
    }
}

/// A plugin and its thread. Dropping it stops both.
pub struct Running {
    events: Sender<Vec<u8>>,
    messages: Receiver<Message>,
    stop: Arc<AtomicBool>,
}

impl Running {
    /// Compiles and starts `wasm` on a thread. `wake` is called, there,
    /// whenever [`Running::next`] has something.
    pub fn start(
        name: &str,
        wasm: Vec<u8>,
        limits: Limits,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Running> {
        let (events, inbox) = channel::<Vec<u8>>();
        let (tx, messages) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let out = Out {
            tx,
            wake: Arc::new(wake),
        };
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name(format!("plugin {name}"))
            .spawn(move || {
                let run = || -> Result<()> {
                    let mut guest = Guest::new(&wasm, limits, out.clone(), stopped.clone())?;
                    drop(wasm);
                    out.send(Message::Ready);
                    for event in inbox {
                        guest.event(&event)?;
                        out.send(Message::Done);
                    }
                    Ok(())
                };
                if let Err(e) = run() {
                    // nobody listens to a plugin that was dropped
                    if !stopped.load(Ordering::Relaxed) {
                        out.send(Message::Failed(why(&e)));
                    }
                }
            })?;
        Ok(Running {
            events,
            messages,
            stop,
        })
    }

    /// Queues an event, in JSON.
    pub fn send(&self, event: Vec<u8>) {
        // a plugin that stopped has said so
        let _ = self.events.send(event);
    }

    /// What the plugin sent, waiting up to `wait` for it.
    pub fn next(&self, wait: Duration) -> Option<Message> {
        if wait.is_zero() {
            return match self.messages.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
            };
        }
        match self.messages.recv_timeout(wait) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The part of a trap that says something to a person.
fn why(e: &anyhow::Error) -> String {
    match e.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::UnreachableCodeReached) => {
            "It crashed (its log may say why).".to_string()
        }
        Some(t) => format!("It crashed: {t}."),
        None => e.root_cause().to_string(),
    }
}

#[derive(Clone)]
struct Out {
    tx: Sender<Message>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Out {
    fn send(&self, m: Message) {
        if self.tx.send(m).is_ok() {
            (self.wake)();
        }
    }
}

/// How often a running plugin is looked at.
const TICK: Duration = Duration::from_millis(20);

/// The engine of the plugins: its epoch goes up every [`TICK`] while one
/// of them computes, which is when they can be stopped.
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = wasmtime::Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config).expect("wasmtime engine");
        let ticking = engine.clone();
        std::thread::Builder::new()
            .name("plugin clock".into())
            .spawn(move || loop {
                let (count, changed) = &COMPUTING;
                let mut n = count.lock().unwrap_or_else(|e| e.into_inner());
                while *n == 0 {
                    n = changed.wait(n).unwrap_or_else(|e| e.into_inner());
                }
                drop(n);
                std::thread::sleep(TICK);
                ticking.increment_epoch();
            })
            .expect("a thread for the plugins' clock");
        engine
    })
}

/// How many plugins compute now: with none, the clock sleeps.
static COMPUTING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct Computing;

impl Computing {
    fn new() -> Computing {
        *COMPUTING.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        COMPUTING.1.notify_all();
        Computing
    }
}

impl Drop for Computing {
    fn drop(&mut self) {
        *COMPUTING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    }
}

struct State {
    limits: StoreLimits,
    out: Out,
    exports: Option<Exports>,
    /// When the event began, later by the time spent waiting for answers.
    began: Instant,
}

#[derive(Clone)]
struct Exports {
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
}

struct Guest {
    store: Store<State>,
    exports: Exports,
    event: TypedFunc<(u32, u32), ()>,
}

impl Guest {
    fn new(wasm: &[u8], limits: Limits, out: Out, stop: Arc<AtomicBool>) -> Result<Guest> {
        let module = Module::from_binary(engine(), wasm).map_err(|e| anyhow!("{e:#}"))?;
        for i in module.imports() {
            ensure!(
                (i.module(), i.name()) == ("nex", "call"),
                "It imports {}.{}, which plugins do not have. Build it for \
                 wasm32-unknown-unknown, without WASI or wasm-bindgen.",
                i.module(),
                i.name()
            );
        }
        let mut store = Store::new(
            engine(),
            State {
                limits: StoreLimitsBuilder::new()
                    .memory_size(limits.memory)
                    .table_elements(100_000)
                    .memories(1)
                    .instances(1)
                    .build(),
                out,
                exports: None,
                began: Instant::now(),
            },
        );
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(move |ctx| {
            if stop.load(Ordering::Relaxed) {
                return Err(wasmtime::Error::msg("It was stopped."));
            }
            if ctx.data().began.elapsed() > limits.time {
                return Err(wasmtime::Error::msg(format!(
                    "It did not come back within {} seconds and was stopped.",
                    limits.time.as_secs_f32()
                )));
            }
            Ok(UpdateDeadline::Continue(1))
        });
        let mut linker = Linker::new(engine());
        linker
            .func_wrap("nex", "call", host_call)
            .map_err(|e| anyhow!("{e:#}"))?;
        let _computing = Computing::new();
        let instance: Instance = linker
            .instantiate(&mut store, &module)
            .map_err(from_wasmtime)?;
        let missing = |n: &str| {
            anyhow!("It does not export {n}: it is not built with a plugin SDK for API 1.")
        };
        let memory = instance
            .get_export(&mut store, "memory")
            .and_then(Extern::into_memory)
            .ok_or_else(|| missing("memory"))?;
        let alloc = instance
            .get_typed_func(&mut store, "nex_alloc")
            .map_err(|_| missing("nex_alloc"))?;
        let event = instance
            .get_typed_func(&mut store, "nex_event")
            .map_err(|_| missing("nex_event"))?;
        let exports = Exports { memory, alloc };
        store.data_mut().exports = Some(exports.clone());
        Ok(Guest {
            store,
            exports,
            event,
        })
    }

    fn event(&mut self, json: &[u8]) -> Result<()> {
        let _computing = Computing::new();
        self.store.data_mut().began = Instant::now();
        let len = u32::try_from(json.len())?;
        let ptr = self
            .exports
            .alloc
            .call(&mut self.store, len)
            .map_err(from_wasmtime)?;
        self.exports
            .memory
            .write(&mut self.store, ptr as usize, json)
            .map_err(|_| anyhow!("nex_alloc returned memory it does not have."))?;
        self.event
            .call(&mut self.store, (ptr, len))
            .map_err(from_wasmtime)
    }
}

/// Keeps a trap as itself, for [`why`].
fn from_wasmtime(e: wasmtime::Error) -> anyhow::Error {
    match e.downcast_ref::<wasmtime::Trap>() {
        Some(t) => anyhow::Error::new(*t),
        None => anyhow!("{}", e.root_cause()),
    }
}

/// `nex.call`: hands the call out and writes the answer into the plugin.
fn host_call(mut caller: Caller<'_, State>, ptr: u32, len: u32) -> wasmtime::Result<u64> {
    let mut call = || -> Result<u64> {
        let Some(exports) = caller.data().exports.clone() else {
            bail!("It called NotepadEX before it was started.");
        };
        let (start, len) = (ptr as usize, len as usize);
        ensure!(len <= MAX_CALL, "It sent more than 64 MB at once.");
        let json = exports
            .memory
            .data(&caller)
            .get(start..start.saturating_add(len))
            .ok_or_else(|| anyhow!("It sent memory it does not have."))?
            .to_vec();
        let (tx, rx) = channel();
        let asked = Instant::now();
        caller.data().out.send(Message::Call(json, Answer(tx)));
        // dropped without an answer: the plugin is being stopped
        let reply = rx.recv().map_err(|_| anyhow!("It was stopped."))?;
        caller.data_mut().began += asked.elapsed();
        let len = u32::try_from(reply.len())?;
        let at = exports
            .alloc
            .call(&mut caller, len)
            .map_err(from_wasmtime)?;
        exports
            .memory
            .write(&mut caller, at as usize, &reply)
            .map_err(|_| anyhow!("nex_alloc returned memory it does not have."))?;
        Ok(u64::from(at) << 32 | u64::from(len))
    };
    call().map_err(|e| match e.downcast::<wasmtime::Trap>() {
        Ok(t) => t.into(),
        Err(e) => wasmtime::Error::msg(e.to_string()),
    })
}
