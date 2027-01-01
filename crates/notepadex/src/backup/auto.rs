//! Settings > Automatic Backups...: a backup every day or every week, to a
//! folder the user chose. Off until it is set up.
//!
//! * It is made on another thread that goes after everything else, and takes
//!   what is on the disk, as the session is stored all the time anyway: the
//!   window does nothing for it.
//! * The password is not kept. What is kept ([`crate::passwords`]) is what it
//!   was made into for these backups ([`age::Sealer::secret`]): that writes
//!   them, without the second and the 256 MB that a password takes.
//! * Only files that this wrote are ever deleted, and only after a newer one
//!   was written and read back. Their names are in [`FILE`].
//! * [`FILE`] and the key are of this computer: neither Cloud Sync nor a
//!   backup takes them to another.
//! * All windows look at the same file, and a lock lets one of them work.

use super::archive::{self, Lock};
use super::window::{
    bar, check_parts, error_label, password_field, size, Job, SHORTEST, WARN_NOT_OPEN, WIDTH,
};
use super::{Part, Progress, Roots, CANCELLED, EXTENSION, LOCKED};
use crate::app::App;
use crate::encryption::wipe;
use crate::passwords::{self, Kept};
use crate::vault;
use egui::{RichText, Ui};
use nex_core::age;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const FILE: &str = "automatic-backup.json";
/// The name of the key in [`crate::passwords`], and its file.
const KEY: &str = "automatic-backup";
pub const KEY_FILE: &str = "password-automatic-backup";

pub const TITLE: &str = "Automatic Backups";
const MOST: u32 = 100;

/// The start of the program comes first.
const AT_START: Duration = Duration::from_secs(60);
/// After a backup that failed.
const RETRY: Duration = Duration::from_secs(3600);
/// While another window makes it, or the master password is not entered.
const SOON: Duration = Duration::from_secs(600);
/// The clock is looked at again after this: it stands still in this program
/// while the computer sleeps.
const LOOK: Duration = Duration::from_secs(3600);
const HOUR_MS: u64 = 3_600_000;

// ----- what is kept ---------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Every {
    #[default]
    Never,
    Day,
    Week,
}

impl Every {
    const ALL: [Every; 3] = [Every::Never, Every::Day, Every::Week];

    fn key(self) -> &'static str {
        match self {
            Every::Never => "never",
            Every::Day => "day",
            Every::Week => "week",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Every::Never => "Never",
            Every::Day => "Every day",
            Every::Week => "Every week",
        }
    }

    /// Two hours less than its name says: who starts NotepadEX a little
    /// earlier than the day before gets the backup too.
    fn period_ms(self) -> Option<u64> {
        match self {
            Every::Never => None,
            Every::Day => Some(22 * HOUR_MS),
            Every::Week => Some((7 * 24 - 2) * HOUR_MS),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub every: Every,
    pub folder: PathBuf,
    /// How many backups stay in the folder.
    pub keep: u32,
    pub parts: BTreeSet<Part>,
}

/// [`FILE`]: the settings, and what became of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub settings: Settings,
    /// When the last backup was made; 0 for never.
    pub last_ms: u64,
    last_bytes: u64,
    /// What the user should know about it.
    note: String,
    /// The backups made here, the newest last.
    pub made: Vec<PathBuf>,
    /// One that was not finished, perhaps because the computer went off.
    writing: Option<PathBuf>,
    /// Why there is no newer one.
    pub failed: String,
    failed_ms: u64,
    /// One after the other.
    pub failures: u64,
}

impl Default for Saved {
    fn default() -> Saved {
        Saved::parse("")
    }
}

