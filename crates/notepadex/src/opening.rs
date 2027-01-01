//! Opening files without the window waiting for them.
//!
//! A file on a slow network drive can take seconds to read, and one on a
//! server that is gone minutes to fail. So everything that opening a file
//! asks of the disk (its real name, its size, its `.editorconfig`, its
//! bytes) is asked by another thread, which decodes the text as well. The
//! window waits [`PATIENCE`] for that: a file on a disk opens within the
//! frame, as if there was no other thread. Otherwise the window goes on, says
//! what it waits for ([`show`]), and [`frame`] opens the file once it is
//! there.
//!
//! A file that comes late does not get in the way: when the user went to
//! another document or typed meanwhile, it opens behind that. Files opened
//! together get their tabs in the order they were asked for, whichever comes
//! first.
//!
//! The web app reads its files in its own way (`platform/web_fs.rs`): there
//! this only opens what is at hand already.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use nex_core::editorconfig::EditorConfig;
use nex_core::Document;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use web_time::Instant;

/// How long the window waits before it goes on without the file.
pub const PATIENCE: Duration = Duration::from_millis(100);
/// The same for the documents of the last session: the outline of the window
/// (crate::boot) stands still meanwhile.
pub const SESSION_PATIENCE: Duration = Duration::from_millis(300);
/// The time in one frame for files that have arrived.
const SHARE: Duration = Duration::from_millis(10);
/// Files being read are listed after this.
const SHOWN_AFTER: Duration = Duration::from_millis(500);
/// Threads that read the files opened together...
const THREADS: usize = 8;
/// ...and as many more, up to this, when those are all stuck this long.
const MOST_THREADS: usize = 64;
const STUCK: Duration = Duration::from_secs(1);
/// 2 GB: such a file asks first.
const TOO_BIG: u64 = 2 * 1024 * 1024 * 1024;

/// Done with the file's document in front.
pub type Then = Box<dyn FnOnce(&mut App)>;
/// Done once every file of a group was opened or failed, with their tabs.
type Done = Box<dyn FnOnce(&mut App, Vec<u64>)>;
/// Does something else than opening with what was read.
type Take = Box<dyn FnOnce(&mut App, Read)>;

// ----- reading ---------------------------------------------------------------

/// What the file is read for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    /// To open it, whatever kind of file it is.
    Open,
    /// To bring back a document of a session, under the name it had.
    Session,
    /// To load the open document again.
    Reload,
}

/// A file to read, with what the other thread has to know of the settings.
pub struct Asked {
    path: PathBuf,
    why: Why,
    /// Files wanted in the editor or on demand whatever their size
    /// (crate::huge_view).
    in_editor: HashSet<PathBuf>,
    on_demand: HashSet<PathBuf>,
    /// 2 GB and more is fine.
    big_ok: bool,
    special: Option<crate::prefs::Special>,
    /// The hex editor shows this kind of file, even a database.
    hex: bool,
    /// The EditorConfig settings, when they are known already.
    config: Option<EditorConfig>,
}

/// A file as it was read.
pub struct Read {
    /// Its real name.
    pub path: PathBuf,
    /// Its time and size just before.
    pub stamp: Option<(SystemTime, u64)>,
    /// Its EditorConfig settings, if they were looked for.
    config: Option<EditorConfig>,
    /// The text of a session file.
    session: Option<String>,
    pub what: What,
}

impl Read {
    /// Its EditorConfig settings need not be looked for again.
    pub fn learn(&mut self, app: &App) {
        if let Some(config) = self.config.take() {
            app.editorconfig.learn(&self.path, config);
        }
    }
}

pub enum What {
    Text(std::io::Result<Document>),
    /// A Jupyter notebook, as its cells, or an Excel workbook, as a table.
    Notebook(std::io::Result<Document>),
    /// 2 GB or more: asks first.
    TooBig,
    Workspace,
    /// Password-protected: its bytes.
    Locked(Vec<u8>),
    /// A SQLite database.
    Database,
}

