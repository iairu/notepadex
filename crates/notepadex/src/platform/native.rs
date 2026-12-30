//! The desktop side: native dialogs and the file system.

use crate::app::App;
use nex_core::{HistoryPart, PartKey};
use nex_session::instance::Listener;
use nex_session::store::{Steps, Store};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// True in the web app.
pub const IS_WEB: bool = false;

/// File > Open: asks for files and opens them.
pub fn open_dialog(app: &mut App) {
    let mut dlg = rfd::FileDialog::new().set_title("Open");
    // Preferences > Default Directory
    if let Some(dir) = crate::file_prefs::dialog_dir(app) {
        dlg = dlg.set_directory(dir);
    }
    let paths = dlg.pick_files().unwrap_or_default();
    if let Some(first) = paths.first() {
        crate::file_prefs::used_path(app, first);
    }
    crate::opening::open_all(app, paths);
}

/// File > Open Folder as Workspace: asks for a folder.
pub fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Open Folder as Workspace")
        .pick_folder()
}

/// Asks for a folder and hands it to `then` (in the web app the answer
/// comes later).
pub fn pick_folder_then(
    app: &mut App,
    ctx: &egui::Context,
    then: impl FnOnce(&mut App, &egui::Context, PathBuf) + 'static,
) {
    if let Some(dir) = pick_folder() {
        then(app, ctx, dir);
    }
}

/// Runs `then` with the files at `paths` at hand (the web app reads them
/// first).
pub fn with_files(app: &mut App, _paths: Vec<PathBuf>, then: impl FnOnce(&mut App) + 'static) {
    then(app);
}

/// Folders can be opened. The web app asks its browser.
pub fn has_folders() -> bool {
    true
}

/// Closing tab `id` waits for its file to be saved: only in the web app.
pub fn close_once_saved(_id: u64) {}

/// Opens the files that were dropped onto the window.
pub fn open_dropped(app: &mut App, ctx: &egui::Context, files: Vec<egui::DroppedFileHandle>) {
    let paths = files.iter().map(|f| f.path().to_path_buf()).collect();
    // pictures dropped on a note rendered live are linked in it
    let paths = crate::live_images::drop_files(app, ctx, paths);
    if !paths.is_empty() {
        crate::file_prefs::open_dropped(app, paths);
    }
}

/// File > Save a Copy As.
pub fn save_copy(app: &mut App) {
    let index = app.active.min(app.tabs.len() - 1);
    if let Some(path) = crate::save_name::ask(app, index, "Save a Copy As", None) {
        let written =
            crate::csv_view::excel::saved_to(app, index, &path, |doc| doc.write_to(&path));
        if let Err(e) = written {
            if nex_core::Lost::is_reason(&e) {
                crate::lossy_save::ask(app, index, crate::lossy_save::Then::Copy(path));
                return;
            }
            app.dialogs.message("Save failed", e.to_string());
        }
    }
}

/// Writes a copy whose place was asked for already.
pub fn write_copy(path: &std::path::Path, bytes: Vec<u8>) -> std::io::Result<()> {
    nex_core::safe_write::write(path, bytes)
}

/// Seconds since 1970-01-01 in local time.
pub fn clock_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + utc_offset_secs()
}

/// How this process was started (see `main.rs`).
#[derive(Default, Clone, Debug)]
pub struct Launch {
    /// Files of the command line, absolute.
    pub files: Vec<PathBuf>,
    /// `--session <id>`: show this stored session.
    pub session: Option<String>,
    /// `--new-window`: an empty window with a session of its own.
    pub new_window: bool,
    /// `-multiInst`: no hand-over to a running NotepadEX.
    pub multi_inst: bool,
    /// `-nosession`: do not read or write the session.
    pub no_session: bool,
    /// `-safeStart`: without plugins, extensions and the last session
    /// (crate::safe_start).
    pub safe_start: bool,
    /// `-L<langCode>`: the localization of this launch.
    pub localization: Option<String>,
    /// `-systemtray`: start in the system tray.
    pub system_tray: bool,
    /// `-openFoldersAsWorkspace`: folders of the command line join the ones
    /// in the Folder as Workspace panel. Without it they take their place,
    /// as the project (`nex .`).
    pub folders_as_workspace: bool,
    /// `--diff <old> <new>` (as Zed's) or `-compare <old> <new>`: opens
    /// `new` compared with `old` (View > Compare).
    pub diff: Option<(PathBuf, PathBuf)>,
    /// `--merge <ours> <theirs> <base> <result>`: the three-way merge
    /// editor (crate::merge).
    pub merge: Option<crate::merge::Files>,
    /// `--wait`: a window of its own that another program waits for (git's
    /// merge tool, diff tool or editor). Nothing is handed over and there
    /// is no session.
    pub wait: bool,
    /// The other Notepad++ switches (crate::cmdline).
    pub cmdline: crate::cmdline::Options,
    /// Those switches as they were given, for a running NotepadEX.
    pub switches: Vec<String>,
}

