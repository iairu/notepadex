//! Windows: programs are looked at from a thread of ours. Each of their
//! threads that computes is held for a moment, in which its registers and
//! the end of its stack are copied; who called whom is worked out after it
//! goes on. That needs no administrator, unlike the system's own traces.

use super::symbols::{self, At, Kind};
use crate::profile::{Clock, Raw};
use framehop::{CacheNative, ExplicitModuleSectionInfo, Module, UnwinderNative};
use object::{Object as _, ObjectSection as _};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadContext, ReadProcessMemory, CONTEXT,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
    Thread32First, Thread32Next, MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE,
    TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::Memory::{VirtualQueryEx, MEMORY_BASIC_INFORMATION};
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, GetExitCodeProcess, GetThreadTimes, IsWow64Process, OpenProcess, OpenThread,
    ResumeThread, SuspendThread, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, THREAD_GET_CONTEXT,
    THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

/// The time between two looks.
const EVERY: Duration = Duration::from_millis(2);
/// How often new processes and threads are looked for.
const LOOK: Duration = Duration::from_millis(50);
/// The most of a stack that is copied.
const STACK: usize = 128 << 10;
/// The most calls in a stack.
const DEEP: usize = 512;
/// The most stacks of a process that wait for its files: beyond, their time
/// counts for the last one.
const WAITING: usize = 1000;
/// A thread that computed for fewer seconds than this is looked at later.
const LEAST: f64 = 0.0002;

/// A handle that is closed with it.
struct Owned(HANDLE);

impl Owned {
    fn new(h: HANDLE) -> Option<Owned> {
        (!h.is_null() && h != INVALID_HANDLE_VALUE).then_some(Owned(h))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is this one's own and closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

/// The threads' registers, in a place the system can write to.
#[repr(align(16))]
struct Registers(CONTEXT);

#[cfg(target_arch = "x86_64")]
const FLAGS: u32 = 0x0010_0003; // CONTEXT_AMD64: control and integer
#[cfg(target_arch = "aarch64")]
const FLAGS: u32 = 0x0040_0003; // CONTEXT_ARM64: control and integer

struct Thread {
    handle: Owned,
    /// What it had used when it was looked at last.
    cycles: u64,
}

struct Process {
    handle: Owned,
    threads: HashMap<u32, Thread>,
    /// Where its files are in memory: start, end and which.
    modules: Vec<(u64, u64, usize)>,
    /// Those of `modules` that `unwinder` does not know yet.
    unread: Vec<(u64, u64, usize)>,
    /// What was copied before all of them were read.
    samples: Vec<Sample>,
    unwinder: UnwinderNative<Arc<[u8]>>,
    cache: CacheNative,
    /// When its files were looked for last.
    looked: Option<Instant>,
}

/// A thread as it was copied, and the seconds it had computed.
struct Sample {
    registers: Box<Registers>,
    stack: Vec<u8>,
    seconds: f64,
}

/// The files of programs, read once. Another thread reads them: that can
/// take longer than a short program runs.
struct Files {
    paths: Vec<PathBuf>,
    /// The first of `paths`, as far as they are read.
    sections: Vec<Sections>,
    ask: Sender<PathBuf>,
    answers: Receiver<Sections>,
}

/// The seconds and the number of samples of each stack.
type Stacks = HashMap<Vec<Option<At>>, (f64, u64)>;

/// A part of a program: its name, where it is and its bytes.
type Section = (String, u64, Arc<[u8]>);

/// Where a program wants to be in memory, and the parts that say how its
/// functions leave the stack.
#[derive(Default, Clone)]
struct Sections {
    base: u64,
    parts: Vec<Section>,
}

impl Files {
    fn new() -> Files {
        let (ask, asked) = channel::<PathBuf>();
        let (answer, answers) = channel();
        std::thread::spawn(move || {
            for path in asked {
                if answer
                    .send(Sections::read(&path).unwrap_or_default())
                    .is_err()
                {
                    return;
                }
            }
        });
        Files {
            paths: Vec::new(),
            sections: Vec::new(),
            ask,
            answers,
        }
    }

    fn get(&mut self, path: PathBuf) -> usize {
        if let Some(i) = self.paths.iter().position(|p| *p == path) {
            return i;
        }
        let _ = self.ask.send(path.clone());
        self.paths.push(path);
        self.paths.len() - 1
    }

    /// Takes what was read since, or waits for all of it.
    fn take(&mut self, all: bool) {
        self.sections.extend(self.answers.try_iter());
        while all && self.sections.len() < self.paths.len() {
            self.sections.push(self.answers.recv().unwrap_or_default());
        }
    }
}

impl Sections {
    fn read(path: &Path) -> Option<Sections> {
        let data = object::ReadCache::new(std::fs::File::open(path).ok()?);
        let file = object::File::parse(&data).ok()?;
        let wanted = [
            ".text",
            ".pdata",
            ".rdata",
            ".xdata",
            ".eh_frame",
            ".eh_frame_hdr",
        ];
        let parts = file.sections().filter_map(|s| {
            let name = s.name().ok()?;
            let bytes = wanted.contains(&name).then(|| s.data().ok())??;
            Some((name.to_string(), s.address(), bytes.into()))
        });
        Some(Sections {
            base: file.relative_address_base(),
            parts: parts.collect(),
        })
    }
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

fn size_of<T>() -> u32 {
    std::mem::size_of::<T>() as u32
}

/// Every process: its number, its parent's and its program.
fn processes() -> Vec<(u32, u32, String)> {
    let mut out = Vec::new();
    // SAFETY: the structure is of the size it says, and the handle is
    // closed when it is dropped.
    unsafe {
        let Some(all) = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)) else {
            return out;
        };
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>();
        let mut more = Process32FirstW(all.0, &mut e);
        while more != 0 {
            out.push((e.th32ProcessID, e.th32ParentProcessID, text(&e.szExeFile)));
            more = Process32NextW(all.0, &mut e);
        }
    }
    out
}

/// The threads of the processes in `of`: thread and process.
fn threads(of: &HashMap<u32, Process>) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    // SAFETY: as in [`processes`].
    unsafe {
        let Some(all) = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) else {
            return out;
        };
        let mut e: THREADENTRY32 = std::mem::zeroed();
        e.dwSize = size_of::<THREADENTRY32>();
        let mut more = Thread32First(all.0, &mut e);
        while more != 0 {
            if of.contains_key(&e.th32OwnerProcessID) {
                out.push((e.th32ThreadID, e.th32OwnerProcessID));
            }
            more = Thread32Next(all.0, &mut e);
        }
    }
    out
}

