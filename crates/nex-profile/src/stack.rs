//! What a thread of this program is doing, as another one sees it: for a
//! window that hangs and can't say so itself.
//!
//! [`Watched::copy`] stops the thread for less than a millisecond and copies
//! its registers and its stack; nothing else happens meanwhile, because the
//! thread may hold any lock. [`Walker::calls`] works out later who called
//! whom, and [`Walker::places`] what those functions are called.

use crate::names::Names;
use crate::native::symbols::{self, Kind};
use crate::native::unwind::{self, Sections};
use crate::profile::RawFrame;
use framehop::{CacheNative, UnwindRegsNative, UnwinderNative};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(windows)]
pub use crate::native::windows::Watched;
#[cfg(target_os = "linux")]
pub use linux::Watched;
#[cfg(target_os = "macos")]
pub use mac::Watched;

/// The most of a stack that is copied: more than the main thread of a
/// Windows program has.
pub const ROOM: usize = 2 << 20;

/// A thread at one moment.
pub struct Copied {
    pub(crate) ip: u64,
    pub(crate) regs: UnwindRegsNative,
    pub(crate) sp: u64,
    pub(crate) stack: Vec<u8>,
}

/// An address: which of [`Walker`]'s files, and where in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct At {
    /// None: in no file, such as code made while the program runs.
    file: Option<usize>,
    offset: u64,
}

/// A function that was running.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Place {
    /// The name of the program or library, without its folder.
    pub module: String,
    /// The function; empty when it is not known.
    pub name: String,
    /// Its source file and the line, if known.
    pub file: String,
    pub line: u32,
    /// Where in the module.
    pub offset: u64,
}

struct Module {
    range: Range<u64>,
    path: PathBuf,
    /// The unwinder has it.
    known: bool,
}

/// The files of this program in memory, as far as they were needed. They
/// take much memory: not to be kept.
pub struct Walker {
    modules: Vec<Module>,
    unwinder: UnwinderNative<Arc<[u8]>>,
    cache: CacheNative,
    places: HashMap<At, Vec<Place>>,
    /// Of this program, once they are wanted.
    names: Option<Option<Names>>,
}

impl Walker {
    pub fn new() -> Walker {
        let mut modules: Vec<Module> = modules()
            .into_iter()
            .map(|(range, path)| Module {
                range,
                path,
                known: false,
            })
            .collect();
        modules.sort_by_key(|m| m.range.start);
        Walker {
            modules,
            unwinder: UnwinderNative::new(),
            cache: CacheNative::new(),
            places: HashMap::new(),
            names: None,
        }
    }

    fn module(&self, address: u64) -> Option<usize> {
        let after = self.modules.partition_point(|m| m.range.start <= address);
        let i = after.checked_sub(1)?;
        self.modules[i].range.contains(&address).then_some(i)
    }

    /// The calls of a thread, the innermost first.
    pub fn calls(&mut self, c: &Copied) -> Vec<At> {
        loop {
            let calls = unwind::calls(
                &self.unwinder,
                &mut self.cache,
                c.ip,
                c.regs,
                c.sp,
                &c.stack,
            );
            // a file that is not known yet ends the way, or misleads it
            let new = calls
                .iter()
                .filter_map(|a| self.module(*a))
                .find(|i| !self.modules[*i].known);
            let Some(new) = new else {
                return calls
                    .into_iter()
                    .map(|a| {
                        let file = self.module(a);
                        let start = file.map_or(0, |i| self.modules[i].range.start);
                        At {
                            file,
                            offset: a - start,
                        }
                    })
                    .collect();
            };
            let m = &mut self.modules[new];
            m.known = true;
            if let Some(s) = Sections::read(&readable(&m.path)) {
                let name = m.path.display().to_string();
                self.unwinder.add_module(s.module(name, m.range.clone()));
            }
        }
    }