impl Launch {
    /// Reads the command line: Notepad++'s `-multiInst`, `-nosession` and `-L`,
    /// NotepadEX's `--session <id>` and `--new-window`; other options are
    /// left for their owners and the rest are files.
    pub fn parse(args: impl IntoIterator<Item = std::ffi::OsString>) -> Launch {
        let mut launch = Launch::default();
        let mut args: Vec<std::ffi::OsString> = args.into_iter().collect();
        // -notepadStyleCmdline: the rest is one file name, as Notepad reads it
        let strings: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if let Some(i) = strings.iter().position(|a| a == "-notepadStyleCmdline") {
            let file = crate::cmdline::notepad_style(&strings);
            args.truncate(i);
            if let Some(f) = file {
                args.push(f.into());
            }
        }
        let abs = |a: std::ffi::OsString| {
            let path = nex_session::instance::absolute(std::path::Path::new(&a));
            nex_core::wsl::normalize(&nex_core::fs::plain(path))
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("-multiInst") => launch.multi_inst = true,
                Some("-nosession") => launch.no_session = true,
                Some("-safeStart") => {
                    launch.safe_start = true;
                    launch.no_session = true;
                }
                Some("-systemtray") => launch.system_tray = true,
                Some("-openFoldersAsWorkspace") => launch.folders_as_workspace = true,
                // Notepad++'s plugin DLLs are not loaded
                Some("-noPlugin") => {
                    crate::npp::DISABLED.store(true, std::sync::atomic::Ordering::Relaxed)
                }
                Some("--new-window") => launch.new_window = true,
                Some("--wait") => {
                    launch.wait = true;
                    launch.multi_inst = true;
                    launch.no_session = true;
                }
                Some("--merge") => {
                    let mut next = || {
                        args.next().map(|a| {
                            // an empty path is none, not this folder
                            if a.is_empty() {
                                PathBuf::new()
                            } else {
                                abs(a)
                            }
                        })
                    };
                    if let (Some(ours), Some(theirs)) = (next(), next()) {
                        launch.merge = Some(crate::merge::Files {
                            ours,
                            theirs,
                            base: next().unwrap_or_default(),
                            result: next().unwrap_or_default(),
                        });
                    }
                }
                Some("--diff" | "-compare") => {
                    if let (Some(old), Some(new)) = (args.next(), args.next()) {
                        launch.diff = Some((abs(old), abs(new)));
                    }
                }
                Some("--session") => {
                    launch.session = args.next().and_then(|a| a.into_string().ok())
                }
                Some(a) if a.starts_with("-L") && a.len() > 2 => {
                    launch.localization = Some(a[2..].to_string())
                }
                // options of other features that take a value
                Some("--tab-file" | "--pos" | "--pos-px") => {
                    args.next();
                }
                Some(a) if a.starts_with('-') && a.len() > 1 => {
                    let a = a.to_string();
                    let mut next = || args.next().map(|n| n.to_string_lossy().into_owned());
                    // -z and its argument end here
                    if launch.cmdline.take(&a, &mut next) && a != "-z" {
                        launch.switches.push(a);
                    }
                }
                // a file on a server (crate::sftp), as it is
                Some(a) if nex_core::ssh::strip_prefix_ci(a, "sftp://").is_some() => {
                    launch.files.push(std::path::PathBuf::from(a))
                }
                // (its real name is looked up once there is a window)
                _ => {
                    let path = PathBuf::from(&arg);
                    let path = std::path::absolute(&path).unwrap_or(path);
                    launch
                        .files
                        .push(nex_core::wsl::normalize(&nex_core::fs::plain(path)));
                }
            }
        }
        launch.files = crate::cmdline::expand(launch.files, launch.cmdline.recursive);
        // -export=functionList runs on its own, silently, as in Notepad++
        if launch.cmdline.export_function_list {
            launch.multi_inst = true;
            launch.no_session = true;
        }
        // the plugin test hook (crate::npp) runs on its own
        if std::env::var_os("NOTEPADEX_PLUGIN_RUN").is_some() {
            launch.multi_inst = true;
            launch.no_session = true;
        }
        launch
    }

    /// A plain launch: it continues the previous session, opens the other
    /// windows of the last run and hands its files to a running NotepadEX.
    pub fn is_plain(&self) -> bool {
        self.session.is_none() && !self.new_window && !self.no_session
    }

    /// Hands the files to the running NotepadEX. True when it took them:
    /// then this process has nothing more to do.
    pub fn hand_over(&self) -> bool {
        if self.multi_inst
            || self.new_window
            || self.safe_start
            || self.session.is_some()
            || self.diff.is_some()
            || self.merge.is_some()
            // a profile belongs to a window: the running one keeps its own
            || self.cmdline.profile.is_some()
        {
            return false;
        }
        let Some(dir) = nex_session::store::config_dir() else {
            return false;
        };
        let files = self.files.iter().map(|f| f.display().to_string()).collect();
        // Windows lets only the program the user just started come to the
        // front: it passes that on
        #[cfg(windows)]
        if let Some(pid) = nex_session::instance::running(&dir) {
            use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
            // SAFETY: any process may be named.
            unsafe { AllowSetForegroundWindow(pid) };
        }
        nex_session::instance::hand_over(
            &dir,
            &nex_session::instance::Request {
                files,
                add_folders: self.folders_as_workspace,
                switches: self.switches.clone(),
            },
        )
    }
}

/// The desktop side of the session: the stored sessions, the lock on this
/// window's one, and the hand-over listener.
#[derive(Default)]
pub struct SessionHost {
    store: Option<Store>,
    claim: Option<nex_session::store::Claim>,
    /// Let go of on purpose: it is not claimed again.
    released: bool,
    /// The files of what is stored.
    files: Arc<Mutex<Files>>,
    listener: Option<Listener>,
    /// What other launches handed over, until the next frame opens it.
    arrived: Vec<nex_session::instance::Request>,
    /// The session is being written on a thread of its own.
    writing: Option<std::thread::JoinHandle<Written>>,
    /// Try to become the listener; off with `-multiInst`.
    listen: bool,
    next_listen_try: f64,
}

/// Tells a text: its document's lineage and revision, and the id of its
/// password (0 without one).
pub type TextKey = (u64, u64, u64);

/// The files of a stored session.
#[derive(Default)]
struct Files {
    /// Of each text.
    texts: HashMap<TextKey, String>,
    /// Of each part of the undo steps, with the id of its password.
    history: HashMap<(PartKey, u64), String>,
}

/// A text to be stored, and what encrypts it when its document has a password.
pub struct UnwrittenText {
    /// The index of its tab.
    pub tab: usize,
    pub key: TextKey,
    pub text: nex_core::FrozenText,
    pub encryption: Option<nex_core::Encryption>,
}

/// The undo steps of a document that are to be stored, and what encrypts
/// them when it has a password.
pub struct UnwrittenHistory {
    /// The index of its tab.
    pub tab: usize,
    pub parts: Vec<HistoryPart>,
    pub encryption: Option<nex_core::Encryption>,
}

/// A session to be stored, whose texts are not put together yet.
pub struct Unwritten {
    pub session: nex_session::Session,
    pub texts: Vec<UnwrittenText>,
    pub histories: Vec<UnwrittenHistory>,
}

impl Unwritten {
    /// Stores the session: only the texts and undo steps that `files` does
    /// not have are put together and written.
    fn store(self, store: &Store, files: &Mutex<Files>) -> bool {
        let Unwritten {
            mut session,
            texts,
            histories,
        } = self;
        // left whole by a write that failed badly
        let mut files = files.lock().unwrap_or_else(|e| e.into_inner());
        let mut keys = Vec::new();
        let mut relied_on = Vec::new();
        for t in texts {
            let held = files.texts.get(&t.key);
            let held = held.filter(|f| store.holds(&session.id, f));
            let tab = &mut session.tabs[t.tab];
            tab.text_file = held.cloned();
            if held.is_some() {
                relied_on.push(t.tab);
            }
            tab.text = match (held, &t.encryption) {
                (Some(_), _) => None,
                (None, None) => Some(t.text.into_text()),
                (None, Some(e)) => match e.seal(t.text.into_text().as_bytes()) {
                    Ok(sealed) => Some(sealed),
                    // never as it is
                    Err(_) => return false,
                },
            };
            keys.push((t.tab, t.key));
        }
        let mut history = HashMap::new();
        let mut new = Vec::new();
        for h in histories {
            // (without them the session is stored all the same)
            let tab = h.tab;
            if let Some(all) = store_history(store, &session.id, h, &files.history, &mut new) {
                session.tabs[tab].history = all.iter().map(|(_, file)| file.clone()).collect();
                history.extend(all);
            }
        }
        let Ok(stored) = store.save(&session) else {
            // a full disk: they give their room back
            for file in new {
                store.remove_history(&session.id, &file);
            }
            return false;
        };
        // a file that was there a moment ago is not (its drive comes and goes):
        // the next try writes the text again
        let whole = relied_on.iter().all(|i| stored[*i].is_some());
        files.history = history;
        files.texts = keys
            .into_iter()
            .filter_map(|(i, key)| Some((key, stored[i].clone()?)))
            .collect();
        whole
    }
}

