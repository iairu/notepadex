//! The connections: one thread a server, running `ssh` with the `sftp`
//! subsystem and doing the jobs the editor sends it, one after the other.
//! The editor polls the results every frame ([`poll`]).

use super::proto::{self, Client};
use super::{Server, Stamp};
use crate::app::App;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A file of this size or more has a connection of its own while it is
/// fetched, so that the others need not wait, and its progress is shown.
const LARGE: u64 = 16 * 1024 * 1024;

/// A file on its way from or to a server.
pub struct Transfer {
    /// `sftp://...`
    pub name: String,
    pub upload: bool,
    size: u64,
    done: AtomicU64,
    cancelled: AtomicBool,
}

impl Transfer {
    /// How much of how much, in bytes.
    pub fn progress(&self) -> (u64, u64) {
        let done = self.done.load(Ordering::Relaxed);
        (done.min(self.size), self.size)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

type Transfers = Arc<Mutex<Vec<Arc<Transfer>>>>;

/// A large file's place in the list of transfers, while it lasts.
struct Listed(Transfers, Arc<Transfer>);

impl Listed {
    fn new(list: &Transfers, server: &Server, remote: &str, upload: bool, size: u64) -> Listed {
        let t = Arc::new(Transfer {
            name: server.url(remote),
            upload,
            size,
            done: AtomicU64::new(0),
            cancelled: AtomicBool::new(false),
        });
        if size >= LARGE {
            list.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(t.clone());
        }
        Listed(list.clone(), t)
    }

    fn add(&self, n: usize) {
        self.1.done.fetch_add(n as u64, Ordering::Relaxed);
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        let mut list = self.0.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|t| !Arc::ptr_eq(t, &self.1));
    }
}

pub enum Job {
    /// Lists a folder; "" is the home folder.
    List(String),
    Download {
        remote: String,
        local: PathBuf,
        open: bool,
    },
    /// Sends the local copy. Unless `force`, a file that changed on the
    /// server since `expect` is not overwritten. `again`: an earlier try may
    /// have left a part of the copy there.
    Upload {
        remote: String,
        local: PathBuf,
        expect: Option<Stamp>,
        force: bool,
        again: bool,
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
    /// The file is there, made now or before: it can be opened.
    Made {
        remote: String,
    },
    NotMade {
        remote: String,
        text: String,
    },
    /// The user stopped a download.
    Cancelled {
        local: PathBuf,
    },
    /// The file changed on the server since it was opened.
    Conflict {
        remote: String,
        local: PathBuf,
    },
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
    transfers: Transfers,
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
            transfers: Default::default(),
        }
    }
}

impl Pool {
    /// A new connection to `server`, with `password` when not empty (it
    /// replaces any open one).
    pub fn connect(&mut self, server: &Server, password: &str) {
        nex_core::ssh::set_password(server, password);
        nex_core::ssh_key::ask_again();
        // its thread ends with its channel
        self.conns.remove(server);
    }

    /// The large files on their way.
    pub fn transfers(&self) -> Vec<Arc<Transfer>> {
        let list = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        list.clone()
    }

