//! File > Dev Containers: the commands and the window.

use super::up::{self, Event, Request, Up};
use super::{config, host, ports};
use super::{CMD_LOCAL, CMD_LOG, CMD_OPEN, CMD_REBUILD, CMD_START, CMD_STOP};
use crate::app::App;
use crate::motion::UiExt as _;
use nex_core::container;
use nex_core::ssh::Server;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::SystemTime;

/// The containers opened: which folder each belongs to, also once it was
/// removed.
const KNOWN_FILE: &str = "devContainers.json";
const MAX_LOG: usize = 5000;

/// What a new devcontainer.json starts from.
const TEMPLATES: &[(&str, &str)] = &[
    ("Ubuntu", "mcr.microsoft.com/devcontainers/base:ubuntu"),
    (
        "Alpine Linux",
        "mcr.microsoft.com/devcontainers/base:alpine",
    ),
    ("C and C++", "mcr.microsoft.com/devcontainers/cpp:debian"),
    ("C# (.NET)", "mcr.microsoft.com/devcontainers/dotnet:9.0"),
    ("Go", "mcr.microsoft.com/devcontainers/go:1"),
    ("Java", "mcr.microsoft.com/devcontainers/java:21"),
    (
        "JavaScript (Node.js)",
        "mcr.microsoft.com/devcontainers/javascript-node:24",
    ),
    ("PHP", "mcr.microsoft.com/devcontainers/php:8"),
    ("Python", "mcr.microsoft.com/devcontainers/python:3"),
    ("Ruby", "mcr.microsoft.com/devcontainers/ruby:3"),
    ("Rust", "mcr.microsoft.com/devcontainers/rust:1"),
    (
        "TypeScript (Node.js)",
        "mcr.microsoft.com/devcontainers/typescript-node:24",
    ),
];

/// A configuration of the folder in the window.
#[derive(Clone)]
struct Choice {
    path: PathBuf,
    /// As the list shows it.
    label: String,
    what: String,
    notes: Vec<String>,
    error: bool,
}

struct Running {
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    /// The SSH server the folder and its configuration are on.
    via: Option<Server>,
    folder: PathBuf,
    config: PathBuf,
}

/// Another thread's work whose end is told in a message.
type Side = Receiver<Result<String, String>>;

/// A folder of a server that is looked at on a thread: its path, and the
/// configurations in it.
type Look = Receiver<Result<(String, Vec<Choice>), String>>;

/// The folder [`State::choices`] is of.
struct Place {
    via: Option<Server>,
    folder: PathBuf,
}

#[derive(Default)]
pub struct State {
    open: bool,
    folder: String,
    /// The folder [`State::choices`] is of.
    read: Option<String>,
    /// That folder, once it is known to be there.
    place: Option<Place>,
    /// One of a server is still being read.
    looking: Option<Look>,
    /// Why it could not be.
    look_error: Option<String>,
    choices: Vec<Choice>,
    chosen: usize,
    template: usize,
    /// (line, one of ours)
    log: Vec<(String, bool)>,
    running: Option<Running>,
    error: Option<String>,
    side: Option<Side>,
    ports: ports::Ports,
    /// The workspace's folders as they were last looked at, and the
    /// containers among them.
    seen: Vec<PathBuf>,
    servers: Vec<Server>,
    offered: HashSet<PathBuf>,
    /// Folders of servers being asked whether they have a dev container.
    offers: Vec<Receiver<PathBuf>>,
    /// The open files of containers that are files of this computer.
    mirrored: HashMap<PathBuf, Mirrored>,
    /// When they are looked at next.
    mirror_at: f64,
}

/// The size and time of a file; None when there is none.
type Seen = Option<(u64, SystemTime)>;

/// What an open file was like at the last looks: one still being written
/// changes between two.
#[derive(Clone, Copy)]
struct Mirrored {
    /// The version its stand-in has; None before the first.
    has: Option<Seen>,
    last: Seen,
}

impl State {
    fn say(&mut self, text: String, step: bool) {
        if self.log.len() >= MAX_LOG {
            self.log.drain(..MAX_LOG / 10);
        }
        self.log.push((text, step));
    }

