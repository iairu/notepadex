//! Beyond Notepad++: remote folders, as VS Code's Remote - SSH and Zed's
//! remote projects have them. File > Open Remote Folder (SSH) puts a
//! folder of a server in the Explorer, next to the local ones:
//!
//! * The folder is named by its stand-in under the cache folder
//!   (`nex_core::ssh`), so the Explorer, the workspace kept in config.xml,
//!   the recent folders and the tabs treat it like any other folder.
//! * The Explorer lists it over SFTP, on a thread of its own: a listing is
//!   shown at once from what was read last and read again in the
//!   background (every few seconds, and on Refresh).
//! * A file opened from it is fetched fresh unless a tab has it already,
//!   and saving it sends it back (crate::sftp). New File, New Folder,
//!   Rename and Delete happen on the server.
//! * The terminal (crate::terminal), git (crate::git) and the language
//!   servers (nex_lsp) of a remote folder run on the server over `ssh`.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::folder_watch::Entry;
use nex_core::ssh::Server;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How long a listing is shown before it is read again.
const FRESH: f64 = 5.0;

/// The listings of remote folders, read on threads (one a server).
#[derive(Default)]
pub struct Listings {
    /// By stand-in folder: when it was read (the frame's time) and what
    /// was found.
    read: HashMap<PathBuf, (f64, Result<Vec<Entry>, String>)>,
    /// Folders being read.
    asked: HashSet<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    workers: HashMap<Server, std::sync::mpsc::Sender<(PathBuf, String)>>,
    #[cfg(not(target_arch = "wasm32"))]
    channel: Option<(
        std::sync::mpsc::Sender<Listed>,
        std::sync::mpsc::Receiver<Listed>,
    )>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Listed {
    dir: PathBuf,
    result: Result<Vec<Entry>, String>,
}

impl Listings {
    /// Reads everything again (Refresh, or after a change made here).
    pub fn invalidate(&mut self) {
        for (at, _) in self.read.values_mut() {
            *at = f64::MIN;
        }
    }

    /// The entries of `dir` (the stand-in of folder `path` on `server`):
    /// what was read last, while it is read again when it is old. Empty
    /// until the first listing comes.
    pub fn list(
        &mut self,
        ctx: &egui::Context,
        dir: &Path,
        server: &Server,
        path: &str,
    ) -> std::io::Result<&[Entry]> {
        let now = ctx.input(|i| i.time);
        #[cfg(not(target_arch = "wasm32"))]
        self.take(now);
        let old = self.read.get(dir).is_none_or(|(at, _)| now - *at > FRESH);
        if old && !self.asked.contains(dir) {
            self.ask(ctx, dir, server, path);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(FRESH));
        match self.read.get(dir) {
            Some((_, Ok(entries))) => Ok(entries),
            Some((_, Err(e))) => Err(std::io::Error::other(e.clone())),
            None => Ok(&[]),
        }
    }

    /// Whether `dir` was listed and failed: the error.
    pub fn error(&self, dir: &Path) -> Option<&str> {
        match self.read.get(dir) {
            Some((_, Err(e))) => Some(e),
            _ => None,
        }
    }

    /// Whether `dir` is being read for the first time.
    pub fn loading(&self, dir: &Path) -> bool {
        self.asked.contains(dir) && !self.read.contains_key(dir)
    }

