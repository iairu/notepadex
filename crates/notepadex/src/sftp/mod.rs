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
//!   Without one, `ssh` runs in batch mode and never waits for a prompt.
//! * A new host key is trusted on first use (`StrictHostKeyChecking=
//!   accept-new`); a host key that changed is refused, as `ssh` does.
//! * An opened file is a local copy in the cache folder,
//!   `<cache>/sftp/<user@host:port>/<path on the server>`, so everything
//!   that works on files works on it. Saving it writes the copy, then sends
//!   it to the server; when the file changed on the server since it was
//!   opened, NotepadEX asks before it overwrites it. When the upload fails
//!   the document stays modified, so Save tries again.
//! * `sftp://user@host:port/path` opens a file from the command line, and
//!   a copy whose cache file is gone is fetched again (sessions, recent
//!   files).
//! * The web app cannot open SSH connections (a browser has no raw TCP):
//!   the commands say so there.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(not(target_arch = "wasm32"))]
mod conn;
pub mod proto;
#[cfg(not(target_arch = "wasm32"))]
mod ui;

use crate::app::App;
use std::path::{Path, PathBuf};

/// File > Open from Server (SFTP)...
pub const CMD_OPEN: i32 = 915_150;
/// File > Save to Server (SFTP)...
pub const CMD_SAVE: i32 = 915_151;
pub const OPEN_TITLE: &str = "Open from Server (SFTP)...";
pub const SAVE_TITLE: &str = "Save to Server (SFTP)...";

/// The largest file opened from a server.
pub const MAX_FILE: u64 = 256 * 1024 * 1024;

pub fn handles(id: i32) -> bool {
    (CMD_OPEN..=CMD_SAVE).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("File: Open from Server (SFTP)", CMD_OPEN),
        ("File: Save to Server (SFTP)", CMD_SAVE),
    ]
    .into_iter()
    .map(|(l, id)| (l.to_string(), id))
}

// ----- servers -----------------------------------------------------------------

/// A server: what `ssh` is given. `user` and `port` may be left out, for
/// `ssh` to take them from `~/.ssh/config` or its defaults.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Server {
    pub user: String,
    pub host: String,
    /// 0: not given.
    pub port: u16,
}

impl Server {
    /// `user@host:port`, `user@host`, `host`, `[::1]:22`, with or without
    /// `sftp://` (and a path after it, which is dropped).
    pub fn parse(text: &str) -> Option<Server> {
        let mut s = text.trim();
        if let Some(rest) = strip_prefix_ci(s, "sftp://").or_else(|| strip_prefix_ci(s, "ssh://")) {
            s = rest;
            if let Some(i) = s.find('/') {
                s = &s[..i];
            }
        }
        let (user, hostport) = match s.rfind('@') {
            Some(i) => (&s[..i], &s[i + 1..]),
            None => ("", s),
        };
        let (host, port) = if let Some(rest) = hostport.strip_prefix('[') {
            let end = rest.find(']')?;
            let after = &rest[end + 1..];
            let port = match after.strip_prefix(':') {
                Some(p) => p.parse().ok()?,
                None if after.is_empty() => 0,
                None => return None,
            };
            (&rest[..end], port)
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) if !h.contains(':') => (h, p.parse().ok()?),
                _ => (hostport, 0),
            }
        };
        let ok = |c: char| !c.is_whitespace() && !c.is_control() && c != '/' && c != '\\';
        if host.is_empty()
            || !host.chars().all(ok)
            || host.starts_with('-')
            || !user.chars().all(ok)
            || user.starts_with('-')
        {
            return None;
        }
        Some(Server {
            user: user.to_string(),
            host: host.to_string(),
            port,
        })
    }

    /// `sftp://user@host:port/path`.
    pub fn url(&self, path: &str) -> String {
        format!("sftp://{self}{path}")
    }
}

impl std::fmt::Display for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.user.is_empty() {
            write!(f, "{}@", self.user)?;
        }
        if self.host.contains(':') {
            write!(f, "[{}]", self.host)?;
        } else {
            write!(f, "{}", self.host)?;
        }
        if self.port != 0 {
            write!(f, ":{}", self.port)?;
        }
        Ok(())
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix))
        .then(|| &s[prefix.len()..])
}

