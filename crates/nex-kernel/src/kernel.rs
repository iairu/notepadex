//! A running kernel: code goes in, [`Event`]s come out.
//!
//! The kernel runs in threads of its own; [`Kernel::poll`] takes what it
//! has sent since, and the `wake` given to [`Kernel::start`] is called
//! after each event (to draw the window again).

use crate::kernelspec::{KernelSpec, Launch, Place};
use crate::output::Output;
use crate::widgets::Comm;
use nex_core::ssh::Server;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// How many kernels' threads there are.
static RUNNING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Counts a kernel's thread as long as it is there.
struct Counted;

impl Counted {
    fn new() -> Counted {
        *RUNNING.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Counted
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        *RUNNING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        RUNNING.1.notify_all();
    }
}

/// Waits until the kernels that were dropped have ended, at most `limit`:
/// before the program ends, which would leave them running. False: some
/// have not.
pub fn wait_all(limit: Duration) -> bool {
    let running = RUNNING.0.lock().unwrap_or_else(|e| e.into_inner());
    let left = RUNNING.1.wait_timeout_while(running, limit, |n| *n > 0);
    *left.unwrap_or_else(|e| e.into_inner()).0 == 0
}

/// What a kernel tells.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// It started and takes code: what it is (`Python 3.12.1`).
    Ready { info: String },
    /// It runs code (true) or waits (false).
    Busy(bool),
    /// Run `exec` began, as the kernel's `execution_count`.
    Started { exec: u64, count: Option<u64> },
    /// `exec` showed something (0: nobody knows which run).
    Output {
        exec: u64,
        output: Output,
        /// The kernel's name for the request it answers, which an Output
        /// widget may have claimed the outputs of.
        parent: String,
        /// The name `update_display` changes it by.
        display: Option<String>,
    },
    /// What was shown as `display` is `output` now.
    Update { display: String, output: Output },
    /// The outputs of `exec` so far are to be cleared (`clear_output`);
    /// `wait`: not before the next one comes.
    Clear {
        exec: u64,
        parent: String,
        wait: bool,
    },
    /// The code asks for a line of text (`input()`); [`Kernel::input`]
    /// answers.
    Input {
        exec: u64,
        prompt: String,
        password: bool,
    },
    /// News of a widget.
    Comm(Comm),
    /// The kernel has handled what [`Kernel::comm`] sent.
    CommDone,
    /// The kernel looked for on a server (see [`Kernel::find`]).
    Found(KernelSpec),
    /// Run `exec` ended: without an error (`ok`), its count, and the
    /// seconds it took.
    Done {
        exec: u64,
        ok: bool,
        count: Option<u64>,
        seconds: Option<f32>,
    },
    /// It could not start, or it stopped (crashed, or shut down).
    Died { message: String },
}

/// What is asked of a kernel's thread.
#[derive(Debug)]
pub(crate) enum Cmd {
    Execute {
        exec: u64,
        code: String,
    },
    Input(String),
    Comm {
        exec: u64,
        id: String,
        data: Value,
        buffers: Vec<Vec<u8>>,
    },
    Interrupt,
    Shutdown,
}

/// Sends events and wakes the window.
#[derive(Clone)]
pub(crate) struct Emit {
    tx: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Emit {
    pub fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        (self.wake)();
    }
}

/// A started kernel. Dropping it shuts the kernel down.
pub struct Kernel {
    pub spec: KernelSpec,
    tx: Sender<Cmd>,
    events: Receiver<Event>,
}

