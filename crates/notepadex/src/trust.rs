//! Trusted folders: until the user trusts a folder, what is in it cannot
//! start programs by itself.
//!
//! * Held back: formatter programs (`.zed/settings.json` names any, and
//!   Prettier runs a project's plugins), language servers other than
//!   NotepadEX's own, tests after a save, the project's Python environment
//!   in terminals and notebooks, dev containers, and copies of the project
//!   for the agent.
//! * git only reads there, without hooks and `core.fsmonitor`, and not at
//!   all when the repository's own settings have one that is not known to
//!   be harmless ([`harmless`]): filters and the like are programs.
//! * The first time something is held back, a question in the corner asks
//!   about the folder: the Folder as Workspace root, else the repository,
//!   else the file's folder. The answer counts for the folders below too,
//!   until one of them has its own.
//! * Answers are kept in `trust.json` in this computer's settings folder,
//!   never in a synced one. File > Trusted Folders lists them.
//!
//! What the user starts by hand runs: tasks, debug scenarios, tests,
//! terminals and cells without access to the user's other files and to
//! sites (crate::restricted). The web app starts no programs and asks nothing.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// The question about the folder of the active document.
pub const CMD_TRUST: i32 = 928_100;
/// The list of answers.
pub const CMD_MANAGE: i32 = 928_101;

pub const MANAGE_TITLE: &str = "Trusted Folders...";

pub fn handles(id: i32) -> bool {
    (CMD_TRUST..=CMD_MANAGE).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("Trust: Trust the Folder of This File", CMD_TRUST),
        ("Trust: Trusted Folders", CMD_MANAGE),
    ]
    .into_iter()
    .filter(|_| !crate::platform::IS_WEB)
    .map(|(t, id)| (t.to_string(), id))
}

// ----- the answers ----------------------------------------------------------

/// Folder -> whether it is trusted.
type Answers = BTreeMap<PathBuf, bool>;

#[derive(Default)]
struct Store {
    answers: Answers,
    modified: Option<SystemTime>,
    read: bool,
    /// For the answers given in other windows.
    look: crate::drives::Look<(Option<SystemTime>, Answers)>,
    /// Counts the changes, those of other windows too.
    generation: u64,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);

/// How often the file is looked at for the answers given in other windows.
const RECHECK: Duration = Duration::from_secs(1);

fn file() -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    let dir = crate::app::local_config_dir();
    #[cfg(target_arch = "wasm32")]
    let dir = crate::app::config_dir();
    dir.join("trust.json")
}

fn parse(text: &str) -> Answers {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let folders = v["folders"].as_object();
    (folders.into_iter().flatten())
        .filter_map(|(k, v)| Some((PathBuf::from(k), v.as_bool()?)))
        .collect()
}

fn write(answers: &Answers) -> std::io::Result<()> {
    let folders: serde_json::Map<String, serde_json::Value> = answers
        .iter()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), (*v).into()))
        .collect();
    let text = serde_json::to_string_pretty(&serde_json::json!({ "folders": folders }))
        .unwrap_or_default();
    let path = file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    nex_core::safe_write::write(path, text)
}

/// What the file says when it was changed after `before`: when it was, and the
/// answers.
fn look(before: Option<SystemTime>, now: bool) -> Option<(Option<SystemTime>, Answers)> {
    let modified = std::fs::metadata(file()).and_then(|m| m.modified()).ok();
    if modified == before && !now {
        return None;
    }
    let text = std::fs::read_to_string(file()).unwrap_or_default();
    Some((modified, parse(&text)))
}

impl Store {
    /// `now`: this waits for the disk, as it does the first time. Else another
    /// thread looks: the window asks in every frame.
    fn refresh(&mut self, now: bool) {
        let news = if now || !self.read {
            self.read = true;
            self.look.done();
            look(self.modified, true)
        } else {
            let before = self.modified;
            let ask = || move || look(before, false);
            self.look.again(&file(), RECHECK, ask)
        };
        let Some((modified, answers)) = news else {
            return;
        };
        self.modified = modified;
        if answers != self.answers {
            self.answers = answers;
            self.generation += 1;
        }
    }
}

fn store() -> MutexGuard<'static, Store> {
    let mut s = STORE.lock().unwrap_or_else(|e| e.into_inner());
    s.refresh(false);
    s
}