pub fn asked(app: &App, path: &Path, why: Why) -> Asked {
    let (in_editor, on_demand) = app.huge.wanted();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let open = why == Why::Open;
    Asked {
        path: path.to_path_buf(),
        why,
        in_editor,
        on_demand,
        big_ok: !open || crate::prefs::big_files_open(app),
        special: open
            .then(|| crate::prefs::special_file(app, path))
            .flatten(),
        hex: app.hex.options.autostarts(&name),
        config: app.editorconfig.known(path),
    }
}

/// Reads the file: all that opening it asks of the disk.
pub fn read(a: &Asked) -> Read {
    #[cfg(test)]
    tests::be_slow(&a.path);
    let path = match a.why {
        Why::Open => {
            let real = nex_core::fs::canonicalize(&a.path).unwrap_or_else(|_| a.path.clone());
            // a file inside WSL: \\wsl.localhost\..., not \\?\UNC\wsl.localhost\...
            nex_core::wsl::normalize(&real)
        }
        _ => a.path.clone(),
    };
    let meta = nex_core::fs::metadata(&path).ok();
    let stamp = meta.and_then(|m| Some((m.modified?, m.len)));
    let size = meta.map_or(0, |m| m.len);
    let outside = !crate::platform::IS_WEB
        && !a.in_editor.contains(&path)
        && meta.is_some_and(|m| !m.dir)
        && (size >= crate::huge_view::THRESHOLD || a.on_demand.contains(&path));
    let mut read = Read {
        path,
        stamp,
        config: None,
        session: None,
        what: What::Workspace,
    };
    let path = &read.path;
    if a.why == Why::Open {
        if !outside && !a.big_ok && size >= TOO_BIG {
            read.what = What::TooBig;
            return read;
        }
        match a.special {
            Some(crate::prefs::Special::Workspace) => return read,
            Some(crate::prefs::Special::Session) => {
                read.session = nex_core::fs::read_to_string(path).ok();
            }
            None => {}
        }
    }
    if a.why == Why::Open || (a.why == Why::Session && !crate::platform::IS_WEB) {
        if let Some(bytes) = crate::encryption::locked_bytes(path) {
            read.what = What::Locked(bytes);
            return read;
        }
    }
    if a.why == Why::Open && !a.hex && crate::database::is_database(path) {
        read.what = What::Database;
        return read;
    }
    let config = match &a.config {
        Some(c) => c.clone(),
        None if crate::platform::IS_WEB && !nex_core::fs::covers(path) => EditorConfig::default(),
        None => EditorConfig::for_path(path),
    };
    let notebook = |huge| match huge {
        // (a huge one opens as a notebook too, but not from a session)
        true if a.why != Why::Open => None,
        _ => crate::repl::load_notebook(path),
    };
    read.what = if let Some(doc) = notebook(outside) {
        What::Notebook(doc)
    } else if let Some(doc) = crate::csv_view::excel::load(path) {
        What::Notebook(doc)
    } else if outside {
        What::Text(std::fs::File::open(path).map(|_| Document::outside(path)))
    } else if a.why == Why::Session {
        // (its encoding is in the file or was chosen by the user)
        What::Text(Document::load(path))
    } else {
        What::Text(crate::editorconfig::load(&config, path))
    };
    read.config = Some(config);
    read
}

/// The files of a group that no thread has taken yet.
type Queue = Arc<Mutex<VecDeque<(usize, Asked)>>>;

fn work(queue: &Queue, send: &Sender<(usize, Read)>, ctx: &Option<egui::Context>) {
    loop {
        let next = queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
        let Some((n, asked)) = next else {
            return;
        };
        // a file that breaks its reader is not the end of the others
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&asked)));
        let read = read.unwrap_or_else(|_| Read {
            path: asked.path.clone(),
            stamp: None,
            config: None,
            session: None,
            what: What::Text(Err(std::io::Error::other("the file could not be read"))),
        });
        if send.send((n, read)).is_err() {
            return;
        }
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
}