impl Saved {
    fn parse(text: &str) -> Saved {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        let number = |k: &str| v[k].as_u64().unwrap_or_default();
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        let every = |k: &str| Every::ALL.into_iter().find(|e| e.key() == k);
        let parts = v["parts"].as_array().map(|parts| {
            let parts = parts.iter();
            parts
                .filter_map(|p| Part::from_key(p.as_str()?))
                .collect::<BTreeSet<_>>()
        });
        Saved {
            settings: Settings {
                every: every(&text("every")).unwrap_or_default(),
                folder: text("folder").into(),
                keep: v["keep"].as_u64().unwrap_or(5).clamp(1, MOST.into()) as u32,
                parts: (parts.filter(|p| !p.is_empty())).unwrap_or(Part::ALL.into()),
            },
            last_ms: number("last_ms"),
            last_bytes: number("last_bytes"),
            note: text("note"),
            made: (v["made"].as_array().into_iter().flatten())
                .filter_map(|p| Some(p.as_str()?.into()))
                .collect(),
            writing: v["writing"].as_str().map(Into::into),
            failed: text("failed"),
            failed_ms: number("failed_ms"),
            failures: number("failures"),
        }
    }

    fn to_json(&self) -> String {
        let s = &self.settings;
        let v = json!({
            "every": s.every.key(),
            "folder": s.folder.to_string_lossy(),
            "keep": s.keep,
            "parts": s.parts.iter().map(|p| p.key()).collect::<Vec<_>>(),
            "last_ms": self.last_ms,
            "last_bytes": self.last_bytes,
            "note": self.note,
            "made": self.made.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
            "writing": self.writing.as_ref().map(|p| p.to_string_lossy()),
            "failed": self.failed,
            "failed_ms": self.failed_ms,
            "failures": self.failures,
        });
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    fn is_on(&self) -> bool {
        self.settings.every != Every::Never
    }

    /// When the next one is due; none for never.
    fn due_ms(&self, now: u64) -> Option<u64> {
        let period = self.settings.every.period_ms()?;
        Some(match self.last_ms {
            // (the clock was wrong then, or is now)
            last if last > now => 0,
            0 => 0,
            last => last + period,
        })
    }

    pub fn is_due(&self, now: u64) -> bool {
        self.due_ms(now).is_some_and(|due| due <= now)
    }

    /// How long nothing has to be done.
    fn wait(&self, now: u64) -> Duration {
        self.due_ms(now).map_or(LOOK, |due| {
            Duration::from_millis(due.saturating_sub(now)).clamp(Duration::from_secs(1), LOOK)
        })
    }
}

fn path(name: &str) -> PathBuf {
    crate::app::local_config_dir().join(name)
}

fn read() -> io::Result<Saved> {
    match std::fs::read_to_string(path(FILE)) {
        Ok(text) => Ok(Saved::parse(&text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Saved::default()),
        Err(e) => Err(e),
    }
}

pub fn load() -> Saved {
    read().unwrap_or_default()
}

fn lock_file(name: &str) -> io::Result<File> {
    std::fs::create_dir_all(crate::app::local_config_dir())?;
    let mut options = File::options();
    options.create(true).truncate(false).write(true);
    options.open(path(name))
}

/// Changes [`FILE`], which another window may be doing too.
fn change(f: impl FnOnce(&mut Saved)) -> io::Result<Saved> {
    let lock = lock_file("automatic-backup-file.lock")?;
    // (some file systems have no locks)
    let _ = lock.lock();
    let mut saved = read()?;
    f(&mut saved);
    nex_core::safe_write::write(path(FILE), saved.to_json())?;
    Ok(saved)
}

// ----- making one -----------------------------------------------------------

/// What became of a backup.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Made,
    Failed(String),
    /// It was not due any more, or the user stopped it.
    Nothing,
    /// Another window makes one.
    Busy,
    /// The master password was not entered.
    Locked,
}

const NO_KEY: &str = "its password is not on this computer. Set it again";

/// This thread gets what the others leave of the processor.
fn step_back() {
    // SAFETY: plain system calls about the thread that makes them
    #[cfg(target_os = "linux")]
    unsafe {
        // (0 is the calling thread, not the process, on Linux)
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

/// Makes the backup when it is due, or when it was `asked` for. Not on the
/// window's thread.
pub fn make(roots: &Roots, asked: bool, progress: &Progress) -> Outcome {
    let Ok(lock) = lock_file("automatic-backup.lock") else {
        return Outcome::Failed("the settings folder cannot be written".into());
    };
    if let Err(TryLockError::WouldBlock) = lock.try_lock() {
        return Outcome::Busy;
    }
    // another window may have made it just now
    let now = nex_session::now_ms();
    let saved = match read() {
        Ok(saved) if saved.is_on() && (asked || saved.is_due(now)) => saved,
        Ok(_) => return Outcome::Nothing,
        Err(e) => return Outcome::Failed(format!("{}: {e}", path(FILE).display())),
    };
    if vault::locked() {
        return Outcome::Locked;
    }
    match write(roots, &saved, progress) {
        Ok(()) => Outcome::Made,
        Err(e) if e == CANCELLED => Outcome::Nothing,
        Err(e) if e == LOCKED => Outcome::Locked,
        Err(e) => {
            let _ = change(|s| {
                s.failed = e.clone();
                s.failed_ms = now;
                s.failures += 1;
            });
            Outcome::Failed(e)
        }
    }
}

fn write(roots: &Roots, saved: &Saved, progress: &Progress) -> Result<(), String> {
    let settings = &saved.settings;
    let sealer = match passwords::read(KEY) {
        Kept::Is(mut secret) => {
            let sealer = age::Sealer::from_secret(&secret);
            wipe(&mut secret);
            sealer.ok_or(NO_KEY)?
        }
        Kept::Nothing => return Err(NO_KEY.into()),
        Kept::Locked => {
            let store = passwords::store_name();
            return Err(format!("its key could not be read from {store}"));
        }
    };
    // never made here: a drive that is not connected leaves an empty place,
    // and the backup would go to the wrong one
    if !settings.folder.is_dir() {
        let folder = settings.folder.display();
        return Err(format!("the folder \"{folder}\" is not there"));
    }
    if let Some(unfinished) = &saved.writing {
        let _ = std::fs::remove_file(archive::part_file(unfinished));
    }
    let dest = free_name(&settings.folder, &crate::cloud::device_name(), local(0));
    let text = |e: io::Error| e.to_string();
    change(|s| s.writing = Some(dest.clone())).map_err(text)?;
    let lock = Lock::Kept(&sealer);
    let written = archive::write_with(roots, &settings.parts, &dest, lock, progress);
    let report = match written {
        Ok(report) => report,
        Err(e) => {
            let _ = change(|s| s.writing = None);
            return Err(e);
        }
    };
    let mut note = Vec::new();
    if report.no_key > 0 {
        note.push(WARN_NOT_OPEN.replace("{}", vault::store_name()));
    }
    if report.no_password > 0 {
        note.push(format!(
            "{} database passwords could not be read and are not in it.",
            report.no_password
        ));
    }
    let done = |s: &mut Saved| {
        s.last_ms = nex_session::now_ms();
        s.last_bytes = report.bytes;
        s.note = note.join(" ");
        s.made.push(dest.clone());
        s.writing = None;
        s.failed.clear();
        s.failures = 0;
    };
    let saved = change(done).map_err(text)?;
    // the older ones go only now
    let gone = remove_old(&saved.made, &settings.folder, settings.keep);
    if !gone.is_empty() {
        change(|s| s.made.retain(|p| !gone.contains(p))).map_err(text)?;
    }
    Ok(())
}

/// Deletes the oldest of `made` in `folder` until `keep` are left. Returns
/// those that are not there any more. Those in a folder chosen earlier stay.
fn remove_old(made: &[PathBuf], folder: &Path, keep: u32) -> Vec<PathBuf> {
    let ours = made.iter().filter(|p| p.parent() == Some(folder));
    let (here, mut gone): (Vec<_>, Vec<_>) = ours.cloned().partition(|p| p.is_file());
    for old in &here[..here.len().saturating_sub(keep.max(1) as usize)] {
        // (one that cannot be deleted now is tried again the next time)
        if std::fs::remove_file(old).is_ok() {
            gone.push(old.clone());
        }
    }
    gone
}

/// Local seconds since 1970, of `ms` or of now.
fn local(ms: u64) -> i64 {
    let now = crate::platform::clock_secs();
    match ms {
        0 => now,
        ms => now - (nex_session::now_ms() as i64 - ms as i64) / 1000,
    }
}

/// A name no file has: a folder in the cloud has the backups of several
/// computers.
fn free_name(folder: &Path, computer: &str, now: i64) -> PathBuf {
    let ok = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    let computer: String = computer.chars().filter(|c| ok(*c)).take(40).collect();
    let time = crate::edit_ops::format_date_time("yyyy-MM-dd HH-mm", now);
    let name = ["NotepadEX", &computer, &time].join(" ").replace("  ", " ");
    let mut path = folder.join(format!("{name}.{EXTENSION}"));
    for n in 2.. {
        if !path.exists() {
            break;
        }
        path = folder.join(format!("{name} ({n}).{EXTENSION}"));
    }
    path
}

// ----- while NotepadEX runs -------------------------------------------------

#[derive(Default)]
pub struct State {
    on: bool,
    look: crate::drives::Look<Saved>,
    /// When to look whether one is due.
    next: Option<Instant>,
    running: Option<Job<Outcome>>,
    /// The user was told that they fail.
    told: bool,
    notice: Option<String>,
    window: Option<Window>,
}

/// Every frame, also behind the lock of NotepadEX.
pub fn work(app: &mut App, ctx: &egui::Context) {
    let leaving = app.is_exiting() || crate::leaving::gone(app);
    let state = &mut app.backup.auto;
    let now = Instant::now();
    if let Some(outcome) = state.running.as_ref().and_then(Job::poll) {
        state.running = None;
        let outcome = outcome.unwrap_or_else(Outcome::Failed);
        state.next = Some(match &outcome {
            Outcome::Made => now,
            Outcome::Failed(_) | Outcome::Nothing => now + RETRY,
            Outcome::Busy | Outcome::Locked => now + SOON,
        });
        ended(state, outcome);
    }
    if state.running.is_some() || leaving {
        return;
    }
    let Some(next) = state.next else {
        // (another thread reads the file, here and below)
        let first = || || Some(load());
        if let Some(saved) = state.look.again(&path(FILE), Duration::ZERO, first) {
            state.on = saved.is_on();
            state.next = Some(now + AT_START);
        }
        return;
    };
    if now < next {
        // (nothing wakes a NotepadEX that makes no backups)
        if state.on {
            ctx.request_repaint_after(next - now);
        }
        return;
    }
    let Some(saved) = (state.look).again(&path(FILE), Duration::ZERO, || || Some(load())) else {
        return;
    };
    let clock = nex_session::now_ms();
    state.on = saved.is_on();
    if saved.is_due(clock) {
        start(state, ctx, false);
    } else {
        state.next = Some(now + saved.wait(clock));
        if state.on {
            ctx.request_repaint_after(saved.wait(clock));
        }
    }
}

fn start(state: &mut State, ctx: &egui::Context, asked: bool) {
    state.running = Some(Job::start(ctx, move |progress| {
        step_back();
        make(&Roots::here(), asked, progress)
    }));
}

fn ended(state: &mut State, outcome: Outcome) {
    let saved = load();
    if let Some(w) = &mut state.window {
        w.saved = saved;
        w.error = match outcome {
            Outcome::Busy => Some("Another window of NotepadEX is making a backup.".into()),
            Outcome::Locked => Some(LOCKED.into()),
            // (the window shows it as what became of the last one)
            Outcome::Failed(e) if w.saved.failed.is_empty() => Some(e),
            _ => None,
        };
        return;
    }
    match outcome {
        Outcome::Made => state.notice = None,
        // a file that changed meanwhile, or a drive that is away for an
        // hour, is no reason to disturb
        Outcome::Failed(why) if saved.failures > 1 && !state.told => {
            state.told = true;
            let last = match saved.last_ms {
                0 => "There is no backup yet.".into(),
                ms => format!("The last one is from {}.", when(ms)),
            };
            state.notice = Some(format!("The automatic backup was not made: {why}. {last}"));
        }
        _ => {}
    }
}

#[cfg(test)]
pub fn look_now(app: &mut App) {
    app.backup.auto.next = Some(Instant::now());
}

#[cfg(test)]
pub fn is_running(app: &App) -> bool {
    app.backup.auto.running.is_some()
}

fn when(ms: u64) -> String {
    crate::edit_ops::format_date_time("yyyy-MM-dd HH:mm", local(ms))
}

fn notice(state: &mut State, ctx: &egui::Context) -> bool {
    let Some(text) = &state.notice else {
        return false;
    };
    let id = egui::Id::unique("automatic_backup_notice");
    let mut open = !crate::os_window::escaped(ctx, id);
    let (mut ok, mut settings) = (false, false);
    crate::tab_order::by_itself(ctx, id);
    egui::Window::new(TITLE)
        .id(id)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        // where it takes no click or key meant for the text
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button("OK").clicked();
                settings = ui.button("Automatic Backups...").clicked();
            });
        });
    if ok || settings || !open {
        state.notice = None;
    }
    settings
}