/// Keeps an answer, or forgets it (`None`).
fn answer(folder: &Path, trusted: Option<bool>) -> std::io::Result<()> {
    let mut s = STORE.lock().unwrap_or_else(|e| e.into_inner());
    // with what other windows wrote meanwhile
    s.refresh(true);
    match trusted {
        Some(t) => s.answers.insert(folder.to_path_buf(), t),
        None => s.answers.remove(folder),
    };
    s.generation += 1;
    let written = write(&s.answers);
    s.modified = std::fs::metadata(file()).and_then(|m| m.modified()).ok();
    written
}

/// The answer that counts for `folder`: its own, else that of the closest
/// folder above.
fn decision(answers: &Answers, folder: &Path) -> Option<bool> {
    folder.ancestors().find_map(|a| answers.get(a).copied())
}

/// `path` without `.` and `..`, by its text.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// `\\?\C:\x` as `C:\x`, and `\\?\UNC\server\share` as `\\server\share`.
fn plain(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix("UNC\\") {
            Some(unc) => PathBuf::from(format!(r"\\{unc}")),
            None => PathBuf::from(rest),
        },
        None => path,
    }
}

/// How `folder` is kept: where it really is, whatever links lead there. One
/// on a server is named with the server.
pub(crate) fn real(folder: &Path) -> PathBuf {
    real_now(folder).unwrap_or_else(|| plain(folder.to_path_buf()))
}

/// The same, as it was last while its drive does not answer. None when it
/// never did.
fn real_now(folder: &Path) -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    static LAST: Mutex<BTreeMap<PathBuf, PathBuf>> = Mutex::new(BTreeMap::new());
    let asked = folder.to_path_buf();
    let now = crate::drives::ask(folder, move || look_up(&asked));
    #[cfg(not(target_arch = "wasm32"))]
    if crate::drives::is_elsewhere(folder) {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        return match now {
            Some(real) => {
                last.insert(folder.to_path_buf(), real.clone());
                Some(real)
            }
            None => last.get(folder).cloned(),
        };
    }
    now
}

fn look_up(folder: &Path) -> PathBuf {
    if let Some((server, path)) = nex_core::ssh::locate(folder) {
        let path = lexical(Path::new(&path));
        return PathBuf::from(server.url(&path.to_string_lossy().replace('\\', "/")));
    }
    let folder = lexical(&std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf()));
    // the part that exists, and the names still to be made
    for up in folder.ancestors() {
        if let Ok(found) = std::fs::canonicalize(up) {
            let rest = folder.strip_prefix(up).unwrap_or(Path::new(""));
            return plain(if rest.as_os_str().is_empty() {
                found
            } else {
                found.join(rest)
            });
        }
    }
    plain(folder)
}

/// Whether what is in `folder` may start programs.
pub fn is_trusted(folder: &Path) -> bool {
    // (the tests' projects are their own)
    if crate::platform::IS_WEB || cfg!(test) {
        return true;
    }
    // what a container runs stays in it, and it only came up with the
    // project's folder trusted (crate::devcontainer)
    if nex_core::ssh::locate(folder).is_some_and(|(s, _)| s.is_container()) {
        return true;
    }
    // (a folder that cannot be looked at now is not trusted)
    real_now(folder).is_some_and(|f| decision(&store().answers, &f) == Some(true))
}

/// Whether `inner` (a Python environment, say) came with the project that
/// `dir` is in, and that project is not trusted.
pub fn held_with(app: &App, dir: &Path, inner: &Path) -> bool {
    if is_trusted(dir) {
        return false;
    }
    let folder = folder_of(app, dir);
    inner.starts_with(&folder)
        || match (real_now(inner), real_now(&folder)) {
            (Some(inner), Some(folder)) => inner.starts_with(folder),
            _ => true,
        }
}

// ----- asking ----------------------------------------------------------------

struct Ask {
    folder: PathBuf,
    what: String,
    /// The user is waiting for it: the question comes even when it was
    /// answered or put off before.
    insist: bool,
}

/// From any thread, for the next frame.
static ASKS: Mutex<Vec<Ask>> = Mutex::new(Vec::new());

