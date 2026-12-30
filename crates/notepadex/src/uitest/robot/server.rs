//! The server whose files the program opens and saves over SFTP (Linux). It
//! is in the process of the robot, so it goes on when the program is killed.
//!
//! The program is given a stand-in for `ssh`, a small script. For the
//! `sftp` subsystem it tells its process id and sleeps, and the server
//! talks through the pipes of that process. Other commands (git, a listing)
//! run on this computer, in the folder of the server.
//!
//! The server writes down what went wrong on its side: a change of somebody
//! else that the program overwrote without a question.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The server, as the program names it.
pub const NAME: &str = "robot@server";
/// What somebody else had written is gone.
const OVERWRITTEN: &str = "overwritten.txt";

/// Where things are in the folder of a run.
fn root(dir: &Path) -> PathBuf {
    dir.join("server")
}
fn calls(dir: &Path) -> PathBuf {
    dir.join("ssh-calls")
}
fn script(dir: &Path) -> PathBuf {
    dir.join("ssh")
}
/// While it is there, the server cannot be reached.
fn is_down(dir: &Path) -> PathBuf {
    dir.join("ssh-down")
}

// ----- the program's side ----------------------------------------------------------

/// The folder of the user on the server.
pub fn home(dir: &Path) -> PathBuf {
    root(dir).join("home")
}

/// For the environment of the program.
pub fn vars(dir: &Path) -> [(&'static str, PathBuf); 2] {
    [
        ("NOTEPADEX_SSH", script(dir)),
        ("SHELL", PathBuf::from("/bin/sh")),
    ]
}

fn call(dir: &Path, line: String) {
    // (one write of a short line: lines of others do not get into it)
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(calls(dir)) {
        let _ = f.write_all((line + "\n").as_bytes());
    }
}

/// Somebody else writes `text` into the file `name` of the home folder.
/// Waits until it is there.
pub fn others(dir: &Path, name: &str, text: &str) {
    let staged = dir.join("staged");
    std::fs::write(&staged, text).unwrap();
    call(dir, format!("others {name}"));
    let end = Instant::now() + Duration::from_secs(10);
    while staged.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The connection breaks off, and none can be made until it is back.
pub fn reachable(dir: &Path, yes: bool) {
    match yes {
        true => drop(std::fs::remove_file(is_down(dir))),
        false => {
            std::fs::write(is_down(dir), "").unwrap();
            call(dir, "cut".into());
        }
    }
}

pub fn is_reachable(dir: &Path) -> bool {
    !is_down(dir).exists()
}

/// Every answer takes so long.
pub fn slow(dir: &Path, millis: u64) {
    call(dir, format!("slow {millis}"));
}

/// The user agreed to replace what is there, or not any more.
pub fn may_overwrite(dir: &Path, yes: bool) {
    call(dir, format!("may {yes}"));
}

pub fn overwritten(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(OVERWRITTEN)).ok()
}

// ----- the server --------------------------------------------------------------------

struct State {
    dir: PathBuf,
    root: PathBuf,
    slow: AtomicU64,
    /// Counts up when all connections break off.
    cuts: AtomicU64,
    over: AtomicBool,
    may: AtomicBool,
    files: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    /// Files with a change of somebody else that the program has not read.
    unseen: HashSet<PathBuf>,
    /// When the program last asked for a file's size and time, or was done
    /// with writing it. It is about to go on with that file: no protocol
    /// can notice a change right in between.
    asked: HashMap<PathBuf, Instant>,
}

const BETWEEN: Duration = Duration::from_millis(300);

/// Runs until it is dropped.
pub struct Server(Arc<State>);

impl Drop for Server {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::SeqCst);
        call(&self.0.dir, "end".into());
    }
}