    /// Reads the configurations of the folder typed, when it changed; those
    /// of a folder on a server on a thread, `now` or once the typing ends.
    fn look(&mut self, ctx: &egui::Context, now: bool) {
        if let Some(found) = self.looking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.looking = None;
            match found {
                Ok((folder, choices)) => {
                    let via = server_folder(&self.folder).map(|(s, _)| s);
                    self.place = Some(Place {
                        via,
                        folder: folder.into(),
                    });
                    self.choices = choices;
                }
                Err(e) => self.look_error = Some(e),
            }
        }
        if self.read.as_deref() == Some(self.folder.as_str()) {
            return;
        }
        self.chosen = 0;
        self.choices.clear();
        self.place = None;
        self.looking = None;
        self.look_error = None;
        let Some((via, path)) = server_folder(&self.folder) else {
            let folder = PathBuf::from(self.folder.trim());
            if self.folder.trim().is_empty() {
                self.read = Some(self.folder.clone());
                return;
            }
            let of = folder.clone();
            let look = move || {
                let configs = of.is_dir().then(|| config::find(&of))?;
                let read = |path: PathBuf| {
                    let cfg = config::read(&path);
                    choice(None, &of, path, cfg)
                };
                Some(configs.into_iter().map(read).collect::<Vec<_>>())
            };
            // (one whose drive does not answer is looked at again)
            let Some(found) = crate::drives::ask(&folder, look) else {
                return;
            };
            self.read = Some(self.folder.clone());
            if let Some(choices) = found {
                self.choices = choices;
                self.place = Some(Place { via: None, folder });
            }
            return;
        };
        if !now {
            return;
        }
        self.read = Some(self.folder.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        self.looking = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let found = host::look(&via, &path).map(|(folder, found)| {
                let choices = found
                    .into_iter()
                    .map(|(path, text)| {
                        let cfg =
                            config::parse(&text).map_err(|e| format!("{}: {e}", path.display()));
                        choice(Some(&via), Path::new(&folder), path, cfg)
                    })
                    .collect();
                (folder, choices)
            });
            let _ = tx.send(found);
            ctx.request_repaint();
        });
    }
}

/// Configuration `path` of `folder` as the window shows it.
fn choice(
    via: Option<&Server>,
    folder: &Path,
    path: PathBuf,
    cfg: Result<Value, String>,
) -> Choice {
    let file = path
        .strip_prefix(folder)
        .unwrap_or(&path)
        .display()
        .to_string();
    match cfg {
        Ok(cfg) => {
            let (what, notes) = up::summary(&cfg, via);
            Choice {
                label: match config::text(&cfg, "name") {
                    Some(n) => format!("{n} ({file})"),
                    None => file,
                },
                path,
                what,
                notes,
                error: false,
            }
        }
        Err(e) => Choice {
            path,
            label: file,
            what: e,
            notes: Vec::new(),
            error: true,
        },
    }
}

/// `sftp://user@host/folder` typed in the window.
fn server_folder(text: &str) -> Option<(Server, String)> {
    let (server, path) = crate::sftp::parse_url(text)?;
    let trimmed = path.trim_end_matches('/');
    Some((
        server,
        if trimmed.is_empty() { "/" } else { trimmed }.to_string(),
    ))
}

/// Folder `folder` of `via` as the window's field has it.
fn shown(via: Option<&Server>, folder: &Path) -> String {
    match via {
        Some(via) => via.url(&folder.to_string_lossy().replace('%', "%25")),
        None => config::plain_path(folder),
    }
}

/// A folder of the workspace that is not in a container, in the field.
fn shown_folder(root: &Path) -> Option<String> {
    match nex_core::ssh::locate(root) {
        Some((server, _)) if server.is_container() => None,
        Some((server, path)) => Some(shown(Some(&server), Path::new(&path))),
        None => Some(shown(None, root)),
    }
}

/// Where folder `folder` of `via` is in the workspace.
fn in_workspace(via: Option<&Server>, folder: &Path) -> PathBuf {
    match via {
        Some(via) => nex_core::ssh::local_of(via, &folder.to_string_lossy()),
        None => folder.to_path_buf(),
    }
}

// ----- which container ---------------------------------------------------------------

/// The container folder of the workspace the commands are about: that of
/// the active file, else the first.
fn current(app: &App) -> Option<(PathBuf, Server, String)> {
    let of = |root: &PathBuf| {
        let (server, path) = nex_core::ssh::locate(root)?;
        server.is_container().then(|| (root.clone(), server, path))
    };
    let active = app
        .tabs
        .get(app.active)
        .and_then(|t| t.doc.path.as_deref())
        .and_then(nex_core::ssh::root_of);
    active
        .as_ref()
        .and_then(of)
        .or_else(|| app.panels.folders.iter().find_map(of))
}

