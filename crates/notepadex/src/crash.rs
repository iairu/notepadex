//! What happens when a part of NotepadEX fails (a Rust panic), so that no
//! text is lost and the rest goes on.
//!
//! * [`part`] and [`area`] run a part of the program: a panel, a dialog, a
//!   command. When it panics, the frame goes on without it. A part that
//!   fails three times in ten seconds is stopped: a panel says so and can
//!   be tried again, anything else is tried again after half a minute.
//! * When the window itself keeps failing, the session is stored and
//!   NotepadEX starts again ([`after_frame`]).
//! * Every failure leaves a report in `<config dir>/crashes`: version,
//!   system, the part and the call stack. Never the text of a document,
//!   and names of files only as far as a library puts them in its message
//!   (quoted text is taken out). Nothing is ever sent by itself. The Crash
//!   Reports window shows them, and when the user asks for it, opens a GitHub
//!   issue to attach one to or has one counted ([`count`]).
//! * A fault that is no panic ends the program at once. Another process then
//!   starts it again ([`crate::relaunch`]).
//! * A window that hangs leaves a report there too ([`crate::freeze`]).
//!
//! The web app is built without unwinding, so there a panic ends it; the
//! browser's storage has the session.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use egui::Ui;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
mod count;

pub const CMD_REPORTS: i32 = 901_990;
pub const TITLE: &str = "Crash Reports";

/// So many failures within [`BURST`] stop a part.
const LIMIT: usize = 3;
const BURST: Duration = Duration::from_secs(10);
/// A stopped part that has no "Try Again" button starts again by itself.
const REST: Duration = Duration::from_secs(30);
/// Reports of failures kept on the disk.
const KEPT: usize = 20;
/// Reports of freezes kept besides: there may be many short ones, and they
/// must not push out the others.
const KEPT_FREEZES: usize = 10;
/// In the name of a report of a freeze.
const FREEZE: &str = "-freeze";
/// Reports written by one run.
const PER_RUN: usize = 10;
/// The end of the name of a report nobody was told about: the failure
/// ended the program.
const CLOSED: &str = "-closed.txt";

// ----- parts ----------------------------------------------------------------

#[derive(Default)]
struct Faults {
    /// When each part failed lately.
    times: HashMap<String, Vec<Instant>>,
    stopped: HashMap<String, Instant>,
    /// The parts running now, the innermost last.
    running: Vec<String>,
    /// Failures since [`after_frame`] looked.
    fresh: usize,
}

thread_local! {
    static FAULTS: RefCell<Faults> = RefCell::new(Faults::default());
}

impl Faults {
    fn failed(&mut self, name: &str, now: Instant) {
        self.fresh += 1;
        let times = self.times.entry(name.to_owned()).or_default();
        times.retain(|t| now.duration_since(*t) < BURST);
        times.push(now);
        if times.len() >= LIMIT {
            times.clear();
            self.stopped.insert(name.to_owned(), now);
        }
    }

    fn is_stopped(&self, name: &str) -> bool {
        self.stopped.contains_key(name)
    }

    fn resume(&mut self, name: &str) {
        self.stopped.remove(name);
        self.times.remove(name);
    }
}

fn faults<R>(f: impl FnOnce(&mut Faults) -> R) -> R {
    FAULTS.with(|x| f(&mut x.borrow_mut()))
}

/// Runs `f`; None when it panicked.
fn guarded<R>(name: &str, f: impl FnOnce() -> R) -> Option<R> {
    // a failure must fail an interface test, not be survived
    #[cfg(test)]
    if crate::uitest::running() {
        return Some(f());
    }
    let depth = faults(|x| {
        x.running.push(name.to_owned());
        x.running.len()
    });
    // it may take too long, too
    let _doing = crate::freeze::doing(name.to_owned());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fail_on_request(name);
        #[cfg(not(target_arch = "wasm32"))]
        crate::freeze::on_request(name);
        f()
    }));
    faults(|x| x.running.truncate(depth - 1));
    if let Err(why) = &result {
        // (NotepadEX is locked: it goes on when it is unlocked)
        if why.is::<nex_core::TextIsSealed>() {
            return None;
        }
        faults(|x| x.failed(name, Instant::now()));
        report::survived();
    }
    result.ok()
}

/// Development hook: `NOTEPADEX_PANIC=terminal,command` makes these parts
/// fail each time they run, `editor*` those that begin with it, and
/// `window@30` only 30 seconds after the launch.
fn fail_on_request(name: &str) {
    static WANTED: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let wanted = WANTED.get_or_init(|| {
        std::env::var("NOTEPADEX_PANIC")
            .map(|v| v.split(',').map(str::to_owned).collect())
            .unwrap_or_default()
    });
    if wanted.iter().any(|w| {
        let (w, after) = w.split_once('@').unwrap_or((w, "0"));
        let named = match w.strip_suffix('*') {
            Some(start) => name.starts_with(start),
            None => w == name,
        };
        named && crate::startup::uptime().as_secs() >= after.parse().unwrap_or(0)
    }) {
        panic!("NOTEPADEX_PANIC asked for it");
    }
}

/// Runs the part `name` of a frame. None when it failed now, or did so
/// often that it rests.
pub fn part<R>(name: &str, f: impl FnOnce() -> R) -> Option<R> {
    if let Some(since) = faults(|x| x.stopped.get(name).copied()) {
        if since.elapsed() < REST {
            return None;
        }
        faults(|x| x.resume(name));
    }
    guarded(name, f)
}

