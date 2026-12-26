//! Plugins that end NotepadEX: which one it was, and the list of plugins
//! that are not loaded because of it.
//!
//! A plugin that runs inside the program (most have a process of their own,
//! see [`Places`]) ends the program with a fault in its code, often without a chance to write anything down (an abort, a
//! broken stack, a buffer overrun). So the name is on the disk before it is
//! needed: while NotepadEX runs, `plugins/.notepadex-running-<pid>` holds
//! the plugins it loaded and the number of the one it is calling. The file
//! is mapped into memory, which makes a change as cheap as a store, and
//! Windows writes it out whatever ends the program.
//!
//! At the next start [`collect`] finds the file of a run that did not
//! remove it, and the plugin named there goes on the list of plugins that
//! are left out (`plugins/.notepadex-skipped`), until the user wants it
//! back or its DLL changes.

use std::path::{Path, PathBuf};

/// Why a plugin is not loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Its code failed.
    Crashed,
    /// NotepadEX ended while loading it.
    Loading,
    /// NotepadEX ended while it was running: it failed in a way that left
    /// no trace, or somebody ended the program, maybe because it hung.
    Running,
    /// Plugins Admin > Deactivate.
    Off,
}

impl Why {
    const ALL: [(Why, &'static str); 4] = [
        (Why::Crashed, "crashed"),
        (Why::Loading, "loading"),
        (Why::Running, "running"),
        (Why::Off, "off"),
    ];

    fn key(self) -> &'static str {
        Self::ALL.iter().find(|(w, _)| *w == self).unwrap().1
    }

    fn of(key: &str) -> Option<Why> {
        Self::ALL.iter().find(|(_, k)| *k == key).map(|(w, _)| *w)
    }

    /// For the user.
    pub fn text(self) -> &'static str {
        match self {
            Why::Crashed => "It crashed, so NotepadEX starts without it.",
            Why::Loading => {
                "NotepadEX closed unexpectedly while loading it, so it starts without it."
            }
            Why::Running => {
                "NotepadEX closed unexpectedly while it was running, so it starts without it."
            }
            Why::Off => "Deactivated.",
        }
    }
}

/// A plugin that is not loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    pub dll: PathBuf,
    pub why: Why,
    /// Size and time of the DLL then.
    version: (u64, u64),
}

const SKIPPED: &str = ".notepadex-skipped";
const RUNNING: &str = ".notepadex-running-";

/// Size and time of a DLL: another one is another version.
fn version(dll: &Path) -> (u64, u64) {
    let Ok(m) = std::fs::metadata(dll) else {
        return (0, 0);
    };
    let time = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    (m.len(), time)
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

/// The plugins left out. One that crashed gets another chance when its DLL
/// is replaced (an update).
pub fn skipped(root: &Path) -> Vec<Skipped> {
    std::fs::read_to_string(root.join(SKIPPED))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\t');
            let why = Why::of(f.next()?)?;
            let version = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
            let dll = PathBuf::from(f.next()?);
            Some(Skipped { dll, why, version })
        })
        .filter(|s| s.dll.is_file() && (s.why == Why::Off || s.version == version(&s.dll)))
        .collect()
}

fn store(root: &Path, list: &[Skipped]) -> std::io::Result<()> {
    let file = root.join(SKIPPED);
    if list.is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let text: String = list
        .iter()
        .map(|s| {
            let (size, time) = s.version;
            format!("{}\t{size}\t{time}\t{}\n", s.why.key(), s.dll.display())
        })
        .collect();
    std::fs::create_dir_all(root)?;
    std::fs::write(file, text)
}

/// Leaves `dll` out from the next start on.
pub fn skip(root: &Path, dll: &Path, why: Why) -> std::io::Result<()> {
    let mut list = skipped(root);
    list.retain(|s| !same(&s.dll, dll));
    list.push(Skipped {
        dll: dll.to_path_buf(),
        why,
        version: version(dll),
    });
    store(root, &list)
}

/// Loads `dll` again from the next start on.
pub fn allow(root: &Path, dll: &Path) -> std::io::Result<()> {
    let mut list = skipped(root);
    list.retain(|s| !same(&s.dll, dll));
    store(root, &list)
}

