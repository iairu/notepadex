//! Mermaid diagrams laid out in a process of their own.
//!
//! The layout (mermaid-rs-renderer) can take very long: a flowchart with 400
//! arrows takes it a quarter of a minute. A thread can't be stopped, a
//! process can. So NotepadEX starts itself again with
//! [`ARGUMENT`], gives it one diagram after another over its standard input
//! and reads the SVGs from its standard output, a line of JSON each. That
//! process ends itself when a diagram takes longer than [`LIMIT`], when it
//! has had nothing to do for [`IDLE`], and with the NotepadEX that started
//! it.

use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ARGUMENT: &str = "--draw-mermaid";
/// The longest a diagram may take.
const LIMIT: Duration = Duration::from_secs(20);
/// How long the process stays for the next diagram.
const IDLE: Duration = Duration::from_secs(60);
/// Boxes can lie deep in each other.
const STACK: usize = 64 << 20;

#[derive(serde::Serialize, serde::Deserialize)]
struct Ask {
    source: String,
    dark: bool,
    filled: bool,
}

type Answer = Result<String, String>;

fn too_long() -> String {
    format!(
        "the diagram is too complex: drawing it was stopped after {} seconds",
        LIMIT.as_secs()
    )
}

// ---- the process that draws -----------------------------------------------

/// Draws diagrams until there are no more, when started for that.
pub fn run_if_asked() -> Option<i32> {
    if std::env::args_os().nth(1)? != ARGUMENT {
        return None;
    }
    // when it began to wait for a diagram or to draw one
    let state = Arc::new(Mutex::new((false, Instant::now())));
    let mark = {
        let state = state.clone();
        move |busy| *state.lock().unwrap_or_else(|e| e.into_inner()) = (busy, Instant::now())
    };
    let drawing = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(ask) = line.and_then(|l| Ok(serde_json::from_str::<Ask>(&l)?)) else {
                    return;
                };
                mark(true);
                let answer = crate::md_mermaid::draw(&ask.source, ask.dark, ask.filled);
                mark(false);
                let Ok(mut answer) = serde_json::to_string(&answer) else {
                    return;
                };
                answer.push('\n');
                let mut out = std::io::stdout().lock();
                if out.write_all(answer.as_bytes()).is_err() || out.flush().is_err() {
                    return;
                }
            }
        });
    let Ok(drawing) = drawing else {
        return Some(1);
    };
    while !drawing.is_finished() {
        std::thread::sleep(Duration::from_millis(100));
        let (busy, since) = *state.lock().unwrap_or_else(|e| e.into_inner());
        if since.elapsed() > if busy { LIMIT } else { IDLE } {
            break;
        }
    }
    Some(0)
}

// ---- the NotepadEX that asks ----------------------------------------------

struct Helper {
    process: Child,
    asks: ChildStdin,
    answers: BufReader<ChildStdout>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Helper {
    fn start() -> std::io::Result<Self> {
        // the tests' program is not NotepadEX
        if cfg!(test) {
            return Err(std::io::ErrorKind::Unsupported.into());
        }
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg(ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut process = command.spawn()?;
        let (asks, answers) = (process.stdin.take(), process.stdout.take());
        let (Some(asks), Some(answers)) = (asks, answers) else {
            let _ = process.kill();
            return Err(std::io::ErrorKind::BrokenPipe.into());
        };
        Ok(Self {
            process,
            asks,
            answers: BufReader::new(answers),
        })
    }

    /// The answer to `ask`; an error when the process ended before it.
    fn ask(&mut self, ask: &str) -> std::io::Result<Answer> {
        self.asks.write_all(ask.as_bytes())?;
        self.asks.flush()?;
        let mut answer = String::new();
        self.answers.read_line(&mut answer)?;
        Ok(serde_json::from_str(&answer)?)
    }
}

/// The diagram as SVG. Waits for it, [`LIMIT`] at the longest for each
/// diagram asked for before it: not for the window's thread.
pub fn draw(source: &str, dark: bool, filled: bool) -> Answer {
    static HELPER: Mutex<Option<Helper>> = Mutex::new(None);
    let ask = Ask {
        source: source.to_string(),
        dark,
        filled,
    };
    let mut line = serde_json::to_string(&ask).map_err(|e| e.to_string())?;
    line.push('\n');
    let mut place = HELPER.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let (mut helper, fresh) = match place.take() {
            Some(helper) => (helper, false),
            None => match Helper::start() {
                Ok(helper) => (helper, true),
                Err(_) => {
                    drop(place);
                    return in_thread(ask);
                }
            },
        };
        let since = Instant::now();
        if let Ok(answer) = helper.ask(&line) {
            *place = Some(helper);
            return answer;
        }
        if since.elapsed() >= LIMIT {
            return Err(too_long());
        }
        // one that was there before may just have ended for want of work
        if fresh {
            return Err("the diagram could not be laid out".into());
        }
    }
}

/// Without the process: a thread, left to itself when it takes too long.
fn in_thread(ask: Ask) -> Answer {
    let (send, answer) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("diagram".into())
        .stack_size(STACK)
        .spawn(move || {
            let _ = send.send(crate::md_mermaid::draw(&ask.source, ask.dark, ask.filled));
        })
        .map_err(|e| e.to_string())?;
    answer
        .recv_timeout(LIMIT)
        .unwrap_or_else(|_| Err(too_long()))
}
