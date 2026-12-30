//! Saving in the background: what goes into the file is taken the moment
//! the save begins, another thread writes it, and typing goes on.
//!
//! * The thread makes the copy of Preferences > Backup > Backup on save,
//!   encodes (and encrypts) the text, and writes the file: all that a
//!   slow disk or network drive can hold up.
//! * A document counts as modified until its file is written, and after
//!   that when it was changed meanwhile ([`Document::finish_save`]).
//! * Saves of one document, or to one file, are written one after the
//!   other; of those that wait only the newest is written.
//! * A tab or the window that closes waits for its saves. When one fails,
//!   nothing is closed; when the document is gone all the same, its text
//!   comes back in a new tab.
//! * A file that another program changed since it was read is not written
//!   over: the user is asked first ([`crate::overwrite`]).
//! * A save that nobody asked for ([`crate::autosave`]) that fails says so
//!   in the status bar, unless something waits for it.
//! * What needs the file on the disk (Run, a macro's next step, a plugin
//!   that saves, Reload, Rename...) waits for it: [`wait_all`].
//!
//! Files too large to load have their own way ([`crate::huge_view`]), and
//! so does the web app ([`crate::platform`]).
//!
//! [`Document::finish_save`]: nex_core::Document::finish_save

#[cfg(target_arch = "wasm32")]
pub use web::*;

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::*;

/// The web app hands its files to the browser, which writes them
/// (`platform/web_fs.rs`).
#[cfg(target_arch = "wasm32")]
mod web {
    use crate::app::App;

