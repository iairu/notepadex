//! Preferences > MISC. > Install the notepadex and nex commands (NotepadEX's
//! own setting): whether `notepadex` and `nex` work in a terminal.
//!
//! On Windows the scripts are in the `bin` folder beside notepadex.exe, in
//! the installed program and in the portable .zip, and do nothing until that
//! folder is on the user's `PATH`. This module puts it there and takes it off
//! again, so it needs no administrator. The installer asks for the same with
//! `notepadex.exe --command-line-tools on|off` (installer/NotepadEX.wxs).
//!
//! On macOS and Linux the commands are two scripts that this module writes
//! to a folder on the `PATH` ([`scripts`]): `/usr/local/bin`, or on Linux
//! `~/.local/bin` where the `PATH` has it, which needs no administrator. A
//! Linux package puts the program on the `PATH` itself.
//!
//! The registry or that folder is the setting: nothing is kept in the
//! settings files.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use std::ffi::OsString;

#[cfg(unix)]
mod scripts;

pub const SETTING: &str = "IDC_CHECK_COMMANDLINETOOLS";
pub const STATUS: &str = "IDC_COMMANDLINETOOLS_STATIC";

/// Where the commands are set up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
// each system has only some of them
#[allow(dead_code)]
enum State {
    /// In the web app.
    NotHere,
    /// There is no `bin` folder beside the program, or on macOS no
    /// NotepadEX.app around it (a development build).
    NoScripts,
    Off,
    /// On this user's `PATH`.
    On,
    /// On the `PATH` by hand or from a package: not this program's to change.
    System,
    /// The system asks for an administrator.
    Asking,
    /// The folders of the `PATH` have not answered yet.
    Looking,
}

impl State {
    fn status(self) -> &'static str {
        match self {
            State::NotHere => "Only in NotepadEX for Windows, macOS and Linux.",
            State::Looking => "Looking for the commands...",
            State::NoScripts => "This copy of NotepadEX comes without the commands.",
            State::Off | State::On if cfg!(target_os = "macos") => {
                "For the Terminal, in /usr/local/bin. macOS may ask for an administrator."
            }
            State::Off | State::On if cfg!(unix) => {
                "For the terminal, in ~/.local/bin, or in /usr/local/bin as an administrator."
            }
            State::Off | State::On => {
                "For Command Prompt, PowerShell and WSL. Open a new terminal after a change."
            }
            State::System if cfg!(unix) => "This copy of NotepadEX is on the PATH already.",
            State::System => "On the system PATH, for every user of this computer.",
            State::Asking if cfg!(target_os = "macos") => {
                "Waiting for macOS to ask for an administrator..."
            }
            State::Asking => "Waiting for the password of an administrator...",
        }
    }
}

/// `--command-line-tools on|off`: the exit code, `None` when it was not
/// asked for.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn run(args: &[OsString]) -> Option<i32> {
    if args.first()? != "--command-line-tools" {
        return None;
    }
    let on = match args.get(1).and_then(|a| a.to_str()) {
        Some("on") => true,
        Some("off") => false,
        _ => return Some(2),
    };
    Some(match system::set(on) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("notepadex: {e}");
            1
        }
    })
}

/// What another thread finds: a folder of the `PATH` can be on a network
/// drive.
#[cfg(not(target_arch = "wasm32"))]
static KNOWN: std::sync::Mutex<(crate::drives::Look<State>, State)> =
    std::sync::Mutex::new((crate::drives::Look::new(), State::Looking));

#[cfg(not(target_arch = "wasm32"))]
fn known_state() -> State {
    let Ok(exe) = std::env::current_exe() else {
        return State::NoScripts;
    };
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let every = std::time::Duration::from_secs(1);
    if let Some(state) = known.0.again(&exe, every, || || Some(system::state())) {
        known.1 = state;
    }
    known.1
}

/// The commands were changed: it is looked at once.
#[cfg(not(target_arch = "wasm32"))]
fn look_again() {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).0.forget();
}

#[cfg(target_arch = "wasm32")]
fn known_state() -> State {
    system::state()
}

/// Before each frame of the page: shows what the system says.
pub fn sync_page(d: &mut DialogState) {
    let state = known_state();
    d.set_checked(SETTING, matches!(state, State::On | State::System));
    crate::prefs::grey(d, SETTING, !matches!(state, State::On | State::Off));
    d.set_text(STATUS, state.status());
}