/// The files in a process's memory: start, size and path.
fn modules(pid: u32) -> Vec<(u64, u64, PathBuf)> {
    let mut out = Vec::new();
    // SAFETY: as in [`processes`].
    unsafe {
        let Some(all) = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid)) else {
            return out;
        };
        let mut e: MODULEENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<MODULEENTRY32W>();
        let mut more = Module32FirstW(all.0, &mut e);
        while more != 0 {
            let start = e.modBaseAddr as u64;
            out.push((
                start,
                u64::from(e.modBaseSize),
                PathBuf::from(text(&e.szExePath)),
            ));
            more = Module32NextW(all.0, &mut e);
        }
    }
    out
}

impl Process {
    fn open(pid: u32) -> Option<Process> {
        // SAFETY: plain calls; the handle is closed when it is dropped.
        let handle = unsafe {
            let rights = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;
            let handle = Owned::new(OpenProcess(rights, 0, pid))?;
            // a program of 32 bits has other registers
            let mut other = 0;
            if IsWow64Process(handle.0, &mut other) == 0 || other != 0 {
                return None;
            }
            handle
        };
        Some(Process {
            handle,
            threads: HashMap::new(),
            modules: Vec::new(),
            unread: Vec::new(),
            samples: Vec::new(),
            unwinder: UnwinderNative::new(),
            cache: CacheNative::new(),
            looked: None,
        })
    }

    fn ended(&self) -> bool {
        const STILL_ACTIVE: u32 = 259;
        let mut code = 0;
        // SAFETY: the handle is open, and the result has room.
        unsafe { GetExitCodeProcess(self.handle.0, &mut code) == 0 || code != STILL_ACTIVE }
    }