    /// The functions at each address, the innermost first: more than one
    /// where the compiler put functions into others.
    pub fn places(&mut self, calls: &[At]) -> Vec<Vec<Place>> {
        let mut wanted: HashMap<usize, Vec<u64>> = HashMap::new();
        for a in calls.iter().filter(|a| !self.places.contains_key(a)) {
            if let Some(f) = a.file {
                wanted.entry(f).or_default().push(a.offset);
            }
        }
        for (file, offsets) in wanted {
            let path = &self.modules[file].path;
            let module = path.file_name().unwrap_or_default().to_string_lossy();
            let own = is_own(path);
            let mut found: HashMap<u64, Vec<RawFrame>> = HashMap::new();
            if own {
                let names = self.names.get_or_insert_with(Names::of_this_program);
                if let Some(names) = names {
                    found.extend(offsets.iter().map(|o| (*o, names.at(*o))));
                }
            }
            // a program built on this computer has it in itself
            if found.is_empty() && own && symbols::has_lines(&readable(path)) {
                found = symbols::find(&readable(path), Kind::Memory, &offsets);
            }
            if found.is_empty() && !own {
                found = exported(&readable(path), &offsets).unwrap_or_default();
            }
            for o in offsets {
                let mut out: Vec<Place> = found
                    .remove(&o)
                    .unwrap_or_default()
                    .into_iter()
                    .rev()
                    .map(|f| Place {
                        module: module.to_string(),
                        name: crate::names::short_name(&f.name),
                        file: crate::names::short_path(&f.file),
                        line: f.line,
                        offset: o,
                    })
                    .collect();
                if out.is_empty() {
                    out.push(Place {
                        module: module.to_string(),
                        offset: o,
                        ..Default::default()
                    });
                }
                let at = At {
                    file: Some(file),
                    offset: o,
                };
                self.places.insert(at, out);
            }
        }
        calls
            .iter()
            .map(|a| self.places.get(a).cloned().unwrap_or_default())
            .collect()
    }
}

impl Default for Walker {
    fn default() -> Self {
        Self::new()
    }
}

fn is_own(path: &Path) -> bool {
    std::env::current_exe().is_ok_and(|p| p == path)
}

/// Where to read the file at `path` that is in memory.
fn readable(path: &Path) -> PathBuf {
    match crate::names::this_program() {
        Some(own) if is_own(path) => own,
        _ => path.to_owned(),
    }
}

/// The functions that a library offers others, which are all that is known
/// of the system's.
fn exported(path: &Path, offsets: &[u64]) -> Option<HashMap<u64, Vec<RawFrame>>> {
    use object::read::{ExportTarget, NameOrOrdinal};
    use object::{Object as _, ObjectSymbol as _};
    let data = object::ReadCache::new(std::fs::File::open(path).ok()?);
    let (start, size) = symbols::own_part(&data)?;
    let file = object::File::parse(data.range(start, size)).ok()?;
    let base = symbols::base(&file);
    let mut all: Vec<(u64, String)> = match file.format() {
        object::BinaryFormat::Elf => file
            .dynamic_symbols()
            .filter(|s| s.is_definition() && s.kind() == object::SymbolKind::Text)
            .filter_map(|s| Some((s.address(), s.name().ok()?.to_owned())))
            .collect(),
        _ => file
            .exports()
            .ok()?
            .flatten()
            .filter_map(|e| match (e.target(), e.name()) {
                (ExportTarget::Address { address }, NameOrOrdinal::Name(name)) => {
                    Some((address, String::from_utf8_lossy(name).into_owned()))
                }
                _ => None,
            })
            .collect(),
    };
    all.sort();
    // farther behind its start it is another function, without a name
    const NEAR: u64 = 0x800;
    let mut out = HashMap::new();
    for o in offsets {
        let address = base + o;
        let after = all.partition_point(|(a, _)| *a <= address);
        let Some((at, name)) = after.checked_sub(1).map(|i| &all[i]) else {
            continue;
        };
        if address - at < NEAR {
            let frame = RawFrame {
                name: name.clone(),
                ..Default::default()
            };
            out.insert(*o, vec![frame]);
        }
    }
    Some(out)
}

#[cfg(windows)]
fn modules() -> Vec<(Range<u64>, PathBuf)> {
    crate::native::windows::modules(std::process::id())
        .into_iter()
        .map(|(start, size, path)| (start..start + size, path))
        .collect()
}

#[cfg(target_os = "linux")]
fn modules() -> Vec<(Range<u64>, PathBuf)> {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mut out: Vec<(Range<u64>, PathBuf)> = Vec::new();
    for line in maps.lines() {
        // 7f00-7f10 r-xp 00001000 08:01 1234   /usr/lib/libc.so.6
        let Some(path) = line.find('/').map(|i| &line[i..]) else {
            continue;
        };
        let mut parts = line.split_ascii_whitespace();
        let range = parts.next().and_then(|r| r.split_once('-'));
        let number = |s: &str| u64::from_str_radix(s, 16).ok();
        let Some((Some(start), Some(end))) = range.map(|(a, b)| (number(a), number(b))) else {
            continue;
        };
        let path = PathBuf::from(path);
        match out.last_mut() {
            Some(last) if last.1 == path => last.0.end = end,
            _ if parts.nth(1).and_then(number) == Some(0) => out.push((start..end, path)),
            _ => {}
        }
    }
    out
}

