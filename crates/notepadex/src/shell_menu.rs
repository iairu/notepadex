//! "Edit with NotepadEX" in the Explorer context menu, for the current user.
//!
//! The .msi registers the Windows 11 menu package only for the user who
//! installs NotepadEX, in the background, where it can fail unseen. As
//! Notepad++'s NppShell does for its own package, NotepadEX makes up for it
//! when another user starts it, or when the first attempt failed: it runs
//! the installer's `context-menu.ps1` again, once per version.

use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::time::Duration;

use windows_sys::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const KEY: &str = r"Software\NotepadEX";
/// Written by `context-menu.ps1`: "<version> ok" or "<version> failed: ...".
const STATUS: &str = "ContextMenu";
/// The last version for which NotepadEX itself ran the script.
const TRIED: &str = "ContextMenuTried";
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn read(name: &str) -> Option<String> {
    let (key, name) = (wide(KEY), wide(name));
    let mut buf = vec![0u16; 2048];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: both names end with a nul, and `bytes` is the buffer's size.
    let error = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if error != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn write(name: &str, value: &str) -> bool {
    let (key, name, value) = (wide(KEY), wide(name), wide(value));
    // SAFETY: every string ends with a nul, and the size is the value's.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        ) == 0
    }
}

/// The installer's script; `None` for a NotepadEX that was not installed
/// (the .zip, a development build).
fn script() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let script = dir.join("context-menu.ps1");
    (script.is_file() && dir.join("NotepadEX-ContextMenu.msix").is_file()).then_some(script)
}

fn needed(status: Option<&str>, tried: Option<&str>, version: &str) -> bool {
    let works = status
        .and_then(|s| s.strip_prefix(version))
        .is_some_and(|s| s.starts_with(" ok"));
    !works && tried != Some(version)
}

/// Registers the menu entry for this user in the background, if it is not.
pub fn ensure_registered() {
    let Some(script) = script() else { return };
    std::thread::spawn(move || {
        // The installer's finish page starts NotepadEX while the
        // installer's own registration may still be running.
        std::thread::sleep(Duration::from_secs(30));
        if !needed(read(STATUS).as_deref(), read(TRIED).as_deref(), VERSION)
            || !write(TRIED, VERSION)
        {
            return;
        }
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let powershell =
            PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        // The script does its work, and writes its log, in a process of its
        // own; this one only starts it.
        let _ = std::process::Command::new(powershell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .arg("register")
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    });
}

/// The line of ? > Debug Info.
pub fn debug_info() -> String {
    match (script(), read(STATUS)) {
        (None, _) => crate::native_lang::ui("not installed (portable)").into_owned(),
        (_, None) => crate::native_lang::ui("not registered yet").into_owned(),
        (_, Some(status)) => status.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::needed;

    #[test]
    fn registers_once_per_version_unless_it_works() {
        assert!(needed(None, None, "1.2.0"));
        assert!(!needed(Some("1.2.0 ok"), None, "1.2.0"));
        assert!(needed(Some("1.1.0 ok"), Some("1.1.0"), "1.2.0"));
        assert!(needed(Some("1.2.0 failed: no"), None, "1.2.0"));
        assert!(!needed(Some("1.2.0 failed: no"), Some("1.2.0"), "1.2.0"));
        assert!(!needed(None, Some("1.2.0"), "1.2.0"));
    }
}
