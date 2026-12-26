//! Linux and macOS: a process that dies of a fault says so itself, as nobody
//! but its parent could learn how it ended.
//!
//! The handler may only do what is safe in the middle of anything. It writes
//! to the pipe: the signal, where it happened, the list of loaded files and
//! the top of the stack. The other process then looks which
//! files the addresses on the stack are in. What else is on it, text
//! included, is not kept.

use super::{name_of, once, Fault, Told};
use std::ffi::{c_int, c_void};
use std::os::fd::AsRawFd as _;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::sync::OnceLock;

const SIGNALS: [(c_int, &str); 7] = [
    (libc::SIGSEGV, "SIGSEGV"),
    (libc::SIGBUS, "SIGBUS"),
    (libc::SIGILL, "SIGILL"),
    (libc::SIGFPE, "SIGFPE"),
    (libc::SIGABRT, "SIGABRT"),
    (libc::SIGTRAP, "SIGTRAP"),
    (libc::SIGSYS, "SIGSYS"),
];
/// The part of the stack that is looked at.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const STACK: usize = 32 << 10;
/// Files in a report.
const FILES: usize = 8;

static PIPE: AtomicI32 = AtomicI32::new(-1);
static SAID: AtomicBool = AtomicBool::new(false);
/// What dealt with each signal before.
static BEFORE: OnceLock<[libc::sigaction; SIGNALS.len()]> = OnceLock::new();

/// Early: whoever deals with signals after this passes on what is not theirs
/// (WebAssembly does).
pub fn install() {
    #[cfg(target_os = "macos")]
    images::watch();
    // SAFETY: handlers with the signature that SA_SIGINFO asks for. An
    // all-zero sigaction is a valid one.
    unsafe {
        let mut before: [libc::sigaction; SIGNALS.len()] = std::mem::zeroed();
        for ((signal, _), before) in SIGNALS.iter().zip(&mut before) {
            libc::sigaction(*signal, std::ptr::null(), before);
        }
        if BEFORE.set(before).is_err() {
            return;
        }
        for (signal, _) in SIGNALS {
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = died as *const () as usize;
            new.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&raw mut new.sa_mask);
            libc::sigaction(signal, &raw const new, std::ptr::null_mut());
        }
    }
}

/// Where it is said. The pipe stays open as long as the process lives.
pub fn tell(pipe: &std::process::ChildStdin) {
    PIPE.store(pipe.as_raw_fd(), SeqCst);
}

/// Writes all of it; false when that is not possible.
unsafe fn write(fd: c_int, mut at: *const u8, mut len: usize) -> bool {
    while len > 0 {
        let n = libc::write(fd, at.cast(), len);
        if n <= 0 {
            return false;
        }
        at = at.add(n as usize);
        len -= n as usize;
    }
    true
}

/// `n` in hexadecimal digits, and `end`.
unsafe fn write_hex(fd: c_int, n: usize, end: u8) {
    let mut text = [0u8; 17];
    for (i, digit) in text[..16].iter_mut().enumerate() {
        *digit = b"0123456789abcdef"[(n >> (60 - 4 * i)) & 15];
    }
    text[16] = end;
    write(fd, text.as_ptr(), text.len());
}

/// `ucontext_t` of macOS, which the libc crate does not have.
#[cfg(target_os = "macos")]
#[repr(C)]
struct Context {
    on_stack: c_int,
    mask: libc::sigset_t,
    stack: libc::stack_t,
    link: *mut c_void,
    machine_size: usize,
    /// `mcontext64_t`
    machine: *const u64,
}