/// The folder and configuration `server` was made from, on the computer it
/// runs on.
fn origin(server: &Server) -> Option<(PathBuf, PathBuf)> {
    let from = |folder: &str, config: &str| {
        (!folder.is_empty() && !config.is_empty())
            .then(|| (PathBuf::from(folder), PathBuf::from(config)))
    };
    if let Some(i) = container::cached(server) {
        if let Some(o) = from(&i.local_folder, &i.config_file) {
            return Some(o);
        }
    }
    let name = server.to_string();
    known()
        .iter()
        .find(|k| k["container"] == name.as_str())
        .and_then(|k| from(k["folder"].as_str()?, k["config"].as_str()?))
}

fn known() -> Vec<Value> {
    std::fs::read_to_string(crate::app::config_dir().join(KNOWN_FILE))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["containers"].as_array().cloned())
        .unwrap_or_default()
}

fn remember(server: &Server, folder: &Path, config: &Path) {
    let name = server.to_string();
    let mut list = known();
    list.retain(|k| k["container"] != name.as_str());
    list.insert(
        0,
        json!({
            "container": name,
            "folder": config::plain_path(folder),
            "config": config::plain_path(config),
        }),
    );
    list.truncate(50);
    let dir = crate::app::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(
        dir.join(KNOWN_FILE),
        serde_json::to_string_pretty(&json!({ "containers": list })).unwrap_or_default(),
    );
}

// ----- the commands --------------------------------------------------------------------

const NONE_OPEN: &str = "No folder of the workspace is in a dev container";

/// The configurations in `folder`, unless its drive does not answer.
fn configs(folder: &Path) -> Option<Vec<PathBuf>> {
    let of = folder.to_path_buf();
    crate::drives::ask(folder, move || config::find(&of))
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_OPEN => {
            // the workspace's folder that has a configuration, else that of
            // the active file, else the first
            let of_file = app
                .tabs
                .get(app.active)
                .and_then(|t| t.doc.path.as_deref())
                .and_then(nex_core::ssh::root_of);
            let folders = &app.panels.folders;
            let here = |f: &&PathBuf| nex_core::ssh::locate(f).is_none();
            let folder = folders
                .iter()
                .filter(here)
                .filter(|_| of_file.is_none())
                .find(|f| !configs(f).unwrap_or_default().is_empty())
                .and_then(|f| shown_folder(f))
                .or_else(|| shown_folder(of_file.as_deref()?))
                .or_else(|| folders.iter().find_map(|f| shown_folder(f)));
            let s = &mut app.devcontainers.native;
            s.open = true;
            if s.running.is_none() {
                if let Some(f) = folder {
                    s.folder = f;
                }
                s.read = None;
                s.error = None;
            }
        }
        CMD_LOG => {
            let folder = current(app).and_then(|(_, server, _)| {
                let (folder, _) = origin(&server)?;
                Some(shown(server.via.as_deref(), &folder))
            });
            let s = &mut app.devcontainers.native;
            s.open = true;
            if let Some(folder) = folder.filter(|_| s.running.is_none()) {
                s.folder = folder;
            }
        }
        CMD_LOCAL => reopen_locally(app, ctx),
        CMD_REBUILD | CMD_START => {
            let Some((_, server, _)) = current(app) else {
                return app.notify(ctx, NONE_OPEN);
            };
            let Some((folder, config)) = origin(&server) else {
                return app.notify(
                    ctx,
                    "Which folder this container was made from is not known: use Open Folder in Dev Container",
                );
            };
            let rebuild = id == CMD_REBUILD;
            if rebuild
                && rfd::MessageDialog::new()
                    .set_title("Rebuild Dev Container")
                    .set_description(
                        "The container is removed and made anew. What was changed in it outside the project's folder and its volumes, such as programs installed by hand, is lost.\n\nRebuild it?",
                    )
                    .set_level(rfd::MessageLevel::Warning)
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    != rfd::MessageDialogResult::Yes
            {
                return;
            }
            let via = server.via.map(|v| *v);
            start(app, ctx, via, folder, config, rebuild);
        }
        CMD_STOP => {
            let Some((_, server, _)) = current(app) else {
                return app.notify(ctx, NONE_OPEN);
            };
            stop(app, ctx, server);
        }
        _ => {}
    }
}