    #[cfg(target_arch = "wasm32")]
    fn ask(&mut self, _ctx: &egui::Context, dir: &Path, _server: &Server, _path: &str) {
        self.read.insert(
            dir.to_path_buf(),
            (
                0.0,
                Err(
                    "Remote folders need the desktop app: a browser cannot open SSH connections."
                        .into(),
                ),
            ),
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn ask(&mut self, ctx: &egui::Context, dir: &Path, server: &Server, path: &str) {
        self.asked.insert(dir.to_path_buf());
        let job = (dir.to_path_buf(), path.to_string());
        if let Some(tx) = self.workers.get(server) {
            if tx.send(job.clone()).is_ok() {
                return;
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let done = self
            .channel
            .get_or_insert_with(std::sync::mpsc::channel)
            .0
            .clone();
        let s = server.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name(format!("remote {s}"))
            .spawn(move || worker(s, rx, done, ctx))
            .ok();
        let _ = tx.send(job);
        self.workers.insert(server.clone(), tx);
    }

    /// The listings that came.
    #[cfg(not(target_arch = "wasm32"))]
    fn take(&mut self, now: f64) {
        let Some((_, rx)) = &self.channel else {
            return;
        };
        while let Ok(Listed { dir, result }) = rx.try_recv() {
            self.asked.remove(&dir);
            // a folder that went away keeps no stale rows
            self.read.insert(dir, (now, result));
        }
    }
}

/// One connection's thread: lists the folders asked, one after the other.
#[cfg(not(target_arch = "wasm32"))]
fn worker(
    server: Server,
    jobs: std::sync::mpsc::Receiver<(PathBuf, String)>,
    done: std::sync::mpsc::Sender<Listed>,
    ctx: egui::Context,
) {
    let mut session = None;
    for (dir, path) in jobs {
        let mut result: Result<Vec<Entry>, String> = Err(String::new());
        for attempt in 0..2 {
            if session.is_none() {
                match crate::sftp::connect(&server) {
                    Ok(s) => session = Some(s),
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                }
            }
            match crate::sftp::list_dir(session.as_mut().unwrap(), &path) {
                Ok(entries) => {
                    result = Ok(entries
                        .into_iter()
                        .map(|(name, is_dir, link)| Entry {
                            dir: is_dir,
                            link,
                            path: dir.join(nex_core::ssh::encode_segment(&name)),
                            name,
                        })
                        .collect());
                    break;
                }
                Err(e) => {
                    // a dropped connection is made again, once
                    session = None;
                    result = Err(e.to_string());
                    if attempt == 0
                        && matches!(
                            e.kind(),
                            std::io::ErrorKind::BrokenPipe
                                | std::io::ErrorKind::UnexpectedEof
                                | std::io::ErrorKind::ConnectionReset
                        )
                    {
                        continue;
                    }
                    break;
                }
            }
        }
        if let Ok(entries) = &result {
            // the folders exist here too, so the tree's folder checks work
            for e in entries.iter().filter(|e| e.dir) {
                let _ = std::fs::create_dir_all(&e.path);
            }
            let mut entries = entries.clone();
            sort(&mut entries);
            result = Ok(entries);
        }
        if done.send(Listed { dir, result }).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

/// As the Explorer lists local folders: folders first, then files, each
/// by name, dot files left out.
pub fn sort(entries: &mut Vec<Entry>) {
    entries.retain(|e| !e.name.starts_with('.'));
    entries.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// Puts folder `path` of `server` in the workspace.
pub fn open_folder(app: &mut crate::app::App, server: &Server, path: &str) {
    let local = nex_core::ssh::local_of(server, path);
    let _ = std::fs::create_dir_all(&local);
    app.panels.add_folder(local.clone());
    app.panels.watch.invalidate();
    crate::file_finder::remember(app, &local);
}

/// The name shown for a workspace root: `folder [user@host]` for a remote
/// one.
pub fn root_label(root: &Path) -> Option<String> {
    let (server, path) = nex_core::ssh::locate(root)?;
    let name = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("/");
    Some(format!("{name} [{server}]"))
}

// ----- file operations on the server ----------------------------------------------

/// What New File, New Folder, Rename and Delete do in a remote folder:
/// the same on the server, with `ssh`. `Ok(Some(file))`: a file to open.
pub fn apply(
    action: &crate::folder_ops::Action,
    text: &str,
) -> Option<Result<Option<PathBuf>, String>> {
    use crate::folder_ops::Action;
    use nex_core::ssh::quote;
    let path = match action {
        Action::NewFile(p) | Action::NewFolder(p) | Action::Rename(p) | Action::Delete(p) => p,
        _ => return None,
    };
    let (server, remote) = nex_core::ssh::locate(path)?;
    if crate::platform::IS_WEB {
        return Some(Err("Remote folders need the desktop app.".into()));
    }
    let name = text.trim();
    let check = |name: &str| -> Result<(), String> {
        match action {
            Action::Delete(_) => Ok(()),
            // "a/b/c.txt" makes the folders on the way
            Action::NewFile(_) | Action::NewFolder(_) => {
                name.split('/').try_for_each(crate::folder_ops::valid_name)
            }
            _ => crate::folder_ops::valid_name(name),
        }
    };
    if let Err(e) = check(name) {
        return Some(Err(e));
    }
    let child = |dir: &str| crate::sftp::proto::join(dir, name);
    let result = match action {
        Action::NewFile(_) => {
            let to = child(&remote);
            nex_core::ssh::run(
                &server,
                &format!(
                    "[ -e {0} ] && {{ echo \"{1} already exists\" >&2; exit 1; }}; mkdir -p -- \"$(dirname -- {0})\" && : > {0}",
                    quote(&to),
                    name.replace(['"', '\\', '$', '`'], "")
                ),
            )
            .map(|_| Some(nex_core::ssh::local_of(&server, &to)))
        }
        Action::NewFolder(_) => {
            let to = child(&remote);
            nex_core::ssh::run(&server, &format!("mkdir -p -- {}", quote(&to))).map(|_| {
                let _ = std::fs::create_dir_all(nex_core::ssh::local_of(&server, &to));
                None
            })
        }
        Action::Rename(_) => {
            let to = child(&crate::sftp::proto::parent(&remote));
            nex_core::ssh::run(
                &server,
                &format!(
                    "[ -e {1} ] && {{ echo \"{2} already exists\" >&2; exit 1; }}; mv -- {0} {1}",
                    quote(&remote),
                    quote(&to),
                    name.replace(['"', '\\', '$', '`'], "")
                ),
            )
            .map(|_| {
                // the copy here follows, so an open tab keeps its file
                let from = nex_core::ssh::local_of(&server, &remote);
                if from.exists() {
                    let _ = std::fs::rename(&from, nex_core::ssh::local_of(&server, &to));
                }
                None
            })
        }
        Action::Delete(_) => {
            if nex_core::ssh::root_of(path).as_deref() == Some(path.as_path()) {
                return Some(Err("A remote workspace folder is removed from the workspace, not deleted: use Remove Folder from Workspace.".into()));
            }
            nex_core::ssh::run(&server, &format!("rm -rf -- {}", quote(&remote))).map(|_| {
                let local = nex_core::ssh::local_of(&server, &remote);
                let _ = if local.is_dir() {
                    std::fs::remove_dir_all(&local)
                } else {
                    std::fs::remove_file(&local)
                };
                None
            })
        }
        _ => return None,
    };
    Some(result.map_err(|e| format!("{server}: {e}")))
}

/// Whether an operation on `paths` must be refused because it mixes or
/// copies remote files (moving and copying are not done over SSH yet).
pub fn refuses(paths: &[&Path]) -> Option<&'static str> {
    paths
        .iter()
        .any(|p| nex_core::ssh::locate(p).is_some())
        .then_some("Moving and copying files is not available in remote folders yet: use the terminal of the folder.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_remote_roots() {
        let server = Server::parse("me@host:2222").unwrap();
        let root = nex_core::ssh::local_of(&server, "/srv/app");
        assert_eq!(root_label(&root).as_deref(), Some("app [me@host:2222]"));
        assert_eq!(
            root_label(&nex_core::ssh::local_of(&server, "/")).as_deref(),
            Some("/ [me@host:2222]")
        );
        assert!(root_label(Path::new("/home/me/src")).is_none());
    }

    #[test]
    fn sorts_like_local_folders() {
        let e = |name: &str, dir| Entry {
            dir,
            link: false,
            name: name.into(),
            path: PathBuf::from(name),
        };
        let mut v = vec![
            e("b.txt", false),
            e(".git", true),
            e("Src", true),
            e("a.rs", false),
        ];
        sort(&mut v);
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Src", "a.rs", "b.txt"]);
    }

    /// Remote folders end to end against a local sshd that lets this user
    /// in with a key (`NOTEPADEX_SFTP_TEST=user@host:port`): the listing,
    /// the file operations, git, the root of a language server and Go to
    /// File, all on the server.
    #[test]
    fn against_sshd() {
        use crate::folder_ops::Action;
        let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
            return;
        };
        let server = Server::parse(&target).unwrap();
        let cache = std::env::temp_dir().join(format!("nex-remote-cache-{}", std::process::id()));
        std::env::set_var("NOTEPADEX_SFTP_CACHE", &cache);
        let home = nex_core::ssh::run(&server, "pwd")
            .unwrap()
            .trim()
            .to_string();
        let dir = format!("{home}/nex remote test");
        nex_core::ssh::run(
            &server,
            &format!(
                "rm -rf {0} && mkdir -p {0}/src/deep && cd {0} && printf 'fn main() {{}}\\n' > src/main.rs && echo '[package]' > Cargo.toml && touch .hidden && git init -q -b main && git -c user.name=A -c user.email=a@b add -A && git -c user.name=A -c user.email=a@b commit -qm first",
                nex_core::ssh::quote(&dir)
            ),
        )
        .unwrap();
        let root = nex_core::ssh::local_of(&server, &dir);
        nex_core::ssh::set_roots(vec![root.clone()]);

        // the Explorer's listing, read on its thread
        let ctx = egui::Context::default();
        let mut l = Listings::default();
        let mut names = Vec::new();
        for _ in 0..200 {
            let entries = l.list(&ctx, &root, &server, &dir).unwrap();
            if !entries.is_empty() {
                names = entries.iter().map(|e| (e.name.clone(), e.dir)).collect();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            names,
            [("src".to_string(), true), ("Cargo.toml".to_string(), false)]
        );
        assert!(root.join("src").is_dir(), "listed folders exist here too");

        // New File (with folders on the way), New Folder, Rename, Delete
        let made = apply(&Action::NewFile(root.join("src")), "a/b.txt")
            .unwrap()
            .unwrap();
        assert_eq!(made, Some(root.join("src").join("a").join("b.txt")));
        assert!(apply(&Action::NewFile(root.join("src")), "a/b.txt")
            .unwrap()
            .is_err());
        apply(&Action::NewFolder(root.clone()), "docs")
            .unwrap()
            .unwrap();
        apply(&Action::Rename(root.join("docs")), "notes")
            .unwrap()
            .unwrap();
        apply(&Action::Delete(root.join("src").join("a")), "")
            .unwrap()
            .unwrap();
        assert!(apply(&Action::Delete(root.clone()), "").unwrap().is_err());
        let ls = nex_core::ssh::run(
            &server,
            &nex_core::ssh::in_dir(&dir, "ls -A src; ls -d notes"),
        )
        .unwrap();
        assert_eq!(
            ls.split_whitespace().collect::<Vec<_>>(),
            ["deep", "main.rs", "notes"]
        );

        // the server's git
        assert!(nex_core::ssh::which(&server, "git").is_some());
        assert!(nex_core::ssh::which(&server, "no-such-program-nex").is_none());
        // the root of a language server: the folder with Cargo.toml
        let found = nex_core::ssh::find_root(
            &server,
            &format!("{dir}/src/deep"),
            &["Cargo.toml".to_string()],
        );
        assert_eq!(found.as_deref(), Some(dir.as_str()));
        let found =
            nex_core::ssh::find_root(&server, &format!("{dir}/src"), &["*.toml".to_string()]);
        assert_eq!(found.as_deref(), Some(dir.as_str()));
        assert!(nex_core::ssh::find_root(&server, &dir, &["no-marker-nex".to_string()]).is_none());

        // Go to File
        let files = crate::file_finder::list_files(std::slice::from_ref(&root));
        let rels: Vec<&str> = files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(rels, ["Cargo.toml", "src/main.rs"]);
        assert_eq!(files[1].path, root.join("src").join("main.rs"));

        let _ = nex_core::ssh::run(&server, &format!("rm -rf {}", nex_core::ssh::quote(&dir)));
        let _ = std::fs::remove_dir_all(&cache);
        nex_core::ssh::set_roots(Vec::new());
    }
}