    fn look_at_modules(&mut self, pid: u32, files: &mut Files) {
        self.looked = Some(Instant::now());
        for (start, size, path) in modules(pid) {
            if self.modules.iter().any(|m| m.0 == start) {
                continue;
            }
            let i = files.get(path);
            self.modules.push((start, start + size, i));
            self.unread.push((start, start + size, i));
        }
    }

    /// Finds the calls of what was copied, once the files are read.
    fn unwind(&mut self, files: &Files, stacks: &mut Stacks) {
        if self.samples.is_empty() {
            return;
        }
        let read = |m: &mut (u64, u64, usize)| m.2 < files.sections.len();
        for (start, end, i) in self.unread.extract_if(.., read) {
            let s = &files.sections[i];
            let mut info = ExplicitModuleSectionInfo {
                base_svma: s.base,
                ..Default::default()
            };
            for (name, at, bytes) in &s.parts {
                let range = Some(*at..*at + bytes.len() as u64);
                let bytes = Some(bytes.clone());
                match name.as_str() {
                    ".text" => (info.text_svma, info.text) = (range, bytes),
                    ".pdata" => info.pdata = bytes,
                    ".rdata" => (info.rdata_svma, info.rdata) = (range, bytes),
                    ".xdata" => (info.xdata_svma, info.xdata) = (range, bytes),
                    ".eh_frame" => (info.eh_frame_svma, info.eh_frame) = (range, bytes),
                    ".eh_frame_hdr" => (info.eh_frame_hdr_svma, info.eh_frame_hdr) = (range, bytes),
                    _ => {}
                }
            }
            let name = files.paths[i].display().to_string();
            self.unwinder
                .add_module(Module::new(name, start..end, start, info));
        }
        if !self.unread.is_empty() {
            return;
        }
        for s in std::mem::take(&mut self.samples) {
            let calls = calls(self, &s.registers.0, &s.stack);
            let calls = calls.into_iter().map(|a| self.module(a)).collect();
            let e = stacks.entry(calls).or_default();
            e.0 += s.seconds;
            e.1 += 1;
        }
    }

    fn module(&self, address: u64) -> Option<At> {
        let m = self
            .modules
            .iter()
            .find(|m| (m.0..m.1).contains(&address))?;
        Some((m.2, address - m.0))
    }
}

/// The processor time a thread used: in cycles, or where the system does
/// not count them (Wine) in ten millionths of a second.
fn cycles(thread: HANDLE) -> u64 {
    let mut cycles = 0u64;
    let mut times: [FILETIME; 4] = Default::default();
    let [made, ended, system, user] = &mut times;
    // SAFETY: the handle is open, and the results have room.
    unsafe {
        if QueryThreadCycleTime(thread, &mut cycles) != 0 && cycles != 0 {
            return cycles;
        }
        GetThreadTimes(thread, made, ended, system, user);
    }
    let number = |t: &FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    number(system) + number(user)
}

/// The cycles that a thread uses in a second: those of this one, kept busy
/// for a moment.
fn cycles_in_a_second() -> f64 {
    // SAFETY: plain calls; the handle stands for this thread, and the
    // result has room.
    let own = unsafe {
        let (own, mut cycles) = (GetCurrentThread(), 0);
        if QueryThreadCycleTime(own, &mut cycles) == 0 || cycles == 0 {
            return 1e7;
        }
        own
    };
    let (start, before) = (Instant::now(), cycles(own));
    while start.elapsed() < Duration::from_millis(30) {
        std::hint::spin_loop();
    }
    let used = cycles(own).saturating_sub(before);
    (used as f64 / start.elapsed().as_secs_f64()).max(1.0)
}

/// The seconds a thread computed since it was looked at last, when a busy
/// one uses `rate` cycles in a second. None while that is next to nothing.
fn computed(t: &mut Thread, rate: f64) -> Option<f64> {
    let cycles = cycles(t.handle.0);
    let seconds = cycles.saturating_sub(t.cycles) as f64 / rate;
    if seconds < LEAST {
        return None;
    }
    t.cycles = cycles;
    Some(seconds)
}