/// Stores the undo steps of a document, and gives the file of each part.
/// `held`: the files there are, `new`: those that were written. None when
/// they cannot be stored, which must not keep the text from being stored.
fn store_history(
    store: &Store,
    id: &str,
    history: UnwrittenHistory,
    held: &HashMap<(PartKey, u64), String>,
    new: &mut Vec<String>,
) -> Option<Vec<((PartKey, u64), String)>> {
    let password = history.encryption;
    let mut all = Vec::with_capacity(history.parts.len());
    for part in history.parts {
        let key = (part.key.clone(), password.as_ref().map_or(0, |e| e.id()));
        let file = match held.get(&key).filter(|f| store.holds_history(id, f)) {
            Some(file) => file.clone(),
            None => {
                let steps = part.into_bytes()?;
                let steps = match &password {
                    Some(e) => Steps::Sealed(e.seal(&steps).ok()?.into_bytes()),
                    None => Steps::Readable(steps),
                };
                let file = store.write_history(id, &steps).ok()??;
                new.push(file.clone());
                file
            }
        };
        all.push((key, file));
    }
    Some(all)
}

/// How a write of the session went.
#[derive(Clone, Copy)]
pub struct Written {
    pub ok: bool,
    pub seconds: f64,
}

impl SessionHost {
    /// The next write stores every text again, and all undo steps.
    pub fn forget_texts(&mut self) {
        *self.files.lock().unwrap_or_else(|e| e.into_inner()) = Files::default();
    }

    /// Whether a part of the undo steps is stored, encrypted with the
    /// password of this id. False while the session is being written.
    pub fn holds_history(&self, part: &PartKey, password: u64) -> bool {
        let files = self.files.try_lock();
        files.is_ok_and(|files| files.history.contains_key(&(part.clone(), password)))
    }

    /// Where the sessions are.
    pub fn store(&self) -> Option<Store> {
        self.store.clone()
    }

    /// Lets go of the session, for the window that takes its place.
    pub fn release(&mut self) {
        self.finish_writing();
        self.claim = None;
        self.released = true;
        self.listener = None;
    }

    /// Launches no longer hand their files to this window: those that did
    /// and were not opened yet.
    pub fn stop_listening(&mut self) -> Vec<nex_session::instance::Request> {
        let mut came = std::mem::take(&mut self.arrived);
        came.extend(self.listener.take().iter().flat_map(|l| l.take()));
        came
    }

    /// Where the session `id` is stored, if it is this window's to write.
    pub fn store_of(&self, id: &str) -> Option<&Store> {
        let claim = self.claim.as_ref()?;
        self.store.as_ref().filter(|_| claim.id == id)
    }

    /// The session is this window's to write from now on, if it could not be
    /// at the start: the drive with the settings was away.
    fn claim_late(&mut self, id: &str) {
        if let (Some(store), None, false) = (&self.store, &self.claim, self.released) {
            self.claim = store.claim(id);
        }
    }

    pub fn save(&mut self, unwritten: Unwritten) -> bool {
        self.claim_late(&unwritten.session.id);
        match (&self.store, &self.claim) {
            (Some(store), Some(claim)) if claim.id == unwritten.session.id => {
                unwritten.store(store, &self.files)
            }
            _ => false,
        }
    }

    /// Puts the texts together and writes the session, both on another
    /// thread: a large unsaved document takes a while, and the window goes
    /// on meanwhile. False when the session is not this window's to write.
    pub fn save_aside(&mut self, unwritten: Unwritten) -> bool {
        // two writes at once would share the temporary file
        self.finish_writing();
        self.claim_late(&unwritten.session.id);
        let store = match (&self.store, &self.claim) {
            (Some(store), Some(claim)) if claim.id == unwritten.session.id => store.clone(),
            _ => return false,
        };
        let files = self.files.clone();
        let thread = std::thread::Builder::new().name("session".into());
        let begun = thread.spawn(move || {
            let begun = std::time::Instant::now();
            let ok = unwritten.store(&store, &files);
            Written {
                ok,
                seconds: begun.elapsed().as_secs_f64(),
            }
        });
        self.writing = begun.ok();
        self.writing.is_some()
    }

    /// How the write of [`SessionHost::save_aside`] went, once it ended.
    pub fn written(&mut self) -> Option<Written> {
        match &self.writing {
            Some(w) if w.is_finished() => self.finish_writing(),
            _ => None,
        }
    }

    /// Waits for the write of [`SessionHost::save_aside`], if one is
    /// underway, and tells how it went.
    pub fn finish_writing(&mut self) -> Option<Written> {
        let failed = Written {
            ok: false,
            seconds: 0.0,
        };
        Some(self.writing.take()?.join().unwrap_or(failed))
    }
}

fn start_listener(app: &mut App, ctx: &egui::Context) {
    let Some(dir) = nex_session::store::config_dir() else {
        return;
    };
    let ctx = ctx.clone();
    app.session.desktop.listener = Listener::try_start(&dir, move || ctx.request_repaint());
}

/// Called once when the program starts, before the command line files are
/// opened: brings back the session of this window and the other windows of
/// the last run.
pub fn startup(app: &mut App, ctx: &egui::Context, launch: &Launch) {
    app.session.desktop.listen = !launch.multi_inst;
    if launch.no_session {
        app.session.persist = false;
    } else if let Some(store) = Store::open_default() {
        let mut locked = launch.is_plain() && !store.locked().is_empty();
        let wanted = match &launch.session {
            Some(id) => match store.load(id) {
                // it keeps its texts: this window goes on as another one
                Some(s) if store.is_locked(&s) => {
                    locked = true;
                    None
                }
                Some(s) => Some(s),
                None => nex_session::is_valid_id(id).then(|| nex_session::Session::new(id.clone())),
            },
            // Preferences > Backup: "Remember current session for next launch"
            None if launch.new_window || !crate::file_prefs::remember_session(app) => None,
            None => store.previous(),
        };
        match wanted.and_then(|s| store.claim(&s.id).map(|c| (s, c))) {
            Some((session, claim)) => {
                crate::session::restore_folders(app, &session);
                let edits = crate::huge_view::kept::find(app, &store, &session);
                let restored = crate::crash::part("restoring the session", || {
                    crate::session::apply(app, &session);
                });
                if restored.is_some() {
                    app.session.id = session.id.clone();
                    app.session.desktop.claim = Some(claim);
                    tell_unreadable(app, &store, &session);
                    crate::huge_view::kept::opened(app, ctx, edits, &session);
                } else {
                    // what came back goes on as another session: the stored
                    // one keeps the text of the rest
                    let id = crate::session::new_id();
                    app.session.desktop.claim = store.claim(&id);
                    app.session.id = id;
                    let kept = store.set_aside(&session.id);
                    app.dialogs.message(
                        "Session",
                        format!(
                            "The last session could not be opened completely. It was kept as \"{}\".",
                            kept.display()
                        ),
                    );
                }
            }
            None => {
                let id = crate::session::new_id();
                app.session.desktop.claim = store.claim(&id);
                app.session.id = id;
            }
        }
        if launch.is_plain() {
            for other in store.others_to_reopen(&app.session.id) {
                reopen(&other.id);
            }
        }
        if locked {
            app.dialogs
                .message("Session", crate::vault::locked_message(store.dir()));
        }
        if launch.is_plain() {
            let store = store.clone();
            let _ = std::thread::Builder::new()
                .name("closed sessions".into())
                .spawn(move || store.seal_closed());
        }
        app.session.desktop.store = Some(store);
    }
    if app.session.desktop.listen {
        start_listener(app, ctx);
    }
}

