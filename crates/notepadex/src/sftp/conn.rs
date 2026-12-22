//! The connections: one thread a server, running `ssh` with the `sftp`
//! subsystem and doing the jobs the editor sends it, one after the other.
//! The editor polls the results every frame ([`poll`]).

use super::proto::{self, Client};
use super::{Server, Stamp, MAX_FILE};
use crate::app::App;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Job {
    /// Lists a folder; "" is the home folder.
    List(String),
    Download {
        remote: String,
        local: PathBuf,
        open: bool,
    },
    /// Sends the local copy. Unless `force`, a file that changed on the
    /// server since `expect` is not overwritten.
    Upload {
        remote: String,
        local: PathBuf,
        expect: Option<Stamp>,
        force: bool,
    },
}

pub enum Done {
    Listed {
        dir: String,
        entries: Vec<proto::Entry>,
    },
    Downloaded {
        remote: String,
        local: PathBuf,
        stamp: Option<Stamp>,
        open: bool,
    },
    Uploaded {
        remote: String,
        local: PathBuf,
        stamp: Option<Stamp>,
    },
    /// The file changed on the server since it was opened.
    Conflict { remote: String, local: PathBuf },
    Failed {
        /// The local copy, for an upload or download.
        local: Option<PathBuf>,
        upload: bool,
        text: String,
        /// The server refused the login: a password may help.
        auth: bool,
    },
}

pub struct Reply {
    pub server: Server,
    pub done: Done,
}

pub struct Pool {
    conns: HashMap<Server, Sender<Job>>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    ctx: Option<egui::Context>,
    /// Jobs sent and not done.
    pub busy: usize,
}

impl Default for Pool {
    fn default() -> Self {
        let (tx, rx) = channel();
        Pool {
            conns: HashMap::new(),
            tx,
            rx,
            ctx: None,
            busy: 0,
        }
    }
}

impl Pool {
    /// A new connection to `server`, with `password` when not empty (it
    /// replaces any open one).
    pub fn connect(&mut self, server: &Server, password: &str) {
        nex_core::ssh::set_password(server, password);
        // its thread ends with its channel
        self.conns.remove(server);
    }

    pub fn send(&mut self, server: &Server, job: Job) {
        let make = |pool: &mut Pool| {
            let (jobs_tx, jobs_rx) = channel();
            let tx = pool.tx.clone();
            let ctx = pool.ctx.clone();
            let password = nex_core::ssh::password(server);
            let s = server.clone();
            std::thread::Builder::new()
                .name(format!("sftp {s}"))
                .spawn(move || worker(s, password, jobs_rx, tx, ctx))
                .ok();
            pool.conns.insert(server.clone(), jobs_tx.clone());
            jobs_tx
        };
        let sender = match self.conns.get(server) {
            Some(s) => s.clone(),
            None => make(self),
        };
        self.busy += 1;
        if let Err(e) = sender.send(job) {
            // the thread is gone: a new one
            make(self).send(e.0).ok();
        }
    }
}

// ----- the editor's side -------------------------------------------------------

fn tab_of(app: &App, local: &Path) -> Option<usize> {
    app.tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(local))
}

/// Fetches `remote` from `server` into its local copy; opens it when
/// `open`. An open copy is only shown.
pub fn download(app: &mut App, server: Server, remote: String, open: bool) {
    let local = super::local_path(&super::cache_root(), &server, &remote);
    if open {
        if let Some(i) = tab_of(app, &local) {
            app.activate(i);
            return;
        }
    }
    app.sftp
        .ui
        .set_status(format!("Opening {}...", server.url(&remote)), false);
    app.sftp.conns.send(
        &server,
        Job::Download {
            remote,
            local,
            open,
        },
    );
}

/// Sends the local copy `local` to `remote` on `server`.
pub fn upload(app: &mut App, server: Server, remote: String, local: PathBuf, force: bool) {
    let expect = app.sftp.stamps.get(&local).copied();
    if let Some(ctx) = app.sftp.conns.ctx.clone() {
        app.notify(&ctx, format!("Saving to {}...", server.url(&remote)));
    }
    app.sftp.conns.send(
        &server,
        Job::Upload {
            remote,
            local,
            expect,
            force,
        },
    );
}

fn mark_unsent(app: &mut App, local: &Path) {
    if let Some(i) = tab_of(app, local) {
        app.tabs[i].doc.mark_dirty();
    }
}

