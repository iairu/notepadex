//! A portable NotepadEX: with a folder [`FOLDER`] beside the program, every
//! settings file, the session and the extensions are in there, and both can
//! go to another computer together.
//!
//! Notepad++ does it with an empty file `doLocalConf.xml` beside its program.
//! That works here too, and makes the folder.
//!
//! The folder is found before anything reads a setting, and is handed on as
//! `NOTEPADEX_CONFIG_DIR`, as `-settingsDir` does it. So what is said about a
//! chosen folder counts for it, too: nothing in it is encrypted with a key of
//! this computer ([`crate::vault`]).

use std::path::{Path, PathBuf};

/// The folder with the settings. The name is long enough that nobody has one
/// like it in the folder for downloads.
pub const FOLDER: &str = "notepadex-data";
/// Notepad++'s file for the same.
const MARK: &str = "doLocalConf.xml";
/// Beside the `notepadex` of the Linux package, which leads to the program in
/// `target/release` (.github/scripts/package-linux.sh).
const PACKAGE: &str = "INSTALL.txt";

/// Uses the folder beside the program, if there is one and nothing else was
/// chosen.
pub fn begin() {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if set("NOTEPADEX_CONFIG_DIR") {
        return;
    }
    let Some(dir) = program().and_then(|p| beside(&p)) else {
        return;
    };
    if !set("NOTEPADEX_EXTENSIONS_DIR") {
        std::env::set_var("NOTEPADEX_EXTENSIONS_DIR", dir.join("extensions"));
    }
    std::env::set_var("NOTEPADEX_CONFIG_DIR", dir);
}

/// The file of this program: an AppImage is the image, not what it mounts.
fn program() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(image) = crate::appimage::file() {
        return Some(image.to_path_buf());
    }
    std::env::current_exe().ok()
}

/// The folder for the settings of the program file `program`. None when there
/// is none, or when it cannot be written: then the settings are where they
/// are without it.
fn beside(program: &Path) -> Option<PathBuf> {
    let near = program.parent()?;
    let package = near
        .ancestors()
        .nth(2)
        .filter(|d| near.ends_with("target/release") && d.join(PACKAGE).is_file());
    [Some(near), package].into_iter().flatten().find_map(|dir| {
        let folder = dir.join(FOLDER);
        if !folder.is_dir() && !dir.join(MARK).is_file() {
            return None;
        }
        writable(&folder).then(|| nex_core::fs::plain(folder))
    })
}

fn writable(folder: &Path) -> bool {
    let probe = folder.join(format!(".writable-{}", std::process::id()));
    let there = std::fs::create_dir_all(folder).is_ok() && std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    there
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_beside_the_program() {
        let root = std::env::temp_dir().join(format!("nex-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = |name: &str| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        // without a mark nothing is made
        let plain = dir("plain");
        assert_eq!(beside(&plain.join("notepadex")), None);
        assert!(!plain.join(FOLDER).exists());
        // the folder
        let own = dir("own");
        std::fs::create_dir(own.join(FOLDER)).unwrap();
        assert_eq!(beside(&own.join("notepadex")), Some(own.join(FOLDER)));
        assert_eq!(std::fs::read_dir(own.join(FOLDER)).unwrap().count(), 0);
        // Notepad++'s file
        let npp = dir("npp");
        std::fs::write(npp.join(MARK), "").unwrap();
        assert_eq!(beside(&npp.join("notepadex")), Some(npp.join(FOLDER)));
        assert!(npp.join(FOLDER).is_dir());
        // the Linux package, and a folder that only looks like it
        let inner = dir("package/target/release");
        std::fs::create_dir(root.join("package").join(FOLDER)).unwrap();
        assert_eq!(beside(&inner.join("notepadex")), None);
        std::fs::write(root.join("package").join(PACKAGE), "").unwrap();
        let wanted = root.join("package").join(FOLDER);
        assert_eq!(beside(&inner.join("notepadex")), Some(wanted));
        // a file where the folder would be: not writable
        let taken = dir("taken");
        std::fs::write(taken.join(MARK), "").unwrap();
        std::fs::write(taken.join(FOLDER), "").unwrap();
        assert_eq!(beside(&taken.join("notepadex")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