#[cfg(target_os = "linux")]
mod linux {
    //! The thread is interrupted by a signal, whose handler does the
    //! copying. Nothing the handler does needs a lock.

    use super::*;
    use std::cell::UnsafeCell;
    use std::sync::atomic::{AtomicPtr, AtomicU8, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    /// Who may use the [`Slot`]: the asking thread, unless it is `ASKED`
    /// (nobody yet) or `COPYING` (the handler).
    const IDLE: u8 = 0;
    const ASKED: u8 = 1;
    const COPYING: u8 = 2;
    const DONE: u8 = 3;

    struct Slot {
        state: AtomicU8,
        /// The end of the watched thread's stack.
        top: u64,
        data: UnsafeCell<Data>,
    }

    struct Data {
        registers: [u64; 33],
        stack: Vec<u8>,
        len: usize,
    }

    // SAFETY: `state` says who may use `data`.
    unsafe impl Sync for Slot {}

    static SLOT: AtomicPtr<Slot> = AtomicPtr::new(std::ptr::null_mut());

    pub struct Watched {
        thread: libc::pid_t,
        signal: libc::c_int,
        slot: &'static Slot,
    }

    #[cfg(target_arch = "x86_64")]
    fn registers(c: &libc::ucontext_t, to: &mut [u64; 33]) -> u64 {
        for (to, r) in to.iter_mut().zip(c.uc_mcontext.gregs) {
            *to = r as u64;
        }
        to[libc::REG_RSP as usize]
    }

    #[cfg(target_arch = "x86_64")]
    fn for_unwinder(r: &[u64; 33]) -> (u64, UnwindRegsNative) {
        use framehop::x86_64::Reg;
        let get = |i: libc::c_int| r[i as usize];
        let ip = get(libc::REG_RIP);
        let mut out = UnwindRegsNative::new(ip, get(libc::REG_RSP), get(libc::REG_RBP));
        for (reg, i) in [
            (Reg::RAX, libc::REG_RAX),
            (Reg::RBX, libc::REG_RBX),
            (Reg::RCX, libc::REG_RCX),
            (Reg::RDX, libc::REG_RDX),
            (Reg::RSI, libc::REG_RSI),
            (Reg::RDI, libc::REG_RDI),
            (Reg::R8, libc::REG_R8),
            (Reg::R9, libc::REG_R9),
            (Reg::R10, libc::REG_R10),
            (Reg::R11, libc::REG_R11),
            (Reg::R12, libc::REG_R12),
            (Reg::R13, libc::REG_R13),
            (Reg::R14, libc::REG_R14),
            (Reg::R15, libc::REG_R15),
        ] {
            out.set(reg, get(i));
        }
        (ip, out)
    }

    #[cfg(target_arch = "aarch64")]
    fn registers(c: &libc::ucontext_t, to: &mut [u64; 33]) -> u64 {
        to[..31].copy_from_slice(&c.uc_mcontext.regs);
        to[31] = c.uc_mcontext.sp;
        to[32] = c.uc_mcontext.pc;
        to[31]
    }

    #[cfg(target_arch = "aarch64")]
    fn for_unwinder(r: &[u64; 33]) -> (u64, UnwindRegsNative) {
        (r[32], UnwindRegsNative::new(r[30], r[31], r[29]))
    }

    extern "C" fn interrupted(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
        // SAFETY: a slot is never freed. This runs on the watched thread,
        // so what is above its stack pointer stays as it is meanwhile, up
        // to `top`. `data` is this handler's from `COPYING` to `DONE`.
        unsafe {
            let Some(slot) = SLOT.load(SeqCst).as_ref() else {
                return;
            };
            let own = slot.state.compare_exchange(ASKED, COPYING, SeqCst, SeqCst);
            if own.is_err() {
                return;
            }
            let data = &mut *slot.data.get();
            let sp = registers(&*context.cast(), &mut data.registers);
            data.len = (slot.top.saturating_sub(sp) as usize).min(data.stack.len());
            std::ptr::copy_nonoverlapping(sp as *const u8, data.stack.as_mut_ptr(), data.len);
            slot.state.store(DONE, SeqCst);
        }
    }

    impl Watched {
        /// Only one thread of a program can be watched.
        pub fn this_thread() -> Option<Watched> {
            // one that nothing else is likely to use
            let signal = libc::SIGRTMAX() - 5;
            // SAFETY: the structures are the ones the calls fill, and the
            // handler does only what a handler may.
            unsafe {
                let mut attr: libc::pthread_attr_t = std::mem::zeroed();
                let (mut low, mut size) = (std::ptr::null_mut(), 0);
                if libc::pthread_getattr_np(libc::pthread_self(), &mut attr) != 0 {
                    return None;
                }
                let got = libc::pthread_attr_getstack(&attr, &mut low, &mut size);
                libc::pthread_attr_destroy(&mut attr);
                if got != 0 {
                    return None;
                }
                let slot = Box::into_raw(Box::new(Slot {
                    state: AtomicU8::new(IDLE),
                    top: low as u64 + size as u64,
                    data: UnsafeCell::new(Data {
                        registers: [0; 33],
                        stack: Vec::new(),
                        len: 0,
                    }),
                }));
                let first = SLOT.compare_exchange(std::ptr::null_mut(), slot, SeqCst, SeqCst);
                if first.is_err() {
                    drop(Box::from_raw(slot));
                    return None;
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
                    interrupted;
                action.sa_sigaction = handler as usize;
                action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_ONSTACK;
                if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                    return None;
                }
                Some(Watched {
                    thread: libc::gettid(),
                    signal,
                    slot: &*slot,
                })
            }
        }

        /// None when the thread can't be interrupted: it waits for a disk
        /// or a driver.
        pub fn copy(&self, room: usize) -> Option<Copied> {
            let state = &self.slot.state;
            // SAFETY: while the state is `IDLE` or `DONE`, `data` is this
            // thread's: `Watched` is not shared.
            unsafe {
                (*self.slot.data.get()).stack.resize(room, 0);
                state.store(ASKED, SeqCst);
                libc::syscall(libc::SYS_tgkill, libc::getpid(), self.thread, self.signal);
            }
            let asked = Instant::now();
            while state.load(SeqCst) != DONE {
                if asked.elapsed() > Duration::from_millis(100)
                    && state.compare_exchange(ASKED, IDLE, SeqCst, SeqCst).is_ok()
                {
                    return None;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            state.store(IDLE, SeqCst);
            // SAFETY: as above.
            let data = unsafe { &mut *self.slot.data.get() };
            let mut stack = std::mem::take(&mut data.stack);
            stack.truncate(data.len);
            stack.shrink_to_fit();
            let (ip, regs) = for_unwinder(&data.registers);
            #[cfg(target_arch = "x86_64")]
            let sp = data.registers[libc::REG_RSP as usize];
            #[cfg(target_arch = "aarch64")]
            let sp = data.registers[31];
            Some(Copied {
                ip,
                regs,
                sp,
                stack,
            })
        }
    }
}

#[cfg(target_os = "macos")]
fn modules() -> Vec<(Range<u64>, PathBuf)> {
    mac::modules()
}

#[cfg(target_os = "macos")]
mod mac {
    //! The kernel holds the thread, as on Windows.

    use super::*;
    use std::ffi::{c_char, c_void, CStr};

    extern "C" {
        fn pthread_mach_thread_np(thread: libc::pthread_t) -> u32;
        fn thread_suspend(thread: u32) -> i32;
        fn thread_resume(thread: u32) -> i32;
        fn thread_get_state(thread: u32, flavor: i32, state: *mut u32, count: *mut u32) -> i32;
        fn _dyld_image_count() -> u32;
        fn _dyld_get_image_name(index: u32) -> *const c_char;
        fn _dyld_get_image_header(index: u32) -> *const c_void;
        fn getsegmentdata(
            header: *const c_void,
            name: *const c_char,
            size: *mut libc::c_ulong,
        ) -> *const u8;
    }

    // ARM_THREAD_STATE64: x0 to x28, fp, lr, sp, pc and the flags
    #[cfg(target_arch = "aarch64")]
    const STATE: (i32, usize) = (6, 34);
    // x86_THREAD_STATE64: rax rbx rcx rdx rdi rsi rbp rsp r8 to r15 rip ...
    #[cfg(target_arch = "x86_64")]
    const STATE: (i32, usize) = (4, 21);

    #[cfg(target_arch = "aarch64")]
    fn sp(s: &[u64; STATE.1]) -> u64 {
        s[31]
    }

    #[cfg(target_arch = "x86_64")]
    fn sp(s: &[u64; STATE.1]) -> u64 {
        s[7]
    }

    #[cfg(target_arch = "aarch64")]
    fn for_unwinder(s: &[u64; STATE.1]) -> (u64, UnwindRegsNative) {
        (s[32], UnwindRegsNative::new(s[30], s[31], s[29]))
    }

    #[cfg(target_arch = "x86_64")]
    fn for_unwinder(s: &[u64; STATE.1]) -> (u64, UnwindRegsNative) {
        use framehop::x86_64::Reg::*;
        let mut r = UnwindRegsNative::new(s[16], s[7], s[6]);
        let order = [
            RAX, RBX, RCX, RDX, RDI, RSI, RBP, RSP, R8, R9, R10, R11, R12, R13, R14, R15,
        ];
        for (reg, value) in order.into_iter().zip(s) {
            r.set(reg, *value);
        }
        (s[16], r)
    }

    pub struct Watched {
        thread: u32,
        /// The end of its stack.
        top: u64,
    }

    impl Watched {
        pub fn this_thread() -> Option<Watched> {
            // SAFETY: plain calls about the thread that runs this.
            unsafe {
                let own = libc::pthread_self();
                Some(Watched {
                    thread: pthread_mach_thread_np(own),
                    top: libc::pthread_get_stackaddr_np(own) as u64,
                })
            }
        }

        pub fn copy(&self, room: usize) -> Option<Copied> {
            let mut stack = vec![0u8; room];
            let mut state = [0u64; STATE.1];
            let mut count = (STATE.1 * 2) as u32;
            let mut len = 0;
            // SAFETY: the state has the size it is said to have. The thread
            // is held, so what is above its stack pointer stays, up to
            // `top`. Nothing is allocated meanwhile: it may hold the lock.
            let ok = unsafe {
                if thread_suspend(self.thread) != 0 {
                    return None;
                }
                let got =
                    thread_get_state(self.thread, STATE.0, state.as_mut_ptr().cast(), &mut count);
                if got == 0 {
                    let sp = sp(&state);
                    len = (self.top.saturating_sub(sp) as usize).min(room);
                    std::ptr::copy_nonoverlapping(sp as *const u8, stack.as_mut_ptr(), len);
                }
                thread_resume(self.thread);
                got == 0
            };
            stack.truncate(len);
            stack.shrink_to_fit();
            let (ip, regs) = for_unwinder(&state);
            ok.then_some(Copied {
                ip,
                regs,
                sp: sp(&state),
                stack,
            })
        }
    }

    pub fn modules() -> Vec<(Range<u64>, PathBuf)> {
        let mut out = Vec::new();
        // SAFETY: the names and headers are those of files in memory. One
        // that is unloaded meanwhile is null.
        unsafe {
            for i in 0.._dyld_image_count() {
                let (name, header) = (_dyld_get_image_name(i), _dyld_get_image_header(i));
                if name.is_null() || header.is_null() {
                    continue;
                }
                let mut size = 0;
                if getsegmentdata(header, c"__TEXT".as_ptr(), &mut size).is_null() {
                    continue;
                }
                let start = header as u64;
                let path = CStr::from_ptr(name).to_string_lossy().into_owned();
                out.push((start..start + size, path.into()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[inline(never)]
    fn a_function_that_hangs(until: &std::sync::Mutex<()>) -> u32 {
        let held = until.lock();
        std::hint::black_box(held.is_ok() as u32) + 1
    }

    #[inline(never)]
    fn a_function_that_computes(until: &std::sync::atomic::AtomicBool) -> u64 {
        let mut n = 0u64;
        while !until.load(std::sync::atomic::Ordering::Relaxed) {
            n = std::hint::black_box(n.wrapping_mul(3) + 1);
        }
        n
    }

    /// One test, because Linux watches one thread.
    #[test]
    fn says_where_another_thread_is() {
        let lock = std::sync::Mutex::new(());
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let held = lock.lock().unwrap();
            s.spawn(|| {
                tell.send(Watched::this_thread().unwrap()).unwrap();
                a_function_that_hangs(&lock);
                a_function_that_computes(&stop);
            });
            let watched = told.recv().unwrap();
            let look = |function: &str| {
                std::thread::sleep(Duration::from_millis(100));
                let copied = watched.copy(ROOM).unwrap();
                let mut walker = Walker::new();
                let calls = walker.calls(&copied);
                let places: Vec<Place> = walker.places(&calls).concat();
                let own = places.iter().find(|p| p.name.contains(function));
                let own = own.unwrap_or_else(|| panic!("no {function} in {places:#?}"));
                assert_eq!(own.file, "crates/nex-profile/src/stack.rs");
                assert!(own.line > 0);
                // as far as where the thread began
                let whole = places
                    .iter()
                    .any(|p| p.name.contains("spawn") || p.name.contains("BaseThreadInitThunk"));
                assert!(whole, "{places:#?}");
            };
            look("a_function_that_hangs");
            drop(held);
            look("a_function_that_computes");
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    }
}