/// Runs `f`, which Windows or a library in another language called, or which
/// must not end what goes on around it. None when it panicked: a panic that
/// left a window procedure would end the program. It does not rest: what
/// calls it needs an answer each time.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn always<R>(name: &str, f: impl FnOnce() -> R) -> Option<R> {
    guarded(name, f)
}

/// Draws the part `name`, a panel or a dialog, in `ui`. One that keeps
/// failing is replaced by a note with a button to try it again.
pub fn area<R>(ui: &mut Ui, name: &str, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    if faults(|x| x.is_stopped(name)) {
        let fill = ui.visuals().panel_fill;
        ui.painter().rect_filled(ui.max_rect(), 0.0, fill);
        egui::Frame::new().inner_margin(12).show(ui, |ui| {
            ui.strong("This part of NotepadEX stopped because of an error.");
            ui.label("Your documents are not affected. A report was written to this computer.");
            ui.add_space(6.0);
            if ui.button("Try Again").clicked() {
                faults(|x| x.resume(name));
                ui.ctx().request_repaint();
            }
        });
        return None;
    }
    let ctx = ui.ctx().clone();
    let result = guarded(name, || f(ui));
    if result.is_none() {
        ctx.request_repaint();
    }
    result
}

// ----- after a failure ------------------------------------------------------

#[derive(Default)]
pub struct State {
    /// The Crash Reports window.
    open: bool,
    /// Opened because the last run was cut short.
    after_crash: bool,
    /// Opened because a part failed in this run.
    failed_now: bool,
    /// Notepad++ plugins that ended the last run and are not loaded in this
    /// one, and whether the user wants them back.
    #[cfg(not(target_arch = "wasm32"))]
    plugins: Vec<(PathBuf, crate::npp::guard::Why, bool)>,
    reports: Vec<report::Entry>,
    selected: Option<PathBuf>,
    /// The report that is being counted, and what came of it.
    #[cfg(not(target_arch = "wasm32"))]
    counting: Option<(PathBuf, Counting)>,
    /// Frames of the window that failed, one after the other.
    bad_frames: u32,
    told: bool,
}

/// Set by the thread that sends it.
#[cfg(not(target_arch = "wasm32"))]
type Counting = std::sync::Arc<Mutex<Option<Result<(), String>>>>;

/// After each frame. `whole`: the frame ran to its end. `viewport`: the
/// window egui drew when it began.
pub fn after_frame(app: &mut App, ctx: &egui::Context, whole: bool, viewport: egui::ViewportId) {
    if crate::platform::IS_WEB {
        return;
    }
    let fresh = faults(|x| std::mem::take(&mut x.fresh));
    if whole {
        app.crash.bad_frames = 0;
    } else {
        app.crash.bad_frames += 1;
    }
    if fresh == 0 {
        return;
    }
    if app.tabs.is_empty() {
        // the failure took the documents with it: the stored session has
        // them, so it must stay as it is
        restart(app, false);
    }
    // what was cut short in a document
    for t in &mut app.tabs {
        t.doc.recover();
    }
    // everything is on the disk before anything else can fail
    let stored = guarded("session", || crate::session::write(app, true)) == Some(true);
    // egui was left in the middle of another window, or cannot draw this one
    if ctx.viewport_id() != viewport || app.crash.bad_frames >= 3 {
        restart(app, true);
    }
    if !app.crash.told {
        app.crash.told = true;
        app.crash.failed_now = true;
        open_window(app);
    }
    if !stored && app.session.persist {
        app.notify(
            ctx,
            "A part of NotepadEX failed. Save your documents: the session could not be stored",
        );
    }
    ctx.request_repaint();
}

/// The graphics driver was reset and does not come back to this process, as
/// after some updates of it: a new one gets the new driver, and draws in
/// another way if there is none. `often`: it came back before, and was reset
/// over and over. Then it is not used again if it was chosen; an update says
/// nothing against it.
#[cfg(not(target_arch = "wasm32"))]
pub fn graphics_lost(app: &mut App, often: bool) {
    eprintln!("NotepadEX: the graphics driver did not come back, starting again");
    if often {
        let directx = crate::graphics::used().starts_with("DirectX");
        let _ = guarded("graphics", || crate::gpu::choice::driver_failed(directx));
    }
    guarded("session", || crate::session::write(app, true));
    restart(app, true);
}

#[cfg(target_arch = "wasm32")]
fn restart(_app: &mut App, _rescue: bool) -> ! {
    panic!("the app cannot go on");
}

/// Ends this run and starts NotepadEX again with the same session.
#[cfg(not(target_arch = "wasm32"))]
fn restart(app: &mut App, rescue: bool) -> ! {
    if rescue {
        let _ = guarded("rescue", || rescue_unsaved(app));
    }
    let _ = guarded("huge files", || crate::huge_view::kept::flush(app));
    report::ended();
    if crate::relaunch::in_a_loop() {
        crate::relaunch::give_up();
    // one that fails right away would do so forever
    } else if crate::startup::uptime() > Duration::from_secs(20) {
        app.session.desktop.release();
        if app.session.persist {
            crate::platform::start_again(&app.session.id);
        } else if let Ok(exe) = crate::appimage::program() {
            let mut command = std::process::Command::new(exe);
            crate::relaunch::mark(&mut command);
            let _ = crate::vault::start_window(command.arg("-nosession"));
        }
    } else {
        // the start failed: the next one asks how
        crate::relaunch::failed();
    }
    std::process::exit(101);
}