fn push(folder: &Path, what: &str, insist: bool) {
    // names from the project's files: short, and on one line
    let mut text: String = what
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(80)
        .collect();
    if text.len() < what.len() {
        text.push('…');
    }
    let mut asks = ASKS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = asks
        .iter_mut()
        .find(|a| a.folder == folder && a.what == text)
    {
        a.insist |= insist;
        return;
    }
    asks.push(Ask {
        folder: folder.to_path_buf(),
        what: text,
        insist,
    });
}

/// `what` was held back in `folder`, which is not trusted: the user is
/// asked about the folder, once.
pub fn held(folder: &Path, what: &str) {
    push(folder, what, false);
}

/// The user asked for `what`, which needs a trusted folder.
pub fn ask(folder: &Path, what: &str) {
    push(folder, what, true);
}

struct Question {
    folder: PathBuf,
    /// How the folder is kept ([`real`]).
    key: PathBuf,
}

#[derive(Default)]
pub struct Trust {
    questions: Vec<Question>,
    /// Put off until NotepadEX starts again.
    later: HashSet<PathBuf>,
    /// What was held back in each folder.
    held: BTreeMap<PathBuf, BTreeSet<String>>,
    manage: bool,
    /// The answers last acted on, once looked at.
    started: bool,
    generation: u64,
    known: Answers,
    /// The status bar's text, and what it was made from.
    status: Option<(StatusOf, bool)>,
}

impl Trust {
    /// A question about a folder is in the corner of the window; the web
    /// app has none.
    pub fn asks(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return !self.questions.is_empty();
        #[cfg(target_arch = "wasm32")]
        false
    }
}

type StatusOf = (Option<PathBuf>, Vec<PathBuf>, u64, usize);

/// The folder a question about `dir` is about.
pub(crate) fn folder_of(app: &App, dir: &Path) -> PathBuf {
    let workspace = (app.panels.folders.iter())
        .filter(|f| dir.starts_with(f))
        .max_by_key(|f| f.components().count());
    match workspace {
        Some(f) => f.clone(),
        None => crate::tasks::find_root(&dir.join("file")).unwrap_or_else(|| dir.to_path_buf()),
    }
}

/// The active document's folder, else the first of the workspace.
pub(crate) fn active_folder(app: &App) -> Option<PathBuf> {
    let tab = app.tabs.get(app.active)?;
    match tab.doc.path.as_deref().and_then(Path::parent) {
        Some(dir) => Some(folder_of(app, dir)),
        None => app.panels.folders.first().cloned(),
    }
}

/// The status bar's "Not trusted", a click on which asks.
pub fn status_text(app: &mut App) -> Option<&'static str> {
    if crate::platform::IS_WEB || app.tabs.is_empty() {
        return None;
    }
    let generation = store().generation;
    let of = (
        app.tabs[app.active.min(app.tabs.len() - 1)]
            .doc
            .path
            .clone(),
        app.panels.folders.clone(),
        generation,
        app.trust.held.len(),
    );
    let show = match &app.trust.status {
        Some((o, show)) if *o == of => *show,
        _ => {
            let folder = active_folder(app);
            let show = folder.as_ref().is_some_and(|f| {
                let key = real(f);
                !is_trusted(f)
                    && (app.trust.held.contains_key(&key)
                        || decision(&store().answers, &key) == Some(false))
            });
            if !folder.is_some_and(|f| crate::drives::is_silent(&f)) {
                app.trust.status = Some((of, show));
            }
            show
        }
    };
    show.then_some("Not trusted")
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "The web app starts no programs");
        return;
    }
    if id == CMD_TRUST {
        match active_folder(app) {
            Some(f) if is_trusted(&f) => {
                app.notify(ctx, format!("{} is trusted already", f.display()))
            }
            Some(folder) => {
                let key = real(&folder);
                app.trust.questions.retain(|q| q.key != key);
                app.trust.questions.insert(0, Question { folder, key });
            }
            None => app.trust.manage = true,
        }
        return;
    }
    app.trust.manage = true;
}

