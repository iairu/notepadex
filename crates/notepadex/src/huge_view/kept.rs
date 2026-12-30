//! The unsaved changes of huge files on the disk, for a crash or a power
//! cut: they are not in the session, which keeps whole texts.
//!
//! Each document with unsaved changes has a file beside the session's texts,
//! `sessions/<session id>/<id>.edits`:
//!
//! ```text
//! NEXEDIT1
//! frames, each a length (4 bytes, little endian) and that many bytes:
//!     the key of the file, sealed by the vault (as it is without a key there)
//!     parts of what nex_core::huge::Kept reads, sealed with that key
//! ```
//!
//! A change is added to the file in the frame it was made in, by a thread
//! that the window never waits for, and is on the disk for certain (also
//! after a power cut) about a second later. The file is written anew when
//! the document is saved with changes made meanwhile, when an error came
//! between, and when it became long; the new one takes the place of the old
//! one in one step. It goes when nothing is unsaved after a save, and when
//! the document is closed.
//!
//! The changes only fit the file they were made in. When another program
//! changed it before the next start, what was typed opens as a document of
//! its own ([`Recovered::Changed`]).

use super::{ensure, sync, View};
use crate::app::App;
use crate::vault::{self, Master, Opened};
use nex_core::huge::{Edit, Head, HugeDoc, Kept, Recovered, Stamp};
use nex_core::seal::{self, Key};
use nex_session::store::{Store, EDITS};
use nex_session::Session;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAGIC: &[u8; 8] = b"NEXEDIT1";
/// The frames are sealed with the key in their own file.
const OWN_KEY: seal::KeyId = *b"thisfile";
/// The most bytes in one frame.
const FRAME: usize = 1 << 20;
/// A file that became this long is written anew, if that makes it shorter.
const LONG: u64 = 256 << 20;
/// How long changes may wait for the disk.
const PAUSE: Duration = Duration::from_secs(1);
/// The first wait after an error; each one after it is twice as long.
const RETRY: Duration = Duration::from_secs(5);
const TITLE: &str = "Unsaved changes";

// ----- the file ---------------------------------------------------------------

/// A file that is being written.
struct Open {
    file: File,
    key: Key,
    /// What is not in a frame yet.
    rest: Vec<u8>,
    len: u64,
    /// Since when something may not be on the disk.
    unsynced: Option<Instant>,
}

fn put_frame(file: &mut File, bytes: &[u8]) -> io::Result<u64> {
    let len = u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    file.write_all(&[&len.to_le_bytes()[..], bytes].concat())?;
    Ok(4 + bytes.len() as u64)
}

impl Write for Open {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = bytes.len().min(FRAME - self.rest.len());
        self.rest.extend_from_slice(&bytes[..n]);
        if self.rest.len() == FRAME {
            self.flush()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.rest.is_empty() {
            return Ok(());
        }
        let sealed = seal::seal(&OWN_KEY, &self.key, &self.rest)
            .ok_or_else(|| io::Error::other("it could not be encrypted"))?;
        self.rest.clear();
        self.unsynced.get_or_insert_with(Instant::now);
        self.len += put_frame(&mut self.file, &sealed)?;
        Ok(())
    }
}