/// `<config dir>/recovered`: unsaved text the session does not keep.
#[cfg(not(target_arch = "wasm32"))]
fn recovered_dir() -> PathBuf {
    crate::app::local_config_dir().join("recovered")
}

/// Writes the unsaved documents that the session does not keep into
/// [`recovered_dir`]; a password-protected one stays encrypted.
#[cfg(not(target_arch = "wasm32"))]
fn rescue_unsaved(app: &App) {
    let in_session = app.session.persist && crate::file_prefs::snapshot_mode(app);
    let stamp = crate::file_prefs::stamp(crate::platform::clock_secs());
    for t in &app.tabs {
        let d = &t.doc;
        if !d.is_dirty() || t.split.shadow || d.is_outside() || in_session {
            continue;
        }
        let Ok(bytes) = d.whole_bytes() else { continue };
        let name: String = t
            .name()
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
            .collect();
        let dir = recovered_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = nex_core::safe_write::write(dir.join(format!("{stamp}-{} {name}", t.id)), bytes);
    }
}

/// Saves that were cut short ([`nex_core::safe_write`]): the folder their
/// content waits in.
#[cfg(not(target_arch = "wasm32"))]
pub fn saves_dir() -> PathBuf {
    crate::app::local_config_dir().join("saves")
}

/// At startup, after the session came back: saves that were cut short are
/// opened as unsaved documents, and the reports of the last run are shown.
#[cfg(not(target_arch = "wasm32"))]
pub fn startup(app: &mut App) {
    // they wait for the next normal start, with the session
    if crate::safe_start::on() {
        return;
    }
    for mut u in nex_core::safe_write::unfinished(&saves_dir()) {
        u.path = nex_core::fs::plain(u.path);
        let index = match app
            .tabs
            .iter()
            .position(|t| !t.split.shadow && t.doc.path.as_ref() == Some(&u.path))
        {
            Some(i) => i,
            None => {
                let mut doc = nex_core::Document::from_bytes(&u.bytes);
                doc.path = Some(u.path.clone());
                app.push_tab(doc, String::new());
                app.tabs.len() - 1
            }
        };
        if nex_core::age::is_encrypted(&u.bytes) || crate::csv_view::excel::is_excel(&u.path) {
            // it cannot be shown without its password (or is no text): the
            // file is written again as it was meant to be
            if nex_core::safe_write::write(&u.path, &u.bytes).is_ok() {
                u.done();
            }
            continue;
        }
        let text = nex_core::Document::from_bytes(&u.bytes).text();
        let doc = &mut app.tabs[index].doc;
        doc.set_text(&text);
        doc.mark_dirty();
        if app.session.persist && crate::session::write(app, true) {
            u.done();
        }
        app.crash.after_crash = true;
    }
    // what a crash left next to the open files
    let files: Vec<PathBuf> = app.tabs.iter().filter_map(|t| t.doc.path.clone()).collect();
    std::thread::spawn(move || {
        for f in files {
            nex_core::safe_write::clean_up(&f);
        }
    });
    if report::list().iter().any(|r| r.closed) {
        app.crash.after_crash = true;
    }
    if app.crash.after_crash {
        open_window(app);
    }
}

// ----- the window -----------------------------------------------------------

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [("Help: Crash Reports".to_string(), CMD_REPORTS)].into_iter()
}

pub fn open_window(app: &mut App) {
    let s = &mut app.crash;
    s.open = true;
    s.reports = report::list();
    s.selected = s.reports.first().map(|r| r.path.clone());
}

/// The last run ended in these Notepad++ plugins; they are left out now.
#[cfg(windows)]
pub fn plugins_left_out(app: &mut App, plugins: Vec<(PathBuf, crate::npp::guard::Why)>) {
    app.crash.plugins = plugins.into_iter().map(|(p, w)| (p, w, false)).collect();
    app.crash.after_crash = true;
    open_window(app);
}

