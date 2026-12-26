//! Windows: the exit code of a process says whether it crashed.
//!
//! Where that was is in the report the process itself could write most often
//! ([`crate::crash`]). Not when it was ended on the spot, as after damaged
//! memory or when the C library gives up: then Windows' own log of crashes
//! has the file. Nor after a fault in what Windows calls, which drawing the
//! window is: so each fault is told as it happens ([`note`]), before anybody
//! deals with it, and taken back when the window goes on.

use super::{calls, name_of, Fault, Told};
use crate::crash::report::native::{write_calls, Line};
use std::ffi::c_void;
use std::fmt::Write as _;
use std::os::windows::io::AsRawHandle as _;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering::SeqCst};
use windows_sys::Win32::Foundation::{
    CloseHandle, EXCEPTION_ACCESS_VIOLATION, EXCEPTION_ILLEGAL_INSTRUCTION,
    EXCEPTION_INT_DIVIDE_BY_ZERO, EXCEPTION_IN_PAGE_ERROR, EXCEPTION_PRIV_INSTRUCTION, HANDLE,
};
use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_POINTERS,
};
use windows_sys::Win32::System::ErrorReporting::{WerSetFlags, WER_FAULT_REPORTING_NO_UI};
use windows_sys::Win32::System::EventLog::{
    EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender,
    EvtRenderEventXml,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

/// Windows shows no message of its own, which would keep the process from
/// ending until somebody closes it.
pub fn install() {
    // SAFETY: a flag of this process, and a handler with the signature
    // Windows asks for.
    unsafe {
        WerSetFlags(WER_FAULT_REPORTING_NO_UI);
        // the last to be asked: WebAssembly deals with its own faults
        AddVectoredExceptionHandler(0, Some(note));
    }
}

/// The pipe to the other process, open as long as this one lives.
static PIPE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// There was a fault since the last frame.
static NOTED: AtomicBool = AtomicBool::new(false);

pub fn tell(pipe: &std::process::ChildStdin) {
    PIPE.store(pipe.as_raw_handle(), SeqCst);
}

/// Whether there was a fault, and the window goes on all the same.
pub fn survived() -> bool {
    NOTED.load(SeqCst) && NOTED.swap(false, SeqCst)
}

unsafe extern "system" fn note(info: *mut EXCEPTION_POINTERS) -> i32 {
    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    let record = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref());
    let pipe = PIPE.load(SeqCst);
    if let Some(record) = record.filter(|_| !pipe.is_null()) {
        let fault = matches!(
            record.ExceptionCode,
            EXCEPTION_ACCESS_VIOLATION
                | EXCEPTION_ILLEGAL_INSTRUCTION
                | EXCEPTION_INT_DIVIDE_BY_ZERO
                | EXCEPTION_PRIV_INSTRUCTION
                | EXCEPTION_IN_PAGE_ERROR
        );
        // the first one is the reason for the others
        if fault && !NOTED.swap(true, SeqCst) {
            let mut line = Line::new();
            let _ = line.write_str("suspect ");
            write_calls(&mut line, record.ExceptionAddress, true);
            let mut done = 0;
            for part in [line.text(), b"\n"] {
                let len = part.len() as u32;
                WriteFile(
                    pipe,
                    part.as_ptr(),
                    len,
                    &raw mut done,
                    std::ptr::null_mut(),
                );
            }
        }
    }
    EXCEPTION_CONTINUE_SEARCH
}

/// Whether nothing but a fault gives a process this exit code. The Task
/// Manager gives 1, other programs that end processes 1 or -1.
fn is_crash(code: u32) -> bool {
    const CONTROL_C: u32 = 0xC000_013A;
    // a program started, or still starting, while the user signs out
    const DLL_INIT_FAILED: u32 = 0xC000_0142;
    const DLL_INIT_FAILED_LOGOFF: u32 = 0xC000_026B;
    const BREAKPOINT: u32 = 0x8000_0003;
    // the errors of Windows, and the exceptions of C++ and .NET
    (matches!(code >> 28, 0xC | 0xE) || code == BREAKPOINT)
        && ![CONTROL_C, DLL_INIT_FAILED, DLL_INIT_FAILED_LOGOFF].contains(&code)
}

pub struct Process {
    handle: HANDLE,
    pid: u32,
}

impl Process {
    pub fn open(pid: u32) -> Process {
        let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: a process that is only looked at.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        Process { handle, pid }
    }