/// Starts `count` threads on the queue; without any, it is done here.
fn start(queue: &Queue, send: &Sender<(usize, Read)>, ctx: &Option<egui::Context>, count: usize) {
    let mut any = false;
    for _ in 0..count {
        let (queue, send, ctx) = (queue.clone(), send.clone(), ctx.clone());
        let thread = std::thread::Builder::new().name("open files".into());
        any |= thread.spawn(move || work(&queue, &send, &ctx)).is_ok();
    }
    if !any {
        work(queue, send, ctx);
    }
}

// ----- the files on their way --------------------------------------------------

/// What is done with a file that was read.
enum Job {
    Open(Vec<Then>),
    Take(Take),
}

struct File {
    /// As it was asked for.
    path: PathBuf,
    /// None once it was opened, failed or was cancelled.
    job: Option<Job>,
    /// Opens behind the document in front, whatever that is.
    behind: bool,
    /// The later a file was asked for, the higher: a file does not come in
    /// front of one that was asked for after it.
    turn: u64,
}

/// Files opened together.
struct Group {
    files: Vec<File>,
    queue: Queue,
    /// Kept to start more threads with; the receiver never sees the end.
    send: Sender<(usize, Read)>,
    read: Receiver<(usize, Read)>,
    threads: usize,
    began: Instant,
    /// When the last file came, or more threads were started.
    moved: Instant,
    /// The tabs of the files: which one of them, and its id.
    tabs: Vec<(usize, u64)>,
    done: Option<Done>,
}

/// Work on another thread that is no reading of a file to open.
type Aside = Box<dyn FnMut(&mut App) -> bool>;

/// The files being read.
#[derive(Default)]
pub struct Opening {
    ctx: Option<egui::Context>,
    groups: Vec<Group>,
    asides: Vec<Aside>,
    turn: u64,
    /// The turn of the file that came in front last.
    fronted: u64,
    /// The document in front, and its revision, when a file was last asked
    /// for or came in front: while that is so, the user waits for the file.
    here: Option<(u64, u64)>,
}

impl Opening {
    /// `ctx` draws a frame when a file is there.
    pub fn set_wake(&mut self, ctx: &egui::Context) {
        self.ctx = Some(ctx.clone());
    }

    pub fn wake(&self) -> Option<egui::Context> {
        self.ctx.clone()
    }

    fn turn(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }

    /// The names of the files on their way.
    pub fn waiting(&self) -> Vec<PathBuf> {
        let files = self.groups.iter().flat_map(|g| &g.files);
        files
            .filter(|f| f.job.is_some())
            .map(|f| f.path.clone())
            .collect()
    }

    pub fn patience(&self, patience: Duration) -> Duration {
        // the tests have their files at once, however busy the computer is
        #[cfg(test)]
        return match tests::is_slow() {
            true => patience,
            false => Duration::from_secs(20).max(patience),
        };
        #[cfg(not(test))]
        patience
    }
}

/// The document in front and its revision.
fn place(app: &App) -> Option<(u64, u64)> {
    let t = app.tabs.get(app.active)?;
    Some((t.id, t.doc.revision()))
}

fn group(
    app: &App,
    files: Vec<File>,
    queue: VecDeque<(usize, Asked)>,
    done: Option<Done>,
) -> Group {
    let (send, read) = channel();
    let threads = queue.len().min(THREADS);
    let queue = Arc::new(Mutex::new(queue));
    if threads > 0 {
        start(&queue, &send, &app.opening.ctx, threads);
    }
    Group {
        files,
        queue,
        send,
        read,
        threads,
        began: Instant::now(),
        moved: Instant::now(),
        tabs: Vec::new(),
        done,
    }
}

impl Group {
    fn waits(&self) -> bool {
        self.files.iter().any(|f| f.job.is_some())
    }

    /// Opens the files as they come, until `until`; then whether all are
    /// opened.
    fn wait(&mut self, app: &mut App, until: Instant) -> bool {
        while self.waits() {
            let left = until.saturating_duration_since(Instant::now());
            match self.read.recv_timeout(left) {
                Ok((n, read)) => self.arrived(app, n, read),
                Err(_) => return false,
            }
        }
        self.finish(app);
        true
    }