// ----- plugins in processes of their own ----------------------------------------

/// The plugins the user wants in processes of their own, whatever is known
/// of them: a DLL a line.
const APART: &str = ".notepadex-apart";
/// Those that run inside NotepadEX: the user's choice, or found to need it.
const INSIDE: &str = ".notepadex-inside";

/// Plugins (by the name of their DLL) that take over the window or the
/// editor, which only works inside NotepadEX. Others that need it are found
/// while they run ([`Places::needs_inside`]).
const KNOWN_INSIDE: [&str; 1] = ["HexEditor.dll"];

/// Where the plugins run: in processes of their own, except for some.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    apart: Vec<PathBuf>,
    inside: Vec<PathBuf>,
}

impl Places {
    /// Whether `dll` runs in a process of its own.
    pub fn apart(&self, dll: &Path) -> bool {
        let has = |list: &[PathBuf]| list.iter().any(|d| same(d, dll));
        let name = dll.file_name().unwrap_or_default().to_string_lossy();
        has(&self.apart)
            || !has(&self.inside) && !KNOWN_INSIDE.iter().any(|k| name.eq_ignore_ascii_case(k))
    }

    /// The user's choice.
    pub fn choose(&mut self, dll: &Path, apart: bool) {
        self.apart.retain(|d| !same(d, dll));
        self.inside.retain(|d| !same(d, dll));
        let list = if apart {
            &mut self.apart
        } else {
            &mut self.inside
        };
        list.push(dll.to_path_buf());
    }

    /// Whether the user wants `dll` in a process of its own.
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub fn chosen_apart(&self, dll: &Path) -> bool {
        self.apart.iter().any(|d| same(d, dll))
    }

    /// `dll` did something that only works inside NotepadEX. False when it
    /// goes inside already, or the user wants it apart all the same.
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub fn needs_inside(&mut self, dll: &Path) -> bool {
        if !self.apart(dll) || self.chosen_apart(dll) {
            return false;
        }
        self.inside.push(dll.to_path_buf());
        true
    }

    pub fn store(&self, root: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(root)?;
        for (file, dlls) in [(APART, &self.apart), (INSIDE, &self.inside)] {
            let lines: Vec<String> = dlls.iter().map(|d| d.display().to_string()).collect();
            std::fs::write(root.join(file), lines.join("\n"))?;
        }
        Ok(())
    }
}

pub fn places(root: &Path) -> Places {
    let read = |file: &str| {
        let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
        let dlls = text.lines().filter(|l| !l.is_empty());
        dlls.map(PathBuf::from).collect()
    };
    Places {
        apart: read(APART),
        inside: read(INSIDE),
    }
}

// ----- the file of a run ------------------------------------------------------

/// What the file begins with: four numbers follow (see [`Head`]), then the
/// DLLs, a line each.
const MAGIC: &[u8; 8] = b"NEXPLUG1";
const HEAD: usize = 8 + 4 * 4;

/// The numbers of the file. Plugins count from 1; 0 is none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Head {
    /// Being called now.
    current: u32,
    /// Its code failed.
    crashed: u32,
    /// All plugins are loaded.
    ready: u32,
    /// A fault was in its code since the last frame, one that may have been
    /// dealt with.
    suspect: u32,
}

/// The content of a run's file with no plugin running.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn content(dlls: &[PathBuf]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.resize(HEAD, 0);
    for d in dlls {
        out.extend_from_slice(d.to_string_lossy().as_bytes());
        out.push(b'\n');
    }
    out
}

/// The name of the plugin that process `pid`, which has ended, was in, and
/// whether it was its code that failed. Nothing is changed: the next start
/// finds the same ([`collect`]).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn blamed_by(root: &Path, pid: u32) -> Option<(String, bool)> {
    let bytes = std::fs::read(root.join(format!("{RUNNING}{pid}"))).ok()?;
    let (dll, why) = blamed(&bytes)?;
    let name = dll.file_stem()?.to_string_lossy().into_owned();
    Some((name, why == Why::Crashed))
}

