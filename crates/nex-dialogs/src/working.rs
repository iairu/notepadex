//! A box of Windows for work that takes a while: a bar that moves all the
//! time, a line that says what is being done, and for how long already.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::core::HRESULT;
use windows_sys::Win32::Foundation::{HWND, LPARAM, S_FALSE, S_OK, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TDCBF_CANCEL_BUTTON, TDE_CONTENT, TDF_CALLBACK_TIMER, TDF_CAN_BE_MINIMIZED,
    TDF_SHOW_MARQUEE_PROGRESS_BAR, TDF_USE_HICON_MAIN, TDM_CLICK_BUTTON, TDM_ENABLE_BUTTON,
    TDM_SET_ELEMENT_TEXT, TDM_SET_PROGRESS_BAR_MARQUEE, TDN_BUTTON_CLICKED, TDN_CREATED, TDN_TIMER,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{LoadIconW, SendMessageW, IDCANCEL};

use crate::question::{task_dialog_indirect, wide};

/// What the work and its box know of each other.
pub struct Working {
    /// The window of the box; 0 before it is there.
    window: AtomicIsize,
    began: Instant,
    /// What is being done.
    step: Mutex<String>,
    /// What the box shows.
    shown: Mutex<String>,
    cancelled: AtomicBool,
    over: AtomicBool,
}

impl Working {
    /// Says what is being done now.
    pub fn step(&self, step: &str) {
        let mut now = self.step.lock().unwrap_or_else(|e| e.into_inner());
        if *now != step {
            *now = step.to_string();
        }
    }

    /// The user wants it to stop.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(SeqCst)
    }

    /// The window of the box, once it is there. None when it does not come.
    pub fn window(&self) -> Option<isize> {
        for _ in 0..100 {
            match self.window.load(SeqCst) {
                0 => std::thread::sleep(Duration::from_millis(20)),
                window => return Some(window),
            }
        }
        None
    }

    fn text(&self) -> String {
        let step = if self.cancelled() {
            "Cancelling. Windows ends its current step first."
        } else {
            &*self.step.lock().unwrap_or_else(|e| e.into_inner())
        };
        let seconds = self.began.elapsed().as_secs();
        format!("{step}\n{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// Does `work` on a thread of its own and shows the box until it is done.
/// It is done as well when there can be no box.
pub fn show<R: Send>(
    title: &str,
    heading: &str,
    step: &str,
    work: impl FnOnce(&Working) -> R + Send,
) -> std::thread::Result<R> {
    /// The box goes away also when the work panics.
    struct Over<'a>(&'a Working);
    impl Drop for Over<'_> {
        fn drop(&mut self) {
            self.0.over.store(true, SeqCst);
        }
    }
    let working = Working {
        window: AtomicIsize::new(0),
        began: Instant::now(),
        step: Mutex::new(step.to_string()),
        shown: Mutex::default(),
        cancelled: AtomicBool::new(false),
        over: AtomicBool::new(false),
    };
    std::thread::scope(|s| {
        let done = s.spawn(|| {
            let _over = Over(&working);
            work(&working)
        });
        task_dialog(title, heading, &working);
        done.join()
    })
}

fn task_dialog(title: &str, heading: &str, working: &Working) {
    let Some(task_dialog) = task_dialog_indirect() else {
        return;
    };
    let text = working.text();
    let (title, heading, content) = (wide(title), wide(heading), wide(&text));
    *working.shown.lock().unwrap_or_else(|e| e.into_inner()) = text;
    // SAFETY: zero is right for every field that is not set. All that is
    // pointed to outlives the call.
    unsafe {
        let mut config: TASKDIALOGCONFIG = std::mem::zeroed();
        config.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        config.dwFlags = TDF_CALLBACK_TIMER | TDF_CAN_BE_MINIMIZED | TDF_SHOW_MARQUEE_PROGRESS_BAR;
        // the program's own icon
        let icon = LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as *const u16);
        if !icon.is_null() {
            config.dwFlags |= TDF_USE_HICON_MAIN;
            config.Anonymous1.hMainIcon = icon;
        }
        config.dwCommonButtons = TDCBF_CANCEL_BUTTON;
        config.pszWindowTitle = title.as_ptr();
        config.pszMainInstruction = heading.as_ptr();
        config.pszContent = content.as_ptr();
        config.pfCallback = Some(happened);
        config.lpCallbackData = working as *const Working as isize;
        task_dialog(&config, null_mut(), null_mut(), null_mut());
    }
}

unsafe extern "system" fn happened(
    window: HWND,
    message: u32,
    _: WPARAM,
    _: LPARAM,
    working: isize,
) -> HRESULT {
    // SAFETY: the Working of `show`, which outlives the box.
    let working = unsafe { &*(working as *const Working) };
    // SAFETY: messages to the box, from its own thread.
    let send = |message: i32, w: WPARAM, l: LPARAM| unsafe {
        SendMessageW(window, message as u32, w, l);
    };
    match message as i32 {
        TDN_CREATED => {
            send(TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0);
            working.window.store(window as isize, SeqCst);
        }
        // five times a second
        TDN_TIMER if working.over.load(SeqCst) => {
            send(TDM_CLICK_BUTTON, IDCANCEL as WPARAM, 0);
        }
        TDN_TIMER => {
            let text = working.text();
            let mut shown = working.shown.lock().unwrap_or_else(|e| e.into_inner());
            if *shown != text {
                let content = wide(&text);
                send(
                    TDM_SET_ELEMENT_TEXT,
                    TDE_CONTENT as WPARAM,
                    content.as_ptr() as LPARAM,
                );
                *shown = text;
            }
        }
        // the box stays until the work has ended
        TDN_BUTTON_CLICKED if !working.over.load(SeqCst) => {
            working.cancelled.store(true, SeqCst);
            send(TDM_ENABLE_BUTTON, IDCANCEL as WPARAM, 0);
            return S_FALSE;
        }
        _ => {}
    }
    S_OK
}