    fn arrived(&mut self, app: &mut App, n: usize, read: Read) {
        self.moved = Instant::now();
        // (none: it was cancelled)
        let Some(job) = self.files[n].job.take() else {
            return;
        };
        let then = match job {
            Job::Take(take) => return take(app, read),
            Job::Open(then) => then,
        };
        let turn = self.files[n].turn;
        let waited_for = app.opening.here == place(app);
        // of files opened together, the last one ends up in front
        let last = self.files.iter().all(|f| f.turn <= turn);
        let front = waited_for && last && !self.files[n].behind && turn > app.opening.fronted;
        let back = place(app).map(|(id, _)| id);
        let name = read
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        if let Some(id) = open_read(app, read) {
            self.keep_order(app, n, id);
            for f in then {
                f(app);
            }
            if front {
                app.opening.fronted = turn;
            } else if let Some(back) = back {
                go_back(app, back);
                if !waited_for {
                    if let (Some(ctx), Some(name)) = (app.opening.ctx.clone(), name) {
                        app.notify(&ctx, crate::said!("Opened \"{name}\""));
                    }
                }
            }
        }
        if waited_for {
            app.opening.here = place(app);
        }
    }

    /// Puts tab `id`, of file `n`, before those of the files after it.
    fn keep_order(&mut self, app: &mut App, n: usize, id: u64) {
        let at = |id: u64| app.tabs.iter().position(|t| t.id == id);
        if self.tabs.iter().any(|(_, t)| *t == id) {
            return;
        }
        let later = self.tabs.iter().filter(|(m, _)| *m > n);
        let first = later.filter_map(|(_, t)| at(*t)).min();
        if let (Some(from), Some(to)) = (at(id), first) {
            if from > to && app.tabs[from].pinned == app.tabs[to].pinned {
                app.move_tab(from, to);
            }
        }
        self.tabs.push((n, id));
    }

    /// All files are there.
    fn finish(&mut self, app: &mut App) {
        self.tabs.sort_unstable();
        // the last one could not be opened: the one before it comes in front
        let shown = self.tabs.iter().rev().find(|(n, _)| !self.files[*n].behind);
        if let Some(&(n, id)) = shown {
            let turn = self.files[n].turn;
            if turn > app.opening.fronted && app.opening.here == place(app) {
                if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                    app.activate(i);
                    app.opening.fronted = turn;
                    app.opening.here = place(app);
                }
            }
        }
        if let Some(done) = self.done.take() {
            let tabs = self.tabs.iter().map(|(_, id)| *id).collect();
            done(app, tabs);
        }
    }
}

/// Goes back to the document the user is at, as it was.
pub fn go_back(app: &mut App, id: u64) {
    // the new tab belongs to the view in use, before that is left
    crate::views::normalize(app);
    let Some(i) = app.tabs.iter().position(|t| t.id == id) else {
        return;
    };
    if i == app.active {
        return;
    }
    let view = &app.tabs[i].view;
    let (focus, reveal) = (view.focus, view.reveal_caret);
    app.activate(i);
    let view = &mut app.tabs[i].view;
    (view.focus, view.reveal_caret) = (focus, reveal);
}

