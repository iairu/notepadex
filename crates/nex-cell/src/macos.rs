//! macOS' own sandbox, which a process can put on itself.

pub use crate::unix::{start, Process};

use std::ffi::{c_char, c_int, CStr};

extern "C" {
    // deprecated without a successor for programs outside the App Store;
    // browsers use it too
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
}

/// Pipes that are open stay so. Asking for the number of processors is let
/// through, for the threads.
const PROFILE: &CStr = c"(version 1)\n(deny default)\n(allow sysctl-read)\n";

pub fn shut(memory: u64) -> Result<(), String> {
    crate::unix::close_others();
    crate::unix::limit(memory);
    let mut error = std::ptr::null_mut();
    // SAFETY: the profile is a C string; the message is freed after it was
    // copied.
    unsafe {
        if sandbox_init(PROFILE.as_ptr(), 0, &mut error) == 0 {
            return Ok(());
        }
        if error.is_null() {
            return Err("macOS refused the sandbox".into());
        }
        let said = CStr::from_ptr(error).to_string_lossy().into_owned();
        sandbox_free_error(error);
        Err(format!("macOS refused the sandbox: {said}"))
    }
}
