//! Closing: the window goes first, and the program ends a little later.
//!
//! 1. [`begin`]: the window is asked to close, and nothing is to be asked.
//!    Its windows leave the screen, and other launches and windows no longer
//!    hand it anything.
//! 2. What the next start reads is stored: settings, session, terminals.
//!    Should that fail, the window comes back ([`frame`]) and asks.
//! 3. [`stored`]: the session is let go.
//! 4. Plugins end and the last changes go to the cloud, until [`worked`].
//! 5. Files on their way to a server get there (crate::sftp has a mark for
//!    that), and language servers, kernels and containers end.
//!
//! NotepadEX can be started again at any time meanwhile, as a process of its
//! own. Two locked files in `<config dir>/leaving` keep the two apart:
//!
//! * `<pid>.session` until 3: a start waits for it before it reads anything
//!   ([`wait_until_stored`]), so it never shows an older session.
//! * `<pid>.work` until 4: a window that is open loads its plugins and
//!   begins to sync when it is gone ([`others_work`]).
//!
//! A process that is killed holds no lock any more, and nobody waits for it.

use crate::app::App;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A start waits no longer than this for another process to store.
const PATIENCE: Duration = Duration::from_secs(15);
/// A window that waits for its files to be saved comes back after this.
const UNSEEN: Duration = Duration::from_secs(10);
/// Frames without anything that goes on with closing.
const IDLE: u8 = 3;

const SESSION: &str = "session";
const WORK: &str = "work";

/// A file that is locked while this lives.
pub struct Mark {
    file: Option<File>,
    path: PathBuf,
}

impl Mark {
    /// It has its name only once it is locked: nobody takes it for one that
    /// was left behind.
    pub fn new(dir: &Path, kind: &str) -> Option<Mark> {
        std::fs::create_dir_all(dir).ok()?;
        let path = dir.join(format!("{}.{kind}", std::process::id()));
        let new = path.with_extension(format!("{kind}.new"));
        let file = File::create(&new).ok()?;
        let made = file.try_lock().is_ok() && std::fs::rename(&new, &path).is_ok();
        if !made {
            let _ = std::fs::remove_file(&new);
        }
        made.then_some(Mark {
            file: Some(file),
            path,
        })
    }
}

impl Mark {
    /// Holds it until the process has ended.
    pub fn stays(self) {
        std::mem::forget(self);
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Whether another process holds a mark of this kind.
pub fn held(dir: &Path, kind: &str) -> bool {
    let own = std::process::id().to_string();
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found = false;
    for path in entries.map(|e| e.path()) {
        if path.extension().is_none_or(|x| x != kind) || path.file_stem() == Some(own.as_ref()) {
            continue;
        }
        let Ok(file) = File::options().write(true).open(&path) else {
            continue;
        };
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => found = true,
            // its process was killed
            Ok(()) => {
                drop(file);
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    found
}

fn dir() -> PathBuf {
    crate::app::local_config_dir().join("leaving")
}

/// Start of the program, before it reads settings and sessions: lets a
/// NotepadEX whose window has just gone store its own first.
pub fn wait_until_stored() {
    let (dir, began) = (dir(), Instant::now());
    while held(&dir, SESSION) && began.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Another process whose window is gone still ends its plugins, or sends its
/// last changes to the cloud.
pub fn others_work() -> bool {
    held(&dir(), WORK)
}

#[derive(Default)]
pub struct State {
    /// The window left the screen.
    since: Option<Instant>,
    idle: u8,
    session: Option<Mark>,
    work: Option<Mark>,
}

/// Whether closing now asks about unsaved documents. As
/// [`crate::platform::closing`] decides, without storing anything.
pub fn asks(app: &App) -> bool {
    let mut dirty = app.tabs.iter().filter(|t| t.doc.is_dirty()).peekable();
    if app.is_exiting() || dirty.peek().is_none() {
        return false;
    }
    !app.session.persist
        || !crate::file_prefs::snapshot_mode(app)
        || crate::platform::other_windows_running(app)
        || dirty.any(|t| t.doc.is_outside())
}

/// The window was asked to close: takes it off the screen, unless there is
/// something to ask first.
pub fn begin(app: &mut App) {
    if app.leaving.since.is_none() && !asks(app) {
        leave(app);
    }
}

fn leave(app: &mut App) {
    crate::freeze::closing();
    crate::relaunch::closing(true);
    let dir = dir();
    app.leaving = State {
        since: Some(Instant::now()),
        idle: 0,
        session: Mark::new(&dir, SESSION),
        work: Mark::new(&dir, WORK),
    };
    // (before the window goes: who starts NotepadEX after that gets a new one)
    let came = app.session.desktop.stop_listening();
    crate::os_window::out_of_sight();
    crate::freeze::out_of_sight();
    crate::tray::leave(app);
    crate::quick_note::let_go(app);
    app.windows.leave();
    // launches that came at the last moment: another process takes them
    for request in came {
        crate::platform::launch_for(&request);
    }
}

/// End of every frame. `closes`: the window closes after this one. Otherwise
/// a window that left comes back as soon as closing does not go on: a file
/// could not be saved, or there is a question.
pub fn frame(app: &mut App, ctx: &egui::Context, closes: bool) {
    let Some(since) = app.leaving.since else {
        return;
    };
    if closes {
        return;
    }
    let saving = crate::saving::exits(app) && since.elapsed() < UNSEEN;
    app.leaving.idle = if saving { 0 } else { app.leaving.idle + 1 };
    let asks = app.exit_after_close || !app.close_queue.is_empty();
    if asks || app.leaving.idle >= IDLE {
        app.leaving = State::default();
        crate::relaunch::closing(false);
        crate::os_window::into_sight();
        crate::freeze::in_sight();
        app.windows = crate::multiwindow::Windows::start(ctx);
    }
    ctx.request_repaint_after(Duration::from_millis(20));
}

/// Whether the window is off the screen.
pub fn gone(app: &App) -> bool {
    app.leaving.since.is_some()
}

/// The program ends. All that is not done yet is done without a window.
pub fn on_exit(app: &mut App) {
    if app.leaving.since.is_none() {
        leave(app);
    }
}

/// What the next start reads is stored.
pub fn stored(app: &mut App) {
    // (the end of this process is no failed start, however it comes)
    crate::safe_start::over();
    crate::gpu::choice::over();
    app.session.desktop.release();
    app.leaving.session = None;
}

/// The plugins ended, and the cloud has the last changes.
pub fn worked(app: &mut App) {
    app.leaving.work = None;
}

/// As if another process, whose window is gone, were still at work.
#[cfg(test)]
pub fn other_process_works() -> impl Drop {
    mark_of_another(&dir(), WORK)
}

#[cfg(test)]
pub fn mark_of_another(dir: &Path, kind: &str) -> Mark {
    let mut mark = Mark::new(dir, kind).unwrap();
    let path = mark.path.with_file_name(format!("1.{kind}"));
    std::fs::rename(&mark.path, &path).unwrap();
    mark.path = path;
    mark
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_last_as_long_as_their_process() {
        let dir = std::env::temp_dir().join(format!("nex-leaving-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!held(&dir, WORK));
        // one's own does not count
        let own = Mark::new(&dir, WORK).unwrap();
        assert!(own.path.is_file() && !held(&dir, WORK));
        // as another process has it
        let other = dir.join("1.work");
        std::fs::rename(&own.path, &other).unwrap();
        assert!(held(&dir, WORK) && !held(&dir, SESSION));
        // killed: the file stays, without its lock
        drop(own);
        assert!(other.is_file() && !held(&dir, WORK) && !other.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