/// Opens a file that was read: its tab, unless it opens as something else
/// than a document or cannot be opened.
fn open_read(app: &mut App, mut read: Read) -> Option<u64> {
    let charset = read.config.as_ref().and_then(|c| c.charset);
    read.learn(app);
    let path = read.path;
    let is_open = |t: &crate::app::Tab| t.doc.path.as_ref() == Some(&path);
    if let Some(i) = app.tabs.iter().position(is_open) {
        app.activate(i);
        return Some(app.tabs[i].id);
    }
    if let Some(xml) = read.session {
        // Preferences > MISC. > Session file ext.
        if crate::file_ops::open_session(app, &xml) > 0 {
            return None;
        }
    }
    let result = match read.what {
        What::TooBig => {
            app.prefs_state.huge = Some(path);
            return None;
        }
        What::Workspace => {
            crate::tool_panels::open_workspace(app, &path);
            return None;
        }
        // a password-protected file asks for its password first
        What::Locked(bytes) => {
            #[cfg(not(target_arch = "wasm32"))]
            if crate::backup::is_backup(&path) {
                crate::backup::open(app, path);
                return None;
            }
            crate::encryption::queue(app, path, bytes);
            return None;
        }
        What::Database => {
            crate::database::open_file(app, &path);
            return None;
        }
        What::Notebook(result) => result.map(|doc| (doc, true)),
        What::Text(result) => result.map(|doc| (doc, false)),
    };
    match result {
        Ok((doc, true)) => {
            app.push_opened(doc);
            crate::csv_view::excel::opened(app);
        }
        Ok((mut doc, false)) => {
            // EditorConfig's charset wins over Preferences > New Document
            if charset.is_none() {
                crate::file_prefs::opened_encoding(app, &mut doc);
            }
            crate::file_prefs::opened(app, &path);
            app.push_opened(doc);
            let index = app.active;
            crate::cmdline::opened(app, index);
        }
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound && crate::file_prefs::gone(app, &path) =>
        {
            return None;
        }
        Err(e) => {
            use crate::apart::office::{ask_without, Again};
            if crate::csv_view::excel::is_excel(&path)
                && ask_without(app, &e.to_string(), Again::Open(path.clone()))
            {
                return None;
            }
            app.dialogs.message(
                "Open file failed",
                format!("Cannot open file \"{}\".\n{e}", path.display()),
            );
            return None;
        }
    }
    let id = app.tabs[app.active].id;
    if let (Some(stamp), false) = (read.stamp, crate::platform::IS_WEB) {
        // what was changed since then is noticed (crate::file_watch)
        app.watch.known_as(id, path, stamp);
    } else if crate::platform::IS_WEB && nex_core::fs::covers(&path) {
        app.watch.synced(id, path);
    }
    Some(id)
}

// ----- asking for files ----------------------------------------------------------

/// Opens `path` and does `then` with its document in front.
pub fn open(app: &mut App, path: &Path, then: Option<Then>) {
    ask(app, vec![(path.to_path_buf(), then)], false, PATIENCE, None);
}

/// The same, with the document that is in front now staying there.
pub fn open_behind(app: &mut App, path: &Path, then: Then) {
    let files = vec![(path.to_path_buf(), Some(then))];
    ask(app, files, true, PATIENCE, None);
}

/// Opens `path`, however long that takes: for a plugin or an agent that is
/// told about the document at once.
pub fn open_now(app: &mut App, path: &Path) {
    let files = vec![(path.to_path_buf(), None)];
    ask(app, files, false, Duration::from_secs(3600), None);
}

/// Opens `files` together.
pub fn open_all(app: &mut App, files: Vec<PathBuf>) {
    let files = files.into_iter().map(|f| (f, None)).collect();
    ask(app, files, false, PATIENCE, None);
}

/// The same, each with what is done with its document in front, and `done`
/// with the tabs of all at the end.
pub fn open_each(
    app: &mut App,
    files: Vec<(PathBuf, Option<Then>)>,
    done: impl FnOnce(&mut App, Vec<u64>) + 'static,
) {
    ask(app, files, false, PATIENCE, Some(Box::new(done)));
}

/// The web app: each once its browser has read it.
#[cfg(target_arch = "wasm32")]
fn ask(
    app: &mut App,
    list: Vec<(PathBuf, Option<Then>)>,
    _behind: bool,
    _patience: Duration,
    done: Option<Done>,
) {
    for (path, then) in list {
        match then {
            Some(then) => app.open_path_then(&path, then),
            None => app.open_path(&path),
        }
    }
    if let Some(done) = done {
        done(app, Vec::new());
    }
}