/// Where the thread was: the instruction and the stack.
#[allow(unused_variables)]
unsafe fn place(context: *mut c_void) -> (usize, usize) {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(c) = context.cast::<libc::ucontext_t>().as_ref() {
        let r = &c.uc_mcontext.gregs;
        return (
            r[libc::REG_RIP as usize] as usize,
            r[libc::REG_RSP as usize] as usize,
        );
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    if let Some(c) = context.cast::<libc::ucontext_t>().as_ref() {
        return (c.uc_mcontext.pc as usize, c.uc_mcontext.sp as usize);
    }
    #[cfg(target_os = "macos")]
    if let Some(c) = context.cast::<Context>().as_ref() {
        // Behind 16 bytes about the fault come the registers. arm64: x0 to
        // x28, fp, lr, sp, pc. x86_64: 7 others, rsp, r8 to r15, rip.
        const PC_SP: (usize, usize) = if cfg!(target_arch = "aarch64") {
            (32, 31)
        } else {
            (16, 7)
        };
        if !c.machine.is_null() {
            let registers = c.machine.add(2);
            return (
                registers.add(PC_SP.0).read() as usize,
                registers.add(PC_SP.1).read() as usize,
            );
        }
    }
    (0, 0)
}

unsafe extern "C" fn died(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    let fd = PIPE.load(SeqCst);
    if fd >= 0 && !SAID.swap(true, SeqCst) {
        let (pc, sp) = place(context);
        write(fd, b"fault ".as_ptr(), 6);
        write_hex(fd, signal as usize, b' ');
        write_hex(fd, pc, b' ');
        write_hex(fd, sp, b'\n');
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        write_more(fd, sp);
    }
    // whoever dealt with it before does so now: the fault happens again as
    // soon as this returns, and most often ends the process
    if let Some(before) = BEFORE.get() {
        for ((s, _), before) in SIGNALS.iter().zip(before) {
            libc::sigaction(*s, before, std::ptr::null_mut());
        }
    }
    // Unless a program sent it, as `abort` does. Then nothing happens again,
    // and what dealt with it before may wait for that.
    if info.as_ref().is_none_or(|i| i.si_code <= 0) {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// The loaded files, a NUL, and the stack from `sp` on.
#[cfg(any(target_os = "linux", target_os = "macos"))]
unsafe fn write_more(fd: c_int, sp: usize) {
    write_files(fd);
    write(fd, [0u8].as_ptr(), 1);
    // where there is no memory, writing fails and nothing else happens
    let from = sp & !7;
    for at in (from..from.saturating_add(STACK)).step_by(512) {
        if from == 0 || !write(fd, at as *const u8, 512) {
            break;
        }
    }
}

#[cfg(target_os = "linux")]
unsafe fn write_files(fd: c_int) {
    // (not on the stack, which may be a small one)
    static mut BUFFER: [u8; 4096] = [0; 4096];
    let buffer = (&raw mut BUFFER).cast::<u8>();
    let maps = libc::open(c"/proc/self/maps".as_ptr(), libc::O_RDONLY);
    if maps >= 0 {
        loop {
            let n = libc::read(maps, buffer.cast(), 4096);
            if n <= 0 || !write(fd, buffer, n as usize) {
                break;
            }
        }
        libc::close(maps);
    }
}

/// As the lines of Linux.
#[cfg(target_os = "macos")]
unsafe fn write_files(fd: c_int) {
    images::each(|from, to, name| {
        write_hex(fd, from, b'-');
        write_hex(fd, to, b' ');
        write(fd, b"r-xp ".as_ptr(), 5);
        write(fd, name.cast(), libc::strlen(name));
        write(fd, b"\n".as_ptr(), 1);
    });
}

/// macOS: the loaded files. dyld tells them, but asking it takes a lock that
/// the thread that died may hold. So they are noted while they are loaded.
#[cfg(target_os = "macos")]
// (libc wants its Mach types to come from another crate)
#[allow(deprecated)]
mod images {
    use std::ffi::c_char;
    use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::SeqCst};

    struct Image {
        /// 0: none, or it was unloaded.
        from: AtomicUsize,
        to: AtomicUsize,
        name: AtomicPtr<c_char>,
    }

    /// A program with windows has about 900.
    static IMAGES: [Image; 4096] = [const {
        Image {
            from: AtomicUsize::new(0),
            to: AtomicUsize::new(0),
            name: AtomicPtr::new(std::ptr::null_mut()),
        }
    }; 4096];
    static USED: AtomicUsize = AtomicUsize::new(0);

    type Told = unsafe extern "C" fn(*const libc::mach_header, isize);

    extern "C" {
        fn _dyld_register_func_for_add_image(told: Told);
        fn _dyld_register_func_for_remove_image(told: Told);
    }

    pub fn watch() {
        // SAFETY: functions of the type that dyld asks for, which stay. The
        // first is called for what is loaded already, too.
        unsafe {
            _dyld_register_func_for_add_image(added);
            _dyld_register_func_for_remove_image(removed);
        }
    }

    unsafe extern "C" fn added(header: *const libc::mach_header, _slide: isize) {
        let mut found: libc::Dl_info = std::mem::zeroed();
        let size = code_size(header.cast());
        if size == 0 || libc::dladdr(header.cast(), &raw mut found) == 0 {
            return;
        }
        if found.dli_fname.is_null() {
            return;
        }
        let Some(image) = IMAGES.get(USED.fetch_add(1, SeqCst)) else {
            return;
        };
        image.to.store(header as usize + size, SeqCst);
        image.name.store(found.dli_fname.cast_mut(), SeqCst);
        image.from.store(header as usize, SeqCst);
    }

    unsafe extern "C" fn removed(header: *const libc::mach_header, _slide: isize) {
        for image in &IMAGES {
            if image.from.load(SeqCst) == header as usize {
                image.from.store(0, SeqCst);
            }
        }
    }

    /// The size of `__TEXT`, which begins with the header.
    unsafe fn code_size(header: *const libc::mach_header_64) -> usize {
        let mut at = header.add(1).cast::<u8>();
        for _ in 0..(*header).ncmds {
            let command = at.cast::<libc::load_command>();
            if (*command).cmd == libc::LC_SEGMENT_64 {
                let segment = at.cast::<libc::segment_command_64>();
                let name = (*segment).segname.map(|c| c as u8);
                if name.starts_with(b"__TEXT\0") {
                    return (*segment).vmsize as usize;
                }
            }
            at = at.add((*command).cmdsize as usize);
        }
        0
    }

    /// Only what is safe in the middle of anything.
    pub unsafe fn each(mut tell: impl FnMut(usize, usize, *const c_char)) {
        for image in &IMAGES[..USED.load(SeqCst).min(IMAGES.len())] {
            let from = image.from.load(SeqCst);
            if from != 0 {
                tell(from, image.to.load(SeqCst), image.name.load(SeqCst));
            }
        }
    }
}

/// The process that is waited for. Its last words say how it ended.
pub struct Process;

impl Process {
    pub fn open(_pid: u32) -> Process {
        Process
    }

    pub fn fault(&self, told: &Told) -> Option<Fault> {
        read(&told.fault)
    }
}

fn read(said: &[u8]) -> Option<Fault> {
    let end = said.iter().position(|b| *b == b'\n')?;
    let head = std::str::from_utf8(&said[..end]).ok()?;
    let mut numbers = (head.strip_prefix("fault ")?.split(' '))
        .map(|n| usize::from_str_radix(n, 16).unwrap_or_default());
    let signal = numbers.next()? as c_int;
    let pc = numbers.next()?;
    let name = SIGNALS.iter().find(|(s, _)| *s == signal);
    let rest = &said[end + 1..];
    let cut = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
    let maps = maps(&String::from_utf8_lossy(&rest[..cut]));
    let stack = rest.get(cut + 1..).unwrap_or_default();
    let (words, _) = stack.as_chunks::<{ size_of::<usize>() }>();
    let words = words.iter().map(|w| usize::from_ne_bytes(*w));
    let file = |at: usize| {
        maps.iter()
            .find(|(from, to, _)| (*from..*to).contains(&at))
            .map(|(_, _, file)| file.clone())
    };
    Some(Fault {
        error: format!("signal {signal} ({})", name.map_or("?", |(_, n)| n)),
        code: 0,
        files: once(std::iter::once(pc).chain(words).filter_map(file), FILES),
    })
}

/// The code of `/proc/<pid>/maps`: from, to and the name of the file.
fn maps(text: &str) -> Vec<(usize, usize, String)> {
    text.lines()
        .filter_map(|l| {
            let mut fields = l.split_ascii_whitespace();
            let (from, to) = fields.next()?.split_once('-')?;
            let code = fields.next()?.contains('x');
            // offset, device, inode; the path may have spaces, and ends with
            // " (deleted)" after an update
            let path = l.find(['/', '[']).map(|at| &l[at..]).filter(|_| code)?;
            Some((
                usize::from_str_radix(from, 16).ok()?,
                usize::from_str_radix(to, 16).ok()?,
                name_of(path.strip_suffix(" (deleted)").unwrap_or(path)),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What macOS says about this very program.
    #[cfg(target_os = "macos")]
    #[test]
    fn knows_the_loaded_files() {
        images::watch();
        let mut text = String::new();
        // SAFETY: the names of loaded files
        unsafe {
            images::each(|from, to, name| {
                let name = std::ffi::CStr::from_ptr(name).to_string_lossy();
                text += &format!("{from:016x}-{to:016x} r-xp {name}\n");
            })
        };
        let maps = maps(&text);
        let file = |at: usize| {
            let found = maps.iter().find(|(from, to, _)| (*from..*to).contains(&at));
            found.map(|(_, _, file)| file.as_str())
        };
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_str();
        assert_eq!(file(knows_the_loaded_files as *const () as usize), own);
        let abort = file(libc::abort as *const () as usize);
        assert_eq!(abort, Some("libsystem_c.dylib"));
    }

    #[test]
    fn finds_the_files_on_the_stack() {
        let mut said = b"fault b 7f0000000010 10\n\
            400000-500000 r-xp 00000000 08:01 1    /opt/my apps/notepadex (deleted)\n\
            500000-600000 rw-p 00000000 08:01 1    /opt/data\n\
            600000-700000 r-xp 00000000 08:01 1    /usr/lib/libgallium-25.so\n\
            7f0000000000-7f0000001000 r-xp 00000000 08:01 1    /usr/lib/libc.so.6\n\0"
            .to_vec();
        for word in [1usize, 0x500010, 0x600010, 0x7f0000000020, 0x400010] {
            said.extend(word.to_ne_bytes());
        }
        said.extend(b"cut");
        let fault = read(&said).unwrap();
        assert_eq!(fault.error, "signal 11 (SIGSEGV)");
        assert_eq!(fault.files, ["libc.so.6", "libgallium-25.so", "notepadex"]);
        // died before it could say more
        assert!(read(b"fault 6 0 0\n").unwrap().files.is_empty());
        assert!(read(b"").is_none());
    }
}
