//! Links to folders work, also when an installer started NotepadEX.
//!
//! Windows Installer runs with a protection (RedirectionGuard) under which
//! a process does not follow a junction that somebody without administrator
//! rights made: opening a file behind one fails with error 448. Every
//! process that such a process starts gets it too, and none can be freed of
//! it. Scoop's `current` folders and the one nvm has for Node.js are such
//! junctions, so agents, language servers and terminals would not find
//! programs behind them.
//!
//! So a NotepadEX that has the protection starts itself once more as a child
//! of Explorer, which has none, and ends.

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION,
    TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetShellWindow, GetWindowThreadProcessId,
};

/// Tells the second start that it is one: it does not try again.
const AGAIN: &str = "NOTEPADEX_STARTED_BY_EXPLORER";

/// Whether this process does not follow the junctions of users.
fn guarded() -> bool {
    let mut flags = 0u32;
    // SAFETY: this policy is a structure of one u32.
    let known = unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            ProcessRedirectionTrustPolicy,
            (&raw mut flags).cast(),
            size_of::<u32>(),
        )
    };
    // (older versions of Windows do not know it. Bit 0 enforces it, bit 1
    // only writes to the event log.)
    known != 0 && flags & 1 != 0
}

/// True when NotepadEX was started again without the protection: this
/// process has nothing more to do. Called once it is known to be one with a
/// window, before it has done anything.
pub fn left() -> bool {
    let again = std::env::var_os(AGAIN).is_some();
    // programs started from here do not get it
    std::env::remove_var(AGAIN);
    // Another program waits for this very process, or gives it something on
    // its standard input. (`--nex-fence` starts a program with limits.)
    let bound = crate::safe_start::scripted()
        || std::env::args_os().any(|a| a == "--wait")
        || std::env::args_os()
            .nth(1)
            .is_some_and(|a| a.to_string_lossy().starts_with("--nex-"))
        || crate::vault::keys_follow();
    if again || bound || !guarded() {
        return false;
    }
    std::env::set_var(AGAIN, "1");
    // SAFETY: Windows' own text, which ends with a zero and stays.
    let line = unsafe {
        let line = GetCommandLineW();
        let len = (0..).take_while(|&i| *line.add(i) != 0).count();
        std::slice::from_raw_parts(line, len + 1).to_vec()
    };
    let done = by_explorer(line).is_some();
    std::env::remove_var(AGAIN);
    done
}

