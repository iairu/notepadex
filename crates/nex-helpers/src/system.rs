//! What the system says about processes and memory.

use std::time::Duration;

/// A running process.
pub struct Entry {
    pub pid: u32,
    pub parent: u32,
    /// Its process group; Windows has none.
    pub group: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
pub struct Process {
    /// When it started, in a unit of the system's own: with its number this
    /// names a process for good.
    pub started: u64,
    /// What it has to itself, also what was moved to the disk, in bytes.
    pub memory: u64,
    /// The time it has run on all processors.
    pub cpu: Duration,
}

#[derive(Debug, Clone, Copy)]
pub struct Memory {
    pub total: u64,
    pub free: u64,
}

pub use imp::{kill, list, look, memory};

#[cfg(unix)]
fn end(pid: u32) {
    if let Ok(pid) = libc::pid_t::try_from(pid) {
        // SAFETY: a plain system call.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod imp {
    use super::*;

    /// The fields of `/proc/<pid>/stat` from the third on. (The second is
    /// the program's name, which may have spaces and parentheses.)
    fn stat(pid: u32) -> Option<Vec<u64>> {
        let text = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        let text = String::from_utf8_lossy(&text);
        let (_, rest) = text.rsplit_once(')')?;
        Some(
            rest.split_whitespace()
                .map(|f| f.parse().unwrap_or(0))
                .collect(),
        )
    }

    pub fn list() -> Vec<Entry> {
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.flatten()
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .filter_map(|pid| {
                let s = stat(pid)?;
                Some(Entry {
                    pid,
                    parent: *s.get(1)? as u32,
                    group: Some(*s.get(2)? as u32),
                })
            })
            .collect()
    }

    pub fn look(pid: u32) -> Option<Process> {
        let s = stat(pid)?;
        // SAFETY: a plain system call.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
        // (a process that ended and was not waited for has no memory)
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        Some(Process {
            started: *s.get(19)?,
            memory: kib(&status, "RssAnon:") + kib(&status, "VmSwap:"),
            cpu: Duration::from_millis((s.get(11)? + s.get(12)?) * 1000 / ticks),
        })
    }

    /// The line `name` of a file of /proc, in bytes.
    fn kib(text: &str, name: &str) -> u64 {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    }

    pub fn memory() -> Option<Memory> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let total = kib(&text, "MemTotal:");
        (total > 0).then(|| Memory {
            total,
            free: kib(&text, "MemAvailable:"),
        })
    }

    pub fn kill(pid: u32, started: u64) {
        if look(pid).is_some_and(|p| p.started == started) {
            end(pid);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use std::mem::{size_of, zeroed};

    fn info(pid: u32) -> Option<libc::proc_bsdinfo> {
        // SAFETY: the call fills a structure of the size it is told.
        unsafe {
            let mut info: libc::proc_bsdinfo = zeroed();
            let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
            let got = libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&raw mut info).cast(),
                size,
            );
            (got == size).then_some(info)
        }
    }

    pub fn list() -> Vec<Entry> {
        // SAFETY: the call writes no more than the size it is told.
        let pids = unsafe {
            let count = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize;
            // some more may start meanwhile
            let mut pids: Vec<libc::pid_t> = vec![0; count + 64];
            let size = pids.len() * size_of::<libc::pid_t>();
            let got = libc::proc_listallpids(pids.as_mut_ptr().cast(), size as libc::c_int);
            pids.truncate(got.max(0) as usize);
            pids
        };
        pids.into_iter()
            .filter_map(|pid| {
                let i = info(pid as u32)?;
                Some(Entry {
                    pid: i.pbi_pid,
                    parent: i.pbi_ppid,
                    group: Some(i.pbi_pgid),
                })
            })
            .collect()
    }

    /// Nanoseconds in `count` ticks of the clock processor time is told in.
    #[allow(deprecated)] // the crate named instead is not worth a dependency
    fn nanoseconds(count: u64) -> u64 {
        // SAFETY: the call fills the structure.
        let base = unsafe {
            let mut base: libc::mach_timebase_info = zeroed();
            libc::mach_timebase_info(&mut base);
            base
        };
        (u128::from(count) * u128::from(base.numer) / u128::from(base.denom.max(1))) as u64
    }

    pub fn look(pid: u32) -> Option<Process> {
        let i = info(pid)?;
        // SAFETY: the call fills the structure that its version names.
        let used = unsafe {
            let mut used: libc::rusage_info_v2 = zeroed();
            let failed = libc::proc_pid_rusage(
                pid as libc::c_int,
                libc::RUSAGE_INFO_V2,
                (&raw mut used).cast(),
            );
            (failed == 0).then_some(used)
        }?;
        Some(Process {
            started: i.pbi_start_tvsec * 1_000_000 + i.pbi_start_tvusec,
            memory: used.ri_phys_footprint,
            cpu: Duration::from_nanos(nanoseconds(used.ri_user_time + used.ri_system_time)),
        })
    }

    fn sysctl<T: Copy>(name: &std::ffi::CStr) -> Option<T> {
        // SAFETY: the call writes at most `size` bytes, and T is a plain
        // number, for which any bytes are a value.
        unsafe {
            let mut value: T = zeroed();
            let mut size = size_of::<T>();
            let failed = libc::sysctlbyname(
                name.as_ptr(),
                (&raw mut value).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            );
            (failed == 0 && size == size_of::<T>()).then_some(value)
        }
    }

    pub fn memory() -> Option<Memory> {
        let total: u64 = sysctl(c"hw.memsize")?;
        // the percentage that `memory_pressure` shows as free
        let level: i32 = sysctl(c"kern.memorystatus_level").unwrap_or(100);
        Some(Memory {
            total,
            free: total / 100 * level.clamp(0, 100) as u64,
        })
    }

    pub fn kill(pid: u32, started: u64) {
        if look(pid).is_some_and(|p| p.started == started) {
            end(pid);
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_TERMINATE,
    };

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle is this one's own and closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn open(pid: u32, rights: u32) -> Option<Handle> {
        // SAFETY: a plain system call.
        let handle = unsafe { OpenProcess(rights, 0, pid) };
        (!handle.is_null()).then_some(Handle(handle))
    }

    /// When the process started and how long it ran, in units of 100 ns.
    fn times(process: &Handle) -> Option<(u64, u64)> {
        let number =
            |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        // SAFETY: the handle is open, and the call fills the structures.
        unsafe {
            let mut t: [FILETIME; 4] = zeroed();
            let [started, ended, kernel, user] = &mut t;
            let done = GetProcessTimes(process.0, started, ended, kernel, user);
            (done != 0).then(|| (number(&t[0]), number(&t[2]) + number(&t[3])))
        }
    }

    pub fn list() -> Vec<Entry> {
        let mut out = Vec::new();
        // SAFETY: the snapshot is closed when it is dropped, and the calls
        // get a structure that says its size.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return out;
            }
            let snapshot = Handle(snapshot);
            let mut e: PROCESSENTRY32W = zeroed();
            e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot.0, &mut e);
            while more != 0 {
                out.push(Entry {
                    pid: e.th32ProcessID,
                    parent: e.th32ParentProcessID,
                    group: None,
                });
                more = Process32NextW(snapshot.0, &mut e);
            }
        }
        out
    }

    pub fn look(pid: u32) -> Option<Process> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let (started, ran) = times(&process)?;
        // SAFETY: the handle is open, and the structure has the size told.
        let memory = unsafe {
            let mut m: PROCESS_MEMORY_COUNTERS = zeroed();
            let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            m.cb = size;
            (GetProcessMemoryInfo(process.0, &mut m, size) != 0).then_some(m.PagefileUsage)
        };
        Some(Process {
            started,
            memory: memory.unwrap_or(0) as u64,
            cpu: Duration::from_nanos(ran.saturating_mul(100)),
        })
    }

    pub fn memory() -> Option<Memory> {
        // SAFETY: the structure says its size.
        unsafe {
            let mut m: MEMORYSTATUSEX = zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut m) != 0).then_some(Memory {
                total: m.ullTotalPhys,
                // what programs may still ask for counts too: at its end
                // they fail, whatever is free
                free: m.ullAvailPhys.min(m.ullAvailPageFile),
            })
        }
    }

    pub fn kill(pid: u32, started: u64) {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
        let Some(process) = open(pid, rights) else {
            return;
        };
        if times(&process).is_some_and(|(s, _)| s == started) {
            // SAFETY: the handle is open and may end the process.
            unsafe { TerminateProcess(process.0, 1) };
        }
    }
}

/// Other systems: nothing is measured, so nothing is stopped.
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
mod imp {
    use super::*;

    pub fn list() -> Vec<Entry> {
        Vec::new()
    }

    pub fn look(_pid: u32) -> Option<Process> {
        None
    }

    pub fn memory() -> Option<Memory> {
        None
    }

    pub fn kill(pid: u32, _started: u64) {
        #[cfg(unix)]
        end(pid);
        #[cfg(not(unix))]
        let _ = pid;
    }
}