// ----- the window -----------------------------------------------------------

/// What takes a moment to find out.
struct Found {
    sizes: BTreeMap<Part, u64>,
    /// There is a password for them already.
    has_key: bool,
    /// Nothing encrypts what is kept of it.
    plain: bool,
}

struct Window {
    saved: Saved,
    /// As they are in the window.
    settings: Settings,
    found: Option<Found>,
    finding: Option<Job<Found>>,
    /// The fields for a new password are there.
    new_password: bool,
    password: String,
    confirm: String,
    saving: Option<Job<Result<Saved, String>>>,
    error: Option<String>,
}

impl Drop for Window {
    fn drop(&mut self) {
        wipe(&mut self.password);
        wipe(&mut self.confirm);
    }
}

fn find(ctx: &egui::Context) -> Job<Found> {
    Job::start(ctx, |_| Found {
        sizes: archive::sizes(&Roots::here()),
        has_key: passwords::read(KEY) != Kept::Nothing,
        plain: vault::seal(b"-").is_none() && !vault::locked(),
    })
}

pub fn run(app: &mut App, ctx: &egui::Context) {
    let state = &mut app.backup.auto;
    state.notice = None;
    if state.window.is_none() {
        let saved = load();
        state.window = Some(Window {
            settings: saved.settings.clone(),
            saved,
            found: None,
            finding: Some(find(ctx)),
            new_password: false,
            password: String::new(),
            confirm: String::new(),
            saving: None,
            error: None,
        });
    }
}

