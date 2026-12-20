//! A running kernel: code goes in, [`Event`]s come out.
//!
//! The kernel runs in threads of its own; [`Kernel::poll`] takes what it
//! has sent since, and the `wake` given to [`Kernel::start`] is called
//! after each event (to draw the window again).

use crate::kernelspec::{KernelSpec, Launch};
use crate::output::Output;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// What a kernel tells.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// It started and takes code: what it is (`Python 3.12.1`).
    Ready {
        info: String,
    },
    /// It runs code (true) or waits (false).
    Busy(bool),
    /// Run `exec` began, as the kernel's `execution_count`.
    Started {
        exec: u64,
        count: Option<u64>,
    },
    Output {
        exec: u64,
        output: Output,
    },
    /// The outputs of `exec` so far are to be cleared (`clear_output`).
    Clear {
        exec: u64,
    },
    /// Run `exec` ended: without an error (`ok`), its count, and the
    /// seconds it took.
    Done {
        exec: u64,
        ok: bool,
        count: Option<u64>,
        seconds: Option<f32>,
    },
    /// It could not start, or it stopped (crashed, or shut down).
    Died {
        message: String,
    },
}

/// What is asked of a kernel's thread.
#[derive(Debug)]
pub(crate) enum Cmd {
    Execute { exec: u64, code: String },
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
    next: u64,
}

impl Kernel {
    /// Starts `spec` in folder `cwd` (the document's).
    pub fn start(
        spec: &KernelSpec,
        cwd: Option<&Path>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Kernel {
        let (tx, cmds) = channel();
        let (etx, events) = channel();
        let emit = Emit { tx: etx, wake };
        let cwd: Option<PathBuf> = cwd.filter(|d| d.is_dir()).map(Path::to_path_buf);
        let launch = spec.launch.clone();
        let name = spec.name.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("kernel {name}"))
            .spawn(move || match launch {
                Launch::Jupyter {
                    argv,
                    env,
                    interrupt_message,
                } => crate::jupyter::run(&name, argv, env, interrupt_message, cwd, cmds, emit),
                Launch::BuiltIn { program, language } => {
                    crate::repl::run(&program, &language, cwd, cmds, emit)
                }
            });
        if let Err(e) = spawned {
            let _ = tx.send(Cmd::Shutdown);
            let (etx, events) = channel();
            let _ = etx.send(Event::Died {
                message: e.to_string(),
            });
            return Kernel {
                spec: spec.clone(),
                tx,
                events,
                next: 1,
            };
        }
        Kernel {
            spec: spec.clone(),
            tx,
            events,
            next: 1,
        }
    }

    /// Runs `code`; its events carry the number returned.
    pub fn execute(&mut self, code: &str) -> u64 {
        let exec = self.next;
        self.next += 1;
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

    pub fn get(&self) -> String {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trim()
            .to_string()
    }
}
