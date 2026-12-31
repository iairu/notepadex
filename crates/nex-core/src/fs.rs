//! The file system as the rest of the program sees it.
//!
//! On the desktop these are the functions of [`std::fs`]. A browser has no
//! file system to call: a page is handed single folders and files (the File
//! System Access API), and reading them takes a moment. So in the web app
//! the same functions work on [`mem::MemFs`], a mirror of what the user
//! opened, and queue the reads and writes for the page to carry out.
//!
//! What is not in the mirror yet fails with [`io::ErrorKind::WouldBlock`]
//! and is asked for: the caller tries again on a later frame. On the
//! desktop that never happens.

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(any(test, target_arch = "wasm32"))]
pub mod kept;
#[cfg(any(test, target_arch = "wasm32"))]
pub mod mem;

/// `path` as people and other programs write it: `C:\x` for the `\\?\C:\x`
/// that [`std::fs::canonicalize`] gives on Windows, and `\\server\share` for
/// `\\?\UNC\server\share`. The paths of tabs are written like this.
///
/// It stays as it is when the short form would name something else: Windows
/// trims dots and spaces at the end of a name, and takes `nul.txt` for a
/// device. Long paths need no prefix here, as [`std::fs`] adds it.
pub fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(plain_str) {
        Some(short) => PathBuf::from(short),
        None => path,
    }
}

/// The plain form of `path`, if it has another one.
fn plain_str(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    let (start, names) = match rest.strip_prefix(r"UNC\") {
        Some(share) => (r"\\", share),
        None => {
            let drive = rest.as_bytes();
            let is_drive = drive.first()?.is_ascii_alphabetic() && drive[1..].starts_with(b":\\");
            is_drive.then_some(())?;
            (&rest[..3], &rest[3..])
        }
    };
    let trailing = names.strip_suffix('\\').unwrap_or(names);
    let same = trailing.is_empty() || trailing.split('\\').all(is_plain_name);
    same.then(|| format!("{start}{names}"))
}

/// Whether Windows finds a file of this name without the `\\?\`.
fn is_plain_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let port = |s: &str| {
        let n = s
            .get(..3)
            .filter(|n| n.eq_ignore_ascii_case("COM") || n.eq_ignore_ascii_case("LPT"));
        let mut number = s.chars().skip(3);
        n.is_some()
            && matches!(number.next(), Some('0'..='9' | '¹' | '²' | '³'))
            && number.next().is_none()
    };
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains('/')
        && !device.iter().any(|d| stem.eq_ignore_ascii_case(d))
        && !port(stem)
}

/// Folders that searches of file names leave out: dependencies and build
/// output (and version control). The web app reads them only when they are
/// unfolded.
pub const SKIPPED: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "__pycache__",
    ".venv",
    "venv",
    ".idea",
    ".vs",
    ".gradle",
    ".next",
    "dist",
    "build",
    "obj",
];

/// What is known of a file or folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub dir: bool,
}

/// One file or folder of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub path: PathBuf,
    /// A folder, or a link to one.
    pub dir: bool,
    pub link: bool,
    /// Neither a file nor a folder: a pipe, a socket, a device.
    pub special: bool,
    /// Its name begins with a dot ([`dot_name`]), or it has the hidden
    /// attribute of Windows.
    pub hidden: bool,
}

/// Whether a file is hidden by its name, as on Linux and macOS. It counts
/// on Windows too: the folder may be one of WSL, a server or a repository.
pub fn dot_name(name: &str) -> bool {
    name.starts_with('.')
}

/// Whether `e` says "not here yet": try again on a later frame.
pub fn is_pending(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::WouldBlock
}

/// `path` without its `.` and `..`, going by the names alone.
#[cfg(any(test, target_arch = "wasm32"))]
fn tidy(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the file is not UTF-8 text"))
}