/// Stores the settings, and what the password is made into. Takes seconds.
fn save(settings: Settings, password: Option<String>) -> Result<Saved, String> {
    let text = |e: io::Error| e.to_string();
    if settings.every == Every::Never {
        let saved = change(|s| s.settings = settings).map_err(text)?;
        passwords::remove(KEY);
        return Ok(saved);
    }
    if vault::locked() {
        return Err(LOCKED.into());
    }
    if !settings.folder.is_absolute() || !settings.folder.is_dir() {
        return Err("Choose a folder that is there.".into());
    }
    if let Some(mut password) = password {
        let kept = keep_password(&password);
        wipe(&mut password);
        kept?;
    }
    let moved = |s: &Saved| s.settings.folder != settings.folder;
    change(|s| {
        if moved(s) {
            // the new folder has none yet
            s.last_ms = 0;
        }
        s.settings = settings.clone();
        s.failed.clear();
        s.failures = 0;
    })
    .map_err(text)
}

fn keep_password(password: &str) -> Result<(), String> {
    let sealer = age::Sealer::new(password).map_err(|e| e.to_string())?;
    // the backups are read back without the password: here is where it shows
    // that it opens them
    let file = sealer.seal(b"-", false).map_err(|e| e.to_string())?;
    if age::decrypt(&file, password).as_deref() != Ok(b"-") {
        return Err("The password does not work. Try another one.".into());
    }
    let mut secret = sealer.secret();
    let kept = passwords::put(KEY, &secret);
    wipe(&mut secret);
    let store = passwords::store_name();
    (kept.then_some(()))
        .ok_or_else(|| format!("What opens the backups could not be kept in {store}."))
}