/// The Crash Reports window.
#[cfg(target_arch = "wasm32")]
pub fn show(app: &mut App, ctx: &egui::Context) {
    if std::mem::take(&mut app.crash.open) {
        app.notify(ctx, "Crash reports are written by the desktop app only");
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.crash.open {
        return;
    }
    // after a crash it opens with NotepadEX: once the main window is on the
    // screen, or that would cover it
    if ctx.cumulative_pass_nr() < 10 {
        ctx.request_repaint();
        return;
    }
    enum Do {
        Show,
        Issue,
        Count,
        Delete,
        Recovered,
    }
    counted(app, ctx);
    let recovered = std::fs::read_dir(recovered_dir()).is_ok_and(|mut d| d.next().is_some());
    let mut open = true;
    let mut action = None;
    let mut close = false;
    let s = &mut app.crash;
    crate::os_window::simple(ctx, "crash-reports", TITLE, 520.0, &mut open, |ui| {
        if s.after_crash {
            ui.strong(if crate::relaunch::started_again() {
                "NotepadEX crashed and was restarted."
            } else {
                "NotepadEX did not close properly the last time."
            });
            // (a plugin is named below)
            let cause = s
                .reports
                .iter()
                .find(|r| r.closed)
                .map(|r| r.cause.as_str());
            if let Some(cause) = cause.filter(|c| !c.is_empty() && s.plugins.is_empty()) {
                ui.label(format!("Likely cause: {cause}"));
            }
            ui.label("The documents of the last session were opened again. Check the unsaved ones, then save them.");
        } else if s.failed_now {
            ui.strong("A part of NotepadEX failed. The rest goes on.");
            ui.label("Your open documents are still here. It is a good moment to save them.");
        }
        if recovered {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Unsaved text that is not part of the session was put into a folder.");
                if ui.button("Open Folder").clicked() {
                    action = Some(Do::Recovered);
                }
            });
        }
        for (dll, why, back) in &mut s.plugins {
            let name = dll.file_stem().unwrap_or_default().to_string_lossy();
            ui.add_space(6.0);
            ui.strong(format!("Notepad++ plugin: {name}"));
            ui.horizontal_wrapped(|ui| {
                if *back {
                    ui.label("NotepadEX loads it again the next time it starts.");
                    return;
                }
                ui.label(why.text());
                let root = crate::npp::user_plugin_dir();
                if ui
                    .button("Run It Separately")
                    .on_hover_text("From the next start on, in a process of its own: a crash of the plugin then does not close NotepadEX. A few plugins may miss something there.")
                    .clicked()
                {
                    let mut places = crate::npp::guard::places(&root);
                    places.choose(dll, true);
                    *back = places.store(&root).is_ok()
                        && crate::npp::guard::allow(&root, dll).is_ok();
                }
                if ui
                    .button("Load It Again")
                    .on_hover_text("From the next start on. Plugins Admin can do this later, too.")
                    .clicked()
                {
                    *back = crate::npp::guard::allow(&root, dll).is_ok();
                }
            });
        }
        ui.add_space(6.0);
        if s.reports.is_empty() {
            ui.label("There are no crash reports.");
        } else {
            ui.label("Reports are kept on this computer. Nothing is sent by itself.");
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for r in &s.reports {
                        let on = s.selected.as_ref() == Some(&r.path);
                        let row = ui.selectable_label(on, &r.label);
                        if row.clicked() {
                            s.selected = Some(r.path.clone());
                        }
                        if row.double_clicked() {
                            action = Some(Do::Show);
                        }
                    }
                });
        }
        let selected = s
            .reports
            .iter()
            .find(|r| Some(&r.path) == s.selected.as_ref());
        let crash = selected.and_then(|r| r.crash.as_ref());
        let was_counted = selected.is_some_and(|r| r.counted);
        if let Some(crash) = crash {
            ui.add_space(6.0);
            ui.label(if was_counted {
                "This one was counted. Thank you.".to_owned()
            } else {
                format!(
                    "Count This Crash tells the developer only this: {}",
                    crash.text()
                )
            });
        }
        ui.add_space(8.0);
        crate::narrow::row(ui, |ui| {
            let any = s.selected.is_some();
            let can_count = crash.is_some() && !was_counted && s.counting.is_none();
            if ui
                .add_enabled(can_count, egui::Button::new("Count This Crash"))
                .on_hover_text(
                    "Sends the line above to notepadex.com, once: which version fails, and where. No text, no names of files and nothing about you.",
                )
                .clicked()
            {
                action = Some(Do::Count);
            }
            if ui
                .add_enabled(any, egui::Button::new("Show Report"))
                .clicked()
            {
                action = Some(Do::Show);
            }
            if ui
                .add_enabled(any, egui::Button::new("Report on GitHub..."))
                .on_hover_text(
                    "Opens a new issue in the browser, and the folder with the report for you to attach",
                )
                .clicked()
            {
                action = Some(Do::Issue);
            }
            if ui.add_enabled(any, egui::Button::new("Delete")).clicked() {
                action = Some(Do::Delete);
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    });
    let selected = app.crash.selected.clone();
    match (action, selected) {
        (Some(Do::Recovered), _) => {
            let _ = crate::platform::open_with_system(&recovered_dir().display().to_string());
        }
        (Some(Do::Show), Some(path)) => {
            // under the name it keeps
            app.open_path(&report::seen(&path));
            close = true;
        }
        (Some(Do::Issue), Some(path)) => {
            let path = report::seen(&path);
            let _ = crate::platform::reveal_in_file_manager(&path);
            if let Err(e) = crate::platform::open_url(ctx, &issue_url()) {
                app.dialogs.message(TITLE, e.to_string());
            }
            open_window(app);
        }
        (Some(Do::Count), Some(path)) => {
            let reports = &app.crash.reports;
            let crash = reports.iter().find(|r| r.path == path);
            if let Some(crash) = crash.and_then(|r| r.crash.clone()) {
                let slot = Counting::default();
                app.crash.counting = Some((path, slot.clone()));
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let r = crash.send();
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                    ctx.request_repaint();
                });
            }
        }
        (Some(Do::Delete), Some(path)) => {
            let _ = std::fs::remove_file(path);
            open_window(app);
        }
        _ => {}
    }
    if close || !open {
        // told: they are not shown by themselves again
        for r in report::list() {
            report::seen(&r.path);
        }
        app.crash.open = false;
        app.crash.after_crash = false;
        app.crash.plugins.clear();
        app.crash.failed_now = false;
    }
}