/// Says which unsaved texts of the session could not be read.
fn tell_unreadable(app: &mut App, store: &Store, session: &nex_session::Session) {
    let lost = session.tabs.iter().filter(|t| t.text.is_none());
    // the session keeps those that a later start may read
    let mut later = Vec::new();
    let lines: Vec<String> = lost
        .filter_map(|t| {
            let name = t.name.as_ref().unwrap_or(&t.untitled);
            let file = t.text_file.as_ref()?;
            let away = store.is_out_of_reach(&session.id, file);
            let kept = match away {
                true => None,
                false => store.set_text_aside(&session.id, file),
            };
            Some(match kept {
                Some(kept) => format!("{name} (kept as \"{}\")", kept.display()),
                None if away || store.holds(&session.id, file) => {
                    later.push(t.clone());
                    format!("{name} (its drive fails: the next start tries again)")
                }
                None => name.clone(),
            })
        })
        .collect();
    for t in later {
        crate::session::wait_for_text(app, t);
    }
    if !lines.is_empty() {
        app.dialogs.message(
            "Session",
            format!(
                "The unsaved text of these documents could not be read:\n{}",
                lines.join("\n")
            ),
        );
    }
}

/// Leaves a program that was started to itself. Elsewhere than on Windows
/// somebody has to take note of its end, or the system keeps an entry of it
/// for as long as NotepadEX runs.
pub fn let_go(child: std::process::Child) {
    #[cfg(unix)]
    {
        let mut child = child;
        // without a thread the entry stays, and nothing else is wrong
        let _ = std::thread::Builder::new()
            .name("started program".into())
            .stack_size(64 * 1024)
            .spawn(move || child.wait());
    }
    #[cfg(not(unix))]
    drop(child);
}

/// Starts NotepadEX again with what a launch handed over.
pub fn launch_for(request: &nex_session::instance::Request) {
    if crate::outside::kept_in("new window", &request.files.join("|")) {
        return;
    }
    if let Ok(exe) = crate::appimage::program() {
        let mut command = std::process::Command::new(exe);
        command.args(&request.switches);
        if request.add_folders {
            command.arg("-openFoldersAsWorkspace");
        }
        command.args(&request.files);
        let _ = crate::vault::start_window(&mut command).map(let_go);
    }
}

/// Opens a stored session in a window of its own.
pub fn reopen(id: &str) {
    open_session(id, false);
}

/// The same, because this window failed (crate::crash).
pub fn start_again(id: &str) {
    open_session(id, true);
}

fn open_session(id: &str, failed: bool) {
    if crate::outside::kept_in("new window", id) {
        return;
    }
    if let Ok(exe) = crate::appimage::program() {
        let mut command = std::process::Command::new(exe);
        command.arg("--session").arg(id);
        if failed {
            crate::relaunch::mark(&mut command);
        }
        let _ = crate::vault::start_window(&mut command).map(let_go);
    }
}

/// Called every pass, also while the window is minimized or in the tray and
/// has no frames (`App::logic`), after `tray::poll`, which would hide it
/// again: another launch handed something over, so the window comes to the
/// front, as in Notepad++. [`poll`] opens the files in the frame that follows.
pub fn arrivals(app: &mut App, ctx: &egui::Context) {
    let host = &mut app.session.desktop;
    let came = host.listener.as_ref().map(|l| l.take()).unwrap_or_default();
    if came.is_empty() {
        return;
    }
    host.arrived.extend(came);
    crate::tray::restore(app, ctx);
    ctx.request_repaint();
}

/// Called once per frame: opens what other launches handed over and keeps
/// the session stored.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    for request in std::mem::take(&mut app.session.desktop.arrived) {
        crate::cmdline::handed_over(app, request);
    }
    // The window that listened quit: this one takes over, unless it closes.
    let gone = crate::leaving::gone(app);
    let host = &mut app.session.desktop;
    if host.listen && !gone && host.listener.is_none() {
        let now = ctx.input(|i| i.time);
        if now >= host.next_listen_try {
            host.next_listen_try = now + 2.0;
            start_listener(app, ctx);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }
    crate::undo_history::frame(app, ctx);
    crate::session::autosave(app, ctx);
}

/// Another window of NotepadEX is open.
pub fn other_windows_running(app: &App) -> bool {
    app.session
        .desktop
        .store
        .as_ref()
        .is_some_and(|s| s.other_window_running(&app.session.id))
}

/// The window is closing. Returns true when it may close without asking
/// about unsaved documents, because the session keeps them: the last
/// window comes back at the next launch with all of them. A window closed
/// while others stay open leaves the session (it is kept, closed, for the
/// session list), so its unsaved documents are asked about as usual.
pub fn closing(app: &mut App, asked: bool) -> bool {
    if !app.session.persist {
        return false;
    }
    // an older state must not be written over what is decided here
    crate::session::finish_writing(app);
    let others = match &app.session.desktop.store {
        Some(store) => store.other_window_running(&app.session.id),
        None => return false,
    };
    if !others {
        // without the snapshot (Preferences > Backup) unsaved documents are
        // asked about
        let stored = crate::session::write(app, true);
        // the changes of a huge file are kept for a crash, but they are lost
        // when another program changes the file before the next start: they
        // are asked about
        let huge = app
            .tabs
            .iter()
            .any(|t| t.doc.is_outside() && t.doc.is_dirty());
        return stored && crate::file_prefs::snapshot_mode(app) && !huge;
    }
    if !asked && app.tabs.iter().any(|t| t.doc.is_dirty()) {
        return false;
    }
    // No device opens this session on its own any more.
    crate::cloud::close_session(app);
    if crate::session::is_empty(app) {
        if let Some(store) = &app.session.desktop.store {
            store.remove(&app.session.id);
        }
    } else {
        // text that still waits for its password is asked for at the next
        // launch: nobody would find it in a closed session
        let waits = crate::session::waits_for_password(app);
        crate::session::write(app, waits);
    }
    true
}

