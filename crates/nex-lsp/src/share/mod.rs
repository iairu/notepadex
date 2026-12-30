//! Language servers that all windows of NotepadEX share.
//!
//! Each window is a process, and each has its own [`LspManager`]. What starts
//! a server on this computer does not run it itself, but joins it in the
//! process all windows share (crate nex-share): the first window has it
//! started there, and those that would start the very same one, for the same
//! project with the same settings ([`Join::key`]), get the one that runs.
//!
//! A manager talks to such a server as to one of its own, with the messages
//! of the Language Server Protocol. What passes between ([`host`]) makes it
//! look to the server like a single editor, and to each window like a server
//! of its own. A few messages more, which begin with [`OWN`], are about the
//! server itself: what it wrote to stderr, what it uses, why it ended.
//!
//! When there is no such process, or it crashed a few times, windows run
//! their servers themselves as they would without it. Servers in WSL, on
//! other computers and in containers are never shared.
//!
//! [`LspManager`]: crate::LspManager

mod host;
mod text;

pub use host::serve;

use crate::rpc::Connection;
use nex_helpers::{Elsewhere, Ending, Helper, Kind, What};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

/// The name of the service in the shared process.
pub const SERVICE: &str = "language server";

/// What the messages that are not the protocol's begin with.
pub(crate) const OWN: &str = "$/nex/";

// A window says:
/// Start it anew, for all windows.
const RESTART: &str = "$/nex/restart";
/// End it as in Helper Programs: `restart`.
const END: &str = "$/nex/end";
/// Say what it uses.
const LOOK: &str = "$/nex/look";
/// What the user chose has changed: [`Choices`].
const CHOICES: &str = "$/nex/choices";

// The shared process says:
/// `line` of its stderr.
const STDERR: &str = "$/nex/stderr";
/// `memory`, `cores`, `processes`.
const USAGE: &str = "$/nex/usage";
/// It has kept the processor busy for long.
const BUSY: &str = "$/nex/busy";
/// A connection was refused: [`nex_fence::Connection`].
const REFUSED: &str = "$/nex/refused";
/// The server has other text now: what it said is to be asked again.
const REFRESH: &str = "$/nex/refresh";
/// It ended by itself, or was ended: [`Ended`]. The connection closes.
const ENDED: &str = "$/nex/ended";
/// It ended as this window wanted: [`Exited`]. The connection closes.
const EXITED: &str = "$/nex/exited";

/// The variables that decide which tools a server finds. Windows that have
/// others of these (one was started in a terminal, say) do not share it.
const TOOLS: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "PYTHONPATH",
    "PYTHONHOME",
    "NODE_PATH",
    "NODE_OPTIONS",
    "JAVA_HOME",
    "GOPATH",
    "GOROOT",
    "GOFLAGS",
    "GOOS",
    "GOARCH",
    "CARGO_HOME",
    "CARGO_TARGET_DIR",
    "CARGO_BUILD_TARGET",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
    "RUSTFLAGS",
    "GEM_HOME",
    "GEM_PATH",
    "DOTNET_ROOT",
    "LD_LIBRARY_PATH",
    "INCLUDE",
    "LIB",
];

/// What the user chose that counts for all servers of the process.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Choices {
    setup: Option<nex_fence::Setup>,
    fence: nex_fence::Settings,
    limit: nex_helpers::Limit,
}

impl Choices {
    fn now() -> Choices {
        Choices {
            setup: nex_fence::setup(),
            fence: nex_fence::settings(),
            limit: nex_helpers::limit(),
        }
    }

    fn apply(self) {
        if let Some(setup) = self.setup {
            nex_fence::configure(setup);
        }
        nex_fence::set(self.fence);
        nex_helpers::set_limit(self.limit);
    }
}

/// What a window asks for: how to start the server, if it does not run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Join {
    pub key: String,
    pub id: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Variables of the server's own.
    pub env: Vec<(String, String)>,
    pub root: PathBuf,
    pub needs: nex_fence::Needs,
    /// The settings of all windows are put together (rust-analyzer: each
    /// window adds the projects of its files).
    pub merges: bool,
    /// See `workspace/didChangeConfiguration`.
    pub settings: Option<Value>,
    /// Those of [`TOOLS`] that the window has.
    tools: Vec<(String, String)>,
    choices: Choices,
}

/// The answer to a window that has to start the server itself.
const ELSEWHERE: &str = "\u{1}elsewhere";

/// How a server is started.
pub(crate) struct ServerToRun<'a> {
    pub id: &'a str,
    pub program: &'a Path,
    pub args: &'a [String],
    pub env: &'a [(String, String)],
    pub root: &'a Path,
}

/// The variables of this process that count, in one order.
fn tools() -> Vec<(String, String)> {
    let own = |t: &&str| Some((t.to_string(), std::env::var(t).ok()?));
    TOOLS.iter().filter_map(own).collect()
}

impl Join {
    /// `about`: what else has to be the same for windows to share it.
    pub fn new(
        server: ServerToRun,
        needs: nex_fence::Needs,
        merges: bool,
        settings: Option<Value>,
        about: &impl Serialize,
    ) -> Join {
        let ServerToRun {
            id,
            program,
            args,
            env,
            root,
        } = server;
        let tools = tools();
        let choices = Choices::now();
        // no window is given a server that may open other files than its own
        // would
        let kind = nex_fence::Kind::Server;
        let fenced = nex_fence::is_fenced(kind, id).then_some((&needs, &choices.fence.folders));
        let limited = nex_fence::allowed_sites(&nex_fence::key(kind, id)).is_some();
        let all = json!([
            id,
            program.to_string_lossy(),
            args,
            env,
            root.to_string_lossy(),
            merges,
            about,
            tools,
            fenced,
            limited
        ]);
        Join {
            key: nex_share::meet::hex(&Sha256::digest(all.to_string())),
            id: id.into(),
            program: program.into(),
            args: args.into(),
            env: env.into(),
            root: root.into(),
            needs,
            merges,
            settings,
            tools,
            choices,
        }
    }
}