fn stop(app: &mut App, ctx: &egui::Context, server: Server) {
    let (tx, rx) = std::sync::mpsc::channel();
    app.devcontainers.native.side = Some(rx);
    app.notify(ctx, "Stopping the dev container...");
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = container::stop(&server).map(|_| "The dev container is stopped".to_string());
        let _ = tx.send(r);
        ctx.request_repaint();
    });
}

/// Brings the container of `folder` (of server `via`, or here) up on a
/// thread.
fn start(
    app: &mut App,
    ctx: &egui::Context,
    via: Option<Server>,
    folder: PathBuf,
    config: PathBuf,
    rebuild: bool,
) {
    let s = &mut app.devcontainers.native;
    s.open = true;
    if s.running.is_some() {
        return;
    }
    s.folder = shown(via.as_ref(), &folder);
    s.log.clear();
    s.error = None;
    // its configuration has commands to run on this computer too
    let place = in_workspace(via.as_ref(), &folder);
    if !crate::trust::is_trusted(&place) {
        s.error = Some("The folder is not trusted. Trust it first, then try again.".into());
        crate::trust::ask(&place, "its dev container");
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    s.running = Some(Running {
        rx,
        cancel: cancel.clone(),
        via: via.clone(),
        folder: folder.clone(),
        config: config.clone(),
    });
    let up = Up {
        req: Request {
            via,
            folder,
            config,
            rebuild,
        },
        tx,
        ctx: Some(ctx.clone()),
        cancel,
    };
    std::thread::Builder::new()
        .name("dev container".into())
        .spawn(move || up.work())
        .ok();
}

pub fn dev_open(app: &mut App, ctx: &egui::Context, folder: &str, open: bool) {
    let s = &mut app.devcontainers.native;
    s.open = true;
    s.folder = folder.to_string();
    if open {
        let (via, folder, found) = match server_folder(folder) {
            Some((via, path)) => match host::look(&via, &path) {
                Ok((folder, found)) => {
                    let found = found.into_iter().map(|(p, _)| p).collect();
                    (Some(via), PathBuf::from(folder), found)
                }
                Err(e) => {
                    s.error = Some(e);
                    return;
                }
            },
            None => {
                let found = configs(Path::new(folder)).unwrap_or_default();
                (None, PathBuf::from(folder), found)
            }
        };
        if let Some(config) = found.into_iter().next() {
            start(app, ctx, via, folder, config, false);
        }
    }
}

// ----- the folder and its files, here or there --------------------------------------------

/// Puts `to` in the place of folder `from` of the workspace.
fn swap_folder(app: &mut App, from: &Path, to: PathBuf) {
    let folders = &mut app.panels.folders;
    let at = folders.iter().position(|f| same(f, from));
    folders.retain(|f| *f != to && !same(f, from));
    let at = at.unwrap_or(folders.len()).min(folders.len());
    folders.insert(at, to.clone());
    app.panels.explorer.forget_root(from);
    // shows the Explorer
    app.panels.add_folder(to);
    app.panels.watch.invalidate();
}

/// Whether two paths of this computer name one folder.
fn same(a: &Path, b: &Path) -> bool {
    a == b
        || (nex_core::ssh::locate(a).is_none()
            && nex_core::ssh::locate(b).is_none()
            && crate::drives::real(a) == crate::drives::real(b))
}

/// Opens the saved files that `there` finds a counterpart for in place of
/// their tabs; the active one stays the active one.
fn move_tabs(app: &mut App, there: impl Fn(&Path) -> Option<PathBuf>) {
    let active = app.tabs.get(app.active).map(|t| t.id);
    let mut moved: Vec<(u64, PathBuf)> = app
        .tabs
        .iter()
        .filter(|t| !t.doc.is_dirty())
        .filter_map(|t| Some((t.id, there(t.doc.path.as_deref()?)?)))
        .collect();
    // opened last, it is the one shown
    moved.sort_by_key(|(id, _)| Some(*id) == active);
    for (id, path) in moved {
        app.remove_tab(id);
        app.open_path(&path);
    }
}

fn opened(app: &mut App, ctx: &egui::Context, server: &Server, folder: &str) {
    let Some(run) = &app.devcontainers.native.running else {
        return;
    };
    let via = run.via.clone();
    let (from, config) = (run.folder.clone(), run.config.clone());
    remember(server, &from, &config);
    let local = in_workspace(via.as_ref(), &from);
    let root = nex_core::ssh::local_of(server, folder);
    let _ = std::fs::create_dir_all(&root);
    swap_folder(app, &local, root.clone());
    crate::file_finder::remember(app, &root);
    nex_core::ssh::set_roots(
        app.panels
            .folders
            .iter()
            .filter(|f| nex_core::ssh::locate(f).is_some())
            .cloned()
            .collect(),
    );
    // the folder is the same one there when its devcontainer.json is:
    // with a volume or a folder of the image it is not
    let (canonical, config) = match &via {
        // both are written alike: the server gave them (`host::look`)
        Some(_) => (from, Some(config)),
        None => (
            crate::drives::real(&local),
            Some(crate::drives::real(&config)),
        ),
    };
    let rel_config = config.and_then(|c| c.strip_prefix(&canonical).map(slashes).ok());
    let mounted = rel_config.is_some_and(|rel| {
        nex_core::ssh::run(
            server,
            &format!(
                "[ -f {} ]",
                nex_core::ssh::quote(&format!("{folder}/{rel}"))
            ),
        )
        .is_ok()
    });
    if mounted {
        move_tabs(app, |p| {
            let rel = match &via {
                Some(via) => {
                    let (s, path) = nex_core::ssh::locate(p)?;
                    let path = Path::new(&path).strip_prefix(&canonical).map(slashes);
                    path.ok().filter(|_| s == *via)?
                }
                None => slashes(p.strip_prefix(&canonical).ok()?),
            };
            Some(nex_core::ssh::local_of(server, &format!("{folder}/{rel}")))
        });
    }
    app.notify(ctx, "The folder is open in its dev container");
}

/// A relative path as Linux writes it.
fn slashes(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn reopen_locally(app: &mut App, ctx: &egui::Context) {
    let Some((root, server, folder)) = current(app) else {
        return app.notify(ctx, NONE_OPEN);
    };
    let via = server.via.as_deref();
    let gone = |l: &Path| via.is_none() && crate::drives::is_dir(l) == Some(false);
    let Some((from, _)) = origin(&server).filter(|(l, _)| !gone(l)) else {
        return app.notify(ctx, "The folder this container was made from is gone");
    };
    let local = in_workspace(via, &from);
    if via.is_some() {
        let _ = std::fs::create_dir_all(&local);
    }
    app.devcontainers.native.ports.stop(&server);
    swap_folder(app, &root, local.clone());
    crate::file_finder::remember(app, &local);
    app.devcontainers.native.offered.insert(local.clone());
    move_tabs(app, |p| {
        let (s, path) = nex_core::ssh::locate(p)?;
        if s != server {
            return None;
        }
        let rel = path.strip_prefix(folder.trim_end_matches('/'))?;
        let rel = rel.strip_prefix('/')?;
        if via.is_some() {
            return Some(in_workspace(via, &host::join(via, &from, rel)));
        }
        let here = local.join(rel);
        (crate::drives::is_file(&here) == Some(true)).then_some(here)
    });
    if container::was_started(&server) {
        stop(app, ctx, server);
    }
}

// ----- every frame --------------------------------------------------------------------------

pub fn frame(app: &mut App, ctx: &egui::Context) {
    poll(app, ctx);
    folders(app, ctx);
    mirror(app, ctx);
    if app.devcontainers.native.open {
        show(app, ctx);
    }
}

fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(r) = app
        .devcontainers
        .native
        .side
        .as_ref()
        .and_then(|rx| rx.try_recv().ok())
    {
        let s = &mut app.devcontainers.native;
        s.side = None;
        // nothing answers at the ports of a stopped container
        for server in &s.servers {
            if container::cached(server).is_none() {
                s.ports.stop(server);
            }
        }
        app.panels.watch.invalidate();
        match r {
            Ok(text) => app.notify(ctx, text),
            Err(e) => app.dialogs.message("Dev Containers", e),
        }
    }
    while let Some(event) = app
        .devcontainers
        .native
        .running
        .as_ref()
        .and_then(|r| r.rx.try_recv().ok())
    {
        match event {
            Event::Log { text, step } => {
                let s = &mut app.devcontainers.native;
                let hidden = !s.open;
                s.say(text.clone(), step);
                if step && hidden {
                    app.notify(ctx, crate::said!("Dev container: {text}"));
                }
            }
            Event::Ready { server, folder } => {
                app.devcontainers.native.ports.stop(&server);
                app.git.ask_again();
                opened(app, ctx, &server, &folder);
            }
            Event::Outdated => {
                let text = "devcontainer.json changed since this container was made. File > Dev Containers > Rebuild Dev Container applies it.";
                app.devcontainers.native.say(text.into(), true);
                app.notify(ctx, text);
            }
            Event::Done(result) => {
                app.git.ask_again();
                crate::lsp::container_changed(app, ctx);
                let s = &mut app.devcontainers.native;
                s.running = None;
                match result {
                    Ok(()) => {
                        s.say(crate::native_lang::ui("Done").into_owned(), true);
                        s.open = false;
                    }
                    Err(e) => {
                        s.say(e.clone(), true);
                        s.error = Some(e);
                        s.open = true;
                    }
                }
            }
        }
    }
}

/// Keeps the ports with the containers of the workspace, and says when a
/// folder that was opened has a dev container.
fn folders(app: &mut App, ctx: &egui::Context) {
    if app.devcontainers.native.seen != app.panels.folders {
        let now = app.panels.folders.clone();
        let s = &mut app.devcontainers.native;
        s.seen = now.clone();
        s.servers.clear();
        let mut offer = None;
        for f in now {
            match nex_core::ssh::locate(&f) {
                Some((server, _)) if server.is_container() => s.servers.push(server),
                Some((server, path)) => {
                    if s.offered.insert(f.clone()) {
                        s.offers.push(ask(ctx, f, server, path));
                    }
                }
                None => {
                    if s.offered.contains(&f) {
                        continue;
                    }
                    let Some(found) = configs(&f) else {
                        // (its drive is asked again in the next frame)
                        s.seen.clear();
                        continue;
                    };
                    s.offered.insert(f.clone());
                    if !found.is_empty() {
                        offer = Some(f);
                    }
                }
            }
        }
        let gone: Vec<Server> = s
            .ports
            .open
            .keys()
            .filter(|k| !s.servers.contains(k))
            .cloned()
            .collect();
        gone.iter().for_each(|g| s.ports.stop(g));
        if let Some(f) = offer.filter(|_| s.running.is_none()) {
            let name = config::base_name(&f.to_string_lossy()).to_string();
            tell(app, ctx, &name);
        }
    }
    answers(app, ctx);
    let s = &mut app.devcontainers.native;
    for server in &s.servers {
        if s.ports.open.contains_key(server) {
            continue;
        }
        if let Some(info) = container::cached(server) {
            s.ports.start(server, &info.forward_ports);
        }
    }
}

fn tell(app: &mut App, ctx: &egui::Context, name: &str) {
    app.notify(
        ctx,
        format!("{name} has a dev container: File > Dev Containers > Open Folder in Dev Container"),
    );
}

/// Looks on a thread whether folder `path` of `server`, `root` in the
/// workspace, has a dev container; answers `root` when it has.
fn ask(ctx: &egui::Context, root: PathBuf, server: Server, path: String) -> Receiver<PathBuf> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        if host::look(&server, &path).is_ok_and(|(_, found)| !found.is_empty()) {
            let _ = tx.send(root);
            ctx.request_repaint();
        }
    });
    rx
}

