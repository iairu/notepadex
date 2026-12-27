//! One NotepadEX at a time, as in Notepad++: a second launch hands its
//! files to the running NotepadEX, which opens them in its window, and
//! exits.
//!
//! The running NotepadEX holds `<config dir>/instance.lock` and listens on a
//! local TCP port, which it writes with a random token to
//! `<config dir>/instance.json` (readable by the user only, where the system
//! allows). A launch reads that file, connects and sends
//! `{"token": "...", "files": ["/abs/path", ...]}` on one line; the
//! listener answers `ok`. Only connections from this machine are accepted.
//!
//! When the window holding the listener quits, any other NotepadEX window
//! takes it over on its next [`Listener::try_start`].

use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(2);
/// A running NotepadEX listens, so it answers a connection at once.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);

/// What a launch hands over.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Request {
    /// Absolute paths of the files to open.
    pub files: Vec<String>,
    /// `-openFoldersAsWorkspace`: the folders among them join the ones of
    /// the workspace instead of taking their place.
    pub add_folders: bool,
    /// The switches for the files (`-n120`, `-ro`), as they were given.
    pub switches: Vec<String>,
}

pub struct Listener {
    requests: Receiver<Request>,
    _lock: File,
    info: PathBuf,
}

impl Drop for Listener {
    /// No longer listening: the next launch must not try to connect
    /// (on Windows, connecting to a port nobody listens on takes 2
    /// seconds to fail).
    fn drop(&mut self) {
        let ours = fs::read_to_string(&self.info)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|v| v["pid"].as_u64() == Some(std::process::id() as u64));
        if ours {
            let _ = fs::remove_file(&self.info);
        }
    }
}

/// Whether a NotepadEX holds the instance lock of `dir`, that is, runs
/// and listens. `None` when that cannot be told.
fn lock_is_held(dir: &Path) -> Option<bool> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))
        .ok()?;
    match lock.try_lock() {
        Ok(()) => Some(false),
        Err(std::fs::TryLockError::WouldBlock) => Some(true),
        Err(std::fs::TryLockError::Error(_)) => None,
    }
}

/// Whether a NotepadEX runs that other launches hand their files to.
pub fn is_running(dir: &Path) -> bool {
    dir.join("instance.lock").is_file() && lock_is_held(dir) == Some(true)
}

/// The process id of the NotepadEX that listens, as it wrote it down.
pub fn running(dir: &Path) -> Option<u32> {
    let text = fs::read_to_string(dir.join("instance.json")).ok()?;
    let info: Value = serde_json::from_str(&text).ok()?;
    info["pid"].as_u64()?.try_into().ok()
}

fn token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(path)?;
    f.write_all(text.as_bytes())
}

impl Listener {
    /// Becomes the running NotepadEX of `dir` (the configuration folder).
    /// None when another process already is, or the port cannot be opened.
    /// `wake` is called from the listening thread when a request arrived.
    pub fn try_start(dir: &Path, wake: impl Fn() + Send + 'static) -> Option<Listener> {
        fs::create_dir_all(dir).ok()?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("instance.lock"))
            .ok()?;
        lock.try_lock().ok()?;
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let port = socket.local_addr().ok()?.port();
        let token = token();
        let info = json!({ "port": port, "token": token, "pid": std::process::id() });
        let tmp = dir.join("instance.json.tmp");
        write_private(&tmp, &info.to_string()).ok()?;
        fs::rename(&tmp, dir.join("instance.json")).ok()?;

        let (send, requests) = channel();
        std::thread::Builder::new()
            .name("notepadex-instance".into())
            .spawn(move || {
                for stream in socket.incoming().flatten() {
                    if let Some((request, mut stream)) = read_request(stream, &token) {
                        if send.send(request).is_err() {
                            return;
                        }
                        wake();
                        let _ = stream.write_all(b"ok\n");
                    }
                }
            })
            .ok()?;
        Some(Listener {
            requests,
            _lock: lock,
            info: dir.join("instance.json"),
        })
    }

    /// The requests that arrived since the last call.
    pub fn take(&self) -> Vec<Request> {
        self.requests.try_iter().collect()
    }
}