/// Every frame: the questions, the list, and what an answer changes.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if crate::platform::IS_WEB {
        return;
    }
    let asks = std::mem::take(&mut *ASKS.lock().unwrap_or_else(|e| e.into_inner()));
    for a in asks {
        // (answered meanwhile)
        if is_trusted(&a.folder) {
            continue;
        }
        let folder = folder_of(app, &a.folder);
        if crate::drives::is_silent(&folder) {
            // (which folder it is, is known once its drive answers)
            push(&a.folder, &a.what, a.insist);
            continue;
        }
        let key = real(&folder);
        let decided = decision(&store().answers, &key).is_some();
        let t = &mut app.trust;
        t.held.entry(key.clone()).or_default().insert(a.what);
        if !a.insist && (decided || t.later.contains(&key)) {
            continue;
        }
        if !t.questions.iter().any(|q| q.key == key) {
            t.questions.push(Question { folder, key });
        }
    }
    question(app, ctx);
    manage(app, ctx);
    follow(app, ctx);
}

/// Acts on answers given here or in another window: what was held back
/// starts, and what lost its trust stops.
fn follow(app: &mut App, ctx: &egui::Context) {
    let (generation, answers) = {
        let s = store();
        if app.trust.started && s.generation == app.trust.generation {
            return;
        }
        (s.generation, s.answers.clone())
    };
    let trusted = |a: &Answers| -> Vec<PathBuf> {
        a.iter()
            .filter(|(_, t)| **t)
            .map(|(f, _)| f.clone())
            .collect()
    };
    // "not trusted" about a folder that was not is nothing new, but below a
    // trusted one it is
    let refuses = |a: &Answers| -> Vec<PathBuf> {
        a.iter()
            .filter(|(f, t)| !**t && f.parent().and_then(|up| decision(a, up)) == Some(true))
            .map(|(f, _)| f.clone())
            .collect()
    };
    let t = &mut app.trust;
    let changed = trusted(&t.known) != trusted(&answers) || refuses(&t.known) != refuses(&answers);
    t.held.retain(|f, _| decision(&answers, f) != Some(true));
    t.questions
        .retain(|q| decision(&answers, &q.key) != Some(true));
    // the first look, as NotepadEX starts: nothing ran before it
    let first = !std::mem::replace(&mut t.started, true);
    t.generation = generation;
    t.known = answers;
    #[cfg(not(target_arch = "wasm32"))]
    if changed && !first {
        crate::lsp::reload_config(app, ctx);
        app.git.ask_again();
        ctx.request_repaint();
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (changed, first, ctx);
}

fn keep(app: &mut App, ctx: &egui::Context, folder: &Path, trusted: Option<bool>) {
    if let Err(e) = answer(folder, trusted) {
        app.notify(ctx, format!("{}: {e}", file().display()));
    }
}

/// The folder above `key`, when it is one that holds projects: not the
/// home folder, a drive or a server.
fn parent_of(key: &Path) -> Option<PathBuf> {
    let up = key.parent()?;
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let at_home = home.is_some_and(|h| real(Path::new(&h)).starts_with(up));
    let server = key.to_string_lossy().starts_with("sftp:");
    (up.parent().is_some() && !at_home && !server).then(|| up.to_path_buf())
}

fn question(app: &mut App, ctx: &egui::Context) {
    let Some(q) = app.trust.questions.first() else {
        return;
    };
    let (folder, key) = (q.folder.clone(), q.key.clone());
    let what = app.trust.held.get(&key).cloned().unwrap_or_default();
    let parent = parent_of(&key);
    let id = egui::Id::unique("trust_question");
    let mut open = !crate::os_window::escaped(ctx, id);
    let mut answer = None;
    crate::tab_order::by_itself(ctx, id);
    egui::Window::new("Do you trust this folder?")
        .id(id)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        // where it takes no click or key meant for the text
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 440.0));
            ui.add(egui::Label::new(egui::RichText::new(key.display().to_string()).strong()).wrap());
            ui.add_space(6.0);
            ui.label("Its own files can start programs on this computer. Trust it only if you know where it comes from. Until then you can read and edit everything in it, and its tasks, tests, terminals and notebooks run without access to your other files and the internet, where this computer can do that.");
            if !what.is_empty() {
                ui.add_space(6.0);
                ui.label("Waiting for your answer:");
                for w in what.iter().take(6) {
                    ui.add(egui::Label::new(format!("•  {w}")).wrap());
                }
                if what.len() > 6 {
                    ui.label(crate::said!("•  and {} more", what.len() - 6));
                }
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Trust Folder").clicked() {
                    answer = Some((key.clone(), true));
                }
                if ui.button("Don't Trust").clicked() {
                    answer = Some((key.clone(), false));
                }
                if let Some(up) = &parent {
                    let name = up.file_name().unwrap_or(up.as_os_str()).to_string_lossy();
                    let button = ui.button(format!("Trust Everything in \"{name}\""));
                    if button.on_hover_text(up.display().to_string()).clicked() {
                        answer = Some((up.clone(), true));
                    }
                }
            });
        });
    match answer {
        Some((at, trusted)) => {
            app.trust.questions.retain(|q| q.key != key);
            // an older "no" to the folder itself would win over the parent
            if at != key && decision(&store().answers, &key) == Some(false) {
                keep(app, ctx, &key, None);
            }
            keep(app, ctx, &at, Some(trusted));
            let text = if trusted {
                format!("{} is trusted now", at.display())
            } else {
                format!(
                    "{} is not trusted. File > Trusted Folders changes that",
                    folder.display()
                )
            };
            app.notify(ctx, text);
        }
        None if !open => {
            app.trust.questions.retain(|q| q.key != key);
            app.trust.later.insert(key);
        }
        None => {}
    }
}