pub fn page_events(app: &mut App, ctx: &egui::Context, events: &DialogEvents) {
    if events.changed.as_deref() != Some(SETTING) {
        return;
    }
    let on = app.dialogs.preference_page("MISC.").checked(SETTING);
    // what a test writes to its own home is seen there
    #[cfg(unix)]
    let at_home = scripts::Places::here().at_home();
    #[cfg(windows)]
    let at_home = false;
    #[cfg(not(target_arch = "wasm32"))]
    if !at_home && crate::outside::kept_in("command line tools", if on { "on" } else { "off" }) {
        return;
    }
    #[cfg(unix)]
    system::set_soon(on, ctx.clone());
    #[cfg(not(unix))]
    {
        let _ = ctx;
        if let Err(e) = system::set(on) {
            failed(app, &e);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    look_again();
}

/// Every frame: once the commands were changed, Preferences shows it at once,
/// and why, when they could not be.
#[cfg(unix)]
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if system::take_done() {
        look_again();
        app.prefs_style.refresh();
        ctx.request_repaint();
    }
    if let Some(e) = system::take_error() {
        failed(app, &e);
    }
}

fn failed(app: &mut App, why: &str) {
    app.dialogs.message(
        "Command Line",
        format!("The notepadex and nex commands could not be changed: {why}"),
    );
}

/// Whether two entries of a `PATH` name the same folder, as Windows sees it.
#[cfg_attr(not(windows), allow(dead_code))]
fn same_folder(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        s.trim()
            .trim_matches('"')
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    plain(a) == plain(b)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn contains(path: &str, folder: &str) -> bool {
    path.split(';').any(|e| same_folder(e, folder))
}

/// `path` with `folder` as its last entry, or without it. Every other entry
/// stays as it is written.
#[cfg_attr(not(windows), allow(dead_code))]
fn changed(path: &str, folder: &str, on: bool) -> String {
    if on == contains(path, folder) {
        return path.to_string();
    }
    if !on {
        let rest: Vec<&str> = path
            .split(';')
            .filter(|e| !same_folder(e, folder))
            .collect();
        return rest.join(";");
    }
    match path {
        "" => folder.to_string(),
        p if p.ends_with(';') => format!("{p}{folder};"),
        p => format!("{p};{folder}"),
    }
}

#[cfg(unix)]
mod system {
    use super::{scripts, State};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    static ASKING: AtomicBool = AtomicBool::new(false);
    static DONE: AtomicBool = AtomicBool::new(false);
    static ERROR: Mutex<Option<String>> = Mutex::new(None);

    pub fn state() -> State {
        if ASKING.load(Ordering::Acquire) {
            return State::Asking;
        }
        let Some(exe) = scripts::program() else {
            return State::NoScripts;
        };
        let places = scripts::Places::here();
        if places.installed(&exe.to_string_lossy()) {
            State::On
        } else if places.on_path(&exe) {
            State::System
        } else {
            State::Off
        }
    }

    pub fn set(on: bool) -> Result<(), String> {
        let exe = scripts::program().ok_or(if cfg!(target_os = "macos") {
            "it does not run from NotepadEX.app"
        } else {
            "the program's folder is unknown"
        })?;
        let exe = exe.to_str().ok_or("the program's folder has an odd name")?;
        scripts::Places::here().set(exe, on)
    }

    /// [`set`] on a thread of its own: the window goes on drawing while
    /// the system asks for the password.
    pub fn set_soon(on: bool, ctx: egui::Context) {
        if ASKING.swap(true, Ordering::AcqRel) {
            return;
        }
        std::thread::spawn(move || {
            if let Err(e) = set(on) {
                *ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            }
            ASKING.store(false, Ordering::Release);
            DONE.store(true, Ordering::Release);
            ctx.request_repaint();
        });
    }

    /// Whether [`set_soon`] has ended since the last call.
    pub fn take_done() -> bool {
        DONE.swap(false, Ordering::AcqRel)
    }

    pub fn take_error() -> Option<String> {
        ERROR.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[cfg(not(any(windows, unix)))]
mod system {
    use super::State;

    pub fn state() -> State {
        State::NotHere
    }

    pub fn set(_on: bool) -> Result<(), String> {
        Err("not in the web app".into())
    }
}

#[cfg(windows)]
mod system {
    use super::{changed, contains, State};
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA};
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_EXPAND_SZ,
        REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };

    const USER: &str = "Environment";
    const SYSTEM: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    /// For the installer, which reads it: "on" or "off".
    const MARK: (&str, &str) = (r"Software\NotepadEX", "CommandLineTools");

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn error(code: u32) -> String {
        std::io::Error::from_raw_os_error(code as i32).to_string()
    }

    /// A `Path` value as it is written, with its type; `None` when there is
    /// none.
    fn read(root: HKEY, key: &str) -> Result<Option<(String, u32)>, String> {
        let (key, name) = (wide(key), wide("Path"));
        let mut buf = vec![0u16; 4096];
        loop {
            let mut bytes = (buf.len() * 2) as u32;
            let mut kind = 0;
            // SAFETY: both names end with a nul, and `bytes` is the buffer's
            // size.
            let code = unsafe {
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    name.as_ptr(),
                    RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
                    &mut kind,
                    buf.as_mut_ptr().cast(),
                    &mut bytes,
                )
            };
            match code {
                0 => {
                    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    // What cannot be written back the same is not touched.
                    return String::from_utf16(&buf[..len])
                        .map(|s| Some((s, kind)))
                        .map_err(|e| e.to_string());
                }
                ERROR_FILE_NOT_FOUND => return Ok(None),
                ERROR_MORE_DATA => buf.resize(buf.len() * 2, 0),
                code => return Err(error(code)),
            }
        }
    }

    fn write(key: &str, name: &str, value: &str, kind: u32) -> Result<(), String> {
        let (key, name, value) = (wide(key), wide(name), wide(value));
        // SAFETY: every string ends with a nul, and the size is the value's.
        let code = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                kind,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        if code == 0 {
            Ok(())
        } else {
            Err(error(code))
        }
    }

    /// The `bin` folder beside the program.
    fn folder() -> Option<PathBuf> {
        Some(std::env::current_exe().ok()?.parent()?.join("bin"))
    }

    pub fn state() -> State {
        let Some(bin) = folder().filter(|b| b.join("notepadex.cmd").is_file()) else {
            return State::NoScripts;
        };
        let bin = bin.to_string_lossy();
        let on = |root, key| matches!(read(root, key), Ok(Some((p, _))) if contains(&p, &bin));
        if on(HKEY_CURRENT_USER, USER) {
            State::On
        } else if on(HKEY_LOCAL_MACHINE, SYSTEM) {
            State::System
        } else {
            State::Off
        }
    }

    pub fn set(on: bool) -> Result<(), String> {
        let bin = folder().ok_or("the program's folder is unknown")?;
        let bin = bin.to_str().ok_or("the program's folder has an odd name")?;
        // A PATH that cannot be read must not be replaced.
        let (old, kind) = read(HKEY_CURRENT_USER, USER)?.unwrap_or((String::new(), REG_EXPAND_SZ));
        let new = changed(&old, bin, on);
        if new != old {
            write(USER, "Path", &new, kind)?;
            tell_programs();
        }
        write(MARK.0, MARK.1, if on { "on" } else { "off" }, REG_SZ)
    }

    /// Explorer takes the new `PATH` over, for the terminals it starts.
    fn tell_programs() {
        let told = std::thread::spawn(|| {
            let what = wide("Environment");
            let mut result = 0;
            // SAFETY: the text ends with a nul and outlives the call, which
            // waits for the answers.
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    what.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    1000,
                    &mut result,
                );
            }
        });
        // `--command-line-tools` ends right after this; Preferences goes on
        // drawing, and its own window has to answer too.
        if std::env::args_os()
            .nth(1)
            .is_some_and(|a| a == "--command-line-tools")
        {
            let _ = told.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIN: &str = r"C:\Program Files\NotepadEX\bin";

    #[test]
    fn the_folder_goes_on_the_path_once_and_off_again() {
        let old = r"%USERPROFILE%\AppData\Local\Microsoft\WindowsApps;C:\Tools";
        let on = changed(old, BIN, true);
        assert_eq!(on, format!("{old};{BIN}"));
        assert_eq!(changed(&on, BIN, true), on);
        assert_eq!(changed(&on, BIN, false), old);
        assert_eq!(changed(old, BIN, false), old);
        assert_eq!(changed("", BIN, true), BIN);
        assert_eq!(changed(BIN, BIN, false), "");
        // a closing semicolon, as Windows writes it
        let old = r"C:\Tools;";
        let on = changed(old, BIN, true);
        assert_eq!(on, format!(r"C:\Tools;{BIN};"));
        assert_eq!(changed(&on, BIN, false), old);
    }

    #[test]
    fn the_folder_is_found_however_it_is_written() {
        for entry in [
            r"C:\Program Files\NotepadEX\bin\",
            r"c:\program files\notepadex\BIN",
            r#""C:\Program Files\NotepadEX\bin""#,
        ] {
            let path = format!(r"C:\A;{entry};C:\B");
            assert!(contains(&path, BIN), "{entry}");
            assert_eq!(changed(&path, BIN, false), r"C:\A;C:\B");
        }
        assert!(!contains(r"C:\Program Files\NotepadEX\bin2", BIN));
        assert!(!contains("", BIN));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn the_setting_can_be_changed_on_linux() {
        let mut d = DialogState::default();
        sync_page(&mut d);
        assert!(!d.checked(SETTING));
        assert!(!d.checked(&format!("{SETTING}#disabled")));
        assert!(d.text(STATUS).contains("/usr/local/bin"));
    }

    #[test]
    fn only_its_own_switch_is_taken() {
        let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(run(&args(&[])), None);
        assert_eq!(run(&args(&["notes.txt", "--command-line-tools"])), None);
        assert_eq!(run(&args(&["--command-line-tools"])), Some(2));
        assert_eq!(run(&args(&["--command-line-tools", "maybe"])), Some(2));
    }
}