/// Opens a file, folder or URL with the program the system picks for it
/// (Open in Default Viewer, Search on Internet, the help links).
pub fn open_with_system(target: &str) -> std::io::Result<()> {
    if crate::outside::kept_in("open", target) {
        return Ok(());
    }
    if is_web_address(target) {
        // The default browser, through the system's own call for it
        // (ShellExecute on Windows). Not through cmd, where `&` ends the
        // command and cut every address with a query at its first
        // parameter.
        return webbrowser::open(target);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // Without a console window flashing up.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Quoted for cmd, so `&` and spaces in a path stay in it.
        return std::process::Command::new("cmd")
            .raw_arg(format!("/C start \"\" \"{target}\""))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ());
    }
    #[allow(unreachable_code)]
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    command.arg(target).spawn().map(let_go)
}

/// The system's alert sound, as Notepad++'s `MessageBeep`: the default
/// sound on Windows, the alert sound on macOS, the desktop's bell on Linux
/// (through libcanberra, when it is installed).
pub fn beep() {
    if crate::outside::kept_in("beep", "") {
        return;
    }
    #[cfg(windows)]
    {
        // MB_OK: the "Default Beep" of the sound scheme
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(0);
        }
    }
    #[cfg(not(windows))]
    {
        let mut command = if cfg!(target_os = "macos") {
            let mut c = std::process::Command::new("osascript");
            c.args(["-e", "beep"]);
            c
        } else {
            let mut c = std::process::Command::new("canberra-gtk-play");
            c.args(["--id", "bell", "--description", "NotepadEX"]);
            c
        };
        let _ = command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(let_go);
    }
}

/// Plays `tones` (hertz and milliseconds, 0 hertz is silence) one after the
/// other. Tones that are still waiting give way to new ones.
pub fn tones(tones: &[(f32, u32)]) {
    use nex_speech::speaker::{Speaker, Stop};
    use std::sync::mpsc::{channel, Sender};
    use std::time::{Duration, Instant};
    static PLAYER: std::sync::OnceLock<Sender<Vec<(f32, u32)>>> = std::sync::OnceLock::new();
    if crate::outside::kept_in("tones", &format!("{tones:?}")) {
        return;
    }
    let play = |tones: &[(f32, u32)]| -> Result<(), String> {
        let mut speaker = Speaker::open(&Stop::default())?;
        let wave = crate::line_notes::wave(tones, speaker.rate);
        let both: Vec<f32> = wave.iter().flat_map(|s| [*s, *s]).collect();
        speaker.write(&both)?;
        speaker.end();
        // a player that hangs is not waited for
        let most = Duration::from_millis(1500)
            + Duration::from_secs_f32(wave.len() as f32 / speaker.rate as f32);
        let began = Instant::now();
        while !speaker.done() && began.elapsed() < most {
            std::thread::sleep(Duration::from_millis(10));
        }
        // what the device has taken is not heard yet
        std::thread::sleep(Duration::from_millis(100));
        Ok(())
    };
    let player = PLAYER.get_or_init(|| {
        let (send, asked) = channel::<Vec<(f32, u32)>>();
        std::thread::spawn(move || {
            while let Ok(first) = asked.recv() {
                let tones = asked.try_iter().last().unwrap_or(first);
                // (a computer without loudspeakers has no sounds)
                let _ = play(&tones);
            }
        });
        send
    });
    let _ = player.send(tones.to_vec());
}

/// True for an address a browser opens (`https://...`, `mailto:...`).
fn is_web_address(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "ftp://"]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// Opens `url` in the default browser.
pub fn open_url(_ctx: &egui::Context, url: &str) -> std::io::Result<()> {
    open_with_system(url)
}

/// File > Open Containing Folder > Explorer: the system's file manager,
/// with the file selected where it can do that.
pub fn reveal_in_file_manager(path: &std::path::Path) -> std::io::Result<()> {
    if crate::outside::kept_in("reveal", &path.display().to_string()) {
        return Ok(());
    }
    if cfg!(target_os = "windows") {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .map(let_go)
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(let_go)
    } else {
        let dir = if crate::drives::is_dir(path) == Some(true) {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        open_with_system(&dir.display().to_string())
    }
}

/// File > Open Containing Folder > cmd / PowerShell: a terminal in `dir`.
/// Other systems open their own terminal there.
pub fn open_terminal(dir: &std::path::Path, powershell: bool) -> std::io::Result<()> {
    use std::process::Command;
    if crate::outside::kept_in("terminal", &dir.display().to_string()) {
        return Ok(());
    }
    crate::drives::check(dir).map_err(std::io::Error::other)?;
    if cfg!(target_os = "windows") {
        let program = if powershell { "powershell" } else { "cmd" };
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", program]);
        return c.current_dir(dir).spawn().map(let_go);
    }
    if cfg!(target_os = "macos") {
        return Command::new("open")
            .args(["-a", "Terminal"])
            .arg(dir)
            .spawn()
            .map(let_go);
    }
    if powershell {
        if let Ok(child) = Command::new("pwsh").current_dir(dir).spawn() {
            let_go(child);
            return Ok(());
        }
    }
    let mut last = std::io::Error::other("no terminal emulator found");
    for term in [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "alacritty",
        "kitty",
        "xterm",
    ] {
        match Command::new(term).current_dir(dir).spawn() {
            Ok(child) => {
                let_go(child);
                return Ok(());
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Moves a file to the system's recycle bin / trash.
pub fn move_to_trash(path: &std::path::Path) -> std::io::Result<()> {
    use std::process::Command;
    if crate::outside::kept_in("trash", &path.display().to_string()) {
        return std::fs::remove_file(path);
    }
    let status = if cfg!(target_os = "windows") {
        let script = format!(
            "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile('{}','OnlyErrorDialogs','SendToRecycleBin')",
            path.display().to_string().replace('\'', "''")
        );
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .status()?
    } else if cfg!(target_os = "macos") {
        let script = format!(
            "tell application \"Finder\" to delete POSIX file \"{}\"",
            path.display().to_string().replace('"', "\\\"")
        );
        Command::new("osascript").args(["-e", &script]).status()?
    } else {
        match Command::new("gio").arg("trash").arg(path).status() {
            Ok(s) => s,
            Err(_) => Command::new("trash-put").arg(path).status()?,
        }
    };
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            "the file could not be moved to the trash",
        ))
    }
}

/// The local time zone's offset from UTC in seconds, as the system has it
/// now (daylight saving time included).
pub fn utc_offset_secs() -> i64 {
    #[cfg(windows)]
    {
        windows_utc_offset_secs()
    }
    #[cfg(not(windows))]
    {
        unix_utc_offset_secs()
    }
}

/// `GetTimeZoneInformation`: the bias of the time zone, plus the daylight
/// or standard bias in force. Asked each time, so that a change of daylight
/// saving time or of the time zone shows at once, as `GetLocalTime` does
/// for Notepad++.
#[cfg(windows)]
fn windows_utc_offset_secs() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    const TIME_ZONE_ID_STANDARD: u32 = 1;
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    // SAFETY: a plain C struct that the call fills in.
    let mut tzi: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    let kind = unsafe { GetTimeZoneInformation(&mut tzi) };
    let bias = match kind {
        TIME_ZONE_ID_STANDARD => tzi.Bias + tzi.StandardBias,
        TIME_ZONE_ID_DAYLIGHT => tzi.Bias + tzi.DaylightBias,
        // TIME_ZONE_ID_UNKNOWN: no daylight saving time
        0 => tzi.Bias,
        _ => return 0,
    };
    // the bias is UTC minus local time, in minutes
    -i64::from(bias) * 60
}

/// `date +%z` ("+0100"), asked again at most once a minute.
#[cfg(not(windows))]
fn unix_utc_offset_secs() -> i64 {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(std::time::Instant, i64)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, offset)) = *cache {
        if at.elapsed() < std::time::Duration::from_secs(60) {
            return offset;
        }
    }
    let offset = std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| parse_utc_offset(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or(0);
    *cache = Some((std::time::Instant::now(), offset));
    offset
}

