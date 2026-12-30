//! File > Open from Server (SFTP) and Save to Server (SFTP): browse a server
//! over SSH and edit its files in place, as NppFTP does for Notepad++.
//!
//! * The connection is the system's own `ssh` (OpenSSH, which Windows 10+,
//!   macOS and Linux have), running the `sftp` subsystem; NotepadEX speaks
//!   SFTP over it (see `proto.rs`). So `~/.ssh/config`, its host aliases,
//!   keys, the SSH agent and `known_hosts` all work as in a terminal.
//! * A password (or the passphrase of a key) typed in the window is handed
//!   to `ssh` through `SSH_ASKPASS`: `ssh` runs NotepadEX itself, which
//!   prints it (see [`askpass`]). It is kept in memory for this run only.
//!   `ssh` never waits for a prompt nobody sees.
//! * The key of a server that is not known yet is shown in a window, and
//!   `ssh` goes on only with a yes (`nex_core::ssh_key`, crate::ssh_trust);
//!   a host key that changed is refused, as `ssh` does.
//! * An opened file is a local copy in the cache folder,
//!   `<cache>/sftp/<user@host:port>/<path on the server>`, so everything
//!   that works on files works on it. Saving it writes the copy, then sends
//!   it to the server; when the file changed on the server since it was
//!   opened, NotepadEX asks before it overwrites it. When the upload fails
//!   the document stays modified, so Save tries again. What did not arrive
//!   before NotepadEX ended is sent at the next start (see `kept.rs`).
//! * `sftp://user@host:port/path` opens a file from the command line, and
//!   a copy whose cache file is gone is fetched again (sessions, recent
//!   files).
//! * A dev container (`docker-container:name`, crate::devcontainer) is a
//!   server here too: its files go through `docker exec` (see `exec.rs`).
//! * The web app cannot open SSH connections (a browser has no raw TCP):
//!   the commands say so there.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(not(target_arch = "wasm32"))]
mod conn;
#[cfg(not(target_arch = "wasm32"))]
mod exec;
#[cfg(not(target_arch = "wasm32"))]
mod kept;
pub mod proto;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) use conn::Session;
#[cfg(not(target_arch = "wasm32"))]
mod ui;

use crate::app::App;
use std::path::{Path, PathBuf};

/// File > Open from Server (SFTP)...
pub const CMD_OPEN: i32 = 915_150;
/// File > Save to Server (SFTP)...
pub const CMD_SAVE: i32 = 915_151;
/// File > Open Remote Folder (SSH)...: a server's folder in the Explorer
/// (crate::remote).
pub const CMD_OPEN_FOLDER: i32 = 915_152;
pub const OPEN_TITLE: &str = "Open from Server (SFTP)...";
pub const OPEN_FOLDER_TITLE: &str = "Open Remote Folder (SSH)...";
pub const SAVE_TITLE: &str = "Save to Server (SFTP)...";

pub fn handles(id: i32) -> bool {
    (CMD_OPEN..=CMD_OPEN_FOLDER).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("File: Open from Server (SFTP)", CMD_OPEN),
        ("File: Save to Server (SFTP)", CMD_SAVE),
        ("File: Open Remote Folder (SSH)", CMD_OPEN_FOLDER),
    ]
    .into_iter()
    .map(|(l, id)| (l.to_string(), id))
}

use nex_core::ssh::cache_root as ssh_cache_root;
#[cfg_attr(target_arch = "wasm32", allow(unused_imports))]
pub use nex_core::ssh::{local_path, parse_url, Server};

/// Where the copies of remote files are kept (see `nex_core::ssh`).
pub fn cache_root() -> PathBuf {
    ssh_cache_root()
}

/// The server and remote path of a document's file, when it is the local
/// copy of a remote file.
pub fn remote_file(local: &Path) -> Option<(Server, String)> {
    nex_core::ssh::locate(local)
}

/// `sftp://...` for the local copy of a remote file (the tab's tooltip and
/// the title bar show it).
pub fn url_of(local: &Path) -> Option<String> {
    remote_file(local).map(|(s, p)| s.url(&p))
}

// ----- the editor's side -------------------------------------------------------

/// A file as it was on the server when it was read or written last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub mtime: u32,
}

impl Stamp {
    pub fn of(a: &proto::Attrs) -> Option<Stamp> {
        Some(Stamp {
            size: a.size?,
            mtime: a.mtime?,
        })
    }
}

/// Done with the document a file of a server became.
pub type Then = Box<dyn FnOnce(&mut App)>;

#[derive(Default)]
pub struct Sftp {
    #[cfg(not(target_arch = "wasm32"))]
    pub ui: ui::Window,
    #[cfg(not(target_arch = "wasm32"))]
    pub conns: conn::Pool,
    /// What the server has of each local copy.
    #[cfg(not(target_arch = "wasm32"))]
    pub kept: kept::Kept,
    /// What the last start left unsent is on its way.
    left_sent: bool,
    /// Copies saved before that which another process still sends as they
    /// were: they go after it. Whether to replace what is there.
    held: std::collections::BTreeMap<PathBuf, bool>,
    /// Copies just fetched to be opened: not fetched again on the way.
    pub fresh: std::collections::HashSet<PathBuf>,
    /// Files being fetched to be opened, and what to do then.
    pub opening: std::collections::HashMap<PathBuf, Vec<Then>>,
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = id;
        app.dialogs.message(
            "SFTP",
            "Opening files over SFTP/SSH needs the desktop app: a browser cannot open SSH connections.\n\nDownload NotepadEX for Windows, macOS or Linux from https://www.notepadex.com.",
        );
        let _ = ctx;
    }
    #[cfg(not(target_arch = "wasm32"))]
    ui::run(app, ctx, id);
}