/// `sftp://user@host:port/path` -> the server and the absolute path.
pub fn parse_url(text: &str) -> Option<(Server, String)> {
    let rest = strip_prefix_ci(text.trim(), "sftp://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let server = Server::parse(authority)?;
    let path = percent_decode(path);
    // `sftp://host/~/x` is x in the home folder, as curl reads it
    let path = match path.strip_prefix("/~/") {
        Some(rel) => rel.to_string(),
        None => path,
    };
    Some((server, path))
}

// ----- the local copies --------------------------------------------------------

/// Where the copies of remote files are kept. `NOTEPADEX_SFTP_CACHE` moves
/// it (the tests use it).
pub fn cache_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("NOTEPADEX_SFTP_CACHE") {
        return PathBuf::from(dir);
    }
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        env("LOCALAPPDATA").map(|d| d.join("NotepadEX"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Caches/NotepadEX"))
    } else {
        env("XDG_CACHE_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".cache")))
            .map(|d| d.join("notepadex"))
    };
    base.unwrap_or_else(|| std::env::temp_dir().join("notepadex"))
        .join("sftp")
}

/// One name of a remote path as a file name every system takes: `%XX`
/// for anything unsafe, and for what Windows refuses (`CON`, a trailing
/// dot or space).
fn encode_segment(name: &str) -> String {
    let mut out = String::new();
    let all_dots = !name.is_empty() && name.chars().all(|c| c == '.');
    for c in name.chars() {
        let safe =
            !c.is_ascii() || c.is_ascii_alphanumeric() || "-_.@+,=~ ()[]{}#&'!$;".contains(c);
        if safe && !(all_dots && c == '.') && !c.is_control() {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    if out.is_empty() {
        out.push_str("%00");
    }
    if out.ends_with('.') || out.ends_with(' ') {
        let last = out.pop().unwrap();
        out.push_str(&format!("%{:02X}", last as u8));
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        let first = out.remove(0);
        out.insert_str(0, &format!("%{:02X}", first as u8));
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The local copy of `path` (absolute) on `server`, under `root`.
pub fn local_path(root: &Path, server: &Server, path: &str) -> PathBuf {
    let mut p = root.join(encode_segment(&server.to_string()));
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        p.push(encode_segment(seg));
    }
    p
}

/// The server and remote path of a local copy under `root`.
pub fn remote_of(root: &Path, local: &Path) -> Option<(Server, String)> {
    let rel = local.strip_prefix(root).ok()?;
    let mut parts = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned());
    let server = Server::parse(&percent_decode(&parts.next()?))?;
    let mut path = String::new();
    for seg in parts {
        path.push('/');
        path.push_str(&percent_decode(&seg));
    }
    if path.is_empty() {
        return None;
    }
    Some((server, path))
}

/// The server and remote path of a document's file, when it is the local
/// copy of a remote file.
pub fn remote_file(local: &Path) -> Option<(Server, String)> {
    if crate::platform::IS_WEB {
        return None;
    }
    let root = cache_root();
    remote_of(&root, local).or_else(|| {
        let canonical = std::fs::canonicalize(&root).ok()?;
        remote_of(&canonical, local)
    })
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

#[derive(Default)]
pub struct Sftp {
    #[cfg(not(target_arch = "wasm32"))]
    pub ui: ui::Window,
    #[cfg(not(target_arch = "wasm32"))]
    pub conns: conn::Pool,
    /// The remote files' stamps, by local copy: to see a change on the
    /// server before a save overwrites it.
    pub stamps: std::collections::HashMap<PathBuf, Stamp>,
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
        ui::show(app, ctx);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

/// `App::open_path` asks first: `sftp://` URLs, and local copies whose
/// file is gone, are fetched from the server. True when it took the path.
pub fn intercept_open(app: &mut App, path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let text = path.to_string_lossy();
        // `sftp:/x` is what a path normalizer leaves of `sftp://x`
        let fixed;
        let text = if strip_prefix_ci(&text, "sftp:/").is_some()
            && strip_prefix_ci(&text, "sftp://").is_none()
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
        if !path.exists() {
            if let Some((server, remote)) = remote_file(path) {
                conn::download(app, server, remote, true);
                return true;
            }
        }
    }
    let _ = (app, path);
    false
}

/// A tab was saved: when it is the copy of a remote file, send it.
pub fn saved(app: &mut App, index: usize) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(path) = app.tabs.get(index).and_then(|t| t.doc.path.clone()) else {
            return;
        };
        let Some((server, remote)) = remote_file(&path) else {
            return;
        };
        conn::upload(app, server, remote, path, false);
    }
    let _ = (app, index);
}

/// The server browser, connected to `server` (NOTEPADEX_SFTP, for
/// screenshots).
#[cfg(not(target_arch = "wasm32"))]
pub fn dev_open(app: &mut App, server: &str) {
    ui::dev_open(app, server);
}

/// `ssh` asking for a password: when NotepadEX runs as the `SSH_ASKPASS` of
/// a connection, it prints the password and exits.
#[cfg(not(target_arch = "wasm32"))]
pub fn askpass() -> Option<i32> {
    std::env::var_os(conn::ASKPASS_ENV)?;
    let prompt = std::env::args().nth(1).unwrap_or_default().to_lowercase();
    // a question (`ssh` asks about host keys); NotepadEX never says yes
    if prompt.contains("yes/no") {
        println!("no");
        return Some(0);
    }
    match std::env::var(conn::SECRET_ENV) {
        Ok(secret) if !secret.is_empty() => {
            println!("{secret}");
            Some(0)
        }
        _ => Some(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        let s = Server::parse("me@example.com:2222").unwrap();
        assert_eq!(
            (s.user.as_str(), s.host.as_str(), s.port),
            ("me", "example.com", 2222)
        );
        assert_eq!(s.to_string(), "me@example.com:2222");
        let s = Server::parse("myalias").unwrap();
        assert_eq!((s.user.as_str(), s.port), ("", 0));
        let s = Server::parse("sftp://root@[::1]:22/etc/hosts").unwrap();
        assert_eq!(s.host, "::1");
        assert_eq!(s.to_string(), "root@[::1]:22");
        assert_eq!(Server::parse("fe80::1").unwrap().host, "fe80::1");
        assert!(Server::parse("").is_none());
        assert!(Server::parse("-oProxyCommand=x").is_none());
        assert!(Server::parse("me@host:abc").is_none());
        assert!(Server::parse("a b").is_none());
    }

    #[test]
    fn urls() {
        let (s, p) = parse_url("sftp://me@host:2200/var/www/a%20b.html").unwrap();
        assert_eq!(s.to_string(), "me@host:2200");
        assert_eq!(p, "/var/www/a b.html");
        let (_, p) = parse_url("SFTP://host/~/notes.txt").unwrap();
        assert_eq!(p, "notes.txt");
        assert!(parse_url("/home/me").is_none());
    }

    #[test]
    fn local_copies_round_trip() {
        let root = Path::new("/cache/sftp");
        let server = Server::parse("me@host:2222").unwrap();
        for path in [
            "/etc/nginx/nginx.conf",
            "/home/me/a b/c%d.txt",
            "/srv/CON.txt",
            "/x/trailing.",
            "/x/..",
            "/x/a:b*c?d\"e<f>g|h\\i",
            "/x/ünïcødé/日本.md",
        ] {
            let local = local_path(root, &server, path);
            for c in local.strip_prefix(root).unwrap().components() {
                let name = c.as_os_str().to_string_lossy();
                assert!(
                    !name.contains([':', '*', '?', '"', '<', '>', '|', '\\']),
                    "{name}"
                );
                assert!(!name.ends_with('.') && !name.ends_with(' '), "{name}");
                assert_ne!(name.to_uppercase().split('.').next(), Some("CON"));
            }
            assert_eq!(
                remote_of(root, &local),
                Some((server.clone(), path.to_string()))
            );
        }
        assert!(remote_of(root, Path::new("/elsewhere/x")).is_none());
        assert_eq!(
            local_path(root, &server, "/a/b.txt"),
            root.join("me@host%3A2222").join("a").join("b.txt")
        );
    }
}