/// Opens `path`, which is at hand.
#[cfg(target_arch = "wasm32")]
pub fn open_here(app: &mut App, path: &Path) {
    let read = read(&asked(app, path, Why::Open));
    app.prefs_state.huge_ok = None;
    open_read(app, read);
}

#[cfg(not(target_arch = "wasm32"))]
fn ask(
    app: &mut App,
    list: Vec<(PathBuf, Option<Then>)>,
    behind: bool,
    patience: Duration,
    done: Option<Done>,
) {
    let mut files: Vec<File> = Vec::new();
    let mut queue = VecDeque::new();
    let mut tabs = Vec::new();
    app.opening.here = place(app);
    for (path, then) in list {
        // sftp://... and copies of remote files that are gone
        if crate::sftp::intercept_open(app, &path) {
            if let (Some(then), Some(waiting)) = (then, app.sftp.opening.get_mut(&path)) {
                waiting.push(then);
            }
            continue;
        }
        let turn = app.opening.turn();
        let n = files.len();
        let file = |job| File {
            path: path.clone(),
            job,
            behind,
            turn,
        };
        let is_open = |t: &crate::app::Tab| t.doc.path.as_ref() == Some(&path);
        if let Some(i) = app.tabs.iter().position(is_open) {
            let back = app.tabs.get(app.active).map(|t| t.id);
            app.activate(i);
            tabs.push((n, app.tabs[i].id));
            files.push(file(None));
            if let Some(then) = then {
                then(app);
            }
            match back.filter(|_| behind) {
                Some(back) => go_back(app, back),
                None => app.opening.fronted = turn,
            }
            app.opening.here = place(app);
            continue;
        }
        // on its way already: now it is the one waited for
        let known = app.opening.groups.iter_mut().flat_map(|g| &mut g.files);
        let known = known
            .filter(|f| f.path == path)
            .find_map(|f| match &mut f.job {
                Some(Job::Open(thens)) => Some((thens, &mut f.turn, &mut f.behind)),
                _ => None,
            });
        if let Some((thens, its_turn, its_behind)) = known {
            thens.extend(then);
            *its_turn = turn;
            *its_behind &= behind;
            continue;
        }
        queue.push_back((n, asked(app, &path, Why::Open)));
        files.push(file(Some(Job::Open(then.into_iter().collect()))));
    }
    // (the answer to the question is for one time)
    app.prefs_state.huge_ok = None;
    let mut group = group(app, files, queue, done);
    group.tabs = tabs;
    let until = Instant::now() + app.opening.patience(patience);
    if !group.wait(app, until) {
        app.opening.groups.push(group);
    }
}

/// The documents of a session: those read within the patience, by name, and
/// the rest, for [`later`].
pub struct Session {
    pub read: HashMap<PathBuf, Read>,
    group: Option<Group>,
}

impl Session {
    pub fn is_late(&self, path: &Path) -> bool {
        let files = self.group.iter().flat_map(|g| &g.files);
        files.into_iter().any(|f| f.path == path)
    }
}

pub fn session(app: &App, mut names: Vec<PathBuf>) -> Session {
    let mut seen = HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    let mut read = HashMap::new();
    if crate::platform::IS_WEB {
        for n in names {
            let it = self::read(&asked(app, &n, Why::Session));
            read.insert(n, it);
        }
        return Session { read, group: None };
    }
    let queue = names.iter().enumerate();
    let queue = queue.map(|(n, f)| (n, asked(app, f, Why::Session)));
    let group = group(app, Vec::new(), queue.collect(), None);
    let until = Instant::now() + app.opening.patience(SESSION_PATIENCE);
    let mut left: HashSet<usize> = (0..names.len()).collect();
    while !left.is_empty() {
        let wait = until.saturating_duration_since(Instant::now());
        let Ok((n, it)) = group.read.recv_timeout(wait) else {
            break;
        };
        left.remove(&n);
        read.insert(names[n].clone(), it);
    }
    // the numbers of the files stay as the threads know them
    let files = names.into_iter().map(|path| File {
        path,
        job: None,
        behind: false,
        turn: 0,
    });
    let mut files: Vec<File> = files.collect();
    for (n, f) in files.iter_mut().enumerate() {
        if !left.contains(&n) {
            f.path = PathBuf::new();
        }
    }
    let group = (!left.is_empty()).then_some(Group { files, ..group });
    Session { read, group }
}

