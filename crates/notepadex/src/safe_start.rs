//! A start that fails must not fail forever.
//!
//! While NotepadEX starts, a file in `<config dir>/starting` says so. It goes
//! away once the window has worked for [`WELL_AFTER`] or was closed. A file
//! that nobody holds any more is therefore a start that ended in a crash, or
//! hung until the user ended it. The next start then asks what to do, before
//! it makes a window or reads anything that may be the cause:
//!
//! * **Start safely**: without plugins, startup scripts, Zed extensions and
//!   the last session. Nothing is changed; the session keeps its unsaved text
//!   for the next normal start. `-safeStart` does the same.
//! * **Return to the previous version**, while an update has not started well
//!   yet ([`crate::update::previous`]).
//! * **Start normally**.
//!
//! The question is a box of the system, as the window may be what fails.

use crate::app::App;
use crate::platform::Launch;
use rfd::{MessageButtons, MessageDialogResult};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TITLE: &str = "NotepadEX";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// A window that answers this long after the launch has started well. After
/// that, one that fails is started again by itself (`crash::restart`).
const WELL_AFTER: Duration = Duration::from_secs(20);
/// The ending of the files in [`dir`].
const ENDING: &str = "start";

const SAFELY: &str = "Start Safely";
const NORMALLY: &str = "Start Normally";

/// This is a safe start.
static SAFE: AtomicBool = AtomicBool::new(false);
static WELL: AtomicBool = AtomicBool::new(false);
static BEGAN: Mutex<Option<Instant>> = Mutex::new(None);
/// This start's file. It stays locked while the process lives.
static HELD: Mutex<Option<(File, PathBuf)>> = Mutex::new(None);

/// Whether plugins, extensions and the last session are left out.
pub fn on() -> bool {
    SAFE.load(Relaxed)
}

/// Whether this version has shown that it can start.
pub fn started_well() -> bool {
    WELL.load(Relaxed)
}

fn dir() -> PathBuf {
    crate::app::local_config_dir().join("starting")
}

// ----- which starts failed --------------------------------------------------

/// A start that failed.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Failed {
    /// It was a safe start.
    safe: bool,
}

/// Notes that this process starts. The file has its name only once it is
/// locked, so nobody takes it for one that was left behind.
fn note(dir: &Path, safe: bool) -> Option<(File, PathBuf)> {
    std::fs::create_dir_all(dir).ok()?;
    let new = dir.join(format!("{}.new", std::process::id()));
    let path = new.with_extension(ENDING);
    let write = || -> std::io::Result<File> {
        let mut file = File::create(&new)?;
        // where files cannot be locked, nothing can be told from them
        file.try_lock().map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut file, content(CURRENT, safe).as_bytes())?;
        std::fs::rename(&new, &path)?;
        Ok(file)
    };
    let file = write();
    if file.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    Some((file.ok()?, path))
}

fn content(version: &str, safe: bool) -> String {
    format!("{version}\n{}", if safe { "safe" } else { "normal" })
}

/// Takes away what failed starts left, and says whether this version was
/// among them. Another version deserves a normal start first.
fn take_failed(dir: &Path) -> Option<Failed> {
    let mut found: Option<Failed> = None;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| x != ENDING) {
            continue;
        }
        let Ok(file) = File::options().read(true).write(true).open(&path) else {
            continue;
        };
        // held: that NotepadEX is running
        if file.try_lock().is_err() {
            continue;
        }
        let text = std::io::read_to_string(&file).unwrap_or_default();
        drop(file);
        let _ = std::fs::remove_file(&path);
        if let Some((CURRENT, how)) = text.split_once('\n') {
            let safe = how == "safe" || found.is_some_and(|f| f.safe);
            found = Some(Failed { safe });
        }
    }
    found
}

// ----- the start ------------------------------------------------------------

/// Before anything is loaded: asks what to do when the last start failed.
/// True when the previous version was started instead of this one.
pub fn begin(launch: &mut Launch) -> bool {
    let dir = dir();
    if launch.safe_start {
        take_failed(&dir);
        leave_out(launch);
    } else if launch.is_plain() && !launch.cmdline.quick_print && !scripted() {
        if let Some(failed) = take_failed(&dir) {
            let back = crate::update::previous();
            match ask(failed, back.as_ref()) {
                Choice::Safely => leave_out(launch),
                Choice::Back if back.as_ref().is_some_and(|b| b.at_once()) => {
                    match crate::update::go_back() {
                        Ok(exe) => {
                            // with the files it was to open
                            start_again(&exe, std::env::args_os().skip(1));
                            return true;
                        }
                        Err(e) => {
                            rfd::MessageDialog::new()
                                .set_level(rfd::MessageLevel::Error)
                                .set_title(TITLE)
                                .set_description(format!(
                                    "The previous version could not be put back: {e}\n\nNotepadEX starts safely instead."
                                ))
                                .show();
                            leave_out(launch);
                        }
                    }
                }
                // its package is downloaded first, which needs a window
                Choice::Back => {
                    leave_out(launch);
                    GO_BACK.store(true, Relaxed);
                }
                Choice::Normally => {}
            }
        }
    }
    begin_again(launch);
    false
}