/// What the threads of [`ask`] found.
fn answers(app: &mut App, ctx: &egui::Context) {
    use std::sync::mpsc::TryRecvError;
    let mut found = Vec::new();
    app.devcontainers
        .native
        .offers
        .retain(|rx| match rx.try_recv() {
            Ok(root) => {
                found.push(root);
                false
            }
            Err(e) => e == TryRecvError::Empty,
        });
    for root in found {
        // it may have been closed, or opened in its container, meanwhile
        if app.devcontainers.native.running.is_none() && app.panels.folders.contains(&root) {
            if let Some((_, path)) = nex_core::ssh::locate(&root) {
                tell(app, ctx, config::base_name(&path));
            }
        }
    }
}

/// Brings the open files of containers up to date when the ones of this
/// computer that they are changed: in a terminal of the container, by git,
/// by another program. What an open document does then is for
/// crate::file_watch.
fn mirror(app: &mut App, ctx: &egui::Context) {
    const EVERY: f64 = 1.0;
    if app.devcontainers.native.servers.is_empty() {
        return;
    }
    let now = ctx.input(|i| i.time);
    // a save on its way changes them too
    if now < app.devcontainers.native.mirror_at || app.sftp.conns.busy > 0 {
        return;
    }
    app.devcontainers.native.mirror_at = now + EVERY;
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(EVERY));
    let open: Vec<(usize, PathBuf, PathBuf)> = app
        .tabs
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let path = t.doc.path.as_deref()?;
            Some((i, path.to_path_buf(), container::mounted_from(path)?))
        })
        .collect();
    let mut known = std::mem::take(&mut app.devcontainers.native.mirrored);
    known.retain(|k, _| open.iter().any(|(_, p, _)| p == k));
    for (index, path, source) in open {
        let is = seen(&source);
        let m = known.entry(path.clone()).or_insert(Mirrored {
            has: None,
            last: None,
        });
        let still = std::mem::replace(&mut m.last, is) == is;
        if !still || m.has == Some(is) {
            continue;
        }
        let first = m.has.replace(is).is_none();
        let Some((size, time)) = is else {
            // deleted; a file the container alone can see is not
            if !first {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        };
        // a tab of the last session; what is newer here was not sent yet
        if first && seen(&path).is_some_and(|(_, here)| here >= time) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&source) else {
            continue;
        };
        let stamp = crate::sftp::Stamp {
            size,
            mtime: time
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as u32),
        };
        app.sftp.kept.set_stamp(&path, Some(stamp));
        if std::fs::read(&path).is_ok_and(|b| b == bytes) || std::fs::write(&path, bytes).is_err() {
            continue;
        }
        if first && !app.tabs[index].doc.is_dirty() {
            crate::file_watch::reload(app, index, false);
        }
    }
    app.devcontainers.native.mirrored = known;
}

