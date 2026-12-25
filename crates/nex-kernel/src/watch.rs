//! What a kernel of this computer inherits from us, as `jupyter_client`
//! hands it on: who started it, so that it ends when NotepadEX is gone (a
//! crash, a `kill`), and on Windows, where there is no SIGINT, the event
//! that interrupts it.

use std::process::Command;

/// Kept as long as the kernel runs.
pub(crate) struct Watch {
    #[cfg(windows)]
    interrupt: Option<std::os::windows::io::OwnedHandle>,
    /// Only until the kernel has started: it has its own then.
    #[cfg(windows)]
    parent: Option<std::os::windows::io::OwnedHandle>,
}

#[cfg(not(windows))]
impl Watch {
    pub fn new(cmd: &mut Command, _limited: bool) -> Watch {
        cmd.env("JPY_PARENT_PID", std::process::id().to_string());
        // a group of its own: Ctrl+C in the terminal NotepadEX was started
        // from is not for it, and its own programs are interrupted with it
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(cmd, 0);
        Watch {}
    }

    pub fn started(&mut self) {}

    /// Interrupts the kernel; false: that is not possible.
    pub fn interrupt(&self, pid: u32) -> bool {
        #[cfg(unix)]
        return signal_group(libc::SIGINT, pid);
        #[cfg(not(unix))]
        {
            let _ = pid;
            false
        }
    }

    /// Ends the kernel and the programs it started.
    pub fn kill(&self, child: &mut std::process::Child) {
        #[cfg(unix)]
        signal_group(libc::SIGKILL, child.id());
        let _ = child.kill();
    }
}

/// Signals the kernel's group. (Not with the `kill` program: some take the
/// group's number for another signal, and say that all is well.)
#[cfg(unix)]
fn signal_group(signal: i32, pid: u32) -> bool {
    // SAFETY: only sends a signal.
    pid > 1 && unsafe { libc::killpg(pid as libc::pid_t, signal) == 0 }
}

#[cfg(windows)]
impl Watch {
    /// A `limited` one runs as another user of Windows, through a program
    /// that hands no handles on: it cannot be interrupted this way.
    pub fn new(cmd: &mut Command, limited: bool) -> Watch {
        if limited {
            return Watch {
                interrupt: None,
                parent: None,
            };
        }
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
        use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
        use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentProcess};

        let inherit = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };
        let own = |h: HANDLE| {
            // SAFETY: a handle that was made for us, closed only here.
            (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
        };
        // SAFETY: plain calls with pointers to locals that outlive them.
        let (interrupt, parent) = unsafe {
            let event = CreateEventW(&inherit, 0, 0, std::ptr::null());
            let me = GetCurrentProcess();
            let mut copy: HANDLE = std::ptr::null_mut();
            let done = DuplicateHandle(me, me, me, &mut copy, 0, 1, DUPLICATE_SAME_ACCESS);
            (
                own(event),
                own(if done != 0 {
                    copy
                } else {
                    std::ptr::null_mut()
                }),
            )
        };
        let number = |h: &OwnedHandle| (h.as_raw_handle() as usize).to_string();
        if let Some(h) = &interrupt {
            cmd.env("JPY_INTERRUPT_EVENT", number(h));
            cmd.env("IPY_INTERRUPT_EVENT", number(h));
        }
        if let Some(h) = &parent {
            cmd.env("JPY_PARENT_PID", number(h));
        }
        Watch { interrupt, parent }
    }

    pub fn started(&mut self) {
        self.parent = None;
    }

    /// Interrupts the kernel; false: that is not possible.
    pub fn interrupt(&self, _pid: u32) -> bool {
        use std::os::windows::io::AsRawHandle;
        let set = |h: &std::os::windows::io::OwnedHandle| {
            // SAFETY: the handle is open as long as `self` has it.
            unsafe { windows_sys::Win32::System::Threading::SetEvent(h.as_raw_handle()) != 0 }
        };
        self.interrupt.as_ref().is_some_and(set)
    }

    /// Ends the kernel.
    pub fn kill(&self, child: &mut std::process::Child) {
        let _ = child.kill();
    }
}
