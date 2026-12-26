//! NotepadEX starts again after a hard crash.
//!
//! A panic is dealt with inside the program ([`crate::crash`]). A fault in a
//! graphics driver, in a plugin that runs inside NotepadEX or in the program
//! itself ends the process at once, and nothing in it can start another one
//! reliably. So a second process of NotepadEX ([`ARGUMENT`]) waits for the
//! first to end. It draws nothing and reads no settings.
//!
//! * What it has to know comes over its standard input ([`say`]): the session
//!   of the window, what draws it, and that the window is closing.
//! * When the pipe ends, the process has ended. Only an end that nothing but
//!   a fault leads to counts as a crash: on Windows an exit code that is an
//!   exception's ([`windows`]), elsewhere a signal of a fault, which the
//!   process tells before it dies ([`signals`]). Quitting, the Task Manager,
//!   `kill` and signing out do not.
//! * A panic that nothing could deal with counts too ([`failed`]). On Windows
//!   it may follow a fault while the window is drawn: Windows can drop that
//!   where it called the window, and the program goes on in pieces.
//! * It finds out the likely cause ([`cause`]), adds it to the report in
//!   `<config dir>/crashes`, and starts NotepadEX with the same session. The
//!   Crash Reports window then says what happened.
//! * That happens once. A NotepadEX that was started like this ([`AGAIN`])
//!   and crashes within [`HEALTHY`] is not started again: a message says why,
//!   and asks. The same holds for a window that keeps panicking.
//! * A crash of a window that has been closed starts nothing.
//! * A crash in the first seconds starts NotepadEX as it was started before,
//!   and [`crate::safe_start`] asks what to do.
//!
//! Windows without a session (`-nosession`, `--wait`, a safe start) have no
//! such process: there is nothing to come back to.
//!
//! Development hook: `NOTEPADEX_FAULT=access@25` crashes 25 seconds after the
//! launch by reading a bad address, `abort@25` by giving up as the C library
//! does. `access*@25` crashes the one that is started again, too.

mod cause;
#[cfg(unix)]
mod signals;
#[cfg(windows)]
mod windows;

use cause::Cause;
use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ARGUMENT: &str = "--start-again-after";
/// In the environment of a NotepadEX that was started after a crash.
const AGAIN: &str = "NOTEPADEX_STARTED_AGAIN";
const FAULT: &str = "NOTEPADEX_FAULT";
/// A NotepadEX that ran for this long is not in a crash loop.
const HEALTHY: Duration = Duration::from_secs(30 * 60);
/// A crash before this is one of the start (as `safe_start::WELL_AFTER`).
const EARLY: Duration = Duration::from_secs(20);

#[cfg(unix)]
use signals as system;
#[cfg(windows)]
use windows as system;

// ----- the process that may crash -------------------------------------------

/// This NotepadEX was started because another one crashed.
static STARTED_AGAIN: AtomicBool = AtomicBool::new(false);

struct Talk {
    pipe: Option<std::process::ChildStdin>,
    /// What there was to say before the other process ran.
    before: Vec<u8>,
    on: bool,
}

static TALK: Mutex<Talk> = Mutex::new(Talk {
    pipe: None,
    before: Vec::new(),
    on: false,
});

fn talk() -> std::sync::MutexGuard<'static, Talk> {
    TALK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads what the process that started this one says. While there is no
/// other thread.
pub fn begin() {
    // programs started from here must not get it
    if std::env::var_os(AGAIN).is_some() {
        std::env::remove_var(AGAIN);
        STARTED_AGAIN.store(true, Relaxed);
    }
}

/// Whether it was started again after a crash.
pub fn started_again() -> bool {
    STARTED_AGAIN.load(Relaxed)
}

/// Whether starting it again once more would be a loop.
pub fn in_a_loop() -> bool {
    started_again() && crate::startup::uptime() < HEALTHY
}

/// Tells a NotepadEX that is about to be started that it follows a crash.
pub fn mark(command: &mut Command) {
    command.env(AGAIN, "1");
}

/// From here on a hard crash starts NotepadEX again. `args`: its own.
pub fn start(launch: &crate::platform::Launch, args: &[OsString]) {
    if launch.no_session || crate::safe_start::scripted() {
        return;
    }
    let Ok(program) = crate::appimage::program() else {
        return;
    };
    talk().on = true;
    system::install();
    let mut command = Command::new(program);
    command
        .arg(ARGUMENT)
        .arg(std::process::id().to_string())
        .arg(if launch.is_plain() { "plain" } else { "window" })
        .arg(if started_again() { "again" } else { "first" })
        .args(args)
        .stdin(Stdio::piped())
        // whoever reads the output of NotepadEX must not wait for this one
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // as it is now: later a driver may be told there which card to use
    command.env_clear().envs(std::env::vars_os());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    // Ctrl+C in a terminal is for NotepadEX
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // the window does not wait for it
    let _ = std::thread::Builder::new()
        .name("start again".into())
        .spawn(move || {
            let Ok(mut child) = command.spawn() else {
                talk().on = false;
                return;
            };
            let mut talk = talk();
            if let Some(mut pipe) = child.stdin.take() {
                let _ = pipe.write_all(&std::mem::take(&mut talk.before));
                system::tell(&pipe);
                talk.pipe = Some(pipe);
            }
            drop(talk);
            crate::platform::let_go(child);
        });
}