/// The plugin the file of a run that ended blames.
fn blamed(bytes: &[u8]) -> Option<(PathBuf, Why)> {
    if !bytes.starts_with(MAGIC) || bytes.len() < HEAD {
        return None;
    }
    let n = |i: usize| {
        let at = 8 + i * 4;
        u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    };
    let head = Head {
        current: n(0),
        crashed: n(1),
        ready: n(2),
        suspect: n(3),
    };
    let (index, why) = match head {
        Head {
            crashed: c @ 1.., ..
        } => (c, Why::Crashed),
        Head {
            suspect: s @ 1.., ..
        } => (s, Why::Crashed),
        Head { current: 0, .. } => return None,
        Head {
            current, ready: 0, ..
        } => (current, Why::Loading),
        Head { current, .. } => (current, Why::Running),
    };
    let text = String::from_utf8_lossy(&bytes[HEAD..]);
    let dll = text.lines().nth(index as usize - 1)?;
    Some((PathBuf::from(dll), why))
}

/// Looks for runs that ended without removing their file. The plugins they
/// blame are left out from now on, and returned.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn collect(root: &Path) -> Vec<(PathBuf, Why)> {
    let mut out: Vec<(PathBuf, Why)> = Vec::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().starts_with(RUNNING) {
            continue;
        }
        let path = e.path();
        // A run that goes on keeps its file open, so it is not removed. One
        // that crashed may still be on its way out.
        let mut bytes = std::fs::read(&path).unwrap_or_default();
        let mut gone = std::fs::remove_file(&path).is_ok();
        for _ in 0..10 {
            if gone || !matches!(blamed(&bytes), Some((_, Why::Crashed))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            bytes = std::fs::read(&path).unwrap_or(bytes);
            gone = std::fs::remove_file(&path).is_ok();
        }
        if !gone {
            continue;
        }
        let Some((dll, why)) = blamed(&bytes) else {
            continue;
        };
        if skip(root, &dll, why).is_ok() && !out.iter().any(|(d, _)| same(d, &dll)) {
            out.push((dll, why));
        }
    }
    out
}

#[cfg(windows)]
pub use run::{alive, crashed_at, ready, start, stop, Calling};