/// Every frame, in a window that shows something.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if notice(&mut app.backup.auto, ctx) {
        run(app, ctx);
    }
    let Some(mut w) = app.backup.auto.window.take() else {
        return;
    };
    if let Some(found) = w.finding.as_ref().and_then(Job::poll) {
        w.finding = None;
        w.found = found.ok();
    }
    if let Some(result) = w.saving.as_ref().and_then(Job::poll) {
        w.saving = None;
        match result.and_then(|r| r) {
            Ok(saved) => {
                let state = &mut app.backup.auto;
                state.on = saved.is_on();
                state.told = false;
                // with a new password, or in a new folder, it is made at once
                let new = w.new_password || saved.last_ms == 0;
                if saved.is_on() && new && state.running.is_none() {
                    start(state, ctx, true);
                }
                state.next = Some(Instant::now());
                wipe(&mut w.password);
                wipe(&mut w.confirm);
                w.new_password = false;
                if let Some(found) = &mut w.found {
                    found.has_key = saved.is_on();
                }
                w.saved = saved;
            }
            Err(e) => w.error = Some(e),
        }
    }
    let snapshot = app.session.persist && crate::file_prefs::snapshot_mode(app);
    let mut open = true;
    let mut ask = None;
    let state = &app.backup.auto;
    crate::os_window::simple(ctx, "automatic-backups", TITLE, WIDTH, &mut open, |ui| {
        ask = window_ui(ui, &mut w, state.running.as_ref(), snapshot);
    });
    match ask {
        Some(Ask::Folder) => {
            let mut dialog = rfd::FileDialog::new().set_title("Folder for the Backups");
            if w.settings.folder.is_dir() {
                dialog = dialog.set_directory(&w.settings.folder);
            }
            if let Some(folder) = dialog.pick_folder() {
                w.settings.folder = folder;
            }
        }
        Some(Ask::Save) => {
            w.error = mistake(&w).map(Into::into);
            if w.error.is_none() {
                let settings = w.settings.clone();
                let password = asks_password(&w).then(|| w.password.clone());
                w.new_password = password.is_some();
                w.saving = Some(Job::start(ctx, move |_| save(settings, password)));
            }
        }
        Some(Ask::Now) => {
            w.error = None;
            start(&mut app.backup.auto, ctx, true);
        }
        Some(Ask::Close) => open = false,
        None => {}
    }
    // (what is being saved is of use only once this knows about it)
    if open || w.saving.is_some() {
        app.backup.auto.window = Some(w);
    }
}