/// Tells the other process something: a line.
fn say(line: &str) {
    let mut talk = talk();
    if !talk.on {
        return;
    }
    let line = format!("{line}\n");
    match &mut talk.pipe {
        Some(pipe) => {
            if pipe.write_all(line.as_bytes()).is_err() {
                talk.on = false;
            }
        }
        None => talk.before.extend_from_slice(line.as_bytes()),
    }
}

/// Before every frame.
pub fn frame(app: &crate::app::App) {
    thread_local! {
        static TOLD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    }
    TOLD.with_borrow_mut(|told| {
        if app.session.persist && *told != app.session.id {
            told.clone_from(&app.session.id);
            say(&format!("session {told}"));
        }
    });
    #[cfg(windows)]
    if windows::survived() {
        say("alive");
    }
    fail_on_request();
}

/// What the window is about to be drawn with.
pub fn graphics(name: &str) {
    say(&format!("graphics {name}"));
}

/// The window closes, or is back because there is something to ask.
pub fn closing(closes: bool) {
    say(if closes { "closing" } else { "open" });
}

/// The window kept panicking in a NotepadEX that was started again. It ends,
/// and the other process says so.
pub fn give_up() {
    say("gave up");
}

/// NotepadEX ends because of a panic, and has not started another one.
pub fn failed() {
    say("failed");
}

fn fail_on_request() {
    static WANTED: std::sync::OnceLock<Option<(bool, u64)>> = std::sync::OnceLock::new();
    let wanted = WANTED.get_or_init(|| {
        let wanted = std::env::var(FAULT).ok()?;
        let (how, after) = wanted.split_once('@')?;
        Some((how.starts_with("access"), after.parse().ok()?))
    });
    let Some((access, after)) = *wanted else {
        return;
    };
    if crate::startup::uptime().as_secs() < after {
        return;
    }
    if access {
        // SAFETY: none. It is to crash.
        unsafe { std::hint::black_box(std::ptr::dangling::<u64>()).read_volatile() };
    }
    std::process::abort();
}

// ----- the process that waits -----------------------------------------------

/// What it was told.
#[derive(Debug, Default, PartialEq)]
struct Told {
    session: Option<String>,
    graphics: String,
    closing: bool,
    gave_up: bool,
    failed: bool,
    /// The files of a fault that may be the reason for what comes after it
    /// (Windows).
    suspect: String,
    /// What the dying process said about its fault ([`signals`]).
    fault: Vec<u8>,
}

impl Told {
    fn read(bytes: &[u8]) -> Told {
        let mut told = Told::default();
        let mut rest = bytes;
        while !rest.is_empty() {
            if rest.starts_with(b"fault ") {
                told.fault = rest.to_vec();
                break;
            }
            let end = rest.iter().position(|b| *b == b'\n');
            let (line, after) = match end {
                Some(end) => (&rest[..end], &rest[end + 1..]),
                None => (rest, &[][..]),
            };
            rest = after;
            let line = String::from_utf8_lossy(line);
            match line.split_once(' ').unwrap_or((&line, "")) {
                ("session", id) => {
                    told.session = Some(id.to_owned()).filter(|id| nex_session::is_valid_id(id));
                }
                ("graphics", name) => told.graphics = name.to_owned(),
                ("closing", _) => told.closing = true,
                ("open", _) => told.closing = false,
                ("gave", _) => told.gave_up = true,
                ("failed", _) => told.failed = true,
                ("suspect", files) => told.suspect = files.to_owned(),
                ("alive", _) => told.suspect.clear(),
                _ => {}
            }
        }
        told
    }
}