#[cfg(windows)]
mod run {
    use super::*;
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering::SeqCst};
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{CloseHandle, HMODULE};
    use windows_sys::Win32::Foundation::{
        EXCEPTION_ACCESS_VIOLATION, EXCEPTION_ILLEGAL_INSTRUCTION, EXCEPTION_INT_DIVIDE_BY_ZERO,
        EXCEPTION_PRIV_INSTRUCTION, EXCEPTION_STACK_OVERFLOW,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, RtlCaptureStackBackTrace, EXCEPTION_POINTERS,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_WRITE,
        MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    };

    /// The four numbers of [`Head`] in the mapped file; null when there is
    /// none.
    static HEAD_AT: AtomicPtr<AtomicU32> = AtomicPtr::new(std::ptr::null_mut());
    static FILE: OnceLock<PathBuf> = OnceLock::new();
    /// Open for as long as this run goes on: nobody else can remove it.
    static OPEN: Mutex<Option<std::fs::File>> = Mutex::new(None);
    /// The folder of each plugin with a `\` at its end, in lower case.
    static FOLDERS: OnceLock<Vec<Vec<u16>>> = OnceLock::new();

    fn number(i: usize) -> Option<&'static AtomicU32> {
        let p = HEAD_AT.load(SeqCst);
        // SAFETY: the view begins on a page, so its numbers are aligned. It
        // is unmapped only by `stop`, on the thread that calls plugins.
        (!p.is_null()).then(|| unsafe { &*p.add(2 + i) })
    }

    /// Before the plugins `dlls` are loaded.
    pub fn start(root: &Path, dlls: &[PathBuf]) {
        let path = root.join(format!("{RUNNING}{}", std::process::id()));
        let _ = std::fs::create_dir_all(root);
        if std::fs::write(&path, content(dlls)).is_err() || FILE.set(path.clone()).is_err() {
            return;
        }
        let folders = dlls
            .iter()
            .map(|d| {
                let d = std::path::absolute(d).unwrap_or_else(|_| d.clone());
                let folder = d.parent().unwrap_or(&d).as_os_str().encode_wide();
                folder.chain([u16::from(b'\\')]).map(lower).collect()
            })
            .collect();
        let _ = FOLDERS.set(folders);
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
        else {
            return;
        };
        // SAFETY: the whole of the file just written, longer than HEAD.
        unsafe {
            let map = CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                0,
                std::ptr::null(),
            );
            if map.is_null() {
                return;
            }
            HEAD_AT.store(
                MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, 0).Value.cast(),
                SeqCst,
            );
            CloseHandle(map);
            AddVectoredExceptionHandler(1, Some(fault));
        }
        *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
    }

    /// The plugins are loaded.
    pub fn ready() {
        if let Some(n) = number(2) {
            n.store(1, SeqCst);
        }
    }

    /// A frame begins: whatever fault there was, NotepadEX goes on.
    pub fn alive() {
        if let Some(n) = number(3) {
            n.store(0, SeqCst);
        }
    }

    /// Called at each fault, before anything can deal with it. One in a
    /// window procedure may never get to [`crashed_at`]: Windows stops it
    /// where it called the program, which then ends in another way.
    unsafe extern "system" fn fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
        if let Some(record) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
            if matches!(
                record.ExceptionCode,
                EXCEPTION_ACCESS_VIOLATION
                    | EXCEPTION_ILLEGAL_INSTRUCTION
                    | EXCEPTION_INT_DIVIDE_BY_ZERO
                    | EXCEPTION_PRIV_INSTRUCTION
                    | EXCEPTION_STACK_OVERFLOW
            ) {
                if let (Some(n), Some(i)) = (number(3), plugin_of(record.ExceptionAddress)) {
                    n.store(i, SeqCst);
                }
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    /// NotepadEX ends as it should: no plugin is to blame for it.
    pub fn stop() {
        let p = HEAD_AT.swap(std::ptr::null_mut(), SeqCst);
        if p.is_null() {
            return;
        }
        // SAFETY: the view `start` made, which nothing uses any more.
        unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: p.cast() }) };
        *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(f) = FILE.get() {
            let _ = std::fs::remove_file(f);
        }
    }

    /// While this lives, plugin `index` (from 0) is running.
    pub struct Calling(u32);

    impl Calling {
        pub fn new(index: Option<usize>) -> Calling {
            let now = index.map_or(0, |i| i as u32 + 1);
            // a plugin may be called by another one
            Calling(number(0).map_or(0, |n| n.swap(now, SeqCst)))
        }
    }

    impl Drop for Calling {
        fn drop(&mut self) {
            if let Some(n) = number(0) {
                n.store(self.0, SeqCst);
            }
        }
    }

    fn lower(c: u16) -> u16 {
        match u8::try_from(c) {
            Ok(b) => b.to_ascii_lowercase().into(),
            Err(_) => c,
        }
    }

    /// The plugin (from 1) whose folder has the module at `address`.
    fn plugin_at(address: *const std::ffi::c_void) -> Option<u32> {
        let mut module: HMODULE = std::ptr::null_mut();
        let mut name = [0u16; 1024];
        // SAFETY: the address is only looked up.
        let len = unsafe {
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address.cast(),
                &mut module,
            ) == 0
            {
                return None;
            }
            GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize
        };
        let name = &name[..len.min(name.len())];
        FOLDERS
            .get()?
            .iter()
            .position(|f| f.len() < name.len() && f.iter().zip(name).all(|(a, b)| *a == lower(*b)))
            .map(|i| i as u32 + 1)
    }

    /// The plugin (from 1) that a fault at `address`, on this thread, is in,
    /// or that called the code it is in. Allocates nothing: the memory
    /// cannot be trusted.
    fn plugin_of(address: *const std::ffi::c_void) -> Option<u32> {
        let mut stack = [std::ptr::null_mut(); 62];
        // SAFETY: as many frames as fit.
        let n = unsafe {
            RtlCaptureStackBackTrace(
                0,
                stack.len() as u32,
                stack.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        let frames = stack[..usize::from(n)].iter().map(|p| p.cast_const());
        std::iter::once(address).chain(frames).find_map(plugin_at)
    }

    /// The program ends because of a fault at `address`, on this thread: in
    /// a plugin NotepadEX called, or in a window procedure or a thread of
    /// one.
    pub fn crashed_at(address: *const std::ffi::c_void) {
        let Some(crashed) = number(1) else { return };
        // should the search fail too
        if let Some(current) = number(0) {
            crashed.store(current.load(SeqCst), SeqCst);
        }
        if let Some(i) = plugin_of(address) {
            crashed.store(i, SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-guard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn ended(dlls: &[PathBuf], numbers: [u32; 4]) -> Vec<u8> {
        let mut b = content(dlls);
        for (i, n) in numbers.into_iter().enumerate() {
            b[8 + i * 4..12 + i * 4].copy_from_slice(&n.to_ne_bytes());
        }
        b
    }

    #[test]
    fn a_run_blames_the_plugin_it_was_in() {
        let dlls = [PathBuf::from("a/a.dll"), PathBuf::from("b/b.dll")];
        let b = |numbers| blamed(&ended(&dlls, numbers));
        assert_eq!(b([0, 0, 1, 0]), None, "ended between two calls");
        assert_eq!(b([2, 0, 0, 0]), Some((dlls[1].clone(), Why::Loading)));
        assert_eq!(b([1, 0, 1, 0]), Some((dlls[0].clone(), Why::Running)));
        assert_eq!(b([1, 2, 1, 0]), Some((dlls[1].clone(), Why::Crashed)));
        assert_eq!(b([0, 0, 1, 2]), Some((dlls[1].clone(), Why::Crashed)));
        assert_eq!(b([9, 0, 1, 0]), None);
        assert_eq!(blamed(b"NEXPLUG1"), None);
        assert_eq!(blamed(b""), None);
    }

    #[test]
    fn plugins_run_apart_but_for_those_that_cannot() {
        let root = folder("places");
        let [a, b] = ["A", "B"].map(|n| root.join(n).join(format!("{n}.dll")));
        let hex = root.join("HexEditor").join("hexeditor.dll");
        let mut p = places(&root);
        assert!(p.apart(&a) && p.apart(&b) && !p.apart(&hex));
        assert!(p.needs_inside(&a));
        assert!(!p.needs_inside(&a), "said once");
        assert!(!p.needs_inside(&hex));
        // what the user chose stays
        p.choose(&b, true);
        p.choose(&hex, true);
        assert!(!p.needs_inside(&b) && !p.needs_inside(&hex));
        p.store(&root).unwrap();
        let mut p = places(&root);
        assert!(!p.apart(&a) && p.apart(&b) && p.apart(&hex));
        p.choose(&a, true);
        p.choose(&b, false);
        assert!(p.apart(&a) && !p.apart(&b));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_plugin_is_left_out_until_it_changes() {
        let root = folder("skip");
        let dlls: Vec<PathBuf> = ["One", "Two"]
            .iter()
            .map(|n| {
                let dll = root.join(n).join(format!("{n}.dll"));
                std::fs::create_dir_all(dll.parent().unwrap()).unwrap();
                std::fs::write(&dll, "x").unwrap();
                dll
            })
            .collect();
        assert!(collect(&root).is_empty());
        let running = root.join(format!("{RUNNING}1"));
        std::fs::write(&running, ended(&dlls, [2, 0, 1, 0])).unwrap();
        assert_eq!(blamed_by(&root, 1), Some(("Two".into(), false)));
        assert_eq!(blamed_by(&root, 2), None);
        assert_eq!(collect(&root), [(dlls[1].clone(), Why::Running)]);
        assert!(!running.exists());
        assert!(collect(&root).is_empty(), "told once");
        skip(&root, &dlls[0], Why::Off).unwrap();
        let names = || -> Vec<PathBuf> { skipped(&root).into_iter().map(|s| s.dll).collect() };
        assert_eq!(names(), [dlls[1].clone(), dlls[0].clone()]);
        // an update brings back what crashed, not what the user turned off
        for d in &dlls {
            std::fs::write(d, "another").unwrap();
        }
        assert_eq!(names(), [dlls[0].clone()]);
        allow(&root, &dlls[0]).unwrap();
        assert!(names().is_empty());
        assert!(!root.join(SKIPPED).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