fn read_request(stream: TcpStream, token: &str) -> Option<(Request, TcpStream)> {
    if !stream.peer_addr().ok()?.ip().is_loopback() {
        return None;
    }
    stream.set_read_timeout(Some(TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(TIMEOUT)).ok()?;
    let mut line = String::new();
    BufReader::new(stream.try_clone().ok()?.take(1 << 20))
        .read_line(&mut line)
        .ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    if v["token"].as_str() != Some(token) {
        return None;
    }
    let strings = |v: &Value| -> Option<Vec<String>> {
        let list = v.as_array()?.iter();
        Some(list.filter_map(|s| s.as_str().map(str::to_owned)).collect())
    };
    let files = strings(&v["files"])?;
    // not sent by older versions
    let switches = strings(&v["switches"]).unwrap_or_default();
    let add_folders = v["add_folders"].as_bool().unwrap_or(false);
    let request = Request {
        files,
        add_folders,
        switches,
    };
    Some((request, stream))
}

/// Hands `request` to the running NotepadEX of `dir`. False when none runs
/// or it did not answer: then this launch carries on by itself.
pub fn hand_over(dir: &Path, request: &Request) -> bool {
    // Nobody holds the lock: no NotepadEX runs, and the instance.json
    // that a crashed one left is stale. Connecting to its port would only
    // fail, slowly on Windows.
    if !dir.join("instance.json").is_file() || lock_is_held(dir) == Some(false) {
        return false;
    }
    let Ok(text) = fs::read_to_string(dir.join("instance.json")) else {
        return false;
    };
    let Ok(info) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let (Some(port), Some(token)) = (info["port"].as_u64(), info["token"].as_str()) else {
        return false;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port as u16));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let _ = stream.set_write_timeout(Some(TIMEOUT));
    let message = json!({
        "token": token,
        "files": request.files,
        "add_folders": request.add_folders,
        "switches": request.switches,
    })
    .to_string()
        + "\n";
    if stream.write_all(message.as_bytes()).is_err() {
        return false;
    }
    let mut answer = String::new();
    let _ = BufReader::new(stream).read_line(&mut answer);
    answer.trim() == "ok"
}

/// Absolute form of a path given on the command line, so that the running
/// NotepadEX, whose working folder differs, finds it.
pub fn absolute(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn hands_files_to_the_running_instance() {
        let dir = std::env::temp_dir().join(format!("nex-instance-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let request = Request {
            files: vec!["/a.txt".into(), "/b c.txt".into()],
            add_folders: true,
            switches: vec!["-n12".into(), "-udl=My UDL".into()],
        };
        assert!(!hand_over(&dir, &request), "nothing runs yet");
        assert_eq!(running(&dir), None);

        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        let listener = Listener::try_start(&dir, move || {
            w.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        assert!(Listener::try_start(&dir, || {}).is_none(), "one at a time");
        assert_eq!(running(&dir), Some(std::process::id()));
        assert!(hand_over(&dir, &request));
        // the answer is sent after the request is queued
        assert_eq!(listener.take(), vec![request.clone()]);
        assert_eq!(woken.load(Ordering::SeqCst), 1);

        // a wrong token is ignored
        let info: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("instance.json")).unwrap()).unwrap();
        let port = info["port"].as_u64().unwrap() as u16;
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(b"{\"token\":\"nope\",\"files\":[\"/evil\"]}\n")
            .unwrap();
        let mut answer = String::new();
        let _ = BufReader::new(s).read_line(&mut answer);
        assert_eq!(answer, "");
        assert!(listener.take().is_empty());

        // once it quits, another process can take over
        drop(listener);
        assert!(!dir.join("instance.json").exists(), "removed on quitting");
        // what a crashed NotepadEX leaves: not even tried
        fs::write(dir.join("instance.json"), info.to_string()).unwrap();
        let started = std::time::Instant::now();
        assert!(!hand_over(&dir, &request));
        assert!(started.elapsed() < Duration::from_millis(100));
        let again = Listener::try_start(&dir, || {});
        assert!(again.is_some());
        drop(again);
        let _ = fs::remove_dir_all(&dir);
    }
}