/// Starts this program with `line`, which ends with a zero, as a child of
/// Explorer. It gets the folder and the variables of this process. `None`
/// when there is no Explorer, or when it has other rights than this process.
fn by_explorer(mut line: Vec<u16>) -> Option<OwnedHandle> {
    let exe = std::env::current_exe().ok()?;
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: every pointer lives through its call, the list is aligned and
    // has the size Windows asked for, and each handle is new and owned once.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
        if pid == 0 {
            return None;
        }
        let explorer = OpenProcess(
            PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if explorer.is_null() {
            return None;
        }
        let explorer = OwnedHandle::from_raw_handle(explorer);
        // the new process has the rights of its parent
        if !same_rights(explorer.as_raw_handle(), GetCurrentProcess()) {
            return None;
        }

        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
        let attributes: LPPROC_THREAD_ATTRIBUTE_LIST = list.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(attributes, 1, 0, &mut size) == 0 {
            return None;
        }
        let parent: HANDLE = explorer.as_raw_handle();
        let mut new: PROCESS_INFORMATION = std::mem::zeroed();
        let started = UpdateProcThreadAttribute(
            attributes,
            0,
            PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
            (&raw const parent).cast(),
            size_of::<HANDLE>(),
            null_mut(),
            null(),
        ) != 0
            && {
                let mut own: STARTUPINFOW = std::mem::zeroed();
                GetStartupInfoW(&mut own);
                let mut startup: STARTUPINFOEXW = std::mem::zeroed();
                startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
                // (minimized, when a shortcut says so)
                startup.StartupInfo.dwFlags = own.dwFlags & STARTF_USESHOWWINDOW;
                startup.StartupInfo.wShowWindow = own.wShowWindow;
                startup.lpAttributeList = attributes;
                CreateProcessW(
                    exe.as_ptr(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT,
                    null(),
                    null(),
                    &raw const startup.StartupInfo,
                    &mut new,
                ) != 0
            };
        DeleteProcThreadAttributeList(attributes);
        if !started {
            return None;
        }
        drop(OwnedHandle::from_raw_handle(new.hThread));
        // its window may come to the front, as this one's could
        AllowSetForegroundWindow(new.dwProcessId);
        Some(OwnedHandle::from_raw_handle(new.hProcess))
    }
}

/// Whether both run as the same user, both or neither as administrator.
///
/// # Safety
/// Both are open processes.
unsafe fn same_rights(a: HANDLE, b: HANDLE) -> bool {
    let of = |process| {
        let user = token_information(process, TokenUser)?;
        let elevation = token_information(process, TokenElevation)?;
        let elevated = (*elevation.as_ptr().cast::<TOKEN_ELEVATION>()).TokenIsElevated != 0;
        Some((user, elevated))
    };
    let (Some((a, a_elevated)), Some((b, b_elevated))) = (of(a), of(b)) else {
        return false;
    };
    let sid = |user: &[u64]| (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
    a_elevated == b_elevated && EqualSid(sid(&a), sid(&b)) != 0
}

/// # Safety
/// `process` is an open process.
unsafe fn token_information(process: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    let mut token = null_mut();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
        return None;
    }
    let token = OwnedHandle::from_raw_handle(token);
    let mut size = 0;
    GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut size);
    // (of u64, so that the structure in it is aligned)
    let mut buffer = vec![0u64; (size as usize).div_ceil(8).max(1)];
    let ok = GetTokenInformation(
        token.as_raw_handle(),
        class,
        buffer.as_mut_ptr().cast(),
        (buffer.len() * 8) as u32,
        &mut size,
    );
    (ok != 0).then_some(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLE: &str = "NEX_TEST_INSTALLER_GUARD";
    const TEST: &str = "installer_guard::tests::explorer_starts_it_without_the_guard";
    /// Exit codes, other than those of a test harness.
    const FREE: i32 = 70;
    const GUARDED: i32 = 71;
    const CANNOT: i32 = 72;

    /// The protection cannot be taken off, so processes of their own get it:
    /// this test starts itself as "installed", which has it, and that one
    /// starts "again" by Explorer.
    #[test]
    fn explorer_starts_it_without_the_guard() {
        let exe = std::env::current_exe().unwrap();
        match std::env::var(ROLE).as_deref() {
            Ok("again" | "inherits") => std::process::exit(if guarded() { GUARDED } else { FREE }),
            Ok(_) => {}
            Err(_) => {
                let status = std::process::Command::new(&exe)
                    .args(["--exact", TEST])
                    .env(ROLE, "installed")
                    .status()
                    .unwrap();
                match status.code() {
                    // an older Windows, or one without a desktop
                    Some(CANNOT) => eprintln!("not tested: no such protection, or no Explorer"),
                    code => assert_eq!(code, Some(FREE)),
                }
                return;
            }
        }
        let flags = 1u32;
        // SAFETY: this policy is a structure of one u32.
        let set = unsafe {
            SetProcessMitigationPolicy(ProcessRedirectionTrustPolicy, (&raw const flags).cast(), 4)
        };
        if set == 0 || !guarded() {
            std::process::exit(CANNOT);
        }
        let child = std::process::Command::new(&exe)
            .args(["--exact", TEST])
            .env(ROLE, "inherits")
            .status()
            .unwrap();
        assert_eq!(child.code(), Some(GUARDED), "it is inherited");
        std::env::set_var(ROLE, "again");
        let line = format!("\"{}\" --exact {TEST}\0", exe.display());
        let Some(new) = by_explorer(line.encode_utf16().collect()) else {
            std::process::exit(CANNOT);
        };
        let mut code = 0;
        // SAFETY: the handle is open.
        unsafe {
            WaitForSingleObject(new.as_raw_handle(), 60_000);
            GetExitCodeProcess(new.as_raw_handle(), &mut code);
        }
        std::process::exit(code as i32);
    }
}