/// Holds a thread and copies its registers and stack into `stack`.
fn copy(process: HANDLE, thread: HANDLE, stack: &mut Vec<u8>) -> Option<Box<Registers>> {
    // SAFETY: the structures are of the sizes the calls are told, and
    // `stack` has the room it is read into. The thread goes on whatever
    // happens in between; nothing is allocated while it is held, as it may
    // be one that holds a lock of the system.
    unsafe {
        let mut registers: Box<Registers> = Box::new(std::mem::zeroed());
        registers.0.ContextFlags = FLAGS;
        let mut region: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        stack.resize(STACK, 0);
        let mut read = 0;
        if SuspendThread(thread) == u32::MAX {
            return None;
        }
        let mut ok = GetThreadContext(thread, &mut registers.0) != 0;
        if ok {
            let sp = stack_pointer(&registers.0);
            let at = sp as *const c_void;
            let size = std::mem::size_of_val(&region);
            // up to the end of the stack
            if VirtualQueryEx(process, at, &mut region, size) != 0 {
                let end = region.BaseAddress as u64 + region.RegionSize as u64;
                let n = (end.saturating_sub(sp) as usize).min(STACK);
                let to = stack.as_mut_ptr().cast();
                ok = ReadProcessMemory(process, at, to, n, &mut read) != 0;
            } else {
                ok = false;
            }
        }
        ResumeThread(thread);
        stack.truncate(read);
        ok.then_some(registers)
    }
}

#[cfg(target_arch = "x86_64")]
fn stack_pointer(c: &CONTEXT) -> u64 {
    c.Rsp
}

#[cfg(target_arch = "aarch64")]
fn stack_pointer(c: &CONTEXT) -> u64 {
    c.Sp
}

#[cfg(target_arch = "x86_64")]
fn registers(c: &CONTEXT) -> (u64, framehop::UnwindRegsNative) {
    use framehop::x86_64::Reg;
    let mut r = framehop::UnwindRegsNative::new(c.Rip, c.Rsp, c.Rbp);
    for (reg, value) in [
        (Reg::RAX, c.Rax),
        (Reg::RCX, c.Rcx),
        (Reg::RDX, c.Rdx),
        (Reg::RBX, c.Rbx),
        (Reg::RSI, c.Rsi),
        (Reg::RDI, c.Rdi),
        (Reg::R8, c.R8),
        (Reg::R9, c.R9),
        (Reg::R10, c.R10),
        (Reg::R11, c.R11),
        (Reg::R12, c.R12),
        (Reg::R13, c.R13),
        (Reg::R14, c.R14),
        (Reg::R15, c.R15),
    ] {
        r.set(reg, value);
    }
    (c.Rip, r)
}

#[cfg(target_arch = "aarch64")]
fn registers(c: &CONTEXT) -> (u64, framehop::UnwindRegsNative) {
    // SAFETY: both ways to read the registers are plain numbers.
    let (lr, fp) = unsafe { (c.Anonymous.Anonymous.Lr, c.Anonymous.Anonymous.Fp) };
    (c.Pc, framehop::UnwindRegsNative::new(lr, c.Sp, fp))
}

/// The calls of a thread that was copied, the outermost first.
fn calls(p: &mut Process, c: &CONTEXT, stack: &[u8]) -> Vec<u64> {
    let (ip, regs) = registers(c);
    let sp = stack_pointer(c);
    let mut read = |a: u64| -> Result<u64, ()> {
        let i = a.checked_sub(sp).ok_or(())? as usize;
        let bytes = stack.get(i..i.checked_add(8).ok_or(())?).ok_or(())?;
        Ok(u64::from_le_bytes(bytes.try_into().map_err(|_| ())?))
    };
    let mut out = Vec::new();
    let mut frames = p.unwinder.iter_frames(ip, regs, &mut p.cache, &mut read);
    while let Ok(Some(f)) = frames.next() {
        // (of a caller, the address of its call)
        out.push(f.address_for_lookup());
        if out.len() == DEEP {
            break;
        }
    }
    out.reverse();
    out
}