/// Does `take` with the files of the session that were not there in time,
/// as they come.
pub fn later(app: &mut App, session: Session, mut take: impl FnMut(&Path) -> Take) {
    let Some(mut group) = session.group else {
        return;
    };
    for f in group.files.iter_mut().filter(|f| f.path != Path::new("")) {
        f.job = Some(Job::Take(take(&f.path)));
    }
    app.opening.here = place(app);
    app.opening.groups.push(group);
}

/// Files are on their way.
pub fn any(app: &App) -> bool {
    app.opening.groups.iter().any(Group::waits)
}

/// Whether the user waits where they were when a file was last asked for.
pub fn is_waited_for(app: &App) -> bool {
    app.opening.here == place(app)
}

/// The document in front came there by itself: the user still waits.
pub fn still_here(app: &mut App) {
    app.opening.here = place(app);
}

/// Reads the file of tab `index` again, and puts it in place of its
/// document. What was typed since then is not lost: `changed` is done
/// instead.
pub fn reload(
    app: &mut App,
    index: usize,
    then: impl FnOnce(&mut App, usize, Read) + 'static,
    changed: impl FnOnce(&mut App, u64) + 'static,
) {
    let tab = &app.tabs[index];
    let Some(path) = tab.doc.path.clone() else {
        return;
    };
    let (id, revision, lineage) = (tab.id, tab.doc.revision(), tab.doc.lineage());
    let at = path.clone();
    read_then(app, &path, Why::Reload, move |app, read| {
        let Some(i) = app.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let doc = &app.tabs[i].doc;
        if doc.path.as_ref() != Some(&at) {
            return;
        }
        if (doc.revision(), doc.lineage()) != (revision, lineage) {
            return changed(app, id);
        }
        then(app, i, read);
    });
}

/// Does `take` with what is read of `path`.
pub fn read_then(
    app: &mut App,
    path: &Path,
    why: Why,
    take: impl FnOnce(&mut App, Read) + 'static,
) {
    let asked = asked(app, path, why);
    if crate::platform::IS_WEB {
        take(app, read(&asked));
        return;
    }
    let file = File {
        path: path.to_path_buf(),
        job: Some(Job::Take(Box::new(take))),
        behind: false,
        turn: 0,
    };
    let mut group = group(app, vec![file], VecDeque::from([(0, asked)]), None);
    let until = Instant::now() + app.opening.patience(PATIENCE);
    if !group.wait(app, until) {
        app.opening.groups.push(group);
    }
}

/// Does `work`, which asks something of the disk, on another thread, and
/// `then` with its answer.
pub fn aside<T: Send + 'static>(
    app: &mut App,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut App, T) + 'static,
) {
    if crate::platform::IS_WEB {
        then(app, work());
        return;
    }
    let (send, answer) = channel();
    let ctx = app.opening.ctx.clone();
    std::thread::spawn(move || {
        let _ = send.send(work());
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    });
    let patience = app.opening.patience(PATIENCE);
    if let Ok(it) = answer.recv_timeout(patience) {
        then(app, it);
        return;
    }
    let mut then = Some(then);
    app.opening.asides.push(Box::new(move |app| {
        match answer.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {}
            Ok(it) => {
                if let Some(then) = then.take() {
                    then(app, it);
                }
            }
        }
        true
    }));
}