impl Server {
    /// `dir` is the folder of the run.
    pub fn start(dir: &Path) -> Server {
        std::fs::create_dir_all(home(dir)).unwrap();
        let text = format!(
            "#!/bin/sh\n\
             for a; do :; done\n\
             if [ -e '{down}' ]; then\n\
             \x20 echo 'ssh: connect to host server port 22: Connection refused' >&2\n\
             \x20 exit 255\n\
             fi\n\
             if [ \"$a\" = sftp ]; then\n\
             \x20 (echo \"sftp $$\" > '{calls}')\n\
             \x20 exec sleep 100000\n\
             fi\n\
             export GIT_CEILING_DIRECTORIES='{root}'\n\
             cd '{home}' && HOME='{home}' exec setsid -w /bin/sh -c \"$a\"\n",
            down = is_down(dir).display(),
            calls = calls(dir).display(),
            home = home(dir).display(),
            // (the run may be in a repository, which is not the server's)
            root = root(dir).display(),
        );
        // (told by a shell of its own: this one's output stays the pipe)
        std::fs::write(script(dir), text).unwrap();
        std::fs::set_permissions(script(dir), PermissionsExt::from_mode(0o755)).unwrap();
        let fifo = std::ffi::CString::new(calls(dir).display().to_string()).unwrap();
        // SAFETY: a path that ends in a zero.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        // for reading and writing: it never comes to an end
        let lines = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(calls(dir))
            .unwrap();
        let state = Arc::new(State {
            dir: dir.to_path_buf(),
            root: root(dir),
            slow: AtomicU64::new(0),
            cuts: AtomicU64::new(0),
            over: AtomicBool::new(false),
            may: AtomicBool::new(false),
            files: Mutex::default(),
        });
        let server = Server(state.clone());
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(lines).lines() {
                let Ok(line) = line else { break };
                if state.over.load(Ordering::SeqCst) {
                    break;
                }
                let (what, rest) = line.split_once(' ').unwrap_or((&line, ""));
                match what {
                    "sftp" => {
                        let (pid, state) = (rest.to_owned(), state.clone());
                        std::thread::spawn(move || state.serve(&pid));
                    }
                    "others" => state.others(rest),
                    "slow" => state
                        .slow
                        .store(rest.parse().unwrap_or(0), Ordering::SeqCst),
                    "may" => state.may.store(rest == "true", Ordering::SeqCst),
                    _ => drop(state.cuts.fetch_add(1, Ordering::SeqCst)),
                }
            }
        });
        server
    }
}

impl State {
    fn others(&self, name: &str) {
        let to = self.root.join("home").join(name);
        let staged = self.dir.join("staged");
        let mut files = loop {
            let files = self.files.lock().unwrap();
            let busy = files.asked.get(&to).map(|at| at.elapsed());
            match busy.and_then(|b| BETWEEN.checked_sub(b)) {
                Some(left) => {
                    drop(files);
                    std::thread::sleep(left);
                }
                None => break files,
            }
        };
        // a server tells whole seconds: two changes in one are not told apart
        let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        if let Some(before) = modified(&to) {
            let later = SystemTime::now().max(before + Duration::from_secs(2));
            let _ = File::options()
                .write(true)
                .open(&staged)
                .and_then(|f| f.set_modified(later));
        }
        if std::fs::rename(&staged, &to).is_ok() {
            files.unseen.insert(to);
        }
    }