enum Ask {
    Folder,
    Save,
    Now,
    Close,
}

/// Whether the window has the fields for a password.
fn asks_password(w: &Window) -> bool {
    let has_key = w.found.as_ref().is_some_and(|f| f.has_key);
    w.settings.every != Every::Never && (w.new_password || !has_key)
}

fn mistake(w: &Window) -> Option<&'static str> {
    if w.settings.every == Every::Never {
        None
    } else if w.settings.folder.as_os_str().is_empty() {
        Some("Choose a folder for the backups.")
    } else if w.settings.parts.is_empty() {
        Some("Choose what goes into the backups.")
    } else if !asks_password(w) {
        None
    } else if w.password.chars().count() < SHORTEST {
        Some("The password needs at least 8 characters.")
    } else if w.password != w.confirm {
        Some("The passwords do not match.")
    } else {
        None
    }
}

fn window_ui(
    ui: &mut Ui,
    w: &mut Window,
    running: Option<&Job<Outcome>>,
    snapshot: bool,
) -> Option<Ask> {
    let mut ask = None;
    let busy = w.saving.is_some() || running.is_some();
    ui.label("NotepadEX writes everything it keeps for you to a new encrypted file, by itself, while you go on working.");
    ui.add_space(8.0);
    let mut enter = false;
    ui.add_enabled_ui(!busy, |ui| {
        ui.horizontal(|ui| {
            ui.label("Make a backup");
            for every in Every::ALL {
                ui.radio_value(&mut w.settings.every, every, every.label());
            }
        });
        if w.settings.every != Every::Never {
            ui.add_space(8.0);
            if fields(ui, w, &mut enter) {
                ask = Some(Ask::Folder);
            }
            if !snapshot && w.settings.parts.contains(&Part::Documents) {
                ui.add_space(4.0);
                let warn = ui.visuals().warn_fg_color;
                ui.colored_label(warn, "Unsaved changes will not be in the backups, because the session snapshot is off in Preferences > Backup.");
            }
        }
    });
    if let Some(job) = running {
        ui.add_space(8.0);
        if bar(
            ui,
            "Writing the backup, and reading it back...",
            &job.progress,
        ) {
            job.progress.cancel();
        }
    } else {
        outcome(ui, &w.saved);
    }
    error_label(ui, w.error.as_ref());
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        // (until it is known whether there is a password)
        let changed = w.settings != w.saved.settings || w.new_password;
        let missing = w.saved.is_on() && asks_password(w);
        let can = !busy && w.found.is_some() && (changed || missing);
        let save = ui.add_enabled(can, egui::Button::new("Save"));
        if save.clicked() || (enter && can) {
            ask = Some(Ask::Save);
        }
        if w.saved.is_on() {
            let now = ui.add_enabled(!busy && !changed, egui::Button::new("Back Up Now"));
            if now.clicked() {
                ask = Some(Ask::Now);
            }
        }
        if ui.button("Close").clicked() {
            ask = Some(Ask::Close);
        }
        if w.saving.is_some() {
            ui.spinner();
        }
    });
    ask
}

