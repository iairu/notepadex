//! Writing files so that a crash, a power cut or a full disk never leaves
//! one half written: the old content or the new one is there, whole, at
//! every moment.
//!
//! 1. The new content goes into a file next to the old one, is flushed to
//!    the disk, and takes the old one's place in one step. A disk that is
//!    full is noticed before the old file is touched.
//! 2. Some files cannot be replaced like that without losing something:
//!    those with hard links, those of another owner, those in a folder
//!    where no file can be made, those another program holds open, and on
//!    Windows those on network drives. They are written in place, after the
//!    new content was put into the recovery folder ([`set_recovery_dir`]).
//!    When the program ends before the write does, [`unfinished`] finds
//!    that copy at the next start.
//! 3. Files on the Windows desktop are written in place, too: Explorer takes
//!    one that was replaced for a new file, and moves its icon to the first
//!    free spot. But only once that copy is made: without it they are
//!    replaced, because the content matters more than the spot.
//!
//! A drive that fails (a cable, a stick that was pulled out) is no reason to
//! write in place: the old file stays as it is, and the error is given.
//!
//! After a power cut, what was only in memory is gone. So the content is
//! flushed before it gets its name, and with [`write`] the name is too:
//! once that returns, the new content is there for good.
//!
//! A link stays a link, and the file keeps its permissions, owner and
//! attributes.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the name of a file ends in that a document too large to load is
/// written into ([`crate::huge`]).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) const PART: &str = ".nex-part";

static RECOVERY_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The folder where the content of files that have to be written in place
/// is kept while they are written.
pub fn set_recovery_dir(dir: Option<PathBuf>) {
    *RECOVERY_DIR.lock().unwrap_or_else(|e| e.into_inner()) = dir;
}

fn recovery_dir() -> Option<PathBuf> {
    RECOVERY_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Writes `bytes` as the file `path`, and waits until the disk has them.
pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    write_content(path.as_ref(), &bytes.as_ref())
}

/// What is written into a file. It may be asked for more than once.
pub(crate) trait Content {
    /// Its length in bytes.
    fn len(&self) -> usize;
    /// Writes the bytes of `range`.
    fn write(&self, range: Range<usize>, to: &mut dyn io::Write) -> io::Result<()>;
}

impl Content for &[u8] {
    fn len(&self) -> usize {
        <[u8]>::len(self)
    }

    fn write(&self, range: Range<usize>, to: &mut dyn io::Write) -> io::Result<()> {
        to.write_all(&self[range])
    }
}

/// [`write`] for bytes that need not be in memory.
pub(crate) fn write_content(path: &Path, content: &dyn Content) -> io::Result<()> {
    imp::write(path, content, true, recovery_dir().as_deref())
}

/// [`write`] without waiting until the new content has its name on the
/// disk, for many files at once: a power cut in the next seconds may bring
/// the old content back, but never leaves a damaged file.
pub fn write_quick(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    imp::write(
        path.as_ref(),
        &bytes.as_ref(),
        false,
        recovery_dir().as_deref(),
    )
}

/// Gives the file `temp`, whose content is flushed, the name `path`, which
/// may be another file's. Once this returns, a power cut does not undo it.
pub fn rename(temp: &Path, path: &Path) -> io::Result<()> {
    std::fs::rename(temp, path)?;
    flush_name(path)
}

/// Waits until the disk has the new name of the file `path`. An error when
/// the drive failed: nobody knows then which name it has. A file system that
/// cannot be asked for it is none.
pub fn flush_name(path: &Path) -> io::Result<()> {
    // the folder has the names of its files
    #[cfg(unix)]
    let flushed = {
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        std::fs::File::open(dir).and_then(|d| d.sync_all())
    };
    // NTFS has them in its journal, which is flushed with any file
    #[cfg(not(unix))]
    let flushed = std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.sync_all());
    match flushed {
        Err(e) if drive_failed(&e) || is_away(&e) => Err(e),
        _ => Ok(()),
    }
}

/// What a drive says that was pulled out, filled up or made read-only by the
/// system right after it took a new name.
fn is_away(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::ReadOnlyFilesystem
            | io::ErrorKind::StorageFull
            | io::ErrorKind::QuotaExceeded
    )
}

/// Copies the file `from` to `to`, so that `to` is whole at every moment, as
/// with [`write`]: what was there is lost only once all of the copy is on the
/// disk. The copy has the permissions of `from`.
#[cfg(not(target_arch = "wasm32"))]
pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
    imp::copy(from, to)
}

#[cfg(target_arch = "wasm32")]
pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::copy(from, to).map(|_| ())
}