    /// Talks to the program through the pipes of the stand-in `pid`.
    fn serve(&self, pid: &str) {
        let end = |n: u8, write: bool| {
            let mut o = File::options();
            o.read(!write).write(write);
            o.open(format!("/proc/{pid}/fd/{n}"))
        };
        let (Ok(from), Ok(to)) = (end(0, false), end(1, true)) else {
            return;
        };
        let mut c = Connection {
            state: self,
            from,
            to,
            cuts: self.cuts.load(Ordering::SeqCst),
            handles: HashMap::new(),
            last: 0,
        };
        while c.answer().is_some() {}
        if let Ok(pid) = pid.parse::<i32>() {
            // SAFETY: ends the stand-in, a `sleep`.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }

    /// Where a path of the server is; None outside of its folder.
    fn place(&self, path: &str) -> Option<PathBuf> {
        let mut at = match path.starts_with('/') {
            true => PathBuf::from("/"),
            false => self.root.join("home"),
        };
        for part in Path::new(path).components() {
            match part {
                std::path::Component::Normal(n) => at.push(n),
                std::path::Component::ParentDir => drop(at.pop()),
                _ => {}
            }
        }
        at.starts_with(&self.root).then_some(at)
    }
}

enum Handle {
    File(PathBuf, File, bool),
    /// The names still to be told.
    Folder(Vec<(String, std::fs::Metadata)>),
}

struct Connection<'a> {
    state: &'a State,
    from: File,
    to: File,
    cuts: u64,
    handles: HashMap<u32, Handle>,
    last: u32,
}

const NO_SUCH_FILE: u32 = 2;
const DENIED: u32 = 3;
const FAILURE: u32 = 4;

fn int(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

fn string(s: &[u8]) -> Vec<u8> {
    [&int(s.len() as u32), s].concat()
}

/// A folder's number, its size and its times.
fn attributes(m: &std::fs::Metadata) -> Vec<u8> {
    let time = m.modified().ok();
    let time = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    let time = int(time.map_or(0, |t| t.as_secs() as u32));
    [
        int(1 | 4 | 8),
        m.len().to_be_bytes().to_vec(),
        int(m.permissions().mode()),
        time.clone(),
        time,
    ]
    .concat()
}

/// What a request has, taken from its front.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn int(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn long(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.bytes(8)?.try_into().ok()?))
    }
    fn string(&mut self) -> Option<&'a [u8]> {
        let n = self.int()?;
        self.bytes(n as usize)
    }
    fn path(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.string()?).ok()
    }
    fn handle(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.string()?.try_into().ok()?))
    }
}

