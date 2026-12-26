//! A library as other programs bring them into every program that has a
//! window: a hook for messages (tests/foreign.rs).
#![cfg_attr(not(windows), allow(unused))]

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::CallNextHookEx;

    static CALLED: AtomicU32 = AtomicU32::new(0);

    #[no_mangle]
    pub extern "system" fn called() -> u32 {
        CALLED.load(SeqCst)
    }

    #[no_mangle]
    pub unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        CALLED.fetch_add(1, SeqCst);
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }
}