/// Whether an error says that the drive itself does not work, or that the
/// system has no memory for it. Trying it in another way cannot help, and
/// may damage what is still there.
pub fn drive_failed(e: &io::Error) -> bool {
    #[cfg(unix)]
    // EIO, ENXIO, ENOMEM, ENODEV are the same everywhere
    const FAILED: &[i32] = &[5, 6, 12, 19];
    // not ready, bad CRC, seek, sector not found, write fault, read fault,
    // general failure, wrong disk, no memory (2), the network is gone (6), it
    // took too long, no such device, hardware error, I/O error, not
    // connected, damaged (2), no resources, device removed
    #[cfg(windows)]
    const FAILED: &[i32] = &[
        21, 23, 25, 27, 29, 30, 31, 34, 8, 14, 51, 53, 55, 59, 64, 67, 121, 433, 483, 1117, 1167,
        1392, 1393, 1450, 1617,
    ];
    #[cfg(not(any(unix, windows)))]
    const FAILED: &[i32] = &[];
    e.raw_os_error().is_some_and(|n| FAILED.contains(&n))
        || matches!(
            e.kind(),
            io::ErrorKind::OutOfMemory
                | io::ErrorKind::StaleNetworkFileHandle
                | io::ErrorKind::TimedOut
                | io::ErrorKind::NotConnected
        )
}

/// A write in place that the program did not live to finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    /// The file that was being written.
    pub path: PathBuf,
    /// What was being written into it.
    pub bytes: Vec<u8>,
    copy: PathBuf,
}

impl Unfinished {
    /// The content is safe elsewhere: forgets the copy.
    pub fn done(&self) {
        let _ = std::fs::remove_file(&self.copy);
    }
}

/// The writes in place that were cut short, by this program's earlier runs.
/// Copies that are not needed any more are removed.
pub fn unfinished(dir: &Path) -> Vec<Unfinished> {
    imp::unfinished(dir)
}

