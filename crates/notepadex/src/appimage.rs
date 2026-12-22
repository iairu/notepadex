//! NotepadEX as an AppImage (Linux): one file that mounts itself in a
//! folder under `/tmp` and runs the program there. That folder is gone once
//! NotepadEX was quit, so whatever starts NotepadEX later, or names it in
//! another program's settings, needs the path of the file: [`program`].

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static FILE: OnceLock<PathBuf> = OnceLock::new();

/// What the AppImage's start sets. Programs that NotepadEX starts must not
/// get it: they would take themselves for this AppImage, and zsh gives
/// `ARGV0` to every command as its name, which breaks the terminal.
#[cfg(target_os = "linux")]
const VARIABLES: [&str; 4] = ["APPIMAGE", "APPDIR", "ARGV0", "OWD"];

/// Remembers the AppImage this process runs from, if it does. Called first,
/// while there is no other thread.
#[cfg(target_os = "linux")]
pub fn start() {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let (Some(file), Some(dir)) = (var("APPIMAGE"), var("APPDIR")) else {
        return;
    };
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if !runs_from(&exe, &file, &dir) {
        return;
    }
    let _ = FILE.set(file);
    for name in VARIABLES {
        std::env::remove_var(name);
    }
}

/// Another AppImage, such as a terminal, may have started this program:
/// then the variables are that one's.
#[cfg(target_os = "linux")]
fn runs_from(exe: &Path, file: &Path, dir: &Path) -> bool {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    file.is_absolute() && dir.parent().is_some() && exe.starts_with(dir)
}

/// The AppImage this process runs from.
pub fn file() -> Option<&'static Path> {
    FILE.get().map(PathBuf::as_path)
}

/// The file that starts NotepadEX, also after this process has ended.
pub fn program() -> std::io::Result<PathBuf> {
    match file() {
        Some(file) => Ok(file.to_path_buf()),
        None => std::env::current_exe(),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_appimage() {
        let file = Path::new("/home/me/NotepadEX.AppImage");
        let dir = Path::new("/tmp/.mount_NotepaXYZ");
        let check = |exe: &str, file: &Path, dir: &Path| runs_from(Path::new(exe), file, dir);
        assert!(check("/tmp/.mount_NotepaXYZ/usr/bin/notepadex", file, dir));
        // started from the terminal of another AppImage
        assert!(!check("/usr/bin/notepadex", file, dir));
        assert!(!check("/usr/bin/notepadex", file, Path::new("/")));
        assert!(!check(
            "/tmp/.mount_NotepaXYZ/usr/bin/notepadex",
            Path::new(""),
            dir
        ));
    }
}