/// True when the folder is to be chosen.
fn fields(ui: &mut Ui, w: &mut Window, enter: &mut bool) -> bool {
    let mut choose = false;
    ui.horizontal(|ui| {
        ui.label("Folder");
        choose = ui.button("Choose...").clicked();
        let folder = w.settings.folder.display().to_string();
        if folder.is_empty() {
            ui.weak("None yet");
        } else {
            ui.add(egui::Label::new(folder.as_str()).truncate())
                .on_hover_text(&folder);
        }
    });
    ui.label(RichText::new("Best on another drive, or in a folder that is synced to the cloud: a backup on the same drive is lost along with it.").small().weak());
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let label = ui.label("Keep the last");
        let field = egui::DragValue::new(&mut w.settings.keep).range(1..=MOST);
        ui.add(field).labelled_by(label.id);
        ui.label(match w.settings.keep {
            1 => "backup. The one before it is deleted.",
            _ => "backups. Older ones are deleted.",
        });
    });
    ui.add_space(8.0);
    let none = BTreeMap::new();
    let sizes = w.found.as_ref().map_or(&none, |f| &f.sizes);
    check_parts(ui, &mut w.settings.parts, &Part::ALL.into(), sizes);
    ui.add_space(8.0);
    if w.found.is_none() {
        return choose;
    }
    if !asks_password(w) {
        ui.horizontal(|ui| {
            ui.label("The backups have a password.");
            if ui.button("Change Password...").clicked() {
                w.new_password = true;
            }
        });
        return choose;
    }
    egui::Grid::new("automatic-backup-password")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            *enter |= password_field(ui, "Password", &mut w.password, true);
            ui.end_row();
            *enter |= password_field(ui, "Confirm", &mut w.confirm, false);
            ui.end_row();
        });
    ui.label(
        "You need it to restore a backup. NotepadEX does not keep it, and nobody can recover it.",
    );
    if w.found.as_ref().is_some_and(|f| f.has_key) {
        ui.label("Backups made before still open with the old password.");
    }
    if w.found.as_ref().is_some_and(|f| f.plain) {
        let warn = ui.visuals().warn_fg_color;
        ui.colored_label(warn, "This computer has no keyring NotepadEX can use, so the key that writes the backups is in the settings folder, unencrypted. A master password (Preferences > Backup) encrypts it.");
    }
    choose
}