#[cfg(not(target_arch = "wasm32"))]
mod host {
    use super::*;

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    /// Never leaves a file half written.
    pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        crate::safe_write::write(path, bytes)
    }

    /// Makes an empty file; fails when there is one.
    pub fn create_new(path: &Path) -> io::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map(|_| ())
    }

    pub fn create_dir_all(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }

    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    pub fn is_dir(path: &Path) -> bool {
        path.is_dir()
    }

    pub fn is_file(path: &Path) -> bool {
        path.is_file()
    }

    pub fn metadata(path: &Path) -> io::Result<Meta> {
        let m = std::fs::metadata(path)?;
        Ok(Meta {
            len: m.len(),
            modified: m.modified().ok(),
            dir: m.is_dir(),
        })
    }

    /// The hidden attribute of Windows, which came with the listing.
    #[cfg(windows)]
    fn hidden_attribute(e: &std::fs::DirEntry) -> bool {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 2;
        e.metadata()
            .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
    }

    #[cfg(not(windows))]
    fn hidden_attribute(_: &std::fs::DirEntry) -> bool {
        false
    }

    /// The files and folders of `dir`, in no order.
    pub fn list(dir: &Path) -> io::Result<Vec<Item>> {
        Ok(std::fs::read_dir(dir)?
            .flatten()
            .map(|e| {
                let kind = e.file_type().ok();
                let link = kind.is_some_and(|t| t.is_symlink());
                let path = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                Item {
                    hidden: dot_name(&name) || hidden_attribute(&e),
                    name,
                    dir: if link {
                        path.is_dir()
                    } else {
                        kind.is_some_and(|t| t.is_dir())
                    },
                    link,
                    special: kind.is_some_and(|t| !t.is_dir() && !t.is_file() && !link),
                    path,
                }
            })
            .collect())
    }

    /// The same as far as it is known, without looking again: the web app
    /// learns the names in a folder a moment after it asked.
    pub fn known(dir: &Path) -> Vec<Item> {
        list(dir).unwrap_or_default()
    }

    /// A number that changes when something in the folders does; None where
    /// nobody tells.
    pub fn changes() -> Option<u64> {
        None
    }

    /// Whether [`list`] of `dir` has everything already.
    pub fn is_listed(_dir: &Path) -> bool {
        true
    }

    /// `path` without links, `.` and `..`, written as people write it
    /// ([`super::plain`]).
    pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path).map(super::plain)
    }

    pub fn is_absolute(path: &Path) -> bool {
        path.is_absolute()
    }

    /// Whether `path` is in a folder (or is a file) the user handed to the
    /// web app. False on the desktop, where paths need no such care.
    pub fn covers(_path: &Path) -> bool {
        false
    }

    /// Whether files under `path` can be written. The web app can only
    /// read the folders of some browsers.
    pub fn writable(_path: &Path) -> bool {
        true
    }

    /// Whether folders are still being listed for the first time.
    pub fn scanning() -> bool {
        false
    }
}