/// The start begins, or goes on after a question that may have waited long.
pub fn begin_again(launch: &Launch) {
    *BEGAN.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    // a run without a session is of a script or another program, mostly
    if (!launch.no_session || on()) && !scripted() {
        *held() = note(&dir(), on());
    }
}

/// A measurement or a screenshot (`bench/run.py`): nobody could answer, and
/// it ends the program without closing it.
pub fn scripted() -> bool {
    ["NOTEPADEX_BENCH", "NOTEPADEX_SCREENSHOT"]
        .iter()
        .any(|v| std::env::var_os(v).is_some())
}

/// The answer was to return to the previous version, by the updater.
static GO_BACK: AtomicBool = AtomicBool::new(false);

fn held() -> std::sync::MutexGuard<'static, Option<(File, PathBuf)>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

fn leave_out(launch: &mut Launch) {
    SAFE.store(true, Relaxed);
    crate::npp::DISABLED.store(true, Relaxed);
    launch.no_session = true;
    launch
        .cmdline
        .title_add
        .get_or_insert_with(|| "Safe start".into());
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
    Safely,
    Back,
    Normally,
}

fn ask(failed: Failed, back: Option<&crate::update::Previous>) -> Choice {
    let back = back.map(|b| crate::said!("Return to {}", b.name()));
    let buttons = match &back {
        Some(back) => {
            MessageButtons::YesNoCancelCustom(SAFELY.into(), back.clone(), NORMALLY.into())
        }
        None => MessageButtons::OkCancelCustom(SAFELY.into(), NORMALLY.into()),
    };
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(TITLE)
        .set_description(question(failed, back.as_deref(), cfg!(windows)))
        .set_buttons(buttons)
        .show();
    choice(answer, back.as_deref(), cfg!(windows))
}

/// `plain`: the box has the system's own buttons (Windows), so the text says
/// what they do.
fn question(failed: Failed, back: Option<&str>, plain: bool) -> String {
    let mut text = if failed.safe {
        format!("NotepadEX v{CURRENT} did not start properly the last time, although it started safely.")
    } else {
        format!("NotepadEX v{CURRENT} did not start properly the last time.")
    };
    text += "\n\nA safe start leaves out plugins, extensions and the last session. Nothing is deleted: unsaved text stays in the session until the next normal start.";
    if plain {
        text += "\n\n";
        text += &match back {
            Some(back) => format!("Yes: {SAFELY}\nNo: {back}\nCancel: {NORMALLY}"),
            None => crate::said!("OK: {SAFELY}\nCancel: {NORMALLY}"),
        };
    }
    text
}

fn choice(answer: MessageDialogResult, back: Option<&str>, plain: bool) -> Choice {
    match answer {
        MessageDialogResult::Custom(a) if a == NORMALLY => Choice::Normally,
        MessageDialogResult::Custom(a) if Some(a.as_str()) == back => Choice::Back,
        MessageDialogResult::No if back.is_some() => Choice::Back,
        MessageDialogResult::Cancel if plain => Choice::Normally,
        // also when the box could not be shown (Linux without zenity): the
        // window then says what happened, and starts normally with a click
        _ => Choice::Safely,
    }
}

/// Before every frame: has it started well by now?
pub fn frame(ctx: &egui::Context) {
    if started_well() {
        return;
    }
    let Some(began) = *BEGAN.lock().unwrap_or_else(|e| e.into_inner()) else {
        return;
    };
    match WELL_AFTER.checked_sub(began.elapsed()) {
        Some(rest) => ctx.request_repaint_after(rest + Duration::from_millis(50)),
        None => {
            WELL.store(true, Relaxed);
            over();
        }
    }
}

/// The start did not fail: it went well, or the program ends as it should.
pub fn over() {
    if let Some((file, path)) = held().take() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
}

/// The last start failed for a reason that is known and dealt with: nobody
/// is asked about it.
pub fn forgive() {
    take_failed(&dir());
}

/// Before there is a window: NotepadEX starts once more, as it was started.
pub fn again() {
    over();
    if let Ok(exe) = crate::appimage::program() {
        start_again(&exe, std::env::args_os().skip(1));
    }
}

fn start_again(exe: &Path, args: impl IntoIterator<Item = std::ffi::OsString>) {
    let mut command = std::process::Command::new(exe);
    command.args(args).stdin(std::process::Stdio::null());
    let _ = crate::vault::start_window(&mut command).map(crate::platform::let_go);
}

// ----- the window of a safe start -------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Next {
    Normally,
    Back,
}

#[derive(Default)]
pub struct State {
    open: bool,
    back: Option<crate::update::Previous>,
    /// NotepadEX quits and starts again in this way. True once it is
    /// quitting: when it then stays open after all, it does not.
    next: Option<(Next, bool)>,
}

/// NotepadEX quits to start again: it does not go to the system tray.
pub fn leaving(app: &App) -> bool {
    app.safe_start.next.is_some()
}

/// NotepadEX quits, asking about what is not saved as always, and starts
/// again.
pub fn restart(app: &mut App) {
    app.safe_start.next = Some((Next::Normally, false));
    app.pending_commands
        .push(crate::resources::cmd::IDM_FILE_EXIT);
}