fn manage(app: &mut App, ctx: &egui::Context) {
    if !app.trust.manage {
        return;
    }
    let answers = store().answers.clone();
    let mut open = true;
    let mut change = None;
    let mut add = false;
    crate::os_window::simple(
        ctx,
        "trusted-folders",
        "Trusted Folders",
        560.0,
        &mut open,
        |ui| {
            ui.label("In a trusted folder, the project's formatters, language servers, git hooks and settings may start programs. An answer counts for the folders inside too, until one has its own.");
            ui.add_space(8.0);
            if answers.is_empty() {
                ui.weak("No folder is trusted yet. NotepadEX asks when one needs it.");
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (folder, trusted) in &answers {
                        ui.horizontal(|ui| {
                            let mut on = *trusted;
                            let name = folder.display().to_string();
                            if ui.button("Remove").on_hover_text("Ask again").clicked() {
                                change = Some((folder.clone(), None));
                            }
                            let label = if on { "Trusted" } else { "Not trusted" };
                            let tick = ui.checkbox(&mut on, label);
                            crate::a11y::rename(&tick, &format!("{label}: {name}"));
                            if tick.changed() {
                                change = Some((folder.clone(), Some(on)));
                            }
                            ui.add(egui::Label::new(&name).truncate())
                                .on_hover_text(&name);
                        });
                    }
                });
            ui.add_space(8.0);
            add = ui.button("Trust a Folder...").clicked();
        },
    );
    app.trust.manage = open;
    if let Some((folder, trusted)) = change {
        keep(app, ctx, &folder, trusted);
    }
    if add {
        crate::platform::pick_folder_then(app, ctx, |app, ctx, dir| {
            keep(app, ctx, &real(&dir), Some(true));
        });
    }
}

// ----- git ---------------------------------------------------------------------

/// Given to git in a folder that is not trusted: no hooks, no program that
/// watches files, and no repository hidden inside another as a plain folder.
const SAFE: [&str; 6] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "safe.bareRepository=explicit",
];

/// Whether `git args` only reads.
fn reads(command: &str, rest: &[&str]) -> bool {
    let first = rest.first().copied().unwrap_or("");
    match command {
        "blame" | "cat-file" | "check-ignore" | "diff" | "for-each-ref" | "log" | "ls-files"
        | "ls-tree" | "merge-base" | "rev-list" | "rev-parse" | "show" | "show-ref" | "status" => {
            true
        }
        "branch" => first == "-r",
        "config" => rest.len() == 1,
        "remote" => rest.is_empty() || first == "get-url",
        "stash" => matches!(first, "list" | "show"),
        "symbolic-ref" => rest == ["--short", "HEAD"],
        "worktree" => first == "list",
        _ => false,
    }
}

