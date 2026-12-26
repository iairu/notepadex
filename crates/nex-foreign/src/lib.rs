//! Keeps code of others out of a process on Windows. Elsewhere this does
//! nothing.
//!
//! Libraries get into a program in three ways that can be closed:
//!
//! - It asks for one by name, and Windows finds a file of that name in the
//!   current folder or in one of `PATH`. The current folder is that of the
//!   document when NotepadEX is started with one. [`only_from_windows`]
//!   leaves Windows' own folder. What the program needs from its start is
//!   loaded before it can say so: the linker is told (`.cargo/config.toml`).
//! - Another program hooks the messages of every window, and Windows loads
//!   its library into each of them: [`refuse_hooks`].
//! - Whoever has taken over a process loads what they like. [`lock`] is for
//!   a process that opens the files of strangers and needs nothing more.
//!
//! What has to stay possible: the drivers of the graphics card, what
//! Explorer shows in the Open and Save dialogs, and Notepad++ plugins are
//! code of others too. They are loaded by their whole path. Therefore the
//! window does not insist on signatures, and an antivirus program that writes
//! itself into other processes still can.
//!
//! The rules about where a file lies (network drives, for one) are for
//! [`lock`] only: programs started later inherit them, also those of the
//! user in a terminal, and cannot be freed of them.

/// Whether the hooks of other programs are kept out, and if not, why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hooks {
    Refused,
    /// A screen reader runs. Some work through hooks.
    ScreenReader,
    /// A keyboard of the old kind (IMM32) is set up: it is such a library.
    InputMethod,
    /// This Windows cannot.
    Failed,
}

#[cfg(windows)]
mod windows {
    use super::Hooks;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null_mut;
    use windows_sys::Win32::System::LibraryLoader::{
        AddDllDirectory, SetDefaultDllDirectories, SetDllDirectoryW, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LOAD_LIBRARY_SEARCH_USER_DIRS,
    };
    use windows_sys::Win32::System::Threading::{
        ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy, ProcessImageLoadPolicy,
        ProcessSignaturePolicy, SetProcessMitigationPolicy, PROCESS_MITIGATION_POLICY,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutList;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETSCREENREADER};

    /// Turns on `flags` of a policy, for the rest of the process.
    fn set(policy: PROCESS_MITIGATION_POLICY, flags: u32) -> bool {
        // SAFETY: each of these policies is a structure of one u32
        unsafe { SetProcessMitigationPolicy(policy, (&raw const flags).cast(), 4) != 0 }
    }

    pub fn only_from_windows() -> bool {
        // SAFETY: only sets flags
        unsafe {
            SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
                != 0
        }
    }

    pub fn also_from(folder: &Path) -> bool {
        let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the path ends with a zero
        unsafe { !AddDllDirectory(folder.as_ptr()).is_null() }
    }

    pub fn not_from_current_folder() -> bool {
        // SAFETY: an empty text that ends with a zero
        unsafe { SetDllDirectoryW([0u16].as_ptr()) != 0 }
    }

    pub fn refuse_hooks() -> Hooks {
        if screen_reader() {
            Hooks::ScreenReader
        } else if old_input_method() {
            Hooks::InputMethod
        } else if set(ProcessExtensionPointDisablePolicy, 1) {
            Hooks::Refused
        } else {
            Hooks::Failed
        }
    }

    fn screen_reader() -> bool {
        let mut on = 0i32;
        // SAFETY: gets a BOOL
        let known =
            unsafe { SystemParametersInfoW(SPI_GETSCREENREADER, 0, (&raw mut on).cast(), 0) != 0 };
        known && on != 0
    }

    fn old_input_method() -> bool {
        // SAFETY: the first call tells the number, the second gets room for
        // that many
        let layouts = unsafe {
            let count = GetKeyboardLayoutList(0, null_mut()).max(0);
            let mut all = vec![null_mut(); count as usize];
            let count = GetKeyboardLayoutList(count, all.as_mut_ptr()).max(0);
            all.truncate(count as usize);
            all
        };
        layouts.into_iter().any(|l| is_old_input_method(l as usize))
    }

    /// The handle of such a keyboard begins with 0xE.
    pub fn is_old_input_method(layout: usize) -> bool {
        layout & 0xF000_0000 == 0xE000_0000
    }

    pub fn lock() -> bool {
        // no libraries from the network or from places that anything may
        // write to, and Windows' own before others of the same name
        let places = set(ProcessImageLoadPolicy, 0b111);
        // libraries signed by Microsoft only
        let signed = set(ProcessSignaturePolicy, 0b1);
        // no memory that is made into code
        let code = set(ProcessDynamicCodePolicy, 0b1);
        let hooks = set(ProcessExtensionPointDisablePolicy, 1);
        places && signed && code && hooks
    }
}

/// From now on libraries are found by name in Windows' own folder only.
/// Programs that are started are not concerned.
pub fn only_from_windows() -> bool {
    #[cfg(windows)]
    return windows::only_from_windows();
    #[cfg(not(windows))]
    true
}

/// Also finds them in `folder`: a plugin brings its own.
pub fn also_from(folder: &std::path::Path) -> bool {
    #[cfg(windows)]
    return windows::also_from(folder);
    #[cfg(not(windows))]
    {
        let _ = folder;
        true
    }
}

/// Libraries are found as Windows usually does, but not in the current
/// folder: for the process of a plugin, which may count on `PATH`.
pub fn not_from_current_folder() -> bool {
    #[cfg(windows)]
    return windows::not_from_current_folder();
    #[cfg(not(windows))]
    true
}

/// The hooks of other programs do not get in any more, unless the user may
/// depend on one. Those that the process sets for itself still work.
pub fn refuse_hooks() -> Hooks {
    #[cfg(windows)]
    return windows::refuse_hooks();
    #[cfg(not(windows))]
    Hooks::Failed
}

/// For a process that starts no others and loads nothing but parts of
/// Windows: nothing else gets in, whatever happens to it. False when a part
/// of it was refused, as older versions of Windows do.
pub fn lock() -> bool {
    #[cfg(windows)]
    return windows::lock();
    #[cfg(not(windows))]
    true
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn old_input_methods_are_known_by_their_handle() {
        use super::windows::is_old_input_method as old;
        assert!(old(0xE001_0411));
        // as Windows gives it, with its sign
        assert!(old(0xFFFF_FFFF_E001_0411));
        // US, Japanese (Microsoft's own, a text service), Dvorak
        assert!(!old(0x0409_0409));
        assert!(!old(0x0411_0411));
        assert!(!old(0xFFFF_FFFF_F002_0409));
    }
}
