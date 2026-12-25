//! Shells go on while NotepadEX is updated, started again or has crashed:
//! each is held by a process of its own (crate nex-terminal). The files that
//! lead to those are in `terminal/running` of this computer's settings
//! folder, and the session's file ([`super::saved`]) says which terminal is
//! whose.
//!
//! After NotepadEX was quit they go on for a minute only ([`QUIT`]): nothing
//! is to run for long that nobody sees. The programs of tasks and the shells
//! of dev containers end with NotepadEX, and so does all of a window that
//! does not come back.
//!
//! `"terminal": { "keep_running": false }` in settings.json turns it off.

use super::session::Keep;
use crate::app::App;
use crate::shells::Shell;
use nex_terminal::client::{Place, Starter};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long they go on after a crash, and while an update is installed.
const GONE: Duration = Duration::from_secs(24 * 3600);
/// And after NotepadEX was quit: whoever starts it again at once finds them.
const QUIT: Duration = Duration::from_secs(60);
/// How long quitting waits for their hosts to hear it.
const PATIENCE: Duration = Duration::from_secs(1);

pub fn dir() -> PathBuf {
    crate::app::local_config_dir()
        .join("terminal")
        .join("running")
}

/// How `shell` is kept in this window, if it is.
pub fn of(app: &App, shell: &Shell) -> Option<Keep> {
    let kept = super::saved::wanted(app)
        && crate::settings_json::terminal().keep_running
        && !super::desktop::in_container(shell);
    if !kept {
        return None;
    }
    Some(Keep {
        starter: starter()?,
        place: Place {
            dir: dir(),
            session: app.session.id.clone(),
            alone: GONE,
        },
    })
}

pub fn is_running(host: &str) -> bool {
    nex_terminal::client::is_running(&dir(), host)
}

/// Ends the shells of this session that its file does not know.
pub fn tidy(app: &App, known: &[String]) {
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    nex_terminal::client::tidy(&dir(), &app.session.id, &known);
}

/// The window closes.
pub fn on_exit(app: &mut App) {
    // (without this they end with it, as the panes are dropped)
    if !super::saved::wanted(app) {
        return;
    }
    let time = if crate::update::restarts(app) {
        GONE
    } else {
        QUIT
    };
    let panes = &mut app.terminal.panes;
    for p in panes.values_mut() {
        p.session.leave(time);
    }
    let until = Instant::now() + PATIENCE;
    for p in panes.values() {
        let left = until.saturating_duration_since(Instant::now());
        p.session.wait(left);
    }
}

/// Another NotepadEX is the host: a program that runs can be replaced here.
/// (An AppImage is mounted by whoever runs it, so the file is started.)
#[cfg(all(unix, not(test)))]
fn starter() -> Option<Starter> {
    let program = crate::appimage::program().ok()?;
    // (it is gone when a package was installed meanwhile)
    program.is_file().then(|| Starter {
        program,
        args: vec![nex_terminal::ARGUMENT.into()],
    })
}

/// A small program is the host, `notepadex-terminal.exe`. It runs as a copy
/// in the settings folder: Windows does not replace a program that runs, and
/// an update must not wait for the terminals. Without it, as when only
/// notepadex.exe was copied somewhere, shells end with NotepadEX.
#[cfg(all(windows, not(test)))]
fn starter() -> Option<Starter> {
    use std::sync::OnceLock;
    static COPY: OnceLock<Option<PathBuf>> = OnceLock::new();
    let program = COPY.get_or_init(|| copy().ok()).clone()?;
    Some(Starter {
        program,
        args: vec![nex_terminal::ARGUMENT.into()],
    })
}

#[cfg(all(windows, not(test)))]
fn copy() -> std::io::Result<PathBuf> {
    use sha2::Digest as _;
    const NAME: &str = "notepadex-terminal";
    let exe = std::env::current_exe()?;
    let bytes = std::fs::read(exe.with_file_name(format!("{NAME}.exe")))?;
    let hash = sha2::Sha256::digest(&bytes);
    let hash: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let dir = crate::app::local_config_dir().join("terminal").join("host");
    std::fs::create_dir_all(&dir)?;
    let to = dir.join(format!("{NAME}-{hash}.exe"));
    if std::fs::read(&to).is_ok_and(|there| there == bytes) {
        return Ok(to);
    }
    // those of earlier versions, except where terminals still run in them
    for f in std::fs::read_dir(&dir)?.flatten() {
        let _ = std::fs::remove_file(f.path());
    }
    let part = dir.join(format!("{hash}-{}.part", std::process::id()));
    std::fs::write(&part, &bytes)?;
    std::fs::rename(&part, &to)?;
    Ok(to)
}

/// The tests' program is no NotepadEX, but one of its tests is a host
/// (crate::uitest::terminals).
#[cfg(test)]
fn starter() -> Option<Starter> {
    let args = std::env::var("NOTEPADEX_TEST_HOST").ok()?;
    Some(Starter {
        program: std::env::current_exe().ok()?,
        args: args.split(' ').map(String::from).collect(),
    })
}