/// Takes the answer of the counter.
#[cfg(not(target_arch = "wasm32"))]
fn counted(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.crash;
    let answer = s.counting.as_ref().and_then(|(path, slot)| {
        let answer = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        answer.map(|a| (path.clone(), a))
    });
    let Some((path, answer)) = answer else { return };
    s.counting = None;
    match answer {
        Ok(()) => {
            count::mark(&path);
            if let Some(r) = s.reports.iter_mut().find(|r| r.path == path) {
                r.counted = true;
            }
            app.notify(ctx, "The crash was counted. Thank you.");
        }
        Err(e) => app
            .dialogs
            .message(TITLE, format!("The crash was not counted:\n{e}")),
    }
}

/// A new issue with the version and the system filled in, and nothing
/// from the report: the user attaches it.
fn issue_url() -> String {
    let platform = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        _ => "Linux",
    };
    let version = format!(
        "NotepadEX v{} on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
    .replace(' ', "%20");
    format!(
        "https://github.com/iairu/notepadex/issues/new?template=bug_report.yml&platform={platform}&environment={version}"
    )
}

/// Remembers command `id` for the reports.
pub fn command(id: i32) {
    report::command(id);
}

/// Start of the program: from here on a panic writes a report.
#[cfg(not(target_arch = "wasm32"))]
pub fn install() {
    nex_core::safe_write::set_recovery_dir(Some(saves_dir()));
    report::install(crate::app::local_config_dir().join("crashes"));
    crate::freeze::install();
}

// ----- reports --------------------------------------------------------------

pub mod report {
    use super::*;
    use std::collections::VecDeque;

    pub struct Entry {
        pub path: PathBuf,
        pub label: String,
        pub closed: bool,
        /// What most likely ended the program, when that was found out
        /// ([`crate::relaunch`]).
        pub cause: String,
        /// What "Count This Crash" sends, and whether it did.
        #[cfg(not(target_arch = "wasm32"))]
        pub crash: Option<count::Crash>,
        #[cfg(not(target_arch = "wasm32"))]
        pub counted: bool,
    }

    /// Begins the line with the cause.
    pub const CAUSE: &str = "Likely cause: ";

    #[derive(Default)]
    struct Writer {
        dir: PathBuf,
        /// Written in this run: where, and in which part.
        written: Vec<String>,
        /// The report of a panic on the window's thread, until it is known
        /// whether the program lives on.
        open: Option<PathBuf>,
        last: Option<PathBuf>,
        commands: VecDeque<i32>,
    }

    static WRITER: Mutex<Option<Writer>> = Mutex::new(None);

    fn writer<R>(f: impl FnOnce(&mut Writer) -> R) -> Option<R> {
        WRITER
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .map(f)
    }

    pub fn command(id: i32) {
        writer(|w| {
            if w.commands.len() == 10 {
                w.commands.pop_front();
            }
            w.commands.push_back(id);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn install(dir: PathBuf) {
        #[cfg(windows)]
        native::install(&dir);
        *WRITER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Writer {
            dir,
            ..Default::default()
        });
        let window = std::thread::current().id();
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !nex_core::panics::expected() {
                before(info);
                write(info, std::thread::current().id() == window);
            }
        }));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn write(info: &std::panic::PanicHookInfo<'_>, window: bool) {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let place = info.location().map(|l| l.to_string()).unwrap_or_default();
        // the hook runs inside the part that failed; it may even be
        // running in the middle of `faults`
        let running = FAULTS
            .try_with(|x| x.try_borrow().map(|x| x.running.join(" > ")).ok())
            .ok()
            .flatten()
            .unwrap_or_default();
        let stack = std::backtrace::Backtrace::force_capture().to_string();
        let thread = std::thread::current()
            .name()
            .unwrap_or("without a name")
            .to_owned();
        writer(|w| {
            let key = format!("{running} {place}");
            if w.written.contains(&key) || w.written.len() >= PER_RUN {
                return;
            }
            let commands: Vec<String> = w.commands.iter().map(i32::to_string).collect();
            let text = format!(
                "NotepadEX crash report\n\
                 \n\
                 Version: {}\n\
                 System: {} {}\n\
                 Time: {} UTC\n\
                 Running for: {} seconds\n\
                 Part: {}\n\
                 Thread: {thread}\n\
                 Error: {}\n\
                 Place: {}\n\
                 Last commands: {}\n\
                 \n\
                 Call stack:\n{}\n",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                time(),
                crate::startup::uptime().as_secs(),
                if running.is_empty() { "none" } else { &running },
                without_text(&message),
                without_home(&place),
                commands.join(" "),
                without_home(&stack),
            );
            let name = format!(
                "crash-{}-{}-{}",
                crate::file_prefs::stamp(nex_session::now_ms() as i64 / 1000),
                std::process::id(),
                w.written.len(),
            );
            w.written.push(key);
            let end = if window { CLOSED } else { ".txt" };
            let path = w.dir.join(format!("{name}{end}"));
            let _ = std::fs::create_dir_all(&w.dir);
            if std::fs::write(&path, text).is_ok() {
                w.last = Some(path.clone());
                if window {
                    w.open = Some(path);
                }
            }
            prune(&w.dir);
        });
    }