/// What the connections did.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if app.sftp.conns.ctx.is_none() {
        app.sftp.conns.ctx = Some(ctx.clone());
    }
    while let Ok(Reply { server, done }) = app.sftp.conns.rx.try_recv() {
        app.sftp.conns.busy = app.sftp.conns.busy.saturating_sub(1);
        match done {
            Done::Listed { dir, entries } => {
                if app.sftp.ui.server.as_ref() == Some(&server) {
                    super::ui::listed(app, &server, dir, entries);
                }
            }
            Done::Downloaded {
                remote,
                local,
                stamp,
                open,
            } => {
                match stamp {
                    Some(s) => app.sftp.stamps.insert(local.clone(), s),
                    None => app.sftp.stamps.remove(&local),
                };
                app.sftp.ui.set_status(String::new(), false);
                if open {
                    app.sftp.fresh.insert(local.clone());
                    app.open_path(&local);
                    app.sftp.fresh.remove(&local);
                    app.notify(ctx, format!("Opened {}", server.url(&remote)));
                }
            }
            Done::Uploaded {
                remote,
                local,
                stamp,
            } => {
                match stamp {
                    Some(s) => app.sftp.stamps.insert(local, s),
                    None => app.sftp.stamps.remove(&local),
                };
                app.notify(ctx, format!("Saved to {}", server.url(&remote)));
            }
            Done::Conflict { remote, local } => {
                let overwrite = rfd::MessageDialog::new()
                    .set_title("Save to Server")
                    .set_description(format!(
                        "{}\n\nThis file was changed on the server since you opened it.\n\nOverwrite it with your version?",
                        server.url(&remote)
                    ))
                    .set_level(rfd::MessageLevel::Warning)
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show();
                if overwrite == rfd::MessageDialogResult::Yes {
                    upload(app, server, remote, local, true);
                } else {
                    mark_unsent(app, &local);
                    app.notify(
                        ctx,
                        "Not saved to the server: the copy on this computer is saved",
                    );
                }
            }
            Done::Failed {
                local,
                upload,
                text,
                auth,
            } => {
                let hint = if auth {
                    "\n\nType the password (or your key's passphrase) in File > Open from Server (SFTP) and connect again, or add your key to the SSH agent."
                } else {
                    ""
                };
                if upload {
                    if let Some(local) = &local {
                        mark_unsent(app, local);
                    }
                    app.dialogs.message(
                        "Save to server failed",
                        format!(
                            "Cannot save to {server}.\n{text}\n\nThe copy on this computer is saved and the document stays modified: save again to retry.{hint}"
                        ),
                    );
                } else if app.sftp.ui.open {
                    app.sftp.ui.failed(&server, &text, auth);
                } else {
                    app.dialogs
                        .message("SFTP", format!("Cannot reach {server}.\n{text}{hint}"));
                }
            }
        }
    }
}

// ----- the connection's thread -------------------------------------------------

pub(crate) struct Session {
    /// The `ssh` of an SFTP connection; a container needs none.
    child: Option<Child>,
    pub(crate) client: Files,
}

impl Session {
    /// Whether its `ssh` has ended.
    fn ended(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|c| !matches!(c.try_wait(), Ok(None)))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The files of a server: over SFTP, or those of a container.
pub(crate) enum Files {
    Sftp(Client<ChildStdout, ChildStdin>),
    Container(super::exec::Files),
}

impl Files {
    pub(crate) fn realpath(&mut self, path: &str) -> std::io::Result<String> {
        match self {
            Files::Sftp(c) => c.realpath(path),
            Files::Container(c) => c.realpath(path),
        }
    }

    pub(crate) fn stat(&mut self, path: &str) -> std::io::Result<proto::Attrs> {
        match self {
            Files::Sftp(c) => c.stat(path),
            Files::Container(c) => c.stat(path),
        }
    }

    pub(crate) fn read_dir(&mut self, path: &str) -> std::io::Result<Vec<proto::Entry>> {
        match self {
            Files::Sftp(c) => c.read_dir(path),
            Files::Container(c) => c.read_dir(path),
        }
    }

    pub(crate) fn read_file(&mut self, path: &str, limit: u64) -> std::io::Result<Vec<u8>> {
        match self {
            Files::Sftp(c) => c.read_file(path, limit),
            Files::Container(c) => c.read_file(path, limit),
        }
    }