/// Every frame: the window and what the connections did.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        conn::poll(app, ctx);
        if !app.sftp.left_sent && app.opening.waiting().is_empty() {
            if app.sftp.kept.others_send() {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            } else {
                conn::send_left(app);
            }
        }
        ui::show(app, ctx);
        ui::transfers(app, ctx);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

/// The program ends, once its window is gone.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_exit(app: &mut App) {
    conn::on_exit(app);
}

/// `App::open_path` asks first: `sftp://` URLs, and local copies whose
/// file is gone, are fetched from the server. True when it took the path.
pub fn intercept_open(app: &mut App, path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let text = path.to_string_lossy();
        // `sftp:/x` is what a path normalizer leaves of `sftp://x`
        let fixed;
        let text = if nex_core::ssh::strip_prefix_ci(&text, "sftp:/").is_some()
            && nex_core::ssh::strip_prefix_ci(&text, "sftp://").is_none()
        {
            fixed = format!("sftp://{}", text[6..].replace('\\', "/"));
            fixed.as_str()
        } else {
            &text
        };
        if let Some((server, remote)) = parse_url(text) {
            conn::download(app, server, remote, true);
            return true;
        }
        if app.sftp.fresh.remove(path) {
            return false;
        }
        // a file of a remote folder is fetched fresh, unless a tab has it;
        // any other copy only when it is gone
        // (the disk is not asked about any other file: it can be a slow one)
        if let Some((server, remote)) = remote_file(path) {
            let open_in_tab = app.tabs.iter().any(|t| t.doc.path.as_deref() == Some(path));
            let in_folder = !open_in_tab && !path.is_dir() && nex_core::ssh::in_workspace(path);
            if !path.exists() || in_folder {
                conn::download(app, server, remote, true);
                return true;
            }
        }
    }
    let _ = (app, path);
    false
}

/// Opens `path`, a file of a server, made there with `text` when there is
/// none. False when it is a file of this computer.
pub fn open_or_make(app: &mut App, path: &Path, text: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((server, remote)) = remote_file(path) {
        conn::open_or_make(app, server, remote, text.to_owned());
        return true;
    }
    let _ = (app, path, text);
    false
}

/// A tab was saved: when it is the copy of a remote file, send it.
pub fn saved(app: &mut App, index: usize) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(path) = app.tabs.get(index).and_then(|t| t.doc.path.clone()) {
            saved_file(app, &path);
        }
    }
    let _ = (app, index);
}

/// `path` is about to be written. When it is the copy of a remote file, the
/// next start sends it, should this one end before [`saved_file`].
#[cfg(not(target_arch = "wasm32"))]
pub fn is_written(sftp: &mut Sftp, path: &Path) {
    if remote_file(path).is_some() {
        sftp.kept.is_written(path);
    }
}

/// After [`is_written`]: it was not.
#[cfg(not(target_arch = "wasm32"))]
pub fn not_written(sftp: &mut Sftp, path: &Path) {
    sftp.kept.not_written(path);
}

/// The local copy `path` of a remote file was written.
#[cfg(not(target_arch = "wasm32"))]
pub fn saved_file(app: &mut App, path: &Path) {
    if let Some((server, remote)) = remote_file(path) {
        conn::upload(app, server, remote, path.to_path_buf(), false);
    }
}

/// A connection of its own to `server` (the Explorer's listings), with the
/// password typed this run; the error says what to do about a refused
/// login.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn connect(server: &Server) -> Result<conn::Session, String> {
    conn::connect(server, nex_core::ssh::password(server).as_deref()).map_err(|(text, auth)| {
        if auth {
            login_hint(text)
        } else {
            text
        }
    })
}

/// What ssh said, with what to do about it when it refused the login.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn login_hint(text: String) -> String {
    if !conn::refused(&text) {
        return text;
    }
    format!("{text}\n\nType the password in File > {OPEN_FOLDER_TITLE} and connect again, or add your key to the SSH agent.")
}

/// The names in folder `path`: (name, folder, link).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn list_dir(
    s: &mut conn::Session,
    path: &str,
) -> std::io::Result<Vec<(String, bool, bool)>> {
    Ok(s.client
        .read_dir(path)?
        .into_iter()
        .map(|e| (e.name, e.attrs.is_dir(), false))
        .collect())
}

/// The server browser, connected to `server` (NOTEPADEX_SFTP, for
/// screenshots).
#[cfg(not(target_arch = "wasm32"))]
pub fn dev_open(app: &mut App, server: &str) {
    ui::dev_open(app, server);
}

/// The server browser as Open Remote Folder shows it (screenshots).
#[cfg(not(target_arch = "wasm32"))]
pub fn dev_folder_mode(app: &mut App) {
    ui::dev_folder_mode(app);
}

/// `ssh` asking for a password: when NotepadEX runs as the `SSH_ASKPASS` of
/// a connection, it prints the password, or the user's answer about a new
/// server, and exits.
#[cfg(not(target_arch = "wasm32"))]
pub fn askpass() -> Option<i32> {
    std::env::var_os(nex_core::ssh::ASKPASS_ENV)?;
    let prompt = std::env::args_os().nth(1).unwrap_or_default();
    let prompt = prompt.to_string_lossy();
    // a question, not a password: only the user says yes to it
    if prompt.to_lowercase().contains("yes/no") {
        let yes = nex_core::ssh_key::relay(&prompt);
        println!("{}", if yes { "yes" } else { "no" });
        return Some(0);
    }
    match std::env::var(nex_core::ssh::SECRET_ENV) {
        Ok(secret) if !secret.is_empty() => {
            println!("{secret}");
            Some(0)
        }
        _ => Some(1),
    }
}