/// Why a server that was running is gone.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Ended {
    /// A window wanted it to start anew.
    pub restart: bool,
    /// It was ended for what it used, or by the user.
    pub ending: Option<Ending>,
    /// This window is the one to tell the user.
    pub tell: bool,
}

/// How it ended when it was told to stop.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum Exited {
    /// Others still use it.
    Left,
    Clean(Option<i32>),
    Unanswered,
    Killed,
}

/// Joins the server, or has it started. `Err(None)`: there is no shared
/// process; `Err(Some)`: the server does not start, and why.
pub(crate) fn join(join: &Join) -> Result<TcpStream, Option<String>> {
    match nex_share::connect(SERVICE, join) {
        Ok(s) => {
            // (the shared process is the one that starts it)
            nex_fence::saw(nex_fence::Kind::Server, &join.id, &join.id);
            Ok(s)
        }
        Err(nex_share::Error::Unavailable) => Err(None),
        Err(nex_share::Error::Refused(why)) if why == ELSEWHERE => Err(None),
        Err(nex_share::Error::Refused(why)) => Err(Some(why)),
    }
}

/// The connections to shared servers.
static LINKS: Mutex<Vec<Weak<Connection>>> = Mutex::new(Vec::new());

/// Tells the shared servers that the memory limit (nex-helpers) or what
/// programs may open (nex-fence) was changed.
pub fn choices_changed() {
    let links: Vec<Arc<Connection>> = {
        let mut links = LINKS.lock().unwrap_or_else(|e| e.into_inner());
        links.retain(|l| l.strong_count() > 0);
        links.iter().filter_map(Weak::upgrade).collect()
    };
    if links.is_empty() {
        return;
    }
    let choices = json!(Choices::now());
    // (a connection may be slow, and this is the thread of the window)
    std::thread::spawn(move || {
        for l in links {
            let _ = l.notify(CHOICES, choices.clone());
        }
    });
}

/// A window's side of a shared server.
pub(crate) struct Link {
    conn: Arc<Connection>,
    helper: Helper,
    pub ended: Option<Ended>,
}

struct There(Weak<Connection>);

impl Elsewhere for There {
    fn look(&self) {
        if let Some(c) = self.0.upgrade() {
            let _ = c.notify(LOOK, json!({}));
        }
    }

    fn stop(&self, restart: bool) {
        if let Some(c) = self.0.upgrade() {
            let _ = c.notify(END, json!({ "restart": restart }));
        }
    }
}

/// What the manager has to do about a message of the shared process.
pub(crate) enum News {
    None,
    Stderr(String),
    /// Ask the server again.
    Refresh,
}

impl Link {
    pub fn new(conn: &Arc<Connection>, id: &str, root: &Path) -> Link {
        let mut links = LINKS.lock().unwrap_or_else(|e| e.into_inner());
        links.retain(|l| l.strong_count() > 0);
        links.push(Arc::downgrade(conn));
        let there = Arc::new(There(Arc::downgrade(conn)));
        Link {
            conn: conn.clone(),
            helper: Helper::elsewhere(Kind::LanguageServer, id, Some(root.into()), there),
            ended: None,
        }
    }

    /// The user wants the server to start anew.
    pub fn restart(&self) {
        let _ = self.conn.notify(RESTART, json!({}));
    }

    pub fn heard(&mut self, method: &str, mut params: Value) -> News {
        match method {
            STDERR => {
                if let Some(line) = params["line"].as_str() {
                    return News::Stderr(line.into());
                }
            }
            USAGE => self.helper.measured(
                params["memory"].as_u64(),
                params["cores"].as_f64().unwrap_or(0.0) as f32,
                params["processes"].as_u64().unwrap_or(1) as usize,
            ),
            BUSY => self.helper.note(What::Busy),
            REFUSED => {
                if let Ok(c) = serde_json::from_value(params) {
                    nex_fence::refused(c);
                }
            }
            REFRESH => return News::Refresh,
            ENDED => {
                let ended: Ended = serde_json::from_value(params.take()).unwrap_or_default();
                let far = |e: &&Ending| matches!(e, Ending::TooMuch { .. } | Ending::Scarce { .. });
                if let Some(e) = ended.ending.as_ref().filter(far).filter(|_| ended.tell) {
                    self.helper.note(What::Ended(e.clone()));
                }
                self.ended = Some(ended);
            }
            _ => {}
        }
        News::None
    }
}

/// How the server ended, if this message says so.
pub(crate) fn exited(method: &str, params: &Value) -> Option<crate::Exit> {
    if method != EXITED {
        return None;
    }
    Some(match serde_json::from_value(params.clone()).ok()? {
        Exited::Left => crate::Exit::Clean(None),
        Exited::Clean(code) => crate::Exit::Clean(code),
        Exited::Unanswered => crate::Exit::Unanswered,
        Exited::Killed => crate::Exit::Killed,
    })
}

/// The writing half of a connection over TCP: dropping it hangs up, which
/// the other clone of the stream alone would not do.
pub(crate) struct Socket(TcpStream);

impl io::Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Socket {
    /// A connection whose messages go out whole.
    pub fn buffered(s: TcpStream) -> io::BufWriter<Socket> {
        let _ = s.set_nodelay(true);
        io::BufWriter::new(Socket(s))
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}