/// Whether a setting of a repository, by its name, starts no program while
/// git reads. Those not known here count as risky: git has many that name
/// one (`filter.*.clean`, `diff.*.textconv`...) and gets new ones.
fn harmless(key: &str) -> bool {
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let (sub, name) = match rest.rsplit_once('.') {
        Some((sub, name)) => (Some(sub), name),
        None => (None, rest),
    };
    match (section, sub) {
        ("core", None) => matches!(
            name,
            "abbrev"
                | "autocrlf"
                | "bare"
                | "bigfilethreshold"
                | "checkstat"
                | "commitgraph"
                | "compression"
                | "eol"
                | "filemode"
                // SAFE turns these two off
                | "fsmonitor"
                | "hookspath"
                | "hidedotfiles"
                | "ignorecase"
                | "logallrefupdates"
                | "longpaths"
                | "multipackindex"
                | "precomposeunicode"
                | "preloadindex"
                | "protecthfs"
                | "protectntfs"
                | "quotepath"
                | "repositoryformatversion"
                | "safecrlf"
                | "sharedrepository"
                | "sparsecheckout"
                | "sparsecheckoutcone"
                | "splitindex"
                | "symlinks"
                | "trustctime"
                | "untrackedcache"
                | "whitespace"
        ),
        ("extensions", None) => matches!(
            name,
            "compatobjectformat" | "noop" | "objectformat" | "refstorage" | "worktreeconfig"
        ),
        ("remote", Some(_)) => matches!(
            name,
            "fetch"
                | "gh-resolved"
                | "mirror"
                | "prune"
                | "prunetags"
                | "push"
                | "pushurl"
                | "skipdefaultupdate"
                | "skipfetchall"
                | "tagopt"
                | "url"
        ),
        ("submodule", None) => matches!(name, "active" | "recurse"),
        ("submodule", Some(_)) => {
            matches!(name, "active" | "branch" | "fetchrecursesubmodules" | "url")
        }
        ("diff", None) => matches!(
            name,
            "algorithm"
                | "colormoved"
                | "context"
                | "interhunkcontext"
                | "mnemonicprefix"
                | "noprefix"
                | "renamelimit"
                | "renames"
        ),
        ("merge", None) => matches!(
            name,
            "autostash" | "conflictstyle" | "ff" | "renamelimit" | "renames"
        ),
        ("lfs", None) => name == "repositoryformatversion",
        ("lfs", Some(_)) => matches!(name, "access" | "locksverify"),
        ("branch", _) => true,
        (
            "author" | "color" | "commit" | "committer" | "fetch" | "gui" | "i18n" | "index"
            | "init" | "pull" | "push" | "rebase" | "rerere" | "status" | "user",
            None,
        ) => true,
        _ => false,
    }
}

/// The first risky setting that `git config --list --show-scope -z` says
/// the repository itself has.
fn risky(list: &str) -> Option<&str> {
    let mut fields = list.split('\0');
    while let (Some(scope), Some(entry)) = (fields.next(), fields.next()) {
        let key = entry.split('\n').next().unwrap_or(entry);
        if !matches!(scope, "system" | "global" | "command") && !harmless(key) {
            return Some(key);
        }
    }
    None
}

/// The arguments to run `git args` in `dir` with: as they are in a trusted
/// folder, else made safe, or why git does not run. `run` runs git there.
pub fn git_args(
    dir: &Path,
    args: &[&str],
    run: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let own = |a: &[&str]| a.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    // the user's own settings, wherever git runs
    if args.starts_with(&["config", "--global"]) {
        return Ok(own(args));
    }
    // the settings are those of the repository, which may start above `dir`
    let top = dir.ancestors().find(|d| d.join(".git").exists());
    let Some(folder) = [Some(dir), top]
        .into_iter()
        .flatten()
        .find(|d| !is_trusted(d))
    else {
        return Ok(own(args));
    };
    guarded(args, run).map_err(|e| match e {
        Refused::Writes(command) => {
            ask(
                folder,
                &format!("git {command}, which can run the repository's hooks and filters"),
            );
            format!(
                "{} is not trusted, so git only reads there. Trust it first, then try again.",
                folder.display()
            )
        }
        Refused::Setting(key) => {
            held(folder, &format!("git, as the repository sets {key}"));
            format!(
                "{} is not trusted, and its git settings may start programs ({key}).",
                folder.display()
            )
        }
        Refused::Unknown(e) => e,
    })
}

#[derive(Debug, PartialEq)]
enum Refused {
    Writes(String),
    Setting(String),
    /// The settings could not be read.
    Unknown(String),
}

/// Whether `git args` changes nothing.
#[cfg(not(target_arch = "wasm32"))]
pub fn only_reads(args: &[&str]) -> bool {
    let mut args = args;
    while let ["-c", _, rest @ ..] = args {
        args = rest;
    }
    args.split_first()
        .is_some_and(|(command, rest)| reads(command, rest))
}

