//! NotepadEX's end: does with files what SQLite in its process asks for, if
//! it may.
//!
//! Who has taken over that process can ask for anything. So nothing here
//! relies on what comes: which file it is, the numbers, their order.

use super::{changes, take_over, Io, Region, Told, REGION};
use rusqlite::ffi::{self, sqlite3_file, sqlite3_io_methods, sqlite3_vfs};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr, CString};

/// The most that is read or written at a time, and read ahead.
const PIECE: u32 = 256 << 20;
const AHEAD: u32 = 1 << 20;
/// Files that are open at a time.
const OPEN: usize = 200;
/// Regions of the shared memory: enough for a log of 60 GB.
const REGIONS: usize = 4096;

// ----- which files -------------------------------------------------------------

/// What a file is to the databases that are open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Database,
    Journal,
    Log,
    /// The journal of a transaction in several databases at once.
    Super,
    /// A journal that such a one names: another of its databases.
    Other,
}

/// The files that the process may have.
#[derive(Default)]
struct Allowed {
    /// The databases, by their full names.
    databases: HashSet<String>,
    /// The databases that the user named, as they are written there.
    named: HashSet<String>,
    others: HashSet<String>,
    read_only: bool,
    /// The last that was refused.
    refused: Option<String>,
}

/// `-mj` and nine digits, as SQLite calls the journals of several databases.
fn is_super(end: &str) -> bool {
    end.strip_prefix("-mj")
        .is_some_and(|d| d.len() == 9 && d.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl Allowed {
    fn part(&self, name: &str) -> Option<Part> {
        if self.databases.contains(name) {
            return Some(Part::Database);
        }
        let of = |end: &str| {
            let database = name.strip_suffix(end);
            database.is_some_and(|d| self.databases.contains(d))
        };
        if of("-journal") {
            Some(Part::Journal)
        } else if of("-wal") {
            Some(Part::Log)
        } else if name
            .len()
            .checked_sub(12)
            .and_then(|i| name.get(i..))
            .is_some_and(is_super)
        {
            // also that of a database which is not open: after a crash it
            // tells whether the transaction was committed
            Some(Part::Super)
        } else if self.others.contains(name) {
            Some(Part::Other)
        } else {
            None
        }
    }

    fn check(&mut self, name: &str) -> Option<Part> {
        let part = self.part(name);
        if part.is_none() {
            self.refused = Some(name.to_string());
        }
        part
    }

    /// Lets the process have the files that a statement of the user names.
    fn learn(&mut self, sql: &str) {
        let mut tokens = crate::sql::tokens(sql, crate::Kind::Sqlite);
        tokens.retain(|t| !matches!(t.what, crate::sql::What::Comment));
        let text = |t: &crate::sql::Token| sql.get(t.start..t.end).unwrap_or_default();
        let first = tokens.first().map(text).unwrap_or_default();
        if !["ATTACH", "VACUUM"]
            .iter()
            .any(|w| first.eq_ignore_ascii_case(w))
        {
            return;
        }
        for t in tokens.iter().skip(1) {
            let name = unquoted(text(t));
            self.named.extend(of_uri(&name));
            self.named.insert(name);
        }
    }
}

/// The text that a quoted token stands for.
fn unquoted(token: &str) -> String {
    let mut inner = token.chars();
    let (first, last) = (inner.next(), inner.next_back());
    match (first, last) {
        (Some(a @ ('\'' | '"' | '`')), Some(b)) if a == b => {
            inner.as_str().replace(&format!("{a}{a}"), &a.to_string())
        }
        (Some('['), Some(']')) => inner.as_str().to_string(),
        _ => token.to_string(),
    }
}

/// The file in `file:name?mode=ro`, as SQLite reads it.
fn of_uri(name: &str) -> Option<String> {
    let rest = name.strip_prefix("file:")?;
    let rest = match rest.strip_prefix("//") {
        Some(rest) => &rest[rest.find('/')?..],
        None => rest,
    };
    let rest = &rest.as_bytes()[..rest.find(['?', '#']).unwrap_or(rest.len())];
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let code = (rest[i] == b'%')
            .then(|| rest.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(rest[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    // /C:/folder
    if cfg!(windows) && out.first() == Some(&b'/') && out.get(2) == Some(&b':') {
        out.remove(0);
    }
    String::from_utf8(out).ok()
}

// ----- the files that are open -------------------------------------------------

/// A name as the functions of SQLite want it, which look around in it.
struct Name {
    all: *const c_char,
    this: *const c_char,
}

impl Name {
    fn new(name: &str, part: Part) -> Option<Name> {
        let database = match part {
            Part::Journal => name.strip_suffix("-journal")?,
            Part::Log => name.strip_suffix("-wal")?,
            _ => name,
        };
        let c = |end: &str| CString::new(format!("{database}{end}")).ok();
        let (database, journal, log) = (c("")?, c("-journal")?, c("-wal")?);
        // SAFETY: three C strings, which it copies, and no parameters.
        unsafe {
            let all = ffi::sqlite3_create_filename(
                database.as_ptr(),
                journal.as_ptr(),
                log.as_ptr(),
                0,
                std::ptr::null_mut(),
            );
            if all.is_null() {
                return None;
            }
            let this = match part {
                Part::Journal => ffi::sqlite3_filename_journal(all),
                Part::Log => ffi::sqlite3_filename_wal(all),
                _ => all,
            };
            Some(Name { all, this })
        }
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        // SAFETY: made by sqlite3_create_filename and freed once.
        unsafe { ffi::sqlite3_free_filename(self.all) };
    }
}

struct File {
    /// Room for what SQLite calls a file on this system.
    room: Vec<u64>,
    /// `None`: a temporary file. It has to live as long as the file.
    _name: Option<Name>,
    part: Option<Part>,
    lock: c_int,
    regions: Vec<Region>,
    /// The shared memory may only be read.
    fixed: bool,
    /// Whether the shared memory was asked for, and its locks that are held.
    shared: bool,
    held: [u8; 2],
}

impl File {
    fn raw(&mut self) -> *mut sqlite3_file {
        self.room.as_mut_ptr().cast()
    }

    fn methods(&mut self) -> &'static sqlite3_io_methods {
        // SAFETY: a file that was opened has them, and they are part of
        // SQLite's code.
        unsafe { &*(*self.raw()).pMethods }
    }

    fn unmap(&mut self, delete: bool) -> c_int {
        if !std::mem::take(&mut self.shared) {
            return ffi::SQLITE_OK;
        }
        let m = self.methods();
        let held = std::mem::take(&mut self.held);
        for (held, kind) in held
            .into_iter()
            .zip([ffi::SQLITE_SHM_SHARED, ffi::SQLITE_SHM_EXCLUSIVE])
        {
            for i in (0..ffi::SQLITE_SHM_NLOCK).filter(|i| held & (1 << i) != 0) {
                // SAFETY: the file is open and has shared memory.
                unsafe { m.xShmLock.unwrap()(self.raw(), i, 1, ffi::SQLITE_SHM_UNLOCK | kind) };
            }
        }
        // (the memory is gone after this)
        self.regions.clear();
        // SAFETY: as above.
        unsafe { m.xShmUnmap.unwrap()(self.raw(), delete.into()) }
    }

    /// Whether `flags` is a lock or the end of one that SQLite asks for.
    /// Remembers it when `done`.
    fn shm_lock(&mut self, first: i32, count: i32, flags: i32, done: bool) -> bool {
        const LOCK: i32 = ffi::SQLITE_SHM_LOCK;
        const UNLOCK: i32 = ffi::SQLITE_SHM_UNLOCK;
        let shared = match flags & !(LOCK | UNLOCK) {
            ffi::SQLITE_SHM_SHARED => true,
            ffi::SQLITE_SHM_EXCLUSIVE => false,
            _ => return false,
        };
        let most = ffi::SQLITE_SHM_NLOCK;
        if first < 0 || count < 1 || first >= most || count > most - first || (shared && count > 1)
        {
            return false;
        }
        let bits = (((1u32 << count) - 1) << first) as u8;
        let [s, x] = self.held;
        let mine = if shared { s } else { x };
        let fits = match flags & (LOCK | UNLOCK) {
            LOCK => (s | x) & bits == 0,
            UNLOCK => mine & bits == bits,
            _ => false,
        };
        if fits && done {
            self.held[usize::from(!shared)] ^= bits;
        }
        fits
    }
}

impl Drop for File {
    /// Also when the process is gone in the middle of something: its locks
    /// end, and who opens the database next finds its journal.
    fn drop(&mut self) {
        self.unmap(false);
        let m = self.methods();
        // SAFETY: the file is open, and nobody uses it after this.
        unsafe {
            if self.lock > 0 {
                m.xUnlock.unwrap()(self.raw(), 0);
            }
            m.xClose.unwrap()(self.raw());
        }
    }
}

pub(super) struct Files {
    vfs: *mut sqlite3_vfs,
    open: HashMap<u32, File>,
    next: u32,
    allowed: Allowed,
}

/// What is said about something SQLite would never ask.
const ODD: c_int = ffi::SQLITE_MISUSE;

impl Files {
    /// `path`: the database.
    pub(super) fn new(path: &str, read_only: bool) -> Option<Files> {
        // SAFETY: may be called at any time; the VFS it gives stays.
        let vfs = unsafe {
            ffi::sqlite3_initialize();
            ffi::sqlite3_vfs_find(std::ptr::null())
        };
        let allowed = Allowed {
            named: [path.to_string()].into(),
            read_only,
            ..Default::default()
        };
        (!vfs.is_null()).then(|| Files {
            vfs,
            open: HashMap::new(),
            next: 0,
            allowed,
        })
    }

    /// Before a statement of the user runs.
    pub(super) fn learn(&mut self, sql: &str) {
        self.allowed.refused = None;
        self.allowed.learn(sql);
    }

    /// The file that the statement wanted and did not get.
    pub(super) fn refused(&mut self) -> Option<String> {
        self.allowed.refused.take()
    }

    pub(super) fn close_all(&mut self) {
        self.open.clear();
    }

    pub(super) fn answer(&mut self, ask: Io, bytes: &[u8]) -> (Told, Vec<u8>) {
        let mut out = Vec::new();
        let mut value = [0; 3];
        let code = self.done(ask, bytes, &mut value, &mut out).unwrap_or(ODD);
        let told = Told {
            code,
            stop: false,
            value,
        };
        (told, out)
    }

    /// `None`: that makes no sense.
    fn done(
        &mut self,
        ask: Io,
        bytes: &[u8],
        value: &mut [i64; 3],
        out: &mut Vec<u8>,
    ) -> Option<c_int> {
        let vfs = self.vfs;
        // SAFETY: it stays, see `new`.
        let v = unsafe { &*vfs };
        // SAFETY (all below): the functions of SQLite's own VFS get what they
        // ask for: C strings, files that are open, room for what they write.
        match ask {
            Io::FullPath(name) => {
                if !self.allowed.named.contains(&name) {
                    self.allowed.refused = Some(name);
                    return Some(ffi::SQLITE_CANTOPEN);
                }
                let name = CString::new(name).ok()?;
                let mut full = vec![0u8; usize::try_from(v.mxPathname).ok()? + 1];
                let size = full.len() as c_int;
                let code =
                    unsafe { v.xFullPathname?(vfs, name.as_ptr(), size, full.as_mut_ptr().cast()) };
                let full = CStr::from_bytes_until_nul(&full).ok()?;
                if matches!(code, ffi::SQLITE_OK | ffi::SQLITE_OK_SYMLINK) {
                    let name = full.to_str().ok()?.to_string();
                    *out = name.clone().into_bytes();
                    self.allowed.databases.insert(name);
                }
                Some(code)
            }
            Io::Open(name, flags) => self.open(name, flags, value),
            Io::Delete(name, sync) => {
                let part = self.allowed.check(&name)?;
                if matches!(part, Part::Database | Part::Other) {
                    return None;
                }
                let name = CString::new(name).ok()?;
                Some(unsafe { v.xDelete?(vfs, name.as_ptr(), sync.into()) })
            }
            Io::Access(name, flags) => {
                if self.allowed.check(&name).is_none() {
                    // as if it were not there
                    return Some(ffi::SQLITE_OK);
                }
                let name = CString::new(name).ok()?;
                let mut is = 0;
                let flags = flags.clamp(0, 2);
                let code = unsafe { v.xAccess?(vfs, name.as_ptr(), flags, &raw mut is) };
                value[0] = is.into();
                Some(code)
            }
            Io::Random(n) => {
                out.resize(n.min(1024) as usize, 0);
                let n = unsafe { v.xRandomness?(vfs, out.len() as c_int, out.as_mut_ptr().cast()) };
                out.truncate(usize::try_from(n).ok()?);
                Some(ffi::SQLITE_OK)
            }
            Io::Close(file) => {
                self.open.remove(&file)?;
                Some(ffi::SQLITE_OK)
            }
            Io::Read {
                file,
                at,
                len,
                ahead,
            } => {
                let f = self.open.get_mut(&file)?;
                let code = read(f, at, len, ahead.min(AHEAD), out)?;
                if f.part == Some(Part::Super) && code == ffi::SQLITE_OK {
                    // the journals of its databases, one after the other
                    let names = out.split(|b| *b == 0);
                    let names = names.filter_map(|n| std::str::from_utf8(n).ok());
                    let names = names.filter(|n| n.ends_with("-journal"));
                    self.allowed.others.extend(names.map(String::from));
                }
                Some(code)
            }
            Io::Write(file, at) => {
                let f = self.open.get_mut(&file)?;
                let len = u32::try_from(bytes.len()).ok().filter(|n| *n <= PIECE)?;
                let from = bytes.as_ptr().cast::<c_void>();
                let at = (at >= 0).then_some(at)?;
                Some(unsafe { f.methods().xWrite?(f.raw(), from, len as c_int, at) })
            }
            Io::Truncate(file, size) => {
                let f = self.open.get_mut(&file)?;
                let size = (size >= 0).then_some(size)?;
                Some(unsafe { f.methods().xTruncate?(f.raw(), size) })
            }
            Io::Sync(file, flags) => {
                let f = self.open.get_mut(&file)?;
                Some(unsafe { f.methods().xSync?(f.raw(), flags & 0x13) })
            }
            Io::Size(file) => {
                let f = self.open.get_mut(&file)?;
                Some(unsafe { f.methods().xFileSize?(f.raw(), &raw mut value[0]) })
            }
            Io::Lock(file, level) => {
                let f = self.open.get_mut(&file)?;
                // shared from none, reserved or exclusive from shared,
                // exclusive from reserved
                if !matches!((f.lock, level), (0, 1) | (1, 2 | 4) | (2, 4)) {
                    return (f.lock >= level && level > 0).then_some(ffi::SQLITE_OK);
                }
                let code = unsafe { f.methods().xLock?(f.raw(), level) };
                if code == ffi::SQLITE_OK {
                    f.lock = level;
                }
                Some(code)
            }
            Io::Unlock(file, level) => {
                let f = self.open.get_mut(&file)?;
                let level = matches!(level, 0 | 1).then_some(level)?;
                if f.lock <= level {
                    return Some(ffi::SQLITE_OK);
                }
                let code = unsafe { f.methods().xUnlock?(f.raw(), level) };
                f.lock = level;
                Some(code)
            }
            Io::Reserved(file) => {
                let f = self.open.get_mut(&file)?;
                let mut is = 0;
                let code = unsafe { f.methods().xCheckReservedLock?(f.raw(), &raw mut is) };
                value[0] = is.into();
                Some(code)
            }
            Io::HasMoved(file) => {
                let f = self.open.get_mut(&file)?;
                let mut has: c_int = 0;
                let to = (&raw mut has).cast();
                let op = ffi::SQLITE_FCNTL_HAS_MOVED;
                let code = unsafe { f.methods().xFileControl?(f.raw(), op, to) };
                value[0] = has.into();
                Some(code)
            }
            Io::SizeHint(file, size) => {
                let f = self.open.get_mut(&file)?;
                let mut size = (size >= 0).then_some(size)?;
                let of = (&raw mut size).cast();
                let op = ffi::SQLITE_FCNTL_SIZE_HINT;
                Some(unsafe { f.methods().xFileControl?(f.raw(), op, of) })
            }
            Io::ShmMap {
                file,
                region,
                extend,
            } => {
                let f = shm_file(&mut self.open, file)?;
                let region = region as usize;
                // one after the other, as SQLite does it
                if region > f.regions.len() || region >= REGIONS {
                    return None;
                }
                let mut at: *mut c_void = std::ptr::null_mut();
                f.shared = true;
                let code = unsafe {
                    f.methods().xShmMap?(
                        f.raw(),
                        region as c_int,
                        REGION as c_int,
                        extend.into(),
                        (&raw mut at).cast(),
                    )
                };
                f.fixed |= code & 0xff == ffi::SQLITE_READONLY;
                if !at.is_null() {
                    value[0] = 1;
                    // SAFETY: it stays until the memory is unmapped, and
                    // then the regions go first.
                    let new = unsafe { Region::new(at.cast()) };
                    if region == f.regions.len() {
                        f.regions.push(new);
                    } else {
                        f.regions[region] = new;
                    }
                    *out = changes(&mut f.regions);
                }
                Some(code)
            }
            Io::ShmLock {
                file,
                first,
                count,
                flags,
            } => {
                let f = shm_file(&mut self.open, file)?;
                if !f.shared || !f.shm_lock(first, count, flags, false) {
                    return None;
                }
                take_from(f, bytes)?;
                let code = unsafe { f.methods().xShmLock?(f.raw(), first, count, flags) };
                if code == ffi::SQLITE_OK {
                    f.shm_lock(first, count, flags, true);
                }
                *out = changes(&mut f.regions);
                Some(code)
            }
            Io::ShmBarrier(file) => {
                let f = shm_file(&mut self.open, file)?;
                if f.shared {
                    take_from(f, bytes)?;
                    unsafe { f.methods().xShmBarrier?(f.raw()) };
                    *out = changes(&mut f.regions);
                }
                Some(ffi::SQLITE_OK)
            }
            Io::ShmUnmap(file, delete) => {
                let f = shm_file(&mut self.open, file)?;
                take_from(f, bytes)?;
                Some(f.unmap(delete))
            }
        }
    }

    fn open(&mut self, name: Option<String>, flags: i32, value: &mut [i64; 3]) -> Option<c_int> {
        if self.open.len() >= OPEN {
            return Some(ffi::SQLITE_CANTOPEN);
        }
        const TEMPORARY: i32 = ffi::SQLITE_OPEN_TEMP_DB
            | ffi::SQLITE_OPEN_TRANSIENT_DB
            | ffi::SQLITE_OPEN_TEMP_JOURNAL
            | ffi::SQLITE_OPEN_SUBJOURNAL;
        const NEW: i32 = ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE;
        const HOW: i32 = NEW | ffi::SQLITE_OPEN_READONLY | ffi::SQLITE_OPEN_EXCLUSIVE;
        // what kind of file it is, is not for the process to say
        let (part, flags) = match &name {
            None => {
                let kind = flags & TEMPORARY;
                let kind = (kind.count_ones() == 1).then_some(kind)?;
                let own = ffi::SQLITE_OPEN_EXCLUSIVE | ffi::SQLITE_OPEN_DELETEONCLOSE;
                (None, kind | NEW | own)
            }
            Some(name) => {
                let Some(part) = self.allowed.check(name) else {
                    return Some(ffi::SQLITE_CANTOPEN);
                };
                let kind = match part {
                    Part::Database => ffi::SQLITE_OPEN_MAIN_DB,
                    Part::Journal | Part::Other => ffi::SQLITE_OPEN_MAIN_JOURNAL,
                    Part::Log => ffi::SQLITE_OPEN_WAL,
                    Part::Super => ffi::SQLITE_OPEN_SUPER_JOURNAL,
                };
                let read =
                    part == Part::Other || (part == Part::Database && self.allowed.read_only);
                let how = match read {
                    true => ffi::SQLITE_OPEN_READONLY,
                    false => flags & HOW,
                };
                (Some(part), kind | how)
            }
        };
        let name = match (&name, part) {
            (Some(name), Some(part)) => Some(Name::new(name, part)?),
            _ => None,
        };
        let this = name.as_ref().map_or(std::ptr::null(), |n| n.this);
        // SAFETY: the VFS stays, and says how much room a file takes; the
        // name stays as long as the file.
        unsafe {
            let v = &*self.vfs;
            let mut room = vec![0u64; usize::try_from(v.szOsFile).ok()?.div_ceil(8)];
            let raw: *mut sqlite3_file = room.as_mut_ptr().cast();
            let mut got = flags;
            let code = v.xOpen?(self.vfs, this, raw, flags, &raw mut got);
            if (*raw).pMethods.is_null() {
                return Some(if code == 0 {
                    ffi::SQLITE_CANTOPEN
                } else {
                    code
                });
            }
            let mut file = File {
                room,
                _name: name,
                part,
                lock: 0,
                regions: Vec::new(),
                fixed: false,
                shared: false,
                held: [0; 2],
            };
            if code != ffi::SQLITE_OK {
                return Some(code);
            }
            let m = file.methods();
            let shm = m.iVersion >= 2 && m.xShmMap.is_some();
            let sector = m.xSectorSize.map_or(4096, |f| f(file.raw()));
            let device = m.xDeviceCharacteristics.map_or(0, |f| f(file.raw()));
            self.next += 1;
            *value = [
                self.next.into(),
                i64::from(got) << 1 | i64::from(shm),
                i64::from(sector) << 32 | i64::from(device as u32),
            ];
            self.open.insert(self.next, file);
        }
        Some(ffi::SQLITE_OK)
    }
}

/// A database that is open and can have shared memory.
fn shm_file(open: &mut HashMap<u32, File>, file: u32) -> Option<&mut File> {
    let f = open.get_mut(&file)?;
    let m = f.methods();
    let can = f.part == Some(Part::Database) && m.iVersion >= 2 && m.xShmMap.is_some();
    can.then_some(f)
}

/// What the process changed in the shared memory.
fn take_from(f: &mut File, bytes: &[u8]) -> Option<()> {
    match f.fixed {
        true => bytes.is_empty().then_some(()),
        false => take_over(&mut f.regions, bytes),
    }
}

fn read(f: &mut File, at: i64, len: u32, ahead: u32, out: &mut Vec<u8>) -> Option<c_int> {
    if at < 0 || len > PIECE {
        return None;
    }
    let m = f.methods();
    let mut total = len;
    if ahead > 0 {
        let mut size = 0;
        // SAFETY: the file is open.
        if unsafe { m.xFileSize?(f.raw(), &raw mut size) } == ffi::SQLITE_OK {
            let there = size.saturating_sub(at).clamp(0, (len + ahead).into());
            total = total.max(there as u32);
        }
    }
    let mut part = |n: u32| {
        out.clear();
        out.resize(n as usize, 0);
        // SAFETY: the file is open, and there is room for that much.
        Some(unsafe { m.xRead?(f.raw(), out.as_mut_ptr().cast(), n as c_int, at) })
    };
    match part(total)? {
        // it became shorter just now
        ffi::SQLITE_IOERR_SHORT_READ if total > len => part(len),
        code => Some(code),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn files(name: &str) -> (Files, String) {
        let dir = std::env::temp_dir().join(format!("nex-db-files-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.db").to_string_lossy().into_owned();
        std::fs::write(&path, "0123456789").unwrap();
        (Files::new(&path, false).unwrap(), path)
    }

    const DB: i32 = ffi::SQLITE_OPEN_MAIN_DB | ffi::SQLITE_OPEN_READWRITE;

    #[test]
    fn only_the_files_of_the_database() {
        let (mut files, path) = files("only");
        let dir = std::path::Path::new(&path).parent().unwrap().to_owned();
        let secret = dir.join("secret").to_string_lossy().into_owned();
        std::fs::write(&secret, "secret").unwrap();
        let mut ask = |io| {
            let (told, bytes) = files.answer(io, &[]);
            (told.code, told.value[0], bytes)
        };
        // not before its full name is known, nor any other
        assert_eq!(
            ask(Io::Open(Some(path.clone()), DB)).0,
            ffi::SQLITE_CANTOPEN
        );
        assert_eq!(ask(Io::FullPath(secret.clone())).0, ffi::SQLITE_CANTOPEN);
        let (code, _, full) = ask(Io::FullPath(path.clone()));
        assert_eq!(code, ffi::SQLITE_OK);
        let full = String::from_utf8(full).unwrap();
        assert_eq!(
            ask(Io::Open(Some(secret.clone()), DB)).0,
            ffi::SQLITE_CANTOPEN
        );
        assert_eq!(ask(Io::Access(secret.clone(), 0)).1, 0);
        for name in [&secret, &full] {
            assert_eq!(ask(Io::Delete(name.clone(), false)).0, ODD, "{name}");
        }
        let odd = format!("{full}-journal/../secret");
        assert_eq!(ask(Io::Open(Some(odd), DB)).0, ffi::SQLITE_CANTOPEN);
        // it cannot have the database deleted when it is closed
        let gone = DB | ffi::SQLITE_OPEN_DELETEONCLOSE;
        let (code, id, _) = ask(Io::Open(Some(full), gone));
        assert_eq!((code, id), (0, 1));
        assert_eq!(ask(Io::Close(1)).0, 0);
        assert!(std::fs::read(&path).is_ok() && std::fs::read(&secret).is_ok());
    }

    #[test]
    fn odd_questions_do_no_harm() {
        let (mut files, path) = files("odd");
        let (_, full) = files.answer(Io::FullPath(path), &[]);
        let full = String::from_utf8(full).unwrap();
        assert_eq!(files.answer(Io::Open(Some(full), DB), &[]).0.code, 0);
        let read = |at, len| Io::Read {
            file: 1,
            at,
            len,
            ahead: 0,
        };
        let map = |region| Io::ShmMap {
            file: 1,
            region,
            extend: true,
        };
        let lock = |first, count, flags| Io::ShmLock {
            file: 1,
            first,
            count,
            flags,
        };
        for io in [
            Io::Close(7),
            read(-1, 4),
            read(0, u32::MAX),
            Io::Write(1, -4),
            Io::Truncate(1, -1),
            Io::Lock(1, 2),
            Io::Lock(1, 9),
            Io::Unlock(1, 3),
            // the shared memory before it is there, and out of its bounds
            lock(0, 1, 2 | 8),
            map(1),
            map(u32::MAX),
            Io::Open(None, ffi::SQLITE_OPEN_MAIN_DB),
        ] {
            let said = format!("{io:?}");
            assert_eq!(files.answer(io, b"abcd").0.code, ODD, "{said}");
        }
        assert_eq!(files.answer(map(0), &[]).0.code, 0);
        for (first, count, flags) in [(8, 1, 10), (-1, 2, 10), (0, 9, 10), (0, 2, 6), (0, 1, 9)] {
            assert_eq!(files.answer(lock(first, count, flags), &[]).0.code, ODD);
        }
        let mut words = Vec::new();
        for n in [0u32, 8191, 2, 5, 5] {
            words.extend(n.to_le_bytes());
        }
        assert_eq!(files.answer(Io::ShmBarrier(1), &words).0.code, ODD);
        // the rest of its answers are as before
        let (told, bytes) = files.answer(read(2, 3), &[]);
        assert_eq!((told.code, &bytes[..]), (0, &b"234"[..]));
        // all is let go of when the process ends, whatever it held
        assert_eq!(files.answer(lock(0, 1, 10), &[]).0.code, 0);
        assert_eq!(files.answer(Io::Lock(1, 1), &[]).0.code, 0);
        files.close_all();
    }

    #[test]
    fn statements_name_files() {
        let mut a = Allowed::default();
        a.learn("select 'x.db'");
        assert!(a.named.is_empty());
        a.learn("attach 'it''s.db' as b");
        a.learn("ATTACH DATABASE \"c d.db\" AS c");
        a.learn("vacuum into 'file:e%20f.db?mode=rwc'");
        for name in ["it's.db", "c d.db", "e f.db"] {
            assert!(a.named.contains(name), "{name}: {:?}", a.named);
        }
        assert_eq!(of_uri("file:///a/b.db#x").unwrap(), "/a/b.db");
        assert_eq!(of_uri("file://localhost/a/b.db").unwrap(), "/a/b.db");
        assert!(is_super("-mj0A1B2C9FF") && !is_super("-mj0A1B2C9F/"));
    }
}