#[cfg(target_arch = "wasm32")]
mod host {
    use super::kept::Kept;
    use super::mem::MemFs;
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static FS: RefCell<MemFs> = RefCell::new(MemFs::default());
        /// The program's own files: installed extensions.
        static KEPT: RefCell<Kept> = RefCell::new(Kept::default());
        static WAKER: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }

    /// `wake` is called when something was queued: the page has to come by.
    pub fn set_waker(wake: impl Fn() + 'static) {
        WAKER.with(|w| *w.borrow_mut() = Some(Box::new(wake)));
    }

    /// The mirror itself, for the page's side of it (platform/web_fs.rs).
    pub fn with<T>(f: impl FnOnce(&mut MemFs) -> T) -> T {
        let (out, queued) = FS.with(|fs| {
            let mut fs = fs.borrow_mut();
            let before = fs.queued();
            let out = f(&mut fs);
            (out, fs.queued() > before)
        });
        if queued {
            WAKER.with(|w| {
                if let Some(wake) = w.borrow().as_ref() {
                    wake();
                }
            });
        }
        out
    }

    /// The program's own files, which are always there at once (see
    /// [`super::kept`]).
    pub fn kept<T>(f: impl FnOnce(&mut Kept) -> T) -> T {
        KEPT.with(|k| f(&mut k.borrow_mut()))
    }

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        if let Some(bytes) = kept(|k| k.read(path)) {
            return Ok(bytes);
        }
        with(|fs| fs.read(&tidy(path)))
    }

    pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        with(|fs| fs.write(path, bytes))
    }

    pub fn create_new(path: &Path) -> io::Result<()> {
        with(|fs| fs.create_new(path))
    }

    pub fn create_dir_all(path: &Path) -> io::Result<()> {
        with(|fs| fs.create_dir_all(path))
    }

    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        with(|fs| fs.rename(from, to))
    }

    pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
        with(|fs| fs.copy(from, to))
    }

    pub fn remove(path: &Path) -> io::Result<()> {
        with(|fs| fs.remove(path))
    }

    pub fn exists(path: &Path) -> bool {
        kept(|k| k.kind(path).is_some()) || with(|fs| fs.exists(&tidy(path)))
    }

    pub fn is_dir(path: &Path) -> bool {
        kept(|k| k.kind(path) == Some(true)) || with(|fs| fs.is_dir(path))
    }

    pub fn is_file(path: &Path) -> bool {
        kept(|k| k.kind(path) == Some(false)) || with(|fs| fs.exists(path) && !fs.is_dir(path))
    }

    pub fn metadata(path: &Path) -> io::Result<Meta> {
        with(|fs| fs.metadata(&tidy(path)))
    }

    pub fn list(dir: &Path) -> io::Result<Vec<Item>> {
        if kept(|k| k.kind(dir) == Some(true)) {
            return Ok(kept(|k| k.list(dir)));
        }
        with(|fs| fs.list(dir))
    }

    pub fn known(dir: &Path) -> Vec<Item> {
        with(|fs| fs.known(dir))
    }

    pub fn changes() -> Option<u64> {
        Some(with(|fs| fs.changes()))
    }

    pub fn is_listed(dir: &Path) -> bool {
        with(|fs| fs.is_listed(dir))
    }

    /// `path` without `.` and `..`.
    pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
        Ok(tidy(path))
    }

    /// (`Path::is_absolute` is false for every path in a browser.)
    pub fn is_absolute(path: &Path) -> bool {
        path.has_root()
    }

    pub fn covers(path: &Path) -> bool {
        with(|fs| fs.mount_of(&tidy(path)).is_some())
    }

    pub fn writable(path: &Path) -> bool {
        with(|fs| fs.mount_of(path).is_some_and(|m| m.writable))
    }

    pub fn scanning() -> bool {
        with(|fs| fs.scanning())
    }
}

pub use host::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_paths() {
        assert_eq!(
            tidy(Path::new("/w/notes/../img/./a.png")),
            Path::new("/w/img/a.png")
        );
        assert_eq!(tidy(Path::new("a.txt")), Path::new("a.txt"));
    }
}

#[cfg(test)]
mod plain_tests {
    use super::*;

    #[test]
    fn paths_are_written_without_the_prefix() {
        let plain = |p: &str| plain(PathBuf::from(p)).to_str().unwrap().to_string();
        assert_eq!(plain(r"\\?\C:\Users\me\a.drawio"), r"C:\Users\me\a.drawio");
        assert_eq!(plain(r"\\?\C:\"), r"C:\");
        assert_eq!(plain(r"\\?\UNC\srv\share\x"), r"\\srv\share\x");
        for same in [
            r"C:\Users\me",
            r"\\srv\share\x",
            "/home/me/x",
            "",
            // no other way to write these
            r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\x",
            r"\\?\C:\x\ends with a dot.",
            r"\\?\C:\x\ends with a space \y",
            r"\\?\C:\x\nul.txt",
            r"\\?\C:\x\COM1",
        ] {
            assert_eq!(plain(same), same);
        }
        // only like a device
        assert_eq!(plain(r"\\?\C:\console\com10.txt"), r"C:\console\com10.txt");
    }

    #[test]
    fn real_paths_are_plain() {
        let dir = canonicalize(&std::env::temp_dir()).unwrap();
        assert!(!dir.to_str().unwrap().starts_with(r"\\?\"), "{dir:?}");
        assert!(dir.is_dir());
    }
}