/// "+0100" / "-0530" in seconds.
#[cfg_attr(windows, allow(dead_code))]
fn parse_utc_offset(s: &str) -> Option<i64> {
    let s = s.trim();
    let sign = if s.starts_with('-') { -1 } else { 1 };
    let digits = s.trim_start_matches(['+', '-']);
    let h: i64 = digits.get(0..2)?.parse().ok()?;
    let m: i64 = digits.get(2..4)?.parse().ok()?;
    Some(sign * (h * 3600 + m * 60))
}

thread_local! {
    static SPECIAL_PASTE: std::cell::RefCell<Option<Option<String>>> = const { std::cell::RefCell::new(None) };
}

/// Edit > Paste Special > Paste HTML / RTF Content: reads that flavour of
/// the clipboard; [`take_special_paste`] hands it over.
pub fn request_special_paste(_ctx: &egui::Context, html: bool) {
    if crate::outside::kept_in("read clipboard", if html { "html" } else { "rtf" }) {
        SPECIAL_PASTE.with(|p| *p.borrow_mut() = Some(None));
        return;
    }
    let content = arboard::Clipboard::new().ok().and_then(|mut c| {
        if html {
            c.get().html().ok()
        } else {
            rtf_from_clipboard(&mut c)
        }
    });
    SPECIAL_PASTE.with(|p| *p.borrow_mut() = Some(content));
}

/// RTF is a flavour arboard does not read; on Linux the X11 / Wayland
/// tools can, elsewhere it is not offered.
fn rtf_from_clipboard(_c: &mut arboard::Clipboard) -> Option<String> {
    if cfg!(target_os = "linux") {
        for (program, args) in [
            ("wl-paste", &["--type", "text/rtf"][..]),
            (
                "xclip",
                &["-selection", "clipboard", "-o", "-t", "text/rtf"][..],
            ),
        ] {
            if let Ok(out) = std::process::Command::new(program).args(args).output() {
                if out.status.success() && !out.stdout.is_empty() {
                    return Some(String::from_utf8_lossy(&out.stdout).into_owned());
                }
            }
        }
    }
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("osascript")
            .args(["-e", "the clipboard as «class RTF »"])
            .output()
            .ok()?;
        // «data RTF 7B5C...»: hex
        let s = String::from_utf8_lossy(&out.stdout);
        let hex = s.trim().strip_prefix("«data RTF ")?.strip_suffix('»')?;
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
            .collect();
        return Some(String::from_utf8_lossy(&bytes).into_owned());
    }
    if cfg!(target_os = "windows") {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::GetData('Rich Text Format')",
            ])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).into_owned();
        return (!s.trim().is_empty()).then_some(s);
    }
    None
}

/// Puts `text` on the clipboard with its rich flavours: RTF ("Rich Text
/// Format") and HTML (Windows' "HTML Format", `text/html` elsewhere), as
/// NppExport's Copy RTF / HTML / all formats to clipboard do, so a word
/// processor or a mail pastes the colours.
pub fn copy_formats(ctx: &egui::Context, text: &str, rtf: Option<&str>, html: Option<&str>) {
    if crate::outside::kept_in("copy formats", text) || !copy_formats_native(text, rtf, html) {
        ctx.copy_text(text.to_string());
    }
}

/// Puts a password or key on the clipboard, marked so that the system's
/// clipboard history, its cloud clipboard and clipboard managers leave it
/// out. False when that cannot be done here: it is copied as usual then.
pub fn copy_secret(text: &str) -> bool {
    !crate::outside::kept_in("copy secret", text) && copy_secret_native(text)
}

#[cfg(windows)]
fn copy_secret_native(text: &str) -> bool {
    // SAFETY: as in `copy_formats_native`
    unsafe { win_clipboard::set(text, None, None, true) }
}

#[cfg(target_os = "macos")]
fn copy_secret_native(text: &str) -> bool {
    set_html(text, None, true)
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn copy_secret_native(text: &str) -> bool {
    // Wayland takes the clipboard from the window that has the keys, which
    // arboard has none of
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty()) {
        return false;
    }
    set_html(text, None, true)
}

#[cfg(windows)]
fn copy_formats_native(text: &str, rtf: Option<&str>, html: Option<&str>) -> bool {
    // SAFETY: the clipboard is opened, filled with memory it then owns,
    // and closed again.
    unsafe { win_clipboard::set(text, rtf, html, crate::conceal::is_secret(text)) }
}

/// HTML with its text, or the text alone, marked as [`copy_secret`] does
/// when it is `private`.
#[cfg(not(windows))]
fn set_html(text: &str, html: Option<&str>, private: bool) -> bool {
    #[cfg(target_os = "macos")]
    use arboard::SetExtApple as _;
    #[cfg(not(target_os = "macos"))]
    use arboard::SetExtLinux as _;
    arboard::Clipboard::new()
        .and_then(|mut c| {
            let mut set = c.set();
            if private {
                set = set.exclude_from_history();
            }
            match html {
                Some(h) => set.html(
                    crate::bundled_plugins::html_document(h),
                    Some(text.to_string()),
                ),
                None => set.text(text),
            }
        })
        .is_ok()
}

#[cfg(target_os = "macos")]
fn copy_formats_native(text: &str, rtf: Option<&str>, html: Option<&str>) -> bool {
    use std::io::Write;
    // (AppleScript cannot mark what it copies)
    let private = crate::conceal::is_secret(text);
    if rtf.is_none() || private {
        return set_html(text, html, private);
    }
    // AppleScript sets several flavours at once from a record; the data
    // goes as hex so nothing needs quoting
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<String>();
    let mut items = vec![format!("«class utf8»:«data utf8{}»", hex(text.as_bytes()))];
    if let Some(r) = rtf {
        items.push(format!("«class RTF »:«data RTF {}»", hex(r.as_bytes())));
    }
    if let Some(h) = html {
        let doc = crate::bundled_plugins::html_document(h);
        items.push(format!("«class HTML»:«data HTML{}»", hex(doc.as_bytes())));
    }
    let script = format!("set the clipboard to {{{}}}", items.join(", "));
    let Ok(mut child) = std::process::Command::new("osascript")
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .spawn()
    else {
        return false;
    };
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut i| i.write_all(script.as_bytes()).is_ok());
    wrote && child.wait().is_ok_and(|s| s.success())
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn copy_formats_native(text: &str, rtf: Option<&str>, html: Option<&str>) -> bool {
    // X11 and Wayland: arboard serves HTML with its text; RTF alone goes
    // through wl-copy or xclip, which take one flavour
    let private = crate::conceal::is_secret(text);
    if html.is_some() {
        return set_html(text, html, private);
    }
    // (they cannot mark what they copy: the text alone is copied then)
    let Some(r) = rtf.filter(|_| !private) else {
        return false;
    };
    use std::io::Write;
    for (program, args) in [
        ("wl-copy", &["--type", "text/rtf"][..]),
        ("xclip", &["-selection", "clipboard", "-t", "text/rtf"][..]),
    ] {
        let Ok(mut child) = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            continue;
        };
        let wrote = child
            .stdin
            .take()
            .is_some_and(|mut i| i.write_all(r.as_bytes()).is_ok());
        if wrote && child.wait().is_ok_and(|s| s.success()) {
            return true;
        }
    }
    false
}