/// Removes what a crash in the middle of [`write`] left next to `path`.
/// `path` itself still has its old content then.
pub fn clean_up(path: &Path) {
    imp::clean_up(path);
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;

    pub fn write(path: &Path, content: &dyn Content, _: bool, _: Option<&Path>) -> io::Result<()> {
        let mut bytes = Vec::with_capacity(content.len());
        content.write(0..content.len(), &mut bytes)?;
        crate::fs::write(path, &bytes)
    }

    pub fn unfinished(_: &Path) -> Vec<Unfinished> {
        Vec::new()
    }

    pub fn clean_up(_: &Path) {}
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use std::ffi::OsString;
    use std::fs::{Metadata, OpenOptions};
    use std::io::{Seek, SeekFrom, Write};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    const EXTENSION: &str = ".nex-tmp";
    /// The first line of a copy in the recovery folder; the path and the
    /// number of bytes follow, each on its line, then the bytes.
    const HEADER: &[u8] = b"NotepadEX unfinished save 1\n";

    static NEXT: AtomicU32 = AtomicU32::new(0);

    /// The files whose copies are still in the recovery folder: a write in
    /// place left them damaged, or the drive would not remove the copy. Most
    /// often there are none.
    static LEFT: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

    fn left() -> std::sync::MutexGuard<'static, Vec<(PathBuf, PathBuf)>> {
        LEFT.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the copy is gone. Back after a power cut, or not removed now,
    /// it would be taken for newer than what is saved next. (NTFS flushes this
    /// with the next file.)
    fn remove_copy(copy: &Path) -> bool {
        let gone = match std::fs::remove_file(copy) {
            Ok(()) => true,
            // (or its whole drive is away)
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return copy.parent().is_some_and(Path::is_dir);
            }
            Err(_) => false,
        };
        #[cfg(unix)]
        if gone {
            let _ = flush_name(copy);
        }
        gone
    }

    /// `path` is whole again: its copies are older than it.
    fn is_whole(path: &Path) {
        left().retain(|(file, copy)| file != path || !remove_copy(copy));
    }

    /// `<pid>-<n>`: no other write uses it at the same time.
    fn unique() -> String {
        format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }

    /// `wait`: until the disk has the new name, too.
    pub fn write(
        path: &Path,
        bytes: &dyn Content,
        wait: bool,
        safe: Option<&Path>,
    ) -> io::Result<()> {
        // a link stays a link: its target is written
        let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        write_beside(path, bytes, wait, safe, &desktops())?;
        is_whole(path);
        Ok(())
    }

    /// `desktops`: the folders whose files keep their place on the screen
    /// only when they are not replaced.
    fn write_beside(
        path: &Path,
        bytes: &dyn Content,
        wait: bool,
        safe: Option<&Path>,
        desktops: &[PathBuf],
    ) -> io::Result<()> {
        let old = match std::fs::metadata(path) {
            Ok(m) if m.is_file() => Some(m),
            // a device or a pipe (a folder gives the error it should)
            Ok(_) => {
                let mut to = OpenOptions::new().write(true).truncate(true).open(path)?;
                return bytes.write(0..bytes.len(), &mut to);
            }
            Err(e) if drive_failed(&e) => return Err(e),
            Err(_) => None,
        };
        // a file that must not be written gives its error here: replacing
        // it would get around that
        if old.is_some() {
            OpenOptions::new().write(true).open(path)?;
        }
        // a link to a file that does not exist: made by the plain write
        let dangling = old.is_none() && std::fs::symlink_metadata(path).is_ok();
        let has_icon = old.is_some()
            && path
                .parent()
                .is_some_and(|dir| desktops.iter().any(|d| d == dir));
        if has_icon {
            if let Some(copy) = safe.and_then(|dir| keep_copy(dir, path, bytes).ok()) {
                return in_place(path, bytes, Some(copy));
            }
        }
        if !dangling && old.as_ref().is_none_or(|m| replaceable(path, m)) {
            match replace(path, bytes, old.as_ref(), wait) {
                Ok(()) => return Ok(()),
                // the old file is as it was
                Err(Failure::Drive(e)) => return Err(e),
                Err(Failure::Replacing) => {}
            }
        }
        // without a copy (the settings folder's disk is full) the file is
        // written all the same: the user asked for it
        let copy = safe.and_then(|dir| keep_copy(dir, path, bytes).ok());
        in_place(path, bytes, copy)
    }

    /// The user's desktop and the one all users share, as `canonicalize`
    /// spells them. Asked each time: OneDrive can move the desktop.
    #[cfg(windows)]
    fn desktops() -> Vec<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{
            FOLDERID_Desktop, FOLDERID_PublicDesktop, SHGetKnownFolderPath,
        };
        let mut found = Vec::new();
        for id in [FOLDERID_Desktop, FOLDERID_PublicDesktop] {
            let mut text: *mut u16 = std::ptr::null_mut();
            let result = unsafe { SHGetKnownFolderPath(&id, 0, std::ptr::null_mut(), &mut text) };
            if result >= 0 && !text.is_null() {
                let name = unsafe {
                    let len = (0..).take_while(|i| *text.add(*i) != 0).count();
                    OsString::from_wide(std::slice::from_raw_parts(text, len))
                };
                found.extend(std::fs::canonicalize(name));
            }
            // also after an error
            unsafe { CoTaskMemFree(text.cast()) };
        }
        found
    }

    /// Elsewhere the desktop goes by the names of the files.
    #[cfg(not(windows))]
    fn desktops() -> Vec<PathBuf> {
        Vec::new()
    }

    pub(super) fn is_full(e: &io::Error) -> bool {
        matches!(
            e.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded | io::ErrorKind::FileTooLarge
        )
    }

    // ----- a new file in place of the old one -----

    #[cfg(unix)]
    fn replaceable(_: &Path, old: &Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        old.nlink() == 1
    }

    /// Not on a network drive or in WSL: what the server keeps about the
    /// file would be lost.
    #[cfg(windows)]
    fn replaceable(path: &Path, _: &Metadata) -> bool {
        use std::path::{Component, Prefix};
        !matches!(
            path.components().next(),
            Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
        )
    }

    fn temp_prefix(path: &Path) -> Option<OsString> {
        let mut name = OsString::from(".");
        name.push(path.file_name()?);
        name.push(".");
        Some(name)
    }

    /// Why a file was not replaced.
    #[cfg_attr(test, derive(Debug))]
    enum Failure {
        /// The drive does not take the content: writing in place would only
        /// damage what is there.
        Drive(io::Error),
        /// It cannot be done with this file, or in this folder.
        Replacing,
    }

    impl Failure {
        /// What an error of a step means that only replacing needs.
        fn of(e: io::Error) -> Failure {
            match is_full(&e) || drive_failed(&e) {
                true => Failure::Drive(e),
                false => Failure::Replacing,
            }
        }
    }

    fn replace(
        path: &Path,
        bytes: &dyn Content,
        old: Option<&Metadata>,
        wait: bool,
    ) -> Result<(), Failure> {
        let mut name = temp_prefix(path).ok_or(Failure::Replacing)?;
        name.push(unique());
        name.push(EXTENSION);
        let temp = path.with_file_name(name);
        let done = create(&temp, old.is_some())
            .map_err(Failure::of)
            .and_then(|f| fill(f, bytes).map_err(Failure::Drive))
            .and_then(|()| match old {
                Some(m) => like_old(path, m, &temp).map_err(|e| match is_full(&e) {
                    true => Failure::Drive(e),
                    // (some file systems give odd errors for what they cannot
                    // keep of a file, and the drive took the content)
                    false => Failure::Replacing,
                }),
                None => Ok(()),
            })
            .and_then(|()| swap(&temp, path).map_err(Failure::of));
        if done.is_err() {
            let _ = std::fs::remove_file(&temp);
        } else if wait {
            return flush_name(path).map_err(Failure::Drive);
        }
        done
    }

    pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
        let to = &std::fs::canonicalize(to).unwrap_or_else(|_| to.to_path_buf());
        let mut name = temp_prefix(to)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
        name.push(unique());
        name.push(EXTENSION);
        let temp = to.with_file_name(name);
        let done = std::fs::copy(from, &temp)
            .and_then(|_| flush_copy(&temp))
            .and_then(|()| swap(&temp, to));
        if done.is_err() {
            let _ = std::fs::remove_file(&temp);
            return done;
        }
        flush_name(to)
    }

    fn flush_copy(temp: &Path) -> io::Result<()> {
        // (that of a read-only file cannot be opened to write it, which
        // Windows needs to flush it)
        #[cfg(unix)]
        return std::fs::File::open(temp)?.sync_all();
        #[cfg(not(unix))]
        match OpenOptions::new().write(true).open(temp) {
            Ok(f) => f.sync_all(),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// `private`: readable by its owner alone until it has the permissions
    /// of the file it replaces.
    fn create(temp: &Path, private: bool) -> io::Result<std::fs::File> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        options.open(temp)
    }

    fn fill(mut f: std::fs::File, bytes: &dyn Content) -> io::Result<()> {
        bytes.write(0..bytes.len(), &mut f)?;
        // a name can get to the disk before the content does: the file would
        // be empty after a power cut
        f.sync_all()
    }

    /// Gives the new file the owner, attributes and permissions of the old
    /// one. An error when that cannot be done: the old one is written in
    /// place then.
    #[cfg(unix)]
    fn like_old(path: &Path, old: &Metadata, temp: &Path) -> io::Result<()> {
        use std::os::unix::fs::{chown, MetadataExt};
        let new = std::fs::metadata(temp)?;
        if (new.uid(), new.gid()) != (old.uid(), old.gid()) {
            chown(temp, Some(old.uid()), Some(old.gid()))?;
        }
        // a file system without extended attributes has none to keep
        if let Ok(names) = xattr::list(path) {
            for name in names {
                if let Some(value) = xattr::get(path, &name)? {
                    if xattr::get(temp, &name).ok().flatten().as_ref() != Some(&value) {
                        xattr::set(temp, &name, &value)?;
                    }
                }
            }
        }
        std::fs::set_permissions(temp, old.permissions())
    }

    /// Gives the new file the creation time, permissions, named streams and
    /// attributes of the old one. Not with `ReplaceFileW`, which does all
    /// that: it moves the old file away before the new one gets its name, so
    /// a program killed in between leaves no file at all.
    #[cfg(windows)]
    fn like_old(path: &Path, old: &Metadata, temp: &Path) -> io::Result<()> {
        use std::os::windows::fs::{FileTimesExt, MetadataExt};
        use windows_sys::Win32::Storage::FileSystem::*;
        // how the disk stores the file: the old one is written in place when
        // the new one is not stored alike
        const STORED: u32 = FILE_ATTRIBUTE_COMPRESSED
            | FILE_ATTRIBUTE_ENCRYPTED
            | FILE_ATTRIBUTE_SPARSE_FILE
            | FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_INTEGRITY_STREAM;
        const KEPT: u32 =
            FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
        let (was, is) = (
            old.file_attributes(),
            std::fs::metadata(temp)?.file_attributes(),
        );
        if (was ^ is) & STORED != 0 {
            return Err(io::Error::other("stored in another way"));
        }
        for name in streams(path)? {
            std::fs::write(
                with_stream(temp, &name),
                std::fs::read(with_stream(path, &name))?,
            )?;
        }
        if let Ok(created) = old.created() {
            let times = std::fs::FileTimes::new().set_created(created);
            OpenOptions::new()
                .write(true)
                .open(temp)?
                .set_times(times)?;
        }
        let access = access_list(path)?;
        if access != access_list(temp)? {
            set_access_list(temp, access)?;
        }
        // last: a hidden file is not as easily written
        let attributes = (was & KEPT) | FILE_ATTRIBUTE_ARCHIVE;
        succeeded(unsafe { SetFileAttributesW(wide(temp).as_ptr(), attributes) })
    }

    #[cfg(windows)]
    fn wide(p: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        p.as_os_str().encode_wide().chain([0]).collect()
    }

    #[cfg(windows)]
    fn succeeded(result: i32) -> io::Result<()> {
        if result == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(windows)]
    fn with_stream(path: &Path, stream: &std::ffi::OsStr) -> PathBuf {
        let mut p = path.as_os_str().to_os_string();
        p.push(stream);
        PathBuf::from(p)
    }

    /// The named streams of a file, as `:name:$DATA`.
    #[cfg(windows)]
    fn streams(path: &Path) -> io::Result<Vec<OsString>> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::Foundation::{
            ERROR_CALL_NOT_IMPLEMENTED, ERROR_HANDLE_EOF, ERROR_INVALID_FUNCTION,
            ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard,
            WIN32_FIND_STREAM_DATA,
        };
        let mut found = Vec::new();
        let mut data: WIN32_FIND_STREAM_DATA = unsafe { std::mem::zeroed() };
        let to = (&raw mut data).cast();
        let find = unsafe { FindFirstStreamW(wide(path).as_ptr(), FindStreamInfoStandard, to, 0) };
        if find == INVALID_HANDLE_VALUE {
            let e = io::Error::last_os_error();
            return match e.raw_os_error().unwrap_or(0) as u32 {
                // a file system without streams has none to keep
                ERROR_HANDLE_EOF
                | ERROR_INVALID_PARAMETER
                | ERROR_INVALID_FUNCTION
                | ERROR_NOT_SUPPORTED
                | ERROR_CALL_NOT_IMPLEMENTED => Ok(found),
                _ => Err(e),
            };
        }
        let result = loop {
            let name = unsafe { (*to.cast::<WIN32_FIND_STREAM_DATA>()).cStreamName };
            let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            let name = OsString::from_wide(&name[..len]);
            // the content itself has no name
            if name != "::$DATA" {
                found.push(name);
            }
            if unsafe { FindNextStreamW(find, to) } == 0 {
                let e = io::Error::last_os_error();
                break match e.raw_os_error() {
                    Some(n) if n as u32 == ERROR_HANDLE_EOF => Ok(found),
                    _ => Err(e),
                };
            }
        };
        unsafe { FindClose(find) };
        result
    }

    /// Who may do what with a file: a security descriptor with that part
    /// alone, in words so that it is aligned.
    #[cfg(windows)]
    fn access_list(path: &Path) -> io::Result<Vec<u64>> {
        use windows_sys::Win32::Security::{GetFileSecurityW, DACL_SECURITY_INFORMATION};
        let path = wide(path);
        let mut buffer: Vec<u64> = Vec::new();
        let mut needed = 0;
        for _ in 0..3 {
            let ok = unsafe {
                GetFileSecurityW(
                    path.as_ptr(),
                    DACL_SECURITY_INFORMATION,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 8) as u32,
                    &mut needed,
                )
            };
            if ok != 0 {
                return Ok(buffer);
            }
            let e = io::Error::last_os_error();
            if needed as usize <= buffer.len() * 8 {
                return Err(e);
            }
            buffer = vec![0; (needed as usize).div_ceil(8)];
        }
        Err(io::Error::other("the permissions keep changing"))
    }

    #[cfg(windows)]
    fn set_access_list(path: &Path, mut list: Vec<u64>) -> io::Result<()> {
        use windows_sys::Win32::Security::{
            GetSecurityDescriptorControl, SetFileSecurityW, SetSecurityDescriptorControl,
            DACL_SECURITY_INFORMATION, SE_DACL_AUTO_INHERITED, SE_DACL_AUTO_INHERIT_REQ,
        };
        let list = list.as_mut_ptr().cast();
        let (mut control, mut revision) = (0, 0);
        unsafe {
            succeeded(GetSecurityDescriptorControl(
                list,
                &mut control,
                &mut revision,
            ))?;
            // what comes from the folder goes on following the folder
            if control & SE_DACL_AUTO_INHERITED != 0 {
                let ask = SE_DACL_AUTO_INHERIT_REQ;
                succeeded(SetSecurityDescriptorControl(list, ask, ask))?;
            }
            succeeded(SetFileSecurityW(
                wide(path).as_ptr(),
                DACL_SECURITY_INFORMATION,
                list,
            ))
        }
    }

    /// One step of the file system: there is a file `path` at every moment.
    fn swap(temp: &Path, path: &Path) -> io::Result<()> {
        // on Windows a virus scanner or an indexer may be at one of the two
        // for a moment
        #[cfg(windows)]
        for wait in [5, 20, 50] {
            match std::fs::rename(temp, path) {
                // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION
                Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => {
                    std::thread::sleep(Duration::from_millis(wait));
                }
                done => return done,
            }
        }
        std::fs::rename(temp, path)
    }

    // ----- in place -----

    /// `copy`: the new content in the recovery folder.
    fn in_place(path: &Path, bytes: &dyn Content, copy: Option<PathBuf>) -> io::Result<()> {
        let result = overwrite(path, bytes);
        match &result {
            Ok(()) => {}
            // nothing was changed
            Err((_, false)) => {}
            // the file is damaged and the copy is what is left of it, but
            // the document is still open and its user is told: the copy
            // stays for the next start
            Err((_, true)) => {
                if let Some(copy) = copy {
                    left().push((path.to_path_buf(), copy));
                }
                return result.map_err(|(e, _)| e);
            }
        }
        if let Some(copy) = copy {
            if !remove_copy(&copy) {
                left().push((path.to_path_buf(), copy));
            }
        }
        result.map_err(|(e, _)| e)
    }

    /// The error, and whether the old content was touched.
    fn overwrite(path: &Path, bytes: &dyn Content) -> Result<(), (io::Error, bool)> {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|e| (e, false))?;
        // (as the open file has it: a drive that comes and goes may have said
        // before that there is none)
        let old_len = f.metadata().map_err(|e| (e, false))?.len();
        let common = bytes.len().min(old_len as usize);
        // what makes the file longer goes first: a full disk is noticed
        // while the old content is still there
        if bytes.len() > common {
            let longer = f
                .seek(SeekFrom::Start(old_len))
                .and_then(|_| bytes.write(common..bytes.len(), &mut f))
                .and_then(|()| f.sync_all());
            if let Err(e) = longer {
                let restored = f.set_len(old_len);
                return Err((e, restored.is_err()));
            }
        }
        f.seek(SeekFrom::Start(0))
            .and_then(|_| bytes.write(0..common, &mut f))
            .and_then(|()| f.set_len(bytes.len() as u64))
            .and_then(|()| f.sync_all())
            .map_err(|e| (e, true))
    }

    /// The head comes last, once the disk has the bytes: with a head, the
    /// copy is taken for whole.
    fn fill_copy(copy: &Path, head: &[u8], bytes: &dyn Content) -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(copy)?;
        f.write_all(&vec![0; head.len()])?;
        bytes.write(0..bytes.len(), &mut f)?;
        f.sync_all()?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(head)?;
        f.sync_all()
    }

    fn keep_copy(dir: &Path, path: &Path, bytes: &dyn Content) -> io::Result<PathBuf> {
        let name = path
            .to_str()
            .filter(|p| !p.contains('\n'))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a Unicode path"))?;
        std::fs::create_dir_all(dir)?;
        let copy = dir.join(format!("{}.save", unique()));
        let mut head = HEADER.to_vec();
        head.extend_from_slice(format!("{name}\n{}\n", bytes.len()).as_bytes());
        let written = fill_copy(&copy, &head, bytes);
        if let Err(e) = written {
            if !remove_copy(&copy) {
                left().push((path.to_path_buf(), copy));
            }
            return Err(e);
        }
        Ok(copy)
    }

    fn read_copy(copy: &Path, all: &[u8]) -> Option<Unfinished> {
        let rest = all.strip_prefix(HEADER)?;
        let mut parts = rest.splitn(3, |b| *b == b'\n');
        let path = std::str::from_utf8(parts.next()?).ok()?;
        let len: usize = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
        let bytes = parts.next()?;
        // a copy cut short itself: the file was not touched yet
        (bytes.len() == len).then(|| Unfinished {
            path: PathBuf::from(path),
            bytes: bytes.to_vec(),
            copy: copy.to_path_buf(),
        })
    }

    /// Whether this was changed so recently that a running window may still
    /// be at it.
    fn is_recent(file: &Path, seconds: u64) -> bool {
        std::fs::metadata(file)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_none_or(|age| age < Duration::from_secs(seconds))
    }

    pub fn unfinished(dir: &Path) -> Vec<Unfinished> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let copy = entry.path();
            if copy.extension().is_none_or(|e| e != "save") || is_recent(&copy, 2) {
                continue;
            }
            // one that cannot be read now may be the next time
            let Ok(all) = std::fs::read(&copy) else {
                continue;
            };
            match read_copy(&copy, &all) {
                Some(u) if std::fs::read(&u.path).ok().as_ref() != Some(&u.bytes) => found.push(u),
                _ => {
                    let _ = std::fs::remove_file(&copy);
                }
            }
        }
        found
    }

    pub fn clean_up(path: &Path) {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let (Some(dir), Some(prefix)) = (path.parent(), temp_prefix(&path)) else {
            return;
        };
        let prefix = prefix.to_string_lossy().into_owned();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ours = name
                .strip_prefix(&prefix)
                .and_then(|n| n.strip_suffix(EXTENSION).or(n.strip_suffix(PART)))
                .is_some_and(|n| {
                    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'-')
                });
            if ours && !is_recent(&entry.path(), 60) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs::File;

        fn folder(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("nex-safe-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn names(dir: &Path) -> Vec<String> {
            let mut n: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().into_string().unwrap())
                .collect();
            n.sort();
            n
        }

        #[test]
        fn a_copy_is_whole_or_was_not_made() {
            let dir = folder("copy");
            let (from, to) = (dir.join("a.txt"), dir.join("a.bak"));
            std::fs::write(&from, "new").unwrap();
            copy(&from, &to).unwrap();
            std::fs::write(&from, "newer, and longer").unwrap();
            copy(&from, &to).unwrap();
            assert_eq!(std::fs::read(&to).unwrap(), b"newer, and longer");
            // the one there is stays when there is nothing to copy
            std::fs::remove_file(&from).unwrap();
            assert!(copy(&from, &to).is_err());
            assert_eq!(std::fs::read(&to).unwrap(), b"newer, and longer");
            assert_eq!(names(&dir), ["a.bak"]);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn replaces_and_leaves_nothing_behind() {
            let dir = folder("replace");
            let f = dir.join("a.txt");
            write(&f, &&b"one"[..], true, None).unwrap();
            assert_eq!(std::fs::read(&f).unwrap(), b"one");
            write(&f, &&b"two, longer"[..], true, None).unwrap();
            write(&f, &&b"3"[..], false, None).unwrap();
            assert_eq!(std::fs::read(&f).unwrap(), b"3");
            assert_eq!(names(&dir), ["a.txt"]);
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A second handle that sees the new content has the same file; one
        /// that was replaced still shows the old content.
        #[test]
        fn a_file_on_the_desktop_is_not_replaced() {
            use std::io::Read;
            let dir = folder("desktop");
            let safe = dir.join("safe");
            let desktop = dir.join("Desktop");
            std::fs::create_dir_all(desktop.join("folder")).unwrap();
            // (`write` gives the names in this spelling, `\\?\C:\` on Windows)
            let desktop = std::fs::canonicalize(&desktop).unwrap();
            let desktops = [desktop.clone()];
            // the recovery folder cannot be made where a file is
            let no_safe = dir.join("file");
            std::fs::write(&no_safe, "").unwrap();
            for (name, safe, same) in [
                ("a.txt", &safe, true),
                ("folder/a.txt", &safe, false),
                ("b.txt", &no_safe, false),
            ] {
                let f = desktop.join(name);
                for text in ["longer than it was before", "short"] {
                    std::fs::write(&f, "the old text").unwrap();
                    let mut open = File::open(&f).unwrap();
                    write_beside(&f, &text.as_bytes(), true, Some(safe), &desktops).unwrap();
                    assert_eq!(std::fs::read(&f).unwrap(), text.as_bytes());
                    let mut seen = String::new();
                    open.read_to_string(&mut seen).unwrap();
                    assert_eq!(seen == text, same, "{name}");
                }
            }
            assert!(names(&safe).is_empty());
            assert_eq!(names(&desktop), ["a.txt", "b.txt", "folder"]);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[cfg(windows)]
        #[test]
        fn finds_the_desktop() {
            // an account that never signed in may have none
            let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
            if let Ok(desktop) = std::fs::canonicalize(home.join("Desktop")) {
                let found = desktops();
                assert!(!found.is_empty(), "{desktop:?}");
            }
        }

        #[test]
        fn a_read_only_file_is_refused() {
            let dir = folder("readonly");
            let f = dir.join("a.txt");
            std::fs::write(&f, "old").unwrap();
            let mut p = std::fs::metadata(&f).unwrap().permissions();
            p.set_readonly(true);
            std::fs::set_permissions(&f, p.clone()).unwrap();
            // root may write it, on Unix
            if OpenOptions::new().write(true).open(&f).is_err() {
                assert!(write(&f, &&b"new"[..], true, None).is_err());
                assert_eq!(std::fs::read(&f).unwrap(), b"old");
            }
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            std::fs::set_permissions(&f, p).unwrap();
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[cfg(unix)]
        #[test]
        fn keeps_links_and_permissions() {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let dir = folder("links");
            let f = dir.join("a.sh");
            std::fs::write(&f, "old").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o751)).unwrap();
            let link = dir.join("link");
            std::os::unix::fs::symlink("a.sh", &link).unwrap();
            write(&link, &&b"through the link"[..], true, None).unwrap();
            assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
            assert_eq!(std::fs::read(&f).unwrap(), b"through the link");
            let mode = std::fs::metadata(&f).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o751);
            // a second name of the file: both see the new content
            let hard = dir.join("hard");
            std::fs::hard_link(&f, &hard).unwrap();
            for text in ["longer than it was before", "short"] {
                write(&f, &text.as_bytes(), true, Some(&dir.join("safe"))).unwrap();
                assert_eq!(std::fs::read(&hard).unwrap(), text.as_bytes());
            }
            assert_eq!(std::fs::metadata(&f).unwrap().nlink(), 2);
            assert!(names(&dir.join("safe")).is_empty());
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[cfg(windows)]
        #[test]
        fn keeps_streams_attributes_and_creation_time() {
            use std::os::windows::fs::{FileTimesExt, MetadataExt};
            use windows_sys::Win32::Storage::FileSystem::{
                SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN,
            };
            let dir = folder("kept");
            let f = dir.join("a.txt");
            let stream = with_stream(&f, ":note:$DATA".as_ref());
            std::fs::write(&f, "old").unwrap();
            std::fs::write(&stream, "a note").unwrap();
            let created = std::time::SystemTime::now() - Duration::from_secs(1_000_000);
            let h = File::options().write(true).open(&f).unwrap();
            h.set_times(std::fs::FileTimes::new().set_created(created))
                .unwrap();
            drop(h);
            succeeded(unsafe { SetFileAttributesW(wide(&f).as_ptr(), FILE_ATTRIBUTE_HIDDEN) })
                .unwrap();
            let old = std::fs::metadata(&f).unwrap();
            let access = access_list(&f).unwrap();
            replace(&f, &&b"new"[..], Some(&old), true).unwrap();
            let new = std::fs::metadata(&f).unwrap();
            assert_eq!(std::fs::read(&f).unwrap(), b"new");
            assert_eq!(std::fs::read(&stream).unwrap(), b"a note");
            assert_eq!(new.creation_time(), old.creation_time());
            assert_ne!(new.file_attributes() & FILE_ATTRIBUTE_HIDDEN, 0);
            assert!(access_list(&f).unwrap() == access);
            assert_eq!(names(&dir), ["a.txt"]);
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// `/dev/full`: every write to it finds the disk full.
        #[cfg(target_os = "linux")]
        #[test]
        fn knows_a_full_disk() {
            let mut f = OpenOptions::new().write(true).open("/dev/full").unwrap();
            assert!(is_full(&f.write_all(b"x").unwrap_err()));
        }

        #[test]
        fn finds_an_unfinished_write() {
            let dir = folder("unfinished");
            let safe = dir.join("safe");
            let f = dir.join("a.txt");
            let copy = keep_copy(&safe, &f, &&b"new\ncontent\n"[..]).unwrap();
            std::fs::write(&f, "new\nco").unwrap();
            let cut = safe.join("1-1.save");
            std::fs::write(&cut, &std::fs::read(&copy).unwrap()[..40]).unwrap();
            assert!(unfinished(&safe).is_empty(), "it may still be going on");
            let old = std::time::SystemTime::now() - Duration::from_secs(100);
            for c in [&copy, &cut] {
                let c = File::options().write(true).open(c).unwrap();
                c.set_modified(old).unwrap();
            }
            let found = unfinished(&safe);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].path, f);
            assert_eq!(found[0].bytes, b"new\ncontent\n");
            assert!(!cut.exists(), "cut short before the file was touched");
            // the file got its content after all
            std::fs::write(&f, "new\ncontent\n").unwrap();
            assert!(unfinished(&safe).is_empty());
            assert!(!copy.exists());
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn removes_only_old_leftovers_of_the_file() {
            let dir = folder("leftovers");
            let f = dir.join("a.txt");
            let old = std::time::SystemTime::now() - Duration::from_secs(100);
            for n in [
                "a.txt",
                ".a.txt.12-0.nex-tmp",
                ".a.txt.mine.nex-tmp",
                ".b.txt.12-0.nex-tmp",
                ".a.txt.12.nex-part",
                // (whole: its user was told of it)
                ".a.txt.12.nex-save",
            ] {
                std::fs::write(dir.join(n), "x").unwrap();
                let h = File::options().write(true).open(dir.join(n)).unwrap();
                h.set_modified(old).unwrap();
            }
            std::fs::write(dir.join(".a.txt.13-0.nex-tmp"), "x").unwrap();
            clean_up(&f);
            assert_eq!(
                names(&dir),
                [
                    ".a.txt.12.nex-save",
                    ".a.txt.13-0.nex-tmp",
                    ".a.txt.mine.nex-tmp",
                    ".b.txt.12-0.nex-tmp",
                    "a.txt"
                ]
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