    pub(crate) fn write_file(&mut self, path: &str, data: &[u8]) -> std::io::Result<()> {
        match self {
            Files::Sftp(c) => c.write_file(path, data),
            Files::Container(c) => c.write_file(path, data),
        }
    }
}

/// The arguments of `ssh` for `server`'s `sftp` subsystem.
pub fn ssh_args(server: &Server, password: bool) -> Vec<String> {
    let mut a = nex_core::ssh::options(server, password, false);
    a.push("-s".into());
    a.push("--".into());
    a.push(server.host.clone());
    a.push("sftp".into());
    a
}

pub(crate) fn connect(server: &Server, password: Option<&str>) -> Result<Session, (String, bool)> {
    if server.is_container() {
        return super::exec::Files::new(server)
            .map(|files| Session {
                child: None,
                client: Files::Container(files),
            })
            .map_err(|e| (e, false));
    }
    let mut cmd = Command::new(nex_core::ssh::ssh_program());
    cmd.args(ssh_args(server, password.is_some()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(pw) = password {
        if let Ok(exe) = std::env::current_exe() {
            cmd.env("SSH_ASKPASS", exe)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env(nex_core::ssh::ASKPASS_ENV, "1")
                .env(nex_core::ssh::SECRET_ENV, pw);
            // ssh before 8.4 uses SSH_ASKPASS only with a DISPLAY
            if std::env::var_os("DISPLAY").is_none() {
                cmd.env("DISPLAY", ":0");
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| {
        (
            if e.kind() == std::io::ErrorKind::NotFound {
                "No ssh program was found. Install OpenSSH (on Windows: Settings > System > Optional features > OpenSSH Client).".to_string()
            } else {
                format!("ssh could not start: {e}")
            },
            false,
        )
    })?;
    // what ssh says, for the error message
    let said = Arc::new(Mutex::new(String::new()));
    if let Some(mut err) = child.stderr.take() {
        let said = said.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut s = said.lock().unwrap();
                if s.len() < 64 * 1024 {
                    s.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            }
        });
    }
    let stdout = child.stdout.take().unwrap();
    let stdin = child.stdin.take().unwrap();
    match Client::new(stdout, stdin) {
        Ok(client) => Ok(Session {
            child: Some(child),
            client: Files::Sftp(client),
        }),
        Err(e) => {
            // give ssh a moment to finish saying why
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
            std::thread::sleep(Duration::from_millis(50));
            let text = said.lock().unwrap().clone();
            Err(explain(&text, &e))
        }
    }
}

/// The lines of ssh's stderr worth showing, and whether the login was
/// refused.
pub fn explain(stderr: &str, e: &std::io::Error) -> (String, bool) {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .collect();
    let auth = lines
        .iter()
        .any(|l| l.contains("Permission denied") || l.contains("Too many authentication failures"));
    let text = if lines.is_empty() {
        format!("The SFTP connection failed: {e}")
    } else {
        lines[lines.len().saturating_sub(6)..].join("\n")
    };
    let text = if lines
        .iter()
        .any(|l| l.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"))
    {
        "The server's host key has changed since the last connection, which can mean someone is intercepting it. NotepadEX refuses to connect: if the change is expected, remove the old key with `ssh-keygen -R <host>`.".to_string()
    } else {
        text
    };
    (text, auth)
}

fn stamp(client: &mut Files, path: &str) -> Option<Stamp> {
    client.stat(path).ok().as_ref().and_then(Stamp::of)
}

fn do_job(s: &mut Session, job: &Job) -> std::io::Result<Done> {
    let c = &mut s.client;
    Ok(match job {
        Job::List(dir) => {
            let dir = c.realpath(if dir.is_empty() { "." } else { dir })?;
            let entries = c.read_dir(&dir)?;
            Done::Listed { dir, entries }
        }
        Job::Download {
            remote,
            local,
            open,
        } => {
            let attrs = c.stat(remote)?;
            if attrs.is_dir() {
                return Err(std::io::Error::other(format!("{remote} is a folder")));
            }
            let data = c.read_file(remote, MAX_FILE)?;
            if let Some(dir) = local.parent() {
                std::fs::create_dir_all(dir)?;
            }
            nex_core::safe_write::write(local, &data)?;
            Done::Downloaded {
                remote: remote.clone(),
                local: local.clone(),
                stamp: Stamp::of(&attrs),
                open: *open,
            }
        }
        Job::Upload {
            remote,
            local,
            expect,
            force,
        } => {
            if !force {
                if let (Some(expect), Some(now)) = (expect, stamp(c, remote)) {
                    if *expect != now {
                        return Ok(Done::Conflict {
                            remote: remote.clone(),
                            local: local.clone(),
                        });
                    }
                }
            }
            let data = std::fs::read(local)?;
            c.write_file(remote, &data)?;
            Done::Uploaded {
                remote: remote.clone(),
                local: local.clone(),
                stamp: stamp(c, remote),
            }
        }
    })
}

fn failed(job: &Job, text: String, auth: bool) -> Done {
    let (local, upload) = match job {
        Job::List(_) => (None, false),
        Job::Download { local, .. } => (Some(local.clone()), false),
        Job::Upload { local, .. } => (Some(local.clone()), true),
    };
    Done::Failed {
        local,
        upload,
        text,
        auth,
    }
}

fn worker(
    server: Server,
    password: Option<String>,
    jobs: Receiver<Job>,
    tx: Sender<Reply>,
    ctx: Option<egui::Context>,
) {
    let mut session: Option<Session> = None;
    for job in jobs {
        let mut done = None;
        // a connection that dropped is made again, once
        for attempt in 0..2 {
            if session.is_none() {
                match connect(&server, password.as_deref()) {
                    Ok(s) => session = Some(s),
                    Err((text, auth)) => {
                        done = Some(failed(&job, text, auth));
                        break;
                    }
                }
            }
            match do_job(session.as_mut().unwrap(), &job) {
                Ok(d) => {
                    done = Some(d);
                    break;
                }
                Err(e) => {
                    let dead = matches!(
                        e.kind(),
                        std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::UnexpectedEof
                            | std::io::ErrorKind::ConnectionReset
                    ) && session.as_mut().is_some_and(Session::ended);
                    if dead && attempt == 0 {
                        session = None;
                        continue;
                    }
                    if dead {
                        session = None;
                    }
                    done = Some(failed(&job, e.to_string(), false));
                    break;
                }
            }
        }
        if let Some(done) = done {
            let _ = tx.send(Reply {
                server: server.clone(),
                done,
            });
        }
        if let Some(ctx) = &ctx {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_arguments() {
        let s = Server::parse("me@host:2222").unwrap();
        let a = ssh_args(&s, false).join(" ");
        assert!(a.contains("BatchMode=yes"));
        assert!(a.contains("StrictHostKeyChecking=accept-new"));
        assert!(a.ends_with("-p 2222 -l me -s -- host sftp"), "{a}");
        let a = ssh_args(&Server::parse("alias").unwrap(), true).join(" ");
        assert!(a.contains("BatchMode=no"));
        assert!(a.ends_with("-s -- alias sftp"), "{a}");
    }

    #[test]
    fn explains_ssh_errors() {
        let e = std::io::Error::from(std::io::ErrorKind::UnexpectedEof);
        let (text, auth) = explain(
            "Warning: Permanently added 'x' (ED25519) to the list of known hosts.\r\nme@x: Permission denied (publickey,password).\r\n",
            &e,
        );
        assert!(auth);
        assert_eq!(text, "me@x: Permission denied (publickey,password).");
        let (text, auth) = explain("", &e);
        assert!(!auth);
        assert!(text.starts_with("The SFTP connection failed"));
    }

    /// The whole path, ssh included, against a local sshd when the test
    /// machine has one listening and lets this user in with a key
    /// (`NOTEPADEX_SFTP_TEST=user@host:port`).
    #[test]
    fn against_sshd() {
        let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
            return;
        };
        let server = Server::parse(&target).unwrap();
        let mut s = connect(&server, None).map_err(|e| e.0).unwrap();
        let home = s.client.realpath(".").unwrap();
        let file = proto::join(&home, "nex-sftp-test.txt");
        s.client.write_file(&file, b"hello\n").unwrap();
        assert_eq!(s.client.read_file(&file, 1 << 20).unwrap(), b"hello\n");
        drop(s);
        // the jobs of the editor: download, upload, a change on the server
        // in between, and the conflict it makes
        let mut pool = Pool::default();
        let dir = std::env::temp_dir().join(format!("nex-sftp-pool-{}", std::process::id()));
        let local = dir.join("copy.txt");
        let wait = |pool: &mut Pool| pool.rx.recv_timeout(Duration::from_secs(20)).unwrap().done;
        pool.send(
            &server,
            Job::Download {
                remote: file.clone(),
                local: local.clone(),
                open: false,
            },
        );
        let Done::Downloaded { stamp, .. } = wait(&mut pool) else {
            panic!("no download")
        };
        assert_eq!(std::fs::read(&local).unwrap(), b"hello\n");
        std::fs::write(&local, b"edited\n").unwrap();
        let upload = |expect, force| Job::Upload {
            remote: file.clone(),
            local: local.clone(),
            expect,
            force,
        };
        pool.send(&server, upload(stamp, false));
        let Done::Uploaded { stamp: after, .. } = wait(&mut pool) else {
            panic!("no upload")
        };
        // someone else writes the file (a different size)
        let mut other = connect(&server, None).map_err(|e| e.0).unwrap();
        other.client.write_file(&file, b"theirs, longer\n").unwrap();
        pool.send(&server, upload(after, false));
        assert!(matches!(wait(&mut pool), Done::Conflict { .. }));
        pool.send(&server, upload(after, true));
        assert!(matches!(wait(&mut pool), Done::Uploaded { .. }));
        assert_eq!(other.client.read_file(&file, 1 << 20).unwrap(), b"edited\n");
        let _ = std::fs::remove_dir_all(&dir);
        // a server that refuses the login says so
        let bad = Server {
            user: "nobody-nex".into(),
            ..server
        };
        let (text, auth) = connect(&bad, None).err().unwrap();
        assert!(auth, "{text}");
    }
}