    /// Its pipe has ended; it may take a moment more.
    pub fn fault(&self, told: &Told) -> Option<Fault> {
        if self.handle.is_null() {
            return None;
        }
        let mut code = 0;
        // SAFETY: the handle is this process's own.
        let ended = unsafe {
            WaitForSingleObject(self.handle, 60_000) == 0
                && GetExitCodeProcess(self.handle, &raw mut code) != 0
                && GetSystemMetrics(SM_SHUTTINGDOWN) == 0
        };
        if !ended || !is_crash(code) {
            return None;
        }
        let mut files = reported(self.pid);
        if files.is_empty() {
            files = calls(&told.suspect);
        }
        if files.is_empty() {
            files = logged(self.pid);
        }
        Some(Fault {
            error: format!("exception {code:08X}"),
            code,
            files,
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: opened by `open`.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

/// The files in the report the process wrote.
fn reported(pid: u32) -> Vec<String> {
    let last = super::reports_of(pid).pop();
    let text = last.and_then(|p| std::fs::read_to_string(p).ok());
    let text = text.unwrap_or_default();
    let line = text.lines().find_map(|l| l.strip_prefix("Calls: "));
    calls(line.unwrap_or_default())
}

/// The file that Windows' log names for the crash of `pid`. It may come a
/// moment after the process ended.
fn logged(pid: u32) -> Vec<String> {
    for _ in 0..8 {
        if let Some(file) = last_crashes().iter().find_map(|xml| file_in(xml, pid)) {
            return vec![file];
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Vec::new()
}

/// The entries "Application Error" of the last minute, the newest first.
fn last_crashes() -> Vec<String> {
    let query = "*[System[Provider[@Name='Application Error'] and (EventID=1000) and TimeCreated[timediff(@SystemTime) <= 60000]]]";
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut out = Vec::new();
    // SAFETY: strings that end with a NUL; every handle is closed; the
    // buffer is as long as is said.
    unsafe {
        let found = EvtQuery(
            0,
            wide("Application").as_ptr(),
            wide(query).as_ptr(),
            EvtQueryChannelPath | EvtQueryReverseDirection,
        );
        if found == 0 {
            return out;
        }
        let mut events = [0; 16];
        let mut n = 0;
        if EvtNext(found, 16, events.as_mut_ptr(), 1000, 0, &raw mut n) != 0 {
            for event in &events[..n as usize] {
                let mut text = vec![0u16; 16 << 10];
                let (mut used, mut parts) = (0, 0);
                if EvtRender(
                    0,
                    *event,
                    EvtRenderEventXml,
                    (text.len() * 2) as u32,
                    text.as_mut_ptr().cast(),
                    &raw mut used,
                    &raw mut parts,
                ) != 0
                {
                    let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
                    out.push(String::from_utf16_lossy(&text[..len]));
                }
                EvtClose(*event);
            }
        }
        EvtClose(found);
    }
    out
}

/// The name of the file that failed, when the entry is of process `pid`.
fn file_in(xml: &str, pid: u32) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let data: Vec<_> = (doc.descendants())
        .filter(|n| n.has_tag_name((n.tag_name().namespace().unwrap_or_default(), "Data")))
        .collect();
    // older versions of Windows do not name the fields
    let field = |name: &str, at: usize| {
        (data.iter().find(|n| n.attribute("Name") == Some(name)))
            .or(data.get(at))
            .and_then(|n| n.text())
    };
    let id = field("ProcessId", 8)?;
    let id = u32::from_str_radix(id.trim_start_matches("0x"), 16).ok()?;
    let file = name_of(field("ModuleName", 3)?);
    (id == pid && !file.is_empty() && file != "unknown").then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_crash_from_other_ends() {
        for code in [
            0xC000_0005,
            0xC000_0409,
            0xC000_0374,
            0xC000_00FD,
            0xE06D_7363,
            0x8000_0003,
        ] {
            assert!(is_crash(code), "{code:X}");
        }
        // quit, a panic, the Task Manager, Stop-Process, signing out, Ctrl+C
        for code in [0, 1, 101, u32::MAX, 0x4001_0004, 0xC000_0142, 0xC000_013A] {
            assert!(!is_crash(code), "{code:X}");
        }
    }

    #[test]
    fn reads_the_files() {
        let old = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><EventData>\
            <Data>notepadex.exe</Data><Data>1</Data><Data>5</Data><Data>nvoglv64.dll</Data><Data>1</Data>\
            <Data>5</Data><Data>c0000409</Data><Data>10</Data><Data>1a2c</Data><Data>t</Data></EventData></Event>";
        assert_eq!(file_in(old, 0x1a2c).as_deref(), Some("nvoglv64.dll"));
        assert_eq!(file_in(old, 1), None);
        let new =
            "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><EventData>\
            <Data Name='AppName'>notepadex.exe</Data><Data Name='ModuleName'>ucrtbase.dll</Data>\
            <Data Name='ProcessId'>0x10</Data></EventData></Event>";
        assert_eq!(file_in(new, 16).as_deref(), Some("ucrtbase.dll"));
    }
}