impl Open {
    /// Writes a new file with `edits` in the place of the one at `path`.
    fn create(
        folder: &Folder,
        path: &Path,
        head: &Head,
        edits: &[Edit],
        old: Option<Open>,
    ) -> io::Result<Open> {
        let key: Key = Key::random().ok_or_else(|| io::Error::other("no random numbers"))?;
        let sealed = vault::seal_or_refuse(&*key)?;
        let tmp = path.with_extension("edits.tmp");
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = (|| {
            let mut file = folder.with(|| options.open(&tmp))?;
            file.write_all(MAGIC)?;
            let first = put_frame(&mut file, sealed.as_deref().unwrap_or(&*key))?;
            let mut open = Open {
                file,
                key,
                rest: Vec::new(),
                len: MAGIC.len() as u64 + first,
                unsynced: None,
            };
            head.write(&mut open)?;
            for e in edits {
                e.write(&mut open)?;
            }
            open.flush()?;
            open.sync()?;
            // Windows replaces no file that is open
            drop(old);
            nex_core::safe_write::rename(&tmp, path)?;
            Ok(open)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }

    fn add(&mut self, edits: &[Edit]) -> io::Result<()> {
        for e in edits {
            e.write(self)?;
        }
        self.flush()
    }

    fn sync(&mut self) -> io::Result<()> {
        self.unsynced = None;
        self.file.sync_data()
    }
}

/// What is in a file.
enum Content {
    /// `whole`: the last frame was not cut short.
    Kept {
        kept: Kept,
        key: Key,
        len: u64,
        whole: bool,
        /// The key is in it as it is.
        plain: bool,
    },
    /// Its key cannot be had now.
    Locked,
    Damaged,
}

fn read(path: &Path) -> io::Result<Content> {
    let bytes = std::fs::read(path)?;
    let len = bytes.len() as u64;
    if !bytes.starts_with(MAGIC) {
        return Ok(Content::Damaged);
    }
    let frame_at = |at: usize| {
        let (n, rest) = bytes[at..].split_first_chunk::<4>()?;
        rest.get(..u32::from_le_bytes(*n) as usize)
    };
    let mut end = MAGIC.len();
    let key = match frame_at(end).map(|k| (k.len(), vault::open(k.to_vec()))) {
        Some((_, Opened::Locked)) => return Ok(Content::Locked),
        Some((n, Opened::Content(key))) => {
            end += 4 + n;
            Key::from_slice(&nex_core::secret::Wiped(key))
        }
        _ => None,
    };
    let Some(key) = key else {
        return Ok(Content::Damaged);
    };
    let mut content = Vec::new();
    while let Some(part) = frame_at(end) {
        let Some(opened) = seal::open(&key, part) else {
            break;
        };
        content.extend(opened);
        end += 4 + part.len();
    }
    let whole = end == bytes.len();
    let plain = frame_at(MAGIC.len()).is_some_and(|k| seal::key_id(k).is_none());
    Ok(match Kept::read(&content) {
        Some(kept) => Content::Kept {
            kept,
            key,
            len,
            whole,
            plain,
        },
        None => Content::Damaged,
    })
}

// ----- the thread that writes ---------------------------------------------------

/// How the file of a document is, as the window sees it.
#[derive(Default)]
struct Shared {
    /// [`FINE`], [`FAILED`] or [`TOO_LARGE`].
    how: AtomicU8,
    len: AtomicU64,
    /// How long it was when it was written anew.
    first: AtomicU64,
}

const FINE: u8 = 0;
const FAILED: u8 = 1;
const TOO_LARGE: u8 = 2;

impl Shared {
    fn failed(&self, e: &io::Error) {
        let how = match e.kind() {
            io::ErrorKind::FileTooLarge => TOO_LARGE,
            _ => FAILED,
        };
        self.how.store(how, Ordering::Release);
    }
}

enum Job {
    /// Writes the file anew.
    Start {
        file: u64,
        folder: Folder,
        path: PathBuf,
        head: Box<Head>,
        edits: Vec<Edit>,
        shared: Arc<Shared>,
        /// The one there is of no use any more: its document was saved.
        stale: bool,
    },
    /// Goes on with the file of the last run.
    GoOn(u64, Open, Arc<Shared>),
    Add(u64, Vec<Edit>),
    Remove(u64, PathBuf),
    /// Tells when all of it is on the disk.
    Sync(SyncSender<()>),
}

fn work(jobs: Receiver<Job>) {
    let mut files: HashMap<u64, (Open, Arc<Shared>)> = HashMap::new();
    let sync = |files: &mut HashMap<u64, (Open, Arc<Shared>)>, all: bool| {
        files.retain(|_, (open, shared)| {
            let due = open.unsynced.is_some_and(|t| all || t.elapsed() >= PAUSE);
            let synced = if due { open.sync() } else { Ok(()) };
            synced.map_err(|e| shared.failed(&e)).is_ok()
        });
    };
    loop {
        let next = files.values().filter_map(|(o, _)| o.unsynced).min();
        let job = match next {
            Some(since) => jobs.recv_timeout(PAUSE.saturating_sub(since.elapsed())),
            None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match job {
            Ok(Job::Start {
                file,
                folder,
                path,
                head,
                edits,
                shared,
                stale,
            }) => {
                let old = files.remove(&file).map(|f| f.0);
                match Open::create(&folder, &path, &head, &edits, old) {
                    Ok(open) => {
                        shared.first.store(open.len, Ordering::Relaxed);
                        shared.len.store(open.len, Ordering::Relaxed);
                        files.insert(file, (open, shared));
                    }
                    Err(e) => {
                        shared.failed(&e);
                        if stale {
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                }
            }
            Ok(Job::GoOn(file, open, shared)) => {
                files.insert(file, (open, shared));
            }
            Ok(Job::Add(file, edits)) => {
                // (not there after an error: it is written anew later)
                if let Some((open, shared)) = files.get_mut(&file) {
                    match open.add(&edits) {
                        Ok(()) => shared.len.store(open.len, Ordering::Relaxed),
                        Err(e) => {
                            shared.failed(&e);
                            files.remove(&file);
                        }
                    }
                }
            }
            Ok(Job::Remove(file, path)) => {
                files.remove(&file);
                let _ = std::fs::remove_file(path);
            }
            Ok(Job::Sync(done)) => {
                sync(&mut files, true);
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        sync(&mut files, false);
    }
    sync(&mut files, true);
}

// ----- the documents --------------------------------------------------------------

/// The file of a document.
struct Mine {
    file: u64,
    path: PathBuf,
    /// [`HugeDoc::base_id`] of the document when it was written anew.
    base: u64,
    /// How many changes are in it.
    count: u64,
    shared: Arc<Shared>,
    /// Errors, one after the other, and when it is tried again.
    errors: u32,
    retry_at: Option<Instant>,
    /// It is to be written anew: how it is encrypted changed.
    anew: bool,
}

/// What an earlier run kept.
pub struct Found {
    path: PathBuf,
    kept: Kept,
    key: Key,
    len: u64,
    whole: bool,
    plain: bool,
    /// The document's file without links.
    real: Option<PathBuf>,
}

#[derive(Default)]
pub struct State {
    /// By tab.
    mine: HashMap<u64, Mine>,
    /// Those whose document is not open yet.
    waiting: Vec<Found>,
    writer: Option<Sender<Job>>,
    next: u64,
}

impl State {
    fn send(&mut self, job: Job) {
        if self.writer.is_none() {
            let (tx, rx) = channel();
            let thread = std::thread::Builder::new().name("huge files".into());
            if thread.spawn(move || work(rx)).is_ok() {
                self.writer = Some(tx);
            }
        }
        if let Some(w) = &self.writer {
            let _ = w.send(job);
        }
    }

    fn new_file(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Every file is written anew soon.
    pub fn write_anew(&mut self) {
        for m in self.mine.values_mut() {
            m.anew = true;
        }
    }

    pub fn moved(&mut self, from: u64, to: u64) {
        if let Some(m) = self.mine.remove(&from) {
            self.mine.insert(to, m);
        }
    }

    fn remove(&mut self, tab: u64) {
        if let Some(m) = self.mine.remove(&tab) {
            self.send(Job::Remove(m.file, m.path));
        }
    }

    /// Waits until everything is on the disk.
    fn sync(&self) {
        if let Some(w) = &self.writer {
            let (tx, rx) = sync_channel(1);
            if w.send(Job::Sync(tx)).is_ok() {
                let _ = rx.recv_timeout(Duration::from_secs(30));
            }
        }
    }

    /// Keeps the changes of the document `d` of `tab` in `folder`: none
    /// when no unsaved text may be kept.
    fn keep(&mut self, tab: u64, d: &mut HugeDoc, saving: bool, folder: Option<&Folder>) {
        let Some(folder) = folder else {
            d.forget_edits();
            self.remove(tab);
            return;
        };
        let Some(m) = self.mine.get_mut(&tab) else {
            if d.is_dirty() {
                self.start(tab, d, folder);
            } else {
                d.forget_edits();
            }
            return;
        };
        let how = m.shared.how.load(Ordering::Acquire);
        let other = m.anew || m.base != d.base_id() || m.path.parent() != Some(&folder.path);
        let len = m.shared.len.load(Ordering::Relaxed);
        let long = len > LONG.max(4 * m.shared.first.load(Ordering::Relaxed));
        let due = how == FAILED && m.retry_at.is_some_and(|at| Instant::now() >= at);
        // (what is being saved is told by the number of changes in the file)
        if !saving && (other || long || due) {
            if d.is_dirty() {
                self.start(tab, d, folder);
            } else {
                d.forget_edits();
                self.remove(tab);
            }
        } else if how != FINE {
            d.forget_edits();
        } else {
            let edits = d.take_edits();
            if !edits.is_empty() {
                m.count += edits.len() as u64;
                let job = Job::Add(m.file, edits);
                self.send(job);
            }
        }
    }

    /// Writes the file of a document anew.
    fn start(&mut self, tab: u64, d: &mut HugeDoc, folder: &Folder) {
        d.checkpoint();
        let edits = d.take_edits();
        let old = self.mine.remove(&tab);
        let head = d.head();
        let stale = old.as_ref().is_some_and(|o| o.base != d.base_id());
        let errors = match &old {
            Some(o) if o.shared.how.load(Ordering::Acquire) != FINE => o.errors + 1,
            _ => 0,
        };
        let (file, path) = match old {
            Some(o) if o.path.parent() == Some(&folder.path) => (o.file, o.path),
            old => {
                if let Some(o) = old {
                    self.send(Job::Remove(o.file, o.path));
                }
                let name = format!("{}.{EDITS}", crate::session::new_id());
                (self.new_file(), folder.path.join(name))
            }
        };
        let mine = Mine {
            file,
            path: path.clone(),
            base: d.base_id(),
            count: edits.len() as u64,
            shared: Default::default(),
            errors,
            retry_at: None,
            anew: false,
        };
        match head {
            Some(head) => self.send(Job::Start {
                file,
                folder: folder.clone(),
                path,
                head: Box::new(head),
                edits,
                shared: mine.shared.clone(),
                stale,
            }),
            None => mine.shared.how.store(FAILED, Ordering::Release),
        }
        self.mine.insert(tab, mine);
    }
}

/// Where the changes are kept.
#[derive(Clone)]
struct Folder {
    store: Store,
    id: String,
    path: PathBuf,
}

impl Folder {
    /// Makes a file in the folder, which is made too. A session that is
    /// stored meanwhile removes the folder while it is empty: then again.
    fn with<T>(&self, make: impl Fn() -> io::Result<T>) -> io::Result<T> {
        let mut tries = 0;
        loop {
            match self.store.edits_dir(&self.id).and_then(|_| make()) {
                Err(e) if is_removed(&e) && tries < 20 => tries += 1,
                made => return made,
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Windows denies access to a folder that is about to be gone.
fn is_removed(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound
        || cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied
}

/// None when unsaved text is not kept (Preferences > Backup, `-nosession`).
fn folder(app: &App) -> Option<Folder> {
    let session = &app.session;
    if !session.persist || !crate::file_prefs::snapshot_mode(app) {
        return None;
    }
    let store = session.desktop.store_of(&session.id)?;
    Some(Folder {
        store: store.clone(),
        id: session.id.clone(),
        path: store.dir().join(&session.id),
    })
}

/// Keeps what changed in all documents, and removes the files of those that
/// are closed.
fn keep_all(app: &mut App) {
    let huge = &mut app.huge;
    if huge.views.is_empty() && huge.kept.mine.is_empty() {
        return;
    }
    let is_open = |id: &u64| app.tabs.iter().any(|t| t.id == *id && t.doc.is_outside());
    let closed: Vec<u64> = (huge.kept.mine.keys().copied())
        .filter(|id| !is_open(id))
        .collect();
    for id in closed {
        huge.kept.remove(id);
    }
    let folder = folder(app);
    let super::Huge { views, kept, .. } = &mut app.huge;
    for (id, v) in views.iter_mut() {
        let saving = v.saving();
        if let Ok(d) = &mut v.doc {
            kept.keep(*id, d, saving, folder.as_ref());
        }
    }
}

/// Every frame, after the changes of the frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // a failure took the documents: they come back with what is kept
    if app.tabs.is_empty() {
        return;
    }
    keep_all(app);
    let mut notes = Vec::new();
    for (id, m) in &mut app.huge.kept.mine {
        let how = m.shared.how.load(Ordering::Acquire);
        if how == FINE {
            // stored again
            if m.shared.first.load(Ordering::Relaxed) > 0 {
                m.errors = 0;
            }
            continue;
        }
        let now = Instant::now();
        let is_new = m.retry_at.is_none();
        let at = *(m.retry_at).get_or_insert_with(|| now + RETRY * (1 << m.errors.min(6)));
        if how == FAILED {
            // (it waits for a save that is underway)
            let left = at.saturating_duration_since(now);
            ctx.request_repaint_after(left.max(Duration::from_millis(200)));
        }
        if !is_new || m.errors > 0 {
            continue;
        }
        let name = app.tabs.iter().find(|t| t.id == *id).map(|t| t.name());
        let name = name.unwrap_or_default();
        notes.push(match how {
            TOO_LARGE => format!(
                "The unsaved changes of {name} are too large to be kept for a crash: save it"
            ),
            _ if vault::missed() => format!(
                "The unsaved changes of {name} are not stored until you enter the master password"
            ),
            _ => format!(
                "The unsaved changes of {name} could not be stored (is the disk full?): save it"
            ),
        });
    }
    for note in notes {
        app.notify(ctx, note);
    }
}

/// The unsaved changes of `tab` are in a file, or on their way to it.
pub fn is_kept(app: &App, tab: u64) -> bool {
    let mine = app.huge.kept.mine.get(&tab);
    mine.is_some_and(|m| m.shared.how.load(Ordering::Acquire) == FINE)
}

/// Waits until the changes so far are on the disk.
pub fn flush(app: &App) {
    app.huge.kept.sync();
}

/// The window closes.
pub fn on_exit(app: &mut App) {
    keep_all(app);
    flush(app);
}

/// A document that is about to be saved.
pub struct Saving {
    writer: Sender<Job>,
    file: u64,
    count: u64,
}

/// Notes which changes are in what is saved next: all there are now.
pub fn saving(app: &mut App, tab: u64) -> Option<Saving> {
    keep_all(app);
    let kept = &app.huge.kept;
    let m = kept.mine.get(&tab)?;
    Some(Saving {
        writer: kept.writer.clone()?,
        file: m.file,
        count: m.count,
    })
}

impl Saving {
    /// The new file is about to take the place of the old one. A crash may
    /// come right after that.
    pub fn ready(self, stamp: Stamp) {
        let count = self.count;
        let edits = vec![Edit::Saving { count, stamp }];
        let (tx, rx) = sync_channel(1);
        if self.writer.send(Job::Add(self.file, edits)).is_ok()
            && self.writer.send(Job::Sync(tx)).is_ok()
        {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
    }
}

// ----- the next start ----------------------------------------------------------------

/// `<name>.damaged`: what could not be used, out of the way. For a message.
fn set_aside(path: &Path) -> String {
    let kept = path.with_extension(format!("{EDITS}.damaged"));
    match std::fs::rename(path, &kept) {
        Ok(()) => kept.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

/// Before the documents of `session` open: what is kept of the huge ones.
pub fn find(app: &mut App, store: &Store, session: &Session) -> Vec<Found> {
    let mut found = Vec::new();
    for path in store.edits(&session.id) {
        // cut short: the one it was to replace is there
        let _ = std::fs::remove_file(path.with_extension("edits.tmp"));
        match read(&path) {
            Ok(Content::Kept {
                kept,
                key,
                len,
                whole,
                plain,
            }) => {
                app.huge.choose(&kept.head.path, true);
                found.push(Found {
                    path,
                    real: nex_core::fs::canonicalize(&kept.head.path).ok(),
                    kept,
                    key,
                    len,
                    whole,
                    plain,
                });
            }
            Ok(Content::Damaged) => {
                let kept = set_aside(&path);
                app.dialogs.message_more(
                    TITLE,
                    format!(
                        "The unsaved changes of a huge file could not be read. \
                         They were kept as \"{kept}\"."
                    ),
                );
            }
            // another start may be able to
            Ok(Content::Locked) | Err(_) => {}
        }
    }
    found
}

/// The documents of `session` are open, or on their way.
pub fn opened(app: &mut App, ctx: &egui::Context, found: Vec<Found>, session: &Session) {
    let names: Vec<&Path> = (session.tabs.iter())
        .filter_map(|t| t.name.as_deref().map(Path::new))
        .collect();
    for f in &found {
        let path = f.kept.head.path.clone();
        let verdict = crate::netpath::verdict(&path.to_string_lossy(), false);
        if !matches!(verdict, crate::netpath::Verdict::Load) {
            if !names.contains(&path.as_path()) {
                app.open_path(&path);
            }
        } else if !path.is_file() {
            app.dialogs.message_more(
                TITLE,
                format!(
                    "\"{}\" has unsaved changes, but the file is not there now. They are \
                     kept, and come back when the file is there at a start of NotepadEX.",
                    path.display()
                ),
            );
        } else if !names.contains(&path.as_path()) {
            app.open_path(&path);
        }
    }
    app.huge.kept.waiting = found;
    bring_back(app, ctx);
}

/// Gives the documents that are open by now their changes.
pub fn bring_back(app: &mut App, ctx: &egui::Context) {
    if app.huge.kept.waiting.is_empty() {
        return;
    }
    for f in std::mem::take(&mut app.huge.kept.waiting) {
        let is_it = |t: &crate::app::Tab| {
            let path = t.doc.path.as_deref();
            t.doc.is_outside()
                && (path == Some(&f.kept.head.path) || path.is_some() && path == f.real.as_deref())
        };
        let index = app.tabs.iter().position(is_it);
        // (a second one of the same file waits for another start)
        let index = index.filter(|i| !app.tabs[*i].doc.is_dirty());
        match index {
            Some(i) => give_back(app, ctx, i, f),
            None => app.huge.kept.waiting.push(f),
        }
    }
}

fn give_back(app: &mut App, ctx: &egui::Context, index: usize, found: Found) {
    let Found {
        path,
        mut kept,
        key,
        len,
        whole: read_whole,
        plain,
        ..
    } = found;
    let tab = &app.tabs[index];
    let (id, name) = (tab.id, tab.full_name());
    // as the tab has it
    kept.head.path = tab.doc.path.clone().unwrap_or_default();
    let (doc, count, whole) = match kept.recover() {
        Recovered::Document { doc, count, whole } => (doc, count, whole && read_whole),
        Recovered::Saved => {
            let _ = std::fs::remove_file(path);
            return;
        }
        Recovered::Missing(e) => {
            app.dialogs.message_more(
                TITLE,
                format!(
                    "The unsaved changes of \"{name}\" are kept, but the file cannot be read: {e}"
                ),
            );
            return;
        }
        Recovered::Changed(text) => {
            let kept = set_aside(&path);
            let typed = match &text {
                Some(_) => " What you had put in opened as a new document.",
                None => "",
            };
            app.dialogs.message_more(
                TITLE,
                format!(
                    "Another program changed \"{name}\" while NotepadEX was not running, so its \
                     unsaved changes do not fit it any more.{typed} The changes were kept as \
                     \"{kept}\"."
                ),
            );
            if let Some(text) = text {
                app.new_document();
                if let Some(tab) = app.tabs.last_mut() {
                    tab.doc.set_text(&text);
                    tab.doc.mark_dirty();
                }
            }
            return;
        }
    };
    ensure(app, index);
    let Some(outside) = app.tabs[index].doc.outside_id() else {
        return;
    };
    let old = app.huge.views.remove(&id).and_then(|v| v.doc.ok());
    let place = old.map(|d| d.sel);
    let base = doc.base_id();
    let mut view = View::new(outside, Ok(doc));
    if let Some(sel) = place {
        view.go(super::Place::Select(sel.anchor, sel.caret));
    }
    if let Ok(d) = &view.doc {
        app.tabs[index].doc.eol = d.eol;
        sync(&mut app.tabs[index].doc, d);
    }
    app.huge.views.insert(id, view);

    // it goes on in the same file, or that is written anew
    let kept = &mut app.huge.kept;
    let mut mine = Mine {
        file: kept.new_file(),
        path,
        base: 0,
        count: 0,
        shared: Default::default(),
        errors: 0,
        retry_at: None,
        anew: false,
    };
    let opened = OpenOptions::new().read(true).write(true).open(&mine.path);
    // (a master password was set since)
    let readable = plain && vault::master() == Master::Open;
    if let (Some(count), true, false, Ok(mut file)) = (count, whole, readable, opened) {
        if file.seek(SeekFrom::End(0)).is_ok_and(|end| end == len) {
            (mine.base, mine.count) = (base, count);
            mine.shared.first.store(len, Ordering::Relaxed);
            mine.shared.len.store(len, Ordering::Relaxed);
            let open = Open {
                file,
                key,
                rest: Vec::new(),
                len,
                unsynced: None,
            };
            kept.send(Job::GoOn(mine.file, open, mine.shared.clone()));
        }
    }
    kept.mine.insert(id, mine);
    let name = app.tabs[index].name();
    app.notify(
        ctx,
        match whole {
            true => format!("The unsaved changes of {name} are back"),
            false => format!(
                "The unsaved changes of {name} are back. The last ones before the crash may be missing"
            ),
        },
    );
}