/// What became of the last ones.
fn outcome(ui: &mut Ui, saved: &Saved) {
    let last = saved.made.last().filter(|_| saved.last_ms > 0);
    if last.is_none() && saved.failed.is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.separator();
    if let Some(file) = last {
        let bytes = size(saved.last_bytes);
        ui.label(crate::said!(
            "Last backup: {}, {bytes}",
            when(saved.last_ms)
        ));
        ui.label(RichText::new(file.display().to_string()).small().weak());
        if !saved.note.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &saved.note);
        }
    }
    if !saved.failed.is_empty() {
        let at = when(saved.failed_ms);
        let text = crate::said!("Not made on {at}: {}.", saved.failed.trim_end_matches('.'));
        ui.colored_label(ui.visuals().error_fg_color, text);
        if saved.is_on() {
            ui.label("NotepadEX tries again every hour.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_round_trips() {
        let mut s = Saved::default();
        assert!(!s.is_on() && s.settings.keep == 5 && s.settings.parts.len() == 4);
        assert_eq!(Saved::parse("damaged {"), s);
        s.settings = Settings {
            every: Every::Week,
            folder: "/backups".into(),
            keep: 3,
            parts: [Part::Settings].into(),
        };
        s.last_ms = 7;
        s.made = vec!["/backups/a.nexbackup".into()];
        s.writing = Some("/backups/b.nexbackup".into());
        s.failed = "why".into();
        s.failures = 2;
        assert_eq!(Saved::parse(&s.to_json()), s);
        assert_eq!(Saved::parse(r#"{"keep": 0}"#).settings.keep, 1);
    }

    #[test]
    fn due() {
        let mut s = Saved::default();
        let now = 1_800_000_000_000;
        assert!(!s.is_due(now));
        s.settings.every = Every::Day;
        assert!(s.is_due(now));
        s.last_ms = now;
        assert!(!s.is_due(now) && !s.is_due(now + 21 * HOUR_MS));
        assert!(s.is_due(now + 23 * HOUR_MS));
        assert_eq!(s.wait(now), LOOK);
        s.settings.every = Every::Week;
        assert!(!s.is_due(now + 6 * 24 * HOUR_MS));
        assert!(s.is_due(now + 7 * 24 * HOUR_MS));
        // the clock was ahead when it was made
        assert!(s.is_due(now - HOUR_MS));
    }

    #[test]
    fn names() {
        let dir = std::env::temp_dir().join(format!("nex-auto-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = |computer: &str| free_name(&dir, computer, 1_798_304_280);
        let first = name("../My PC:1");
        assert_eq!(
            first.file_name().unwrap(),
            "NotepadEX MyPC1 2026-12-26 16-58.nexbackup"
        );
        std::fs::write(&first, "").unwrap();
        assert!(name("MyPC1")
            .to_string_lossy()
            .ends_with("16-58 (2).nexbackup"));
        assert!(name("").ends_with("NotepadEX 2026-12-26 16-58.nexbackup"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