/// How the process ended, when that was a crash.
#[derive(Debug, Default)]
struct Fault {
    /// "exception C0000005", "signal 11 (SIGSEGV)".
    error: String,
    /// The exception, or 0.
    code: u32,
    /// The files the code that failed is in: the innermost first, then those
    /// that called it.
    files: Vec<String>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Next {
    Nothing,
    /// The way it was started before.
    AsBefore,
    /// The window with its session.
    Session,
    /// A message, which asks.
    Ask,
}

/// `plain`: it was started without naming a session. `again`: because of
/// another crash.
fn next(told: &Told, ran: Duration, plain: bool, again: bool) -> Next {
    if told.closing {
        Next::Nothing
    } else if told.gave_up || (again && ran < HEALTHY) {
        Next::Ask
    } else {
        way(told, ran, plain)
    }
}

/// How it is started again.
fn way(told: &Told, ran: Duration, plain: bool) -> Next {
    // (safe_start asks at a plain start only)
    if told.session.is_none() || (plain && ran < EARLY) {
        Next::AsBefore
    } else {
        Next::Session
    }
}

/// The process that waits, if that is what this one was started for.
pub fn run_if_asked() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != ARGUMENT {
        return None;
    }
    Some(i32::from(wait(args).is_none()))
}

/// None when it was not told what for.
fn wait(mut args: impl Iterator<Item = OsString>) -> Option<()> {
    let pid: u32 = args.next()?.to_str()?.parse().ok()?;
    let plain = args.next()? == "plain";
    let again = args.next()? == "again";
    let args: Vec<OsString> = args.collect();
    let process = system::Process::open(pid);
    let began = Instant::now();
    let mut bytes = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut bytes);
    let ran = began.elapsed();
    let told = Told::read(&bytes);
    let fault = process.fault(&told).or_else(|| {
        let files = calls(&told.suspect);
        // without one it is a panic of NotepadEX
        let own = || vec!["notepadex".to_owned()];
        told.failed.then(|| Fault {
            error: "a panic".into(),
            code: 0,
            files: if files.is_empty() { own() } else { files },
        })
    });
    if fault.is_none() && !told.gave_up {
        return Some(());
    }
    let cause = match &fault {
        Some(fault) => {
            let plugin = crate::npp::guard::blamed_by(&crate::npp::user_plugin_dir(), pid);
            let cause = cause::find(fault, plugin);
            write_report(pid, ran, &told, fault, &cause);
            cause
        }
        None => Cause::Own,
    };
    // the next start is not to draw with the same card, if it was chosen
    if matches!(cause, Cause::Driver { .. }) {
        crate::gpu::choice::driver_failed(told.graphics.starts_with("DirectX"));
    }
    match next(&told, ran, plain, again) {
        Next::Nothing => {}
        Next::Ask => {
            if ask(&cause) {
                // the driver has failed twice
                let driver = cfg!(windows) && matches!(cause, Cause::Driver { .. });
                let other = match told.graphics.as_str() {
                    "OpenGL" if driver => Some("directx"),
                    "DirectX 12" if driver => Some("software"),
                    _ => None,
                };
                launch(way(&told, ran, plain), &told, &args, other);
            }
        }
        way => launch(way, &told, &args, None),
    }
    Some(())
}

fn launch(way: Next, told: &Told, args: &[OsString], other_graphics: Option<&str>) {
    let Ok(program) = crate::appimage::program() else {
        return;
    };
    let mut command = Command::new(program);
    let graphics = |a: &&OsString| a.to_string_lossy().starts_with("-graphics=");
    match (&told.session, way) {
        (Some(id), Next::Session) => {
            if !is_free(id) {
                return;
            }
            command.args(args.iter().filter(graphics));
            command.arg("--session").arg(id);
        }
        _ => {
            command.args(args);
        }
    }
    if let Some(other) = other_graphics.filter(|_| !args.iter().any(|a| graphics(&a))) {
        command.arg(format!("-graphics={other}"));
    }
    // one that is to happen once
    if std::env::var(FAULT).is_ok_and(|f| !f.contains('*')) {
        command.env_remove(FAULT);
    }
    mark(&mut command);
    let _ = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Waits until the process that crashed has let go of its session. False
/// when somebody else has it: the user was faster.
fn is_free(id: &str) -> bool {
    let Some(store) = nex_session::store::Store::open_default() else {
        return true;
    };
    (0..30).any(|n| {
        if n > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        store.claim(id).is_some()
    })
}

/// Whether to start NotepadEX once more. No when the message cannot be shown.
fn ask(cause: &Cause) -> bool {
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("NotepadEX")
        .set_description(question(cause))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    answer == rfd::MessageDialogResult::Yes
}

fn question(cause: &Cause) -> String {
    format!(
        "NotepadEX crashed again after it was restarted, so it was not restarted a second time.\n\n\
         Likely cause: {}\n\n\
         The last session was kept, with the unsaved text stored in it.\n\n\
         Open NotepadEX now?",
        cause.text()
    )
}

/// Adds what was found out to the report Windows let the process write, or
/// writes one.
fn write_report(pid: u32, ran: Duration, told: &Told, fault: &Fault, cause: &Cause) {
    let dir = crate::app::local_config_dir().join("crashes");
    let _ = std::fs::create_dir_all(&dir);
    let ending = format!("-{pid}-native-closed.txt");
    let found = reports_of(pid).pop();
    let (path, mut text) = match found {
        Some(path) => {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            // it was begun when the program started
            let now = |l: &str| match l.starts_with("Time: ") {
                true => format!("Time: {} UTC\n", crate::crash::report::time()),
                false => format!("{l}\n"),
            };
            (path, text.lines().map(now).collect())
        }
        None => {
            let stamp = crate::file_prefs::stamp(nex_session::now_ms() as i64 / 1000);
            let file = fault.files.first().map(|f| format!(" in {f}"));
            let text = format!(
                "NotepadEX crash report\n\nVersion: {}\nSystem: {} {}\nTime: {} UTC\nError: {}{}\n",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                crate::crash::report::time(),
                fault.error,
                file.unwrap_or_default(),
            );
            (dir.join(format!("crash-{stamp}{ending}")), text)
        }
    };
    text += &format!(
        "{}{}\nRan for: {} seconds\nGraphics: {}\nFiles: {}\n",
        crate::crash::report::CAUSE,
        cause.text(),
        ran.as_secs(),
        told.graphics,
        fault.files.join(" "),
    );
    let _ = std::fs::write(&path, text);
    if told.closing {
        // nobody missed anything: it is listed, and not shown by itself
        crate::crash::report::seen(&path);
    }
}

/// The reports that say why process `pid` ended: one of a fault is the last.
fn reports_of(pid: u32) -> Vec<PathBuf> {
    let dir = crate::app::local_config_dir().join("crashes");
    let mut found: Vec<PathBuf> = (std::fs::read_dir(dir).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.contains(&format!("-{pid}-"))
                && name.ends_with("-closed.txt")
                && !name.contains("-freeze")
        })
        .collect();
    found.sort_by_key(|p| (p.to_string_lossy().contains("-native-"), p.clone()));
    found
}