/// Every frame: opens the files that are there by now, and shows which are
/// not.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.opening.ctx.is_none() {
        app.opening.set_wake(ctx);
    }
    // (what is asked for meanwhile comes after these)
    let mut asides = std::mem::take(&mut app.opening.asides);
    asides.retain_mut(|a| !a(app));
    asides.append(&mut app.opening.asides);
    app.opening.asides = asides;

    if app.opening.groups.is_empty() {
        return;
    }
    let until = Instant::now() + SHARE;
    let mut groups = std::mem::take(&mut app.opening.groups);
    groups.retain_mut(|g| {
        while Instant::now() < until && g.waits() {
            match g.read.try_recv() {
                Ok((n, read)) => g.arrived(app, n, read),
                Err(_) => break,
            }
        }
        let waits = g.waits();
        if !waits {
            g.finish(app);
        } else if g.moved.elapsed() > STUCK && g.threads < MOST_THREADS {
            // the drive of some does not answer: the others need not wait
            let left = g.queue.lock().unwrap_or_else(|e| e.into_inner()).len();
            let more = left.min(THREADS);
            if more > 0 {
                start(&g.queue, &g.send, &app.opening.ctx, more);
                g.threads += more;
                g.moved = Instant::now();
            }
        }
        waits
    });
    groups.append(&mut app.opening.groups);
    app.opening.groups = groups;
    if Instant::now() >= until {
        ctx.request_repaint();
    }
    show(app, ctx);
}

/// The files that take long, with a button to stop waiting for each.
fn show(app: &mut App, ctx: &egui::Context) {
    const LISTED: usize = 5;
    let groups = &mut app.opening.groups;
    let Some(began) = groups.iter().map(|g| g.began).min() else {
        return;
    };
    ctx.request_repaint_after(match SHOWN_AFTER.checked_sub(began.elapsed()) {
        Some(left) => left + Duration::from_millis(10),
        None => Duration::from_millis(500),
    });
    let slow = groups
        .iter_mut()
        .filter(|g| g.began.elapsed() > SHOWN_AFTER);
    let mut files: Vec<(&mut File, u64)> = slow
        .flat_map(|g| {
            let seconds = g.began.elapsed().as_secs();
            g.files.iter_mut().map(move |f| (f, seconds))
        })
        .filter(|(f, _)| f.job.is_some())
        .collect();
    if files.is_empty() {
        return;
    }
    let count = files.len();
    crate::tab_order::by_itself(ctx, egui::Id::unique("opening_files"));
    egui::Window::new("Opening files")
        .id(egui::Id::unique("opening_files"))
        .anchor(egui::Align2::RIGHT_BOTTOM, [-24.0, -40.0])
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 340.0));
            for (file, seconds) in files.iter_mut().take(LISTED) {
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        file.job = None;
                    }
                    let name = file.path.file_name().unwrap_or_default().to_string_lossy();
                    let text = match *seconds {
                        0..=2 => format!("{name}"),
                        s => format!("{name} ({s} s)"),
                    };
                    ui.add(egui::Label::new(text).truncate())
                        .on_hover_text(file.path.display().to_string());
                });
            }
            if count > LISTED {
                ui.horizontal(|ui| {
                    if ui.button("Cancel All").clicked() {
                        for (file, _) in &mut files {
                            file.job = None;
                        }
                    }
                    ui.label(crate::said!("and {} more", count - LISTED));
                });
            }
        });
}

#[cfg(test)]
pub mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Condvar, Mutex};

    /// Files under this folder are not read until it is None again, as on a
    /// drive that does not answer.
    static SLOW: Mutex<Option<PathBuf>> = Mutex::new(None);
    static FAST: Condvar = Condvar::new();

    pub fn set_slow(dir: Option<PathBuf>) {
        *SLOW.lock().unwrap() = dir;
        FAST.notify_all();
    }

    pub fn slow_dir() -> Option<PathBuf> {
        SLOW.lock().unwrap().clone()
    }

    /// Whether there is such a folder: the window then waits no longer than
    /// it does for the user.
    pub fn is_slow() -> bool {
        SLOW.lock().unwrap().is_some()
    }

    pub fn be_slow(path: &Path) {
        let slow = SLOW.lock().unwrap();
        let is_slow = |dir: &mut Option<PathBuf>| dir.as_ref().is_some_and(|d| path.starts_with(d));
        drop(FAST.wait_while(slow, is_slow).unwrap());
    }
}