fn guarded(
    args: &[&str],
    run: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<Vec<String>, Refused> {
    let mut at = 0;
    while args.get(at) == Some(&"-c") {
        at += 2;
    }
    let command = args.get(at).copied().unwrap_or("");
    let rest = args.get(at + 1..).unwrap_or(&[]);
    // a new repository has no settings yet, and no hooks run
    let new = matches!(command, "init" | "clone");
    if !new && !reads(command, rest) {
        return Err(Refused::Writes(command.to_string()));
    }
    // (which repository a folder is in takes no program to say)
    if !new && command != "rev-parse" {
        let mut list = SAFE.to_vec();
        list.extend(["config", "--list", "--show-scope", "-z"]);
        let list = run(&list).map_err(Refused::Unknown)?;
        if let Some(key) = risky(&list) {
            return Err(Refused::Setting(key.to_string()));
        }
    }
    let mut out: Vec<&str> = SAFE.to_vec();
    out.extend(&args[..args.len().min(at + 1)]);
    if matches!(command, "status" | "diff") {
        // git would run in each submodule, with the settings of that one
        out.push("--ignore-submodules=all");
    }
    out.extend(rest);
    Ok(out.into_iter().map(str::to_string).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closest_answer_counts() {
        let a = parse(r#"{ "folders": { "/w": true, "/w/bad": false, "/w/bad/ok": true } }"#);
        let of = |p: &str| decision(&a, Path::new(p));
        assert_eq!(of("/w/app/src"), Some(true));
        assert_eq!(of("/w/bad/src"), Some(false));
        assert_eq!(of("/w/bad/ok"), Some(true));
        assert_eq!(of("/work"), None);
        assert!(parse("not json").is_empty());
        assert_eq!(lexical(Path::new("/w/./a/../../etc")), Path::new("/etc"));
    }

    #[test]
    fn settings_that_start_programs() {
        for key in [
            "filter.x.clean",
            "filter.x.process",
            "diff.external",
            "diff.x.textconv",
            "diff.x.command",
            "merge.x.driver",
            "core.sshcommand",
            "core.pager",
            "core.worktree",
            "include.path",
            "includeif.gitdir:/.path",
            "credential.helper",
            "gpg.program",
            "remote.origin.uploadpack",
            "remote.origin.promisor",
            "extensions.partialclone",
            "submodule.x.update",
            "hook.x.command",
            "alias.status",
        ] {
            assert!(!harmless(key), "{key}");
        }
        for key in [
            "core.repositoryformatversion",
            "core.autocrlf",
            "remote.origin.url",
            "branch.main.merge",
            "branch.v1.2.remote",
            "user.email",
            "submodule.libs/a.b.url",
        ] {
            assert!(harmless(key), "{key}");
        }
        let list = "global\0filter.lfs.clean\ngit-lfs clean\0local\0core.bare\nfalse\0";
        assert_eq!(risky(list), None);
        let list = format!("{list}worktree\0filter.x.clean\ncalc.exe\0");
        assert_eq!(risky(&list), Some("filter.x.clean"));
    }

    #[test]
    fn git_in_a_folder_not_trusted() {
        let none = |_: &[&str]| Ok(String::new());
        let args = guarded(&["-c", "a.b=c", "diff", "--cached", "--", "x"], none).unwrap();
        let line = args.join(" ");
        assert!(line.starts_with("-c core.fsmonitor=false -c core.hooksPath=/dev/null"));
        assert!(line.ends_with("-c a.b=c diff --ignore-submodules=all --cached -- x"));
        for write in [
            &["commit", "-m", "x"][..],
            &["stash", "pop"],
            &["config", "core.pager", "x"],
            &["fetch"],
            &["branch", "-D", "x"],
        ] {
            assert!(matches!(guarded(write, none), Err(Refused::Writes(_))));
        }
        let evil = |_: &[&str]| Ok("local\0filter.x.clean\nx\0".to_string());
        let refused = Refused::Setting("filter.x.clean".into());
        assert_eq!(guarded(&["status"], evil), Err(refused));
        assert!(guarded(&["rev-parse", "--show-toplevel"], evil).is_ok());
    }
}