impl Kernel {
    /// Starts `spec` in folder `cwd` (the document's, on the computer the
    /// kernel runs on).
    pub fn start(
        spec: &KernelSpec,
        cwd: Option<&Path>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Kernel {
        Kernel::start_within(spec, cwd, None, wake)
    }

    /// The same, restricted to `limits` when there are some.
    pub fn start_within(
        spec: &KernelSpec,
        cwd: Option<&Path>,
        limits: Option<nex_fence::Limits>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Kernel {
        let known = spec.clone();
        Kernel::spawn(spec.clone(), cwd, wake, move |cwd, cmds, emit| {
            launch(known, cwd, limits, cmds, emit)
        })
    }

    /// Looks on `server` for a kernel of `language` (the one called `named`
    /// first) and starts it in folder `cwd` there. Which one it is comes as
    /// [`Event::Found`]; [`Kernel::spec`] has no more than the language
    /// until then. It is restricted to `limits` when there are some, and so is
    /// what looks at the project's own Python environment.
    pub fn find(
        server: &Server,
        language: &str,
        named: Option<&str>,
        cwd: Option<&Path>,
        mut limits: Option<nex_fence::Limits>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Kernel {
        let spec = KernelSpec {
            name: String::new(),
            display_name: format!("{language} ({})", nex_core::there::label(server)),
            language: language.to_string(),
            launch: Launch::BuiltIn {
                program: String::new(),
                language: language.to_string(),
                env: Default::default(),
            },
            dir: None,
            place: Place::On(server.clone()),
        };
        let (server, language) = (server.clone(), language.to_string());
        let named = named.map(String::from);
        Kernel::spawn(spec, cwd, wake, move |cwd, cmds, emit| {
            let dir = cwd.as_deref().map(|d| d.to_string_lossy().into_owned());
            let specs = match crate::remote::discover(&server, dir.as_deref(), limits.as_ref()) {
                Ok(s) => s,
                Err(message) => return emit.send(Event::Died { message }),
            };
            match crate::kernelspec::pick(&specs, &language, named.as_deref()) {
                Some(spec) => {
                    emit.send(Event::Found(spec.clone()));
                    if let Some(l) = &mut limits {
                        l.tools.extend(spec.tools());
                    }
                    launch(spec.clone(), cwd, limits, cmds, emit)
                }
                None => emit.send(Event::Died {
                    message: format!(
                        "No kernel on {} runs {language}. Install a Jupyter kernel for it there (Python: pip install ipykernel).",
                        nex_core::there::label(&server)
                    ),
                }),
            }
        })
    }

    /// Runs `body` in a thread of its own, given the folder.
    fn spawn(
        spec: KernelSpec,
        cwd: Option<&Path>,
        wake: Arc<dyn Fn() + Send + Sync>,
        body: impl FnOnce(Option<PathBuf>, Receiver<Cmd>, Emit) + Send + 'static,
    ) -> Kernel {
        let (tx, cmds) = channel();
        let (etx, events) = channel();
        let emit = Emit {
            tx: etx.clone(),
            wake,
        };
        let here = spec.place == Place::Here;
        let cwd = cwd.filter(|d| !here || d.is_dir()).map(Path::to_path_buf);
        let counted = Counted::new();
        let spawned = std::thread::Builder::new()
            .name(format!("kernel {}", spec.name))
            .spawn(move || {
                let _counted = counted;
                body(cwd, cmds, emit)
            });
        if let Err(e) = spawned {
            let _ = etx.send(Event::Died {
                message: e.to_string(),
            });
        }
        Kernel { spec, tx, events }
    }

    /// Runs `code`; its events carry the number returned, which no other
    /// run has, not even one of another kernel: a document keeps the outputs
    /// of the kernel it had before.
    pub fn execute(&mut self, code: &str) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let exec = NEXT.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Execute {
            exec,
            code: code.to_string(),
        });
        exec
    }

    /// Stops the code running (KeyboardInterrupt in Python).
    pub fn interrupt(&self) {
        let _ = self.tx.send(Cmd::Interrupt);
    }

    /// Answers [`Event::Input`].
    pub fn input(&self, text: &str) {
        let _ = self.tx.send(Cmd::Input(text.to_string()));
    }

    /// Tells widget `id` something; what the kernel shows because of it
    /// belongs to run `exec`. [`Event::CommDone`] says when it is handled.
    pub fn comm(&self, exec: u64, id: &str, data: Value, buffers: Vec<Vec<u8>>) {
        let _ = self.tx.send(Cmd::Comm {
            exec,
            id: id.to_string(),
            data,
            buffers,
        });
    }

    /// The events since the last call.
    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }
}

impl Drop for Kernel {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

fn launch(
    spec: KernelSpec,
    cwd: Option<PathBuf>,
    limits: Option<nex_fence::Limits>,
    cmds: Receiver<Cmd>,
    emit: Emit,
) {
    if let Place::Web(server) = &spec.place {
        return crate::web::run(server, &spec.name, cmds, emit);
    }
    let server = match &spec.place {
        Place::On(s) => Some(s),
        _ => None,
    };
    match spec.launch {
        Launch::Jupyter {
            argv,
            env,
            interrupt_message,
        } => match server {
            Some(s) => crate::remote::run(
                s,
                &spec.name,
                argv,
                env,
                interrupt_message,
                cwd,
                limits,
                cmds,
                emit,
            ),
            None => crate::jupyter::run(
                &spec.name,
                argv,
                env,
                interrupt_message,
                cwd,
                limits,
                cmds,
                emit,
            ),
        },
        Launch::BuiltIn {
            program,
            language,
            env,
        } => crate::repl::run(server, &program, &language, env, cwd, limits, cmds, emit),
    }
}

/// A command that runs `program`, within `limits` when there are some.
pub(crate) fn command(
    program: &str,
    limits: Option<&nex_fence::Limits>,
) -> Result<std::process::Command, String> {
    match limits {
        Some(l) => l.command(Path::new(program)),
        None => Ok(std::process::Command::new(program)),
    }
}

/// Starts processes without a console window of their own (Windows).
pub(crate) fn no_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Sends SIGINT to a process (Unix), as Ctrl+C in a terminal does.
pub(crate) fn sigint(pid: u32) -> bool {
    if cfg!(unix) {
        std::process::Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    } else {
        false
    }
}

/// Keeps the last lines a process wrote to stderr, to tell why it ended.
#[derive(Clone, Default)]
pub(crate) struct Tail(Arc<std::sync::Mutex<String>>);

impl Tail {
    pub fn push(&self, s: &str) {
        let mut t = self.0.lock().unwrap_or_else(|e| e.into_inner());
        t.push_str(s);
        if t.len() > 4000 {
            let cut = t.len() - 3000;
            let cut = (cut..t.len()).find(|&i| t.is_char_boundary(i)).unwrap_or(0);
            t.drain(..cut);
        }
    }

    /// Keeps what comes from `err`, in a thread.
    pub fn follow(&self, mut err: impl std::io::Read + Send + 'static) {
        let tail = self.clone();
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

    pub fn get(&self) -> String {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trim()
            .to_string()
    }
}