/// The files in a list with `|` between them.
fn calls(list: &str) -> Vec<String> {
    once(list.split('|').map(|n| n.trim().to_owned()), 8)
}

/// The name of a file without its folder, which may have the user's name.
fn name_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    Path::new(name).to_string_lossy().into_owned()
}

/// Each file once, in the order they come.
fn once(files: impl Iterator<Item = String>, most: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in files {
        if out.len() == most {
            break;
        }
        if !f.is_empty() && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef";

    #[test]
    fn reads_what_it_is_told() {
        let told = Told::read(
            format!("graphics OpenGL\nsession {ID}\nclosing\nopen\nfault 11 1 2\nclosing\n")
                .as_bytes(),
        );
        assert_eq!(told.session.as_deref(), Some(ID));
        assert_eq!(told.graphics, "OpenGL");
        assert!(!told.closing && !told.gave_up);
        assert_eq!(told.fault, b"fault 11 1 2\nclosing\n");
        let told = Told::read(b"suspect a.dll|b.dll|a.dll\nfailed\n");
        assert!(told.failed);
        assert_eq!(calls(&told.suspect), ["a.dll", "b.dll"]);
        assert!(Told::read(b"suspect a.dll\nalive\n").suspect.is_empty());
        let told = Told::read(b"session ../x\nclosing\ngave up\nsess");
        assert!(told.session.is_none() && told.closing && told.gave_up);
        assert_eq!(Told::read(b""), Told::default());
    }

    #[test]
    fn starts_again_once() {
        let told = Told::read(format!("session {ID}\n").as_bytes());
        let minutes = |m: u64| Duration::from_secs(m * 60);
        assert_eq!(next(&told, minutes(1), true, false), Next::Session);
        // the one started again crashes too
        assert_eq!(next(&told, minutes(1), false, true), Next::Ask);
        assert_eq!(next(&told, minutes(29), false, true), Next::Ask);
        // much later: another crash
        assert_eq!(next(&told, minutes(31), false, true), Next::Session);
        // while it starts: safe_start asks, which it does at plain starts
        let soon = Duration::from_secs(3);
        assert_eq!(next(&told, soon, true, false), Next::AsBefore);
        assert_eq!(next(&told, soon, false, false), Next::Session);
        assert_eq!(next(&Told::default(), soon, true, false), Next::AsBefore);
        assert_eq!(next(&Told::default(), soon, true, true), Next::Ask);
        // the window was closed
        let closed = Told::read(format!("session {ID}\nclosing\n").as_bytes());
        assert_eq!(next(&closed, minutes(1), true, false), Next::Nothing);
        assert_eq!(next(&closed, minutes(1), true, true), Next::Nothing);
        // it kept panicking after it was started again
        let gave_up = Told::read(format!("session {ID}\ngave up\n").as_bytes());
        assert_eq!(next(&gave_up, minutes(1), false, true), Next::Ask);
    }
}