    pub fn send(&mut self, server: &Server, job: Job) {
        let make = |pool: &mut Pool| {
            let (jobs_tx, jobs_rx) = channel();
            let tx = pool.tx.clone();
            let ctx = pool.ctx.clone();
            let password = nex_core::ssh::password(server);
            let to = Worker {
                server: server.clone(),
                password,
                tx,
                ctx,
                transfers: pool.transfers.clone(),
            };
            std::thread::Builder::new()
                .name(format!("sftp {server}"))
                .spawn(move || to.run(jobs_rx))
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
        if app.sftp.opening.contains_key(&local) {
            return; // on its way already
        }
        // saved, and not on the server yet: what is there is older
        if app.sftp.kept.is_unsent(&local) && local.is_file() {
            app.sftp.fresh.insert(local.clone());
            app.open_path(&local);
            app.sftp.fresh.remove(&local);
            return;
        }
        app.sftp.opening.insert(local.clone(), Vec::new());
    }
    app.sftp
        .ui
        .set_status(crate::said!("Opening {}...", server.url(&remote)), false);
    app.sftp.conns.send(
        &server,
        Job::Download {
            remote,
            local,
            open,
        },
    );
}

/// Opens `remote` of `server`, made there with `text` when there is none.
pub fn open_or_make(app: &mut App, server: Server, remote: String, text: String) {
    let local = super::local_path(&super::cache_root(), &server, &remote);
    // (one that is not on the server yet would find another one there)
    if tab_of(app, &local).is_some() || app.sftp.kept.is_unsent(&local) {
        return download(app, server, remote, true);
    }
    let pool = &mut app.sftp.conns;
    pool.busy += 1;
    let (tx, ctx) = (pool.tx.clone(), pool.ctx.clone());
    std::thread::spawn(move || {
        let script = format!(
            "f={}; [ -e \"$f\" ] || {{ mkdir -p -- \"${{f%/*}}\" && cat > \"$f\"; }}",
            nex_core::ssh::quote(&remote)
        );
        let script = crate::remote::sh(&script);
        let done = match nex_core::ssh::run_input(&server, &script, Some(text.as_bytes())) {
            Ok(_) => Done::Made { remote },
            Err(text) => Done::NotMade { remote, text },
        };
        let _ = tx.send(Reply { server, done });
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    });
}

/// Sends the local copy `local` to `remote` on `server`.
pub fn upload(app: &mut App, server: Server, remote: String, local: PathBuf, force: bool) {
    let sftp = &mut app.sftp;
    let (unsent, again) = (sftp.kept.is_unsent(&local), sftp.kept.may_be_cut(&local));
    sftp.kept.was_written(&local);
    if !sftp.left_sent && unsent && sftp.kept.others_send() {
        *sftp.held.entry(local).or_default() |= force;
        return;
    }
    let expect = app.sftp.kept.stamp(&local);
    app.sftp.kept.begin(&local);
    if let Some(ctx) = app.sftp.conns.ctx.clone() {
        app.notify(&ctx, crate::said!("Saving to {}...", server.url(&remote)));
    }
    app.sftp.conns.send(
        &server,
        Job::Upload {
            remote,
            local,
            expect,
            force,
            again,
        },
    );
}

/// Sends what an earlier start saved and did not get to its server, and
/// what waited for that one to end.
pub fn send_left(app: &mut App) {
    app.sftp.left_sent = true;
    app.sftp.kept.read_again();
    for (local, force) in std::mem::take(&mut app.sftp.held) {
        if let Some((server, remote)) = super::remote_file(&local) {
            upload(app, server, remote, local, force);
        }
    }
    for local in app.sftp.kept.left() {
        let Some((server, remote)) = super::remote_file(&local) else {
            continue;
        };
        // a container has to be started first: its document says that it is
        // not saved
        if server.is_container() {
            mark_unsent(app, &local);
        } else {
            upload(app, server, remote, local.clone(), false);
            app.sftp.kept.begun_before(&local);
        }
    }
}

/// The program ends: gives what is on its way a moment to arrive. The next
/// start sends the rest.
pub fn on_exit(app: &mut App) {
    const PATIENCE: Duration = Duration::from_secs(10);
    let end = Instant::now() + PATIENCE;
    if !app.sftp.held.is_empty() {
        while app.sftp.kept.others_send() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        send_left(app);
    }
    while app.sftp.kept.is_sending() {
        let left = end.saturating_duration_since(Instant::now());
        let Ok(reply) = app.sftp.conns.rx.recv_timeout(left) else {
            app.sftp.kept.cut_off();
            return;
        };
        match reply.done {
            Done::Uploaded { local, stamp, .. } => app.sftp.kept.arrived(&local, stamp),
            Done::Conflict { local, .. }
            | Done::Failed {
                local: Some(local),
                upload: true,
                ..
            } => app.sftp.kept.failed(&local, false),
            _ => {}
        }
    }
}

fn mark_unsent(app: &mut App, local: &Path) {
    if let Some(i) = tab_of(app, local) {
        app.tabs[i].doc.mark_dirty();
        crate::huge_view::mark_unsaved(app, i);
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
                app.sftp.kept.set_stamp(&local, stamp);
                app.sftp.ui.set_status(String::new(), false);
                if open {
                    app.sftp.fresh.insert(local.clone());
                    let then = app.sftp.opening.remove(&local);
                    app.open_path_then(&local, move |app| {
                        for f in then.into_iter().flatten() {
                            f(app);
                        }
                    });
                    app.sftp.fresh.remove(&local);
                    app.notify(ctx, crate::said!("Opened {}", server.url(&remote)));
                }
            }
            Done::Uploaded {
                remote,
                local,
                stamp,
            } => {
                app.sftp.kept.arrived(&local, stamp);
                app.notify(ctx, crate::said!("Saved to {}", server.url(&remote)));
            }
            Done::Made { remote } => download(app, server, remote, true),
            Done::NotMade { remote, text } => {
                app.notify(ctx, format!("{}: {text}", server.url(&remote)));
            }
            Done::Cancelled { local } => {
                app.sftp.opening.remove(&local);
                app.sftp.ui.set_status(String::new(), false);
                app.notify(ctx, "The file was not opened");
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
                let yes = overwrite == rfd::MessageDialogResult::Yes;
                app.sftp.kept.failed(&local, !yes);
                if yes {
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
                if let Some(local) = local.as_ref().filter(|_| !upload) {
                    app.sftp.opening.remove(local);
                }
                if upload {
                    if let Some(local) = &local {
                        // the next start tries once more: this one may end
                        // before the session has that the document is not
                        // saved
                        let told =
                            app.sftp.kept.is_begun_before(local) && tab_of(app, local).is_some();
                        app.sftp.kept.failed(local, told);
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
                        .message("SFTP", crate::said!("Cannot reach {server}.\n{text}{hint}"));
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

    #[cfg(test)]
    pub(crate) fn read_file(&mut self, path: &str, limit: u64) -> std::io::Result<Vec<u8>> {
        match self {
            Files::Sftp(c) => c.read_file(path, limit),
            Files::Container(c) => c.read_file(path, limit),
        }
    }

    pub(crate) fn download(&mut self, path: &str, sink: proto::Sink) -> std::io::Result<()> {
        match self {
            Files::Sftp(c) => c.download(path, sink),
            Files::Container(c) => c.download(path, sink),
        }
    }

    /// Writes the `size` bytes `from` reads as the whole of file `path`.
    pub(crate) fn upload(
        &mut self,
        path: &str,
        size: u64,
        from: &mut dyn Read,
        sent: &mut dyn FnMut(u64),
    ) -> std::io::Result<()> {
        match self {
            Files::Sftp(c) => c.upload(path, from, sent),
            Files::Container(c) => c.upload(path, size, from, sent),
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
            .map_err(|e| {
                // that of the server it runs on
                let auth = server.via.is_some() && refused(&e);
                (e, auth)
            });
    }
    let mut cmd = Command::new(nex_core::ssh::ssh_program());
    cmd.args(ssh_args(server, password.is_some()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .envs(nex_core::ssh::askpass_env_with(
            server,
            password.map(str::to_string),
        ));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| (nex_core::ssh::cannot_start(&e), false))?;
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

/// Whether ssh says that the server refused the login.
pub fn refused(said: &str) -> bool {
    ["Permission denied (", "Too many authentication failures"]
        .iter()
        .any(|m| said.contains(m))
}

/// The lines of ssh's stderr worth showing, and whether the login was
/// refused.
pub fn explain(stderr: &str, e: &std::io::Error) -> (String, bool) {
    nex_core::ssh::explain(stderr, &format!("The SFTP connection failed: {e}"))
}

fn stamp(client: &mut Files, path: &str) -> Option<Stamp> {
    client.stat(path).ok().as_ref().and_then(Stamp::of)
}

/// Whether the copy of a large file is what the server has: its time was
/// set to the server's when it was fetched, and any change here gives it
/// another.
fn unchanged(local: &Path, there: &proto::Attrs) -> bool {
    let (Some(size), Some(mtime)) = (there.size, there.mtime) else {
        return false;
    };
    size >= LARGE
        && std::fs::metadata(local).is_ok_and(|m| {
            let time = std::time::UNIX_EPOCH + Duration::from_secs(u64::from(mtime));
            m.len() == size && m.modified().is_ok_and(|t| t == time)
        })
}

/// Whether the server has the beginning of the copy `local` and nothing
/// else: an upload that was cut short.
fn is_cut(c: &mut Files, remote: &str, local: &Path, size: u64) -> std::io::Result<bool> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(local)?;
    if size > file.metadata()?.len() {
        return Ok(false);
    }
    let mut same = true;
    let mut here = Vec::new();
    c.download(remote, &mut |offset, part| {
        here.resize(part.len(), 0);
        file.seek(SeekFrom::Start(offset))?;
        same &= file.read_exact(&mut here).is_ok() && here == part;
        match same {
            true => Ok(()),
            false => Err(std::io::ErrorKind::Interrupted.into()),
        }
    })
    .or_else(|e| if same { Err(e) } else { Ok(()) })?;
    Ok(same)
}

/// The part of a file that has come, removed when it is not needed.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Reads file `remote` into its copy `local`, which stays as it was until
/// all of it has come.
fn fetch(
    c: &mut Files,
    remote: &str,
    local: &Path,
    mtime: Option<u32>,
    listed: &Listed,
) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    if let Some(dir) = local.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if listed.1.size < LARGE {
        let mut data = Vec::new();
        c.download(remote, &mut |offset, part| {
            let (from, to) = (offset as usize, offset as usize + part.len());
            if data.len() < to {
                data.resize(to, 0);
            }
            data[from..to].copy_from_slice(part);
            Ok(())
        })?;
        return nex_core::safe_write::write(local, &data);
    }
    // removed when it does not get its place; no other file is named so,
    // as `%` stands before two digits in the copies' names
    let mut name = local.file_name().unwrap_or_default().to_os_string();
    name.push("%part");
    let part = Part(local.with_file_name(name));
    let mut file = std::fs::File::create(&part.0)?;
    let mut at = 0;
    c.download(remote, &mut |offset, data| {
        if listed.1.cancelled.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        if offset != at {
            file.seek(SeekFrom::Start(offset))?;
        }
        file.write_all(data)?;
        at = offset + data.len() as u64;
        listed.add(data.len());
        Ok(())
    })?;
    if let Some(t) = mtime {
        let _ = file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(u64::from(t)));
    }
    file.sync_all()?;
    drop(file);
    std::fs::rename(&part.0, local)
}

fn do_job(
    s: &mut Session,
    server: &Server,
    transfers: &Transfers,
    job: &Job,
    second_try: bool,
) -> std::io::Result<Done> {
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
                return Err(std::io::Error::other(crate::said!("{remote} is a folder")));
            }
            if !unchanged(local, &attrs) {
                let listed = Listed::new(transfers, server, remote, false, attrs.size.unwrap_or(0));
                match fetch(c, remote, local, attrs.mtime, &listed) {
                    Err(_) if listed.1.cancelled.load(Ordering::Relaxed) => {
                        return Ok(Done::Cancelled {
                            local: local.clone(),
                        })
                    }
                    r => r?,
                }
            }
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
            again,
        } => {
            if !force {
                if let (Some(expect), Some(now)) = (expect, stamp(c, remote)) {
                    let may_be_cut = *again || second_try;
                    if *expect != now && !(may_be_cut && is_cut(c, remote, local, now.size)?) {
                        return Ok(Done::Conflict {
                            remote: remote.clone(),
                            local: local.clone(),
                        });
                    }
                }
            }
            let mut file = std::fs::File::open(local)?;
            let size = file.metadata()?.len();
            let listed = Listed::new(transfers, server, remote, true, size);
            c.upload(remote, size, &mut file, &mut |n| listed.add(n as usize))?;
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

/// What does a server's jobs, on a thread of its own.
#[derive(Clone)]
struct Worker {
    server: Server,
    password: Option<String>,
    tx: Sender<Reply>,
    ctx: Option<egui::Context>,
    transfers: Transfers,
}

impl Worker {
    fn run(self, jobs: Receiver<Job>) {
        let mut session: Option<Session> = None;
        // what was sent: the stamp the editor expected, and the new one
        let mut sent: HashMap<String, (Option<Stamp>, Stamp)> = HashMap::new();
        for mut job in jobs {
            if self.is_large(&mut session, &job) {
                let own = self.clone();
                std::thread::spawn(move || own.tell(own.work(&mut None, &job)));
                continue;
            }
            // saved again before the editor knew that the save before had
            // arrived: that one is no change of somebody else
            let mut before = None;
            if let Job::Upload { remote, expect, .. } = &mut job {
                before = *expect;
                if let Some((_, new)) = sent.get(remote).filter(|(old, _)| old == expect) {
                    *expect = Some(*new);
                }
            }
            let done = self.work(&mut session, &job);
            if let Done::Uploaded {
                remote,
                stamp: Some(new),
                ..
            } = &done
            {
                sent.insert(remote.clone(), (before, *new));
            }
            self.tell(done);
        }
    }

    /// Whether `job` fetches a large file.
    fn is_large(&self, session: &mut Option<Session>, job: &Job) -> bool {
        let Job::Download { remote, .. } = job else {
            return false;
        };
        if session.is_none() {
            *session = connect(&self.server, self.password.as_deref()).ok();
        }
        session
            .as_mut()
            .and_then(|s| s.client.stat(remote).ok()?.size)
            .is_some_and(|size| size >= LARGE)
    }

    fn tell(&self, done: Done) {
        let _ = self.tx.send(Reply {
            server: self.server.clone(),
            done,
        });
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    fn work(&self, session: &mut Option<Session>, job: &Job) -> Done {
        // a connection that dropped is made again, once
        for attempt in 0..2 {
            let s = match session {
                Some(s) => s,
                None => match connect(&self.server, self.password.as_deref()) {
                    Ok(s) => session.insert(s),
                    Err((text, auth)) => return failed(job, text, auth),
                },
            };
            let e = match do_job(s, &self.server, &self.transfers, job, attempt > 0) {
                Ok(done) => return done,
                Err(e) => e,
            };
            let dead = matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
            ) && s.ended();
            if dead {
                *session = None;
            }
            if !dead || attempt > 0 {
                return failed(job, e.to_string(), false);
            }
        }
        failed(job, "The connection was lost".into(), false)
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
        // (no window here that could ask about a new server)
        assert!(a.contains("StrictHostKeyChecking=yes"));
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
        let put = |s: &mut Session, data: &[u8]| {
            let size = data.len() as u64;
            s.client
                .upload(&file, size, &mut &*data, &mut |_| ())
                .unwrap()
        };
        put(&mut s, b"hello\n");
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
            again: false,
        };
        pool.send(&server, upload(stamp, false));
        let Done::Uploaded { stamp: after, .. } = wait(&mut pool) else {
            panic!("no upload")
        };
        // someone else writes the file (a different size)
        let mut other = connect(&server, None).map_err(|e| e.0).unwrap();
        put(&mut other, b"theirs, longer\n");
        pool.send(&server, upload(after, false));
        assert!(matches!(wait(&mut pool), Done::Conflict { .. }));
        pool.send(&server, upload(after, true));
        assert!(matches!(wait(&mut pool), Done::Uploaded { .. }));
        assert_eq!(other.client.read_file(&file, 1 << 20).unwrap(), b"edited\n");
        // a large file: shown on its way, kept when it has not changed,
        // and stopped by Cancel
        let large = proto::join(&home, "nex-sftp-large.bin");
        let data: Vec<u8> = (0..LARGE as u32 * 3 / 4 + 5)
            .flat_map(|i| (i.wrapping_mul(2_654_435_761)).to_le_bytes()[..2].to_vec())
            .collect();
        let copy = dir.join("large.bin");
        std::fs::write(&copy, &data).unwrap();
        pool.send(
            &server,
            Job::Upload {
                remote: large.clone(),
                local: copy.clone(),
                expect: None,
                force: true,
                again: false,
            },
        );
        assert!(matches!(wait(&mut pool), Done::Uploaded { .. }));
        std::fs::remove_file(&copy).unwrap();
        let get = |pool: &mut Pool| {
            pool.send(
                &server,
                Job::Download {
                    remote: large.clone(),
                    local: copy.clone(),
                    open: true,
                },
            );
        };
        get(&mut pool);
        let first = loop {
            if let Some(t) = pool.transfers().pop() {
                break t;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        first.cancel();
        assert!(matches!(wait(&mut pool), Done::Cancelled { .. }));
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "a part is left"
        );
        get(&mut pool);
        assert!(matches!(wait(&mut pool), Done::Downloaded { .. }));
        assert!(std::fs::read(&copy).unwrap() == data);
        let made = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let attrs = other.client.stat(&large).unwrap();
        assert!(unchanged(&copy, &attrs) && pool.transfers().is_empty());
        std::fs::write(&copy, &data).unwrap();
        let edited = made(&copy);
        assert!(!unchanged(&copy, &attrs));
        get(&mut pool);
        assert!(matches!(wait(&mut pool), Done::Downloaded { .. }));
        assert_ne!(made(&copy), edited);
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