/// The Windows clipboard, written with its API: arboard empties it for
/// each flavour, and has no RTF.
#[cfg(windows)]
mod win_clipboard {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };

    /// `CF_UNICODETEXT`.
    const CF_UNICODETEXT: u32 = 13;

    /// Hands `bytes` to the clipboard as `format`.
    unsafe fn put(format: u32, bytes: &[u8]) -> bool {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if mem.is_null() {
            return false;
        }
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            GlobalFree(mem);
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(mem);
        if SetClipboardData(format, mem as _).is_null() {
            // not taken: still ours
            GlobalFree(mem);
            return false;
        }
        true
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Tells Windows to keep what is on the clipboard out of its history
    /// and off the user's other devices, and clipboard managers to leave it
    /// alone.
    unsafe fn put_private() -> bool {
        let mut ok = true;
        for name in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
        ] {
            let format = RegisterClipboardFormatW(wide(name).as_ptr());
            ok &= format != 0 && put(format, &0u32.to_le_bytes());
        }
        ok
    }

    pub unsafe fn set(text: &str, rtf: Option<&str>, html: Option<&str>, private: bool) -> bool {
        // another program may hold it for a moment
        let mut open = false;
        for _ in 0..10 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                open = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !open {
            return false;
        }
        EmptyClipboard();
        // before the text: whoever sees that knows it is private
        let marked = !private || put_private();
        let units: Vec<u8> = wide(text).iter().flat_map(|u| u.to_le_bytes()).collect();
        let mut ok = put(CF_UNICODETEXT, &units);
        if let Some(r) = rtf {
            let format = RegisterClipboardFormatW(wide("Rich Text Format").as_ptr());
            let mut bytes = r.as_bytes().to_vec();
            bytes.push(0);
            ok &= format != 0 && put(format, &bytes);
        }
        if let Some(h) = html {
            let format = RegisterClipboardFormatW(wide("HTML Format").as_ptr());
            let mut bytes = crate::bundled_plugins::cf_html(h).into_bytes();
            bytes.push(0);
            ok &= format != 0 && put(format, &bytes);
        }
        CloseClipboard();
        ok && marked
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;

        #[test]
        fn secrets_are_marked_for_the_history() {
            for (private, text) in [(true, "FAKE_SECRET1"), (false, "words")] {
                // SAFETY: strings with their ends, as in `set`.
                unsafe {
                    assert!(set(text, None, None, private));
                    for name in [
                        "ExcludeClipboardContentFromMonitorProcessing",
                        "CanIncludeInClipboardHistory",
                        "CanUploadToCloudClipboard",
                    ] {
                        let format = RegisterClipboardFormatW(wide(name).as_ptr());
                        let there = IsClipboardFormatAvailable(format) != 0;
                        assert_eq!(there, private, "{name}");
                    }
                    assert!(IsClipboardFormatAvailable(CF_UNICODETEXT) != 0);
                }
            }
        }
    }
}

/// The clipboard's text (View > Compare with Clipboard).
pub fn clipboard_text() -> Option<String> {
    if crate::outside::kept_in("read clipboard", "text") {
        return None;
    }
    arboard::Clipboard::new()
        .ok()?
        .get_text()
        .ok()
        .filter(|t| !t.is_empty())
}

pub fn take_special_paste() -> Option<Option<String>> {
    SPECIAL_PASTE.with(|p| p.borrow_mut().take())
}

/// Preferences > File Association: makes NotepadEX open files of `ext`
/// (".txt") for this user, or gives them back.
pub fn associate(ext: &str, register: bool) -> Result<(), String> {
    if crate::outside::kept_in("associate", ext) {
        return Ok(());
    }
    #[cfg(windows)]
    {
        windows_associate(ext, register)
    }
    #[cfg(target_os = "linux")]
    {
        linux_associate(ext, register)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (ext, register);
        Err("File types are associated in the system settings on this platform.".into())
    }
}

#[cfg(windows)]
fn reg(args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The default value of a key of the registry.
#[cfg(windows)]
fn reg_default(key: &str) -> Option<String> {
    let out = reg(&["query", key, "/ve"]).ok()?;
    let line = out.lines().find(|l| l.contains("REG_SZ"))?;
    Some(line.split("REG_SZ").nth(1)?.trim().to_string())
}

/// Gives the extensions registered by a version before the icons of file
/// types their icons, once: that version had one file type for all of them,
/// with the icon of the program (",0").
#[cfg(windows)]
pub fn update_association_icons(registered: Vec<String>) {
    if registered.is_empty() || crate::outside::kept_in("associate", "icons") {
        return;
    }
    std::thread::spawn(move || {
        let old = crate::file_type_icons::PROG_ID;
        let icon = reg_default(&format!(r"HKCU\Software\Classes\{old}\DefaultIcon"));
        if !icon.is_some_and(|i| i.ends_with(",0")) {
            return;
        }
        for ext in &registered {
            let current = reg_default(&format!(r"HKCU\Software\Classes\{ext}"));
            if current.as_deref() == Some(old) {
                let _ = windows_associate(ext, true);
            }
        }
        // also when no extension has the general type any more
        if let Ok(exe) = std::env::current_exe() {
            let _ = reg(&[
                "add",
                &format!(r"HKCU\Software\Classes\{old}\DefaultIcon"),
                "/ve",
                "/d",
                &format!(
                    "{},-{}",
                    exe.display(),
                    crate::file_type_icons::DEFAULT_ICON
                ),
                "/f",
            ]);
        }
    });
}

/// Takes NotepadEX out of what Explorer remembers for this user about the
/// files that run when they are opened. The installer offered it for them in
/// earlier versions; an update removes that for the computer, but not
/// Explorer's own copy. Who chose NotepadEX for such files keeps it.
#[cfg(windows)]
pub fn leave_scripts_to_windows() {
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ,
    };
    if crate::outside::kept_in("associate", "scripts") {
        return;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    for (ext, prog_id) in crate::file_type_icons::no_longer_offered() {
        let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{ext}");
        let (choice, name) = (wide(&format!(r"{key}\UserChoice")), wide("ProgId"));
        let mut chosen = [0u16; 128];
        let mut size = std::mem::size_of_val(&chosen) as u32;
        // SAFETY: the names end in a zero, and `size` is that of `chosen` in
        // bytes.
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                choice.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                chosen.as_mut_ptr().cast(),
                &mut size,
            )
        };
        let end = chosen.iter().position(|c| *c == 0).unwrap_or(0);
        if read == 0 && String::from_utf16_lossy(&chosen[..end]) == prog_id {
            continue;
        }
        let (offers, value) = (wide(&format!(r"{key}\OpenWithProgids")), wide(&prog_id));
        // SAFETY: both names end in a zero. Mostly there is no such value,
        // which is fine.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, offers.as_ptr(), value.as_ptr()) };
    }
}

