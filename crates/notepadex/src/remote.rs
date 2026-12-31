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
//! * A folder in a dev container (crate::devcontainer) is a remote folder
//!   as well, reached with `docker exec`.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::folder_watch::Entry;
use nex_core::ssh::Server;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How long a listing is shown before it is read again.
const FRESH: f64 = 5.0;
/// The same for a folder that is watched on its server: a change the watch
/// does not see still shows.
const WATCHED: f64 = 30.0;

/// The listings of remote folders, read on threads (one a server).
#[derive(Default)]
pub struct Listings {
    /// By stand-in folder: when it was read (the frame's time) and what
    /// was found.
    read: HashMap<PathBuf, (f64, Result<Vec<Entry>, String>)>,
    /// Folders being read.
    asked: HashSet<PathBuf>,
    /// Whether the folder listed next is watched on its server.
    pub watched: bool,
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

    /// Reads `dir` again: something was made, renamed or deleted in it.
    pub fn stale(&mut self, dir: &Path) {
        if let Some((at, _)) = self.read.get_mut(dir) {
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
        let keep = if self.watched { WATCHED } else { FRESH };
        let old = self.read.get(dir).is_none_or(|(at, _)| now - *at > keep);
        if old && !self.asked.contains(dir) {
            self.ask(ctx, dir, server, path);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(keep));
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
                            hidden: nex_core::fs::dot_name(&name),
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
/// by name.
pub fn sort(entries: &mut [Entry]) {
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
    if server.is_container() {
        // the name its devcontainer.json has, once it is known
        let of = nex_core::container::cached(&server)
            .map(|i| i.name.clone())
            .filter(|n| !n.is_empty())
            .map(|n| format!(": {n}"))
            .unwrap_or_default();
        let on = server.via.map(|v| format!(" on {v}")).unwrap_or_default();
        return Some(format!("{name} [Dev Container{of}{on}]"));
    }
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

// ----- moving and copying -----------------------------------------------------------

/// Drag and drop, and Cut/Copy then Paste, when a remote folder is on
/// either side: the file or folder `from` moved (copied, with `copy`) into
/// `to_dir`. `beside`: a copy in its own folder, named "name copy.ext".
/// Where it went (`None`: it is there already), or `None` when no remote
/// folder is involved.
///
/// * On one server: `mv` or `cp -R -p` there.
/// * Between this computer and a server, or two servers: a tar archive,
///   made on one side and unpacked on the other (`tar` on the server), then
///   the original removed for a move.
pub fn transfer(
    from: &Path,
    to_dir: &Path,
    copy: bool,
    beside: bool,
) -> Option<Result<Option<PathBuf>, String>> {
    let src = nex_core::ssh::locate(from);
    let dst = nex_core::ssh::locate(to_dir);
    if src.is_none() && dst.is_none() {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (copy, beside);
        Some(Err("Remote folders need the desktop app.".into()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    Some(transfer_native(from, to_dir, src, dst, copy, beside))
}

/// The last name of a remote path.
fn base_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

/// Where a file or folder of a remote folder, or of this computer, is,
/// as the messages say it.
pub fn shown(p: &Path) -> String {
    match nex_core::ssh::locate(p) {
        Some((server, path)) => server.url(&path),
        None => p.display().to_string(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn transfer_native(
    from: &Path,
    to_dir: &Path,
    src: Option<(Server, String)>,
    dst: Option<(Server, String)>,
    copy: bool,
    beside: bool,
) -> Result<Option<PathBuf>, String> {
    use crate::sftp::proto::{join, parent};
    use nex_core::ssh::{local_of, quote, run, run_bytes, run_input};
    let name = match &src {
        Some((_, path)) => base_name(path),
        None => from
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    if name.is_empty() {
        return Err(format!("\"{}\" cannot be moved.", shown(from)));
    }
    if !copy {
        if let Some((_, path)) = &src {
            if nex_core::ssh::root_of(from).as_deref() == Some(from) || path == "/" {
                return Err("A remote workspace folder is not moved: use Remove Folder from Workspace, and open the folder where it is now.".into());
            }
        }
    }
    if to_dir.starts_with(from) {
        return Err(format!("\"{name}\" cannot be moved into itself."));
    }
    // the name it gets there
    let new_name = if beside {
        let candidates: Vec<String> = (1..=100)
            .map(|n| crate::explorer::copy_candidate(&name, n))
            .collect();
        match &dst {
            Some((server, dir)) => {
                let list: Vec<String> = candidates.iter().map(|c| quote(c)).collect();
                run(
                    server,
                    &nex_core::ssh::in_dir(
                        dir,
                        &format!(
                            "for n in {}; do [ -e \"$n\" ] || [ -L \"$n\" ] || {{ printf %s \"$n\"; exit 0; }}; done; echo 'No free name for the copy' >&2; exit 1",
                            list.join(" ")
                        ),
                    ),
                )
                .map_err(|e| format!("{server}: {e}"))?
            }
            None => candidates
                .into_iter()
                .find(|c| to_dir.join(c).symlink_metadata().is_err())
                .ok_or("No free name for the copy")?,
        }
    } else {
        name.clone()
    };
    let to = match &dst {
        Some((server, dir)) => local_of(server, &join(dir, &new_name)),
        None => to_dir.join(&new_name),
    };
    if to == from && !copy {
        return Ok(None);
    }
    let exists_error = || format!("\"{new_name}\" already exists in {}.", shown(to_dir));
    let fail_if_there = |target: &str| {
        format!(
            "if [ -e {0} ] || [ -L {0} ]; then echo {1} >&2; exit 1; fi",
            quote(target),
            quote(&exists_error())
        )
    };
    match (&src, &dst) {
        // on one server
        (Some((s1, from_path)), Some((s2, dir))) if s1 == s2 => {
            let target = join(dir, &new_name);
            let verb = if copy { "cp -R -p" } else { "mv" };
            run(
                s1,
                &format!(
                    "{}; {verb} -- {} {}",
                    fail_if_there(&target),
                    quote(from_path),
                    quote(&target)
                ),
            )
            .map_err(|e| format!("{s1}: {e}"))?;
            if !copy {
                // the copy here follows, so an open tab keeps its file
                if from.symlink_metadata().is_ok() {
                    if let Some(p) = to.parent() {
                        let _ = std::fs::create_dir_all(p);
                    }
                    let _ = std::fs::rename(from, &to);
                }
            }
            return Ok(Some(to));
        }
        _ => {}
    }
    // the archive of `from`, named `new_name`
    let archive = match &src {
        Some((server, path)) => {
            if new_name != name {
                return Err("A copy with another name is made only in the same folder.".into());
            }
            need_tar(server)?;
            run_bytes(
                server,
                &format!(
                    "cd -- {} && tar -cf - -- {}",
                    quote(&parent(path)),
                    quote(&name)
                ),
                None,
            )
            .map_err(|e| format!("{server}: {e}"))?
        }
        None => pack(from, &new_name).map_err(|e| format!("{}: {e}", from.display()))?,
    };
    // unpacked there
    match &dst {
        Some((server, dir)) => {
            need_tar(server)?;
            run_input(
                server,
                &format!(
                    "cd -- {} && {} && tar -xf -",
                    quote(dir),
                    fail_if_there(&new_name)
                ),
                Some(&archive),
            )
            .map_err(|e| format!("{server}: {e}"))?;
        }
        None => {
            if to.symlink_metadata().is_ok() {
                return Err(exists_error());
            }
            let mut a = tar::Archive::new(&archive[..]);
            a.set_overwrite(false);
            a.unpack(to_dir)
                .map_err(|e| format!("{}: {e}", to_dir.display()))?;
        }
    }
    // a move: the original goes
    if !copy {
        match &src {
            Some((server, path)) => {
                run(server, &format!("rm -rf -- {}", quote(path)))
                    .map_err(|e| format!("{server}: {e}"))?;
                let _ = remove_local(from);
            }
            None => remove_local(from).map_err(|e| format!("{}: {e}", from.display()))?,
        }
    }
    Ok(Some(to))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn need_tar(server: &Server) -> Result<(), String> {
    nex_core::ssh::which(server, "tar")
        .map(|_| ())
        .ok_or_else(|| format!("{server}: moving files to or from a server needs tar there."))
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_local(p: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(p)?.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    }
}

/// A tar archive of the file or folder `from`, named `name` in it (links
/// kept as links).
#[cfg(not(target_arch = "wasm32"))]
fn pack(from: &Path, name: &str) -> std::io::Result<Vec<u8>> {
    let mut b = tar::Builder::new(Vec::new());
    b.follow_symlinks(false);
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_dir() {
        b.append_dir_all(name, from)?;
    } else {
        b.append_path_with_name(from, name)?;
    }
    b.into_inner()
}

// ----- Find in Files ----------------------------------------------------------------

/// The files searched, and the content of those that may hold a match.
#[cfg(not(target_arch = "wasm32"))]
pub type Fetched = (Vec<PathBuf>, HashMap<PathBuf, Vec<u8>>);

/// Find in Files in a remote folder: what the Find dialog asks.
#[cfg(not(target_arch = "wasm32"))]
pub struct Tree {
    pub server: Server,
    /// The folder on the server.
    pub path: String,
    /// Its stand-in here.
    pub dir: PathBuf,
    pub filters: String,
    pub recursive: bool,
    pub hidden: bool,
}

/// Files larger than this are not searched (as on this computer).
#[cfg(not(target_arch = "wasm32"))]
const MAX_SEARCHED: u64 = 100 * 1024 * 1024;

#[cfg(not(target_arch = "wasm32"))]
impl Tree {
    /// The files searched (their stand-ins), and the text of those that
    /// may hold a match: listed on the server with `find`, narrowed with
    /// `grep` when the search is plain text, and fetched in one tar
    /// archive. The search itself runs here, so every option of the Find
    /// dialog works as in a local folder.
    pub fn fetch(
        &self,
        q: &crate::find::Query,
    ) -> Result<(Vec<PathBuf>, HashMap<PathBuf, String>), String> {
        let (files, bytes) = self.fetch_bytes(q)?;
        let texts = bytes
            .into_iter()
            .filter_map(|(p, b)| Some((p, crate::find_ops::text_of(b)?)))
            .collect();
        Ok((files, texts))
    }

    /// [`Tree::fetch`], the files as they are there.
    pub fn fetch_bytes(&self, q: &crate::find::Query) -> Result<Fetched, String> {
        let rels = self.list()?;
        let files: Vec<PathBuf> = rels.iter().map(|r| self.local(r)).collect();
        let mut texts = HashMap::new();
        if rels.is_empty() {
            return Ok((files, texts));
        }
        need_tar(&self.server)?;
        let input = rels.iter().map(|r| format!("./{r}\n")).collect::<String>();
        let archive = nex_core::ssh::run_bytes(
            &self.server,
            &fetch_script(&self.path, q),
            Some(input.as_bytes()),
        )
        .map_err(|e| format!("{}: {e}", self.server))?;
        let mut a = tar::Archive::new(&archive[..]);
        let entries = a.entries().map_err(|e| e.to_string())?;
        for entry in entries {
            use std::io::Read;
            let Ok(mut entry) = entry else { break };
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let Some(rel) = entry.path().ok().and_then(|p| rel_of(&p)) else {
                continue;
            };
            let mut bytes = Vec::new();
            if entry.read_to_end(&mut bytes).is_err() {
                break;
            }
            texts.insert(self.local(&rel), bytes);
        }
        Ok((files, texts))
    }

    /// The files under the folder that the filters keep (their stand-ins).
    pub fn files(&self) -> Result<Vec<PathBuf>, String> {
        Ok(self.list()?.iter().map(|r| self.local(r)).collect())
    }

    /// The files under the folder that the filters keep: paths from it,
    /// `/` between names, sorted.
    fn list(&self) -> Result<Vec<String>, String> {
        let depth = if self.recursive { "" } else { " -maxdepth 1" };
        let prune = if self.hidden {
            ""
        } else {
            " \\( -type d -name '.*' -prune \\) -o"
        };
        let out = nex_core::ssh::run(
            &self.server,
            &format!(
                "cd -- {} && find . -mindepth 1{depth}{prune} -type f -size -{}c -print",
                nex_core::ssh::quote(&self.path),
                MAX_SEARCHED + 1
            ),
        )
        .map_err(|e| format!("{}: {e}", self.server))?;
        Ok(keep(
            out.lines(),
            &crate::find_ops::Filters::parse(&self.filters),
            self.recursive,
            self.hidden,
        ))
    }

    /// The stand-in of a file of the folder.
    fn local(&self, rel: &str) -> PathBuf {
        let mut p = self.dir.clone();
        for seg in rel.split('/') {
            p.push(nex_core::ssh::encode_segment(seg));
        }
        p
    }
}

/// Of the paths `find` printed (`./a/b.txt`), those Find in Files
/// searches, as `a/b.txt`, sorted.
#[cfg(not(target_arch = "wasm32"))]
fn keep<'a>(
    lines: impl Iterator<Item = &'a str>,
    filters: &crate::find_ops::Filters,
    recursive: bool,
    hidden: bool,
) -> Vec<String> {
    let mut out: Vec<String> = lines
        .filter_map(|l| l.strip_prefix("./"))
        .filter(|rel| {
            let parts: Vec<&str> = rel.split('/').collect();
            let (file, dirs) = parts.split_last().unwrap_or((&"", &[]));
            !file.is_empty()
                && (recursive || dirs.is_empty())
                && dirs.iter().all(|d| filters.folder(d, hidden))
                && filters.file(file)
        })
        .map(str::to_string)
        .collect();
    out.sort();
    out
}

/// `a/b.txt` of a path in an archive (`./a/b.txt`).
#[cfg(not(target_arch = "wasm32"))]
fn rel_of(p: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(n) => parts.push(n.to_str()?.to_string()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The command that sends the files named on its input, in a tar
/// archive: for a plain search only those `grep` finds the text in
/// (a file of another encoding may hold other letters where `grep` does
/// not see them, so only text all in ASCII is narrowed), and those with a
/// UTF-16 mark, where even ASCII letters are two bytes.
#[cfg(not(target_arch = "wasm32"))]
fn fetch_script(dir: &str, q: &crate::find::Query) -> String {
    use crate::find::Mode;
    use nex_core::ssh::quote;
    let needle = match q.mode {
        Mode::Regex => None,
        Mode::Normal => Some(q.text.clone()),
        Mode::Extended => Some(crate::find::expand_escapes(&q.text)),
    }
    .filter(|n| !n.is_empty() && !n.contains(['\n', '\r', '\0']) && n.is_ascii())
    // (a long one leaves `xargs` no room for the names)
    .filter(|n| n.len() <= 1000);
    let names = match needle {
        // the names go through in portions, however many there are; `$1` is
        // the text (`^` is the start of a line too: a few files too many)
        Some(n) => {
            let find = format!(
                "text=$1; shift; grep -l -F {}-e \"$text\" -- \"$@\"; \
                 LC_ALL=C; export LC_ALL; \
                 grep -l -e \"^$(printf '\\377\\376')\" -e \"^$(printf '\\376\\377')\" -- \"$@\"",
                if q.match_case { "" } else { "-i " },
            );
            // (sorted by bytes: other orders take some names for the same)
            format!(
                "tr '\\n' '\\000' | xargs -0 sh -c {} sh {} 2>/dev/null | LC_ALL=C sort -u | ",
                quote(&find),
                quote(&n)
            )
        }
        None => String::new(),
    };
    format!(
        "cd -- {} || exit 1; {names}tar -cf - -T - 2>/dev/null; true",
        quote(dir)
    )
}

// ----- Replace in Files -------------------------------------------------------------

/// Those of the files `paths` of `server` that cannot be written.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_protected(server: &Server, paths: &[String]) -> Result<HashSet<String>, String> {
    if paths.is_empty() {
        return Ok(HashSet::new());
    }
    let input: String = paths.iter().map(|p| format!("{p}\n")).collect();
    let script = "while IFS= read -r f; do [ -w \"$f\" ] || printf 'NEX:%s\\n' \"$f\"; done; true";
    let out = nex_core::ssh::run_input(server, &sh(script), Some(input.as_bytes()))
        .map_err(|e| format!("{server}: {e}"))?;
    let named = out.lines().filter_map(|l| l.strip_prefix("NEX:"));
    Ok(named.map(str::to_string).collect())
}

/// The content of the files `paths` of `server`; those that cannot be read
/// are missing.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_files(server: &Server, paths: &[String]) -> Result<HashMap<String, Vec<u8>>, String> {
    need_tar(server)?;
    let input: String = paths.iter().map(|p| format!(".{p}\n")).collect();
    let archive = nex_core::ssh::run_bytes(
        server,
        // h: what a link leads to
        &sh("cd / && tar -chf - -T - 2>/dev/null; true"),
        Some(input.as_bytes()),
    )
    .map_err(|e| format!("{server}: {e}"))?;
    let mut out = HashMap::new();
    let mut a = tar::Archive::new(&archive[..]);
    for entry in a.entries().map_err(|e| format!("{server}: {e}"))? {
        use std::io::Read;
        let Ok(mut entry) = entry else { break };
        let Some(rel) = entry.path().ok().and_then(|p| rel_of(&p)) else {
            continue;
        };
        let mut bytes = Vec::new();
        if entry.read_to_end(&mut bytes).is_err() {
            break;
        }
        out.insert(format!("/{rel}"), bytes);
    }
    Ok(out)
}

/// A file to be changed on a server, from what it has to what it gets.
#[cfg(not(target_arch = "wasm32"))]
pub struct Change {
    pub path: String,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

/// How that went.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq)]
pub enum Written {
    Done,
    /// It is not what it was: left alone.
    Changed,
    /// Left as it was, with why.
    Failed(String),
}

/// Changes files of a server, each only when it still is what it was. All
/// of the new content is there before the first file is touched, so that a
/// connection that breaks leaves none half written. They are written in
/// place: owner, permissions and links stay. An error: it is not known
/// which files were changed.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_files(server: &Server, changes: &[Change]) -> Result<Vec<Written>, String> {
    let input = changes_archive(changes).map_err(|e| e.to_string())?;
    let out = nex_core::ssh::run_input(server, &sh(WRITE_SCRIPT), Some(&input))
        .map_err(|e| format!("{server}: {e}"))?;
    Ok(written(&out, changes.len()))
}

/// Unpacks the archive of [`changes_archive`] and makes the changes. A
/// line for each: `NEX:<number>:<how it went>`.
#[cfg(not(target_arch = "wasm32"))]
const WRITE_SCRIPT: &str = r#"t=$(mktemp -d) || exit 1
trap 'rm -rf "$t"' EXIT
trap '' HUP PIPE
cd "$t" && tar -xf - && [ -f end ] || { echo 'The changes did not arrive whole' >&2; exit 1; }
sum() { set -- $(cksum < "$1"); echo "$1 $2"; }
i=0
while IFS= read -r f && IFS= read -r old && IFS= read -r new; do
  n=$i; i=$((i+1))
  if ! [ -f "$f" ] || [ "$(sum "$f" 2>/dev/null)" != "$old" ]; then echo "NEX:$n:changed"; continue; fi
  if ! [ -w "$f" ]; then echo "NEX:$n:it is write-protected"; continue; fi
  if ! cat "$f" > before; then echo "NEX:$n:the server's disk is full"; continue; fi
  if cat "new$n" > "$f" && [ "$(sum "$f")" = "$new" ]; then echo "NEX:$n:done"
  elif cat before > "$f" && [ "$(sum "$f")" = "$old" ]; then echo "NEX:$n:it could not be written"
  else cp before "$f.before"; echo "NEX:$n:it could not be written, and what was in it is in $f.before"; fi
done < list
exit 0"#;

/// `script` run by `sh`, whichever shell the user has there: zsh and fish
/// read some of it another way.
#[cfg(not(target_arch = "wasm32"))]
pub fn sh(script: &str) -> String {
    format!("exec /bin/sh -c {}", nex_core::ssh::quote(script))
}

/// What POSIX's `cksum` says of `data`.
#[cfg(not(target_arch = "wasm32"))]
fn cksum(data: &[u8]) -> String {
    static TABLE: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| {
            (0..8).fold((i as u32) << 24, |c, _| {
                (c << 1) ^ if c >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
            })
        })
    });
    let step = |c: u32, b: u8| (c << 8) ^ TABLE[((c >> 24) as u8 ^ b) as usize];
    let mut c = data.iter().fold(0, |c, b| step(c, *b));
    let mut n = data.len();
    while n > 0 {
        c = step(c, n as u8);
        n >>= 8;
    }
    format!("{} {}", !c, data.len())
}

/// What [`WRITE_SCRIPT`] reads: the files' names and sums, their new
/// content, and `end`, which says that all of it came.
#[cfg(not(target_arch = "wasm32"))]
fn changes_archive(changes: &[Change]) -> std::io::Result<Vec<u8>> {
    let mut b = tar::Builder::new(Vec::new());
    let mut add = |name: &str, data: &[u8]| {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o600);
        b.append_data(&mut h, name, data)
    };
    let list: String = changes
        .iter()
        .map(|c| format!("{}\n{}\n{}\n", c.path, cksum(&c.old), cksum(&c.new)))
        .collect();
    add("list", list.as_bytes())?;
    for (i, c) in changes.iter().enumerate() {
        add(&format!("new{i}"), &c.new)?;
    }
    add("end", b"")?;
    b.into_inner()
}

#[cfg(not(target_arch = "wasm32"))]
fn written(out: &str, count: usize) -> Vec<Written> {
    let mut all = vec![Written::Failed("the server did not say how it went".into()); count];
    for l in out.lines() {
        let Some((n, how)) = l.strip_prefix("NEX:").and_then(|l| l.split_once(':')) else {
            continue;
        };
        if let Some(w) = n.parse::<usize>().ok().and_then(|n| all.get_mut(n)) {
            *w = match how {
                "done" => Written::Done,
                "changed" => Written::Changed,
                why => Written::Failed(why.to_string()),
            };
        }
    }
    all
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
    fn keeps_what_find_in_files_searches() {
        let lines = [
            "./a.rs",
            "./b.txt",
            "./src/c.rs",
            "./target/d.rs",
            "./.git/e.rs",
            "./src/.hid/f.rs",
        ];
        let f = crate::find_ops::Filters::parse("*.rs !\\target");
        assert_eq!(
            keep(lines.into_iter(), &f, true, false),
            ["a.rs", "src/c.rs"]
        );
        assert_eq!(
            keep(lines.into_iter(), &f, true, true),
            [".git/e.rs", "a.rs", "src/.hid/f.rs", "src/c.rs"]
        );
        assert_eq!(keep(lines.into_iter(), &f, false, true), ["a.rs"]);
        assert_eq!(rel_of(Path::new("./a/b c")).as_deref(), Some("a/b c"));
        assert!(rel_of(Path::new("../x")).is_none());
    }

    #[test]
    fn narrows_plain_searches_on_the_server() {
        use crate::find::{Mode, Query};
        let plain = fetch_script("/srv", &Query::plain("it's", false, false));
        assert!(plain.contains("grep -l -F -i -e "), "{plain}");
        assert!(plain.contains(" sh 'it'\\''s' 2>"), "{plain}");
        let cased = fetch_script("/srv", &Query::plain("x", true, false));
        assert!(cased.contains("grep -l -F -e "), "{cased}");
        assert!(cased.contains(" sh x 2>"), "{cased}");
        for q in [
            Query {
                text: "a.*b".into(),
                mode: Mode::Regex,
                ..Default::default()
            },
            Query::plain("caf\u{e9}", true, false),
            Query::plain(&"long".repeat(300), true, false),
            Query {
                text: "a\\nb".into(),
                mode: Mode::Extended,
                ..Default::default()
            },
        ] {
            assert!(!fetch_script("/srv", &q).contains("grep"), "{q:?}");
        }
    }

    #[test]
    fn sums_like_cksum() {
        assert_eq!(cksum(b""), "4294967295 0");
        assert_eq!(cksum(b"123456789"), "930766865 9");
    }

    /// The script that changes files, run here.
    #[cfg(unix)]
    #[test]
    fn changes_files_that_are_as_they_were() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nex-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| dir.join(name).display().to_string();
        let odd = file("it's $a  b.txt");
        std::fs::write(&odd, "old").unwrap();
        std::fs::set_permissions(&odd, PermissionsExt::from_mode(0o750)).unwrap();
        std::fs::write(file("other"), "theirs").unwrap();
        let big: Vec<u8> = (0..200_000u32).map(|i| (i * 7) as u8).collect();
        let change = |path: String, old: &[u8], new: &[u8]| Change {
            path,
            old: old.to_vec(),
            new: new.to_vec(),
        };
        let changes = [
            change(odd.clone(), b"old", &big),
            change(file("other"), b"mine", b"new"),
            change(file("gone"), b"", b"new"),
        ];
        let input = changes_archive(&changes).unwrap();
        let run = |input: &[u8]| {
            let mut child = std::process::Command::new("sh")
                .args(["-c", &sh(WRITE_SCRIPT)])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let _ = child.stdin.take().unwrap().write_all(input);
            String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
        };
        // a part of it changes nothing
        run(&input[..input.len() - 2000]);
        assert_eq!(std::fs::read(&odd).unwrap(), b"old");
        assert_eq!(
            written(&run(&input), 3),
            [Written::Done, Written::Changed, Written::Changed]
        );
        assert_eq!(std::fs::read(&odd).unwrap(), big);
        let mode = std::fs::metadata(&odd).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
        assert_eq!(std::fs::read(file("other")).unwrap(), b"theirs");
        assert!(!dir.join("gone").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The command itself, run here: which files it sends.
    #[cfg(unix)]
    #[test]
    fn sends_the_files_that_may_match() {
        use crate::find::Query;
        use std::io::Write;
        use std::process::{Command, Stdio};
        let dir = std::env::temp_dir().join(format!("nex-fetch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub dir")).unwrap();
        let utf16 = |mark: [u8; 2], bytes: fn(u16) -> [u8; 2]| {
            let text = "an apple".encode_utf16().flat_map(bytes);
            mark.into_iter().chain(text).collect::<Vec<u8>>()
        };
        let files = [
            ("plain.txt", b"an apple".to_vec()),
            ("upper.txt", b"one\nAPPLE\n".to_vec()),
            ("other.txt", b"a pear \xFF\xFE".to_vec()),
            ("sub dir/it's le.txt", utf16([0xFF, 0xFE], u16::to_le_bytes)),
            ("be.txt", utf16([0xFE, 0xFF], u16::to_be_bytes)),
            // the same name to `sort` in some languages
            ("\u{560}.txt", b"a plum".to_vec()),
            ("\u{588}.txt", b"a plum".to_vec()),
        ];
        // more names than fit in one argument
        let mut names: String = (0..6000).map(|n| format!("./no such file {n}\n")).collect();
        for (name, bytes) in &files {
            std::fs::write(dir.join(name), bytes).unwrap();
            names += &format!("./{name}\n");
        }
        let sent = |q: &Query| {
            let mut child = Command::new("sh")
                .arg("-c")
                .arg(fetch_script(&dir.to_string_lossy(), q))
                .env("LC_ALL", "en_US.UTF-8")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut input = child.stdin.take().unwrap();
            input.write_all(names.as_bytes()).unwrap();
            drop(input);
            let out = child.wait_with_output().unwrap().stdout;
            let mut archive = tar::Archive::new(&out[..]);
            let entries = archive.entries().unwrap();
            let mut names: Vec<String> = entries
                .filter_map(|e| rel_of(&e.ok()?.path().ok()?))
                .collect();
            names.sort();
            names
        };
        let marked = ["be.txt", "sub dir/it's le.txt"];
        let found = sent(&Query::plain("apple", true, false));
        assert_eq!(found, [marked[0], "plain.txt", marked[1]]);
        let found = sent(&Query::plain("apple", false, false));
        assert_eq!(found, [marked[0], "plain.txt", marked[1], "upper.txt"]);
        assert_eq!(sent(&Query::plain("nowhere", true, false)), marked);
        assert_eq!(sent(&Query::plain("a plum", true, false)).len(), 4);
        // letters outside ASCII are looked for here, in every file
        assert_eq!(sent(&Query::plain("\u{e9}", true, false)).len(), 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_moves_are_not_taken() {
        assert!(transfer(Path::new("/tmp/a"), Path::new("/tmp/b"), false, false).is_none());
    }

    #[test]
    fn sorts_like_local_folders() {
        let e = |name: &str, dir| Entry {
            dir,
            link: false,
            hidden: nex_core::fs::dot_name(name),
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
        assert_eq!(names, [".git", "Src", "a.rs", "b.txt"]);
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

        // Find in Files: every file listed, the text of those that hold it
        nex_core::ssh::run(
            &server,
            &nex_core::ssh::in_dir(
                &dir,
                "mkdir -p .cache 'odd dir' && echo 'fn main() {}' > .cache/x.rs && printf 'x\\nFN MAIN\\n' > 'odd dir/a b.rs' && echo none > src/deep/z.rs",
            ),
        )
        .unwrap();
        let tree = Tree {
            server: server.clone(),
            path: dir.clone(),
            dir: root.clone(),
            filters: "*.rs".into(),
            recursive: true,
            hidden: false,
        };
        for mode in [crate::find::Mode::Normal, crate::find::Mode::Regex] {
            let q = crate::find::Query {
                text: if mode == crate::find::Mode::Regex {
                    r"fn\s+main".into()
                } else {
                    "fn main".into()
                },
                mode,
                ..Default::default()
            };
            let (files, texts) = tree.fetch(&q).unwrap();
            let odd = tree.local("odd dir/a b.rs");
            assert_eq!(
                files,
                [
                    odd.clone(),
                    root.join("src/deep/z.rs"),
                    root.join("src/main.rs")
                ]
            );
            assert!(texts[&odd].contains("FN MAIN"));
            assert!(texts.contains_key(&root.join("src/main.rs")));
            // plain text narrowed on the server; a pattern fetches all
            assert_eq!(
                texts.contains_key(&root.join("src/deep/z.rs")),
                mode == crate::find::Mode::Regex
            );
        }

        // moving and copying: on the server, to and from this computer
        let here = std::env::temp_dir().join(format!("nex-remote-here-{}", std::process::id()));
        std::fs::create_dir_all(here.join("up/inner")).unwrap();
        std::fs::write(here.join("up/inner/f.txt"), "local").unwrap();
        assert_eq!(
            transfer(&here.join("up"), &root.join("src"), false, false)
                .unwrap()
                .unwrap(),
            Some(root.join("src").join("up"))
        );
        assert!(!here.join("up").exists(), "moved, not copied");
        assert!(
            transfer(&root.join("src/main.rs"), &root.join("src"), true, true)
                .unwrap()
                .unwrap()
                .is_some()
        );
        transfer(&root.join("Cargo.toml"), &root.join("src"), false, false)
            .unwrap()
            .unwrap();
        assert!(transfer(
            &root.join("src/main.rs"),
            &root.join("src/up"),
            false,
            false
        )
        .unwrap()
        .is_ok());
        assert!(transfer(
            &root.join("src/up/main.rs"),
            &root.join("src/up"),
            false,
            false
        )
        .unwrap()
        .unwrap()
        .is_none());
        assert!(
            transfer(&root.join("src"), &root.join("src/up"), false, false)
                .unwrap()
                .is_err()
        );
        // back to this computer, as a copy
        transfer(&root.join("src/up"), &here, true, false)
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(here.join("up/inner/f.txt")).unwrap(),
            "local"
        );
        assert!(here.join("up/main.rs").is_file());
        assert!(transfer(&root.join("src/up"), &here, true, false)
            .unwrap()
            .is_err());
        let ls = nex_core::ssh::run(
            &server,
            &nex_core::ssh::in_dir(&dir, "find src -type f | sort"),
        )
        .unwrap();
        assert_eq!(
            ls.lines().collect::<Vec<_>>(),
            [
                "src/Cargo.toml",
                "src/deep/z.rs",
                "src/main copy.rs",
                "src/up/inner/f.txt",
                "src/up/main.rs"
            ]
        );

        let _ = nex_core::ssh::run(&server, &format!("rm -rf {}", nex_core::ssh::quote(&dir)));
        let _ = std::fs::remove_dir_all(&cache);
        let _ = std::fs::remove_dir_all(&here);
        nex_core::ssh::set_roots(Vec::new());
    }
}