impl Connection<'_> {
    /// All of `buf`; None when the program is gone or the line is cut.
    fn read(&mut self, buf: &mut [u8]) -> Option<()> {
        let mut at = 0;
        while at < buf.len() {
            if self.is_cut() {
                return None;
            }
            let mut p = libc::pollfd {
                fd: self.from.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one `pollfd`, which is there.
            if unsafe { libc::poll(&mut p, 1, 20) } > 0 {
                match self.from.read(&mut buf[at..]) {
                    Ok(n) if n > 0 => at += n,
                    _ => return None,
                }
            }
        }
        Some(())
    }

    fn is_cut(&self) -> bool {
        self.state.over.load(Ordering::SeqCst)
            || self.state.cuts.load(Ordering::SeqCst) != self.cuts
    }

    /// Reads a request and answers it.
    fn answer(&mut self) -> Option<()> {
        let mut len = [0; 4];
        self.read(&mut len)?;
        let mut request = vec![0; u32::from_be_bytes(len) as usize];
        self.read(&mut request)?;
        std::thread::sleep(Duration::from_millis(
            self.state.slow.load(Ordering::SeqCst),
        ));
        if self.is_cut() {
            return None;
        }
        let mut f = Fields(&request);
        let kind = f.bytes(1)?[0];
        let id = f.int()?;
        let answer = match kind {
            // the version
            1 => [vec![2], int(3)].concat(),
            _ => {
                let (kind, rest) = self.done(kind, &mut f).unwrap_or_else(|code| {
                    let text: &[u8] = match code {
                        0 => b"",
                        1 => b"End of file",
                        NO_SUCH_FILE => b"No such file",
                        DENIED => b"Permission denied",
                        _ => b"Failure",
                    };
                    (101, [int(code), string(text), string(b"")].concat())
                });
                [vec![kind], int(id), rest].concat()
            }
        };
        self.to.write_all(&string(&answer)).ok()
    }

    fn hold(&mut self, h: Handle) -> (u8, Vec<u8>) {
        self.last += 1;
        self.handles.insert(self.last, h);
        (102, string(&int(self.last)))
    }

    /// The kind of the answer and what it has, or the number of a status.
    fn done(&mut self, kind: u8, f: &mut Fields) -> Result<(u8, Vec<u8>), u32> {
        let failed = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => NO_SUCH_FILE,
            std::io::ErrorKind::PermissionDenied => DENIED,
            _ => FAILURE,
        };
        let state = self.state;
        let place = |f: &mut Fields| state.place(f.path().ok_or(FAILURE)?).ok_or(DENIED);
        match kind {
            // open
            3 => {
                let path = place(f)?;
                let flags = f.int().ok_or(FAILURE)?;
                let writes = flags & 2 != 0;
                let mut files = state.files.lock().unwrap();
                let unseen = files.unseen.remove(&path);
                files.asked.remove(&path);
                if writes && unseen && !state.may.load(Ordering::SeqCst) {
                    let had = std::fs::read_to_string(&path).unwrap_or_default();
                    let had = super::journal::short(&had);
                    let _ = std::fs::write(
                        state.dir.join(OVERWRITTEN),
                        format!("{} had {had}", path.display()),
                    );
                }
                let file = File::options()
                    .read(!writes)
                    .write(writes)
                    .create(flags & 8 != 0)
                    .truncate(flags & 16 != 0)
                    .open(&path)
                    .map_err(failed)?;
                drop(files);
                if file.metadata().is_ok_and(|m| m.is_dir()) {
                    return Err(FAILURE);
                }
                Ok(self.hold(Handle::File(path, file, writes)))
            }
            // close
            4 => {
                let h = f.handle().and_then(|h| self.handles.remove(&h));
                if let Some(Handle::File(path, _, true)) = h {
                    let mut files = state.files.lock().unwrap();
                    files.asked.insert(path, Instant::now());
                }
                Err(0)
            }
            // read
            5 => {
                let h = f.handle().and_then(|h| self.handles.get(&h));
                let (at, len) = (f.long().ok_or(FAILURE)?, f.int().ok_or(FAILURE)?);
                let Some(Handle::File(_, file, _)) = h else {
                    return Err(FAILURE);
                };
                let mut buf = vec![0; len.min(1 << 18) as usize];
                match file.read_at(&mut buf, at).map_err(failed)? {
                    0 => Err(1),
                    n => Ok((103, string(&buf[..n]))),
                }
            }
            // write
            6 => {
                let h = f.handle().and_then(|h| self.handles.get(&h));
                let (at, bytes) = (f.long().ok_or(FAILURE)?, f.string().ok_or(FAILURE)?);
                let Some(Handle::File(_, file, true)) = h else {
                    return Err(FAILURE);
                };
                file.write_all_at(bytes, at).map_err(failed)?;
                Err(0)
            }
            // the attributes, of a link too
            7 | 17 => {
                let path = place(f)?;
                let m = std::fs::metadata(&path).map_err(failed)?;
                let mut files = state.files.lock().unwrap();
                files.asked.insert(path, Instant::now());
                Ok((105, attributes(&m)))
            }
            // a folder
            11 => {
                let path = place(f)?;
                let all = std::fs::read_dir(path).map_err(failed)?.flatten();
                let all = all.filter_map(|e| Some((e.file_name().into_string().ok()?, e)));
                let all = all.filter_map(|(n, e)| Some((n, e.metadata().ok()?)));
                let all = all.collect();
                Ok(self.hold(Handle::Folder(all)))
            }
            12 => {
                let h = f.handle().and_then(|h| self.handles.get_mut(&h));
                let Some(Handle::Folder(all)) = h else {
                    return Err(FAILURE);
                };
                if all.is_empty() {
                    return Err(1);
                }
                let some = all.split_off(all.len().saturating_sub(100));
                let mut out = int(some.len() as u32);
                for (name, m) in some {
                    out.extend(string(name.as_bytes()));
                    out.extend(string(name.as_bytes()));
                    out.extend(attributes(&m));
                }
                Ok((104, out))
            }
            // the whole path
            16 => {
                let path = place(f)?.display().to_string();
                let name = string(path.as_bytes());
                Ok((104, [int(1), name.clone(), name, int(0)].concat()))
            }
            // not supported
            _ => Err(8),
        }
    }
}