    /// The report of a window that hangs ([`crate::freeze`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub struct Freeze {
        /// Its path without the end that says whether it is over.
        path: String,
        began: String,
        dir: PathBuf,
    }

    /// What a [`Freeze`] says besides the usual.
    #[cfg(not(target_arch = "wasm32"))]
    pub struct Details {
        /// What ran most of the time.
        pub part: String,
        /// The function that hung, with its file and line.
        pub place: String,
        pub documents: String,
        /// All that ran, a line each.
        pub running: String,
        /// The call stack with its title, or empty.
        pub stack: String,
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl Freeze {
        /// Number `n` of this run.
        pub fn new(n: usize) -> Option<Freeze> {
            let dir = writer(|w| w.dir.clone())?;
            let name = format!(
                "crash-{}-{}{FREEZE}{n}",
                crate::file_prefs::stamp(nex_session::now_ms() as i64 / 1000),
                std::process::id(),
            );
            Some(Freeze {
                path: dir.join(name).to_string_lossy().into_owned(),
                began: time(),
                dir,
            })
        }

        /// Writes it (again). Until it is `over`, it counts as one that
        /// ended the program: the user may be about to do that.
        pub fn write(&self, error: &str, d: &Details, over: bool) {
            let commands = writer(|w| {
                let ids: Vec<String> = w.commands.iter().map(i32::to_string).collect();
                ids.join(" ")
            });
            let text = format!(
                "NotepadEX freeze report\n\
                 \n\
                 Version: {}\n\
                 System: {} {}\n\
                 Time: {} UTC\n\
                 Running for: {} seconds\n\
                 Part: {}\n\
                 Error: {error}\n\
                 Place: {}\n\
                 Documents: {}\n\
                 Last commands: {}\n\
                 \n\
                 What was running:\n{}\n{}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                self.began,
                crate::startup::uptime().as_secs(),
                d.part,
                d.place,
                d.documents,
                commands.unwrap_or_default(),
                d.running,
                d.stack,
            );
            let closed = PathBuf::from(format!("{}{CLOSED}", self.path));
            let _ = std::fs::create_dir_all(&self.dir);
            if over {
                let _ = std::fs::write(format!("{}.txt", self.path), text);
                let _ = std::fs::remove_file(closed);
            } else {
                let _ = std::fs::write(closed, text);
            }
            prune(&self.dir);
        }
    }

    /// The time now (UTC), as "2026-12-22 17:11:36".
    #[cfg(not(target_arch = "wasm32"))]
    pub fn time() -> String {
        let s = crate::file_prefs::stamp(nex_session::now_ms() as i64 / 1000);
        match s.split_once('_') {
            Some((d, t)) if t.len() == 6 => format!("{d} {}:{}:{}", &t[..2], &t[2..4], &t[4..]),
            _ => s,
        }
    }

    /// The window lives on after the panic just reported.
    pub fn survived() {
        writer(|w| {
            if let Some(path) = w.open.take() {
                w.last = Some(seen(&path));
            }
        });
    }

    /// The program ends because of what was reported last.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn ended() {
        writer(|w| {
            if let Some(path) = w.last.take() {
                let name = path.to_string_lossy();
                if let Some(name) = name
                    .strip_suffix(".txt")
                    .filter(|n| !n.ends_with("-closed"))
                {
                    let _ = std::fs::rename(&path, format!("{name}{CLOSED}"));
                }
            }
        });
    }

    /// The user knows of the report: its name says so from now on.
    pub fn seen(path: &Path) -> PathBuf {
        let name = path.to_string_lossy();
        let Some(name) = name.strip_suffix(CLOSED) else {
            return path.to_path_buf();
        };
        let to = PathBuf::from(format!("{name}.txt"));
        match std::fs::rename(path, &to) {
            Ok(()) => to,
            Err(_) => path.to_path_buf(),
        }
    }

    fn files(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().is_some_and(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with("crash-") && n.ends_with(".txt")
                })
            })
            .collect();
        // the date is in the name
        files.sort();
        files.reverse();
        files
    }

    fn prune(dir: &Path) {
        let (freezes, failures): (Vec<_>, Vec<_>) = files(dir).into_iter().partition(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().contains(FREEZE))
        });
        let old = failures.into_iter().skip(KEPT);
        for old in old.chain(freezes.into_iter().skip(KEPT_FREEZES)) {
            let _ = std::fs::remove_file(old);
        }
    }

    /// The reports, the newest first.
    pub fn list() -> Vec<Entry> {
        let Some(dir) = writer(|w| w.dir.clone()) else {
            return Vec::new();
        };
        files(&dir)
            .into_iter()
            .map(|path| {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let field = |name: &str| {
                    text.lines()
                        .find_map(|l| l.strip_prefix(name))
                        .unwrap_or_default()
                        .trim()
                        .to_owned()
                };
                Entry {
                    label: format!("{}   {}", field("Time:"), field("Error:")),
                    closed: path.to_string_lossy().ends_with(CLOSED),
                    cause: field(CAUSE),
                    #[cfg(not(target_arch = "wasm32"))]
                    crash: count::Crash::of(&text),
                    #[cfg(not(target_arch = "wasm32"))]
                    counted: count::is_counted(&text),
                    path,
                }
            })
            .collect()
    }

    /// The message of a panic without what it quotes: Rust puts the string
    /// that was cut wrongly into it, which may be a user's text.
    pub fn without_text(message: &str) -> String {
        const KEEP: [&str; 6] = [
            "Option::unwrap()",
            "Result::unwrap()",
            "Option::expect()",
            "None",
            "Err",
            "left == right",
        ];
        let line = message.lines().next().unwrap_or_default();
        // "... of `<the whole string>`": it may hold any character; nor is a
        // "..." searched for its end
        let (line, cut) = match ["of `", "inside '", "\""]
            .iter()
            .filter_map(|m| line.find(m))
            .min()
        {
            Some(at) => (&line[..at], " (text left out)"),
            None => (line, ""),
        };
        let mut out = String::new();
        let mut rest = line;
        while let Some(at) = rest.find('`') {
            out += &rest[..at];
            let after = &rest[at + 1..];
            let Some(end) = after.find('`') else {
                rest = "(text left out)";
                break;
            };
            let inside = &after[..end];
            out += "`";
            out += if KEEP.contains(&inside) {
                inside
            } else {
                "..."
            };
            out += "`";
            rest = &after[end + 1..];
        }
        out += rest;
        out += cut;
        out.trim().to_owned()
    }

    /// The home folder has the user's name in it.
    fn without_home(text: &str) -> String {
        let home = ["USERPROFILE", "HOME"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .find(|h| h.len() > 3);
        match home {
            Some(h) => text.replace(&h, "~"),
            None => text.to_owned(),
        }
    }

    /// Faults that are not Rust's (an access violation in a Notepad++
    /// plugin or a driver) end the program at once. Windows tells the
    /// program first, which writes where it happened: code and module.
    #[cfg(windows)]
    pub mod native {
        use super::*;
        use std::os::windows::ffi::OsStrExt;
        use std::sync::OnceLock;
        use windows_sys::Win32::Foundation::{
            CloseHandle, EXCEPTION_STACK_OVERFLOW, HMODULE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, WriteFile, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE,
        };
        use windows_sys::Win32::System::Diagnostics::Debug::{
            RtlCaptureStackBackTrace, SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
        };
        use windows_sys::Win32::System::LibraryLoader::{
            GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        };

        /// The name and the first lines of the report, made at startup: the
        /// memory cannot be trusted when it is needed.
        static READY: OnceLock<(Vec<u16>, String)> = OnceLock::new();

        pub fn install(dir: &Path) {
            let _ = std::fs::create_dir_all(dir);
            let stamp = crate::file_prefs::stamp(nex_session::now_ms() as i64 / 1000);
            let path = dir.join(format!(
                "crash-{stamp}-{}-native{CLOSED}",
                std::process::id()
            ));
            let path = path.as_os_str().encode_wide().chain([0]).collect();
            let head = format!(
                "NotepadEX crash report\n\nVersion: {}\nSystem: {} {}\nTime: {} UTC (start of the program)\n",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                time(),
            );
            let _ = READY.set((path, head));
            // SAFETY: `filter` has the signature Windows asks for.
            unsafe { SetUnhandledExceptionFilter(Some(filter)) };
        }

        /// Text on the stack.
        pub struct Line {
            bytes: [u8; 1024],
            len: usize,
        }

        impl Line {
            pub fn new() -> Line {
                Line {
                    bytes: [0; 1024],
                    len: 0,
                }
            }

            pub fn text(&self) -> &[u8] {
                &self.bytes[..self.len]
            }
        }

        impl std::fmt::Write for Line {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                let n = s.len().min(self.bytes.len() - self.len);
                self.bytes[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
                self.len += n;
                Ok(())
            }
        }

        /// The file whose code is at `address`.
        unsafe fn module_at(address: *const std::ffi::c_void) -> HMODULE {
            let mut module: HMODULE = std::ptr::null_mut();
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address.cast(),
                &mut module,
            );
            module
        }

        unsafe fn write_name(line: &mut Line, module: HMODULE) {
            use std::fmt::Write;
            if module.is_null() {
                return;
            }
            let mut name = [0u16; 260];
            let len = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
            // the file name alone: its folder may have the user's name
            let name = &name[..len.min(name.len())];
            let start = name
                .iter()
                .rposition(|c| *c == u16::from(b'\\'))
                .map_or(0, |i| i + 1);
            for c in char::decode_utf16(name[start..].iter().copied()) {
                let _ = line.write_char(c.unwrap_or('?'));
            }
        }

        /// The files the code at `address`, which failed on this thread, is in
        /// and was called through (`deep`), with a `|` between them: they
        /// tell the cause (crate::relaunch). Allocates nothing.
        ///
        /// # Safety
        ///
        /// From a handler of exceptions.
        pub unsafe fn write_calls(line: &mut Line, address: *const std::ffi::c_void, deep: bool) {
            use std::fmt::Write;
            let mut last = module_at(address);
            write_name(line, last);
            if !deep {
                return;
            }
            let mut stack = [std::ptr::null_mut(); 62];
            let n = RtlCaptureStackBackTrace(
                0,
                stack.len() as u32,
                stack.as_mut_ptr(),
                std::ptr::null_mut(),
            );
            // the innermost ones are the handler and what called it: those of
            // the fault come after its address
            let stack = &stack[..usize::from(n)];
            let at = |p: &*mut std::ffi::c_void| p.cast_const() == address;
            let from = stack.iter().position(at).unwrap_or(0);
            for p in &stack[from..] {
                let module = module_at(*p);
                if module != last {
                    last = module;
                    let _ = line.write_char('|');
                    write_name(line, module);
                }
            }
        }

        unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
            const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
            let (Some((path, head)), Some(info)) = (READY.get(), info.as_ref()) else {
                return EXCEPTION_CONTINUE_SEARCH;
            };
            let Some(record) = info.ExceptionRecord.as_ref() else {
                return EXCEPTION_CONTINUE_SEARCH;
            };
            let address = record.ExceptionAddress;
            crate::npp::guard::crashed_at(address);
            let module = module_at(address);
            let mut line = Line::new();
            use std::fmt::Write;
            let _ = write!(
                line,
                "Error: exception {:08X} in ",
                record.ExceptionCode as u32
            );
            write_name(&mut line, module);
            let _ = write!(
                line,
                "\nPlace: +{:X}\nCalls: ",
                (address as usize).wrapping_sub(module as usize)
            );
            let deep = record.ExceptionCode != EXCEPTION_STACK_OVERFLOW;
            write_calls(&mut line, address, deep);
            let _ = line.write_char('\n');
            let file = CreateFileW(
                path.as_ptr(),
                FILE_GENERIC_WRITE,
                0,
                std::ptr::null(),
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if file != INVALID_HANDLE_VALUE {
                let mut done = 0;
                for part in [head.as_bytes(), line.text()] {
                    WriteFile(
                        file,
                        part.as_ptr(),
                        part.len() as u32,
                        &mut done,
                        std::ptr::null_mut(),
                    );
                }
                CloseHandle(file);
            }
            EXCEPTION_CONTINUE_SEARCH
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reports_have_no_text_of_documents() {
            // the messages Rust makes, with a secret in the text
            let secret = "my \"secret\" `é` text";
            for f in [
                (|s: &str| s[..14].len()) as fn(&str) -> usize,
                |s| s[..500].len(),
                |s| {
                    let (from, to) = (9, 2);
                    s[from..to].len()
                },
                |s| s.parse::<usize>().map_err(|_| s.to_owned()).unwrap(),
            ] {
                let s = secret.to_owned();
                let e = std::panic::catch_unwind(move || f(&s)).unwrap_err();
                let message = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap();
                let clean = without_text(&message);
                assert!(!clean.contains("secret"), "{message} -> {clean}");
                assert!(!clean.contains('é'), "{message} -> {clean}");
                assert!(!clean.is_empty());
            }
            assert_eq!(
                without_text("called `Option::unwrap()` on a `None` value"),
                "called `Option::unwrap()` on a `None` value"
            );
            assert_eq!(
                without_text("index out of bounds: the len is 3 but the index is 7"),
                "index out of bounds: the len is 3 but the index is 7"
            );
        }

        #[test]
        fn a_report_is_shown_once() {
            let dir = std::env::temp_dir().join(format!("nex-crash-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for i in 0..KEPT + 3 {
                std::fs::write(dir.join(format!("crash-{i:03}{CLOSED}")), "x").unwrap();
            }
            std::fs::write(dir.join("mine.txt"), "x").unwrap();
            for i in 0..KEPT_FREEZES + 3 {
                std::fs::write(dir.join(format!("crash-9{i:02}{FREEZE}0.txt")), "x").unwrap();
            }
            prune(&dir);
            let mut found = files(&dir);
            assert_eq!(found.len(), KEPT + KEPT_FREEZES);
            found.drain(..KEPT_FREEZES);
            assert!(found[0].ends_with(format!("crash-{:03}{CLOSED}", KEPT + 2)));
            let to = seen(&found[0]);
            assert!(to.is_file() && !to.to_string_lossy().contains("closed"));
            assert_eq!(seen(&to), to);
            assert!(dir.join("mine.txt").exists());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_that_keeps_failing_rests() {
        let name = "test part";
        assert_eq!(part(name, || 5), Some(5));
        for _ in 0..LIMIT {
            assert!(!faults(|x| x.is_stopped(name)));
            assert_eq!(part(name, || -> u8 { panic!("a test") }), None);
        }
        assert!(faults(|x| x.is_stopped(name)));
        assert_eq!(part(name, || 5), None, "not run");
        assert_eq!(part("another", || 5), Some(5));
        faults(|x| x.resume(name));
        assert_eq!(part(name, || 5), Some(5));
        assert!(faults(|x| x.running.is_empty()));
    }

    #[test]
    fn a_panel_that_fails_leaves_the_others() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        for _ in 0..5 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                egui::Panel::left("bad").show(ui, |ui| {
                    area(ui, "bad", |ui| {
                        ui.label("before");
                        ui.horizontal(|_| panic!("a test"));
                    })
                });
                egui::CentralPanel::default().show(ui, |ui| {
                    if area(ui, "good", |ui| ui.label("fine")).is_some() {
                        drawn += 1;
                    }
                });
            });
            out.textures_delta.clear();
        }
        assert!(drawn >= 5);
        assert!(faults(|x| x.is_stopped("bad")));
        assert!(!faults(|x| x.is_stopped("good")));
    }
}