/// Looks at process `root` and all it starts, until `stop`.
pub fn watch(root: u32, stop: &AtomicBool) -> Result<Raw, String> {
    let rate = cycles_in_a_second();
    let mut files = Files::new();
    let mut family: HashSet<u32> = HashSet::from([root]);
    let mut watched: HashMap<u32, Process> = HashMap::new();
    let mut refused: HashSet<u32> = HashSet::new();
    let mut stacks = Stacks::new();
    // the processes that ended before their files were read
    let mut ended: Vec<Process> = Vec::new();
    let mut stack = Vec::new();
    let mut looked: Option<Instant> = None;
    let mut only_32 = false;
    while !stop.load(Ordering::Relaxed) {
        if looked.is_none_or(|t| t.elapsed() > LOOK) {
            looked = Some(Instant::now());
            let all = processes();
            let over = watched.extract_if(|_, p| p.ended()).map(|(_, p)| p);
            ended.extend(over.filter(|p| !p.samples.is_empty()));
            // a parent is not always before its child in the list
            loop {
                let before = family.len();
                family.extend(
                    all.iter()
                        .filter(|p| family.contains(&p.1))
                        .map(|p| p.0)
                        .collect::<Vec<_>>(),
                );
                if family.len() == before {
                    break;
                }
            }
            for (pid, _, name) in &all {
                if !family.contains(pid)
                    || super::is_tool(name)
                    || watched.contains_key(pid)
                    || refused.contains(pid)
                {
                    continue;
                }
                match Process::open(*pid) {
                    Some(p) => {
                        watched.insert(*pid, p);
                    }
                    None => {
                        only_32 = true;
                        refused.insert(*pid);
                    }
                }
            }
            if !watched.is_empty() {
                let mut alive = HashSet::new();
                for (tid, pid) in threads(&watched) {
                    alive.insert(tid);
                    let Some(p) = watched.get_mut(&pid) else {
                        continue;
                    };
                    if p.threads.contains_key(&tid) {
                        continue;
                    }
                    let rights =
                        THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION;
                    // SAFETY: a plain call; the handle is closed when it
                    // is dropped.
                    if let Some(handle) = Owned::new(unsafe { OpenThread(rights, 0, tid) }) {
                        let cycles = cycles(handle.0);
                        p.threads.insert(tid, Thread { handle, cycles });
                    }
                }
                for p in watched.values_mut() {
                    p.threads.retain(|t, _| alive.contains(t));
                }
            }
        }
        std::thread::sleep(if watched.is_empty() {
            Duration::from_millis(10)
        } else {
            EVERY
        });
        files.take(false);
        for (pid, p) in &mut watched {
            let mut busy: Vec<(u32, f64)> = Vec::new();
            for (tid, t) in &mut p.threads {
                busy.extend(computed(t, rate).map(|seconds| (*tid, seconds)));
            }
            for (tid, seconds) in busy {
                let Some(registers) = copy(p.handle.0, p.threads[&tid].handle.0, &mut stack) else {
                    continue;
                };
                // a library may have been loaded since
                let ip = super::windows::registers(&registers.0).0;
                let again = p
                    .looked
                    .is_none_or(|t| t.elapsed() > Duration::from_millis(200));
                if again && p.module(ip).is_none() || p.looked.is_none() {
                    p.look_at_modules(*pid, &mut files);
                }
                let full = p.samples.len() >= WAITING;
                match p.samples.last_mut() {
                    Some(last) if full => last.seconds += seconds,
                    _ => p.samples.push(Sample {
                        registers,
                        stack: stack.clone(),
                        seconds,
                    }),
                }
            }
            p.unwind(&files, &mut stacks);
        }
    }
    ended.extend(watched.into_values());
    ended.retain(|p| !p.samples.is_empty());
    files.take(!ended.is_empty());
    for p in &mut ended {
        p.unwind(&files, &mut stacks);
    }
    if stacks.is_empty() && only_32 {
        return Err("Only programs of 64 bits that run as you can be recorded.".into());
    }
    let mut raw = Raw::new(Clock::Cpu);
    let stacks: Vec<(Vec<Option<At>>, f64, u64)> =
        stacks.into_iter().map(|(s, (w, n))| (s, w, n)).collect();
    symbols::resolve(
        &mut raw,
        &files.paths,
        Kind::Memory,
        &stacks,
        &HashMap::new(),
    );
    Ok(raw)
}