/// As Notepad++ does under HKEY_CLASSES_ROOT, for this user
/// (HKCU\Software\Classes, no administrator needed): the extension's file
/// type becomes NotepadEX's ([`crate::file_type_icons`]), the one before is
/// kept in "NotepadEX_backup" and put back when the extension is unregistered.
#[cfg(windows)]
fn windows_associate(ext: &str, register: bool) -> Result<(), String> {
    let key = format!(r"HKCU\Software\Classes\{ext}");
    let current = reg_default(&key);
    if register {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = format!("\"{}\" \"%1\"", exe.display());
        let kind = crate::file_type_icons::of(ext);
        let prog_id = kind.prog_id();
        let prog = format!(r"HKCU\Software\Classes\{prog_id}");
        reg(&["add", &prog, "/ve", "/d", kind.name, "/f"])?;
        reg(&[
            "add",
            &format!(r"{prog}\DefaultIcon"),
            "/ve",
            "/d",
            &format!("{},-{}", exe.display(), kind.icon),
            "/f",
        ])?;
        reg(&[
            "add",
            &format!(r"{prog}\shell\open\command"),
            "/ve",
            "/d",
            &command,
            "/f",
        ])?;
        if let Some(old) = current.filter(|c| !c.is_empty() && !crate::file_type_icons::is_ours(c))
        {
            reg(&["add", &key, "/v", "NotepadEX_backup", "/d", &old, "/f"])?;
        }
        reg(&["add", &key, "/ve", "/d", &prog_id, "/f"])?;
    } else {
        let backup = reg(&["query", &key, "/v", "NotepadEX_backup"])
            .ok()
            .and_then(|out| {
                out.lines()
                    .find(|l| l.contains("REG_SZ"))
                    .and_then(|l| l.split("REG_SZ").nth(1))
                    .map(|v| v.trim().to_string())
            });
        match backup {
            Some(old) => {
                reg(&["add", &key, "/ve", "/d", &old, "/f"])?;
                let _ = reg(&["delete", &key, "/v", "NotepadEX_backup", "/f"]);
            }
            None if current
                .as_deref()
                .is_some_and(crate::file_type_icons::is_ours) =>
            {
                let _ = reg(&["delete", &key, "/ve", "/f"]);
            }
            None => {}
        }
    }
    // Explorer picks the change up
    let _ = std::process::Command::new("ie4uinit.exe")
        .arg("-show")
        .spawn();
    Ok(())
}

/// The MIME type the shared MIME database gives files of `ext`.
#[cfg(target_os = "linux")]
fn mime_type_of(ext: &str) -> Option<String> {
    let pattern = format!("*{}", ext.to_lowercase());
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    {
        dirs.push(home);
    }
    let system =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(
        system
            .split(':')
            .filter(|d| !d.is_empty())
            .map(PathBuf::from),
    );
    let mut best: Option<(u32, String)> = None;
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(dir.join("mime/globs2")) else {
            continue;
        };
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut parts = line.split(':');
            let (Some(weight), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if glob.eq_ignore_ascii_case(&pattern) {
                let w = weight.parse().unwrap_or(50);
                if best.as_ref().is_none_or(|(b, _)| w > *b) {
                    best = Some((w, mime.to_string()));
                }
            }
        }
    }
    best.map(|(_, m)| m)
}

/// Sets (or removes) NotepadEX as the default application of the
/// extension's MIME type in `~/.config/mimeapps.list`.
#[cfg(target_os = "linux")]
fn linux_associate(ext: &str, register: bool) -> Result<(), String> {
    let mime =
        mime_type_of(ext).ok_or_else(|| format!("The system knows no file type for {ext}."))?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or("No home folder")?;
    let file = config.join("mimeapps.list");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let updated = crate::file_prefs::set_mime_default(&text, &mime, "notepadex.desktop", register);
    std::fs::create_dir_all(&config).map_err(|e| e.to_string())?;
    nex_core::safe_write::write(&file, updated).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    /// Programs that ended are not kept as dead entries.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_started_program_is_let_go() {
        let child = std::process::Command::new("true").spawn().unwrap();
        let entry = std::path::PathBuf::from(format!("/proc/{}", child.id()));
        super::let_go(child);
        let began = std::time::Instant::now();
        while entry.exists() {
            assert!(began.elapsed().as_secs() < 20, "{} stays", entry.display());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    use super::*;

    #[test]
    fn utc_offsets_parse() {
        assert_eq!(parse_utc_offset("+0100\n"), Some(3600));
        assert_eq!(parse_utc_offset("-0530"), Some(-(5 * 3600 + 30 * 60)));
        assert_eq!(parse_utc_offset("+0000"), Some(0));
        assert_eq!(parse_utc_offset(""), None);
    }

    #[test]
    fn diff_takes_two_files_and_keeps_the_window_its_own() {
        let args = ["--diff", "old.txt", "new.txt", "other.txt"].map(std::ffi::OsString::from);
        let l = Launch::parse(args);
        let (old, new) = l.diff.clone().unwrap();
        assert!(old.ends_with("old.txt") && old.is_absolute());
        assert!(new.ends_with("new.txt"));
        assert_eq!(l.files.len(), 1);
        assert!(!l.hand_over());
        let l = Launch::parse(["-compare", "a", "b"].map(std::ffi::OsString::from));
        assert!(l.diff.is_some() && l.files.is_empty());
    }

    #[test]
    fn merge_takes_four_files() {
        let args = ["--wait", "--merge", "o", "t", "", "r", "x"].map(std::ffi::OsString::from);
        let l = Launch::parse(args);
        let m = l.merge.clone().unwrap();
        assert!(m.ours.ends_with("o") && m.theirs.ends_with("t") && m.result.ends_with("r"));
        assert!(m.ours.is_absolute() && m.base.as_os_str().is_empty());
        assert!(l.wait && l.no_session && !l.hand_over());
        assert_eq!(l.files.len(), 1);
        let l = Launch::parse(["--merge", "o", "t"].map(std::ffi::OsString::from));
        assert!(l.merge.is_some_and(|m| m.result.as_os_str().is_empty()));
    }
}