    /// Whether the document of tab `index` is being saved.
    pub fn of_tab(app: &App, index: usize) -> bool {
        let lineage = app.tabs.get(index).map(|t| t.doc.lineage());
        lineage.is_some_and(crate::platform::web_fs::is_saving)
    }
    pub fn before_command(_: &mut App, _: i32) -> bool {
        true
    }
    pub fn wait_all(_: &mut App) {}
    pub fn wait_box(_: &mut App, _: &egui::Context) {}
    pub fn hold_exit(_: &mut App, _: &egui::Context) -> bool {
        false
    }
    pub fn frame(_: &mut App, _: &egui::Context) {}
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use crate::app::App;
    use crate::file_prefs::Backup;
    use crate::file_watch::Stamp;
    use nex_core::{FileContent, SaveMark};
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant, SystemTime};

    /// A save that takes longer than this is told of.
    const SLOW: Duration = Duration::from_millis(500);

    /// A larger file that another program changed is not read to see what
    /// it has: the user is asked, without Compare and Merge.
    const MAX_READ: u64 = 16 * 1024 * 1024;

    #[derive(Default)]
    pub struct Saves {
        /// Wakes the window when a file is written.
        ctx: egui::Context,
        /// In the order they were asked for.
        jobs: Vec<Job>,
        next: u64,
        /// The window closes once all is written.
        exit: bool,
    }

    #[cfg(test)]
    impl Saves {
        /// Whether a save is not done yet.
        pub fn any(&self) -> bool {
            !self.jobs.is_empty()
        }
    }

    struct Job {
        id: u64,
        content: Arc<FileContent>,
        mark: SaveMark,
        path: PathBuf,
        /// Save As: the document's file from now on.
        becomes: bool,
        backup: Option<Backup>,
        /// The user chose to write over the file as it was with this stamp.
        over: Option<Stamp>,
        asked: Instant,
        /// The status bar says that it is being saved.
        told: bool,
        /// Nobody asked for it ([`crate::autosave`]).
        by_itself: bool,
        /// None: waits for an earlier one.
        done: Option<Receiver<Outcome>>,
    }

    impl Job {
        /// Both cannot be written at the same time.
        fn conflicts(&self, other: &Job) -> bool {
            self.path == other.path || self.mark.lineage() == other.mark.lineage()
        }
    }

    enum Outcome {
        /// The size and time of the file as it was written.
        Saved(Option<(SystemTime, u64)>),
        /// Another program changed the file, which has this stamp and (when
        /// it can be read) these bytes; nothing was written.
        Changed(Stamp, Option<Vec<u8>>),
        /// The previous version could not be copied to this place; nothing
        /// was written.
        NoBackup(PathBuf),
        Failed(io::Error),
    }

    // ----- the thread ------------------------------------------------------------

    /// How many files are being written.
    static WRITING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

    /// The interface tests hold this to make the disk slow.
    #[cfg(test)]
    pub static SLOW_DISK: Mutex<()> = Mutex::new(());

    struct Writing;

    impl Writing {
        fn begin() -> Writing {
            *WRITING.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
            Writing
        }
    }

    impl Drop for Writing {
        fn drop(&mut self) {
            *WRITING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
            WRITING.1.notify_all();
        }
    }

    /// Waits until no file is being written, for work on another thread that
    /// reads what was saved (git). Not for long: a drive may hang.
    pub fn settled() {
        let n = WRITING.0.lock().unwrap_or_else(|e| e.into_inner());
        let _ = WRITING
            .1
            .wait_timeout_while(n, Duration::from_secs(10), |n| *n > 0);
    }

    /// What becomes of the save when `path` no longer has the stamp
    /// `held`. None: it is written.
    fn changed(content: &FileContent, path: &Path, held: Stamp) -> Option<Outcome> {
        // (nor is a folder a change of the file: writing says what is wrong)
        if nex_core::fs::is_dir(path) {
            return None;
        }
        let now = crate::app::file_stamp(path);
        // (a file that is gone is written again, and writing over a folder
        // fails)
        let (_, size) = now.filter(|_| now != held && !path.is_dir())?;
        let there = (size <= MAX_READ).then(|| nex_core::fs::read(path).ok());
        let there = there.flatten();
        if there.is_some() && content.to_bytes().ok() == there {
            // the same change was made here
            return Some(Outcome::Saved(now));
        }
        Some(Outcome::Changed(now, there))
    }

    /// `held`: the stamp the file has when nobody else changed it, if that
    /// is known.
    /// `by_itself`: a file that is gone is not made again.
    fn write(
        content: &FileContent,
        path: &Path,
        backup: Option<Backup>,
        held: Option<Stamp>,
        by_itself: bool,
    ) -> Outcome {
        #[cfg(test)]
        let _disk = SLOW_DISK.lock().unwrap_or_else(|e| e.into_inner());
        if by_itself && held.flatten().is_some() && crate::app::file_stamp(path).is_none() {
            let gone = "the file is no longer there";
            return Outcome::Failed(io::Error::new(io::ErrorKind::NotFound, gone));
        }
        if let Some(outcome) = held.and_then(|held| changed(content, path, held)) {
            return outcome;
        }
        if let Some(Err(target)) = backup.map(|b| b.copy()) {
            return Outcome::NoBackup(target);
        }
        #[cfg(test)]
        if let Ok(bytes) = content.to_bytes() {
            crate::uitest::writes(path, &bytes);
        }
        if let Err(e) = content.write_to(path) {
            return Outcome::Failed(e);
        }
        let stamp = crate::app::file_stamp(path);
        Outcome::Saved(stamp)
    }

    /// Starts the saves that wait for no earlier one.
    fn begin_waiting(app: &mut App) {
        let (saves, tabs, watch) = (&mut app.saves, &app.tabs, &app.watch);
        let sftp = &mut app.sftp;
        for k in 0..saves.jobs.len() {
            let (before, rest) = saves.jobs.split_at_mut(k);
            let job = &mut rest[0];
            if job.done.is_some() || before.iter().any(|b| b.conflicts(job)) {
                continue;
            }
            let (tx, rx) = channel();
            job.done = Some(rx);
            crate::sftp::is_written(sftp, &job.path);
            let content = job.content.clone();
            let (path, backup) = (job.path.clone(), job.backup.clone());
            let by_itself = job.by_itself;
            // (known only now: an earlier save may just have written it; the
            // Save As dialog has asked already)
            let held = job.over.or_else(|| {
                let lineage = job.mark.lineage();
                let tab = tabs.iter().find(|t| t.doc.lineage() == lineage);
                tab.filter(|_| !job.becomes)
                    .and_then(|t| watch.held(t.id, &path))
            });
            let (ctx, answer) = (saves.ctx.clone(), tx.clone());
            let writing = Writing::begin();
            let started = std::thread::Builder::new()
                .name("save".into())
                .spawn(move || {
                    let outcome = write(&content, &path, backup, held, by_itself);
                    drop(writing);
                    let _ = answer.send(outcome);
                    // (a panic is an answer too: the channel is closed)
                    drop(answer);
                    ctx.request_repaint();
                });
            if let Err(e) = started {
                let _ = tx.send(Outcome::Failed(e));
            }
        }
    }

    // ----- the window ------------------------------------------------------------

    /// Asks for the place of tab `index` with Save As, or the file it has.
    /// With whether it is a new one.
    fn target(app: &mut App, index: usize, ask: bool) -> Option<(PathBuf, bool)> {
        let own = app.tabs[index].doc.path.clone();
        if !ask {
            // Save As goes on: that will be its file
            let lineage = app.tabs[index].doc.lineage();
            let mut jobs = app.saves.jobs.iter().rev();
            if let Some(j) = jobs.find(|j| j.becomes && j.mark.lineage() == lineage) {
                return Some((j.path.clone(), true));
            }
            if let Some(path) = own {
                return Some((path, false));
            }
        }
        // Preferences > Default Directory; a file stays in its folder
        let own = own.as_ref().and_then(|p| p.parent()).map(PathBuf::from);
        let folder = own.or_else(|| crate::file_prefs::dialog_dir(app));
        let path = crate::save_name::ask(app, index, "Save As", folder)?;
        crate::file_prefs::used_path(app, &path);
        Some((path, true))
    }

    /// Begins to save tab `index`, asking for a file name when it has none
    /// or when `ask` is set. None when nothing began, else the number of the
    /// save.
    pub fn start(app: &mut App, index: usize, ask: bool) -> Option<u64> {
        let (path, becomes) = target(app, index, ask)?;
        crate::editorconfig::before_save(app, index, &path);
        start_to(app, index, path, becomes, !ask)
    }

    /// Begins to save tab `index` to `path`. When characters would be lost,
    /// nothing begins but a question ([`crate::lossy_save`]). `backs_up`:
    /// as Preferences > Backup says.
    pub fn start_to(
        app: &mut App,
        index: usize,
        path: PathBuf,
        becomes: bool,
        backs_up: bool,
    ) -> Option<u64> {
        begin(app, index, path, becomes, backs_up, None, false)
    }

    /// Saves tab `index` over its file `path`, which another program
    /// changed: the user has seen that it did, when the file had `stamp`.
    pub fn start_over(
        app: &mut App,
        index: usize,
        path: PathBuf,
        backs_up: bool,
        stamp: Stamp,
    ) -> Option<u64> {
        begin(app, index, path, false, backs_up, Some(stamp), false)
    }

    /// Begins to save tab `index` to its file, which nobody asked for: what
    /// goes wrong is said without a message box. `typing`: the user may go
    /// on in the same word.
    pub fn start_by_itself(
        app: &mut App,
        index: usize,
        typing: bool,
        backs_up: bool,
    ) -> Option<u64> {
        let path = app.tabs[index].doc.path.clone()?;
        if typing {
            crate::editorconfig::before_save_while_typing(app, index, &path);
        } else {
            crate::editorconfig::before_save(app, index, &path);
        }
        begin(app, index, path, false, backs_up, None, true)
    }

    fn begin(
        app: &mut App,
        index: usize,
        path: PathBuf,
        becomes: bool,
        backs_up: bool,
        over: Option<Stamp>,
        by_itself: bool,
    ) -> Option<u64> {
        let taken = crate::csv_view::excel::saved_to(app, index, &path, |doc| doc.begin_save());
        let (content, mark) = match taken {
            Ok(taken) => taken,
            Err(e) if by_itself => {
                let why = match nex_core::Lost::is_reason(&e) {
                    true => "its encoding cannot hold all characters".to_string(),
                    false => e.to_string(),
                };
                let ctx = app.saves.ctx.clone();
                crate::autosave::give_up(app, &ctx, index, why);
                return None;
            }
            Err(e) if nex_core::Lost::is_reason(&e) => {
                let then = crate::lossy_save::Then::Save {
                    path,
                    becomes,
                    backs_up,
                };
                crate::lossy_save::ask(app, index, then);
                return None;
            }
            Err(e) => {
                use crate::apart::office::{ask_without, Again};
                let again = Again::Save {
                    tab: app.tabs[index].id,
                    path: path.clone(),
                    becomes,
                    backs_up,
                };
                let excel = crate::csv_view::excel::is_excel(&path);
                if !excel || !ask_without(app, &e.to_string(), again) {
                    failed(app, &path, &e);
                }
                return None;
            }
        };
        // Ctrl+S pressed twice
        let same = |j: &&Job| j.path == path && j.mark == mark && j.over == over;
        if let Some(k) = app.saves.jobs.iter().position(|j| same(&j)) {
            let job = &mut app.saves.jobs[k];
            job.by_itself &= by_itself;
            return Some(job.id);
        }
        // Preferences > Backup: Backup on save
        let backup = (backs_up && app.tabs[index].doc.path.is_some())
            .then(|| crate::file_prefs::backup(app, &path))
            .flatten();
        let saves = &mut app.saves;
        // an older one that did not begin yet has nothing to add
        saves
            .jobs
            .retain(|j| j.done.is_some() || j.path != path || j.mark.lineage() != mark.lineage());
        saves.next += 1;
        let id = saves.next;
        saves.jobs.push(Job {
            id,
            content: Arc::new(content),
            mark,
            path,
            becomes,
            backup,
            over,
            asked: Instant::now(),
            told: false,
            by_itself,
            done: None,
        });
        begin_waiting(app);
        Some(id)
    }

    fn failed(app: &mut App, path: &Path, e: &io::Error) {
        let text = format!("Cannot save file \"{}\".\n{e}", path.display());
        app.dialogs.message_more("Save failed", text);
    }

    /// Takes note of how `job` went, the `k`th before it was taken out.
    /// None: it goes on, without a backup or over a file whose text did not
    /// change.
    fn finish(app: &mut App, k: usize, mut job: Job, outcome: Outcome) -> Option<bool> {
        if !matches!(outcome, Outcome::Saved(_)) {
            crate::sftp::not_written(&mut app.sftp, &job.path);
        }
        let lineage = job.mark.lineage();
        // (a document can move between the two tabs that show it)
        let index = app.tabs.iter().position(|t| t.doc.lineage() == lineage);
        // nothing waits for it, and its text is still in a tab
        let quiet =
            job.by_itself && index.is_some() && app.close_queue.is_empty() && !app.saves.exit;
        let error = match outcome {
            Outcome::Saved(stamp) => {
                let Some(i) = index else {
                    // closed or loaded again meanwhile
                    crate::sftp::saved_file(app, &job.path);
                    return Some(true);
                };
                let tab = &mut app.tabs[i];
                if job.becomes {
                    tab.doc.path = Some(job.path.clone());
                }
                tab.doc.finish_save(&job.mark);
                let id = tab.id;
                if job.becomes {
                    crate::csv_view::excel::became(app, i);
                }
                app.watch.wrote(id, job.path.clone(), stamp);
                if job.told {
                    let ctx = app.saves.ctx.clone();
                    app.notify(&ctx, crate::said!("Saved \"{}\"", name(&job.path)));
                } else if !job.by_itself {
                    // the tab shows it, which a screen reader does not say
                    crate::a11y::announce(&app.saves.ctx, crate::native_lang::ui("Saved"));
                }
                crate::autosave::saved(app, lineage, job.by_itself);
                crate::npp::saving(app, i, Some(true));
                app.after_save(i);
                if !job.by_itself {
                    crate::power_mode::saved(app, i);
                }
                return Some(true);
            }
            Outcome::Changed(stamp, there) => {
                let same = |i: usize| {
                    let tab = &app.tabs[i];
                    app.watch.is_based(tab.id)
                        && there
                            .as_ref()
                            .is_some_and(|b| crate::overwrite::has_saved_text(&tab.doc, b))
                };
                if index.is_some_and(same) {
                    // only touched: nobody's change is lost
                    job.over = Some(stamp);
                    job.done = None;
                    app.saves.jobs.insert(k, job);
                    return None;
                }
                // a change of another device in a synced folder, which the
                // text has taken now: that is saved
                if index.is_some_and(|i| crate::cloud::file_changed(app, i)) {
                    let taken = index.map(|i| app.tabs[i].doc.begin_save());
                    if let Some(Ok((content, mark))) = taken {
                        job.content = Arc::new(content);
                        job.mark = mark;
                        job.over = Some(stamp);
                        job.done = None;
                        app.saves.jobs.insert(k, job);
                        return None;
                    }
                }
                if job.by_itself {
                    // asked once, not at every pause
                    crate::autosave::hold(app, lineage, "another program changed the file");
                }
                let exits = std::mem::take(&mut app.saves.exit);
                let i = index.unwrap_or_else(|| {
                    // closed meanwhile
                    let doc = job.content.to_document(&job.path);
                    app.push_tab(doc, String::new());
                    app.tabs.len() - 1
                });
                let backs_up = job.backup.is_some();
                crate::overwrite::ask(app, i, job.path, backs_up, stamp, there, exits);
                return Some(false);
            }
            Outcome::NoBackup(target) if quiet => {
                let to = target.display();
                Some(io::Error::other(format!(
                    "no backup could be made at \"{to}\""
                )))
            }
            Outcome::NoBackup(target) => {
                let go_on = rfd::MessageDialog::new()
                    .set_title("File Backup Failed")
                    .set_description(format!(
                        "The previous version of the file could not be saved into the backup directory at \"{}\".\n\nDo you want to save the current file anyway?",
                        target.display()
                    ))
                    .set_level(rfd::MessageLevel::Error)
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show();
                if go_on == rfd::MessageDialogResult::Yes {
                    job.backup = None;
                    job.done = None;
                    app.saves.jobs.insert(k, job);
                    return None;
                }
                None
            }
            Outcome::Failed(e) => Some(e),
        };
        if let (true, Some(i), Some(e)) = (quiet, index, &error) {
            let ctx = app.saves.ctx.clone();
            crate::autosave::give_up(app, &ctx, i, e.to_string());
            return Some(false);
        }
        if job.by_itself {
            crate::autosave::hold(app, lineage, "it could not be saved");
        }
        // nothing closes with text that is in no file
        app.stop_closing();
        app.saves.exit = false;
        if index.is_none() {
            let doc = job.content.to_document(&job.path);
            app.push_tab(doc, String::new());
            app.activate(app.tabs.len() - 1);
        }
        if let Some(e) = error {
            failed(app, &job.path, &e);
        }
        Some(false)
    }

    fn name(path: &Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn cut_short() -> Outcome {
        Outcome::Failed(io::Error::other("the save was cut short"))
    }

    /// Waits for save `id`: whether it went well.
    pub fn wait(app: &mut App, id: u64) -> bool {
        loop {
            let jobs = &app.saves.jobs;
            let Some(mut k) = jobs.iter().position(|j| j.id == id) else {
                return false;
            };
            // the ones it waits for come first
            while jobs[k].done.is_none() {
                match jobs[..k].iter().position(|j| j.conflicts(&jobs[k])) {
                    Some(earlier) => k = earlier,
                    None => return false,
                }
            }
            match take(app, k) {
                Some((this, Some(ok))) if this == id => return ok,
                Some(_) => {}
                None => return false,
            }
        }
    }

    /// The window closes once all is written, as it was to before a question
    /// came between.
    pub fn exit_once_saved(app: &mut App) {
        app.saves.exit = true;
    }

    /// The window closes once all is written.
    pub fn exits(app: &App) -> bool {
        app.saves.exit
    }

    /// Waits for the `k`th save, which has begun: its number, and whether
    /// it went well (None: it goes on, see [`finish`]). None when its drive
    /// does not answer any more: the save goes on by itself.
    fn take(app: &mut App, k: usize) -> Option<(u64, Option<bool>)> {
        let job = &app.saves.jobs[k];
        let outcome = loop {
            let Some(done) = &job.done else {
                break cut_short();
            };
            match done.recv_timeout(SLOW) {
                Ok(outcome) => break outcome,
                Err(RecvTimeoutError::Disconnected) => break cut_short(),
                // (a large file on a slow drive takes its time)
                Err(RecvTimeoutError::Timeout) if crate::drives::answers(&job.path) => {}
                Err(RecvTimeoutError::Timeout) => return None,
            }
        };
        let job = app.saves.jobs.remove(k);
        let id = job.id;
        let ok = finish(app, k, job, outcome);
        begin_waiting(app);
        Some((id, ok))
    }

    /// Waits until every save is written, for what reads the files. One
    /// whose drive does not answer any more is not waited for.
    pub fn wait_all(app: &mut App) {
        wait_for_all(app);
    }

    /// The same: whether all are written.
    fn wait_for_all(app: &mut App) -> bool {
        // (one that nothing comes before has begun)
        while !app.saves.jobs.is_empty() {
            if take(app, 0).is_none() {
                return false;
            }
        }
        true
    }

    /// Before command `id` runs: waits for the saves unless the command
    /// has nothing to do with files. False when that cannot be waited for,
    /// and the command must not run.
    pub fn before_command(app: &mut App, id: i32) -> bool {
        use crate::resources::cmd::*;
        if app.saves.jobs.is_empty() {
            return true;
        }
        let harmless = match id {
            // these wait for the tabs they close, or take the text
            IDM_FILE_NEW
            | IDM_FILE_SAVE
            | IDM_FILE_SAVEAS
            | IDM_FILE_SAVEALL
            | IDM_FILE_CLOSE
            | IDM_FILE_CLOSEALL
            | IDM_FILE_CLOSEALL_BUT_CURRENT
            | IDM_FILE_CLOSEALL_TOLEFT
            | IDM_FILE_CLOSEALL_TORIGHT
            | IDM_FILE_CLOSEALL_UNCHANGED
            | IDM_FILE_EXIT => true,
            IDM_EDIT_TOGGLESYSTEMREADONLY
            | IDM_VIEW_IN_FIREFOX
            | IDM_VIEW_IN_CHROME
            | IDM_VIEW_IN_IE
            | IDM_VIEW_IN_EDGE => false,
            id => {
                (IDM_EDIT..IDM_FORMAT).contains(&id)
                    || (IDM_LANG..IDM_EXECUTE).contains(&id)
                    || id >= crate::app::CMD_ACTIVATE_TAB
            }
        };
        if harmless || wait_for_all(app) {
            return true;
        }
        if let Some(job) = app.saves.jobs.first() {
            let text = format!(
                "\"{}\" is still being saved, and its drive does not answer. Try again once it does.",
                job.path.display()
            );
            app.dialogs.message("Save", text);
        }
        false
    }

    /// Whether the document of tab `index` is being saved.
    pub fn of_tab(app: &App, index: usize) -> bool {
        !app.saves.jobs.is_empty()
            && app.tabs.get(index).is_some_and(|t| {
                let lineage = t.doc.lineage();
                app.saves.jobs.iter().any(|j| j.mark.lineage() == lineage)
            })
    }

    /// The window is asked to close: true when it stays until all is saved.
    pub fn hold_exit(app: &mut App, ctx: &egui::Context) -> bool {
        if app.saves.jobs.is_empty() {
            return false;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        app.saves.exit = true;
        true
    }

    /// What closes waits for a save: says so once it takes long.
    pub fn wait_box(app: &mut App, ctx: &egui::Context) {
        let Some(job) = app.saves.jobs.first() else {
            return;
        };
        if let Some(left) = SLOW.checked_sub(job.asked.elapsed()) {
            ctx.request_repaint_after(left);
            return;
        }
        let text = crate::said!("Saving \"{}\"...", name(&job.path));
        let mut cancel = false;
        crate::a11y::modal(ctx, egui::Id::unique("closes_once_saved"), |ui| {
            ui.set_min_width(crate::narrow::width(ui.ctx(), 300.0));
            ui.heading("Save");
            ui.add_space(8.0);
            ui.label(text);
            ui.label("It closes as soon as the file is written.");
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cancel = ui
                    .add_sized([110.0, 22.0], egui::Button::new("Keep Open"))
                    .clicked();
            });
        });
        if cancel {
            app.saves.exit = false;
            app.stop_closing();
        }
    }

    /// Every frame: the saves that are done, and those that take long.
    pub fn frame(app: &mut App, ctx: &egui::Context) {
        app.saves.ctx = ctx.clone();
        if app.saves.jobs.is_empty() {
            return;
        }
        let mut k = 0;
        while let Some(done) = app.saves.jobs.get(k).map(|j| &j.done) {
            let outcome = match done.as_ref().map(|d| d.try_recv()) {
                Some(Ok(outcome)) => outcome,
                Some(Err(TryRecvError::Disconnected)) => cut_short(),
                Some(Err(TryRecvError::Empty)) | None => {
                    k += 1;
                    continue;
                }
            };
            let job = app.saves.jobs.remove(k);
            finish(app, k, job, outcome);
            begin_waiting(app);
            // what a script or plugin did may have changed the list
            k = 0;
        }
        if let Some(j) = app.saves.jobs.iter_mut().find(|j| !j.told) {
            match SLOW.checked_sub(j.asked.elapsed()) {
                Some(left) => ctx.request_repaint_after(left),
                None => {
                    j.told = true;
                    let text = crate::said!("Saving \"{}\"...", name(&j.path));
                    app.notify(ctx, text);
                }
            }
        }
        if app.saves.exit {
            if app.saves.jobs.is_empty() {
                app.saves.exit = false;
                // not to the system tray: that was decided before
                app.tray.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                wait_box(app, ctx);
            }
        }
    }
}
