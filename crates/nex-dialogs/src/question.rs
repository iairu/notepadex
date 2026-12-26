//! A question with the buttons of the caller, in a task dialog of Windows:
//! Tab, the arrow keys, Enter, Escape and the underlined letters do in it
//! what they do in every box of the system.
//!
//! It runs on a thread of its own, so the window that asks goes on being
//! drawn, and what runs in it goes on too. That window takes no input
//! until the question is answered.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use windows_sys::core::{HRESULT, PCWSTR};
use windows_sys::Win32::Foundation::{HWND, LPARAM, S_OK, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION,
    TDF_POSITION_RELATIVE_TO_WINDOW, TDF_SIZE_TO_CONTENT, TDF_USE_HICON_MAIN, TDM_CLICK_BUTTON,
    TDN_CREATED, TDN_DESTROYED,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    LoadIconW, MessageBoxW, PostMessageW, IDCANCEL, IDI_QUESTION, MB_ICONQUESTION, MB_YESNOCANCEL,
};

/// What is asked, and where.
pub struct Ask {
    /// The window that asks.
    pub owner: isize,
    /// Other windows that take no input meanwhile.
    pub others: Vec<isize>,
    pub title: String,
    pub text: String,
    /// The id and the text of each button; `&` is before the letter that
    /// presses it. The first one has the focus. Escape and the close button
    /// of the box answer `IDCANCEL`.
    pub buttons: Vec<(i32, String)>,
}

/// A question that is on the screen. It goes away when this is dropped.
pub struct Question {
    answer: Receiver<i32>,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    /// The window of the box, while there is one.
    window: AtomicIsize,
    /// Nobody wants the answer any more.
    over: AtomicBool,
}

impl Shared {
    fn close(&self) {
        let window = self.window.load(SeqCst);
        if window != 0 {
            // SAFETY: a window that is gone by now is an error.
            unsafe {
                PostMessageW(
                    window as HWND,
                    TDM_CLICK_BUTTON as u32,
                    IDCANCEL as WPARAM,
                    0,
                )
            };
        }
    }
}

impl Question {
    /// Shows the box. `answered` is called on another thread as soon as
    /// [`Question::answer`] has something.
    pub fn new(ask: Ask, answered: impl FnOnce() + Send + 'static) -> Question {
        let (send, answer) = channel();
        let shared = Arc::new(Shared::default());
        let to = shared.clone();
        // (without a thread there is no sender either: that is Cancel)
        let _ = std::thread::Builder::new()
            .name("question".into())
            .spawn(move || {
                let id = show(&ask, &to);
                let _ = send.send(id);
                answered();
            });
        Question { answer, shared }
    }

    /// The id of the button, once one was pressed.
    pub fn answer(&self) -> Option<i32> {
        match self.answer.try_recv() {
            Ok(id) => Some(id),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(IDCANCEL),
        }
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        // in this order: `created` looks at them in the other one
        self.shared.over.store(true, SeqCst);
        self.shared.close();
    }
}

/// Keeps windows from taking input for as long as it lives.
struct Disabled(Vec<isize>);

impl Disabled {
    fn new(windows: &[isize]) -> Disabled {
        let mut off = windows.to_vec();
        // SAFETY: windows that are gone are refused.
        off.retain(|w| unsafe {
            let on = IsWindowEnabled(*w as HWND) != 0;
            if on {
                EnableWindow(*w as HWND, 0);
            }
            on
        });
        Disabled(off)
    }
}

impl Drop for Disabled {
    fn drop(&mut self) {
        for w in &self.0 {
            // SAFETY: as above.
            unsafe { EnableWindow(*w as HWND, 1) };
        }
    }
}

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn show(ask: &Ask, shared: &Shared) -> i32 {
    let _others = Disabled::new(&ask.others);
    if let Some(id) = task_dialog(ask, shared) {
        return id;
    }
    if shared.over.load(SeqCst) {
        return IDCANCEL;
    }
    // Yes, No and Cancel at least
    let (title, text) = (wide(&ask.title), wide(&ask.text));
    // SAFETY: both texts end with a NUL and outlive the call.
    let id = unsafe {
        MessageBoxW(
            ask.owner as HWND,
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNOCANCEL | MB_ICONQUESTION,
        )
    };
    match id {
        0 => IDCANCEL,
        id => id,
    }
}

pub(crate) type TaskDialogIndirect = unsafe extern "system" fn(
    *const TASKDIALOGCONFIG,
    *mut i32,
    *mut i32,
    *mut windows_sys::core::BOOL,
) -> HRESULT;

/// Only version 6 of comctl32.dll has it. A program gets that one when its
/// manifest asks for it, and does not start if it is linked to the function
/// without such a manifest (the programs of the tests).
pub(crate) fn task_dialog_indirect() -> Option<TaskDialogIndirect> {
    let name = wide("comctl32.dll");
    // SAFETY: the function has this type since Windows Vista; the library
    // is never let go.
    unsafe {
        let library = LoadLibraryW(name.as_ptr());
        if library.is_null() {
            return None;
        }
        let f = GetProcAddress(library, c"TaskDialogIndirect".as_ptr().cast())?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            TaskDialogIndirect,
        >(f))
    }
}

unsafe extern "system" fn created(
    window: HWND,
    message: u32,
    _: WPARAM,
    _: LPARAM,
    shared: isize,
) -> HRESULT {
    // SAFETY: the Shared of `task_dialog`, which outlives the box.
    let shared = unsafe { &*(shared as *const Shared) };
    match message as i32 {
        TDN_CREATED => {
            shared.window.store(window as isize, SeqCst);
            if shared.over.load(SeqCst) {
                shared.close();
            }
        }
        TDN_DESTROYED => shared.window.store(0, SeqCst),
        _ => {}
    }
    S_OK
}

fn task_dialog(ask: &Ask, shared: &Shared) -> Option<i32> {
    let task_dialog = task_dialog_indirect()?;
    let (title, text) = (wide(&ask.title), wide(&ask.text));
    let labels: Vec<Vec<u16>> = ask.buttons.iter().map(|(_, t)| wide(t)).collect();
    let buttons: Vec<TASKDIALOG_BUTTON> = (ask.buttons.iter().zip(&labels))
        .map(|((id, _), label)| TASKDIALOG_BUTTON {
            nButtonID: *id,
            pszButtonText: label.as_ptr() as PCWSTR,
        })
        .collect();
    let flags = TDF_ALLOW_DIALOG_CANCELLATION
        | TDF_POSITION_RELATIVE_TO_WINDOW
        | TDF_SIZE_TO_CONTENT
        | TDF_USE_HICON_MAIN;
    // SAFETY: zero is right for every field that is not set. All that is
    // pointed to outlives the call.
    unsafe {
        let mut config: TASKDIALOGCONFIG = std::mem::zeroed();
        config.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        config.hwndParent = ask.owner as HWND;
        config.dwFlags = flags;
        config.pszWindowTitle = title.as_ptr();
        config.Anonymous1.hMainIcon = LoadIconW(null_mut(), IDI_QUESTION);
        config.pszContent = text.as_ptr();
        config.cButtons = buttons.len() as u32;
        config.pButtons = buttons.as_ptr();
        config.nDefaultButton = ask.buttons.first().map_or(0, |(id, _)| *id);
        config.pfCallback = Some(created);
        config.lpCallbackData = shared as *const Shared as isize;
        let mut id = 0;
        let result = task_dialog(&config, &mut id, null_mut(), null_mut());
        (result == S_OK && id != 0).then_some(id)
    }
}