fn seen(file: &Path) -> Seen {
    let m = std::fs::metadata(file).ok().filter(|m| m.is_file())?;
    Some((m.len(), m.modified().ok()?))
}

enum Action {
    Browse,
    Open(bool),
    Create,
    Cancel,
    Visit(u16),
}

fn show(app: &mut App, ctx: &egui::Context) {
    let mut open = true;
    let mut action = None;
    let s = &mut app.devcontainers.native;
    let field = egui::Id::unique("dev_container_folder");
    // a server is not asked at every letter typed
    let typing =
        ctx.memory(|m| m.has_focus(field)) && !ctx.input(|i| i.key_pressed(egui::Key::Enter));
    s.look(ctx, !typing);
    egui::Window::new("Dev Container")
        .id(egui::Id::unique("dev_container"))
        .open(&mut open)
        .default_size([640.0, 460.0])
        .collapsible(false)
        .show(ctx, |ui| {
            let busy = s.running.is_some();
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Folder:");
                    ui.add(
                        egui::TextEdit::singleline(&mut s.folder)
                            .id(field)
                            .hint_text("a folder, or sftp://user@server/folder")
                            .desired_width((ui.available_width() - 90.0).max(120.0)),
                    );
                    if ui.button("Browse...").clicked() {
                        action = Some(Action::Browse);
                    }
                });
                choose(s, ui, &mut action);
            });
            if busy {
                ui.horizontal(|ui| {
                    ui.busy();
                    let step = s.log.iter().rev().find(|(_, step)| *step);
                    ui.label(step.map(|(t, _)| t.as_str()).unwrap_or("Starting"));
                    if ui.button("Cancel").clicked() {
                        action = Some(Action::Cancel);
                    }
                });
            }
            if let Some(e) = &s.error {
                egui::ScrollArea::vertical()
                    .id_salt("dev_container_error")
                    .max_height(110.0)
                    .show(ui, |ui| ui.colored_label(ui.visuals().error_fg_color, e));
            }
            for forward in s
                .servers
                .iter()
                .filter_map(|v| s.ports.open.get(v))
                .flatten()
            {
                ui.horizontal(|ui| {
                    let there = match forward.host.as_str() {
                        "localhost" => forward.port.to_string(),
                        h => format!("{h}:{}", forward.port),
                    };
                    ui.label(format!("Port {there} of the container:"));
                    if ui
                        .link(format!("localhost:{}", forward.local))
                        .on_hover_text("Open in the browser")
                        .clicked()
                    {
                        action = Some(Action::Visit(forward.local));
                    }
                });
            }
            if !s.log.is_empty() {
                ui.separator();
                let row = ui.text_style_height(&egui::TextStyle::Monospace);
                egui::ScrollArea::both()
                    .id_salt("dev_container_log")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show_rows(ui, row, s.log.len(), |ui, rows| {
                        for (text, step) in &s.log[rows] {
                            let t = egui::RichText::new(text).monospace();
                            let t = if *step { t.strong() } else { t };
                            ui.add(egui::Label::new(t).extend());
                        }
                    });
            }
        });
    let esc = s.running.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    s.open &= open && !esc;
    match action {
        Some(Action::Browse) => {
            if let Some(dir) = crate::platform::pick_folder() {
                app.devcontainers.native.folder = dir.display().to_string();
            }
        }
        Some(Action::Open(rebuild)) => {
            if let (Some(c), Some(p)) = (s.choices.get(s.chosen), &s.place) {
                let (via, folder, config) = (p.via.clone(), p.folder.clone(), c.path.clone());
                start(app, ctx, via, folder, config, rebuild);
            }
        }
        Some(Action::Create) => {
            let Some(place) = &s.place else { return };
            let via = place.via.clone();
            let dir = host::join(via.as_ref(), &place.folder, ".devcontainer");
            let (name, image) = TEMPLATES[s.template];
            let file = host::join(via.as_ref(), &dir, "devcontainer.json");
            let text = format!(
                "// The properties: https://containers.dev/implementors/json_reference/\n{{\n\t\"name\": {},\n\t\"image\": \"{image}\"\n\n\t// Tools added to the image: https://containers.dev/features\n\t// \"features\": {{}},\n\n\t// Ports of the container to reach on this computer.\n\t// \"forwardPorts\": [],\n\n\t// Runs once, when the container was made.\n\t// \"postCreateCommand\": \"\"\n}}\n",
                json!(name)
            );
            // comments between the last property and the brace want no comma
            let written = match &via {
                Some(via) => host::create(via, &file, &text),
                None => std::fs::create_dir_all(&dir)
                    .and_then(|_| {
                        use std::io::Write;
                        std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&file)?
                            .write_all(text.as_bytes())
                    })
                    .map_err(|e| e.to_string()),
            };
            match written {
                Ok(()) => {
                    s.read = None;
                    app.open_path(&in_workspace(via.as_ref(), &file));
                }
                Err(e) => s.error = Some(format!("{}: {e}", file.display())),
            }
        }
        Some(Action::Cancel) => {
            if let Some(r) = &s.running {
                r.cancel.store(true, Ordering::Relaxed);
            }
        }
        Some(Action::Visit(port)) => {
            let _ = webbrowser::open(&format!("http://localhost:{port}"));
        }
        None => {}
    }
}