/// Once the window is made.
pub fn startup(app: &mut App, ctx: &egui::Context) {
    if !on() {
        return;
    }
    app.safe_start.back = crate::update::previous();
    if GO_BACK.load(Relaxed) {
        crate::update::download_previous(app, ctx);
    } else {
        app.safe_start.open = true;
    }
}

/// The window that says what was left out.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if let Some((next, quitting)) = app.safe_start.next {
        if app.is_exiting() {
            app.safe_start.next = Some((next, true));
        } else if quitting {
            // the save prompt was cancelled: NotepadEX stays open
            app.safe_start.next = None;
        }
    }
    // once the main window is on the screen, or that would cover it
    if !app.safe_start.open {
        return;
    }
    if ctx.cumulative_pass_nr() < 10 {
        ctx.request_repaint();
        return;
    }
    let mut open = true;
    let mut next = None;
    let mut reports = false;
    let mut close = false;
    let back = app.safe_start.back.as_ref().map(|b| b.name());
    crate::os_window::simple(ctx, "safe-start", "Safe Start", 460.0, &mut open, |ui| {
        ui.strong("NotepadEX started safely.");
        ui.label("Plugins, extensions and the last session are left out. Nothing was deleted: the session and its unsaved text open at the next normal start.");
        ui.add_space(4.0);
        ui.label("This window has no session, so save what you write here.");
        if let Some(back) = &back {
            ui.add_space(4.0);
            ui.label(format!(
                "NotepadEX was updated to v{CURRENT}. If it only starts like this, return to {back}."
            ));
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Restart Normally").clicked() {
                next = Some(Next::Normally);
            }
            if let Some(back) = &back {
                if ui.button(crate::said!("Return to {back}")).clicked() {
                    next = Some(Next::Back);
                }
            }
            if ui.button("Crash Reports...").clicked() {
                reports = true;
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    });
    open &= !close;
    if reports {
        crate::crash::open_window(app);
    }
    if let Some(next) = next {
        open = false;
        let at_once = app.safe_start.back.as_ref().is_some_and(|b| b.at_once());
        if next == Next::Back && !at_once {
            crate::update::download_previous(app, ctx);
        } else {
            app.safe_start.next = Some((next, false));
            app.pending_commands
                .push(crate::resources::cmd::IDM_FILE_EXIT);
        }
    }
    app.safe_start.open &= open;
}

/// The program ends, and starts again when it was asked to.
pub fn on_exit(app: &mut App) {
    over();
    let Some((next, _)) = app.safe_start.next else {
        return;
    };
    // the next one is not to hand itself over to this one
    app.session.desktop.release();
    let exe = match next {
        Next::Normally => crate::appimage::program().ok(),
        Next::Back => match crate::update::go_back() {
            Ok(exe) => Some(exe),
            Err(e) => {
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title(TITLE)
                    .set_description(format!("The previous version could not be put back: {e}"))
                    .show();
                None
            }
        },
    };
    if let Some(exe) = exe {
        start_again(&exe, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-start-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_the_starts_that_failed() {
        let dir = folder("failed");
        assert_eq!(take_failed(&dir.join("none")), None);
        // one that is running
        let held = note(&dir, false).unwrap();
        assert_eq!(take_failed(&dir), None);
        assert!(held.1.is_file());
        // its process ended
        drop(held.0);
        assert_eq!(take_failed(&dir), Some(Failed { safe: false }));
        assert!(!held.1.exists());
        assert_eq!(take_failed(&dir), None, "it is told once");
        std::fs::write(dir.join("1.start"), content(CURRENT, true)).unwrap();
        std::fs::write(dir.join("2.start"), content(CURRENT, false)).unwrap();
        assert_eq!(take_failed(&dir), Some(Failed { safe: true }));
        // of another version, or cut short
        std::fs::write(dir.join("3.start"), content("0.0.1", false)).unwrap();
        std::fs::write(dir.join("4.start"), "").unwrap();
        assert_eq!(take_failed(&dir), None);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn understands_the_answers() {
        use MessageDialogResult::{Cancel, Custom, No, Ok, Yes};
        let back = Some("Return to v0.6.8");
        let own = |a: &str, back| choice(Custom(a.into()), back, false);
        assert_eq!(own(SAFELY, None), Choice::Safely);
        assert_eq!(own(NORMALLY, back), Choice::Normally);
        assert_eq!(own("Return to v0.6.8", back), Choice::Back);
        // no box could be shown
        assert_eq!(choice(Cancel, back, false), Choice::Safely);
        // the buttons of Windows
        assert_eq!(choice(Yes, back, true), Choice::Safely);
        assert_eq!(choice(No, back, true), Choice::Back);
        assert_eq!(choice(Ok, None, true), Choice::Safely);
        assert_eq!(choice(Cancel, back, true), Choice::Normally);
        let failed = Failed { safe: false };
        assert!(question(failed, back, true).contains("No: Return to v0.6.8"));
        assert!(!question(failed, back, false).contains("Yes:"));
    }
}