/// The configurations of the folder, or a new one to make.
fn choose(s: &mut State, ui: &mut egui::Ui, action: &mut Option<Action>) {
    if s.folder.trim().is_empty() {
        ui.label("Choose the folder to open in a container.");
        return;
    }
    let Some(c) = s.choices.get(s.chosen) else {
        if let Some(e) = &s.look_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
            if ui.button("Try Again").clicked() {
                s.read = None;
            }
            return;
        }
        if s.place.is_none() {
            if s.looking.is_some() {
                ui.horizontal(|ui| {
                    ui.busy();
                    ui.label("Looking on the server...");
                });
            } else if server_folder(&s.folder).is_some() {
                ui.label("Press Enter to look on the server.");
            } else {
                ui.label("There is no such folder.");
            }
            return;
        }
        ui.label("This folder has no devcontainer.json. Make one from:");
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("dev_container_template")
                .selected_text(TEMPLATES[s.template].0)
                .show_ui(ui, |ui| {
                    for (i, (name, _)) in TEMPLATES.iter().enumerate() {
                        ui.selectable_value(&mut s.template, i, *name);
                    }
                });
            if ui.button("Create devcontainer.json").clicked() {
                *action = Some(Action::Create);
            }
        });
        return;
    };
    let (what, notes, error) = (c.what.clone(), c.notes.clone(), c.error);
    ui.horizontal(|ui| {
        ui.label("Configuration:");
        if s.choices.len() > 1 {
            egui::ComboBox::from_id_salt("dev_container_config")
                .selected_text(&s.choices[s.chosen].label)
                .show_ui(ui, |ui| {
                    for (i, c) in s.choices.iter().enumerate() {
                        ui.selectable_value(&mut s.chosen, i, &c.label);
                    }
                });
        } else {
            ui.label(&s.choices[s.chosen].label);
        }
    });
    if error {
        ui.colored_label(ui.visuals().error_fg_color, what);
        return;
    }
    ui.label(what);
    for n in notes {
        ui.label(egui::RichText::new(format!("• {n}")).weak());
    }
    ui.horizontal(|ui| {
        if ui.button("Open in Container").clicked() {
            *action = Some(Action::Open(false));
        }
        if ui
            .button("Rebuild and Open")
            .on_hover_text("Removes the container made for this folder before and makes it anew")
            .clicked()
        {
            *action = Some(Action::Open(true));
        }
    });
}
